mod v2_common;

use v2_common::{tmpdir, write};
use wdconv::v2::{ConvertOptions, convert};
use wdconv_wasm::{WasmFilter, WasmFilterError};

fn set_epoch() {
    unsafe {
        std::env::set_var("SOURCE_DATE_EPOCH", "1700000000");
    }
}

#[test]
fn adversarial_filesystem_escape_rejected() {
    let wat = r#"
        (module
            (import "wasi_snapshot_preview1" "path_open"
                (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
            (import "wasi_snapshot_preview1" "fd_read"
                (func $fd_read (param i32 i32 i32 i32) (result i32)))
            (func (export "wdconv_abi_version") (result i32) (i32.const 1))
        )
    "#;
    let wasm = wat::parse_str(wat).unwrap();
    let err = WasmFilter::from_bytes("fs_escape", &wasm).unwrap_err();
    assert!(
        matches!(err, WasmFilterError::Wasm(_)),
        "expected link failure for filesystem WASI imports, got: {err:?}"
    );

    // Also verify pipeline rejects loading it from config.
    set_epoch();
    let d = tmpdir("m19_fs_escape");
    write(&d, "evil.wasm", &wasm);
    write(
        &d,
        "wdconv.toml",
        b"[[filters]]\ntype = \"wasm\"\npath = \"evil.wasm\"\n",
    );
    write(&d, "01_ch1.md", "# Chapter\n\nHello.\n");
    let out = tmpdir("m19_fs_escape_out").join("book.epub");
    let res = convert(&ConvertOptions {
        input: d.clone(),
        output: out,
        config: Some(d.join("wdconv.toml")),
        title: Some("FS Escape".into()),
        authors: vec!["Tester".into()],
        ..Default::default()
    });
    assert!(
        res.is_err(),
        "pipeline must reject WASM module with fs imports"
    );
}

#[test]
fn adversarial_network_escape_rejected() {
    let wat = r#"
        (module
            (import "wasi_snapshot_preview1" "sock_accept"
                (func $sock_accept (param i32 i32 i32) (result i32)))
            (import "wasi_snapshot_preview1" "sock_recv"
                (func $sock_recv (param i32 i32 i32 i32 i32 i32) (result i32)))
            (func (export "wdconv_abi_version") (result i32) (i32.const 1))
        )
    "#;
    let wasm = wat::parse_str(wat).unwrap();
    let err = WasmFilter::from_bytes("net_escape", &wasm).unwrap_err();
    assert!(
        matches!(err, WasmFilterError::Wasm(_)),
        "expected link failure for network WASI imports, got: {err:?}"
    );
}

#[test]
fn adversarial_fuel_exhaustion_traps_cleanly() {
    let wat = r#"
        (module
            (memory (export "memory") 1)
            (func (export "wdconv_abi_version") (result i32) (i32.const 1))
            (func (export "wdconv_alloc") (param i32) (result i32) (i32.const 0))
            (func (export "wdconv_filter") (param i32 i32) (result i64)
                (loop $inf
                    (br $inf)
                )
                (i64.const 0)
            )
        )
    "#;
    let wasm = wat::parse_str(wat).unwrap();
    let filter = WasmFilter::from_bytes("fuel_bomb", &wasm)
        .unwrap()
        .with_fuel_limit(5_000);
    let err = filter.filter_abi_bytes(&[]).unwrap_err();
    assert!(
        matches!(err, WasmFilterError::Wasm(_)),
        "expected fuel exhaustion trap, got: {err:?}"
    );
}

#[test]
fn adversarial_memory_cap_enforced_at_32mb() {
    // Module requesting 600 initial pages (38.4 MiB > 32 MiB StoreLimits) fails instantiation.
    let wat = r#"
        (module
            (memory (export "memory") 600)
            (func (export "wdconv_abi_version") (result i32) (i32.const 1))
        )
    "#;
    let wasm = wat::parse_str(wat).unwrap();
    let err = WasmFilter::from_bytes("mem_600_pages", &wasm).unwrap_err();
    assert!(
        matches!(err, WasmFilterError::Wasm(_)),
        "expected StoreLimits rejection for 600-page memory, got: {err:?}"
    );
}

#[test]
fn cross_run_determinism_with_wasm_filter_in_pipeline() {
    set_epoch();
    let wat = r#"
        (module
            (memory (export "memory") 2)
            (func (export "wdconv_abi_version") (result i32) (i32.const 1))
            (func (export "wdconv_alloc") (param i32) (result i32) (i32.const 1024))
            (func (export "wdconv_filter") (param $ptr i32) (param $len i32) (result i64)
                (i64.or
                    (i64.shl (i64.extend_i32_u (local.get $ptr)) (i64.const 32))
                    (i64.extend_i32_u (local.get $len))
                )
            )
        )
    "#;
    let wasm = wat::parse_str(wat).unwrap();

    let d = tmpdir("m19_det");
    write(&d, "echo.wasm", &wasm);
    write(
        &d,
        "wdconv.toml",
        b"[[filters]]\ntype = \"wasm\"\npath = \"echo.wasm\"\n",
    );
    write(&d, "01_ch1.md", "# Chapter One\n\nAlpha.\n");
    write(&d, "02_ch2.md", "# Chapter Two\n\nBeta.\n");
    write(&d, "03_ch3.md", "# Chapter Three\n\nGamma.\n");

    let cfg = d.join("wdconv.toml");
    let out_dir = tmpdir("m19_det_out");
    let epub_j1 = out_dir.join("j1.epub");
    let epub_j4 = out_dir.join("j4.epub");

    let make_opts = |out: std::path::PathBuf, jobs: usize| ConvertOptions {
        input: d.clone(),
        output: out,
        config: Some(cfg.clone()),
        title: Some("WASM Det".into()),
        authors: vec!["Tester".into()],
        jobs: Some(jobs),
        ..Default::default()
    };

    convert(&make_opts(epub_j1.clone(), 1)).unwrap();
    convert(&make_opts(epub_j4.clone(), 4)).unwrap();

    assert_eq!(
        std::fs::read(&epub_j1).unwrap(),
        std::fs::read(&epub_j4).unwrap(),
        "EPUB output with WASM filter must be byte-identical between -j1 and -j4"
    );
}
