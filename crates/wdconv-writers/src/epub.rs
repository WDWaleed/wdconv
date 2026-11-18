//! Streaming EPUB 3.3 packager.

use crate::provider::{BookPlan, ChapterProvider, WriteSeek, WriteSummary};
use crate::xhtml::{render_body, safe_id, HrefMap, RenderCtx};
use std::collections::HashMap;
use std::io::{BufWriter, Read, Write};
use uuid::Uuid;
use wdconv_assets::{AssetData, AssetStore};
use wdconv_core::text::{humanize, xml_attr, xml_text};
use wdconv_core::{Direction, Error, RawPolicy, Report, Result};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

#[derive(Debug, Clone)]
pub struct EpubOptions {
    /// Extra CSS appended after the built-in stylesheet.
    pub custom_css: Option<String>,
    pub raw: RawPolicy,
    /// `dcterms:modified` value (`YYYY-MM-DDThh:mm:ssZ`). Resolved by the caller from
    /// `Metadata::modified`, `SOURCE_DATE_EPOCH` or the clock, so this crate stays pure.
    pub modified: String,
}

impl Default for EpubOptions {
    fn default() -> Self {
        Self {
            custom_css: None,
            raw: RawPolicy::default(),
            modified: "1970-01-01T00:00:00Z".to_string(),
        }
    }
}


const BASE_CSS: &str = "body{line-height:1.5;margin:1em}\nimg{max-width:100%;height:auto}\npre{white-space:pre-wrap;overflow-wrap:anywhere}\ntable{border-collapse:collapse}\nth,td{border:1px solid #888;padding:.25em .5em}\n.callout{border-left:4px solid #888;padding:.25em 1em;margin:1em 0}\n.line{display:block}\n.missing-image{font-style:italic}\n.math.display{display:block;text-align:center}\n";

fn wz(e: zip::result::ZipError) -> Error {
    Error::Write(format!("zip: {e}"))
}
fn wio(e: std::io::Error) -> Error {
    Error::Write(e.to_string())
}

fn fixed_time() -> DateTime {
    DateTime::from_date_and_time(1980, 1, 1, 0, 0, 0).expect("valid DOS date")
}
fn deflated() -> SimpleFileOptions {
    SimpleFileOptions::default().compression_method(CompressionMethod::Deflated).compression_level(Some(6)).last_modified_time(fixed_time())
}
fn stored() -> SimpleFileOptions {
    SimpleFileOptions::default().compression_method(CompressionMethod::Stored).last_modified_time(fixed_time())
}

fn chapter_file(index: usize) -> String {
    format!("ch{:04}.xhtml", index + 1)
}

/// TOC node: directories are parents without their own page.
struct TocNode {
    label: String,
    href: Option<String>,
    children: Vec<TocNode>,
}

fn build_toc(plan: &BookPlan, titles: &[String]) -> Vec<TocNode> {
    let mut roots: Vec<TocNode> = Vec::new();
    for (i, ch) in plan.chapters.iter().enumerate() {
        let mut level = &mut roots;
        for d in &ch.dirs {
            let label = humanize(d);
            let reuse = level.last().is_some_and(|n| n.href.is_none() && n.label == label);
            if !reuse {
                level.push(TocNode { label, href: None, children: Vec::new() });
            }
            level = &mut level.last_mut().expect("just pushed").children;
        }
        level.push(TocNode { label: titles[i].clone(), href: Some(format!("text/{}", chapter_file(i))), children: Vec::new() });
    }
    roots
}

fn first_href(n: &TocNode) -> Option<&str> {
    n.href.as_deref().or_else(|| n.children.iter().find_map(first_href))
}

fn nav_list(nodes: &[TocNode], out: &mut String) {
    out.push_str("<ol>\n");
    for n in nodes {
        out.push_str("<li>");
        match &n.href {
            Some(h) => out.push_str(&format!("<a href=\"{}\">{}</a>", xml_attr(h), xml_text(&n.label))),
            None => out.push_str(&format!("<span>{}</span>", xml_text(&n.label))),
        }
        if !n.children.is_empty() {
            out.push('\n');
            nav_list(&n.children, out);
        }
        out.push_str("</li>\n");
    }
    out.push_str("</ol>\n");
}

