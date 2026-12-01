//! AsciiDoc (`.adoc`, `.asciidoc`, `.asc`) state-machine reader producing IR [`Event`]s.
//!
//! # Supported Subset (M26.1)
//!
//! - **Document Header:** Title (`= Title`), optional author/revision lines, and `:attr: value`
//!   attribute entries (attribute substitution and `include::` are handled in M26.2).
//! - **Sections:** Headings `=` through `======` (levels 1–6) with optional `[[id]]` / `[#id]`.
//! - **Blocks:** Paragraphs, delimited source/listing (`----` with `[source,lang]`), literal
//!   (`....`), verse (`[verse]` + `____`), quote (`____` / `[quote]`), example (`====`),
//!   admonitions (`NOTE:`, `TIP:`, `IMPORTANT:`, `WARNING:`, `CAUTION:` and `[NOTE]`/`[TIP]`/
//!   `[IMPORTANT]`/`[WARNING]`/`[CAUTION]` blocks), unordered lists (`*`..`*****`, `-`), ordered
//!   lists (`.`..`.....`), description lists (`term:: def`), pipe tables (`|===` with header row
//!   detection and `[%header]`/`[options="header"]`), block images (`image::path[alt]`), and
//!   thematic breaks (`'''`).
//! - **Inlines:** `*bold*`, `_italic_`, `` `code` ``, `^super^`, `~sub~`, `https://...[label]`,
//!   `http://...[label]`, `link:url[label]`, `<<anchor,label>>`, `image:path[alt]`, `[[id]]`
//!   inline anchors, ` +` hard line breaks, and `stem:[...]` / `latexmath:[...]` /
//!   `asciimath:[...]` inline math.
//! - **Passthrough & Math Blocks:** `++++` blocks gated by `RawPolicy`, plus `[stem]` /
//!   `[latexmath]` / `[asciimath]` blocks emitted as `Atom::Math { display: true }`.
//!
//! # Unsupported Constructs (Documented for M30 Gap Matrix)
//!
//! - Complex table cell spans (`2+|`, `.2+|`), nested tables, and CSV/DSV tables.
//! - Docinfo files, custom Asciidoctor extensions, UI macros (`kbd:`, `btn:`, `menu:`), and
//!   bibliography/index-term macros.
//! - Multi-level description list nesting beyond standard `term:: def`.

use crate::common::{ReadCtx, resolve_image, resolve_link};
use bumpalo::Bump;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use wdconv_core::RawPolicy;
use wdconv_ir::*;

/// Configuration options for the AsciiDoc reader (M26.2).
#[derive(Debug, Clone, Copy)]
pub struct AsciiDocOptions {
    /// Whether `include::` directives confined to the input root are permitted (default: `true`).
    pub allow_includes: bool,
    /// Maximum `include::` nesting depth (default: `16`).
    pub max_include_depth: usize,
}

impl Default for AsciiDocOptions {
    fn default() -> Self {
        Self {
            allow_includes: true,
            max_include_depth: 16,
        }
    }
}

/// Parse an AsciiDoc document into a fallible IR [`ReadOutput`] using default options.
pub fn read_asciidoc<'a>(arena: &'a Bump, src: &'a str, ctx: &'a ReadCtx<'a>) -> ReadOutput<'a> {
    read_asciidoc_with_options(arena, src, ctx, AsciiDocOptions::default())
}

/// Parse an AsciiDoc document into a fallible IR [`ReadOutput`] with explicit options.
pub fn read_asciidoc_with_options<'a>(
    arena: &'a Bump,
    src: &'a str,
    ctx: &'a ReadCtx<'a>,
    opts: AsciiDocOptions,
) -> ReadOutput<'a> {
    if src.len() as u64 > ctx.limits.max_file_bytes {
        let err = StreamError::new(format!(
            "asciidoc source exceeds max_file_bytes ({} > {})",
            src.len(),
            ctx.limits.max_file_bytes
        ));
        return ReadOutput {
            meta: ChapterMeta::default(),
            events: Box::new(std::iter::once(Err(err))),
        };
    }

    let preprocessed = match preprocess_asciidoc(src, ctx, opts) {
        Ok(s) => arena.alloc_str(&s),
        Err(err) => {
            return ReadOutput {
                meta: ChapterMeta::default(),
                events: Box::new(std::iter::once(Err(err))),
            };
        }
    };

    let mut parser = AsciiDocParser::new(arena, preprocessed, ctx);
    let result = parser.parse();
    parser.close_all();

    let mut out: VecDeque<Result<Event<'a>, StreamError>> =
        parser.events.into_iter().map(Ok).collect();
    if let Err(err) = result {
        out.push_back(Err(err));
    }

    ReadOutput {
        meta: ChapterMeta {
            title: parser.doc_title,
            language: None,
        },
        events: Box::new(out.into_iter()),
    }
}

const MAX_ATTR_EXPANSION_DEPTH: usize = 8;

fn preprocess_asciidoc(
    src: &str,
    ctx: &ReadCtx<'_>,
    opts: AsciiDocOptions,
) -> Result<String, StreamError> {
    let canon_root = ctx
        .root
        .canonicalize()
        .unwrap_or_else(|_| ctx.root.to_path_buf());
    let mut active_stack = HashSet::new();
    if let Ok(canon_src) = Path::new(ctx.source).canonicalize()
        && canon_src.starts_with(&canon_root)
    {
        active_stack.insert(canon_src);
    }

    let mut attrs: HashMap<String, String> = HashMap::new();
    let mut total_bytes = src.len() as u64;
    let mut out = String::with_capacity(src.len());
    preprocess_file(
        src,
        ctx.base_dir,
        &canon_root,
        ctx,
        opts,
        0,
        &mut active_stack,
        &mut attrs,
        &mut total_bytes,
        &mut out,
    )?;
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn preprocess_file(
    src: &str,
    current_dir: &Path,
    canon_root: &Path,
    ctx: &ReadCtx<'_>,
    opts: AsciiDocOptions,
    include_depth: usize,
    active_stack: &mut HashSet<PathBuf>,
    attrs: &mut HashMap<String, String>,
    total_bytes: &mut u64,
    out: &mut String,
) -> Result<(), StreamError> {
    let mut cond_stack: Vec<bool> = Vec::new();
    let mut verbatim_delim: Option<String> = None;

    for line in src.lines() {
        let trimmed = line.trim();

        // Track delimited verbatim/comment blocks so directives inside them aren't expanded
        if let Some(ref delim) = verbatim_delim {
            out.push_str(line);
            out.push('\n');
            if trimmed == delim {
                verbatim_delim = None;
            }
            continue;
        }
        if is_delim_line(trimmed, '-', 4)
            || is_delim_line(trimmed, '.', 4)
            || is_delim_line(trimmed, '+', 4)
            || is_delim_line(trimmed, '/', 4)
        {
            verbatim_delim = Some(trimmed.to_string());
            out.push_str(line);
            out.push('\n');
            continue;
        }

        // Conditionals: ifdef:: / ifndef:: / endif::
        if let Some(cond_res) = handle_conditional(trimmed, attrs, &mut cond_stack) {
            if let Some(inline_text) = cond_res {
                let expanded = expand_attributes(inline_text, attrs, ctx)?;
                append_bounded(out, &expanded, total_bytes, ctx.limits.max_file_bytes)?;
                out.push('\n');
            }
            continue;
        }

        if cond_stack.iter().any(|&active| !active) {
            continue;
        }

        // Attribute definition `:name: value` or unset `:!name:` / `:name!:`
        if let Some((name, val_opt)) = parse_attribute_def(trimmed) {
            match val_opt {
                Some(val) => {
                    let expanded = expand_attributes(val, attrs, ctx)?;
                    attrs.insert(name.to_string(), expanded);
                }
                None => {
                    attrs.remove(name);
                }
            }
            out.push_str(line);
            out.push('\n');
            continue;
        }

        // Include directive: `include::target[lines=...,tag=...]`
        if let Some((raw_target, raw_opts)) = parse_include_directive(trimmed) {
            let target = expand_attributes(raw_target, attrs, ctx)?;
            handle_include(
                &target,
                raw_opts,
                current_dir,
                canon_root,
                ctx,
                opts,
                include_depth,
                active_stack,
                attrs,
                total_bytes,
                out,
            )?;
            continue;
        }

        // Regular line: expand `{name}` attributes safely
        let expanded = expand_attributes(line, attrs, ctx)?;
        if expanded.len() > line.len() {
            let delta = (expanded.len() - line.len()) as u64;
            *total_bytes = total_bytes.saturating_add(delta);
            if *total_bytes > ctx.limits.max_file_bytes {
                return Err(StreamError::new(format!(
                    "asciidoc expanded size exceeds max_file_bytes ({})",
                    ctx.limits.max_file_bytes
                )));
            }
        }
        out.push_str(&expanded);
        out.push('\n');
    }
    Ok(())
}

fn append_bounded(
    out: &mut String,
    text: &str,
    total_bytes: &mut u64,
    limit: u64,
) -> Result<(), StreamError> {
    *total_bytes = total_bytes.saturating_add(text.len() as u64);
    if *total_bytes > limit {
        return Err(StreamError::new(format!(
            "asciidoc expanded size exceeds max_file_bytes ({limit})"
        )));
    }
    out.push_str(text);
    Ok(())
}

fn expand_attributes(
    input: &str,
    attrs: &HashMap<String, String>,
    ctx: &ReadCtx<'_>,
) -> Result<String, StreamError> {
    if !input.contains('{') || attrs.is_empty() {
        return Ok(input.to_string());
    }
    let mut current = input.to_string();
    let mut depth = 0;
    while depth < MAX_ATTR_EXPANSION_DEPTH {
        let mut next = String::with_capacity(current.len());
        let mut changed = false;
        let mut pos = 0;
        while pos < current.len() {
            let rest = &current[pos..];
            if rest.starts_with("\\{") {
                next.push('{');
                pos += 2;
                continue;
            }
            if rest.starts_with('{')
                && let Some(close) = rest[1..].find('}')
            {
                let key = &rest[1..1 + close];
                if !key.is_empty()
                    && key
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                    && let Some(val) = attrs.get(key)
                {
                    if next.len() + val.len() > ctx.limits.max_file_bytes as usize {
                        return Err(StreamError::new(format!(
                            "asciidoc attribute expansion exceeds max_file_bytes ({})",
                            ctx.limits.max_file_bytes
                        )));
                    }
                    next.push_str(val);
                    pos += close + 2;
                    changed = true;
                    continue;
                }
            }
            let ch = rest.chars().next().unwrap();
            next.push(ch);
            pos += ch.len_utf8();
        }
        current = next;
        if !changed {
            break;
        }
        depth += 1;
        if depth == MAX_ATTR_EXPANSION_DEPTH && current.contains('{') {
            ctx.report.warn(
                "asciidoc-attr-depth-exceeded",
                ctx.source,
                "attribute expansion depth limit (8) reached",
            );
            break;
        }
    }
    Ok(current)
}

fn parse_attribute_def(trimmed: &str) -> Option<(&str, Option<&str>)> {
    let rest = trimmed.strip_prefix(':')?;
    let (raw_name, val) = rest.split_once(':')?;
    if raw_name.is_empty() || raw_name.contains(' ') {
        return None;
    }
    if let Some(name) = raw_name.strip_prefix('!') {
        return (!name.is_empty()).then_some((name, None));
    }
    if let Some(name) = raw_name.strip_suffix('!') {
        return (!name.is_empty()).then_some((name, None));
    }
    if raw_name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        Some((raw_name, Some(val.trim())))
    } else {
        None
    }
}

