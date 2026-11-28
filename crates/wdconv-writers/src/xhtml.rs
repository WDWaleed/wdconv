//! Streaming IR -> XHTML5 serializer used by the EPUB writer.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Write;
use wdconv_academic::bib::{RenderedBibEntry, ResolvedBibliography};
use wdconv_academic::crossref::CrossRefMap;
use wdconv_assets::strip_scheme;
use wdconv_core::text::{escape_attr, escape_text};
use wdconv_core::{Error, RawPolicy, Report, Result};
use wdconv_ir::*;

/// Maps a link target (normalized path without extension) to the chapter file that holds it.
pub struct HrefMap {
    pub by_key: HashMap<String, String>,
}

pub struct RenderCtx<'r> {
    pub report: &'r Report,
    pub source: &'r str,
    pub raw: RawPolicy,
    pub hrefs: &'r HrefMap,
    /// Directory components of the chapter being rendered (for relative link resolution).
    pub chapter_dirs: &'r [String],
    /// Asset prefix override (e.g. `Some("assets/")`). Defaults to `"../images/"`.
    pub asset_prefix: Option<&'r str>,
    /// M16: enable syntax highlighting for code blocks and classed inline code.
    pub highlight: bool,
    /// M16: `syntect` theme name.
    pub highlight_theme: &'r str,
    /// M20: cross-chapter reference index.
    pub crossref: Option<&'r CrossRefMap>,
    /// M20: `(ext, index_offset)` for multi-file cross-ref links (e.g. `Some((".xhtml", 1))` for EPUB,
    /// `Some((".html", 0))` for Docsite, `None` for single-file HTML).
    pub crossref_chapter_fmt: Option<(&'r str, usize)>,
    /// M21: pre-resolved citation and bibliography table.
    pub bibliography: Option<&'r ResolvedBibliography>,
    /// M21: 0-based index of the chapter being rendered.
    pub chapter_index: usize,
}

fn io(e: std::io::Error) -> Error {
    Error::Write(e.to_string())
}

pub fn safe_id(raw: &str) -> String {
    let mut s: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if !s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        s.insert_str(0, "id-");
    }
    s
}

/// Generate a URL-safe slug from heading text for auto-id assignment (M06).
/// Lowercases ASCII letters, replaces non-alphanumeric (including non-ASCII) with hyphens,
/// collapses runs, strips leading/trailing hyphens.
pub fn slug(text: &str) -> String {
    let mut s = String::new();
    let mut last_hyphen = true; // suppress leading hyphens
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c.to_ascii_lowercase());
            last_hyphen = false;
        } else if !last_hyphen && !s.is_empty() {
            s.push('-');
            last_hyphen = true;
        }
    }
    if s.ends_with('-') {
        s.pop();
    }
    if s.is_empty() {
        s.push('h');
    }
    s
}

/// Normalize `dirs/rel` and strip the extension: `a` + `../b/x.md` -> `b/x`.
pub fn link_key(dirs: &[String], rel: &str) -> Option<String> {
    let mut parts: Vec<String> = dirs.to_vec();
    let path = rel.split(['#', '?']).next().unwrap_or("");
    if path.starts_with('/') || path.is_empty() {
        return None;
    }
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s.to_string()),
        }
    }
    let last = parts.pop()?;
    let stem = match last.rsplit_once('.') {
        Some((s, ext))
            if matches!(
                ext.to_ascii_lowercase().as_str(),
                "md" | "markdown" | "html" | "htm" | "xhtml"
            ) =>
        {
            s.to_string()
        }
        _ => last,
    };
    parts.push(stem);
    Some(parts.join("/"))
}

