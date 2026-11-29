//! Streaming EPUB 3.3 packager — M06 hardening.

use crate::provider::{BookPlan, ChapterProvider, WriteSeek, WriteSummary};
use crate::xhtml::{
    ChapterFlags, HrefMap, RenderCtx, render_bibliography_section, render_body, safe_id,
};
use std::collections::HashMap;
use std::io::{BufWriter, Read, Write};
use std::sync::Arc;
use uuid::Uuid;
use wdconv_academic::bib::{BibPlacement, ResolvedBibliography};
use wdconv_academic::crossref::CrossRefMap;
use wdconv_assets::{AssetData, AssetStore};
use wdconv_core::text::{humanize, xml_attr, xml_text};
use wdconv_core::{Direction, Error, RawPolicy, Report, Result};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

/// Options for the EPUB 3.3 writer.
#[derive(Debug, Clone)]
pub struct EpubOptions {
    /// Extra CSS appended after the built-in stylesheet.
    pub custom_css: Option<String>,
    pub raw: RawPolicy,
    /// `dcterms:modified` value (`YYYY-MM-DDThh:mm:ssZ`). Resolved by the caller from
    /// `Metadata::modified`, `SOURCE_DATE_EPOCH` or the clock, so this crate stays pure.
    pub modified: String,
    /// M06: asset name (e.g. `img_abc123.png`) of the cover image inside `OEBPS/images/`.
    /// When `Some`, the item in the manifest gets `properties="cover-image"` and a synthetic
    /// cover-page XHTML is prepended to the spine.
    pub cover_image: Option<String>,
    /// M08: number of parallel parse workers (0 = auto, 1 = sequential).
    pub jobs: usize,
    /// M16: enable syntax highlighting for code blocks (default: true).
    pub highlight: bool,
    /// M16: `syntect` theme name (default: `InspiredGitHub`).
    pub highlight_theme: Option<String>,
    /// M20: pre-computed cross-chapter reference index.
    pub crossref: Option<Arc<CrossRefMap>>,
    /// M21: pre-resolved citation and bibliography table.
    pub bibliography: Option<Arc<ResolvedBibliography>>,
}

impl Default for EpubOptions {
    fn default() -> Self {
        Self {
            custom_css: None,
            raw: RawPolicy::default(),
            modified: "1970-01-01T00:00:00Z".to_string(),
            cover_image: None,
            jobs: 1,
            highlight: true,
            highlight_theme: None,
            crossref: None,
            bibliography: None,
        }
    }
}

const BASE_CSS: &str = "body{line-height:1.5;margin:1em}\nimg{max-width:100%;height:auto}\npre{white-space:pre-wrap;overflow-wrap:anywhere}\ntable{border-collapse:collapse}\nth,td{border:1px solid #888;padding:.25em .5em}\n.callout{border-left:4px solid #888;padding:.25em 1em;margin:1em 0}\n.line{display:block}\n.missing-image{font-style:italic}\n.math.display{display:block;text-align:center}\n#cover-page{text-align:center;padding:0;margin:0}\n#cover-page img{max-width:100%;max-height:100%;object-fit:contain}\n";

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
    SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(6))
        .last_modified_time(fixed_time())
}
fn stored() -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .last_modified_time(fixed_time())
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
            let reuse = level.last().is_some_and(|n| n.label == label);
            if !reuse {
                level.push(TocNode {
                    label,
                    href: None,
                    children: Vec::new(),
                });
            }
            level = &mut level.last_mut().expect("just pushed").children;
        }
        level.push(TocNode {
            label: titles[i].clone(),
            href: Some(format!("text/{}", chapter_file(i))),
            children: Vec::new(),
        });
    }
    roots
}

fn first_href(n: &TocNode) -> Option<&str> {
    n.href
        .as_deref()
        .or_else(|| n.children.iter().find_map(first_href))
}

