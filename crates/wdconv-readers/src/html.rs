//! HTML reader. Uses html5ever (via `scraper`), so any input is parsed the way a browser would.
//!
//! Memory: this reader is *tree-bound* — the DOM and the produced event vector are O(chapter).
//! That is the documented exception to the streaming invariant (I-3 exception #1); chapters are
//! processed one at a time and `Limits::max_file_bytes` bounds the input.

use crate::common::{ReadCtx, resolve_image, resolve_link};
use bumpalo::Bump;
use scraper::{Html, Node};
use wdconv_ir::*;

#[derive(Clone, Copy, PartialEq)]
enum Wrap {
    /// Loose text becomes a Paragraph.
    Block,
    /// Loose text becomes Plain (list items, cells).
    Plain,
    /// Inline context: nothing to wrap, block elements are flattened.
    Inline,
    /// Preformatted: text is kept verbatim.
    Pre,
}

struct Frame {
    emit: Option<TagKind>,
    wrap: Wrap,
}

struct St<'a, 'c> {
    arena: &'a Bump,
    ctx: &'c ReadCtx<'c>,
    out: Vec<Event<'a>>,
    frames: Vec<Frame>,
    /// Implicit wrapper (kind, owning frame depth). Only the owning frame may close it.
    implicit: Option<(TagKind, usize)>,
}

fn is_skipped(n: &str) -> bool {
    matches!(
        n,
        "script"
            | "style"
            | "template"
            | "iframe"
            | "object"
            | "embed"
            | "noscript"
            | "head"
            | "title"
            | "meta"
            | "link"
            | "svg"
            | "audio"
            | "video"
            | "canvas"
            | "form"
            | "button"
            | "select"
            | "textarea"
            | "input"
            | "rp"
    )
}

impl<'a, 'c> St<'a, 'c> {
    fn wrap(&self) -> Wrap {
        self.frames.last().map(|f| f.wrap).unwrap_or(Wrap::Block)
    }
    /// Close the implicit wrapper if it belongs to the current top frame.
    fn close_implicit(&mut self) {
        if let Some((k, depth)) = self.implicit {
            if depth == self.frames.len() {
                self.implicit = None;
                self.out.push(Event::End(k));
            }
        }
    }
    fn ensure_implicit(&mut self) {
        if self.implicit.is_none() {
            match self.wrap() {
                Wrap::Block => {
                    self.out.push(Event::Start(Tag::Paragraph));
                    self.implicit = Some((TagKind::Paragraph, self.frames.len()));
                }
                Wrap::Plain => {
                    self.out.push(Event::Start(Tag::Plain));
                    self.implicit = Some((TagKind::Plain, self.frames.len()));
                }
                _ => {}
            }
        }
    }
    fn attr(&self, el: &scraper::node::Element) -> Attr<'a> {
        let classes: Vec<&str> = el.classes().collect();
        make_attr(self.arena, el.id().unwrap_or(""), &classes, &[])
    }
    fn text(&mut self, raw: &str) {
        if self.wrap() == Wrap::Pre {
            let s = self.arena.alloc_str(raw);
            self.out.push(Event::Atom(Atom::Text(s)));
            return;
        }
        let mut collapsed = String::with_capacity(raw.len());
        let mut prev_ws = false;
        for c in raw.chars() {
            if c.is_ascii_whitespace() {
                if !prev_ws {
                    collapsed.push(' ');
                }
                prev_ws = true;
            } else {
                collapsed.push(c);
                prev_ws = false;
            }
        }
        let loose = matches!(self.wrap(), Wrap::Block | Wrap::Plain);
        if loose && self.implicit.is_none() {
            let t = collapsed.trim_start();
            if t.is_empty() {
                return;
            }
            self.ensure_implicit();
            let s = self.arena.alloc_str(t);
            self.out.push(Event::Atom(Atom::Text(s)));
        } else if !collapsed.is_empty() {
            let s = self.arena.alloc_str(&collapsed);
            self.out.push(Event::Atom(Atom::Text(s)));
        }
    }
    fn open_block(&mut self, tag: Tag<'a>, wrap: Wrap) {
        self.close_implicit();
        let k = tag.kind();
        self.out.push(Event::Start(tag));
        self.frames.push(Frame {
            emit: Some(k),
            wrap,
        });
    }
    fn open_inline(&mut self, tag: Tag<'a>) {
        self.ensure_implicit();
        let k = tag.kind();
        self.out.push(Event::Start(tag));
        self.frames.push(Frame {
            emit: Some(k),
            wrap: Wrap::Inline,
        });
    }
    fn transparent(&mut self, wrap: Wrap) {
        self.frames.push(Frame { emit: None, wrap });
    }
}

