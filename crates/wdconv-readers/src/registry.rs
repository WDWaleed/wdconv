use crate::common::ReadCtx;
use bumpalo::Bump;
use std::path::Path;
use wdconv_ir::ReadOutput;

/// Pure function contract: source text -> fallible IR event stream.
///
/// A reader does not discover files or write anything. It parses source text into an event stream,
/// resolving images through the shared [`wdconv_assets::AssetStore`] and reporting diagnostics.
pub trait Reader: Send + Sync + std::fmt::Debug {
    /// Format identifier (e.g. "markdown", "html").
    fn id(&self) -> &'static str;

    /// File extensions (without leading dot, lowercase) associated with this format.
    fn extensions(&self) -> &'static [&'static str];

    /// Content sniffing predicate. Returns `true` if `sample` looks like this format.
    fn sniff(&self, _sample: &[u8]) -> bool {
        false
    }

    /// Read source text into a fallible IR event stream.
    fn read<'a>(&self, arena: &'a Bump, src: &'a str, ctx: &'a ReadCtx<'a>) -> ReadOutput<'a>;
}

/// Reader for CommonMark and GitHub Flavored Markdown documents.
#[derive(Debug, Default, Clone, Copy)]
pub struct MarkdownReader;

impl Reader for MarkdownReader {
    fn id(&self) -> &'static str {
        "markdown"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["md", "markdown", "mdown", "mkdn"]
    }

    fn sniff(&self, sample: &[u8]) -> bool {
        let s = match std::str::from_utf8(sample) {
            Ok(s) => s.trim_start(),
            Err(_) => return false,
        };
        s.starts_with("---")
            || s.starts_with("# ")
            || s.starts_with("## ")
            || s.starts_with("### ")
            || s.starts_with("* ")
            || s.starts_with("- ")
            || s.starts_with("> ")
    }

    fn read<'a>(&self, arena: &'a Bump, src: &'a str, ctx: &'a ReadCtx<'a>) -> ReadOutput<'a> {
        crate::markdown::read_markdown(arena, src, ctx)
    }
}

/// Reader for HTML / XHTML documents using html5ever.
#[derive(Debug, Default, Clone, Copy)]
pub struct HtmlReader;

impl Reader for HtmlReader {
    fn id(&self) -> &'static str {
        "html"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["html", "htm", "xhtml"]
    }

    fn sniff(&self, sample: &[u8]) -> bool {
        let s = match std::str::from_utf8(sample) {
            Ok(s) => s.trim_start(),
            Err(_) => return false,
        };
        let lower = s.chars().take(256).collect::<String>().to_ascii_lowercase();
        lower.starts_with("<!doctype html")
            || lower.starts_with("<html")
            || lower.starts_with("<head")
            || lower.starts_with("<body")
            || lower.starts_with("<?xml")
            || lower.starts_with("<p>")
            || lower.starts_with("<div>")
    }

    fn read<'a>(&self, arena: &'a Bump, src: &'a str, ctx: &'a ReadCtx<'a>) -> ReadOutput<'a> {
        crate::html::read_html(arena, src, ctx)
    }
}

/// Reader for read-only Typst markup documents using `typst-syntax`.
#[derive(Debug, Default, Clone, Copy)]
pub struct TypstReader;

impl Reader for TypstReader {
    fn id(&self) -> &'static str {
        "typst"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["typ", "typst"]
    }

    fn read<'a>(&self, arena: &'a Bump, src: &'a str, ctx: &'a ReadCtx<'a>) -> ReadOutput<'a> {
        crate::typst::read_typst(arena, src, ctx)
    }
}

/// Reader for AsciiDoc documents (`.adoc`, `.asciidoc`, `.asc`).
#[derive(Debug, Default, Clone, Copy)]
pub struct AsciiDocReader;

impl Reader for AsciiDocReader {
    fn id(&self) -> &'static str {
        "asciidoc"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["adoc", "asciidoc", "asc"]
    }

    fn read<'a>(&self, arena: &'a Bump, src: &'a str, ctx: &'a ReadCtx<'a>) -> ReadOutput<'a> {
        crate::asciidoc::read_asciidoc(arena, src, ctx)
    }
}

/// Reader for Jupyter Notebook (`.ipynb`, nbformat v4) documents.
#[derive(Debug, Default, Clone, Copy)]
pub struct IpynbReader;

impl Reader for IpynbReader {
    fn id(&self) -> &'static str {
        "ipynb"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["ipynb"]
    }

    fn sniff(&self, sample: &[u8]) -> bool {
        let s = match std::str::from_utf8(sample) {
            Ok(s) => s.trim_start(),
            Err(_) => return false,
        };
        s.starts_with('{') && s.contains("\"cells\"") && s.contains("\"nbformat\"")
    }

    fn read<'a>(&self, arena: &'a Bump, src: &'a str, ctx: &'a ReadCtx<'a>) -> ReadOutput<'a> {
        crate::ipynb::read_ipynb(arena, src, ctx)
    }
}

/// Registry of readers supporting format lookup by explicit id, file extension, or content sniffing.
pub struct ReaderRegistry {
    readers: Vec<Box<dyn Reader>>,
}

impl Default for ReaderRegistry {
    fn default() -> Self {
        Self::with_defaults()
    }
}

impl ReaderRegistry {
    /// Create an empty registry.
    pub fn new() -> Self {
        Self {
            readers: Vec::new(),
        }
    }

    /// Create a registry pre-populated with standard Markdown, HTML, Typst, AsciiDoc, and Jupyter readers.
    pub fn with_defaults() -> Self {
        let mut reg = Self::new();
        reg.register(Box::new(MarkdownReader));
        reg.register(Box::new(HtmlReader));
        reg.register(Box::new(TypstReader));
        reg.register(Box::new(AsciiDocReader));
        reg.register(Box::new(IpynbReader));
        reg
    }

    /// Register a reader.
    pub fn register(&mut self, reader: Box<dyn Reader>) {
        self.readers.push(reader);
    }

    /// Find a reader by explicit format ID or known extension alias.
    pub fn get_by_id(&self, id: &str) -> Option<&dyn Reader> {
        let id_clean = id.trim().to_ascii_lowercase();
        self.readers
            .iter()
            .find(|r| {
                r.id().eq_ignore_ascii_case(&id_clean)
                    || r.extensions()
                        .iter()
                        .any(|ext| ext.eq_ignore_ascii_case(&id_clean))
            })
            .map(|b| &**b)
    }

    /// Resolve a reader: explicit format flag first, file extension second, content sniffing third.
    pub fn resolve(
        &self,
        explicit: Option<&str>,
        path: &Path,
        sample: &[u8],
    ) -> Option<&dyn Reader> {
        // 1. Explicit format flag takes precedence
        if let Some(explicit) = explicit {
            if let Some(reader) = self.get_by_id(explicit) {
                return Some(reader);
            }
        }

        // 2. File extension second
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            let ext_lower = ext.to_ascii_lowercase();
            if let Some(reader) = self.readers.iter().find(|r| {
                r.extensions()
                    .iter()
                    .any(|e| e.eq_ignore_ascii_case(&ext_lower))
            }) {
                return Some(&**reader);
            }
        }

        // 3. Content sniffing third
        if !sample.is_empty() {
            if let Some(reader) = self.readers.iter().find(|r| r.sniff(sample)) {
                return Some(&**reader);
            }
        }

        None
    }

    /// Supported reader IDs.
    pub fn supported_ids(&self) -> Vec<&'static str> {
        self.readers.iter().map(|r| r.id()).collect()
    }
}
