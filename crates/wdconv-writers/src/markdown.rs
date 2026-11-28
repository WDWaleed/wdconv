//! Canonical Markdown writer (M11): IR event stream → Markdown text.
//!
//! # Lossy Mapping
//!
//! The following IR nodes cannot be round-tripped losslessly through Markdown:
//!
//! | IR node | Markdown output | Loss |
//! |---|---|---|
//! | `Tag::Callout(kind)` | `> [!KIND]` blockquote | Re-read as `BlockQuote`, not `Callout` |
//! | `Tag::Ruby` / `Tag::RubyText` | plain text; annotation dropped | Ruby text lost |
//! | `Tag::SmallCaps` | `[text]{.smallcaps}` (Pandoc attr) or plain text | Only if `pandoc_attrs: false` |
//! | `Tag::Underline` | `[text]{.underline}` (Pandoc attr) or plain text | Only if `pandoc_attrs: false` |
//! | `Tag::Table` with `colspan`/`rowspan > 1` | pipe table | Merged cells flattened |
//! | `Tag::Figure` short-caption (nested `Caption`) | not representable in GFM | Caption lost |
//! | `Atom::RawBlock` / `Atom::RawInline` (non-markdown) | stripped (`RawPolicy::Strip`) | Raw content dropped |
//! | `Tag::Caption` (table/figure captions) | paragraph below table | No semantic link |
//!
//! # Idempotence
//!
//! The writer is designed so that `md → IR → md` stabilises on the second pass:
//! * Text is escaped minimally but consistently.
//! * Headings use ATX style (`#` prefix) only.
//! * Bullet lists use `-` marker.
//! * Ordered lists use `1.` / `n.` counter.
//! * Footnotes use Pandoc `[^label]: body` syntax.
//! * Smart-quote tags emit straight ASCII (`"..."`, `'...'`) so the second parse does not create
//!   `Quoted` events again (they will be `Text` events, which is acceptable for idempotence).

use crate::provider::{BookPlan, ChapterProvider, WriteSummary};
use std::io::{BufWriter, Write};
use std::sync::Arc;
use wdconv_academic::crossref::CrossRefMap;
use wdconv_assets::AssetStore;
use wdconv_core::{Error, RawPolicy, Report, Result};
use wdconv_ir::*;

// ──────────────────────────────────────────────────────────────────────────────
// Lossy mapping inventory
// ──────────────────────────────────────────────────────────────────────────────

/// Record of an unsupported or lossy AST conversion for the Markdown writer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkdownLossyNode {
    pub node_type: &'static str,
    pub description: &'static str,
}

pub const MARKDOWN_LOSSY_NODES: &[(&str, &str)] = &[
    (
        "Callout",
        "Tag::Callout maps to GitHub-style blockquote (> [!KIND]); re-reads as BlockQuote, not Callout",
    ),
    (
        "Ruby / RubyText",
        "Tag::Ruby / Tag::RubyText maps to base text only; phonetic annotations are dropped",
    ),
    (
        "Table Colspan / Rowspan",
        "Pipe tables cannot express merged cells (colspan/rowspan > 1); cells are emitted linearly",
    ),
    (
        "Figure short-caption",
        "Markdown image syntax has no slot for short-caption; only alt text and title are preserved",
    ),
    (
        "RawBlock / RawInline",
        "Non-markdown raw content is stripped under default RawPolicy::Strip",
    ),
    (
        "Table / Figure Caption",
        "Markdown pipe tables do not have native caption syntax; caption is emitted as trailing paragraph",
    ),
    (
        "Underline / SmallCaps",
        "Underline and SmallCaps require Pandoc bracketed span attribute syntax (`[text]{.class}`); plain Markdown drops formatting",
    ),
    (
        "Quoted",
        "Smart quotes are normalized to straight ASCII quotes ('/\"') to guarantee idempotent parsing as Text atoms",
    ),
];

/// Returns the complete list of known lossy or unsupported nodes for Markdown output.
pub fn markdown_lossy_node_list() -> Vec<MarkdownLossyNode> {
    MARKDOWN_LOSSY_NODES
        .iter()
        .map(|&(node_type, description)| MarkdownLossyNode {
            node_type,
            description,
        })
        .collect()
}

// ──────────────────────────────────────────────────────────────────────────────
// Options
// ──────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct MarkdownOptions {
    /// How to treat `RawBlock` / `RawInline` content.
    pub raw: RawPolicy,
    /// If true (default), emit Pandoc attribute syntax `{#id}`, `{.smallcaps}`, etc.
    pub pandoc_attrs: bool,
    /// Directory prefix used in `![alt](<prefix><name>)` image references.
    pub asset_prefix: String,
    /// M20: pre-computed cross-chapter reference index.
    pub crossref: Option<Arc<CrossRefMap>>,
}

