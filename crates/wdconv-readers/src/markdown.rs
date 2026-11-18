use crate::common::{resolve_image, resolve_link, ReadCtx};
use bumpalo::Bump;
use pulldown_cmark::{Alignment, BlockQuoteKind, CodeBlockKind, CowStr, Event as P, HeadingLevel, Options, Parser, Tag as PT, TagEnd};
use std::collections::VecDeque;
use std::iter::Peekable;
use wdconv_core::RawPolicy;
use wdconv_ir::*;

/// Split optional `---` front matter from the body. Returns `(front_matter, body)`.
pub fn split_front_matter(src: &str) -> (Option<&str>, &str) {
    let rest = match src.strip_prefix("---\n").or_else(|| src.strip_prefix("---\r\n")) {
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
    if b.len() >= 2 && ((b[0] == b'"' && b[b.len() - 1] == b'"') || (b[0] == b'\'' && b[b.len() - 1] == b'\'')) {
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
        if let Some(h) = line.strip_prefix("# ") {
            let h = h.trim().trim_end_matches('#').trim();
            if !h.is_empty() {
                return Some(h.to_string());
            }
        }
    }
    None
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
                    "lang" | "language" => meta.language = Some(unquote(v)).filter(|s| !s.is_empty()),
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
        | Options::ENABLE_GFM;
    let stream = MdStream {
        arena,
        ctx,
        parser: Parser::new_ext(body, o).peekable(),
        queue: VecDeque::new(),
        frames: Vec::new(),
        plain_open: false,
        in_head: false,
        body_open: false,
        in_html_block: false,
        warned_html: false,
        error: None,
        failed: false,
    };
    ReadOutput { meta, events: Box::new(stream) }
}

impl<'a> MdStream<'a> {
    fn s(&self, c: CowStr<'a>) -> &'a str {
        match c {
            CowStr::Borrowed(b) => b,
            other => self.arena.alloc_str(&other),
        }
    }
    fn push(&mut self, e: Event<'a>) {
        self.queue.push_back(e);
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
            self.error = Some(StreamError::new(format!("{}: nesting deeper than {}", self.ctx.source, self.ctx.limits.max_nesting)));
            return;
        }
        let kind = tag.kind();
        self.frames.push(Frame { is_item, emit: Some(kind) });
        self.push(Event::Start(tag));
    }
    fn attr(&self, id: Option<CowStr<'a>>, classes: Vec<CowStr<'a>>, attrs: Vec<(CowStr<'a>, Option<CowStr<'a>>)>) -> Attr<'a> {
        let id = id.map(|i| self.s(i)).unwrap_or("");
        let classes: Vec<&str> = classes.into_iter().map(|c| self.s(c)).collect();
        let kvs: Vec<(&str, &str)> = attrs.into_iter().map(|(k, v)| (self.s(k), v.map(|v| self.s(v)).unwrap_or(""))).collect();
        make_attr(self.arena, id, &classes, &kvs)
    }

    fn start(&mut self, t: PT<'a>) {
        match t {
            PT::Paragraph => self.open(Tag::Paragraph, false),
            PT::Heading { level, id, classes, attrs } => {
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
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => {
                        let info = self.s(info);
                        info.split_whitespace().next().unwrap_or("")
                    }
                    CodeBlockKind::Indented => "",
                };
                self.open(Tag::CodeBlock { lang, attr: None }, false)
            }
            PT::HtmlBlock => {
                self.close_plain();
                self.in_html_block = true;
            }
            PT::List(start) => self.open(Tag::List { start: start.map(|n| n.min(u32::MAX as u64) as u32) }, false),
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
            PT::FootnoteDefinition(label) => {
                let label = self.s(label);
                self.open(Tag::FootnoteDefinition { label }, false)
            }
            PT::Table(aligns) => {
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
                self.open(Tag::Table { aligns, attr: None }, false)
            }
            PT::TableHead => {
                self.open(Tag::TableHead, false);
                self.in_head = true;
                self.push(Event::Start(Tag::TableRow));
            }
            PT::TableRow => self.open(Tag::TableRow, false),
            PT::TableCell => {
                let header = self.in_head;
                self.open(Tag::TableCell { align: Align::Default, colspan: 1, rowspan: 1, header }, false)
            }
            PT::Emphasis => self.open(Tag::Emphasis, false),
            PT::Strong => self.open(Tag::Strong, false),
            PT::Strikethrough => self.open(Tag::Strikethrough, false),
            PT::Link { dest_url, title, .. } => {
                let url = resolve_link(self.arena, self.ctx, &dest_url);
                let title = self.s(title);
                self.open(Tag::Link { url, title, attr: None }, false)
            }
            PT::Image { dest_url, title, .. } => {
                let url = resolve_image(self.arena, self.ctx, &dest_url);
                let title = self.s(title);
                self.open(Tag::Image { url, title, attr: None }, false)
            }
            other => {
                // Unsupported construct: keep the stream balanced and say so (never silent).
                self.ctx.report.warn(
                    "unsupported-markdown",
                    self.ctx.source,
                    format!("construct not supported: {other:?}").chars().take(80).collect::<String>(),
                );
                self.frames.push(Frame { is_item: false, emit: None });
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
            TagEnd::Table if self.body_open => {
                self.push(Event::End(TagKind::TableBody));
                self.body_open = false;
            }
            _ => {}
        }
        if matches!(t, TagEnd::Item) {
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
                    self.ctx.report.warn("raw-html-stripped", self.ctx.source, "inline/block HTML removed (raw policy = strip)");
                    self.warned_html = true;
                }
            }
            RawPolicy::Escape => {
                if block {
                    self.close_plain();
                    self.push(Event::Start(Tag::CodeBlock { lang: "html", attr: None }));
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
                    self.push(Event::Atom(Atom::RawBlock { format: "html", text }));
                } else {
                    self.ensure_plain();
                    self.push(Event::Atom(Atom::RawInline { format: "html", text }));
                }
            }
        }
    }

    fn math(&mut self, s: CowStr<'a>, display: bool) {
        let source = self.s(s);
        self.ensure_plain();
        self.push(Event::Atom(Atom::Math { notation: MathNotation::Latex, display, source }));
    }

    fn translate(&mut self, ev: P<'a>) {
        match ev {
            P::Start(t) => self.start(t),
            P::End(t) => self.end(t),
            P::Text(s) => {
                let t = self.s(s);
                self.ensure_plain();
                self.push(Event::Atom(Atom::Text(t)));
            }
            P::Code(s) => {
                let t = self.s(s);
                self.ensure_plain();
                self.push(Event::Atom(Atom::Code { text: t, attr: None }));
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
                self.ensure_plain();
                self.push(Event::Atom(Atom::SoftBreak));
            }
            P::HardBreak => {
                self.ensure_plain();
                self.push(Event::Atom(Atom::HardBreak));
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
