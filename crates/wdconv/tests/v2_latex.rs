#![allow(unsafe_code)]
#[path = "v2_common/mod.rs"]
mod v2_common;
use v2_common::*;
use wdconv::v2::{ConvertOptions, convert};

fn set_epoch() {
    unsafe {
        std::env::set_var("SOURCE_DATE_EPOCH", "1700000000");
    }
}

fn opts(input: &std::path::Path, out: &std::path::Path) -> ConvertOptions {
    ConvertOptions {
        input: input.to_path_buf(),
        output: out.to_path_buf(),
        ..Default::default()
    }
}

#[test]
fn latex_escaping_headings_tables_and_math() {
    set_epoch();
    let d = tmpdir("latex_core");
    write(
        &d,
        "01.md",
        "# Intro & Overview {#sec:intro}\n\n\
         Specials: \\ { } $ & # ^ _ % ~ < > | \" ` --\n\n\
         Inline math $a^2 + b^2 = c^2$ and display:\n\n\
         $$\\int_0^1 x\\,dx = \\frac{1}{2}$$\n\n\
         | Left | Center | Right |\n|:-----|:------:|------:|\n| 1 | 2 | 3 |\n",
    );
    let out = d.join("out/book.tex");
    convert(&opts(&d, &out)).unwrap();
    let tex = std::fs::read_to_string(&out).unwrap();

    assert!(tex.contains("\\documentclass{article}"));
    assert!(tex.contains("\\section{\\label{sec:intro}Intro \\& Overview}"));
    assert!(tex.contains("\\textbackslash{}"));
    assert!(tex.contains("\\textasciicircum{}"));
    assert!(tex.contains("\\textasciitilde{}"));
    assert!(tex.contains("-{}-"));
    assert!(tex.contains("$a^2 + b^2 = c^2$"));
    assert!(tex.contains("\\[\n\\int_0^1 x\\,dx = \\frac{1}{2}\n\\]"));
    assert!(tex.contains("\\begin{tabular}{lcr}\n\\toprule"));
    assert!(tex.contains("\\midrule"));
    assert!(tex.contains("\\bottomrule"));
}

#[test]
fn latex_book_class_citations_and_labels_refs() {
    set_epoch();
    let d = tmpdir("latex_book");
    write(&d, "wdconv.toml", "[output.latex]\nclass = \"book\"\n");
    write(
        &d,
        "01.md",
        "# Chapter One {#ch:one}\n\n\
         See [Chapter One](#ch:one) and [@smith2024; @jones2023] and [-@smith2024].\n\n\
         Footnote[^1].\n\n[^1]: Footnote body.\n",
    );
    let out = d.join("out/book.tex");
    convert(&opts(&d, &out)).unwrap();
    let tex = std::fs::read_to_string(&out).unwrap();

    assert!(tex.contains("\\documentclass{book}"));
    assert!(tex.contains("\\chapter{\\label{ch:one}Chapter One}"));
    assert!(tex.contains("\\hyperref[ch:one]{Chapter One}"));
    assert!(tex.contains("\\cite{smith2024,jones2023}"));
    assert!(tex.contains("\\citealt{smith2024}"));
    assert!(tex.contains("\\footnotemark{}"));
    assert!(tex.contains("\\footnotetext{Footnote body.}"));
}

#[test]
fn latex_hostile_injection_and_determinism() {
    set_epoch();
    let d = tmpdir("latex_hostile");
    write(
        &d,
        "01.md",
        "<script>alert(1)</script>\n\n\
         Prose \\end{document} \\input{/etc/passwd}\n\n\
         [Bad](javascript:alert(1))\n\n\
         ```tex\n\\end{verbatim}\\write18{id}\n```\n",
    );
    let (a, b) = (d.join("out/a.tex"), d.join("out/b.tex"));
    convert(&opts(&d, &a)).unwrap();
    convert(&opts(&d, &b)).unwrap();

    let tex_a = std::fs::read_to_string(&a).unwrap();
    let tex_b = std::fs::read_to_string(&b).unwrap();
    assert_eq!(tex_a, tex_b, "LaTeX output must be deterministic");

    assert!(!tex_a.contains("<script>"));
    assert!(!tex_a.contains("javascript:"));
    assert!(tex_a.contains("\\textbackslash{}end\\{document\\}"));
    assert!(tex_a.contains("\\textbackslash{}input\\{/etc/passwd\\}"));
    assert!(tex_a.contains("\\end{verbatim }"));
}

#[test]
fn latex_lualatex_compiler_oracle_if_available() {
    let Ok(status) = std::process::Command::new("lualatex")
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
    else {
        eprintln!("lualatex not found in PATH; skipping compiler oracle test");
        return;
    };
    if !status.success() {
        eprintln!("lualatex --version failed; skipping compiler oracle test");
        return;
    }

    set_epoch();
    let d = tmpdir("latex_oracle");
    write(
        &d,
        "01.md",
        "# Hello LaTeX\n\nText with **bold**, *italic*, $x^2$, and a table:\n\n\
         | Col A | Col B |\n|---|---|\n| 1 | 2 |\n",
    );
    let tex_path = d.join("out/doc.tex");
    convert(&opts(&d, &tex_path)).unwrap();

    let out_dir = tex_path.parent().unwrap();
    let compile = std::process::Command::new("lualatex")
        .current_dir(out_dir)
        .args(["-interaction=nonstopmode", "-halt-on-error", "doc.tex"])
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "lualatex failed:\n{}\n{}",
        String::from_utf8_lossy(&compile.stdout),
        String::from_utf8_lossy(&compile.stderr)
    );
    assert!(out_dir.join("doc.pdf").is_file());
}
