use super::HtmlOptions;
use super::templates::{DEFAULT_CSS, SEARCH_JS, create_env};
use crate::provider::{BookPlan, ChapterProvider, WriteSummary};
use crate::xhtml::{HrefMap, RenderCtx, render_bibliography_section, render_body};
use wdconv_academic::bib::BibPlacement;
use serde::Serialize;
use std::collections::HashMap;
use std::fs::File;
use std::path::Path;
use wdconv_assets::AssetStore;
use wdconv_core::text::humanize;
use wdconv_core::{Direction, Error, Report, Result};
use wdconv_ir::{Atom, Event};

#[derive(Debug, Serialize, Clone)]
pub struct TocItem {
    pub title: String,
    pub href: String,
    pub depth: usize,
}

#[derive(Debug, Serialize, Clone)]
pub struct NavTarget {
    pub title: String,
    pub href: String,
}

#[derive(Debug, Serialize, Clone)]
pub struct SearchDocument {
    pub id: usize,
    pub title: String,
    pub href: String,
    pub body: String,
}

/// Generate a multi-page chunked HTML docsite into `dest_dir`.
pub fn write_docsite(
    provider: &dyn ChapterProvider,
    plan: &BookPlan,
    assets: &AssetStore,
    options: &HtmlOptions,
    report: &Report,
    dest_dir: &Path,
) -> Result<WriteSummary> {
    std::fs::create_dir_all(dest_dir).map_err(|e| Error::io(dest_dir, e))?;
    let styles_dir = dest_dir.join("styles");
    std::fs::create_dir_all(&styles_dir).map_err(|e| Error::io(&styles_dir, e))?;
    let assets_dir = dest_dir.join("assets");
    std::fs::create_dir_all(&assets_dir).map_err(|e| Error::io(&assets_dir, e))?;

    let mut total_bytes = 0u64;

    // 1. Write CSS stylesheet (main.css)
    let css_path = styles_dir.join("main.css");
    let mut css_content = String::from(DEFAULT_CSS);
    if options.highlight {
        let syn_css = crate::highlight::highlight_css(
            options
                .highlight_theme
                .as_deref()
                .unwrap_or(crate::highlight::DEFAULT_HIGHLIGHT_THEME),
        );
        if !syn_css.is_empty() {
            css_content.push_str("\n/* Syntax highlighting */\n");
            css_content.push_str(&syn_css);
        }
    }
    if let Some(custom) = &options.custom_css {
        css_content.push_str("\n/* Custom user styles */\n");
        css_content.push_str(custom);
    }
    std::fs::write(&css_path, css_content.as_bytes()).map_err(|e| Error::io(&css_path, e))?;
    total_bytes += css_content.len() as u64;

    // 2. Write client-side search.js if enabled
    if options.search {
        let js_path = dest_dir.join("search.js");
        std::fs::write(&js_path, SEARCH_JS.as_bytes()).map_err(|e| Error::io(&js_path, e))?;
        total_bytes += SEARCH_JS.len() as u64;
    }

    // 3. Pass 1: Index pass to collect chapter titles and populate HrefMap
    let num_chapters = plan.chapters.len();
    let mut titles = Vec::with_capacity(num_chapters);
    let mut href_map = HrefMap {
        by_key: HashMap::with_capacity(num_chapters),
    };

    for (i, entry) in plan.chapters.iter().enumerate() {
        let filename = format!("ch{:04}.html", i);
        let key = if entry.dirs.is_empty() {
            entry.stem.clone()
        } else {
            format!("{}/{}", entry.dirs.join("/"), entry.stem)
        };
        href_map.by_key.insert(key, filename);

        let mut chapter_title = None;
        provider.with_chapter(entry, &mut |out| {
            chapter_title = out.meta.title;
            Ok(())
        })?;
        let title = chapter_title.unwrap_or_else(|| humanize(&entry.stem));
        titles.push(title);
    }

    // Default alias for the landing page
    if num_chapters > 0 {
        href_map
            .by_key
            .insert("index".to_string(), "index.html".to_string());
    }

    // Build the TOC list
    let mut toc_items: Vec<TocItem> = plan
        .chapters
        .iter()
        .enumerate()
        .map(|(i, entry)| TocItem {
            title: titles[i].clone(),
            href: format!("ch{:04}.html", i),
            depth: entry.dirs.len() + 1,
        })
        .collect();

    let book_bib_entries = options
        .bibliography
        .as_deref()
        .filter(|b| b.placement == BibPlacement::Book && !b.book_bibliography().is_empty())
        .map(|b| b.book_bibliography());
    if book_bib_entries.is_some() {
        toc_items.push(TocItem {
            title: "References".to_string(),
            href: "bibliography.html".to_string(),
            depth: 1,
        });
    }

    // 4. Pass 2: Render each chapter via minijinja
    let env = create_env()?;
    let tmpl = env
        .get_template("page.html")
        .map_err(|e| Error::Write(format!("failed to load template: {e}")))?;

    let mut search_items = Vec::with_capacity(num_chapters);

    for (i, entry) in plan.chapters.iter().enumerate() {
        let href = format!("ch{:04}.html", i);
        let prev_chapter = if i > 0 {
            Some(NavTarget {
                title: titles[i - 1].clone(),
                href: format!("ch{:04}.html", i - 1),
            })
        } else {
            None
        };
        let next_chapter = if i + 1 < num_chapters {
            Some(NavTarget {
                title: titles[i + 1].clone(),
                href: format!("ch{:04}.html", i + 1),
            })
        } else if book_bib_entries.is_some() {
            Some(NavTarget {
                title: "References".to_string(),
                href: "bibliography.html".to_string(),
            })
        } else {
            None
        };

        let source = entry.source.display().to_string();
        let mut body_bytes = Vec::with_capacity(32 * 1024);
        let mut search_text = String::new();

        provider.with_chapter(entry, &mut |out| {
            // Extract plain text for the search index while streaming events
            let events = Box::new(out.events.map(|res| {
                if let Ok(Event::Atom(ref a)) = res {
                    match a {
                        Atom::Text(t) => search_text.push_str(t),
                        Atom::Code { text, .. } => search_text.push_str(text),
                        Atom::SoftBreak | Atom::HardBreak => search_text.push(' '),
                        _ => {}
                    }
                }
                res
            }));

            let ctx = RenderCtx {
                report,
                source: &source,
                raw: options.raw,
                hrefs: &href_map,
                chapter_dirs: &entry.dirs,
                asset_prefix: Some("assets/"),
                highlight: options.highlight,
                highlight_theme: options
                    .highlight_theme
                    .as_deref()
                    .unwrap_or(crate::highlight::DEFAULT_HIGHLIGHT_THEME),
                crossref: options.crossref.as_deref(),
                crossref_chapter_fmt: Some((".html", 0)),
                bibliography: options.bibliography.as_deref(),
                chapter_index: i,
            };
            render_body(events, &mut body_bytes, &ctx)?;
            Ok(())
        })?;

        let mut body_html = String::from_utf8(body_bytes)
            .map_err(|_| Error::Write("chapter HTML output was not valid UTF-8".into()))?;
        if let Some(bib) = options.bibliography.as_deref() {
            if bib.placement == BibPlacement::Chapter {
                let entries = bib.chapter_bibliography(i);
                if !entries.is_empty() {
                    body_html.push_str(&render_bibliography_section(entries, false));
                }
            }
        }

        // Render template with minijinja context (autoescape on, content_html marked safe)
        let ctx = minijinja::context! {
            language => plan.meta.language,
            direction => if plan.meta.direction == Direction::Rtl { "rtl" } else { "ltr" },
            theme => options.theme.as_deref().unwrap_or("auto"),
            book => minijinja::context! {
                title => plan.meta.title,
                authors => plan.meta.authors,
                identifier => plan.meta.identifier,
            },
            chapter => minijinja::context! {
                title => titles[i],
                depth => entry.dirs.len() + 1,
                index => i,
                href => href,
            },
            toc => &toc_items,
            prev_chapter => prev_chapter,
            next_chapter => next_chapter,
            content_html => body_html,
            stylesheets => vec!["styles/main.css"],
            search_enabled => options.search,
        };

        let rendered = tmpl
            .render(ctx)
            .map_err(|e| Error::Write(format!("template error: {e}")))?;

        let page_path = dest_dir.join(&href);
        std::fs::write(&page_path, rendered.as_bytes()).map_err(|e| Error::io(&page_path, e))?;
        total_bytes += rendered.len() as u64;

        // If this is chapter 0, also write index.html as the primary landing page
        if i == 0 {
            let index_path = dest_dir.join("index.html");
            std::fs::write(&index_path, rendered.as_bytes())
                .map_err(|e| Error::io(&index_path, e))?;
            total_bytes += rendered.len() as u64;
        }

        if options.search {
            search_items.push(SearchDocument {
                id: i,
                title: titles[i].clone(),
                href: href.clone(),
                body: search_text,
            });
        }
    }

    if let Some(entries) = book_bib_entries {
        let body_html = render_bibliography_section(entries, false);
        let prev_chapter = if num_chapters > 0 {
            Some(NavTarget {
                title: titles[num_chapters - 1].clone(),
                href: format!("ch{:04}.html", num_chapters - 1),
            })
        } else {
            None
        };
        let ctx = minijinja::context! {
            language => plan.meta.language,
            direction => if plan.meta.direction == Direction::Rtl { "rtl" } else { "ltr" },
            theme => options.theme.as_deref().unwrap_or("auto"),
            book => minijinja::context! {
                title => plan.meta.title,
                authors => plan.meta.authors,
                identifier => plan.meta.identifier,
            },
            chapter => minijinja::context! {
                title => "References",
                depth => 1,
                index => num_chapters,
                href => "bibliography.html",
            },
            toc => &toc_items,
            prev_chapter => prev_chapter,
            next_chapter => Option::<NavTarget>::None,
            content_html => body_html,
            stylesheets => vec!["styles/main.css"],
            search_enabled => options.search,
        };
        let rendered = tmpl
            .render(ctx)
            .map_err(|e| Error::Write(format!("template error: {e}")))?;
        let bib_path = dest_dir.join("bibliography.html");
        std::fs::write(&bib_path, rendered.as_bytes()).map_err(|e| Error::io(&bib_path, e))?;
        total_bytes += rendered.len() as u64;
        if options.search {
            let plain = entries
                .iter()
                .map(|e| e.plain.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            search_items.push(SearchDocument {
                id: num_chapters,
                title: "References".to_string(),
                href: "bibliography.html".to_string(),
                body: plain,
            });
        }
    }

    // 5. Pass 3: Finalize search index (search_index.js)
    if options.search {
        search_items.sort_by_key(|item| item.id);
        let json = serde_json::to_string(&search_items)
            .map_err(|e| Error::Write(format!("failed to serialize search index: {e}")))?;
        let index_js = format!("window.WDCONV_SEARCH_INDEX = {json};\n");
        let index_path = dest_dir.join("search_index.js");
        std::fs::write(&index_path, index_js.as_bytes()).map_err(|e| Error::io(&index_path, e))?;
        total_bytes += index_js.len() as u64;
    }

    // 6. Copy assets in deterministic order
    let mut asset_list = assets.list();
    asset_list.sort_by(|a, b| a.name.cmp(&b.name));
    for a in &asset_list {
        let dest = assets_dir.join(&a.name);
        let mut r = AssetStore::open(a)?;
        let mut w = File::create(&dest).map_err(|e| Error::io(&dest, e))?;
        let bytes_copied = std::io::copy(&mut r, &mut w).map_err(|e| Error::io(&dest, e))?;
        total_bytes += bytes_copied;
    }

    Ok(WriteSummary {
        chapters: num_chapters,
        assets: asset_list.len(),
        bytes: total_bytes,
    })
}
