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
#[derive(Debug)]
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
pub trait FormatConverter: Send + Sync {
    /// Unique name of this format converter.
    fn name(&self) -> &'static str;

    /// Lowercase file extensions supported by this converter (without leading dots).
    fn extensions(&self) -> &'static [&'static str];

    /// Converts a source file to an intermediate HTML document.
    fn to_html(&self, src: &SourceFile, ctx: &mut Context) -> Result<ConvertedDoc, Error>;
}

/// Registry mapping lowercase file extensions to format converters.
#[derive(Clone)]
pub struct ConverterRegistry {
    converters: HashMap<String, Arc<dyn FormatConverter>>,
}

impl std::fmt::Debug for ConverterRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConverterRegistry")
            .field("extensions", &self.supported_extensions())
            .finish()
    }
}

impl PartialEq for ConverterRegistry {
    fn eq(&self, other: &Self) -> bool {
        if self.converters.len() != other.converters.len() {
            return false;
        }
        for (ext, conv) in &self.converters {
            match other.converters.get(ext) {
                Some(other_conv) => {
                    if conv.name() != other_conv.name() {
                        return false;
                    }
                }
                None => return false,
            }
        }
        true
    }
}

impl Eq for ConverterRegistry {}

impl Default for ConverterRegistry {
    fn default() -> Self {
        Self::with_defaults()
    }
}

impl ConverterRegistry {
    /// Creates a new empty converter registry.
    #[must_use]
    pub fn new() -> Self {
        Self {
            converters: HashMap::new(),
        }
    }

    /// Creates a new registry with default built-in converters (HTML).
    #[must_use]
    pub fn with_defaults() -> Self {
        let mut registry = Self::new();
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
    #[must_use]
    pub fn get(&self, ext: &str) -> Option<&dyn FormatConverter> {
        self.converters.get(&ext.to_lowercase()).map(|c| c.as_ref())
    }

    /// Checks if a file extension has a registered converter.
    #[must_use]
    pub fn is_supported(&self, ext: &str) -> bool {
        self.converters.contains_key(&ext.to_lowercase())
    }

    /// Returns a sorted list of all supported extensions.
    #[must_use]
    pub fn supported_extensions(&self) -> Vec<String> {
        let mut exts: Vec<String> = self.converters.keys().cloned().collect();
        exts.sort();
        exts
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

    struct MockTxtConverter;

    impl FormatConverter for MockTxtConverter {
        fn name(&self) -> &'static str {
            "txt"
        }

        fn extensions(&self) -> &'static [&'static str] {
            &["txt", "text"]
        }

        fn to_html(&self, src: &SourceFile, _ctx: &mut Context) -> Result<ConvertedDoc, Error> {
            let content = fs::read_to_string(&src.path).map_err(|e| Error::io(e, &src.path))?;
            Ok(ConvertedDoc::new(format!("<p>{content}</p>")))
        }
    }

    #[test]
    fn test_custom_converter_registration() {
        let mut registry = ConverterRegistry::with_defaults();
        assert!(!registry.is_supported("txt"));

        registry.register(Arc::new(MockTxtConverter));
        assert!(registry.is_supported("txt"));
        assert!(registry.is_supported("text"));
        assert!(registry.is_supported("HTML"));

        let temp_dir = tempfile::tempdir().unwrap();
        let file_path = temp_dir.path().join("sample.txt");
        fs::write(&file_path, "Hello Plain Text").unwrap();
        let src = SourceFile::new(&file_path, PathBuf::from("sample.txt"), "txt");

        let mut report = Report::new();
        let mut ctx = Context::new(&mut report);
        let converter = registry.get("txt").unwrap();
        let doc = converter.to_html(&src, &mut ctx).unwrap();
        assert_eq!(doc.html, "<p>Hello Plain Text</p>");
    }
}
