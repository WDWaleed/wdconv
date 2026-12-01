#![deny(unsafe_op_in_unsafe_fn)]

mod error;
mod ffi;
mod options;

pub use ffi::{
    WDCONV_ABI_VERSION, WdconvBuffer, wdconv_abi_version, wdconv_buffer_free, wdconv_convert_bytes,
    wdconv_convert_dir, wdconv_last_error, wdconv_last_error_clear, wdconv_options_free,
    wdconv_options_new, wdconv_options_set_author, wdconv_options_set_format,
    wdconv_options_set_language, wdconv_options_set_raw_policy, wdconv_options_set_title,
};
pub use options::WdconvOptions;
