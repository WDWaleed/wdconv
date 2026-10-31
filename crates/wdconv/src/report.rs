//! Diagnostic reporting and warning types.

use std::path::PathBuf;

/// Diagnostic summary report returned after planning or conversion.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// Total number of content chapters processed.
    pub chapters: usize,
    /// Total number of section divider pages or section entries generated.
    pub sections: usize,
    /// Total number of unique assets bundled into the publication.
    pub assets: usize,
    /// Non-fatal diagnostic warnings collected during processing.
    pub warnings: Vec<Warning>,
}

impl Report {
    /// Creates an empty diagnostic report.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` if any diagnostic warnings were collected.
    #[must_use]
    pub fn has_warnings(&self) -> bool {
        !self.warnings.is_empty()
    }

    /// Adds a diagnostic warning to the report.
    pub fn push_warning(&mut self, warning: Warning) {
        self.warnings.push(warning);
    }
}

/// A non-fatal warning generated during scanning, conversion, or packaging.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    /// Optional source file path where the warning originated.
    pub path: Option<PathBuf>,
    /// The categorization of the warning.
    pub kind: WarningKind,
    /// Human-readable explanation of the warning.
    pub message: String,
}

impl Warning {
    /// Creates a new warning without an associated source path.
    #[must_use]
    pub fn new(kind: WarningKind, message: impl Into<String>) -> Self {
        Self {
            path: None,
            kind,
            message: message.into(),
        }
    }

    /// Creates a new warning associated with a specific file path.
    #[must_use]
    pub fn with_path(
        path: impl Into<PathBuf>,
        kind: WarningKind,
        message: impl Into<String>,
    ) -> Self {
        Self {
            path: Some(path.into()),
            kind,
            message: message.into(),
        }
    }
}

/// Specific category of a diagnostic warning.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WarningKind {
    /// A file with an unsupported file extension was skipped.
    UnsupportedExtension,
    /// An internal relative link could not be resolved and was unwrapped.
    BrokenInternalLink,
    /// An unsupported URI scheme (such as `javascript:`) was stripped.
    DisallowedScheme,
    /// An image or asset referenced in HTML was missing on disk.
    MissingAsset,
    /// An asset exceeded the maximum allowed size limit and was skipped.
    OversizedAsset,
    /// An `img` element lacked an `alt` attribute (accessibility baseline).
    MissingAltText,
    /// An empty section with no convertible documents was omitted from the TOC.
    EmptySectionOmitted,
    /// Directory tree nesting exceeded 4 levels (may render poorly on some e-readers).
    DeepNesting,
    /// A filename contained invalid UTF-8 bytes and was transcoded lossily.
    NonUtf8Filename,
    /// Character set detection fell back to guessing.
    CharsetDetectionFallback,
    /// The language tag did not strictly conform to standard BCP 47 formatting.
    InvalidLanguageTag,
    /// The DOM tree depth cap was hit while parsing messy HTML.
    DomDepthCapHit,
    /// A chapter body contained no content after sanitization.
    EmptyChapterBody,
    /// Other miscellaneous non-fatal warning.
    Other,
}
