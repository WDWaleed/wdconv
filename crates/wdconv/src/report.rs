//! Diagnostic reporting and warning types.

use std::fmt;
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
    /// A symbolic link was skipped for security and loop avoidance.
    SymlinkSkipped,
    /// Other miscellaneous non-fatal warning.
    Other,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let warn_text = match self.warnings.len() {
            1 => "1 warning".to_string(),
            n => format!("{n} warnings"),
        };
        write!(
            f,
            "{} chapters, {} sections, {} assets ({warn_text})",
            self.chapters, self.sections, self.assets
        )
    }
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(ref path) = self.path {
            write!(f, "{}: {}: {}", path.display(), self.kind, self.message)
        } else {
            write!(f, "{}: {}", self.kind, self.message)
        }
    }
}

impl fmt::Display for WarningKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedExtension => write!(f, "unsupported extension"),
            Self::BrokenInternalLink => write!(f, "broken internal link"),
            Self::DisallowedScheme => write!(f, "disallowed scheme"),
            Self::MissingAsset => write!(f, "missing asset"),
            Self::OversizedAsset => write!(f, "oversized asset"),
            Self::MissingAltText => write!(f, "missing alt text"),
            Self::EmptySectionOmitted => write!(f, "empty section omitted"),
            Self::DeepNesting => write!(f, "deep nesting"),
            Self::NonUtf8Filename => write!(f, "non-UTF-8 filename"),
            Self::CharsetDetectionFallback => write!(f, "charset detection fallback"),
            Self::InvalidLanguageTag => write!(f, "invalid language tag"),
            Self::DomDepthCapHit => write!(f, "DOM depth cap exceeded"),
            Self::EmptyChapterBody => write!(f, "empty chapter body"),
            Self::SymlinkSkipped => write!(f, "symlink skipped"),
            Self::Other => write!(f, "other warning"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_warning_kind_display() {
        assert_eq!(
            WarningKind::UnsupportedExtension.to_string(),
            "unsupported extension"
        );
        assert_eq!(WarningKind::MissingAltText.to_string(), "missing alt text");
        assert_eq!(WarningKind::SymlinkSkipped.to_string(), "symlink skipped");
        assert_eq!(WarningKind::Other.to_string(), "other warning");
    }

    #[test]
    fn test_warning_display_with_and_without_path() {
        let w1 = Warning::new(WarningKind::InvalidLanguageTag, "invalid tag 'xx'");
        assert_eq!(w1.to_string(), "invalid language tag: invalid tag 'xx'");

        let w2 = Warning::with_path(
            PathBuf::from("chapter1.html"),
            WarningKind::MissingAsset,
            "image not found",
        );
        assert_eq!(
            w2.to_string(),
            "chapter1.html: missing asset: image not found"
        );
    }

    #[test]
    fn test_report_display() {
        let mut report = Report::new();
        report.chapters = 3;
        report.sections = 1;
        report.assets = 5;
        assert_eq!(
            report.to_string(),
            "3 chapters, 1 sections, 5 assets (0 warnings)"
        );

        report.push_warning(Warning::new(WarningKind::Other, "warning 1"));
        assert_eq!(
            report.to_string(),
            "3 chapters, 1 sections, 5 assets (1 warning)"
        );

        report.push_warning(Warning::new(WarningKind::Other, "warning 2"));
        assert_eq!(
            report.to_string(),
            "3 chapters, 1 sections, 5 assets (2 warnings)"
        );
    }
}
