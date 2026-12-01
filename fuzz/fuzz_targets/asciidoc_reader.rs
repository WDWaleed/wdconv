#![no_main]

use libfuzzer_sys::fuzz_target;
use std::path::Path;
use wdconv_assets::AssetStore;
use wdconv_core::{Limits, RawPolicy, Report};
use wdconv_readers::{AsciiDocOptions, ReadCtx, read_asciidoc_with_options};

fuzz_target!(|data: &[u8]| {
    let Ok(src) = std::str::from_utf8(data) else {
        return;
    };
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
        source: "fuzz.adoc",
    };
    let opts = AsciiDocOptions {
        allow_includes: false,
        max_include_depth: 16,
    };
    let arena = bumpalo::Bump::new();
    let out = read_asciidoc_with_options(&arena, src, &ctx, opts);
    for _ in out.events {}
});
