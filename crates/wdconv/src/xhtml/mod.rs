//! XHTML processing, sanitization, title derivation, and normalization.

pub mod sanitize;
pub mod title;

pub use sanitize::{SanitizeOptions, SanitizedDocument, sanitize_html};
pub use title::extract_chapter_title;
