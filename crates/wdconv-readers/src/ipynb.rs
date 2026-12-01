//! Jupyter Notebook (`.ipynb`, nbformat v4) reader producing IR [`Event`]s.

use crate::common::ReadCtx;
use crate::html::read_html;
use crate::markdown::read_markdown;
use bumpalo::Bump;
use serde::Deserialize;
use std::collections::{BTreeMap, VecDeque};
use wdconv_core::{RawPolicy, extract_first_markdown_h1};
use wdconv_ir::*;

/// Configuration options for the Jupyter Notebook reader (M27.2).
#[derive(Debug, Clone, Copy)]
pub struct IpynbOptions {
    /// Maximum byte size per cell output (default: 4 MiB; aggregate cap is 4x, min 16 MiB).
    pub max_output_bytes: u64,
}

impl Default for IpynbOptions {
    fn default() -> Self {
        Self {
            max_output_bytes: 4 * 1024 * 1024,
        }
    }
}

/// Parse an `.ipynb` (nbformat v4) JSON notebook into a fallible IR [`ReadOutput`].
pub fn read_ipynb<'a>(arena: &'a Bump, src: &'a str, ctx: &'a ReadCtx<'a>) -> ReadOutput<'a> {
    read_ipynb_with_options(arena, src, ctx, IpynbOptions::default())
}

/// Parse an `.ipynb` (nbformat v4) JSON notebook into a fallible IR [`ReadOutput`] with options.
pub fn read_ipynb_with_options<'a>(
    arena: &'a Bump,
    src: &'a str,
    ctx: &'a ReadCtx<'a>,
    opts: IpynbOptions,
) -> ReadOutput<'a> {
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

    if let Err(err) = check_json_nesting(src, ctx.limits.max_nesting) {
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
    let agg_cap = opts.max_output_bytes.saturating_mul(4);
    let mut agg_output_bytes: u64 = 0;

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
                for output in &cell.outputs {
                    process_output(
                        arena,
                        output,
                        ctx,
                        opts.max_output_bytes,
                        agg_cap,
                        &mut agg_output_bytes,
                        &mut events,
                    );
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
    #[serde(default)]
    outputs: Vec<CellOutput>,
}

#[derive(Debug, Deserialize)]
struct CellOutput {
    output_type: String,
    #[serde(default)]
    text: Option<SourceField>,
    #[serde(default)]
    data: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    ename: Option<String>,
    #[serde(default)]
    evalue: Option<String>,
    #[serde(default)]
    traceback: Vec<String>,
}

fn check_json_nesting(src: &str, max_nesting: usize) -> Result<(), StreamError> {
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for b in src.bytes() {
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' | b'[' => {
                depth += 1;
                if depth > max_nesting {
                    return Err(StreamError::new(format!(
                        "ipynb JSON nesting depth {depth} exceeds limit {max_nesting}"
                    )));
                }
            }
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
    }
    Ok(())
}

fn process_output<'a>(
    arena: &'a Bump,
    output: &CellOutput,
    ctx: &'a ReadCtx<'a>,
    per_output_cap: u64,
    agg_cap: u64,
    agg_used: &mut u64,
    events: &mut VecDeque<Result<Event<'a>, StreamError>>,
) {
    match output.output_type.as_str() {
        "stream" => {
            if let Some(ref text_field) = output.text {
                let cleaned = strip_ansi(&text_field.as_string());
                emit_bounded_output_code(
                    arena,
                    &cleaned,
                    ctx,
                    per_output_cap,
                    agg_cap,
                    agg_used,
                    events,
                );
            }
        }
        "error" => {
            let mut lines = Vec::new();
            if !output.traceback.is_empty() {
                for frame in &output.traceback {
                    lines.push(strip_ansi(frame));
                }
            } else if output.ename.is_some() || output.evalue.is_some() {
                let name = output.ename.as_deref().unwrap_or("Error");
                let val = output.evalue.as_deref().unwrap_or("");
                lines.push(strip_ansi(&format!("{name}: {val}")));
            }
            let joined = lines.join("\n");
            if !joined.trim().is_empty() {
                emit_bounded_output_code(
                    arena,
                    &joined,
                    ctx,
                    per_output_cap,
                    agg_cap,
                    agg_used,
                    events,
                );
            }
        }
        "execute_result" | "display_data" => {
            // 1. Check for base64 raster/vector images (prefer PNG/JPEG/WebP/SVG)
            let mut emitted_image = false;
            for mime in ["image/png", "image/jpeg", "image/webp", "image/svg+xml"] {
                if let Some(val) = output.data.get(mime)
                    && let Some(b64) = json_value_as_string(val)
                    && let Some(ext) = ext_for_image_mime(mime)
                {
                    let max_img = ctx.limits.max_image_bytes.min(per_output_cap);
                    let remaining_agg = agg_cap.saturating_sub(*agg_used);
                    let cap = max_img.min(remaining_agg);
                    if let Some(bytes) = decode_base64(&b64, cap) {
                        *agg_used = agg_used.saturating_add(bytes.len() as u64);
                        match ctx
                            .assets
                            .register_bytes(bytes, ext, ctx.limits.max_image_bytes)
                        {
                            Ok(asset_url) => {
                                let url_ref = arena.alloc_str(&asset_url);
                                events.push_back(Ok(Event::Start(Tag::Paragraph)));
                                events.push_back(Ok(Event::Start(Tag::Image {
                                    url: url_ref,
                                    title: "",
                                    attr: None,
                                })));
                                events.push_back(Ok(Event::End(TagKind::Image)));
                                events.push_back(Ok(Event::End(TagKind::Paragraph)));
                                emitted_image = true;
                                break;
                            }
                            Err(e) => {
                                ctx.report.warn("image-rejected", ctx.source, e.to_string());
                            }
                        }
                    } else {
                        ctx.report.warn(
                            "ipynb-output-truncated",
                            ctx.source,
                            format!("base64 {mime} output exceeds size limit or is invalid"),
                        );
                    }
                }
            }
            if emitted_image {
                return;
            }

            // 2. Rich HTML (`text/html`) gated by RawPolicy
            if let Some(html_val) = output.data.get("text/html")
                && let Some(html_str) = json_value_as_string(html_val)
            {
                let html_bounded = bound_text(&html_str, per_output_cap, agg_cap, agg_used, ctx);
                match ctx.raw {
                    RawPolicy::Strip => {
                        ctx.report.warn(
                            "raw-html-stripped",
                            ctx.source,
                            "rich text/html notebook output stripped",
                        );
                        // Fall back to text/plain if available
                        if let Some(plain_val) = output.data.get("text/plain")
                            && let Some(plain_str) = json_value_as_string(plain_val)
                        {
                            let cleaned = strip_ansi(&plain_str);
                            emit_bounded_output_code(
                                arena,
                                &cleaned,
                                ctx,
                                per_output_cap,
                                agg_cap,
                                agg_used,
                                events,
                            );
                        }
                    }
                    RawPolicy::Escape => {
                        events.push_back(Ok(Event::Start(Tag::Paragraph)));
                        events
                            .push_back(Ok(Event::Atom(Atom::Text(arena.alloc_str(&html_bounded)))));
                        events.push_back(Ok(Event::End(TagKind::Paragraph)));
                    }
                    RawPolicy::Allow => {
                        let html_alloc = arena.alloc_str(&html_bounded);
                        let out = read_html(arena, html_alloc, ctx);
                        for ev in out.events {
                            events.push_back(ev);
                        }
                    }
                }
                return;
            }

            // 3. Plain text fallback (`text/plain`)
            if let Some(plain_val) = output.data.get("text/plain")
                && let Some(plain_str) = json_value_as_string(plain_val)
            {
                let cleaned = strip_ansi(&plain_str);
                emit_bounded_output_code(
                    arena,
                    &cleaned,
                    ctx,
                    per_output_cap,
                    agg_cap,
                    agg_used,
                    events,
                );
            }
        }
        _ => {}
    }
}

