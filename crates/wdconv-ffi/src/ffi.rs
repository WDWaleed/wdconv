//! Isolated `unsafe` C ABI surface (`Spec 01 I-3` exception #1).
//!
//! Every `extern "C"` entry point validates pointers and UTF-8 before calling safe Rust helpers,
//! and wraps execution in [`std::panic::catch_unwind`] so Rust panics never unwind across FFI.

use crate::error::{clear_last_error, set_last_error, with_last_error_ptr};
use crate::options::WdconvOptions;
use std::ffi::{CStr, c_char};
use std::panic::AssertUnwindSafe;

/// Current C ABI version.
pub const WDCONV_ABI_VERSION: u32 = 1;

/// Owned byte buffer returned by [`wdconv_convert_bytes`].
///
/// Must be freed with [`wdconv_buffer_free`].
#[repr(C)]
pub struct WdconvBuffer {
    pub data: *mut u8,
    pub len: usize,
    pub cap: usize,
}

impl WdconvBuffer {
    fn empty() -> Self {
        Self {
            data: std::ptr::null_mut(),
            len: 0,
            cap: 0,
        }
    }

    fn from_vec(mut v: Vec<u8>) -> Self {
        let len = v.len();
        let cap = v.capacity();
        let data = v.as_mut_ptr();
        std::mem::forget(v);
        Self { data, len, cap }
    }
}

/// Read a non-null NUL-terminated UTF-8 C string.
///
/// # Safety
/// `ptr` must be either null (returns `Err`) or point to a valid NUL-terminated C string for the
/// duration of this call.
unsafe fn cstr_to_str<'a>(ptr: *const c_char, name: &str) -> Result<&'a str, String> {
    if ptr.is_null() {
        return Err(format!("{name} pointer is null"));
    }
    // SAFETY: Caller guarantees `ptr` is non-null and points to a valid NUL-terminated string.
    let cstr = unsafe { CStr::from_ptr(ptr) };
    cstr.to_str()
        .map_err(|_| format!("{name} is not valid UTF-8"))
}

fn run_ffi<F>(f: F) -> i32
where
    F: FnOnce() -> Result<i32, String>,
{
    clear_last_error();
    match std::panic::catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(code)) => code,
        Ok(Err(msg)) => {
            set_last_error(msg);
            1
        }
        Err(_) => {
            set_last_error("internal panic across FFI boundary");
            1
        }
    }
}

/// Return the C ABI version implemented by this library.
#[unsafe(no_mangle)]
pub extern "C" fn wdconv_abi_version() -> u32 {
    WDCONV_ABI_VERSION
}

/// Allocate a new [`WdconvOptions`] handle. Must be freed with [`wdconv_options_free`].
#[unsafe(no_mangle)]
pub extern "C" fn wdconv_options_new() -> *mut WdconvOptions {
    match std::panic::catch_unwind(WdconvOptions::default) {
        Ok(opts) => Box::into_raw(Box::new(opts)),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Free a [`WdconvOptions`] handle previously returned by [`wdconv_options_new`].
///
/// Passing `NULL` is a safe no-op.
///
/// # Safety
/// `opts` must be `NULL` or a valid pointer previously returned by [`wdconv_options_new`] that has
/// not yet been freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wdconv_options_free(opts: *mut WdconvOptions) {
    if opts.is_null() {
        return;
    }
    let _ = std::panic::catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `opts` is non-null and was allocated by `Box::into_raw` in `wdconv_options_new`.
        unsafe {
            drop(Box::from_raw(opts));
        }
    }));
}

/// Set the publication title on `opts`. Returns `0` on success, `1` on error.
///
/// # Safety
/// `opts` must be a valid non-null [`WdconvOptions`] pointer and `title` a valid NUL-terminated UTF-8 string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wdconv_options_set_title(
    opts: *mut WdconvOptions,
    title: *const c_char,
) -> i32 {
    run_ffi(|| {
        if opts.is_null() {
            return Err("opts pointer is null".into());
        }
        // SAFETY: Caller guarantees `title` is a valid NUL-terminated string.
        let s = unsafe { cstr_to_str(title, "title")? };
        // SAFETY: `opts` is non-null and uniquely borrowed for this call.
        let o = unsafe { &mut *opts };
        o.title = Some(s.to_string());
        Ok(0)
    })
}

