//! Sandboxed WebAssembly filter host runtime using `wasmtime` (M19).

use bumpalo::Bump;
use bumpalo::collections::Vec as BVec;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use thiserror::Error;
use wasmtime::{
    Config, Engine, Instance, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder,
    TypedFunc,
};
use wdconv_filter_sdk::{
    ABI_VERSION, AbiAlign, AbiAtom, AbiAttr, AbiCalloutKind, AbiCitationData, AbiCitationMode,
    AbiError, AbiItem, AbiMathNotation, AbiNode, AbiQuoteKind, AbiTag, codec,
};
use wdconv_ir::{
    Align, Atom, Attr, CalloutKind, CitationData, CitationMode, Document, Item, MathNotation, Node,
    QuoteKind, Tag, make_attr,
};

/// Default per-store linear memory ceiling (32 MiB).
pub const DEFAULT_MEMORY_LIMIT_BYTES: usize = 32 * 1024 * 1024;
/// Default per-invocation instruction fuel budget.
pub const DEFAULT_FUEL_LIMIT: u64 = 10_000_000;
/// Default per-invocation epoch watchdog timeout (2 seconds).
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(2);

/// Errors produced by the WASM filter runtime.
#[derive(Debug, Error)]
pub enum WasmFilterError {
    #[error("failed to read WASM filter `{path}`: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("WASM runtime error: {0}")]
    Wasm(#[from] wasmtime::Error),
    #[error("WASM ABI error: {0:?}")]
    Abi(AbiError),
    #[error("WASM module ABI version mismatch: expected {expected}, found {found}")]
    AbiVersionMismatch { expected: u32, found: u32 },
    #[error("WASM module missing required export `{0}`")]
    MissingExport(&'static str),
    #[error("WASM guest memory out of bounds: {0}")]
    MemoryBounds(String),
    #[error("WASM filter exceeded execution timeout")]
    Timeout,
}

impl From<AbiError> for WasmFilterError {
    fn from(err: AbiError) -> Self {
        Self::Abi(err)
    }
}

struct HostState {
    limits: StoreLimits,
}

impl HostState {
    fn new(memory_limit: usize) -> Self {
        Self {
            limits: StoreLimitsBuilder::new()
                .memory_size(memory_limit)
                .instances(10)
                .memories(2)
                .tables(2)
                .build(),
        }
    }
}

/// Compiled, sandboxed WebAssembly filter module (no WASI, fuel-metered, memory-capped).
pub struct WasmFilter {
    name: String,
    engine: Engine,
    module: Module,
    memory_limit: usize,
    fuel_limit: u64,
    timeout: Duration,
}

impl std::fmt::Debug for WasmFilter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WasmFilter")
            .field("name", &self.name)
            .field("memory_limit", &self.memory_limit)
            .field("fuel_limit", &self.fuel_limit)
            .finish()
    }
}

impl WasmFilter {
    /// Compile and validate a WASM module from raw `.wasm` bytes.
    pub fn from_bytes(name: impl Into<String>, bytes: &[u8]) -> Result<Self, WasmFilterError> {
        let mut config = Config::new();
        config.consume_fuel(true);
        config.epoch_interruption(true);
        let engine = Engine::new(&config)?;
        let module = Module::new(&engine, bytes)?;
        let filter = Self {
            name: name.into(),
            engine,
            module,
            memory_limit: DEFAULT_MEMORY_LIMIT_BYTES,
            fuel_limit: DEFAULT_FUEL_LIMIT,
            timeout: DEFAULT_TIMEOUT,
        };
        filter.verify_abi_version()?;
        Ok(filter)
    }

    /// Load, compile, and validate a WASM module from disk.
    pub fn from_file(path: &std::path::Path) -> Result<Self, WasmFilterError> {
        let bytes = std::fs::read(path).map_err(|source| WasmFilterError::Io {
            path: path.display().to_string(),
            source,
        })?;
        Self::from_bytes(path.display().to_string(), &bytes)
    }

