mod v2_common;

use std::io::Read;
use v2_common::{png, tmpdir, write};
use wdconv::v2::{ConvertOptions, convert};

fn set_epoch() {
    unsafe {
        std::env::set_var("SOURCE_DATE_EPOCH", "1700000000");
    }
}

fn opts(input: &std::path::Path, output: &std::path::Path) -> ConvertOptions {
    ConvertOptions {
        input: input.to_path_buf(),
        output: output.to_path_buf(),
        title: Some("Crossref Test".into()),
        authors: vec!["Tester".into()],
        ..Default::default()
    }
}

#[test]
fn cross_chapter_references_and_counter_progression() {
    set_epoch();
    let d = tmpdir("m20_cross_chapter");
    write(&d, "a.png", png(1));
    write(&d, "b.png", png(2));

    write(
        &d,
        "01_ch1.md",
        "# Chapter One\n\n\
         ![Architecture](a.png){#fig:arch}\n\n\
         Table: Metrics {#tbl:metrics}\n\n\
         | A | B |\n\
         |---|---|\n\
         | 1 | 2 |\n\n\
         $$E = mc^2$$ {#eq:energy}\n\n\
         ```rust {#lst:main}\n\
         fn main() {}\n\
         ```\n",
    );
    write(
        &d,
        "02_ch2.md",
        "# Chapter Two\n\n\
         ![Flow](b.png){#fig:flow}\n\n\
         See [](#fig:arch), [](#tbl:metrics), [](#eq:energy), [](#lst:main), and [the flow](#fig:flow).\n",
    );

    let out_dir = tmpdir("m20_cross_chapter_out");

    // 1. EPUB multi-chapter resolution
    let epub_out = out_dir.join("book.epub");
    let sum = convert(&opts(&d, &epub_out)).unwrap();
    assert!(
        !sum.diagnostics
            .iter()
            .any(|diag| diag.code == "cross-ref-unresolved"),
        "unexpected unresolved diagnostics: {:?}",
        sum.diagnostics
    );

    let mut z = zip::ZipArchive::new(std::fs::File::open(&epub_out).unwrap()).unwrap();
    let mut ch2 = String::new();
    z.by_name("OEBPS/text/ch0002.xhtml")
        .unwrap()
        .read_to_string(&mut ch2)
        .unwrap();

    assert!(
        ch2.contains("href=\"ch0001.xhtml#fig_arch\">Figure 1</a>"),
        "{ch2}"
    );
    assert!(
        ch2.contains("href=\"ch0001.xhtml#tbl_metrics\">Table 1</a>"),
        "{ch2}"
    );
    assert!(
        ch2.contains("href=\"ch0001.xhtml#eq_energy\">Equation 1</a>"),
        "{ch2}"
    );
    assert!(
        ch2.contains("href=\"ch0001.xhtml#lst_main\">Listing 1</a>"),
        "{ch2}"
    );
    assert!(
        ch2.contains("href=\"ch0002.xhtml#fig_flow\">the flow</a>"),
        "{ch2}"
    );

    // 2. Single-page HTML resolution (no chapter prefix)
    let html_out = out_dir.join("book.html");
    convert(&opts(&d, &html_out)).unwrap();
    let html = std::fs::read_to_string(&html_out).unwrap();
    assert!(html.contains("href=\"#fig_arch\">Figure 1</a>"), "{html}");
    assert!(html.contains("href=\"#tbl_metrics\">Table 1</a>"), "{html}");

    // 3. Docsite resolution (.html 0-based chapter prefix)
    let site_out = out_dir.join("site");
    let mut site_opts = opts(&d, &site_out);
    site_opts.format = Some("docsite".into());
    convert(&site_opts).unwrap();
    let site_ch2 = std::fs::read_to_string(site_out.join("ch0001.html")).unwrap();
    assert!(
        site_ch2.contains("href=\"ch0000.html#fig_arch\">Figure 1</a>"),
        "{site_ch2}"
    );
}

#[test]
fn unresolved_crossref_emits_diagnostic_and_question_marks() {
    set_epoch();
    let d = tmpdir("m20_unresolved");
    write(
        &d,
        "01_ch1.md",
        "# Intro\n\nBroken reference [missing](#fig:does-not-exist) here.\n",
    );

    let out = d.join("out/unresolved.epub");
    let sum = convert(&opts(&d, &out)).unwrap();
    assert!(
        sum.diagnostics
            .iter()
            .any(|diag| diag.code == "cross-ref-unresolved"),
        "expected cross-ref-unresolved diagnostic, got: {:?}",
        sum.diagnostics
    );

    let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let mut ch1 = String::new();
    z.by_name("OEBPS/text/ch0001.xhtml")
        .unwrap()
        .read_to_string(&mut ch1)
        .unwrap();
    assert!(ch1.contains("??"), "expected ?? fallback in {ch1}");
}

#[test]
fn crossref_output_is_deterministic() {
    set_epoch();
    let d = tmpdir("m20_determinism");
    write(&d, "a.png", png(7));
    write(&d, "01_ch1.md", "# One\n\n![Pic](a.png){#fig:one}\n");
    write(&d, "02_ch2.md", "# Two\n\nRefer to [](#fig:one).\n");

    let out1 = d.join("out/a.epub");
    let out2 = d.join("out/b.epub");
    convert(&opts(&d, &out1)).unwrap();
    convert(&opts(&d, &out2)).unwrap();
    assert_eq!(std::fs::read(&out1).unwrap(), std::fs::read(&out2).unwrap());
}
