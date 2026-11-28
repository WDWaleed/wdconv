use crate::docx::{DocxOptions, write_docx};
use crate::epub::{EpubOptions, write_epub};
use crate::html::{HtmlOptions, write_single_html};
use crate::latex::{LatexOptions, write_latex};
use crate::markdown::{MarkdownOptions, write_markdown};
use crate::provider::{BookPlan, ChapterProvider, WriteSeek, WriteSummary};
use crate::typst::{TypstOptions, write_typst};
use std::path::Path;
use wdconv_assets::AssetStore;
use wdconv_core::{Error, Report, Result};

/// Pure function contract: book IR -> output package / markup.
///
/// A writer:
/// * pulls chapters one at a time from a [`ChapterProvider`] (keeping peak memory O(largest chapter)),
/// * writes into a caller-supplied sink (`&mut dyn WriteSeek`),
/// * never touches the filesystem directly,
/// * is deterministic: same input + options => byte-identical output.
pub trait Writer: Send + Sync + std::fmt::Debug {
    /// Format identifier (e.g. "epub", "typst").
    fn id(&self) -> &'static str;

    /// File extensions associated with this format (without leading dot).
    fn extensions(&self) -> &'static [&'static str];

    /// Write the book to the sink.
    fn write(
        &self,
        provider: &dyn ChapterProvider,
        plan: &BookPlan,
        assets: &AssetStore,
        report: &Report,
        sink: &mut dyn WriteSeek,
    ) -> Result<WriteSummary>;
}

/// Writer for EPUB 3.3 publications.
#[derive(Debug, Default, Clone)]
pub struct EpubWriter {
    pub options: EpubOptions,
}

impl EpubWriter {
    pub fn new(options: EpubOptions) -> Self {
        Self { options }
    }
}

impl Writer for EpubWriter {
    fn id(&self) -> &'static str {
        "epub"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["epub", "epub3"]
    }

    fn write(
        &self,
        provider: &dyn ChapterProvider,
        plan: &BookPlan,
        assets: &AssetStore,
        report: &Report,
        sink: &mut dyn WriteSeek,
    ) -> Result<WriteSummary> {
        write_epub(provider, plan, assets, &self.options, report, sink)
    }
}

/// Writer for Typst document source markup.
#[derive(Debug, Default, Clone)]
pub struct TypstWriter {
    pub options: TypstOptions,
}

impl TypstWriter {
    pub fn new(options: TypstOptions) -> Self {
        Self { options }
    }
}

impl Writer for TypstWriter {
    fn id(&self) -> &'static str {
        "typst"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["typ", "typst"]
    }

    fn write(
        &self,
        provider: &dyn ChapterProvider,
        plan: &BookPlan,
        assets: &AssetStore,
        report: &Report,
        sink: &mut dyn WriteSeek,
    ) -> Result<WriteSummary> {
        write_typst(provider, plan, assets, &self.options, report, sink)
    }
}

/// Writer for single-page standalone HTML document.
#[derive(Debug, Default, Clone)]
pub struct SingleHtmlWriter {
    pub options: HtmlOptions,
}

impl SingleHtmlWriter {
    pub fn new(options: HtmlOptions) -> Self {
        Self { options }
    }
}

impl Writer for SingleHtmlWriter {
    fn id(&self) -> &'static str {
        "single-html"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["html", "htm"]
    }

    fn write(
        &self,
        provider: &dyn ChapterProvider,
        plan: &BookPlan,
        assets: &AssetStore,
        report: &Report,
        sink: &mut dyn WriteSeek,
    ) -> Result<WriteSummary> {
        write_single_html(provider, plan, assets, &self.options, report, sink)
    }
}

/// Writer for chunked multi-page HTML docsite.
#[derive(Debug, Default, Clone)]
pub struct DocsiteWriter {
    pub options: HtmlOptions,
}

impl DocsiteWriter {
    pub fn new(options: HtmlOptions) -> Self {
        Self { options }
    }
}

impl Writer for DocsiteWriter {
    fn id(&self) -> &'static str {
        "docsite"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["docsite", "site"]
    }

    fn write(
        &self,
        _provider: &dyn ChapterProvider,
        _plan: &BookPlan,
        _assets: &AssetStore,
        _report: &Report,
        _sink: &mut dyn WriteSeek,
    ) -> Result<WriteSummary> {
        Err(Error::Write(
            "docsite format writes to a directory; use write_docsite() or the pipeline facade"
                .into(),
        ))
    }
}

/// Writer for Canonical Markdown output.
#[derive(Debug, Default, Clone)]
pub struct MarkdownWriter {
    pub options: MarkdownOptions,
}

impl MarkdownWriter {
    pub fn new(options: MarkdownOptions) -> Self {
        Self { options }
    }
}

