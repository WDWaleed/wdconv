#![no_main]

use libfuzzer_sys::fuzz_target;
use std::path::Path;
use wdconv_assets::AssetStore;
use wdconv_core::{Limits, RawPolicy, Report};
use wdconv_readers::{read_docx, ReadCtx};

fuzz_target!(|data: &[u8]| {
    let assets = AssetStore::new();
    let report = Report::new();
    let limits = Limits {
        max_file_bytes: 1024 * 1024,
        max_image_bytes: 1024 * 1024,
        ..Limits::default()
    };
    let ctx = ReadCtx {
        assets: &assets,
        report: &report,
        root: Path::new("."),
        base_dir: Path::new("."),
        limits: &limits,
        raw: RawPolicy::Strip,
        source: "fuzz.docx",
    };
    let arena = bumpalo::Bump::new();
    let _ = read_docx(&arena, data, &ctx);
});
