//! Typst *source* writer (S-15: producing `.typ` text is separate from compiling it).
//!
//! Security model (S-14): Typst markup contains a scripting language (`#read(...)`, `#import`).
//! Therefore (1) every text run is escaped with [`typst_escape`], (2) every string argument goes
//! through [`typst_string`], (3) code blocks and inline code are emitted as `#raw("...")` string
//! arguments, never as backtick fences, (4) Typst-notation math containing `#` or `$` is rejected,
//! and (5) raw `typst` content passes only with `RawPolicy::Allow`.

use crate::provider::{BookPlan, ChapterProvider, WriteSummary};
use std::io::{BufWriter, Write};
use std::sync::Arc;
use wdconv_academic::bib::{BibPlacement, RenderedBibEntry, ResolvedBibliography};
use wdconv_academic::crossref::CrossRefMap;
use wdconv_assets::{AssetStore, strip_scheme};
use wdconv_core::{Direction, Error, RawPolicy, Report, Result};
use wdconv_ir::*;

#[derive(Debug, Clone)]
pub struct TypstOptions {
    pub raw: RawPolicy,
    /// Directory prefix used in `#image("<prefix><name>")` references.
    pub asset_prefix: String,
    pub toc: bool,
    /// M08: number of parallel parse workers (0 = auto, 1 = sequential).
    pub jobs: usize,
    /// M20: pre-computed cross-chapter reference index.
    pub crossref: Option<Arc<CrossRefMap>>,
    /// M21: pre-resolved citation and bibliography table.
    pub bibliography: Option<Arc<ResolvedBibliography>>,
}

impl Default for TypstOptions {
    fn default() -> Self {
        TypstOptions {
            raw: RawPolicy::Strip,
            asset_prefix: "assets/".into(),
            toc: false,
            jobs: 1,
            crossref: None,
            bibliography: None,
        }
    }
}

/// Escape text for Typst *markup* mode.
pub fn typst_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    let mut prev: Option<char> = None;
    for c in s.chars() {
        let special = matches!(
            c,
            '\\' | '#'
                | '$'
                | '*'
                | '_'
                | '`'
                | '@'
                | '<'
                | '>'
                | '['
                | ']'
                | '~'
                | '/'
                | '-'
                | '+'
                | '='
        ) || (c == '.' && prev.is_some_and(|p| p.is_ascii_digit()));
        if special {
            out.push('\\');
        }
        out.push(c);
        prev = Some(c);
    }
    out
}

/// A Typst string literal (for function arguments).
pub fn typst_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn werr(e: std::io::Error) -> Error {
    Error::Write(e.to_string())
}

struct T<'r, 'w> {
    out: &'w mut dyn Write,
    report: &'r Report,
    source: &'r str,
    opts: &'r TypstOptions,
    close: Vec<(TagKind, String)>,
    code: Option<(String, String)>,
    img: Option<(String, String)>,
    latex_noted: bool,
    chapter_index: usize,
    in_cite_cluster: bool,
    cite_cluster_index: usize,
}

