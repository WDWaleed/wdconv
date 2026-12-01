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
        title: Some("Notebook Book".into()),
        authors: vec!["Author".into()],
        toc: true,
        ..Default::default()
    }
}

const SAMPLE_IPYNB: &str = r##"{
  "nbformat": 4,
  "nbformat_minor": 5,
  "metadata": {
    "kernelspec": { "language": "python" },
    "title": "Data Analysis"
  },
  "cells": [
    {
      "cell_type": "markdown",
      "source": ["# Notebook Title\n", "\n", "Intro with *emphasis* and **strong**.\n"]
    },
    {
      "cell_type": "code",
      "source": ["import math\n", "print(math.pi)\n"],
      "outputs": [
        {
          "output_type": "stream",
          "text": ["\u001b[32m3.14159\u001b[0m\n"]
        },
        {
          "output_type": "display_data",
          "data": {
            "image/png": "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
          }
        }
      ]
    }
  ]
}"##;

#[test]
fn ipynb_compiles_to_epub_html_and_docx_with_embedded_plot() {
    set_epoch();
    let d = tmpdir("ipynb-formats");
    write(&d, "analysis.ipynb", SAMPLE_IPYNB);

    // 1. ipynb -> EPUB
    let epub_out = d.join("out.epub");
    let s_epub = convert(&opts(&d.join("analysis.ipynb"), &epub_out)).unwrap();
    assert_eq!(s_epub.chapters, 1);
    assert_eq!(s_epub.assets, 1);

    let mut z = zip::ZipArchive::new(std::fs::File::open(&epub_out).unwrap()).unwrap();
    let mut ch = String::new();
    z.by_name("OEBPS/text/ch0001.xhtml")
        .unwrap()
        .read_to_string(&mut ch)
        .unwrap();
    assert!(ch.contains("Notebook Title"));
    assert!(ch.contains("3.14159"));
    assert!(!ch.contains('\x1b'));
    assert!(ch.contains("images/"));

    let has_png = (0..z.len()).any(|i| {
        z.by_index(i)
            .unwrap()
            .name()
            .unwrap()
            .starts_with("OEBPS/images/")
    });
    assert!(has_png, "expected content-hashed PNG inside OEBPS/images/");

    // 2. ipynb -> Single HTML
    let html_out = d.join("out.html");
    let mut o_html = opts(&d.join("analysis.ipynb"), &html_out);
    o_html.format = Some("single-html".into());
    let s_html = convert(&o_html).unwrap();
    assert_eq!(s_html.chapters, 1);
    let html = std::fs::read_to_string(&html_out).unwrap();
    assert!(html.contains("Notebook Title"));
    assert!(html.contains("3.14159"));

    // 3. ipynb -> DOCX
    let docx_out = d.join("out.docx");
    let mut o_docx = opts(&d.join("analysis.ipynb"), &docx_out);
    o_docx.format = Some("docx".into());
    let s_docx = convert(&o_docx).unwrap();
    assert_eq!(s_docx.chapters, 1);
    let mut dz = zip::ZipArchive::new(std::fs::File::open(&docx_out).unwrap()).unwrap();
    let mut doc_xml = String::new();
    dz.by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut doc_xml)
        .unwrap();
    assert!(doc_xml.contains("Notebook Title"));
    assert!(doc_xml.contains("3.14159"));

    #[cfg(feature = "pdf")]
    {
        let pdf_out = d.join("out.pdf");
        let mut o_pdf = opts(&d.join("analysis.ipynb"), &pdf_out);
        o_pdf.format = Some("pdf".into());
        let s_pdf = convert(&o_pdf).unwrap();
        assert_eq!(s_pdf.chapters, 1);
        assert!(std::fs::read(&pdf_out).unwrap().starts_with(b"%PDF-"));
    }
}

#[test]
fn ipynb_neutralizes_html_scripts_rejects_bombs_and_handles_bad_json() {
    set_epoch();
    let d = tmpdir("ipynb-hostile");

    let big_b64 = "A".repeat(512);
    let hostile = format!(
        r##"{{
  "nbformat": 4,
  "metadata": {{ "kernelspec": {{ "language": "python" }} }},
  "cells": [
    {{
      "cell_type": "markdown",
      "source": "# Hostile Notebook\n"
    }},
    {{
      "cell_type": "code",
      "source": "x = 1",
      "outputs": [
        {{
          "output_type": "execute_result",
          "data": {{
            "text/html": ["<p>Safe text</p><script>alert(1)</script><iframe src='x'></iframe>"]
          }}
        }},
        {{
          "output_type": "display_data",
          "data": {{
            "image/png": "{big_b64}"
          }}
        }}
      ]
    }}
  ]
}}"##
    );
    write(&d, "hostile.ipynb", hostile);
    write(&d, "wdconv.toml", "[input]\nipynb_max_output_bytes = 64\n");

    let out = d.join("hostile.epub");
    let mut o = opts(&d.join("hostile.ipynb"), &out);
    o.raw = Some("allow".into());
    o.config = Some(d.join("wdconv.toml"));
    let summary = convert(&o).unwrap();
    assert!(
        summary
            .diagnostics
            .iter()
            .any(|diag| diag.code == "ipynb-output-truncated")
    );

    let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let mut ch = String::new();
    z.by_name("OEBPS/text/ch0001.xhtml")
        .unwrap()
        .read_to_string(&mut ch)
        .unwrap();
    assert!(ch.contains("Safe text"));
    assert!(!ch.contains("<script"));
    assert!(!ch.contains("<iframe"));

    // Malformed JSON returns an Err cleanly without panicking
    write(&d, "broken.ipynb", "{ not valid json ");
    let bad_out = d.join("broken.epub");
    let err = convert(&opts(&d.join("broken.ipynb"), &bad_out));
    assert!(err.is_err());
}

#[test]
fn ipynb_parallel_j1_vs_jn_is_byte_identical() {
    set_epoch();
    let d = tmpdir("ipynb-determinism");
    for i in 1..=6 {
        write(
            &d,
            &format!("nb{i:02}.ipynb"),
            format!(
                r##"{{
  "nbformat": 4,
  "metadata": {{ "kernelspec": {{ "language": "python" }} }},
  "cells": [
    {{ "cell_type": "markdown", "source": "# Notebook {i}\n" }},
    {{ "cell_type": "code", "source": "print({i})" }}
  ]
}}"##
            ),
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
        "-j1 and -j4 EPUB outputs from Jupyter notebooks must be byte-identical"
    );
}
