#![allow(unsafe_code)]
#[path = "v2_common/mod.rs"]
mod v2_common;
use std::path::PathBuf;
use v2_common::*;
use wdconv::v2::{ConvertOptions, InMemoryOptions, MemoryChapter, convert, convert_in_memory};

fn set_epoch() {
    unsafe {
        std::env::set_var("SOURCE_DATE_EPOCH", "1700000000");
    }
}

#[test]
fn convert_in_memory_matches_filesystem_convert_byte_for_byte() {
    set_epoch();
    let d = tmpdir("inmem-parity");
    let md = b"# Chapter One\n\nHello *in-memory* world.\n";
    std::fs::write(d.join("01.md"), md).unwrap();

    for (fmt, ext) in [
        ("epub", "epub"),
        ("docx", "docx"),
        ("single-html", "html"),
        ("typst", "typ"),
        ("markdown", "md"),
        ("latex", "tex"),
    ] {
        let fs_out = d.join(format!("out.{ext}"));
        convert(&ConvertOptions {
            input: d.join("01.md"),
            output: fs_out.clone(),
            format: Some(fmt.into()),
            title: Some("Parity Book".into()),
            authors: vec!["Author".into()],
            toc: true,
            ..Default::default()
        })
        .unwrap();
        let fs_bytes = std::fs::read(&fs_out).unwrap();

        let mem_out = convert_in_memory(
            &[MemoryChapter {
                path: PathBuf::from("01.md"),
                content: md.to_vec(),
            }],
            &[],
            &InMemoryOptions {
                output_format: fmt.into(),
                title: Some("Parity Book".into()),
                authors: vec!["Author".into()],
                toc: true,
                ..Default::default()
            },
        )
        .unwrap();

        assert_eq!(
            fs_bytes, mem_out.bytes,
            "in-memory output for `{fmt}` must match filesystem convert() byte-for-byte"
        );
    }
}

#[test]
fn convert_in_memory_multi_chapter_book() {
    set_epoch();
    let chapters = vec![
        MemoryChapter {
            path: PathBuf::from("02_second.md"),
            content: b"# Second\n\nBody 2.\n".to_vec(),
        },
        MemoryChapter {
            path: PathBuf::from("01_first.md"),
            content: b"# First\n\nBody 1.\n".to_vec(),
        },
    ];
    let out = convert_in_memory(
        &chapters,
        &[],
        &InMemoryOptions {
            output_format: "epub".into(),
            title: Some("Multi Book".into()),
            authors: vec!["Author".into()],
            toc: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(out.chapters, 2);
    assert!(out.bytes.starts_with(b"PK\x03\x04"));
}