impl T<'_, '_> {
    fn w(&mut self, s: &str) -> Result<()> {
        self.out.write_all(s.as_bytes()).map_err(werr)
    }
    fn open(&mut self, k: TagKind, open: &str, close: &str) -> Result<()> {
        self.w(open)?;
        self.close.push((k, close.to_string()));
        Ok(())
    }
    fn start(&mut self, tag: Tag<'_>) -> Result<()> {
        let k = tag.kind();
        if self.img.is_some() {
            self.close.push((k, String::new()));
            return Ok(());
        }
        match tag {
            Tag::Paragraph => self.open(k, "", "\n\n"),
            Tag::Plain => self.open(k, "", ""),
            Tag::Heading { level, .. } => self.open(
                k,
                &format!("#heading(level: {})[", level.clamp(1, 6)),
                "]\n\n",
            ),
            Tag::BlockQuote => self.open(k, "#quote(block: true)[", "]\n\n"),
            Tag::Callout(_) => self.open(k, "#block(inset: 8pt, stroke: (left: 2pt))[", "]\n\n"),
            Tag::CodeBlock { lang, .. } => {
                self.code = Some((lang.to_string(), String::new()));
                self.close.push((k, String::new()));
                Ok(())
            }
            Tag::List { start: None } => self.open(k, "#list(", ")\n\n"),
            Tag::List { start: Some(n) } => self.open(k, &format!("#enum(start: {n}, "), ")\n\n"),
            Tag::ListItem { checked } => {
                let mark = match checked {
                    Some(true) => "\u{2611} ",
                    Some(false) => "\u{2610} ",
                    None => "",
                };
                self.open(k, &format!("[{mark}"), "],")
            }
            Tag::DefinitionList => self.open(k, "#terms(", ")\n\n"),
            Tag::DefinitionTerm => self.open(k, "terms.item([", "], "),
            Tag::DefinitionDef => self.open(k, "[", "]),"),
            Tag::LineBlock => self.open(k, "#block[", "]\n\n"),
            Tag::Line => self.open(k, "", " \\\n"),
            Tag::Table { aligns, .. } => {
                let n = aligns.len().max(1);
                let al: Vec<&str> = (0..n)
                    .map(|i| match aligns.get(i) {
                        Some(Align::Left) => "left",
                        Some(Align::Center) => "center",
                        Some(Align::Right) => "right",
                        _ => "auto",
                    })
                    .collect();
                self.open(
                    k,
                    &format!("#table(columns: {n}, align: ({},), ", al.join(", ")),
                    ")\n\n",
                )
            }
            Tag::TableHead => self.open(k, "table.header(", "),"),
            Tag::TableFoot => self.open(k, "table.footer(", "),"),
            Tag::TableBody | Tag::TableRow => self.open(k, "", ""),
            Tag::TableCell {
                colspan, rowspan, ..
            } => self.open(
                k,
                &format!("table.cell(colspan: {colspan}, rowspan: {rowspan})["),
                "],",
            ),
            Tag::Caption => self.open(k, "#text(size: 0.9em, style: \"italic\")[", "]\n\n"),
            Tag::Div { .. } | Tag::Figure { .. } => self.open(k, "#block[", "]\n\n"),
            Tag::FootnoteDefinition { label } => self.open(
                k,
                &format!(
                    "#block(inset: (left: 1em))[#super[{}] ",
                    typst_escape(label)
                ),
                "]\n\n",
            ),
            Tag::Emphasis => self.open(k, "#emph[", "]"),
            Tag::Strong => self.open(k, "#strong[", "]"),
            Tag::Strikethrough => self.open(k, "#strike[", "]"),
            Tag::Superscript => self.open(k, "#super[", "]"),
            Tag::Subscript => self.open(k, "#sub[", "]"),
            Tag::Underline => self.open(k, "#underline[", "]"),
            Tag::SmallCaps => self.open(k, "#smallcaps[", "]"),
            Tag::Link { url, .. } => {
                if url.is_empty()
                    || !wdconv_core::text::url_is_safe(url)
                    || (!url.starts_with('#') && !wdconv_core::text::url_has_scheme(url))
                {
                    // relative/unsafe links have no target in a single PDF: keep the text only
                    self.open(k, "", "")
                } else if url.starts_with('#') {
                    self.open(k, "", "")
                } else {
                    self.open(k, &format!("#link({})[", typst_string(url)), "]")
                }
            }
            Tag::Image { url, .. } => {
                self.img = Some((url.to_string(), String::new()));
                self.close.push((k, String::new()));
                Ok(())
            }
            Tag::Span { .. } => self.open(k, "#[", "]"),
            Tag::CiteCluster => {
                if self.opts.bibliography.is_some() {
                    self.in_cite_cluster = true;
                    self.open(k, "", "")
                } else {
                    self.open(k, "#[", "]")
                }
            }
            Tag::Quoted(QuoteKind::Double) => self.open(k, "\u{201C}", "\u{201D}"),
            Tag::Quoted(QuoteKind::Single) => self.open(k, "\u{2018}", "\u{2019}"),
            Tag::Ruby => self.open(k, "", ""),
            Tag::RubyText => self.open(k, "(", ")"),
        }
    }
}

