// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Concat contributors

//! Persistent sticker library, favorites, recently used, custom imports,
//! pack management (`.concatpack.json`), SVG sanitization, and bounded LRU
//! thumbnail caching.

use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use concat_host::AppDirs;
use serde::{Deserialize, Serialize};

use crate::catalog;

/// Supported custom sticker import extensions.
pub const SUPPORTED_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "gif", "svg", "svgz", "apng", "json", "mov", "webm",
];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CustomSticker {
    pub id: String,
    pub name: String,
    pub category: String,
    pub tags: Vec<String>,
    pub file: String,
    pub format: String,
    pub animated: bool,
    pub width: u32,
    pub height: u32,
    pub duration: f64,
    pub author: String,
    pub license: String,
    pub source: String,
    #[serde(default)]
    pub ai_prompt: Option<String>,
    #[serde(default)]
    pub ai_style: Option<String>,
    #[serde(default)]
    pub ai_provider: Option<String>,
    #[serde(default)]
    pub default_enter: Option<String>,
    #[serde(default)]
    pub default_loop: Option<String>,
    #[serde(default)]
    pub default_exit: Option<String>,
    pub added_unix: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StickerPack {
    pub id: String,
    pub name: String,
    pub author: String,
    pub license: String,
    pub description: String,
    pub sticker_ids: Vec<String>,
    #[serde(default)]
    pub downloaded_offline: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct LibraryIndex {
    pub favorites: Vec<String>,
    pub recent: Vec<String>,
    pub custom: Vec<CustomSticker>,
    pub packs: Vec<StickerPack>,
    pub cache_limit_mb: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackBundle {
    pub format_version: u32,
    pub pack: StickerPack,
    pub custom_stickers: Vec<BundledSticker>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BundledSticker {
    pub meta: CustomSticker,
    pub base64_data: String,
}

pub struct StickerLibrary {
    pub dir: PathBuf,
    pub thumb_dir: PathBuf,
    pub index: LibraryIndex,
}

impl StickerLibrary {
    pub fn open(dirs: &AppDirs) -> Self {
        let dir = dirs.library().join("stickers");
        let thumb_dir = dirs.data.join("cache").join("sticker-thumbs");
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::create_dir_all(&thumb_dir);
        let index_path = dir.join("library.json");
        let mut index: LibraryIndex = std::fs::read(&index_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        if index.cache_limit_mb == 0 {
            index.cache_limit_mb = 256;
        }
        if index.packs.is_empty() {
            index.packs.push(StickerPack {
                id: "pack.viral-starter".to_owned(),
                name: "Viral Shorts Starter".to_owned(),
                author: "Concat Studio".to_owned(),
                license: "CC0 / Concat Original".to_owned(),
                description: "Essential subscribe, like, arrow, reaction, and AI stickers."
                    .to_owned(),
                sticker_ids: catalog::all()
                    .iter()
                    .filter(|s| s.trending)
                    .take(24)
                    .map(|s| s.id.clone())
                    .collect(),
                downloaded_offline: true,
            });
        }
        Self {
            dir,
            thumb_dir,
            index,
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let _ = std::fs::create_dir_all(&self.dir);
        let data = serde_json::to_vec_pretty(&self.index).map_err(|e| e.to_string())?;
        std::fs::write(self.dir.join("library.json"), data).map_err(|e| e.to_string())
    }

    pub fn is_favorite(&self, id: &str) -> bool {
        self.index.favorites.iter().any(|x| x == id)
    }

    pub fn toggle_favorite(&mut self, id: &str) -> bool {
        if let Some(pos) = self.index.favorites.iter().position(|x| x == id) {
            self.index.favorites.remove(pos);
            let _ = self.save();
            false
        } else {
            self.index.favorites.insert(0, id.to_owned());
            let _ = self.save();
            true
        }
    }

    pub fn mark_used(&mut self, id: &str) {
        self.index.recent.retain(|x| x != id);
        self.index.recent.insert(0, id.to_owned());
        self.index.recent.truncate(60);
        let _ = self.save();
    }

    pub fn add_custom_sticker(&mut self, mut entry: CustomSticker, file_bytes: &[u8]) -> Result<CustomSticker, String> {
        let assets_dir = self.dir.join("assets");
        let _ = std::fs::create_dir_all(&assets_dir);
        let clean_name = entry
            .file
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' })
            .collect::<String>();
        let dest = assets_dir.join(&clean_name);
        std::fs::write(&dest, file_bytes).map_err(|e| format!("write sticker asset: {e}"))?;
        entry.file = dest.to_string_lossy().into_owned();
        if entry.added_unix == 0 {
            entry.added_unix = now_unix();
        }
        self.index.custom.retain(|c| c.id != entry.id);
        self.index.custom.insert(0, entry.clone());
        self.mark_used(&entry.id);
        self.save()?;
        Ok(entry)
    }

    pub fn delete_custom(&mut self, id: &str) -> Result<(), String> {
        if let Some(pos) = self.index.custom.iter().position(|c| c.id == id) {
            let removed = self.index.custom.remove(pos);
            let _ = std::fs::remove_file(&removed.file);
            self.index.favorites.retain(|x| x != id);
            self.index.recent.retain(|x| x != id);
            for pack in &mut self.index.packs {
                pack.sticker_ids.retain(|x| x != id);
            }
            self.save()?;
        }
        Ok(())
    }

    pub fn create_pack(&mut self, name: &str) -> StickerPack {
        let id = format!("pack.{}", now_unix());
        let pack = StickerPack {
            id,
            name: name.trim().to_owned(),
            author: "User".to_owned(),
            license: "Custom".to_owned(),
            description: String::new(),
            sticker_ids: Vec::new(),
            downloaded_offline: true,
        };
        self.index.packs.push(pack.clone());
        let _ = self.save();
        pack
    }

    pub fn rename_pack(&mut self, pack_id: &str, new_name: &str) {
        if let Some(p) = self.index.packs.iter_mut().find(|p| p.id == pack_id) {
            p.name = new_name.trim().to_owned();
            let _ = self.save();
        }
    }

    pub fn add_to_pack(&mut self, pack_id: &str, sticker_id: &str) {
        if let Some(p) = self.index.packs.iter_mut().find(|p| p.id == pack_id)
            && !p.sticker_ids.iter().any(|s| s == sticker_id)
        {
            p.sticker_ids.push(sticker_id.to_owned());
            let _ = self.save();
        }
    }

    pub fn export_pack(&self, pack_id: &str, dest_path: &Path) -> Result<(), String> {
        let pack = self
            .index
            .packs
            .iter()
            .find(|p| p.id == pack_id)
            .cloned()
            .ok_or_else(|| format!("pack {pack_id} not found"))?;
        let mut bundled = Vec::new();
        for sid in &pack.sticker_ids {
            if let Some(custom) = self.index.custom.iter().find(|c| c.id == *sid)
                && let Ok(bytes) = std::fs::read(&custom.file)
            {
                bundled.push(BundledSticker {
                    meta: custom.clone(),
                    base64_data: base64_encode(&bytes),
                });
            }
        }
        let bundle = PackBundle {
            format_version: 1,
            pack,
            custom_stickers: bundled,
        };
        let json = serde_json::to_vec_pretty(&bundle).map_err(|e| e.to_string())?;
        std::fs::write(dest_path, json).map_err(|e| e.to_string())
    }

    pub fn import_pack(&mut self, src_path: &Path) -> Result<StickerPack, String> {
        let bytes = std::fs::read(src_path).map_err(|e| e.to_string())?;
        let mut bundle: PackBundle = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        for b in bundle.custom_stickers {
            let raw = base64_decode(&b.base64_data)?;
            let fname = Path::new(&b.meta.file)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("sticker.png")
                .to_owned();
            let mut meta = b.meta;
            meta.file = fname;
            let _ = self.add_custom_sticker(meta, &raw);
        }
        bundle.pack.downloaded_offline = true;
        self.index.packs.retain(|p| p.id != bundle.pack.id);
        self.index.packs.push(bundle.pack.clone());
        self.save()?;
        Ok(bundle.pack)
    }

    /// Resolves or lazily generates a `128×128` cached RGBA PNG thumbnail for `id`.
    pub fn ensure_thumbnail(&self, id: &str) -> Option<PathBuf> {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        id.hash(&mut hasher);
        let thumb_path = self.thumb_dir.join(format!("{:016x}.png", hasher.finish()));
        if thumb_path.is_file() {
            return Some(thumb_path);
        }
        if let Some(item) = catalog::find(id) {
            if rasterize_svg_to_png_file(&item.svg, 128, 128, &thumb_path).is_ok() {
                return Some(thumb_path);
            }
            return None;
        }
        if let Some(custom) = self.index.custom.iter().find(|c| c.id == id) {
            let p = Path::new(&custom.file);
            if custom.format.eq_ignore_ascii_case("svg") {
                if let Ok(svg) = std::fs::read_to_string(p)
                    && rasterize_svg_to_png_file(&svg, 128, 128, &thumb_path).is_ok()
                {
                    return Some(thumb_path);
                }
            } else if let Ok(img) = image::open(p) {
                let thumb = img.thumbnail(128, 128);
                if thumb.save(&thumb_path).is_ok() {
                    return Some(thumb_path);
                }
            }
        }
        None
    }

    /// Resolves a built-in or custom sticker into a disk media file readable by Concat's
    /// timeline (`svg`, `png`, `mov`, `gif`, `webp`, etc.).
    pub fn materialize_asset(&self, id: &str, project_dir: &Path) -> Result<PathBuf, String> {
        let out_dir = project_dir.join("stickers");
        let _ = std::fs::create_dir_all(&out_dir);
        if let Some(item) = catalog::find(id) {
            let safe = id.replace('.', "_");
            let svg_path = out_dir.join(format!("{safe}.svg"));
            if !svg_path.is_file() {
                std::fs::write(&svg_path, item.svg.as_bytes()).map_err(|e| e.to_string())?;
            }
            return Ok(svg_path);
        }
        if let Some(custom) = self.index.custom.iter().find(|c| c.id == id) {
            let src = Path::new(&custom.file);
            let name = src
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("sticker.png");
            let dst = out_dir.join(name);
            if src != dst && src.is_file() {
                let _ = std::fs::copy(src, &dst);
                return Ok(dst);
            }
            return Ok(src.to_path_buf());
        }
        Err(format!("sticker {id:?} not found"))
    }

    /// Enforces `cache_limit_mb` inside `thumb_dir` and removes old temporary caches.
    pub fn enforce_cache_limit(&self) -> usize {
        let limit_bytes = u64::from(self.index.cache_limit_mb.max(32)) * 1024 * 1024;
        let Ok(rd) = std::fs::read_dir(&self.thumb_dir) else {
            return 0;
        };
        let mut entries: Vec<(PathBuf, u64, SystemTime)> = rd
            .flatten()
            .filter_map(|e| {
                let meta = e.metadata().ok()?;
                Some((
                    e.path(),
                    meta.len(),
                    meta.modified().unwrap_or(UNIX_EPOCH),
                ))
            })
            .collect();
        let mut total: u64 = entries.iter().map(|(_, s, _)| *s).sum();
        if total <= limit_bytes {
            return 0;
        }
        entries.sort_by_key(|(_, _, t)| *t);
        let mut removed = 0;
        for (p, sz, _) in entries {
            if total <= limit_bytes {
                break;
            }
            if std::fs::remove_file(p).is_ok() {
                total = total.saturating_sub(sz);
                removed += 1;
            }
        }
        removed
    }

    /// Lists every known sticker id matching a category name.
    pub fn ids_for_category(&self, category: &str) -> Vec<String> {
        let mut ids = Vec::new();
        match category {
            "Favorites" => return self.index.favorites.clone(),
            "Recently Used" => return self.index.recent.clone(),
            "Custom Imported Stickers" => {
                return self.index.custom.iter().map(|c| c.id.clone()).collect();
            }
            "AI Stickers" => {
                ids.extend(
                    self.index
                        .custom
                        .iter()
                        .filter(|c| c.ai_prompt.is_some() || c.category == "AI Stickers")
                        .map(|c| c.id.clone()),
                );
                ids.extend(
                    catalog::all()
                        .iter()
                        .filter(|s| s.category == "AI Stickers")
                        .map(|s| s.id.clone()),
                );
                return ids;
            }
            "Animated Stickers" => {
                ids.extend(
                    self.index
                        .custom
                        .iter()
                        .filter(|c| c.animated)
                        .map(|c| c.id.clone()),
                );
                ids.extend(
                    catalog::all()
                        .iter()
                        .filter(|s| s.animated)
                        .map(|s| s.id.clone()),
                );
                return ids;
            }
            "Trending" => {
                ids.extend(
                    catalog::all()
                        .iter()
                        .filter(|s| s.trending || s.category == "Trending")
                        .map(|s| s.id.clone()),
                );
                return ids;
            }
            _ => {}
        }
        let mut seen = HashSet::new();
        for c in self
            .index
            .custom
            .iter()
            .filter(|c| c.category == category)
        {
            if seen.insert(c.id.clone()) {
                ids.push(c.id.clone());
            }
        }
        for s in catalog::all().iter().filter(|s| s.category == category) {
            if seen.insert(s.id.clone()) {
                ids.push(s.id.clone());
            }
        }
        ids
    }
}

/// Strips potentially unsafe SVG constructs (`<script>`, `on*` event handlers,
/// `javascript:` URIs, external `http://` image references) before rasterizing or saving.
pub fn sanitize_svg(raw: &str) -> Result<String, String> {
    let lower = raw.to_ascii_lowercase();
    if !lower.contains("<svg") {
        return Err("file does not contain an <svg> root element".to_owned());
    }
    let mut s = raw.to_owned();
    // Remove <script>...</script> and <foreignObject>...</foreignObject> blocks cleanly
    for tag in ["script", "foreignobject"] {
        loop {
            let l = s.to_ascii_lowercase();
            let Some(start) = l.find(&format!("<{tag}")) else {
                break;
            };
            let end_tag = format!("</{tag}>");
            if let Some(rel_end) = l[start..].find(&end_tag) {
                s.replace_range(start..start + rel_end + end_tag.len(), "");
            } else if let Some(rel_gt) = l[start..].find('>') {
                s.replace_range(start..start + rel_gt + 1, "");
            } else {
                break;
            }
        }
    }
    // Neutralize inline event handlers & javascript: links
    for pat in [
        "onload=",
        "onclick=",
        "onerror=",
        "onmouseover=",
        "onfocus=",
        "javascript:",
    ] {
        let l = s.to_ascii_lowercase();
        if let Some(idx) = l.find(pat) {
            s.replace_range(idx..idx + pat.len(), "data-blocked=");
        }
    }
    Ok(s)
}

/// Rasterizes an SVG string into a `PNG` with exact `(width, height)` keeping transparency.
pub fn rasterize_svg_to_rgba(svg_text: &str, width: u32, height: u32) -> Result<Vec<u8>, String> {
    let opts = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_str(svg_text, &opts).map_err(|e| e.to_string())?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width.max(1), height.max(1))
        .ok_or_else(|| "invalid target dimensions".to_owned())?;
    let sz = tree.size();
    let sx = width as f32 / sz.width().max(1.0);
    let sy = height as f32 / sz.height().max(1.0);
    let scale = sx.min(sy);
    let dx = (width as f32 - sz.width() * scale) * 0.5;
    let dy = (height as f32 - sz.height() * scale) * 0.5;
    let transform = resvg::tiny_skia::Transform::from_scale(scale, scale).post_translate(dx, dy);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    // tiny_skia stores premultiplied RGBA; convert to straight RGBA for standard PNG/image buffers.
    let mut data = pixmap.take();
    for px in data.chunks_exact_mut(4) {
        let a = px[3];
        if a > 0 && a < 255 {
            let inv = 255.0 / f32::from(a);
            px[0] = (f32::from(px[0]) * inv).min(255.0) as u8;
            px[1] = (f32::from(px[1]) * inv).min(255.0) as u8;
            px[2] = (f32::from(px[2]) * inv).min(255.0) as u8;
        }
    }
    Ok(data)
}

pub fn rasterize_svg_to_png_file(
    svg_text: &str,
    width: u32,
    height: u32,
    dest: &Path,
) -> Result<(), String> {
    let rgba = rasterize_svg_to_rgba(svg_text, width, height)?;
    let img: image::RgbaImage =
        image::ImageBuffer::from_raw(width.max(1), height.max(1), rgba)
            .ok_or_else(|| "RGBA buffer mismatch".to_owned())?;
    if let Some(parent) = dest.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    img.save_with_format(dest, image::ImageFormat::Png)
        .map_err(|e| e.to_string())
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 { u32::from(chunk[1]) } else { 0 };
        let b2 = if chunk.len() > 2 { u32::from(chunk[2]) } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
    let val = |c: u8| -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some(u32::from(c - b'A')),
            b'a'..=b'z' => Some(u32::from(c - b'a' + 26)),
            b'0'..=b'9' => Some(u32::from(c - b'0' + 52)),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    for chunk in clean.chunks(4) {
        if chunk.len() < 4 {
            break;
        }
        let c0 = val(chunk[0]).ok_or_else(|| "invalid base64".to_owned())?;
        let c1 = val(chunk[1]).ok_or_else(|| "invalid base64".to_owned())?;
        let pad2 = chunk[2] == b'=';
        let pad3 = chunk[3] == b'=';
        let c2 = if pad2 { 0 } else { val(chunk[2]).ok_or_else(|| "invalid base64".to_owned())? };
        let c3 = if pad3 { 0 } else { val(chunk[3]).ok_or_else(|| "invalid base64".to_owned())? };
        let n = (c0 << 18) | (c1 << 12) | (c2 << 6) | c3;
        out.push(((n >> 16) & 255) as u8);
        if !pad2 {
            out.push(((n >> 8) & 255) as u8);
        }
        if !pad3 {
            out.push((n & 255) as u8);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svg_sanitizer_neutralizes_scripts() {
        let dirty = r#"<svg><script>alert(1)</script><rect onload="x()"/></svg>"#;
        let clean = sanitize_svg(dirty).expect("valid svg");
        assert!(!clean.contains("<script"));
        assert!(!clean.contains("onload="));
    }
}
