use crate::basemap::BasemapSpec;
use crate::cache::{is_valid_image_bytes, DiskTileCache, TileError};
use crate::flags::FlagCache;
use crate::frustum::{parent_tile, TileCoord};
use image::RgbaImage;
use lru::LruCache;
use std::collections::HashSet;
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tc_geo::search::USER_AGENT;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

/// Default decoded-RGBA tile count kept in memory (~128 MiB max at 256x256 RGBA).
pub const DEFAULT_MEM_CACHE_TILES: usize = 512;
/// Default bounded concurrency for bulk tile pre-fetching.
pub const DEFAULT_FETCH_PARALLELISM: usize = 4;

pub enum TileLookup {
    Ready(Arc<RgbaImage>),
    Fallback { image: Arc<RgbaImage>, tile: TileCoord },
    Pending,
}

impl std::fmt::Debug for TileLookup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TileLookup::Ready(_) => write!(f, "TileLookup::Ready"),
            TileLookup::Fallback { tile, .. } => {
                f.debug_struct("TileLookup::Fallback").field("tile", tile).finish()
            }
            TileLookup::Pending => write!(f, "TileLookup::Pending"),
        }
    }
}

#[derive(Clone)]
pub struct TileManager {
    cache: DiskTileCache,
    flags: FlagCache,
    mem: Arc<Mutex<LruCache<(String, TileCoord), Arc<RgbaImage>>>>,
    in_flight: Arc<Mutex<HashSet<(String, TileCoord)>>>,
    semaphore: Arc<Semaphore>,
    http: reqwest::Client,
}

