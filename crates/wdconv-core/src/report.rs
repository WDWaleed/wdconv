use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub severity: Severity,
    /// Stable machine-readable code, e.g. `unsupported-element`.
    pub code: &'static str,
    pub message: String,
    /// The source file (or logical location) the diagnostic refers to.
    pub source: String,
}

/// Thread-safe diagnostics sink. All methods take `&self` so a single `Report` can be
/// shared by parallel workers (S-13); readers/writers never need `&mut Report`.
#[derive(Debug, Default)]
pub struct Report {
    items: Mutex<Vec<Diagnostic>>,
}

impl Report {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&self, d: Diagnostic) {
        self.items.lock().expect("report mutex poisoned").push(d);
    }

    pub fn warn(&self, code: &'static str, source: &str, message: impl Into<String>) {
        self.push(Diagnostic {
            severity: Severity::Warning,
            code,
            message: message.into(),
            source: source.to_string(),
        });
    }

    pub fn info(&self, code: &'static str, source: &str, message: impl Into<String>) {
        self.push(Diagnostic {
            severity: Severity::Info,
            code,
            message: message.into(),
            source: source.to_string(),
        });
    }

    pub fn snapshot(&self) -> Vec<Diagnostic> {
        self.items.lock().expect("report mutex poisoned").clone()
    }

    pub fn into_diagnostics(self) -> Vec<Diagnostic> {
        self.items.into_inner().unwrap_or_else(|p| p.into_inner())
    }

    pub fn count(&self, severity: Severity) -> usize {
        self.snapshot()
            .iter()
            .filter(|d| d.severity == severity)
            .count()
    }

    pub fn has_code(&self, code: &str) -> bool {
        self.snapshot().iter().any(|d| d.code == code)
    }
}
