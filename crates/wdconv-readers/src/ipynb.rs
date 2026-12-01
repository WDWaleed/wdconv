//! Jupyter Notebook (`.ipynb`, nbformat v4) reader producing IR [`Event`]s.

use crate::common::ReadCtx;
use crate::markdown::read_markdown;
use bumpalo::Bump;
use serde::Deserialize;
use std::collections::{BTreeMap, VecDeque};
use wdconv_core::{RawPolicy, extract_first_markdown_h1};
use wdconv_ir::*;

/// Parse an `.ipynb` (nbformat v4) JSON notebook into a fallible IR [`ReadOutput`].
pub fn read_ipynb<'a>(arena: &'a Bump, src: &'a str, ctx: &'a ReadCtx<'a>) -> ReadOutput<'a> {
    if src.len() as u64 > ctx.limits.max_file_bytes {
        let err = StreamError::new(format!(
            "ipynb source exceeds max_file_bytes ({} > {})",
            src.len(),
            ctx.limits.max_file_bytes
        ));
        return ReadOutput {
            meta: ChapterMeta::default(),
            events: Box::new(std::iter::once(Err(err))),
        };
    }

    let nb: Notebook = match serde_json::from_str(src) {
        Ok(n) => n,
        Err(e) => {
            return ReadOutput {
                meta: ChapterMeta::default(),
                events: Box::new(std::iter::once(Err(StreamError::new(format!(
                    "invalid ipynb JSON: {e}"
                ))))),
            };
        }
    };

    let lang = nb
        .metadata
        .kernelspec
        .as_ref()
        .and_then(|k| k.language.as_deref())
        .or_else(|| {
            nb.metadata
                .language_info
                .as_ref()
                .and_then(|l| l.name.as_deref())
        })
        .unwrap_or("python")
        .trim();
    let lang = if lang.is_empty() { "python" } else { lang };

    let mut title = None;
    for cell in &nb.cells {
        if cell.cell_type == "markdown" {
            let md = cell.source.as_string();
            if let Some(h1) = extract_first_markdown_h1(&md) {
                title = Some(h1.to_string());
                break;
            }
        }
    }
    if title.is_none() {
        title = nb
            .metadata
            .title
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string);
    }

    let mut events: VecDeque<Result<Event<'a>, StreamError>> = VecDeque::new();
    let lang_ref = arena.alloc_str(lang);

    for cell in &nb.cells {
        match cell.cell_type.as_str() {
            "markdown" => {
                let mut md_text = cell.source.as_string();
                if !cell.attachments.is_empty() && md_text.contains("attachment:") {
                    md_text = resolve_cell_attachments(&md_text, &cell.attachments, ctx);
                }
                let md_alloc = arena.alloc_str(&md_text);
                let out = read_markdown(arena, md_alloc, ctx);
                for ev in out.events {
                    events.push_back(ev);
                }
            }
            "code" => {
                let code = cell.source.as_string();
                if !code.trim().is_empty() {
                    events.push_back(Ok(Event::Start(Tag::CodeBlock {
                        lang: lang_ref,
                        attr: None,
                    })));
                    events.push_back(Ok(Event::Atom(Atom::Text(arena.alloc_str(&code)))));
                    events.push_back(Ok(Event::End(TagKind::CodeBlock)));
                }
            }
            "raw" => {
                let raw_text = cell.source.as_string();
                match ctx.raw {
                    RawPolicy::Strip => {
                        ctx.report.warn(
                            "raw-html-stripped",
                            ctx.source,
                            "raw notebook cell stripped",
                        );
                    }
                    RawPolicy::Escape => {
                        events.push_back(Ok(Event::Start(Tag::Paragraph)));
                        events.push_back(Ok(Event::Atom(Atom::Text(arena.alloc_str(&raw_text)))));
                        events.push_back(Ok(Event::End(TagKind::Paragraph)));
                    }
                    RawPolicy::Allow => {
                        events.push_back(Ok(Event::Atom(Atom::RawBlock {
                            format: "html",
                            text: arena.alloc_str(&raw_text),
                        })));
                    }
                }
            }
            other => {
                ctx.report.warn(
                    "ipynb-unknown-cell",
                    ctx.source,
                    format!("ignoring unknown notebook cell_type `{other}`"),
                );
            }
        }
    }

    ReadOutput {
        meta: ChapterMeta {
            title,
            language: None,
        },
        events: Box::new(events.into_iter()),
    }
}

fn resolve_cell_attachments(
    md: &str,
    attachments: &BTreeMap<String, BTreeMap<String, SourceField>>,
    ctx: &ReadCtx<'_>,
) -> String {
    let mut out = md.to_string();
    for (name, mimes) in attachments {
        let needle = format!("attachment:{name}");
        if !out.contains(&needle) {
            continue;
        }
        let mut resolved = None;
        for (mime, data) in mimes {
            if let Some(ext) = ext_for_image_mime(mime) {
                let b64 = data.as_string();
                if let Some(bytes) = decode_base64(&b64, ctx.limits.max_image_bytes) {
                    match ctx
                        .assets
                        .register_bytes(bytes, ext, ctx.limits.max_image_bytes)
                    {
                        Ok(asset_url) => {
                            resolved = Some(asset_url);
                            break;
                        }
                        Err(e) => {
                            ctx.report.warn("image-rejected", ctx.source, e.to_string());
                        }
                    }
                } else {
                    ctx.report.warn(
                        "image-rejected",
                        ctx.source,
                        format!(
                            "attachment `{name}` exceeds max_image_bytes or has invalid base64"
                        ),
                    );
                }
            }
        }
        if let Some(asset_url) = resolved {
            out = out.replace(&needle, &asset_url);
        }
    }
    out
}