fn handle_conditional<'a>(
    trimmed: &'a str,
    attrs: &HashMap<String, String>,
    cond_stack: &mut Vec<bool>,
) -> Option<Option<&'a str>> {
    if trimmed.starts_with("endif::") && trimmed.ends_with(']') {
        cond_stack.pop();
        return Some(None);
    }
    let (negate, rest) = if let Some(r) = trimmed.strip_prefix("ifdef::") {
        (false, r)
    } else if let Some(r) = trimmed.strip_prefix("ifndef::") {
        (true, r)
    } else {
        return None;
    };

    let open = rest.find('[')?;
    if !rest.ends_with(']') {
        return None;
    }
    let expr = rest[..open].trim();
    let inline = &rest[open + 1..rest.len() - 1];
    let defined = if expr.contains('+') {
        expr.split('+').all(|k| attrs.contains_key(k.trim()))
    } else {
        expr.split(',').any(|k| attrs.contains_key(k.trim()))
    };
    let active = if negate { !defined } else { defined };

    if inline.is_empty() {
        cond_stack.push(active);
        Some(None)
    } else if active && cond_stack.iter().all(|&c| c) {
        Some(Some(inline))
    } else {
        Some(None)
    }
}

fn parse_include_directive(trimmed: &str) -> Option<(&str, &str)> {
    let rest = trimmed.strip_prefix("include::")?;
    let open = rest.find('[')?;
    if !rest.ends_with(']') {
        return None;
    }
    let target = rest[..open].trim();
    let opts = &rest[open + 1..rest.len() - 1];
    (!target.is_empty()).then_some((target, opts))
}

#[allow(clippy::too_many_arguments)]
fn handle_include(
    target: &str,
    raw_opts: &str,
    current_dir: &Path,
    canon_root: &Path,
    ctx: &ReadCtx<'_>,
    opts: AsciiDocOptions,
    include_depth: usize,
    active_stack: &mut HashSet<PathBuf>,
    attrs: &mut HashMap<String, String>,
    total_bytes: &mut u64,
    out: &mut String,
) -> Result<(), StreamError> {
    if !opts.allow_includes {
        ctx.report.warn(
            "asciidoc-include-blocked",
            ctx.source,
            format!("include::{target} blocked by policy (asciidoc_allow_includes = false)"),
        );
        return Ok(());
    }
    if include_depth >= opts.max_include_depth {
        ctx.report.warn(
            "asciidoc-include-depth",
            ctx.source,
            format!(
                "include::{target} exceeded max_include_depth ({})",
                opts.max_include_depth
            ),
        );
        return Ok(());
    }

    let candidate = current_dir.join(target);
    let is_symlink =
        std::fs::symlink_metadata(&candidate).is_ok_and(|m| m.file_type().is_symlink());
    let canon_target = match candidate.canonicalize() {
        Ok(p) => p,
        Err(_) => {
            if is_symlink {
                ctx.report.warn(
                    "asciidoc-include-blocked",
                    ctx.source,
                    format!("include::{target} symlink rejected"),
                );
            } else {
                ctx.report.warn(
                    "asciidoc-include-missing",
                    ctx.source,
                    format!("include::{target} not found"),
                );
            }
            return Ok(());
        }
    };

    if !canon_target.starts_with(canon_root) {
        ctx.report.warn(
            "asciidoc-include-blocked",
            ctx.source,
            format!("include::{target} escapes input root and was blocked"),
        );
        return Ok(());
    }

    if active_stack.contains(&canon_target) {
        ctx.report.warn(
            "asciidoc-include-cycle",
            ctx.source,
            format!("circular include detected for {target}"),
        );
        return Ok(());
    }

    let meta = match std::fs::metadata(&canon_target) {
        Ok(m) => m,
        Err(e) => {
            ctx.report.warn(
                "asciidoc-include-missing",
                ctx.source,
                format!("failed to stat include::{target}: {e}"),
            );
            return Ok(());
        }
    };

    if total_bytes.saturating_add(meta.len()) > ctx.limits.max_file_bytes {
        ctx.report.warn(
            "asciidoc-include-limit",
            ctx.source,
            format!(
                "include::{target} exceeds aggregate max_file_bytes ({})",
                ctx.limits.max_file_bytes
            ),
        );
        return Ok(());
    }

    let raw_content = match std::fs::read_to_string(&canon_target) {
        Ok(s) => s,
        Err(e) => {
            ctx.report.warn(
                "asciidoc-include-missing",
                ctx.source,
                format!("failed to read include::{target}: {e}"),
            );
            return Ok(());
        }
    };

    *total_bytes = total_bytes.saturating_add(raw_content.len() as u64);
    let filtered = filter_include_content(&raw_content, raw_opts);
    let next_dir = canon_target.parent().unwrap_or(canon_root);

    active_stack.insert(canon_target.clone());
    let res = preprocess_file(
        &filtered,
        next_dir,
        canon_root,
        ctx,
        opts,
        include_depth + 1,
        active_stack,
        attrs,
        total_bytes,
        out,
    );
    active_stack.remove(&canon_target);
    res
}

