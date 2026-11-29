//! Deterministic little-endian binary codec for [`AbiNode`] trees.

use alloc::string::String;
use alloc::vec::Vec;

use crate::{
    ABI_VERSION, AbiAlign, AbiAtom, AbiAttr, AbiCalloutKind, AbiCitationData, AbiCitationMode,
    AbiError, AbiItem, AbiMathNotation, AbiNode, AbiQuoteKind, AbiTag, MAX_ABI_DEPTH,
};

const MAGIC: &[u8; 4] = b"WDF1";

pub fn encode_nodes(nodes: &[AbiNode]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(256);
    buf.extend_from_slice(MAGIC);
    buf.extend_from_slice(&ABI_VERSION.to_le_bytes());
    encode_node_list(nodes, &mut buf);
    buf
}

pub fn decode_nodes(input: &[u8]) -> Result<Vec<AbiNode>, AbiError> {
    let mut r = Reader {
        data: input,
        pos: 0,
    };
    let magic = r.read_bytes(4)?;
    if magic != MAGIC {
        return Err(AbiError::InvalidMagic);
    }
    let ver = r.read_u32()?;
    if ver != ABI_VERSION {
        return Err(AbiError::UnsupportedVersion(ver));
    }
    let nodes = decode_node_list(&mut r, 0)?;
    if r.pos != r.data.len() {
        return Err(AbiError::TrailingBytes);
    }
    Ok(nodes)
}

fn encode_node_list(nodes: &[AbiNode], buf: &mut Vec<u8>) {
    encode_u32(nodes.len() as u32, buf);
    for node in nodes {
        encode_node(node, buf);
    }
}

fn decode_node_list(r: &mut Reader<'_>, depth: usize) -> Result<Vec<AbiNode>, AbiError> {
    if depth >= MAX_ABI_DEPTH {
        return Err(AbiError::MaxDepthExceeded(depth));
    }
    let count = r.read_u32()? as usize;
    let mut out = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        out.push(decode_node(r, depth + 1)?);
    }
    Ok(out)
}

fn encode_node(node: &AbiNode, buf: &mut Vec<u8>) {
    match &node.item {
        AbiItem::Tag(tag) => {
            buf.push(0);
            encode_tag(tag, buf);
        }
        AbiItem::Atom(atom) => {
            buf.push(1);
            encode_atom(atom, buf);
        }
    }
    encode_node_list(&node.children, buf);
}

fn decode_node(r: &mut Reader<'_>, depth: usize) -> Result<AbiNode, AbiError> {
    let kind = r.read_u8()?;
    let item = match kind {
        0 => AbiItem::Tag(decode_tag(r)?),
        1 => AbiItem::Atom(decode_atom(r)?),
        other => return Err(AbiError::InvalidTag(other)),
    };
    let children = decode_node_list(r, depth)?;
    Ok(AbiNode { item, children })
}

fn encode_u32(v: u32, buf: &mut Vec<u8>) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn encode_str(s: &str, buf: &mut Vec<u8>) {
    encode_u32(s.len() as u32, buf);
    buf.extend_from_slice(s.as_bytes());
}

fn encode_opt_attr(attr: &Option<AbiAttr>, buf: &mut Vec<u8>) {
    match attr {
        None => buf.push(0),
        Some(a) => {
            buf.push(1);
            encode_str(&a.id, buf);
            encode_u32(a.classes.len() as u32, buf);
            for c in &a.classes {
                encode_str(c, buf);
            }
            encode_u32(a.kvs.len() as u32, buf);
            for (k, v) in &a.kvs {
                encode_str(k, buf);
                encode_str(v, buf);
            }
        }
    }
}

fn decode_opt_attr(r: &mut Reader<'_>) -> Result<Option<AbiAttr>, AbiError> {
    match r.read_u8()? {
        0 => Ok(None),
        1 => {
            let id = r.read_str()?;
            let cc = r.read_u32()? as usize;
            let mut classes = Vec::with_capacity(cc.min(256));
            for _ in 0..cc {
                classes.push(r.read_str()?);
            }
            let kc = r.read_u32()? as usize;
            let mut kvs = Vec::with_capacity(kc.min(256));
            for _ in 0..kc {
                kvs.push((r.read_str()?, r.read_str()?));
            }
            Ok(Some(AbiAttr { id, classes, kvs }))
        }
        other => Err(AbiError::InvalidTag(other)),
    }
}