fn first_row_columns(node: scraper::ElementRef<'_>) -> usize {
    for d in node.descendants() {
        if let Some(el) = scraper::ElementRef::wrap(d) {
            if el.value().name() == "tr" {
                return el
                    .children()
                    .filter_map(scraper::ElementRef::wrap)
                    .filter(|c| matches!(c.value().name(), "td" | "th"))
                    .map(|c| {
                        c.value()
                            .attr("colspan")
                            .and_then(|v| v.trim().parse::<usize>().ok())
                            .unwrap_or(1)
                            .clamp(1, 1000)
                    })
                    .sum();
            }
        }
    }
    0
}

fn num(el: &scraper::node::Element, name: &str) -> u32 {
    el.attr(name)
        .and_then(|v| v.trim().parse::<u32>().ok())
        .unwrap_or(1)
        .clamp(1, 1000)
}

/// Linear pre-scan: does the tag nesting (ignoring void and optional-close elements) exceed
/// `limit`? html5ever is quadratic in the depth of some constructs, so hostile input must be
/// rejected *before* parsing (S-16). This over-approximates nothing a real document needs.
fn nesting_exceeds(src: &str, limit: usize) -> bool {
    const IGNORE: &[&str] = &[
        "p", "li", "td", "th", "tr", "dt", "dd", "thead", "tbody", "tfoot", "option", "colgroup",
        "br", "hr", "img", "meta", "link", "input", "area", "base", "col", "embed", "source",
        "track", "wbr", "html", "head", "body",
    ];
    let b = src.as_bytes();
    let (mut depth, mut i) = (0usize, 0usize);
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        let closing = b.get(i + 1) == Some(&b'/');
        let start = i + 1 + closing as usize;
        let mut j = start;
        while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'-') {
            j += 1;
        }
        if j > start {
            let name = src[start..j].to_ascii_lowercase();
            if !IGNORE.contains(&name.as_str()) {
                if closing {
                    depth = depth.saturating_sub(1);
                } else {
                    // self-closing `<x/>` does not nest
                    let mut k = j;
                    while k < b.len() && b[k] != b'>' {
                        k += 1;
                    }
                    if !(k > 0 && k <= b.len() && b.get(k.wrapping_sub(1)) == Some(&b'/')) {
                        depth += 1;
                        if depth > limit {
                            return true;
                        }
                    }
                }
            }
        }
        i = j.max(i + 1);
    }
    false
}

pub fn read_html<'a>(arena: &'a Bump, src: &'a str, ctx: &'a ReadCtx<'a>) -> ReadOutput<'a> {
    read_html_with_resolver(arena, src, ctx, &|_, _| None)
}

