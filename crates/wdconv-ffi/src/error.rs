#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::ffi::CString;

thread_local! {
    static LAST_ERROR: RefCell<Option<CString>> = const { RefCell::new(None) };
}

pub(crate) fn set_last_error(msg: impl Into<String>) {
    let raw = msg.into().replace('\0', "\\0");
    let cstr = CString::new(raw).unwrap_or_else(|_| CString::new("unknown error").unwrap());
    LAST_ERROR.with(|cell| {
        *cell.borrow_mut() = Some(cstr);
    });
}

pub(crate) fn clear_last_error() {
    LAST_ERROR.with(|cell| {
        *cell.borrow_mut() = None;
    });
}

pub(crate) fn with_last_error_ptr<R>(f: impl FnOnce(Option<*const std::ffi::c_char>) -> R) -> R {
    LAST_ERROR.with(|cell| {
        let borrow = cell.borrow();
        f(borrow.as_ref().map(|c| c.as_ptr()))
    })
}
