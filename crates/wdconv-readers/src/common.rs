use bumpalo::Bump;
use std::path::Path;
use wdconv_assets::AssetStore;
use wdconv_core::text::{percent_decode, url_has_scheme, url_is_safe};
use wdconv_core::{Limits, RawPolicy, Report};

/// Everything a reader needs besides the text itself. All references: cheap to build per chapter.
pub struct ReadCtx<'c> {
    pub assets: &'c AssetStore,
    pub report: &'c Report,
    /// Input root; images must resolve inside it.
    pub root: &'c Path,
    /// Directory of the chapter being read (relative image paths resolve against it).
    pub base_dir: &'c Path,
    pub limits: &'c Limits,
    pub raw: RawPolicy,
    /// Display name used in diagnostics.
    pub source: &'c str,
}

/// Resolve a link target. Unsafe schemes become the empty string (writers then drop the link).
pub(crate) fn resolve_link<'a>(arena: &'a Bump, ctx: &ReadCtx<'_>, url: &str) -> &'a str {
    if url_is_safe(url) {
        arena.alloc_str(url.trim())
    } else {
        ctx.report.warn(
            "unsafe-url",
            ctx.source,
            format!(
                "link target rejected: {}",
                url.chars().take(40).collect::<String>()
            ),
        );
        ""
    }
}

/// Resolve an image reference to `asset:<name>` or `""` (rejected). Remote URLs are kept as-is so
/// the writer can substitute alt text; they are never fetched.
pub(crate) fn resolve_image<'a>(arena: &'a Bump, ctx: &ReadCtx<'_>, url: &str) -> &'a str {
    let url = url.trim();
    if url.is_empty() {
        return "";
    }
    if let Some(asset_name) = url.strip_prefix("asset:")
        && ctx.assets.get(asset_name).is_some()
    {
        return arena.alloc_str(url);
    }
    if url_has_scheme(url) {
        let lower = url.to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") {
            ctx.report.warn(
                "remote-image",
                ctx.source,
                format!("remote image not fetched: {url}"),
            );
            return arena.alloc_str(url);
        }
        ctx.report.warn(
            "unsafe-url",
            ctx.source,
            "image with non-http scheme rejected",
        );
        return "";
    }
    let rel = percent_decode(url.split(['#', '?']).next().unwrap_or(""));
    let path = ctx.base_dir.join(&rel);
    let canon = match path.canonicalize() {
        Ok(p) => p,
        Err(_) => {
            ctx.report.warn(
                "image-missing",
                ctx.source,
                format!("image not found: {rel}"),
            );
            return "";
        }
    };
    let root = ctx
        .root
        .canonicalize()
        .unwrap_or_else(|_| ctx.root.to_path_buf());
    if !canon.starts_with(&root) {
        ctx.report.warn(
            "image-outside-root",
            ctx.source,
            format!("image outside input root rejected: {rel}"),
        );
        return "";
    }
    match ctx.assets.register_file(&canon, ctx.limits.max_image_bytes) {
        Ok(u) => arena.alloc_str(&u),
        Err(e) => {
            ctx.report.warn("image-rejected", ctx.source, e.to_string());
            ""
        }
    }
}
