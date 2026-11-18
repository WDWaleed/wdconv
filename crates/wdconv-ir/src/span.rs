/// Source location span in a source document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Span {
    /// Zero-based byte offset where the span starts.
    pub start: usize,
    /// Zero-based byte offset where the span ends (exclusive).
    pub end: usize,
    /// 1-based line number.
    pub line: usize,
    /// 1-based column number (character offset in line).
    pub col: usize,
}

impl Span {
    /// Create a new span with byte offsets and 1-based line/column.
    #[must_use]
    pub const fn new(start: usize, end: usize, line: usize, col: usize) -> Self {
        Span {
            start,
            end,
            line,
            col,
        }
    }
}

/// A side table mapping event indexes (or AST node indexes) to source spans.
/// Kept out of [`crate::Event`] to preserve its 48-byte size limit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceMap {
    spans: Vec<Option<Span>>,
}

impl SourceMap {
    /// Create an empty source map.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Pre-allocate space for `capacity` event spans.
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        SourceMap {
            spans: Vec::with_capacity(capacity),
        }
    }

    /// Record a span for the next event.
    pub fn push(&mut self, span: Option<Span>) {
        self.spans.push(span);
    }

    /// Retrieve the span associated with an event index.
    #[must_use]
    pub fn get(&self, event_index: usize) -> Option<Span> {
        self.spans.get(event_index).copied().flatten()
    }

    /// Total number of entries in the source map.
    #[must_use]
    pub fn len(&self) -> usize {
        self.spans.len()
    }

    /// Returns `true` if the source map contains no recorded entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }
}