impl T<'_, '_> {
    fn end(&mut self, kind: TagKind) -> Result<()> {
        let (k, close) = self
            .close
            .pop()
            .ok_or_else(|| Error::Write("unbalanced stream: End without Start".into()))?;
        if k != kind {
            return Err(Error::Write(format!(
                "unbalanced stream: expected End({k:?}), found End({kind:?})"
            )));
        }
        if kind == TagKind::CodeBlock {
            if let Some((lang, text)) = self.code.take() {
                let l = if lang.is_empty() {
                    String::new()
                } else {
                    format!("lang: {}, ", typst_string(&lang))
                };
                return self.w(&format!(
                    "#raw(block: true, {l}{})\n\n",
                    typst_string(text.trim_end_matches('\n'))
                ));
            }
        }
        if kind == TagKind::Image {
            if let Some((url, alt)) = self.img.take() {
                return match strip_scheme(&url) {
                    Some(name) => {
                        let path = format!("{}{}", self.opts.asset_prefix, name);
                        self.w(&format!(
                            "#image({}, alt: {})",
                            typst_string(&path),
                            typst_string(&alt)
                        ))
                    }
                    None => self.w(&format!("#emph[{}]", typst_escape(&alt))),
                };
            }
        }
        if self.img.is_some() {
            return Ok(());
        }
        if kind == TagKind::CiteCluster && self.in_cite_cluster {
            self.in_cite_cluster = false;
            let idx = self.cite_cluster_index;
            self.cite_cluster_index += 1;
            if let Some(resolved) = self
                .opts
                .bibliography
                .as_deref()
                .and_then(|b| b.get_cluster(self.chapter_index, idx))
            {
                return self.w(&typst_escape(&resolved.plain));
            }
            return Ok(());
        }
        self.w(&close)
    }

