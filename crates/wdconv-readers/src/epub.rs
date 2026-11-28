//! Streaming EPUB 2 / EPUB 3 archive reader producing IR event streams (M17).

use crate::archive::{
    check_archive_len, normalize_archive_rel_path, read_bounded_entry, validate_entry_headers,
};
use quick_xml::Reader as XmlReader;
use quick_xml::events::Event as XmlEvent;
use std::collections::HashMap;
use std::io::Cursor;
use wdconv_core::text::percent_decode;
use wdconv_core::{Direction, Error, Limits, Report, Result};
use zip::ZipArchive;

/// Publication-level metadata extracted from an EPUB OPF package document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EpubMetadata {
    pub title: Option<String>,
    pub authors: Vec<String>,
    pub language: Option<String>,
    pub identifier: Option<String>,
    pub modified: Option<String>,
    pub direction: Direction,
    pub rendition_layout: Option<String>,
}

/// An item declared in the OPF `<manifest>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestItem {
    pub id: String,
    /// Archive-root-relative normalized path (e.g. `OEBPS/ch01.xhtml`).
    pub href: String,
    pub media_type: String,
    pub properties: Vec<String>,
}

/// An itemref in the OPF `<spine>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpineItem {
    pub idref: String,
    pub linear: bool,
    pub properties: Vec<String>,
}

/// Parsed OPF package metadata, manifest, and spine.
#[derive(Debug, Clone, Default)]
pub struct OpfPackage {
    pub opf_path: String,
    pub opf_dir: String,
    pub meta: EpubMetadata,
    pub manifest: HashMap<String, ManifestItem>,
    pub spine: Vec<SpineItem>,
    pub toc_ncx_id: Option<String>,
    pub nav_href: Option<String>,
}

fn attr_val(e: &quick_xml::events::BytesStart<'_>, local_name: &str) -> Option<String> {
    for a in e.attributes().flatten() {
        let key = a.key.local_name();
        if key.as_ref() == local_name.as_bytes() {
            if let Ok(v) = a.unescape_value() {
                return Some(v.into_owned());
            }
        }
    }
    None
}

/// Parse `META-INF/container.xml` to locate the primary OPF `<rootfile full-path="..."/>`.
pub fn parse_container_xml(xml: &[u8], source: &str) -> Result<String> {
    let mut reader = XmlReader::from_reader(xml);
    reader.config_mut().trim_text(true);
    loop {
        match reader.read_event() {
            Ok(XmlEvent::Start(e)) | Ok(XmlEvent::Empty(e)) => {
                if e.local_name().as_ref() == b"rootfile" {
                    if let Some(full_path) = attr_val(&e, "full-path") {
                        let trimmed = full_path.trim();
                        if !trimmed.is_empty() {
                            return Ok(trimmed.replace('\\', "/"));
                        }
                    }
                }
            }
            Ok(XmlEvent::Eof) => break,
            Err(e) => {
                return Err(Error::Read {
                    source_name: source.to_string(),
                    message: format!("malformed META-INF/container.xml: {e}"),
                });
            }
            _ => {}
        }
    }
    Err(Error::Read {
        source_name: source.to_string(),
        message: "META-INF/container.xml missing <rootfile full-path>".into(),
    })
}

