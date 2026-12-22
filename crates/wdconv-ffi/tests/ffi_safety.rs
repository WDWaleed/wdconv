use std::ffi::{CStr, CString};
use wdconv_ffi::{
    WdconvBuffer, wdconv_abi_version, wdconv_buffer_free, wdconv_convert_bytes, wdconv_convert_dir,
    wdconv_last_error, wdconv_last_error_clear, wdconv_options_free, wdconv_options_new,
    wdconv_options_set_author, wdconv_options_set_format, wdconv_options_set_language,
    wdconv_options_set_raw_policy, wdconv_options_set_title,
};

fn last_error_string() -> Option<String> {
    let p = wdconv_last_error();
    if p.is_null() {
        None
    } else {
        // SAFETY: `wdconv_last_error` returns a valid NUL-terminated string on this thread.
        Some(unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
    }
}

#[test]
fn null_pointers_and_free_null_are_safe() {
    assert_eq!(wdconv_abi_version(), 1);
    let ok = CString::new("ok").unwrap();
    let mut buf = WdconvBuffer {
        data: std::ptr::null_mut(),
        len: 0,
        cap: 0,
    };

    // SAFETY: Testing explicit null handling across all C ABI entry points.
    unsafe {
        wdconv_options_free(std::ptr::null_mut());
        wdconv_buffer_free(WdconvBuffer {
            data: std::ptr::null_mut(),
            len: 0,
            cap: 0,
        });

        assert_eq!(
            wdconv_options_set_title(std::ptr::null_mut(), ok.as_ptr()),
            1
        );
        assert!(last_error_string().unwrap().contains("null"));

        let opts = wdconv_options_new();
        assert_eq!(wdconv_options_set_title(opts, std::ptr::null()), 1);
        assert_eq!(wdconv_options_set_author(opts, std::ptr::null()), 1);
        assert_eq!(wdconv_options_set_format(opts, std::ptr::null()), 1);
        assert_eq!(wdconv_options_set_language(opts, std::ptr::null()), 1);
        assert_eq!(wdconv_options_set_raw_policy(opts, std::ptr::null()), 1);
        wdconv_options_free(opts);

        assert_eq!(
            wdconv_convert_dir(std::ptr::null(), std::ptr::null(), ok.as_ptr()),
            1
        );
        assert_eq!(
            wdconv_convert_dir(std::ptr::null(), ok.as_ptr(), std::ptr::null()),
            1
        );

        // Null out_buf
        assert_eq!(
            wdconv_convert_bytes(
                std::ptr::null(),
                ok.as_bytes().as_ptr(),
                2,
                ok.as_ptr(),
                ok.as_ptr(),
                std::ptr::null_mut()
            ),
            1
        );

        // Null input_bytes with non-zero length
        assert_eq!(
            wdconv_convert_bytes(
                std::ptr::null(),
                std::ptr::null(),
                10,
                ok.as_ptr(),
                ok.as_ptr(),
                &mut buf
            ),
            1
        );
        assert!(buf.data.is_null());
    }
    wdconv_last_error_clear();
    assert!(last_error_string().is_none());
}

#[test]
fn invalid_utf8_and_zero_length_inputs_fail_cleanly() {
    let invalid_utf8: [u8; 4] = [0xff, 0xfe, 0xfd, 0x00];
    let bad_ptr = invalid_utf8.as_ptr().cast::<std::ffi::c_char>();
    let md = CString::new("markdown").unwrap();
    let epub = CString::new("epub").unwrap();
    let mut buf = WdconvBuffer {
        data: std::ptr::null_mut(),
        len: 0,
        cap: 0,
    };

    // SAFETY: `bad_ptr` points to a NUL-terminated buffer with invalid UTF-8 bytes.
    unsafe {
        let opts = wdconv_options_new();
        assert_eq!(wdconv_options_set_title(opts, bad_ptr), 1);
        assert!(last_error_string().unwrap().contains("UTF-8"));
        wdconv_options_free(opts);

        assert_eq!(
            wdconv_convert_bytes(
                std::ptr::null(),
                std::ptr::null(),
                0,
                bad_ptr,
                epub.as_ptr(),
                &mut buf
            ),
            1
        );
        assert!(last_error_string().unwrap().contains("UTF-8"));

        // Zero-length valid formats still succeeds cleanly (produces empty/minimal chapter).
        // Under Miri Stacked Borrows, avoid `epub` output because `zlib-rs 0.6.8` triggers a
        // known experimental Stacked Borrows error inside `zfree_rust` during `ZipWriter::finish`.
        let out_fmt = if cfg!(miri) {
            CString::new("single-html").unwrap()
        } else {
            epub
        };
        let rc = wdconv_convert_bytes(
            std::ptr::null(),
            std::ptr::null(),
            0,
            md.as_ptr(),
            out_fmt.as_ptr(),
            &mut buf,
        );
        assert_eq!(rc, 0);
        assert!(!buf.data.is_null());
        wdconv_buffer_free(buf);
    }
}

#[test]
fn thread_local_last_error_is_isolated_across_threads() {
    let handles: Vec<_> = (0..4)
        .map(|tid| {
            std::thread::spawn(move || {
                let bad = CString::new(format!("unknown_fmt_{tid}")).unwrap();
                let md = CString::new("markdown").unwrap();
                let mut buf = WdconvBuffer {
                    data: std::ptr::null_mut(),
                    len: 0,
                    cap: 0,
                };
                let input = b"# Thread Test\n";
                // SAFETY: Valid pointers and buffers for this thread.
                unsafe {
                    let rc = wdconv_convert_bytes(
                        std::ptr::null(),
                        input.as_ptr(),
                        input.len(),
                        md.as_ptr(),
                        bad.as_ptr(),
                        &mut buf,
                    );
                    assert_eq!(rc, 1);
                }
                let err = last_error_string().expect("expected thread-local error");
                assert!(
                    err.contains(&format!("unknown_fmt_{tid}")),
                    "thread {tid} observed wrong error: {err}"
                );
                wdconv_last_error_clear();
                assert!(last_error_string().is_none());
            })
        })
        .collect();

    for h in handles {
        h.join().unwrap();
    }
}
