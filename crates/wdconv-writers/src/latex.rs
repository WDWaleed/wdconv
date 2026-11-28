//! Streaming LaTeX (`.tex`) writer consuming IR event streams (M14).

use crate::provider::{BookPlan, ChapterProvider, WriteSeek, WriteSummary};
use std::sync::Arc;
use wdconv_academic::crossref::CrossRefMap;
use wdconv_assets::{AssetStore, strip_scheme};
use wdconv_core::text::url_is_safe;
use wdconv_core::{Error, RawPolicy, Report, Result};
use wdconv_ir::{Align, Atom, CitationMode, Event, MathNotation, QuoteKind, Tag, TagKind};

/// Options for the LaTeX (`.tex`) writer.
#[derive(Debug, Clone)]
pub struct LatexOptions {
    /// Document class (e.g. `"article"`, `"book"`, `"report"`). Defaults to `"article"`.
    pub document_class: String,
    /// Policy for raw HTML/LaTeX content found in sources.
    pub raw: RawPolicy,
    /// Include `\tableofcontents` after `\maketitle`.
    pub toc: bool,
    /// M20: pre-computed cross-chapter reference index.
    pub crossref: Option<Arc<CrossRefMap>>,
}

impl Default for LatexOptions {
    fn default() -> Self {
        Self {
            document_class: "article".to_string(),
            raw: RawPolicy::Strip,
            toc: false,
            crossref: None,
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

/// Sanitize a LaTeX `\label` / `\hyperref` identifier (allows `:`).
fn sanitize_label(s: &str, fallback: &str) -> String {
    let clean: String = s
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(*c, '-' | '_' | ':'))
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

/// Streaming IR -> LaTeX renderer for a single chapter.
struct LatexRenderer<'a> {
    out: &'a mut String,
    report: &'a Report,
    source: &'a str,
    raw: RawPolicy,
    has_chapters: bool,
    stack: Vec<(TagKind, &'static str)>,
    in_code_block: bool,
    in_table_cell: bool,
    in_footnote: bool,
    first_cell: bool,
    in_cite_cluster: bool,
    cite_keys: Vec<String>,
    cite_mode: CitationMode,
    img_alt: Option<String>,
    img_url: String,
    /// `(label, chapter_relative_counter)` for each `\footnotemark{}` emitted in this chapter.
    footnote_marks: Vec<(String, usize)>,
    footnote_marks_emitted: usize,
    footnote_counter_rel: usize,
}

impl LatexRenderer<'_> {
    fn w(&mut self, s: &str) {
        self.out.push_str(s);
    }

    /// Adjust LaTeX's `footnote` counter so its chapter-relative value equals `target_rel`.
    fn adjust_footnote_counter(&mut self, target_rel: usize) {
        let delta = (target_rel as isize) - (self.footnote_counter_rel as isize);
        if delta == 1 {
            self.w("\\stepcounter{footnote}\n");
        } else if delta != 0 {
            self.w(&format!("\\addtocounter{{footnote}}{{{delta}}}\n"));
        }
        self.footnote_counter_rel = target_rel;
    }

    fn open(&mut self, kind: TagKind, open: &str, close: &'static str) {
        self.w(open);
        self.stack.push((kind, close));
    }

    fn heading_cmd(&self, level: u8) -> &'static str {
        if self.has_chapters {
            match level {
                1 => "\\chapter{",
                2 => "\\section{",
                3 => "\\subsection{",
                4 => "\\subsubsection{",
                5 => "\\paragraph{",
                _ => "\\subparagraph{",
            }
        } else {
            match level {
                1 => "\\section{",
                2 => "\\subsection{",
                3 => "\\subsubsection{",
                4 => "\\paragraph{",
                _ => "\\subparagraph{",
            }
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        if self.img_alt.is_some() {
            self.stack.push((tag.kind(), ""));
            return;
        }
        let kind = tag.kind();
        match tag {
            Tag::Paragraph => {
                if self.in_table_cell || self.in_footnote {
                    self.open(kind, "", "");
                } else {
                    self.open(kind, "", "\n\n");
                }
            }
            Tag::Plain => {
                if self.in_table_cell || self.in_footnote {
                    self.open(kind, "", "");
                } else {
                    self.open(kind, "", "\n");
                }
            }
            Tag::Heading { level, attr } => {
                let cmd = self.heading_cmd(level.clamp(1, 6));
                let label_suffix = attr
                    .filter(|a| !a.id.is_empty())
                    .map(|a| format!("\\label{{{}}}", sanitize_label(a.id, "sec")))
                    .unwrap_or_default();
                self.w(cmd);
                self.stack.push((kind, "}\n\n"));
                if !label_suffix.is_empty() {
                    // Emit \label right after heading closes? Better: emit after closing brace via pending or inline.
                    // Actually \label inside \section{Title\label{id}} or right after is valid; inside is standard!
                    // Wait: we'll emit \label{id} right after the title text by storing or emitting at start?
                    // Emitting \label{id} at the start of section body or inside {} both work; let's emit it right before `}`?
                    // Simpler: store pending_label or emit `\phantomsection\label{id}`? No, inside `\section{...\label{id}}` is valid, or right after.
                    // Even simpler: `\label{id}` right after `\section{...}`! Wait: `self.stack` only has `&'static str`.
                    // Emitting `\label{id}` inside `\section{\label{id}Title}` is valid in LaTeX!
                    self.w(&label_suffix);
                }
            }
            Tag::BlockQuote | Tag::Callout(_) => {
                self.open(kind, "\\begin{quote}\n", "\\end{quote}\n\n");
            }
            Tag::CodeBlock { .. } => {
                self.in_code_block = true;
                self.open(kind, "\\begin{verbatim}\n", "\n\\end{verbatim}\n\n");
            }
            Tag::List { start: None } => {
                self.open(kind, "\\begin{itemize}\n", "\\end{itemize}\n\n");
            }
            Tag::List { start: Some(n) } => {
                if n == 1 {
                    self.open(kind, "\\begin{enumerate}\n", "\\end{enumerate}\n\n");
                } else {
                    let prev = n.saturating_sub(1);
                    self.open(
                        kind,
                        &format!("\\begin{{enumerate}}\n\\setcounter{{enumi}}{{{prev}}}\n"),
                        "\\end{enumerate}\n\n",
                    );
                }
            }
            Tag::ListItem { checked } => match checked {
                None => self.open(kind, "\\item ", "\n"),
                Some(true) => self.open(kind, "\\item [$\\boxtimes$] ", "\n"),
                Some(false) => self.open(kind, "\\item [$\\square$] ", "\n"),
            },
            Tag::DefinitionList => {
                self.open(kind, "\\begin{description}\n", "\\end{description}\n\n");
            }
            Tag::DefinitionTerm => self.open(kind, "\\item[", "] "),
            Tag::DefinitionDef => self.open(kind, "", "\n"),
            Tag::LineBlock => self.open(kind, "\\begin{verse}\n", "\\end{verse}\n\n"),
            Tag::Line => self.open(kind, "", " \\\\\n"),
            Tag::Table { aligns, .. } => {
                let spec = if aligns.is_empty() {
                    "l".to_string()
                } else {
                    aligns
                        .iter()
                        .map(|a| match a {
                            Align::Center => 'c',
                            Align::Right => 'r',
                            Align::Left | Align::Default => 'l',
                        })
                        .collect()
                };
                self.open(
                    kind,
                    &format!("\\begin{{tabular}}{{{spec}}}\n\\toprule\n"),
                    "\\bottomrule\n\\end{tabular}\n\n",
                );
            }
            Tag::TableHead => self.open(kind, "", "\\midrule\n"),
            Tag::TableBody | Tag::TableFoot => self.open(kind, "", ""),
            Tag::TableRow => {
                self.first_cell = true;
                self.open(kind, "", " \\\\\n");
            }
            Tag::TableCell { .. } => {
                if !self.first_cell {
                    self.w(" & ");
                }
                self.first_cell = false;
                self.in_table_cell = true;
                self.open(kind, "", "");
            }
            Tag::Caption => self.open(kind, "\\emph{", "}\n\n"),
            Tag::Div { attr } | Tag::Figure { attr } | Tag::Span { attr } => {
                if let Some(id) = attr.filter(|a| !a.id.is_empty()).map(|a| a.id) {
                    self.w(&format!("\\label{{{}}}", sanitize_label(id, "id")));
                }
                self.open(kind, "", "");
            }
            Tag::FootnoteDefinition { label } => {
                let target_rel = self
                    .footnote_marks
                    .iter()
                    .find(|(l, _)| l == label)
                    .map(|(_, rel)| *rel)
                    .unwrap_or(self.footnote_marks_emitted);
                self.adjust_footnote_counter(target_rel);
                self.in_footnote = true;
                self.open(kind, "\\footnotetext{", "}\n");
            }
            Tag::Emphasis => self.open(kind, "\\emph{", "}"),
            Tag::Strong => self.open(kind, "\\textbf{", "}"),
            Tag::Strikethrough => self.open(kind, "\\sout{", "}"),
            Tag::Superscript => self.open(kind, "\\textsuperscript{", "}"),
            Tag::Subscript => self.open(kind, "\\textsubscript{", "}"),
            Tag::Underline => self.open(kind, "\\underline{", "}"),
            Tag::SmallCaps => self.open(kind, "\\textsc{", "}"),
            Tag::Quoted(QuoteKind::Double) => self.open(kind, "``", "''"),
            Tag::Quoted(QuoteKind::Single) => self.open(kind, "`", "'"),
            Tag::Link { url, .. } => {
                let u = url.trim();
                if u.is_empty() || !url_is_safe(u) {
                    if !u.is_empty() {
                        self.report.warn(
                            "unsafe-link-stripped",
                            self.source,
                            format!("unsafe link scheme stripped in LaTeX: {u}"),
                        );
                    }
                    self.open(kind, "", "");
                } else if let Some(frag) = u.strip_prefix('#') {
                    let target = sanitize_label(frag, "sec");
                    self.open(kind, &format!("\\hyperref[{target}]{{"), "}");
                } else {
                    self.open(kind, &format!("\\href{{{}}}{{", latex_escape(u)), "}");
                }
            }
            Tag::Image { url, .. } => {
                self.img_url = url.to_string();
                self.img_alt = Some(String::new());
                self.stack.push((kind, ""));
            }
            Tag::Ruby | Tag::RubyText => self.open(kind, "", ""),
            Tag::CiteCluster => {
                self.in_cite_cluster = true;
                self.cite_keys.clear();
                self.cite_mode = CitationMode::Normal;
                self.open(kind, "", "");
            }
        }
    }

    fn end(&mut self, kind: TagKind) -> Result<()> {
        if kind == TagKind::Image {
            self.stack.pop();
            let alt = self.img_alt.take().unwrap_or_default();
            let url = std::mem::take(&mut self.img_url);
            if let Some(name) = strip_scheme(&url) {
                self.w(&format!("\\includegraphics{{assets/{name}}}"));
            } else if !url.is_empty() && !url_is_safe(&url) {
                self.report.warn(
                    "unsafe-image-url",
                    self.source,
                    format!("unsafe image URL stripped in LaTeX: {url}"),
                );
                if !alt.is_empty() {
                    self.w(&latex_escape(&alt));
                }
            } else if !alt.is_empty() {
                self.w(&latex_escape(&alt));
            }
            return Ok(());
        }
        if self.img_alt.is_some() {
            self.stack.pop();
            return Ok(());
        }

        let (k, close) = self
            .stack
            .pop()
            .ok_or_else(|| Error::Write("unbalanced stream: End without Start".into()))?;
        if k != kind {
            return Err(Error::Write(format!(
                "unbalanced stream: expected End({k:?}), found End({kind:?})"
            )));
        }
        if kind == TagKind::CodeBlock {
            self.in_code_block = false;
        } else if kind == TagKind::TableCell {
            self.in_table_cell = false;
        } else if kind == TagKind::FootnoteDefinition {
            self.in_footnote = false;
        } else if kind == TagKind::CiteCluster {
            self.in_cite_cluster = false;
            if !self.cite_keys.is_empty() {
                let keys = self.cite_keys.join(",");
                let cmd = match self.cite_mode {
                    CitationMode::SuppressAuthor => "\\citealt",
                    CitationMode::AuthorOnly => "\\citeauthor",
                    CitationMode::Normal => "\\cite",
                };
                self.w(&format!("{cmd}{{{keys}}}"));
                self.cite_keys.clear();
            }
        }
        self.w(close);
        Ok(())
    }

    fn atom(&mut self, a: Atom<'_>) {
        if let Some(alt) = self.img_alt.as_mut() {
            match a {
                Atom::Text(t) => alt.push_str(t),
                Atom::Code { text, .. } => alt.push_str(text),
                Atom::SoftBreak | Atom::HardBreak => alt.push(' '),
                _ => {}
            }
            return;
        }
        match a {
            Atom::Text(t) => {
                if self.in_code_block {
                    // Neutralize `\end{verbatim}` so hostile code cannot break out of verbatim.
                    self.w(&t.replace("\\end{verbatim}", "\\end{verbatim }"));
                } else {
                    self.w(&latex_escape(t));
                }
            }
            Atom::Code { text, .. } => {
                self.w(&format!("\\texttt{{{}}}", latex_escape(text)));
            }
            Atom::SoftBreak => {
                if self.in_code_block {
                    self.w("\n");
                } else {
                    self.w(" ");
                }
            }
            Atom::HardBreak => self.w(" \\\\\n"),
            Atom::Rule => self.w("\\noindent\\rule{\\textwidth}{0.4pt}\n\n"),
            Atom::Math {
                display,
                source,
                notation,
            } => {
                if notation == MathNotation::Latex {
                    if display {
                        self.w(&format!("\\[\n{source}\n\\]\n\n"));
                    } else {
                        self.w(&format!("${source}$"));
                    }
                } else {
                    self.w(&format!("\\texttt{{{}}}", latex_escape(source)));
                }
            }
            Atom::RawInline { format, text } | Atom::RawBlock { format, text } => match self.raw {
                RawPolicy::Strip => {
                    self.report.warn(
                        "raw-dropped",
                        self.source,
                        format!("raw {format} content dropped"),
                    );
                }
                RawPolicy::Escape => self.w(&latex_escape(text)),
                RawPolicy::Allow => {
                    if matches!(format, "latex" | "tex") {
                        self.w(text);
                    } else {
                        self.w(&latex_escape(text));
                    }
                }
            },
            Atom::FootnoteReference(label) => {
                self.footnote_marks_emitted += 1;
                self.footnote_counter_rel += 1;
                self.footnote_marks
                    .push((label.to_string(), self.footnote_counter_rel));
                self.w("\\footnotemark{}");
            }
            Atom::Citation(c) => {
                let key: String = c
                    .key
                    .chars()
                    .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | ':' | '.'))
                    .collect();
                if self.in_cite_cluster {
                    if !key.is_empty() {
                        if self.cite_keys.is_empty() {
                            self.cite_mode = c.mode;
                        }
                        self.cite_keys.push(key);
                    }
                } else if !key.is_empty() {
                    let cmd = match c.mode {
                        CitationMode::SuppressAuthor => "\\citealt",
                        CitationMode::AuthorOnly => "\\citeauthor",
                        CitationMode::Normal => "\\cite",
                    };
                    self.w(&format!("{cmd}{{{key}}}"));
                }
            }
        }
    }
}

