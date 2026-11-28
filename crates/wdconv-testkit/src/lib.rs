//! Counting allocator used by memory-regression tests (S-01, S-02, S-05).
#![allow(unsafe_code)] // the ONLY place in the workspace (besides the future wdconv-ffi) allowed to use unsafe

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, Ordering};

pub struct Counting {
    live: AtomicIsize,
    peak: AtomicIsize,
}

impl Counting {
    pub const fn new() -> Self {
        Counting {
            live: AtomicIsize::new(0),
            peak: AtomicIsize::new(0),
        }
    }
    /// Bytes currently allocated through this allocator.
    pub fn live(&self) -> isize {
        self.live.load(Ordering::SeqCst)
    }
    /// High-water mark since the last `reset_peak`.
    pub fn peak(&self) -> isize {
        self.peak.load(Ordering::SeqCst)
    }
    pub fn reset_peak(&self) {
        self.peak.store(self.live(), Ordering::SeqCst);
    }
}

impl Default for Counting {
    fn default() -> Self {
        Self::new()
    }
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let now = self.live.fetch_add(l.size() as isize, Ordering::SeqCst) + l.size() as isize;
        self.peak.fetch_max(now, Ordering::SeqCst);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        self.live.fetch_sub(l.size() as isize, Ordering::SeqCst);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new_size: usize) -> *mut u8 {
        let delta = new_size as isize - l.size() as isize;
        let now = self.live.fetch_add(delta, Ordering::SeqCst) + delta;
        self.peak.fetch_max(now, Ordering::SeqCst);
        unsafe { System.realloc(p, l, new_size) }
    }
}
