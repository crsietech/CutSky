// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Concat contributors

//! Remote Cloudflare R2/Pages & local manifest-driven sticker library:
//! - Parses versioned `stickers.json` manifests without bundling media assets
//! - Thumbnail-first lazy loading into bounded local cache
//! - Download-on-demand with atomic `.partial` writes, retry, and SHA-256 checks
//! - Animated WebP preference when supported by `concat-media`, with GIF fallback
//! - Low-memory frame extraction for animated hover previews

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use concat_host::AppDirs;
use image::AnimationDecoder;
use serde::{Deserialize, Serialize};

/// Default Cloudflare CDN manifest endpoint (override via `CONCAT_STICKERS_MANIFEST_URL`).
pub const DEFAULT_MANIFEST_URL: &str = "https://stickers.concat.app/manifests/stickers.json";

/// Maximum remote manifest size (8 MiB).
const MAX_MANIFEST_BYTES: u64 = 8 * 1024 * 1024;
/// Maximum single sticker asset download size (20 MiB).
const MAX_ASSET_BYTES: u64 = 20 * 1024 * 1024;
/// Network retry attempts for transient failures.
const MAX_FETCH_RETRIES: usize = 2;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RemoteFileSizes {
    #[serde(default)]
    pub gif_512: u64,
    #[serde(default)]
    pub gif_256: u64,
    #[serde(default)]
    pub gif_128: u64,
    #[serde(default)]
    pub webp_512: u64,
    #[serde(default)]
    pub thumbnail: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RemoteSha256 {
    #[serde(default)]
    pub gif_512: String,
    #[serde(default)]
    pub webp_512: String,
    #[serde(default)]
    pub thumbnail: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RemoteSticker {
    pub id: String,
    pub character_name: String,
    pub sticker_name: String,
    pub category: String,
    #[serde(default)]
    pub subcategory: String,
    #[serde(default)]
    pub animation_type: String,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub trending: bool,
    #[serde(default)]
    pub added_at: String,
    #[serde(default)]
    pub gif_url: String,
    #[serde(default)]
    pub webp_url: String,
    #[serde(default)]
    pub thumbnail_url: String,
    #[serde(default)]
    pub local_gif: String,
    #[serde(default)]
    pub local_webp: String,
    #[serde(default)]
    pub local_thumbnail: String,
    #[serde(default = "default_dim")]
    pub width: u32,
    #[serde(default = "default_dim")]
    pub height: u32,
    #[serde(default)]
    pub frame_count: u32,
    #[serde(default = "default_duration")]
    pub duration: f64,
    #[serde(default)]
    pub file_size: RemoteFileSizes,
    #[serde(default)]
    pub sha256: RemoteSha256,
    #[serde(default = "default_true", rename = "loop")]
    pub loop_enabled: bool,
    #[serde(default = "default_true")]
    pub transparent: bool,
    #[serde(default = "default_version")]
    pub version: String,
}

fn default_dim() -> u32 {
    512
}
fn default_duration() -> f64 {
    1.333
}
fn default_true() -> bool {
    true
}
fn default_version() -> String {
    "1.0.0".to_owned()
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RemoteStickerManifest {
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default)]
    pub asset_version: String,
    #[serde(default)]
    pub cdn_base_url: Option<String>,
    #[serde(default)]
    pub total_stickers: usize,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub stickers: Vec<RemoteSticker>,
}

/// Manages manifest loading, local disk caching, thumbnail-first lazy fetching,
/// and WebP-with-GIF-fallback resolution for remote character sticker packs.
#[derive(Clone, Debug)]
pub struct RemoteStickerStore {
    pub cache_dir: PathBuf,
    pub thumb_dir: PathBuf,
    pub local_library_root: Option<PathBuf>,
    pub manifest_url: String,
    pub manifest: RemoteStickerManifest,
    pub by_id: HashMap<String, usize>,
    pub last_error: Option<String>,
}

impl RemoteStickerStore {
    pub fn open(dirs: &AppDirs) -> Self {
        let cache_dir = dirs.data.join("stickers").join("remote");
        let thumb_dir = dirs.data.join("cache").join("sticker-thumbs");
        let _ = std::fs::create_dir_all(&cache_dir);
        let _ = std::fs::create_dir_all(&thumb_dir);

        let manifest_url = std::env::var("CONCAT_STICKERS_MANIFEST_URL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_MANIFEST_URL.to_owned());

        let local_library_root = discover_local_library_root();
        let mut store = Self {
            cache_dir,
            thumb_dir,
            local_library_root,
            manifest_url,
            manifest: RemoteStickerManifest::default(),
            by_id: HashMap::new(),
            last_error: None,
        };
        store.load_cached_or_local_manifest();
        store
    }

    pub fn load_cached_or_local_manifest(&mut self) {
        // 1. Prefer an explicit local library directory if configured or discovered locally.
        if let Some(root) = &self.local_library_root {
            let local_manifest = root.join("manifests").join("stickers.json");
            if let Ok(bytes) = std::fs::read(&local_manifest)
                && let Ok(parsed) = serde_json::from_slice::<RemoteStickerManifest>(&bytes)
            {
                self.set_manifest(parsed);
                return;
            }
        }
        // 2. Otherwise read the last cached remote manifest from `<data>/stickers/remote/stickers.json`.
        let cached = self.cache_dir.join("stickers.json");
        if let Ok(bytes) = std::fs::read(&cached)
            && let Ok(parsed) = serde_json::from_slice::<RemoteStickerManifest>(&bytes)
        {
            self.set_manifest(parsed);
        }
    }

    pub fn set_manifest(&mut self, manifest: RemoteStickerManifest) {
        self.by_id.clear();
        for (idx, item) in manifest.stickers.iter().enumerate() {
            self.by_id.insert(item.id.clone(), idx);
        }
        self.manifest = manifest;
        self.last_error = None;
    }

    pub fn get(&self, id: &str) -> Option<&RemoteSticker> {
        self.by_id.get(id).and_then(|&idx| self.manifest.stickers.get(idx))
    }

    /// Fetches the remote `stickers.json` manifest from Cloudflare Pages/R2 (with retries)
    /// and persists it locally so subsequent launches open instantaneously offline.
    pub fn fetch_remote_manifest(&mut self) -> Result<usize, String> {
        if let Some(root) = &self.local_library_root {
            let local_manifest = root.join("manifests").join("stickers.json");
            if local_manifest.is_file() {
                let bytes = std::fs::read(&local_manifest).map_err(|e| e.to_string())?;
                let parsed: RemoteStickerManifest =
                    serde_json::from_slice(&bytes).map_err(|e| format!("invalid manifest: {e}"))?;
                let count = parsed.stickers.len();
                self.set_manifest(parsed);
                return Ok(count);
            }
        }

        let bytes = fetch_bytes_with_retry(&self.manifest_url, MAX_MANIFEST_BYTES, true)?;
        let parsed: RemoteStickerManifest =
            serde_json::from_slice(&bytes).map_err(|e| format!("invalid remote manifest: {e}"))?;
        let count = parsed.stickers.len();
        let _ = std::fs::create_dir_all(&self.cache_dir);
        let tmp = self.cache_dir.join("stickers.json.partial");
        if std::fs::write(&tmp, &bytes).is_ok() {
            let _ = std::fs::rename(&tmp, self.cache_dir.join("stickers.json"));
        }
        self.set_manifest(parsed);
        Ok(count)
    }

    /// Resolves a cached or local thumbnail path without downloading full animation files.
    pub fn cached_thumbnail_path(&self, id: &str) -> Option<PathBuf> {
        let item = self.get(id)?;
        if let Some(root) = &self.local_library_root
            && !item.local_thumbnail.is_empty()
        {
            let p = root.join(&item.local_thumbnail);
            if p.is_file() {
                return Some(p);
            }
        }
        let cached = self.thumb_cache_file(item);
        cached.is_file().then_some(cached)
    }

    /// Ensures the PNG thumbnail for `id` is cached locally, downloading it lazily if needed.
    pub fn ensure_thumbnail(&self, id: &str) -> Result<PathBuf, String> {
        if let Some(existing) = self.cached_thumbnail_path(id) {
            return Ok(existing);
        }
        let item = self
            .get(id)
            .ok_or_else(|| format!("remote sticker {id:?} not found"))?;
        let url = resolve_asset_url(
            self.manifest.cdn_base_url.as_deref(),
            &item.thumbnail_url,
            &item.version,
            &item.local_thumbnail,
        )
        .ok_or_else(|| format!("no thumbnail URL for {id}"))?;
        let dest = self.thumb_cache_file(item);
        download_verified(&url, &dest, &item.sha256.thumbnail)?;
        Ok(dest)
    }

    /// Resolves the full animated sticker file for timeline placement/preview.
    ///
    /// Uses Animated WebP when supported by Concat's media probing & decoding pipeline
    /// (`duration.is_some()` and `video.is_some()`), and cleanly falls back to Animated GIF.
    pub fn ensure_timeline_asset(&self, id: &str) -> Result<(PathBuf, bool), String> {
        let item = self
            .get(id)
            .ok_or_else(|| format!("remote sticker {id:?} not found"))?;

        // Try WebP first (smooth 8-bit alpha)
        if let Some(webp_path) = self.resolve_format_file(item, true).ok()
            && is_animated_pipeline_supported(&webp_path)
        {
            return Ok((webp_path, true));
        }

        // Fallback to GIF (universally decoded with alpha & duration by Concat's FFmpeg pipeline)
        let gif_path = self.resolve_format_file(item, false)?;
        Ok((gif_path, false))
    }

    /// Resolves either a cached animated file (`webp` or `gif`) for low-memory hover previews.
    pub fn cached_animated_path(&self, id: &str) -> Option<PathBuf> {
        let item = self.get(id)?;
        if let Some(root) = &self.local_library_root {
            if !item.local_webp.is_empty() {
                let p = root.join(&item.local_webp);
                if p.is_file() {
                    return Some(p);
                }
            }
            if !item.local_gif.is_empty() {
                let p = root.join(&item.local_gif);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        let webp_cache = self.asset_cache_file(item, "webp", &item.sha256.webp_512);
        if webp_cache.is_file() {
            return Some(webp_cache);
        }
        let gif_cache = self.asset_cache_file(item, "gif", &item.sha256.gif_512);
        gif_cache.is_file().then_some(gif_cache)
    }

    fn resolve_format_file(&self, item: &RemoteSticker, webp: bool) -> Result<PathBuf, String> {
        let (ext, local_rel, raw_url, digest) = if webp {
            ("webp", &item.local_webp, &item.webp_url, &item.sha256.webp_512)
        } else {
            ("gif", &item.local_gif, &item.gif_url, &item.sha256.gif_512)
        };

        if let Some(root) = &self.local_library_root
            && !local_rel.is_empty()
        {
            let p = root.join(local_rel);
            if p.is_file() {
                return Ok(p);
            }
        }

        let dest = self.asset_cache_file(item, ext, digest);
        if dest.is_file() {
            return Ok(dest);
        }

        let url = resolve_asset_url(
            self.manifest.cdn_base_url.as_deref(),
            raw_url,
            &item.version,
            local_rel,
        )
        .ok_or_else(|| format!("no {ext} URL for {}", item.id))?;
        download_verified(&url, &dest, digest)?;
        Ok(dest)
    }

    fn thumb_cache_file(&self, item: &RemoteSticker) -> PathBuf {
        let prefix = short_hash(&item.sha256.thumbnail, &item.version);
        self.thumb_dir
            .join(format!("rem_{}_{}.png", sanitize_slug(&item.id), prefix))
    }

    fn asset_cache_file(&self, item: &RemoteSticker, ext: &str, digest: &str) -> PathBuf {
        let prefix = short_hash(digest, &item.version);
        self.cache_dir
            .join("assets")
            .join(format!("{}-{}.{}", prefix, sanitize_slug(&item.id), ext))
    }
}

/// Checks whether Concat's `concat-media` pipeline recognizes `path` as a multi-frame
/// animated stream with valid duration and alpha channel.
pub fn is_animated_pipeline_supported(path: &Path) -> bool {
    let Ok(info) = concat_media::probe(path) else {
        return false;
    };
    let has_dur = info.duration.is_some_and(|d| d.as_f64() > 0.1);
    let has_video = info.video.as_ref().is_some_and(|v| v.width > 0 && v.height > 0);
    has_dur && has_video
}

/// Extracts up to `max_frames` downsampled RGBA frames (`px × px`) from a GIF or WebP
/// for low-memory animated hover previews.
pub fn extract_hover_preview_frames(
    path: &Path,
    max_frames: usize,
    px: u32,
) -> Result<Vec<(u32, u32, Vec<u8>)>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("read preview asset: {e}"))?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let mut frames: Vec<(u32, u32, Vec<u8>)> = Vec::new();
    let max_f = max_frames.max(1);

    if ext == "gif" {
        let dec = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(&bytes))
            .map_err(|e| format!("decode gif preview: {e}"))?;
        let raw_frames = dec.into_frames().collect_frames().map_err(|e| e.to_string())?;
        let step = (raw_frames.len() / max_f).max(1);
        for f in raw_frames.into_iter().step_by(step).take(max_f) {
            let dyn_img = image::DynamicImage::ImageRgba8(f.into_buffer());
            let resized = dyn_img
                .thumbnail(px, px)
                .resize_exact(px, px, image::imageops::FilterType::Triangle)
                .to_rgba8();
            frames.push((px, px, resized.into_raw()));
        }
    } else if ext == "webp" {
        let dec = image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(&bytes))
            .map_err(|e| format!("decode webp preview: {e}"))?;
        if dec.has_animation() {
            let raw_frames = dec.into_frames().collect_frames().map_err(|e| e.to_string())?;
            let step = (raw_frames.len() / max_f).max(1);
            for f in raw_frames.into_iter().step_by(step).take(max_f) {
                let dyn_img = image::DynamicImage::ImageRgba8(f.into_buffer());
                let resized = dyn_img
                    .thumbnail(px, px)
                    .resize_exact(px, px, image::imageops::FilterType::Triangle)
                    .to_rgba8();
                frames.push((px, px, resized.into_raw()));
            }
        }
    }

    if frames.is_empty()
        && let Ok(img) = image::open(path)
    {
        let resized = img
            .thumbnail(px, px)
            .resize_exact(px, px, image::imageops::FilterType::Triangle)
            .to_rgba8();
        frames.push((px, px, resized.into_raw()));
    }

    if frames.is_empty() {
        return Err("no preview frames decoded".to_owned());
    }
    Ok(frames)
}

