//! Core data model representations for books, chapters, table of contents, and metadata.

use std::path::PathBuf;

/// Unique index into `Book::chapters`, determining reading order in the EPUB spine.
pub type ChapterId = usize;

/// Metadata describing the publication.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Metadata {
    /// Title of the publication.
    pub title: String,
    /// List of publication creators/authors.
    pub authors: Vec<String>,
    /// Primary BCP 47 language code (defaults to "en").
    pub language: String,
    /// Publication identifier (e.g. UUID, ISBN, or custom URI).
    pub identifier: Option<String>,
    /// Brief textual description or synopsis.
    pub description: Option<String>,
    /// Name of the publisher.
    pub publisher: Option<String>,
    /// Date of publication (ISO 8601 / RFC 3339 formatted).
    pub date: Option<String>,
    /// Legal copyright / rights notice.
    pub rights: Option<String>,
    /// Optional modification timestamp for `dcterms:modified` and reproducible builds.
    pub modified: Option<std::time::SystemTime>,
    /// Optional reading direction progression.
    pub direction: Option<crate::options::Direction>,
    /// Reference to a cover asset stored in `Book::assets`.
    pub cover: Option<AssetRef>,
    /// Optional seed used for deterministic UUID v5 publication identifier generation.
    pub identifier_seed: Option<String>,
    /// Additional custom Dublin Core or EPUB metadata properties.
    pub custom: Vec<CustomMeta>,
}

impl Metadata {
    /// Creates a new `Metadata` instance with the required core fields.
    ///
    /// # Examples
    ///
    /// ```
    /// use wdconv::Metadata;
    ///
    /// let meta = Metadata::new("My Book", vec!["Jane Doe".into()], "en");
    /// assert_eq!(meta.title, "My Book");
    /// assert_eq!(meta.authors, vec!["Jane Doe"]);
    /// assert_eq!(meta.language, "en");
    /// ```
    #[must_use]
    pub fn new(
        title: impl Into<String>,
        authors: Vec<String>,
        language: impl Into<String>,
    ) -> Self {
        Self {
            title: title.into(),
            authors,
            language: language.into(),
            ..Default::default()
        }
    }
}

/// An additional EPUB metadata property.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomMeta {
    /// The metadata property name (e.g. `belongs-to-collection`).
    pub property: String,
    /// The metadata property value.
    pub value: String,
    /// Optional element identifier that this property refines.
    pub refines: Option<String>,
}

impl CustomMeta {
    /// Creates a new unrefined custom metadata property.
    #[must_use]
    pub fn new(property: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            property: property.into(),
            value: value.into(),
            refines: None,
        }
    }

    /// Creates a new custom metadata property that refines another element.
    #[must_use]
    pub fn with_refines(
        property: impl Into<String>,
        value: impl Into<String>,
        refines: impl Into<String>,
    ) -> Self {
        Self {
            property: property.into(),
            value: value.into(),
            refines: Some(refines.into()),
        }
    }
}

/// A reference to an asset item within the book.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AssetRef(pub String);

impl AssetRef {
    /// Returns the asset path reference.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Categorization of chapter documents.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChapterKind {
    /// Regular document content chapter.
    Content,
    /// Generated section divider page.
    SectionPage {
        /// Nesting depth of this section (starting at 1).
        depth: u8,
    },
}

/// An individual content chapter or section document in the EPUB spine.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chapter {
    /// Spine index and chapter identifier.
    pub id: ChapterId,
    /// Nature of this chapter.
    pub kind: ChapterKind,
    /// Display title for the chapter.
    pub title: String,
    /// Path inside the EPUB package relative to OEBPS (e.g. `text/0001_intro.xhtml`).
    pub path: String,
    /// Sanitized well-formed XHTML content document.
    pub xhtml: String,
}

