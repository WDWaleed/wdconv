//! # wdconv v2 — Universal IR Pipeline
//!
//! A memory-bounded, pull-based multi-format publication compiler built on
//! the Universal Intermediate Representation (`wdconv-ir`), content-addressed assets
//! (`wdconv-assets`), decoupled readers (`wdconv-readers`), and streaming writers (`wdconv-writers`).

#![allow(missing_docs)]

pub mod config;
pub mod pipeline;
pub mod plan;
pub mod provider;

pub use config::Config;
pub use pipeline::{
    ConvertOptions, ConvertSummary, FilterTestReport, Format, InMemoryOptions, InMemoryOutput,
    convert, convert_in_memory, test_filter_on_sample,
};
pub use plan::plan_chapters;
pub use provider::{FsProvider, MemoryAsset, MemoryChapter, MemoryProvider};
