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
        title: Some("Typst Book".into()),
        authors: vec!["Author".into()],
        toc: true,
        ..Default::default()
    }
}

const SAMPLE_TYP: &str = r#"= Introduction <intro>

Hello *bold* and _italic_ world with `inline_code`.

Inline math $E = m c^2$ and display math:

$ sum_(i=1)^n i = (n(n+1))/2 $

- First bullet
- Second bullet

+ Ordered one
+ Ordered two

/ Term: Explanation here

```rust
fn hello() -> &'static str { "hi" }
```

See #link("https://example.com")[Example].

#table(
  columns: 2,
  table.header([Key], [Value]),
  [Alpha], [Beta],
)
"#;

#[test]
fn typst_compiles_to_epub_html_and_docx_with_math_and_table() {
    set_epoch();
    let d = tmpdir("typst-formats");
    write(&d, "ch1.typ", SAMPLE_TYP);

    // 1. Typst -> EPUB
    let epub_out = d.join("out.epub");
    let s_epub = convert(&opts(&d.join("ch1.typ"), &epub_out)).unwrap();
    assert_eq!(s_epub.chapters, 1);
    let mut z = zip::ZipArchive::new(std::fs::File::open(&epub_out).unwrap()).unwrap();
    let mut ch = String::new();
    z.by_name("OEBPS/text/ch0001.xhtml")
        .unwrap()
        .read_to_string(&mut ch)
        .unwrap();
    assert!(ch.contains("Introduction"));
    assert!(ch.contains("<strong>bold</strong>"));
    assert!(ch.contains("<em>italic</em>"));
    assert!(ch.contains("<table>"));
    assert!(ch.contains("Alpha"));
    assert!(ch.contains("https://example.com"));

    // 2. Typst -> Single HTML
    let html_out = d.join("out.html");
    let mut o_html = opts(&d.join("ch1.typ"), &html_out);
    o_html.format = Some("single-html".into());
    let s_html = convert(&o_html).unwrap();
    assert_eq!(s_html.chapters, 1);
    let html = std::fs::read_to_string(&html_out).unwrap();
    assert!(html.contains("Introduction"));
    assert!(html.contains("<table>"));
    assert!(html.contains("Alpha"));

    // 3. Typst -> DOCX
    let docx_out = d.join("out.docx");
    let mut o_docx = opts(&d.join("ch1.typ"), &docx_out);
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
    assert!(doc_xml.contains("Alpha"));
}

#[test]
fn typst_from_override_reads_non_typ_extension() {
    set_epoch();
    let d = tmpdir("typst-from");
    write(&d, "chapter.txt", "= Forced Typst\n\n*Strong* text.\n");

    let out = d.join("forced.html");
    let mut o = opts(&d.join("chapter.txt"), &out);
    o.format = Some("single-html".into());
    o.input_format = Some("typst".into());
    let summary = convert(&o).unwrap();
    assert_eq!(summary.chapters, 1);
    let html = std::fs::read_to_string(&out).unwrap();
    assert!(html.contains("Forced Typst"));
    assert!(html.contains("<strong>Strong</strong>"));
}

#[test]
fn typst_hostile_scripts_and_deep_nesting_are_neutralized() {
    set_epoch();
    let d = tmpdir("typst-hostile");
    write(
        &d,
        "hostile.typ",
        r#"= Hostile Test

#import "secret.typ": leak
#read("/etc/passwd")
#eval("panic()")
#let x = 42
#link("javascript:alert(1)")[click]

Safe content remains.
"#,
    );

    let out = d.join("hostile.epub");
    let summary = convert(&opts(&d.join("hostile.typ"), &out)).unwrap();
    assert!(
        summary
            .diagnostics
            .iter()
            .any(|diag| diag.code == "typst-eval-unsupported")
    );
    assert!(
        summary
            .diagnostics
            .iter()
            .any(|diag| diag.code == "unsafe-url")
    );

    let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let mut ch = String::new();
    z.by_name("OEBPS/text/ch0001.xhtml")
        .unwrap()
        .read_to_string(&mut ch)
        .unwrap();
    assert!(ch.contains("Safe content remains."));
    assert!(!ch.contains("/etc/passwd"));
    assert!(!ch.contains("javascript:"));

    // Deep nesting exceeding Limits::max_nesting fails cleanly with an error (no stack overflow)
    let mut deep = String::from("leaf");
    for _ in 0..80 {
        deep = format!("#strong[{deep}]");
    }
    write(&d, "deep.typ", &deep);
    let deep_out = d.join("deep.epub");
    let res = convert(&opts(&d.join("deep.typ"), &deep_out));
    assert!(res.is_err(), "deep nesting must be rejected");
}

#[test]
fn typst_parallel_j1_vs_jn_is_byte_identical() {
    set_epoch();
    let d = tmpdir("typst-determinism");
    for i in 1..=6 {
        write(
            &d,
            &format!("ch{i:02}.typ"),
            format!("= Chapter {i}\n\nParagraph in chapter {i} with *bold* and $x_{i}$.\n"),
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
        "-j1 and -j4 EPUB outputs from Typst sources must be byte-identical"
    );
}