    fn atom(&mut self, a: Atom<'_>) -> Result<()> {
        if let Some((_, alt)) = self.img.as_mut() {
            match a {
                Atom::Text(t) => alt.push_str(t),
                Atom::Code { text, .. } => alt.push_str(text),
                Atom::SoftBreak | Atom::HardBreak => alt.push(' '),
                _ => {}
            }
            return Ok(());
        }
        if let Some((_, text)) = self.code.as_mut() {
            if let Atom::Text(t) = a {
                text.push_str(t);
            }
            return Ok(());
        }
        match a {
            Atom::Text(t) => self.w(&typst_escape(t)),
            Atom::Code { text, .. } => self.w(&format!("#raw({})", typst_string(text))),
            Atom::SoftBreak => self.w("\n"),
            Atom::HardBreak => self.w(" \\\n"),
            Atom::Rule => self.w("#line(length: 100%)\n\n"),
            Atom::Math {
                notation,
                display,
                source,
            } => {
                let safe = !source.contains(['#', '$']);
                if notation == MathNotation::Typst && safe {
                    if display {
                        self.w(&format!("$ {source} $"))
                    } else {
                        self.w(&format!("${source}$"))
                    }
                } else if notation == MathNotation::Latex && safe {
                    match wdconv_academic::math::latex_to_typst(source, display) {
                        Ok(typst_math) => self.w(&typst_math),
                        Err(_) => {
                            self.report.warn(
                                "math-unsupported",
                                self.source,
                                format!("unsupported LaTeX math: {source}"),
                            );
                            self.w(&format!("#raw({})", typst_string(source)))
                        }
                    }
                } else {
                    if !safe {
                        self.report.warn(
                            "math-typst-rejected",
                            self.source,
                            "Typst math containing `#` or `$` rejected (code injection guard)",
                        );
                    } else if !self.latex_noted {
                        self.report.info(
                            "math-source",
                            self.source,
                            "math emitted as literal source",
                        );
                        self.latex_noted = true;
                    }
                    self.w(&format!("#raw({})", typst_string(source)))
                }
            }
            Atom::RawInline { format, text } | Atom::RawBlock { format, text } => {
                if format == "typst" && self.opts.raw == RawPolicy::Allow {
                    self.w(text)
                } else {
                    self.report.warn(
                        "raw-dropped",
                        self.source,
                        format!("raw {format} content dropped"),
                    );
                    Ok(())
                }
            }
            Atom::FootnoteReference(l) => self.w(&format!("#super[{}]", typst_escape(l))),
            Atom::Citation(c) => {
                if let Some(bib) = self.opts.bibliography.as_deref() {
                    if self.in_cite_cluster {
                        return Ok(());
                    }
                    let idx = self.cite_cluster_index;
                    self.cite_cluster_index += 1;
                    if let Some(resolved) = bib.get_cluster(self.chapter_index, idx) {
                        self.w(&typst_escape(&resolved.plain))
                    } else {
                        self.w(&format!(
                            "[{}]",
                            typst_escape(c.key).replace('[', "\\[").replace(']', "\\]")
                        ))
                    }
                } else {
                    self.w(&format!(
                        "[{}]",
                        typst_escape(c.key).replace('[', "\\[").replace(']', "\\]")
                    ))
                }
            }
        }
    }
}

