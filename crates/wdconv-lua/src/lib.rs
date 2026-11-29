//! Sandboxed Lua 5.4 filter runtime for wdconv (M18).

pub mod tree;

use bumpalo::Bump;
use mlua::{HookTriggers, Lua, LuaOptions, StdLib, Table, Value, VmState};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use thiserror::Error;
use wdconv_ir::Document;

pub use tree::Filter;

/// Errors returned by the sandboxed Lua filter runtime.
#[derive(Debug, Error)]
pub enum LuaFilterError {
    #[error("failed to read Lua filter `{path}`: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("Lua runtime error: {0}")]
    Runtime(#[from] mlua::Error),
    #[error("Lua filter exceeded execution timeout")]
    Timeout,
    #[error("post-filter IR tree validation failed: {0}")]
    Validation(String),
}

/// Create a sandboxed Lua 5.4 VM restricted to `TABLE`, `STRING`, `MATH`, and `UTF8` (plus Lua base).
///
/// Strictly omits `io`, `os`, `package`, `debug`, and filesystem loaders (`dofile`, `loadfile`).
pub fn create_sandboxed_lua() -> Result<Lua, LuaFilterError> {
    let libs = StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8;
    let lua = Lua::new_with(libs, LuaOptions::default())?;
    let globals = lua.globals();
    // Remove base globals that touch the filesystem or dynamic code loading.
    globals.set("dofile", Value::Nil)?;
    globals.set("loadfile", Value::Nil)?;
    install_redos_guard(&lua)?;
    tree::register_pandoc_helpers(&lua)?;
    Ok(lua)
}

/// Guard Lua's C-level pattern matching (`string.find`, `string.match`, `string.gmatch`,
/// `string.gsub`) against catastrophic backtracking (ReDoS), since C calls do not yield to
/// VM instruction hooks.
fn install_redos_guard(lua: &Lua) -> Result<(), LuaFilterError> {
    let string_tbl: Table = lua.globals().get("string")?;
    for fn_name in ["find", "match", "gmatch", "gsub"] {
        let orig: mlua::Function = string_tbl.get(fn_name)?;
        let guarded = lua.create_function(move |_lua, args: mlua::MultiValue| {
            let mut it = args.iter();
            let subj_len = match it.next() {
                Some(Value::String(s)) => s.as_bytes().len(),
                _ => 0,
            };
            if let Some(Value::String(pat)) = it.next() {
                let pat_str = pat.to_str()?;
                if subj_len > 16 && count_lua_quantifiers(&pat_str) >= 4 {
                    return Err(mlua::Error::RuntimeError(
                        "Lua pattern rejected: potential ReDoS (too many backtracking quantifiers)"
                            .into(),
                    ));
                }
            }
            orig.call::<mlua::MultiValue>(args)
        })?;
        string_tbl.set(fn_name, guarded)?;
    }
    Ok(())
}

fn count_lua_quantifiers(pat: &str) -> usize {
    let mut count = 0usize;
    let mut escaped = false;
    for b in pat.bytes() {
        if escaped {
            escaped = false;
            continue;
        }
        if b == b'%' {
            escaped = true;
            continue;
        }
        if matches!(b, b'*' | b'+' | b'-') {
            count += 1;
        }
    }
    count
}

/// Default per-filter Lua VM memory ceiling (32 MiB).
pub const DEFAULT_MEMORY_LIMIT_BYTES: usize = 32 * 1024 * 1024;
/// Default per-filter execution timeout (2 seconds).
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(2);

/// A compiled/source-backed Lua 5.4 filter implementing [`Filter`].
#[derive(Debug, Clone)]
pub struct LuaFilter {
    name: String,
    source: String,
    memory_limit: usize,
    timeout: Duration,
}

impl LuaFilter {
    /// Create a Lua filter from an in-memory script string with default 32 MiB / 2s limits.
    pub fn from_source(name: impl Into<String>, source: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            source: source.into(),
            memory_limit: DEFAULT_MEMORY_LIMIT_BYTES,
            timeout: DEFAULT_TIMEOUT,
        }
    }

    /// Load a Lua filter script from disk with default 32 MiB / 2s limits.
    pub fn from_file(path: &Path) -> Result<Self, LuaFilterError> {
        let source = std::fs::read_to_string(path).map_err(|source| LuaFilterError::Io {
            path: path.display().to_string(),
            source,
        })?;
        Ok(Self {
            name: path.display().to_string(),
            source,
            memory_limit: DEFAULT_MEMORY_LIMIT_BYTES,
            timeout: DEFAULT_TIMEOUT,
        })
    }

    /// Override the memory ceiling (in bytes).
    #[must_use]
    pub fn with_memory_limit(mut self, bytes: usize) -> Self {
        self.memory_limit = bytes;
        self
    }

