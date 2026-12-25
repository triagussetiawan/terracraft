use crate::frustum::TileCoord;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum TileError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Invalid or corrupt image payload")]
    InvalidImage,
    #[error("Image decode error: {0}")]
    Decode(#[from] image::ImageError),
    #[error("HTTP error: {0}")]
    Http(String),
}

pub fn is_valid_image_bytes(bytes: &[u8]) -> bool {
    if bytes.len() < 12 {
        return false;
    }
    // PNG magic
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return true;
    }
    // JPEG magic
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return true;
    }
    // WebP magic: RIFF....WEBP
    if bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        return true;
    }
    false
}

#[derive(Clone)]
pub struct DiskTileCache {
    root: PathBuf,
    max_bytes: u64,
}

impl DiskTileCache {
    pub fn new(root: PathBuf, max_bytes: u64) -> Self {
        Self { root, max_bytes }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn tile_path(&self, basemap: &str, coord: TileCoord) -> PathBuf {
        self.root
            .join(basemap)
            .join(coord.z.to_string())
            .join(coord.x.to_string())
            .join(format!("{}.tile", coord.y))
    }

    pub fn get(&self, basemap: &str, coord: TileCoord) -> Option<Vec<u8>> {
        let path = self.tile_path(basemap, coord);
        let bytes = fs::read(&path).ok()?;
        if !is_valid_image_bytes(&bytes) {
            let _ = fs::remove_file(&path);
            return None;
        }
        // Touch mtime on hit for simple LRU behavior.
        let _ = File::options()
            .write(true)
            .open(&path)
            .and_then(|f| f.set_modified(SystemTime::now()));
        Some(bytes)
    }

    pub fn put(&self, basemap: &str, coord: TileCoord, bytes: &[u8]) -> Result<(), TileError> {
        if !is_valid_image_bytes(bytes) {
            return Err(TileError::InvalidImage);
        }
        let path = self.tile_path(basemap, coord);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("tmp");
        {
            let mut f = File::create(&tmp)?;
            f.write_all(bytes)?;
            f.sync_all()?;
        }
        if path.exists() {
            let _ = fs::remove_file(&path);
        }
        fs::rename(&tmp, &path)?;
        Ok(())
    }

    pub fn evict_over_limit(&self) -> Result<u64, TileError> {
        if !self.root.exists() {
            return Ok(0);
        }
        let mut entries: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
        collect_files(&self.root, &mut entries)?;
        let mut total: u64 = entries.iter().map(|e| e.1).sum();
        if total <= self.max_bytes {
            return Ok(0);
        }

        // Oldest modified first
        entries.sort_by_key(|e| e.2);
        let mut evicted = 0u64;
        for (path, size, _) in entries {
            if total <= self.max_bytes {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(size);
                evicted += size;
            }
        }
        Ok(evicted)
    }

    pub fn total_bytes(&self) -> u64 {
        if !self.root.exists() {
            return 0;
        }
        let mut entries = Vec::new();
        let _ = collect_files(&self.root, &mut entries);
        entries.iter().map(|e| e.1).sum()
    }

    pub fn clear(&self) -> Result<u64, TileError> {
        if !self.root.exists() {
            return Ok(0);
        }
        let freed = self.total_bytes();
        fs::remove_dir_all(&self.root)?;
        fs::create_dir_all(&self.root)?;
        Ok(freed)
    }
}

fn collect_files(
    dir: &Path,
    out: &mut Vec<(PathBuf, u64, SystemTime)>,
) -> Result<(), std::io::Error> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_files(&path, out)?;
        } else if path.extension().and_then(|e| e.to_str()) == Some("tile") {
            let meta = entry.metadata()?;
            let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            out.push((path, meta.len(), mtime));
        }
    }
    Ok(())
}
