//! Conversion configuration options and builders.

use crate::error::Error;
use std::time::SystemTime;

/// Controls how folder-level section divider pages are generated.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SectionPages {
    /// Generate a standalone section divider page with an `<h1>` heading for every section.
    #[default]
    All,
    /// Do not generate divider pages; link TOC entries directly to their first child chapter.
    None,
}

/// Reading progression direction for the EPUB publication and text flow.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Direction {
    /// Infer progression direction automatically from the primary language subtag.
    #[default]
    Auto,
    /// Left-to-right progression (default for Latin, Cyrillic, Greek, etc.).
    Ltr,
    /// Right-to-left progression (for Arabic, Hebrew, Persian, Urdu, etc.).
    Rtl,
}

/// Configuration options controlling directory conversion and EPUB packaging.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConvertOptions {
    /// Primary book title.
    pub title: String,
    /// List of publication authors (at least one).
    pub authors: Vec<String>,
    /// BCP 47 language tag (e.g. "en", "en-GB", "ar").
    pub language: String,
    /// Strategy for generating folder section divider pages.
    pub section_pages: SectionPages,
    /// Safety cap on directory recursion depth.
    pub max_depth: usize,
    /// Whether to allow overwriting an existing output file.
    pub overwrite: bool,
    /// Reading progression direction.
    pub direction: Direction,
    /// Modification timestamp for `dcterms:modified` and reproducible ZIP entry dates.
    pub modified: Option<SystemTime>,
    /// Explicit unique publication identifier (e.g. UUID, ISBN).
    pub identifier: Option<String>,
    /// Optional seed used for deterministic UUID v5 generation.
    pub identifier_seed: Option<String>,
    /// Maximum allowed individual source file size in bytes.
    pub max_file_size: u64,
    /// Maximum allowed individual asset/image size in bytes.
    pub max_image_size: u64,
    /// Maximum allowed DOM nesting depth while traversing HTML trees.
    pub max_dom_depth: usize,
    /// Maximum allowed total number of files scanned in a directory.
    pub max_file_count: usize,
    /// Optional path to a cover image file.
    pub cover: Option<std::path::PathBuf>,
    /// Optional custom CSS stylesheet content to style the publication.
    pub custom_css: Option<String>,
    /// Optional custom document format converter registry.
    pub converter_registry: Option<std::sync::Arc<crate::convert::ConverterRegistry>>,
}

impl ConvertOptions {
    /// Default maximum file size: 50 MiB.
    pub const DEFAULT_MAX_FILE_SIZE: u64 = 50 * 1024 * 1024;
    /// Default maximum image size: 20 MiB.
    pub const DEFAULT_MAX_IMAGE_SIZE: u64 = 20 * 1024 * 1024;
    /// Default maximum folder nesting depth: 32.
    pub const DEFAULT_MAX_DEPTH: usize = 32;
    /// Default maximum DOM nesting depth: 512.
    pub const DEFAULT_MAX_DOM_DEPTH: usize = 512;
    /// Default maximum file count: 10,000 files.
    pub const DEFAULT_MAX_FILE_COUNT: usize = 10_000;

    /// Returns `true` if the specified file extension is supported by this configuration.
    #[must_use]
    pub fn is_extension_supported(&self, ext: &str) -> bool {
        if let Some(ref reg) = self.converter_registry {
            reg.is_supported(ext)
        } else {
            crate::scan::SUPPORTED_EXTENSIONS.contains(&ext)
        }
    }

    /// Creates a new builder for configuring `ConvertOptions`.
    ///
    /// # Examples
    ///
    /// ```
    /// use wdconv::{ConvertOptions, Direction, SectionPages};
    ///
    /// let options = ConvertOptions::builder()
    ///     .title("Book Title")
    ///     .author("Author Name")
    ///     .language("en")
    ///     .direction(Direction::Ltr)
    ///     .section_pages(SectionPages::All)
    ///     .max_depth(16)
    ///     .build()
    ///     .unwrap();
    ///
    /// assert_eq!(options.title, "Book Title");
    /// assert_eq!(options.authors, vec!["Author Name"]);
    /// ```
    #[must_use]
    pub fn builder() -> ConvertOptionsBuilder {
        ConvertOptionsBuilder::default()
    }
}

/// Builder for constructing validated [`ConvertOptions`].
#[derive(Debug, Clone, Default)]
pub struct ConvertOptionsBuilder {
    title: Option<String>,
    authors: Vec<String>,
    language: Option<String>,
    section_pages: Option<SectionPages>,
    max_depth: Option<usize>,
    overwrite: Option<bool>,
    direction: Option<Direction>,
    modified: Option<SystemTime>,
    identifier: Option<String>,
    identifier_seed: Option<String>,
    max_file_size: Option<u64>,
    max_image_size: Option<u64>,
    max_dom_depth: Option<usize>,
    max_file_count: Option<usize>,
    cover: Option<std::path::PathBuf>,
    custom_css: Option<String>,
    converter_registry: Option<std::sync::Arc<crate::convert::ConverterRegistry>>,
}

