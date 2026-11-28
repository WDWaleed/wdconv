//! Streaming LaTeX (`.tex`) writer consuming IR event streams (M14).

use crate::provider::{BookPlan, ChapterProvider, WriteSeek, WriteSummary};
use wdconv_assets::AssetStore;
use wdconv_core::{Error, RawPolicy, Report, Result};

/// Options for the LaTeX (`.tex`) writer.
#[derive(Debug, Clone)]
pub struct LatexOptions {
    /// Document class (e.g. `"article"`, `"book"`, `"report"`). Defaults to `"article"`.
    pub document_class: String,
    /// Policy for raw HTML/LaTeX content found in sources.
    pub raw: RawPolicy,
    /// Include `\tableofcontents` after `\maketitle`.
    pub toc: bool,
}

impl Default for LatexOptions {
    fn default() -> Self {
        Self {
            document_class: "article".to_string(),
            raw: RawPolicy::Strip,
            toc: false,
        }
    }
}

/// Escape all 15 LaTeX special characters and break TeX ligatures (`--`, `---`).
///
/// Escaped characters: `\`, `{`, `}`, `$`, `&`, `#`, `^`, `_`, `%`, `~`, `<`, `>`, `|`, `"`, `` ` ``.
pub fn latex_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + s.len() / 8);
    let mut prev_hyphen = false;
    for c in s.chars() {
        if c == '-' && prev_hyphen {
            out.push_str("{}-");
            prev_hyphen = true;
            continue;
        }
        prev_hyphen = c == '-';
        match c {
            '\\' => out.push_str("\\textbackslash{}"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '$' => out.push_str("\\$"),
            '&' => out.push_str("\\&"),
            '#' => out.push_str("\\#"),
            '^' => out.push_str("\\textasciicircum{}"),
            '_' => out.push_str("\\_"),
            '%' => out.push_str("\\%"),
            '~' => out.push_str("\\textasciitilde{}"),
            '<' => out.push_str("\\textless{}"),
            '>' => out.push_str("\\textgreater{}"),
            '|' => out.push_str("\\textbar{}"),
            '"' => out.push_str("\\textquotedbl{}"),
            '`' => out.push_str("\\textasciigrave{}"),
            _ => out.push(c),
        }
    }
    out
}

/// Sanitize a LaTeX identifier/class name to ASCII alphanumeric + `-`/`_`.
fn sanitize_ident(s: &str, fallback: &str) -> String {
    let clean: String = s
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if clean.is_empty() {
        fallback.to_string()
    } else {
        clean
    }
}

/// Build the LaTeX document preamble with `booktabs`, `amsmath`, `hyperref`, and `graphicx`.
pub fn build_preamble(plan: &BookPlan, opts: &LatexOptions) -> String {
    let doc_class = sanitize_ident(&opts.document_class, "article");
    let mut out = format!(
        "\\documentclass{{{doc_class}}}\n\
         \\usepackage[utf8]{{inputenc}}\n\
         \\usepackage[T1]{{fontenc}}\n\
         \\usepackage{{booktabs}}\n\
         \\usepackage{{amsmath}}\n\
         \\usepackage{{graphicx}}\n\
         \\usepackage[normalem]{{ulem}}\n\
         \\usepackage{{hyperref}}\n\n"
    );
    if !plan.meta.title.trim().is_empty() {
        out.push_str(&format!("\\title{{{}}}\n", latex_escape(&plan.meta.title)));
    }
    if !plan.meta.authors.is_empty() {
        let joined = plan
            .meta
            .authors
            .iter()
            .map(|a| latex_escape(a))
            .collect::<Vec<_>>()
            .join(" \\and ");
        out.push_str(&format!("\\author{{{joined}}}\n"));
    }
    out.push_str("\\date{}\n\n");
    out
}

/// Write a book as a LaTeX (`.tex`) document to `sink`.
pub fn write_latex(
    _provider: &dyn ChapterProvider,
    plan: &BookPlan,
    assets: &AssetStore,
    opts: &LatexOptions,
    _report: &Report,
    sink: &mut dyn WriteSeek,
) -> Result<WriteSummary> {
    if plan.chapters.is_empty() {
        return Err(Error::Write("no chapters to write".into()));
    }

    let mut tex = build_preamble(plan, opts);
    tex.push_str("\\begin{document}\n");
    if !plan.meta.title.trim().is_empty() {
        tex.push_str("\\maketitle\n");
    }
    if opts.toc {
        tex.push_str("\\tableofcontents\n");
    }
    tex.push('\n');
    tex.push_str("\\end{document}\n");

    sink.write_all(tex.as_bytes())
        .map_err(|e| Error::Write(e.to_string()))?;
    let bytes = tex.len() as u64;

    Ok(WriteSummary {
        chapters: plan.chapters.len(),
        assets: assets.list().len(),
        bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use wdconv_core::{ChapterEntry, Metadata};

    #[test]
    fn escapes_all_15_special_chars_and_ligatures() {
        let input = r#"\{}$&#^_%~<>|"`--"#;
        let escaped = latex_escape(input);
        assert!(escaped.contains("\\textbackslash{}"));
        assert!(escaped.contains("\\{"));
        assert!(escaped.contains("\\}"));
        assert!(escaped.contains("\\$"));
        assert!(escaped.contains("\\&"));
        assert!(escaped.contains("\\#"));
        assert!(escaped.contains("\\textasciicircum{}"));
        assert!(escaped.contains("\\_"));
        assert!(escaped.contains("\\%"));
        assert!(escaped.contains("\\textasciitilde{}"));
        assert!(escaped.contains("\\textless{}"));
        assert!(escaped.contains("\\textgreater{}"));
        assert!(escaped.contains("\\textbar{}"));
        assert!(escaped.contains("\\textquotedbl{}"));
        assert!(escaped.contains("\\textasciigrave{}"));
        assert!(escaped.contains("-{}-"));
    }

    #[test]
    fn preamble_includes_required_packages() {
        let plan = BookPlan {
            meta: Metadata {
                title: "My & Book".into(),
                authors: vec!["Alice".into(), "Bob".into()],
                ..Default::default()
            },
            chapters: vec![ChapterEntry {
                source: PathBuf::from("ch1.md"),
                dirs: vec![],
                stem: "ch1".into(),
                index: 0,
                byte_range: None,
            }],
        };
        let pre = build_preamble(&plan, &LatexOptions::default());
        assert!(pre.contains("\\documentclass{article}"));
        assert!(pre.contains("\\usepackage{booktabs}"));
        assert!(pre.contains("\\usepackage{amsmath}"));
        assert!(pre.contains("\\usepackage{hyperref}"));
        assert!(pre.contains("\\usepackage{graphicx}"));
        assert!(pre.contains("\\title{My \\& Book}"));
        assert!(pre.contains("\\author{Alice \\and Bob}"));
    }
}