    /// Override the linear memory ceiling (in bytes).
    #[must_use]
    pub fn with_memory_limit(mut self, bytes: usize) -> Self {
        self.memory_limit = bytes;
        self
    }

    /// Override the per-invocation fuel budget.
    #[must_use]
    pub fn with_fuel_limit(mut self, fuel: u64) -> Self {
        self.fuel_limit = fuel;
        self
    }

    /// Override the epoch watchdog timeout duration.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Module display name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Verify that the module exports `wdconv_abi_version() -> u32` matching [`ABI_VERSION`].
    pub fn verify_abi_version(&self) -> Result<(), WasmFilterError> {
        let mut store = self.new_store()?;
        let instance = self.instantiate_sandboxed(&mut store)?;
        let func: TypedFunc<(), u32> = instance
            .get_typed_func(&mut store, "wdconv_abi_version")
            .map_err(|_| WasmFilterError::MissingExport("wdconv_abi_version"))?;
        let found = func.call(&mut store, ())?;
        if found != ABI_VERSION {
            return Err(WasmFilterError::AbiVersionMismatch {
                expected: ABI_VERSION,
                found,
            });
        }
        Ok(())
    }

    fn new_store(&self) -> Result<Store<HostState>, WasmFilterError> {
        let mut store = Store::new(&self.engine, HostState::new(self.memory_limit));
        store.limiter(|s| &mut s.limits);
        store.set_fuel(self.fuel_limit)?;
        store.set_epoch_deadline(u64::MAX / 2);
        Ok(store)
    }

    /// Instantiate with an empty [`Linker`] — strictly no WASI, no filesystem, no network.
    fn instantiate_sandboxed(
        &self,
        store: &mut Store<HostState>,
    ) -> Result<Instance, WasmFilterError> {
        let linker: Linker<HostState> = Linker::new(&self.engine);
        Ok(linker.instantiate(store, &self.module)?)
    }

    /// Execute the guest's `wdconv_filter(ptr: u32, len: u32) -> u64` on raw ABI bytes.
    pub fn filter_abi_bytes(&self, input: &[u8]) -> Result<Vec<u8>, WasmFilterError> {
        let mut store = self.new_store()?;
        let instance = self.instantiate_sandboxed(&mut store)?;

        let memory: Memory = instance
            .get_memory(&mut store, "memory")
            .ok_or(WasmFilterError::MissingExport("memory"))?;
        let alloc: TypedFunc<u32, u32> = instance
            .get_typed_func(&mut store, "wdconv_alloc")
            .map_err(|_| WasmFilterError::MissingExport("wdconv_alloc"))?;
        let filter_fn: TypedFunc<(u32, u32), u64> = instance
            .get_typed_func(&mut store, "wdconv_filter")
            .map_err(|_| WasmFilterError::MissingExport("wdconv_filter"))?;

        let in_len = u32::try_from(input.len())
            .map_err(|_| WasmFilterError::MemoryBounds("input exceeds u32::MAX".into()))?;
        let in_ptr = alloc.call(&mut store, in_len)?;
        memory
            .write(&mut store, in_ptr as usize, input)
            .map_err(|e| WasmFilterError::MemoryBounds(e.to_string()))?;

        store.set_epoch_deadline(1);
        let timed_out = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(false));
        let wd_engine = self.engine.clone();
        let wd_timed_out = Arc::clone(&timed_out);
        let wd_done = Arc::clone(&done);
        let timeout = self.timeout;
        let watchdog = std::thread::spawn(move || {
            let deadline = Instant::now() + timeout;
            while !wd_done.load(Ordering::Acquire) {
                let now = Instant::now();
                if now >= deadline {
                    wd_timed_out.store(true, Ordering::Release);
                    wd_engine.increment_epoch();
                    break;
                }
                std::thread::park_timeout(deadline - now);
            }
        });

        let call_res = filter_fn.call(&mut store, (in_ptr, in_len));
        done.store(true, Ordering::Release);
        watchdog.thread().unpark();
        let _ = watchdog.join();

