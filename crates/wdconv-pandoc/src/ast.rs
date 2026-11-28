//! Pandoc AST definitions compatible with `pandoc-types` 1.23+.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const DEFAULT_API_VERSION: [u32; 3] = [1, 23, 1];

/// The root Pandoc document AST.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pandoc {
    #[serde(rename = "pandoc-api-version")]
    pub api_version: Vec<u32>,
    pub meta: BTreeMap<String, PandocMetaValue>,
    pub blocks: Vec<Block>,
}

impl Default for Pandoc {
    fn default() -> Self {
        Self {
            api_version: DEFAULT_API_VERSION.to_vec(),
            meta: BTreeMap::new(),
            blocks: Vec::new(),
        }
    }
}

/// Pandoc document metadata value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", content = "c")]
pub enum PandocMetaValue {
    MetaMap(BTreeMap<String, PandocMetaValue>),
    MetaList(Vec<PandocMetaValue>),
    MetaBool(bool),
    MetaString(String),
    MetaInlines(Vec<Inline>),
    MetaBlocks(Vec<Block>),
}

/// Attributes: (id, classes, key-value pairs).
pub type PandocAttr = (String, Vec<String>, Vec<(String, String)>);

/// Target: (url, title).
pub type Target = (String, String);

/// Format string (e.g. "html", "latex").
pub type Format = String;

/// Pandoc block elements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", content = "c")]
pub enum Block {
    Plain(Vec<Inline>),
    Para(Vec<Inline>),
    LineBlock(Vec<Vec<Inline>>),
    CodeBlock(PandocAttr, String),
    RawBlock(Format, String),
    BlockQuote(Vec<Block>),
    OrderedList(ListAttributes, Vec<Vec<Block>>),
    BulletList(Vec<Vec<Block>>),
    DefinitionList(Vec<(Vec<Inline>, Vec<Vec<Block>>)>),
    Header(u8, PandocAttr, Vec<Inline>),
    HorizontalRule,
    Table(
        PandocAttr,
        Caption,
        Vec<ColSpec>,
        TableHead,
        Vec<TableBody>,
        Box<TableFoot>,
    ),
    Figure(PandocAttr, Caption, Vec<Block>),
    Div(PandocAttr, Vec<Block>),
}

/// Pandoc inline elements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", content = "c")]
pub enum Inline {
    Str(String),
    Emph(Vec<Inline>),
    Underline(Vec<Inline>),
    Strong(Vec<Inline>),
    Strikeout(Vec<Inline>),
    Superscript(Vec<Inline>),
    Subscript(Vec<Inline>),
    SmallCaps(Vec<Inline>),
    Quoted(QuoteType, Vec<Inline>),
    Cite(Vec<Citation>, Vec<Inline>),
    Code(PandocAttr, String),
    Space,
    SoftBreak,
    LineBreak,
    Math(MathType, String),
    RawInline(Format, String),
    Link(PandocAttr, Vec<Inline>, Target),
    Image(PandocAttr, Vec<Inline>, Target),
    Note(Vec<Block>),
    Span(PandocAttr, Vec<Inline>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum QuoteType {
    SingleQuote,
    DoubleQuote,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum MathType {
    DisplayMath,
    InlineMath,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Citation {
    #[serde(rename = "citationId")]
    pub id: String,
    #[serde(rename = "citationPrefix")]
    pub prefix: Vec<Inline>,
    #[serde(rename = "citationSuffix")]
    pub suffix: Vec<Inline>,
    #[serde(rename = "citationMode")]
    pub mode: PandocCitationMode,
    #[serde(rename = "citationNoteNum")]
    pub note_num: i32,
    #[serde(rename = "citationHash")]
    pub hash: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum PandocCitationMode {
    AuthorInText,
    NormalCitation,
    SuppressAuthor,
}

pub type ListAttributes = (i32, ListNumberStyle, ListNumberDelim);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum ListNumberStyle {
    DefaultStyle,
    Example,
    Decimal,
    LowerRoman,
    UpperRoman,
    LowerAlpha,
    UpperAlpha,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum ListNumberDelim {
    DefaultDelim,
    Period,
    OneParen,
    TwoParens,
}

pub type Caption = (Option<Vec<Inline>>, Vec<Block>);
pub type ColSpec = (Alignment, ColWidth);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum Alignment {
    AlignLeft,
    AlignRight,
    AlignCenter,
    AlignDefault,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", content = "c")]
pub enum ColWidth {
    ColWidth(f64),
    ColWidthDefault,
}

pub type TableHead = (PandocAttr, Vec<Row>);
pub type TableFoot = (PandocAttr, Vec<Row>);
pub type TableBody = (PandocAttr, i32, Vec<Row>, Vec<Row>);
pub type Row = (PandocAttr, Vec<Cell>);
pub type Cell = (PandocAttr, Alignment, i32, i32, Vec<Block>);
