use crate::ast::*;
use bumpalo::Bump;
use wdconv_core::Report;
use wdconv_ir::*;

pub fn to_ir_attr<'a>(arena: &'a Bump, (id, classes, kvs): &PandocAttr) -> wdconv_ir::Attr<'a> {
    let classes_refs: Vec<&'a str> = classes.iter().map(|c| &*arena.alloc_str(c)).collect();
    let kvs_refs: Vec<(&'a str, &'a str)> = kvs
        .iter()
        .map(|(k, v)| (&*arena.alloc_str(k), &*arena.alloc_str(v)))
        .collect();
    make_attr(arena, id, &classes_refs, &kvs_refs)
}

fn to_ir_align(a: Alignment) -> Align {
    match a {
        Alignment::AlignLeft => Align::Left,
        Alignment::AlignRight => Align::Right,
        Alignment::AlignCenter => Align::Center,
        Alignment::AlignDefault => Align::Default,
    }
}

pub fn stringify_inlines(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Str(s) => out.push_str(s),
            Inline::Code(_, s) => out.push_str(s),
            Inline::Space => out.push(' '),
            Inline::SoftBreak | Inline::LineBreak => out.push('\n'),
            Inline::Math(_, s) => out.push_str(s),
            Inline::Emph(nested)
            | Inline::Strong(nested)
            | Inline::Underline(nested)
            | Inline::Strikeout(nested)
            | Inline::Superscript(nested)
            | Inline::Subscript(nested)
            | Inline::SmallCaps(nested)
            | Inline::Quoted(_, nested)
            | Inline::Link(_, nested, _)
            | Inline::Image(_, nested, _)
            | Inline::Span(_, nested) => out.push_str(&stringify_inlines(nested)),
            Inline::Cite(_, fallback) => out.push_str(&stringify_inlines(fallback)),
            Inline::RawInline(_, s) => out.push_str(s),
            Inline::Note(_) => {}
        }
    }
    out
}

struct Converter<'a, 'p> {
    arena: &'a Bump,
    _report: &'p Report,
    _source: &'p str,
    events: Vec<Event<'a>>,
    footnote_counter: usize,
    queued_footnotes: Vec<(String, Vec<Block>)>,
}

impl<'a, 'p> Converter<'a, 'p> {
    fn new(arena: &'a Bump, report: &'p Report, source: &'p str) -> Self {
        Self {
            arena,
            _report: report,
            _source: source,
            events: Vec::new(),
            footnote_counter: 0,
            queued_footnotes: Vec::new(),
        }
    }