/// Write the whole book as one Typst source file.
pub fn write_typst(
    provider: &dyn ChapterProvider,
    plan: &BookPlan,
    assets: &AssetStore,
    opts: &TypstOptions,
    report: &Report,
    out: &mut dyn Write,
) -> Result<WriteSummary> {
    if plan.chapters.is_empty() {
        return Err(Error::Write("no chapters to write".into()));
    }
    let mut w = BufWriter::with_capacity(64 * 1024, out);
    let lang = {
        let p = plan
            .meta
            .language
            .split('-')
            .next()
            .unwrap_or("en")
            .to_ascii_lowercase();
        if (2..=3).contains(&p.len()) && p.chars().all(|c| c.is_ascii_lowercase()) {
            p
        } else {
            "en".to_string()
        }
    };
    let authors: Vec<String> = plan.meta.authors.iter().map(|a| typst_string(a)).collect();
    let mut head = format!(
        "#set document(title: {}, author: ({}))\n#set page(paper: \"a4\")\n#set text(lang: {}{})\n#set par(justify: true)\n",
        typst_string(&plan.meta.title),
        if authors.is_empty() {
            String::new()
        } else {
            authors.join(", ") + ","
        },
        typst_string(&lang),
        if plan.meta.direction == Direction::Rtl {
            ", dir: rtl"
        } else {
            ""
        }
    );
    head.push_str(&format!(
        "#align(center)[#text(size: 22pt, weight: \"bold\")[{}]]\n\n",
        typst_escape(&plan.meta.title)
    ));
    if !plan.meta.authors.is_empty() {
        head.push_str(&format!(
            "#align(center)[{}]\n\n",
            typst_escape(&plan.meta.authors.join(", "))
        ));
    }
    if opts.toc {
        head.push_str("#outline()\n\n");
    }
    w.write_all(head.as_bytes()).map_err(werr)?;
    let mut bytes = head.len() as u64;
    let _ = &mut bytes;
    let num_chapters = plan.chapters.len();
    let workers = match opts.jobs {
        0 => std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .min(16),
        n => n,
    };

    if workers <= 1 || num_chapters <= 1 {
        for (i, entry) in plan.chapters.iter().enumerate() {
            crate::provider::inject_delay(i);
            if i > 0 {
                w.write_all(b"#pagebreak(weak: true)\n\n").map_err(werr)?;
            }
            let source = entry.source.display().to_string();
            provider.with_chapter(entry, &mut |ro| {
                let mut t = T {
                    out: &mut w,
                    report,
                    source: &source,
                    opts,
                    close: Vec::new(),
                    code: None,
                    img: None,
                    latex_noted: false,
                    chapter_index: i,
                    in_cite_cluster: false,
                    cite_cluster_index: 0,
                };
                for ev in ro.events {
                    match ev.map_err(|e| Error::Read {
                        source_name: source.clone(),
                        message: e.message,
                    })? {
                        Event::Start(tag) => t.start(tag)?,
                        Event::End(k) => t.end(k)?,
                        Event::Atom(a) => t.atom(a)?,
                    }
                }
                if !t.close.is_empty() {
                    return Err(Error::Read {
                        source_name: source.clone(),
                        message: "event stream ended with unclosed elements".into(),
                    });
                }
                Ok(())
            })?;
            if let Some(bib) = opts.bibliography.as_deref() {
                if bib.placement == BibPlacement::Chapter {
                    let entries = bib.chapter_bibliography(i);
                    if !entries.is_empty() {
                        write_typst_bibliography(&mut w, entries, 2)?;
                    }
                }
            }
        }
    } else {
        let pool_size = workers.min(num_chapters);
        struct ChapterOutput {
            index: usize,
            bytes: Vec<u8>,
        }

        let (job_tx, job_rx) = std::sync::mpsc::sync_channel::<usize>(pool_size * 2);
        let (res_tx, res_rx) = std::sync::mpsc::channel::<Result<ChapterOutput>>();

        std::thread::scope(|s| -> Result<()> {
            let job_rx = std::sync::Arc::new(std::sync::Mutex::new(job_rx));

            for _ in 0..pool_size {
                let job_rx = std::sync::Arc::clone(&job_rx);
                let res_tx = res_tx.clone();

                s.spawn(move || {
                    loop {
                        let idx = {
                            let Ok(guard) = job_rx.lock() else { break };
                            match guard.recv() {
                                Ok(i) => i,
                                Err(_) => break,
                            }
                        };

                        crate::provider::inject_delay(idx);

                        let entry = &plan.chapters[idx];
                        let source = entry.source.display().to_string();
                        let mut bytes = Vec::with_capacity(32 * 1024);

                        let res = provider.with_chapter(entry, &mut |ro| {
                            let mut t = T {
                                out: &mut bytes,
                                report,
                                source: &source,
                                opts,
                                close: Vec::new(),
                                code: None,
                                img: None,
                                latex_noted: false,
                                chapter_index: idx,
                                in_cite_cluster: false,
                                cite_cluster_index: 0,
                            };
                            for ev in ro.events {
                                match ev.map_err(|e| Error::Read {
                                    source_name: source.clone(),
                                    message: e.message,
                                })? {
                                    Event::Start(tag) => t.start(tag)?,
                                    Event::End(k) => t.end(k)?,
                                    Event::Atom(a) => t.atom(a)?,
                                }
                            }
                            if !t.close.is_empty() {
                                return Err(Error::Read {
                                    source_name: source.clone(),
                                    message: "event stream ended with unclosed elements".into(),
                                });
                            }
                            if let Some(bib) = opts.bibliography.as_deref() {
                                if bib.placement == BibPlacement::Chapter {
                                    let entries = bib.chapter_bibliography(idx);
                                    if !entries.is_empty() {
                                        write_typst_bibliography(&mut bytes, entries, 2)?;
                                    }
                                }
                            }
                            Ok(())
                        });

                        let send_res = match res {
                            Ok(()) => res_tx.send(Ok(ChapterOutput { index: idx, bytes })),
                            Err(e) => res_tx.send(Err(e)),
                        };
                        if send_res.is_err() {
                            break;
                        }
                    }
                });
            }
            drop(res_tx);

            let initial_dispatch = (pool_size * 2).min(num_chapters);
            for i in 0..initial_dispatch {
                let _ = job_tx.send(i);
            }
            let mut next_dispatch = initial_dispatch;

            let mut reorder_buf: std::collections::HashMap<usize, ChapterOutput> =
                std::collections::HashMap::new();
            let mut next_commit = 0;
            let mut first_error: Option<Error> = None;

            while next_commit < num_chapters {
                if let Some(ch) = reorder_buf.remove(&next_commit) {
                    if next_commit > 0 {
                        w.write_all(b"#pagebreak(weak: true)\n\n").map_err(werr)?;
                    }
                    w.write_all(&ch.bytes).map_err(werr)?;
                    next_commit += 1;

                    if next_dispatch < num_chapters {
                        let _ = job_tx.send(next_dispatch);
                        next_dispatch += 1;
                    }
                    continue;
                }

                match res_rx.recv() {
                    Ok(Ok(ch)) => {
                        if ch.index == next_commit {
                            if next_commit > 0 {
                                w.write_all(b"#pagebreak(weak: true)\n\n").map_err(werr)?;
                            }
                            w.write_all(&ch.bytes).map_err(werr)?;
                            next_commit += 1;

                            if next_dispatch < num_chapters {
                                let _ = job_tx.send(next_dispatch);
                                next_dispatch += 1;
                            }
                        } else {
                            reorder_buf.insert(ch.index, ch);
                        }
                    }
                    Ok(Err(e)) => {
                        first_error = Some(e);
                        break;
                    }
                    Err(_) => break,
                }
            }

            drop(job_tx);

            if let Some(e) = first_error {
                return Err(e);
            }
            if next_commit < num_chapters {
                return Err(Error::Write("worker pool terminated prematurely".into()));
            }

            Ok(())
        })?;
    }
    if let Some(bib) = opts.bibliography.as_deref() {
        if bib.placement == BibPlacement::Book && !bib.book_bibliography().is_empty() {
            w.write_all(b"#pagebreak(weak: true)\n\n").map_err(werr)?;
            write_typst_bibliography(&mut w, bib.book_bibliography(), 1)?;
        }
    }
    w.flush().map_err(werr)?;
    Ok(WriteSummary {
        chapters: plan.chapters.len(),
        assets: assets.list().len(),
        bytes: 0,
    })
}

