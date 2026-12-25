use crate::cache::TileError;
use image::RgbaImage;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use tc_geo::search::USER_AGENT;

const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// Sanitize an ISO 3166-1 alpha-2 country code to lowercase `[a-z]{2}`.
/// Returns `None` if empty or not exactly two ASCII letters.
pub fn sanitize_flag_code(code: &str) -> Option<String> {
    let trimmed = code.trim();
    if trimmed.len() != 2 || !trimmed.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    Some(trimmed.to_ascii_lowercase())
}

/// Deterministic local cache path `<cache_dir>/flags/<code>.png`.
pub fn flag_cache_path(cache_dir: &Path, code: &str) -> Option<PathBuf> {
    let clean = sanitize_flag_code(code)?;
    Some(cache_dir.join("flags").join(format!("{clean}.png")))
}

fn is_valid_png_bytes(bytes: &[u8]) -> bool {
    bytes.len() >= PNG_MAGIC.len() && bytes.starts_with(&PNG_MAGIC)
}

#[derive(Clone)]
pub struct FlagCache {
    cache_dir: PathBuf,
    mem: Arc<Mutex<HashMap<String, (Option<SystemTime>, Arc<RgbaImage>)>>>,
    in_flight: Arc<Mutex<HashSet<String>>>,
    http: reqwest::Client,
}

impl FlagCache {
    pub fn new(cache_dir: PathBuf) -> Self {
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(12))
            .build()
            .unwrap_or_default();
        Self {
            cache_dir,
            mem: Arc::new(Mutex::new(HashMap::new())),
            in_flight: Arc::new(Mutex::new(HashSet::new())),
            http,
        }
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    pub fn cache_path_for(&self, code: &str) -> Option<PathBuf> {
        flag_cache_path(&self.cache_dir, code)
    }

    /// Lookup a flag PNG from memory or local disk without doing network I/O.
    pub fn get_cached(&self, code: &str) -> Option<Arc<RgbaImage>> {
        let clean = sanitize_flag_code(code)?;
        let path = self.cache_dir.join("flags").join(format!("{clean}.png"));
        let modified = fs::metadata(&path).ok().and_then(|m| m.modified().ok());
        if let Some((cached_mtime, img)) = self.mem.lock().unwrap().get(&clean) {
            if cached_mtime.is_some() && *cached_mtime == modified {
                return Some(img.clone());
            }
        }
        let bytes = fs::read(&path).ok()?;
        if !is_valid_png_bytes(&bytes) {
            let _ = fs::remove_file(&path);
            return None;
        }
        let decoded = image::load_from_memory(&bytes).ok()?.to_rgba8();
        let arc = Arc::new(decoded);
        self.mem.lock().unwrap().insert(clean, (modified, arc.clone()));
        Some(arc)
    }

    /// Lookup a flag PNG; if missing locally and `rt` is provided, spawn a background fetch.
    pub fn get_or_request(
        &self,
        code: &str,
        rt: Option<&tokio::runtime::Handle>,
    ) -> Option<Arc<RgbaImage>> {
        if let Some(img) = self.get_cached(code) {
            return Some(img);
        }
        let Some(rt_handle) = rt else {
            return None;
        };
        let clean = sanitize_flag_code(code)?;
        let should_spawn = self.in_flight.lock().unwrap().insert(clean.clone());
        if should_spawn {
            let mgr = self.clone();
            rt_handle.spawn(async move {
                let _ = mgr.fetch_and_store(&clean).await;
                mgr.in_flight.lock().unwrap().remove(&clean);
            });
        }
        None
    }