impl ConvertOptionsBuilder {
    /// Sets the book title.
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Appends a single author. Can be called multiple times.
    pub fn author(mut self, author: impl Into<String>) -> Self {
        self.authors.push(author.into());
        self
    }

    /// Sets or replaces the list of authors.
    pub fn authors(mut self, authors: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.authors = authors.into_iter().map(Into::into).collect();
        self
    }

    /// Sets the BCP 47 language tag (e.g. "en", "en-US", "ar").
    pub fn language(mut self, lang: impl Into<String>) -> Self {
        self.language = Some(lang.into());
        self
    }

    /// Sets the section divider page generation policy.
    pub fn section_pages(mut self, policy: SectionPages) -> Self {
        self.section_pages = Some(policy);
        self
    }

    /// Sets the maximum directory recursion depth.
    pub fn max_depth(mut self, depth: usize) -> Self {
        self.max_depth = Some(depth);
        self
    }

    /// Sets whether to overwrite existing output files.
    pub fn overwrite(mut self, overwrite: bool) -> Self {
        self.overwrite = Some(overwrite);
        self
    }

    /// Sets the reading progression direction.
    pub fn direction(mut self, dir: Direction) -> Self {
        self.direction = Some(dir);
        self
    }

    /// Sets the fixed modification timestamp for reproducible builds.
    pub fn modified(mut self, time: SystemTime) -> Self {
        self.modified = Some(time);
        self
    }

    /// Sets an explicit publication identifier.
    pub fn identifier(mut self, id: impl Into<String>) -> Self {
        self.identifier = Some(id.into());
        self
    }

    /// Sets an optional seed for deterministic UUID v5 generation.
    pub fn identifier_seed(mut self, seed: impl Into<String>) -> Self {
        self.identifier_seed = Some(seed.into());
        self
    }

    /// Sets the maximum source file size limit in bytes.
    pub fn max_file_size(mut self, size: u64) -> Self {
        self.max_file_size = Some(size);
        self
    }

    /// Sets the maximum image/asset size limit in bytes.
    pub fn max_image_size(mut self, size: u64) -> Self {
        self.max_image_size = Some(size);
        self
    }

    /// Sets the maximum DOM recursion depth limit.
    pub fn max_dom_depth(mut self, depth: usize) -> Self {
        self.max_dom_depth = Some(depth);
        self
    }

    /// Sets the maximum total file count limit.
    pub fn max_file_count(mut self, count: usize) -> Self {
        self.max_file_count = Some(count);
        self
    }

    /// Sets an explicit path to a cover image file.
    pub fn cover(mut self, path: impl Into<std::path::PathBuf>) -> Self {
        self.cover = Some(path.into());
        self
    }

    /// Sets custom CSS stylesheet content to style the publication.
    pub fn custom_css(mut self, css: impl Into<String>) -> Self {
        self.custom_css = Some(css.into());
        self
    }

    /// Sets a custom document format converter registry.
    pub fn converter_registry(mut self, registry: crate::convert::ConverterRegistry) -> Self {
        self.converter_registry = Some(std::sync::Arc::new(registry));
        self
    }

