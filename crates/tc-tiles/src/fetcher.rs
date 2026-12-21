use crate::basemap::BasemapSpec;
use crate::cache::{is_valid_image_bytes, DiskTileCache, TileError};
use crate::frustum::{parent_tile, TileCoord};
use image::RgbaImage;
use lru::LruCache;
use std::collections::HashSet;
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tc_geo::search::USER_AGENT;
use tokio::sync::Semaphore;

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
    mem: Arc<Mutex<LruCache<(String, TileCoord), Arc<RgbaImage>>>>,
    in_flight: Arc<Mutex<HashSet<(String, TileCoord)>>>,
    semaphore: Arc<Semaphore>,
    http: reqwest::Client,
}

impl TileManager {
    pub fn new(cache: DiskTileCache, max_concurrency: usize) -> Self {
        let cap = NonZeroUsize::new(256).expect("nonzero");
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(12))
            .build()
            .unwrap_or_default();
        Self {
            cache,
            mem: Arc::new(Mutex::new(LruCache::new(cap))),
            in_flight: Arc::new(Mutex::new(HashSet::new())),
            semaphore: Arc::new(Semaphore::new(max_concurrency.max(1))),
            http,
        }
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
        let mut missing = Vec::new();
        for &coord in tiles {
            if self.get_from_mem_or_disk(basemap.id, coord).is_some() {
                continue;
            }
            let fut = self.fetch_and_store(basemap, coord);
            match tokio::time::timeout(timeout, fut).await {
                Ok(Ok(_)) => {}
                _ => missing.push(coord),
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