fn nav_list(nodes: &[TocNode], out: &mut String) {
    out.push_str("<ol>\n");
    for n in nodes {
        out.push_str("<li>");
        match &n.href {
            Some(h) => out.push_str(&format!(
                "<a href=\"{}\">{}</a>",
                xml_attr(h),
                xml_text(&n.label)
            )),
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

/// NCX rule: navPoints that refer to the same target must carry the same `playOrder`.
fn ncx_points(
    nodes: &[TocNode],
    out: &mut String,
    orders: &mut HashMap<String, usize>,
    ids: &mut usize,
    depth: usize,
    max_depth: &mut usize,
) {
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
    if let Some(id) = plan
        .meta
        .identifier
        .as_ref()
        .filter(|s| !s.trim().is_empty())
    {
        return id.trim().to_string();
    }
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
    format!(
        "urn:uuid:{}",
        Uuid::new_v5(&Uuid::NAMESPACE_URL, name.as_bytes())
    )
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
    zip.start_file("META-INF/container.xml", deflated())
        .map_err(wz)?;
    zip.write_all(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\n<rootfiles><rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles>\n</container>\n").map_err(wio)?;

    // Stylesheet
    zip.start_file("OEBPS/styles/main.css", deflated())
        .map_err(wz)?;
    zip.write_all(BASE_CSS.as_bytes()).map_err(wio)?;
    if opts.highlight {
        let syn_css = crate::highlight::highlight_css(
            opts.highlight_theme
                .as_deref()
                .unwrap_or(crate::highlight::DEFAULT_HIGHLIGHT_THEME),
        );
        if !syn_css.is_empty() {
            zip.write_all(b"\n/* Syntax highlighting */\n")
                .map_err(wio)?;
            zip.write_all(syn_css.as_bytes()).map_err(wio)?;
        }
    }
    if let Some(css) = &opts.custom_css {
        zip.write_all(css.as_bytes()).map_err(wio)?;
    }

    // M06: cover page XHTML (synthetic first spine item, before any chapter).
    let has_cover = opts.cover_image.is_some();
    if let Some(cover_name) = &opts.cover_image {
        let dir_attr = if plan.meta.direction == Direction::Rtl {
            "rtl"
        } else {
            "ltr"
        };
        let lang = xml_attr(&plan.meta.language);
        let title = xml_text(&plan.meta.title);
        let img_src = {
            let mut s = String::new();
            wdconv_core::text::escape_attr(&format!("../images/{cover_name}"), &mut s);
            s
        };
        zip.start_file("OEBPS/text/cover.xhtml", deflated())
            .map_err(wz)?;
        write!(
            zip,
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"{lang}\" xml:lang=\"{lang}\" dir=\"{dir_attr}\">\n<head>\n<meta charset=\"utf-8\" />\n<title>{title}</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"../styles/main.css\" />\n</head>\n<body id=\"cover-page\">\n<img src=\"{img_src}\" alt=\"Cover\" />\n</body>\n</html>\n"
        ).map_err(wio)?;
    }

    // Link map: (dirs/stem) -> chapter file, known from the plan alone.
    let mut by_key = HashMap::new();
    for (i, c) in plan.chapters.iter().enumerate() {
        let mut parts = c.dirs.clone();
        parts.push(c.stem.clone());
        by_key.insert(parts.join("/"), chapter_file(i));
    }
    let hrefs = HrefMap { by_key };

    let dir_attr = if plan.meta.direction == Direction::Rtl {
        "rtl"
    } else {
        "ltr"
    };
    let num_chapters = plan.chapters.len();
    let workers = match opts.jobs {
        0 => std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .min(16),
        n => n,
    };

    let (titles, chapter_flags) = if workers <= 1 || num_chapters <= 1 {
        let mut titles: Vec<String> = Vec::with_capacity(num_chapters);
        let mut chapter_flags: Vec<ChapterFlags> = Vec::with_capacity(num_chapters);

        for (i, entry) in plan.chapters.iter().enumerate() {
            crate::provider::inject_delay(i);
            let source = entry.source.display().to_string();
            let ctx = RenderCtx {
                report,
                source: &source,
                raw: opts.raw,
                hrefs: &hrefs,
                chapter_dirs: &entry.dirs,
                asset_prefix: None,
                highlight: opts.highlight,
                highlight_theme: opts
                    .highlight_theme
                    .as_deref()
                    .unwrap_or(crate::highlight::DEFAULT_HIGHLIGHT_THEME),
                crossref: opts.crossref.as_deref(),
                crossref_chapter_fmt: Some((".xhtml", 1)),
                bibliography: opts.bibliography.as_deref(),
                chapter_index: i,
            };
            let mut title = String::new();
            let mut flags = ChapterFlags::default();
            let mut bytes = Vec::with_capacity(32 * 1024);
            provider.with_chapter(entry, &mut |out| {
                title = out
                    .meta
                    .title
                    .clone()
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| humanize(&entry.stem));
                let lang = out
                    .meta
                    .language
                    .clone()
                    .unwrap_or_else(|| plan.meta.language.clone());
                let mut w = BufWriter::with_capacity(32 * 1024, &mut bytes);
                write!(
                    w,
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"{l}\" xml:lang=\"{l}\" dir=\"{dir_attr}\">\n<head>\n<meta charset=\"utf-8\" />\n<title>{t}</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"../styles/main.css\" />\n</head>\n<body>\n",
                    l = xml_attr(&lang),
                    t = xml_text(&title)
                )
                .map_err(wio)?;
                flags = render_body(out.events, &mut w, &ctx)?;
                if let Some(bib) = opts.bibliography.as_deref() {
                    if bib.placement == BibPlacement::Chapter {
                        let entries = bib.chapter_bibliography(i);
                        if !entries.is_empty() {
                            w.write_all(render_bibliography_section(entries, true).as_bytes())
                                .map_err(wio)?;
                        }
                    }
                }
                w.write_all(b"</body>\n</html>\n").map_err(wio)?;
                w.flush().map_err(wio)
            })?;
            zip.start_file(format!("OEBPS/text/{}", chapter_file(i)), deflated())
                .map_err(wz)?;
            zip.write_all(&bytes).map_err(wio)?;
            titles.push(title);
            chapter_flags.push(flags);
        }
        (titles, chapter_flags)
    } else {
        // Parallel parse, ordered commit: bounded worker pool with strictly ordered committer
        let pool_size = workers.min(num_chapters);
        let mut titles: Vec<String> = vec![String::new(); num_chapters];
        let mut chapter_flags: Vec<ChapterFlags> = vec![ChapterFlags::default(); num_chapters];

        struct ChapterOutput {
            index: usize,
            title: String,
            flags: ChapterFlags,
            bytes: Vec<u8>,
        }

        let (job_tx, job_rx) = std::sync::mpsc::sync_channel::<usize>(pool_size * 2);
        let (res_tx, res_rx) = std::sync::mpsc::channel::<Result<ChapterOutput>>();

        std::thread::scope(|s| -> Result<()> {
            let job_rx = std::sync::Arc::new(std::sync::Mutex::new(job_rx));

            for _ in 0..pool_size {
                let job_rx = std::sync::Arc::clone(&job_rx);
                let res_tx = res_tx.clone();
                let hrefs = &hrefs;

                s.spawn(move || {
                    loop {
                        let idx = {
                            let Ok(guard) = job_rx.lock() else { break };
                            match guard.recv() {
                                Ok(i) => i,
                                Err(_) => break,
                            }
                        };

                        crate::provider::inject_delay(idx);

                        let entry = &plan.chapters[idx];
                        let source = entry.source.display().to_string();
                        let ctx = RenderCtx {
                            report,
                            source: &source,
                            raw: opts.raw,
                            hrefs,
                            chapter_dirs: &entry.dirs,
                            asset_prefix: None,
                            highlight: opts.highlight,
                            highlight_theme: opts
                                .highlight_theme
                                .as_deref()
                                .unwrap_or(crate::highlight::DEFAULT_HIGHLIGHT_THEME),
                            crossref: opts.crossref.as_deref(),
                            crossref_chapter_fmt: Some((".xhtml", 1)),
                            bibliography: opts.bibliography.as_deref(),
                            chapter_index: idx,
                        };

                        let mut title = String::new();
                        let mut flags = ChapterFlags::default();
                        let mut bytes = Vec::with_capacity(32 * 1024);

                        let res = provider.with_chapter(entry, &mut |out| {
                            title = out
                                .meta
                                .title
                                .clone()
                                .filter(|t| !t.trim().is_empty())
                                .unwrap_or_else(|| humanize(&entry.stem));
                            let lang = out
                                .meta
                                .language
                                .clone()
                                .unwrap_or_else(|| plan.meta.language.clone());
                            let mut w = BufWriter::with_capacity(32 * 1024, &mut bytes);
                            write!(
                                w,
                                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"{l}\" xml:lang=\"{l}\" dir=\"{dir_attr}\">\n<head>\n<meta charset=\"utf-8\" />\n<title>{t}</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"../styles/main.css\" />\n</head>\n<body>\n",
                                l = xml_attr(&lang),
                                t = xml_text(&title)
                            )
                            .map_err(wio)?;
                            flags = render_body(out.events, &mut w, &ctx)?;
                            if let Some(bib) = opts.bibliography.as_deref() {
                                if bib.placement == BibPlacement::Chapter {
                                    let entries = bib.chapter_bibliography(idx);
                                    if !entries.is_empty() {
                                        w.write_all(
                                            render_bibliography_section(entries, true).as_bytes(),
                                        )
                                        .map_err(wio)?;
                                    }
                                }
                            }
                            w.write_all(b"</body>\n</html>\n").map_err(wio)?;
                            w.flush().map_err(wio)
                        });

                        let send_res = match res {
                            Ok(()) => res_tx.send(Ok(ChapterOutput {
                                index: idx,
                                title,
                                flags,
                                bytes,
                            })),
                            Err(e) => res_tx.send(Err(e)),
                        };
                        if send_res.is_err() {
                            break;
                        }
                    }
                });
            }
            drop(res_tx);

            let initial_dispatch = (pool_size * 2).min(num_chapters);
            for i in 0..initial_dispatch {
                let _ = job_tx.send(i);
            }
            let mut next_dispatch = initial_dispatch;

            let mut reorder_buf: HashMap<usize, ChapterOutput> = HashMap::new();
            let mut next_commit = 0;
            let mut first_error: Option<Error> = None;

            while next_commit < num_chapters {
                if let Some(ch) = reorder_buf.remove(&next_commit) {
                    zip.start_file(
                        format!("OEBPS/text/{}", chapter_file(next_commit)),
                        deflated(),
                    )
                    .map_err(wz)?;
                    zip.write_all(&ch.bytes).map_err(wio)?;
                    titles[next_commit] = ch.title;
                    chapter_flags[next_commit] = ch.flags;
                    next_commit += 1;

                    if next_dispatch < num_chapters {
                        let _ = job_tx.send(next_dispatch);
                        next_dispatch += 1;
                    }
                    continue;
                }

                match res_rx.recv() {
                    Ok(Ok(ch)) => {
                        if ch.index == next_commit {
                            zip.start_file(
                                format!("OEBPS/text/{}", chapter_file(next_commit)),
                                deflated(),
                            )
                            .map_err(wz)?;
                            zip.write_all(&ch.bytes).map_err(wio)?;
                            titles[next_commit] = ch.title;
                            chapter_flags[next_commit] = ch.flags;
                            next_commit += 1;

                            if next_dispatch < num_chapters {
                                let _ = job_tx.send(next_dispatch);
                                next_dispatch += 1;
                            }
                        } else {
                            reorder_buf.insert(ch.index, ch);
                        }
                    }
                    Ok(Err(e)) => {
                        first_error = Some(e);
                        break;
                    }
                    Err(_) => break,
                }
            }

            drop(job_tx);

            if let Some(e) = first_error {
                return Err(e);
            }
            if next_commit < num_chapters {
                return Err(Error::Write("worker pool terminated prematurely".into()));
            }

            Ok(())
        })?;

        (titles, chapter_flags)
    };

    // Images (sorted by content hash name => deterministic).
    let all_assets = assets.list();
    let mut buf = vec![0u8; 64 * 1024];
    for a in &all_assets {
        let opts_a = if a.media_type == "image/svg+xml" {
            deflated()
        } else {
            stored()
        };
        zip.start_file(format!("OEBPS/images/{}", a.name), opts_a)
            .map_err(wz)?;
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

    let mut toc = build_toc(plan, &titles);
    let book_bib_entries = opts
        .bibliography
        .as_deref()
        .filter(|b| b.placement == BibPlacement::Book && !b.book_bibliography().is_empty())
        .map(|b| b.book_bibliography());
    if let Some(entries) = book_bib_entries {
        let bib_xhtml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"{l}\" xml:lang=\"{l}\" dir=\"{dir_attr}\">\n<head>\n<meta charset=\"utf-8\" />\n<title>References</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"../styles/main.css\" />\n</head>\n<body>\n{body}</body>\n</html>\n",
            l = xml_attr(&plan.meta.language),
            body = render_bibliography_section(entries, true),
        );
        zip.start_file("OEBPS/text/bibliography.xhtml", deflated())
            .map_err(wz)?;
        zip.write_all(bib_xhtml.as_bytes()).map_err(wio)?;
        toc.push(TocNode {
            label: "References".to_string(),
            href: Some("text/bibliography.xhtml".to_string()),
            children: Vec::new(),
        });
    }
    let ident = identifier(plan);

    // --- nav.xhtml (M06: add landmarks nav) ---
    let mut toc_list = String::new();
    nav_list(&toc, &mut toc_list);

    // M06: build landmarks section
    let first_chapter_href = toc
        .iter()
        .find_map(first_href)
        .map(|h| h.to_string())
        .unwrap_or_else(|| format!("text/{}", chapter_file(0)));
    let mut landmarks = String::new();
    landmarks.push_str("<ol>\n");
    if has_cover {
        landmarks.push_str("<li><a epub:type=\"cover\" href=\"text/cover.xhtml\">Cover</a></li>\n");
    }
    landmarks.push_str(&format!(
        "<li><a epub:type=\"bodymatter\" href=\"{href}\">{title}</a></li>\n",
        href = xml_attr(&first_chapter_href),
        title = xml_text(&plan.meta.title)
    ));
    landmarks.push_str("</ol>\n");

    zip.start_file("OEBPS/nav.xhtml", deflated()).map_err(wz)?;
    write!(
        zip,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"{l}\" xml:lang=\"{l}\" dir=\"{dir_attr}\">\n<head>\n<meta charset=\"utf-8\" />\n<title>{t}</title>\n</head>\n<body>\n<nav epub:type=\"toc\" id=\"toc\">\n<h1>{t}</h1>\n{toc_list}</nav>\n<nav epub:type=\"landmarks\" id=\"landmarks\" hidden=\"\">\n<h2>Guide</h2>\n{landmarks}</nav>\n</body>\n</html>\n",
        l = xml_attr(&plan.meta.language),
        t = xml_text(&plan.meta.title),
    )
    .map_err(wio)?;

    // --- toc.ncx (legacy readers) ---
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

    // --- content.opf (M06: accessibility metadata, cover, svg/mathml properties) ---
    // Determine book-level capabilities from chapter flags.
    let book_has_math = chapter_flags.iter().any(|f| f.has_math);
    let book_has_svg = chapter_flags.iter().any(|f| f.has_svg);
    let book_has_images = !all_assets.is_empty();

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
    opf.push_str(&format!(
        "<meta property=\"dcterms:modified\">{}</meta>\n",
        xml_text(&opts.modified)
    ));

    // M06: accessibility metadata (schema.org vocabulary, required by EPUB Accessibility 1.1).
    // accessMode: textual is always present; visual when images or svg exist.
    opf.push_str("<meta property=\"schema:accessMode\">textual</meta>\n");
    if book_has_images || book_has_svg {
        opf.push_str("<meta property=\"schema:accessMode\">visual</meta>\n");
    }
    // accessModeSufficient: what combinations are sufficient to consume the content.
    if book_has_images || book_has_svg {
        opf.push_str("<meta property=\"schema:accessModeSufficient\">textual,visual</meta>\n");
        opf.push_str("<meta property=\"schema:accessModeSufficient\">textual</meta>\n");
    } else {
        opf.push_str("<meta property=\"schema:accessModeSufficient\">textual</meta>\n");
    }
    // accessibilityFeature
    opf.push_str("<meta property=\"schema:accessibilityFeature\">structuralNavigation</meta>\n");
    opf.push_str("<meta property=\"schema:accessibilityFeature\">tableOfContents</meta>\n");
    if book_has_math {
        opf.push_str("<meta property=\"schema:accessibilityFeature\">MathML</meta>\n");
    }
    // accessibilityHazard: none declared (no flashing, motion, or sound).
    opf.push_str("<meta property=\"schema:accessibilityHazard\">none</meta>\n");
    // accessibilitySummary
    opf.push_str(&format!(
        "<meta property=\"schema:accessibilitySummary\">{}</meta>\n",
        xml_text("This publication meets EPUB Accessibility guidelines.")
    ));

    opf.push_str("</metadata>\n<manifest>\n");
    opf.push_str("<item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n");
    opf.push_str("<item id=\"ncx\" href=\"toc.ncx\" media-type=\"application/x-dtbncx+xml\"/>\n");
    opf.push_str("<item id=\"css\" href=\"styles/main.css\" media-type=\"text/css\"/>\n");

    // M06: cover page XHTML item.
    if has_cover {
        opf.push_str("<item id=\"cover-page\" href=\"text/cover.xhtml\" media-type=\"application/xhtml+xml\"/>\n");
    }

    // Chapter items with per-chapter OPF properties (svg, mathml).
    for (i, flags) in chapter_flags.iter().enumerate() {
        let mut props = Vec::new();
        if flags.has_svg {
            props.push("svg");
        }
        if flags.has_math {
            props.push("mathml");
        }
        let prop_attr = if props.is_empty() {
            String::new()
        } else {
            format!(" properties=\"{}\"", props.join(" "))
        };
        opf.push_str(&format!(
            "<item id=\"ch{:04}\" href=\"text/{}\" media-type=\"application/xhtml+xml\"{prop_attr}/>\n",
            i + 1,
            chapter_file(i)
        ));
    }

    if book_bib_entries.is_some() {
        opf.push_str("<item id=\"bibliography\" href=\"text/bibliography.xhtml\" media-type=\"application/xhtml+xml\"/>\n");
    }

    // Asset items (cover image gets properties="cover-image").
    for a in &all_assets {
        let is_cover = opts.cover_image.as_deref() == Some(&a.name);
        let cover_prop = if is_cover {
            " properties=\"cover-image\""
        } else {
            ""
        };
        opf.push_str(&format!(
            "<item id=\"{}\" href=\"images/{}\" media-type=\"{}\"{cover_prop}/>\n",
            safe_id(a.name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&a.name)),
            xml_attr(&a.name),
            a.media_type
        ));
    }

    // Spine.
    opf.push_str(&format!(
        "</manifest>\n<spine toc=\"ncx\"{}>\n",
        if plan.meta.direction == Direction::Rtl {
            " page-progression-direction=\"rtl\""
        } else {
            ""
        }
    ));
    // M06: cover page is the first spine item (linear="no" so it's skippable).
    if has_cover {
        opf.push_str("<itemref idref=\"cover-page\" linear=\"no\"/>\n");
    }
    for i in 0..plan.chapters.len() {
        opf.push_str(&format!("<itemref idref=\"ch{:04}\"/>\n", i + 1));
    }
    if book_bib_entries.is_some() {
        opf.push_str("<itemref idref=\"bibliography\"/>\n");
    }
    opf.push_str("</spine>\n</package>\n");

    zip.start_file("OEBPS/content.opf", deflated())
        .map_err(wz)?;
    zip.write_all(opf.as_bytes()).map_err(wio)?;

    let sink = zip.finish().map_err(wz)?;
    let bytes = sink.stream_position().map_err(wio)?;
    Ok(WriteSummary {
        chapters: plan.chapters.len(),
        assets: all_assets.len(),
        bytes,
    })
}
