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
                        self.warn(&format!("{}: {}", path.display(), w.message));
                    } else {
                        self.warn(&w.message);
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use wdconv::{Warning, WarningKind};

    #[test]
    fn test_console_reporter_warn_and_progress_quiet() {
        let reporter = ConsoleReporter::new(false, true);
        // In quiet mode, these should be silent and not panic
        reporter.progress("progress test");
        reporter.warn("warning test");
        reporter.error("error test");
    }

    #[test]
    fn test_console_reporter_warn_and_progress_verbose() {
        let reporter = ConsoleReporter::new(true, false);
        reporter.progress("progress test");
        reporter.warn("warning test");
        reporter.error("error test");
    }

    #[test]
    fn test_console_reporter_finish_output() {
        let reporter_verbose = ConsoleReporter::new(true, false);
        let mut report = Report::default();
        report.chapters = 2;
        report.sections = 1;
        report.assets = 3;
        report.warnings.push(Warning::with_path(
            PathBuf::from("test.html"),
            WarningKind::InvalidLanguageTag,
            "invalid language",
        ));
        report.warnings.push(Warning::new(
            WarningKind::MissingAltText,
            "missing alt",
        ));

        // Test finish in verbose mode (exercises self.warn for both Some(path) and None)
        reporter_verbose.finish("out.epub", &report);

        // Test finish in quiet mode
        let reporter_quiet = ConsoleReporter::new(false, true);
        reporter_quiet.finish("out.epub", &report);

        // Test finish with 1 warning
        let mut single_warn_report = Report::default();
        single_warn_report.warnings.push(Warning::new(
            WarningKind::InvalidLanguageTag,
            "single warning",
        ));
        reporter_verbose.finish("out.epub", &single_warn_report);
    }

    #[test]
    fn test_console_reporter_print_tree() {
        let reporter = ConsoleReporter::new(false, false);
        let res = reporter.print_tree("test tree output");
        assert!(res.is_ok());
    }
}
