//! Pandoc AST adapter for wdconv.
//!
//! Provides bidirectional conversion between Pandoc AST JSON (`pandoc-types` 1.23+)
//! and `wdconv-ir` event streams and documents, for differential testing against Pandoc.

pub mod ast;
pub mod from_pandoc;
pub mod reader;
pub mod to_pandoc;
pub mod unsupported;
pub mod writer;

pub use ast::Pandoc;
pub use from_pandoc::pandoc_to_events;
pub use reader::PandocReader;
pub use to_pandoc::IrToPandoc;
pub use unsupported::{UNSUPPORTED_NODES, UnsupportedNode, unsupported_node_list};
pub use writer::PandocWriter;