fn filter_include_content(content: &str, raw_opts: &str) -> String {
    let mut lines_spec: Option<&str> = None;
    let mut tag_spec: Option<&str> = None;
    for part in raw_opts.split(',') {
        let p = part.trim();
        if let Some((k, v)) = p.split_once('=') {
            let v = v.trim().trim_matches('"').trim_matches('\'');
            match k.trim() {
                "lines" => lines_spec = Some(v),
                "tag" | "tags" => tag_spec = Some(v),
                _ => {}
            }
        }
    }

    let all_lines: Vec<&str> = content.lines().collect();
    if let Some(tag_val) = tag_spec {
        let wanted: Vec<&str> = tag_val.split(';').map(str::trim).collect();
        let mut selected = Vec::new();
        let mut active_tag: Option<&str> = None;
        for line in &all_lines {
            let t = line.trim();
            if let Some(tag_name) = parse_tag_marker(t, "tag::") {
                if wanted.contains(&tag_name) {
                    active_tag = Some(tag_name);
                }
                continue;
            }
            if let Some(end_name) = parse_tag_marker(t, "end::") {
                if active_tag == Some(end_name) {
                    active_tag = None;
                }
                continue;
            }
            if active_tag.is_some() {
                selected.push(*line);
            }
        }
        return selected.join("\n");
    }

    if let Some(spec) = lines_spec {
        let mut selected = Vec::new();
        for range in spec.split(';') {
            let r = range.trim();
            if let Some((a, b)) = r.split_once("..") {
                let start = a.trim().parse::<usize>().unwrap_or(1).max(1);
                let end = if b.trim().is_empty() || b.trim() == "-1" {
                    all_lines.len()
                } else {
                    b.trim().parse::<usize>().unwrap_or(all_lines.len())
                };
                for line_no in start..=end.min(all_lines.len()) {
                    selected.push(all_lines[line_no - 1]);
                }
            } else if let Ok(single) = r.parse::<usize>()
                && single >= 1
                && single <= all_lines.len()
            {
                selected.push(all_lines[single - 1]);
            }
        }
        return selected.join("\n");
    }

    content.to_string()
}

fn parse_tag_marker<'a>(trimmed: &'a str, prefix: &str) -> Option<&'a str> {
    let idx = trimmed.find(prefix)?;
    let rest = &trimmed[idx + prefix.len()..];
    let end = rest.find("[]")?;
    Some(rest[..end].trim())
}

#[derive(Debug, Clone, Default)]
struct BlockMeta {
    id: Option<String>,
    style: Option<String>,
    lang: Option<String>,
    caption: Option<String>,
    has_header: bool,
    cols_count: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ListKind {
    Bullet(usize),
    Ordered(usize),
    DefList,
}

struct AsciiDocParser<'a, 'c> {
    arena: &'a Bump,
    lines: Vec<&'a str>,
    ctx: &'c ReadCtx<'c>,
    events: Vec<Event<'a>>,
    doc_title: Option<String>,
    list_stack: Vec<ListKind>,
    pending: BlockMeta,
}

impl<'a, 'c> AsciiDocParser<'a, 'c> {
    fn new(arena: &'a Bump, src: &'a str, ctx: &'c ReadCtx<'c>) -> Self {
        let lines: Vec<&'a str> = src.lines().collect();
        Self {
            arena,
            lines,
            ctx,
            events: Vec::new(),
            doc_title: None,
            list_stack: Vec::new(),
            pending: BlockMeta::default(),
        }
    }

    fn s(&self, text: &str) -> &'a str {
        self.arena.alloc_str(text)
    }

    fn check_depth(&self, depth: usize) -> Result<(), StreamError> {
        if depth > self.ctx.limits.max_nesting {
            return Err(StreamError::new(format!(
                "asciidoc nesting depth {} exceeds limit {}",
                depth, self.ctx.limits.max_nesting
            )));
        }
        Ok(())
    }