pub(crate) fn ext_for_image_mime(mime: &str) -> Option<&'static str> {
    let base = mime.split(';').next().unwrap_or(mime).trim();
    if base.eq_ignore_ascii_case("image/png") {
        Some("png")
    } else if base.eq_ignore_ascii_case("image/jpeg") || base.eq_ignore_ascii_case("image/jpg") {
        Some("jpg")
    } else if base.eq_ignore_ascii_case("image/webp") {
        Some("webp")
    } else if base.eq_ignore_ascii_case("image/svg+xml") {
        Some("svg")
    } else {
        None
    }
}

/// Safe base64 decoder that checks upper-bound decoded size against `max_bytes` BEFORE allocating.
pub(crate) fn decode_base64(input: &str, max_bytes: u64) -> Option<Vec<u8>> {
    let mut clean_len = 0usize;
    let mut padding = 0usize;
    for &b in input.as_bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            padding += 1;
        }
        clean_len += 1;
    }
    if clean_len == 0 || !clean_len.is_multiple_of(4) || padding > 2 {
        return None;
    }
    let upper_bound = ((clean_len / 4) * 3).saturating_sub(padding) as u64;
    if upper_bound > max_bytes {
        return None;
    }

    let mut out = Vec::with_capacity(upper_bound as usize);
    let mut buf = [0u8; 4];
    let mut n = 0usize;
    let mut seen_pad = false;

    for &b in input.as_bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => {
                seen_pad = true;
                64
            }
            _ => return None,
        };
        if seen_pad && val != 64 {
            return None;
        }
        buf[n] = val;
        n += 1;
        if n == 4 {
            if buf[0] == 64 || buf[1] == 64 {
                return None;
            }
            out.push((buf[0] << 2) | (buf[1] >> 4));
            if buf[2] != 64 {
                out.push((buf[1] << 4) | (buf[2] >> 2));
                if buf[3] != 64 {
                    out.push((buf[2] << 6) | buf[3]);
                }
            } else if buf[3] != 64 {
                return None;
            }
            n = 0;
        }
    }
    Some(out)
}

#[derive(Debug, Deserialize)]
struct Notebook {
    #[serde(default)]
    cells: Vec<Cell>,
    #[serde(default)]
    metadata: NotebookMeta,
    #[serde(default)]
    #[allow(dead_code)]
    nbformat: Option<u32>,
}

#[derive(Debug, Default, Deserialize)]
struct NotebookMeta {
    #[serde(default)]
    kernelspec: Option<KernelSpec>,
    #[serde(default)]
    language_info: Option<LanguageInfo>,
    #[serde(default)]
    title: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct KernelSpec {
    #[serde(default)]
    language: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct LanguageInfo {
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Cell {
    cell_type: String,
    #[serde(default)]
    source: SourceField,
    #[serde(default)]
    attachments: BTreeMap<String, BTreeMap<String, SourceField>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum SourceField {
    Lines(Vec<String>),
    Single(String),
}

impl Default for SourceField {
    fn default() -> Self {
        Self::Single(String::new())
    }
}

impl SourceField {
    fn as_string(&self) -> String {
        match self {
            Self::Lines(v) => v.concat(),
            Self::Single(s) => s.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use wdconv_assets::AssetStore;
    use wdconv_core::{Limits, Report};

    fn with_ipynb(
        src: &str,
        raw: RawPolicy,
        check: impl FnOnce(ChapterMeta, Vec<Event<'_>>, &AssetStore, &Report),
    ) {
        let arena = Bump::new();
        let assets = AssetStore::new();
        let report = Report::new();
        let limits = Limits::default();
        let ctx = ReadCtx {
            assets: &assets,
            report: &report,
            root: Path::new("."),
            base_dir: Path::new("."),
            limits: &limits,
            raw,
            source: "test.ipynb",
        };
        let out = read_ipynb(&arena, src, &ctx);
        let meta = out.meta;
        let events: Vec<Event<'_>> = out
            .events
            .map(|r| r.expect("unexpected stream error"))
            .collect();
        let mut it = read_ipynb(&arena, src, &ctx).events;
        build(&arena, std::iter::from_fn(|| it.next()), DEFAULT_MAX_DEPTH)
            .expect("ipynb stream must produce a balanced IR tree");
        check(meta, events, &assets, &report);
    }

    #[test]
    fn parses_nbformat_v4_markdown_code_language_and_attachments() {
        let src = r##"{
  "nbformat": 4,
  "nbformat_minor": 5,
  "metadata": {
    "kernelspec": { "language": "julia" },
    "title": "Fallback Title"
  },
  "cells": [
    {
      "cell_type": "markdown",
      "source": ["# Notebook Heading\n", "\n", "![att](attachment:plot.png)\n"],
      "attachments": {
        "plot.png": {
          "image/png": "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
        }
      }
    },
    {
      "cell_type": "code",
      "source": ["println(\"hi\")\n"]
    },
    {
      "cell_type": "raw",
      "source": "<div>raw</div>"
    }
  ]
}"##;
        with_ipynb(src, RawPolicy::Strip, |meta, events, assets, report| {
            assert_eq!(meta.title.as_deref(), Some("Notebook Heading"));
            assert!(report.has_code("raw-html-stripped"));
            assert_eq!(assets.list().len(), 1);
            assert!(events.iter().any(|e| matches!(
                e,
                Event::Start(Tag::Image { url, .. }) if url.starts_with("asset:")
            )));
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Event::Start(Tag::CodeBlock { lang: "julia", .. })))
            );
        });
    }
}
