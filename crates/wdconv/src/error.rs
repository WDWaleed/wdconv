//! Error types for the `wdconv` library.

use std::path::PathBuf;
use thiserror::Error;

/// The primary error type for `wdconv` operations.
#[non_exhaustive]
#[derive(Debug, Error)]
pub enum Error {
    /// Input validation failed (e.g. empty title, invalid language tag).
    #[error("validation error: {0}")]
    Validation(String),

    /// A required directory or file was not found.
    #[error("path not found: {0}")]
    NotFound(PathBuf),

    /// The specified input path is not a directory.
    #[error("input path is not a directory: {0}")]
    NotADirectory(PathBuf),

    /// No convertible documents were found in the input folder.
    #[error("no convertible documents found in: {0}")]
    EmptyInput(PathBuf),

    /// The folder nesting exceeded the configured maximum depth limit.
    #[error("nesting depth exceeded limit of {max_depth} at path: {path}")]
    MaxDepthExceeded {
        /// The maximum depth that was exceeded.
        max_depth: usize,
        /// The problematic path.
        path: PathBuf,
    },

    /// A resource limit was violated (e.g. file size or total file count).
    #[error("resource limit exceeded: {0}")]
    ResourceLimitExceeded(String),

    /// An error occurred during document format conversion.
    #[error("conversion error: {0}")]
    Conversion(String),

    /// An error occurred while packaging the EPUB container.
    #[error("packaging error: {0}")]
    Packaging(String),

    /// Standard I/O failure.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