fn json_value_as_string(val: &serde_json::Value) -> Option<String> {
    match val {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Array(arr) => {
            let mut out = String::new();
            for item in arr {
                if let Some(s) = item.as_str() {
                    out.push_str(s);
                }
            }
            Some(out)
        }
        _ => None,
    }
}

fn bound_text(
    text: &str,
    per_output_cap: u64,
    agg_cap: u64,
    agg_used: &mut u64,
    ctx: &ReadCtx<'_>,
) -> String {
    let remaining_agg = agg_cap.saturating_sub(*agg_used);
    let max_bytes = per_output_cap.min(remaining_agg) as usize;
    if text.len() > max_bytes {
        ctx.report.warn(
            "ipynb-output-truncated",
            ctx.source,
            format!("notebook output truncated to {max_bytes} bytes"),
        );
        let mut end = max_bytes;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        *agg_used = agg_used.saturating_add(end as u64);
        text[..end].to_string()
    } else {
        *agg_used = agg_used.saturating_add(text.len() as u64);
        text.to_string()
    }
}

fn emit_bounded_output_code<'a>(
    arena: &'a Bump,
    text: &str,
    ctx: &ReadCtx<'_>,
    per_output_cap: u64,
    agg_cap: u64,
    agg_used: &mut u64,
    events: &mut VecDeque<Result<Event<'a>, StreamError>>,
) {
    if text.trim().is_empty() {
        return;
    }
    let bounded = bound_text(text, per_output_cap, agg_cap, agg_used, ctx);
    if bounded.is_empty() {
        return;
    }
    events.push_back(Ok(Event::Start(Tag::CodeBlock {
        lang: "",
        attr: None,
    })));
    events.push_back(Ok(Event::Atom(Atom::Text(arena.alloc_str(&bounded)))));
    events.push_back(Ok(Event::End(TagKind::CodeBlock)));
}