    fn take_attr(&mut self) -> Attr<'a> {
        match self.pending.id.take() {
            Some(id) if !id.is_empty() => make_attr(self.arena, &id, &[], &[]),
            _ => None,
        }
    }

    fn close_lists_to(&mut self, target_len: usize) {
        while self.list_stack.len() > target_len {
            match self.list_stack.pop() {
                Some(ListKind::Bullet(_) | ListKind::Ordered(_)) => {
                    self.events.push(Event::End(TagKind::ListItem));
                    self.events.push(Event::End(TagKind::List));
                }
                Some(ListKind::DefList) => {
                    self.events.push(Event::End(TagKind::DefinitionList));
                }
                None => break,
            }
        }
    }

    fn close_all(&mut self) {
        self.close_lists_to(0);
    }

    fn parse(&mut self) -> Result<(), StreamError> {
        let mut idx = 0;

        // Skip leading blank lines or comments before optional document header
        while idx < self.lines.len() {
            let trimmed = self.lines[idx].trim();
            if trimmed.is_empty() || trimmed.starts_with("//") && !trimmed.starts_with("////") {
                idx += 1;
            } else {
                break;
            }
        }

        // Optional document header: `= Title` followed by optional author/rev lines and `:attr:`
        if idx < self.lines.len()
            && let Some((1, title_raw)) = parse_heading_line(self.lines[idx])
        {
            self.doc_title = Some(title_raw.trim().to_string());
            let attr = self.take_attr();
            self.events
                .push(Event::Start(Tag::Heading { level: 1, attr }));
            self.emit_inlines(title_raw.trim(), 0)?;
            self.events.push(Event::End(TagKind::Heading));
            idx += 1;

            // Optional author line (non-empty, not starting with `:`, `[`, `=`, `/`)
            if idx < self.lines.len() {
                let next = self.lines[idx].trim();
                if !next.is_empty()
                    && !next.starts_with(':')
                    && !next.starts_with('[')
                    && !next.starts_with('=')
                    && !next.starts_with("//")
                {
                    idx += 1;
                    // Optional revision line immediately after author
                    if idx < self.lines.len() {
                        let rev = self.lines[idx].trim();
                        if !rev.is_empty()
                            && !rev.starts_with(':')
                            && !rev.starts_with('[')
                            && !rev.starts_with('=')
                        {
                            idx += 1;
                        }
                    }
                }
            }
            // Header attribute lines `:name: value`
            while idx < self.lines.len() {
                let line = self.lines[idx].trim();
                if is_attribute_entry(line) {
                    idx += 1;
                } else {
                    break;
                }
            }
        }

        while idx < self.lines.len() {
            let line = self.lines[idx];
            let trimmed = line.trim();

            if trimmed.is_empty() {
                self.close_lists_to(0);
                self.pending = BlockMeta::default();
                idx += 1;
                continue;
            }

            // Block comment `////`
            if is_delim_line(trimmed, '/', 4) {
                self.close_lists_to(0);
                idx += 1;
                while idx < self.lines.len() && !is_delim_line(self.lines[idx].trim(), '/', 4) {
                    idx += 1;
                }
                if idx < self.lines.len() {
                    idx += 1;
                }
                continue;
            }

            // Single-line comment `// ...`
            if trimmed.starts_with("//") {
                idx += 1;
                continue;
            }

            // Attribute entry `:key: value`
            if is_attribute_entry(trimmed) {
                idx += 1;
                continue;
            }

            // Block anchor `[[id]]` or `[#id]`
            if let Some(id) = parse_block_anchor(trimmed) {
                self.pending.id = Some(id.to_string());
                idx += 1;
                continue;
            }

            // Block attribute list `[source,rust]`, `[NOTE]`, `[cols=...]`, etc.
            if trimmed.starts_with('[') && trimmed.ends_with(']') && !trimmed.starts_with("[[") {
                parse_block_attrs(trimmed, &mut self.pending);
                idx += 1;
                continue;
            }

            // Block title `.Title` (not ordered list `. Item` and not `....`)
            if let Some(cap) = trimmed.strip_prefix('.')
                && !cap.starts_with(' ')
                && !cap.starts_with('.')
                && !cap.is_empty()
            {
                self.pending.caption = Some(cap.trim().to_string());
                idx += 1;
                continue;
            }

            // Thematic break `'''`
            if is_delim_line(trimmed, '\'', 3) {
                self.close_lists_to(0);
                self.pending = BlockMeta::default();
                self.events.push(Event::Atom(Atom::Rule));
                idx += 1;
                continue;
            }

            // Section heading `=`..`======`
            if let Some((level, title)) = parse_heading_line(line) {
                self.close_lists_to(0);
                if level == 1 && self.doc_title.is_none() {
                    self.doc_title = Some(title.trim().to_string());
                }
                let attr = self.take_attr();
                self.pending = BlockMeta::default();
                self.events.push(Event::Start(Tag::Heading { level, attr }));
                self.emit_inlines(title.trim(), 0)?;
                self.events.push(Event::End(TagKind::Heading));
                idx += 1;
                continue;
            }

            // Delimited source/listing block `----`
            if is_delim_line(trimmed, '-', 4) {
                self.close_lists_to(0);
                let delim = trimmed;
                idx += 1;
                let mut body = Vec::new();
                while idx < self.lines.len() && self.lines[idx].trim() != delim {
                    body.push(self.lines[idx]);
                    idx += 1;
                }
                if idx < self.lines.len() {
                    idx += 1;
                }
                let lang = self.pending.lang.take().unwrap_or_default();
                let attr = self.take_attr();
                self.pending = BlockMeta::default();
                self.events.push(Event::Start(Tag::CodeBlock {
                    lang: self.s(&lang),
                    attr,
                }));
                let text = body.join("\n");
                self.events.push(Event::Atom(Atom::Text(self.s(&text))));
                self.events.push(Event::End(TagKind::CodeBlock));
                continue;
            }

            // Delimited literal block `....`
            if is_delim_line(trimmed, '.', 4) {
                self.close_lists_to(0);
                let delim = trimmed;
                idx += 1;
                let mut body = Vec::new();
                while idx < self.lines.len() && self.lines[idx].trim() != delim {
                    body.push(self.lines[idx]);
                    idx += 1;
                }
                if idx < self.lines.len() {
                    idx += 1;
                }
                let style = self.pending.style.take();
                let attr = self.take_attr();
                self.pending = BlockMeta::default();
                if style.as_deref() == Some("verse") {
                    self.emit_verse(&body)?;
                } else {
                    self.events
                        .push(Event::Start(Tag::CodeBlock { lang: "", attr }));
                    let text = body.join("\n");
                    self.events.push(Event::Atom(Atom::Text(self.s(&text))));
                    self.events.push(Event::End(TagKind::CodeBlock));
                }
                continue;
            }

            // Delimited quote/verse block `____`
            if is_delim_line(trimmed, '_', 4) {
                self.close_lists_to(0);
                let delim = trimmed;
                idx += 1;
                let mut body = Vec::new();
                while idx < self.lines.len() && self.lines[idx].trim() != delim {
                    body.push(self.lines[idx]);
                    idx += 1;
                }
                if idx < self.lines.len() {
                    idx += 1;
                }
                let style = self.pending.style.take();
                self.pending = BlockMeta::default();
                if style.as_deref() == Some("verse") {
                    self.emit_verse(&body)?;
                } else if let Some(kind) = style.as_deref().and_then(parse_callout_kind) {
                    self.events.push(Event::Start(Tag::Callout(kind)));
                    self.emit_sub_lines(&body)?;
                    self.events.push(Event::End(TagKind::Callout));
                } else {
                    self.events.push(Event::Start(Tag::BlockQuote));
                    self.emit_sub_lines(&body)?;
                    self.events.push(Event::End(TagKind::BlockQuote));
                }
                continue;
            }

            // Delimited example/admonition block `====`
            if is_delim_line(trimmed, '=', 4) {
                self.close_lists_to(0);
                let delim = trimmed;
                idx += 1;
                let mut body = Vec::new();
                while idx < self.lines.len() && self.lines[idx].trim() != delim {
                    body.push(self.lines[idx]);
                    idx += 1;
                }
                if idx < self.lines.len() {
                    idx += 1;
                }
                let style = self.pending.style.take();
                let attr = self.take_attr();
                self.pending = BlockMeta::default();
                if let Some(kind) = style.as_deref().and_then(parse_callout_kind) {
                    self.events.push(Event::Start(Tag::Callout(kind)));
                    self.emit_sub_lines(&body)?;
                    self.events.push(Event::End(TagKind::Callout));
                } else {
                    self.events.push(Event::Start(Tag::Div { attr }));
                    self.emit_sub_lines(&body)?;
                    self.events.push(Event::End(TagKind::Div));
                }
                continue;
            }

            // Delimited passthrough / stem math block `++++`
            if is_delim_line(trimmed, '+', 4) {
                self.close_lists_to(0);
                let delim = trimmed;
                idx += 1;
                let mut body = Vec::new();
                while idx < self.lines.len() && self.lines[idx].trim() != delim {
                    body.push(self.lines[idx]);
                    idx += 1;
                }
                if idx < self.lines.len() {
                    idx += 1;
                }
                let style = self.pending.style.take();
                self.pending = BlockMeta::default();
                let content = body.join("\n");
                if let Some(notation) = style.as_deref().and_then(parse_math_style) {
                    self.events.push(Event::Start(Tag::Paragraph));
                    self.events.push(Event::Atom(Atom::Math {
                        notation,
                        display: true,
                        source: self.s(content.trim()),
                    }));
                    self.events.push(Event::End(TagKind::Paragraph));
                } else {
                    self.emit_raw_block(&content);
                }
                continue;
            }

            // Pipe table `|===`
            if trimmed.starts_with("|===") {
                self.close_lists_to(0);
                idx += 1;
                let mut table_lines = Vec::new();
                while idx < self.lines.len() && !self.lines[idx].trim().starts_with("|===") {
                    table_lines.push(self.lines[idx]);
                    idx += 1;
                }
                if idx < self.lines.len() {
                    idx += 1;
                }
                let meta = std::mem::take(&mut self.pending);
                self.emit_table(&table_lines, &meta)?;
                continue;
            }

            // Block image `image::target[alt]`
            if let Some((target, alt)) = parse_block_image(trimmed) {
                self.close_lists_to(0);
                let caption = self.pending.caption.take();
                let attr = self.take_attr();
                self.pending = BlockMeta::default();
                let url = resolve_image(self.arena, self.ctx, target);
                if let Some(cap) = caption {
                    self.events.push(Event::Start(Tag::Figure { attr }));
                    self.events.push(Event::Start(Tag::Image {
                        url,
                        title: "",
                        attr: None,
                    }));
                    if !alt.is_empty() {
                        self.events.push(Event::Atom(Atom::Text(self.s(alt))));
                    }
                    self.events.push(Event::End(TagKind::Image));
                    self.events.push(Event::Start(Tag::Caption));
                    self.events.push(Event::Start(Tag::Plain));
                    self.emit_inlines(&cap, 0)?;
                    self.events.push(Event::End(TagKind::Plain));
                    self.events.push(Event::End(TagKind::Caption));
                    self.events.push(Event::End(TagKind::Figure));
                } else {
                    self.events.push(Event::Start(Tag::Paragraph));
                    self.events.push(Event::Start(Tag::Image {
                        url,
                        title: "",
                        attr,
                    }));
                    if !alt.is_empty() {
                        self.events.push(Event::Atom(Atom::Text(self.s(alt))));
                    }
                    self.events.push(Event::End(TagKind::Image));
                    self.events.push(Event::End(TagKind::Paragraph));
                }
                idx += 1;
                continue;
            }

            // Admonition paragraph `NOTE: ...`, `TIP: ...`, etc.
            if let Some((kind, rest)) = parse_admonition_prefix(trimmed) {
                self.close_lists_to(0);
                self.pending = BlockMeta::default();
                let mut para_lines = vec![rest];
                idx += 1;
                while idx < self.lines.len() && is_para_continuation(self.lines[idx]) {
                    para_lines.push(self.lines[idx].trim());
                    idx += 1;
                }
                self.events.push(Event::Start(Tag::Callout(kind)));
                self.events.push(Event::Start(Tag::Paragraph));
                self.emit_para_lines(&para_lines)?;
                self.events.push(Event::End(TagKind::Paragraph));
                self.events.push(Event::End(TagKind::Callout));
                continue;
            }

            // Unordered list `*`..`*****` or `-`
            if let Some((depth, checked, item_text)) = parse_bullet_item(line) {
                self.pending = BlockMeta::default();
                self.enter_list(ListKind::Bullet(depth), None, checked)?;
                self.events.push(Event::Start(Tag::Plain));
                self.emit_inlines(item_text, 0)?;
                self.events.push(Event::End(TagKind::Plain));
                idx += 1;
                continue;
            }

            // Ordered list `.`..`.....`
            if let Some((depth, item_text)) = parse_ordered_item(line) {
                self.pending = BlockMeta::default();
                self.enter_list(ListKind::Ordered(depth), Some(1), None)?;
                self.events.push(Event::Start(Tag::Plain));
                self.emit_inlines(item_text, 0)?;
                self.events.push(Event::End(TagKind::Plain));
                idx += 1;
                continue;
            }

            // Description list `term:: def`
            if let Some((term, def_inline)) = parse_term_item(trimmed) {
                self.pending = BlockMeta::default();
                if self.list_stack.last() != Some(&ListKind::DefList) {
                    self.close_lists_to(0);
                    self.events.push(Event::Start(Tag::DefinitionList));
                    self.list_stack.push(ListKind::DefList);
                }
                self.events.push(Event::Start(Tag::DefinitionTerm));
                self.emit_inlines(term.trim(), 0)?;
                self.events.push(Event::End(TagKind::DefinitionTerm));
                self.events.push(Event::Start(Tag::DefinitionDef));
                self.events.push(Event::Start(Tag::Plain));
                if !def_inline.trim().is_empty() {
                    self.emit_inlines(def_inline.trim(), 0)?;
                } else if idx + 1 < self.lines.len() && is_para_continuation(self.lines[idx + 1]) {
                    idx += 1;
                    self.emit_inlines(self.lines[idx].trim(), 0)?;
                }
                self.events.push(Event::End(TagKind::Plain));
                self.events.push(Event::End(TagKind::DefinitionDef));
                idx += 1;
                continue;
            }

            // Plain paragraph
            self.close_lists_to(0);
            let pending_style = self.pending.style.take();
            let pending_lang = self.pending.lang.take();
            let pending_attr = self.take_attr();
            self.pending = BlockMeta::default();

            let mut para_lines = vec![line];
            idx += 1;
            while idx < self.lines.len() && is_para_continuation(self.lines[idx]) {
                para_lines.push(self.lines[idx]);
                idx += 1;
            }

            if pending_style.as_deref() == Some("source") {
                let lang = pending_lang.unwrap_or_default();
                self.events.push(Event::Start(Tag::CodeBlock {
                    lang: self.s(&lang),
                    attr: pending_attr,
                }));
                let joined = para_lines.join("\n");
                self.events.push(Event::Atom(Atom::Text(self.s(&joined))));
                self.events.push(Event::End(TagKind::CodeBlock));
            } else if let Some(kind) = pending_style.as_deref().and_then(parse_callout_kind) {
                self.events.push(Event::Start(Tag::Callout(kind)));
                self.events.push(Event::Start(Tag::Paragraph));
                self.emit_para_lines(&para_lines)?;
                self.events.push(Event::End(TagKind::Paragraph));
                self.events.push(Event::End(TagKind::Callout));
            } else if let Some(notation) = pending_style.as_deref().and_then(parse_math_style) {
                let joined = para_lines.join("\n");
                self.events.push(Event::Start(Tag::Paragraph));
                self.events.push(Event::Atom(Atom::Math {
                    notation,
                    display: true,
                    source: self.s(joined.trim()),
                }));
                self.events.push(Event::End(TagKind::Paragraph));
            } else {
                self.events.push(Event::Start(Tag::Paragraph));
                self.emit_para_lines(&para_lines)?;
                self.events.push(Event::End(TagKind::Paragraph));
            }
        }
        Ok(())
    }

    fn enter_list(
        &mut self,
        kind: ListKind,
        start: Option<u32>,
        checked: Option<bool>,
    ) -> Result<(), StreamError> {
        let target_depth = match kind {
            ListKind::Bullet(d) | ListKind::Ordered(d) => d,
            ListKind::DefList => 1,
        };
        self.check_depth(target_depth)?;

        // Pop deeper or mismatched lists
        while let Some(&top) = self.list_stack.last() {
            let top_depth = match top {
                ListKind::Bullet(d) | ListKind::Ordered(d) => d,
                ListKind::DefList => 0,
            };
            if top == kind {
                // Sibling item in the same list: close previous item, open new item
                self.events.push(Event::End(TagKind::ListItem));
                self.events.push(Event::Start(Tag::ListItem { checked }));
                return Ok(());
            } else if top_depth >= target_depth {
                self.close_lists_to(self.list_stack.len() - 1);
            } else {
                break;
            }
        }

        // Open new list level
        self.events.push(Event::Start(Tag::List { start }));
        self.events.push(Event::Start(Tag::ListItem { checked }));
        self.list_stack.push(kind);
        Ok(())
    }

    fn emit_sub_lines(&mut self, sub_lines: &[&'a str]) -> Result<(), StreamError> {
        let joined = sub_lines.join("\n");
        let mut sub = AsciiDocParser::new(self.arena, self.s(&joined), self.ctx);
        sub.parse()?;
        sub.close_all();
        self.events.extend(sub.events);
        Ok(())
    }

    fn emit_verse(&mut self, body: &[&'a str]) -> Result<(), StreamError> {
        self.events.push(Event::Start(Tag::LineBlock));
        for line in body {
            self.events.push(Event::Start(Tag::Line));
            self.emit_inlines(line, 0)?;
            self.events.push(Event::End(TagKind::Line));
        }
        self.events.push(Event::End(TagKind::LineBlock));
        Ok(())
    }

    fn emit_raw_block(&mut self, content: &str) {
        match self.ctx.raw {
            RawPolicy::Strip => {
                self.ctx.report.warn(
                    "raw-html-stripped",
                    self.ctx.source,
                    "passthrough HTML block stripped",
                );
            }
            RawPolicy::Escape | RawPolicy::Allow => {
                self.events.push(Event::Atom(Atom::RawBlock {
                    format: "html",
                    text: self.s(content),
                }));
            }
        }
    }

    fn emit_table(&mut self, table_lines: &[&str], meta: &BlockMeta) -> Result<(), StreamError> {
        // Parse rows separated by newlines or cells split by `|`.
        // AsciiDoc convention: if a blank line separates the first row from remaining rows,
        // the first row is the header unless explicitly disabled.
        let mut rows: Vec<Vec<String>> = Vec::new();
        let mut blank_after_first = false;
        let mut saw_first_row = false;

        for line in table_lines {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                if saw_first_row && rows.len() == 1 {
                    blank_after_first = true;
                }
                continue;
            }
            if !trimmed.starts_with('|') {
                continue;
            }
            saw_first_row = true;
            let cells: Vec<String> = trimmed[1..]
                .split('|')
                .map(|c| c.trim().to_string())
                .collect();
            if !cells.is_empty() {
                rows.push(cells);
            }
        }

        if rows.is_empty() {
            return Ok(());
        }

        let cols = meta
            .cols_count
            .unwrap_or_else(|| rows.iter().map(Vec::len).max().unwrap_or(1))
            .max(1);
        let aligns = self.arena.alloc_slice_copy(&vec![Align::Default; cols]);
        let attr = meta
            .id
            .as_deref()
            .filter(|id| !id.is_empty())
            .and_then(|id| make_attr(self.arena, id, &[], &[]));
        self.events.push(Event::Start(Tag::Table { aligns, attr }));

        if let Some(cap) = &meta.caption {
            self.events.push(Event::Start(Tag::Caption));
            self.events.push(Event::Start(Tag::Plain));
            self.emit_inlines(cap, 0)?;
            self.events.push(Event::End(TagKind::Plain));
            self.events.push(Event::End(TagKind::Caption));
        }

        let has_header = (meta.has_header || blank_after_first) && rows.len() > 1;
        let mut body_start = 0;
        if has_header {
            self.events.push(Event::Start(Tag::TableHead));
            self.emit_table_row(&rows[0], true)?;
            self.events.push(Event::End(TagKind::TableHead));
            body_start = 1;
        }

        self.events.push(Event::Start(Tag::TableBody));
        for row in &rows[body_start..] {
            self.emit_table_row(row, false)?;
        }
        self.events.push(Event::End(TagKind::TableBody));
        self.events.push(Event::End(TagKind::Table));
        Ok(())
    }

    fn emit_table_row(&mut self, cells: &[String], header: bool) -> Result<(), StreamError> {
        self.events.push(Event::Start(Tag::TableRow));
        for cell in cells {
            self.events.push(Event::Start(Tag::TableCell {
                align: Align::Default,
                colspan: 1,
                rowspan: 1,
                header,
            }));
            self.events.push(Event::Start(Tag::Plain));
            self.emit_inlines(cell, 0)?;
            self.events.push(Event::End(TagKind::Plain));
            self.events.push(Event::End(TagKind::TableCell));
        }
        self.events.push(Event::End(TagKind::TableRow));
        Ok(())
    }

    fn emit_para_lines(&mut self, lines: &[&str]) -> Result<(), StreamError> {
        for (i, line) in lines.iter().enumerate() {
            let trimmed_end = line.trim_end();
            let (content, hard) = if let Some(stripped) = trimmed_end.strip_suffix(" +") {
                (stripped, true)
            } else {
                (trimmed_end, false)
            };
            self.emit_inlines(content.trim_start(), 0)?;
            if i + 1 < lines.len() {
                if hard {
                    self.events.push(Event::Atom(Atom::HardBreak));
                } else {
                    self.events.push(Event::Atom(Atom::SoftBreak));
                }
            }
        }
        Ok(())
    }

    fn emit_inlines(&mut self, text: &str, depth: usize) -> Result<(), StreamError> {
        self.check_depth(depth)?;
        let mut pos = 0;
        let mut plain_start = 0;

        while pos < text.len() {
            let rest = &text[pos..];

            // Backslash escape for punctuation
            if rest.starts_with('\\') && rest.len() > 1 {
                let next_ch = rest[1..].chars().next().unwrap();
                if matches!(
                    next_ch,
                    '*' | '_' | '`' | '^' | '~' | '\\' | '<' | '[' | ':'
                ) {
                    if pos > plain_start {
                        self.events
                            .push(Event::Atom(Atom::Text(self.s(&text[plain_start..pos]))));
                    }
                    self.events
                        .push(Event::Atom(Atom::Text(self.s(&next_ch.to_string()))));
                    pos += 1 + next_ch.len_utf8();
                    plain_start = pos;
                    continue;
                }
            }

            // Inline math macros: stem:[...], latexmath:[...], asciimath:[...]
            if let Some((macro_len, notation, inner)) = parse_inline_math(rest) {
                if pos > plain_start {
                    self.events
                        .push(Event::Atom(Atom::Text(self.s(&text[plain_start..pos]))));
                }
                self.events.push(Event::Atom(Atom::Math {
                    notation,
                    display: false,
                    source: self.s(inner.trim()),
                }));
                pos += macro_len;
                plain_start = pos;
                continue;
            }

            // Inline image: image:path[alt]
            if let Some((macro_len, target, alt)) = parse_inline_image(rest) {
                if pos > plain_start {
                    self.events
                        .push(Event::Atom(Atom::Text(self.s(&text[plain_start..pos]))));
                }
                let url = resolve_image(self.arena, self.ctx, target);
                self.events.push(Event::Start(Tag::Image {
                    url,
                    title: "",
                    attr: None,
                }));
                if !alt.is_empty() {
                    self.events.push(Event::Atom(Atom::Text(self.s(alt))));
                }
                self.events.push(Event::End(TagKind::Image));
                pos += macro_len;
                plain_start = pos;
                continue;
            }

            // Inline link: link:url[label]
            if let Some((macro_len, raw_url, label)) = parse_link_macro(rest) {
                if pos > plain_start {
                    self.events
                        .push(Event::Atom(Atom::Text(self.s(&text[plain_start..pos]))));
                }
                let url = resolve_link(self.arena, self.ctx, raw_url);
                self.events.push(Event::Start(Tag::Link {
                    url,
                    title: "",
                    attr: None,
                }));
                let display = if label.is_empty() { raw_url } else { label };
                self.emit_inlines(display, depth + 1)?;
                self.events.push(Event::End(TagKind::Link));
                pos += macro_len;
                plain_start = pos;
                continue;
            }

            // Autolink: https://...[label] or http://...[label]
            if (rest.starts_with("https://") || rest.starts_with("http://"))
                && let Some((link_len, raw_url, label)) = parse_autolink(rest)
            {
                if pos > plain_start {
                    self.events
                        .push(Event::Atom(Atom::Text(self.s(&text[plain_start..pos]))));
                }
                let url = resolve_link(self.arena, self.ctx, raw_url);
                self.events.push(Event::Start(Tag::Link {
                    url,
                    title: "",
                    attr: None,
                }));
                let display = label.unwrap_or(raw_url);
                self.events.push(Event::Atom(Atom::Text(self.s(display))));
                self.events.push(Event::End(TagKind::Link));
                pos += link_len;
                plain_start = pos;
                continue;
            }

            // Cross-reference <<anchor,label>> or <<anchor>>
            if rest.starts_with("<<")
                && let Some(end_rel) = rest[2..].find(">>")
            {
                if pos > plain_start {
                    self.events
                        .push(Event::Atom(Atom::Text(self.s(&text[plain_start..pos]))));
                }
                let inner = &rest[2..2 + end_rel];
                let (anchor, label) = match inner.split_once(',') {
                    Some((a, l)) => (a.trim(), l.trim()),
                    None => (inner.trim(), inner.trim()),
                };
                let url = self.s(&format!("#{anchor}"));
                self.events.push(Event::Start(Tag::Link {
                    url,
                    title: "",
                    attr: None,
                }));
                self.events.push(Event::Atom(Atom::Text(self.s(label))));
                self.events.push(Event::End(TagKind::Link));
                pos += 4 + end_rel;
                plain_start = pos;
                continue;
            }

            // Inline anchor [[id]]
            if rest.starts_with("[[")
                && let Some(end_rel) = rest[2..].find("]]")
            {
                if pos > plain_start {
                    self.events
                        .push(Event::Atom(Atom::Text(self.s(&text[plain_start..pos]))));
                }
                let id = rest[2..2 + end_rel].trim();
                if !id.is_empty() {
                    let attr = make_attr(self.arena, id, &[], &[]);
                    self.events.push(Event::Start(Tag::Span { attr }));
                    self.events.push(Event::End(TagKind::Span));
                }
                pos += 4 + end_rel;
                plain_start = pos;
                continue;
            }

            // Inline formatting: *bold*, _italic_, `code`, ^super^, ~sub~
            let ch = rest.chars().next().unwrap();
            if let Some((span_len, inner, kind)) = match ch {
                '*' => find_delimited_span(rest, '*').map(|(l, i)| (l, i, SpanKind::Strong)),
                '_' => find_delimited_span(rest, '_').map(|(l, i)| (l, i, SpanKind::Emph)),
                '`' => find_delimited_span(rest, '`').map(|(l, i)| (l, i, SpanKind::Code)),
                '^' => find_delimited_span(rest, '^').map(|(l, i)| (l, i, SpanKind::Super)),
                '~' => find_delimited_span(rest, '~').map(|(l, i)| (l, i, SpanKind::Sub)),
                _ => None,
            } {
                if pos > plain_start {
                    self.events
                        .push(Event::Atom(Atom::Text(self.s(&text[plain_start..pos]))));
                }
                match kind {
                    SpanKind::Code => {
                        self.events.push(Event::Atom(Atom::Code {
                            text: self.s(inner),
                            attr: None,
                        }));
                    }
                    SpanKind::Strong => {
                        self.events.push(Event::Start(Tag::Strong));
                        self.emit_inlines(inner, depth + 1)?;
                        self.events.push(Event::End(TagKind::Strong));
                    }
                    SpanKind::Emph => {
                        self.events.push(Event::Start(Tag::Emphasis));
                        self.emit_inlines(inner, depth + 1)?;
                        self.events.push(Event::End(TagKind::Emphasis));
                    }
                    SpanKind::Super => {
                        self.events.push(Event::Start(Tag::Superscript));
                        self.emit_inlines(inner, depth + 1)?;
                        self.events.push(Event::End(TagKind::Superscript));
                    }
                    SpanKind::Sub => {
                        self.events.push(Event::Start(Tag::Subscript));
                        self.emit_inlines(inner, depth + 1)?;
                        self.events.push(Event::End(TagKind::Subscript));
                    }
                }
                pos += span_len;
                plain_start = pos;
                continue;
            }

            pos += ch.len_utf8();
        }

        if plain_start < text.len() {
            self.events
                .push(Event::Atom(Atom::Text(self.s(&text[plain_start..]))));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
enum SpanKind {
    Strong,
    Emph,
    Code,
    Super,
    Sub,
}

fn find_delimited_span(s: &str, delim: char) -> Option<(usize, &str)> {
    let dlen = delim.len_utf8();
    if !s.starts_with(delim) || s.len() <= dlen * 2 {
        return None;
    }
    // Disallow immediate whitespace after opening delimiter
    let after_open = &s[dlen..];
    if after_open.starts_with(char::is_whitespace) {
        return None;
    }
    let close_rel = after_open.find(delim)?;
    if close_rel == 0 {
        return None;
    }
    let inner = &after_open[..close_rel];
    if inner.ends_with(char::is_whitespace) {
        return None;
    }
    Some((dlen + close_rel + dlen, inner))
}

fn is_delim_line(trimmed: &str, ch: char, min_len: usize) -> bool {
    trimmed.len() >= min_len && trimmed.chars().all(|c| c == ch)
}

fn is_attribute_entry(trimmed: &str) -> bool {
    if let Some(rest) = trimmed.strip_prefix(':')
        && let Some((name, _)) = rest.split_once(':')
    {
        return !name.is_empty()
            && !name.contains(' ')
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '!');
    }
    false
}

fn parse_heading_line(line: &str) -> Option<(u8, &str)> {
    let trimmed = line.trim_start();
    if !trimmed.starts_with('=') {
        return None;
    }
    let count = trimmed.bytes().take_while(|&b| b == b'=').count();
    if !(1..=6).contains(&count) {
        return None;
    }
    let rest = trimmed[count..].strip_prefix(' ')?;
    if rest.trim().is_empty() {
        return None;
    }
    Some((count as u8, rest))
}

fn parse_block_anchor(trimmed: &str) -> Option<&str> {
    if let Some(inner) = trimmed
        .strip_prefix("[[")
        .and_then(|s| s.strip_suffix("]]"))
    {
        let id = inner.split(',').next().unwrap_or("").trim();
        if !id.is_empty() {
            return Some(id);
        }
    }
    if let Some(inner) = trimmed.strip_prefix("[#").and_then(|s| s.strip_suffix(']')) {
        let id = inner.trim();
        if !id.is_empty() && !id.contains(' ') {
            return Some(id);
        }
    }
    None
}

fn parse_block_attrs(trimmed: &str, meta: &mut BlockMeta) {
    let inner = &trimmed[1..trimmed.len() - 1];
    for (idx, part) in inner.split(',').enumerate() {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        if idx == 0 && !p.contains('=') {
            if let Some(stripped) = p.strip_prefix('%') {
                if stripped == "header" {
                    meta.has_header = true;
                }
            } else if let Some(id) = p.strip_prefix('#') {
                meta.id = Some(id.to_string());
            } else {
                meta.style = Some(p.to_ascii_lowercase());
            }
            continue;
        }
        if idx == 1 && meta.style.as_deref() == Some("source") && !p.contains('=') {
            meta.lang = Some(p.to_string());
            continue;
        }
        if let Some((k, v)) = p.split_once('=') {
            let k = k.trim();
            let v = v.trim().trim_matches('"').trim_matches('\'');
            match k {
                "id" => meta.id = Some(v.to_string()),
                "options" | "opts" if v.split(',').any(|o| o.trim() == "header") => {
                    meta.has_header = true;
                }
                "cols" => {
                    if let Ok(n) = v.parse::<usize>() {
                        meta.cols_count = Some(n);
                    } else {
                        let count = v.split(',').count();
                        if count > 0 {
                            meta.cols_count = Some(count);
                        }
                    }
                }
                _ => {}
            }
        } else if p == "%header" {
            meta.has_header = true;
        }
    }
}

fn parse_callout_kind(style: &str) -> Option<CalloutKind> {
    match style.to_ascii_uppercase().as_str() {
        "NOTE" => Some(CalloutKind::Note),
        "TIP" => Some(CalloutKind::Tip),
        "IMPORTANT" => Some(CalloutKind::Important),
        "WARNING" => Some(CalloutKind::Warning),
        "CAUTION" => Some(CalloutKind::Caution),
        _ => None,
    }
}

fn parse_math_style(style: &str) -> Option<MathNotation> {
    match style.to_ascii_lowercase().as_str() {
        "stem" | "latexmath" => Some(MathNotation::Latex),
        "asciimath" => Some(MathNotation::AsciiMath),
        _ => None,
    }
}

fn parse_admonition_prefix(trimmed: &str) -> Option<(CalloutKind, &str)> {
    for (prefix, kind) in [
        ("NOTE:", CalloutKind::Note),
        ("TIP:", CalloutKind::Tip),
        ("IMPORTANT:", CalloutKind::Important),
        ("WARNING:", CalloutKind::Warning),
        ("CAUTION:", CalloutKind::Caution),
    ] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return Some((kind, rest.trim_start()));
        }
    }
    None
}

