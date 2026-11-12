//! XHTML processing, sanitization, title derivation, and normalization.

pub mod links;
pub mod sanitize;
pub mod title;

pub use links::{LinkDecision, extract_scheme, is_allowed_scheme, resolve_link};
pub use sanitize::{SanitizeOptions, SanitizeOptionsBuilder, SanitizedDocument, sanitize_html};
pub use title::extract_chapter_title;