impl Chapter {
    /// Creates a new `Chapter` instance.
    ///
    /// # Examples
    ///
    /// ```
    /// use wdconv::{Chapter, ChapterKind};
    ///
    /// let ch = Chapter::new(0, ChapterKind::Content, "Introduction", "text/0001_intro.xhtml", "<html/>");
    /// assert_eq!(ch.id, 0);
    /// assert_eq!(ch.title, "Introduction");
    /// ```
    #[must_use]
    pub fn new(
        id: ChapterId,
        kind: ChapterKind,
        title: impl Into<String>,
        path: impl Into<String>,
        xhtml: impl Into<String>,
    ) -> Self {
        Self {
            id,
            kind,
            title: title.into(),
            path: path.into(),
            xhtml: xhtml.into(),
        }
    }
}

/// An entry in the hierarchical Table of Contents navigation tree.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocEntry {
    /// Display title in the navigation index.
    pub title: String,
    /// Target chapter index into `Book::chapters`.
    pub target: ChapterId,
    /// Optional in-document anchor fragment (e.g. `section-1`).
    pub fragment: Option<String>,
    /// Child navigation sub-entries (recursively nested to arbitrary depth).
    pub children: Vec<TocEntry>,
}

impl TocEntry {
    /// Creates a leaf TOC entry pointing to a chapter.
    #[must_use]
    pub fn new(title: impl Into<String>, target: ChapterId) -> Self {
        Self {
            title: title.into(),
            target,
            fragment: None,
            children: Vec::new(),
        }
    }

    /// Appends a child entry to this TOC node.
    pub fn add_child(&mut self, child: TocEntry) {
        self.children.push(child);
    }
}

/// A binary asset (image, font, stylesheet) bundled into the EPUB container.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    /// Relative path within OEBPS (e.g. `images/3fa9c1d2a8b7e4f1.png`).
    pub path: String,
    /// Valid MIME media type (e.g. `image/png`, `text/css`).
    pub media_type: String,
    /// Raw binary contents.
    pub bytes: Vec<u8>,
}

/// Complete in-memory representation of an EPUB publication.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Book {
    /// Publication metadata.
    pub metadata: Metadata,
    /// Flat list of chapters in sequential reading order (EPUB spine).
    pub chapters: Vec<Chapter>,
    /// Hierarchical Table of Contents navigation tree.
    pub toc: Vec<TocEntry>,
    /// Static assets bundled in the container.
    pub assets: Vec<Asset>,
    /// Optional custom CSS stylesheet content to style the publication.
    pub custom_css: Option<String>,
}

impl Book {
    /// Creates a new empty `Book` with the specified metadata.
    ///
    /// # Examples
    ///
    /// ```
    /// use wdconv::{Book, Metadata};
    ///
    /// let meta = Metadata::new("My Title", vec!["Author".into()], "en");
    /// let book = Book::new(meta);
    /// assert_eq!(book.chapters.len(), 0);
    /// ```
    #[must_use]
    pub fn new(metadata: Metadata) -> Self {
        Self {
            metadata,
            chapters: Vec::new(),
            toc: Vec::new(),
            assets: Vec::new(),
            custom_css: None,
        }
    }
}

/// A source file discovered during directory scanning.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    /// Absolute filesystem path.
    pub path: PathBuf,
    /// Relative path within the scanned root.
    pub rel: PathBuf,
    /// Lowercase file extension without dot.
    pub ext: String,
}

impl SourceFile {
    /// Creates a new `SourceFile` instance.
    #[must_use]
    pub fn new(path: impl Into<PathBuf>, rel: impl Into<PathBuf>, ext: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            rel: rel.into(),
            ext: ext.into(),
        }
    }

    /// Reads the raw file bytes from disk.
    pub fn read(&self) -> std::io::Result<Vec<u8>> {
        std::fs::read(&self.path)
    }
}

/// An asset embedded directly in a converted document.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddedAsset {
    /// Relative or suggested path of the asset.
    pub name: String,
    /// MIME media type.
    pub media_type: String,
    /// Raw binary contents.
    pub bytes: Vec<u8>,
}

/// A node in the scanned directory tree.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceNode {
    /// A single source file.
    File(SourceFile),
    /// A directory node with nested child nodes.
    Dir {
        /// Folder name.
        name: String,
        /// Relative path within the root.
        rel: PathBuf,
        /// Child entries (files and subdirectories).
        children: Vec<SourceNode>,
    },
}