fn encode_align(a: AbiAlign) -> u8 {
    match a {
        AbiAlign::Default => 0,
        AbiAlign::Left => 1,
        AbiAlign::Center => 2,
        AbiAlign::Right => 3,
    }
}

fn decode_align(b: u8) -> Result<AbiAlign, AbiError> {
    match b {
        0 => Ok(AbiAlign::Default),
        1 => Ok(AbiAlign::Left),
        2 => Ok(AbiAlign::Center),
        3 => Ok(AbiAlign::Right),
        other => Err(AbiError::InvalidTag(other)),
    }
}

fn encode_tag(tag: &AbiTag, buf: &mut Vec<u8>) {
    match tag {
        AbiTag::Paragraph => buf.push(1),
        AbiTag::Plain => buf.push(2),
        AbiTag::Heading { level, attr } => {
            buf.push(3);
            buf.push(*level);
            encode_opt_attr(attr, buf);
        }
        AbiTag::BlockQuote => buf.push(4),
        AbiTag::Callout(c) => {
            buf.push(5);
            buf.push(match c {
                AbiCalloutKind::Note => 0,
                AbiCalloutKind::Tip => 1,
                AbiCalloutKind::Important => 2,
                AbiCalloutKind::Warning => 3,
                AbiCalloutKind::Caution => 4,
            });
        }
        AbiTag::CodeBlock { lang, attr } => {
            buf.push(6);
            encode_str(lang, buf);
            encode_opt_attr(attr, buf);
        }
        AbiTag::List { start } => {
            buf.push(7);
            match start {
                None => buf.push(0),
                Some(s) => {
                    buf.push(1);
                    encode_u32(*s, buf);
                }
            }
        }
        AbiTag::ListItem { checked } => {
            buf.push(8);
            buf.push(match checked {
                None => 0,
                Some(false) => 1,
                Some(true) => 2,
            });
        }
        AbiTag::DefinitionList => buf.push(9),
        AbiTag::DefinitionTerm => buf.push(10),
        AbiTag::DefinitionDef => buf.push(11),
        AbiTag::LineBlock => buf.push(12),
        AbiTag::Line => buf.push(13),
        AbiTag::Table { aligns, attr } => {
            buf.push(14);
            encode_u32(aligns.len() as u32, buf);
            for a in aligns {
                buf.push(encode_align(*a));
            }
            encode_opt_attr(attr, buf);
        }
        AbiTag::TableHead => buf.push(15),
        AbiTag::TableBody => buf.push(16),
        AbiTag::TableFoot => buf.push(17),
        AbiTag::TableRow => buf.push(18),
        AbiTag::TableCell {
            align,
            colspan,
            rowspan,
            header,
        } => {
            buf.push(19);
            buf.push(encode_align(*align));
            encode_u32(*colspan, buf);
            encode_u32(*rowspan, buf);
            buf.push(u8::from(*header));
        }
        AbiTag::Caption => buf.push(20),
        AbiTag::Div { attr } => {
            buf.push(21);
            encode_opt_attr(attr, buf);
        }
        AbiTag::Figure { attr } => {
            buf.push(22);
            encode_opt_attr(attr, buf);
        }
        AbiTag::FootnoteDefinition { label } => {
            buf.push(23);
            encode_str(label, buf);
        }
        AbiTag::Emphasis => buf.push(24),
        AbiTag::Strong => buf.push(25),
        AbiTag::Strikethrough => buf.push(26),
        AbiTag::Superscript => buf.push(27),
        AbiTag::Subscript => buf.push(28),
        AbiTag::Underline => buf.push(29),
        AbiTag::SmallCaps => buf.push(30),
        AbiTag::Link { url, title, attr } => {
            buf.push(31);
            encode_str(url, buf);
            encode_str(title, buf);
            encode_opt_attr(attr, buf);
        }
        AbiTag::Image { url, title, attr } => {
            buf.push(32);
            encode_str(url, buf);
            encode_str(title, buf);
            encode_opt_attr(attr, buf);
        }
        AbiTag::Span { attr } => {
            buf.push(33);
            encode_opt_attr(attr, buf);
        }
        AbiTag::Quoted(q) => {
            buf.push(34);
            buf.push(match q {
                AbiQuoteKind::Single => 0,
                AbiQuoteKind::Double => 1,
            });
        }
        AbiTag::Ruby => buf.push(35),
        AbiTag::RubyText => buf.push(36),
        AbiTag::CiteCluster => buf.push(37),
    }
}