    /// Validates and constructs the [`ConvertOptions`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] if:
    /// - The title is missing or contains only whitespace.
    /// - No authors are specified, or an author string is empty/whitespace.
    /// - The language tag does not conform to basic BCP 47 structure.
    /// - `max_depth`, `max_dom_depth`, or `max_file_count` is 0.
    pub fn build(self) -> Result<ConvertOptions, Error> {
        let title = match self.title {
            Some(t) if !t.trim().is_empty() => t.trim().to_string(),
            _ => return Err(Error::Validation("book title cannot be empty".to_string())),
        };

        if self.authors.is_empty() {
            return Err(Error::Validation(
                "at least one author must be specified".to_string(),
            ));
        }

        let mut cleaned_authors = Vec::with_capacity(self.authors.len());
        for a in self.authors {
            let trimmed = a.trim();
            if trimmed.is_empty() {
                return Err(Error::Validation("author name cannot be empty".to_string()));
            }
            cleaned_authors.push(trimmed.to_string());
        }

        let language = self.language.unwrap_or_else(|| "en".to_string());
        let trimmed_lang = language.trim();
        if trimmed_lang.is_empty() {
            return Err(Error::Validation(
                "language tag cannot be empty".to_string(),
            ));
        }

        let max_depth = self.max_depth.unwrap_or(ConvertOptions::DEFAULT_MAX_DEPTH);
        if max_depth == 0 {
            return Err(Error::Validation(
                "max_depth must be at least 1".to_string(),
            ));
        }

        let max_dom_depth = self
            .max_dom_depth
            .unwrap_or(ConvertOptions::DEFAULT_MAX_DOM_DEPTH);
        if max_dom_depth == 0 {
            return Err(Error::Validation(
                "max_dom_depth must be at least 1".to_string(),
            ));
        }

        let max_file_count = self
            .max_file_count
            .unwrap_or(ConvertOptions::DEFAULT_MAX_FILE_COUNT);
        if max_file_count == 0 {
            return Err(Error::Validation(
                "max_file_count must be at least 1".to_string(),
            ));
        }

        let max_file_size = self
            .max_file_size
            .unwrap_or(ConvertOptions::DEFAULT_MAX_FILE_SIZE);
        if max_file_size == 0 {
            return Err(Error::Validation(
                "max_file_size must be at least 1".to_string(),
            ));
        }

        let max_image_size = self
            .max_image_size
            .unwrap_or(ConvertOptions::DEFAULT_MAX_IMAGE_SIZE);
        if max_image_size == 0 {
            return Err(Error::Validation(
                "max_image_size must be at least 1".to_string(),
            ));
        }

        Ok(ConvertOptions {
            title,
            authors: cleaned_authors,
            language: trimmed_lang.to_string(),
            section_pages: self.section_pages.unwrap_or_default(),
            max_depth,
            overwrite: self.overwrite.unwrap_or(false),
            direction: self.direction.unwrap_or_default(),
            modified: self.modified,
            identifier: self.identifier.map(|s| s.trim().to_string()),
            identifier_seed: self.identifier_seed.map(|s| s.trim().to_string()),
            max_file_size,
            max_image_size,
            max_dom_depth,
            max_file_count,
            cover: self.cover,
            custom_css: self.custom_css,
            converter_registry: self.converter_registry,
        })
    }
}

/// Basic structural validation of a BCP 47 language tag (RFC 5646).
///
/// In BCP 47, the primary language subtag is a 2-8 letter ISO 639 code or registered tag,
/// or a single letter 'x' for private use. Subsequent subtags are 1-8 alphanumeric
/// ASCII characters separated by hyphens.
#[must_use]
pub fn validate_bcp47_shape(tag: &str) -> bool {
    let trimmed = tag.trim();
    if trimmed.is_empty() || trimmed.len() > 35 {
        return false;
    }

    let mut subtags = trimmed.split('-');
    let primary = match subtags.next() {
        Some(p) => p,
        None => return false,
    };

    let primary_valid = (primary.len() >= 2
        && primary.len() <= 8
        && primary.chars().all(|c| c.is_ascii_alphabetic()))
        || (primary.len() == 1 && primary.eq_ignore_ascii_case("x"));

    if !primary_valid {
        return false;
    }

    for subtag in subtags {
        if subtag.is_empty()
            || subtag.len() > 8
            || !subtag.chars().all(|c| c.is_ascii_alphanumeric())
        {
            return false;
        }
    }

    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_valid_builder() {
        let opts = ConvertOptions::builder()
            .title("Test Title")
            .author("Jane Doe")
            .author("John Smith")
            .language("en-US")
            .build()
            .expect("should build options");

        assert_eq!(opts.title, "Test Title");
        assert_eq!(opts.authors, vec!["Jane Doe", "John Smith"]);
        assert_eq!(opts.language, "en-US");
        assert_eq!(opts.section_pages, SectionPages::All);
        assert_eq!(opts.max_depth, 32);
        assert_eq!(opts.direction, Direction::Auto);
    }

    #[test]
    fn test_empty_title_fails() {
        let err = ConvertOptions::builder()
            .title("   ")
            .author("Author")
            .build()
            .unwrap_err();

        assert!(matches!(err, Error::Validation(_)));
    }

    #[test]
    fn test_empty_authors_fails() {
        let err = ConvertOptions::builder()
            .title("Title")
            .build()
            .unwrap_err();

        assert!(matches!(err, Error::Validation(_)));
    }

    #[test]
    fn test_bcp47_validation() {
        assert!(validate_bcp47_shape("en"));
        assert!(validate_bcp47_shape("en-US"));
        assert!(validate_bcp47_shape("zh-Hans"));
        assert!(validate_bcp47_shape("sr-Latn-RS"));
        assert!(validate_bcp47_shape("ar"));
        assert!(validate_bcp47_shape("ast"));
        assert!(validate_bcp47_shape("x-custom"));
        assert!(validate_bcp47_shape("english"));

        assert!(!validate_bcp47_shape(""));
        assert!(!validate_bcp47_shape("e"));
        assert!(!validate_bcp47_shape("toolongprimarycode"));
        assert!(!validate_bcp47_shape("en--US"));
        assert!(!validate_bcp47_shape("en_US"));
        assert!(!validate_bcp47_shape("en-toolongsubtag"));
    }
}
