//! # wdconv-ir — the Universal IR (v1)
//!
//! Design rules (audit S-02, S-05, S-06, S-07):
//!
//! * **Arena-native.** Every string and slice in an [`Event`] or [`Node`] lives in a per-chapter
//!   [`bumpalo::Bump`]. There is no `Vec`, `String` or `Cow::Owned` inside arena values, so
//!   dropping the arena really releases everything (verified by `tests/no_leak.rs`).
//! * **Small events.** `Event` is `Copy` and at most 64 bytes (asserted in a test).
//! * **One taxonomy, two shapes.** The streaming [`Event`] form and the mutable [`Document`]
//!   tree use the *same* [`Tag`]/[`Atom`] vocabulary, so events -> tree -> events is lossless by
//!   construction and there is no wildcard arm that can silently drop a variant.
//! * **Mutable tree.** Nodes own their children (`BVec<Node>`), so filters can edit in place.
//! * **Bounded.** Tree building enforces a nesting limit and rejects unbalanced input.

mod event;
mod meta;
mod span;
mod tree;

pub use event::*;
pub use meta::*;
pub use span::*;
pub use tree::*;

pub use bumpalo::Bump;