impl Default for MarkdownOptions {
    fn default() -> Self {
        Self {
            raw: RawPolicy::Strip,
            pandoc_attrs: true,
            asset_prefix: "images/".into(),
            crossref: None,
        }
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// Escape helpers
// ──────────────────────────────────────────────────────────────────────────────

/// Escape `text` for use in Markdown inline / paragraph context.
///
/// Characters escaped: `\`, `*`, `_`, `` ` ``, `[`, `]`, `<`, `>`, `~`, `^`, `|`, `#`, `!`
/// when they appear in positions that could trigger Markdown syntax.
/// We use a conservative full-escape to guarantee idempotence.
pub fn md_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    for c in s.chars() {
        if matches!(
            c,
            '\\' | '*' | '_' | '`' | '[' | ']' | '<' | '>' | '~' | '^' | '|' | '#' | '!'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Escape a URL for use inside `(url)` link/image syntax.
fn url_escape(s: &str) -> String {
    // Enclose in `<>` if the URL contains spaces.
    if s.contains(' ') {
        format!("<{}>", s.replace('>', "%3E"))
    } else {
        s.to_string()
    }
}

/// Escape a title string used in `(url "title")`.
fn title_escape(s: &str) -> String {
    s.replace('"', "&quot;")
}

// ──────────────────────────────────────────────────────────────────────────────
// Writer state machine
// ──────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
enum FrameKind {
    Paragraph,
    Plain,
    Heading {
        hashes: String,
    },
    BlockQuote,
    Callout,
    CodeBlock,
    ListBullet,
    ListOrdered {
        start: u32,
    },
    ListItem {
        prefix: String,
    },
    DefinitionList,
    DefinitionTerm,
    DefinitionDef,
    LineBlock,
    Line,
    Table {
        col_count: usize,
    },
    TableHead,
    TableBody,
    TableFoot,
    TableRow {
        is_head: bool,
    },
    TableCell {
        is_head: bool,
    },
    Caption,
    Div,
    Figure,
    FootnoteDefinition {
        label: String,
    },
    // inlines
    Emphasis,
    Strong,
    Strikethrough,
    Superscript,
    Subscript,
    Underline,
    SmallCaps,
    Link {
        url: String,
        title: String,
    },
    Image,
    Span {
        attr_close: Option<String>,
    },
    Quoted {
        open: &'static str,
        close: &'static str,
    },
    Ruby,
    RubyText,
    CiteCluster,
}

struct MdWriter<'r, 'w> {
    out: &'w mut dyn Write,
    report: &'r Report,
    source: &'r str,
    opts: &'r MarkdownOptions,
    /// Stack of open frames.
    stack: Vec<FrameKind>,
    /// Accumulated text for special modes (code, image alt, table cell, cite).
    buf: String,
    /// For table cells: list of (is_header, text) per row.
    table_cells: Vec<(bool, String)>,
    /// For tables: column count.
    table_col_count: usize,
    /// Whether we are inside an image (collect alt text).
    in_image: bool,
    /// Whether we are inside a code block.
    in_code: bool,
    /// Whether we are inside a table cell.
    in_table_cell: bool,
    /// Whether we are inside a cite cluster.
    in_cite: bool,
    /// Whether we are inside a figure (suppress direct output).
    in_figure: bool,
    /// Whether we are inside a RubyText (suppress output).
    in_ruby_text: bool,
    /// Collected citations within a CiteCluster.
    cite_items: Vec<String>,
    /// Pending footnote definitions (label -> body), emitted at chapter end.
    footnote_defs: Vec<(String, String)>,
    /// Last character written (for newline / spacing tracking).
    last_char: Option<char>,
    /// Number of consecutive newlines written.
    newlines: usize,
    /// Current block-quote nesting depth (for `> ` prefix generation).
    bq_depth: usize,
    /// Current list item indentation stack.
    list_indent: Vec<usize>,
}

fn werr(e: std::io::Error) -> Error {
    Error::Write(e.to_string())
}

impl<'r, 'w> MdWriter<'r, 'w> {
    fn new(
        out: &'w mut dyn Write,
        report: &'r Report,
        source: &'r str,
        opts: &'r MarkdownOptions,
    ) -> Self {
        Self {
            out,
            report,
            source,
            opts,
            stack: Vec::new(),
            buf: String::new(),
            table_cells: Vec::new(),
            table_col_count: 0,
            in_image: false,
            in_code: false,
            in_table_cell: false,
            in_cite: false,
            in_figure: false,
            in_ruby_text: false,
            cite_items: Vec::new(),
            footnote_defs: Vec::new(),
            last_char: None,
            newlines: 2, // start document as if preceded by blank line
            bq_depth: 0,
            list_indent: Vec::new(),
        }
    }

    // ── raw write ──────────────────────────────────────────────────────────

    fn raw(&mut self, s: &str) -> Result<()> {
        if s.is_empty() {
            return Ok(());
        }
        self.out.write_all(s.as_bytes()).map_err(werr)?;
        for c in s.chars() {
            if c == '\n' {
                self.newlines += 1;
            } else {
                self.newlines = 0;
            }
        }
        self.last_char = s.chars().last();
        Ok(())
    }

    /// Write a string that should go to current context (cell buf, image buf, etc.)
    fn emit(&mut self, s: &str) -> Result<()> {
        if self.in_ruby_text {
            return Ok(());
        }
        if self.in_image || self.in_table_cell || self.in_cite {
            self.buf.push_str(s);
            return Ok(());
        }
        self.raw(s)
    }

    fn ensure_blank_line(&mut self) -> Result<()> {
        while self.newlines < 2 {
            self.raw("\n")?;
        }
        Ok(())
    }

    fn ensure_newline(&mut self) -> Result<()> {
        if self.newlines == 0 {
            self.raw("\n")?;
        }
        Ok(())
    }

    /// The `> ` prefix for block quotes based on current bq_depth.
    fn bq_prefix(&self) -> String {
        "> ".repeat(self.bq_depth)
    }

    /// Current list item indent string.
    fn list_item_prefix(&self) -> String {
        self.list_indent
            .iter()
            .map(|&n| " ".repeat(n))
            .collect::<String>()
    }

    // ── start ──────────────────────────────────────────────────────────────

    fn start(&mut self, tag: Tag<'_>) -> Result<()> {
        let kind = tag.kind();
        match tag {
            Tag::Paragraph => {
                self.ensure_blank_line()?;
                let pfx = self.bq_prefix();
                if !pfx.is_empty() {
                    self.raw(&pfx)?;
                }
                self.stack.push(FrameKind::Paragraph);
            }
            Tag::Plain => {
                self.stack.push(FrameKind::Plain);
            }
            Tag::Heading { level, attr } => {
                self.ensure_blank_line()?;
                let level = level.clamp(1, 6) as usize;
                let hashes = "#".repeat(level);
                let pfx = self.bq_prefix();
                self.raw(&format!("{pfx}{hashes} "))?;
                // We'll emit the closing ATX marker after content
                let mut h = hashes.clone();
                // If we have an id attribute, we'll emit it after heading text via pandoc_attrs
                let id_suffix = if self.opts.pandoc_attrs {
                    if let Some(a) = attr {
                        if !a.id.is_empty() {
                            h = format!("{hashes} {{#{}}}", a.id);
                        }
                    }
                    h
                } else {
                    h
                };
                self.stack.push(FrameKind::Heading { hashes: id_suffix });
            }
            Tag::BlockQuote => {
                self.ensure_blank_line()?;
                self.bq_depth += 1;
                self.stack.push(FrameKind::BlockQuote);
            }
            Tag::Callout(ck) => {
                self.ensure_blank_line()?;
                self.bq_depth += 1;
                let marker = match ck {
                    CalloutKind::Note => "NOTE",
                    CalloutKind::Tip => "TIP",
                    CalloutKind::Important => "IMPORTANT",
                    CalloutKind::Warning => "WARNING",
                    CalloutKind::Caution => "CAUTION",
                };
                self.report.info(
                    "callout-lossy",
                    self.source,
                    "Callout emitted as GitHub-style blockquote; round-trip reads as BlockQuote",
                );
                self.raw(&format!("> [!{marker}]\n"))?;
                self.stack.push(FrameKind::Callout);
            }
            Tag::CodeBlock { lang, .. } => {
                self.ensure_blank_line()?;
                let pfx = self.bq_prefix();
                let fence = "```";
                self.raw(&format!("{pfx}{fence}{lang}\n"))?;
                self.in_code = true;
                self.buf.clear();
                self.stack.push(FrameKind::CodeBlock);
            }
            Tag::List { start: None } => {
                self.ensure_blank_line()?;
                self.list_indent.push(0);
                self.stack.push(FrameKind::ListBullet);
            }
            Tag::List { start: Some(n) } => {
                self.ensure_blank_line()?;
                self.list_indent.push(0);
                self.stack.push(FrameKind::ListOrdered { start: n });
            }
            Tag::ListItem { checked } => {
                // determine bullet / number
                let parent = self.stack.last().cloned();
                let (prefix, indent_len) = match parent {
                    Some(FrameKind::ListBullet) => {
                        let mark = match checked {
                            Some(true) => "- [x] ",
                            Some(false) => "- [ ] ",
                            None => "- ",
                        };
                        (format!("{}{}", self.list_item_prefix(), mark), mark.len())
                    }
                    Some(FrameKind::ListOrdered { start }) => {
                        let n = start;
                        // We use 1-based counter; "1. " takes 3 chars for n<=9
                        let mark = format!("{}. ", n);
                        let indent = mark.len();
                        (format!("{}{}", self.list_item_prefix(), mark), indent)
                    }
                    _ => ("- ".to_string(), 2),
                };
                // Bump list_ordered start counter
                if let Some(FrameKind::ListOrdered { start }) = self.stack.last_mut() {
                    *start += 1;
                }
                self.ensure_newline()?;
                self.raw(&prefix)?;
                // Store indent size for child content indentation (continuation lines)
                if let Some(last) = self.list_indent.last_mut() {
                    *last = indent_len;
                }
                self.stack.push(FrameKind::ListItem { prefix });
            }
            Tag::DefinitionList => {
                self.ensure_blank_line()?;
                self.stack.push(FrameKind::DefinitionList);
            }
            Tag::DefinitionTerm => {
                self.ensure_newline()?;
                self.stack.push(FrameKind::DefinitionTerm);
            }
            Tag::DefinitionDef => {
                self.raw(":   ")?;
                self.stack.push(FrameKind::DefinitionDef);
            }
            Tag::LineBlock => {
                self.ensure_blank_line()?;
                self.stack.push(FrameKind::LineBlock);
            }
            Tag::Line => {
                let pfx = self.bq_prefix();
                if !pfx.is_empty() {
                    self.raw(&pfx)?;
                }
                self.raw("| ")?;
                self.stack.push(FrameKind::Line);
            }
            Tag::Table { aligns, .. } => {
                self.ensure_blank_line()?;
                self.table_col_count = aligns.len().max(1);
                self.table_cells.clear();
                self.stack.push(FrameKind::Table {
                    col_count: self.table_col_count,
                });
            }
            Tag::TableHead => {
                self.stack.push(FrameKind::TableHead);
            }
            Tag::TableBody => {
                self.stack.push(FrameKind::TableBody);
            }
            Tag::TableFoot => {
                self.stack.push(FrameKind::TableFoot);
            }
            Tag::TableRow => {
                let is_head = self.stack.iter().any(|f| matches!(f, FrameKind::TableHead));
                self.stack.push(FrameKind::TableRow { is_head });
            }
            Tag::TableCell { header, .. } => {
                let is_head =
                    header || self.stack.iter().any(|f| matches!(f, FrameKind::TableHead));
                self.in_table_cell = true;
                self.buf.clear();
                self.stack.push(FrameKind::TableCell { is_head });
            }
            Tag::Caption => {
                self.ensure_blank_line()?;
                self.stack.push(FrameKind::Caption);
            }
            Tag::Div { .. } => {
                self.ensure_blank_line()?;
                self.stack.push(FrameKind::Div);
            }
            Tag::Figure { .. } => {
                // Figure: collect the image inside; we emit it on End.
                // We suppress paragraph tags inside Figure until image is found.
                self.in_figure = true;
                self.stack.push(FrameKind::Figure);
            }
            Tag::FootnoteDefinition { label } => {
                // Buffer the footnote definition content, emit at chapter end.
                self.in_table_cell = true; // reuse buf mechanism
                self.buf.clear();
                self.stack.push(FrameKind::FootnoteDefinition {
                    label: label.to_string(),
                });
            }
            Tag::Emphasis => {
                self.emit("*")?;
                self.stack.push(FrameKind::Emphasis);
            }
            Tag::Strong => {
                self.emit("**")?;
                self.stack.push(FrameKind::Strong);
            }
            Tag::Strikethrough => {
                self.emit("~~")?;
                self.stack.push(FrameKind::Strikethrough);
            }
            Tag::Superscript => {
                self.emit("^")?;
                self.stack.push(FrameKind::Superscript);
            }
            Tag::Subscript => {
                self.emit("~")?;
                self.stack.push(FrameKind::Subscript);
            }
            Tag::Underline => {
                if self.opts.pandoc_attrs {
                    self.emit("[")?;
                }
                self.stack.push(FrameKind::Underline);
            }
            Tag::SmallCaps => {
                if self.opts.pandoc_attrs {
                    self.emit("[")?;
                }
                self.report.info(
                    "smallcaps-lossy",
                    self.source,
                    "SmallCaps emitted as Pandoc span; round-trips as Span",
                );
                self.stack.push(FrameKind::SmallCaps);
            }
            Tag::Link { url, title, .. } => {
                self.emit("[")?;
                self.stack.push(FrameKind::Link {
                    url: url.to_string(),
                    title: title.to_string(),
                });
            }
            Tag::Image { url, title, .. } => {
                // Collect alt text into buf
                self.in_image = true;
                self.buf.clear();
                self.stack.push(FrameKind::Image);
                // Store url/title in a temporary placeholder frame above Image
                // We use the buf; store url encoded in a side channel by pushing an extra frame
                // Actually: push Image frame with metadata encoded
                // Replace last frame with richer version
                self.stack.pop();
                self.stack.push(FrameKind::Link {
                    url: url.to_string(),
                    title: title.to_string(),
                });
                // We'll detect Image vs Link by in_image flag
            }
            Tag::Span { attr } => {
                let attr_close = if self.opts.pandoc_attrs {
                    if let Some(a) = attr {
                        let mut parts = Vec::new();
                        if !a.id.is_empty() {
                            parts.push(format!("#{}", a.id));
                        }
                        for cls in a.classes {
                            parts.push(format!(".{cls}"));
                        }
                        for (k, v) in a.kvs {
                            parts.push(format!("{k}=\"{v}\""));
                        }
                        if !parts.is_empty() {
                            self.emit("[")?;
                            Some(format!("]{{{}}}", parts.join(" ")))
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                };
                self.stack.push(FrameKind::Span { attr_close });
            }
            Tag::Quoted(QuoteKind::Double) => {
                self.emit("\"")?;
                self.stack.push(FrameKind::Quoted {
                    open: "\"",
                    close: "\"",
                });
            }
            Tag::Quoted(QuoteKind::Single) => {
                self.emit("'")?;
                self.stack.push(FrameKind::Quoted {
                    open: "'",
                    close: "'",
                });
            }
            Tag::Ruby => {
                self.report.info(
                    "ruby-lossy",
                    self.source,
                    "Ruby annotation dropped; only base text is preserved",
                );
                self.stack.push(FrameKind::Ruby);
            }
            Tag::RubyText => {
                self.in_ruby_text = true;
                self.stack.push(FrameKind::RubyText);
            }
            Tag::CiteCluster => {
                self.in_cite = true;
                self.buf.clear();
                self.cite_items.clear();
                self.stack.push(FrameKind::CiteCluster);
            }
        }
        let _ = kind; // suppress unused warning
        Ok(())
    }

    // ── end ────────────────────────────────────────────────────────────────

    fn end(&mut self, kind: TagKind) -> Result<()> {
        let frame = self
            .stack
            .pop()
            .ok_or_else(|| Error::Write("unbalanced End without Start".into()))?;

        match (&frame, kind) {
            (FrameKind::Paragraph, TagKind::Paragraph) => {
                self.raw("\n\n")?;
            }
            (FrameKind::Plain, TagKind::Plain) => {
                // tight list: no extra blank line
            }
            (FrameKind::Heading { hashes }, TagKind::Heading) => {
                // ATX headings: optionally close with ` ###` for symmetric style.
                // We omit the closing marker for simplicity (CommonMark allows it).
                // If pandoc_attrs and id present, the hashes string already contains `{#id}`.
                let h = hashes.clone();
                // The `hashes` now encodes the pandoc_attrs suffix.
                // We need to emit ` {#id}` after the content text.
                // But we already wrote the opening hashes and content via emit().
                // So we just write the closing stuff now.
                // The hashes field: if it's plain like "##" we don't emit it again.
                // If it has ` {#id}` encoded, we emit after content.
                // Detection: if hashes contains `{`, it has an id suffix we should emit.
                if h.contains('{') {
                    // Extract the `{#id}` part
                    if let Some(pos) = h.find('{') {
                        let attr_part = &h[pos..];
                        self.raw(&format!(" {attr_part}"))?;
                    }
                }
                self.raw("\n\n")?;
            }
            (FrameKind::BlockQuote, TagKind::BlockQuote) => {
                self.bq_depth = self.bq_depth.saturating_sub(1);
                self.ensure_blank_line()?;
            }
            (FrameKind::Callout, TagKind::Callout) => {
                self.bq_depth = self.bq_depth.saturating_sub(1);
                self.ensure_blank_line()?;
            }
            (FrameKind::CodeBlock, TagKind::CodeBlock) => {
                self.in_code = false;
                let pfx = self.bq_prefix();
                let buf = std::mem::take(&mut self.buf);
                if !buf.is_empty() {
                    let text = buf.strip_suffix('\n').unwrap_or(&buf);
                    for line in text.split('\n') {
                        self.raw(&format!("{pfx}{line}\n"))?;
                    }
                }
                self.raw(&format!("{pfx}```\n\n"))?;
            }
            (FrameKind::ListBullet, TagKind::List)
            | (FrameKind::ListOrdered { .. }, TagKind::List) => {
                self.list_indent.pop();
                self.ensure_blank_line()?;
            }
            (FrameKind::ListItem { .. }, TagKind::ListItem) => {
                // ensure newline after item
                self.ensure_newline()?;
                if let Some(last) = self.list_indent.last_mut() {
                    *last = 0;
                }
            }
            (FrameKind::DefinitionList, TagKind::DefinitionList) => {
                self.ensure_blank_line()?;
            }
            (FrameKind::DefinitionTerm, TagKind::DefinitionTerm) => {
                self.raw("\n")?;
            }
            (FrameKind::DefinitionDef, TagKind::DefinitionDef) => {
                self.raw("\n")?;
            }
            (FrameKind::LineBlock, TagKind::LineBlock) => {
                self.raw("\n")?;
            }
            (FrameKind::Line, TagKind::Line) => {
                self.raw("\n")?;
            }
            (FrameKind::Table { .. }, TagKind::Table) => {
                // Table already emitted row by row in TableRow End.
                self.ensure_blank_line()?;
            }
            (FrameKind::TableHead, TagKind::TableHead) => {}
            (FrameKind::TableBody, TagKind::TableBody) => {}
            (FrameKind::TableFoot, TagKind::TableFoot) => {}
            (FrameKind::TableRow { is_head }, TagKind::TableRow) => {
                let cells: Vec<String> = self.table_cells.drain(..).map(|(_, t)| t).collect();
                let col_count = self.table_col_count.max(cells.len());
                let row_text = if cells.is_empty() {
                    format!("| {} |\n", " | ".repeat(col_count.max(1) - 1))
                } else {
                    let padded: Vec<String> = cells
                        .into_iter()
                        .chain(std::iter::repeat(String::new()))
                        .take(col_count)
                        .collect();
                    format!("| {} |\n", padded.join(" | "))
                };
                self.raw(&row_text)?;
                if *is_head {
                    // Emit separator row
                    let sep = vec!["---"; col_count].join(" | ");
                    self.raw(&format!("| {sep} |\n"))?;
                }
            }
            (FrameKind::TableCell { is_head }, TagKind::TableCell) => {
                self.in_table_cell = false;
                let text = self.buf.replace('\n', " ");
                self.buf.clear();
                self.table_cells.push((*is_head, text));
            }
            (FrameKind::Caption, TagKind::Caption) => {
                self.raw("\n\n")?;
            }
            (FrameKind::Div, TagKind::Div) => {
                self.ensure_blank_line()?;
            }
            (FrameKind::Figure, TagKind::Figure) => {
                self.in_figure = false;
                self.ensure_blank_line()?;
            }
            (FrameKind::FootnoteDefinition { label }, TagKind::FootnoteDefinition) => {
                self.in_table_cell = false;
                let body = self.buf.trim().to_string();
                self.buf.clear();
                let lbl = label.clone();
                self.footnote_defs.push((lbl, body));
            }
            (FrameKind::Emphasis, TagKind::Emphasis) => {
                self.emit("*")?;
            }
            (FrameKind::Strong, TagKind::Strong) => {
                self.emit("**")?;
            }
            (FrameKind::Strikethrough, TagKind::Strikethrough) => {
                self.emit("~~")?;
            }
            (FrameKind::Superscript, TagKind::Superscript) => {
                self.emit("^")?;
            }
            (FrameKind::Subscript, TagKind::Subscript) => {
                self.emit("~")?;
            }
            (FrameKind::Underline, TagKind::Underline) => {
                if self.opts.pandoc_attrs {
                    self.emit("]{.underline}")?;
                }
            }
            (FrameKind::SmallCaps, TagKind::SmallCaps) => {
                if self.opts.pandoc_attrs {
                    self.emit("]{.smallcaps}")?;
                }
            }
            // Link (also Image via in_image flag)
            (FrameKind::Link { url, title }, TagKind::Link | TagKind::Image) => {
                let clean_url = match wdconv_assets::strip_scheme(url) {
                    Some(name) => format!("{}{name}", self.opts.asset_prefix),
                    None => url.clone(),
                };
                let u = url_escape(&clean_url);
                let t = title_escape(title);
                let url_part = if t.is_empty() {
                    format!("({})", u)
                } else {
                    format!("({} \"{}\")", u, t)
                };
                if self.in_image {
                    self.in_image = false;
                    let alt = self.buf.clone();
                    self.buf.clear();
                    self.emit(&format!("![{}]{}", md_escape(&alt), url_part))?;
                } else {
                    self.emit(&format!("]{}", url_part))?;
                }
            }
            (FrameKind::Image, TagKind::Image) => {
                // Shouldn't reach here (Image replaced with Link frame)
                self.in_image = false;
                self.buf.clear();
            }
            (FrameKind::Span { attr_close }, TagKind::Span) => {
                if let Some(close) = attr_close {
                    self.emit(close)?;
                }
            }
            (FrameKind::Quoted { close, .. }, TagKind::Quoted) => {
                self.emit(close)?;
            }
            (FrameKind::Ruby, TagKind::Ruby) => {}
            (FrameKind::RubyText, TagKind::RubyText) => {
                self.in_ruby_text = false;
            }
            (FrameKind::CiteCluster, TagKind::CiteCluster) => {
                self.in_cite = false;
                // cite_items collected via Citation atoms
                let cite_str = if self.cite_items.is_empty() {
                    "[@?]".to_string()
                } else {
                    format!("[{}]", self.cite_items.join("; "))
                };
                self.cite_items.clear();
                self.buf.clear();
                self.emit(&cite_str)?;
            }
            _ => {
                // Mismatch: best effort, emit warning
                self.report.warn(
                    "md-unbalanced",
                    self.source,
                    format!("unbalanced End({kind:?}); frame={frame:?}"),
                );
            }
        }
        Ok(())
    }

    // ── atom ───────────────────────────────────────────────────────────────

    fn atom(&mut self, a: Atom<'_>) -> Result<()> {
        // If collecting image alt text
        if self.in_image {
            match a {
                Atom::Text(t) => {
                    self.buf.push_str(t);
                }
                Atom::Code { text, .. } => {
                    self.buf.push_str(text);
                }
                Atom::SoftBreak | Atom::HardBreak => {
                    self.buf.push(' ');
                }
                _ => {}
            }
            return Ok(());
        }

        // If collecting code block text
        if self.in_code {
            if let Atom::Text(t) = a {
                self.buf.push_str(t);
            }
            return Ok(());
        }

        // If collecting table cell text or footnote def
        if self.in_table_cell {
            match a {
                Atom::Text(t) => {
                    self.buf.push_str(&md_escape(t));
                }
                Atom::Code { text, .. } => {
                    self.buf.push('`');
                    self.buf.push_str(text);
                    self.buf.push('`');
                }
                Atom::SoftBreak | Atom::HardBreak => {
                    self.buf.push(' ');
                }
                Atom::FootnoteReference(l) => {
                    self.buf.push_str(&format!("[^{l}]"));
                }
                _ => {}
            }
            return Ok(());
        }

        // Ruby text: suppress
        if self.in_ruby_text {
            return Ok(());
        }

        // Inside cite cluster: collect citations
        if self.in_cite {
            if let Atom::Citation(c) = a {
                let mut parts = String::new();
                if !c.prefix.is_empty() {
                    parts.push_str(c.prefix);
                    parts.push(' ');
                }
                match c.mode {
                    CitationMode::SuppressAuthor => parts.push('-'),
                    CitationMode::AuthorOnly => {}
                    CitationMode::Normal => {}
                }
                parts.push('@');
                parts.push_str(c.key);
                if !c.locator.is_empty() {
                    parts.push_str(", ");
                    parts.push_str(c.locator);
                }
                if !c.suffix.is_empty() {
                    parts.push(' ');
                    parts.push_str(c.suffix);
                }
                self.cite_items.push(parts);
            }
            return Ok(());
        }

        match a {
            Atom::Text(t) => {
                self.emit(&md_escape(t))?;
            }
            Atom::Code { text, .. } => {
                // Use double backticks if the text contains backticks
                let (open, close) = if text.contains('`') {
                    ("`` ", " ``")
                } else {
                    ("`", "`")
                };
                self.emit(&format!("{open}{text}{close}"))?;
            }
            Atom::SoftBreak => {
                self.emit("\n")?;
                // Re-emit bq prefix if inside blockquote
                let pfx = self.bq_prefix();
                if !pfx.is_empty() {
                    self.emit(&pfx)?;
                }
            }
            Atom::HardBreak => {
                self.emit("  \n")?;
                let pfx = self.bq_prefix();
                if !pfx.is_empty() {
                    self.emit(&pfx)?;
                }
            }
            Atom::Rule => {
                self.ensure_blank_line()?;
                self.raw("---\n\n")?;
            }
            Atom::Math {
                notation,
                display,
                source,
            } => {
                match notation {
                    MathNotation::Latex => {
                        let src = source.trim();
                        if display {
                            self.emit(&format!("$$\n{src}\n$$"))?;
                        } else {
                            self.emit(&format!("${src}$"))?;
                        }
                    }
                    _ => {
                        // Non-LaTeX math: emit as code block / span
                        self.report.info(
                            "math-notation",
                            self.source,
                            "Non-LaTeX math emitted as fenced code block",
                        );
                        if display {
                            self.ensure_blank_line()?;
                            self.raw(&format!("```math\n{source}\n```\n\n"))?;
                        } else {
                            self.emit(&format!("`{source}`"))?;
                        }
                    }
                }
            }
            Atom::RawInline { format, text } | Atom::RawBlock { format, text } => {
                let is_block = matches!(a, Atom::RawBlock { .. });
                match self.opts.raw {
                    RawPolicy::Allow
                        if format == "markdown" || format == "md" || format == "commonmark" =>
                    {
                        if is_block {
                            self.ensure_blank_line()?;
                            self.raw(text)?;
                            self.ensure_blank_line()?;
                        } else {
                            self.emit(text)?;
                        }
                    }
                    RawPolicy::Escape => {
                        // Emit in a code block/span
                        if is_block {
                            self.ensure_blank_line()?;
                            self.raw(&format!("```{format}\n{text}\n```\n\n"))?;
                        } else {
                            self.emit(&format!("`{text}`"))?;
                        }
                    }
                    _ => {
                        self.report.warn(
                            "raw-dropped",
                            self.source,
                            format!("raw {format} content dropped (RawPolicy::Strip)"),
                        );
                    }
                }
            }
            Atom::FootnoteReference(label) => {
                self.emit(&format!("[^{label}]"))?;
            }
            Atom::Citation(c) => {
                // Bare citation outside CiteCluster
                self.emit(&format!("[@{}]", c.key))?;
            }
        }
        Ok(())
    }

    // ── footnotes flush ────────────────────────────────────────────────────

    fn flush_footnotes(&mut self) -> Result<()> {
        if self.footnote_defs.is_empty() {
            return Ok(());
        }
        self.ensure_blank_line()?;
        let defs = std::mem::take(&mut self.footnote_defs);
        for (label, body) in defs {
            self.raw(&format!("[^{label}]: {body}\n"))?;
        }
        self.raw("\n")?;
        Ok(())
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// Public entry point
// ──────────────────────────────────────────────────────────────────────────────

/// Write the whole book as Markdown text.
///
/// Each chapter is separated by a horizontal rule (`---`).
pub fn write_markdown(
    provider: &dyn ChapterProvider,
    plan: &BookPlan,
    assets: &AssetStore,
    opts: &MarkdownOptions,
    report: &Report,
    out: &mut dyn Write,
) -> Result<WriteSummary> {
    if plan.chapters.is_empty() {
        return Err(Error::Write("no chapters to write".into()));
    }

    let mut w = BufWriter::with_capacity(64 * 1024, out);

    // YAML front-matter with book metadata
    let title_escaped = plan.meta.title.replace('\\', "\\\\").replace('"', "\\\"");
    write!(w, "---\ntitle: \"{title_escaped}\"\n").map_err(werr)?;
    if !plan.meta.authors.is_empty() {
        let authors_yaml: Vec<String> = plan
            .meta
            .authors
            .iter()
            .map(|a| format!("  - \"{}\"", a.replace('"', "\\\"")))
            .collect();
        write!(w, "author:\n{}\n", authors_yaml.join("\n")).map_err(werr)?;
    }
    write!(w, "lang: {}\n---\n\n", plan.meta.language).map_err(werr)?;

    let num_chapters = plan.chapters.len();
    for (i, entry) in plan.chapters.iter().enumerate() {
        let source = entry.source.display().to_string();
        if i > 0 {
            w.write_all(b"\n---\n\n").map_err(werr)?;
        }

        provider.with_chapter(entry, &mut |ro| {
            let mut mw = MdWriter::new(&mut w, report, &source, opts);
            for ev in ro.events {
                match ev.map_err(|e| Error::Read {
                    source_name: source.clone(),
                    message: e.message,
                })? {
                    Event::Start(tag) => mw.start(tag)?,
                    Event::End(k) => mw.end(k)?,
                    Event::Atom(a) => mw.atom(a)?,
                }
            }
            if !mw.stack.is_empty() {
                report.warn(
                    "md-unclosed",
                    &source,
                    format!("{} unclosed elements at chapter end", mw.stack.len()),
                );
            }
            mw.flush_footnotes()?;
            Ok(())
        })?;
    }

    w.flush().map_err(werr)?;

    Ok(WriteSummary {
        chapters: num_chapters,
        assets: assets.list().len(),
        bytes: 0,
    })
}

// ──────────────────────────────────────────────────────────────────────────────
// Unit tests
// ──────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_covers_all_special_chars() {
        let s = "# *hello* `code` [link] <tag> ~sub~ ^sup^ | pipe ! backslash\\";
        let e = md_escape(s);
        // No unescaped special char should appear
        for c in ['*', '`', '[', ']', '<', '>', '~', '^', '|', '!'] {
            for (i, ch) in e.chars().enumerate() {
                if ch == c {
                    let prev = e.chars().nth(i.saturating_sub(1));
                    assert_eq!(prev, Some('\\'), "unescaped {c:?} in: {e}");
                }
            }
        }
    }

    #[test]
    fn url_escape_wraps_spaces() {
        assert_eq!(url_escape("hello world"), "<hello world>");
        assert_eq!(url_escape("https://example.com"), "https://example.com");
    }

    #[test]
    fn title_escape_quotes() {
        assert_eq!(title_escape(r#"say "hello""#), "say &quot;hello&quot;");
    }
}