/// Strip ANSI CSI (`\x1b[...`), OSC (`\x1b]...\x07|\x1b\\`), and 2-byte ESC sequences.
pub(crate) fn strip_ansi(input: &str) -> String {
    if !input.contains('\x1b') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1b {
            i += 1;
            if i >= bytes.len() {
                break;
            }
            if bytes[i] == b'[' {
                // CSI sequence: ends at 0x40..=0x7E
                i += 1;
                while i < bytes.len() && !(0x40..=0x7e).contains(&bytes[i]) {
                    i += 1;
                }
                if i < bytes.len() {
                    i += 1;
                }
            } else if bytes[i] == b']' {
                // OSC sequence: ends at BEL (0x07) or ST (`\x1b\\`)
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == 0x07 {
                        i += 1;
                        break;
                    }
                    if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                        i += 2;
                        break;
                    }
                    i += 1;
                }
            } else {
                // Other 2-byte escape sequence
                i += 1;
            }
        } else {
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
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

    #[test]
    fn strips_ansi_extracts_base64_images_and_gates_html_outputs() {
        let src = r##"{
  "nbformat": 4,
  "metadata": { "kernelspec": { "language": "python" } },
  "cells": [
    {
      "cell_type": "code",
      "source": "print('hi')",
      "outputs": [
        {
          "output_type": "stream",
          "text": ["\u001b[31mRed Error\u001b[0m\n"]
        },
        {
          "output_type": "execute_result",
          "data": {
            "text/html": ["<div><b>Bold</b><script>alert(1)</script></div>"],
            "text/plain": ["fallback plain"]
          }
        },
        {
          "output_type": "display_data",
          "data": {
            "image/png": "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
          }
        }
      ]
    }
  ]
}"##;
        with_ipynb(src, RawPolicy::Strip, |_meta, events, assets, report| {
            assert!(report.has_code("raw-html-stripped"));
            assert_eq!(assets.list().len(), 1);
            assert!(events.iter().any(|e| matches!(
                e,
                Event::Atom(Atom::Text(t)) if t.contains("Red Error") && !t.contains('\x1b')
            )));
            assert!(events.iter().any(|e| matches!(
                e,
                Event::Atom(Atom::Text(t)) if t.contains("fallback plain")
            )));
        });

        with_ipynb(src, RawPolicy::Allow, |_meta, events, _assets, _report| {
            assert!(events.iter().any(|e| matches!(
                e,
                Event::Atom(Atom::Text(t)) if t.contains("Bold")
            )));
            assert!(!events.iter().any(|e| matches!(
                e,
                Event::Atom(Atom::Text(t)) if t.contains("alert(1)")
            )));
        });
    }

    #[test]
    fn rejects_oversized_base64_before_alloc_and_enforces_json_depth() {
        let big_b64 = "A".repeat(256);
        let src = format!(
            r#"{{
  "nbformat": 4,
  "cells": [{{
    "cell_type": "code",
    "source": "x",
    "outputs": [{{
      "output_type": "display_data",
      "data": {{ "image/png": "{big_b64}" }}
    }}]
  }}]
}}"#
        );
        let arena = Bump::new();
        let assets = AssetStore::new();
        let report = Report::new();
        let limits = Limits {
            max_image_bytes: 64,
            max_nesting: 16,
            ..Limits::default()
        };
        let ctx = ReadCtx {
            assets: &assets,
            report: &report,
            root: Path::new("."),
            base_dir: Path::new("."),
            limits: &limits,
            raw: RawPolicy::Strip,
            source: "bomb.ipynb",
        };
        let out = read_ipynb(&arena, &src, &ctx);
        let _: Vec<_> = out.events.map(|r| r.unwrap()).collect();
        assert_eq!(assets.list().len(), 0);
        assert!(report.has_code("ipynb-output-truncated"));

        let deep = format!("{}1{}", "[".repeat(30), "]".repeat(30));
        let out_deep = read_ipynb(&arena, &deep, &ctx);
        let errs: Vec<_> = out_deep.events.filter_map(Result::err).collect();
        assert_eq!(errs.len(), 1);
        assert!(errs[0].message.contains("nesting depth"));
    }
}
