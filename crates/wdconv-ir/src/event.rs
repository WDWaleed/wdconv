use bumpalo::Bump;

/// Optional attribute block. `None` is the (cheap, common) empty case.
pub type Attr<'a> = Option<&'a AttrData<'a>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttrData<'a> {
    pub id: &'a str,
    pub classes: &'a [&'a str],
    pub kvs: &'a [(&'a str, &'a str)],
}

/// Allocate an attribute block in the arena; returns `None` if it would be empty.
pub fn make_attr<'a>(
    arena: &'a Bump,
    id: &str,
    classes: &[&str],
    kvs: &[(&str, &str)],
) -> Attr<'a> {
    if id.is_empty() && classes.is_empty() && kvs.is_empty() {
        return None;
    }
    let classes: Vec<&'a str> = classes.iter().map(|c| &*arena.alloc_str(c)).collect();
    let kvs: Vec<(&'a str, &'a str)> = kvs
        .iter()
        .map(|(k, v)| (&*arena.alloc_str(k), &*arena.alloc_str(v)))
        .collect();
    Some(arena.alloc(AttrData {
        id: arena.alloc_str(id),
        classes: arena.alloc_slice_copy(&classes),
        kvs: arena.alloc_slice_copy(&kvs),
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Default,
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MathNotation {
    Latex,
    Typst,
    AsciiMath,
    MathMl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuoteKind {
    Single,
    Double,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalloutKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CitationMode {
    Normal,
    SuppressAuthor,
    AuthorOnly,
}

/// One cited key inside a [`Tag::CiteCluster`] (S-07: clusters, not single items).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CitationData<'a> {
    pub key: &'a str,
    pub prefix: &'a str,
    pub suffix: &'a str,
    pub locator: &'a str,
    pub mode: CitationMode,
}

/// Container tags (block and inline). `Plain` vs `Paragraph` encodes list tightness, as in Pandoc.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tag<'a> {
    // ---- blocks
    Paragraph,
    Plain,
    Heading {
        level: u8,
        attr: Attr<'a>,
    },
    BlockQuote,
    Callout(CalloutKind),
    CodeBlock {
        lang: &'a str,
        attr: Attr<'a>,
    },
    /// `start: None` = bullet list.
    List {
        start: Option<u32>,
    },
    ListItem {
        checked: Option<bool>,
    },
    DefinitionList,
    DefinitionTerm,
    DefinitionDef,
    LineBlock,
    Line,
    /// Tables may have several head rows (S-06): head/body/foot are containers of rows.
    Table {
        aligns: &'a [Align],
        attr: Attr<'a>,
    },
    TableHead,
    TableBody,
    TableFoot,
    TableRow,
    TableCell {
        align: Align,
        colspan: u32,
        rowspan: u32,
        header: bool,
    },
    Caption,
    Div {
        attr: Attr<'a>,
    },
    Figure {
        attr: Attr<'a>,
    },
    /// Footnote *body* (S-07): references point at it by label.
    FootnoteDefinition {
        label: &'a str,
    },
    // ---- inlines
    Emphasis,
    Strong,
    Strikethrough,
    Superscript,
    Subscript,
    Underline,
    SmallCaps,
    Link {
        url: &'a str,
        title: &'a str,
        attr: Attr<'a>,
    },
    Image {
        url: &'a str,
        title: &'a str,
        attr: Attr<'a>,
    },
    Span {
        attr: Attr<'a>,
    },
    Quoted(QuoteKind),
    Ruby,
    RubyText,
    CiteCluster,
}

/// Payload-free discriminant used by `Event::End` so mismatched nesting is detectable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagKind {
    Paragraph,
    Plain,
    Heading,
    BlockQuote,
    Callout,
    CodeBlock,
    List,
    ListItem,
    DefinitionList,
    DefinitionTerm,
    DefinitionDef,
    LineBlock,
    Line,
    Table,
    TableHead,
    TableBody,
    TableFoot,
    TableRow,
    TableCell,
    Caption,
    Div,
    Figure,
    FootnoteDefinition,
    Emphasis,
    Strong,
    Strikethrough,
    Superscript,
    Subscript,
    Underline,
    SmallCaps,
    Link,
    Image,
    Span,
    Quoted,
    Ruby,
    RubyText,
    CiteCluster,
}

impl Tag<'_> {
    pub fn kind(&self) -> TagKind {
        match self {
            Tag::Paragraph => TagKind::Paragraph,
            Tag::Plain => TagKind::Plain,
            Tag::Heading { .. } => TagKind::Heading,
            Tag::BlockQuote => TagKind::BlockQuote,
            Tag::Callout(_) => TagKind::Callout,
            Tag::CodeBlock { .. } => TagKind::CodeBlock,
            Tag::List { .. } => TagKind::List,
            Tag::ListItem { .. } => TagKind::ListItem,
            Tag::DefinitionList => TagKind::DefinitionList,
            Tag::DefinitionTerm => TagKind::DefinitionTerm,
            Tag::DefinitionDef => TagKind::DefinitionDef,
            Tag::LineBlock => TagKind::LineBlock,
            Tag::Line => TagKind::Line,
            Tag::Table { .. } => TagKind::Table,
            Tag::TableHead => TagKind::TableHead,
            Tag::TableBody => TagKind::TableBody,
            Tag::TableFoot => TagKind::TableFoot,
            Tag::TableRow => TagKind::TableRow,
            Tag::TableCell { .. } => TagKind::TableCell,
            Tag::Caption => TagKind::Caption,
            Tag::Div { .. } => TagKind::Div,
            Tag::Figure { .. } => TagKind::Figure,
            Tag::FootnoteDefinition { .. } => TagKind::FootnoteDefinition,
            Tag::Emphasis => TagKind::Emphasis,
            Tag::Strong => TagKind::Strong,
            Tag::Strikethrough => TagKind::Strikethrough,
            Tag::Superscript => TagKind::Superscript,
            Tag::Subscript => TagKind::Subscript,
            Tag::Underline => TagKind::Underline,
            Tag::SmallCaps => TagKind::SmallCaps,
            Tag::Link { .. } => TagKind::Link,
            Tag::Image { .. } => TagKind::Image,
            Tag::Span { .. } => TagKind::Span,
            Tag::Quoted(_) => TagKind::Quoted,
            Tag::Ruby => TagKind::Ruby,
            Tag::RubyText => TagKind::RubyText,
            Tag::CiteCluster => TagKind::CiteCluster,
        }
    }

    pub fn is_block(&self) -> bool {
        matches!(
            self.kind(),
            TagKind::Paragraph
                | TagKind::Plain
                | TagKind::Heading
                | TagKind::BlockQuote
                | TagKind::Callout
                | TagKind::CodeBlock
                | TagKind::List
                | TagKind::ListItem
                | TagKind::DefinitionList
                | TagKind::DefinitionTerm
                | TagKind::DefinitionDef
                | TagKind::LineBlock
                | TagKind::Table
                | TagKind::Caption
                | TagKind::Div
                | TagKind::Figure
                | TagKind::FootnoteDefinition
        )
    }
}

/// Leaf nodes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Atom<'a> {
    Text(&'a str),
    Code {
        text: &'a str,
        attr: Attr<'a>,
    },
    SoftBreak,
    HardBreak,
    Rule,
    Math {
        notation: MathNotation,
        display: bool,
        source: &'a str,
    },
    /// `format` is a run-time string (S-07), so Lua/WASM filters can create any format name.
    RawInline {
        format: &'a str,
        text: &'a str,
    },
    RawBlock {
        format: &'a str,
        text: &'a str,
    },
    FootnoteReference(&'a str),
    Citation(&'a CitationData<'a>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event<'a> {
    Start(Tag<'a>),
    End(TagKind),
    Atom(Atom<'a>),
}

/// Error raised while *producing* a stream (readers) or *consuming* it (tree builder).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamError {
    pub message: String,
}

impl StreamError {
    pub fn new(message: impl Into<String>) -> Self {
        StreamError {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for StreamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for StreamError {}

/// Fallible stream (S-10): errors are in-band, so a malformed document can never be silently truncated.
pub type EventStream<'a> = Box<dyn Iterator<Item = Result<Event<'a>, StreamError>> + 'a>;

/// Chapter-level metadata discovered by a reader before any event is consumed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChapterMeta {
    pub title: Option<String>,
    pub language: Option<String>,
}

pub struct ReadOutput<'a> {
    pub meta: ChapterMeta,
    pub events: EventStream<'a>,
}