/// Append an author name to `opts`. Returns `0` on success, `1` on error.
///
/// # Safety
/// `opts` must be a valid non-null [`WdconvOptions`] pointer and `author` a valid NUL-terminated UTF-8 string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wdconv_options_set_author(
    opts: *mut WdconvOptions,
    author: *const c_char,
) -> i32 {
    run_ffi(|| {
        if opts.is_null() {
            return Err("opts pointer is null".into());
        }
        // SAFETY: Caller guarantees `author` is a valid NUL-terminated string.
        let s = unsafe { cstr_to_str(author, "author")? };
        // SAFETY: `opts` is non-null and uniquely borrowed for this call.
        let o = unsafe { &mut *opts };
        o.authors.push(s.to_string());
        Ok(0)
    })
}

/// Set the target output format (e.g. `"epub"`, `"docx"`, `"single-html"`). Returns `0` on success, `1` on error.
///
/// # Safety
/// `opts` must be a valid non-null [`WdconvOptions`] pointer and `format` a valid NUL-terminated UTF-8 string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wdconv_options_set_format(
    opts: *mut WdconvOptions,
    format: *const c_char,
) -> i32 {
    run_ffi(|| {
        if opts.is_null() {
            return Err("opts pointer is null".into());
        }
        // SAFETY: Caller guarantees `format` is a valid NUL-terminated string.
        let s = unsafe { cstr_to_str(format, "format")? };
        // SAFETY: `opts` is non-null and uniquely borrowed for this call.
        let o = unsafe { &mut *opts };
        o.format = Some(s.to_string());
        Ok(0)
    })
}

/// Set the BCP 47 language tag (e.g. `"en"`, `"ar"`). Returns `0` on success, `1` on error.
///
/// # Safety
/// `opts` must be a valid non-null [`WdconvOptions`] pointer and `language` a valid NUL-terminated UTF-8 string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wdconv_options_set_language(
    opts: *mut WdconvOptions,
    language: *const c_char,
) -> i32 {
    run_ffi(|| {
        if opts.is_null() {
            return Err("opts pointer is null".into());
        }
        // SAFETY: Caller guarantees `language` is a valid NUL-terminated string.
        let s = unsafe { cstr_to_str(language, "language")? };
        // SAFETY: `opts` is non-null and uniquely borrowed for this call.
        let o = unsafe { &mut *opts };
        o.language = Some(s.to_string());
        Ok(0)
    })
}

/// Set the raw HTML policy (`"strip"`, `"escape"`, or `"allow"`). Returns `0` on success, `1` on error.
///
/// # Safety
/// `opts` must be a valid non-null [`WdconvOptions`] pointer and `policy` a valid NUL-terminated UTF-8 string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wdconv_options_set_raw_policy(
    opts: *mut WdconvOptions,
    policy: *const c_char,
) -> i32 {
    run_ffi(|| {
        if opts.is_null() {
            return Err("opts pointer is null".into());
        }
        // SAFETY: Caller guarantees `policy` is a valid NUL-terminated string.
        let s = unsafe { cstr_to_str(policy, "policy")? };
        // SAFETY: `opts` is non-null and uniquely borrowed for this call.
        let o = unsafe { &mut *opts };
        o.raw_policy = Some(s.to_string());
        Ok(0)
    })
}

/// Free a [`WdconvBuffer`] returned by [`wdconv_convert_bytes`].
///
/// Passing a zeroed/null buffer is a safe no-op.
///
/// # Safety
/// `buf` must have been produced by [`wdconv_convert_bytes`] and not yet freed, or have `data == NULL`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wdconv_buffer_free(buf: WdconvBuffer) {
    if buf.data.is_null() || buf.cap == 0 {
        return;
    }
    let _ = std::panic::catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `buf.data`, `buf.len`, and `buf.cap` were created by `Vec` via `WdconvBuffer::from_vec`.
        unsafe {
            drop(Vec::from_raw_parts(buf.data, buf.len, buf.cap));
        }
    }));
}

/// Convert an input directory or file on disk to `output_path`.
///
/// Returns `0` on success, `1` on error (check [`wdconv_last_error`]), or `2` on strict warnings.
///
/// # Safety
/// `opts` may be `NULL` (uses defaults) or a valid [`WdconvOptions`] pointer; `input_dir` and
/// `output_path` must be valid NUL-terminated UTF-8 strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wdconv_convert_dir(
    opts: *const WdconvOptions,
    input_dir: *const c_char,
    output_path: *const c_char,
) -> i32 {
    run_ffi(|| {
        // SAFETY: Caller guarantees `input_dir` and `output_path` are valid NUL-terminated strings.
        let in_str = unsafe { cstr_to_str(input_dir, "input_dir")? };
        let out_str = unsafe { cstr_to_str(output_path, "output_path")? };
        let default_opts = WdconvOptions::default();
        let o = if opts.is_null() {
            &default_opts
        } else {
            // SAFETY: `opts` is non-null and valid for the duration of this call.
            unsafe { &*opts }
        };
        o.run_convert_dir(in_str, out_str)
    })
}

