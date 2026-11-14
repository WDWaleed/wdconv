//! Tolerant HTML-to-XHTML sanitizer with explicit stack traversal and depth cap.

use scraper::{ElementRef, Html, Node, Selector};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use crate::assets::AssetStore;
use crate::report::{Report, Warning, WarningKind};
use crate::xhtml::title::extract_chapter_title;

/// Maximum DOM tree depth allowed before dropping deeper elements (safety guard).
pub const DEFAULT_DOM_DEPTH_CAP: usize = 512;

static SEL_BODY: LazyLock<Selector> = LazyLock::new(|| Selector::parse("body").unwrap());

/// Checks if a character is valid in XML 1.0 documents.
#[inline]
pub fn is_valid_xml_char(c: char) -> bool {
    matches!(
        c,
        '\u{0009}' | '\u{000A}' | '\u{000D}' | '\u{0020}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}'
    )
}

/// Escapes special XML characters for text nodes.
#[inline]
pub fn escape_xml_text(s: &str) -> String {
    if s.chars().any(|c| !is_valid_xml_char(c)) {
        let clean: String = s.chars().filter(|&c| is_valid_xml_char(c)).collect();
        quick_xml::escape::partial_escape(&clean).into_owned()
    } else {
        quick_xml::escape::partial_escape(s).into_owned()
    }
}

/// Escapes special XML characters for attribute values.
#[inline]
pub fn escape_xml_attr(s: &str) -> String {
    if s.chars().any(|c| !is_valid_xml_char(c)) {
        let clean: String = s.chars().filter(|&c| is_valid_xml_char(c)).collect();
        quick_xml::escape::escape(&clean).into_owned()
    } else {
        quick_xml::escape::escape(s).into_owned()
    }
}

/// Options controlling HTML sanitization and XHTML generation.
#[derive(Debug, Clone)]
pub struct SanitizeOptions {
    /// Language code applied to the XHTML root document.
    pub language: String,
    /// Maximum DOM depth allowed before dropping deeper nodes.
    pub max_dom_depth: usize,
    /// Whether right-to-left text progression direction is enabled.
    pub is_rtl: bool,
    /// Optional map from source paths to EPUB paths for internal link rewriting.
    pub path_map: Option<Arc<HashMap<PathBuf, String>>>,
    /// Optional shared content-hashed asset store for images.
    pub asset_store: Option<Arc<Mutex<AssetStore>>>,
    /// Optional input root directory on the filesystem (for resolving local images).
    pub input_root: Option<PathBuf>,
    /// Maximum allowed individual image size in bytes.
    pub max_image_size: u64,
}

impl SanitizeOptions {
    /// Creates a builder for configuring [`SanitizeOptions`].
    #[must_use]
    pub fn builder() -> SanitizeOptionsBuilder {
        SanitizeOptionsBuilder::new()
    }

    /// Sets the asset store by taking ownership of an `AssetStore`, wrapping it
    /// internally in `Arc<Mutex<AssetStore>>`.
    pub fn set_asset_store(&mut self, store: AssetStore) {
        self.asset_store = Some(Arc::new(Mutex::new(store)));
    }

    /// Sets a shared asset store that is already wrapped in `Arc<Mutex<AssetStore>>`.
    pub fn set_shared_asset_store(&mut self, store: Arc<Mutex<AssetStore>>) {
        self.asset_store = Some(store);
    }

    /// Sets the internal link path map from either a `HashMap` or an `Arc<HashMap>`.
    pub fn set_path_map(&mut self, path_map: impl Into<Arc<HashMap<PathBuf, String>>>) {
        self.path_map = Some(path_map.into());
    }
}

impl Default for SanitizeOptions {
    fn default() -> Self {
        Self {
            language: "en".to_string(),
            max_dom_depth: DEFAULT_DOM_DEPTH_CAP,
            is_rtl: false,
            path_map: None,
            asset_store: None,
            input_root: None,
            max_image_size: crate::options::ConvertOptions::DEFAULT_MAX_IMAGE_SIZE,
        }
    }
}

/// Builder for constructing [`SanitizeOptions`] without manually managing synchronization wrappers.
#[derive(Debug, Clone)]
pub struct SanitizeOptionsBuilder {
    language: String,
    max_dom_depth: usize,
    is_rtl: bool,
    path_map: Option<Arc<HashMap<PathBuf, String>>>,
    asset_store: Option<Arc<Mutex<AssetStore>>>,
    input_root: Option<PathBuf>,
    max_image_size: u64,
}