    /// Override the watchdog timeout duration.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    fn collect_handler_tables(&self, lua: &Lua) -> Result<Vec<Table>, LuaFilterError> {
        let ret: Value = lua.load(&self.source).set_name(&self.name).eval()?;
        match ret {
            Value::Table(tbl) => {
                // Either a single filter table (`{ Str = fn }`) or a sequence of filter tables (`{ { ... }, { ... } }`).
                if tbl.raw_len() > 0 {
                    let mut passes = Vec::new();
                    for item in tbl.sequence_values::<Value>() {
                        if let Value::Table(pass) = item? {
                            passes.push(pass);
                        }
                    }
                    if !passes.is_empty() {
                        return Ok(passes);
                    }
                }
                Ok(vec![tbl])
            }
            Value::Nil => {
                // Pandoc also allows defining global handler functions (e.g. `function Str(el) ... end`).
                let pass = lua.create_table()?;
                let globals = lua.globals();
                for pair in globals.pairs::<String, Value>() {
                    let (k, v) = pair?;
                    if matches!(v, Value::Function(_))
                        && k.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                    {
                        pass.set(k, v)?;
                    }
                }
                Ok(vec![pass])
            }
            other => Err(LuaFilterError::Runtime(mlua::Error::RuntimeError(format!(
                "Lua filter `{}` returned `{}` (expected table or nil)",
                self.name,
                other.type_name()
            )))),
        }
    }
}

impl Filter for LuaFilter {
    fn name(&self) -> &str {
        &self.name
    }

    fn apply<'a>(&self, arena: &'a Bump, doc: &mut Document<'a>) -> Result<(), LuaFilterError> {
        let lua = create_sandboxed_lua()?;
        lua.set_memory_limit(self.memory_limit)?;

        let timed_out = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(false));

        let hook_flag = Arc::clone(&timed_out);
        lua.set_hook(
            HookTriggers::new().every_nth_instruction(10_000),
            move |_lua, _debug| {
                if hook_flag.load(Ordering::Relaxed) {
                    Err(mlua::Error::RuntimeError(
                        "Lua filter execution timed out".into(),
                    ))
                } else {
                    Ok(VmState::Continue)
                }
            },
        );

        let wd_timed_out = Arc::clone(&timed_out);
        let wd_done = Arc::clone(&done);
        let timeout = self.timeout;
        let watchdog = std::thread::spawn(move || {
            let deadline = Instant::now() + timeout;
            while !wd_done.load(Ordering::Acquire) {
                let now = Instant::now();
                if now >= deadline {
                    wd_timed_out.store(true, Ordering::Release);
                    break;
                }
                std::thread::park_timeout(deadline - now);
            }
        });

        let exec_res = (|| -> Result<(), LuaFilterError> {
            let passes = self.collect_handler_tables(&lua)?;
            for pass in &passes {
                tree::apply_handler_table(&lua, arena, doc, pass)?;
            }
            Ok(())
        })();

        done.store(true, Ordering::Release);
        watchdog.thread().unpark();
        let _ = watchdog.join();

        if timed_out.load(Ordering::Acquire) {
            return Err(LuaFilterError::Timeout);
        }
        exec_res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_blocks_dangerous_globals_and_allows_safe_stdlibs() {
        let lua = create_sandboxed_lua().unwrap();
        let globals = lua.globals();

        for blocked in ["io", "os", "package", "debug", "dofile", "loadfile"] {
            let v: Value = globals.get(blocked).unwrap();
            assert!(
                matches!(v, Value::Nil),
                "expected global `{blocked}` to be nil in sandbox"
            );
        }

        let res: String = lua
            .load("return string.upper('ok') .. ':' .. tostring(math.abs(-4)) .. ':' .. tostring(utf8.len('abc'))")
            .eval()
            .unwrap();
        assert_eq!(res, "OK:4:3");
    }

    #[test]
    fn node_mutation_rules_nil_replace_splice_delete() {
        use wdconv_ir::{Atom, Event, Tag, build_infallible};

        let arena = Bump::new();
        let events = vec![
            Event::Start(Tag::Paragraph),
            Event::Atom(Atom::Text("keep")),
            Event::Atom(Atom::SoftBreak),
            Event::Atom(Atom::Text("replace")),
            Event::Atom(Atom::SoftBreak),
            Event::Atom(Atom::Text("splice")),
            Event::Atom(Atom::SoftBreak),
            Event::Atom(Atom::Text("drop")),
            Event::End(wdconv_ir::TagKind::Paragraph),
        ];
        let mut doc = build_infallible(&arena, events, 64).unwrap();

        let script = r#"
            return {
                Str = function(el)
                    if el.text == "keep" then
                        return nil
                    elseif el.text == "replace" then
                        return pandoc.Str("REPLACED")
                    elseif el.text == "splice" then
                        return { pandoc.Str("A"), pandoc.Str("B") }
                    elseif el.text == "drop" then
                        return {}
                    end
                end
            }
        "#;
        let filter = LuaFilter::from_source("mutation_test", script);
        filter.apply(&arena, &mut doc).unwrap();

        let mut texts = Vec::new();
        for ev in doc.events() {
            if let Event::Atom(Atom::Text(t)) = ev {
                texts.push(t);
            }
        }
        assert_eq!(texts, vec!["keep", "REPLACED", "A", "B"]);
    }
}