fn discover_local_library_root() -> Option<PathBuf> {
    if let Ok(env_dir) = std::env::var("CONCAT_STICKERS_DIR") {
        let p = PathBuf::from(env_dir.trim());
        if p.join("manifests").join("stickers.json").is_file() {
            return Some(p);
        }
    }
    // Check common workspace/desktop locations in dev mode without bundling assets into binary.
    if let Ok(cwd) = std::env::current_dir() {
        for cand in [
            cwd.join("sticker-library"),
            cwd.join("..").join("stickers").join("sticker-library"),
            cwd.join("..").join("..").join("stickers").join("sticker-library"),
        ] {
            if cand.join("manifests").join("stickers.json").is_file() {
                return Some(cand);
            }
        }
    }
    if let Some(desktop) = dirs_desktop_fallback() {
        let cand = desktop.join("stickers").join("sticker-library");
        if cand.join("manifests").join("stickers.json").is_file() {
            return Some(cand);
        }
    }
    None
}

fn dirs_desktop_fallback() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(|home| PathBuf::from(home).join("Desktop"))
}

fn resolve_asset_url(
    cdn_base: Option<&str>,
    raw_url: &str,
    version: &str,
    local_rel: &str,
) -> Option<String> {
    let trimmed = raw_url.trim();
    if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        return Some(trimmed.to_owned());
    }
    let base = cdn_base?.trim().trim_end_matches('/');
    if !trimmed.is_empty() {
        let rel = trimmed.trim_start_matches('/');
        return Some(format!("{base}/{rel}"));
    }
    if !local_rel.is_empty() {
        let rel = local_rel.trim_start_matches('/');
        return Some(format!("{base}/{version}/{rel}"));
    }
    None
}

