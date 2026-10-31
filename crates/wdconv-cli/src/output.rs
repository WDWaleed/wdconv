//! Formatted console output handling for `wdconv-cli`.

use std::io::{self, Write};
use wdconv::Report;

/// Console reporter respecting quiet/verbose flags and standard output streams.
pub struct ConsoleReporter {
    verbose: bool,
    quiet: bool,
}

impl ConsoleReporter {
    /// Creates a new reporter with the specified verbosity modes.
    pub fn new(verbose: bool, quiet: bool) -> Self {
        Self { verbose, quiet }
    }

    /// Prints general progress information to stderr.
    pub fn progress(&self, message: &str) {
        if !self.quiet {
            eprintln!("{message}");
        }
    }

    /// Prints a diagnostic warning to stderr.
    #[allow(dead_code)]
    pub fn warn(&self, warning: &str) {
        if !self.quiet {
            eprintln!("warning: {warning}");
        }
    }

    /// Prints an error message to stderr.
    pub fn error(&self, err: &str) {
        eprintln!("error: {err}");
    }

    /// Prints the completion summary to stderr.
    pub fn finish(&self, output_path: &str, report: &Report) {
        if !self.quiet {
            if self.verbose {
                for w in &report.warnings {
                    if let Some(ref path) = w.path {
                        eprintln!("warning: {}: {}", path.display(), w.message);
                    } else {
                        eprintln!("warning: {}", w.message);
                    }
                }
            }

            let warning_count = report.warnings.len();
            let warn_text = if warning_count == 1 {
                "1 warning".to_string()
            } else {
                format!("{warning_count} warnings")
            };

            eprintln!(
                "Wrote {output_path} ({} chapters, {} sections, {} assets, {warn_text})",
                report.chapters, report.sections, report.assets
            );
        }
    }

    /// Prints tree/planning information directly to stdout.
    pub fn print_tree(&self, tree: &str) -> io::Result<()> {
        let mut stdout = io::stdout().lock();
        writeln!(stdout, "{tree}")
    }
}