        let packed = match call_res {
            Ok(v) => v,
            Err(e) => {
                if timed_out.load(Ordering::Acquire) {
                    return Err(WasmFilterError::Timeout);
                }
                return Err(WasmFilterError::Wasm(e));
            }
        };
        let out_ptr = (packed >> 32) as usize;
        let out_len = (packed & 0xFFFF_FFFF) as usize;

        let mut out = vec![0u8; out_len];
        memory
            .read(&store, out_ptr, &mut out)
            .map_err(|e| WasmFilterError::MemoryBounds(e.to_string()))?;
        Ok(out)
    }

    /// Apply this WASM filter to an in-memory [`Document<'a>`] in the chapter arena.
    pub fn apply<'a>(
        &self,
        arena: &'a Bump,
        doc: &mut Document<'a>,
    ) -> Result<(), WasmFilterError> {
        let abi_nodes: Vec<AbiNode> = doc.children.iter().map(node_to_abi).collect();
        let encoded = codec::encode_nodes(&abi_nodes);
        let out_bytes = self.filter_abi_bytes(&encoded)?;
        let decoded = codec::decode_nodes(&out_bytes)?;

        let mut new_children = BVec::new_in(arena);
        for node in &decoded {
            new_children.push(abi_to_node(arena, node));
        }
        doc.children = new_children;
        Ok(())
    }

    /// Access the underlying `wasmtime::Engine` (e.g. for epoch increment in watchdogs).
    pub fn engine(&self) -> &Engine {
        &self.engine
    }
}

fn attr_to_abi(attr: Attr<'_>) -> Option<AbiAttr> {
    attr.map(|a| AbiAttr {
        id: a.id.to_string(),
        classes: a.classes.iter().map(|c| (*c).to_string()).collect(),
        kvs: a
            .kvs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect(),
    })
}

fn abi_to_attr<'a>(arena: &'a Bump, attr: &Option<AbiAttr>) -> Attr<'a> {
    attr.as_ref().and_then(|a| {
        let classes: Vec<&str> = a.classes.iter().map(String::as_str).collect();
        let kvs: Vec<(&str, &str)> = a
            .kvs
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        make_attr(arena, &a.id, &classes, &kvs)
    })
}

fn align_to_abi(a: Align) -> AbiAlign {
    match a {
        Align::Default => AbiAlign::Default,
        Align::Left => AbiAlign::Left,
        Align::Center => AbiAlign::Center,
        Align::Right => AbiAlign::Right,
    }
}

fn abi_to_align(a: AbiAlign) -> Align {
    match a {
        AbiAlign::Default => Align::Default,
        AbiAlign::Left => Align::Left,
        AbiAlign::Center => Align::Center,
        AbiAlign::Right => Align::Right,
    }
}

