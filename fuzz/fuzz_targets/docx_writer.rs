#![no_main]

use libfuzzer_sys::fuzz_target;
use std::io::Cursor;
use std::path::PathBuf;
use wdconv_assets::AssetStore;
use wdconv_core::{ChapterEntry, Metadata, RawPolicy, Report};
use wdconv_readers::read_markdown;
use wdconv_writers::{write_docx, BookPlan, ChapterProvider, DocxOptions};

struct SliceProvider<'a>(&'a str);

impl ChapterProvider for SliceProvider<'_> {
    fn with_chapter(
        &self,
        _entry: &ChapterEntry,
        f: &mut dyn FnMut(wdconv_ir::ReadOutput<'_>) -> wdconv_core::Result<()>,
    ) -> wdconv_core::Result<()> {
        let arena = bumpalo::Bump::new();
        let out = read_markdown(&arena, self.0, RawPolicy::Strip)?;
        f(out)
    }
}

fuzz_target!(|data: &[u8]| {
    if let Ok(s) = std::str::from_utf8(data) {
        let plan = BookPlan {
            meta: Metadata::default(),
            chapters: vec![ChapterEntry {
                source: PathBuf::from("fuzz.md"),
                dirs: vec![],
                stem: "fuzz".into(),
                index: 0,
                byte_range: None,
            }],
        };
        let assets = AssetStore::new();
        let report = Report::new();
        let mut sink = Cursor::new(Vec::new());
        let _ = write_docx(
            &SliceProvider(s),
            &plan,
            &assets,
            &DocxOptions::default(),
            &report,
            &mut sink,
        );
    }
});