fn parse_block_image(trimmed: &str) -> Option<(&str, &str)> {
    let rest = trimmed.strip_prefix("image::")?;
    let open = rest.find('[')?;
    if !rest.ends_with(']') {
        return None;
    }
    let target = rest[..open].trim();
    let attrs = &rest[open + 1..rest.len() - 1];
    let alt = attrs.split(',').next().unwrap_or("").trim();
    Some((target, alt))
}

fn parse_inline_image(rest: &str) -> Option<(usize, &str, &str)> {
    let after = rest.strip_prefix("image:")?;
    if after.starts_with(':') {
        return None;
    }
    let open = after.find('[')?;
    let close = after[open + 1..].find(']')?;
    let target = after[..open].trim();
    let attrs = &after[open + 1..open + 1 + close];
    let alt = attrs.split(',').next().unwrap_or("").trim();
    Some(("image:".len() + open + 1 + close + 1, target, alt))
}

fn parse_inline_math(rest: &str) -> Option<(usize, MathNotation, &str)> {
    for (prefix, notation) in [
        ("stem:[", MathNotation::Latex),
        ("latexmath:[", MathNotation::Latex),
        ("asciimath:[", MathNotation::AsciiMath),
    ] {
        if let Some(after) = rest.strip_prefix(prefix)
            && let Some(close) = after.find(']')
        {
            return Some((prefix.len() + close + 1, notation, &after[..close]));
        }
    }
    None
}