impl Default for SanitizeOptionsBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl SanitizeOptionsBuilder {
    /// Creates a new builder initialized with default sanitization settings.
    #[must_use]
    pub fn new() -> Self {
        let defaults = SanitizeOptions::default();
        Self {
            language: defaults.language,
            max_dom_depth: defaults.max_dom_depth,
            is_rtl: defaults.is_rtl,
            path_map: defaults.path_map,
            asset_store: defaults.asset_store,
            input_root: defaults.input_root,
            max_image_size: defaults.max_image_size,
        }
    }

    /// Sets the language tag applied to the XHTML root document.
    #[must_use]
    pub fn language(mut self, language: impl Into<String>) -> Self {
        self.language = language.into();
        self
    }

    /// Sets the maximum allowed DOM depth before deep elements are dropped.
    #[must_use]
    pub fn max_dom_depth(mut self, depth: usize) -> Self {
        self.max_dom_depth = depth;
        self
    }

    /// Sets whether right-to-left text progression direction is enabled.
    #[must_use]
    pub fn is_rtl(mut self, is_rtl: bool) -> Self {
        self.is_rtl = is_rtl;
        self
    }

    /// Sets the path map from a `HashMap<PathBuf, String>` or an existing `Arc`.
    #[must_use]
    pub fn path_map(mut self, path_map: impl Into<Arc<HashMap<PathBuf, String>>>) -> Self {
        self.path_map = Some(path_map.into());
        self
    }

    /// Sets the asset store by taking ownership of an [`AssetStore`],
    /// wrapping it in `Arc<Mutex<AssetStore>>` automatically.
    #[must_use]
    pub fn asset_store(mut self, store: AssetStore) -> Self {
        self.asset_store = Some(Arc::new(Mutex::new(store)));
        self
    }

    /// Sets an already-shared asset store wrapped in `Arc<Mutex<AssetStore>>`.
    #[must_use]
    pub fn shared_asset_store(mut self, store: Arc<Mutex<AssetStore>>) -> Self {
        self.asset_store = Some(store);
        self
    }

    /// Sets the filesystem input root directory for resolving relative image links.
    #[must_use]
    pub fn input_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.input_root = Some(root.into());
        self
    }

    /// Sets the maximum individual image size limit in bytes.
    #[must_use]
    pub fn max_image_size(mut self, max_size: u64) -> Self {
        self.max_image_size = max_size;
        self
    }

    /// Constructs the final [`SanitizeOptions`].
    #[must_use]
    pub fn build(self) -> SanitizeOptions {
        SanitizeOptions {
            language: self.language,
            max_dom_depth: self.max_dom_depth,
            is_rtl: self.is_rtl,
            path_map: self.path_map,
            asset_store: self.asset_store,
            input_root: self.input_root,
            max_image_size: self.max_image_size,
        }
    }
}

/// Result of sanitizing an HTML document into XHTML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SanitizedDocument {
    /// Extracted or synthesized chapter title.
    pub title: String,
    /// Complete, well-formed XHTML document ready for EPUB packaging.
    pub xhtml: String,
}

