//! Content-hashed asset store, image format validation, and magic byte checking.

use std::collections::HashMap;
use std::path::Path;

use crate::model::Asset;
use crate::report::{Warning, WarningKind};
use crate::util::sha256;
use crate::xhtml::links::{extract_scheme, percent_decode, resolve_relative_path};

/// Decision for an `<img>` tag encountered during XHTML sanitization.
#[derive(Debug, PartialEq, Eq)]
pub enum ImageDecision {
    /// Keep the image tag with the rewritten `src` attribute.
    Keep(String),
    /// Replace the image tag with its alt text (if any) and record a diagnostic warning.
    ReplaceWithAlt(Option<String>, Warning),
}

/// In-memory content-hashed asset store for publication resources (images, styles).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct AssetStore {
    assets: Vec<Asset>,
    by_content: HashMap<[u8; 32], String>,
    used_names: HashMap<String, usize>,
}

impl AssetStore {
    /// Creates a new empty asset store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Stores an image in the asset store, deduplicating identical bytes.
    ///
    /// Computes the SHA-256 digest, takes the first 16 hex characters,
    /// resolves collisions by appending a numeric suffix, and returns the OEBPS-relative
    /// path (e.g. `images/3fa9c1d2a8b7e4f1.png`).
    pub fn store_image(&mut self, bytes: Vec<u8>, ext: &str, media_type: &str) -> String {
        let hash_bytes = sha256(&bytes);
        if let Some(existing_path) = self.by_content.get(&hash_bytes) {
            return existing_path.clone();
        }

        let hash_hex: String = hash_bytes[..8].iter().map(|b| format!("{b:02x}")).collect();

        let base_name = format!("{hash_hex}.{ext}");
        let count = self.used_names.entry(base_name.clone()).or_insert(0);
        let final_filename = if *count == 0 {
            *count += 1;
            base_name
        } else {
            let collision_name = format!("{hash_hex}_{count}.{ext}");
            *count += 1;
            collision_name
        };

        let oebps_path = format!("images/{final_filename}");
        self.by_content.insert(hash_bytes, oebps_path.clone());
        self.assets.push(Asset {
            path: oebps_path.clone(),
            media_type: media_type.to_string(),
            bytes,
        });

        oebps_path
    }

    /// Returns the number of unique assets stored.
    #[must_use]
    pub fn len(&self) -> usize {
        self.assets.len()
    }

    /// Returns `true` if no assets are stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.assets.is_empty()
    }

    /// Consumes the asset store, returning the list of stored assets.
    #[must_use]
    pub fn into_assets(self) -> Vec<Asset> {
        self.assets
    }
}

/// Supported image format specifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageFormat {
    /// MIME type.
    pub media_type: &'static str,
    /// Canonical file extension.
    pub ext: &'static str,
}

