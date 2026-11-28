//! Target-agnostic `#![no_std]` SDK and binary ABI layout for `wdconv` WASM filters (M19).

#![no_std]

extern crate alloc;

pub mod codec;

use alloc::string::String;
use alloc::vec::Vec;

/// Current binary ABI version shared between `wdconv-wasm` host and guest filters.
pub const ABI_VERSION: u32 = 1;

/// Maximum nesting depth permitted by the binary ABI codec.
pub const MAX_ABI_DEPTH: usize = 256;

/// Contract check exported by guest filters and verified by the host on module load.
pub const fn wdconv_abi_version() -> u32 {
    ABI_VERSION
}

/// Binary ABI decoding/encoding error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AbiError {
    InvalidMagic,
    UnsupportedVersion(u32),
    UnexpectedEof,
    InvalidTag(u8),
    InvalidUtf8,
    MaxDepthExceeded(usize),
    TrailingBytes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AbiAlign {
    #[default]
    Default,
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbiMathNotation {
    Latex,
    Typst,
    AsciiMath,
    MathMl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbiQuoteKind {
    Single,
    Double,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbiCalloutKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbiCitationMode {
    Normal,
    SuppressAuthor,
    AuthorOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AbiAttr {
    pub id: String,
    pub classes: Vec<String>,
    pub kvs: Vec<(String, String)>,
}

impl AbiAttr {
    pub fn is_empty(&self) -> bool {
        self.id.is_empty() && self.classes.is_empty() && self.kvs.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AbiCitationData {
    pub key: String,
    pub prefix: String,
    pub suffix: String,
    pub locator: String,
    pub mode: AbiCitationMode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AbiTag {
    Paragraph,
    Plain,
    Heading {
        level: u8,
        attr: Option<AbiAttr>,
    },
    BlockQuote,
    Callout(AbiCalloutKind),
    CodeBlock {
        lang: String,
        attr: Option<AbiAttr>,
    },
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
    Table {
        aligns: Vec<AbiAlign>,
        attr: Option<AbiAttr>,
    },
    TableHead,
    TableBody,
    TableFoot,
    TableRow,
    TableCell {
        align: AbiAlign,
        colspan: u32,
        rowspan: u32,
        header: bool,
    },
    Caption,
    Div {
        attr: Option<AbiAttr>,
    },
    Figure {
        attr: Option<AbiAttr>,
    },
    FootnoteDefinition {
        label: String,
    },
    Emphasis,
    Strong,
    Strikethrough,
    Superscript,
    Subscript,
    Underline,
    SmallCaps,
    Link {
        url: String,
        title: String,
        attr: Option<AbiAttr>,
    },
    Image {
        url: String,
        title: String,
        attr: Option<AbiAttr>,
    },
    Span {
        attr: Option<AbiAttr>,
    },
    Quoted(AbiQuoteKind),
    Ruby,
    RubyText,
    CiteCluster,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AbiAtom {
    Text(String),
    Code {
        text: String,
        attr: Option<AbiAttr>,
    },
    SoftBreak,
    HardBreak,
    Rule,
    Math {
        notation: AbiMathNotation,
        display: bool,
        source: String,
    },
    RawInline {
        format: String,
        text: String,
    },
    RawBlock {
        format: String,
        text: String,
    },
    FootnoteReference(String),
    Citation(AbiCitationData),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AbiItem {
    Tag(AbiTag),
    Atom(AbiAtom),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AbiNode {
    pub item: AbiItem,
    pub children: Vec<AbiNode>,
}

/// Trait implemented by WASM filter guests.
pub trait WasmFilter {
    fn filter_document(&mut self, nodes: Vec<AbiNode>) -> Vec<AbiNode>;
}

/// Decode an ABI payload, run `filter`, and encode the transformed nodes.
pub fn run_filter<F: WasmFilter>(filter: &mut F, input: &[u8]) -> Result<Vec<u8>, AbiError> {
    let nodes = codec::decode_nodes(input)?;
    let out = filter.filter_document(nodes);
    Ok(codec::encode_nodes(&out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    struct UpperFilter;

    impl WasmFilter for UpperFilter {
        fn filter_document(&mut self, mut nodes: Vec<AbiNode>) -> Vec<AbiNode> {
            for node in &mut nodes {
                if let AbiItem::Atom(AbiAtom::Text(ref mut s)) = node.item {
                    *s = s.to_uppercase();
                }
                let kids = core::mem::take(&mut node.children);
                node.children = self.filter_document(kids);
            }
            nodes
        }
    }

    #[test]
    fn abi_version_is_one() {
        assert_eq!(wdconv_abi_version(), 1);
    }

    #[test]
    fn round_trip_encode_decode_and_filter() {
        let nodes = vec![AbiNode {
            item: AbiItem::Tag(AbiTag::Paragraph),
            children: vec![AbiNode {
                item: AbiItem::Atom(AbiAtom::Text(String::from("hello wasm"))),
                children: vec![],
            }],
        }];
        let encoded = codec::encode_nodes(&nodes);
        let mut f = UpperFilter;
        let filtered_bytes = run_filter(&mut f, &encoded).unwrap();
        let decoded = codec::decode_nodes(&filtered_bytes).unwrap();
        assert_eq!(
            decoded[0].children[0].item,
            AbiItem::Atom(AbiAtom::Text(String::from("HELLO WASM")))
        );
    }
}
