use crate::attr::{parse_attr_block, parse_code_info};
use crate::citations::{TextOrCite, parse_citations};
use crate::common::{ReadCtx, resolve_image, resolve_link};
use crate::sub_super::{SubSuperToken, parse_sub_super};
use bumpalo::Bump;
use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, CowStr, Event as P, HeadingLevel, Options, Parser,
    Tag as PT, TagEnd,
};
use std::collections::VecDeque;
use std::iter::Peekable;
use wdconv_core::RawPolicy;
use wdconv_ir::*;

/// Split optional `---` front matter from the body. Returns `(front_matter, body)`.
pub fn split_front_matter(src: &str) -> (Option<&str>, &str) {
    let rest = match src
        .strip_prefix("---\n")
        .or_else(|| src.strip_prefix("---\r\n"))
    {
        Some(r) => r,
        None => return (None, src),
    };
    let mut pos = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            return (Some(&rest[..pos]), &rest[pos + line.len()..]);
        }
        pos += line.len();
    }
    (None, src)
}

fn unquote(v: &str) -> String {
    let v = v.trim();
    let b = v.as_bytes();
    if b.len() >= 2
        && ((b[0] == b'"' && b[b.len() - 1] == b'"') || (b[0] == b'\'' && b[b.len() - 1] == b'\''))
    {
        v[1..v.len() - 1].to_string()
    } else {
        v.to_string()
    }
}

fn first_h1(body: &str) -> Option<String> {
    let mut fence: Option<&str> = None;
    for line in body.lines() {
        let t = line.trim_start();
        if let Some(f) = fence {
            if t.starts_with(f) {
                fence = None;
            }
            continue;
        }
        if t.starts_with("```") {
            fence = Some("```");
            continue;
        }
        if t.starts_with("~~~") {
            fence = Some("~~~");
            continue;
        }
        if t.starts_with('#') {
            let hashes = t.bytes().take_while(|&b| b == b'#').count();
            if (1..=6).contains(&hashes) {
                if let Some(rest) = t[hashes..].strip_prefix(' ') {
                    let h = rest.trim().trim_end_matches('#').trim();
                    let h = if let Some(pos) = h.rfind('{') {
                        h[..pos].trim()
                    } else {
                        h
                    };
                    if !h.is_empty() {
                        return Some(h.to_string());
                    }
                }
            }
        }
    }
    None
}

