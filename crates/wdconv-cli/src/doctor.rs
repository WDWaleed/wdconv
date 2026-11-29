//! Environment diagnostic subcommand (`wdconv doctor`).
//!
//! Checks availability and versions of external publishing tools
//! (EPUBCheck, Typst, Pandoc, LuaLaTeX) and prints a Markdown summary table.

use std::path::Path;
use std::process::Command;

/// Result of probing a single external tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolStatus {
    pub name: &'static str,
    pub available: bool,
    pub version: String,
}

/// Runs `wdconv doctor`, printing a Markdown table of external tool versions to stdout.
/// Always succeeds (exits 0) as a diagnostic report.
pub fn run_doctor() -> Result<(), String> {
    let statuses = collect_tool_statuses();
    let table = format_markdown_table(&statuses);
    println!("{table}");
    Ok(())
}

/// Probes all supported external tools and returns their status records.
pub fn collect_tool_statuses() -> Vec<ToolStatus> {
    vec![
        check_epubcheck(),
        check_binary("Typst", "typst", &["--version"]),
        check_binary("Pandoc", "pandoc", &["--version"]),
        check_binary("LuaLaTeX", "lualatex", &["--version"]),
    ]
}

fn check_epubcheck() -> ToolStatus {
    let direct = check_binary("EPUBCheck", "epubcheck", &["--version"]);
    if direct.available {
        return direct;
    }

    // Fallback: check EPUBCHECK_JAR or repo-local epubcheck-5.1.0/epubcheck.jar via `java -jar`.
    let jar_candidates = [
        std::env::var("EPUBCHECK_JAR").ok(),
        Some("epubcheck-5.1.0/epubcheck.jar".to_string()),
    ];
    for candidate in jar_candidates.into_iter().flatten() {
        if Path::new(&candidate).is_file() {
            let jar_status = check_binary("EPUBCheck", "java", &["-jar", &candidate, "--version"]);
            if jar_status.available {
                return jar_status;
            }
        }
    }

    ToolStatus {
        name: "EPUBCheck",
        available: false,
        version: "not found".to_string(),
    }
}

fn check_binary(name: &'static str, program: &str, args: &[&str]) -> ToolStatus {
    match Command::new(program).args(args).output() {
        Ok(out) if out.status.success() => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            let version = first_version_line(&stdout)
                .or_else(|| first_version_line(&stderr))
                .unwrap_or_else(|| "available".to_string());
            ToolStatus {
                name,
                available: true,
                version,
            }
        }
        Ok(out) => ToolStatus {
            name,
            available: false,
            version: format!("exit {}", out.status.code().unwrap_or(-1)),
        },
        Err(_) => ToolStatus {
            name,
            available: false,
            version: "not found".to_string(),
        },
    }
}

fn first_version_line(output: &str) -> Option<String> {
    output
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| line.replace('|', "\\|"))
}

/// Formats tool check results as a GitHub-flavored Markdown table.
pub fn format_markdown_table(statuses: &[ToolStatus]) -> String {
    let mut out = String::from("| Tool | Status | Version |\n| --- | --- | --- |\n");
    for item in statuses {
        let state = if item.available { "found" } else { "missing" };
        out.push_str(&format!(
            "| {} | {} | {} |\n",
            item.name, state, item.version
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_markdown_table() {
        let rows = vec![
            ToolStatus {
                name: "EPUBCheck",
                available: true,
                version: "EPUBCheck v5.1.0".to_string(),
            },
            ToolStatus {
                name: "Typst",
                available: false,
                version: "not found".to_string(),
            },
        ];
        let table = format_markdown_table(&rows);
        assert!(table.contains("| Tool | Status | Version |"));
        assert!(table.contains("| EPUBCheck | found | EPUBCheck v5.1.0 |"));
        assert!(table.contains("| Typst | missing | not found |"));
    }

    #[test]
    fn test_first_version_line_escapes_pipes() {
        assert_eq!(
            first_version_line("\n  pandoc 3.1 | dev  \nsecond line"),
            Some("pandoc 3.1 \\| dev".to_string())
        );
        assert_eq!(first_version_line("   \n  "), None);
    }
}
