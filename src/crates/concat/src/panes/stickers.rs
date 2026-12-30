// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Concat contributors

//! AI Sticker Studio pane inside Concat's Library panel (`tab == 2`).
//!
//! Connects Slint's `Stickers` global to `concat-stickers`:
//! - 640+ built-in SVG & animated viral stickers across all 31 categories
//! - Search, Static/Animated/Trending/Favorites/Recent/My Stickers filters, Pack Manager
//! - Real ComfyUI, SD WebUI, and Cloud Image API sticker generation + hardware detection
//! - 27-preset offline Procedural Animator & multi-format exporter (PNG/GIF/WebP/APNG/MOV/WebM)
//! - Custom Sticker Maker (all formats incl. Lottie JSON, video frame, screenshot, webcam, text)
//! - Smart AI Auto Stickers review queue (never mutates timeline without user approval)

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use concat_doc::commands::{Command as DocCommand, ItemPatch};
use concat_doc::model::{Content, LaneId, MediaId, Motion, Move, Loop, StickerMeta};
use concat_host::media::{self, MediaSummary};
use concat_host::AppDirs;
use concat_stickers::ai::{
    self, AiProvider, AiStickerRequest, AiStyle, GeneratedStickerOutput, HardwareProfile,
};
use concat_stickers::catalog;
use concat_stickers::library::{CustomSticker, StickerLibrary};
use concat_stickers::maker::{
    self, CustomCutoutOptions, StickerAssetKind, TextStickerSpec,
};
use concat_stickers::procedural::{
    self, ExportFormat, PlaybackMode, ProceduralPreset, ProceduralSpec,
};
use concat_stickers::remote::{RemoteStickerManifest, RemoteStickerStore};
use concat_stickers::suggestions::{
    self, StickerSuggestion, SuggestionStatus, TimelineSignals, TranscriptCue,
};
use image::{DynamicImage, ImageFormat};
use slint::{ComponentHandle, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};

use crate::doc_view;
use crate::host::spawn_long_in_project;
use crate::studio::Studio;
use crate::ui::{StickerCardData, StickerPackData, StickerSuggestionData};

const MAX_GRID_RESULTS: usize = 120;
const THUMB_PX: u32 = 88;
const CHARACTER_CATEGORIES: &[&str] = &[
    "Recently Added",
    "Anime Characters",
    "Comedy Cartoon Characters",
    "Gaming Characters",
    "Viral Meme Characters",
];

#[derive(Clone, Debug)]
pub enum StickersMsg {
    InitPage,
    RefreshRemote,
    RemoteManifestLoaded(Result<RemoteStickerManifest, String>),
    RemoteThumbLoaded(String, Result<PathBuf, String>),
    RemoteAssetReady {
        id: String,
        lane: Option<LaneId>,
        start_sec: Option<f64>,
        result: Result<(PathBuf, bool), String>,
    },
    HoverChanged(String),
    HoverFramesReady(String, Result<Vec<(u32, u32, Vec<u8>)>, String>),
    ViewTabChanged(i32),
    QueryChanged(String),
    CategoryChanged(usize),
    FilterChanged(usize),
    ThumbSizeChanged(usize),
    PlaceSticker(String),
    PlaceStickerAt {
        id: String,
        lane: Option<LaneId>,
        start_sec: f64,
    },
    ToggleFavorite(String),
    OpenInAnimator(String),
    ExportSticker(String),
    DeleteCustom(String),
    AddToPack(String),
    CreatePack(String),
    RenamePack(String, String),
    ImportPack,
    ExportPack(String),
    // AI Generator
    AiProviderChanged(usize),
    AiEndpointEdited(String),
    AiApiKeyEdited(String),
    AiModelEdited(String),
    AiStyleChanged(usize),
    AiPromptEdited(String),
    AiNegativeEdited(String),
    AiTransparentChanged(bool),
    AiShadowChanged(bool),
    AiGlowChanged(bool),
    AiResolutionChanged(usize),
    AiVariationsChanged(usize),
    AiSeedEdited(String),
    AiProbe,
    AiProbeDone(ai::ProviderProbeStatus),
    AiBrowseReference,
    AiReferencePicked(Option<PathBuf>),
    AiClearReference,
    AiGenerate,
    AiCancel,
    AiProgress(f32, String),
    AiFinished(Result<Vec<GeneratedStickerOutput>, String>),
    AiSaveResult(String),
    // Procedural Animator
    AnimPresetChanged(usize),
    AnimDurationChanged(f32),
    AnimIntensityChanged(f32),
    AnimFpsChanged(usize),
    AnimPlaybackChanged(usize),
    AnimExportFmtChanged(usize),
    AnimRenderPreview,
    AnimSaveCustom,
    AnimAddTimeline,
    AnimExportFile,
    AnimRendered(Result<(PathBuf, f64, bool, bool), String>),
    // Maker
    MakerTextChanged(String),
    MakerBgChanged(String),
    MakerFgChanged(String),
    MakerAccentChanged(String),
    MakerFontChanged(String),
    MakerCutoutChanged(bool),
    MakerImportFile,
    MakerFilesPicked(Vec<PathBuf>),
    MakerCaptureFrame,
    MakerCaptureScreen,
    MakerCaptureWebcam,
    MakerSaveTextSticker,
    MakerAddTextTimeline,
    // Auto suggestions
    SuggestionsAnalyze,
    SuggestionApprove(String),
    SuggestionReject(String),
    SuggestionJump(f32),
    SuggestionsApproveAll,
}

#[derive(Clone)]
struct CachedAiResult {
    id: String,
    name: String,
    png_bytes: Vec<u8>,
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    prompt: String,
    style: String,
    provider: String,
}

pub struct StickersPane {
    pub library: StickerLibrary,
    pub remote: RemoteStickerStore,
    pub remote_fetched: bool,
    pub remote_status: String,
    pub remote_error: bool,
    in_flight_thumbs: HashSet<String>,
    in_flight_assets: HashSet<String>,
    hover_id: String,
    hover_frames: ModelRc<slint::Image>,
    hover_cache: RefCell<HashMap<String, Vec<(u32, u32, Vec<u8>)>>>,
    hover_in_flight: HashSet<String>,
    pub view_tab: i32,
    pub query: String,
    pub category_index: usize,
    pub filter_mode: usize,
    pub thumb_size: usize,
    pub pack_name_draft: String,

    thumb_cache: RefCell<HashMap<String, (u32, u32, Vec<u8>)>>,
    cards_dirty: std::cell::Cell<bool>,
    pub hardware: HardwareProfile,
    hardware_checked: bool,

    // AI Generator
    pub ai_provider: usize,
    pub ai_endpoint: String,
    pub ai_api_key: String,
    pub ai_model: String,
    pub ai_probe_status: String,
    pub ai_probe_ok: bool,
    pub ai_style: usize,
    pub ai_prompt: String,
    pub ai_negative: String,
    pub ai_ref_path: Option<PathBuf>,
    pub ai_transparent: bool,
    pub ai_shadow: bool,
    pub ai_glow: bool,
    pub ai_resolution: usize,
    pub ai_variations: usize,
    pub ai_seed: String,
    pub ai_busy: bool,
    pub ai_progress: f32,
    pub ai_status: String,
    ai_cancel: Option<Arc<AtomicBool>>,
    ai_results: Vec<CachedAiResult>,

    // Procedural Animator
    pub anim_source_id: String,
    pub anim_source_name: String,
    pub anim_preset: usize,
    pub anim_duration: f32,
    pub anim_intensity: f32,
    pub anim_fps: usize,
    pub anim_playback: usize,
    pub anim_export_fmt: usize,
    pub anim_busy: bool,
    pub anim_status: String,
    anim_frames: ModelRc<slint::Image>,
    preview_seconds: f32,

    // Maker
    pub maker_text: String,
    pub maker_bg_hex: String,
    pub maker_fg_hex: String,
    pub maker_accent_hex: String,
    pub maker_font: String,
    pub maker_cutout: bool,
    pub maker_status: String,

    // Smart Auto Suggestions
    pub suggestions: Vec<StickerSuggestion>,
    pub suggestions_status: String,
}

impl StickersPane {
    pub fn open(dirs: &AppDirs) -> Self {
        let remote = RemoteStickerStore::open(dirs);
        let remote_status = if remote.manifest.stickers.is_empty() {
            String::new()
        } else {
            format!("{} character stickers ready", remote.manifest.stickers.len())
        };
        Self {
            library: StickerLibrary::open(dirs),
            remote,
            remote_fetched: false,
            remote_status,
            remote_error: false,
            in_flight_thumbs: HashSet::new(),
            in_flight_assets: HashSet::new(),
            hover_id: String::new(),
            hover_frames: ModelRc::default(),
            hover_cache: RefCell::new(HashMap::new()),
            hover_in_flight: HashSet::new(),
            view_tab: 0,
            query: String::new(),
            category_index: 0,
            filter_mode: 0,
            thumb_size: 1,
            pack_name_draft: String::new(),
            thumb_cache: RefCell::new(HashMap::new()),
            cards_dirty: std::cell::Cell::new(true),
            hardware: HardwareProfile {
                cpu_threads: 4,
                system_ram_mb: 8192,
                gpu_name: None,
                vram_mb: None,
                low_vram_mode: true,
                recommended_max_resolution: 512,
                recommended_mode_summary: "Click AI Gen or Check to probe GPU / VRAM / RAM".to_owned(),
            },
            hardware_checked: false,
            ai_provider: 0,
            ai_endpoint: "http://127.0.0.1:8188".to_owned(),
            ai_api_key: String::new(),
            ai_model: "gpt-image-1".to_owned(),
            ai_probe_status: String::new(),
            ai_probe_ok: false,
            ai_style: 0,
            ai_prompt: String::new(),
            ai_negative: "blurry, watermark, signature, low quality, cropped".to_owned(),
            ai_ref_path: None,
            ai_transparent: true,
            ai_shadow: true,
            ai_glow: false,
            ai_resolution: 1,
            ai_variations: 1,
            ai_seed: String::new(),
            ai_busy: false,
            ai_progress: 0.0,
            ai_status: String::new(),
            ai_cancel: None,
            ai_results: Vec::new(),
            anim_source_id: "stk.viral.subscribe-btn".to_owned(),
            anim_source_name: "Animated Subscribe Button".to_owned(),
            anim_preset: 0,
            anim_duration: 1.5,
            anim_intensity: 1.0,
            anim_fps: 1,
            anim_playback: 0,
            anim_export_fmt: 2,
            anim_busy: false,
            anim_status: String::new(),
            anim_frames: ModelRc::default(),
            preview_seconds: 1.5,
            maker_text: "SUBSCRIBE".to_owned(),
            maker_bg_hex: "#E11D48".to_owned(),
            maker_fg_hex: "#FFFFFF".to_owned(),
            maker_accent_hex: "#FACC15".to_owned(),
            maker_font: "Arial Black".to_owned(),
            maker_cutout: true,
            maker_status: String::new(),
            suggestions: Vec::new(),
            suggestions_status: String::new(),
        }
    }

