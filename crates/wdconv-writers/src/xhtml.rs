//! Streaming IR -> XHTML5 serializer used by the EPUB writer.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Write;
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
}

fn io(e: std::io::Error) -> Error {
    Error::Write(e.to_string())
}

pub fn safe_id(raw: &str) -> String {
    let mut s: String = raw.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') { c } else { '_' }).collect();
    if !s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        s.insert_str(0, "id-");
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
        Some((s, ext)) if matches!(ext.to_ascii_lowercase().as_str(), "md" | "markdown" | "html" | "htm" | "xhtml") => s.to_string(),
        _ => last,
    };
    parts.push(stem);
    Some(parts.join("/"))
}

/// Is `text` well-formed XHTML free of active content and resource references? Used for
/// `RawPolicy::Allow`. Raw markup may not reference resources (`src`), because anything not in the
/// package manifest is an EPUB error, and may not contain active or document-level elements.
pub fn raw_xhtml_ok(text: &str) -> bool {
    use quick_xml::events::{BytesStart, Event as X};
    const DENY: &[&str] = &[
        "script", "iframe", "object", "embed", "form", "input", "button", "link", "meta", "style", "base", "applet", "frame", "frameset", "img", "svg", "math",
        "audio", "video", "source", "track", "canvas",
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
            if k.starts_with("on") || k == "src" || k == "srcset" || k == "style" || k.starts_with("xmlns") {
                return false;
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
                // the wrapper itself carries xmlns; everything inside must pass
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

struct R<'r, 'w> {
    out: &'w mut dyn Write,
    ctx: &'r RenderCtx<'r>,
    stack: Vec<(TagKind, &'static str)>,
    close_text: Vec<String>,
    ids: HashSet<String>,
    refs: BTreeSet<String>,
    defs: BTreeSet<String>,
    notes_used: BTreeSet<String>,
    img: Option<Img>,
    in_code_block: bool,
    math_noted: bool,
}

impl R<'_, '_> {
    fn w(&mut self, s: &str) -> Result<()> {
        self.out.write_all(s.as_bytes()).map_err(io)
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
                    self.ctx.report.warn("duplicate-id", self.ctx.source, format!("duplicate id `{}` dropped", a.id));
                }
            }
            classes.extend(a.classes.iter().copied().filter(|c| !c.is_empty()));
            for (k, v) in a.kvs {
                if k.len() < 40 && !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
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

    fn open(&mut self, kind: TagKind, open: &str, close: &str) -> Result<()> {
        self.w(open)?;
        self.stack.push((kind, ""));
        self.close_text.push(close.to_string());
        Ok(())
    }

    fn start(&mut self, tag: Tag<'_>) -> Result<()> {
        if self.img.is_some() {
            // inside an image: only text contributes (alt); markup is dropped but must stay balanced
            self.stack.push((tag.kind(), ""));
            self.close_text.push(String::new());
            return Ok(());
        }
        let kind = tag.kind();
        match tag {
            Tag::Paragraph => self.open(kind, "<p>", "</p>\n"),
            Tag::Plain => self.open(kind, "", ""),
            Tag::Heading { level, attr } => {
                let l = level.clamp(1, 6);
                let a = self.attr(attr, "");
                self.open(kind, &format!("<h{l}{a}>"), &format!("</h{l}>\n"))
            }
            Tag::BlockQuote => self.open(kind, "<blockquote>\n", "</blockquote>\n"),
            Tag::Callout(k) => {
                let c = match k {
                    CalloutKind::Note => "note",
                    CalloutKind::Tip => "tip",
                    CalloutKind::Important => "important",
                    CalloutKind::Warning => "warning",
                    CalloutKind::Caution => "caution",
                };
                self.open(kind, &format!("<div class=\"callout callout-{c}\">\n"), "</div>\n")
            }
            Tag::CodeBlock { lang, attr } => {
                self.in_code_block = true;
                let a = self.attr(attr, "");
                if lang.is_empty() {
                    self.open(kind, &format!("<pre{a}><code>"), "</code></pre>\n")
                } else {
                    let mut l = String::new();
                    escape_attr(&format!("language-{lang}"), &mut l);
                    self.open(kind, &format!("<pre{a}><code class=\"{l}\">"), "</code></pre>\n")
                }
            }
            Tag::List { start: None } => self.open(kind, "<ul>\n", "</ul>\n"),
            Tag::List { start: Some(n) } => {
                if n == 1 {
                    self.open(kind, "<ol>\n", "</ol>\n")
                } else {
                    self.open(kind, &format!("<ol start=\"{n}\">\n"), "</ol>\n")
                }
            }
            Tag::ListItem { checked } => match checked {
                None => self.open(kind, "<li>", "</li>\n"),
                Some(c) => self.open(kind, &format!("<li class=\"task\">{} ", if c { "\u{2611}" } else { "\u{2610}" }), "</li>\n"),
            },
            Tag::DefinitionList => self.open(kind, "<dl>\n", "</dl>\n"),
            Tag::DefinitionTerm => self.open(kind, "<dt>", "</dt>\n"),
            Tag::DefinitionDef => self.open(kind, "<dd>", "</dd>\n"),
            Tag::LineBlock => self.open(kind, "<div class=\"line-block\">\n", "</div>\n"),
            Tag::Line => self.open(kind, "<div class=\"line\">", "</div>\n"),
            Tag::Table { attr, .. } => {
                let a = self.attr(attr, "");
                self.open(kind, &format!("<table{a}>\n"), "</table>\n")
            }
            Tag::TableHead => self.open(kind, "<thead>\n", "</thead>\n"),
            Tag::TableBody => self.open(kind, "<tbody>\n", "</tbody>\n"),
            Tag::TableFoot => self.open(kind, "<tfoot>\n", "</tfoot>\n"),
            Tag::TableRow => self.open(kind, "<tr>", "</tr>\n"),
            Tag::TableCell { align, colspan, rowspan, header } => {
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
                self.open(kind, &format!("<{t}{a}>"), &format!("</{t}>"))
            }
            Tag::Caption => {
                if self.stack.last().map(|s| s.0) == Some(TagKind::Table) {
                    self.open(kind, "<caption>", "</caption>\n")
                } else {
                    self.open(kind, "<figcaption>", "</figcaption>\n")
                }
            }
            Tag::Div { attr } => {
                let a = self.attr(attr, "");
                self.open(kind, &format!("<div{a}>\n"), "</div>\n")
            }
            Tag::Figure { attr } => {
                let a = self.attr(attr, "");
                self.open(kind, &format!("<figure{a}>\n"), "</figure>\n")
            }
            Tag::FootnoteDefinition { label } => {
                let id = format!("fn-{}", safe_id(label));
                self.defs.insert(label.to_string());
                let mut e = String::new();
                escape_attr(&id, &mut e);
                self.open(kind, &format!("<aside id=\"{e}\" epub:type=\"footnote\">\n"), "</aside>\n")
            }
            Tag::Emphasis => self.open(kind, "<em>", "</em>"),
            Tag::Strong => self.open(kind, "<strong>", "</strong>"),
            Tag::Strikethrough => self.open(kind, "<del>", "</del>"),
            Tag::Superscript => self.open(kind, "<sup>", "</sup>"),
            Tag::Subscript => self.open(kind, "<sub>", "</sub>"),
            Tag::Underline => self.open(kind, "<u>", "</u>"),
            Tag::SmallCaps => self.open(kind, "<span class=\"smallcaps\">", "</span>"),
            Tag::Link { url, title, attr } => match self.resolve_link(url) {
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
                    self.open(kind, &format!("<a href=\"{h}\"{t}{a}>"), "</a>")
                }
                None => self.open(kind, "", ""),
            },
            Tag::Image { url, title, .. } => {
                self.img = Some(Img { url: url.to_string(), title: title.to_string(), alt: String::new() });
                self.stack.push((kind, ""));
                self.close_text.push(String::new());
                Ok(())
            }
            Tag::Span { attr } => {
                let a = self.attr(attr, "");
                self.open(kind, &format!("<span{a}>"), "</span>")
            }
            Tag::Quoted(QuoteKind::Double) => self.open(kind, "\u{201C}", "\u{201D}"),
            Tag::Quoted(QuoteKind::Single) => self.open(kind, "\u{2018}", "\u{2019}"),
            Tag::Ruby => self.open(kind, "<ruby>", "</ruby>"),
            Tag::RubyText => self.open(kind, "<rt>", "</rt>"),
            Tag::CiteCluster => self.open(kind, "<span class=\"citation\">", "</span>"),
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
        let key = link_key(self.ctx.chapter_dirs, wdconv_core::text::percent_decode(u).as_str());
        match key.and_then(|k| self.ctx.hrefs.by_key.get(&k).cloned()) {
            Some(file) => {
                let frag = u.split_once('#').map(|(_, f)| format!("#{f}")).unwrap_or_default();
                Some(format!("{file}{frag}"))
            }
            None => {
                self.ctx.report.warn("unresolved-link", self.ctx.source, format!("link target not part of the book: {u}"));
                None
            }
        }
    }

    fn end(&mut self, kind: TagKind) -> Result<()> {
        let (k, _) = self.stack.pop().ok_or_else(|| Error::Write("unbalanced stream: End without Start".into()))?;
        let close = self.close_text.pop().unwrap_or_default();
        if k != kind {
            return Err(Error::Write(format!("unbalanced stream: expected End({k:?}), found End({kind:?})")));
        }
        if kind == TagKind::CodeBlock {
            self.in_code_block = false;
        }
        if kind == TagKind::Image {
            if let Some(img) = self.img.take() {
                return self.emit_image(img);
            }
        }
        if self.img.is_some() {
            return Ok(());
        }
        self.w(&close)
    }

    fn emit_image(&mut self, img: Img) -> Result<()> {
        match strip_scheme(&img.url) {
            Some(name) => {
                let mut s = String::from("<img src=\"../images/");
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
                // remote or rejected image: show the alt text, never a dangling resource
                let mut s = String::from("<span class=\"missing-image\">");
                escape_text(&img.alt, &mut s);
                s.push_str("</span>");
                self.w(&s)
            }
        }
    }

    fn atom(&mut self, a: Atom<'_>) -> Result<()> {
        if let Some(img) = self.img.as_mut() {
            match a {
                Atom::Text(t) => img.alt.push_str(t),
                Atom::Code { text, .. } => img.alt.push_str(text),
                Atom::SoftBreak | Atom::HardBreak => img.alt.push(' '),
                _ => {}
            }
            return Ok(());
        }
        let mut s = String::new();
        match a {
            Atom::Text(t) => escape_text(t, &mut s),
            Atom::Code { text, attr } => {
                let at = self.attr(attr, "");
                s.push_str(&format!("<code{at}>"));
                escape_text(text, &mut s);
                s.push_str("</code>");
            }
            Atom::SoftBreak => s.push('\n'),
            Atom::HardBreak => s.push_str("<br />"),
            Atom::Rule => s.push_str("<hr />\n"),
            Atom::Math { display, source, .. } => {
                if !self.math_noted {
                    self.ctx.report.info("math-source", self.ctx.source, "math is emitted as source text (no LaTeX->MathML converter in H1)");
                    self.math_noted = true;
                }
                s.push_str(if display { "<span class=\"math display\">" } else { "<span class=\"math inline\">" });
                escape_text(source, &mut s);
                s.push_str("</span>");
            }
            Atom::RawInline { format, text } | Atom::RawBlock { format, text } => {
                let block = matches!(a, Atom::RawBlock { .. });
                let html = matches!(format, "html" | "xhtml");
                if html && self.ctx.raw == RawPolicy::Allow && raw_xhtml_ok(text) {
                    s.push_str(text);
                    if block {
                        s.push('\n');
                    }
                } else if self.ctx.raw == RawPolicy::Escape {
                    escape_text(text, &mut s);
                } else {
                    self.ctx.report.warn("raw-dropped", self.ctx.source, format!("raw {format} content dropped"));
                }
            }
            Atom::FootnoteReference(label) => {
                let id = safe_id(label);
                self.refs.insert(format!("fn-{id}"));
                s.push_str(&format!("<a epub:type=\"noteref\" href=\"#fn-{id}\" id=\"fnref-{id}\">"));
                escape_text(&format!("[{label}]"), &mut s);
                s.push_str("</a>");
                self.ids.insert(format!("fnref-{id}"));
                self.used_note(label);
            }
            Atom::Citation(c) => {
                s.push_str("<span class=\"citation\" data-cites=\"");
                escape_attr(c.key, &mut s);
                s.push_str("\">[");
                escape_text(c.key, &mut s);
                s.push_str("]</span>");
            }
        }
        self.w(&s)
    }

    fn used_note(&mut self, label: &str) {
        self.notes_used.insert(label.to_string());
    }
}

/// Render one chapter's body (everything inside `<body>`) from a fallible event stream.
/// Streaming: events are consumed one at a time and written straight to `out`.
pub fn render_body(events: EventStream<'_>, out: &mut dyn Write, ctx: &RenderCtx<'_>) -> Result<()> {
    let mut r = R {
        out,
        ctx,
        stack: Vec::new(),
        close_text: Vec::new(),
        ids: HashSet::new(),
        refs: BTreeSet::new(),
        defs: BTreeSet::new(),
        notes_used: BTreeSet::new(),
        img: None,
        in_code_block: false,
        math_noted: false,
    };
    for ev in events {
        match ev.map_err(|e| Error::Read { source_name: ctx.source.to_string(), message: e.message })? {
            Event::Start(t) => r.start(t)?,
            Event::End(k) => r.end(k)?,
            Event::Atom(a) => r.atom(a)?,
        }
    }
    if !r.stack.is_empty() {
        return Err(Error::Read { source_name: ctx.source.to_string(), message: "event stream ended with unclosed elements".into() });
    }
    // Footnotes referenced but never defined: synthesize a stub so the fragment link is valid.
    let missing: Vec<String> = r.notes_used.difference(&r.defs).cloned().collect();
    for label in missing {
        ctx.report.warn("undefined-footnote", ctx.source, format!("footnote `{label}` is referenced but never defined"));
        let id = safe_id(&label);
        let mut l = String::new();
        escape_text(&label, &mut l);
        r.w(&format!("<aside id=\"fn-{id}\" epub:type=\"footnote\"><p>[{l}] (missing footnote)</p></aside>\n"))?;
        r.refs.remove(&format!("fn-{id}"));
    }
    for target in r.refs.iter() {
        if !r.ids.contains(target) && !target.starts_with("fn-") {
            ctx.report.warn("broken-fragment", ctx.source, format!("link to `#{target}` has no matching id in this chapter"));
        }
    }
    Ok(())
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
        assert_eq!(link_key(&d(&["a"]), "img.png").as_deref(), Some("a/img.png"));
    }

    #[test]
    fn raw_xhtml_gate() {
        assert!(raw_xhtml_ok("<b>ok</b> text"));
        assert!(raw_xhtml_ok("<span class=\"x\">a<br/>b</span>"));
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
}
