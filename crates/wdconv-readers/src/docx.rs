//! Streaming ECMA-376 (`.docx`) reader producing IR event streams (M15).

use crate::common::{ReadCtx, resolve_link};
use bumpalo::Bump;
use quick_xml::Reader as XmlReader;
use quick_xml::events::Event as XmlEvent;
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use wdconv_core::{Error, Result};
use wdconv_ir::{
    Align, Atom, ChapterMeta, Event, MathNotation, ReadOutput, StreamError, Tag, TagKind,
};

/// Policy for DOCX tracked changes (`<w:ins>` and `<w:del>`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum DocxTrackedChanges {
    /// Apply `<w:ins>` and skip `<w:del>` (default).
    #[default]
    Accept,
    /// Skip `<w:ins>` and keep `<w:del>` / `<w:delText>`.
    Reject,
    /// Skip both `<w:ins>` and `<w:del>`.
    Ignore,
}

impl DocxTrackedChanges {
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "accept" => Ok(Self::Accept),
            "reject" => Ok(Self::Reject),
            "ignore" => Ok(Self::Ignore),
            other => Err(Error::Config(format!(
                "unknown input.docx_tracked_changes `{other}` (expected accept|reject|ignore)"
            ))),
        }
    }
}
use zip::ZipArchive;

/// Maximum compression ratio allowed for entries > 1 MiB (R-5 zip-bomb guard).
const MAX_COMPRESSION_RATIO: u64 = 100;
const RATIO_CHECK_THRESHOLD: u64 = 1024 * 1024;

/// Validate a ZIP entry path against traversal, absolute paths, and Windows drive prefixes (R-6).
fn is_safe_archive_path(raw: &str) -> bool {
    if raw.is_empty() || raw.starts_with('/') || raw.starts_with('\\') {
        return false;
    }
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return false;
    }
    !raw.split(['/', '\\']).any(|seg| seg == "..")
}

/// Extracted, bounds-checked parts of a `.docx` archive.
struct SafeDocxArchive {
    document_xml: Vec<u8>,
    styles_xml: Option<Vec<u8>>,
    numbering_xml: Option<Vec<u8>>,
    footnotes_xml: Option<Vec<u8>>,
    document_rels_xml: Option<Vec<u8>>,
    media: HashMap<String, Vec<u8>>,
}

fn read_bounded_entry<R: Read>(
    reader: R,
    max_entry_bytes: u64,
    total_remaining: &mut u64,
    source: &str,
    name: &str,
) -> Result<Vec<u8>> {
    let cap = max_entry_bytes.min(*total_remaining);
    let mut buf = Vec::new();
    let mut limited = reader.take(cap.saturating_add(1));
    limited.read_to_end(&mut buf).map_err(|e| Error::Read {
        source_name: source.to_string(),
        message: format!("failed reading archive entry `{name}`: {e}"),
    })?;
    if buf.len() as u64 > cap {
        return Err(Error::Limit(format!(
            "archive entry `{name}` exceeds decompression limit ({cap} bytes)"
        )));
    }
    *total_remaining = total_remaining.saturating_sub(buf.len() as u64);
    Ok(buf)
}