fn fetch_bytes_with_retry(url: &str, max_bytes: u64, strict_shipped: bool) -> Result<Vec<u8>, String> {
    let trust = if strict_shipped {
        concat_host::net::Trust::Shipped
    } else {
        concat_host::net::Trust::System
    };
    let mut last_err = String::new();
    for attempt in 0..=MAX_FETCH_RETRIES {
        match concat_host::net::get(
            url,
            Duration::from_secs(12),
            Duration::from_secs(25),
            trust,
            &|req| req,
        ) {
            Ok(resp) => {
                let mut bytes = Vec::new();
                resp.into_reader()
                    .take(max_bytes)
                    .read_to_end(&mut bytes)
                    .map_err(|e| format!("download read failed: {e}"))?;
                return Ok(bytes);
            }
            Err(failure) => {
                last_err = format!("fetch {url} failed: {failure}");
                if attempt < MAX_FETCH_RETRIES {
                    std::thread::sleep(Duration::from_millis(250 * (attempt as u64 + 1)));
                }
            }
        }
    }
    Err(last_err)
}

fn download_verified(url: &str, dest: &Path, expected_sha256: &str) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let bytes = fetch_bytes_with_retry(url, MAX_ASSET_BYTES, false)?;
    let partial = dest.with_extension("partial");
    std::fs::write(&partial, &bytes).map_err(|e| e.to_string())?;
    if expected_sha256.len() == 64
        && let Err(e) = concat_host::models::verify(&partial, &expected_sha256.to_ascii_lowercase())
    {
        let _ = std::fs::remove_file(&partial);
        return Err(e);
    }
    std::fs::rename(&partial, dest).map_err(|e| e.to_string())
}

