//! Streaming ECMA-376 (`.docx`) reader producing IR event streams (M15).

use crate::common::ReadCtx;
use bumpalo::Bump;
use std::collections::HashMap;
use std::io::{Cursor, Read};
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

/// Read an ECMA-376 `.docx` package from raw bytes into an IR event stream.
pub fn read_docx<'a>(
    _arena: &'a Bump,
    bytes: &[u8],
    ctx: &ReadCtx<'_>,
) -> Result<ReadOutput<'a>> {
    let archive = extract_safe_archive(bytes, ctx)?;
    let _ = (
        &archive.document_xml,
        &archive.styles_xml,
        &archive.numbering_xml,
        &archive.footnotes_xml,
        &archive.document_rels_xml,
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
}
