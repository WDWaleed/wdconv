//! Sandboxed Lua 5.4 filter runtime for wdconv (M18).

use mlua::{Lua, LuaOptions, StdLib, Value};
use thiserror::Error;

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

/// Create a sandboxed Lua 5.4 VM restricted to `BASE`, `TABLE`, `STRING`, `MATH`, and `UTF8`.
///
/// Strictly omits `io`, `os`, `package`, `debug`, and filesystem loaders (`dofile`, `loadfile`).
pub fn create_sandboxed_lua() -> Result<Lua, LuaFilterError> {
    let libs = StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8;
    let lua = Lua::new_with(libs, LuaOptions::default())?;
    let globals = lua.globals();
    // Remove base globals that touch the filesystem or dynamic code loading.
    globals.set("dofile", Value::Nil)?;
    globals.set("loadfile", Value::Nil)?;
    Ok(lua)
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
}