fn node_to_abi(node: &Node<'_>) -> AbiNode {
    let item = match node.item {
        Item::Tag(tag) => AbiItem::Tag(match tag {
            Tag::Paragraph => AbiTag::Paragraph,
            Tag::Plain => AbiTag::Plain,
            Tag::Heading { level, attr } => AbiTag::Heading {
                level,
                attr: attr_to_abi(attr),
            },
            Tag::BlockQuote => AbiTag::BlockQuote,
            Tag::Callout(c) => AbiTag::Callout(match c {
                CalloutKind::Note => AbiCalloutKind::Note,
                CalloutKind::Tip => AbiCalloutKind::Tip,
                CalloutKind::Important => AbiCalloutKind::Important,
                CalloutKind::Warning => AbiCalloutKind::Warning,
                CalloutKind::Caution => AbiCalloutKind::Caution,
            }),
            Tag::CodeBlock { lang, attr } => AbiTag::CodeBlock {
                lang: lang.to_string(),
                attr: attr_to_abi(attr),
            },
            Tag::List { start } => AbiTag::List { start },
            Tag::ListItem { checked } => AbiTag::ListItem { checked },
            Tag::DefinitionList => AbiTag::DefinitionList,
            Tag::DefinitionTerm => AbiTag::DefinitionTerm,
            Tag::DefinitionDef => AbiTag::DefinitionDef,
            Tag::LineBlock => AbiTag::LineBlock,
            Tag::Line => AbiTag::Line,
            Tag::Table { aligns, attr } => AbiTag::Table {
                aligns: aligns.iter().copied().map(align_to_abi).collect(),
                attr: attr_to_abi(attr),
            },
            Tag::TableHead => AbiTag::TableHead,
            Tag::TableBody => AbiTag::TableBody,
            Tag::TableFoot => AbiTag::TableFoot,
            Tag::TableRow => AbiTag::TableRow,
            Tag::TableCell {
                align,
                colspan,
                rowspan,
                header,
            } => AbiTag::TableCell {
                align: align_to_abi(align),
                colspan,
                rowspan,
                header,
            },
            Tag::Caption => AbiTag::Caption,
            Tag::Div { attr } => AbiTag::Div {
                attr: attr_to_abi(attr),
            },
            Tag::Figure { attr } => AbiTag::Figure {
                attr: attr_to_abi(attr),
            },
            Tag::FootnoteDefinition { label } => AbiTag::FootnoteDefinition {
                label: label.to_string(),
            },
            Tag::Emphasis => AbiTag::Emphasis,
            Tag::Strong => AbiTag::Strong,
            Tag::Strikethrough => AbiTag::Strikethrough,
            Tag::Superscript => AbiTag::Superscript,
            Tag::Subscript => AbiTag::Subscript,
            Tag::Underline => AbiTag::Underline,
            Tag::SmallCaps => AbiTag::SmallCaps,
            Tag::Link { url, title, attr } => AbiTag::Link {
                url: url.to_string(),
                title: title.to_string(),
                attr: attr_to_abi(attr),
            },
            Tag::Image { url, title, attr } => AbiTag::Image {
                url: url.to_string(),
                title: title.to_string(),
                attr: attr_to_abi(attr),
            },
            Tag::Span { attr } => AbiTag::Span {
                attr: attr_to_abi(attr),
            },
            Tag::Quoted(q) => AbiTag::Quoted(match q {
                QuoteKind::Single => AbiQuoteKind::Single,
                QuoteKind::Double => AbiQuoteKind::Double,
            }),
            Tag::Ruby => AbiTag::Ruby,
            Tag::RubyText => AbiTag::RubyText,
            Tag::CiteCluster => AbiTag::CiteCluster,
        }),
        Item::Atom(atom) => AbiItem::Atom(match atom {
            Atom::Text(s) => AbiAtom::Text(s.to_string()),
            Atom::Code { text, attr } => AbiAtom::Code {
                text: text.to_string(),
                attr: attr_to_abi(attr),
            },
            Atom::SoftBreak => AbiAtom::SoftBreak,
            Atom::HardBreak => AbiAtom::HardBreak,
            Atom::Rule => AbiAtom::Rule,
            Atom::Math {
                notation,
                display,
                source,
            } => AbiAtom::Math {
                notation: match notation {
                    MathNotation::Latex => AbiMathNotation::Latex,
                    MathNotation::Typst => AbiMathNotation::Typst,
                    MathNotation::AsciiMath => AbiMathNotation::AsciiMath,
                    MathNotation::MathMl => AbiMathNotation::MathMl,
                },
                display,
                source: source.to_string(),
            },
            Atom::RawInline { format, text } => AbiAtom::RawInline {
                format: format.to_string(),
                text: text.to_string(),
            },
            Atom::RawBlock { format, text } => AbiAtom::RawBlock {
                format: format.to_string(),
                text: text.to_string(),
            },
            Atom::FootnoteReference(l) => AbiAtom::FootnoteReference(l.to_string()),
            Atom::Citation(c) => AbiAtom::Citation(AbiCitationData {
                key: c.key.to_string(),
                prefix: c.prefix.to_string(),
                suffix: c.suffix.to_string(),
                locator: c.locator.to_string(),
                mode: match c.mode {
                    CitationMode::Normal => AbiCitationMode::Normal,
                    CitationMode::SuppressAuthor => AbiCitationMode::SuppressAuthor,
                    CitationMode::AuthorOnly => AbiCitationMode::AuthorOnly,
                },
            }),
        }),
    };
    let children = node.children.iter().map(node_to_abi).collect();
    AbiNode { item, children }
}