    /// Download `https://flagcdn.com/w640/<code>.png`, validate PNG bytes, and save atomically.
    pub async fn fetch_and_store(&self, code: &str) -> Result<Arc<RgbaImage>, TileError> {
        let clean = sanitize_flag_code(code).ok_or(TileError::InvalidImage)?;
        if let Some(img) = self.get_cached(&clean) {
            return Ok(img);
        }
        let path = self.cache_dir.join("flags").join(format!("{clean}.png"));
        let url = format!("https://flagcdn.com/w640/{clean}.png");
        let mut last_err = TileError::Http("unknown".into());
        for attempt in 0..3 {
            match self.http.get(&url).send().await {
                Ok(resp) if resp.status().is_success() => match resp.bytes().await {
                    Ok(bytes) => {
                        if !is_valid_png_bytes(&bytes) {
                            last_err = TileError::InvalidImage;
                        } else {
                            let decoded = image::load_from_memory(&bytes)?.to_rgba8();
                            if let Some(parent) = path.parent() {
                                fs::create_dir_all(parent)?;
                            }
                            let tmp = path.with_extension("png.tmp");
                            {
                                let mut f = File::create(&tmp)?;
                                f.write_all(&bytes)?;
                                f.sync_all()?;
                            }
                            if path.exists() {
                                let _ = fs::remove_file(&path);
                            }
                            fs::rename(&tmp, &path)?;
                            let modified =
                                fs::metadata(&path).ok().and_then(|m| m.modified().ok());
                            let arc = Arc::new(decoded);
                            self.mem
                                .lock()
                                .unwrap()
                                .insert(clean.clone(), (modified, arc.clone()));
                            return Ok(arc);
                        }
                    }
                    Err(e) => last_err = TileError::Http(e.to_string()),
                },
                Ok(resp) => {
                    let status = resp.status();
                    last_err = TileError::Http(format!("HTTP {status}"));
                    if status.as_u16() == 404 {
                        break;
                    }
                }
                Err(e) => last_err = TileError::Http(e.to_string()),
            }
            if attempt < 2 {
                tokio::time::sleep(Duration::from_millis(250 * (attempt + 1) as u64)).await;
            }
        }
        Err(last_err)
    }

    /// Pre-fetch a batch of ISO flag codes sequentially/concurrently, ignoring individual misses.
    pub async fn ensure_flags(&self, codes: &[String], timeout: Duration) {
        let mut seen = HashSet::new();
        for raw in codes {
            let Some(clean) = sanitize_flag_code(raw) else {
                continue;
            };
            if !seen.insert(clean.clone()) {
                continue;
            }
            if self.get_cached(&clean).is_some() {
                continue;
            }
            let _ = tokio::time::timeout(timeout, self.fetch_and_store(&clean)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba};
    use std::io::Cursor;

    #[test]
    fn sanitize_and_cache_path_validate_iso_codes() {
        assert_eq!(sanitize_flag_code("ID"), Some("id".into()));
        assert_eq!(sanitize_flag_code("  es "), Some("es".into()));
        assert_eq!(sanitize_flag_code("jp"), Some("jp".into()));
        assert_eq!(sanitize_flag_code(""), None);
        assert_eq!(sanitize_flag_code("usa"), None);
        assert_eq!(sanitize_flag_code("../"), None);
        assert_eq!(sanitize_flag_code("12"), None);
        assert_eq!(sanitize_flag_code("a1"), None);

        let base = Path::new("my_cache");
        assert_eq!(
            flag_cache_path(base, "ID"),
            Some(base.join("flags").join("id.png"))
        );
        assert_eq!(flag_cache_path(base, "invalid"), None);
    }

    #[test]
    fn flag_cache_reads_valid_disk_png_and_rejects_corrupt_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let fc = FlagCache::new(tmp.path().to_path_buf());

        let path = flag_cache_path(tmp.path(), "id").unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let img = RgbaImage::from_pixel(4, 3, Rgba([220, 20, 20, 255]));
        let mut buf = Cursor::new(Vec::new());
        img.write_to(&mut buf, ImageFormat::Png).unwrap();
        fs::write(&path, buf.into_inner()).unwrap();

        let loaded = fc.get_cached("ID").expect("cached flag");
        assert_eq!(loaded.width(), 4);
        assert_eq!(loaded.height(), 3);
        assert_eq!(loaded.get_pixel(0, 0).0, [220, 20, 20, 255]);

        let bad_path = flag_cache_path(tmp.path(), "xx").unwrap();
        fs::write(&bad_path, b"not a png").unwrap();
        assert!(fc.get_cached("xx").is_none());
        assert!(!bad_path.exists());
    }
}