/// Parse an OPF package document (`content.opf`) into metadata, manifest, and spine.
pub fn parse_opf_xml(xml: &[u8], opf_path: &str, source: &str) -> Result<OpfPackage> {
    let opf_dir = match opf_path.rsplit_once('/') {
        Some((dir, _)) => dir.to_string(),
        None => String::new(),
    };

    let mut pkg = OpfPackage {
        opf_path: opf_path.to_string(),
        opf_dir: opf_dir.clone(),
        ..Default::default()
    };

    let mut reader = XmlReader::from_reader(xml);
    reader.config_mut().trim_text(true);

    let mut in_metadata = false;
    let mut in_manifest = false;
    let mut in_spine = false;
    let mut cur_meta_tag: Option<String> = None;
    let mut cur_meta_prop: Option<String> = None;
    let mut cur_text = String::new();

    loop {
        match reader.read_event() {
            Ok(XmlEvent::Start(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                match local.as_str() {
                    "metadata" => in_metadata = true,
                    "manifest" => in_manifest = true,
                    "spine" => {
                        in_spine = true;
                        if let Some(toc) = attr_val(&e, "toc") {
                            pkg.toc_ncx_id = Some(toc);
                        }
                        if attr_val(&e, "page-progression-direction").as_deref() == Some("rtl") {
                            pkg.meta.direction = Direction::Rtl;
                        }
                    }
                    "item" if in_manifest => {
                        record_manifest_item(&e, &opf_dir, &mut pkg);
                    }
                    "itemref" if in_spine => {
                        record_spine_item(&e, &mut pkg);
                    }
                    tag if in_metadata => {
                        cur_meta_tag = Some(tag.to_string());
                        cur_meta_prop = attr_val(&e, "property");
                        cur_text.clear();
                    }
                    _ => {}
                }
            }
            Ok(XmlEvent::Empty(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                match local.as_str() {
                    "item" if in_manifest => record_manifest_item(&e, &opf_dir, &mut pkg),
                    "itemref" if in_spine => record_spine_item(&e, &mut pkg),
                    _ => {}
                }
            }
            Ok(XmlEvent::Text(t)) if cur_meta_tag.is_some() => {
                if let Ok(u) = t.unescape() {
                    cur_text.push_str(&u);
                }
            }
            Ok(XmlEvent::End(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                match local.as_str() {
                    "metadata" => {
                        in_metadata = false;
                        cur_meta_tag = None;
                    }
                    "manifest" => in_manifest = false,
                    "spine" => in_spine = false,
                    tag if in_metadata && cur_meta_tag.as_deref() == Some(tag) => {
                        let val = cur_text.trim().to_string();
                        if !val.is_empty() {
                            match tag {
                                "title" if pkg.meta.title.is_none() => {
                                    pkg.meta.title = Some(val);
                                }
                                "creator" => pkg.meta.authors.push(val),
                                "language" if pkg.meta.language.is_none() => {
                                    pkg.meta.language = Some(val);
                                }
                                "identifier" if pkg.meta.identifier.is_none() => {
                                    pkg.meta.identifier = Some(val);
                                }
                                "meta" => match cur_meta_prop.as_deref() {
                                    Some("dcterms:modified") if pkg.meta.modified.is_none() => {
                                        pkg.meta.modified = Some(val);
                                    }
                                    Some("rendition:layout") => {
                                        pkg.meta.rendition_layout = Some(val);
                                    }
                                    _ => {}
                                },
                                _ => {}
                            }
                        }
                        cur_meta_tag = None;
                        cur_meta_prop = None;
                        cur_text.clear();
                    }
                    _ => {}
                }
            }
            Ok(XmlEvent::Eof) => break,
            Err(e) => {
                return Err(Error::Read {
                    source_name: source.to_string(),
                    message: format!("malformed OPF XML `{opf_path}`: {e}"),
                });
            }
            _ => {}
        }
    }

    Ok(pkg)
}

fn record_manifest_item(
    e: &quick_xml::events::BytesStart<'_>,
    opf_dir: &str,
    pkg: &mut OpfPackage,
) {
    let (Some(id), Some(raw_href)) = (attr_val(e, "id"), attr_val(e, "href")) else {
        return;
    };
    let decoded = percent_decode(raw_href.trim());
    let Some(href) = normalize_archive_rel_path(opf_dir, &decoded) else {
        return;
    };
    let media_type = attr_val(e, "media-type").unwrap_or_default();
    let properties: Vec<String> = attr_val(e, "properties")
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_string)
        .collect();
    if properties.iter().any(|p| p == "nav") && pkg.nav_href.is_none() {
        pkg.nav_href = Some(href.clone());
    }
    pkg.manifest.insert(
        id.clone(),
        ManifestItem {
            id,
            href,
            media_type,
            properties,
        },
    );
}

fn record_spine_item(e: &quick_xml::events::BytesStart<'_>, pkg: &mut OpfPackage) {
    let Some(idref) = attr_val(e, "idref") else {
        return;
    };
    let linear = attr_val(e, "linear").as_deref() != Some("no");
    let properties: Vec<String> = attr_val(e, "properties")
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_string)
        .collect();
    pkg.spine.push(SpineItem {
        idref,
        linear,
        properties,
    });
}

/// Extract `META-INF/container.xml` and the OPF package from raw `.epub` bytes with R-5/R-6 checks.
pub fn inspect_epub_package(
    bytes: &[u8],
    limits: &Limits,
    report: &Report,
    source: &str,
) -> Result<OpfPackage> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|e| Error::Read {
        source_name: source.to_string(),
        message: format!("invalid epub zip archive: {e}"),
    })?;
    check_archive_len(&archive, limits, "epub")?;

    let max_entry_bytes = limits.max_file_bytes.max(1024);
    let mut total_remaining = max_entry_bytes.saturating_mul(4);

    let container_bytes = {
        let mut found = None;
        for i in 0..archive.len() {
            let entry = archive.by_index(i).map_err(|e| Error::Read {
                source_name: source.to_string(),
                message: format!("failed reading zip entry {i}: {e}"),
            })?;
            let name = entry.name().replace('\\', "/");
            if !validate_entry_headers(
                &entry,
                &name,
                max_entry_bytes,
                total_remaining,
                source,
                report,
                "epub",
            )? {
                continue;
            }
            if name == "META-INF/container.xml" {
                found = Some(read_bounded_entry(
                    entry,
                    max_entry_bytes,
                    &mut total_remaining,
                    source,
                    &name,
                )?);
                break;
            }
        }
        found.ok_or_else(|| Error::Read {
            source_name: source.to_string(),
            message: "missing META-INF/container.xml in epub archive".into(),
        })?
    };

    let opf_path = parse_container_xml(&container_bytes, source)?;
    let opf_bytes = {
        let mut found = None;
        for i in 0..archive.len() {
            let entry = archive.by_index(i).map_err(|e| Error::Read {
                source_name: source.to_string(),
                message: format!("failed reading zip entry {i}: {e}"),
            })?;
            let name = entry.name().replace('\\', "/");
            if name == opf_path {
                if !validate_entry_headers(
                    &entry,
                    &name,
                    max_entry_bytes,
                    total_remaining,
                    source,
                    report,
                    "epub",
                )? {
                    continue;
                }
                found = Some(read_bounded_entry(
                    entry,
                    max_entry_bytes,
                    &mut total_remaining,
                    source,
                    &name,
                )?);
                break;
            }
        }
        found.ok_or_else(|| Error::Read {
            source_name: source.to_string(),
            message: format!("missing OPF package `{opf_path}` in epub archive"),
        })?
    };

    parse_opf_xml(&opf_bytes, &opf_path, source)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        let mut zw = ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, data) in entries {
            zw.start_file(*name, opts).unwrap();
            zw.write_all(data).unwrap();
        }
        zw.finish().unwrap();
        buf.into_inner()
    }

    #[test]
    fn parses_container_and_opf_metadata_manifest_spine() {
        let container = br#"<?xml version="1.0" encoding="UTF-8"?>
        <container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
          <rootfiles>
            <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
          </rootfiles>
        </container>"#;

        let opf = br#"<?xml version="1.0" encoding="UTF-8"?>
        <package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
          <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
            <dc:title>Test Book</dc:title>
            <dc:creator>Alice</dc:creator>
            <dc:creator>Bob</dc:creator>
            <dc:language>ar</dc:language>
            <dc:identifier id="uid">urn:uuid:1234</dc:identifier>
            <meta property="dcterms:modified">2026-01-01T00:00:00Z</meta>
          </metadata>
          <manifest>
            <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
            <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
            <item id="ch1" href="text/ch01.xhtml" media-type="application/xhtml+xml"/>
            <item id="ch2" href="text/ch02.xhtml" media-type="application/xhtml+xml"/>
          </manifest>
          <spine toc="ncx" page-progression-direction="rtl">
            <itemref idref="nav" linear="no"/>
            <itemref idref="ch1"/>
            <itemref idref="ch2"/>
          </spine>
        </package>"#;

        let epub = make_zip(&[
            ("META-INF/container.xml", container),
            ("OEBPS/content.opf", opf),
        ]);
        let limits = Limits::default();
        let report = Report::new();
        let pkg = inspect_epub_package(&epub, &limits, &report, "book.epub").unwrap();

        assert_eq!(pkg.opf_path, "OEBPS/content.opf");
        assert_eq!(pkg.opf_dir, "OEBPS");
        assert_eq!(pkg.meta.title.as_deref(), Some("Test Book"));
        assert_eq!(pkg.meta.authors, vec!["Alice", "Bob"]);
        assert_eq!(pkg.meta.language.as_deref(), Some("ar"));
        assert_eq!(pkg.meta.identifier.as_deref(), Some("urn:uuid:1234"));
        assert_eq!(pkg.meta.direction, Direction::Rtl);
        assert_eq!(pkg.nav_href.as_deref(), Some("OEBPS/nav.xhtml"));
        assert_eq!(pkg.toc_ncx_id.as_deref(), Some("ncx"));
        assert_eq!(pkg.spine.len(), 3);
        assert!(!pkg.spine[0].linear);
        assert!(pkg.spine[1].linear);
        assert_eq!(pkg.manifest["ch1"].href, "OEBPS/text/ch01.xhtml");
    }

    #[test]
    fn rejects_missing_container_or_opf() {
        let epub = make_zip(&[("mimetype", b"application/epub+zip")]);
        let err = inspect_epub_package(&epub, &Limits::default(), &Report::new(), "bad.epub")
            .expect_err("expected error");
        assert!(err.to_string().contains("missing META-INF/container.xml"));
    }
}