    fn convert_inline(&mut self, inline: &Inline) {
        match inline {
            Inline::Str(s) => {
                self.events
                    .push(Event::Atom(Atom::Text(self.arena.alloc_str(s))));
            }
            Inline::Emph(kids) => {
                self.events.push(Event::Start(Tag::Emphasis));
                for k in kids {
                    self.convert_inline(k);
                }
                self.events.push(Event::End(TagKind::Emphasis));
            }
            Inline::Underline(kids) => {
                self.events.push(Event::Start(Tag::Underline));
                for k in kids {
                    self.convert_inline(k);
                }
                self.events.push(Event::End(TagKind::Underline));
            }
            Inline::Strong(kids) => {
                self.events.push(Event::Start(Tag::Strong));
                for k in kids {
                    self.convert_inline(k);
                }
                self.events.push(Event::End(TagKind::Strong));
            }
            Inline::Strikeout(kids) => {
                self.events.push(Event::Start(Tag::Strikethrough));
                for k in kids {
                    self.convert_inline(k);
                }
                self.events.push(Event::End(TagKind::Strikethrough));
            }
            Inline::Superscript(kids) => {
                self.events.push(Event::Start(Tag::Superscript));
                for k in kids {
                    self.convert_inline(k);
                }
                self.events.push(Event::End(TagKind::Superscript));
            }
            Inline::Subscript(kids) => {
                self.events.push(Event::Start(Tag::Subscript));
                for k in kids {
                    self.convert_inline(k);
                }
                self.events.push(Event::End(TagKind::Subscript));
            }
            Inline::SmallCaps(kids) => {
                self.events.push(Event::Start(Tag::SmallCaps));
                for k in kids {
                    self.convert_inline(k);
                }
                self.events.push(Event::End(TagKind::SmallCaps));
            }
            Inline::Quoted(QuoteType::DoubleQuote, kids) => {
                self.events
                    .push(Event::Start(Tag::Quoted(QuoteKind::Double)));
                for k in kids {
                    self.convert_inline(k);
                }
                self.events.push(Event::End(TagKind::Quoted));
            }
            Inline::Quoted(QuoteType::SingleQuote, kids) => {
                self.events
                    .push(Event::Start(Tag::Quoted(QuoteKind::Single)));
                for k in kids {
                    self.convert_inline(k);
                }
                self.events.push(Event::End(TagKind::Quoted));
            }
            Inline::Cite(cites, _fallback) => {
                self.events.push(Event::Start(Tag::CiteCluster));
                for c in cites {
                    let mode = match c.mode {
                        PandocCitationMode::NormalCitation => wdconv_ir::CitationMode::Normal,
                        PandocCitationMode::SuppressAuthor => {
                            wdconv_ir::CitationMode::SuppressAuthor
                        }
                        PandocCitationMode::AuthorInText => wdconv_ir::CitationMode::AuthorOnly,
                    };
                    let prefix = stringify_inlines(&c.prefix);
                    let suffix = stringify_inlines(&c.suffix);
                    let cite_data = self.arena.alloc(CitationData {
                        key: self.arena.alloc_str(&c.id),
                        prefix: self.arena.alloc_str(&prefix),
                        suffix: self.arena.alloc_str(&suffix),
                        locator: "",
                        mode,
                    });
                    self.events.push(Event::Atom(Atom::Citation(cite_data)));
                }
                self.events.push(Event::End(TagKind::CiteCluster));
            }
            Inline::Code(attr, s) => {
                let ir_attr = to_ir_attr(self.arena, attr);
                self.events.push(Event::Atom(Atom::Code {
                    text: self.arena.alloc_str(s),
                    attr: ir_attr,
                }));
            }
            Inline::Space => {
                self.events.push(Event::Atom(Atom::Text(" ")));
            }
            Inline::SoftBreak => {
                self.events.push(Event::Atom(Atom::SoftBreak));
            }
            Inline::LineBreak => {
                self.events.push(Event::Atom(Atom::HardBreak));
            }
            Inline::Math(MathType::InlineMath, s) => {
                self.events.push(Event::Atom(Atom::Math {
                    notation: MathNotation::Latex,
                    display: false,
                    source: self.arena.alloc_str(s),
                }));
            }
            Inline::Math(MathType::DisplayMath, s) => {
                self.events.push(Event::Atom(Atom::Math {
                    notation: MathNotation::Latex,
                    display: true,
                    source: self.arena.alloc_str(s),
                }));
            }
            Inline::RawInline(fmt, s) => {
                self.events.push(Event::Atom(Atom::RawInline {
                    format: self.arena.alloc_str(fmt),
                    text: self.arena.alloc_str(s),
                }));
            }
            Inline::Link(attr, inlines, (url, title)) => {
                let ir_attr = to_ir_attr(self.arena, attr);
                self.events.push(Event::Start(Tag::Link {
                    url: self.arena.alloc_str(url),
                    title: self.arena.alloc_str(title),
                    attr: ir_attr,
                }));
                for k in inlines {
                    self.convert_inline(k);
                }
                self.events.push(Event::End(TagKind::Link));
            }
            Inline::Image(attr, inlines, (url, title)) => {
                let ir_attr = to_ir_attr(self.arena, attr);
                self.events.push(Event::Start(Tag::Image {
                    url: self.arena.alloc_str(url),
                    title: self.arena.alloc_str(title),
                    attr: ir_attr,
                }));
                for k in inlines {
                    self.convert_inline(k);
                }
                self.events.push(Event::End(TagKind::Image));
            }
            Inline::Note(blocks) => {
                self.footnote_counter += 1;
                let label = format!("fn-{}", self.footnote_counter);
                let label_str = self.arena.alloc_str(&label);
                self.events
                    .push(Event::Atom(Atom::FootnoteReference(label_str)));
                self.queued_footnotes.push((label, blocks.clone()));
            }
            Inline::Span(attr, inlines) => {
                let ir_attr = to_ir_attr(self.arena, attr);
                self.events.push(Event::Start(Tag::Span { attr: ir_attr }));
                for k in inlines {
                    self.convert_inline(k);
                }
                self.events.push(Event::End(TagKind::Span));
            }
        }
    }

