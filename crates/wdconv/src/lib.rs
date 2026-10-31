//! wdconv: Table-of-contents-aware EPUB converter library.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

/// Placeholder version check function.
#[must_use]
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_version() {
        assert!(!version().is_empty());
    }
}