fn abi_to_node<'a>(arena: &'a Bump, node: &AbiNode) -> Node<'a> {
    let item = match &node.item {
        AbiItem::Tag(tag) => Item::Tag(match tag {
            AbiTag::Paragraph => Tag::Paragraph,
            AbiTag::Plain => Tag::Plain,
            AbiTag::Heading { level, attr } => Tag::Heading {
                level: *level,
                attr: abi_to_attr(arena, attr),
            },
            AbiTag::BlockQuote => Tag::BlockQuote,
            AbiTag::Callout(c) => Tag::Callout(match c {
                AbiCalloutKind::Note => CalloutKind::Note,
                AbiCalloutKind::Tip => CalloutKind::Tip,
                AbiCalloutKind::Important => CalloutKind::Important,
                AbiCalloutKind::Warning => CalloutKind::Warning,
                AbiCalloutKind::Caution => CalloutKind::Caution,
            }),
            AbiTag::CodeBlock { lang, attr } => Tag::CodeBlock {
                lang: arena.alloc_str(lang),
                attr: abi_to_attr(arena, attr),
            },
            AbiTag::List { start } => Tag::List { start: *start },
            AbiTag::ListItem { checked } => Tag::ListItem { checked: *checked },
            AbiTag::DefinitionList => Tag::DefinitionList,
            AbiTag::DefinitionTerm => Tag::DefinitionTerm,
            AbiTag::DefinitionDef => Tag::DefinitionDef,
            AbiTag::LineBlock => Tag::LineBlock,
            AbiTag::Line => Tag::Line,
            AbiTag::Table { aligns, attr } => {
                let slice: Vec<Align> = aligns.iter().copied().map(abi_to_align).collect();
                Tag::Table {
                    aligns: arena.alloc_slice_copy(&slice),
                    attr: abi_to_attr(arena, attr),
                }
            }
            AbiTag::TableHead => Tag::TableHead,
            AbiTag::TableBody => Tag::TableBody,
            AbiTag::TableFoot => Tag::TableFoot,
            AbiTag::TableRow => Tag::TableRow,
            AbiTag::TableCell {
                align,
                colspan,
                rowspan,
                header,
            } => Tag::TableCell {
                align: abi_to_align(*align),
                colspan: *colspan,
                rowspan: *rowspan,
                header: *header,
            },
            AbiTag::Caption => Tag::Caption,
            AbiTag::Div { attr } => Tag::Div {
                attr: abi_to_attr(arena, attr),
            },
            AbiTag::Figure { attr } => Tag::Figure {
                attr: abi_to_attr(arena, attr),
            },
            AbiTag::FootnoteDefinition { label } => Tag::FootnoteDefinition {
                label: arena.alloc_str(label),
            },
            AbiTag::Emphasis => Tag::Emphasis,
            AbiTag::Strong => Tag::Strong,
            AbiTag::Strikethrough => Tag::Strikethrough,
            AbiTag::Superscript => Tag::Superscript,
            AbiTag::Subscript => Tag::Subscript,
            AbiTag::Underline => Tag::Underline,
            AbiTag::SmallCaps => Tag::SmallCaps,
            AbiTag::Link { url, title, attr } => Tag::Link {
                url: arena.alloc_str(url),
                title: arena.alloc_str(title),
                attr: abi_to_attr(arena, attr),
            },
            AbiTag::Image { url, title, attr } => Tag::Image {
                url: arena.alloc_str(url),
                title: arena.alloc_str(title),
                attr: abi_to_attr(arena, attr),
            },
            AbiTag::Span { attr } => Tag::Span {
                attr: abi_to_attr(arena, attr),
            },
            AbiTag::Quoted(q) => Tag::Quoted(match q {
                AbiQuoteKind::Single => QuoteKind::Single,
                AbiQuoteKind::Double => QuoteKind::Double,
            }),
            AbiTag::Ruby => Tag::Ruby,
            AbiTag::RubyText => Tag::RubyText,
            AbiTag::CiteCluster => Tag::CiteCluster,
        }),
        AbiItem::Atom(atom) => Item::Atom(match atom {
            AbiAtom::Text(s) => Atom::Text(arena.alloc_str(s)),
            AbiAtom::Code { text, attr } => Atom::Code {
                text: arena.alloc_str(text),
                attr: abi_to_attr(arena, attr),
            },
            AbiAtom::SoftBreak => Atom::SoftBreak,
            AbiAtom::HardBreak => Atom::HardBreak,
            AbiAtom::Rule => Atom::Rule,
            AbiAtom::Math {
                notation,
                display,
                source,
            } => Atom::Math {
                notation: match notation {
                    AbiMathNotation::Latex => MathNotation::Latex,
                    AbiMathNotation::Typst => MathNotation::Typst,
                    AbiMathNotation::AsciiMath => MathNotation::AsciiMath,
                    AbiMathNotation::MathMl => MathNotation::MathMl,
                },
                display: *display,
                source: arena.alloc_str(source),
            },
            AbiAtom::RawInline { format, text } => Atom::RawInline {
                format: arena.alloc_str(format),
                text: arena.alloc_str(text),
            },
            AbiAtom::RawBlock { format, text } => Atom::RawBlock {
                format: arena.alloc_str(format),
                text: arena.alloc_str(text),
            },
            AbiAtom::FootnoteReference(l) => Atom::FootnoteReference(arena.alloc_str(l)),
            AbiAtom::Citation(c) => Atom::Citation(arena.alloc(CitationData {
                key: arena.alloc_str(&c.key),
                prefix: arena.alloc_str(&c.prefix),
                suffix: arena.alloc_str(&c.suffix),
                locator: arena.alloc_str(&c.locator),
                mode: match c.mode {
                    AbiCitationMode::Normal => CitationMode::Normal,
                    AbiCitationMode::SuppressAuthor => CitationMode::SuppressAuthor,
                    AbiCitationMode::AuthorOnly => CitationMode::AuthorOnly,
                },
            })),
        }),
    };
    let mut children = BVec::new_in(arena);
    for child in &node.children {
        children.push(abi_to_node(arena, child));
    }
    Node { item, children }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wdconv_ir::{Event, TagKind, build_infallible};

    #[test]
    fn rejects_wasi_imports_without_linker_permissions() {
        let wat = r#"
            (module
                (import "wasi_snapshot_preview1" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
                (func (export "wdconv_abi_version") (result i32) (i32.const 1))
            )
        "#;
        let wasm = wat::parse_str(wat).unwrap();
        let err = WasmFilter::from_bytes("wasi_escape", &wasm).unwrap_err();
        assert!(matches!(err, WasmFilterError::Wasm(_)), "got: {err:?}");
    }

    #[test]
    fn rejects_abi_version_mismatch() {
        let wat = r#"
            (module
                (func (export "wdconv_abi_version") (result i32) (i32.const 99))
            )
        "#;
        let wasm = wat::parse_str(wat).unwrap();
        let err = WasmFilter::from_bytes("bad_abi", &wasm).unwrap_err();
        assert!(
            matches!(
                err,
                WasmFilterError::AbiVersionMismatch {
                    expected: 1,
                    found: 99
                }
            ),
            "got: {err:?}"
        );
    }

    #[test]
    fn enforces_fuel_exhaustion_trap() {
        let wat = r#"
            (module
                (memory (export "memory") 1)
                (func (export "wdconv_abi_version") (result i32) (i32.const 1))
                (func (export "wdconv_alloc") (param i32) (result i32) (i32.const 0))
                (func (export "wdconv_filter") (param i32 i32) (result i64)
                    (loop $inf
                        (br $inf)
                    )
                    (i64.const 0)
                )
            )
        "#;
        let wasm = wat::parse_str(wat).unwrap();
        let filter = WasmFilter::from_bytes("inf_loop", &wasm)
            .unwrap()
            .with_fuel_limit(5_000);
        let err = filter.filter_abi_bytes(&[]).unwrap_err();
        assert!(matches!(err, WasmFilterError::Wasm(_)), "got: {err:?}");
    }

    #[test]
    fn enforces_epoch_interruption_watchdog() {
        let wat = r#"
            (module
                (memory (export "memory") 1)
                (func (export "wdconv_abi_version") (result i32) (i32.const 1))
                (func (export "wdconv_alloc") (param i32) (result i32) (i32.const 0))
                (func (export "wdconv_filter") (param i32 i32) (result i64)
                    (loop $inf
                        (br $inf)
                    )
                    (i64.const 0)
                )
            )
        "#;
        let wasm = wat::parse_str(wat).unwrap();
        let filter = WasmFilter::from_bytes("epoch_loop", &wasm)
            .unwrap()
            .with_fuel_limit(1_000_000_000)
            .with_timeout(Duration::from_millis(50));
        let err = filter.filter_abi_bytes(&[]).unwrap_err();
        assert!(matches!(err, WasmFilterError::Timeout), "got: {err:?}");
    }

    #[test]
    fn enforces_32mb_store_memory_limit() {
        // 600 pages = 38.4 MiB > 32 MiB StoreLimits cap -> memory.grow returns -1.
        let wat = r#"
            (module
                (memory (export "memory") 1)
                (func (export "wdconv_abi_version") (result i32) (i32.const 1))
                (func (export "wdconv_alloc") (param i32) (result i32) (i32.const 0))
                (func (export "wdconv_filter") (param i32 i32) (result i64)
                    (drop (memory.grow (i32.const 600)))
                    ;; return packed (ptr=0, len=param1) so echo passes if grow failed safely
                    (i64.extend_i32_u (local.get 1))
                )
            )
        "#;
        let wasm = wat::parse_str(wat).unwrap();
        let filter = WasmFilter::from_bytes("mem_bomb", &wasm).unwrap();
        let mut store = filter.new_store().unwrap();
        let instance = filter.instantiate_sandboxed(&mut store).unwrap();
        let mem = instance.get_memory(&mut store, "memory").unwrap();
        let grew = mem.grow(&mut store, 600);
        assert!(grew.is_err(), "memory.grow past 32 MiB must be denied");
    }

    #[test]
    fn round_trip_echo_filter_on_document() {
        let wat = r#"
            (module
                (memory (export "memory") 1)
                (func (export "wdconv_abi_version") (result i32) (i32.const 1))
                (func (export "wdconv_alloc") (param i32) (result i32) (i32.const 1024))
                (func (export "wdconv_filter") (param $ptr i32) (param $len i32) (result i64)
                    (i64.or
                        (i64.shl (i64.extend_i32_u (local.get $ptr)) (i64.const 32))
                        (i64.extend_i32_u (local.get $len))
                    )
                )
            )
        "#;
        let wasm = wat::parse_str(wat).unwrap();
        let filter = WasmFilter::from_bytes("echo", &wasm).unwrap();

        let arena = Bump::new();
        let mut doc = build_infallible(
            &arena,
            vec![
                Event::Start(Tag::Paragraph),
                Event::Atom(Atom::Text("wasm ok")),
                Event::End(TagKind::Paragraph),
            ],
            64,
        )
        .unwrap();

        filter.apply(&arena, &mut doc).unwrap();
        let events: Vec<_> = doc.events().collect();
        assert_eq!(
            events,
            vec![
                Event::Start(Tag::Paragraph),
                Event::Atom(Atom::Text("wasm ok")),
                Event::End(TagKind::Paragraph),
            ]
        );
    }
}
