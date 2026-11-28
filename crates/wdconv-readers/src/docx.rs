//! Streaming ECMA-376 (`.docx`) reader producing IR event streams (M15).

use crate::common::ReadCtx;
use bumpalo::Bump;
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use quick_xml::events::Event as XmlEvent;
use quick_xml::Reader as XmlReader;
use wdconv_core::{Error, Result};
use wdconv_ir::{ChapterMeta, Event, ReadOutput, StreamError};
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

#[allow(dead_code)]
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

#[allow(dead_code)]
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
                            if let Some(v) = attr_val(&e, "val").and_then(|s| s.parse::<u8>().ok()) {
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
            let is_code = st
                .name
                .as_deref()
                .is_some_and(|n| matches!(n.to_ascii_lowercase().as_str(), "codechar" | "verbatim char" | "source text" | "code"));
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

#[allow(dead_code)]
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
                        if let (Some(nid), Some(aid)) =
                            (cur_num, attr_val(&e, "val").and_then(|s| s.parse::<u32>().ok()))
                        {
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

/// Read an ECMA-376 `.docx` package from raw bytes into an IR event stream.
pub fn read_docx<'a>(
    _arena: &'a Bump,
    bytes: &[u8],
    ctx: &ReadCtx<'_>,
) -> Result<ReadOutput<'a>> {
    let archive = extract_safe_archive(bytes, ctx)?;
    let _styles = archive
        .styles_xml
        .as_deref()
        .map(parse_styles_xml)
        .unwrap_or_default();
    let _numbering = archive
        .numbering_xml
        .as_deref()
        .map(parse_numbering_xml)
        .unwrap_or_default();
    let _rels = archive
        .document_rels_xml
        .as_deref()
        .map(parse_rels_xml)
        .unwrap_or_default();
    let _ = (
        &archive.document_xml,
        &archive.footnotes_xml,
        &archive.media,
    );
    let events: Vec<std::result::Result<Event<'a>, StreamError>> = Vec::new();
    Ok(ReadOutput {
        meta: ChapterMeta::default(),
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

        for bad_path in ["../evil.xml", "/abs/path.xml", "word/../../etc/passwd", "C:\\evil.xml"] {
            let bytes = make_zip(&[(bad_path, b"<x/>")]);
            let err = read_docx(&arena, &bytes, &ctx).err().expect("expected error");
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
        let err = read_docx(&arena, &bytes, &ctx).err().expect("expected error");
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
        let err = read_docx(&arena, &bytes, &ctx).err().expect("expected error");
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
}