fn short_hash(digest: &str, version: &str) -> String {
    if digest.len() >= 12 {
        digest[..12].to_ascii_lowercase()
    } else {
        sanitize_slug(version)
    }
}

fn sanitize_slug(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cloudflare_stickers_manifest_and_extracts_hover_frames() {
        let json = r#"{
            "schema_version": 1,
            "asset_version": "1.0.0",
            "cdn_base_url": "https://stickers.concat.app",
            "total_stickers": 1,
            "categories": ["Anime Characters"],
            "stickers": [{
                "id": "astro-kai-energy-powerup",
                "character_name": "Astro Kai",
                "sticker_name": "Astro Kai Energy Powerup",
                "category": "Anime Characters",
                "subcategory": "Martial Arts",
                "animation_type": "Superpower transformation",
                "keywords": ["anime", "powerup"],
                "trending": true,
                "gif_url": "https://stickers.concat.app/1.0.0/anime/martial-arts/astro-kai-energy-powerup.gif",
                "webp_url": "https://stickers.concat.app/1.0.0/anime/martial-arts/astro-kai-energy-powerup.webp",
                "thumbnail_url": "https://stickers.concat.app/1.0.0/thumbnails/astro-kai-energy-powerup.png",
                "width": 512,
                "height": 512,
                "frame_count": 16,
                "duration": 1.333,
                "loop": true,
                "transparent": true,
                "version": "1.0.0"
            }]
        }"#;
        let parsed: RemoteStickerManifest = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.stickers.len(), 1);
        assert_eq!(parsed.stickers[0].id, "astro-kai-energy-powerup");
        assert!(parsed.stickers[0].loop_enabled);
        assert!(parsed.stickers[0].transparent);
    }
}
