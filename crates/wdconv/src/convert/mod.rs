//! Document format conversion traits, types, and registry.

pub mod html;

use std::collections::HashMap;
use std::sync::Arc;

use crate::error::Error;
use crate::model::{EmbeddedAsset, SourceFile};
use crate::report::Report;

/// Intermediate converted document representation.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConvertedDoc {
    /// HTML5 document content to be processed by the shared XHTML sanitizer.
    pub html: String,
    /// Optional title derived during format conversion (e.g. from front matter).
    pub title_hint: Option<String>,
    /// Embedded assets (e.g. images extracted from archives).
    pub embedded_assets: Vec<EmbeddedAsset>,
}

impl ConvertedDoc {
    /// Creates a new `ConvertedDoc` with raw HTML content.
    #[must_use]
    pub fn new(html: impl Into<String>) -> Self {
        Self {
            html: html.into(),
            title_hint: None,
            embedded_assets: Vec::new(),
        }
    }
}

/// Context passed to converters to allow recording warnings and diagnostic info.
pub struct Context<'a> {
    /// Reference to the diagnostic report being constructed.
    pub report: &'a mut Report,
}

impl<'a> Context<'a> {
    /// Creates a new converter context wrapping a report.
    pub fn new(report: &'a mut Report) -> Self {
        Self { report }
    }
}

/// Trait implemented by input document format converters.
#[allow(dead_code)]
pub(crate) trait FormatConverter: Send + Sync {
    /// Unique name of this format converter.
    fn name(&self) -> &'static str;

    /// Lowercase file extensions supported by this converter (without leading dots).
    fn extensions(&self) -> &'static [&'static str];

    /// Converts a source file to an intermediate HTML document.
    fn to_html(&self, src: &SourceFile, ctx: &mut Context) -> Result<ConvertedDoc, Error>;
}

/// Registry mapping lowercase file extensions to format converters.
#[allow(dead_code)]
pub(crate) struct ConverterRegistry {
    converters: HashMap<String, Arc<dyn FormatConverter>>,
}

#[allow(dead_code)]
impl ConverterRegistry {
    /// Creates a new registry with default built-in converters (HTML).
    pub fn with_defaults() -> Self {
        let mut registry = Self {
            converters: HashMap::new(),
        };
        registry.register(Arc::new(html::HtmlConverter::new()));
        registry
    }

    /// Registers a new format converter for its declared extensions.
    pub fn register(&mut self, converter: Arc<dyn FormatConverter>) {
        for ext in converter.extensions() {
            self.converters
                .insert(ext.to_lowercase(), Arc::clone(&converter));
        }
    }

    /// Looks up a converter for the given file extension.
    pub fn get(&self, ext: &str) -> Option<&dyn FormatConverter> {
        self.converters.get(&ext.to_lowercase()).map(|c| c.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    #[test]
    fn test_converter_registry_and_html_decoding() {
        let registry = ConverterRegistry::with_defaults();
        let converter = registry.get("html").expect("html converter registered");
        assert_eq!(converter.name(), "html");

        let latin1_bytes = b"<html><head><meta charset=\"iso-8859-1\"><title>Caf\xE9</title></head><body><p>Caf\xE9 au lait</p></body></html>";
        let temp_dir = tempfile::tempdir().unwrap();
        let file_path = temp_dir.path().join("cafe.html");
        fs::write(&file_path, latin1_bytes).unwrap();

        let src = SourceFile::new(&file_path, PathBuf::from("cafe.html"), "html");

        let mut report = Report::new();
        let mut ctx = Context::new(&mut report);
        let converted = converter
            .to_html(&src, &mut ctx)
            .expect("conversion succeeds");

        assert!(converted.html.contains("Café"));
    }
}