impl Writer for MarkdownWriter {
    fn id(&self) -> &'static str {
        "markdown"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["md", "markdown"]
    }

    fn write(
        &self,
        provider: &dyn ChapterProvider,
        plan: &BookPlan,
        assets: &AssetStore,
        report: &Report,
        sink: &mut dyn WriteSeek,
    ) -> Result<WriteSummary> {
        write_markdown(provider, plan, assets, &self.options, report, sink)
    }
}

/// Writer for ECMA-376 `.docx` documents.
#[derive(Debug, Default, Clone)]
pub struct DocxWriter {
    pub options: DocxOptions,
}

impl DocxWriter {
    pub fn new(options: DocxOptions) -> Self {
        Self { options }
    }
}

impl Writer for DocxWriter {
    fn id(&self) -> &'static str {
        "docx"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["docx"]
    }

    fn write(
        &self,
        provider: &dyn ChapterProvider,
        plan: &BookPlan,
        assets: &AssetStore,
        report: &Report,
        sink: &mut dyn WriteSeek,
    ) -> Result<WriteSummary> {
        write_docx(provider, plan, assets, &self.options, report, sink)
    }
}

/// Writer for LaTeX (`.tex`) documents.
#[derive(Debug, Default, Clone)]
pub struct LatexWriter {
    pub options: LatexOptions,
}

impl LatexWriter {
    pub fn new(options: LatexOptions) -> Self {
        Self { options }
    }
}

impl Writer for LatexWriter {
    fn id(&self) -> &'static str {
        "latex"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["tex", "latex"]
    }

    fn write(
        &self,
        provider: &dyn ChapterProvider,
        plan: &BookPlan,
        assets: &AssetStore,
        report: &Report,
        sink: &mut dyn WriteSeek,
    ) -> Result<WriteSummary> {
        write_latex(provider, plan, assets, &self.options, report, sink)
    }
}

/// Registry of writers supporting resolution by explicit format string or output file extension.
pub struct WriterRegistry {
    writers: Vec<Box<dyn Writer>>,
}

impl Default for WriterRegistry {
    fn default() -> Self {
        Self::with_defaults()
    }
}

impl WriterRegistry {
    /// Create an empty registry.
    pub fn new() -> Self {
        Self {
            writers: Vec::new(),
        }
    }

    /// Create a registry pre-populated with default writers (Epub, Typst, SingleHtml, Docsite, Markdown).
    pub fn with_defaults() -> Self {
        let mut reg = Self::new();
        reg.register(Box::new(EpubWriter::default()));
        reg.register(Box::new(TypstWriter::default()));
        reg.register(Box::new(SingleHtmlWriter::default()));
        reg.register(Box::new(DocsiteWriter::default()));
        reg.register(Box::new(MarkdownWriter::default()));
        reg.register(Box::new(DocxWriter::default()));
        reg.register(Box::new(LatexWriter::default()));
        reg
    }

    /// Register a writer.
    pub fn register(&mut self, writer: Box<dyn Writer>) {
        self.writers.push(writer);
    }

    /// Find a writer by explicit format ID or extension alias.
    pub fn get_by_id(&self, id: &str) -> Option<&dyn Writer> {
        let id_clean = id.trim().to_ascii_lowercase();
        self.writers
            .iter()
            .find(|w| {
                w.id().eq_ignore_ascii_case(&id_clean)
                    || w.extensions()
                        .iter()
                        .any(|ext| ext.eq_ignore_ascii_case(&id_clean))
            })
            .map(|b| &**b)
    }

    /// List supported writer IDs.
    pub fn supported_ids(&self) -> Vec<&'static str> {
        self.writers.iter().map(|w| w.id()).collect()
    }

    /// Resolve writer: explicit format flag first, file extension second, error naming choices third.
    pub fn resolve(&self, explicit: Option<&str>, output: &Path) -> Result<&dyn Writer> {
        let supported = self.supported_ids().join(", ");
        if let Some(explicit) = explicit {
            return self.get_by_id(explicit).ok_or_else(|| {
                Error::Config(format!(
                    "unknown output format `{explicit}` (supported: {supported})"
                ))
            });
        }

        match output.extension().and_then(|e| e.to_str()) {
            Some(ext) => {
                let ext_clean = ext.to_ascii_lowercase();
                self.writers
                    .iter()
                    .find(|w| {
                        w.extensions()
                            .iter()
                            .any(|e| e.eq_ignore_ascii_case(&ext_clean))
                    })
                    .map(|b| &**b)
                    .ok_or_else(|| {
                        Error::Config(format!(
                            "cannot infer format from `.{ext}`; pass --to {}",
                            self.supported_ids().join("|")
                        ))
                    })
            }
            None => Err(Error::Config(format!(
                "output has no extension; pass --to {}",
                self.supported_ids().join("|")
            ))),
        }
    }
}