fn mask_escapes(s: &str) -> Option<String> {
    if !s.contains(r"\@") && !s.contains(r"\^") && !s.contains(r"\~") {
        return None;
    }
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        if bytes[i] == b'\\' && i + 1 < len {
            let next_b = bytes[i + 1];
            if matches!(next_b, b'@' | b'^' | b'~') {
                let mut bs_count = 0;
                let mut k = i;
                while k > 0 && bytes[k - 1] == b'\\' {
                    bs_count += 1;
                    k -= 1;
                }
                if bs_count % 2 == 0 {
                    let marker = match next_b {
                        b'@' => '\u{E000}',
                        b'^' => '\u{E001}',
                        _ => '\u{E002}',
                    };
                    out.push(marker);
                    i += 2;
                    continue;
                }
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    Some(out)
}

fn unmask_escapes(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains('\u{E000}') && !s.contains('\u{E001}') && !s.contains('\u{E002}') {
        std::borrow::Cow::Borrowed(s)
    } else {
        let mut out = String::with_capacity(s.len());
        for c in s.chars() {
            match c {
                '\u{E000}' => out.push('@'),
                '\u{E001}' => out.push('^'),
                '\u{E002}' => out.push('~'),
                other => out.push(other),
            }
        }
        std::borrow::Cow::Owned(out)
    }
}

struct Frame {
    is_item: bool,
    emit: Option<TagKind>,
}

struct MdStream<'a> {
    arena: &'a Bump,
    ctx: &'a ReadCtx<'a>,
    parser: Peekable<Parser<'a>>,
    queue: VecDeque<Event<'a>>,
    frames: Vec<Frame>,
    plain_open: bool,
    in_head: bool,
    body_open: bool,
    in_html_block: bool,
    warned_html: bool,
    pending_table_attr: Attr<'a>,
    pending_table_caption: Option<&'a str>,
    in_image: bool,
    image_buffer: Vec<Event<'a>>,
    in_table: bool,
    table_buffer: Vec<Event<'a>>,
    in_deflist_title: bool,
    error: Option<StreamError>,
    failed: bool,
}

pub fn read_markdown<'a>(arena: &'a Bump, src: &'a str, ctx: &'a ReadCtx<'a>) -> ReadOutput<'a> {
    let (fm, body) = split_front_matter(src);
    let mut meta = ChapterMeta::default();
    if let Some(fm) = fm {
        for line in fm.lines() {
            if let Some((k, v)) = line.split_once(':') {
                match k.trim() {
                    "title" => meta.title = Some(unquote(v)).filter(|s| !s.is_empty()),
                    "lang" | "language" => {
                        meta.language = Some(unquote(v)).filter(|s| !s.is_empty())
                    }
                    _ => {}
                }
            }
        }
    }
    if meta.title.is_none() {
        meta.title = first_h1(body);
    }
    let o = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_HEADING_ATTRIBUTES
        | Options::ENABLE_MATH
        | Options::ENABLE_GFM
        | Options::ENABLE_DEFINITION_LIST;
    let masked_body = mask_escapes(body);
    let body_str = masked_body
        .map(|s| arena.alloc_str(&s) as &str)
        .unwrap_or(body);
    let stream = MdStream {
        arena,
        ctx,
        parser: Parser::new_ext(body_str, o).peekable(),
        queue: VecDeque::new(),
        frames: Vec::new(),
        plain_open: false,
        in_head: false,
        body_open: false,
        in_html_block: false,
        warned_html: false,
        pending_table_attr: None,
        pending_table_caption: None,
        in_image: false,
        image_buffer: Vec::new(),
        in_table: false,
        table_buffer: Vec::new(),
        in_deflist_title: false,
        error: None,
        failed: false,
    };
    ReadOutput {
        meta,
        events: Box::new(stream),
    }
}

impl<'a> MdStream<'a> {
    fn s(&self, c: CowStr<'a>) -> &'a str {
        match c {
            CowStr::Borrowed(b) => b,
            other => self.arena.alloc_str(&other),
        }
    }
    fn push(&mut self, e: Event<'a>) {
        if self.in_image {
            self.image_buffer.push(e);
        } else if self.in_table {
            self.table_buffer.push(e);
        } else {
            self.queue.push_back(e);
        }
    }
    fn ensure_plain(&mut self) {
        if !self.plain_open && self.frames.last().is_some_and(|f| f.is_item) {
            self.push(Event::Start(Tag::Plain));
            self.plain_open = true;
        }
    }
    fn close_plain(&mut self) {
        if self.plain_open {
            self.push(Event::End(TagKind::Plain));
            self.plain_open = false;
        }
    }
    fn open(&mut self, tag: Tag<'a>, is_item: bool) {
        if tag.is_block() {
            self.close_plain();
        } else {
            self.ensure_plain();
        }
        if self.frames.len() >= self.ctx.limits.max_nesting {
            self.error = Some(StreamError::new(format!(
                "{}: nesting deeper than {}",
                self.ctx.source, self.ctx.limits.max_nesting
            )));
            return;
        }
        let kind = tag.kind();
        self.frames.push(Frame {
            is_item,
            emit: Some(kind),
        });
        self.push(Event::Start(tag));
    }
    fn attr(
        &self,
        id: Option<CowStr<'a>>,
        classes: Vec<CowStr<'a>>,
        attrs: Vec<(CowStr<'a>, Option<CowStr<'a>>)>,
    ) -> Attr<'a> {
        let id = id.map(|i| self.s(i)).unwrap_or("");
        let classes: Vec<&str> = classes.into_iter().map(|c| self.s(c)).collect();
        let kvs: Vec<(&str, &str)> = attrs
            .into_iter()
            .map(|(k, v)| (self.s(k), v.map(|v| self.s(v)).unwrap_or("")))
            .collect();
        make_attr(self.arena, id, &classes, &kvs)
    }

    fn check_attr_after(&mut self, allow_leading_space: bool) -> Attr<'a> {
        let text_cow = match self.parser.peek() {
            Some(P::Text(s)) => s.clone(),
            _ => return None,
        };
        let t = self.s(text_cow);
        if !allow_leading_space && !t.starts_with('{') {
            return None;
        }
        let trimmed = t.trim_start();
        if !trimmed.starts_with('{') {
            return None;
        }
        let lead_spaces = t.len() - trimmed.len();
        let (parsed, consumed) = parse_attr_block(trimmed)?;
        let total_consumed = lead_spaces + consumed;

        if total_consumed >= t.len() {
            self.parser.next();
        } else if let Some(P::Text(s)) = self.parser.peek_mut() {
            let rem = &t[total_consumed..];
            let rem_alloc = self.arena.alloc_str(rem);
            *s = CowStr::Borrowed(rem_alloc);
        }

        parsed.to_ir_attr(self.arena)
    }

    fn start(&mut self, t: PT<'a>) {
        match t {
            PT::Paragraph => {
                let is_table_caption_candidate = if let Some(P::Text(s)) = self.parser.peek() {
                    s.starts_with("Table: ") || s.starts_with("table: ")
                } else {
                    false
                };

                if is_table_caption_candidate {
                    if let Some(P::Text(text_cow)) = self.parser.next() {
                        let text = self.s(text_cow);
                        if let Some(P::End(TagEnd::Paragraph)) = self.parser.peek() {
                            self.parser.next(); // consume End(Paragraph)

                            if matches!(self.parser.peek(), Some(P::Start(PT::Table(_)))) {
                                let after_prefix = if let Some(r) = text.strip_prefix("Table: ") {
                                    r
                                } else {
                                    text.strip_prefix("table: ").unwrap_or(text)
                                };

                                let (caption_text, attr) =
                                    if let Some(brace_pos) = after_prefix.find('{') {
                                        let cap = after_prefix[..brace_pos].trim();
                                        let attr = if let Some((parsed, _)) =
                                            parse_attr_block(&after_prefix[brace_pos..])
                                        {
                                            parsed.to_ir_attr(self.arena)
                                        } else {
                                            None
                                        };
                                        (cap, attr)
                                    } else {
                                        (after_prefix.trim(), None)
                                    };

                                self.pending_table_caption = Some(caption_text);
                                self.pending_table_attr = attr;
                                return;
                            } else {
                                self.open(Tag::Paragraph, false);
                                self.translate_text(text);
                                self.end(TagEnd::Paragraph);
                                return;
                            }
                        } else {
                            self.open(Tag::Paragraph, false);
                            self.translate_text(text);
                            return;
                        }
                    }
                }

                self.open(Tag::Paragraph, false)
            }
            PT::Heading {
                level,
                id,
                classes,
                attrs,
            } => {
                let level = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                };
                let attr = self.attr(id, classes, attrs);
                self.open(Tag::Heading { level, attr }, false)
            }
            PT::BlockQuote(kind) => {
                let tag = match kind {
                    None => Tag::BlockQuote,
                    Some(BlockQuoteKind::Note) => Tag::Callout(CalloutKind::Note),
                    Some(BlockQuoteKind::Tip) => Tag::Callout(CalloutKind::Tip),
                    Some(BlockQuoteKind::Important) => Tag::Callout(CalloutKind::Important),
                    Some(BlockQuoteKind::Warning) => Tag::Callout(CalloutKind::Warning),
                    Some(BlockQuoteKind::Caution) => Tag::Callout(CalloutKind::Caution),
                };
                self.open(tag, false)
            }
            PT::CodeBlock(kind) => {
                let (lang, attr) = match kind {
                    CodeBlockKind::Fenced(info) => {
                        let (lang, parsed_attr) = parse_code_info(self.s(info));
                        (lang, parsed_attr.to_ir_attr(self.arena))
                    }
                    CodeBlockKind::Indented => ("", None),
                };
                self.open(Tag::CodeBlock { lang, attr }, false)
            }
            PT::HtmlBlock => {
                self.close_plain();
                self.in_html_block = true;
            }
            PT::List(start) => self.open(
                Tag::List {
                    start: start.map(|n| n.min(u32::MAX as u64) as u32),
                },
                false,
            ),
            PT::Item => {
                let checked = if let Some(P::TaskListMarker(c)) = self.parser.peek() {
                    let c = *c;
                    self.parser.next();
                    Some(c)
                } else {
                    None
                };
                self.open(Tag::ListItem { checked }, true)
            }
            PT::DefinitionList => self.open(Tag::DefinitionList, false),
            PT::DefinitionListTitle => {
                self.in_deflist_title = true;
                self.open(Tag::DefinitionTerm, false)
            }
            PT::DefinitionListDefinition => self.open(Tag::DefinitionDef, false),
            PT::FootnoteDefinition(label) => {
                let label = self.s(label);
                self.open(Tag::FootnoteDefinition { label }, false)
            }
            PT::Table(aligns) => {
                self.in_table = true;
                self.table_buffer.clear();
                let a: Vec<Align> = aligns
                    .iter()
                    .map(|a| match a {
                        Alignment::None => Align::Default,
                        Alignment::Left => Align::Left,
                        Alignment::Center => Align::Center,
                        Alignment::Right => Align::Right,
                    })
                    .collect();
                let aligns = self.arena.alloc_slice_copy(&a);
                let attr = self.pending_table_attr.take();
                self.open(Tag::Table { aligns, attr }, false);
                if let Some(cap) = self.pending_table_caption.take() {
                    self.push(Event::Start(Tag::Caption));
                    self.push(Event::Atom(Atom::Text(self.arena.alloc_str(cap))));
                    self.push(Event::End(TagKind::Caption));
                }
            }
            PT::TableHead => {
                self.open(Tag::TableHead, false);
                self.in_head = true;
                self.push(Event::Start(Tag::TableRow));
            }
            PT::TableRow => self.open(Tag::TableRow, false),
            PT::TableCell => {
                let header = self.in_head;
                self.open(
                    Tag::TableCell {
                        align: Align::Default,
                        colspan: 1,
                        rowspan: 1,
                        header,
                    },
                    false,
                )
            }
            PT::Emphasis => self.open(Tag::Emphasis, false),
            PT::Strong => self.open(Tag::Strong, false),
            PT::Strikethrough => self.open(Tag::Strikethrough, false),
            PT::Link {
                dest_url, title, ..
            } => {
                let url = resolve_link(self.arena, self.ctx, &dest_url);
                let title = self.s(title);
                self.open(
                    Tag::Link {
                        url,
                        title,
                        attr: None,
                    },
                    false,
                )
            }
            PT::Image {
                dest_url, title, ..
            } => {
                self.in_image = true;
                self.image_buffer.clear();
                let url = resolve_image(self.arena, self.ctx, &dest_url);
                let title = self.s(title);
                self.open(
                    Tag::Image {
                        url,
                        title,
                        attr: None,
                    },
                    false,
                )
            }
            other => {
                // Unsupported construct: keep the stream balanced and say so (never silent).
                self.ctx.report.warn(
                    "unsupported-markdown",
                    self.ctx.source,
                    format!("construct not supported: {other:?}")
                        .chars()
                        .take(80)
                        .collect::<String>(),
                );
                self.frames.push(Frame {
                    is_item: false,
                    emit: None,
                });
            }
        }
    }

    fn end(&mut self, t: TagEnd) {
        match t {
            TagEnd::HtmlBlock => {
                self.in_html_block = false;
                self.warned_html = false;
                return;
            }
            TagEnd::TableHead => {
                self.push(Event::End(TagKind::TableRow));
                self.push(Event::End(TagKind::TableHead));
                self.push(Event::Start(Tag::TableBody));
                self.body_open = true;
                self.in_head = false;
                self.frames.pop();
                return;
            }
            TagEnd::Table => {
                if self.body_open {
                    self.push(Event::End(TagKind::TableBody));
                    self.body_open = false;
                }

                // Check if table is immediately followed by a caption line `: Caption text {#tbl:...}`
                if matches!(self.parser.peek(), Some(P::Start(PT::Paragraph))) {
                    // Peek inside the paragraph to see if it starts with `: `
                    let is_postfix_caption =
                        if let Some(P::Start(PT::Paragraph)) = self.parser.next() {
                            if let Some(P::Text(caption_cow)) = self.parser.peek() {
                                caption_cow.starts_with(": ")
                            } else {
                                false
                            }
                        } else {
                            false
                        };

                    if is_postfix_caption {
                        if let Some(P::Text(caption_cow)) = self.parser.next() {
                            let text = self.s(caption_cow);
                            let caption_raw = text.strip_prefix(": ").unwrap_or(text);
                            let (caption_text, attr) =
                                if let Some(brace_pos) = caption_raw.find('{') {
                                    let cap = caption_raw[..brace_pos].trim();
                                    let attr = if let Some((parsed, _)) =
                                        parse_attr_block(&caption_raw[brace_pos..])
                                    {
                                        parsed.to_ir_attr(self.arena)
                                    } else {
                                        None
                                    };
                                    (cap, attr)
                                } else {
                                    (caption_raw.trim(), None)
                                };

                            // Consume End(Paragraph)
                            if let Some(P::End(TagEnd::Paragraph)) = self.parser.peek() {
                                self.parser.next();
                            }

                            // Attach attr to preceding Tag::Table in buffer
                            if attr.is_some() {
                                if let Some(Event::Start(Tag::Table { attr: a, .. })) =
                                    self.table_buffer.first_mut()
                                {
                                    *a = attr;
                                }
                            }

                            // Emit Caption inside table (before End(Table))
                            self.push(Event::Start(Tag::Caption));
                            self.push(Event::Atom(Atom::Text(self.arena.alloc_str(caption_text))));
                            self.push(Event::End(TagKind::Caption));
                        }
                    }
                }
                self.in_table = false;
                for ev in self.table_buffer.drain(..) {
                    self.queue.push_back(ev);
                }
            }
            TagEnd::Image => {
                self.in_image = false;
                let attr = self.check_attr_after(false);
                let mut buffered = std::mem::take(&mut self.image_buffer);
                if let Some(Event::Start(Tag::Image { attr: a, .. })) = buffered.first_mut() {
                    *a = attr;
                }
                for ev in buffered {
                    self.push(ev);
                }
            }
            TagEnd::DefinitionListTitle => {
                self.in_deflist_title = false;
            }
            _ => {}
        }

        if matches!(
            t,
            TagEnd::Item | TagEnd::DefinitionListTitle | TagEnd::DefinitionListDefinition
        ) {
            self.close_plain();
        }

        if let Some(f) = self.frames.pop() {
            if let Some(k) = f.emit {
                self.push(Event::End(k));
            }
        }
    }

    fn raw(&mut self, s: CowStr<'a>, block: bool) {
        let text = self.s(s);
        match self.ctx.raw {
            RawPolicy::Strip => {
                if !self.warned_html {
                    self.ctx.report.warn(
                        "raw-html-stripped",
                        self.ctx.source,
                        "inline/block HTML removed (raw policy = strip)",
                    );
                    self.warned_html = true;
                }
            }
            RawPolicy::Escape => {
                if block {
                    self.close_plain();
                    self.push(Event::Start(Tag::CodeBlock {
                        lang: "html",
                        attr: None,
                    }));
                    self.push(Event::Atom(Atom::Text(text)));
                    self.push(Event::End(TagKind::CodeBlock));
                } else {
                    self.ensure_plain();
                    self.push(Event::Atom(Atom::Text(text)));
                }
            }
            RawPolicy::Allow => {
                if block {
                    self.close_plain();
                    self.push(Event::Atom(Atom::RawBlock {
                        format: "html",
                        text,
                    }));
                } else {
                    self.ensure_plain();
                    self.push(Event::Atom(Atom::RawInline {
                        format: "html",
                        text,
                    }));
                }
            }
        }
    }

    fn math(&mut self, s: CowStr<'a>, display: bool) {
        let source = self.s(s);
        self.ensure_plain();
        if display {
            let attr = self.check_attr_after(true);
            if let Some(attr) = attr {
                self.push(Event::Start(Tag::Span { attr: Some(attr) }));
                self.push(Event::Atom(Atom::Math {
                    notation: MathNotation::Latex,
                    display: true,
                    source,
                }));
                self.push(Event::End(TagKind::Span));
                return;
            }
        }
        self.push(Event::Atom(Atom::Math {
            notation: MathNotation::Latex,
            display,
            source,
        }));
    }

    fn translate_text(&mut self, text: &str) {
        self.ensure_plain();
        let cite_tokens = parse_citations(text);
        for token in cite_tokens {
            match token {
                TextOrCite::Cluster(cites) => {
                    self.push(Event::Start(Tag::CiteCluster));
                    for c in cites {
                        let cite_data = self.arena.alloc(CitationData {
                            key: self.arena.alloc_str(c.key),
                            prefix: self.arena.alloc_str(c.prefix),
                            suffix: self.arena.alloc_str(c.suffix),
                            locator: self.arena.alloc_str(c.locator),
                            mode: c.mode,
                        });
                        self.push(Event::Atom(Atom::Citation(cite_data)));
                    }
                    self.push(Event::End(TagKind::CiteCluster));
                }
                TextOrCite::Text(sub_text) => {
                    let sub_tokens = parse_sub_super(sub_text);
                    for st in sub_tokens {
                        match st {
                            SubSuperToken::Text(t) => {
                                let unmasked = unmask_escapes(t);
                                let alloc_t = self.arena.alloc_str(&unmasked);
                                self.push(Event::Atom(Atom::Text(alloc_t)));
                            }
                            SubSuperToken::Superscript(sup) => {
                                let unmasked = unmask_escapes(&sup);
                                let alloc_sup = self.arena.alloc_str(&unmasked);
                                self.push(Event::Start(Tag::Superscript));
                                self.push(Event::Atom(Atom::Text(alloc_sup)));
                                self.push(Event::End(TagKind::Superscript));
                            }
                            SubSuperToken::Subscript(sub) => {
                                let unmasked = unmask_escapes(&sub);
                                let alloc_sub = self.arena.alloc_str(&unmasked);
                                self.push(Event::Start(Tag::Subscript));
                                self.push(Event::Atom(Atom::Text(alloc_sub)));
                                self.push(Event::End(TagKind::Subscript));
                            }
                        }
                    }
                }
            }
        }
    }

    fn translate(&mut self, ev: P<'a>) {
        match ev {
            P::Start(t) => self.start(t),
            P::End(t) => self.end(t),
            P::Text(s) => {
                let mut full_text = String::from(self.s(s));
                while let Some(P::Text(next_s)) = self.parser.peek() {
                    full_text.push_str(next_s);
                    self.parser.next();
                }
                self.translate_text(&full_text);
            }
            P::Code(s) => {
                let t = self.s(s);
                let attr = self.check_attr_after(false);
                self.ensure_plain();
                self.push(Event::Atom(Atom::Code { text: t, attr }));
            }
            P::InlineMath(s) => self.math(s, false),
            P::DisplayMath(s) => self.math(s, true),
            P::Html(s) => self.raw(s, true),
            P::InlineHtml(s) => self.raw(s, false),
            P::FootnoteReference(l) => {
                let l = self.s(l);
                self.ensure_plain();
                self.push(Event::Atom(Atom::FootnoteReference(l)));
            }
            P::SoftBreak => {
                if self.in_deflist_title {
                    self.close_plain();
                    self.push(Event::End(TagKind::DefinitionTerm));
                    self.push(Event::Start(Tag::DefinitionTerm));
                } else {
                    self.ensure_plain();
                    self.push(Event::Atom(Atom::SoftBreak));
                }
            }
            P::HardBreak => {
                if self.in_deflist_title {
                    self.close_plain();
                    self.push(Event::End(TagKind::DefinitionTerm));
                    self.push(Event::Start(Tag::DefinitionTerm));
                } else {
                    self.ensure_plain();
                    self.push(Event::Atom(Atom::HardBreak));
                }
            }
            P::Rule => {
                self.close_plain();
                self.push(Event::Atom(Atom::Rule));
            }
            P::TaskListMarker(_) => {}
        }
    }
}

impl<'a> Iterator for MdStream<'a> {
    type Item = Result<Event<'a>, StreamError>;
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(e) = self.queue.pop_front() {
                return Some(Ok(e));
            }
            if self.failed {
                return None;
            }
            let ev = self.parser.next()?;
            self.translate(ev);
            if let Some(err) = self.error.take() {
                self.failed = true;
                self.queue.clear();
                return Some(Err(err));
            }
        }
    }
}
