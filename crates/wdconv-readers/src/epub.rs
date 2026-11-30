//! Streaming EPUB 2 / EPUB 3 archive reader producing IR event streams (M17).

use crate::archive::{
    check_archive_len, normalize_archive_rel_path, read_bounded_entry, validate_entry_headers,
};
use crate::common::ReadCtx;
use crate::html::read_html_with_resolver;
use bumpalo::Bump;
use quick_xml::Reader as XmlReader;
use quick_xml::events::Event as XmlEvent;
use std::collections::HashMap;
use std::io::Cursor;
use wdconv_core::text::{percent_decode, url_has_scheme};
use wdconv_core::{Direction, Error, Limits, Report, Result};
use wdconv_ir::ReadOutput;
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

/// A hierarchical TOC navigation entry parsed from `nav.xhtml` or `toc.ncx`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavEntry {
    pub title: String,
    pub href: String,
    pub children: Vec<NavEntry>,
}

fn dir_of(path: &str) -> &str {
    path.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

fn resolve_nav_href(base_dir: &str, raw_href: &str) -> String {
    let trimmed = raw_href.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let (path_part, frag) = match trimmed.split_once('#') {
        Some((p, f)) => (p, Some(f)),
        None => (trimmed, None),
    };
    let decoded = percent_decode(path_part);
    let norm = normalize_archive_rel_path(base_dir, &decoded).unwrap_or_default();
    match frag {
        Some(f) if !f.is_empty() => format!("{norm}#{f}"),
        _ => norm,
    }
}

/// Parse an EPUB 3 `nav.xhtml` document into a hierarchical TOC tree.
/// Prefers `<nav epub:type="toc">`, falling back to the first `<nav>` with an `<ol>`.
pub fn parse_nav_xhtml(xml: &[u8], nav_path: &str) -> Vec<NavEntry> {
    let nav_dir = dir_of(nav_path);
    let mut reader = XmlReader::from_reader(xml);
    reader.config_mut().trim_text(true);

    let mut toc_entries: Option<Vec<NavEntry>> = None;
    let mut first_entries: Option<Vec<NavEntry>> = None;

    let mut in_nav = false;
    let mut nav_is_toc = false;
    let mut nav_depth: usize = 0;
    let mut li_stack: Vec<NavEntry> = Vec::new();
    let mut in_a = false;
    let mut a_href = String::new();
    let mut a_text = String::new();

    loop {
        match reader.read_event() {
            Ok(XmlEvent::Start(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                if !in_nav {
                    if local == "nav" {
                        in_nav = true;
                        nav_depth = 1;
                        nav_is_toc = attr_val(&e, "type")
                            .is_some_and(|t| t.split_whitespace().any(|w| w == "toc"));
                        li_stack.clear();
                    }
                    continue;
                }
                nav_depth += 1;
                match local.as_str() {
                    "li" => li_stack.push(NavEntry {
                        title: String::new(),
                        href: String::new(),
                        children: Vec::new(),
                    }),
                    "a" if !li_stack.is_empty() => {
                        in_a = true;
                        a_href = attr_val(&e, "href").unwrap_or_default();
                        a_text.clear();
                    }
                    _ => {}
                }
            }
            Ok(XmlEvent::Text(t)) if in_a => {
                if let Ok(u) = t.unescape() {
                    a_text.push_str(&u);
                }
            }
            Ok(XmlEvent::End(e)) if in_nav => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                match local.as_str() {
                    "a" if in_a => {
                        in_a = false;
                        if let Some(top) = li_stack.last_mut() {
                            if top.href.is_empty() {
                                top.title = a_text.split_whitespace().collect::<Vec<_>>().join(" ");
                                top.href = resolve_nav_href(nav_dir, &a_href);
                            }
                        }
                    }
                    "li" => {
                        if let Some(done) = li_stack.pop() {
                            if let Some(parent) = li_stack.last_mut() {
                                parent.children.push(done);
                            } else if !done.title.is_empty() || !done.children.is_empty() {
                                if nav_is_toc {
                                    toc_entries.get_or_insert_with(Vec::new).push(done);
                                } else if first_entries.is_none() || !toc_entries.is_some() {
                                    first_entries.get_or_insert_with(Vec::new).push(done);
                                }
                            }
                        }
                    }
                    _ => {}
                }
                nav_depth -= 1;
                if nav_depth == 0 {
                    in_nav = false;
                    if nav_is_toc && toc_entries.as_ref().is_some_and(|v| !v.is_empty()) {
                        break;
                    }
                }
            }
            Ok(XmlEvent::Eof) | Err(_) => break,
            _ => {}
        }
    }

    toc_entries
        .filter(|v| !v.is_empty())
        .or(first_entries)
        .unwrap_or_default()
}

/// Parse an EPUB 2 `toc.ncx` document into a hierarchical TOC tree.
pub fn parse_toc_ncx(xml: &[u8], ncx_path: &str) -> Vec<NavEntry> {
    let ncx_dir = dir_of(ncx_path);
    let mut reader = XmlReader::from_reader(xml);
    reader.config_mut().trim_text(true);

    let mut roots: Vec<NavEntry> = Vec::new();
    let mut stack: Vec<NavEntry> = Vec::new();
    let mut in_nav_map = false;
    let mut in_nav_label = false;
    let mut in_text = false;
    let mut label_buf = String::new();

    loop {
        match reader.read_event() {
            Ok(XmlEvent::Start(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                match local.as_str() {
                    "navMap" => in_nav_map = true,
                    "navPoint" if in_nav_map => stack.push(NavEntry {
                        title: String::new(),
                        href: String::new(),
                        children: Vec::new(),
                    }),
                    "navLabel" if !stack.is_empty() => in_nav_label = true,
                    "text" if in_nav_label => {
                        in_text = true;
                        label_buf.clear();
                    }
                    "content" if !stack.is_empty() => {
                        if let Some(src) = attr_val(&e, "src") {
                            if let Some(top) = stack.last_mut() {
                                top.href = resolve_nav_href(ncx_dir, &src);
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(XmlEvent::Empty(e)) if !stack.is_empty() => {
                if e.local_name().as_ref() == b"content" {
                    if let Some(src) = attr_val(&e, "src") {
                        if let Some(top) = stack.last_mut() {
                            top.href = resolve_nav_href(ncx_dir, &src);
                        }
                    }
                }
            }
            Ok(XmlEvent::Text(t)) if in_text => {
                if let Ok(u) = t.unescape() {
                    label_buf.push_str(&u);
                }
            }
            Ok(XmlEvent::End(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                match local.as_str() {
                    "navMap" => in_nav_map = false,
                    "text" if in_text => {
                        in_text = false;
                        if let Some(top) = stack.last_mut() {
                            top.title = label_buf.split_whitespace().collect::<Vec<_>>().join(" ");
                        }
                    }
                    "navLabel" => in_nav_label = false,
                    "navPoint" if in_nav_map => {
                        if let Some(done) = stack.pop() {
                            if let Some(parent) = stack.last_mut() {
                                parent.children.push(done);
                            } else {
                                roots.push(done);
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(XmlEvent::Eof) | Err(_) => break,
            _ => {}
        }
    }
    roots
}

/// Returns `true` if a spine item is fixed-layout pre-paginated.
pub fn is_fixed_layout_item(pkg: &OpfPackage, item: &SpineItem) -> bool {
    if item
        .properties
        .iter()
        .any(|p| p == "rendition:layout-pre-paginated")
    {
        return true;
    }
    pkg.meta.rendition_layout.as_deref() == Some("pre-paginated")
        && !item
            .properties
            .iter()
            .any(|p| p == "rendition:layout-reflowable")
}

/// Return linear, reflowable spine items in reading order without emitting diagnostics.
pub fn spine_chapters(pkg: &OpfPackage) -> Vec<&ManifestItem> {
    let mut out = Vec::new();
    for s in &pkg.spine {
        if !s.linear || is_fixed_layout_item(pkg, s) {
            continue;
        }
        if let Some(item) = pkg.manifest.get(&s.idref) {
            out.push(item);
        }
    }
    out
}

/// Filter linear spine items into manifest entries, skipping fixed-layout items with a diagnostic.
pub fn resolve_spine_items<'a>(
    pkg: &'a OpfPackage,
    report: &Report,
    source: &str,
) -> Vec<&'a ManifestItem> {
    let mut out = Vec::new();
    for s in &pkg.spine {
        if !s.linear {
            continue;
        }
        if is_fixed_layout_item(pkg, s) {
            report.warn(
                "epub-fixed-layout-skipped",
                source,
                format!(
                    "fixed-layout pre-paginated spine item `{}` skipped",
                    s.idref
                ),
            );
            continue;
        }
        if let Some(item) = pkg.manifest.get(&s.idref) {
            out.push(item);
        }
    }
    out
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
            let name = entry
                .name()
                .map_err(|e| Error::Read {
                    source_name: source.to_string(),
                    message: format!("invalid zip entry name at index {i}: {e}"),
                })?
                .replace('\\', "/");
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
            let name = entry
                .name()
                .map_err(|e| Error::Read {
                    source_name: source.to_string(),
                    message: format!("invalid zip entry name at index {i}: {e}"),
                })?
                .replace('\\', "/");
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

/// Bounds-checked, extracted EPUB archive with parsed OPF, TOC navigation, and file map.
#[derive(Debug)]
pub struct SafeEpubArchive {
    pub package: OpfPackage,
    pub nav: Vec<NavEntry>,
    pub files: HashMap<String, Vec<u8>>,
}

/// Extract an entire `.epub` archive into memory with R-5 (zip bomb) and R-6 (path traversal) checks.
pub fn extract_safe_epub(
    bytes: &[u8],
    limits: &Limits,
    report: &Report,
    source: &str,
) -> Result<SafeEpubArchive> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|e| Error::Read {
        source_name: source.to_string(),
        message: format!("invalid epub zip archive: {e}"),
    })?;
    check_archive_len(&archive, limits, "epub")?;

    let max_entry_bytes = limits.max_file_bytes.max(1024);
    let mut total_remaining = max_entry_bytes.saturating_mul(4);
    let mut files: HashMap<String, Vec<u8>> = HashMap::new();

    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|e| Error::Read {
            source_name: source.to_string(),
            message: format!("failed reading zip entry {i}: {e}"),
        })?;
        let name = entry
            .name()
            .map_err(|e| Error::Read {
                source_name: source.to_string(),
                message: format!("invalid zip entry name at index {i}: {e}"),
            })?
            .replace('\\', "/");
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
        let data = read_bounded_entry(entry, max_entry_bytes, &mut total_remaining, source, &name)?;
        files.insert(name, data);
    }

    let container_bytes = files
        .get("META-INF/container.xml")
        .ok_or_else(|| Error::Read {
            source_name: source.to_string(),
            message: "missing META-INF/container.xml in epub archive".into(),
        })?;
    let opf_path = parse_container_xml(container_bytes, source)?;
    let opf_bytes = files.get(&opf_path).ok_or_else(|| Error::Read {
        source_name: source.to_string(),
        message: format!("missing OPF package `{opf_path}` in epub archive"),
    })?;
    let package = parse_opf_xml(opf_bytes, &opf_path, source)?;

    let mut nav = package
        .nav_href
        .as_deref()
        .and_then(|href| files.get(href).map(|b| parse_nav_xhtml(b, href)))
        .unwrap_or_default();

    if nav.is_empty() {
        if let Some(ncx_item) = package
            .toc_ncx_id
            .as_deref()
            .and_then(|id| package.manifest.get(id))
        {
            if let Some(ncx_bytes) = files.get(&ncx_item.href) {
                nav = parse_toc_ncx(ncx_bytes, &ncx_item.href);
            }
        }
    }

    Ok(SafeEpubArchive {
        package,
        nav,
        files,
    })
}

fn find_nav_title<'a>(entries: &'a [NavEntry], target_href: &str) -> Option<&'a str> {
    for e in entries {
        let base = e.href.split('#').next().unwrap_or("");
        if base == target_href && !e.title.is_empty() {
            return Some(&e.title);
        }
        if let Some(t) = find_nav_title(&e.children, target_href) {
            return Some(t);
        }
    }
    None
}

/// Stream a single linear, reflowable spine chapter from a [`SafeEpubArchive`] through `read_html`.
pub fn read_epub_spine_chapter<'a>(
    arena: &'a Bump,
    archive: &SafeEpubArchive,
    spine_index: usize,
    ctx: &'a ReadCtx<'a>,
) -> Result<ReadOutput<'a>> {
    let chapters = spine_chapters(&archive.package);
    let item = chapters.get(spine_index).ok_or_else(|| Error::Read {
        source_name: ctx.source.to_string(),
        message: format!(
            "epub spine index {spine_index} out of bounds ({} chapters)",
            chapters.len()
        ),
    })?;
    let raw_bytes = archive.files.get(&item.href).ok_or_else(|| Error::Read {
        source_name: ctx.source.to_string(),
        message: format!("missing spine chapter `{}` in epub archive", item.href),
    })?;
    let html_str = String::from_utf8_lossy(raw_bytes);
    let chapter_dir = dir_of(&item.href);

    let mut out = read_html_with_resolver(arena, &html_str, ctx, &|c, raw_src| {
        let trimmed = raw_src.trim();
        if trimmed.is_empty() || url_has_scheme(trimmed) {
            return None;
        }
        let decoded = percent_decode(trimmed.split(['#', '?']).next().unwrap_or(""));
        let Some(arch_path) = normalize_archive_rel_path(chapter_dir, &decoded) else {
            c.report.warn(
                "image-outside-root",
                c.source,
                format!("epub image escapes archive root: {decoded}"),
            );
            return Some(String::new());
        };
        let Some(img_bytes) = archive.files.get(&arch_path) else {
            c.report.warn(
                "image-missing",
                c.source,
                format!("epub image not found: {arch_path}"),
            );
            return Some(String::new());
        };
        let ext = arch_path.rsplit('.').next().unwrap_or("png");
        match c
            .assets
            .register_bytes(img_bytes.clone(), ext, c.limits.max_image_bytes)
        {
            Ok(asset_url) => Some(asset_url),
            Err(e) => {
                c.report.warn("image-rejected", c.source, e.to_string());
                Some(String::new())
            }
        }
    });

    if out.meta.title.is_none() {
        if let Some(t) = find_nav_title(&archive.nav, &item.href) {
            out.meta.title = Some(t.to_string());
        }
    }
    Ok(out)
}

/// Convenience wrapper to extract and read a single spine chapter from raw `.epub` bytes.
pub fn read_epub_chapter_from_bytes<'a>(
    arena: &'a Bump,
    bytes: &[u8],
    spine_index: usize,
    ctx: &'a ReadCtx<'a>,
) -> Result<ReadOutput<'a>> {
    let archive = extract_safe_epub(bytes, ctx.limits, ctx.report, ctx.source)?;
    read_epub_spine_chapter(arena, &archive, spine_index, ctx)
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

    #[test]
    fn parses_epub3_nav_xhtml_nested() {
        let nav = br#"<?xml version="1.0" encoding="UTF-8"?>
        <html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
          <body>
            <nav epub:type="toc" id="toc">
              <ol>
                <li><a href="text/ch01.xhtml">Chapter One</a>
                  <ol>
                    <li><a href="text/ch01.xhtml#sec1">Section 1.1</a></li>
                  </ol>
                </li>
                <li><a href="text/ch02.xhtml">Chapter Two</a></li>
              </ol>
            </nav>
          </body>
        </html>"#;

        let toc = parse_nav_xhtml(nav, "OEBPS/nav.xhtml");
        assert_eq!(toc.len(), 2);
        assert_eq!(toc[0].title, "Chapter One");
        assert_eq!(toc[0].href, "OEBPS/text/ch01.xhtml");
        assert_eq!(toc[0].children.len(), 1);
        assert_eq!(toc[0].children[0].title, "Section 1.1");
        assert_eq!(toc[0].children[0].href, "OEBPS/text/ch01.xhtml#sec1");
        assert_eq!(toc[1].href, "OEBPS/text/ch02.xhtml");
    }

    #[test]
    fn parses_epub2_toc_ncx_fallback() {
        let ncx = br#"<?xml version="1.0" encoding="UTF-8"?>
        <ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
          <navMap>
            <navPoint id="np-1" playOrder="1">
              <navLabel><text>Part I</text></navLabel>
              <content src="ch01.html"/>
              <navPoint id="np-2" playOrder="2">
                <navLabel><text>Sub</text></navLabel>
                <content src="ch01.html#s1"/>
              </navPoint>
            </navPoint>
          </navMap>
        </ncx>"#;

        let toc = parse_toc_ncx(ncx, "OEBPS/toc.ncx");
        assert_eq!(toc.len(), 1);
        assert_eq!(toc[0].title, "Part I");
        assert_eq!(toc[0].href, "OEBPS/ch01.html");
        assert_eq!(toc[0].children[0].title, "Sub");
        assert_eq!(toc[0].children[0].href, "OEBPS/ch01.html#s1");
    }

    #[test]
    fn skips_fixed_layout_spine_items_with_diagnostic() {
        let opf = br#"<?xml version="1.0" encoding="UTF-8"?>
        <package xmlns="http://www.idpf.org/2007/opf" version="3.0">
          <metadata><meta property="rendition:layout">reflowable</meta></metadata>
          <manifest>
            <item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
            <item id="fxl" href="cover_fxl.xhtml" media-type="application/xhtml+xml"/>
          </manifest>
          <spine>
            <itemref idref="fxl" properties="rendition:layout-pre-paginated"/>
            <itemref idref="c1"/>
          </spine>
        </package>"#;

        let pkg = parse_opf_xml(opf, "OEBPS/content.opf", "fxl.epub").unwrap();
        let report = Report::new();
        let items = resolve_spine_items(&pkg, &report, "fxl.epub");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "c1");
        let diags = report.into_diagnostics();
        assert!(diags.iter().any(|d| d.code == "epub-fixed-layout-skipped"));
    }

    #[test]
    fn streams_spine_chapters_and_registers_archive_images() {
        use std::path::Path;
        use wdconv_assets::AssetStore;
        use wdconv_core::RawPolicy;
        use wdconv_ir::{Atom, Event, Tag};

        let container = br#"<?xml version="1.0" encoding="UTF-8"?>
        <container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
          <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
        </container>"#;
        let opf = br#"<?xml version="1.0" encoding="UTF-8"?>
        <package xmlns="http://www.idpf.org/2007/opf" version="3.0">
          <metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Pic Book</dc:title></metadata>
          <manifest>
            <item id="ch1" href="text/ch01.xhtml" media-type="application/xhtml+xml"/>
            <item id="img1" href="images/fig.png" media-type="image/png"/>
          </manifest>
          <spine><itemref idref="ch1"/></spine>
        </package>"#;
        let ch1 = br#"<?xml version="1.0" encoding="UTF-8"?>
        <html xmlns="http://www.w3.org/1999/xhtml"><body>
          <h1>First Chapter</h1>
          <p>See <img src="../images/fig.png" alt="Diagram"/></p>
        </body></html>"#;
        let fake_png = b"\x89PNG\r\n\x1a\n";

        let epub = make_zip(&[
            ("META-INF/container.xml", container),
            ("OEBPS/content.opf", opf),
            ("OEBPS/text/ch01.xhtml", ch1),
            ("OEBPS/images/fig.png", fake_png),
        ]);

        let assets = AssetStore::new();
        let report = Report::new();
        let limits = Limits::default();
        let ctx = ReadCtx {
            assets: &assets,
            report: &report,
            root: Path::new("."),
            base_dir: Path::new("."),
            limits: &limits,
            raw: RawPolicy::Strip,
            source: "pic.epub",
        };
        let arena = Bump::new();
        let out = read_epub_chapter_from_bytes(&arena, &epub, 0, &ctx).unwrap();
        assert_eq!(out.meta.title.as_deref(), Some("First Chapter"));
        let evs: Vec<_> = out.events.map(|r| r.unwrap()).collect();
        assert!(
            evs.iter()
                .any(|e| matches!(e, Event::Start(Tag::Image { .. })))
        );
        assert!(
            evs.iter()
                .any(|e| matches!(e, Event::Atom(Atom::Text("Diagram"))))
        );
        assert_eq!(assets.list().len(), 1);
    }

    #[test]
    fn rejects_path_traversal_and_zip_bomb_in_epub() {
        let evil = make_zip(&[("../evil.xml", b"<x/>")]);
        let err = extract_safe_epub(&evil, &Limits::default(), &Report::new(), "evil.epub")
            .expect_err("expected path traversal error");
        assert!(err.to_string().contains("unsafe archive entry path"));

        let container = br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="content.opf"/></rootfiles></container>"#;
        let big = vec![b'A'; 4096];
        let bomb = make_zip(&[("META-INF/container.xml", container), ("big.txt", &big)]);
        let tiny_limits = Limits {
            max_file_bytes: 1024,
            ..Limits::default()
        };
        let err = extract_safe_epub(&bomb, &tiny_limits, &Report::new(), "bomb.epub")
            .expect_err("expected size limit error");
        assert!(matches!(err, Error::Limit(_)));
    }
}