fn write_typst_bibliography(
    out: &mut dyn Write,
    entries: &[RenderedBibEntry],
    heading_level: usize,
) -> Result<()> {
    let eqs = "=".repeat(heading_level.clamp(1, 6));
    writeln!(out, "{eqs} References\n").map_err(werr)?;
    for entry in entries {
        writeln!(out, "{}\n", typst_escape(&entry.plain)).map_err(werr)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaping_neutralizes_markup_and_code() {
        let e =
            typst_escape("#read(\"/etc/passwd\") $x$ *b* _i_ `c` @ref <l> [a] // /* - + = 1. a~b");
        // no unescaped special char survives: every special is preceded by a backslash
        let mut prev_backslash = false;
        for c in e.chars() {
            if !prev_backslash
                && matches!(c, '#' | '$' | '*' | '_' | '`' | '@' | '<' | '[' | ']' | '~')
            {
                panic!("unescaped {c:?} in {e}");
            }
            prev_backslash = c == '\\' && !prev_backslash;
        }
        assert_eq!(typst_escape("1.5"), "1\\.5");
        assert_eq!(typst_escape("a\\b"), "a\\\\b");
    }

    #[test]
    fn strings_are_closed_and_escaped() {
        assert_eq!(typst_string("a\"b\\c\nd"), "\"a\\\"b\\\\c\\nd\"");
        assert_eq!(typst_string("\u{1}"), "\"\\u{1}\"");
    }
}