/// Sanitizes an HTML document into a well-formed EPUB XHTML document.
///
/// # Examples
///
/// ```
/// use wdconv::{sanitize_html, Report, SanitizeOptions};
///
/// let html = "<p>Hello <b>World</b>!</p>";
/// let mut report = Report::new();
/// let options = SanitizeOptions::default();
/// let sanitized = sanitize_html(html, "01_intro", None, &options, &mut report);
///
/// assert!(sanitized.xhtml.contains("Hello <b>World</b>!"));
/// assert_eq!(sanitized.title, "intro");
/// ```
pub fn sanitize_html(
    raw_html: &str,
    file_stem: &str,
    src_path: Option<&Path>,
    options: &SanitizeOptions,
    report: &mut Report,
) -> SanitizedDocument {
    let parsed = Html::parse_document(raw_html);

    // Extract title and check for existing headings
    let (title, has_heading) = extract_chapter_title(&parsed, file_stem);

    // Find the body element (html5ever always guarantees a body node exists)
    let body_ref = parsed.select(&SEL_BODY).next();

    let mut body_buf = String::new();
    let mut depth_cap_hit = false;

    // Inject title heading if no heading was present in the original document
    if !has_heading {
        body_buf.push_str("<h1>");
        body_buf.push_str(&escape_xml_text(&title));
        body_buf.push_str("</h1>\n");
    }

    let mut walker = DomWalker {
        max_depth: options.max_dom_depth,
        depth_cap_hit: &mut depth_cap_hit,
        report,
        src_path,
        path_map: options.path_map.as_deref(),
        asset_store: options.asset_store.as_deref(),
        input_root: options.input_root.as_deref(),
        max_image_size: options.max_image_size,
        pre_depth: 0,
        last_was_space: false,
        pending_hoisted_ids: Vec::new(),
    };

    if let Some(body) = body_ref {
        walker.walk_children(&body, &mut body_buf);
    }

    if depth_cap_hit {
        let msg = format!(
            "DOM nesting depth cap ({}) exceeded; deeper content was truncated",
            options.max_dom_depth
        );
        let warning = match src_path {
            Some(p) => Warning::with_path(p, WarningKind::DomDepthCapHit, msg),
            None => Warning::new(WarningKind::DomDepthCapHit, msg),
        };
        report.push_warning(warning);
    }

    // Check if body was empty
    let body_trimmed = body_buf.trim();
    if body_trimmed.is_empty()
        || (!has_heading && body_trimmed == format!("<h1>{}</h1>", escape_xml_text(&title)))
    {
        let msg = format!("Chapter '{title}' has an empty body after sanitization");
        let warning = match src_path {
            Some(p) => Warning::with_path(p, WarningKind::EmptyChapterBody, msg),
            None => Warning::new(WarningKind::EmptyChapterBody, msg),
        };
        report.push_warning(warning);
        if body_trimmed.is_empty() {
            body_buf.push_str("<h1>");
            body_buf.push_str(&escape_xml_text(&title));
            body_buf.push_str("</h1>\n");
        }
    }

    let lang = &options.language;
    let escaped_title = escape_xml_text(&title);
    let dir_attr = if options.is_rtl { " dir=\"rtl\"" } else { "" };
    let xhtml = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
        <!DOCTYPE html>\n\
        <html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"{lang}\" xml:lang=\"{lang}\"{dir_attr}>\n\
        <head>\n  \
          <meta charset=\"utf-8\" />\n  \
          <title>{escaped_title}</title>\n  \
          <link rel=\"stylesheet\" type=\"text/css\" href=\"../styles/main.css\" />\n\
        </head>\n\
        <body>\n{body_buf}\n\
        </body>\n\
        </html>\n"
    );

    SanitizedDocument { title, xhtml }
}

struct DomWalker<'a> {
    max_depth: usize,
    depth_cap_hit: &'a mut bool,
    report: &'a mut Report,
    src_path: Option<&'a Path>,
    path_map: Option<&'a std::collections::HashMap<std::path::PathBuf, String>>,
    asset_store: Option<&'a std::sync::Mutex<crate::assets::AssetStore>>,
    input_root: Option<&'a Path>,
    max_image_size: u64,
    pre_depth: usize,
    last_was_space: bool,
    pending_hoisted_ids: Vec<String>,
}