fn extract_safe_archive(bytes: &[u8], ctx: &ReadCtx<'_>) -> Result<SafeDocxArchive> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|e| Error::Read {
        source_name: ctx.source.to_string(),
        message: format!("invalid docx zip archive: {e}"),
    })?;

    if archive.len() > ctx.limits.max_files {
        return Err(Error::Limit(format!(
            "docx archive has {} entries (limit {})",
            archive.len(),
            ctx.limits.max_files
        )));
    }

    let max_entry_bytes = ctx.limits.max_file_bytes.max(1024);
    let mut total_remaining = max_entry_bytes.saturating_mul(4);

    let mut document_xml: Option<Vec<u8>> = None;
    let mut styles_xml: Option<Vec<u8>> = None;
    let mut numbering_xml: Option<Vec<u8>> = None;
    let mut footnotes_xml: Option<Vec<u8>> = None;
    let mut document_rels_xml: Option<Vec<u8>> = None;
    let mut media: HashMap<String, Vec<u8>> = HashMap::new();

    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|e| Error::Read {
            source_name: ctx.source.to_string(),
            message: format!("failed reading zip entry {i}: {e}"),
        })?;

        let name = entry.name().replace('\\', "/");
        if !is_safe_archive_path(&name) {
            return Err(Error::Read {
                source_name: ctx.source.to_string(),
                message: format!("unsafe archive entry path rejected: `{}`", entry.name()),
            });
        }
        if entry.is_symlink() {
            ctx.report.warn(
                "archive-symlink-skipped",
                ctx.source,
                format!("symlink skipped in archive: {name}"),
            );
            continue;
        }
        if entry.is_dir() {
            continue;
        }

        // Declared size & compression ratio guard (R-5)
        let declared = entry.size();
        let compressed = entry.compressed_size();
        if declared > max_entry_bytes || declared > total_remaining {
            return Err(Error::Limit(format!(
                "docx entry `{name}` declared size {declared} exceeds limit"
            )));
        }
        if declared > RATIO_CHECK_THRESHOLD
            && compressed > 0
            && declared / compressed > MAX_COMPRESSION_RATIO
        {
            return Err(Error::Limit(format!(
                "docx entry `{name}` exceeds compression ratio limit ({declared}/{compressed})"
            )));
        }

        if name == "word/document.xml" {
            document_xml = Some(read_bounded_entry(
                entry,
                max_entry_bytes,
                &mut total_remaining,
                ctx.source,
                &name,
            )?);
        } else if name == "word/styles.xml" {
            styles_xml = Some(read_bounded_entry(
                entry,
                max_entry_bytes,
                &mut total_remaining,
                ctx.source,
                &name,
            )?);
        } else if name == "word/numbering.xml" {
            numbering_xml = Some(read_bounded_entry(
                entry,
                max_entry_bytes,
                &mut total_remaining,
                ctx.source,
                &name,
            )?);
        } else if name == "word/footnotes.xml" {
            footnotes_xml = Some(read_bounded_entry(
                entry,
                max_entry_bytes,
                &mut total_remaining,
                ctx.source,
                &name,
            )?);
        } else if name == "word/_rels/document.xml.rels" {
            document_rels_xml = Some(read_bounded_entry(
                entry,
                max_entry_bytes,
                &mut total_remaining,
                ctx.source,
                &name,
            )?);
        } else if let Some(media_rel) = name.strip_prefix("word/media/") {
            if !media_rel.is_empty() {
                let data = read_bounded_entry(
                    entry,
                    ctx.limits.max_image_bytes,
                    &mut total_remaining,
                    ctx.source,
                    &name,
                )?;
                media.insert(format!("media/{media_rel}"), data);
            }
        }
    }

    let document_xml = document_xml.ok_or_else(|| Error::Read {
        source_name: ctx.source.to_string(),
        message: "missing word/document.xml in docx archive".into(),
    })?;

    Ok(SafeDocxArchive {
        document_xml,
        styles_xml,
        numbering_xml,
        footnotes_xml,
        document_rels_xml,
        media,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParaStyleKind {
    Normal,
    Title,
    Heading(u8),
    Quote,
    CodeBlock,
}

#[derive(Debug, Default)]
struct StyleMap {
    para: HashMap<String, ParaStyleKind>,
    char_code: HashSet<String>,
}

impl StyleMap {
    fn resolve_para(&self, style_id: &str) -> ParaStyleKind {
        if let Some(&k) = self.para.get(style_id) {
            return k;
        }
        let lower = style_id.to_ascii_lowercase();
        if lower == "title" {
            return ParaStyleKind::Title;
        }
        if lower == "quote" || lower == "blockquote" || lower == "intensequote" {
            return ParaStyleKind::Quote;
        }
        if lower == "codeblock" || lower == "sourcecode" || lower == "verbatim" {
            return ParaStyleKind::CodeBlock;
        }
        if let Some(rest) = lower.strip_prefix("heading") {
            if let Ok(n) = rest.trim().parse::<u8>() {
                return ParaStyleKind::Heading(n.clamp(1, 6));
            }
        }
        ParaStyleKind::Normal
    }

    fn is_code_char(&self, style_id: &str) -> bool {
        if self.char_code.contains(style_id) {
            return true;
        }
        matches!(
            style_id.to_ascii_lowercase().as_str(),
            "codechar" | "verbatimchar" | "sourcetext" | "code"
        )
    }
}

fn attr_val<'a>(e: &'a quick_xml::events::BytesStart<'a>, key: &str) -> Option<String> {
    for a in e.attributes().flatten() {
        let k = String::from_utf8_lossy(a.key.as_ref());
        let local = k.rsplit(':').next().unwrap_or(k.as_ref());
        if local == key {
            if let Ok(v) = a.unescape_value() {
                return Some(v.into_owned());
            }
        }
    }
    None
}

fn classify_style_name(name: &str) -> Option<ParaStyleKind> {
    let lower = name.trim().to_ascii_lowercase();
    if lower == "title" {
        return Some(ParaStyleKind::Title);
    }
    if lower == "quote" || lower == "block text" || lower == "intense quote" {
        return Some(ParaStyleKind::Quote);
    }
    if lower == "codeblock" || lower == "source code" || lower == "verbatim" {
        return Some(ParaStyleKind::CodeBlock);
    }
    if let Some(rest) = lower.strip_prefix("heading") {
        if let Ok(n) = rest.trim().parse::<u8>() {
            return Some(ParaStyleKind::Heading(n.clamp(1, 6)));
        }
    }
    None
}

fn parse_styles_xml(xml: &[u8]) -> StyleMap {
    struct RawStyle {
        is_char: bool,
        name: Option<String>,
        based_on: Option<String>,
        outline_lvl: Option<u8>,
    }

    let mut raw: HashMap<String, RawStyle> = HashMap::new();
    let mut reader = XmlReader::from_reader(xml);
    reader.config_mut().trim_text(true);

    let mut cur_id: Option<String> = None;
    let mut cur_style: Option<RawStyle> = None;

    loop {
        match reader.read_event() {
            Ok(XmlEvent::Start(e)) | Ok(XmlEvent::Empty(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                match local.as_str() {
                    "style" => {
                        let st_type = attr_val(&e, "type").unwrap_or_default();
                        if let Some(id) = attr_val(&e, "styleId") {
                            cur_id = Some(id);
                            cur_style = Some(RawStyle {
                                is_char: st_type == "character",
                                name: None,
                                based_on: None,
                                outline_lvl: None,
                            });
                        }
                    }
                    "name" => {
                        if let Some(st) = cur_style.as_mut() {
                            st.name = attr_val(&e, "val");
                        }
                    }
                    "basedOn" => {
                        if let Some(st) = cur_style.as_mut() {
                            st.based_on = attr_val(&e, "val");
                        }
                    }
                    "outlineLvl" => {
                        if let Some(st) = cur_style.as_mut() {
                            if let Some(v) = attr_val(&e, "val").and_then(|s| s.parse::<u8>().ok())
                            {
                                st.outline_lvl = Some(v.saturating_add(1).clamp(1, 6));
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(XmlEvent::End(e)) => {
                if e.local_name().as_ref() == b"style" {
                    if let (Some(id), Some(st)) = (cur_id.take(), cur_style.take()) {
                        raw.insert(id, st);
                    }
                }
            }
            Ok(XmlEvent::Eof) | Err(_) => break,
            _ => {}
        }
    }

    let mut map = StyleMap::default();
    for (id, st) in &raw {
        if st.is_char {
            let is_code = st.name.as_deref().is_some_and(|n| {
                matches!(
                    n.to_ascii_lowercase().as_str(),
                    "codechar" | "verbatim char" | "source text" | "code"
                )
            });
            if is_code || id.eq_ignore_ascii_case("CodeChar") {
                map.char_code.insert(id.clone());
            }
            continue;
        }
        let mut cursor = Some(id.as_str());
        let mut resolved = None;
        for _ in 0..8 {
            let Some(cid) = cursor else { break };
            let Some(rst) = raw.get(cid) else { break };
            if let Some(lvl) = rst.outline_lvl {
                resolved = Some(ParaStyleKind::Heading(lvl));
                break;
            }
            if let Some(kind) = rst.name.as_deref().and_then(classify_style_name) {
                resolved = Some(kind);
                break;
            }
            cursor = rst.based_on.as_deref();
        }
        if let Some(kind) = resolved {
            map.para.insert(id.clone(), kind);
        }
    }
    map
}

#[derive(Debug, Clone, Copy)]
struct ListLevelDef {
    ordered: bool,
    start: u32,
}

#[derive(Debug, Default)]
struct NumberingMap {
    abstract_levels: HashMap<(u32, u32), ListLevelDef>,
    num_to_abstract: HashMap<u32, u32>,
    start_overrides: HashMap<(u32, u32), u32>,
}

impl NumberingMap {
    /// Resolve `(numId, ilvl)` to `(ordered, start)`.
    fn resolve(&self, num_id: u32, ilvl: u32) -> (bool, u32) {
        let abs_id = self.num_to_abstract.get(&num_id).copied().unwrap_or(0);
        let def = self
            .abstract_levels
            .get(&(abs_id, ilvl))
            .or_else(|| self.abstract_levels.get(&(abs_id, 0)))
            .copied()
            .unwrap_or(ListLevelDef {
                ordered: false,
                start: 1,
            });
        let start = self
            .start_overrides
            .get(&(num_id, ilvl))
            .copied()
            .unwrap_or(def.start);
        (def.ordered, start)
    }
}

fn parse_numbering_xml(xml: &[u8]) -> NumberingMap {
    let mut map = NumberingMap::default();
    let mut reader = XmlReader::from_reader(xml);
    reader.config_mut().trim_text(true);

    let mut cur_abs: Option<u32> = None;
    let mut cur_ilvl: Option<u32> = None;
    let mut cur_ordered = false;
    let mut cur_start = 1u32;

    let mut cur_num: Option<u32> = None;
    let mut cur_override_ilvl: Option<u32> = None;

    loop {
        match reader.read_event() {
            Ok(XmlEvent::Start(e)) | Ok(XmlEvent::Empty(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                match local.as_str() {
                    "abstractNum" => {
                        cur_abs = attr_val(&e, "abstractNumId").and_then(|s| s.parse().ok());
                    }
                    "lvl" => {
                        if cur_abs.is_some() {
                            cur_ilvl = attr_val(&e, "ilvl").and_then(|s| s.parse().ok());
                            cur_ordered = false;
                            cur_start = 1;
                        }
                    }
                    "numFmt" => {
                        if let Some(v) = attr_val(&e, "val") {
                            cur_ordered = !matches!(v.as_str(), "bullet" | "none");
                        }
                    }
                    "start" => {
                        if let Some(n) = attr_val(&e, "val").and_then(|s| s.parse::<u32>().ok()) {
                            cur_start = n;
                        }
                    }
                    "num" => {
                        cur_num = attr_val(&e, "numId").and_then(|s| s.parse().ok());
                    }
                    "abstractNumId" => {
                        if let (Some(nid), Some(aid)) = (
                            cur_num,
                            attr_val(&e, "val").and_then(|s| s.parse::<u32>().ok()),
                        ) {
                            map.num_to_abstract.insert(nid, aid);
                        }
                    }
                    "lvlOverride" => {
                        if cur_num.is_some() {
                            cur_override_ilvl = attr_val(&e, "ilvl").and_then(|s| s.parse().ok());
                        }
                    }
                    "startOverride" => {
                        if let (Some(nid), Some(ilvl), Some(s)) = (
                            cur_num,
                            cur_override_ilvl,
                            attr_val(&e, "val").and_then(|v| v.parse::<u32>().ok()),
                        ) {
                            map.start_overrides.insert((nid, ilvl), s);
                        }
                    }
                    _ => {}
                }
            }
            Ok(XmlEvent::End(e)) => match e.local_name().as_ref() {
                b"lvl" => {
                    if let (Some(aid), Some(ilvl)) = (cur_abs, cur_ilvl.take()) {
                        map.abstract_levels.insert(
                            (aid, ilvl),
                            ListLevelDef {
                                ordered: cur_ordered,
                                start: cur_start,
                            },
                        );
                    }
                }
                b"abstractNum" => cur_abs = None,
                b"lvlOverride" => cur_override_ilvl = None,
                b"num" => cur_num = None,
                _ => {}
            },
            Ok(XmlEvent::Eof) | Err(_) => break,
            _ => {}
        }
    }
    map
}

fn normalize_media_target(target: &str) -> String {
    let normalized = target.replace('\\', "/");
    let mut s = normalized.trim_start_matches('/');
    loop {
        if let Some(rest) = s.strip_prefix("../") {
            s = rest;
        } else if let Some(rest) = s.strip_prefix("./") {
            s = rest;
        } else {
            break;
        }
    }
    if let Some(rest) = s.strip_prefix("word/") {
        s = rest;
    }
    s.to_string()
}

fn parse_rels_xml(xml: &[u8]) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut reader = XmlReader::from_reader(xml);
    reader.config_mut().trim_text(true);
    loop {
        match reader.read_event() {
            Ok(XmlEvent::Start(e)) | Ok(XmlEvent::Empty(e)) => {
                if e.local_name().as_ref() == b"Relationship" {
                    if let (Some(id), Some(target)) = (attr_val(&e, "Id"), attr_val(&e, "Target")) {
                        map.insert(id, target);
                    }
                }
            }
            Ok(XmlEvent::Eof) | Err(_) => break,
            _ => {}
        }
    }
    map
}

/// Iterative depth pre-scan on `word/document.xml` (R-3).
fn check_xml_depth(xml: &[u8], max_nesting: usize, source: &str) -> Result<()> {
    let mut reader = XmlReader::from_reader(xml);
    let mut depth: usize = 0;
    loop {
        match reader.read_event() {
            Ok(XmlEvent::Start(_)) => {
                depth += 1;
                if depth > max_nesting {
                    return Err(Error::Limit(format!(
                        "{source}: XML nesting depth {depth} exceeds limit {max_nesting}"
                    )));
                }
            }
            Ok(XmlEvent::Empty(_)) => {
                if depth + 1 > max_nesting {
                    return Err(Error::Limit(format!(
                        "{source}: XML nesting depth {} exceeds limit {max_nesting}",
                        depth + 1
                    )));
                }
            }
            Ok(XmlEvent::End(_)) => {
                depth = depth.saturating_sub(1);
            }
            Ok(XmlEvent::Eof) => break,
            Err(e) => {
                return Err(Error::Read {
                    source_name: source.to_string(),
                    message: format!("malformed XML in word/document.xml: {e}"),
                });
            }
            _ => {}
        }
    }
    Ok(())
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct RunStyle {
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    sup: bool,
    sub: bool,
    code: bool,
}

#[derive(Debug)]
enum ParaItem {
    Text(RunStyle, String),
    HardBreak,
    LinkStart(String),
    LinkEnd,
    FootnoteRef(String),
    Image(String, String),
    Math { display: bool, latex: String },
}

#[derive(Debug)]
struct TableCellData {
    colspan: u32,
    align: Align,
    paras: Vec<Vec<ParaItem>>,
}

#[derive(Debug)]
struct TableRowData {
    is_header: bool,
    cells: Vec<TableCellData>,
}

fn push_styled_run<'a>(
    arena: &'a Bump,
    out: &mut Vec<std::result::Result<Event<'a>, StreamError>>,
    style: RunStyle,
    text: &str,
) {
    if text.is_empty() {
        return;
    }
    if style.code {
        out.push(Ok(Event::Atom(Atom::Code {
            text: arena.alloc_str(text),
            attr: None,
        })));
        return;
    }
    let mut closes = Vec::new();
    if style.bold {
        out.push(Ok(Event::Start(Tag::Strong)));
        closes.push(TagKind::Strong);
    }
    if style.italic {
        out.push(Ok(Event::Start(Tag::Emphasis)));
        closes.push(TagKind::Emphasis);
    }
    if style.underline {
        out.push(Ok(Event::Start(Tag::Underline)));
        closes.push(TagKind::Underline);
    }
    if style.strike {
        out.push(Ok(Event::Start(Tag::Strikethrough)));
        closes.push(TagKind::Strikethrough);
    }
    if style.sup {
        out.push(Ok(Event::Start(Tag::Superscript)));
        closes.push(TagKind::Superscript);
    } else if style.sub {
        out.push(Ok(Event::Start(Tag::Subscript)));
        closes.push(TagKind::Subscript);
    }
    out.push(Ok(Event::Atom(Atom::Text(arena.alloc_str(text)))));
    for k in closes.into_iter().rev() {
        out.push(Ok(Event::End(k)));
    }
}

fn bool_attr_enabled(e: &quick_xml::events::BytesStart<'_>) -> bool {
    match attr_val(e, "val") {
        Some(v) => !matches!(v.as_str(), "0" | "false" | "off" | "none"),
        None => true,
    }
}

fn tracked_allows(tracked: DocxTrackedChanges, ins_depth: usize, del_depth: usize) -> bool {
    match tracked {
        DocxTrackedChanges::Accept => del_depth == 0,
        DocxTrackedChanges::Reject => ins_depth == 0,
        DocxTrackedChanges::Ignore => ins_depth == 0 && del_depth == 0,
    }
}

#[allow(clippy::too_many_arguments)]
fn parse_document_xml<'a>(
    arena: &'a Bump,
    xml: &[u8],
    styles: &StyleMap,
    numbering: &NumberingMap,
    rels: &HashMap<String, String>,
    media: &HashMap<String, Vec<u8>>,
    tracked: DocxTrackedChanges,
    ctx: &ReadCtx<'_>,
) -> Result<(
    ChapterMeta,
    Vec<std::result::Result<Event<'a>, StreamError>>,
)> {
    check_xml_depth(xml, ctx.limits.max_nesting, ctx.source)?;

    let mut events: Vec<std::result::Result<Event<'a>, StreamError>> = Vec::new();
    let mut meta = ChapterMeta::default();

    let mut reader = XmlReader::from_reader(xml);
    reader.config_mut().trim_text(false);

    // List nesting stack: (num_id, ilvl)
    let mut open_lists: Vec<(u32, u32)> = Vec::new();
    let mut in_code_block = false;

    let close_all_lists =
        |lists: &mut Vec<(u32, u32)>, ev: &mut Vec<std::result::Result<Event<'a>, StreamError>>| {
            while lists.pop().is_some() {
                ev.push(Ok(Event::End(TagKind::ListItem)));
                ev.push(Ok(Event::End(TagKind::List)));
            }
        };

    let close_code_block =
        |in_cb: &mut bool, ev: &mut Vec<std::result::Result<Event<'a>, StreamError>>| {
            if *in_cb {
                ev.push(Ok(Event::End(TagKind::CodeBlock)));
                *in_cb = false;
            }
        };

    // Tracked changes state
    let mut ins_depth: usize = 0;
    let mut del_depth: usize = 0;

    // Table state
    let mut table_depth: usize = 0;
    let mut table_rows: Vec<TableRowData> = Vec::new();
    let mut cur_row_header = false;
    let mut cur_row_cells: Vec<TableCellData> = Vec::new();
    let mut in_tr_pr = false;
    let mut in_tc = false;
    let mut in_tc_pr = false;
    let mut cur_cell_colspan: u32 = 1;
    let mut cur_cell_align = Align::Default;
    let mut cur_cell_paras: Vec<Vec<ParaItem>> = Vec::new();

    // Per-paragraph state
    let mut in_para = false;
    let mut in_omath_para = false;
    let mut in_ppr = false;
    let mut in_rpr = false;
    let mut in_run = false;
    let mut in_text = false;
    let mut para_style = ParaStyleKind::Normal;
    let mut para_num_id: Option<u32> = None;
    let mut para_ilvl: u32 = 0;
    let mut para_align = Align::Default;
    let mut cur_rstyle = RunStyle::default();
    let mut para_items: Vec<ParaItem> = Vec::new();
    let mut open_hyperlink = false;
    let mut pending_img_alt = String::new();

    let push_run_text = |items: &mut Vec<ParaItem>, style: RunStyle, txt: &str| {
        if txt.is_empty() {
            return;
        }
        if let Some(ParaItem::Text(prev_style, prev_buf)) = items.last_mut() {
            if *prev_style == style {
                prev_buf.push_str(txt);
                return;
            }
        }
        items.push(ParaItem::Text(style, txt.to_string()));
    };

    loop {
        match reader.read_event() {
            Ok(XmlEvent::Start(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                match local.as_str() {
                    "ins" => ins_depth += 1,
                    "del" => del_depth += 1,
                    "tbl" => {
                        if table_depth == 0 {
                            close_code_block(&mut in_code_block, &mut events);
                            close_all_lists(&mut open_lists, &mut events);
                            table_rows.clear();
                        }
                        table_depth += 1;
                    }
                    "tr" if table_depth == 1 => {
                        cur_row_header = false;
                        cur_row_cells.clear();
                    }
                    "trPr" if table_depth == 1 => in_tr_pr = true,
                    "tblHeader" if in_tr_pr => cur_row_header = true,
                    "tc" if table_depth == 1 => {
                        in_tc = true;
                        cur_cell_colspan = 1;
                        cur_cell_align = Align::Default;
                        cur_cell_paras.clear();
                    }
                    "tcPr" if in_tc => in_tc_pr = true,
                    "gridSpan" if in_tc_pr => {
                        if let Some(n) = attr_val(&e, "val").and_then(|s| s.parse::<u32>().ok()) {
                            cur_cell_colspan = n.max(1);
                        }
                    }
                    "p" => {
                        in_para = true;
                        para_style = ParaStyleKind::Normal;
                        para_num_id = None;
                        para_ilvl = 0;
                        para_align = Align::Default;
                        para_items.clear();
                        open_hyperlink = false;
                    }
                    "pPr" if in_para => in_ppr = true,
                    "jc" if in_ppr => {
                        if let Some(v) = attr_val(&e, "val") {
                            para_align = match v.as_str() {
                                "left" | "start" => Align::Left,
                                "center" => Align::Center,
                                "right" | "end" => Align::Right,
                                _ => Align::Default,
                            };
                        }
                    }
                    "pStyle" if in_ppr => {
                        if let Some(id) = attr_val(&e, "val") {
                            para_style = styles.resolve_para(&id);
                        }
                    }
                    "outlineLvl" if in_ppr => {
                        if para_style == ParaStyleKind::Normal {
                            if let Some(v) = attr_val(&e, "val").and_then(|s| s.parse::<u8>().ok())
                            {
                                para_style =
                                    ParaStyleKind::Heading(v.saturating_add(1).clamp(1, 6));
                            }
                        }
                    }
                    "numId" if in_ppr => {
                        para_num_id = attr_val(&e, "val").and_then(|s| s.parse::<u32>().ok());
                    }
                    "ilvl" if in_ppr => {
                        if let Some(v) = attr_val(&e, "val").and_then(|s| s.parse::<u32>().ok()) {
                            para_ilvl = v;
                        }
                    }
                    "hyperlink" if in_para && !open_hyperlink => {
                        let url = if let Some(rid) = attr_val(&e, "id") {
                            rels.get(&rid).cloned().unwrap_or_default()
                        } else if let Some(anchor) = attr_val(&e, "anchor") {
                            format!("#{anchor}")
                        } else {
                            String::new()
                        };
                        if !url.is_empty() {
                            para_items.push(ParaItem::LinkStart(url));
                            open_hyperlink = true;
                        }
                    }
                    "oMathPara" => {
                        in_omath_para = true;
                    }
                    "oMath" => {
                        let latex = parse_omml_element(&mut reader, "oMath");
                        if tracked_allows(tracked, ins_depth, del_depth) && !latex.trim().is_empty()
                        {
                            if in_para {
                                para_items.push(ParaItem::Math {
                                    display: in_omath_para,
                                    latex,
                                });
                            } else {
                                close_code_block(&mut in_code_block, &mut events);
                                close_all_lists(&mut open_lists, &mut events);
                                events.push(Ok(Event::Start(Tag::Paragraph)));
                                events.push(Ok(Event::Atom(Atom::Math {
                                    display: in_omath_para,
                                    source: arena.alloc_str(&latex),
                                    notation: MathNotation::Latex,
                                })));
                                events.push(Ok(Event::End(TagKind::Paragraph)));
                            }
                        }
                    }
                    "r" if in_para => {
                        in_run = true;
                        cur_rstyle = RunStyle::default();
                    }
                    "rPr" if in_run => in_rpr = true,
                    "b" if in_rpr => cur_rstyle.bold = bool_attr_enabled(&e),
                    "i" if in_rpr => cur_rstyle.italic = bool_attr_enabled(&e),
                    "u" if in_rpr => cur_rstyle.underline = bool_attr_enabled(&e),
                    "strike" | "dstrike" if in_rpr => cur_rstyle.strike = bool_attr_enabled(&e),
                    "vertAlign" if in_rpr => {
                        if let Some(v) = attr_val(&e, "val") {
                            if v == "superscript" {
                                cur_rstyle.sup = true;
                            } else if v == "subscript" {
                                cur_rstyle.sub = true;
                            }
                        }
                    }
                    "rStyle" if in_rpr => {
                        if let Some(id) = attr_val(&e, "val") {
                            if styles.is_code_char(&id) {
                                cur_rstyle.code = true;
                            }
                        }
                    }
                    "t" | "delText" if in_run => in_text = true,
                    "docPr" if in_run => {
                        if let Some(name) = attr_val(&e, "name") {
                            pending_img_alt = name;
                        }
                    }
                    _ => {}
                }
            }
            Ok(XmlEvent::Empty(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                match local.as_str() {
                    "tblHeader" if in_tr_pr => cur_row_header = true,
                    "gridSpan" if in_tc_pr => {
                        if let Some(n) = attr_val(&e, "val").and_then(|s| s.parse::<u32>().ok()) {
                            cur_cell_colspan = n.max(1);
                        }
                    }
                    "jc" if in_ppr => {
                        if let Some(v) = attr_val(&e, "val") {
                            para_align = match v.as_str() {
                                "left" | "start" => Align::Left,
                                "center" => Align::Center,
                                "right" | "end" => Align::Right,
                                _ => Align::Default,
                            };
                        }
                    }
                    "footnoteReference"
                        if in_run && tracked_allows(tracked, ins_depth, del_depth) =>
                    {
                        if let Some(id) = attr_val(&e, "id") {
                            para_items.push(ParaItem::FootnoteRef(id));
                        }
                    }
                    "docPr" if in_run => {
                        if let Some(name) = attr_val(&e, "name") {
                            pending_img_alt = name;
                        }
                    }
                    "blip" if in_run && tracked_allows(tracked, ins_depth, del_depth) => {
                        if let Some(rid) = attr_val(&e, "embed") {
                            if let Some(target) = rels.get(&rid) {
                                let norm = normalize_media_target(target);
                                if let Some(img_bytes) = media.get(norm.as_str()) {
                                    let ext = norm.rsplit('.').next().unwrap_or("png");
                                    if let Ok(url) = ctx.assets.register_bytes(
                                        img_bytes.clone(),
                                        ext,
                                        ctx.limits.max_image_bytes,
                                    ) {
                                        let alt = std::mem::take(&mut pending_img_alt);
                                        para_items.push(ParaItem::Image(url, alt));
                                    }
                                }
                            }
                        }
                    }
                    "pStyle" if in_ppr => {
                        if let Some(id) = attr_val(&e, "val") {
                            para_style = styles.resolve_para(&id);
                        }
                    }
                    "outlineLvl" if in_ppr => {
                        if para_style == ParaStyleKind::Normal {
                            if let Some(v) = attr_val(&e, "val").and_then(|s| s.parse::<u8>().ok())
                            {
                                para_style =
                                    ParaStyleKind::Heading(v.saturating_add(1).clamp(1, 6));
                            }
                        }
                    }
                    "numId" if in_ppr => {
                        para_num_id = attr_val(&e, "val").and_then(|s| s.parse::<u32>().ok());
                    }
                    "ilvl" if in_ppr => {
                        if let Some(v) = attr_val(&e, "val").and_then(|s| s.parse::<u32>().ok()) {
                            para_ilvl = v;
                        }
                    }
                    "b" if in_rpr => cur_rstyle.bold = bool_attr_enabled(&e),
                    "i" if in_rpr => cur_rstyle.italic = bool_attr_enabled(&e),
                    "u" if in_rpr => cur_rstyle.underline = bool_attr_enabled(&e),
                    "strike" | "dstrike" if in_rpr => cur_rstyle.strike = bool_attr_enabled(&e),
                    "vertAlign" if in_rpr => {
                        if let Some(v) = attr_val(&e, "val") {
                            if v == "superscript" {
                                cur_rstyle.sup = true;
                            } else if v == "subscript" {
                                cur_rstyle.sub = true;
                            }
                        }
                    }
                    "rStyle" if in_rpr => {
                        if let Some(id) = attr_val(&e, "val") {
                            if styles.is_code_char(&id) {
                                cur_rstyle.code = true;
                            }
                        }
                    }
                    "br" if in_run && tracked_allows(tracked, ins_depth, del_depth) => {
                        para_items.push(ParaItem::HardBreak);
                    }
                    "tab" if in_run && tracked_allows(tracked, ins_depth, del_depth) => {
                        push_run_text(&mut para_items, cur_rstyle, "\t");
                    }
                    _ => {}
                }
            }
            Ok(XmlEvent::Text(t)) if in_text && tracked_allows(tracked, ins_depth, del_depth) => {
                if let Ok(unescaped) = t.unescape() {
                    push_run_text(&mut para_items, cur_rstyle, &unescaped);
                }
            }
            Ok(XmlEvent::End(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                match local.as_str() {
                    "ins" => ins_depth = ins_depth.saturating_sub(1),
                    "del" => del_depth = del_depth.saturating_sub(1),
                    "t" | "delText" => in_text = false,
                    "rPr" => in_rpr = false,
                    "r" => {
                        in_run = false;
                        pending_img_alt.clear();
                    }
                    "hyperlink" if open_hyperlink => {
                        para_items.push(ParaItem::LinkEnd);
                        open_hyperlink = false;
                    }
                    "pPr" => in_ppr = false,
                    "trPr" => in_tr_pr = false,
                    "tcPr" => in_tc_pr = false,
                    "tc" if in_tc && table_depth == 1 => {
                        in_tc = false;
                        cur_row_cells.push(TableCellData {
                            colspan: cur_cell_colspan,
                            align: cur_cell_align,
                            paras: std::mem::take(&mut cur_cell_paras),
                        });
                    }
                    "tr" if table_depth == 1 => {
                        table_rows.push(TableRowData {
                            is_header: cur_row_header,
                            cells: std::mem::take(&mut cur_row_cells),
                        });
                    }
                    "tbl" if table_depth > 0 => {
                        table_depth -= 1;
                        if table_depth == 0 && !table_rows.is_empty() {
                            emit_table(arena, &table_rows, ctx, &mut events);
                            table_rows.clear();
                        }
                    }
                    "oMathPara" => {
                        in_omath_para = false;
                    }
                    "p" if in_para => {
                        in_para = false;
                        if in_tc && table_depth == 1 {
                            if cur_cell_align == Align::Default && para_align != Align::Default {
                                cur_cell_align = para_align;
                            }
                            cur_cell_paras.push(std::mem::take(&mut para_items));
                            continue;
                        }
                        if para_style == ParaStyleKind::Title && meta.title.is_none() {
                            let title_text: String = para_items
                                .iter()
                                .filter_map(|it| match it {
                                    ParaItem::Text(_, s) => Some(s.as_str()),
                                    _ => None,
                                })
                                .collect();
                            if !title_text.trim().is_empty() {
                                meta.title = Some(title_text);
                            }
                            continue;
                        }

                        if para_style != ParaStyleKind::CodeBlock {
                            close_code_block(&mut in_code_block, &mut events);
                        }

                        if let Some(num_id) = para_num_id.filter(|&id| id > 0) {
                            // List item paragraph
                            while let Some(&(_, top_ilvl)) = open_lists.last() {
                                if top_ilvl > para_ilvl {
                                    open_lists.pop();
                                    events.push(Ok(Event::End(TagKind::ListItem)));
                                    events.push(Ok(Event::End(TagKind::List)));
                                } else {
                                    break;
                                }
                            }
                            if let Some(&(top_id, top_ilvl)) = open_lists.last() {
                                if top_ilvl == para_ilvl {
                                    if top_id == num_id {
                                        events.push(Ok(Event::End(TagKind::ListItem)));
                                        events.push(Ok(Event::Start(Tag::ListItem {
                                            checked: None,
                                        })));
                                    } else {
                                        open_lists.pop();
                                        events.push(Ok(Event::End(TagKind::ListItem)));
                                        events.push(Ok(Event::End(TagKind::List)));
                                        let (ordered, start) = numbering.resolve(num_id, para_ilvl);
                                        events.push(Ok(Event::Start(Tag::List {
                                            start: if ordered { Some(start) } else { None },
                                        })));
                                        events.push(Ok(Event::Start(Tag::ListItem {
                                            checked: None,
                                        })));
                                        open_lists.push((num_id, para_ilvl));
                                    }
                                } else {
                                    let (ordered, start) = numbering.resolve(num_id, para_ilvl);
                                    events.push(Ok(Event::Start(Tag::List {
                                        start: if ordered { Some(start) } else { None },
                                    })));
                                    events.push(Ok(Event::Start(Tag::ListItem { checked: None })));
                                    open_lists.push((num_id, para_ilvl));
                                }
                            } else {
                                let (ordered, start) = numbering.resolve(num_id, para_ilvl);
                                events.push(Ok(Event::Start(Tag::List {
                                    start: if ordered { Some(start) } else { None },
                                })));
                                events.push(Ok(Event::Start(Tag::ListItem { checked: None })));
                                open_lists.push((num_id, para_ilvl));
                            }

                            events.push(Ok(Event::Start(Tag::Plain)));
                            emit_para_items(arena, &para_items, ctx, &mut events);
                            events.push(Ok(Event::End(TagKind::Plain)));
                        } else {
                            close_all_lists(&mut open_lists, &mut events);
                            match para_style {
                                ParaStyleKind::Heading(lvl) => {
                                    if lvl == 1 && meta.title.is_none() {
                                        let h_text: String = para_items
                                            .iter()
                                            .filter_map(|it| match it {
                                                ParaItem::Text(_, s) => Some(s.as_str()),
                                                _ => None,
                                            })
                                            .collect();
                                        if !h_text.trim().is_empty() {
                                            meta.title = Some(h_text);
                                        }
                                    }
                                    events.push(Ok(Event::Start(Tag::Heading {
                                        level: lvl,
                                        attr: None,
                                    })));
                                    emit_para_items(arena, &para_items, ctx, &mut events);
                                    events.push(Ok(Event::End(TagKind::Heading)));
                                }
                                ParaStyleKind::Quote => {
                                    events.push(Ok(Event::Start(Tag::BlockQuote)));
                                    events.push(Ok(Event::Start(Tag::Paragraph)));
                                    emit_para_items(arena, &para_items, ctx, &mut events);
                                    events.push(Ok(Event::End(TagKind::Paragraph)));
                                    events.push(Ok(Event::End(TagKind::BlockQuote)));
                                }
                                ParaStyleKind::CodeBlock => {
                                    if !in_code_block {
                                        events.push(Ok(Event::Start(Tag::CodeBlock {
                                            lang: "",
                                            attr: None,
                                        })));
                                        in_code_block = true;
                                    } else {
                                        events.push(Ok(Event::Atom(Atom::SoftBreak)));
                                    }
                                    for item in &para_items {
                                        match item {
                                            ParaItem::Text(_, s) => {
                                                events.push(Ok(Event::Atom(Atom::Text(
                                                    arena.alloc_str(s),
                                                ))));
                                            }
                                            ParaItem::HardBreak => {
                                                events.push(Ok(Event::Atom(Atom::SoftBreak)));
                                            }
                                            _ => {}
                                        }
                                    }
                                }
                                ParaStyleKind::Normal | ParaStyleKind::Title => {
                                    if !para_items.is_empty() {
                                        events.push(Ok(Event::Start(Tag::Paragraph)));
                                        emit_para_items(arena, &para_items, ctx, &mut events);
                                        events.push(Ok(Event::End(TagKind::Paragraph)));
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(XmlEvent::Eof) => break,
            Err(e) => {
                return Err(Error::Read {
                    source_name: ctx.source.to_string(),
                    message: format!("error parsing word/document.xml: {e}"),
                });
            }
            _ => {}
        }
    }

    close_code_block(&mut in_code_block, &mut events);
    close_all_lists(&mut open_lists, &mut events);

    Ok((meta, events))
}

fn emit_table<'a>(
    arena: &'a Bump,
    rows: &[TableRowData],
    ctx: &ReadCtx<'_>,
    out: &mut Vec<std::result::Result<Event<'a>, StreamError>>,
) {
    let first_aligns: Vec<Align> = rows
        .first()
        .map(|r| r.cells.iter().map(|c| c.align).collect())
        .unwrap_or_default();
    let aligns = arena.alloc_slice_copy(&first_aligns);
    out.push(Ok(Event::Start(Tag::Table { aligns, attr: None })));

    let head_end = rows.iter().position(|r| !r.is_header).unwrap_or(rows.len());

    if head_end > 0 {
        out.push(Ok(Event::Start(Tag::TableHead)));
        for row in &rows[..head_end] {
            emit_table_row(arena, row, true, ctx, out);
        }
        out.push(Ok(Event::End(TagKind::TableHead)));
    }
    if head_end < rows.len() {
        out.push(Ok(Event::Start(Tag::TableBody)));
        for row in &rows[head_end..] {
            emit_table_row(arena, row, false, ctx, out);
        }
        out.push(Ok(Event::End(TagKind::TableBody)));
    }
    out.push(Ok(Event::End(TagKind::Table)));
}

fn emit_table_row<'a>(
    arena: &'a Bump,
    row: &TableRowData,
    header: bool,
    ctx: &ReadCtx<'_>,
    out: &mut Vec<std::result::Result<Event<'a>, StreamError>>,
) {
    out.push(Ok(Event::Start(Tag::TableRow)));
    for cell in &row.cells {
        out.push(Ok(Event::Start(Tag::TableCell {
            align: cell.align,
            colspan: cell.colspan,
            rowspan: 1,
            header,
        })));
        for (i, para) in cell.paras.iter().enumerate() {
            if i > 0 || cell.paras.len() > 1 {
                out.push(Ok(Event::Start(Tag::Paragraph)));
                emit_para_items(arena, para, ctx, out);
                out.push(Ok(Event::End(TagKind::Paragraph)));
            } else {
                emit_para_items(arena, para, ctx, out);
            }
        }
        out.push(Ok(Event::End(TagKind::TableCell)));
    }
    out.push(Ok(Event::End(TagKind::TableRow)));
}

fn parse_footnotes_xml<'a>(
    arena: &'a Bump,
    xml: &[u8],
    ctx: &ReadCtx<'_>,
    out: &mut Vec<std::result::Result<Event<'a>, StreamError>>,
) {
    let mut reader = XmlReader::from_reader(xml);
    reader.config_mut().trim_text(false);

    let mut cur_id: Option<String> = None;
    let mut in_para = false;
    let mut in_run = false;
    let mut in_rpr = false;
    let mut in_text = false;
    let mut cur_rstyle = RunStyle::default();
    let mut para_items: Vec<ParaItem> = Vec::new();
    let mut fn_paras: Vec<Vec<ParaItem>> = Vec::new();

    loop {
        match reader.read_event() {
            Ok(XmlEvent::Start(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                match local.as_str() {
                    "footnote" => {
                        let ftype = attr_val(&e, "type").unwrap_or_default();
                        let id = attr_val(&e, "id").unwrap_or_default();
                        if ftype != "separator"
                            && ftype != "continuationSeparator"
                            && id.parse::<i64>().is_ok_and(|n| n > 0)
                        {
                            cur_id = Some(id);
                            fn_paras.clear();
                        }
                    }
                    "p" if cur_id.is_some() => {
                        in_para = true;
                        para_items.clear();
                    }
                    "r" if in_para => {
                        in_run = true;
                        cur_rstyle = RunStyle::default();
                    }
                    "rPr" if in_run => in_rpr = true,
                    "b" if in_rpr => cur_rstyle.bold = bool_attr_enabled(&e),
                    "i" if in_rpr => cur_rstyle.italic = bool_attr_enabled(&e),
                    "t" if in_run => in_text = true,
                    _ => {}
                }
            }
            Ok(XmlEvent::Empty(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                match local.as_str() {
                    "b" if in_rpr => cur_rstyle.bold = bool_attr_enabled(&e),
                    "i" if in_rpr => cur_rstyle.italic = bool_attr_enabled(&e),
                    _ => {}
                }
            }
            Ok(XmlEvent::Text(t)) if in_text => {
                if let Ok(unescaped) = t.unescape() {
                    if !unescaped.is_empty() {
                        if let Some(ParaItem::Text(ps, pb)) = para_items.last_mut() {
                            if *ps == cur_rstyle {
                                pb.push_str(&unescaped);
                                continue;
                            }
                        }
                        para_items.push(ParaItem::Text(cur_rstyle, unescaped.into_owned()));
                    }
                }
            }
            Ok(XmlEvent::End(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                match local.as_str() {
                    "t" => in_text = false,
                    "rPr" => in_rpr = false,
                    "r" => in_run = false,
                    "p" if in_para => {
                        in_para = false;
                        fn_paras.push(std::mem::take(&mut para_items));
                    }
                    "footnote" => {
                        if let Some(id) = cur_id.take() {
                            out.push(Ok(Event::Start(Tag::FootnoteDefinition {
                                label: arena.alloc_str(&id),
                            })));
                            for p in &fn_paras {
                                out.push(Ok(Event::Start(Tag::Paragraph)));
                                emit_para_items(arena, p, ctx, out);
                                out.push(Ok(Event::End(TagKind::Paragraph)));
                            }
                            out.push(Ok(Event::End(TagKind::FootnoteDefinition)));
                            fn_paras.clear();
                        }
                    }
                    _ => {}
                }
            }
            Ok(XmlEvent::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn emit_para_items<'a>(
    arena: &'a Bump,
    items: &[ParaItem],
    ctx: &ReadCtx<'_>,
    out: &mut Vec<std::result::Result<Event<'a>, StreamError>>,
) {
    let mut link_open = false;
    for item in items {
        match item {
            ParaItem::Text(style, text) => push_styled_run(arena, out, *style, text),
            ParaItem::HardBreak => out.push(Ok(Event::Atom(Atom::HardBreak))),
            ParaItem::FootnoteRef(id) => {
                out.push(Ok(Event::Atom(Atom::FootnoteReference(
                    arena.alloc_str(id),
                ))));
            }
            ParaItem::Image(url, alt) => {
                out.push(Ok(Event::Start(Tag::Image {
                    url: arena.alloc_str(url),
                    title: "",
                    attr: None,
                })));
                if !alt.is_empty() {
                    out.push(Ok(Event::Atom(Atom::Text(arena.alloc_str(alt)))));
                }
                out.push(Ok(Event::End(TagKind::Image)));
            }
            ParaItem::LinkStart(url) => {
                let resolved = resolve_link(arena, ctx, url);
                if !resolved.is_empty() {
                    out.push(Ok(Event::Start(Tag::Link {
                        url: resolved,
                        title: "",
                        attr: None,
                    })));
                    link_open = true;
                }
            }
            ParaItem::LinkEnd => {
                if link_open {
                    out.push(Ok(Event::End(TagKind::Link)));
                    link_open = false;
                }
            }
            ParaItem::Math { display, latex } => {
                out.push(Ok(Event::Atom(Atom::Math {
                    display: *display,
                    source: arena.alloc_str(latex),
                    notation: MathNotation::Latex,
                })));
            }
        }
    }
    if link_open {
        out.push(Ok(Event::End(TagKind::Link)));
    }
}

fn omml_symbol_to_latex(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '∑' => out.push_str("\\sum "),
            '∏' => out.push_str("\\prod "),
            '∫' => out.push_str("\\int "),
            '⋃' => out.push_str("\\bigcup "),
            '⋂' => out.push_str("\\bigcap "),
            '∞' => out.push_str("\\infty "),
            '≤' => out.push_str("\\le "),
            '≥' => out.push_str("\\ge "),
            '≠' => out.push_str("\\neq "),
            '≈' => out.push_str("\\approx "),
            '×' => out.push_str("\\times "),
            '÷' => out.push_str("\\div "),
            '±' => out.push_str("\\pm "),
            '∓' => out.push_str("\\mp "),
            '·' => out.push_str("\\cdot "),
            '→' => out.push_str("\\to "),
            '←' => out.push_str("\\leftarrow "),
            '⇒' => out.push_str("\\Rightarrow "),
            '⇔' => out.push_str("\\Leftrightarrow "),
            '∈' => out.push_str("\\in "),
            '∉' => out.push_str("\\notin "),
            '∀' => out.push_str("\\forall "),
            '∃' => out.push_str("\\exists "),
            '∂' => out.push_str("\\partial "),
            '∇' => out.push_str("\\nabla "),
            'α' => out.push_str("\\alpha "),
            'β' => out.push_str("\\beta "),
            'γ' => out.push_str("\\gamma "),
            'δ' => out.push_str("\\delta "),
            'ε' => out.push_str("\\epsilon "),
            'θ' => out.push_str("\\theta "),
            'λ' => out.push_str("\\lambda "),
            'μ' => out.push_str("\\mu "),
            'π' => out.push_str("\\pi "),
            'σ' => out.push_str("\\sigma "),
            'φ' => out.push_str("\\phi "),
            'ω' => out.push_str("\\omega "),
            'Δ' => out.push_str("\\Delta "),
            'Θ' => out.push_str("\\Theta "),
            'Λ' => out.push_str("\\Lambda "),
            'Π' => out.push_str("\\Pi "),
            'Σ' => out.push_str("\\Sigma "),
            'Φ' => out.push_str("\\Phi "),
            'Ω' => out.push_str("\\Omega "),
            _ => out.push(ch),
        }
    }
    out
}

fn omml_delim_tex(chr: &str) -> &str {
    match chr {
        "" => ".",
        "{" => "\\{",
        "}" => "\\}",
        "‖" => "\\|",
        _ => chr,
    }
}

fn parse_omml_element(reader: &mut XmlReader<&[u8]>, stop_tag: &str) -> String {
    let mut out = String::new();
    loop {
        match reader.read_event() {
            Ok(XmlEvent::Start(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                match local.as_str() {
                    "r" => out.push_str(&parse_omml_run(reader)),
                    "f" => out.push_str(&parse_omml_frac(reader)),
                    "sSup" => {
                        let (base, exp) = parse_omml_two_slots(reader, "sSup", "e", "sup");
                        out.push_str(&format!("{{{base}}}^{{{exp}}}"));
                    }
                    "sSub" => {
                        let (base, sub) = parse_omml_two_slots(reader, "sSub", "e", "sub");
                        out.push_str(&format!("{{{base}}}_{{{sub}}}"));
                    }
                    "sSubSup" => out.push_str(&parse_omml_subsup(reader)),
                    "rad" => out.push_str(&parse_omml_rad(reader)),
                    "d" => out.push_str(&parse_omml_delim(reader)),
                    "m" => out.push_str(&parse_omml_matrix(reader)),
                    "nary" => out.push_str(&parse_omml_nary(reader)),
                    "acc" => out.push_str(&parse_omml_acc(reader)),
                    "limLow" => {
                        let (base, lim) = parse_omml_two_slots(reader, "limLow", "e", "lim");
                        out.push_str(&format!("\\underset{{{lim}}}{{{base}}}"));
                    }
                    "limUpp" => {
                        let (base, lim) = parse_omml_two_slots(reader, "limUpp", "e", "lim");
                        out.push_str(&format!("\\overset{{{lim}}}{{{base}}}"));
                    }
                    "bar" => {
                        let base = parse_omml_element(reader, "bar");
                        out.push_str(&format!("\\overline{{{base}}}"));
                    }
                    "func" => {
                        let (fname, arg) = parse_omml_two_slots(reader, "func", "fName", "e");
                        out.push_str(&format!("{fname} {arg}"));
                    }
                    _ => out.push_str(&parse_omml_element(reader, &local)),
                }
            }
            Ok(XmlEvent::End(e)) if e.local_name().as_ref() == stop_tag.as_bytes() => break,
            Ok(XmlEvent::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

fn parse_omml_run(reader: &mut XmlReader<&[u8]>) -> String {
    let mut is_normal_text = false;
    let mut in_text = false;
    let mut text = String::new();
    loop {
        match reader.read_event() {
            Ok(XmlEvent::Start(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                if local == "nor" {
                    is_normal_text = true;
                } else if local == "t" {
                    in_text = true;
                }
            }
            Ok(XmlEvent::Empty(e)) => {
                if e.local_name().as_ref() == b"nor" {
                    is_normal_text = true;
                }
            }
            Ok(XmlEvent::Text(t)) if in_text => {
                if let Ok(u) = t.unescape() {
                    text.push_str(&u);
                }
            }
            Ok(XmlEvent::End(e)) => {
                let local = e.local_name();
                if local.as_ref() == b"t" {
                    in_text = false;
                } else if local.as_ref() == b"r" {
                    break;
                }
            }
            Ok(XmlEvent::Eof) | Err(_) => break,
            _ => {}
        }
    }
    if is_normal_text {
        format!("\\text{{{text}}}")
    } else {
        omml_symbol_to_latex(&text)
    }
}

fn parse_omml_two_slots(
    reader: &mut XmlReader<&[u8]>,
    stop_tag: &str,
    slot_a: &str,
    slot_b: &str,
) -> (String, String) {
    let mut a = String::new();
    let mut b = String::new();
    loop {
        match reader.read_event() {
            Ok(XmlEvent::Start(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                if local == slot_a {
                    a = parse_omml_element(reader, &local);
                } else if local == slot_b {
                    b = parse_omml_element(reader, &local);
                } else {
                    let _ = parse_omml_element(reader, &local);
                }
            }
            Ok(XmlEvent::End(e)) if e.local_name().as_ref() == stop_tag.as_bytes() => break,
            Ok(XmlEvent::Eof) | Err(_) => break,
            _ => {}
        }
    }
    (a, b)
}

fn parse_omml_frac(reader: &mut XmlReader<&[u8]>) -> String {
    let mut no_bar = false;
    let mut num = String::new();
    let mut den = String::new();
    let mut in_fpr = false;
    loop {
        match reader.read_event() {
            Ok(XmlEvent::Start(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                match local.as_str() {
                    "fPr" => in_fpr = true,
                    "type" if in_fpr => {
                        if attr_val(&e, "val").as_deref() == Some("noBar") {
                            no_bar = true;
                        }
                    }
                    "num" => num = parse_omml_element(reader, "num"),
                    "den" => den = parse_omml_element(reader, "den"),
                    _ => {
                        let _ = parse_omml_element(reader, &local);
                    }
                }
            }
            Ok(XmlEvent::Empty(e)) if in_fpr => {
                if e.local_name().as_ref() == b"type"
                    && attr_val(&e, "val").as_deref() == Some("noBar")
                {
                    no_bar = true;
                }
            }
            Ok(XmlEvent::End(e)) => {
                let local = e.local_name();
                if local.as_ref() == b"fPr" {
                    in_fpr = false;
                } else if local.as_ref() == b"f" {
                    break;
                }
            }
            Ok(XmlEvent::Eof) | Err(_) => break,
            _ => {}
        }
    }
    if no_bar {
        format!("\\genfrac{{}}{{}}{{0pt}}{{}}{{{num}}}{{{den}}}")
    } else {
        format!("\\frac{{{num}}}{{{den}}}")
    }
}

fn parse_omml_subsup(reader: &mut XmlReader<&[u8]>) -> String {
    let mut base = String::new();
    let mut sub = String::new();
    let mut exp = String::new();
    loop {
        match reader.read_event() {
            Ok(XmlEvent::Start(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                match local.as_str() {
                    "e" => base = parse_omml_element(reader, "e"),
                    "sub" => sub = parse_omml_element(reader, "sub"),
                    "sup" => exp = parse_omml_element(reader, "sup"),
                    _ => {
                        let _ = parse_omml_element(reader, &local);
                    }
                }
            }
            Ok(XmlEvent::End(e)) if e.local_name().as_ref() == b"sSubSup" => break,
            Ok(XmlEvent::Eof) | Err(_) => break,
            _ => {}
        }
    }
    format!("{{{base}}}_{{{sub}}}^{{{exp}}}")
}

fn parse_omml_rad(reader: &mut XmlReader<&[u8]>) -> String {
    let mut deg_hide = false;
    let mut deg = String::new();
    let mut radicand = String::new();
    let mut in_rad_pr = false;
    loop {
        match reader.read_event() {
            Ok(XmlEvent::Start(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                match local.as_str() {
                    "radPr" => in_rad_pr = true,
                    "degHide" if in_rad_pr => deg_hide = bool_attr_enabled(&e),
                    "deg" => deg = parse_omml_element(reader, "deg"),
                    "e" => radicand = parse_omml_element(reader, "e"),
                    _ => {
                        let _ = parse_omml_element(reader, &local);
                    }
                }
            }
            Ok(XmlEvent::Empty(e)) if in_rad_pr => {
                if e.local_name().as_ref() == b"degHide" {
                    deg_hide = bool_attr_enabled(&e);
                }
            }
            Ok(XmlEvent::End(e)) => {
                let local = e.local_name();
                if local.as_ref() == b"radPr" {
                    in_rad_pr = false;
                } else if local.as_ref() == b"rad" {
                    break;
                }
            }
            Ok(XmlEvent::Eof) | Err(_) => break,
            _ => {}
        }
    }
    if deg_hide || deg.trim().is_empty() {
        format!("\\sqrt{{{radicand}}}")
    } else {
        format!("\\sqrt[{deg}]{{{radicand}}}")
    }
}

fn parse_omml_delim(reader: &mut XmlReader<&[u8]>) -> String {
    let mut beg = "(".to_string();
    let mut end = ")".to_string();
    let mut parts: Vec<String> = Vec::new();
    let mut in_dpr = false;
    loop {
        match reader.read_event() {
            Ok(XmlEvent::Start(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                match local.as_str() {
                    "dPr" => in_dpr = true,
                    "begChr" if in_dpr => beg = attr_val(&e, "val").unwrap_or_default(),
                    "endChr" if in_dpr => end = attr_val(&e, "val").unwrap_or_default(),
                    "e" => parts.push(parse_omml_element(reader, "e")),
                    _ => {
                        let _ = parse_omml_element(reader, &local);
                    }
                }
            }
            Ok(XmlEvent::Empty(e)) if in_dpr => {
                let local = e.local_name();
                if local.as_ref() == b"begChr" {
                    beg = attr_val(&e, "val").unwrap_or_default();
                } else if local.as_ref() == b"endChr" {
                    end = attr_val(&e, "val").unwrap_or_default();
                }
            }
            Ok(XmlEvent::End(e)) => {
                let local = e.local_name();
                if local.as_ref() == b"dPr" {
                    in_dpr = false;
                } else if local.as_ref() == b"d" {
                    break;
                }
            }
            Ok(XmlEvent::Eof) | Err(_) => break,
            _ => {}
        }
    }
    format!(
        "\\left{} {} \\right{}",
        omml_delim_tex(&beg),
        parts.join(", "),
        omml_delim_tex(&end)
    )
}

fn parse_omml_matrix(reader: &mut XmlReader<&[u8]>) -> String {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut cur_row: Vec<String> = Vec::new();
    let mut in_mr = false;
    loop {
        match reader.read_event() {
            Ok(XmlEvent::Start(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                match local.as_str() {
                    "mr" => {
                        in_mr = true;
                        cur_row.clear();
                    }
                    "e" if in_mr => cur_row.push(parse_omml_element(reader, "e")),
                    _ => {
                        let _ = parse_omml_element(reader, &local);
                    }
                }
            }
            Ok(XmlEvent::End(e)) => {
                let local = e.local_name();
                if local.as_ref() == b"mr" {
                    in_mr = false;
                    rows.push(std::mem::take(&mut cur_row));
                } else if local.as_ref() == b"m" {
                    break;
                }
            }
            Ok(XmlEvent::Eof) | Err(_) => break,
            _ => {}
        }
    }
    let body = rows
        .into_iter()
        .map(|r| r.join(" & "))
        .collect::<Vec<_>>()
        .join(" \\\\ ");
    format!("\\begin{{matrix}} {body} \\end{{matrix}}")
}

fn parse_omml_nary(reader: &mut XmlReader<&[u8]>) -> String {
    let mut chr = "∑".to_string();
    let mut sub = String::new();
    let mut sup = String::new();
    let mut body = String::new();
    let mut in_pr = false;
    loop {
        match reader.read_event() {
            Ok(XmlEvent::Start(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                match local.as_str() {
                    "naryPr" => in_pr = true,
                    "chr" if in_pr => {
                        if let Some(v) = attr_val(&e, "val") {
                            chr = v;
                        }
                    }
                    "sub" => sub = parse_omml_element(reader, "sub"),
                    "sup" => sup = parse_omml_element(reader, "sup"),
                    "e" => body = parse_omml_element(reader, "e"),
                    _ => {
                        let _ = parse_omml_element(reader, &local);
                    }
                }
            }
            Ok(XmlEvent::Empty(e)) if in_pr => {
                if e.local_name().as_ref() == b"chr" {
                    if let Some(v) = attr_val(&e, "val") {
                        chr = v;
                    }
                }
            }
            Ok(XmlEvent::End(e)) => {
                let local = e.local_name();
                if local.as_ref() == b"naryPr" {
                    in_pr = false;
                } else if local.as_ref() == b"nary" {
                    break;
                }
            }
            Ok(XmlEvent::Eof) | Err(_) => break,
            _ => {}
        }
    }
    let mut out = omml_symbol_to_latex(&chr).trim_end().to_string();
    if !sub.is_empty() {
        out.push_str(&format!("_{{{sub}}}"));
    }
    if !sup.is_empty() {
        out.push_str(&format!("^{{{sup}}}"));
    }
    if !body.is_empty() {
        out.push(' ');
        out.push_str(&body);
    }
    out
}

fn parse_omml_acc(reader: &mut XmlReader<&[u8]>) -> String {
    let mut chr = "^".to_string();
    let mut base = String::new();
    let mut in_pr = false;
    loop {
        match reader.read_event() {
            Ok(XmlEvent::Start(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                match local.as_str() {
                    "accPr" => in_pr = true,
                    "chr" if in_pr => {
                        if let Some(v) = attr_val(&e, "val") {
                            chr = v;
                        }
                    }
                    "e" => base = parse_omml_element(reader, "e"),
                    _ => {
                        let _ = parse_omml_element(reader, &local);
                    }
                }
            }
            Ok(XmlEvent::Empty(e)) if in_pr => {
                if e.local_name().as_ref() == b"chr" {
                    if let Some(v) = attr_val(&e, "val") {
                        chr = v;
                    }
                }
            }
            Ok(XmlEvent::End(e)) => {
                let local = e.local_name();
                if local.as_ref() == b"accPr" {
                    in_pr = false;
                } else if local.as_ref() == b"acc" {
                    break;
                }
            }
            Ok(XmlEvent::Eof) | Err(_) => break,
            _ => {}
        }
    }
    let cmd = match chr.as_str() {
        "^" => "\\hat",
        "¯" => "\\bar",
        "~" => "\\tilde",
        "→" => "\\vec",
        "˙" => "\\dot",
        "¨" => "\\ddot",
        "‾" => "\\overline",
        _ => "\\hat",
    };
    format!("{cmd}{{{base}}}")
}

/// Read an ECMA-376 `.docx` package from raw bytes into an IR event stream using default tracked-changes policy (`Accept`).
pub fn read_docx<'a>(arena: &'a Bump, bytes: &[u8], ctx: &ReadCtx<'_>) -> Result<ReadOutput<'a>> {
    read_docx_with_options(arena, bytes, ctx, DocxTrackedChanges::Accept)
}

/// Read an ECMA-376 `.docx` package from raw bytes into an IR event stream with configurable tracked-changes handling.
pub fn read_docx_with_options<'a>(
    arena: &'a Bump,
    bytes: &[u8],
    ctx: &ReadCtx<'_>,
    tracked: DocxTrackedChanges,
) -> Result<ReadOutput<'a>> {
    let archive = extract_safe_archive(bytes, ctx)?;
    let styles = archive
        .styles_xml
        .as_deref()
        .map(parse_styles_xml)
        .unwrap_or_default();
    let numbering = archive
        .numbering_xml
        .as_deref()
        .map(parse_numbering_xml)
        .unwrap_or_default();
    let rels = archive
        .document_rels_xml
        .as_deref()
        .map(parse_rels_xml)
        .unwrap_or_default();
    let (meta, mut events) = parse_document_xml(
        arena,
        &archive.document_xml,
        &styles,
        &numbering,
        &rels,
        &archive.media,
        tracked,
        ctx,
    )?;
    if let Some(fn_xml) = archive.footnotes_xml.as_deref() {
        parse_footnotes_xml(arena, fn_xml, ctx, &mut events);
    }
    Ok(ReadOutput {
        meta,
        events: Box::new(events.into_iter()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use wdconv_assets::AssetStore;
    use wdconv_core::{Limits, RawPolicy, Report};
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    fn test_ctx<'a>(assets: &'a AssetStore, report: &'a Report, limits: &'a Limits) -> ReadCtx<'a> {
        ReadCtx {
            assets,
            report,
            root: Path::new("."),
            base_dir: Path::new("."),
            limits,
            raw: RawPolicy::Strip,
            source: "test.docx",
        }
    }

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        let mut zw = ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, data) in entries {
            zw.start_file(*name, opts).unwrap();
            std::io::Write::write_all(&mut zw, data).unwrap();
        }
        zw.finish().unwrap();
        buf.into_inner()
    }

    #[test]
    fn rejects_path_traversal_entries() {
        let assets = AssetStore::new();
        let report = Report::new();
        let limits = Limits::default();
        let ctx = test_ctx(&assets, &report, &limits);
        let arena = Bump::new();

        for bad_path in [
            "../evil.xml",
            "/abs/path.xml",
            "word/../../etc/passwd",
            "C:\\evil.xml",
        ] {
            let bytes = make_zip(&[(bad_path, b"<x/>")]);
            let err = read_docx(&arena, &bytes, &ctx)
                .err()
                .expect("expected error");
            assert!(
                err.to_string().contains("unsafe archive entry path"),
                "expected path traversal rejection for {bad_path}, got: {err}"
            );
        }
    }

    #[test]
    fn rejects_zip_bomb_exceeding_total_limit() {
        let assets = AssetStore::new();
        let report = Report::new();
        let limits = Limits {
            max_file_bytes: 1024,
            ..Limits::default()
        };
        let ctx = test_ctx(&assets, &report, &limits);
        let arena = Bump::new();

        let big = vec![b'A'; 5000];
        let bytes = make_zip(&[("word/document.xml", &big)]);
        let err = read_docx(&arena, &bytes, &ctx)
            .err()
            .expect("expected error");
        assert!(
            matches!(err, Error::Limit(_)),
            "expected Limit error, got: {err}"
        );
    }

    #[test]
    fn rejects_missing_document_xml() {
        let assets = AssetStore::new();
        let report = Report::new();
        let limits = Limits::default();
        let ctx = test_ctx(&assets, &report, &limits);
        let arena = Bump::new();

        let bytes = make_zip(&[("[Content_Types].xml", b"<Types/>")]);
        let err = read_docx(&arena, &bytes, &ctx)
            .err()
            .expect("expected error");
        assert!(err.to_string().contains("missing word/document.xml"));
    }

    #[test]
    fn parses_styles_and_custom_based_on() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
        <w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style>
          <w:style w:type="paragraph" w:styleId="MySub"><w:name w:val="MySub"/><w:basedOn w:val="Heading1"/></w:style>
          <w:style w:type="paragraph" w:styleId="CodeBlock"><w:name w:val="CodeBlock"/></w:style>
          <w:style w:type="character" w:styleId="CodeChar"><w:name w:val="CodeChar"/></w:style>
        </w:styles>"#;
        let styles = parse_styles_xml(xml);
        assert_eq!(styles.resolve_para("Heading1"), ParaStyleKind::Heading(1));
        assert_eq!(styles.resolve_para("MySub"), ParaStyleKind::Heading(1));
        assert_eq!(styles.resolve_para("CodeBlock"), ParaStyleKind::CodeBlock);
        assert!(styles.is_code_char("CodeChar"));
    }

    #[test]
    fn parses_numbering_and_start_overrides() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
        <w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="bullet"/></w:lvl></w:abstractNum>
          <w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/></w:lvl></w:abstractNum>
          <w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>
          <w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num>
          <w:num w:numId="3"><w:abstractNumId w:val="1"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="5"/></w:lvlOverride></w:num>
        </w:numbering>"#;
        let num = parse_numbering_xml(xml);
        assert_eq!(num.resolve(1, 0), (false, 1));
        assert_eq!(num.resolve(2, 0), (true, 1));
        assert_eq!(num.resolve(3, 0), (true, 5));
    }

    #[test]
    fn rejects_excessive_xml_nesting_depth() {
        let assets = AssetStore::new();
        let report = Report::new();
        let limits = Limits {
            max_nesting: 4,
            ..Limits::default()
        };
        let ctx = test_ctx(&assets, &report, &limits);
        let arena = Bump::new();

        let deep_xml = b"<a><b><c><d><e/></d></c></b></a>";
        let bytes = make_zip(&[("word/document.xml", deep_xml)]);
        let err = read_docx(&arena, &bytes, &ctx)
            .err()
            .expect("expected error");
        assert!(matches!(err, Error::Limit(_)));
    }

    #[test]
    fn merges_adjacent_runs_with_same_style_and_parses_blocks() {
        let assets = AssetStore::new();
        let report = Report::new();
        let limits = Limits::default();
        let ctx = test_ctx(&assets, &report, &limits);
        let arena = Bump::new();

        let doc_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
        <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
                    xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
          <w:body>
            <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Chapter</w:t></w:r></w:p>
            <w:p>
              <w:r><w:rPr><w:b/></w:rPr><w:t>Hello </w:t></w:r>
              <w:r><w:rPr><w:b/></w:rPr><w:t>World</w:t></w:r>
              <w:hyperlink r:id="rId1"><w:r><w:t>Link</w:t></w:r></w:hyperlink>
            </w:p>
          </w:body>
        </w:document>"#;
        let rels_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
        <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
          <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com" TargetMode="External"/>
        </Relationships>"#;

        let bytes = make_zip(&[
            ("word/document.xml", doc_xml),
            ("word/_rels/document.xml.rels", rels_xml),
        ]);
        let out = read_docx(&arena, &bytes, &ctx).unwrap();
        assert_eq!(out.meta.title.as_deref(), Some("Chapter"));
        let evs: Vec<_> = out.events.map(|r| r.unwrap()).collect();

        // Adjacent bold runs merged into a single Atom::Text("Hello World")
        assert!(
            evs.iter()
                .any(|e| matches!(e, Event::Atom(Atom::Text("Hello World"))))
        );
        assert!(evs.iter().any(|e| matches!(
            e,
            Event::Start(Tag::Link {
                url: "https://example.com",
                ..
            })
        )));
    }

    #[test]
    fn parses_tables_footnotes_and_tracked_changes() {
        let assets = AssetStore::new();
        let report = Report::new();
        let limits = Limits::default();
        let ctx = test_ctx(&assets, &report, &limits);
        let arena = Bump::new();

        let doc_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
        <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:body>
            <w:p>
              <w:r><w:t>Base </w:t></w:r>
              <w:ins><w:r><w:t>Added</w:t></w:r></w:ins>
              <w:del><w:r><w:delText>Removed</w:delText></w:r></w:del>
              <w:r><w:footnoteReference w:id="1"/></w:r>
            </w:p>
            <w:tbl>
              <w:tr><w:trPr><w:tblHeader/></w:trPr>
                <w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>Header</w:t></w:r></w:p></w:tc>
              </w:tr>
              <w:tr>
                <w:tc><w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>C1</w:t></w:r></w:p></w:tc>
                <w:tc><w:p><w:r><w:t>C2</w:t></w:r></w:p></w:tc>
              </w:tr>
            </w:tbl>
          </w:body>
        </w:document>"#;
        let fn_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
        <w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:footnote w:type="separator" w:id="-1"><w:p/></w:footnote>
          <w:footnote w:id="1"><w:p><w:r><w:t>Note body</w:t></w:r></w:p></w:footnote>
        </w:footnotes>"#;

        let bytes = make_zip(&[
            ("word/document.xml", doc_xml),
            ("word/footnotes.xml", fn_xml),
        ]);

        // Accept (default): ins included, del skipped
        let evs: Vec<_> = read_docx(&arena, &bytes, &ctx)
            .unwrap()
            .events
            .map(|r| r.unwrap())
            .collect();
        assert!(
            evs.iter()
                .any(|e| matches!(e, Event::Atom(Atom::Text("Base Added"))))
        );
        assert!(
            !evs.iter()
                .any(|e| matches!(e, Event::Atom(Atom::Text(s)) if s.contains("Removed")))
        );
        assert!(
            evs.iter()
                .any(|e| matches!(e, Event::Atom(Atom::FootnoteReference("1"))))
        );
        assert!(
            evs.iter()
                .any(|e| matches!(e, Event::Start(Tag::FootnoteDefinition { label: "1" })))
        );
        assert!(
            evs.iter()
                .any(|e| matches!(e, Event::Atom(Atom::Text("Note body"))))
        );
        assert!(evs.iter().any(|e| matches!(
            e,
            Event::Start(Tag::TableCell {
                colspan: 2,
                header: true,
                ..
            })
        )));
        assert!(evs.iter().any(|e| matches!(
            e,
            Event::Start(Tag::TableCell {
                align: Align::Center,
                header: false,
                ..
            })
        )));

        // Reject: del included, ins skipped
        let evs_rej: Vec<_> =
            read_docx_with_options(&arena, &bytes, &ctx, DocxTrackedChanges::Reject)
                .unwrap()
                .events
                .map(|r| r.unwrap())
                .collect();
        assert!(
            evs_rej
                .iter()
                .any(|e| matches!(e, Event::Atom(Atom::Text("Base Removed"))))
        );
        assert!(
            !evs_rej
                .iter()
                .any(|e| matches!(e, Event::Atom(Atom::Text(s)) if s.contains("Added")))
        );
    }

    #[test]
    fn resolves_normalized_media_targets() {
        let assets = AssetStore::new();
        let report = Report::new();
        let limits = Limits::default();
        let ctx = test_ctx(&assets, &report, &limits);
        let arena = Bump::new();

        let doc_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
        <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
                    xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
                    xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
                    xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing">
          <w:body>
            <w:p>
              <w:r><w:drawing><wp:inline><wp:docPr id="1" name="AbsImg"/><a:graphic><a:graphicData><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:blipFill><a:blip r:embed="rId1"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>
              <w:r><w:drawing><wp:inline><wp:docPr id="2" name="RelImg"/><a:graphic><a:graphicData><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:blipFill><a:blip r:embed="rId2"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>
            </w:p>
          </w:body>
        </w:document>"#;
        let rels_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
        <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
          <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="/word/media/img1.png"/>
          <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/img2.png"/>
        </Relationships>"#;

        let fake_png = b"\x89PNG\r\n\x1a\n";
        let bytes = make_zip(&[
            ("word/document.xml", doc_xml),
            ("word/_rels/document.xml.rels", rels_xml),
            ("word/media/img1.png", fake_png),
            ("word/media/img2.png", fake_png),
        ]);

        let evs: Vec<_> = read_docx(&arena, &bytes, &ctx)
            .unwrap()
            .events
            .map(|r| r.unwrap())
            .collect();
        let img_count = evs
            .iter()
            .filter(|e| matches!(e, Event::Start(Tag::Image { .. })))
            .count();
        assert_eq!(img_count, 2);
        assert!(
            evs.iter()
                .any(|e| matches!(e, Event::Atom(Atom::Text("AbsImg"))))
        );
        assert!(
            evs.iter()
                .any(|e| matches!(e, Event::Atom(Atom::Text("RelImg"))))
        );
    }

    #[test]
    fn parses_omml_inline_and_display_math() {
        let assets = AssetStore::new();
        let report = Report::new();
        let limits = Limits::default();
        let ctx = test_ctx(&assets, &report, &limits);
        let arena = Bump::new();

        let doc_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
                    xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">
          <w:body>
            <w:p>
              <w:r><w:t>Inline </w:t></w:r>
              <m:oMath>
                <m:f><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f>
                <m:r><w:t>+</w:t></m:r>
                <m:sSup><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup>
              </m:oMath>
            </w:p>
            <w:p>
              <m:oMathPara>
                <m:oMath>
                  <m:nary><m:naryPr><m:chr m:val="∑"/></m:naryPr><m:sub><m:r><m:t>i=1</m:t></m:r></m:sub><m:sup><m:r><m:t>n</m:t></m:r></m:sup><m:e/></m:nary>
                  <m:rad><m:radPr><m:degHide m:val="1"/></m:radPr><m:deg/><m:e><m:r><m:t>x</m:t></m:r></m:e></m:rad>
                  <m:r><m:rPr><m:nor/></m:rPr><m:t>done</m:t></m:r>
                </m:oMath>
              </m:oMathPara>
            </w:p>
          </w:body>
        </w:document>"#
            .as_bytes();

        let bytes = make_zip(&[("word/document.xml", doc_xml)]);
        let evs: Vec<_> = read_docx(&arena, &bytes, &ctx)
            .unwrap()
            .events
            .map(|r| r.unwrap())
            .collect();

        assert!(evs.iter().any(|e| matches!(
            e,
            Event::Atom(Atom::Math { display: false, source, notation: MathNotation::Latex })
                if source.contains("\\frac{a}{b}") && source.contains("{x}^{2}")
        )));
        assert!(evs.iter().any(|e| matches!(
            e,
            Event::Atom(Atom::Math { display: true, source, notation: MathNotation::Latex })
                if source.contains("\\sum_{i=1}^{n}") && source.contains("\\sqrt{x}") && source.contains("\\text{done}")
        )));
    }
}