fn decode_tag(r: &mut Reader<'_>) -> Result<AbiTag, AbiError> {
    Ok(match r.read_u8()? {
        1 => AbiTag::Paragraph,
        2 => AbiTag::Plain,
        3 => AbiTag::Heading {
            level: r.read_u8()?,
            attr: decode_opt_attr(r)?,
        },
        4 => AbiTag::BlockQuote,
        5 => AbiTag::Callout(match r.read_u8()? {
            0 => AbiCalloutKind::Note,
            1 => AbiCalloutKind::Tip,
            2 => AbiCalloutKind::Important,
            3 => AbiCalloutKind::Warning,
            4 => AbiCalloutKind::Caution,
            other => return Err(AbiError::InvalidTag(other)),
        }),
        6 => AbiTag::CodeBlock {
            lang: r.read_str()?,
            attr: decode_opt_attr(r)?,
        },
        7 => AbiTag::List {
            start: match r.read_u8()? {
                0 => None,
                1 => Some(r.read_u32()?),
                other => return Err(AbiError::InvalidTag(other)),
            },
        },
        8 => AbiTag::ListItem {
            checked: match r.read_u8()? {
                0 => None,
                1 => Some(false),
                2 => Some(true),
                other => return Err(AbiError::InvalidTag(other)),
            },
        },
        9 => AbiTag::DefinitionList,
        10 => AbiTag::DefinitionTerm,
        11 => AbiTag::DefinitionDef,
        12 => AbiTag::LineBlock,
        13 => AbiTag::Line,
        14 => {
            let ac = r.read_u32()? as usize;
            let mut aligns = Vec::with_capacity(ac.min(256));
            for _ in 0..ac {
                aligns.push(decode_align(r.read_u8()?)?);
            }
            AbiTag::Table {
                aligns,
                attr: decode_opt_attr(r)?,
            }
        }
        15 => AbiTag::TableHead,
        16 => AbiTag::TableBody,
        17 => AbiTag::TableFoot,
        18 => AbiTag::TableRow,
        19 => AbiTag::TableCell {
            align: decode_align(r.read_u8()?)?,
            colspan: r.read_u32()?,
            rowspan: r.read_u32()?,
            header: r.read_u8()? != 0,
        },
        20 => AbiTag::Caption,
        21 => AbiTag::Div {
            attr: decode_opt_attr(r)?,
        },
        22 => AbiTag::Figure {
            attr: decode_opt_attr(r)?,
        },
        23 => AbiTag::FootnoteDefinition {
            label: r.read_str()?,
        },
        24 => AbiTag::Emphasis,
        25 => AbiTag::Strong,
        26 => AbiTag::Strikethrough,
        27 => AbiTag::Superscript,
        28 => AbiTag::Subscript,
        29 => AbiTag::Underline,
        30 => AbiTag::SmallCaps,
        31 => AbiTag::Link {
            url: r.read_str()?,
            title: r.read_str()?,
            attr: decode_opt_attr(r)?,
        },
        32 => AbiTag::Image {
            url: r.read_str()?,
            title: r.read_str()?,
            attr: decode_opt_attr(r)?,
        },
        33 => AbiTag::Span {
            attr: decode_opt_attr(r)?,
        },
        34 => AbiTag::Quoted(match r.read_u8()? {
            0 => AbiQuoteKind::Single,
            1 => AbiQuoteKind::Double,
            other => return Err(AbiError::InvalidTag(other)),
        }),
        35 => AbiTag::Ruby,
        36 => AbiTag::RubyText,
        37 => AbiTag::CiteCluster,
        other => return Err(AbiError::InvalidTag(other)),
    })
}