    fn current_provider(&self) -> AiProvider {
        match self.ai_provider {
            1 => AiProvider::StableDiffusionWebUi {
                endpoint: self.ai_endpoint.trim().to_owned(),
            },
            2 => AiProvider::CloudOpenAiCompatible {
                endpoint: self.ai_endpoint.trim().to_owned(),
                api_key: self.ai_api_key.clone(),
                model: if self.ai_model.trim().is_empty() {
                    "gpt-image-1".to_owned()
                } else {
                    self.ai_model.trim().to_owned()
                },
            },
            _ => AiProvider::ComfyUi {
                endpoint: self.ai_endpoint.trim().to_owned(),
            },
        }
    }

    pub fn update(&mut self, msg: StickersMsg, studio: &mut Studio) {
        match msg {
            StickersMsg::InitPage => {
                if !self.hardware_checked {
                    self.hardware = ai::detect_hardware();
                    self.hardware_checked = true;
                }
                if !self.remote_fetched {
                    self.remote_fetched = true;
                    self.start_remote_manifest_sync();
                }
                self.queue_missing_remote_thumbs();
                self.cards_dirty.set(true);
            }
            StickersMsg::RefreshRemote => {
                self.start_remote_manifest_sync();
            }
            StickersMsg::RemoteManifestLoaded(res) => {
                match res {
                    Ok(manifest) => {
                        let count = manifest.stickers.len();
                        self.remote.set_manifest(manifest);
                        self.remote_error = false;
                        self.remote_status = if count > 0 {
                            format!("{count} character stickers synced")
                        } else {
                            String::new()
                        };
                        self.queue_missing_remote_thumbs();
                        self.cards_dirty.set(true);
                    }
                    Err(err) => {
                        // Only surface error if we have no cached remote stickers at all
                        if self.remote.manifest.stickers.is_empty() {
                            self.remote_error = true;
                            self.remote_status = format!("Character pack offline: {err}");
                        }
                    }
                }
            }
            StickersMsg::RemoteThumbLoaded(id, res) => {
                self.in_flight_thumbs.remove(&id);
                if res.is_ok() {
                    self.thumb_cache.borrow_mut().remove(&id);
                    self.cards_dirty.set(true);
                }
            }
            StickersMsg::RemoteAssetReady {
                id,
                lane,
                start_sec,
                result,
            } => {
                self.in_flight_assets.remove(&id);
                match result {
                    Ok((path, _used_webp)) => {
                        if let Some(r) = self.remote.get(&id).cloned() {
                            self.library.mark_used(&id);
                            self.remote_error = false;
                            self.remote_status = format!("Ready: {}", r.sticker_name);
                            self.place_file_sticker_at(
                                &path,
                                &r.sticker_name,
                                &r.category,
                                true,
                                Some(r.duration.max(0.5)),
                                lane,
                                start_sec,
                                studio,
                                None,
                            );
                            self.cards_dirty.set(true);
                        }
                    }
                    Err(err) => {
                        self.remote_error = true;
                        self.remote_status = format!("Download failed: {err}");
                        studio.notify(&self.remote_status, true);
                    }
                }
            }
            StickersMsg::HoverChanged(id) => {
                if id.is_empty() {
                    self.hover_id.clear();
                    self.hover_frames = ModelRc::default();
                    return;
                }
                self.hover_id = id.clone();
                if let Some(frames) = self.hover_cache.borrow().get(&id) {
                    let imgs: Vec<slint::Image> = frames
                        .iter()
                        .map(|(w, h, rgba)| {
                            let px = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                                rgba,
                                (*w).max(1),
                                (*h).max(1),
                            );
                            slint::Image::from_rgba8(px)
                        })
                        .collect();
                    self.hover_frames = ModelRc::new(VecModel::from(imgs));
                    return;
                }
                self.hover_frames = ModelRc::default();
                if self.hover_in_flight.contains(&id) {
                    return;
                }
                let path_opt = self.remote.cached_animated_path(&id).or_else(|| {
                    self.library
                        .index
                        .custom
                        .iter()
                        .find(|c| c.id == id && c.animated)
                        .map(|c| PathBuf::from(&c.file))
                });
                if let Some(path) = path_opt {
                    self.hover_in_flight.insert(id.clone());
                    let id_clone = id;
                    spawn_long_in_project(
                        move || {
                            concat_stickers::remote::extract_hover_preview_frames(
                                &path, 8, THUMB_PX,
                            )
                        },
                        move |studio, _, _, res| {
                            studio.handle(crate::panes::Msg::Stickers(
                                StickersMsg::HoverFramesReady(id_clone, res),
                            ));
                        },
                    );
                }
            }
            StickersMsg::HoverFramesReady(id, res) => {
                self.hover_in_flight.remove(&id);
                if let Ok(frames) = res {
                    if self.hover_cache.borrow().len() > 24 {
                        self.hover_cache.borrow_mut().clear();
                    }
                    self.hover_cache.borrow_mut().insert(id.clone(), frames.clone());
                    if self.hover_id == id {
                        let imgs: Vec<slint::Image> = frames
                            .into_iter()
                            .map(|(w, h, rgba)| {
                                let px = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                                    &rgba,
                                    w.max(1),
                                    h.max(1),
                                );
                                slint::Image::from_rgba8(px)
                            })
                            .collect();
                        self.hover_frames = ModelRc::new(VecModel::from(imgs));
                    }
                }
            }
            StickersMsg::ViewTabChanged(tab) => {
                self.view_tab = tab.clamp(0, 5);
                self.cards_dirty.set(true);
            }
            StickersMsg::QueryChanged(q) => {
                self.query = q;
                self.queue_missing_remote_thumbs();
                self.cards_dirty.set(true);
            }
            StickersMsg::CategoryChanged(i) => {
                self.category_index = i;
                // Avoid empty intersections when user switches directly to Trending / Recent / Favorites / Custom categories.
                if let Some(cat) = self.selected_category_name() {
                    if matches!(
                        cat,
                        "Favorites" | "Recently Used" | "Custom Imported Stickers" | "Recently Added"
                    ) || (cat == "Trending" && self.filter_mode >= 4)
                    {
                        self.filter_mode = 0;
                    }
                }
                self.queue_missing_remote_thumbs();
                self.cards_dirty.set(true);
            }
            StickersMsg::FilterChanged(m) => {
                self.filter_mode = m;
                if matches!(m, 3 | 4 | 5 | 6 | 7) && self.category_index != 0 {
                    if let Some(cat) = self.selected_category_name() {
                        if matches!(
                            cat,
                            "Favorites" | "Recently Used" | "Custom Imported Stickers" | "Recently Added"
                        ) {
                            self.category_index = 0;
                        }
                    }
                }
                self.queue_missing_remote_thumbs();
                self.cards_dirty.set(true);
            }
            StickersMsg::ThumbSizeChanged(s) => self.thumb_size = s.min(2),
            StickersMsg::PlaceSticker(id) => {
                self.place_sticker_by_id(&id, studio, None);
                self.cards_dirty.set(true);
            }
            StickersMsg::PlaceStickerAt {
                id,
                lane,
                start_sec,
            } => {
                self.place_sticker_on_lane(&id, lane, start_sec, studio);
                self.cards_dirty.set(true);
            }
            StickersMsg::ToggleFavorite(id) => {
                self.library.toggle_favorite(&id);
                self.cards_dirty.set(true);
            }
            StickersMsg::OpenInAnimator(id) => {
                if let Some(c) = catalog::find(&id) {
                    self.anim_source_id = c.id.clone();
                    self.anim_source_name = c.name.clone();
                } else if let Some(c) = self.library.index.custom.iter().find(|c| c.id == id) {
                    self.anim_source_id = c.id.clone();
                    self.anim_source_name = c.name.clone();
                }
                self.view_tab = 2;
                self.render_anim_preview();
            }
            StickersMsg::ExportSticker(id) => self.export_individual_sticker(&id, studio),
            StickersMsg::DeleteCustom(id) => {
                if let Err(e) = self.library.delete_custom(&id) {
                    studio.notify(&e, true);
                } else {
                    self.thumb_cache.borrow_mut().remove(&id);
                    self.cards_dirty.set(true);
                    studio.notify("Removed custom sticker", false);
                }
            }
            StickersMsg::AddToPack(id) => {
                if let Some(pack) = self.library.index.packs.first() {
                    let pid = pack.id.clone();
                    let pname = pack.name.clone();
                    self.library.add_to_pack(&pid, &id);
                    studio.notify(&format!("Added to pack `{pname}`"), false);
                } else {
                    let pack = self.library.create_pack("My Sticker Pack");
                    self.library.add_to_pack(&pack.id, &id);
                    studio.notify("Created `My Sticker Pack` and added sticker", false);
                }
            }
            StickersMsg::CreatePack(name) => {
                if !name.trim().is_empty() {
                    let p = self.library.create_pack(&name);
                    self.pack_name_draft.clear();
                    studio.notify(&format!("Created pack `{}`", p.name), false);
                }
            }
            StickersMsg::RenamePack(pid, name) => self.library.rename_pack(&pid, &name),
            StickersMsg::ImportPack => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Concat Sticker Pack", &["json", "concatpack"])
                    .pick_file()
                {
                    match self.library.import_pack(&path) {
                        Ok(p) => studio.notify(&format!("Imported pack `{}`", p.name), false),
                        Err(e) => studio.notify(&e, true),
                    }
                }
            }
            StickersMsg::ExportPack(pid) => {
                if let Some(dest) = rfd::FileDialog::new()
                    .set_file_name("sticker-pack.concatpack.json")
                    .add_filter("Concat Sticker Pack", &["json"])
                    .save_file()
                {
                    match self.library.export_pack(&pid, &dest) {
                        Ok(()) => studio.notify("Exported sticker pack", false),
                        Err(e) => studio.notify(&e, true),
                    }
                }
            }
            StickersMsg::AiProviderChanged(i) => {
                self.ai_provider = i.min(2);
                self.ai_endpoint = match self.ai_provider {
                    1 => "http://127.0.0.1:7860".to_owned(),
                    2 => "https://api.openai.com/v1".to_owned(),
                    _ => "http://127.0.0.1:8188".to_owned(),
                };
                self.ai_probe_status.clear();
            }
            StickersMsg::AiEndpointEdited(s) => self.ai_endpoint = s,
            StickersMsg::AiApiKeyEdited(s) => self.ai_api_key = s,
            StickersMsg::AiModelEdited(s) => self.ai_model = s,
            StickersMsg::AiStyleChanged(i) => self.ai_style = i.min(AiStyle::ALL.len() - 1),
            StickersMsg::AiPromptEdited(s) => self.ai_prompt = s,
            StickersMsg::AiNegativeEdited(s) => self.ai_negative = s,
            StickersMsg::AiTransparentChanged(b) => self.ai_transparent = b,
            StickersMsg::AiShadowChanged(b) => self.ai_shadow = b,
            StickersMsg::AiGlowChanged(b) => self.ai_glow = b,
            StickersMsg::AiResolutionChanged(r) => self.ai_resolution = r.min(2),
            StickersMsg::AiVariationsChanged(v) => self.ai_variations = v.clamp(1, 4),
            StickersMsg::AiSeedEdited(s) => self.ai_seed = s,
            StickersMsg::AiProbe => {
                if !self.hardware_checked {
                    self.hardware = ai::detect_hardware();
                    self.hardware_checked = true;
                }
                let prov = self.current_provider();
                self.ai_probe_status = "Checking AI backend…".to_owned();
                spawn_long_in_project(
                    move || ai::probe_provider(&prov),
                    |studio, _, _, status| {
                        studio.handle(crate::panes::Msg::Stickers(StickersMsg::AiProbeDone(status)));
                    },
                );
            }
            StickersMsg::AiProbeDone(status) => {
                self.ai_probe_ok = status.reachable;
                self.ai_probe_status = status.detail;
            }
            StickersMsg::AiBrowseReference => {
                let picked = rfd::FileDialog::new()
                    .add_filter("Images", &["png", "jpg", "jpeg", "webp"])
                    .pick_file();
                self.ai_ref_path = picked;
            }
            StickersMsg::AiReferencePicked(p) => self.ai_ref_path = p,
            StickersMsg::AiClearReference => self.ai_ref_path = None,
            StickersMsg::AiGenerate => self.start_ai_generation(studio),
            StickersMsg::AiCancel => {
                if let Some(c) = &self.ai_cancel {
                    c.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                self.ai_busy = false;
                self.ai_status = "Cancelling generation…".to_owned();
            }
            StickersMsg::AiProgress(p, text) => {
                self.ai_progress = p.clamp(0.0, 1.0);
                self.ai_status = text;
            }
            StickersMsg::AiFinished(res) => {
                self.ai_busy = false;
                self.ai_cancel = None;
                match res {
                    Ok(outputs) => {
                        self.ai_progress = 1.0;
                        self.ai_status = format!("Generated {} sticker variation(s).", outputs.len());
                        self.ai_results.clear();
                        let style = AiStyle::ALL
                            .get(self.ai_style)
                            .copied()
                            .unwrap_or(AiStyle::ThreeDCartoon);
                        for (idx, out) in outputs.into_iter().enumerate() {
                            if let Ok(dyn_img) = image::load_from_memory(&out.png_bytes) {
                                let thumb = dyn_img
                                    .thumbnail(96, 96)
                                    .to_rgba8();
                                let (w, h) = thumb.dimensions();
                                self.ai_results.push(CachedAiResult {
                                    id: format!("ai.gen.{}.{}", now_unix(), idx),
                                    name: format!("AI · {}", self.ai_prompt.trim()),
                                    png_bytes: out.png_bytes,
                                    rgba: thumb.into_raw(),
                                    width: w,
                                    height: h,
                                    prompt: self.ai_prompt.clone(),
                                    style: style.label().to_owned(),
                                    provider: out.provider_label,
                                });
                            }
                        }
                    }
                    Err(e) => {
                        self.ai_status = e.clone();
                        studio.notify(&e, true);
                    }
                }
            }
            StickersMsg::AiSaveResult(id) => {
                if let Some(res) = self.ai_results.iter().find(|r| r.id == id).cloned() {
                    let custom = CustomSticker {
                        id: res.id.clone(),
                        name: res.name.clone(),
                        category: "AI Stickers".to_owned(),
                        tags: vec!["ai".to_owned(), res.style.to_lowercase()],
                        file: format!("{}.png", res.id),
                        format: "png".to_owned(),
                        animated: false,
                        width: res.width,
                        height: res.height,
                        duration: 3.0,
                        author: "AI Generator".to_owned(),
                        license: "User Generated".to_owned(),
                        source: res.provider.clone(),
                        ai_prompt: Some(res.prompt),
                        ai_style: Some(res.style),
                        ai_provider: Some(res.provider),
                        default_enter: Some("pop".to_owned()),
                        default_loop: None,
                        default_exit: Some("fade".to_owned()),
                        added_unix: now_unix(),
                    };
                    match self.library.add_custom_sticker(custom, &res.png_bytes) {
                        Ok(_) => {
                            self.cards_dirty.set(true);
                            studio.notify("Saved AI sticker to My Stickers", false);
                        }
                        Err(e) => studio.notify(&e, true),
                    }
                }
            }
            StickersMsg::AnimPresetChanged(i) => self.anim_preset = i.min(ProceduralPreset::ALL.len() - 1),
            StickersMsg::AnimDurationChanged(d) => self.anim_duration = d.clamp(0.4, 5.0),
            StickersMsg::AnimIntensityChanged(v) => self.anim_intensity = v.clamp(0.2, 2.5),
            StickersMsg::AnimFpsChanged(i) => self.anim_fps = i.min(3),
            StickersMsg::AnimPlaybackChanged(i) => self.anim_playback = i.min(2),
            StickersMsg::AnimExportFmtChanged(i) => self.anim_export_fmt = i.min(5),
            StickersMsg::AnimRenderPreview => self.render_anim_preview(),
            StickersMsg::AnimSaveCustom => self.run_procedural_export(None, true, studio),
            StickersMsg::AnimAddTimeline => self.run_procedural_export(None, false, studio),
            StickersMsg::AnimExportFile => {
                let fmt = selected_export_format(self.anim_export_fmt);
                let default_name = format!("animated-sticker.{}", fmt.extension());
                if let Some(dest) = rfd::FileDialog::new().set_file_name(&default_name).save_file() {
                    self.run_procedural_export(Some(dest), false, studio);
                }
            }
            StickersMsg::AnimRendered(res) => {
                self.anim_busy = false;
                match res {
                    Ok((path, dur, save_to_lib, add_to_tl)) => {
                        self.anim_status = format!(
                            "Rendered {}",
                            path.file_name().and_then(|n| n.to_str()).unwrap_or("sticker")
                        );
                        if save_to_lib {
                            let bytes = std::fs::read(&path).unwrap_or_default();
                            let id = format!("stk.proc.{}", now_unix());
                            let entry = CustomSticker {
                                id: id.clone(),
                                name: format!("{} (Animated)", self.anim_source_name),
                                category: "Animated Stickers".to_owned(),
                                tags: vec!["procedural".to_owned(), "animated".to_owned()],
                                file: path
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("anim.webp")
                                    .to_owned(),
                                format: path
                                    .extension()
                                    .and_then(|e| e.to_str())
                                    .unwrap_or("webp")
                                    .to_owned(),
                                animated: true,
                                width: 320,
                                height: 320,
                                duration: dur,
                                author: "Concat Studio".to_owned(),
                                license: "User Created".to_owned(),
                                source: "Procedural Animator".to_owned(),
                                ai_prompt: None,
                                ai_style: None,
                                ai_provider: None,
                                default_enter: None,
                                default_loop: None,
                                default_exit: None,
                                added_unix: now_unix(),
                            };
                            let _ = self.library.add_custom_sticker(entry, &bytes);
                            self.cards_dirty.set(true);
                        }
                        if add_to_tl {
                            self.place_file_sticker(
                                &path,
                                &format!("{} (Animated)", self.anim_source_name),
                                true,
                                Some(dur),
                                studio,
                                None,
                            );
                        } else {
                            studio.notify(&self.anim_status, false);
                        }
                    }
                    Err(e) => {
                        self.anim_status = e.clone();
                        studio.notify(&e, true);
                    }
                }
            }
            StickersMsg::MakerTextChanged(t) => self.maker_text = t,
            StickersMsg::MakerBgChanged(c) => self.maker_bg_hex = c,
            StickersMsg::MakerFgChanged(c) => self.maker_fg_hex = c,
            StickersMsg::MakerAccentChanged(c) => self.maker_accent_hex = c,
            StickersMsg::MakerFontChanged(f) => self.maker_font = f,
            StickersMsg::MakerCutoutChanged(b) => self.maker_cutout = b,
            StickersMsg::MakerImportFile => {
                if let Some(files) = rfd::FileDialog::new()
                    .add_filter(
                        "Sticker Assets",
                        &["png", "jpg", "jpeg", "webp", "gif", "svg", "apng", "json", "mov", "webm"],
                    )
                    .pick_files()
                {
                    self.import_custom_files(&files, studio);
                    self.cards_dirty.set(true);
                }
            }
            StickersMsg::MakerFilesPicked(files) => {
                self.import_custom_files(&files, studio);
                self.cards_dirty.set(true);
            }
            StickersMsg::MakerCaptureFrame => {
                self.capture_timeline_frame_as_sticker(studio);
                self.cards_dirty.set(true);
            }
            StickersMsg::MakerCaptureScreen => {
                self.capture_screen_as_sticker(studio);
                self.cards_dirty.set(true);
            }
            StickersMsg::MakerCaptureWebcam => {
                self.capture_webcam_as_sticker(studio);
                self.cards_dirty.set(true);
            }
            StickersMsg::MakerSaveTextSticker => {
                let _ = self.save_text_sticker(false, studio);
                self.cards_dirty.set(true);
            }
            StickersMsg::MakerAddTextTimeline => {
                if let Some(id) = self.save_text_sticker(true, studio) {
                    self.place_sticker_by_id(&id, studio, None);
                }
                self.cards_dirty.set(true);
            }
            StickersMsg::SuggestionsAnalyze => self.analyze_project_for_suggestions(studio),
            StickersMsg::SuggestionApprove(id) => self.approve_suggestion(&id, studio),
            StickersMsg::SuggestionReject(id) => {
                if let Some(s) = self.suggestions.iter_mut().find(|s| s.id == id) {
                    s.status = SuggestionStatus::Rejected;
                }
            }
            StickersMsg::SuggestionJump(sec) => {
                studio.seek(sec.max(0.0));
            }
            StickersMsg::SuggestionsApproveAll => {
                let ids: Vec<String> = self
                    .suggestions
                    .iter()
                    .filter(|s| s.status == SuggestionStatus::Pending)
                    .map(|s| s.id.clone())
                    .collect();
                for id in ids {
                    self.approve_suggestion(&id, studio);
                }
            }
        }
    }

    fn selected_category_name(&self) -> Option<&'static str> {
        let idx = self.category_index.checked_sub(1)?;
        if let Some(cat) = catalog::CATEGORIES.get(idx).copied() {
            return Some(cat);
        }
        CHARACTER_CATEGORIES
            .get(idx - catalog::CATEGORIES.len())
            .copied()
    }

    /// Summary `(name, duration_sec)` for timeline drag-and-drop ghost preview.
    pub fn sticker_summary(&self, id: &str) -> Option<(String, f64)> {
        if let Some(r) = self.remote.get(id) {
            return Some((r.sticker_name.clone(), r.duration.max(0.5)));
        }
        if let Some(s) = catalog::find(id) {
            return Some((s.name.clone(), s.default_duration.max(0.5)));
        }
        if let Some(c) = self.library.index.custom.iter().find(|c| c.id == id) {
            return Some((c.name.clone(), c.duration.max(0.5)));
        }
        None
    }

    fn start_remote_manifest_sync(&mut self) {
        let mut store = self.remote.clone();
        self.remote_error = false;
        if store.manifest.stickers.is_empty() {
            self.remote_status = "Syncing character sticker manifest…".to_owned();
        }
        spawn_long_in_project(
            move || -> Result<RemoteStickerManifest, String> {
                store.fetch_remote_manifest()?;
                Ok(store.manifest)
            },
            |studio, _, _, res| {
                studio.handle(crate::panes::Msg::Stickers(
                    StickersMsg::RemoteManifestLoaded(res),
                ));
            },
        );
    }

    fn queue_missing_remote_thumbs(&mut self) {
        let q = self.query.trim().to_ascii_lowercase();
        let cat = self.selected_category_name();
        let mut to_fetch: Vec<String> = Vec::new();
        for r in &self.remote.manifest.stickers {
            if to_fetch.len() >= 24 {
                break;
            }
            if let Some(c) = cat
                && !self.remote_matches_category(r, c)
            {
                continue;
            }
            if !q.is_empty() && !remote_matches_query(r, &q) {
                continue;
            }
            if self.thumb_cache.borrow().contains_key(&r.id)
                || self.remote.cached_thumbnail_path(&r.id).is_some()
                || self.in_flight_thumbs.contains(&r.id)
            {
                continue;
            }
            to_fetch.push(r.id.clone());
        }
        for id in to_fetch {
            self.in_flight_thumbs.insert(id.clone());
            let store = self.remote.clone();
            let id_for_cb = id.clone();
            spawn_long_in_project(
                move || store.ensure_thumbnail(&id),
                move |studio, _, _, res| {
                    studio.handle(crate::panes::Msg::Stickers(
                        StickersMsg::RemoteThumbLoaded(id_for_cb, res),
                    ));
                },
            );
        }
    }

    fn remote_matches_category(&self, r: &concat_stickers::remote::RemoteSticker, cat: &str) -> bool {
        match cat {
            "Recently Added" | "Animated Stickers" => true,
            "Trending" => r.trending,
            "Favorites" => self.library.is_favorite(&r.id),
            "Recently Used" => self.library.index.recent.iter().any(|x| x == &r.id),
            "Memes and Reactions" => {
                r.category == "Viral Meme Characters" || r.category == "Reactions"
            }
            other => r.category == other,
        }
    }

    fn filtered_cards(&self) -> Vec<StickerCardData> {
        let cat = self.selected_category_name();
        let mut ids: Vec<String> = Vec::new();
        let mut seen = HashSet::new();

        // Include remote / Cloudflare / character stickers matching the active category
        for r in &self.remote.manifest.stickers {
            let cat_ok = match cat {
                Some(c) => self.remote_matches_category(r, c),
                None => true,
            };
            if cat_ok && seen.insert(r.id.clone()) {
                ids.push(r.id.clone());
            }
        }

        let catalog_ids = if let Some(c) = cat {
            self.library.ids_for_category(c)
        } else {
            let mut all_ids: Vec<String> = self
                .library
                .index
                .custom
                .iter()
                .map(|c| c.id.clone())
                .collect();
            all_ids.extend(catalog::all().iter().map(|s| s.id.clone()));
            all_ids
        };
        for id in catalog_ids {
            if seen.insert(id.clone()) {
                ids.push(id);
            }
        }

        let q = self.query.trim().to_ascii_lowercase();
        ids.retain(|id| {
            if let Some(r) = self.remote.get(id) {
                let mode_ok = match self.filter_mode {
                    1 => true,
                    2 => false,
                    3 => r.trending,
                    4 => self.library.is_favorite(id),
                    5 => self.library.index.recent.iter().any(|x| x == id),
                    6 => false,
                    7 => true,
                    _ => true,
                };
                if !mode_ok {
                    return false;
                }
                return q.is_empty() || remote_matches_query(r, &q);
            }

            let (name, tags, animated, trending, custom) = if let Some(s) = catalog::find(id) {
                (&s.name, &s.tags, s.animated, s.trending, false)
            } else if let Some(c) = self.library.index.custom.iter().find(|c| &c.id == id) {
                (&c.name, &c.tags, c.animated, false, true)
            } else {
                return false;
            };
            let mode_ok = match self.filter_mode {
                1 => animated,
                2 => !animated,
                3 => trending,
                4 => self.library.is_favorite(id),
                5 => self.library.index.recent.iter().any(|r| r == id),
                6 => custom,
                7 => custom,
                _ => true,
            };
            if !mode_ok {
                return false;
            }
            if q.is_empty() {
                return true;
            }
            name.to_ascii_lowercase().contains(&q)
                || tags.iter().any(|t| t.to_ascii_lowercase().contains(&q))
        });

        let limited: Vec<String> = ids.into_iter().take(MAX_GRID_RESULTS).collect();
        let mut cards = Vec::with_capacity(limited.len());
        for id in limited {
            let (w, h, rgba) = self.ensure_thumb(&id);
            let px = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&rgba, w.max(1), h.max(1));
            if let Some(r) = self.remote.get(&id) {
                cards.push(StickerCardData {
                    id: r.id.clone().into(),
                    name: r.sticker_name.clone().into(),
                    category: r.category.clone().into(),
                    animated: true,
                    trending: r.trending,
                    favorite: self.library.is_favorite(&id),
                    custom: false,
                    has_sfx: false,
                    editable_text: String::new().into(),
                    preview: slint::Image::from_rgba8(px),
                });
            } else if let Some(s) = catalog::find(&id) {
                cards.push(StickerCardData {
                    id: s.id.clone().into(),
                    name: s.name.clone().into(),
                    category: s.category.clone().into(),
                    animated: s.animated,
                    trending: s.trending,
                    favorite: self.library.is_favorite(&id),
                    custom: false,
                    has_sfx: s.optional_sfx.is_some(),
                    editable_text: s.editable_text.clone().unwrap_or_default().into(),
                    preview: slint::Image::from_rgba8(px),
                });
            } else if let Some(c) = self.library.index.custom.iter().find(|c| c.id == id) {
                cards.push(StickerCardData {
                    id: c.id.clone().into(),
                    name: c.name.clone().into(),
                    category: c.category.clone().into(),
                    animated: c.animated,
                    trending: false,
                    favorite: self.library.is_favorite(&id),
                    custom: true,
                    has_sfx: false,
                    editable_text: String::new().into(),
                    preview: slint::Image::from_rgba8(px),
                });
            }
        }
        cards
    }

    fn ensure_thumb(&self, id: &str) -> (u32, u32, Vec<u8>) {
        if let Some(cached) = self.thumb_cache.borrow().get(id) {
            return cached.clone();
        }
        let rgba = if let Some(thumb_path) = self.remote.cached_thumbnail_path(id) {
            load_custom_thumb_rgba(&thumb_path, "png", THUMB_PX)
        } else if let Some(item) = catalog::find(id) {
            concat_stickers::library::rasterize_svg_to_rgba(&item.svg, THUMB_PX, THUMB_PX)
                .unwrap_or_else(|_| vec![0u8; (THUMB_PX * THUMB_PX * 4) as usize])
        } else if let Some(custom) = self.library.index.custom.iter().find(|c| c.id == id) {
            load_custom_thumb_rgba(Path::new(&custom.file), &custom.format, THUMB_PX)
        } else {
            // Remote thumbnail still downloading lazily; return transparent placeholder without caching
            return (THUMB_PX, THUMB_PX, vec![0u8; (THUMB_PX * THUMB_PX * 4) as usize]);
        };
        let mut cache = self.thumb_cache.borrow_mut();
        if cache.len() > 240 {
            cache.clear();
        }
        let val = (THUMB_PX, THUMB_PX, rgba);
        cache.insert(id.to_owned(), val.clone());
        val
    }

    pub fn publish(&self, app: &crate::ui::App) {
        let ui = app.global::<crate::ui::Stickers>();
        ui.set_view_tab(self.view_tab);
        ui.set_category_index(self.category_index as i32);
        ui.set_filter_mode(self.filter_mode as i32);
        ui.set_thumb_size(self.thumb_size as i32);
        ui.set_hover_id(self.hover_id.as_str().into());
        ui.set_hover_frames(self.hover_frames.clone());
        ui.set_remote_status(self.remote_status.as_str().into());
        ui.set_remote_error(self.remote_error);
        if self.cards_dirty.replace(false) {
            let cards = self.filtered_cards();
            ui.set_total_matches(cards.len() as i32);
            ui.set_cards(ModelRc::new(VecModel::from(cards)));
        }
        let packs: Vec<StickerPackData> = self
            .library
            .index
            .packs
            .iter()
            .map(|p| StickerPackData {
                id: p.id.clone().into(),
                name: p.name.clone().into(),
                count: p.sticker_ids.len() as i32,
            })
            .collect();
        ui.set_packs(ModelRc::new(VecModel::from(packs)));
        ui.set_hardware_summary(self.hardware.recommended_mode_summary.as_str().into());
        ui.set_ai_provider(self.ai_provider as i32);
        ui.set_ai_endpoint(self.ai_endpoint.as_str().into());
        ui.set_ai_probe_status(self.ai_probe_status.as_str().into());
        ui.set_ai_probe_ok(self.ai_probe_ok);
        ui.set_ai_busy(self.ai_busy);
        ui.set_ai_progress(self.ai_progress);
        ui.set_ai_status(self.ai_status.as_str().into());
        ui.set_ai_ref_path(
            self.ai_ref_path
                .as_ref()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .into(),
        );
        let ai_cards: Vec<StickerCardData> = self
            .ai_results
            .iter()
            .map(|r| {
                let px = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                    &r.rgba,
                    r.width.max(1),
                    r.height.max(1),
                );
                StickerCardData {
                    id: r.id.clone().into(),
                    name: r.name.clone().into(),
                    category: "AI Stickers".into(),
                    animated: false,
                    trending: false,
                    favorite: false,
                    custom: true,
                    has_sfx: false,
                    editable_text: String::new().into(),
                    preview: slint::Image::from_rgba8(px),
                }
            })
            .collect();
        ui.set_ai_results(ModelRc::new(VecModel::from(ai_cards)));
        ui.set_anim_source_id(self.anim_source_id.as_str().into());
        ui.set_anim_source_name(self.anim_source_name.as_str().into());
        ui.set_anim_busy(self.anim_busy);
        ui.set_anim_status(self.anim_status.as_str().into());
        ui.set_anim_frames(self.anim_frames.clone());
        ui.set_preview_seconds(self.preview_seconds);
        ui.set_maker_status(self.maker_status.as_str().into());
        ui.set_suggestions_status(self.suggestions_status.as_str().into());
        let sugs: Vec<StickerSuggestionData> = self
            .suggestions
            .iter()
            .map(|s| StickerSuggestionData {
                id: s.id.clone().into(),
                sticker_id: s.sticker_id.clone().into(),
                sticker_name: s.sticker_name.clone().into(),
                time_label: format!("{:.1}s", s.start_sec).into(),
                start_sec: s.start_sec as f32,
                reason: s.reason.clone().into(),
                trigger: format!("{:?}", s.trigger).into(),
                status: match s.status {
                    SuggestionStatus::Pending => 0,
                    SuggestionStatus::Approved => 1,
                    SuggestionStatus::Rejected => 2,
                },
            })
            .collect();
        ui.set_suggestions(ModelRc::new(VecModel::from(sugs)));
    }

    pub fn place_sticker_on_lane(
        &mut self,
        id: &str,
        lane: Option<LaneId>,
        start_sec: f64,
        studio: &mut Studio,
    ) {
        if let Some(r) = self.remote.get(id).cloned() {
            self.place_remote_sticker(&r, lane, Some(start_sec), studio, None);
            return;
        }
        if let Some(item) = catalog::find(id) {
            self.place_catalog_sticker(item, lane, Some(start_sec), studio, None);
            return;
        }
        if let Some(custom) = self.library.index.custom.iter().find(|c| c.id == id).cloned() {
            self.library.mark_used(id);
            let path = PathBuf::from(&custom.file);
            self.place_file_sticker_at(
                &path,
                &custom.name,
                &custom.category,
                custom.animated,
                custom.animated.then_some(custom.duration.max(0.5)),
                lane,
                Some(start_sec),
                studio,
                None,
            );
        }
    }

    pub fn place_sticker_by_id(&mut self, id: &str, studio: &mut Studio, at_override: Option<(f64, f32, f32)>) {
        // Check remote Cloudflare / local character sticker manifest first
        if let Some(r) = self.remote.get(id).cloned() {
            self.place_remote_sticker(&r, None, at_override.map(|a| a.0), studio, at_override);
            return;
        }

        // Check AI result cache first (direct add without saving)
        if let Some(ai_res) = self.ai_results.iter().find(|r| r.id == id).cloned() {
            let folder = studio
                .session
                .as_ref()
                .map(|s| PathBuf::from(s.path()).join("stickers"))
                .unwrap_or_else(|| self.library.dir.join("assets"));
            let _ = std::fs::create_dir_all(&folder);
            let file = folder.join(format!("{}.png", ai_res.id));
            if std::fs::write(&file, &ai_res.png_bytes).is_ok() {
                self.place_file_sticker(&file, &ai_res.name, false, None, studio, at_override);
            }
            return;
        }

        if let Some(item) = catalog::find(id) {
            self.place_catalog_sticker(item, None, at_override.map(|a| a.0), studio, at_override);
            return;
        }

        if let Some(custom) = self.library.index.custom.iter().find(|c| c.id == id).cloned() {
            self.library.mark_used(id);
            let path = PathBuf::from(&custom.file);
            self.place_file_sticker(
                &path,
                &custom.name,
                custom.animated,
                custom.animated.then_some(custom.duration.max(0.5)),
                studio,
                at_override,
            );
        }
    }

    fn place_remote_sticker(
        &mut self,
        r: &concat_stickers::remote::RemoteSticker,
        lane: Option<LaneId>,
        start_sec_override: Option<f64>,
        studio: &mut Studio,
        at_override: Option<(f64, f32, f32)>,
    ) {
        if self.in_flight_assets.contains(&r.id) {
            studio.notify(&format!("Downloading `{}`…", r.sticker_name), false);
            return;
        }
        // Fast path when local or already cached
        if self.remote.cached_animated_path(&r.id).is_some()
            && let Ok((path, _)) = self.remote.ensure_timeline_asset(&r.id)
        {
            self.library.mark_used(&r.id);
            self.place_file_sticker_at(
                &path,
                &r.sticker_name,
                &r.category,
                true,
                Some(r.duration.max(0.5)),
                lane,
                start_sec_override,
                studio,
                at_override,
            );
            return;
        }
        self.in_flight_assets.insert(r.id.clone());
        self.remote_error = false;
        self.remote_status = format!("Downloading `{}`…", r.sticker_name);
        let store = self.remote.clone();
        let id = r.id.clone();
        let start_sec = start_sec_override.or_else(|| at_override.map(|a| a.0));
        spawn_long_in_project(
            move || store.ensure_timeline_asset(&id),
            {
                let id = r.id.clone();
                move |studio, _, _, result| {
                    studio.handle(crate::panes::Msg::Stickers(
                        StickersMsg::RemoteAssetReady {
                            id,
                            lane,
                            start_sec,
                            result,
                        },
                    ));
                }
            },
        );
    }

    fn place_catalog_sticker(
        &mut self,
        item: &catalog::StickerItem,
        lane: Option<LaneId>,
        start_sec_override: Option<f64>,
        studio: &mut Studio,
        at_override: Option<(f64, f32, f32)>,
    ) {
        {
            self.library.mark_used(&item.id);
            let folder = studio
                .session
                .as_ref()
                .map(|s| PathBuf::from(s.path()).join("stickers"))
                .unwrap_or_else(|| self.library.dir.join("assets"));
            let _ = std::fs::create_dir_all(&folder);
            let dest = folder.join(format!("{}.svg", item.id.replace('.', "_")));
            if std::fs::write(&dest, &item.svg).is_err() {
                studio.notify("Could not write sticker SVG asset", true);
                return;
            }
            let summary = match media::probe(&dest.to_string_lossy()) {
                Ok(s) => s,
                Err(e) => {
                    studio.notify(&e, true);
                    return;
                }
            };
            let media_id = ensure_media_added(studio, summary);
            let Some(media_id) = media_id else { return };
            let start_sec = start_sec_override
                .or_else(|| at_override.map(|a| a.0))
                .unwrap_or_else(|| f64::from(studio.playhead));
            let created = match lane {
                Some(lane) => studio.apply(DocCommand::AddClip {
                    media: media_id,
                    lane,
                    start: doc_view::tick(start_sec),
                    ripple: true,
                }),
                None => studio.apply(DocCommand::AddClipAtFirstFree {
                    media: media_id,
                    start: doc_view::tick(start_sec),
                }),
            };
            if let Some(cid) = created.and_then(|i| i.typed()) {
                let mut motion = Motion::default();
                if let Some(e) = &item.default_enter {
                    motion.enter = Some(Move {
                        name: e.clone(),
                        len: doc_view::len(0.35),
                    });
                }
                if let Some(l) = &item.default_loop {
                    motion.repeat = Some(Loop {
                        name: l.clone(),
                        lap: doc_view::len(1.2),
                        amount: 1.0,
                    });
                }
                if let Some(x) = &item.default_exit {
                    motion.exit = Some(Move {
                        name: x.clone(),
                        len: doc_view::len(0.3),
                    });
                }
                let meta = StickerMeta {
                    sticker_id: item.id.clone(),
                    category: item.category.clone(),
                    editable_text: item.editable_text.clone(),
                    primary_color: item.primary_color.clone(),
                    accent_color: item.accent_color.clone(),
                    font_family: item.font_family.clone(),
                    optional_sfx: item.optional_sfx.clone(),
                    ..StickerMeta::default()
                };
                let (ox, oy) = at_override.map(|a| (f64::from(a.1 - 0.5), f64::from(a.2 - 0.5))).unwrap_or((0.0, 0.0));
                studio.apply(DocCommand::SetClipTransform {
                    item: cid,
                    offset_x: Some(ox),
                    offset_y: Some(oy),
                    rotation: None,
                    scale: Some(0.38),
                    stretch_x: None,
                    stretch_y: None,
                });
                studio.apply(DocCommand::UpdateClip {
                    item: cid,
                    patch: ItemPatch {
                        name: Some(item.name.clone()),
                        motion: Some(motion),
                        sticker: Some(Some(meta)),
                        ..ItemPatch::default()
                    },
                });
                studio.selection = vec![cid.to_string()];
                studio.notify(&format!("Added sticker `{}`", item.name), false);
            }
        }
    }

    fn place_file_sticker(
        &self,
        path: &Path,
        name: &str,
        animated: bool,
        loop_duration: Option<f64>,
        studio: &mut Studio,
        at_override: Option<(f64, f32, f32)>,
    ) {
        self.place_file_sticker_at(
            path,
            name,
            if animated { "Animated Stickers" } else { "Custom Imported Stickers" },
            animated,
            loop_duration,
            None,
            at_override.map(|a| a.0),
            studio,
            at_override,
        );
    }

    fn place_file_sticker_at(
        &self,
        path: &Path,
        name: &str,
        category: &str,
        _animated: bool,
        loop_duration: Option<f64>,
        lane: Option<LaneId>,
        start_sec_override: Option<f64>,
        studio: &mut Studio,
        at_override: Option<(f64, f32, f32)>,
    ) {
        let Ok(summary) = media::probe(&path.to_string_lossy()) else {
            studio.notify("Could not probe sticker asset", true);
            return;
        };
        let Some(media_id) = ensure_media_added(studio, summary) else { return };
        let start_sec = start_sec_override
            .or_else(|| at_override.map(|a| a.0))
            .unwrap_or_else(|| f64::from(studio.playhead));
        let created = match lane {
            Some(lane) => studio.apply(DocCommand::AddClip {
                media: media_id,
                lane,
                start: doc_view::tick(start_sec),
                ripple: true,
            }),
            None => studio.apply(DocCommand::AddClipAtFirstFree {
                media: media_id,
                start: doc_view::tick(start_sec),
            }),
        };
        if let Some(cid) = created.and_then(|i| i.typed()) {
            let meta = StickerMeta {
                sticker_id: name.to_owned(),
                category: category.to_owned(),
                loop_duration,
                ..StickerMeta::default()
            };
            studio.apply(DocCommand::SetClipTransform {
                item: cid,
                offset_x: Some(at_override.map(|a| f64::from(a.1 - 0.5)).unwrap_or(0.0)),
                offset_y: Some(at_override.map(|a| f64::from(a.2 - 0.5)).unwrap_or(0.0)),
                rotation: None,
                scale: Some(0.42),
                stretch_x: None,
                stretch_y: None,
            });
            studio.apply(DocCommand::UpdateClip {
                item: cid,
                patch: ItemPatch {
                    name: Some(name.to_owned()),
                    sticker: Some(Some(meta)),
                    ..ItemPatch::default()
                },
            });
            studio.selection = vec![cid.to_string()];
            studio.notify(&format!("Added sticker `{name}`"), false);
        }
    }

    fn export_individual_sticker(&self, id: &str, studio: &mut Studio) {
        let Some(dest) = rfd::FileDialog::new()
            .set_file_name("sticker.png")
            .add_filter("PNG", &["png"])
            .add_filter("GIF", &["gif"])
            .add_filter("Animated WebP", &["webp"])
            .add_filter("ProRes Alpha MOV", &["mov"])
            .save_file()
        else {
            return;
        };
        if let Some(item) = catalog::find(id) {
            let res = if dest.extension().and_then(|e| e.to_str()) == Some("png") {
                concat_stickers::library::rasterize_svg_to_png_file(&item.svg, 512, 512, &dest)
            } else {
                let rgba = concat_stickers::library::rasterize_svg_to_rgba(&item.svg, 384, 384);
                match rgba.and_then(|buf| {
                    image::RgbaImage::from_raw(384, 384, buf).ok_or_else(|| "rgba err".to_owned())
                }) {
                    Ok(img) => {
                        let cancel = AtomicBool::new(false);
                        let cfg = ProceduralSpec {
                            preset: ProceduralPreset::Bounce,
                            duration: 1.5,
                            intensity: 1.0,
                            fps: 24,
                            playback: PlaybackMode::SeamlessLoop,
                            transparent: true,
                            size: 384,
                        };
                        let fmt = format_from_ext(&dest);
                        procedural::render_frames(
                            &DynamicImage::ImageRgba8(img),
                            &cfg,
                            &cancel,
                            &mut |_| {},
                        )
                        .and_then(|frames| procedural::export_frames(&frames, cfg.fps, fmt, &dest))
                    }
                    Err(e) => Err(e),
                }
            };
            match res {
                Ok(()) => studio.notify("Exported sticker", false),
                Err(e) => studio.notify(&e, true),
            }
        } else if let Some(custom) = self.library.index.custom.iter().find(|c| c.id == id) {
            if let Err(e) = std::fs::copy(&custom.file, &dest) {
                studio.notify(&e.to_string(), true);
            } else {
                studio.notify("Exported custom sticker", false);
            }
        }
    }

    fn start_ai_generation(&mut self, studio: &mut Studio) {
        if self.ai_busy {
            return;
        }
        let style = AiStyle::ALL
            .get(self.ai_style)
            .copied()
            .unwrap_or(AiStyle::ThreeDCartoon);
        let resolution = match self.ai_resolution {
            0 => 256,
            2 => 1024,
            _ => 512,
        };
        let seed = self.ai_seed.trim().parse::<u64>().ok();
        let req = AiStickerRequest {
            prompt: self.ai_prompt.clone(),
            negative_prompt: self.ai_negative.clone(),
            style,
            provider: self.current_provider(),
            reference_image: self.ai_ref_path.clone(),
            transparent_bg: self.ai_transparent,
            auto_remove_bg: self.ai_transparent,
            outline_thickness: if self.ai_shadow { 10 } else { 0 },
            outline_color: [255, 255, 255, 255],
            shadow_radius: if self.ai_shadow { 10 } else { 0 },
            shadow_opacity: if self.ai_shadow { 0.42 } else { 0.0 },
            glow_radius: if self.ai_glow { 14 } else { 0 },
            glow_color: [56, 189, 248, 255],
            glow_intensity: if self.ai_glow { 0.85 } else { 0.0 },
            variations: (self.ai_variations as u32).clamp(1, 4),
            resolution,
            seed,
            low_vram_mode: self.hardware.low_vram_mode,
        };
        if let Err(e) = ai::validate_request(&req) {
            self.ai_status = e.clone();
            studio.notify(&e, true);
            return;
        }
        self.ai_busy = true;
        self.ai_progress = 0.05;
        self.ai_status = "Starting AI sticker generation…".to_owned();
        let cancel = Arc::new(AtomicBool::new(false));
        self.ai_cancel = Some(Arc::clone(&cancel));

        spawn_long_in_project(
            move || ai::generate_stickers(&req, &cancel, |_, _| {}),
            |studio, _, _, res| {
                studio.handle(crate::panes::Msg::Stickers(StickersMsg::AiFinished(res)));
            },
        );
    }

    fn source_sprite(&self) -> Result<DynamicImage, String> {
        if let Some(item) = catalog::find(&self.anim_source_id) {
            let rgba = concat_stickers::library::rasterize_svg_to_rgba(&item.svg, 320, 320)?;
            let img = image::RgbaImage::from_raw(320, 320, rgba).ok_or("rgba buffer error")?;
            return Ok(DynamicImage::ImageRgba8(img));
        }
        if let Some(custom) = self.library.index.custom.iter().find(|c| c.id == self.anim_source_id) {
            return image::open(&custom.file).map_err(|e| format!("open source sticker: {e}"));
        }
        Err("Pick a sticker in the Library tab first.".to_owned())
    }

    fn render_anim_preview(&mut self) {
        self.anim_frames = ModelRc::default();
        let sprite = match self.source_sprite() {
            Ok(sprite) => sprite,
            Err(error) => { self.anim_status = error; return; }
        };
        let preset = ProceduralPreset::ALL[self.anim_preset.min(ProceduralPreset::ALL.len()-1)];
        self.preview_seconds = self.anim_duration.clamp(0.4, 5.0);
        let cfg = ProceduralSpec {
            preset,
            duration: self.preview_seconds.into(),
            intensity: f64::from(self.anim_intensity),
            fps: if self.anim_fps == 0 { 12 } else { 24 },
            playback: match self.anim_playback {
                1 => PlaybackMode::Reverse,
                2 => PlaybackMode::PingPong,
                _ => PlaybackMode::SeamlessLoop,
            },
            transparent: true,
            size: 160,
        };
        let frames = match procedural::render_frames(&sprite, &cfg, &AtomicBool::new(false), &mut |_| {}) {
            Ok(frames) => frames,
            Err(error) => { self.anim_status = error; return; }
        };
        let images: Vec<_> = frames.into_iter().map(|frame| {
            let pixels = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(frame.as_raw(), 160, 160);
            slint::Image::from_rgba8(pixels)
        }).collect();
        self.anim_frames = ModelRc::new(VecModel::from(images));
        self.anim_status = format!("Previewing `{}` ({:.1}s)", preset.label(), self.anim_duration);
    }

    fn run_procedural_export(&mut self, custom_dest: Option<PathBuf>, save_only: bool, _studio: &mut Studio) {
        if self.anim_busy {
            return;
        }
        let Ok(sprite) = self.source_sprite() else {
            self.anim_status = "Select a sticker first".to_owned();
            return;
        };
        let preset = ProceduralPreset::ALL
            .get(self.anim_preset)
            .copied()
            .unwrap_or(ProceduralPreset::Bounce);
        let fps = match self.anim_fps {
            0 => 12,
            2 => 30,
            3 => 60,
            _ => 24,
        };
        let playback = match self.anim_playback {
            1 => PlaybackMode::Reverse,
            2 => PlaybackMode::PingPong,
            _ => PlaybackMode::SeamlessLoop,
        };
        let cfg = ProceduralSpec {
            preset,
            duration: f64::from(self.anim_duration),
            intensity: f64::from(self.anim_intensity),
            fps,
            playback,
            transparent: true,
            size: 360,
        };
        let add_to_tl = custom_dest.is_none() && !save_only;
        let save_to_library = custom_dest.is_none();
        let fmt = if custom_dest.is_some() {
            format_from_ext(custom_dest.as_deref().unwrap())
        } else {
            // ProRes 4444 alpha MOV for crisp timeline scrubbing & alpha, or WebP for library
            if save_only {
                ExportFormat::AnimatedWebp
            } else {
                ExportFormat::ProResAlphaMov
            }
        };
        let dest = custom_dest.unwrap_or_else(|| {
            self.library
                .dir
                .join("assets")
                .join(format!("proc-{}.{}", now_unix(), fmt.extension()))
        });
        self.anim_busy = true;
        self.anim_status = format!("Rendering {} ({} FPS)…", preset.label(), fps);
        let dur = cfg.duration;
        spawn_long_in_project(
            move || -> Result<(PathBuf, f64, bool, bool), String> {
                let cancel = AtomicBool::new(false);
                let frames = procedural::render_frames(&sprite, &cfg, &cancel, &mut |_| {})?;
                procedural::export_frames(&frames, cfg.fps, fmt, &dest)?;
                Ok((dest, dur, save_to_library, add_to_tl))
            },
            |studio, _, _, res| {
                studio.handle(crate::panes::Msg::Stickers(StickersMsg::AnimRendered(res)));
            },
        );
    }

    fn import_custom_files(&mut self, paths: &[PathBuf], studio: &mut Studio) {
        let mut imported = 0usize;
        for p in paths {
            let asset = match maker::validate_sticker_asset(p) {
                Ok(a) => a,
                Err(e) => {
                    self.maker_status = e.clone();
                    studio.notify(&e, true);
                    continue;
                }
            };
            let title = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Custom Sticker")
                .to_owned();
            let id = format!("stk.custom.{}.{}", now_unix(), imported);
            let target_bytes_and_ext: Result<(Vec<u8>, String, bool, f64), String> = match asset.kind {
                StickerAssetKind::LottieAnimation => {
                    // Convert Lottie JSON -> ProRes 4444 alpha MOV for crisp Concat timeline playback
                    let dest = self.library.dir.join("assets").join(format!("{id}.mov"));
                    maker::convert_lottie_to_animated_sticker(p, &dest, 512, ExportFormat::ProResAlphaMov)
                        .and_then(|(_, dur)| {
                            std::fs::read(&dest)
                                .map(|b| (b, "mov".to_owned(), true, dur))
                                .map_err(|e| e.to_string())
                        })
                }
                StickerAssetKind::SvgVector => std::fs::read_to_string(p)
                    .map_err(|e| e.to_string())
                    .and_then(|s| concat_stickers::library::sanitize_svg(&s))
                    .map(|clean| (clean.into_bytes(), "svg".to_owned(), false, 3.0)),
                StickerAssetKind::StaticRaster if self.maker_cutout => image::open(p)
                    .map_err(|e| e.to_string())
                    .and_then(|img| {
                        let rgba = maker::build_custom_sticker_rgba(&img.to_rgba8(), &CustomCutoutOptions::default());
                        let mut out = Vec::new();
                        DynamicImage::ImageRgba8(rgba)
                            .write_to(&mut std::io::Cursor::new(&mut out), ImageFormat::Png)
                            .map_err(|e| e.to_string())?;
                        Ok((out, "png".to_owned(), false, 3.0))
                    }),
                _ => std::fs::read(p)
                    .map(|b| (b, asset.format.clone(), asset.animated, asset.duration))
                    .map_err(|e| e.to_string()),
            };
            match target_bytes_and_ext {
                Ok((bytes, fmt, anim, dur)) => {
                    let custom = CustomSticker {
                        id: id.clone(),
                        name: title,
                        category: "Custom Imported Stickers".to_owned(),
                        tags: vec!["custom".to_owned(), fmt.clone()],
                        file: format!("{id}.{fmt}"),
                        format: fmt,
                        animated: anim,
                        width: asset.width,
                        height: asset.height,
                        duration: dur,
                        author: "User Import".to_owned(),
                        license: "Custom".to_owned(),
                        source: p.to_string_lossy().into_owned(),
                        ai_prompt: None,
                        ai_style: None,
                        ai_provider: None,
                        default_enter: Some("pop".to_owned()),
                        default_loop: None,
                        default_exit: Some("fade".to_owned()),
                        added_unix: now_unix(),
                    };
                    if let Err(e) = self.library.add_custom_sticker(custom, &bytes) {
                        studio.notify(&e, true);
                    } else {
                        imported += 1;
                    }
                }
                Err(e) => {
                    self.maker_status = e.clone();
                    studio.notify(&e, true);
                }
            }
        }
        if imported > 0 {
            self.maker_status = format!("Imported {imported} custom sticker(s).");
            studio.notify(&self.maker_status, false);
        }
    }

    fn capture_timeline_frame_as_sticker(&mut self, studio: &mut Studio) {
        let Some(selected) = studio.selection.first().and_then(|id| studio.clip(id)).cloned() else {
            self.maker_status = "Select a video clip on the timeline to capture its frame.".to_owned();
            return;
        };
        let Content::Media(cut) = &selected.content else {
            self.maker_status = "Selected clip is not a video file.".to_owned();
            return;
        };
        let Some(media) = studio.doc().media.get(cut.media) else {
            return;
        };
        let t = (f64::from(studio.playhead) - selected.start.display_seconds()).max(0.0)
            + selected.offset.display_seconds();
        let tmp = self.library.dir.join("assets").join(format!("frame-{}.png", now_unix()));
        match maker::capture_video_frame(Path::new(&media.path), t, &tmp) {
            Ok(()) => self.import_custom_files(&[tmp], studio),
            Err(e) => self.maker_status = e,
        }
    }

    fn capture_screen_as_sticker(&mut self, studio: &mut Studio) {
        let tmp = self.library.dir.join("assets").join(format!("screen-{}.png", now_unix()));
        match maker::capture_desktop_screenshot(&tmp) {
            Ok(()) => self.import_custom_files(&[tmp], studio),
            Err(e) => self.maker_status = e,
        }
    }

    fn capture_webcam_as_sticker(&mut self, studio: &mut Studio) {
        let tmp = self.library.dir.join("assets").join(format!("cam-{}.png", now_unix()));
        match maker::capture_webcam_frame(None, &tmp) {
            Ok(()) => self.import_custom_files(&[tmp], studio),
            Err(e) => self.maker_status = e,
        }
    }

    fn save_text_sticker(&mut self, quiet: bool, studio: &mut Studio) -> Option<String> {
        let spec = TextStickerSpec {
            text: self.maker_text.clone(),
            font_family: self.maker_font.clone(),
            text_color: self.maker_fg_hex.clone(),
            stroke_color: "#09090B".to_owned(),
            bg_color: self.maker_bg_hex.clone(),
            accent_color: self.maker_accent_hex.clone(),
            pill_radius: 26,
        };
        let svg = maker::build_text_sticker_svg(&spec);
        let id = format!("stk.text.{}", now_unix());
        let custom = CustomSticker {
            id: id.clone(),
            name: self.maker_text.trim().to_owned(),
            category: "Custom Imported Stickers".to_owned(),
            tags: vec!["text".to_owned(), self.maker_text.to_lowercase()],
            file: format!("{id}.svg"),
            format: "svg".to_owned(),
            animated: false,
            width: 640,
            height: 220,
            duration: 3.0,
            author: "Text Sticker Maker".to_owned(),
            license: "Custom".to_owned(),
            source: "Maker".to_owned(),
            ai_prompt: None,
            ai_style: None,
            ai_provider: None,
            default_enter: Some("pop".to_owned()),
            default_loop: None,
            default_exit: Some("fade".to_owned()),
            added_unix: now_unix(),
        };
        match self.library.add_custom_sticker(custom, svg.as_bytes()) {
            Ok(_) => {
                self.maker_status = format!("Created text sticker `{}`", self.maker_text);
                if !quiet {
                    studio.notify(&self.maker_status, false);
                }
                Some(id)
            }
            Err(e) => {
                self.maker_status = e;
                None
            }
        }
    }

    fn analyze_project_for_suggestions(&mut self, studio: &Studio) {
        let Some(seq) = doc_view::showing(studio.doc()) else {
            self.suggestions_status = "Open a timeline sequence first.".to_owned();
            return;
        };
        let mut cues = Vec::new();
        let beat_times_sec = studio.timeline_beats();
        let mut scene_cuts_sec = Vec::new();
        let mut object_tags = Vec::new();

        for lane in doc_view::lanes_of(studio.doc(), seq) {
            for (_iid, item) in doc_view::on_lane(studio.doc(), lane) {
                let s = item.start.display_seconds();
                let d = concat_doc::TickDur::from(item.len).display_seconds();
                if let Content::Title(t) = &item.content {
                    cues.push(TranscriptCue {
                        start_sec: s,
                        end_sec: s + d,
                        text: t.content.clone(),
                    });
                } else if let Content::Media(_) = &item.content {
                    scene_cuts_sec.push(s);
                    if item.picture.cutout.is_some() {
                        object_tags.push((s + 0.3, "face".to_owned()));
                    }
                }
            }
        }
        let signals = TimelineSignals {
            cues,
            beat_times_sec,
            scene_cuts_sec,
            object_tags,
        };
        self.suggestions = suggestions::analyze_suggestions(&signals);
        self.suggestions_status = if self.suggestions.is_empty() {
            "No automatic cues found yet. Add captions/titles or detect audio beats first.".to_owned()
        } else {
            format!(
                "Found {} sticker suggestion(s). Approve any item to place on timeline.",
                self.suggestions.len()
            )
        };
    }

    fn approve_suggestion(&mut self, sug_id: &str, studio: &mut Studio) {
        let Some(pos) = self.suggestions.iter().position(|s| s.id == sug_id) else {
            return;
        };
        let sug = self.suggestions[pos].clone();
        self.suggestions[pos].status = SuggestionStatus::Approved;
        self.place_sticker_by_id(&sug.sticker_id, studio, Some((sug.start_sec, sug.x, sug.y)));
    }
}