/// NCX rule: navPoints that refer to the same target must carry the same `playOrder`. A directory
/// node points at its first descendant page, so it shares that page's number.
fn ncx_points(nodes: &[TocNode], out: &mut String, orders: &mut HashMap<String, usize>, ids: &mut usize, depth: usize, max_depth: &mut usize) {
    *max_depth = (*max_depth).max(depth);
    for n in nodes {
        *ids += 1;
        let src = first_href(n).unwrap_or("").to_string();
        let next = orders.len() + 1;
        let order = *orders.entry(src.clone()).or_insert(next);
        out.push_str(&format!(
            "<navPoint id=\"np{}\" playOrder=\"{order}\"><navLabel><text>{}</text></navLabel><content src=\"{}\"/>\n",
            *ids,
            xml_text(&n.label),
            xml_attr(&src)
        ));
        ncx_points(&n.children, out, orders, ids, depth + 1, max_depth);
        out.push_str("</navPoint>\n");
    }
}

fn identifier(plan: &BookPlan) -> String {
    if let Some(id) = plan.meta.identifier.as_ref().filter(|s| !s.trim().is_empty()) {
        return id.trim().to_string();
    }
    // Deterministic UUIDv5 over the plan (title, authors, chapter list) — never random (S-13).
    let mut name = plan.meta.title.clone();
    for a in &plan.meta.authors {
        name.push('\u{1f}');
        name.push_str(a);
    }
    for c in &plan.chapters {
        name.push('\u{1e}');
        name.push_str(&c.dirs.join("/"));
        name.push('/');
        name.push_str(&c.stem);
    }
    format!("urn:uuid:{}", Uuid::new_v5(&Uuid::NAMESPACE_URL, name.as_bytes()))
}