fn encode_atom(atom: &AbiAtom, buf: &mut Vec<u8>) {
    match atom {
        AbiAtom::Text(s) => {
            buf.push(1);
            encode_str(s, buf);
        }
        AbiAtom::Code { text, attr } => {
            buf.push(2);
            encode_str(text, buf);
            encode_opt_attr(attr, buf);
        }
        AbiAtom::SoftBreak => buf.push(3),
        AbiAtom::HardBreak => buf.push(4),
        AbiAtom::Rule => buf.push(5),
        AbiAtom::Math {
            notation,
            display,
            source,
        } => {
            buf.push(6);
            buf.push(match notation {
                AbiMathNotation::Latex => 0,
                AbiMathNotation::Typst => 1,
                AbiMathNotation::AsciiMath => 2,
                AbiMathNotation::MathMl => 3,
            });
            buf.push(u8::from(*display));
            encode_str(source, buf);
        }
        AbiAtom::RawInline { format, text } => {
            buf.push(7);
            encode_str(format, buf);
            encode_str(text, buf);
        }
        AbiAtom::RawBlock { format, text } => {
            buf.push(8);
            encode_str(format, buf);
            encode_str(text, buf);
        }
        AbiAtom::FootnoteReference(l) => {
            buf.push(9);
            encode_str(l, buf);
        }
        AbiAtom::Citation(c) => {
            buf.push(10);
            encode_str(&c.key, buf);
            encode_str(&c.prefix, buf);
            encode_str(&c.suffix, buf);
            encode_str(&c.locator, buf);
            buf.push(match c.mode {
                AbiCitationMode::Normal => 0,
                AbiCitationMode::SuppressAuthor => 1,
                AbiCitationMode::AuthorOnly => 2,
            });
        }
    }
}

fn decode_atom(r: &mut Reader<'_>) -> Result<AbiAtom, AbiError> {
    Ok(match r.read_u8()? {
        1 => AbiAtom::Text(r.read_str()?),
        2 => AbiAtom::Code {
            text: r.read_str()?,
            attr: decode_opt_attr(r)?,
        },
        3 => AbiAtom::SoftBreak,
        4 => AbiAtom::HardBreak,
        5 => AbiAtom::Rule,
        6 => AbiAtom::Math {
            notation: match r.read_u8()? {
                0 => AbiMathNotation::Latex,
                1 => AbiMathNotation::Typst,
                2 => AbiMathNotation::AsciiMath,
                3 => AbiMathNotation::MathMl,
                other => return Err(AbiError::InvalidTag(other)),
            },
            display: r.read_u8()? != 0,
            source: r.read_str()?,
        },
        7 => AbiAtom::RawInline {
            format: r.read_str()?,
            text: r.read_str()?,
        },
        8 => AbiAtom::RawBlock {
            format: r.read_str()?,
            text: r.read_str()?,
        },
        9 => AbiAtom::FootnoteReference(r.read_str()?),
        10 => AbiAtom::Citation(AbiCitationData {
            key: r.read_str()?,
            prefix: r.read_str()?,
            suffix: r.read_str()?,
            locator: r.read_str()?,
            mode: match r.read_u8()? {
                0 => AbiCitationMode::Normal,
                1 => AbiCitationMode::SuppressAuthor,
                2 => AbiCitationMode::AuthorOnly,
                other => return Err(AbiError::InvalidTag(other)),
            },
        }),
        other => return Err(AbiError::InvalidTag(other)),
    })
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn read_bytes(&mut self, n: usize) -> Result<&'a [u8], AbiError> {
        let end = self.pos.checked_add(n).ok_or(AbiError::UnexpectedEof)?;
        if end > self.data.len() {
            return Err(AbiError::UnexpectedEof);
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_u8(&mut self) -> Result<u8, AbiError> {
        Ok(self.read_bytes(1)?[0])
    }

    fn read_u32(&mut self) -> Result<u32, AbiError> {
        let b = self.read_bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_str(&mut self) -> Result<String, AbiError> {
        let len = self.read_u32()? as usize;
        let bytes = self.read_bytes(len)?;
        let s = core::str::from_utf8(bytes).map_err(|_| AbiError::InvalidUtf8)?;
        Ok(String::from(s))
    }
}