fn ensure_media_added(studio: &mut Studio, summary: MediaSummary) -> Option<MediaId> {
    if let Some((id, _)) = doc_view::media_at_path(studio.committed(), &summary.path) {
        return Some(id);
    }
    let media = summary.to_new_media();
    studio
        .apply(DocCommand::AddMedia { media })
        .and_then(|id| id.typed::<MediaId>())
        .or_else(|| doc_view::media_at_path(studio.committed(), &summary.path).map(|(id, _)| id))
}

fn load_custom_thumb_rgba(path: &Path, fmt: &str, px: u32) -> Vec<u8> {
    if fmt == "svg" || fmt == "svgz" {
        if let Ok(s) = std::fs::read_to_string(path)
            && let Ok(clean) = concat_stickers::library::sanitize_svg(&s)
            && let Ok(rgba) = concat_stickers::library::rasterize_svg_to_rgba(&clean, px, px)
        {
            return rgba;
        }
    }
    if let Ok(img) = image::open(path) {
        return img.thumbnail(px, px).resize_exact(px, px, image::imageops::FilterType::Triangle).to_rgba8().into_raw();
    }
    vec![0u8; (px * px * 4) as usize]
}

fn selected_export_format(idx: usize) -> ExportFormat {
    match idx {
        0 => ExportFormat::Png,
        1 => ExportFormat::Gif,
        3 => ExportFormat::Apng,
        4 => ExportFormat::ProResAlphaMov,
        5 => ExportFormat::WebmAlpha,
        _ => ExportFormat::AnimatedWebp,
    }
}