/// Validates image file extension against raw bytes (magic numbers).
///
/// Supported formats: PNG, JPEG, GIF, SVG.
#[must_use]
pub fn detect_image_format(ext: &str, bytes: &[u8]) -> Option<ImageFormat> {
    let ext_lower = ext.to_ascii_lowercase();
    match ext_lower.as_str() {
        "png" => {
            if bytes.len() >= 8 && bytes[..8] == [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A] {
                Some(ImageFormat {
                    media_type: "image/png",
                    ext: "png",
                })
            } else {
                None
            }
        }
        "jpg" | "jpeg" => {
            if bytes.len() >= 3 && bytes[..3] == [0xFF, 0xD8, 0xFF] {
                Some(ImageFormat {
                    media_type: "image/jpeg",
                    ext: "jpg",
                })
            } else {
                None
            }
        }
        "gif" => {
            if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
                Some(ImageFormat {
                    media_type: "image/gif",
                    ext: "gif",
                })
            } else {
                None
            }
        }
        "svg" => {
            let content = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
                &bytes[3..]
            } else {
                bytes
            };
            if let Ok(content_str) = std::str::from_utf8(content) {
                let trimmed = content_str.trim_start();
                if trimmed.starts_with('<')
                    && (trimmed.contains("<svg") || trimmed.contains("<SVG"))
                {
                    Some(ImageFormat {
                        media_type: "image/svg+xml",
                        ext: "svg",
                    })
                } else {
                    None
                }
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Resolves an `<img src="...">` tag against the local filesystem and policy restrictions.
pub fn resolve_image(
    raw_src: &str,
    alt_text: Option<&str>,
    src_file_rel: Option<&Path>,
    input_root: Option<&Path>,
    max_image_size: u64,
    asset_store: Option<&mut AssetStore>,
    warn_path: Option<&Path>,
) -> ImageDecision {
    let warn_file = warn_path.unwrap_or_else(|| Path::new("")).to_path_buf();
    let alt_opt = alt_text.map(String::from);

    // 1. Remote or protocol-relative images
    if raw_src.starts_with("//") {
        return ImageDecision::ReplaceWithAlt(
            alt_opt,
            Warning::with_path(
                warn_file,
                WarningKind::DisallowedScheme,
                format!(
                    "Remote image '{raw_src}' is not supported in offline publications; replaced with alt text"
                ),
            ),
        );
    }

    // 2. Explicit URI schemes (http:, https:, data:, file:, javascript:, etc.)
    if let Some(scheme) = extract_scheme(raw_src) {
        let msg = match scheme.to_ascii_lowercase().as_str() {
            "http" | "https" => {
                format!(
                    "Remote image '{raw_src}' is not supported in offline publications; replaced with alt text"
                )
            }
            "data" => "Data URI images are not supported; replaced with alt text".to_string(),
            _ => {
                format!("Disallowed URI scheme in image source '{raw_src}'; replaced with alt text")
            }
        };
        return ImageDecision::ReplaceWithAlt(
            alt_opt,
            Warning::with_path(warn_file, WarningKind::DisallowedScheme, msg),
        );
    }

    // 3. Relative paths: strip query/fragment and percent-decode
    let (path_and_query, _) = match raw_src.find('#') {
        Some(pos) => (&raw_src[..pos], Some(&raw_src[pos + 1..])),
        None => (raw_src, None),
    };
    let clean_src = match path_and_query.find('?') {
        Some(pos) => &path_and_query[..pos],
        None => path_and_query,
    };

    if clean_src.is_empty() {
        return ImageDecision::ReplaceWithAlt(
            alt_opt,
            Warning::with_path(
                warn_file,
                WarningKind::MissingAsset,
                "Empty image src attribute; replaced with alt text".to_string(),
            ),
        );
    }

    let decoded_src = percent_decode(clean_src);
    let resolved_rel = match resolve_relative_path(src_file_rel, &decoded_src) {
        Some(p) => p,
        None => {
            return ImageDecision::ReplaceWithAlt(
                alt_opt,
                Warning::with_path(
                    warn_file,
                    WarningKind::MissingAsset,
                    format!(
                        "Image source '{raw_src}' resolves outside the input root; replaced with alt text"
                    ),
                ),
            );
        }
    };

    // Locate file on disk
    let disk_path = match input_root {
        Some(root) => {
            let joined = root.join(&resolved_rel);
            if let (Ok(canon_root), Ok(canon_disk)) = (root.canonicalize(), joined.canonicalize()) {
                if !canon_disk.starts_with(&canon_root) {
                    return ImageDecision::ReplaceWithAlt(
                        alt_opt,
                        Warning::with_path(
                            warn_file,
                            WarningKind::MissingAsset,
                            format!(
                                "Image source '{raw_src}' resolves outside the input root; replaced with alt text"
                            ),
                        ),
                    );
                }
            }
            joined
        }
        None => resolved_rel.clone(),
    };

    if !disk_path.exists() || !disk_path.is_file() {
        return ImageDecision::ReplaceWithAlt(
            alt_opt,
            Warning::with_path(
                warn_file,
                WarningKind::MissingAsset,
                format!("Image file '{raw_src}' not found on disk; replaced with alt text"),
            ),
        );
    }

    let metadata = match std::fs::metadata(&disk_path) {
        Ok(m) => m,
        Err(_) => {
            return ImageDecision::ReplaceWithAlt(
                alt_opt,
                Warning::with_path(
                    warn_file,
                    WarningKind::MissingAsset,
                    format!(
                        "Could not read metadata for image '{raw_src}'; replaced with alt text"
                    ),
                ),
            );
        }
    };

    if metadata.len() > max_image_size {
        return ImageDecision::ReplaceWithAlt(
            alt_opt,
            Warning::with_path(
                warn_file,
                WarningKind::OversizedAsset,
                format!(
                    "Image '{raw_src}' ({} bytes) exceeds maximum allowed size ({max_image_size} bytes); replaced with alt text",
                    metadata.len()
                ),
            ),
        );
    }

    let bytes = match std::fs::read(&disk_path) {
        Ok(b) => b,
        Err(_) => {
            return ImageDecision::ReplaceWithAlt(
                alt_opt,
                Warning::with_path(
                    warn_file,
                    WarningKind::MissingAsset,
                    format!("Failed to read image '{raw_src}' from disk; replaced with alt text"),
                ),
            );
        }
    };

    let ext = disk_path.extension().and_then(|s| s.to_str()).unwrap_or("");

    let format = match detect_image_format(ext, &bytes) {
        Some(f) => f,
        None => {
            return ImageDecision::ReplaceWithAlt(
                alt_opt,
                Warning::with_path(
                    warn_file,
                    WarningKind::UnsupportedExtension,
                    format!(
                        "Image '{raw_src}' has an unsupported format or mismatched magic bytes; replaced with alt text"
                    ),
                ),
            );
        }
    };

    if let Some(store) = asset_store {
        let oebps_path = store.store_image(bytes, format.ext, format.media_type);
        ImageDecision::Keep(format!("../{oebps_path}"))
    } else {
        ImageDecision::Keep(raw_src.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_asset_store_deduplication_and_hashing() {
        let mut store = AssetStore::new();
        let png_bytes = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3];

        let path1 = store.store_image(png_bytes.clone(), "png", "image/png");
        assert!(path1.starts_with("images/"));
        assert!(path1.ends_with(".png"));

        // Deduplication
        let path2 = store.store_image(png_bytes, "png", "image/png");
        assert_eq!(path1, path2);
        assert_eq!(store.len(), 1);

        // Distinct content produces a separate asset
        let other_png = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 4, 5, 6];
        let path3 = store.store_image(other_png, "png", "image/png");
        assert_ne!(path1, path3);
        assert_eq!(store.len(), 2);
    }

    #[test]
    fn test_detect_image_format() {
        let png = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0];
        assert_eq!(
            detect_image_format("png", &png),
            Some(ImageFormat {
                media_type: "image/png",
                ext: "png"
            })
        );
        assert_eq!(detect_image_format("jpg", &png), None); // Mismatched

        let jpeg = [0xFF, 0xD8, 0xFF, 0xE0];
        assert_eq!(
            detect_image_format("jpg", &jpeg),
            Some(ImageFormat {
                media_type: "image/jpeg",
                ext: "jpg"
            })
        );
        assert_eq!(
            detect_image_format("jpeg", &jpeg),
            Some(ImageFormat {
                media_type: "image/jpeg",
                ext: "jpg"
            })
        );

        let gif = b"GIF89a...";
        assert_eq!(
            detect_image_format("gif", gif),
            Some(ImageFormat {
                media_type: "image/gif",
                ext: "gif"
            })
        );

        let svg_simple = b"<svg width=\"100\" height=\"100\"></svg>";
        assert_eq!(
            detect_image_format("svg", svg_simple),
            Some(ImageFormat {
                media_type: "image/svg+xml",
                ext: "svg"
            })
        );

        let svg_with_xml = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\"><circle /></svg>";
        assert_eq!(
            detect_image_format("svg", svg_with_xml),
            Some(ImageFormat {
                media_type: "image/svg+xml",
                ext: "svg"
            })
        );

        let mut svg_with_bom = vec![0xEF, 0xBB, 0xBF];
        svg_with_bom.extend_from_slice(b"<svg></svg>");
        assert_eq!(
            detect_image_format("svg", &svg_with_bom),
            Some(ImageFormat {
                media_type: "image/svg+xml",
                ext: "svg"
            })
        );

        // Non-SVG or mismatched extensions
        assert_eq!(detect_image_format("svg", b"not an svg"), None);
        assert_eq!(
            detect_image_format("svg", b"<?xml version=\"1.0\"?><html />"),
            None
        );
        assert_eq!(detect_image_format("png", svg_simple), None);
    }

    #[test]
    fn test_resolve_image_scheme_filtering() {
        let max_size = 10 * 1024 * 1024;

        // Protocol-relative and HTTP/HTTPS remote images
        match resolve_image(
            "//cdn.example.com/a.png",
            None,
            None,
            None,
            max_size,
            None,
            None,
        ) {
            ImageDecision::ReplaceWithAlt(_, w) => {
                assert_eq!(w.kind, WarningKind::DisallowedScheme);
                assert!(w.message.contains("Remote image"));
            }
            _ => panic!("expected ReplaceWithAlt"),
        }
        match resolve_image(
            "http://example.com/a.png",
            None,
            None,
            None,
            max_size,
            None,
            None,
        ) {
            ImageDecision::ReplaceWithAlt(_, w) => {
                assert_eq!(w.kind, WarningKind::DisallowedScheme);
                assert!(w.message.contains("Remote image"));
            }
            _ => panic!("expected ReplaceWithAlt"),
        }
        match resolve_image(
            "https://example.com/a.png",
            None,
            None,
            None,
            max_size,
            None,
            None,
        ) {
            ImageDecision::ReplaceWithAlt(_, w) => {
                assert_eq!(w.kind, WarningKind::DisallowedScheme);
                assert!(w.message.contains("Remote image"));
            }
            _ => panic!("expected ReplaceWithAlt"),
        }

        // Data URIs
        match resolve_image(
            "data:image/png;base64,abc",
            None,
            None,
            None,
            max_size,
            None,
            None,
        ) {
            ImageDecision::ReplaceWithAlt(_, w) => {
                assert_eq!(w.kind, WarningKind::DisallowedScheme);
                assert!(w.message.contains("Data URI"));
            }
            _ => panic!("expected ReplaceWithAlt"),
        }

        // Disallowed URI schemes
        match resolve_image(
            "javascript:alert(1)",
            None,
            None,
            None,
            max_size,
            None,
            None,
        ) {
            ImageDecision::ReplaceWithAlt(_, w) => {
                assert_eq!(w.kind, WarningKind::DisallowedScheme);
                assert!(w.message.contains("Disallowed URI scheme"));
            }
            _ => panic!("expected ReplaceWithAlt"),
        }
        match resolve_image("file:///etc/passwd", None, None, None, max_size, None, None) {
            ImageDecision::ReplaceWithAlt(_, w) => {
                assert_eq!(w.kind, WarningKind::DisallowedScheme);
                assert!(w.message.contains("Disallowed URI scheme"));
            }
            _ => panic!("expected ReplaceWithAlt"),
        }

        // Numeric prefix before colon (e.g. 123:456/pic.png) is NOT a scheme
        // It must NOT produce DisallowedScheme; it should proceed to relative resolution (MissingAsset)
        match resolve_image("123:456/pic.png", None, None, None, max_size, None, None) {
            ImageDecision::ReplaceWithAlt(_, w) => {
                assert_eq!(w.kind, WarningKind::MissingAsset);
                assert!(w.message.contains("not found on disk"));
            }
            _ => panic!("expected ReplaceWithAlt with MissingAsset"),
        }

        // Windows drive letters (C:/...) are NOT URI schemes
        match resolve_image(
            "C:/nonexistent/pic.png",
            None,
            None,
            None,
            max_size,
            None,
            None,
        ) {
            ImageDecision::ReplaceWithAlt(_, w) => {
                assert_eq!(w.kind, WarningKind::MissingAsset);
            }
            _ => panic!("expected ReplaceWithAlt with MissingAsset"),
        }
    }
}
