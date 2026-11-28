use crate::event::*;
use crate::meta::MetaValue;
use bumpalo::Bump;
use bumpalo::collections::Vec as BVec;

/// A tree node. Children are owned *inside the arena* (`BVec`), so the whole tree is released by
/// dropping the arena and nodes can be mutated in place through `&mut Document`.
#[derive(Debug)]
pub struct Node<'a> {
    pub item: Item<'a>,
    pub children: BVec<'a, Node<'a>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Item<'a> {
    Tag(Tag<'a>),
    Atom(Atom<'a>),
}

#[derive(Debug)]
pub struct Document<'a> {
    /// Document-level metadata map (arena-allocated), e.g. from YAML/TOML front matter.
    pub meta: Option<&'a [(&'a str, MetaValue<'a>)]>,
    pub children: BVec<'a, Node<'a>>,
}

impl<'a> Document<'a> {
    /// Attach metadata to the document.
    #[must_use]
    pub fn with_meta(mut self, meta: Option<&'a [(&'a str, MetaValue<'a>)]>) -> Self {
        self.meta = meta;
        self
    }

    /// Look up a top-level metadata key.
    #[must_use]
    pub fn get_meta(&self, key: &str) -> Option<&MetaValue<'a>> {
        self.meta.and_then(|kvs| {
            kvs.iter()
                .find_map(|(k, v)| if *k == key { Some(v) } else { None })
        })
    }
}

/// Maximum nesting depth enforced by [`build`] unless the caller passes another limit.
pub const DEFAULT_MAX_DEPTH: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildError {
    /// An `End` event did not match the innermost open tag.
    Mismatched {
        expected: Option<TagKind>,
        found: TagKind,
    },
    /// The stream ended with tags still open.
    Unclosed(TagKind),
    /// Nesting exceeded the limit.
    TooDeep(usize),
    /// The producer reported an error.
    Stream(StreamError),
}

impl std::fmt::Display for BuildError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BuildError::Mismatched { expected, found } => write!(
                f,
                "mismatched end tag: found {found:?}, expected {expected:?}"
            ),
            BuildError::Unclosed(k) => write!(f, "unclosed tag at end of stream: {k:?}"),
            BuildError::TooDeep(n) => write!(f, "nesting deeper than {n}"),
            BuildError::Stream(e) => write!(f, "stream error: {e}"),
        }
    }
}

impl std::error::Error for BuildError {}

struct Frame<'a> {
    tag: Tag<'a>,
    kids: BVec<'a, Node<'a>>,
}

/// Build a tree from a *fallible* event stream. Never panics and never recurses.
pub fn build<'a, I>(
    arena: &'a Bump,
    events: I,
    max_depth: usize,
) -> Result<Document<'a>, BuildError>
where
    I: IntoIterator<Item = Result<Event<'a>, StreamError>>,
{
    let mut root: BVec<'a, Node<'a>> = BVec::new_in(arena);
    let mut stack: Vec<Frame<'a>> = Vec::new();
    for ev in events {
        match ev.map_err(BuildError::Stream)? {
            Event::Start(tag) => {
                if stack.len() >= max_depth {
                    return Err(BuildError::TooDeep(max_depth));
                }
                stack.push(Frame {
                    tag,
                    kids: BVec::new_in(arena),
                });
            }
            Event::Atom(atom) => {
                let node = Node {
                    item: Item::Atom(atom),
                    children: BVec::new_in(arena),
                };
                match stack.last_mut() {
                    Some(f) => f.kids.push(node),
                    None => root.push(node),
                }
            }
            Event::End(kind) => {
                let frame = stack.pop().ok_or(BuildError::Mismatched {
                    expected: None,
                    found: kind,
                })?;
                if frame.tag.kind() != kind {
                    return Err(BuildError::Mismatched {
                        expected: Some(frame.tag.kind()),
                        found: kind,
                    });
                }
                let node = Node {
                    item: Item::Tag(frame.tag),
                    children: frame.kids,
                };
                match stack.last_mut() {
                    Some(f) => f.kids.push(node),
                    None => root.push(node),
                }
            }
        }
    }
    if let Some(f) = stack.last() {
        return Err(BuildError::Unclosed(f.tag.kind()));
    }
    Ok(Document {
        meta: None,
        children: root,
    })
}

/// Convenience for infallible sources (tests, filters that already hold events).
pub fn build_infallible<'a, I: IntoIterator<Item = Event<'a>>>(
    arena: &'a Bump,
    events: I,
    max_depth: usize,
) -> Result<Document<'a>, BuildError> {
    build(arena, events.into_iter().map(Ok), max_depth)
}

struct Cursor<'d, 'a> {
    children: &'d [Node<'a>],
    idx: usize,
    close: Option<TagKind>,
}

/// Iterative (non-recursive) event iterator over a tree.
pub struct Events<'d, 'a> {
    stack: Vec<Cursor<'d, 'a>>,
}

impl<'a> Document<'a> {
    pub fn events(&self) -> Events<'_, 'a> {
        Events {
            stack: vec![Cursor {
                children: &self.children,
                idx: 0,
                close: None,
            }],
        }
    }
}

impl<'d, 'a> Iterator for Events<'d, 'a> {
    type Item = Event<'a>;

    fn next(&mut self) -> Option<Event<'a>> {
        loop {
            let top = self.stack.last_mut()?;
            if top.idx < top.children.len() {
                let node: &'d Node<'a> = &top.children[top.idx];
                top.idx += 1;
                match node.item {
                    Item::Tag(tag) => {
                        self.stack.push(Cursor {
                            children: &node.children,
                            idx: 0,
                            close: Some(tag.kind()),
                        });
                        return Some(Event::Start(tag));
                    }
                    Item::Atom(atom) => return Some(Event::Atom(atom)),
                }
            }
            let done = self.stack.pop()?;
            if let Some(kind) = done.close {
                return Some(Event::End(kind));
            }
        }
    }
}

impl<'a> Node<'a> {
    /// Plain-text content of this subtree (text, code and math sources), used for alt text and titles.
    pub fn plain_text(&self, out: &mut String) {
        let mut stack: Vec<&Node<'a>> = vec![self];
        while let Some(n) = stack.pop() {
            match n.item {
                Item::Atom(Atom::Text(t)) | Item::Atom(Atom::Code { text: t, .. }) => {
                    out.push_str(t)
                }
                Item::Atom(Atom::Math { source, .. }) => out.push_str(source),
                Item::Atom(Atom::SoftBreak) | Item::Atom(Atom::HardBreak) => out.push(' '),
                _ => {}
            }
            for c in n.children.iter().rev() {
                stack.push(c);
            }
        }
    }
}