fn parse_link_macro(rest: &str) -> Option<(usize, &str, &str)> {
    let after = rest.strip_prefix("link:")?;
    let open = after.find('[')?;
    let close = after[open + 1..].find(']')?;
    let url = after[..open].trim();
    let label = after[open + 1..open + 1 + close].trim();
    Some(("link:".len() + open + 1 + close + 1, url, label))
}

fn parse_autolink(rest: &str) -> Option<(usize, &str, Option<&str>)> {
    let url_end = rest
        .find(|c: char| c.is_whitespace() || matches!(c, '[' | ']' | '<' | '>' | ')' | ','))
        .unwrap_or(rest.len());
    let raw_url = &rest[..url_end];
    if raw_url.is_empty() {
        return None;
    }
    if rest[url_end..].starts_with('[')
        && let Some(close) = rest[url_end + 1..].find(']')
    {
        let label = &rest[url_end + 1..url_end + 1 + close];
        return Some((url_end + 1 + close + 1, raw_url, Some(label)));
    }
    Some((url_end, raw_url, None))
}

fn parse_bullet_item(line: &str) -> Option<(usize, Option<bool>, &str)> {
    let trimmed = line.trim_start();
    let (depth, rest) = if let Some(after) = trimmed.strip_prefix("- ") {
        (1, after)
    } else if trimmed.starts_with('*') {
        let count = trimmed.bytes().take_while(|&b| b == b'*').count();
        if count > 5 {
            return None;
        }
        let after = trimmed[count..].strip_prefix(' ')?;
        (count, after)
    } else {
        return None;
    };

    if let Some(after_chk) = rest
        .strip_prefix("[x] ")
        .or_else(|| rest.strip_prefix("[X] "))
    {
        Some((depth, Some(true), after_chk))
    } else if let Some(after_chk) = rest.strip_prefix("[ ] ") {
        Some((depth, Some(false), after_chk))
    } else {
        Some((depth, None, rest))
    }
}