/// Write a book as a LaTeX (`.tex`) document to `sink`.
pub fn write_latex(
    provider: &dyn ChapterProvider,
    plan: &BookPlan,
    assets: &AssetStore,
    opts: &LatexOptions,
    report: &Report,
    sink: &mut dyn WriteSeek,
) -> Result<WriteSummary> {
    if plan.chapters.is_empty() {
        return Err(Error::Write("no chapters to write".into()));
    }

    let has_chapters = matches!(
        opts.document_class.trim().to_ascii_lowercase().as_str(),
        "book" | "report"
    );
    let mut tex = build_preamble(plan, opts);
    tex.push_str("\\begin{document}\n");
    if !plan.meta.title.trim().is_empty() {
        tex.push_str("\\maketitle\n");
    }
    if opts.toc {
        tex.push_str("\\tableofcontents\n");
    }
    tex.push('\n');

    for entry in &plan.chapters {
        let source = entry.source.display().to_string();
        provider.with_chapter(entry, &mut |out| {
            let mut r = LatexRenderer {
                out: &mut tex,
                report,
                source: &source,
                raw: opts.raw,
                has_chapters,
                stack: Vec::new(),
                in_code_block: false,
                in_table_cell: false,
                in_footnote: false,
                first_cell: true,
                in_cite_cluster: false,
                cite_keys: Vec::new(),
                cite_mode: CitationMode::Normal,
                img_alt: None,
                img_url: String::new(),
                footnote_marks: Vec::new(),
                footnote_marks_emitted: 0,
                footnote_counter_rel: 0,
            };
            for ev in out.events {
                match ev.map_err(|e| Error::Read {
                    source_name: source.clone(),
                    message: e.message,
                })? {
                    Event::Start(t) => r.start(t),
                    Event::End(k) => r.end(k)?,
                    Event::Atom(a) => r.atom(a),
                }
            }
            if !r.stack.is_empty() {
                return Err(Error::Read {
                    source_name: source.clone(),
                    message: "event stream ended with unclosed elements".into(),
                });
            }
            r.adjust_footnote_counter(r.footnote_marks_emitted);
            Ok(())
        })?;
    }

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

    #[test]
    fn renders_headings_booktabs_math_footnotes_and_verbatim() {
        use std::io::Cursor;
        use wdconv_ir::{ChapterMeta, ReadOutput};

        struct SampleProvider;
        impl ChapterProvider for SampleProvider {
            fn with_chapter(
                &self,
                _entry: &ChapterEntry,
                f: &mut dyn FnMut(ReadOutput<'_>) -> Result<()>,
            ) -> Result<()> {
                let aligns = [Align::Left, Align::Center, Align::Right];
                let events = [
                    Ok(Event::Start(Tag::Heading {
                        level: 1,
                        attr: None,
                    })),
                    Ok(Event::Atom(Atom::Text("Intro"))),
                    Ok(Event::End(TagKind::Heading)),
                    Ok(Event::Start(Tag::Paragraph)),
                    Ok(Event::Atom(Atom::Math {
                        display: false,
                        source: "x^2 + y^2",
                        notation: MathNotation::Latex,
                    })),
                    Ok(Event::Atom(Atom::FootnoteReference("1"))),
                    Ok(Event::End(TagKind::Paragraph)),
                    Ok(Event::Start(Tag::Table {
                        aligns: &aligns,
                        attr: None,
                    })),
                    Ok(Event::Start(Tag::TableHead)),
                    Ok(Event::Start(Tag::TableRow)),
                    Ok(Event::Start(Tag::TableCell {
                        align: Align::Default,
                        colspan: 1,
                        rowspan: 1,
                        header: true,
                    })),
                    Ok(Event::Atom(Atom::Text("A"))),
                    Ok(Event::End(TagKind::TableCell)),
                    Ok(Event::Start(Tag::TableCell {
                        align: Align::Default,
                        colspan: 1,
                        rowspan: 1,
                        header: true,
                    })),
                    Ok(Event::Atom(Atom::Text("B"))),
                    Ok(Event::End(TagKind::TableCell)),
                    Ok(Event::Start(Tag::TableCell {
                        align: Align::Default,
                        colspan: 1,
                        rowspan: 1,
                        header: true,
                    })),
                    Ok(Event::Atom(Atom::Text("C"))),
                    Ok(Event::End(TagKind::TableCell)),
                    Ok(Event::End(TagKind::TableRow)),
                    Ok(Event::End(TagKind::TableHead)),
                    Ok(Event::End(TagKind::Table)),
                    Ok(Event::Start(Tag::CodeBlock {
                        lang: "tex",
                        attr: None,
                    })),
                    Ok(Event::Atom(Atom::Text("code \\end{verbatim} end"))),
                    Ok(Event::End(TagKind::CodeBlock)),
                    Ok(Event::Start(Tag::FootnoteDefinition { label: "1" })),
                    Ok(Event::Start(Tag::Paragraph)),
                    Ok(Event::Atom(Atom::Text("Note"))),
                    Ok(Event::End(TagKind::Paragraph)),
                    Ok(Event::End(TagKind::FootnoteDefinition)),
                ];
                f(ReadOutput {
                    meta: ChapterMeta::default(),
                    events: Box::new(events.into_iter()),
                })
            }
        }

        let plan = BookPlan {
            meta: Metadata::default(),
            chapters: vec![ChapterEntry {
                source: PathBuf::from("ch1.md"),
                dirs: vec![],
                stem: "ch1".into(),
                index: 0,
                byte_range: None,
            }],
        };
        let mut buf = Cursor::new(Vec::new());
        write_latex(
            &SampleProvider,
            &plan,
            &AssetStore::new(),
            &LatexOptions {
                document_class: "book".into(),
                ..Default::default()
            },
            &Report::new(),
            &mut buf,
        )
        .unwrap();
        let tex = String::from_utf8(buf.into_inner()).unwrap();
        assert!(tex.contains("\\chapter{Intro}"));
        assert!(tex.contains("$x^2 + y^2$"));
        assert!(tex.contains("\\footnotemark{}"));
        assert!(tex.contains("\\footnotetext{Note}"));
        assert!(tex.contains("\\begin{tabular}{lcr}\n\\toprule"));
        assert!(tex.contains("A & B & C \\\\"));
        assert!(tex.contains("\\midrule"));
        assert!(tex.contains("\\bottomrule"));
        assert!(tex.contains("\\end{verbatim }"));
    }

    #[test]
    fn multi_footnotes_adjust_counter_for_each_footnotetext() {
        use std::io::Cursor;
        use wdconv_ir::{ChapterMeta, ReadOutput};

        struct MultiFootnoteProvider;
        impl ChapterProvider for MultiFootnoteProvider {
            fn with_chapter(
                &self,
                _entry: &ChapterEntry,
                f: &mut dyn FnMut(ReadOutput<'_>) -> Result<()>,
            ) -> Result<()> {
                let events = [
                    Ok(Event::Start(Tag::Paragraph)),
                    Ok(Event::Atom(Atom::Text("One"))),
                    Ok(Event::Atom(Atom::FootnoteReference("a"))),
                    Ok(Event::Atom(Atom::Text(" Two"))),
                    Ok(Event::Atom(Atom::FootnoteReference("b"))),
                    Ok(Event::Atom(Atom::Text(" Three"))),
                    Ok(Event::Atom(Atom::FootnoteReference("c"))),
                    Ok(Event::End(TagKind::Paragraph)),
                    Ok(Event::Start(Tag::FootnoteDefinition { label: "a" })),
                    Ok(Event::Start(Tag::Paragraph)),
                    Ok(Event::Atom(Atom::Text("First note"))),
                    Ok(Event::End(TagKind::Paragraph)),
                    Ok(Event::End(TagKind::FootnoteDefinition)),
                    Ok(Event::Start(Tag::FootnoteDefinition { label: "b" })),
                    Ok(Event::Start(Tag::Paragraph)),
                    Ok(Event::Atom(Atom::Text("Second note"))),
                    Ok(Event::End(TagKind::Paragraph)),
                    Ok(Event::End(TagKind::FootnoteDefinition)),
                    Ok(Event::Start(Tag::FootnoteDefinition { label: "c" })),
                    Ok(Event::Start(Tag::Paragraph)),
                    Ok(Event::Atom(Atom::Text("Third note"))),
                    Ok(Event::End(TagKind::Paragraph)),
                    Ok(Event::End(TagKind::FootnoteDefinition)),
                ];
                f(ReadOutput {
                    meta: ChapterMeta::default(),
                    events: Box::new(events.into_iter()),
                })
            }
        }

        let plan = BookPlan {
            meta: Metadata::default(),
            chapters: vec![ChapterEntry {
                source: PathBuf::from("ch1.md"),
                dirs: vec![],
                stem: "ch1".into(),
                index: 0,
                byte_range: None,
            }],
        };
        let mut buf = Cursor::new(Vec::new());
        write_latex(
            &MultiFootnoteProvider,
            &plan,
            &AssetStore::new(),
            &LatexOptions::default(),
            &Report::new(),
            &mut buf,
        )
        .unwrap();
        let tex = String::from_utf8(buf.into_inner()).unwrap();
        assert!(
            tex.contains("\\addtocounter{footnote}{-2}\n\\footnotetext{First note}"),
            "expected -2 counter adjustment before first footnotetext, got:\n{tex}"
        );
        assert!(
            tex.contains("\\stepcounter{footnote}\n\\footnotetext{Second note}"),
            "expected stepcounter before second footnotetext, got:\n{tex}"
        );
        assert!(
            tex.contains("\\stepcounter{footnote}\n\\footnotetext{Third note}"),
            "expected stepcounter before third footnotetext, got:\n{tex}"
        );
    }
}
