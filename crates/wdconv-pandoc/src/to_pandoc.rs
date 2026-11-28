use crate::ast::*;
use std::collections::BTreeMap;
use wdconv_core::{Error, Report, Result};
use wdconv_ir::*;

pub fn from_ir_attr(attr: wdconv_ir::Attr<'_>) -> PandocAttr {
    match attr {
        None => (String::new(), Vec::new(), Vec::new()),
        Some(a) => (
            a.id.to_string(),
            a.classes.iter().map(|s| s.to_string()).collect(),
            a.kvs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        ),
    }
}

pub fn from_ir_attr_with_lang(attr: wdconv_ir::Attr<'_>, lang: &str) -> PandocAttr {
    let mut a = from_ir_attr(attr);
    if !lang.is_empty() && !a.1.iter().any(|c| c == lang) {
        a.1.insert(0, lang.to_string());
    }
    a
}

fn tokenize_text(s: &str) -> Vec<Inline> {
    if s.is_empty() {
        return Vec::new();
    }
    if s == " " {
        return vec![Inline::Space];
    }
    let mut out = Vec::new();
    let chars = s.chars().peekable();
    let mut current_word = String::new();

    for c in chars {
        if c == ' ' {
            if !current_word.is_empty() {
                out.push(Inline::Str(std::mem::take(&mut current_word)));
            }
            out.push(Inline::Space);
        } else if c == '\n' {
            if !current_word.is_empty() {
                out.push(Inline::Str(std::mem::take(&mut current_word)));
            }
            out.push(Inline::SoftBreak);
        } else {
            current_word.push(c);
        }
    }
    if !current_word.is_empty() {
        out.push(Inline::Str(current_word));
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TableSection {
    Head,
    Body,
    Foot,
}

enum Frame {
    Top {
        blocks: Vec<Block>,
    },
    Header {
        level: u8,
        attr: PandocAttr,
        inlines: Vec<Inline>,
    },
    Para {
        inlines: Vec<Inline>,
    },
    Plain {
        inlines: Vec<Inline>,
    },
    BlockQuote {
        blocks: Vec<Block>,
    },
    Callout {
        kind: CalloutKind,
        blocks: Vec<Block>,
    },
    CodeBlock {
        lang: String,
        attr: PandocAttr,
        text: String,
    },
    List {
        start: Option<u32>,
        items: Vec<Vec<Block>>,
    },
    ListItem {
        blocks: Vec<Block>,
    },
    DefinitionList {
        items: Vec<(Vec<Inline>, Vec<Vec<Block>>)>,
        current_term: Vec<Inline>,
        current_defs: Vec<Vec<Block>>,
    },
    DefinitionTerm {
        inlines: Vec<Inline>,
    },
    DefinitionDef {
        blocks: Vec<Block>,
    },
    LineBlock {
        lines: Vec<Vec<Inline>>,
    },
    Line {
        inlines: Vec<Inline>,
    },
    Table {
        attr: PandocAttr,
        aligns: Vec<Align>,
        caption: (Option<Vec<Inline>>, Vec<Block>),
        head: Vec<Row>,
        body_rows: Vec<Row>,
        foot: Vec<Row>,
        current_section: TableSection,
    },
    TableRow {
        cells: Vec<Cell>,
    },
    TableCell {
        align: Align,
        colspan: u32,
        rowspan: u32,
        _header: bool,
        blocks: Vec<Block>,
    },
    Caption {
        inlines: Vec<Inline>,
        blocks: Vec<Block>,
    },
    Figure {
        attr: PandocAttr,
        caption: (Option<Vec<Inline>>, Vec<Block>),
        blocks: Vec<Block>,
    },
    Div {
        attr: PandocAttr,
        blocks: Vec<Block>,
    },
    FootnoteDefinition {
        label: String,
        blocks: Vec<Block>,
    },
    // inlines
    Emphasis {
        inlines: Vec<Inline>,
    },
    Strong {
        inlines: Vec<Inline>,
    },
    Underline {
        inlines: Vec<Inline>,
    },
    Strikethrough {
        inlines: Vec<Inline>,
    },
    Superscript {
        inlines: Vec<Inline>,
    },
    Subscript {
        inlines: Vec<Inline>,
    },
    SmallCaps {
        inlines: Vec<Inline>,
    },
    Quoted {
        kind: QuoteKind,
        inlines: Vec<Inline>,
    },
    Link {
        url: String,
        title: String,
        attr: PandocAttr,
        inlines: Vec<Inline>,
    },
    Image {
        url: String,
        title: String,
        attr: PandocAttr,
        inlines: Vec<Inline>,
    },
    Span {
        attr: PandocAttr,
        inlines: Vec<Inline>,
    },
    Ruby {
        inlines: Vec<Inline>,
    },
    RubyText {
        inlines: Vec<Inline>,
    },
    CiteCluster {
        citations: Vec<Citation>,
        fallback: Vec<Inline>,
    },
}

impl Frame {
    fn push_inline(&mut self, inline: Inline) {
        match self {
            Frame::Header { inlines, .. }
            | Frame::Para { inlines }
            | Frame::Plain { inlines }
            | Frame::DefinitionTerm { inlines }
            | Frame::Line { inlines }
            | Frame::Emphasis { inlines }
            | Frame::Strong { inlines }
            | Frame::Underline { inlines }
            | Frame::Strikethrough { inlines }
            | Frame::Superscript { inlines }
            | Frame::Subscript { inlines }
            | Frame::SmallCaps { inlines }
            | Frame::Quoted { inlines, .. }
            | Frame::Link { inlines, .. }
            | Frame::Image { inlines, .. }
            | Frame::Span { inlines, .. }
            | Frame::Ruby { inlines }
            | Frame::RubyText { inlines } => inlines.push(inline),
            Frame::Caption { inlines, .. } => inlines.push(inline),
            Frame::CiteCluster { fallback, .. } => fallback.push(inline),
            _ => {}
        }
    }

    fn push_block(&mut self, block: Block) {
        match self {
            Frame::Top { blocks }
            | Frame::BlockQuote { blocks }
            | Frame::Callout { blocks, .. }
            | Frame::ListItem { blocks }
            | Frame::DefinitionDef { blocks }
            | Frame::TableCell { blocks, .. }
            | Frame::Figure { blocks, .. }
            | Frame::Div { blocks, .. }
            | Frame::FootnoteDefinition { blocks, .. } => blocks.push(block),
            Frame::Caption { blocks, .. } => blocks.push(block),
            _ => {}
        }
    }
}

pub struct IrToPandoc<'r> {
    report: &'r Report,
    source: &'r str,
}

impl<'r> IrToPandoc<'r> {
    pub fn new(report: &'r Report, source: &'r str) -> Self {
        Self { report, source }
    }

    pub fn convert_events<'a, I>(
        &mut self,
        events: I,
        title: Option<&str>,
        lang: Option<&str>,
    ) -> Result<Pandoc>
    where
        I: IntoIterator<Item = std::result::Result<Event<'a>, StreamError>>,
    {
        let evs: Vec<Event<'a>> = events
            .into_iter()
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| Error::Read {
                source_name: self.source.to_string(),
                message: e.message,
            })?;

        // 1st pass: build footnote definition lookup table
        let mut footnote_defs: BTreeMap<String, Vec<Block>> = BTreeMap::new();
        let mut fn_stack: Vec<Frame> = Vec::new();
        let mut capturing_fn: Option<String> = None;

        for ev in &evs {
            match ev {
                Event::Start(Tag::FootnoteDefinition { label }) => {
                    capturing_fn = Some(label.to_string());
                    fn_stack.push(Frame::FootnoteDefinition {
                        label: label.to_string(),
                        blocks: Vec::new(),
                    });
                }
                Event::End(TagKind::FootnoteDefinition) => {
                    if let Some(Frame::FootnoteDefinition { label, blocks }) = fn_stack.pop() {
                        footnote_defs.insert(label, blocks);
                    }
                    capturing_fn = None;
                }
                _ if capturing_fn.is_some() => {
                    // process inside footnote definition
                    Self::process_event(
                        &mut fn_stack,
                        ev,
                        &footnote_defs,
                        self.report,
                        self.source,
                    );
                }
                _ => {}
            }
        }

        // 2nd pass: process main document blocks
        let mut stack: Vec<Frame> = vec![Frame::Top { blocks: Vec::new() }];
        let mut in_footnote_def = false;

        for ev in &evs {
            match ev {
                Event::Start(Tag::FootnoteDefinition { .. }) => {
                    in_footnote_def = true;
                }
                Event::End(TagKind::FootnoteDefinition) => {
                    in_footnote_def = false;
                }
                _ if in_footnote_def => {
                    // ignore: already captured in pass 1
                }
                _ => {
                    Self::process_event(&mut stack, ev, &footnote_defs, self.report, self.source);
                }
            }
        }

        let top_blocks = match stack.pop() {
            Some(Frame::Top { blocks }) => blocks,
            _ => Vec::new(),
        };

        let mut meta = BTreeMap::new();
        if let Some(t) = title {
            meta.insert(
                "title".to_string(),
                PandocMetaValue::MetaString(t.to_string()),
            );
        }
        if let Some(l) = lang {
            meta.insert(
                "lang".to_string(),
                PandocMetaValue::MetaString(l.to_string()),
            );
        }

        Ok(Pandoc {
            api_version: DEFAULT_API_VERSION.to_vec(),
            meta,
            blocks: top_blocks,
        })
    }

    fn process_event<'a>(
        stack: &mut Vec<Frame>,
        ev: &Event<'a>,
        footnote_defs: &BTreeMap<String, Vec<Block>>,
        report: &Report,
        source: &str,
    ) {
        match ev {
            Event::Start(tag) => match tag {
                Tag::Paragraph => stack.push(Frame::Para {
                    inlines: Vec::new(),
                }),
                Tag::Plain => stack.push(Frame::Plain {
                    inlines: Vec::new(),
                }),
                Tag::Heading { level, attr } => stack.push(Frame::Header {
                    level: *level,
                    attr: from_ir_attr(*attr),
                    inlines: Vec::new(),
                }),
                Tag::BlockQuote => stack.push(Frame::BlockQuote { blocks: Vec::new() }),
                Tag::Callout(kind) => {
                    report.info(
                        "lossy-ast",
                        source,
                        "mapping Tag::Callout to Pandoc Div with callout class",
                    );
                    stack.push(Frame::Callout {
                        kind: *kind,
                        blocks: Vec::new(),
                    });
                }
                Tag::CodeBlock { lang, attr } => stack.push(Frame::CodeBlock {
                    lang: lang.to_string(),
                    attr: from_ir_attr(*attr),
                    text: String::new(),
                }),
                Tag::List { start } => stack.push(Frame::List {
                    start: *start,
                    items: Vec::new(),
                }),
                Tag::ListItem { .. } => stack.push(Frame::ListItem { blocks: Vec::new() }),
                Tag::DefinitionList => stack.push(Frame::DefinitionList {
                    items: Vec::new(),
                    current_term: Vec::new(),
                    current_defs: Vec::new(),
                }),
                Tag::DefinitionTerm => stack.push(Frame::DefinitionTerm {
                    inlines: Vec::new(),
                }),
                Tag::DefinitionDef => stack.push(Frame::DefinitionDef { blocks: Vec::new() }),
                Tag::LineBlock => stack.push(Frame::LineBlock { lines: Vec::new() }),
                Tag::Line => stack.push(Frame::Line {
                    inlines: Vec::new(),
                }),
                Tag::Table { aligns, attr } => stack.push(Frame::Table {
                    attr: from_ir_attr(*attr),
                    aligns: aligns.to_vec(),
                    caption: (None, Vec::new()),
                    head: Vec::new(),
                    body_rows: Vec::new(),
                    foot: Vec::new(),
                    current_section: TableSection::Body,
                }),
                Tag::TableHead => {
                    if let Some(Frame::Table {
                        current_section, ..
                    }) = stack.last_mut()
                    {
                        *current_section = TableSection::Head;
                    }
                }
                Tag::TableBody => {
                    if let Some(Frame::Table {
                        current_section, ..
                    }) = stack.last_mut()
                    {
                        *current_section = TableSection::Body;
                    }
                }
                Tag::TableFoot => {
                    if let Some(Frame::Table {
                        current_section, ..
                    }) = stack.last_mut()
                    {
                        *current_section = TableSection::Foot;
                    }
                }
                Tag::TableRow => stack.push(Frame::TableRow { cells: Vec::new() }),
                Tag::TableCell {
                    align,
                    colspan,
                    rowspan,
                    header,
                } => stack.push(Frame::TableCell {
                    align: *align,
                    colspan: *colspan,
                    rowspan: *rowspan,
                    _header: *header,
                    blocks: Vec::new(),
                }),
                Tag::Caption => stack.push(Frame::Caption {
                    inlines: Vec::new(),
                    blocks: Vec::new(),
                }),
                Tag::Figure { attr } => stack.push(Frame::Figure {
                    attr: from_ir_attr(*attr),
                    caption: (None, Vec::new()),
                    blocks: Vec::new(),
                }),
                Tag::Div { attr } => stack.push(Frame::Div {
                    attr: from_ir_attr(*attr),
                    blocks: Vec::new(),
                }),
                Tag::FootnoteDefinition { label } => stack.push(Frame::FootnoteDefinition {
                    label: label.to_string(),
                    blocks: Vec::new(),
                }),
                Tag::Emphasis => stack.push(Frame::Emphasis {
                    inlines: Vec::new(),
                }),
                Tag::Strong => stack.push(Frame::Strong {
                    inlines: Vec::new(),
                }),
                Tag::Underline => stack.push(Frame::Underline {
                    inlines: Vec::new(),
                }),
                Tag::Strikethrough => stack.push(Frame::Strikethrough {
                    inlines: Vec::new(),
                }),
                Tag::Superscript => stack.push(Frame::Superscript {
                    inlines: Vec::new(),
                }),
                Tag::Subscript => stack.push(Frame::Subscript {
                    inlines: Vec::new(),
                }),
                Tag::SmallCaps => stack.push(Frame::SmallCaps {
                    inlines: Vec::new(),
                }),
                Tag::Quoted(kind) => stack.push(Frame::Quoted {
                    kind: *kind,
                    inlines: Vec::new(),
                }),
                Tag::Link { url, title, attr } => stack.push(Frame::Link {
                    url: url.to_string(),
                    title: title.to_string(),
                    attr: from_ir_attr(*attr),
                    inlines: Vec::new(),
                }),
                Tag::Image { url, title, attr } => stack.push(Frame::Image {
                    url: url.to_string(),
                    title: title.to_string(),
                    attr: from_ir_attr(*attr),
                    inlines: Vec::new(),
                }),
                Tag::Span { attr } => stack.push(Frame::Span {
                    attr: from_ir_attr(*attr),
                    inlines: Vec::new(),
                }),
                Tag::Ruby => stack.push(Frame::Ruby {
                    inlines: Vec::new(),
                }),
                Tag::RubyText => stack.push(Frame::RubyText {
                    inlines: Vec::new(),
                }),
                Tag::CiteCluster => stack.push(Frame::CiteCluster {
                    citations: Vec::new(),
                    fallback: Vec::new(),
                }),
            },
            Event::Atom(atom) => match atom {
                Atom::Text(s) => {
                    if let Some(top) = stack.last_mut() {
                        if let Frame::CodeBlock { text, .. } = top {
                            text.push_str(s);
                        } else {
                            for inline in tokenize_text(s) {
                                top.push_inline(inline);
                            }
                        }
                    }
                }
                Atom::Code { text, attr } => {
                    let inline = Inline::Code(from_ir_attr(*attr), text.to_string());
                    if let Some(top) = stack.last_mut() {
                        top.push_inline(inline);
                    }
                }
                Atom::SoftBreak => {
                    if let Some(top) = stack.last_mut() {
                        top.push_inline(Inline::SoftBreak);
                    }
                }
                Atom::HardBreak => {
                    if let Some(top) = stack.last_mut() {
                        top.push_inline(Inline::LineBreak);
                    }
                }
                Atom::Rule => {
                    if let Some(top) = stack.last_mut() {
                        top.push_block(Block::HorizontalRule);
                    }
                }
                Atom::Math {
                    display, source, ..
                } => {
                    let inline = Inline::Math(
                        if *display {
                            MathType::DisplayMath
                        } else {
                            MathType::InlineMath
                        },
                        source.to_string(),
                    );
                    if let Some(top) = stack.last_mut() {
                        top.push_inline(inline);
                    }
                }
                Atom::RawInline { format, text } => {
                    let inline = Inline::RawInline(format.to_string(), text.to_string());
                    if let Some(top) = stack.last_mut() {
                        top.push_inline(inline);
                    }
                }
                Atom::RawBlock { format, text } => {
                    let block = Block::RawBlock(format.to_string(), text.to_string());
                    if let Some(top) = stack.last_mut() {
                        top.push_block(block);
                    }
                }
                Atom::FootnoteReference(label) => {
                    let blocks = footnote_defs
                        .get(*label)
                        .cloned()
                        .unwrap_or_else(|| vec![Block::Para(vec![Inline::Str(label.to_string())])]);
                    let inline = Inline::Note(blocks);
                    if let Some(top) = stack.last_mut() {
                        top.push_inline(inline);
                    }
                }
                Atom::Citation(c) => {
                    let mode = match c.mode {
                        wdconv_ir::CitationMode::Normal => PandocCitationMode::NormalCitation,
                        wdconv_ir::CitationMode::SuppressAuthor => {
                            PandocCitationMode::SuppressAuthor
                        }
                        wdconv_ir::CitationMode::AuthorOnly => PandocCitationMode::AuthorInText,
                    };
                    let citation = Citation {
                        id: c.key.to_string(),
                        prefix: tokenize_text(c.prefix),
                        suffix: tokenize_text(c.suffix),
                        mode,
                        note_num: 1,
                        hash: 0,
                    };
                    if let Some(Frame::CiteCluster {
                        citations,
                        fallback,
                    }) = stack.last_mut()
                    {
                        citations.push(citation);
                        fallback.push(Inline::Str(format!("@{}", c.key)));
                    } else if let Some(top) = stack.last_mut() {
                        top.push_inline(Inline::Cite(
                            vec![citation],
                            vec![Inline::Str(format!("@{}", c.key))],
                        ));
                    }
                }
            },
            Event::End(kind) => {
                let frame = match stack.pop() {
                    Some(f) => f,
                    None => return,
                };
                match frame {
                    Frame::Header {
                        level,
                        attr,
                        inlines,
                    } => {
                        let block = Block::Header(level, attr, inlines);
                        if let Some(parent) = stack.last_mut() {
                            parent.push_block(block);
                        }
                    }
                    Frame::Para { inlines } => {
                        let block = Block::Para(inlines);
                        if let Some(parent) = stack.last_mut() {
                            parent.push_block(block);
                        }
                    }
                    Frame::Plain { inlines } => {
                        let block = Block::Plain(inlines);
                        if let Some(parent) = stack.last_mut() {
                            parent.push_block(block);
                        }
                    }
                    Frame::BlockQuote { blocks } => {
                        let block = Block::BlockQuote(blocks);
                        if let Some(parent) = stack.last_mut() {
                            parent.push_block(block);
                        }
                    }
                    Frame::Callout { kind, blocks } => {
                        let class_name = match kind {
                            CalloutKind::Note => "callout-note",
                            CalloutKind::Tip => "callout-tip",
                            CalloutKind::Important => "callout-important",
                            CalloutKind::Warning => "callout-warning",
                            CalloutKind::Caution => "callout-caution",
                        };
                        let attr = (String::new(), vec![class_name.to_string()], Vec::new());
                        let block = Block::Div(attr, blocks);
                        if let Some(parent) = stack.last_mut() {
                            parent.push_block(block);
                        }
                    }
                    Frame::CodeBlock {
                        lang,
                        mut attr,
                        text,
                    } => {
                        if !lang.is_empty() && !attr.1.iter().any(|c| c == &lang) {
                            attr.1.insert(0, lang);
                        }
                        let block = Block::CodeBlock(attr, text);
                        if let Some(parent) = stack.last_mut() {
                            parent.push_block(block);
                        }
                    }
                    Frame::List { start, items } => {
                        let block = match start {
                            Some(s) => Block::OrderedList(
                                (s as i32, ListNumberStyle::Decimal, ListNumberDelim::Period),
                                items,
                            ),
                            None => Block::BulletList(items),
                        };
                        if let Some(parent) = stack.last_mut() {
                            parent.push_block(block);
                        }
                    }
                    Frame::ListItem { blocks } => {
                        if let Some(Frame::List { items, .. }) = stack.last_mut() {
                            items.push(blocks);
                        }
                    }
                    Frame::DefinitionList {
                        mut items,
                        current_term,
                        current_defs,
                    } => {
                        if !current_term.is_empty() {
                            items.push((current_term, current_defs));
                        }
                        let block = Block::DefinitionList(items);
                        if let Some(parent) = stack.last_mut() {
                            parent.push_block(block);
                        }
                    }
                    Frame::DefinitionTerm { inlines } => {
                        if let Some(Frame::DefinitionList {
                            items,
                            current_term,
                            current_defs,
                        }) = stack.last_mut()
                        {
                            if !current_term.is_empty() {
                                items.push((
                                    std::mem::take(current_term),
                                    std::mem::take(current_defs),
                                ));
                            }
                            *current_term = inlines;
                        }
                    }
                    Frame::DefinitionDef { blocks } => {
                        if let Some(Frame::DefinitionList { current_defs, .. }) = stack.last_mut() {
                            current_defs.push(blocks);
                        }
                    }
                    Frame::LineBlock { lines } => {
                        let block = Block::LineBlock(lines);
                        if let Some(parent) = stack.last_mut() {
                            parent.push_block(block);
                        }
                    }
                    Frame::Line { inlines } => {
                        if let Some(Frame::LineBlock { lines }) = stack.last_mut() {
                            lines.push(inlines);
                        }
                    }
                    Frame::Table {
                        attr,
                        aligns,
                        caption,
                        head,
                        body_rows,
                        foot,
                        ..
                    } => {
                        let colspecs: Vec<ColSpec> = aligns
                            .iter()
                            .map(|a| {
                                let align = match a {
                                    Align::Left => Alignment::AlignLeft,
                                    Align::Right => Alignment::AlignRight,
                                    Align::Center => Alignment::AlignCenter,
                                    Align::Default => Alignment::AlignDefault,
                                };
                                (align, ColWidth::ColWidthDefault)
                            })
                            .collect();

                        let head_table: TableHead = ((String::new(), Vec::new(), Vec::new()), head);
                        let foot_table: TableFoot = ((String::new(), Vec::new(), Vec::new()), foot);
                        let bodies: Vec<TableBody> = vec![(
                            (String::new(), Vec::new(), Vec::new()),
                            0,
                            Vec::new(),
                            body_rows,
                        )];

                        let block = Block::Table(
                            attr,
                            caption,
                            colspecs,
                            head_table,
                            bodies,
                            Box::new(foot_table),
                        );
                        if let Some(parent) = stack.last_mut() {
                            parent.push_block(block);
                        }
                    }
                    Frame::TableRow { cells } => {
                        let row: Row = ((String::new(), Vec::new(), Vec::new()), cells);
                        if let Some(Frame::Table {
                            head,
                            body_rows,
                            foot,
                            current_section,
                            ..
                        }) = stack.last_mut()
                        {
                            match current_section {
                                TableSection::Head => head.push(row),
                                TableSection::Body => body_rows.push(row),
                                TableSection::Foot => foot.push(row),
                            }
                        }
                    }
                    Frame::TableCell {
                        align,
                        colspan,
                        rowspan,
                        blocks,
                        ..
                    } => {
                        let cell_align = match align {
                            Align::Left => Alignment::AlignLeft,
                            Align::Right => Alignment::AlignRight,
                            Align::Center => Alignment::AlignCenter,
                            Align::Default => Alignment::AlignDefault,
                        };
                        let cell: Cell = (
                            (String::new(), Vec::new(), Vec::new()),
                            cell_align,
                            rowspan as i32,
                            colspan as i32,
                            blocks,
                        );
                        if let Some(Frame::TableRow { cells }) = stack.last_mut() {
                            cells.push(cell);
                        }
                    }
                    Frame::Caption { inlines, blocks } => {
                        let cap = (
                            if inlines.is_empty() {
                                None
                            } else {
                                Some(inlines)
                            },
                            blocks,
                        );
                        if let Some(Frame::Table { caption, .. }) = stack.last_mut() {
                            *caption = cap;
                        } else if let Some(Frame::Figure { caption, .. }) = stack.last_mut() {
                            *caption = cap;
                        }
                    }
                    Frame::Figure {
                        attr,
                        caption,
                        blocks,
                    } => {
                        let block = Block::Figure(attr, caption, blocks);
                        if let Some(parent) = stack.last_mut() {
                            parent.push_block(block);
                        }
                    }
                    Frame::Div { attr, blocks } => {
                        let block = Block::Div(attr, blocks);
                        if let Some(parent) = stack.last_mut() {
                            parent.push_block(block);
                        }
                    }
                    Frame::FootnoteDefinition { .. } => {}
                    Frame::Emphasis { inlines } => {
                        let inline = Inline::Emph(inlines);
                        if let Some(parent) = stack.last_mut() {
                            parent.push_inline(inline);
                        }
                    }
                    Frame::Strong { inlines } => {
                        let inline = Inline::Strong(inlines);
                        if let Some(parent) = stack.last_mut() {
                            parent.push_inline(inline);
                        }
                    }
                    Frame::Underline { inlines } => {
                        let inline = Inline::Underline(inlines);
                        if let Some(parent) = stack.last_mut() {
                            parent.push_inline(inline);
                        }
                    }
                    Frame::Strikethrough { inlines } => {
                        let inline = Inline::Strikeout(inlines);
                        if let Some(parent) = stack.last_mut() {
                            parent.push_inline(inline);
                        }
                    }
                    Frame::Superscript { inlines } => {
                        let inline = Inline::Superscript(inlines);
                        if let Some(parent) = stack.last_mut() {
                            parent.push_inline(inline);
                        }
                    }
                    Frame::Subscript { inlines } => {
                        let inline = Inline::Subscript(inlines);
                        if let Some(parent) = stack.last_mut() {
                            parent.push_inline(inline);
                        }
                    }
                    Frame::SmallCaps { inlines } => {
                        let inline = Inline::SmallCaps(inlines);
                        if let Some(parent) = stack.last_mut() {
                            parent.push_inline(inline);
                        }
                    }
                    Frame::Quoted { kind, inlines } => {
                        let qtype = match kind {
                            QuoteKind::Double => QuoteType::DoubleQuote,
                            QuoteKind::Single => QuoteType::SingleQuote,
                        };
                        let inline = Inline::Quoted(qtype, inlines);
                        if let Some(parent) = stack.last_mut() {
                            parent.push_inline(inline);
                        }
                    }
                    Frame::Link {
                        url,
                        title,
                        attr,
                        inlines,
                    } => {
                        let inline = Inline::Link(attr, inlines, (url, title));
                        if let Some(parent) = stack.last_mut() {
                            parent.push_inline(inline);
                        }
                    }
                    Frame::Image {
                        url,
                        title,
                        attr,
                        inlines,
                    } => {
                        let inline = Inline::Image(attr, inlines, (url, title));
                        if let Some(parent) = stack.last_mut() {
                            parent.push_inline(inline);
                        }
                    }
                    Frame::Span { attr, inlines } => {
                        let inline = Inline::Span(attr, inlines);
                        if let Some(parent) = stack.last_mut() {
                            parent.push_inline(inline);
                        }
                    }
                    Frame::Ruby { inlines } | Frame::RubyText { inlines } => {
                        report.info(
                            "lossy-ast",
                            source,
                            "mapping Tag::Ruby to Pandoc Span with ruby class",
                        );
                        let attr = (String::new(), vec!["ruby".to_string()], Vec::new());
                        let inline = Inline::Span(attr, inlines);
                        if let Some(parent) = stack.last_mut() {
                            parent.push_inline(inline);
                        }
                    }
                    Frame::CiteCluster {
                        citations,
                        fallback,
                    } => {
                        let inline = Inline::Cite(citations, fallback);
                        if let Some(parent) = stack.last_mut() {
                            parent.push_inline(inline);
                        }
                    }
                    Frame::Top { blocks } => {
                        // should not happen during Tag End
                        stack.push(Frame::Top { blocks });
                    }
                }
                let _ = kind;
            }
        }
    }
}