    fn convert_block(&mut self, block: &Block) {
        match block {
            Block::Plain(inlines) => {
                self.events.push(Event::Start(Tag::Plain));
                for i in inlines {
                    self.convert_inline(i);
                }
                self.events.push(Event::End(TagKind::Plain));
            }
            Block::Para(inlines) => {
                self.events.push(Event::Start(Tag::Paragraph));
                for i in inlines {
                    self.convert_inline(i);
                }
                self.events.push(Event::End(TagKind::Paragraph));
            }
            Block::LineBlock(lines) => {
                self.events.push(Event::Start(Tag::LineBlock));
                for line in lines {
                    self.events.push(Event::Start(Tag::Line));
                    for i in line {
                        self.convert_inline(i);
                    }
                    self.events.push(Event::End(TagKind::Line));
                }
                self.events.push(Event::End(TagKind::LineBlock));
            }
            Block::CodeBlock(attr, code) => {
                let lang = attr.1.first().map(|s| s.as_str()).unwrap_or("");
                let ir_attr = to_ir_attr(self.arena, attr);
                self.events.push(Event::Start(Tag::CodeBlock {
                    lang: self.arena.alloc_str(lang),
                    attr: ir_attr,
                }));
                self.events
                    .push(Event::Atom(Atom::Text(self.arena.alloc_str(code))));
                self.events.push(Event::End(TagKind::CodeBlock));
            }
            Block::RawBlock(fmt, text) => {
                self.events.push(Event::Atom(Atom::RawBlock {
                    format: self.arena.alloc_str(fmt),
                    text: self.arena.alloc_str(text),
                }));
            }
            Block::BlockQuote(blocks) => {
                self.events.push(Event::Start(Tag::BlockQuote));
                for b in blocks {
                    self.convert_block(b);
                }
                self.events.push(Event::End(TagKind::BlockQuote));
            }
            Block::OrderedList((start, _, _), items) => {
                self.events.push(Event::Start(Tag::List {
                    start: Some(*start as u32),
                }));
                for item in items {
                    self.events
                        .push(Event::Start(Tag::ListItem { checked: None }));
                    for b in item {
                        self.convert_block(b);
                    }
                    self.events.push(Event::End(TagKind::ListItem));
                }
                self.events.push(Event::End(TagKind::List));
            }
            Block::BulletList(items) => {
                self.events.push(Event::Start(Tag::List { start: None }));
                for item in items {
                    self.events
                        .push(Event::Start(Tag::ListItem { checked: None }));
                    for b in item {
                        self.convert_block(b);
                    }
                    self.events.push(Event::End(TagKind::ListItem));
                }
                self.events.push(Event::End(TagKind::List));
            }
            Block::DefinitionList(items) => {
                self.events.push(Event::Start(Tag::DefinitionList));
                for (terms, defs) in items {
                    self.events.push(Event::Start(Tag::DefinitionTerm));
                    for t in terms {
                        self.convert_inline(t);
                    }
                    self.events.push(Event::End(TagKind::DefinitionTerm));
                    for def_blocks in defs {
                        self.events.push(Event::Start(Tag::DefinitionDef));
                        for b in def_blocks {
                            self.convert_block(b);
                        }
                        self.events.push(Event::End(TagKind::DefinitionDef));
                    }
                }
                self.events.push(Event::End(TagKind::DefinitionList));
            }
            Block::Header(level, attr, inlines) => {
                let ir_attr = to_ir_attr(self.arena, attr);
                self.events.push(Event::Start(Tag::Heading {
                    level: *level,
                    attr: ir_attr,
                }));
                for i in inlines {
                    self.convert_inline(i);
                }
                self.events.push(Event::End(TagKind::Heading));
            }
            Block::HorizontalRule => {
                self.events.push(Event::Atom(Atom::Rule));
            }
            Block::Table(attr, caption, colspecs, head, bodies, boxed_foot) => {
                let foot = boxed_foot.as_ref();
                let aligns: Vec<Align> = colspecs.iter().map(|(a, _)| to_ir_align(*a)).collect();
                let ir_aligns = self.arena.alloc_slice_copy(&aligns);
                let ir_attr = to_ir_attr(self.arena, attr);
                self.events.push(Event::Start(Tag::Table {
                    aligns: ir_aligns,
                    attr: ir_attr,
                }));

                if caption.0.is_some() || !caption.1.is_empty() {
                    self.events.push(Event::Start(Tag::Caption));
                    if let Some(inlines) = &caption.0 {
                        for i in inlines {
                            self.convert_inline(i);
                        }
                    }
                    for b in &caption.1 {
                        self.convert_block(b);
                    }
                    self.events.push(Event::End(TagKind::Caption));
                }

                if !head.1.is_empty() {
                    self.events.push(Event::Start(Tag::TableHead));
                    for row in &head.1 {
                        self.events.push(Event::Start(Tag::TableRow));
                        for cell in &row.1 {
                            self.events.push(Event::Start(Tag::TableCell {
                                align: to_ir_align(cell.1),
                                rowspan: cell.2 as u32,
                                colspan: cell.3 as u32,
                                header: true,
                            }));
                            for b in &cell.4 {
                                self.convert_block(b);
                            }
                            self.events.push(Event::End(TagKind::TableCell));
                        }
                        self.events.push(Event::End(TagKind::TableRow));
                    }
                    self.events.push(Event::End(TagKind::TableHead));
                }

                for body in bodies {
                    self.events.push(Event::Start(Tag::TableBody));
                    for row in &body.3 {
                        self.events.push(Event::Start(Tag::TableRow));
                        for cell in &row.1 {
                            self.events.push(Event::Start(Tag::TableCell {
                                align: to_ir_align(cell.1),
                                rowspan: cell.2 as u32,
                                colspan: cell.3 as u32,
                                header: false,
                            }));
                            for b in &cell.4 {
                                self.convert_block(b);
                            }
                            self.events.push(Event::End(TagKind::TableCell));
                        }
                        self.events.push(Event::End(TagKind::TableRow));
                    }
                    self.events.push(Event::End(TagKind::TableBody));
                }

                if !foot.1.is_empty() {
                    self.events.push(Event::Start(Tag::TableFoot));
                    for row in &foot.1 {
                        self.events.push(Event::Start(Tag::TableRow));
                        for cell in &row.1 {
                            self.events.push(Event::Start(Tag::TableCell {
                                align: to_ir_align(cell.1),
                                rowspan: cell.2 as u32,
                                colspan: cell.3 as u32,
                                header: false,
                            }));
                            for b in &cell.4 {
                                self.convert_block(b);
                            }
                            self.events.push(Event::End(TagKind::TableCell));
                        }
                        self.events.push(Event::End(TagKind::TableRow));
                    }
                    self.events.push(Event::End(TagKind::TableFoot));
                }

                self.events.push(Event::End(TagKind::Table));
            }
            Block::Figure(attr, caption, blocks) => {
                let ir_attr = to_ir_attr(self.arena, attr);
                self.events
                    .push(Event::Start(Tag::Figure { attr: ir_attr }));
                if caption.0.is_some() || !caption.1.is_empty() {
                    self.events.push(Event::Start(Tag::Caption));
                    if let Some(inlines) = &caption.0 {
                        for i in inlines {
                            self.convert_inline(i);
                        }
                    }
                    for b in &caption.1 {
                        self.convert_block(b);
                    }
                    self.events.push(Event::End(TagKind::Caption));
                }
                for b in blocks {
                    self.convert_block(b);
                }
                self.events.push(Event::End(TagKind::Figure));
            }
            Block::Div(attr, blocks) => {
                // Check for Callout class
                let callout_kind =
                    attr.1
                        .iter()
                        .find_map(|c| match c.to_ascii_lowercase().as_str() {
                            "callout-note" | "note" => Some(CalloutKind::Note),
                            "callout-tip" | "tip" => Some(CalloutKind::Tip),
                            "callout-important" | "important" => Some(CalloutKind::Important),
                            "callout-warning" | "warning" => Some(CalloutKind::Warning),
                            "callout-caution" | "caution" => Some(CalloutKind::Caution),
                            _ => None,
                        });

                if let Some(kind) = callout_kind {
                    self.events.push(Event::Start(Tag::Callout(kind)));
                    for b in blocks {
                        self.convert_block(b);
                    }
                    self.events.push(Event::End(TagKind::Callout));
                } else {
                    let ir_attr = to_ir_attr(self.arena, attr);
                    self.events.push(Event::Start(Tag::Div { attr: ir_attr }));
                    for b in blocks {
                        self.convert_block(b);
                    }
                    self.events.push(Event::End(TagKind::Div));
                }
            }
        }
    }

