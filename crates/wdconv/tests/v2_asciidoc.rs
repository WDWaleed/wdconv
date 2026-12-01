#![allow(unsafe_code)]
#[path = "v2_common/mod.rs"]
mod v2_common;
use std::io::Read;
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
        title: Some("AsciiDoc Book".into()),
        authors: vec!["Author".into()],
        toc: true,
        ..Default::default()
    }
}

const SAMPLE_ADOC: &str = r#"= AsciiDoc Guide
Jane Doe
:lang-name: Rust

[[intro]]
== Introduction

Welcome to *{lang-name}* and _AsciiDoc_! See <<details,Details Section>>.

NOTE: Keep inputs confined.

[WARNING]
====
Check untrusted includes.
====

image::cover.png[Cover Image]

[source,rust]
----
fn greet() { println!("hi"); }
----

|===
| Feature | Status

| Tables | Ready
| Callouts | Ready
|===

[[details]]
== Details Section

Inline math stem:[a^2 + b^2 = c^2].
"#;

#[test]
fn asciidoc_compiles_to_epub_docx_and_latex() {
    set_epoch();
    let d = tmpdir("adoc-formats");
    // Minimal 1x1 PNG header bytes
    std::fs::write(d.join("cover.png"), b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR").unwrap();
    write(&d, "guide.adoc", SAMPLE_ADOC);

    // 1. AsciiDoc -> EPUB
    let epub_out = d.join("out.epub");
    let s_epub = convert(&opts(&d.join("guide.adoc"), &epub_out)).unwrap();
    assert_eq!(s_epub.chapters, 1);
    assert_eq!(s_epub.assets, 1);
    let mut z = zip::ZipArchive::new(std::fs::File::open(&epub_out).unwrap()).unwrap();
    let mut ch = String::new();
    z.by_name("OEBPS/text/ch0001.xhtml")
        .unwrap()
        .read_to_string(&mut ch)
        .unwrap();
    assert!(ch.contains("Introduction"));
    assert!(ch.contains("<strong>Rust</strong>"));
    assert!(ch.contains("<em>AsciiDoc</em>"));
    assert!(ch.contains("<table>"));
    assert!(ch.contains("callout"));
    assert!(ch.contains("#details"));

    // 2. AsciiDoc -> DOCX
    let docx_out = d.join("out.docx");
    let mut o_docx = opts(&d.join("guide.adoc"), &docx_out);
    o_docx.format = Some("docx".into());
    let s_docx = convert(&o_docx).unwrap();
    assert_eq!(s_docx.chapters, 1);
    let mut dz = zip::ZipArchive::new(std::fs::File::open(&docx_out).unwrap()).unwrap();
    let mut doc_xml = String::new();
    dz.by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut doc_xml)
        .unwrap();
    assert!(doc_xml.contains("Introduction"));
    assert!(doc_xml.contains("Tables"));

    // 3. AsciiDoc -> LaTeX
    let tex_out = d.join("out.tex");
    let mut o_tex = opts(&d.join("guide.adoc"), &tex_out);
    o_tex.format = Some("latex".into());
    let s_tex = convert(&o_tex).unwrap();
    assert_eq!(s_tex.chapters, 1);
    let tex = std::fs::read_to_string(&tex_out).unwrap();
    assert!(tex.contains("Introduction"));
    assert!(tex.contains("Tables"));
}

#[test]
fn asciidoc_r7_blocks_traversal_symlinks_cycles_and_attr_bombs() {
    set_epoch();
    let d = tmpdir("adoc-r7-sec");
    let book = d.join("book");
    std::fs::create_dir_all(&book).unwrap();

    write(&d, "outside.adoc", "SECRET_OUTSIDE_DATA\n");
    write(&book, "a.adoc", "Alpha line.\ninclude::b.adoc[]\n");
    write(&book, "b.adoc", "Beta line.\ninclude::a.adoc[]\n");

    let mut symlink_tested = false;
    #[cfg(unix)]
    {
        if std::os::unix::fs::symlink(d.join("outside.adoc"), book.join("sym.adoc")).is_ok() {
            symlink_tested = true;
        }
    }
    #[cfg(windows)]
    {
        if std::os::windows::fs::symlink_file(d.join("outside.adoc"), book.join("sym.adoc")).is_ok()
        {
            symlink_tested = true;
        }
    }

    let sym_include = if symlink_tested {
        "include::sym.adoc[]\n"
    } else {
        ""
    };

    let main_src = format!(
        r#"= R7 Security

:x: {{y}}
:y: {{x}}

Recursive attr: {{x}}.

include::../outside.adoc[]
{sym_include}
include::a.adoc[]
"#
    );
    write(&book, "main.adoc", main_src);

    let out = d.join("sec.epub");
    let summary = convert(&opts(&book.join("main.adoc"), &out)).unwrap();

    assert!(
        summary
            .diagnostics
            .iter()
            .any(|diag| diag.code == "asciidoc-include-blocked")
    );
    assert!(
        summary
            .diagnostics
            .iter()
            .any(|diag| diag.code == "asciidoc-include-cycle")
    );
    assert!(
        summary
            .diagnostics
            .iter()
            .any(|diag| diag.code == "asciidoc-attr-depth-exceeded")
    );

    let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let mut ch = String::new();
    z.by_name("OEBPS/text/ch0001.xhtml")
        .unwrap()
        .read_to_string(&mut ch)
        .unwrap();
    assert!(!ch.contains("SECRET_OUTSIDE_DATA"));
    assert!(ch.contains("Alpha line."));
    assert!(ch.contains("Beta line."));

    // Verify wdconv.toml `[input] asciidoc_allow_includes = false`
    write(&book, "good.adoc", "Safe included paragraph.\n");
    write(&book, "cfg_test.adoc", "= Config\n\ninclude::good.adoc[]\n");
    write(
        &book,
        "wdconv.toml",
        "[input]\nasciidoc_allow_includes = false\n",
    );
    let cfg_out = d.join("cfg.epub");
    let mut o_cfg = opts(&book.join("cfg_test.adoc"), &cfg_out);
    o_cfg.config = Some(book.join("wdconv.toml"));
    let cfg_summary = convert(&o_cfg).unwrap();
    assert!(
        cfg_summary
            .diagnostics
            .iter()
            .any(|diag| diag.code == "asciidoc-include-blocked")
    );
}

#[test]
fn asciidoc_parallel_j1_vs_jn_is_byte_identical() {
    set_epoch();
    let d = tmpdir("adoc-determinism");
    for i in 1..=6 {
        write(
            &d,
            &format!("ch{i:02}.adoc"),
            format!("= Chapter {i}\n\nParagraph {i} with *bold* and _italic_.\n"),
        );
    }

    let out_j1 = d.join("j1.epub");
    let mut o1 = opts(&d, &out_j1);
    o1.jobs = Some(1);
    convert(&o1).unwrap();

    let out_j4 = d.join("j4.epub");
    let mut o4 = opts(&d, &out_j4);
    o4.jobs = Some(4);
    convert(&o4).unwrap();

    assert_eq!(
        std::fs::read(&out_j1).unwrap(),
        std::fs::read(&out_j4).unwrap(),
        "-j1 and -j4 EPUB outputs from AsciiDoc sources must be byte-identical"
    );
}