enum StackAction<'a> {
    Enter(ego_tree::NodeRef<'a, Node>, usize),
    Leave(&'static str),
}

impl<'a> DomWalker<'a> {
    fn walk_children(&mut self, parent: &ElementRef<'a>, out: &mut String) {
        let mut stack: Vec<StackAction<'a>> = Vec::new();

        // Push children in reverse order so they are processed in document order
        for child in parent.children().rev() {
            stack.push(StackAction::Enter(child, 1));
        }

        while let Some(action) = stack.pop() {
            match action {
                StackAction::Leave(tag_name) => {
                    if tag_name == "pre" && self.pre_depth > 0 {
                        self.pre_depth -= 1;
                    }
                    out.push_str("</");
                    out.push_str(tag_name);
                    out.push('>');
                    self.last_was_space = false;
                }
                StackAction::Enter(node, depth) => {
                    if depth > self.max_depth {
                        *self.depth_cap_hit = true;
                        continue;
                    }

                    match node.value() {
                        Node::Element(el) => {
                            let mut tag_name = el.name();
                            if tag_name.eq_ignore_ascii_case("strike") {
                                tag_name = "s";
                            }

                            // 1. Dropped with contents
                            if is_dropped_with_contents(tag_name) {
                                continue;
                            }

                            // 2. Drop empty p, div, span
                            if matches!(tag_name, "p" | "div" | "span")
                                && !has_meaningful_content(&node)
                            {
                                continue;
                            }

                            // 3. Kept tags
                            if is_kept_tag(tag_name) {
                                let canonical_tag = get_canonical_tag(tag_name);

                                let mut rewritten_href: Option<String> = None;
                                if canonical_tag == "a" {
                                    if let Some(raw_href) = el.attr("href") {
                                        match crate::xhtml::links::resolve_link(
                                            raw_href,
                                            self.src_path,
                                            self.path_map,
                                            self.src_path,
                                        ) {
                                            crate::xhtml::links::LinkDecision::Keep(new_href) => {
                                                rewritten_href = Some(new_href);
                                            }
                                            crate::xhtml::links::LinkDecision::Unwrap(warning) => {
                                                self.report.push_warning(warning);
                                                if let Some(id_val) = el.attr("id") {
                                                    self.pending_hoisted_ids
                                                        .push(id_val.to_string());
                                                }
                                                for child in node.children().rev() {
                                                    stack.push(StackAction::Enter(child, depth));
                                                }
                                                continue;
                                            }
                                        }
                                    }
                                }

                                let mut rewritten_src: Option<String> = None;
                                if canonical_tag == "img" {
                                    if !el.attrs().any(|(n, _)| n.eq_ignore_ascii_case("alt")) {
                                        let msg = "Image tag is missing required 'alt' accessibility attribute";
                                        let warning = match self.src_path {
                                            Some(p) => Warning::with_path(
                                                p,
                                                WarningKind::MissingAltText,
                                                msg,
                                            ),
                                            None => Warning::new(WarningKind::MissingAltText, msg),
                                        };
                                        self.report.push_warning(warning);
                                    }

                                    let raw_src = el.attr("src").unwrap_or("");
                                    let alt_text = el.attr("alt");

                                    let decision = if let Some(mutex) = self.asset_store {
                                        let mut store =
                                            mutex.lock().unwrap_or_else(|p| p.into_inner());
                                        crate::assets::resolve_image(
                                            raw_src,
                                            alt_text,
                                            self.src_path,
                                            self.input_root,
                                            self.max_image_size,
                                            Some(&mut store),
                                            self.src_path,
                                        )
                                    } else {
                                        crate::assets::resolve_image(
                                            raw_src,
                                            alt_text,
                                            self.src_path,
                                            self.input_root,
                                            self.max_image_size,
                                            None,
                                            self.src_path,
                                        )
                                    };

                                    match decision {
                                        crate::assets::ImageDecision::Keep(new_src) => {
                                            rewritten_src = Some(new_src);
                                        }
                                        crate::assets::ImageDecision::ReplaceWithAlt(
                                            alt_opt,
                                            warning,
                                        ) => {
                                            self.report.push_warning(warning);
                                            if let Some(alt) = alt_opt {
                                                if !alt.trim().is_empty() {
                                                    self.append_text(&alt, out);
                                                }
                                            }
                                            continue;
                                        }
                                    }
                                }

                                if canonical_tag == "pre" {
                                    self.pre_depth += 1;
                                }

                                out.push('<');
                                out.push_str(canonical_tag);

                                self.write_attributes(
                                    canonical_tag,
                                    el,
                                    rewritten_href.as_deref(),
                                    rewritten_src.as_deref(),
                                    out,
                                );

                                if is_void_tag(canonical_tag) {
                                    out.push_str(" />");
                                    self.last_was_space = false;
                                } else {
                                    out.push('>');
                                    self.last_was_space = false;
                                    stack.push(StackAction::Leave(canonical_tag));

                                    for child in node.children().rev() {
                                        stack.push(StackAction::Enter(child, depth + 1));
                                    }
                                }
                            } else {
                                // 4. Unknown tag: unwrap!
                                if let Some(id_val) = el.attr("id") {
                                    self.pending_hoisted_ids.push(id_val.to_string());
                                }
                                for child in node.children().rev() {
                                    stack.push(StackAction::Enter(child, depth));
                                }
                            }
                        }
                        Node::Text(t) => {
                            self.append_text(&t.text, out);
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    fn write_attributes(
        &mut self,
        tag: &str,
        el: &scraper::node::Element,
        rewritten_href: Option<&str>,
        rewritten_src: Option<&str>,
        out: &mut String,
    ) {
        let mut attrs_to_write: Vec<(String, String)> = Vec::new();
        let mut has_id = false;

        for (name, val) in el.attrs() {
            let name_lower = name.to_ascii_lowercase();
            if is_allowed_attribute(tag, &name_lower) {
                if name_lower == "id" {
                    has_id = true;
                }
                if name_lower == "href" && tag == "a" {
                    let href_val = rewritten_href.unwrap_or(val);
                    attrs_to_write.push(("href".to_string(), href_val.to_string()));
                } else if name_lower == "src" && tag == "img" {
                    let src_val = rewritten_src.unwrap_or(val);
                    attrs_to_write.push(("src".to_string(), src_val.to_string()));
                } else if name_lower == "lang" {
                    attrs_to_write.push(("lang".to_string(), val.to_string()));
                    attrs_to_write.push(("xml:lang".to_string(), val.to_string()));
                } else {
                    attrs_to_write.push((name_lower, val.to_string()));
                }
            }
        }

        // Ensure img tags always have an alt attribute (fallback to empty string for accessibility)
        if tag == "img" && !attrs_to_write.iter().any(|(k, _)| k == "alt") {
            attrs_to_write.push(("alt".to_string(), String::new()));
        }

        // Hoist id if element didn't have one and pending exists
        if !has_id && !self.pending_hoisted_ids.is_empty() {
            attrs_to_write.push(("id".to_string(), self.pending_hoisted_ids.remove(0)));
        }

        // Sort deterministically: keep id first for readability, then sort rest alphabetically
        attrs_to_write.sort_by(|(k1, _), (k2, _)| {
            if k1 == "id" {
                std::cmp::Ordering::Less
            } else if k2 == "id" {
                std::cmp::Ordering::Greater
            } else {
                k1.cmp(k2)
            }
        });

        // Deduplicate keys
        attrs_to_write.dedup_by(|a, b| a.0 == b.0);

        for (name, val) in attrs_to_write {
            out.push(' ');
            out.push_str(&name);
            out.push_str("=\"");
            out.push_str(&escape_xml_attr(&val));
            out.push('"');
        }
    }

    fn append_text(&mut self, text: &str, out: &mut String) {
        if self.pre_depth > 0 {
            for c in text.chars() {
                if !is_valid_xml_char(c) {
                    continue;
                }
                match c {
                    '&' => out.push_str("&amp;"),
                    '<' => out.push_str("&lt;"),
                    '>' => out.push_str("&gt;"),
                    other => out.push(other),
                }
            }
            self.last_was_space = false;
        } else {
            for c in text.chars() {
                if !is_valid_xml_char(c) {
                    continue;
                }
                if c.is_whitespace() {
                    if !self.last_was_space
                        && !out.ends_with(|ch: char| ch == '>' || ch.is_whitespace())
                    {
                        out.push(' ');
                        self.last_was_space = true;
                    }
                } else {
                    match c {
                        '&' => out.push_str("&amp;"),
                        '<' => out.push_str("&lt;"),
                        '>' => out.push_str("&gt;"),
                        other => out.push(other),
                    }
                    self.last_was_space = false;
                }
            }
        }
    }
}

#[inline]
fn check_node_meaningful<'a>(
    node: ego_tree::NodeRef<'a, Node>,
    pending: &mut Vec<ego_tree::NodeRef<'a, Node>>,
) -> bool {
    match node.value() {
        Node::Text(t) => t.chars().any(|c| !c.is_whitespace() && c != '\u{00A0}'),
        Node::Element(el) => {
            let name = el.name();
            if is_dropped_with_contents(name) {
                false
            } else if matches!(
                name,
                "img" | "br" | "hr" | "table" | "ul" | "ol" | "pre" | "blockquote" | "figure"
            ) {
                true
            } else {
                pending.push(node);
                false
            }
        }
        _ => false,
    }
}

/// Checks if an element has meaningful visible content (not just whitespace or non-breaking spaces).
///
/// Prunes dropped subtrees (e.g. `<script>`, `<style>`) and evaluates immediate children first to
/// short-circuit in O(1) for standard text and media containers without performing full quadratic
/// descendant walks.
fn has_meaningful_content(node: &ego_tree::NodeRef<Node>) -> bool {
    let mut pending = Vec::new();

    for child in node.children() {
        if check_node_meaningful(child, &mut pending) {
            return true;
        }
    }

    while let Some(current) = pending.pop() {
        for child in current.children() {
            if check_node_meaningful(child, &mut pending) {
                return true;
            }
        }
    }

    false
}

#[inline]
fn is_dropped_with_contents(tag: &str) -> bool {
    matches!(
        tag,
        "script"
            | "style"
            | "noscript"
            | "iframe"
            | "object"
            | "embed"
            | "form"
            | "input"
            | "button"
            | "select"
            | "textarea"
            | "canvas"
            | "audio"
            | "video"
            | "svg"
            | "head"
            | "title"
            | "link"
            | "meta"
    )
}

#[inline]
fn is_void_tag(tag: &str) -> bool {
    matches!(tag, "br" | "hr" | "img")
}

#[inline]
fn is_kept_tag(tag: &str) -> bool {
    matches!(
        tag,
        "p" | "div"
            | "span"
            | "br"
            | "hr"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "em"
            | "strong"
            | "b"
            | "i"
            | "u"
            | "s"
            | "sub"
            | "sup"
            | "small"
            | "blockquote"
            | "pre"
            | "code"
            | "ul"
            | "ol"
            | "li"
            | "dl"
            | "dt"
            | "dd"
            | "a"
            | "img"
            | "table"
            | "thead"
            | "tbody"
            | "tfoot"
            | "tr"
            | "th"
            | "td"
            | "caption"
            | "figure"
            | "figcaption"
            | "ruby"
            | "rt"
            | "rp"
    )
}

#[inline]
fn get_canonical_tag(tag: &str) -> &'static str {
    match tag {
        "p" => "p",
        "div" => "div",
        "span" => "span",
        "br" => "br",
        "hr" => "hr",
        "h1" => "h1",
        "h2" => "h2",
        "h3" => "h3",
        "h4" => "h4",
        "h5" => "h5",
        "h6" => "h6",
        "em" => "em",
        "strong" => "strong",
        "b" => "b",
        "i" => "i",
        "u" => "u",
        "s" => "s",
        "sub" => "sub",
        "sup" => "sup",
        "small" => "small",
        "blockquote" => "blockquote",
        "pre" => "pre",
        "code" => "code",
        "ul" => "ul",
        "ol" => "ol",
        "li" => "li",
        "dl" => "dl",
        "dt" => "dt",
        "dd" => "dd",
        "a" => "a",
        "img" => "img",
        "table" => "table",
        "thead" => "thead",
        "tbody" => "tbody",
        "tfoot" => "tfoot",
        "tr" => "tr",
        "th" => "th",
        "td" => "td",
        "caption" => "caption",
        "figure" => "figure",
        "figcaption" => "figcaption",
        "ruby" => "ruby",
        "rt" => "rt",
        "rp" => "rp",
        _ => "div",
    }
}

#[inline]
fn is_allowed_attribute(tag: &str, attr: &str) -> bool {
    // Global attributes
    if matches!(attr, "id" | "lang" | "dir") {
        return true;
    }
    match tag {
        "a" => matches!(attr, "href" | "title"),
        "img" => matches!(attr, "src" | "alt" | "title"),
        "td" | "th" => matches!(attr, "colspan" | "rowspan"),
        "ol" => matches!(attr, "start"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitizer_allow_list() {
        let input = r#"<div><p class="bad" style="color:red">Hello <script>alert(1);</script><b>world</b>!</p></div>"#;
        let mut report = Report::new();
        let doc = sanitize_html(
            input,
            "chapter1",
            None,
            &SanitizeOptions::default(),
            &mut report,
        );

        assert!(doc.xhtml.contains("<p>Hello <b>world</b>!</p>"));
        assert!(!doc.xhtml.contains("<script"));
        assert!(!doc.xhtml.contains("alert(1)"));
        assert!(!doc.xhtml.contains("class="));
        assert!(!doc.xhtml.contains("color:red"));
    }

    #[test]
    fn test_sanitizer_unwrap_unknown_and_hoist_id() {
        let input = r#"<custom-widget id="widget-1"><span>Content inside</span></custom-widget>"#;
        let mut report = Report::new();
        let doc = sanitize_html(
            input,
            "chapter1",
            None,
            &SanitizeOptions::default(),
            &mut report,
        );

        assert!(
            doc.xhtml
                .contains("<span id=\"widget-1\">Content inside</span>")
        );
    }

    #[test]
    fn test_sanitizer_heading_injection() {
        let input = r#"<p>No headings at all</p>"#;
        let mut report = Report::new();
        let doc = sanitize_html(
            input,
            "01_intro",
            None,
            &SanitizeOptions::default(),
            &mut report,
        );

        assert_eq!(doc.title, "intro");
        assert!(doc.xhtml.contains("<h1>intro</h1>"));
    }

    #[test]
    fn test_sanitizer_void_elements() {
        let temp_dir = tempfile::tempdir().expect("temp dir");
        let png_bytes = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3];
        std::fs::write(temp_dir.path().join("pic.png"), png_bytes).expect("write pic.png");

        let options = SanitizeOptions {
            input_root: Some(temp_dir.path().to_path_buf()),
            ..Default::default()
        };

        let input = r#"<p>Line 1<br>Line 2<hr><img src="pic.png" alt="Pic"></p>"#;
        let mut report = Report::new();
        let doc = sanitize_html(input, "ch", None, &options, &mut report);

        assert!(doc.xhtml.contains("<br />"));
        assert!(doc.xhtml.contains("<hr />"));
        assert!(doc.xhtml.contains("<img alt=\"Pic\" src=\"pic.png\" />"));
    }

    #[test]
    fn test_sanitizer_link_handling() {
        let mut path_map = std::collections::HashMap::new();
        path_map.insert(
            std::path::PathBuf::from("chapter2.html"),
            "text/0002_chapter2.xhtml".to_string(),
        );

        let options = SanitizeOptions {
            path_map: Some(std::sync::Arc::new(path_map)),
            ..Default::default()
        };

        let input = r##"<div>
            <a href="https://example.com">External</a>
            <a href="javascript:alert(1)">Bad JS</a>
            <a href="chapter2.html#section-1">Link to Ch2</a>
            <a href="missing.html">Broken</a>
            <a href="#local-anchor">Local</a>
        </div>"##;

        let mut report = Report::new();
        let doc = sanitize_html(input, "chapter1", None, &options, &mut report);

        // Kept external
        assert!(
            doc.xhtml
                .contains("<a href=\"https://example.com\">External</a>")
        );
        // Kept pure fragment
        assert!(doc.xhtml.contains("<a href=\"#local-anchor\">Local</a>"));
        // Rewritten internal link
        assert!(
            doc.xhtml
                .contains("<a href=\"0002_chapter2.xhtml#section-1\">Link to Ch2</a>")
        );
        // Unwrapped bad scheme
        assert!(!doc.xhtml.contains("javascript"));
        assert!(doc.xhtml.contains("Bad JS"));
        // Unwrapped broken link
        assert!(!doc.xhtml.contains("missing.html"));
        assert!(doc.xhtml.contains("Broken"));

        // Verify warnings
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.kind == WarningKind::DisallowedScheme)
        );
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.kind == WarningKind::BrokenInternalLink)
        );
    }

    #[test]
    fn test_sanitizer_image_handling() {
        let temp_dir = tempfile::tempdir().expect("temp dir");
        let png_bytes = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 10, 20, 30];
        let img_path = temp_dir.path().join("cat.png");
        std::fs::write(&img_path, png_bytes).expect("write cat.png");

        let asset_store =
            std::sync::Arc::new(std::sync::Mutex::new(crate::assets::AssetStore::new()));

        let options = SanitizeOptions {
            input_root: Some(temp_dir.path().to_path_buf()),
            asset_store: Some(std::sync::Arc::clone(&asset_store)),
            ..Default::default()
        };

        let input = r#"<div>
            <img src="cat.png" alt="A cat" />
            <img src="https://example.com/remote.png" alt="Remote" />
            <img src="missing.png" alt="Missing" />
        </div>"#;

        let mut report = Report::new();
        let doc = sanitize_html(input, "chapter1", None, &options, &mut report);

        // cat.png was stored and rewritten to ../images/...
        assert!(doc.xhtml.contains("<img alt=\"A cat\" src=\"../images/"));
        assert!(doc.xhtml.contains(".png\" />"));

        // Remote image replaced with alt text
        assert!(!doc.xhtml.contains("remote.png"));
        assert!(doc.xhtml.contains("Remote"));

        // Missing image replaced with alt text
        assert!(!doc.xhtml.contains("missing.png"));
        assert!(doc.xhtml.contains("Missing"));

        assert_eq!(asset_store.lock().unwrap().len(), 1);
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.kind == WarningKind::DisallowedScheme)
        );
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.kind == WarningKind::MissingAsset)
        );
    }

    #[test]
    fn test_sanitizer_poisoned_mutex_recovery() {
        use std::sync::{Arc, Mutex};

        let temp_dir = tempfile::tempdir().expect("temp dir");
        let png_bytes = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 1];
        let img_path = temp_dir.path().join("cat.png");
        std::fs::write(&img_path, png_bytes).expect("write cat.png");

        let store = Arc::new(Mutex::new(crate::assets::AssetStore::new()));
        let store_clone = Arc::clone(&store);

        // Deliberately poison the mutex by panicking while holding the lock
        let _ = std::panic::catch_unwind(move || {
            let _guard = store_clone.lock().unwrap();
            panic!("force poison");
        });
        assert!(store.is_poisoned());

        // Sanitizing an image document should recover from the poisoned mutex instead of panicking
        let options = SanitizeOptions {
            asset_store: Some(Arc::clone(&store)),
            input_root: Some(temp_dir.path().to_path_buf()),
            ..SanitizeOptions::default()
        };

        let mut report = Report::new();
        let doc = sanitize_html(
            r#"<img src="cat.png" alt="A cat" />"#,
            "ch1",
            None,
            &options,
            &mut report,
        );

        assert!(doc.xhtml.contains("<img alt=\"A cat\" src=\"../images/"));
        assert_eq!(store.lock().unwrap_or_else(|p| p.into_inner()).len(), 1);
    }

    #[test]
    fn test_has_meaningful_content_nested_and_dropped() {
        let mut report = Report::new();
        let options = SanitizeOptions::default();

        // Deeply nested container with meaningful text at the leaf
        let html_nested = "<div><div><div><p><span>Deep content</span></p></div></div></div>";
        let doc_nested = sanitize_html(html_nested, "ch1", None, &options, &mut report);
        assert!(doc_nested.xhtml.contains("Deep content"));

        // Container containing only dropped tags (script, style) should be dropped
        let html_script = "<div><script>alert('ignored');</script></div><p>Visible</p>";
        let doc_script = sanitize_html(html_script, "ch2", None, &options, &mut report);
        assert!(doc_script.xhtml.contains("<p>Visible</p>"));
        assert!(!doc_script.xhtml.contains("<div>"));

        // Container with image (without an asset store, missing image degrades to alt text)
        let html_img = "<div><span><img src=\"test.png\" alt=\"An image\" /></span></div>";
        let doc_img = sanitize_html(html_img, "ch3", None, &options, &mut report);
        assert!(doc_img.xhtml.contains("An image"));
        assert!(doc_img.xhtml.contains("<div><span>An image</span></div>"));
    }

    #[test]
    fn test_sanitize_options_builder() {
        let mut path_map = HashMap::new();
        path_map.insert(PathBuf::from("intro.html"), "text/0001_intro.xhtml".into());

        let store = crate::assets::AssetStore::new();

        let opts = SanitizeOptions::builder()
            .language("fr")
            .max_dom_depth(128)
            .is_rtl(true)
            .path_map(path_map)
            .asset_store(store)
            .input_root("/tmp")
            .max_image_size(1024)
            .build();

        assert_eq!(opts.language, "fr");
        assert_eq!(opts.max_dom_depth, 128);
        assert!(opts.is_rtl);
        assert_eq!(opts.max_image_size, 1024);
        assert_eq!(opts.input_root, Some(PathBuf::from("/tmp")));
        assert!(opts.path_map.is_some());
        assert!(opts.asset_store.is_some());

        // Test mutating options directly using convenience setters
        let mut direct_opts = SanitizeOptions::default();
        let mut map2 = HashMap::new();
        map2.insert(PathBuf::from("a.html"), "text/a.xhtml".into());
        direct_opts.set_path_map(map2);
        direct_opts.set_asset_store(crate::assets::AssetStore::new());
        assert!(direct_opts.path_map.is_some());
        assert!(direct_opts.asset_store.is_some());
    }

    #[test]
    fn test_xml_escaping_helpers() {
        assert_eq!(
            escape_xml_text("Hello & <World> \"quotes\""),
            "Hello &amp; &lt;World&gt; \"quotes\""
        );
        assert_eq!(
            escape_xml_attr("val & <\"test\"> 'single'"),
            "val &amp; &lt;&quot;test&quot;&gt; &apos;single&apos;"
        );
        assert_eq!(escape_xml_text("Illegal \x00\x08 text"), "Illegal  text");
        assert_eq!(escape_xml_attr("Illegal \x00\x08 attr"), "Illegal  attr");
    }
}