impl TileManager {
    pub fn new(cache: DiskTileCache, max_concurrency: usize) -> Self {
        let cap = NonZeroUsize::new(DEFAULT_MEM_CACHE_TILES).expect("nonzero");
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(12))
            .build()
            .unwrap_or_default();
        let cache_dir = if cache.root().file_name().and_then(|n| n.to_str()) == Some("tiles") {
            cache
                .root()
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| cache.root().to_path_buf())
        } else {
            cache.root().to_path_buf()
        };
        Self {
            cache,
            flags: FlagCache::new(cache_dir),
            mem: Arc::new(Mutex::new(LruCache::new(cap))),
            in_flight: Arc::new(Mutex::new(HashSet::new())),
            semaphore: Arc::new(Semaphore::new(max_concurrency.max(1))),
            http,
        }
    }

    pub fn flags(&self) -> &FlagCache {
        &self.flags
    }

    pub fn cache_dir(&self) -> &std::path::Path {
        self.flags.cache_dir()
    }

    pub fn lookup_cached_exact(&self, basemap: &BasemapSpec, coord: TileCoord) -> Option<Arc<RgbaImage>> {
        self.get_from_mem_or_disk(basemap.id, coord)
    }

    pub fn lookup_cached_or_fallback(&self, basemap: &BasemapSpec, coord: TileCoord) -> TileLookup {
        if let Some(img) = self.get_from_mem_or_disk(basemap.id, coord) {
            return TileLookup::Ready(img);
        }
        let mut p = parent_tile(coord);
        while let Some(pc) = p {
            if let Some(img) = self.get_from_mem_or_disk(basemap.id, pc) {
                return TileLookup::Fallback { image: img, tile: pc };
            }
            p = parent_tile(pc);
        }
        TileLookup::Pending
    }

    /// Lookup tile or spawn async background download if missing.
    pub fn get_or_request(
        &self,
        basemap: &'static BasemapSpec,
        coord: TileCoord,
        rt: &tokio::runtime::Handle,
    ) -> TileLookup {
        if let Some(img) = self.get_from_mem_or_disk(basemap.id, coord) {
            return TileLookup::Ready(img);
        }

        let key = (basemap.id.to_string(), coord);
        let should_spawn = {
            let mut flight = self.in_flight.lock().unwrap();
            flight.insert(key.clone())
        };
        if should_spawn {
            let mgr = self.clone();
            rt.spawn(async move {
                let _ = mgr.fetch_and_store(basemap, coord).await;
                mgr.in_flight.lock().unwrap().remove(&key);
            });
        }

        let mut p = parent_tile(coord);
        while let Some(pc) = p {
            if let Some(img) = self.get_from_mem_or_disk(basemap.id, pc) {
                return TileLookup::Fallback { image: img, tile: pc };
            }
            p = parent_tile(pc);
        }
        TileLookup::Pending
    }

    pub async fn fetch_and_store(
        &self,
        basemap: &BasemapSpec,
        coord: TileCoord,
    ) -> Result<Arc<RgbaImage>, TileError> {
        if let Some(img) = self.get_from_mem_or_disk(basemap.id, coord) {
            return Ok(img);
        }
        let _permit = self
            .semaphore
            .acquire()
            .await
            .map_err(|e| TileError::Http(e.to_string()))?;

        let url = basemap
            .url_template
            .replace("{z}", &coord.z.to_string())
            .replace("{x}", &coord.x.to_string())
            .replace("{y}", &coord.y.to_string());

        let mut last_err = TileError::Http("unknown".into());
        for attempt in 0..3 {
            let res = self.http.get(&url).send().await;
            match res {
                Ok(resp) if resp.status().is_success() => match resp.bytes().await {
                    Ok(bytes) => {
                        if !is_valid_image_bytes(&bytes) {
                            last_err = TileError::InvalidImage;
                        } else {
                            let decoded = image::load_from_memory(&bytes)?.to_rgba8();
                            let _ = self.cache.put(basemap.id, coord, &bytes);
                            let arc = Arc::new(decoded);
                            self.mem
                                .lock()
                                .unwrap()
                                .put((basemap.id.to_string(), coord), arc.clone());
                            return Ok(arc);
                        }
                    }
                    Err(e) => last_err = TileError::Http(e.to_string()),
                },
                Ok(resp) => last_err = TileError::Http(format!("HTTP {}", resp.status())),
                Err(e) => last_err = TileError::Http(e.to_string()),
            }
            if attempt < 2 {
                tokio::time::sleep(Duration::from_millis(250 * (attempt + 1) as u64)).await;
            }
        }
        Err(last_err)
    }

    pub fn cache_size_bytes(&self) -> u64 {
        self.cache.total_bytes()
    }

    pub fn clear_cache(&self) -> Result<u64, TileError> {
        self.mem.lock().unwrap().clear();
        self.cache.clear()
    }

    /// Block until all requested tiles are fetched/decoded (or timeout elapses).
    /// Returns coordinates that failed to load so exporter can fall back gracefully.
    pub async fn ensure_tiles_for_view(
        &self,
        basemap: &BasemapSpec,
        tiles: &[TileCoord],
        timeout: Duration,
    ) -> Vec<TileCoord> {
        self.ensure_tiles_concurrent(
            basemap,
            tiles,
            timeout,
            DEFAULT_FETCH_PARALLELISM,
            None,
            |_, _| {},
        )
        .await
    }

    /// Fetch missing tiles with bounded concurrency (respecting `TileManager`'s semaphore),
    /// cooperative cancellation, and per-tile progress reporting.
    /// Returns coordinates that failed to load or were skipped due to cancellation.
    pub async fn ensure_tiles_concurrent(
        &self,
        basemap: &BasemapSpec,
        tiles: &[TileCoord],
        timeout: Duration,
        max_parallel: usize,
        cancel: Option<&AtomicBool>,
        mut on_progress: impl FnMut(usize, usize),
    ) -> Vec<TileCoord> {
        let total = tiles.len();
        let mut missing = Vec::new();
        let mut done = 0usize;
        let mut next = 0usize;
        let limit = max_parallel.clamp(1, 16);
        let mut set: JoinSet<(TileCoord, bool)> = JoinSet::new();
        let bm = *basemap;

        while next < total || !set.is_empty() {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                set.abort_all();
                break;
            }
            while next < total && set.len() < limit {
                if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                    break;
                }
                let coord = tiles[next];
                next += 1;
                if self.get_from_mem_or_disk(bm.id, coord).is_some() {
                    done += 1;
                    on_progress(done, total);
                    continue;
                }
                let mgr = self.clone();
                set.spawn(async move {
                    let ok = matches!(
                        tokio::time::timeout(timeout, mgr.fetch_and_store(&bm, coord)).await,
                        Ok(Ok(_))
                    );
                    (coord, ok)
                });
            }
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                set.abort_all();
                break;
            }
            if let Some(res) = set.join_next().await {
                done += 1;
                match res {
                    Ok((_, true)) => {}
                    Ok((coord, false)) => missing.push(coord),
                    Err(_) => {}
                }
                on_progress(done, total);
            }
        }
        missing
    }

    fn get_from_mem_or_disk(&self, basemap: &str, coord: TileCoord) -> Option<Arc<RgbaImage>> {
        let key = (basemap.to_string(), coord);
        if let Some(img) = self.mem.lock().unwrap().get(&key) {
            return Some(img.clone());
        }
        let bytes = self.cache.get(basemap, coord)?;
        let decoded = image::load_from_memory(&bytes).ok()?.to_rgba8();
        let arc = Arc::new(decoded);
        self.mem.lock().unwrap().put(key, arc.clone());
        Some(arc)
    }
}
