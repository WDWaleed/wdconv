pub mod docsite;
pub mod single;
pub mod templates;

pub use docsite::write_docsite;
pub use single::write_single_html;

use std::sync::Arc;
use wdconv_academic::bib::ResolvedBibliography;
use wdconv_academic::crossref::CrossRefMap;
use wdconv_core::RawPolicy;

/// Options for HTML docsite and single-page rendering.
#[derive(Debug, Clone)]
pub struct HtmlOptions {
    /// Custom CSS appended after the default theme styles.
    pub custom_css: Option<String>,
    /// Theme name: "light", "dark", or "auto" (default).
    pub theme: Option<String>,
    /// Whether client-side search index and scripts are generated (default: true).
    pub search: bool,
    /// Policy for raw HTML content found in sources.
    pub raw: RawPolicy,
    /// Enable syntax highlighting for code blocks (default: true).
    pub highlight: bool,
    /// `syntect` theme name (default: `InspiredGitHub`).
    pub highlight_theme: Option<String>,
    /// M20: pre-computed cross-chapter reference index.
    pub crossref: Option<Arc<CrossRefMap>>,
    /// M21: pre-resolved citation and bibliography table.
    pub bibliography: Option<Arc<ResolvedBibliography>>,
}

impl Default for HtmlOptions {
    fn default() -> Self {
        Self {
            custom_css: None,
            theme: None,
            search: true,
            raw: RawPolicy::Strip,
            highlight: true,
            highlight_theme: None,
            crossref: None,
            bibliography: None,
        }
    }
}
