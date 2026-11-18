use bumpalo::Bump;
use wdconv_core::{FrontMatter, FrontMatterValue};

/// An arena-allocated metadata value.
/// Models the subset of YAML/TOML/JSON metadata used by documents and chapters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MetaValue<'a> {
    /// String scalar.
    String(&'a str),
    /// Boolean scalar (`true` or `false`).
    Bool(bool),
    /// Numeric scalar (stored as exact string representation).
    Number(&'a str),
    /// Ordered list of metadata values.
    List(&'a [MetaValue<'a>]),
    /// Key-value mapping of metadata values.
    Map(&'a [(&'a str, MetaValue<'a>)]),
}

impl<'a> MetaValue<'a> {
    /// Recursively converts an owned [`FrontMatterValue`] into an arena-allocated [`MetaValue`].
    pub fn from_front_matter_value(arena: &'a Bump, val: &FrontMatterValue) -> Self {
        match val {
            FrontMatterValue::String(s) => MetaValue::String(arena.alloc_str(s)),
            FrontMatterValue::Bool(b) => MetaValue::Bool(*b),
            FrontMatterValue::Number(n) => MetaValue::Number(arena.alloc_str(n)),
            FrontMatterValue::List(items) => {
                let converted: Vec<MetaValue<'a>> = items
                    .iter()
                    .map(|item| Self::from_front_matter_value(arena, item))
                    .collect();
                MetaValue::List(arena.alloc_slice_copy(&converted))
            }
            FrontMatterValue::Map(map) => {
                let converted: Vec<(&'a str, MetaValue<'a>)> = map
                    .iter()
                    .map(|(k, v)| {
                        (
                            &*arena.alloc_str(k),
                            Self::from_front_matter_value(arena, v),
                        )
                    })
                    .collect();
                MetaValue::Map(arena.alloc_slice_copy(&converted))
            }
        }
    }

    /// Converts an owned [`FrontMatter`] into an arena-allocated metadata key-value slice.
    pub fn from_front_matter(
        arena: &'a Bump,
        fm: &FrontMatter,
    ) -> &'a [(&'a str, MetaValue<'a>)] {
        let entries: Vec<(&'a str, MetaValue<'a>)> = fm
            .fields
            .iter()
            .map(|(k, v)| {
                (
                    &*arena.alloc_str(k),
                    Self::from_front_matter_value(arena, v),
                )
            })
            .collect();
        arena.alloc_slice_copy(&entries)
    }
}

/// Helper to allocate an arena-backed metadata map from borrowed key-value pairs.
pub fn make_meta_map<'a>(
    arena: &'a Bump,
    kvs: &[(&str, MetaValue<'a>)],
) -> &'a [(&'a str, MetaValue<'a>)] {
    let allocated: Vec<(&'a str, MetaValue<'a>)> = kvs
        .iter()
        .map(|(k, v)| (&*arena.alloc_str(k), *v))
        .collect();
    arena.alloc_slice_copy(&allocated)
}

/// Helper to allocate an arena-backed metadata list.
pub fn make_meta_list<'a>(
    arena: &'a Bump,
    items: &[MetaValue<'a>],
) -> &'a [MetaValue<'a>] {
    arena.alloc_slice_copy(items)
}