pub fn write_epub(
    provider: &dyn ChapterProvider,
    plan: &BookPlan,
    assets: &AssetStore,
    opts: &EpubOptions,
    report: &Report,
    sink: &mut dyn WriteSeek,
) -> Result<WriteSummary> {
    if plan.chapters.is_empty() {
        return Err(Error::Write("no chapters to write".into()));
    }
    let mut zip = ZipWriter::new(sink);

    // `mimetype` must be the first entry, stored, with no extra field (name at offset 30).
    zip.start_file("mimetype", stored()).map_err(wz)?;
    zip.write_all(b"application/epub+zip").map_err(wio)?;
    zip.start_file("META-INF/container.xml", deflated()).map_err(wz)?;
    zip.write_all(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\n<rootfiles><rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles>\n</container>\n").map_err(wio)?;
    zip.start_file("OEBPS/styles/main.css", deflated()).map_err(wz)?;
    zip.write_all(BASE_CSS.as_bytes()).map_err(wio)?;
    if let Some(css) = &opts.custom_css {
        zip.write_all(css.as_bytes()).map_err(wio)?;
    }

    // link map: (dirs/stem) -> chapter file, known from the plan alone (no content needed)
    let mut by_key = HashMap::new();
    for (i, c) in plan.chapters.iter().enumerate() {
        let mut parts = c.dirs.clone();
        parts.push(c.stem.clone());
        by_key.insert(parts.join("/"), chapter_file(i));
    }
    let hrefs = HrefMap { by_key };

    let dir_attr = if plan.meta.direction == Direction::Rtl { "rtl" } else { "ltr" };
    let mut titles: Vec<String> = Vec::with_capacity(plan.chapters.len());
    for (i, entry) in plan.chapters.iter().enumerate() {
        zip.start_file(format!("OEBPS/text/{}", chapter_file(i)), deflated()).map_err(wz)?;
        let source = entry.source.display().to_string();
        let ctx = RenderCtx { report, source: &source, raw: opts.raw, hrefs: &hrefs, chapter_dirs: &entry.dirs };
        let mut title = String::new();
        provider.with_chapter(entry, &mut |out| {
            title = out.meta.title.clone().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| humanize(&entry.stem));
            let lang = out.meta.language.clone().unwrap_or_else(|| plan.meta.language.clone());
            let mut w = BufWriter::with_capacity(64 * 1024, &mut zip);
            write!(
                w,
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"{l}\" xml:lang=\"{l}\" dir=\"{dir_attr}\">\n<head>\n<meta charset=\"utf-8\" />\n<title>{t}</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"../styles/main.css\" />\n</head>\n<body>\n",
                l = xml_attr(&lang),
                t = xml_text(&title)
            )
            .map_err(wio)?;
            render_body(out.events, &mut w, &ctx)?;
            w.write_all(b"</body>\n</html>\n").map_err(wio)?;
            w.flush().map_err(wio)
        })?;
        titles.push(title);
    }

    // images (sorted by content hash name => deterministic)
    let all_assets = assets.list();
    let mut buf = vec![0u8; 64 * 1024];
    for a in &all_assets {
        let opts_a = if a.media_type == "image/svg+xml" { deflated() } else { stored() };
        zip.start_file(format!("OEBPS/images/{}", a.name), opts_a).map_err(wz)?;
        let mut r: Box<dyn Read> = match &a.data {
            AssetData::File(_) | AssetData::Bytes(_) => AssetStore::open(a)?,
        };
        loop {
            let n = r.read(&mut buf).map_err(wio)?;
            if n == 0 {
                break;
            }
            zip.write_all(&buf[..n]).map_err(wio)?;
        }
    }

    let toc = build_toc(plan, &titles);
    let ident = identifier(plan);

    // nav.xhtml
    let mut nav = String::new();
    nav_list(&toc, &mut nav);
    zip.start_file("OEBPS/nav.xhtml", deflated()).map_err(wz)?;
    write!(
        zip,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"{l}\" xml:lang=\"{l}\" dir=\"{dir_attr}\">\n<head>\n<meta charset=\"utf-8\" />\n<title>{t}</title>\n</head>\n<body>\n<nav epub:type=\"toc\" id=\"toc\">\n<h1>{t}</h1>\n{nav}</nav>\n</body>\n</html>\n",
        l = xml_attr(&plan.meta.language),
        t = xml_text(&plan.meta.title)
    )
    .map_err(wio)?;

    // toc.ncx (legacy readers)
    let mut points = String::new();
    let (mut orders, mut ids, mut depth) = (HashMap::new(), 0usize, 1usize);
    ncx_points(&toc, &mut points, &mut orders, &mut ids, 1, &mut depth);
    zip.start_file("OEBPS/toc.ncx", deflated()).map_err(wz)?;
    write!(
        zip,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\" version=\"2005-1\">\n<head>\n<meta name=\"dtb:uid\" content=\"{id}\"/>\n<meta name=\"dtb:depth\" content=\"{depth}\"/>\n<meta name=\"dtb:totalPageCount\" content=\"0\"/>\n<meta name=\"dtb:maxPageNumber\" content=\"0\"/>\n</head>\n<docTitle><text>{t}</text></docTitle>\n<navMap>\n{points}</navMap>\n</ncx>\n",
        id = xml_attr(&ident),
        t = xml_text(&plan.meta.title)
    )
    .map_err(wio)?;

    // content.opf
    let mut opf = String::new();
    opf.push_str(&format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"bookid\" xml:lang=\"{}\" dir=\"{dir_attr}\">\n<metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n<dc:identifier id=\"bookid\">{}</dc:identifier>\n<dc:title>{}</dc:title>\n<dc:language>{}</dc:language>\n",
        xml_attr(&plan.meta.language),
        xml_text(&ident),
        xml_text(&plan.meta.title),
        xml_text(&plan.meta.language)
    ));
    for a in &plan.meta.authors {
        opf.push_str(&format!("<dc:creator>{}</dc:creator>\n", xml_text(a)));
    }
    opf.push_str(&format!("<meta property=\"dcterms:modified\">{}</meta>\n</metadata>\n<manifest>\n", xml_text(&opts.modified)));
    opf.push_str("<item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n<item id=\"ncx\" href=\"toc.ncx\" media-type=\"application/x-dtbncx+xml\"/>\n<item id=\"css\" href=\"styles/main.css\" media-type=\"text/css\"/>\n");
    for i in 0..plan.chapters.len() {
        opf.push_str(&format!("<item id=\"ch{:04}\" href=\"text/{}\" media-type=\"application/xhtml+xml\"/>\n", i + 1, chapter_file(i)));
    }
    for a in &all_assets {
        opf.push_str(&format!(
            "<item id=\"{}\" href=\"images/{}\" media-type=\"{}\"/>\n",
            safe_id(a.name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&a.name)),
            xml_attr(&a.name),
            a.media_type
        ));
    }
    opf.push_str(&format!(
        "</manifest>\n<spine toc=\"ncx\"{}>\n",
        if plan.meta.direction == Direction::Rtl { " page-progression-direction=\"rtl\"" } else { "" }
    ));
    for i in 0..plan.chapters.len() {
        opf.push_str(&format!("<itemref idref=\"ch{:04}\"/>\n", i + 1));
    }
    opf.push_str("</spine>\n</package>\n");
    zip.start_file("OEBPS/content.opf", deflated()).map_err(wz)?;
    zip.write_all(opf.as_bytes()).map_err(wio)?;

    let sink = zip.finish().map_err(wz)?;
    let bytes = sink.stream_position().map_err(wio)?;
    Ok(WriteSummary { chapters: plan.chapters.len(), assets: all_assets.len(), bytes })
}