fn parse_ordered_item(line: &str) -> Option<(usize, &str)> {
    let trimmed = line.trim_start();
    if !trimmed.starts_with('.') {
        return None;
    }
    let count = trimmed.bytes().take_while(|&b| b == b'.').count();
    if !(1..=5).contains(&count) {
        return None;
    }
    let after = trimmed[count..].strip_prefix(' ')?;
    Some((count, after))
}

fn parse_term_item(trimmed: &str) -> Option<(&str, &str)> {
    let sep = trimmed.find("::")?;
    if sep == 0 {
        return None;
    }
    let term = &trimmed[..sep];
    let after = &trimmed[sep + 2..];
    if !after.is_empty() && !after.starts_with(char::is_whitespace) {
        return None;
    }
    Some((term, after))
}

fn is_para_continuation(line: &str) -> bool {
    let t = line.trim();
    !t.is_empty()
        && !t.starts_with('=')
        && !t.starts_with('[')
        && !t.starts_with("//")
        && !t.starts_with("----")
        && !t.starts_with("....")
        && !t.starts_with("____")
        && !t.starts_with("++++")
        && !t.starts_with("|===")
        && !t.starts_with("'''")
        && !t.starts_with("image::")
        && !is_attribute_entry(t)
        && parse_bullet_item(line).is_none()
        && parse_ordered_item(line).is_none()
        && parse_term_item(t).is_none()
        && parse_admonition_prefix(t).is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use wdconv_assets::AssetStore;
    use wdconv_core::{Limits, Report};

    fn with_asciidoc(
        src: &str,
        raw: RawPolicy,
        check: impl FnOnce(ChapterMeta, Vec<Event<'_>>, &Report),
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
            source: "test.adoc",
        };
        let out = read_asciidoc(&arena, src, &ctx);
        let meta = out.meta;
        let events: Vec<Event<'_>> = out
            .events
            .map(|r| r.expect("unexpected stream error"))
            .collect();
        // Verify stream is strictly balanced via IR tree builder
        let mut it = read_asciidoc(&arena, src, &ctx).events;
        build(&arena, std::iter::from_fn(|| it.next()), DEFAULT_MAX_DEPTH)
            .expect("asciidoc stream must produce a balanced IR tree");
        check(meta, events, &report);
    }

    #[test]
    fn parses_header_sections_inline_and_lists() {
        let src = r#"= Book Title
Author Name
:toc: macro

[[sec-one]]
== Section One

Hello *bold* and _italic_ with `code`, H~2~O and x^2^.

* Item 1
** Nested item
* Item 2

. Step 1
.. Substep
. Step 2

CPU:: Central Processing Unit
RAM:: Random Access Memory
"#;
        with_asciidoc(src, RawPolicy::Strip, |meta, events, report| {
            assert_eq!(meta.title.as_deref(), Some("Book Title"));
            assert!(report.snapshot().is_empty());
            assert!(events.iter().any(|e| matches!(
                e,
                Event::Start(Tag::Heading { level: 2, attr: Some(a) }) if a.id == "sec-one"
            )));
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Event::Start(Tag::Strong)))
            );
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Event::Start(Tag::Emphasis)))
            );
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Event::Start(Tag::Subscript)))
            );
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Event::Start(Tag::Superscript)))
            );
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Event::Atom(Atom::Code { text: "code", .. })))
            );
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Event::Start(Tag::List { start: None })))
            );
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Event::Start(Tag::List { start: Some(1) })))
            );
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Event::Start(Tag::DefinitionList)))
            );
        });
    }

    #[test]
    fn parses_blocks_admonitions_tables_links_and_math() {
        let src = r#"[source,rust]
----
fn main() {}
----

____
A wise quote.
____

NOTE: Remember to test.

[WARNING]
====
Watch out!
====

|===
| Name | Role

| Alice | Author
| Bob | Reviewer
|===

Visit https://example.com[Example] or <<sec-one,Section One>> with stem:[a^2 + b^2 = c^2].
"#;
        with_asciidoc(src, RawPolicy::Strip, |_meta, events, report| {
            assert!(report.snapshot().is_empty());
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Event::Start(Tag::CodeBlock { lang: "rust", .. })))
            );
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Event::Start(Tag::BlockQuote)))
            );
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Event::Start(Tag::Callout(CalloutKind::Note))))
            );
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Event::Start(Tag::Callout(CalloutKind::Warning))))
            );
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Event::Start(Tag::TableHead)))
            );
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Event::Start(Tag::TableBody)))
            );
            assert!(events.iter().any(|e| matches!(
                e,
                Event::Start(Tag::Link {
                    url: "https://example.com",
                    ..
                })
            )));
            assert!(events.iter().any(|e| matches!(
                e,
                Event::Start(Tag::Link {
                    url: "#sec-one",
                    ..
                })
            )));
            assert!(events.iter().any(|e| matches!(
                e,
                Event::Atom(Atom::Math {
                    notation: MathNotation::Latex,
                    display: false,
                    source: "a^2 + b^2 = c^2"
                })
            )));
        });
    }

    #[test]
    fn gates_passthrough_via_raw_policy() {
        let src = "++++\n<div>raw</div>\n++++\n";
        with_asciidoc(src, RawPolicy::Strip, |_meta, events, report| {
            assert!(report.has_code("raw-html-stripped"));
            assert!(
                !events
                    .iter()
                    .any(|e| matches!(e, Event::Atom(Atom::RawBlock { .. })))
            );
        });
        with_asciidoc(src, RawPolicy::Allow, |_meta, events, report| {
            assert!(report.snapshot().is_empty());
            assert!(events.iter().any(|e| matches!(
                e,
                Event::Atom(Atom::RawBlock {
                    format: "html",
                    text: "<div>raw</div>"
                })
            )));
        });
    }

    #[test]
    fn expands_bounded_attributes_and_safe_conditionals() {
        let src = r#":product: wdconv
:nested: {product}-v3
:bomb0: AAAAAAAAAA
:bomb1: {bomb0}{bomb0}
:bomb2: {bomb1}{bomb1}
:bomb3: {bomb2}{bomb2}
:bomb4: {bomb3}{bomb3}
:bomb5: {bomb4}{bomb4}
:bomb6: {bomb5}{bomb5}
:bomb7: {bomb6}{bomb6}
:bomb8: {bomb7}{bomb7}
:bomb9: {bomb8}{bomb8}

Welcome to {nested}.

ifdef::product[]
Product is defined.
endif::[]

ifndef::PATH[]
OS env PATH is NOT leaked into AsciiDoc attributes.
endif::[]

ifdef::missing_attr[Should not appear.]
"#;
        with_asciidoc(src, RawPolicy::Strip, |_meta, events, _report| {
            let text_all: String = events
                .iter()
                .filter_map(|e| match e {
                    Event::Atom(Atom::Text(t)) => Some(*t),
                    _ => None,
                })
                .collect();
            assert!(text_all.contains("Welcome to wdconv-v3."));
            assert!(text_all.contains("Product is defined."));
            assert!(text_all.contains("OS env PATH is NOT leaked"));
            assert!(!text_all.contains("Should not appear."));
        });

        let rec_src = ":a: {b}\n:b: {a}\n\n{a}\n";
        with_asciidoc(rec_src, RawPolicy::Strip, |_meta, _events, report| {
            assert!(report.has_code("asciidoc-attr-depth-exceeded"));
        });
    }

    #[test]
    fn enforces_r7_include_confinement_cycles_and_filters() {
        let tmp = std::env::temp_dir().join(format!("wdconv-adoc-r7-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let root = tmp.join("book");
        std::fs::create_dir_all(&root).unwrap();

        std::fs::write(
            root.join("snippet.adoc"),
            "// tag::intro[]\nIncluded *intro* text.\n// end::intro[]\nIgnored tail.\n",
        )
        .unwrap();
        std::fs::write(root.join("a.adoc"), "From A.\ninclude::b.adoc[]\n").unwrap();
        std::fs::write(root.join("b.adoc"), "From B.\ninclude::a.adoc[]\n").unwrap();
        std::fs::write(tmp.join("secret.txt"), "TOP SECRET").unwrap();

        let src = r#"= Main

include::snippet.adoc[tag=intro]

include::../secret.txt[]

include::a.adoc[]
"#;
        let arena = Bump::new();
        let assets = AssetStore::new();
        let report = Report::new();
        let limits = Limits::default();
        let main_path = root.join("main.adoc");
        let main_src_name = main_path.to_string_lossy().into_owned();
        let ctx = ReadCtx {
            assets: &assets,
            report: &report,
            root: &root,
            base_dir: &root,
            limits: &limits,
            raw: RawPolicy::Strip,
            source: &main_src_name,
        };
        let out = read_asciidoc(&arena, src, &ctx);
        let events: Vec<_> = out.events.map(|r| r.unwrap()).collect();

        let text_all: String = events
            .iter()
            .filter_map(|e| match e {
                Event::Atom(Atom::Text(t)) => Some(*t),
                _ => None,
            })
            .collect();
        assert!(text_all.contains("Included "));
        assert!(text_all.contains("intro"));
        assert!(!text_all.contains("Ignored tail."));
        assert!(!text_all.contains("TOP SECRET"));
        assert!(text_all.contains("From A."));
        assert!(text_all.contains("From B."));

        assert!(report.has_code("asciidoc-include-blocked"));
        assert!(report.has_code("asciidoc-include-cycle"));

        let report_no_inc = Report::new();
        let ctx2 = ReadCtx {
            assets: &assets,
            report: &report_no_inc,
            root: &root,
            base_dir: &root,
            limits: &limits,
            raw: RawPolicy::Strip,
            source: &main_src_name,
        };
        let opts_off = AsciiDocOptions {
            allow_includes: false,
            max_include_depth: 16,
        };
        let out2 = read_asciidoc_with_options(&arena, "include::snippet.adoc[]\n", &ctx2, opts_off);
        let _: Vec<_> = out2.events.map(|r| r.unwrap()).collect();
        assert!(report_no_inc.has_code("asciidoc-include-blocked"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
