//! Content-addressed asset store.
//!
//! * **Deterministic names (S-13):** an asset is named `img_<first 16 hex of SHA-256>.<ext>`, so
//!   the name depends only on the bytes, never on registration order or thread timing.
//! * **Bounded memory (S-04):** files are hashed in 64 KiB chunks and only their *path* is kept;
//!   bytes are re-read when a writer streams them into the output. Only in-memory assets
//!   (`register_bytes`, e.g. DOCX media in a later horizon) are held in RAM.
//! * **Shareable (S-13):** all methods take `&self`; the store is `Sync`.

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use wdconv_core::{Error, Result};

#[derive(Debug, Clone)]
pub enum AssetData {
    File(PathBuf),
    Bytes(Arc<[u8]>),
}

#[derive(Debug, Clone)]
pub struct Asset {
    /// Final file name inside the publication, e.g. `img_0123456789abcdef.png`.
    pub name: String,
    pub media_type: &'static str,
    pub size: u64,
    pub data: AssetData,
}

/// Scheme used inside IR URLs to reference a registered asset: `asset:img_....png`.
pub const ASSET_SCHEME: &str = "asset:";

#[derive(Debug, Default)]
pub struct AssetStore {
    inner: Mutex<BTreeMap<String, Asset>>,
}

/// Media type for a supported image extension (lower-case, no dot).
pub fn media_type_for_ext(ext: &str) -> Option<&'static str> {
    match ext {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "svg" => Some("image/svg+xml"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

fn hex16(d: &[u8]) -> String {
    d.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

impl AssetStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register an image file. Returns the `asset:<name>` URL to put into the IR.
    pub fn register_file(&self, path: &Path, max_bytes: u64) -> Result<String> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let media_type = media_type_for_ext(&ext).ok_or_else(|| Error::Read {
            source_name: path.display().to_string(),
            message: format!("unsupported image type `.{ext}`"),
        })?;
        let mut f = File::open(path).map_err(|e| Error::io(path, e))?;
        let size = f.metadata().map_err(|e| Error::io(path, e))?.len();
        if size > max_bytes {
            return Err(Error::Limit(format!(
                "image {} is {size} bytes (limit {max_bytes})",
                path.display()
            )));
        }
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = f.read(&mut buf).map_err(|e| Error::io(path, e))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        let name = format!(
            "img_{}.{}",
            hex16(&hasher.finalize()),
            if ext == "jpeg" { "jpg" } else { &ext }
        );
        let mut map = self.inner.lock().expect("asset mutex poisoned");
        map.entry(name.clone()).or_insert_with(|| Asset {
            name: name.clone(),
            media_type,
            size,
            data: AssetData::File(path.to_path_buf()),
        });
        Ok(format!("{ASSET_SCHEME}{name}"))
    }

    /// Register in-memory bytes (embedded media).
    pub fn register_bytes(&self, bytes: Vec<u8>, ext: &str, max_bytes: u64) -> Result<String> {
        let ext = ext.to_ascii_lowercase();
        let media_type = media_type_for_ext(&ext).ok_or_else(|| Error::Read {
            source_name: "embedded".into(),
            message: format!("unsupported image type `.{ext}`"),
        })?;
        if bytes.len() as u64 > max_bytes {
            return Err(Error::Limit(format!(
                "embedded image is {} bytes (limit {max_bytes})",
                bytes.len()
            )));
        }
        let name = format!(
            "img_{}.{}",
            hex16(&Sha256::digest(&bytes)),
            if ext == "jpeg" { "jpg" } else { &ext }
        );
        let size = bytes.len() as u64;
        let mut map = self.inner.lock().expect("asset mutex poisoned");
        map.entry(name.clone()).or_insert_with(|| Asset {
            name: name.clone(),
            media_type,
            size,
            data: AssetData::Bytes(bytes.into()),
        });
        Ok(format!("{ASSET_SCHEME}{name}"))
    }

    pub fn get(&self, name: &str) -> Option<Asset> {
        self.inner
            .lock()
            .expect("asset mutex poisoned")
            .get(name)
            .cloned()
    }

    /// All assets, sorted by name (deterministic manifest order).
    pub fn list(&self) -> Vec<Asset> {
        self.inner
            .lock()
            .expect("asset mutex poisoned")
            .values()
            .cloned()
            .collect()
    }

    pub fn open(asset: &Asset) -> Result<Box<dyn Read>> {
        match &asset.data {
            AssetData::File(p) => Ok(Box::new(File::open(p).map_err(|e| Error::io(p, e))?)),
            AssetData::Bytes(b) => Ok(Box::new(Cursor::new(b.clone()))),
        }
    }
}

/// `asset:img_x.png` -> `img_x.png`.
pub fn strip_scheme(url: &str) -> Option<&str> {
    url.strip_prefix(ASSET_SCHEME)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str, bytes: &[u8]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("wdconv-assets-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    #[test]
    fn names_depend_only_on_content_and_dedupe() {
        let a = tmp("a.png", b"same-bytes");
        let b = tmp("b.PNG", b"same-bytes");
        let c = tmp("c.png", b"other-bytes");
        let s1 = AssetStore::new();
        let u1 = s1.register_file(&a, 1 << 20).unwrap();
        let u2 = s1.register_file(&b, 1 << 20).unwrap();
        let u3 = s1.register_file(&c, 1 << 20).unwrap();
        assert_eq!(u1, u2);
        assert_ne!(u1, u3);
        assert_eq!(s1.list().len(), 2);
        // other registration order => identical names and identical listing order
        let s2 = AssetStore::new();
        let v3 = s2.register_file(&c, 1 << 20).unwrap();
        let v1 = s2.register_file(&a, 1 << 20).unwrap();
        assert_eq!((v1, v3), (u1, u3));
        assert_eq!(
            s1.list().iter().map(|a| a.name.clone()).collect::<Vec<_>>(),
            s2.list().iter().map(|a| a.name.clone()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn limits_and_types_are_enforced() {
        let big = tmp("big.png", &[0u8; 2048]);
        assert!(matches!(
            AssetStore::new().register_file(&big, 1024),
            Err(Error::Limit(_))
        ));
        let txt = tmp("x.txt", b"x");
        assert!(AssetStore::new().register_file(&txt, 1024).is_err());
        assert!(
            AssetStore::new()
                .register_file(Path::new("/definitely/missing.png"), 1024)
                .is_err()
        );
    }

    #[test]
    fn file_assets_are_not_held_in_memory() {
        let p = tmp("m.png", &vec![7u8; 100_000]);
        let s = AssetStore::new();
        s.register_file(&p, 1 << 20).unwrap();
        assert!(matches!(s.list()[0].data, AssetData::File(_)));
        let mut buf = Vec::new();
        AssetStore::open(&s.list()[0])
            .unwrap()
            .read_to_end(&mut buf)
            .unwrap();
        assert_eq!(buf.len(), 100_000);
    }
}
