//! Filter test runner subcommand (`wdconv filter test <file>`).
//!
//! Runs a Lua or WASM filter against a synthetic IR sample document
//! and prints a line-by-line IR diff to stdout.

use std::path::Path;

/// Runs `wdconv filter test <file>`, printing the IR diff to stdout.
pub fn run_filter_test(file: &Path) -> Result<(), String> {
    let report = wdconv::v2::test_filter_on_sample(file).map_err(|e| e.to_string())?;
    println!("Filter: {} ({})", file.display(), report.filter_kind);
    if !report.changed {
        println!("Result: no IR changes (pass-through)\n");
        println!("{}", format_ir_diff(&report.before_ir, &report.after_ir));
    } else {
        println!("Result: IR modified\n");
        println!("{}", format_ir_diff(&report.before_ir, &report.after_ir));
    }
    Ok(())
}

/// Computes a simple LCS-based line diff between `before` and `after`.
pub fn format_ir_diff(before: &str, after: &str) -> String {
    let a: Vec<&str> = before.lines().collect();
    let b: Vec<&str> = after.lines().collect();
    let n = a.len();
    let m = b.len();

    let mut dp = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }

    let mut out = String::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            out.push_str(&format!("  {}\n", a[i]));
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            out.push_str(&format!("- {}\n", a[i]));
            i += 1;
        } else {
            out.push_str(&format!("+ {}\n", b[j]));
            j += 1;
        }
    }
    while i < n {
        out.push_str(&format!("- {}\n", a[i]));
        i += 1;
    }
    while j < m {
        out.push_str(&format!("+ {}\n", b[j]));
        j += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_ir_diff_detects_changes() {
        let before = "Start(Paragraph)\nText(\"hello\")\nEnd(Paragraph)";
        let after = "Start(Paragraph)\nText(\"HELLO\")\nEnd(Paragraph)";
        let diff = format_ir_diff(before, after);
        assert!(diff.contains("  Start(Paragraph)"));
        assert!(diff.contains("- Text(\"hello\")"));
        assert!(diff.contains("+ Text(\"HELLO\")"));
        assert!(diff.contains("  End(Paragraph)"));
    }

    #[test]
    fn test_format_ir_diff_unchanged() {
        let ir = "Start(Paragraph)\nText(\"same\")\nEnd(Paragraph)";
        let diff = format_ir_diff(ir, ir);
        assert!(!diff.contains("\n- "));
        assert!(!diff.contains("\n+ "));
        assert!(diff.contains("  Text(\"same\")"));
    }
}