pub(crate) fn read_html_with_resolver<'a>(
    arena: &'a Bump,
    src: &str,
    ctx: &'a ReadCtx<'a>,
    img_resolver: &dyn Fn(&ReadCtx<'_>, &str) -> Option<String>,
) -> ReadOutput<'a> {
    if nesting_exceeds(src, ctx.limits.max_nesting.saturating_mul(4)) {
        let e = StreamError::new(format!(
            "{}: markup nesting deeper than {} (rejected before parsing)",
            ctx.source,
            ctx.limits.max_nesting * 4
        ));
        return ReadOutput {
            meta: ChapterMeta::default(),
            events: Box::new(std::iter::once(Err(e))),
        };
    }
    let html = Html::parse_document(src);
    let mut meta = ChapterMeta::default();
    if let Ok(sel) = scraper::Selector::parse("html") {
        if let Some(h) = html.select(&sel).next() {
            meta.language = h
                .value()
                .attr("lang")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
    }
    // Title priority (matches the shipped tool): first non-empty <h1>, then <h2>, then <title>.
    for css in ["body h1", "body h2", "title"] {
        if let Ok(sel) = scraper::Selector::parse(css) {
            let found = html
                .select(&sel)
                .map(|e| {
                    e.text()
                        .collect::<String>()
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .find(|t| !t.is_empty());
            if found.is_some() {
                meta.title = found;
                break;
            }
        }
    }
    let mut st = St {
        arena,
        ctx,
        out: Vec::new(),
        frames: vec![Frame {
            emit: None,
            wrap: Wrap::Block,
        }],
        implicit: None,
    };
    let mut err: Option<StreamError> = None;

    let root = html.tree.root();
    let root_id = root.id();
    let mut node = root;
    let mut entering = true;
    loop {
        let mut descend = true;
        if entering {
            match node.value() {
                Node::Text(t) => st.text(t),
                Node::Element(el) => {
                    if st.frames.len() >= ctx.limits.max_nesting {
                        err = Some(StreamError::new(format!(
                            "{}: nesting deeper than {}",
                            ctx.source, ctx.limits.max_nesting
                        )));
                        break;
                    }
                    descend = open_element(&mut st, el, node, img_resolver);
                }
                _ => {}
            }
            if descend {
                if let Some(c) = node.first_child() {
                    node = c;
                    continue;
                }
            }
        }
        if let Node::Element(_) = node.value() {
            st.close_implicit();
            if let Some(f) = st.frames.pop() {
                if let Some(k) = f.emit {
                    st.out.push(Event::End(k));
                }
            }
        }
        if node.id() == root_id {
            break;
        }
        if let Some(s) = node.next_sibling() {
            node = s;
            entering = true;
        } else if let Some(p) = node.parent() {
            node = p;
            entering = false;
        } else {
            break;
        }
    }
    st.close_implicit();

    let events = st.out;
    let it: EventStream<'a> = match err {
        Some(e) => Box::new(std::iter::once(Err(e))),
        None => Box::new(events.into_iter().map(Ok)),
    };
    ReadOutput { meta, events: it }
}

/// Returns whether to descend into the children.
fn open_element<'a, 'c>(
    st: &mut St<'a, 'c>,
    el: &scraper::node::Element,
    node: ego_tree::NodeRef<'_, Node>,
    img_resolver: &dyn Fn(&ReadCtx<'_>, &str) -> Option<String>,
) -> bool {
    let name = el.name();
    if is_skipped(name) {
        st.transparent(Wrap::Inline);
        return false;
    }
    let flat = matches!(st.wrap(), Wrap::Inline | Wrap::Pre);
    let a = st.arena;
    match name {
        "p" if !flat => st.open_block(Tag::Paragraph, Wrap::Inline),
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if !flat => {
            let level = name.as_bytes()[1] - b'0';
            let attr = st.attr(el);
            st.open_block(Tag::Heading { level, attr }, Wrap::Inline)
        }
        "blockquote" if !flat => st.open_block(Tag::BlockQuote, Wrap::Block),
        "pre" if !flat => {
            let mut lang = "";
            if let Some(er) = scraper::ElementRef::wrap(node) {
                for c in er.children().filter_map(scraper::ElementRef::wrap) {
                    if c.value().name() == "code" {
                        for cl in c.value().classes() {
                            if let Some(l) = cl.strip_prefix("language-") {
                                lang = a.alloc_str(l);
                            }
                        }
                    }
                }
            }
            st.open_block(Tag::CodeBlock { lang, attr: None }, Wrap::Pre)
        }
        "ul" if !flat => st.open_block(Tag::List { start: None }, Wrap::Block),
        "ol" if !flat => {
            let start = el
                .attr("start")
                .and_then(|v| v.trim().parse::<u32>().ok())
                .unwrap_or(1);
            st.open_block(Tag::List { start: Some(start) }, Wrap::Block)
        }
        "li" if !flat => st.open_block(Tag::ListItem { checked: None }, Wrap::Plain),
        "dl" if !flat => st.open_block(Tag::DefinitionList, Wrap::Block),
        "dt" if !flat => st.open_block(Tag::DefinitionTerm, Wrap::Plain),
        "dd" if !flat => st.open_block(Tag::DefinitionDef, Wrap::Plain),
        "table" if !flat => {
            let n = scraper::ElementRef::wrap(node)
                .map(first_row_columns)
                .unwrap_or(0);
            let aligns = a.alloc_slice_copy(&vec![Align::Default; n]);
            st.open_block(Tag::Table { aligns, attr: None }, Wrap::Block)
        }
        "thead" if !flat => st.open_block(Tag::TableHead, Wrap::Block),
        "tbody" if !flat => st.open_block(Tag::TableBody, Wrap::Block),
        "tfoot" if !flat => st.open_block(Tag::TableFoot, Wrap::Block),
        "tr" if !flat => st.open_block(Tag::TableRow, Wrap::Block),
        "td" | "th" if !flat => {
            let align = match el.attr("align").map(str::to_ascii_lowercase).as_deref() {
                Some("left") => Align::Left,
                Some("center") => Align::Center,
                Some("right") => Align::Right,
                _ => Align::Default,
            };
            st.open_block(
                Tag::TableCell {
                    align,
                    colspan: num(el, "colspan"),
                    rowspan: num(el, "rowspan"),
                    header: name == "th",
                },
                Wrap::Plain,
            )
        }
        "caption" | "figcaption" if !flat => st.open_block(Tag::Caption, Wrap::Plain),
        "figure" if !flat => {
            let attr = st.attr(el);
            st.open_block(Tag::Figure { attr }, Wrap::Block)
        }
        "div" | "section" | "article" | "aside" | "main" | "header" | "footer" | "nav" if !flat => {
            let attr = st.attr(el);
            st.open_block(Tag::Div { attr }, Wrap::Block)
        }
        "hr" => {
            st.close_implicit();
            st.out.push(Event::Atom(Atom::Rule));
            st.transparent(Wrap::Inline);
            return false;
        }
        "br" => {
            st.ensure_implicit();
            st.out.push(Event::Atom(Atom::HardBreak));
            st.transparent(Wrap::Inline);
            return false;
        }
        "img" => {
            st.ensure_implicit();
            let raw_src = el.attr("src").unwrap_or("");
            let url = match img_resolver(st.ctx, raw_src) {
                Some(resolved) => a.alloc_str(&resolved),
                None => resolve_image(a, st.ctx, raw_src),
            };
            let alt = a.alloc_str(el.attr("alt").unwrap_or(""));
            let title = a.alloc_str(el.attr("title").unwrap_or(""));
            st.out.push(Event::Start(Tag::Image {
                url,
                title,
                attr: None,
            }));
            if !alt.is_empty() {
                st.out.push(Event::Atom(Atom::Text(alt)));
            }
            st.out.push(Event::End(TagKind::Image));
            st.transparent(Wrap::Inline);
            return false;
        }
        "code" | "kbd" | "samp" | "tt" if st.wrap() != Wrap::Pre => {
            st.ensure_implicit();
            let text: String = scraper::ElementRef::wrap(node)
                .map(|e| e.text().collect())
                .unwrap_or_default();
            let t = a.alloc_str(&text);
            st.out.push(Event::Atom(Atom::Code {
                text: t,
                attr: None,
            }));
            st.transparent(Wrap::Inline);
            return false;
        }
        "a" => {
            let url = resolve_link(a, st.ctx, el.attr("href").unwrap_or(""));
            if url.is_empty() {
                st.transparent(st.wrap());
            } else {
                let title = a.alloc_str(el.attr("title").unwrap_or(""));
                st.open_inline(Tag::Link {
                    url,
                    title,
                    attr: None,
                });
            }
        }
        "em" | "i" | "cite" | "dfn" => st.open_inline(Tag::Emphasis),
        "strong" | "b" => st.open_inline(Tag::Strong),
        "del" | "s" | "strike" => st.open_inline(Tag::Strikethrough),
        "sup" => st.open_inline(Tag::Superscript),
        "sub" => st.open_inline(Tag::Subscript),
        "u" | "ins" => st.open_inline(Tag::Underline),
        "q" => st.open_inline(Tag::Quoted(QuoteKind::Double)),
        "ruby" => st.open_inline(Tag::Ruby),
        "rt" => st.open_inline(Tag::RubyText),
        "span" => {
            let attr = st.attr(el);
            st.open_inline(Tag::Span { attr })
        }
        // html, body, unknown or flattened elements: children are processed, no tag emitted.
        _ => {
            let w = if st.wrap() == Wrap::Pre {
                Wrap::Pre
            } else if flat {
                Wrap::Inline
            } else {
                st.wrap()
            };
            st.transparent(w)
        }
    }
    true
}