fn format_from_ext(path: &Path) -> ExportFormat {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => ExportFormat::Png,
        Some("gif") => ExportFormat::Gif,
        Some("apng") => ExportFormat::Apng,
        Some("mov") => ExportFormat::ProResAlphaMov,
        Some("webm") => ExportFormat::WebmAlpha,
        _ => ExportFormat::AnimatedWebp,
    }
}

fn remote_matches_query(r: &concat_stickers::remote::RemoteSticker, q: &str) -> bool {
    r.sticker_name.to_ascii_lowercase().contains(q)
        || r.character_name.to_ascii_lowercase().contains(q)
        || r.category.to_ascii_lowercase().contains(q)
        || r.subcategory.to_ascii_lowercase().contains(q)
        || r.animation_type.to_ascii_lowercase().contains(q)
        || r.keywords.iter().any(|k| k.to_ascii_lowercase().contains(q))
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl Default for StickersPane {
    fn default() -> Self {
        let fallback = AppDirs::locate().unwrap_or_else(|_| AppDirs {
            config: std::env::temp_dir(),
            data: std::env::temp_dir(),
        });
        Self::open(&fallback)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trending_category_and_viral_filter_return_populated_cards() {
        let tmp = std::env::temp_dir().join("concat_stickers_pane_test");
        let _ = std::fs::remove_dir_all(&tmp);
        let dirs = AppDirs {
            config: tmp.join("cfg"),
            data: tmp.join("data"),
        };
        let mut pane = StickersPane::open(&dirs);
        assert!(
            !pane.filtered_cards().is_empty(),
            "All stickers view must populate cards"
        );
        // "Trending" is index 1 in catalog::CATEGORIES -> category_index 2 in UI ("All" = 0).
        pane.category_index = 2;
        pane.filter_mode = 0;
        let cat_cards = pane.filtered_cards();
        assert!(
            !cat_cards.is_empty(),
            "Trending category must populate cards"
        );

        // "Viral" filter across All categories.
        pane.category_index = 0;
        pane.filter_mode = 3;
        let viral_cards = pane.filtered_cards();
        assert!(
            !viral_cards.is_empty() && viral_cards.iter().all(|c| c.trending),
            "Viral filter must return trending cards"
        );

        // Verify character keyword searches return populated character stickers.
        pane.filter_mode = 0;
        for q in ["goku", "onepiece", "sonic", "huggy", "motu"] {
            pane.query = q.to_owned();
            assert!(
                !pane.filtered_cards().is_empty(),
                "Search for `{q}` must return character stickers"
            );
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn remote_character_stickers_filter_search_and_summary() {
        let tmp = std::env::temp_dir().join("concat_remote_stickers_pane_test");
        let _ = std::fs::remove_dir_all(&tmp);
        let dirs = AppDirs {
            config: tmp.join("cfg"),
            data: tmp.join("data"),
        };
        let mut pane = StickersPane::open(&dirs);
        let manifest: RemoteStickerManifest = serde_json::from_str(
            r#"{
                "schema_version": 1,
                "asset_version": "1.0.0",
                "total_stickers": 1,
                "categories": ["Anime Characters"],
                "stickers": [{
                    "id": "test-astro-kai",
                    "character_name": "Astro Kai",
                    "sticker_name": "Astro Kai Energy Powerup",
                    "category": "Anime Characters",
                    "subcategory": "Martial Arts",
                    "animation_type": "Superpower transformation",
                    "keywords": ["cosmic", "powerup"],
                    "trending": true,
                    "duration": 1.333,
                    "loop": true,
                    "transparent": true
                }]
            }"#,
        )
        .unwrap();
        pane.remote.set_manifest(manifest);
        pane.query = "astro".to_owned();
        let cards = pane.filtered_cards();
        assert!(cards.iter().any(|c| c.id == "test-astro-kai" && c.animated));
        let summary = pane.sticker_summary("test-astro-kai").expect("summary exists");
        assert_eq!(summary.0, "Astro Kai Energy Powerup");
        assert!((summary.1 - 1.333).abs() < 0.01);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