/// Is `text` well-formed XHTML free of active content and resource references? Used for
/// `RawPolicy::Allow`. Raw markup may not reference resources (`src`), because anything not in
/// the package manifest is an EPUB error, and may not contain active or document-level elements.
pub fn raw_xhtml_ok(text: &str) -> bool {
    use quick_xml::events::{BytesStart, Event as X};
    const DENY: &[&str] = &[
        "script",
        "iframe",
        "object",
        "embed",
        "form",
        "input",
        "button",
        "link",
        "meta",
        "style",
        "base",
        "applet",
        "frame",
        "frameset",
        "img",
        "image",
        "foreignobject",
        "audio",
        "video",
        "source",
        "track",
        "canvas",
    ];
    fn elem_ok(e: &BytesStart<'_>) -> bool {
        let name = String::from_utf8_lossy(e.local_name().as_ref()).to_ascii_lowercase();
        if DENY.contains(&name.as_str()) {
            return false;
        }
        for a in e.attributes() {
            let Ok(a) = a else { return false };
            if a.unescape_value().is_err() {
                return false;
            }
            let k = String::from_utf8_lossy(a.key.as_ref()).to_ascii_lowercase();
            let v = String::from_utf8_lossy(&a.value).to_ascii_lowercase();
            if k.starts_with("on") || k == "src" || k == "srcset" || k == "style" {
                return false;
            }
            if k.starts_with("xmlns") {
                let safe_ns = matches!(
                    v.trim(),
                    "http://www.w3.org/1999/xhtml"
                        | "http://www.w3.org/2000/svg"
                        | "http://www.w3.org/1998/math/mathml"
                        | "http://www.w3.org/1999/xlink"
                );
                if !safe_ns {
                    return false;
                }
            }
            if (k == "href" || k == "xlink:href") && !wdconv_core::text::url_is_safe(v.trim()) {
                return false;
            }
        }
        true
    }
    let wrapped = format!("<div xmlns=\"http://www.w3.org/1999/xhtml\">{text}</div>");
    let mut r = quick_xml::Reader::from_str(&wrapped);
    r.config_mut().check_end_names = true;
    let mut depth = 0i64;
    loop {
        match r.read_event() {
            Ok(X::Start(e)) => {
                if depth > 0 && !elem_ok(&e) {
                    return false;
                }
                depth += 1;
            }
            Ok(X::Empty(e)) => {
                if !elem_ok(&e) {
                    return false;
                }
            }
            Ok(X::End(_)) => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            Ok(X::Text(t)) => {
                if t.unescape().is_err() {
                    return false;
                }
            }
            Ok(X::Eof) => return depth == 0,
            Ok(X::DocType(_)) | Ok(X::PI(_)) | Ok(X::Decl(_)) | Ok(X::CData(_)) => return false,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
}

struct Img {
    url: String,
    title: String,
    alt: String,
}

/// State for a heading that needs an auto-generated id (M06).
/// We buffer all XHTML output for the heading body until End(Heading) fires,
/// then prepend the open tag with the computed id.
struct PendingHeading {
    level: u8,
    /// Attribute string (class, data-* etc.) already rendered, without id.
    attr_str: String,
    /// Accumulated plain text for slug generation (before escaping).
    text_for_slug: String,
    /// Buffered XHTML body content (escaped, ready to write).
    body_buf: String,
    /// Nesting depth of inline tags inside the heading (0 = we're at the heading level).
    inner_depth: usize,
}

/// State for a highlighted code block buffered until `End(TagKind::CodeBlock)` (M16).
struct PendingCode {
    lang: String,
    buf: String,
}

/// State for a cross-reference link buffered until `End(TagKind::Link)` (M20).
struct PendingCrossRef {
    open_tag: String,
    label: String,
    raw_id: String,
    unresolved: bool,
    buf: String,
}

struct R<'r, 'w> {
    out: &'w mut dyn Write,
    ctx: &'r RenderCtx<'r>,
    stack: Vec<(TagKind, String)>,
    ids: HashSet<String>,
    refs: BTreeSet<String>,
    defs: BTreeSet<String>,
    notes_used: BTreeSet<String>,
    img: Option<Img>,
    in_code_block: bool,
    pending_code: Option<PendingCode>,
    pending_crossref: Option<PendingCrossRef>,
    math_noted: bool,
    /// M06: buffered heading for auto-id assignment. `None` when not inside a pending heading.
    pending_heading: Option<PendingHeading>,
    /// M06: slug counters to deduplicate auto-ids within a chapter.
    slug_counts: HashMap<String, usize>,
    /// M06: chapter contains MathML or math source.
    pub has_math: bool,
    /// M06: chapter contains SVG raw blocks.
    pub has_svg: bool,
    /// M21: whether we are currently inside a `Tag::CiteCluster`.
    in_cite_cluster: bool,
    /// M21: ordinal of the next citation cluster in this chapter.
    cite_cluster_index: usize,
}

impl R<'_, '_> {
    /// Write to the real output (or buffer if inside a pending crossref or pending heading).
    fn w(&mut self, s: &str) -> Result<()> {
        if let Some(pc) = self.pending_crossref.as_mut() {
            pc.buf.push_str(s);
            Ok(())
        } else if let Some(ph) = self.pending_heading.as_mut() {
            ph.body_buf.push_str(s);
            Ok(())
        } else {
            self.out.write_all(s.as_bytes()).map_err(io)
        }
    }

    fn attr(&mut self, a: Attr<'_>, extra_class: &str) -> String {
        let mut s = String::new();
        let mut classes: Vec<&str> = Vec::new();
        if !extra_class.is_empty() {
            classes.push(extra_class);
        }
        if let Some(a) = a {
            if !a.id.is_empty() {
                let id = safe_id(a.id);
                if self.ids.insert(id.clone()) {
                    s.push_str(" id=\"");
                    escape_attr(&id, &mut s);
                    s.push('"');
                } else {
                    self.ctx.report.warn(
                        "duplicate-id",
                        self.ctx.source,
                        format!("duplicate id `{}` dropped", a.id),
                    );
                }
            }
            classes.extend(a.classes.iter().copied().filter(|c| !c.is_empty()));
            for (k, v) in a.kvs {
                if k.len() < 40
                    && !k.is_empty()
                    && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                {
                    s.push_str(" data-");
                    s.push_str(&k.to_ascii_lowercase());
                    s.push_str("=\"");
                    escape_attr(v, &mut s);
                    s.push('"');
                }
            }
        }
        if !classes.is_empty() {
            s.push_str(" class=\"");
            let joined = classes.join(" ");
            escape_attr(&joined, &mut s);
            s.push('"');
        }
        s
    }

    fn open(&mut self, kind: TagKind, open: &str, close: String) -> Result<()> {
        self.w(open)?;
        self.stack.push((kind, close));
        Ok(())
    }

    fn start(&mut self, tag: Tag<'_>) -> Result<()> {
        if self.img.is_some() {
            // Inside an image: only text contributes (alt); markup dropped but stays balanced.
            self.stack.push((tag.kind(), String::new()));
            return Ok(());
        }

        // Inside a pending heading: track inner depth and buffer the markup.
        if let Some(ph) = self.pending_heading.as_mut() {
            ph.inner_depth += 1;
            // Render the inline open tag into the buffer — fall through to normal rendering below.
            // (We just incremented inner_depth; the stack push below happens in `open`.)
        }

        let kind = tag.kind();
        match tag {
            Tag::Paragraph => self.open(kind, "<p>", "</p>\n".into()),
            Tag::Plain => self.open(kind, "", String::new()),
            Tag::Heading { level, attr } => {
                let l = level.clamp(1, 6);
                let has_explicit_id = attr.is_some_and(|a| !a.id.is_empty());
                let attr_str = self.attr(attr, "");
                if has_explicit_id {
                    // Explicit id: emit normally (attr_str already includes the id attribute).
                    self.open(kind, &format!("<h{l}{attr_str}>"), format!("</h{l}>\n"))
                } else {
                    // No explicit id: start buffering the heading body for auto-id.
                    self.pending_heading = Some(PendingHeading {
                        level: l,
                        attr_str,
                        text_for_slug: String::new(),
                        body_buf: String::new(),
                        inner_depth: 0,
                    });
                    self.stack.push((kind, format!("</h{l}>\n")));
                    Ok(())
                }
            }
            Tag::BlockQuote => self.open(kind, "<blockquote>\n", "</blockquote>\n".into()),
            Tag::Callout(k) => {
                let c = match k {
                    CalloutKind::Note => "note",
                    CalloutKind::Tip => "tip",
                    CalloutKind::Important => "important",
                    CalloutKind::Warning => "warning",
                    CalloutKind::Caution => "caution",
                };
                self.open(
                    kind,
                    &format!("<div class=\"callout callout-{c}\">\n"),
                    "</div>\n".into(),
                )
            }
            Tag::CodeBlock { lang, attr } => {
                self.in_code_block = true;
                let a = self.attr(attr, "");
                if lang.is_empty() {
                    self.open(kind, &format!("<pre{a}><code>"), "</code></pre>\n".into())
                } else {
                    let mut l = String::new();
                    escape_attr(&format!("language-{lang}"), &mut l);
                    if self.ctx.highlight {
                        self.pending_code = Some(PendingCode {
                            lang: lang.to_string(),
                            buf: String::new(),
                        });
                    }
                    self.open(
                        kind,
                        &format!("<pre{a}><code class=\"{l}\">"),
                        "</code></pre>\n".into(),
                    )
                }
            }
            Tag::List { start: None } => self.open(kind, "<ul>\n", "</ul>\n".into()),
            Tag::List { start: Some(n) } => {
                if n == 1 {
                    self.open(kind, "<ol>\n", "</ol>\n".into())
                } else {
                    self.open(kind, &format!("<ol start=\"{n}\">\n"), "</ol>\n".into())
                }
            }
            Tag::ListItem { checked } => match checked {
                None => self.open(kind, "<li>", "</li>\n".into()),
                Some(c) => self.open(
                    kind,
                    &format!(
                        "<li class=\"task\">{} ",
                        if c { "\u{2611}" } else { "\u{2610}" }
                    ),
                    "</li>\n".into(),
                ),
            },
            Tag::DefinitionList => self.open(kind, "<dl>\n", "</dl>\n".into()),
            Tag::DefinitionTerm => self.open(kind, "<dt>", "</dt>\n".into()),
            Tag::DefinitionDef => self.open(kind, "<dd>", "</dd>\n".into()),
            Tag::LineBlock => self.open(kind, "<div class=\"line-block\">\n", "</div>\n".into()),
            Tag::Line => self.open(kind, "<div class=\"line\">", "</div>\n".into()),
            Tag::Table { attr, .. } => {
                let a = self.attr(attr, "");
                self.open(kind, &format!("<table{a}>\n"), "</table>\n".into())
            }
            Tag::TableHead => self.open(kind, "<thead>\n", "</thead>\n".into()),
            Tag::TableBody => self.open(kind, "<tbody>\n", "</tbody>\n".into()),
            Tag::TableFoot => self.open(kind, "<tfoot>\n", "</tfoot>\n".into()),
            Tag::TableRow => self.open(kind, "<tr>", "</tr>\n".into()),
            Tag::TableCell {
                align,
                colspan,
                rowspan,
                header,
            } => {
                let t = if header { "th" } else { "td" };
                let mut a = String::new();
                if colspan > 1 {
                    a.push_str(&format!(" colspan=\"{colspan}\""));
                }
                if rowspan > 1 {
                    a.push_str(&format!(" rowspan=\"{rowspan}\""));
                }
                match align {
                    Align::Left => a.push_str(" style=\"text-align:left\""),
                    Align::Center => a.push_str(" style=\"text-align:center\""),
                    Align::Right => a.push_str(" style=\"text-align:right\""),
                    Align::Default => {}
                }
                self.open(kind, &format!("<{t}{a}>"), format!("</{t}>"))
            }
            Tag::Caption => {
                if self.stack.last().map(|s| s.0) == Some(TagKind::Table) {
                    self.open(kind, "<caption>", "</caption>\n".into())
                } else {
                    self.open(kind, "<figcaption>", "</figcaption>\n".into())
                }
            }
            Tag::Div { attr } => {
                let a = self.attr(attr, "");
                self.open(kind, &format!("<div{a}>\n"), "</div>\n".into())
            }
            Tag::Figure { attr } => {
                let a = self.attr(attr, "");
                self.open(kind, &format!("<figure{a}>\n"), "</figure>\n".into())
            }
            Tag::FootnoteDefinition { label } => {
                let id = format!("fn-{}", safe_id(label));
                self.defs.insert(label.to_string());
                let mut e = String::new();
                escape_attr(&id, &mut e);
                self.open(
                    kind,
                    &format!("<aside id=\"{e}\" epub:type=\"footnote\">\n"),
                    "</aside>\n".into(),
                )
            }
            Tag::Emphasis => self.open(kind, "<em>", "</em>".into()),
            Tag::Strong => self.open(kind, "<strong>", "</strong>".into()),
            Tag::Strikethrough => self.open(kind, "<del>", "</del>".into()),
            Tag::Superscript => self.open(kind, "<sup>", "</sup>".into()),
            Tag::Subscript => self.open(kind, "<sub>", "</sub>".into()),
            Tag::Underline => self.open(kind, "<u>", "</u>".into()),
            Tag::SmallCaps => self.open(kind, "<span class=\"smallcaps\">", "</span>".into()),
            Tag::Link { url, title, attr } => {
                let u = url.trim();
                if let Some(frag) = u.strip_prefix('#') {
                    if CrossRefMap::is_crossref_id(frag) {
                        if let Some(map) = self.ctx.crossref {
                            if let Some(entry) = map.get(frag) {
                                let href = match self.ctx.crossref_chapter_fmt {
                                    Some((ext, offset)) => format!(
                                        "ch{:04}{}#{}",
                                        entry.chapter_index + offset,
                                        ext,
                                        safe_id(frag)
                                    ),
                                    None => format!("#{}", safe_id(frag)),
                                };
                                let a = self.attr(attr, "");
                                let mut h = String::new();
                                escape_attr(&href, &mut h);
                                let mut t = String::new();
                                if !title.is_empty() {
                                    t.push_str(" title=\"");
                                    escape_attr(title, &mut t);
                                    t.push('"');
                                }
                                self.pending_crossref = Some(PendingCrossRef {
                                    open_tag: format!("<a href=\"{h}\"{t}{a}>"),
                                    label: entry.formatted_label(),
                                    raw_id: frag.to_string(),
                                    unresolved: false,
                                    buf: String::new(),
                                });
                                self.stack.push((kind, String::new()));
                                return Ok(());
                            }
                            self.ctx.report.warn(
                                "cross-ref-unresolved",
                                self.ctx.source,
                                format!("unresolved cross-reference `#{frag}`"),
                            );
                            self.pending_crossref = Some(PendingCrossRef {
                                open_tag: String::new(),
                                label: String::new(),
                                raw_id: frag.to_string(),
                                unresolved: true,
                                buf: String::new(),
                            });
                            self.stack.push((kind, String::new()));
                            return Ok(());
                        }
                    }
                }
                match self.resolve_link(url) {
                    Some(href) => {
                        let a = self.attr(attr, "");
                        let mut h = String::new();
                        escape_attr(&href, &mut h);
                        let mut t = String::new();
                        if !title.is_empty() {
                            t.push_str(" title=\"");
                            escape_attr(title, &mut t);
                            t.push('"');
                        }
                        self.open(kind, &format!("<a href=\"{h}\"{t}{a}>"), "</a>".into())
                    }
                    None => self.open(kind, "", String::new()),
                }
            }
            Tag::Image { url, title, .. } => {
                self.img = Some(Img {
                    url: url.to_string(),
                    title: title.to_string(),
                    alt: String::new(),
                });
                self.stack.push((kind, String::new()));
                Ok(())
            }
            Tag::Span { attr } => {
                let a = self.attr(attr, "");
                self.open(kind, &format!("<span{a}>"), "</span>".into())
            }
            Tag::Quoted(QuoteKind::Double) => self.open(kind, "\u{201C}", "\u{201D}".into()),
            Tag::Quoted(QuoteKind::Single) => self.open(kind, "\u{2018}", "\u{2019}".into()),
            Tag::Ruby => self.open(kind, "<ruby>", "</ruby>".into()),
            Tag::RubyText => self.open(kind, "<rt>", "</rt>".into()),
            Tag::CiteCluster => {
                if self.ctx.bibliography.is_some() {
                    self.in_cite_cluster = true;
                    self.open(kind, "", "".into())
                } else {
                    self.open(kind, "<span class=\"citation\">", "</span>".into())
                }
            }
        }
    }

    fn resolve_link(&mut self, url: &str) -> Option<String> {
        let u = url.trim();
        if u.is_empty() || !wdconv_core::text::url_is_safe(u) {
            return None;
        }
        if let Some(frag) = u.strip_prefix('#') {
            self.refs.insert(frag.to_string());
            return Some(u.to_string());
        }
        if wdconv_core::text::url_has_scheme(u) {
            return Some(u.to_string());
        }
        let key = link_key(
            self.ctx.chapter_dirs,
            wdconv_core::text::percent_decode(u).as_str(),
        );
        match key.and_then(|k| self.ctx.hrefs.by_key.get(&k).cloned()) {
            Some(file) => {
                let frag = u
                    .split_once('#')
                    .map(|(_, f)| format!("#{f}"))
                    .unwrap_or_default();
                if file.starts_with('#') && !frag.is_empty() {
                    Some(frag)
                } else {
                    Some(format!("{file}{frag}"))
                }
            }
            None => {
                self.ctx.report.warn(
                    "unresolved-link",
                    self.ctx.source,
                    format!("link target not part of the book: {u}"),
                );
                None
            }
        }
    }

    fn end(&mut self, kind: TagKind) -> Result<()> {
        // Handle image end first (before stack pop).
        if kind == TagKind::Image {
            if let Some(img) = self.img.take() {
                self.stack.pop();
                return self.emit_image(img);
            }
        }
        if self.img.is_some() {
            self.stack.pop();
            return Ok(());
        }

        let (k, close) = self
            .stack
            .pop()
            .ok_or_else(|| Error::Write("unbalanced stream: End without Start".into()))?;
        if k != kind {
            return Err(Error::Write(format!(
                "unbalanced stream: expected End({k:?}), found End({kind:?})"
            )));
        }
        if kind == TagKind::Link {
            if let Some(pc) = self.pending_crossref.take() {
                if pc.unresolved {
                    return self.w("<span class=\"crossref-unresolved\">??</span>");
                }
                let trimmed = pc.buf.trim();
                let rendered = if trimmed.is_empty()
                    || trimmed == pc.raw_id
                    || trimmed == format!("#{}", pc.raw_id)
                {
                    let mut escaped = String::new();
                    escape_text(&pc.label, &mut escaped);
                    format!("{}{}</a>", pc.open_tag, escaped)
                } else {
                    format!("{}{}</a>", pc.open_tag, pc.buf)
                };
                return self.w(&rendered);
            }
        }

        if kind == TagKind::CodeBlock {
            self.in_code_block = false;
            if let Some(pc) = self.pending_code.take() {
                let rendered = self.render_highlighted_code(&pc.buf, &pc.lang)?;
                self.w(&rendered)?;
            }
        }

        if kind == TagKind::CiteCluster && self.in_cite_cluster {
            self.in_cite_cluster = false;
            let idx = self.cite_cluster_index;
            self.cite_cluster_index += 1;
            if let Some(resolved) = self
                .ctx
                .bibliography
                .and_then(|b| b.get_cluster(self.ctx.chapter_index, idx))
            {
                let mut s = String::from("<span class=\"citation\" data-cites=\"");
                escape_attr(&resolved.keys.join(" "), &mut s);
                s.push_str("\">");
                s.push_str(&resolved.html);
                s.push_str("</span>");
                return self.w(&s);
            }
            return Ok(());
        }

        // M06: finalise pending heading.
        if kind == TagKind::Heading {
            if let Some(ph) = self.pending_heading.take() {
                // inner_depth should be 0 at heading end; the close string is already on the
                // `close` we just popped (e.g. "</h2>\n").
                return self.flush_pending_heading(ph, &close);
            }
        }

        // Inside a pending heading: track that an inner tag closed.
        if let Some(ph) = self.pending_heading.as_mut() {
            if ph.inner_depth > 0 {
                ph.inner_depth -= 1;
            }
        }

        self.w(&close)
    }

    /// M06: Emit the buffered heading with an auto-generated id.
    fn flush_pending_heading(&mut self, ph: PendingHeading, close: &str) -> Result<()> {
        let base = safe_id(&slug(&ph.text_for_slug));
        let count = self.slug_counts.entry(base.clone()).or_insert(0);
        let id = loop {
            *count += 1;
            let candidate = if *count == 1 {
                base.clone()
            } else {
                format!("{base}-{count}")
            };
            if !self.ids.contains(&candidate) {
                break candidate;
            }
        };
        self.ids.insert(id.clone());

        let l = ph.level;
        let mut id_attr = String::new();
        id_attr.push_str(" id=\"");
        escape_attr(&id, &mut id_attr);
        id_attr.push('"');

        // Write: <hN id="…" [rest-attrs]>body</hN>\n
        let open_tag = format!("<h{l}{id_attr}{attr}>", attr = ph.attr_str);
        self.out.write_all(open_tag.as_bytes()).map_err(io)?;
        self.out.write_all(ph.body_buf.as_bytes()).map_err(io)?;
        self.out.write_all(close.as_bytes()).map_err(io)
    }

    fn emit_image(&mut self, img: Img) -> Result<()> {
        match strip_scheme(&img.url) {
            Some(name) => {
                let prefix = self.ctx.asset_prefix.unwrap_or("../images/");
                let mut s = format!("<img src=\"{prefix}");
                escape_attr(name, &mut s);
                s.push_str("\" alt=\"");
                escape_attr(&img.alt, &mut s);
                s.push('"');
                if !img.title.is_empty() {
                    s.push_str(" title=\"");
                    escape_attr(&img.title, &mut s);
                    s.push('"');
                }
                s.push_str(" />");
                self.w(&s)
            }
            None => {
                let mut s = String::from("<span class=\"missing-image\">");
                escape_text(&img.alt, &mut s);
                s.push_str("</span>");
                self.w(&s)
            }
        }
    }

    fn atom(&mut self, a: Atom<'_>) -> Result<()> {
        // Inside image: accumulate alt text.
        if let Some(img) = self.img.as_mut() {
            match a {
                Atom::Text(t) => img.alt.push_str(t),
                Atom::Code { text, .. } => img.alt.push_str(text),
                Atom::SoftBreak | Atom::HardBreak => img.alt.push(' '),
                _ => {}
            }
            return Ok(());
        }

        // M06: accumulate text for slug when inside a pending heading.
        if let Some(ph) = self.pending_heading.as_mut() {
            match &a {
                Atom::Text(t) => ph.text_for_slug.push_str(t),
                Atom::Code { text, .. } => ph.text_for_slug.push_str(text),
                Atom::SoftBreak | Atom::HardBreak => ph.text_for_slug.push(' '),
                _ => {}
            }
            // Fall through: still render the atom content into the body buffer (via self.w).
        }

        // Inside a pending highlighted code block: accumulate raw source text.
        if let Some(pc) = self.pending_code.as_mut() {
            match a {
                Atom::Text(t) => pc.buf.push_str(t),
                Atom::Code { text, .. } => pc.buf.push_str(text),
                Atom::SoftBreak | Atom::HardBreak => pc.buf.push('\n'),
                _ => {}
            }
            return Ok(());
        }

        let mut s = String::new();
        match a {
            Atom::Text(t) => escape_text(t, &mut s),
            Atom::Code { text, attr } => {
                let lang = attr.and_then(|a| {
                    a.classes
                        .iter()
                        .find_map(|c| c.strip_prefix("language-"))
                        .filter(|l| !l.is_empty())
                });
                let at = self.attr(attr, "");
                s.push_str(&format!("<code{at}>"));
                if let Some(lang) = lang.filter(|_| self.ctx.highlight) {
                    let rendered = self.render_highlighted_code(text, lang)?;
                    s.push_str(&rendered);
                } else {
                    escape_text(text, &mut s);
                }
                s.push_str("</code>");
            }
            Atom::SoftBreak => s.push('\n'),
            Atom::HardBreak => s.push_str("<br />"),
            Atom::Rule => s.push_str("<hr />\n"),
            Atom::Math {
                display,
                source,
                notation,
            } => {
                if notation == MathNotation::MathMl && source.trim().starts_with("<math") {
                    self.has_math = true;
                    s.push_str(source);
                } else if notation == MathNotation::Latex {
                    match wdconv_academic::math::latex_to_mathml(source, display) {
                        Ok(mathml) => {
                            self.has_math = true;
                            s.push_str(&mathml);
                        }
                        Err(_) => {
                            self.ctx.report.warn(
                                "math-unsupported",
                                self.ctx.source,
                                format!("unsupported LaTeX math: {source}"),
                            );
                            s.push_str(if display {
                                "<span class=\"math display\">"
                            } else {
                                "<span class=\"math inline\">"
                            });
                            escape_text(source, &mut s);
                            s.push_str("</span>");
                        }
                    }
                } else {
                    if !self.math_noted {
                        self.ctx.report.info(
                            "math-source",
                            self.ctx.source,
                            "math is emitted as source text (no converter)",
                        );
                        self.math_noted = true;
                    }
                    s.push_str(if display {
                        "<span class=\"math display\">"
                    } else {
                        "<span class=\"math inline\">"
                    });
                    escape_text(source, &mut s);
                    s.push_str("</span>");
                }
            }
            Atom::RawInline { format, text } | Atom::RawBlock { format, text } => {
                let block = matches!(a, Atom::RawBlock { .. });
                let html = matches!(format, "html" | "xhtml");
                let svg = matches!(format, "svg");
                let mathml = matches!(format, "mathml");
                if self.ctx.raw == RawPolicy::Allow {
                    if html && raw_xhtml_ok(text) {
                        if text.contains("<svg") {
                            self.has_svg = true;
                        }
                        if text.contains("<math") {
                            self.has_math = true;
                        }
                        s.push_str(text);
                        if block {
                            s.push('\n');
                        }
                    } else if svg && text.trim().starts_with("<svg") && raw_xhtml_ok(text) {
                        self.has_svg = true;
                        s.push_str(text);
                        if block {
                            s.push('\n');
                        }
                    } else if mathml && text.trim().starts_with("<math") && raw_xhtml_ok(text) {
                        self.has_math = true;
                        s.push_str(text);
                        if block {
                            s.push('\n');
                        }
                    } else {
                        self.ctx.report.warn(
                            "raw-dropped",
                            self.ctx.source,
                            format!("raw {format} content dropped"),
                        );
                    }
                } else if self.ctx.raw == RawPolicy::Escape {
                    escape_text(text, &mut s);
                } else {
                    self.ctx.report.warn(
                        "raw-dropped",
                        self.ctx.source,
                        format!("raw {format} content dropped"),
                    );
                }
            }
            Atom::FootnoteReference(label) => {
                let id = safe_id(label);
                self.refs.insert(format!("fn-{id}"));
                s.push_str(&format!(
                    "<a epub:type=\"noteref\" href=\"#fn-{id}\" id=\"fnref-{id}\">"
                ));
                escape_text(&format!("[{label}]"), &mut s);
                s.push_str("</a>");
                self.ids.insert(format!("fnref-{id}"));
                self.used_note(label);
            }
            Atom::Citation(c) => {
                if let Some(bib) = self.ctx.bibliography {
                    if self.in_cite_cluster {
                        return Ok(());
                    }
                    let idx = self.cite_cluster_index;
                    self.cite_cluster_index += 1;
                    if let Some(resolved) = bib.get_cluster(self.ctx.chapter_index, idx) {
                        s.push_str("<span class=\"citation\" data-cites=\"");
                        escape_attr(&resolved.keys.join(" "), &mut s);
                        s.push_str("\">");
                        s.push_str(&resolved.html);
                        s.push_str("</span>");
                    } else {
                        s.push_str("<span class=\"citation\" data-cites=\"");
                        escape_attr(c.key, &mut s);
                        s.push_str("\">[");
                        escape_text(c.key, &mut s);
                        s.push_str("]</span>");
                    }
                } else {
                    s.push_str("<span class=\"citation\" data-cites=\"");
                    escape_attr(c.key, &mut s);
                    s.push_str("\">[");
                    escape_text(c.key, &mut s);
                    s.push_str("]</span>");
                }
            }
        }
        self.w(&s)
    }

    fn render_highlighted_code(&self, text: &str, lang: &str) -> Result<String> {
        if text.len() > crate::highlight::MAX_HIGHLIGHT_BYTES {
            self.ctx.report.warn(
                "highlight-too-large",
                self.ctx.source,
                format!(
                    "code block ({} bytes) exceeds {} byte highlight limit; emitting unhighlighted",
                    text.len(),
                    crate::highlight::MAX_HIGHLIGHT_BYTES
                ),
            );
            let mut escaped = String::with_capacity(text.len());
            escape_text(text, &mut escaped);
            return Ok(escaped);
        }
        crate::highlight::highlight_code(text, lang, self.ctx.highlight_theme)
    }

    fn used_note(&mut self, label: &str) {
        self.notes_used.insert(label.to_string());
    }
}

/// Per-chapter flags collected during rendering; used by the EPUB writer to set OPF properties (M06).
#[derive(Debug, Clone, Default)]
pub struct ChapterFlags {
    /// Chapter contains MathML notation math or raw `mathml` blocks.
    pub has_math: bool,
    /// Chapter contains raw `svg` blocks.
    pub has_svg: bool,
}

/// Render one chapter's body (everything inside `<body>`) from a fallible event stream.
/// Returns [`ChapterFlags`] for OPF manifest properties.
pub fn render_body(
    events: EventStream<'_>,
    out: &mut dyn Write,
    ctx: &RenderCtx<'_>,
) -> Result<ChapterFlags> {
    let mut r = R {
        out,
        ctx,
        stack: Vec::new(),
        ids: HashSet::new(),
        refs: BTreeSet::new(),
        defs: BTreeSet::new(),
        notes_used: BTreeSet::new(),
        img: None,
        in_code_block: false,
        pending_code: None,
        pending_crossref: None,
        math_noted: false,
        pending_heading: None,
        slug_counts: HashMap::new(),
        has_math: false,
        has_svg: false,
        in_cite_cluster: false,
        cite_cluster_index: 0,
    };
    for ev in events {
        match ev.map_err(|e| Error::Read {
            source_name: ctx.source.to_string(),
            message: e.message,
        })? {
            Event::Start(t) => r.start(t)?,
            Event::End(k) => r.end(k)?,
            Event::Atom(a) => r.atom(a)?,
        }
    }
    if !r.stack.is_empty() {
        return Err(Error::Read {
            source_name: ctx.source.to_string(),
            message: "event stream ended with unclosed elements".into(),
        });
    }
    // Footnotes referenced but never defined: synthesize a stub.
    let missing: Vec<String> = r.notes_used.difference(&r.defs).cloned().collect();
    for label in missing {
        ctx.report.warn(
            "undefined-footnote",
            ctx.source,
            format!("footnote `{label}` is referenced but never defined"),
        );
        let id = safe_id(&label);
        let mut l = String::new();
        escape_text(&label, &mut l);
        r.w(&format!(
            "<aside id=\"fn-{id}\" epub:type=\"footnote\"><p>[{l}] (missing footnote)</p></aside>\n"
        ))?;
        r.refs.remove(&format!("fn-{id}"));
    }
    for target in r.refs.iter() {
        if !r.ids.contains(target) && !target.starts_with("fn-") {
            ctx.report.warn(
                "broken-fragment",
                ctx.source,
                format!("link to `#{target}` has no matching id in this chapter"),
            );
        }
    }
    Ok(ChapterFlags {
        has_math: r.has_math,
        has_svg: r.has_svg,
    })
}

/// Render a sorted list of bibliography entries as an HTML/XHTML `<section>`.
pub(crate) fn render_bibliography_section(entries: &[RenderedBibEntry], epub_type: bool) -> String {
    if entries.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    if epub_type {
        out.push_str("<section class=\"bibliography\" epub:type=\"bibliography\">\n");
    } else {
        out.push_str("<section class=\"bibliography\">\n");
    }
    out.push_str("<h2 id=\"references\">References</h2>\n<div class=\"csl-bib-body\">\n");
    for entry in entries {
        out.push_str("<div class=\"csl-entry\" id=\"ref-");
        escape_attr(&safe_id(&entry.key), &mut out);
        out.push_str("\">");
        out.push_str(&entry.html);
        out.push_str("</div>\n");
    }
    out.push_str("</div>\n</section>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_keys_normalize() {
        let d = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(link_key(&d(&["a"]), "../b/x.md#f").as_deref(), Some("b/x"));
        assert_eq!(link_key(&d(&[]), "x.html").as_deref(), Some("x"));
        assert_eq!(link_key(&d(&[]), "../x.md"), None);
        assert_eq!(link_key(&d(&["a"]), "/abs.md"), None);
        assert_eq!(
            link_key(&d(&["a"]), "img.png").as_deref(),
            Some("a/img.png")
        );
    }

    #[test]
    fn raw_xhtml_gate() {
        assert!(raw_xhtml_ok("<b>ok</b> text"));
        assert!(raw_xhtml_ok("<span class=\"x\">a<br/>b</span>"));
        assert!(raw_xhtml_ok(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><circle cx=\"5\" cy=\"5\" r=\"4\"/></svg>"
        ));
        for bad in [
            "<script>x</script>",
            "<b>unclosed",
            "<a href=\"javascript:x\">x</a>",
            "<b onclick=\"x\">x</b>",
            "<iframe src=\"x\"></iframe>",
            "</div><p>escape",
            "<!DOCTYPE html>",
            "<?pi x?>",
            "<b>&nbsp;</b>",
            "<img src=\"a.png\" alt=\"x\"/>",
            "<b style=\"x\">y</b>",
            "<![CDATA[x]]>",
        ] {
            assert!(!raw_xhtml_ok(bad), "{bad}");
        }
    }

    #[test]
    fn ids_are_valid_ncnames() {
        assert_eq!(safe_id("intro"), "intro");
        assert_eq!(safe_id("1 a/b"), "id-1_a_b");
        assert_eq!(safe_id(""), "id-");
    }

    #[test]
    fn slug_generation() {
        assert_eq!(slug("Hello World"), "hello-world");
        assert_eq!(slug("  Leading spaces"), "leading-spaces");
        assert_eq!(slug("Special: chars! & more"), "special-chars-more");
        assert_eq!(slug("already-slug"), "already-slug");
        assert_eq!(slug(""), "h");
        assert_eq!(slug("123"), "123");
        // Non-ASCII words produce hyphens between them when separated by spaces
        assert_eq!(slug("Arabic عربي"), "arabic");
    }
}