/// Convert an in-memory input buffer to `output_format`, writing the result into `out_buf`.
///
/// Returns `0` on success, `1` on error (check [`wdconv_last_error`]), or `2` on strict warnings.
/// On success, the caller owns `out_buf` and must free it with [`wdconv_buffer_free`].
///
/// # Safety
/// `opts` may be `NULL` (uses defaults) or a valid [`WdconvOptions`] pointer; `input_bytes` must be
/// valid for `input_len` bytes (unless `input_len == 0`); `input_format` and `output_format` must be
/// valid NUL-terminated UTF-8 strings; `out_buf` must be a valid non-null pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wdconv_convert_bytes(
    opts: *const WdconvOptions,
    input_bytes: *const u8,
    input_len: usize,
    input_format: *const c_char,
    output_format: *const c_char,
    out_buf: *mut WdconvBuffer,
) -> i32 {
    run_ffi(|| {
        if out_buf.is_null() {
            return Err("out_buf pointer is null".into());
        }
        // SAFETY: Caller guarantees `out_buf` is valid for writes.
        unsafe {
            *out_buf = WdconvBuffer::empty();
        }
        let slice = if input_len == 0 {
            &[]
        } else if input_bytes.is_null() {
            return Err("input_bytes pointer is null with non-zero input_len".into());
        } else {
            // SAFETY: `input_bytes` is non-null and caller guarantees it is valid for `input_len` bytes.
            unsafe { std::slice::from_raw_parts(input_bytes, input_len) }
        };
        // SAFETY: Caller guarantees `input_format` and `output_format` are valid NUL-terminated strings.
        let in_fmt = unsafe { cstr_to_str(input_format, "input_format")? };
        let out_fmt = unsafe { cstr_to_str(output_format, "output_format")? };
        let default_opts = WdconvOptions::default();
        let o = if opts.is_null() {
            &default_opts
        } else {
            // SAFETY: `opts` is non-null and valid for the duration of this call.
            unsafe { &*opts }
        };
        let (bytes, code) = o.run_convert_bytes(slice, in_fmt, out_fmt)?;
        // SAFETY: `out_buf` is non-null and valid for writes.
        unsafe {
            *out_buf = WdconvBuffer::from_vec(bytes);
        }
        Ok(code)
    })
}

/// Return a pointer to the thread-local last error message, or `NULL` if no error is recorded.
///
/// The pointer remains valid on the calling thread until the next `wdconv_*` call or
/// [`wdconv_last_error_clear`].
#[unsafe(no_mangle)]
pub extern "C" fn wdconv_last_error() -> *const c_char {
    with_last_error_ptr(|ptr| ptr.unwrap_or(std::ptr::null()))
}

/// Clear the thread-local last error message.
#[unsafe(no_mangle)]
pub extern "C" fn wdconv_last_error_clear() {
    clear_last_error();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    #[test]
    fn ffi_roundtrip_convert_bytes_produces_epub() {
        assert_eq!(wdconv_abi_version(), 1);
        let opts = wdconv_options_new();
        assert!(!opts.is_null());

        let title = CString::new("FFI Book").unwrap();
        let author = CString::new("FFI Author").unwrap();
        let in_fmt = CString::new("markdown").unwrap();
        let out_fmt = CString::new("epub").unwrap();
        let md = b"# Hello FFI\n\nBody text.\n";
        let mut buf = WdconvBuffer::empty();

        // SAFETY: All pointers are valid and NUL-terminated where required.
        unsafe {
            assert_eq!(wdconv_options_set_title(opts, title.as_ptr()), 0);
            assert_eq!(wdconv_options_set_author(opts, author.as_ptr()), 0);
            let rc = wdconv_convert_bytes(
                opts,
                md.as_ptr(),
                md.len(),
                in_fmt.as_ptr(),
                out_fmt.as_ptr(),
                &mut buf,
            );
            assert_eq!(rc, 0);
            assert!(!buf.data.is_null());
            assert!(buf.len > 4);
            let slice = std::slice::from_raw_parts(buf.data, buf.len);
            assert_eq!(&slice[..4], b"PK\x03\x04");
            wdconv_buffer_free(buf);
            wdconv_options_free(opts);
        }
        assert!(wdconv_last_error().is_null());
    }
}