    fn flush_queued_footnotes(&mut self) {
        let queued = std::mem::take(&mut self.queued_footnotes);
        for (label, blocks) in queued {
            let label_ref = self.arena.alloc_str(&label);
            self.events
                .push(Event::Start(Tag::FootnoteDefinition { label: label_ref }));
            for b in &blocks {
                self.convert_block(b);
            }
            self.events.push(Event::End(TagKind::FootnoteDefinition));
        }
    }
}

/// Convert a `Pandoc` AST into chapter metadata and fallible `wdconv-ir` event stream.
pub fn pandoc_to_events<'a>(
    arena: &'a Bump,
    doc: &Pandoc,
    report: &Report,
    source: &str,
) -> (ChapterMeta, Vec<Event<'a>>) {
    let mut meta = ChapterMeta::default();

    if let Some(title_val) = doc.meta.get("title") {
        match title_val {
            PandocMetaValue::MetaString(s) => meta.title = Some(s.clone()),
            PandocMetaValue::MetaInlines(inlines) => {
                let s = stringify_inlines(inlines);
                if !s.trim().is_empty() {
                    meta.title = Some(s.trim().to_string());
                }
            }
            _ => {}
        }
    }

    if let Some(lang_val) = doc.meta.get("lang").or_else(|| doc.meta.get("language")) {
        match lang_val {
            PandocMetaValue::MetaString(s) => meta.language = Some(s.clone()),
            PandocMetaValue::MetaInlines(inlines) => {
                let s = stringify_inlines(inlines);
                if !s.trim().is_empty() {
                    meta.language = Some(s.trim().to_string());
                }
            }
            _ => {}
        }
    }

    let mut conv = Converter::new(arena, report, source);
    for block in &doc.blocks {
        conv.convert_block(block);
    }
    conv.flush_queued_footnotes();

    (meta, conv.events)
}
