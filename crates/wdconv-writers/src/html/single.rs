use super::HtmlOptions;
use super::templates::{DEFAULT_CSS, create_env};
use crate::provider::{BookPlan, ChapterProvider, WriteSummary};
use crate::xhtml::{HrefMap, RenderCtx, render_bibliography_section, render_body};
use wdconv_academic::bib::BibPlacement;
use serde::Serialize;
use std::collections::HashMap;
use std::io::Write;
use wdconv_assets::AssetStore;
use wdconv_core::text::humanize;
use wdconv_core::{Direction, Error, Report, Result};

#[derive(Debug, Serialize, Clone)]
pub struct SingleTocItem {
    pub title: String,
    pub href: String,
    pub depth: usize,
}

#[derive(Debug, Serialize, Clone)]
pub struct SingleChapterItem {
    pub title: String,
    pub index: usize,
    pub anchor_id: String,
    pub content_html: String,
}

pub fn write_single_html(
    provider: &dyn ChapterProvider,
    plan: &BookPlan,
    assets: &AssetStore,
    options: &HtmlOptions,
    report: &Report,
    sink: &mut dyn Write,
) -> Result<WriteSummary> {
    let num_chapters = plan.chapters.len();
    let mut titles = Vec::with_capacity(num_chapters);
    let mut href_map = HrefMap {
        by_key: HashMap::with_capacity(num_chapters),
    };

    // Pass 1: Collect chapter titles and map chapter keys to `#ch{:04}`
    for (i, entry) in plan.chapters.iter().enumerate() {
        let anchor_id = format!("ch{:04}", i);
        let key = if entry.dirs.is_empty() {
            entry.stem.clone()
        } else {
            format!("{}/{}", entry.dirs.join("/"), entry.stem)
        };
        href_map.by_key.insert(key, format!("#{anchor_id}"));

        let mut chapter_title = None;
        provider.with_chapter(entry, &mut |out| {
            chapter_title = out.meta.title;
            Ok(())
        })?;
        let title = chapter_title.unwrap_or_else(|| humanize(&entry.stem));
        titles.push(title);
    }

    if num_chapters > 0 {
        href_map
            .by_key
            .insert("index".to_string(), "#ch0000".to_string());
    }

    let mut toc_items: Vec<SingleTocItem> = plan
        .chapters
        .iter()
        .enumerate()
        .map(|(i, entry)| SingleTocItem {
            title: titles[i].clone(),
            href: format!("#ch{:04}", i),
            depth: entry.dirs.len() + 1,
        })
        .collect();

    let book_bib_entries = options
        .bibliography
        .as_deref()
        .filter(|b| b.placement == BibPlacement::Book && !b.book_bibliography().is_empty())
        .map(|b| b.book_bibliography());
    if book_bib_entries.is_some() {
        toc_items.push(SingleTocItem {
            title: "References".to_string(),
            href: "#bibliography".to_string(),
            depth: 1,
        });
    }

    // Pass 2: Render each chapter to HTML
    let mut chapters = Vec::with_capacity(num_chapters);

    for (i, entry) in plan.chapters.iter().enumerate() {
        let source = entry.source.display().to_string();
        let mut body_bytes = Vec::with_capacity(32 * 1024);

        provider.with_chapter(entry, &mut |out| {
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
                crossref_chapter_fmt: None,
                bibliography: options.bibliography.as_deref(),
                chapter_index: i,
            };
            render_body(out.events, &mut body_bytes, &ctx)?;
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

        chapters.push(SingleChapterItem {
            title: titles[i].clone(),
            index: i,
            anchor_id: format!("ch{:04}", i),
            content_html: body_html,
        });
    }

    if let Some(entries) = book_bib_entries {
        chapters.push(SingleChapterItem {
            title: "References".to_string(),
            index: num_chapters,
            anchor_id: "bibliography".to_string(),
            content_html: render_bibliography_section(entries, false),
        });
    }

    // Assemble CSS
    let mut css = String::from(DEFAULT_CSS);
    if options.highlight {
        let syn_css = crate::highlight::highlight_css(
            options
                .highlight_theme
                .as_deref()
                .unwrap_or(crate::highlight::DEFAULT_HIGHLIGHT_THEME),
        );
        if !syn_css.is_empty() {
            css.push_str("\n/* Syntax highlighting */\n");
            css.push_str(&syn_css);
        }
    }
    if let Some(custom) = &options.custom_css {
        css.push_str("\n/* Custom user styles */\n");
        css.push_str(custom);
    }

    // Render single template with minijinja
    let env = create_env()?;
    let tmpl = env
        .get_template("single.html")
        .map_err(|e| Error::Write(format!("failed to load template: {e}")))?;

    let ctx = minijinja::context! {
        language => plan.meta.language,
        direction => if plan.meta.direction == Direction::Rtl { "rtl" } else { "ltr" },
        theme => options.theme.as_deref().unwrap_or("auto"),
        book => minijinja::context! {
            title => plan.meta.title,
            authors => plan.meta.authors,
            identifier => plan.meta.identifier,
        },
        toc => &toc_items,
        chapters => chapters,
        embedded_css => css,
        stylesheets => Vec::<String>::new(),
    };

    let rendered = tmpl
        .render(ctx)
        .map_err(|e| Error::Write(format!("template error: {e}")))?;

    sink.write_all(rendered.as_bytes())
        .map_err(|e| Error::Write(format!("failed to write single HTML: {e}")))?;

    Ok(WriteSummary {
        chapters: num_chapters,
        assets: assets.list().len(),
        bytes: rendered.len() as u64,
    })
}
