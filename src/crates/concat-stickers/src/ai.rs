// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Concat contributors

//! Hardware-aware AI Sticker Generator & RGBA Sticker Post-Processing.
//!
//! - Detects system RAM (`GlobalMemoryStatusEx` on Windows), CPU threads, and
//!   GPU/VRAM (`nvidia-smi` when available) to choose safe resolutions and
//!   low-VRAM (`4 GB VRAM / 32 GB RAM`) execution modes without silent model downloads.
//! - Supports all 17 requested AI sticker styles.
//! - Connects to real user-configured local or cloud AI backends:
//!   - ComfyUI (`http://127.0.0.1:8188`)
//!   - Stable Diffusion WebUI / Forge (`http://127.0.0.1:7860`)
//!   - OpenAI-compatible Cloud Image API (only when API key is configured)
//! - Post-processes generated/imported RGBA buffers with border chroma/flood-fill
//!   background removal, customizable outline stroke, drop shadow, and outer glow.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use serde::{Deserialize, Serialize};

use crate::library::{base64_decode, base64_encode};

/// All 17 AI sticker generation styles from Section 3.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AiStyle {
    ThreeDCartoon,
    Kawaii,
    Anime,
    PixelArt,
    ClayStyle,
    FlatVector,
    Comic,
    Realistic,
    Neon,
    Cyberpunk,
    Minimal,
    HandDrawn,
    Emoji,
    Gaming,
    Holographic,
    Watercolor,
    Glassmorphism,
}

impl AiStyle {
    pub const ALL: [AiStyle; 17] = [
        AiStyle::ThreeDCartoon,
        AiStyle::Kawaii,
        AiStyle::Anime,
        AiStyle::PixelArt,
        AiStyle::ClayStyle,
        AiStyle::FlatVector,
        AiStyle::Comic,
        AiStyle::Realistic,
        AiStyle::Neon,
        AiStyle::Cyberpunk,
        AiStyle::Minimal,
        AiStyle::HandDrawn,
        AiStyle::Emoji,
        AiStyle::Gaming,
        AiStyle::Holographic,
        AiStyle::Watercolor,
        AiStyle::Glassmorphism,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::ThreeDCartoon => "3D Cartoon",
            Self::Kawaii => "Kawaii",
            Self::Anime => "Anime",
            Self::PixelArt => "Pixel Art",
            Self::ClayStyle => "Clay Style",
            Self::FlatVector => "Flat Vector",
            Self::Comic => "Comic",
            Self::Realistic => "Realistic",
            Self::Neon => "Neon",
            Self::Cyberpunk => "Cyberpunk",
            Self::Minimal => "Minimal",
            Self::HandDrawn => "Hand Drawn",
            Self::Emoji => "Emoji",
            Self::Gaming => "Gaming",
            Self::Holographic => "Holographic",
            Self::Watercolor => "Watercolor",
            Self::Glassmorphism => "Glassmorphism",
        }
    }

    pub fn prompt_suffix(self) -> &'static str {
        match self {
            Self::ThreeDCartoon => "3d cartoon render, pixar inspired vinyl toy, clean studio lighting",
            Self::Kawaii => "cute kawaii chibi illustration, pastel shading, expressive eyes",
            Self::Anime => "crisp anime cel-shaded sticker illustration, vibrant highlights",
            Self::PixelArt => "16-bit retro pixel art sprite, crisp pixel grid, clean silhouette",
            Self::ClayStyle => "handmade polymer clay sculpture, soft tactile matte lighting",
            Self::FlatVector => "clean flat vector emblem, bold geometric shapes, smooth curves",
            Self::Comic => "halftone comic book pop art, dynamic ink lines, punchy contrast",
            Self::Realistic => "studio macro photograph, sharp subject focus, clean edges",
            Self::Neon => "glowing neon sign aesthetic on dark rim, electric cyan and magenta",
            Self::Cyberpunk => "cyberpunk sci-fi emblem, chrome trim, glowing HUD accents",
            Self::Minimal => "minimalist modern icon, clean monochrome strokes, balanced negative space",
            Self::HandDrawn => "hand-drawn marker & ink sketch sticker, organic textured linework",
            Self::Emoji => "glossy expressive emoji badge, soft 3d gradients, readable silhouette",
            Self::Gaming => "esports gaming badge sticker, bold metallic bevel, energetic highlights",
            Self::Holographic => "iridescent holographic foil sticker, prismatic specular sheen",
            Self::Watercolor => "delicate watercolor wash painting, crisp paper edge cutout",
            Self::Glassmorphism => "frosted glassmorphism ui badge, translucent highlights, crisp rim",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        let lower = s.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|v| {
            v.label().to_ascii_lowercase() == lower
                || format!("{v:?}").to_ascii_lowercase() == lower.replace(['-', ' '], "")
        })
    }
}

/// Configured AI backend provider.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum AiProvider {
    ComfyUi {
        endpoint: String,
    },
    StableDiffusionWebUi {
        endpoint: String,
    },
    CloudOpenAiCompatible {
        endpoint: String,
        #[serde(default)]
        api_key: String,
        model: String,
    },
}

impl Default for AiProvider {
    fn default() -> Self {
        Self::ComfyUi {
            endpoint: "http://127.0.0.1:8188".to_owned(),
        }
    }
}

impl AiProvider {
    pub fn label(&self) -> &'static str {
        match self {
            Self::ComfyUi { .. } => "ComfyUI (Local)",
            Self::StableDiffusionWebUi { .. } => "Stable Diffusion WebUI / Forge (Local)",
            Self::CloudOpenAiCompatible { .. } => "Cloud Image API (OpenAI-compatible)",
        }
    }

    pub fn sanitized_endpoint(&self) -> &str {
        match self {
            Self::ComfyUi { endpoint }
            | Self::StableDiffusionWebUi { endpoint }
            | Self::CloudOpenAiCompatible { endpoint, .. } => endpoint,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareProfile {
    pub cpu_threads: u32,
    pub system_ram_mb: u64,
    pub gpu_name: Option<String>,
    pub vram_mb: Option<u64>,
    pub low_vram_mode: bool,
    pub recommended_max_resolution: u32,
    pub recommended_mode_summary: String,
}

/// Probes CPU threads, system RAM, and GPU VRAM cleanly in milliseconds without
/// blocking or downloading anything.
pub fn detect_hardware() -> HardwareProfile {
    let cpu_threads = std::thread::available_parallelism()
        .map(|n| n.get() as u32)
        .unwrap_or(4);
    let system_ram_mb = query_system_ram_mb();
    let (gpu_name, vram_mb) = query_nvidia_gpu();
    let low_vram_mode = match vram_mb {
        Some(v) => v <= 4608, // <= 4.5 GB VRAM triggers 4 GB low-VRAM safe generation
        None => true,
    };
    let recommended_max_resolution = match vram_mb {
        Some(v) if v >= 8192 => 1024,
        Some(v) if v >= 3500 => 512,
        _ => 512,
    };
    let recommended_mode_summary = match (&gpu_name, vram_mb) {
        (Some(name), Some(v)) if v <= 4608 => format!(
            "{name} ({:.1} GB VRAM, {:.0} GB RAM) · Low-VRAM 4 GB mode: generates 512px + crisp upscale to 1024px",
            v as f64 / 1024.0,
            system_ram_mb as f64 / 1024.0
        ),
        (Some(name), Some(v)) => format!(
            "{name} ({:.1} GB VRAM, {:.0} GB RAM) · Full GPU acceleration up to 1024px",
            v as f64 / 1024.0,
            system_ram_mb as f64 / 1024.0
        ),
        _ => format!(
            "CPU fallback ({cpu_threads} threads, {:.0} GB RAM) · Safe 256/512px mode or Cloud API",
            system_ram_mb as f64 / 1024.0
        ),
    };
    HardwareProfile {
        cpu_threads,
        system_ram_mb,
        gpu_name,
        vram_mb,
        low_vram_mode,
        recommended_max_resolution,
        recommended_mode_summary,
    }
}

#[cfg(target_os = "windows")]
fn query_system_ram_mb() -> u64 {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: MEMORYSTATUSEX is POD; setting dwLength before calling GlobalMemoryStatusEx is the Win32 contract.
    unsafe {
        let mut mem: MEMORYSTATUSEX = std::mem::zeroed();
        mem.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut mem) != 0 {
            mem.ullTotalPhys / (1024 * 1024)
        } else {
            8192
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn query_system_ram_mb() -> u64 {
    16384
}

fn query_nvidia_gpu() -> (Option<String>, Option<u64>) {
    let mut cmd = Command::new("nvidia-smi");
    cmd.args(["--query-gpu=name,memory.total", "--format=csv,noheader,nounits"]);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let Ok(out) = cmd.output() else {
        return (None, None);
    };
    if !out.status.success() {
        return (None, None);
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let Some(first) = text.lines().next() else {
        return (None, None);
    };
    let mut parts = first.split(',').map(str::trim);
    let name = parts.next().filter(|s| !s.is_empty()).map(str::to_owned);
    let vram = parts.next().and_then(|s| s.parse::<u64>().ok());
    (name, vram)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiStickerRequest {
    pub prompt: String,
    pub negative_prompt: String,
    pub style: AiStyle,
    pub provider: AiProvider,
    pub reference_image: Option<PathBuf>,
    pub transparent_bg: bool,
    pub auto_remove_bg: bool,
    pub outline_thickness: u32,
    pub outline_color: [u8; 4],
    pub shadow_radius: u32,
    pub shadow_opacity: f32,
    pub glow_radius: u32,
    pub glow_color: [u8; 4],
    pub glow_intensity: f32,
    pub variations: u32,
    /// Must be 256, 512, or 1024.
    pub resolution: u32,
    /// Explicit seed, or `None` for randomized seed per variation.
    pub seed: Option<u64>,
    pub low_vram_mode: bool,
}

impl Default for AiStickerRequest {
    fn default() -> Self {
        Self {
            prompt: String::new(),
            negative_prompt: "blurry, watermark, signature, low quality, cropped, text frame".to_owned(),
            style: AiStyle::ThreeDCartoon,
            provider: AiProvider::default(),
            reference_image: None,
            transparent_bg: true,
            auto_remove_bg: true,
            outline_thickness: 10,
            outline_color: [255, 255, 255, 255],
            shadow_radius: 10,
            shadow_opacity: 0.42,
            glow_radius: 0,
            glow_color: [56, 189, 248, 255],
            glow_intensity: 0.0,
            variations: 1,
            resolution: 512,
            seed: None,
            low_vram_mode: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedStickerOutput {
    pub png_bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub seed_used: u64,
    pub provider_label: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderProbeStatus {
    pub reachable: bool,
    pub detail: String,
    pub detected_models: Vec<String>,
}

/// Checks whether a configured local or cloud AI endpoint is ready before generating,
/// returning a clear human-readable status with dependency instructions if unreachable.
pub fn probe_provider(provider: &AiProvider) -> ProviderProbeStatus {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(2))
        .timeout_read(Duration::from_secs(4))
        .build();
    match provider {
        AiProvider::ComfyUi { endpoint } => {
            let base = endpoint.trim_end_matches('/');
            if let Ok(resp) = agent.get(&format!("{base}/object_info/CheckpointLoaderSimple")).call() {
                let json: serde_json::Value = serde_json::from_reader(resp.into_reader()).unwrap_or_default();
                let models = json["CheckpointLoaderSimple"]["input"]["required"]["ckpt_name"][0]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(str::to_owned))
                            .take(16)
                            .collect()
                    })
                    .unwrap_or_default();
                return ProviderProbeStatus {
                    reachable: true,
                    detail: format!("ComfyUI connected at {base}"),
                    detected_models: models,
                };
            }
            ProviderProbeStatus {
                reachable: false,
                detail: format!(
                    "ComfyUI not detected at {base}. Start ComfyUI locally (e.g. `python main.py --lowvram` on 4 GB VRAM) or select another AI provider."
                ),
                detected_models: Vec::new(),
            }
        }
        AiProvider::StableDiffusionWebUi { endpoint } => {
            let base = endpoint.trim_end_matches('/');
            if let Ok(resp) = agent.get(&format!("{base}/sdapi/v1/sd-models")).call() {
                let json: serde_json::Value = serde_json::from_reader(resp.into_reader()).unwrap_or_default();
                let models = json
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v["title"].as_str().map(str::to_owned))
                            .take(16)
                            .collect()
                    })
                    .unwrap_or_default();
                return ProviderProbeStatus {
                    reachable: true,
                    detail: format!("SD WebUI connected at {base}"),
                    detected_models: models,
                };
            }
            ProviderProbeStatus {
                reachable: false,
                detail: format!(
                    "Stable Diffusion WebUI not detected at {base}. Launch WebUI/Forge with `--api --medvram` or configure Cloud API."
                ),
                detected_models: Vec::new(),
            }
        }
        AiProvider::CloudOpenAiCompatible { endpoint, api_key, model } => {
            if api_key.trim().is_empty() {
                return ProviderProbeStatus {
                    reachable: false,
                    detail: "Cloud Image API requires a user-supplied API key. Concat never uses paid APIs without explicit credentials.".to_owned(),
                    detected_models: Vec::new(),
                };
            }
            ProviderProbeStatus {
                reachable: true,
                detail: format!("Cloud API configured ({endpoint}, model {model})"),
                detected_models: vec![model.clone()],
            }
        }
    }
}

/// Validates input parameters before dispatching any network request.
pub fn validate_request(req: &AiStickerRequest) -> Result<(), String> {
    if req.prompt.trim().is_empty() {
        return Err("Enter a prompt describing the sticker you want to generate.".to_owned());
    }
    if req.prompt.len() > 2000 {
        return Err("Prompt exceeds maximum safe length (2000 characters).".to_owned());
    }
    if !matches!(req.resolution, 256 | 512 | 1024) {
        return Err("Sticker resolution must be 256, 512, or 1024 pixels.".to_owned());
    }
    if req.variations == 0 || req.variations > 6 {
        return Err("Number of variations must be between 1 and 6.".to_owned());
    }
    if let Some(ref_path) = &req.reference_image {
        if !ref_path.exists() {
            return Err("Selected reference image file does not exist.".to_owned());
        }
    }
    Ok(())
}

/// Runs real AI generation against the configured provider (never mock images),
/// supporting progress callbacks (`0.0..=1.0`), cancellation, and post-processing.
pub fn generate_stickers<F>(
    req: &AiStickerRequest,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<Vec<GeneratedStickerOutput>, String>
where
    F: FnMut(f32, &str),
{
    validate_request(req)?;
    let full_prompt = format!(
        "die-cut vinyl sticker of {}, {}, isolated centered subject, clean edges, solid pure white background, no drop shadow",
        req.prompt.trim(),
        req.style.prompt_suffix()
    );
    let target_res = req.resolution;
    // In low-VRAM (4 GB) mode, keep native inference at <= 512px and Lanczos-upscale afterward.
    let gen_res = if req.low_vram_mode && target_res > 512 {
        512
    } else {
        target_res
    };

    let mut results = Vec::with_capacity(req.variations as usize);
    let base_seed = req.seed.unwrap_or_else(random_seed_u64);

    for i in 0..req.variations {
        if cancel.load(Ordering::Relaxed) {
            return Err("AI sticker generation cancelled.".to_owned());
        }
        let seed = base_seed.wrapping_add(u64::from(i) * 101_390_423);
        let stage_base = i as f32 / req.variations as f32;
        on_progress(stage_base + 0.05, &format!("Generating variation {}/{}…", i + 1, req.variations));

        let raw_bytes = match &req.provider {
            AiProvider::StableDiffusionWebUi { endpoint } => {
                call_sd_webui(endpoint, &full_prompt, &req.negative_prompt, gen_res, seed, req.reference_image.as_deref(), cancel)?
            }
            AiProvider::ComfyUi { endpoint } => {
                call_comfyui(endpoint, &full_prompt, &req.negative_prompt, gen_res, seed, cancel)?
            }
            AiProvider::CloudOpenAiCompatible { endpoint, api_key, model } => {
                call_cloud_api(endpoint, api_key, model, &full_prompt, req.resolution, req.transparent_bg, cancel)?
            }
        };

        if cancel.load(Ordering::Relaxed) {
            return Err("AI sticker generation cancelled.".to_owned());
        }
        on_progress(
            stage_base + (0.75 / req.variations as f32),
            "Removing background & applying sticker outline/glow…",
        );

        let decoded = image::load_from_memory(&raw_bytes)
            .map_err(|e| format!("AI backend returned invalid image bytes: {e}"))?;
        let mut rgba = if decoded.width() != target_res || decoded.height() != target_res {
            decoded
                .resize_exact(target_res, target_res, image::imageops::FilterType::Lanczos3)
                .to_rgba8()
        } else {
            decoded.to_rgba8()
        };

        rgba = post_process_sticker(
            &rgba,
            req.transparent_bg && req.auto_remove_bg,
            req.outline_thickness,
            req.outline_color,
            req.shadow_radius,
            req.shadow_opacity,
            req.glow_radius,
            req.glow_color,
            req.glow_intensity,
        );

        let mut png_bytes = Vec::new();
        DynamicImage::ImageRgba8(rgba)
            .write_to(&mut std::io::Cursor::new(&mut png_bytes), ImageFormat::Png)
            .map_err(|e| format!("PNG encode failed: {e}"))?;

        results.push(GeneratedStickerOutput {
            png_bytes,
            width: target_res,
            height: target_res,
            seed_used: seed,
            provider_label: req.provider.label().to_owned(),
        });
        on_progress((i + 1) as f32 / req.variations as f32, "Ready");
    }

    Ok(results)
}

fn call_sd_webui(
    endpoint: &str,
    prompt: &str,
    negative: &str,
    res: u32,
    seed: u64,
    reference_image: Option<&Path>,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Cancelled".to_owned());
    }
    let base = endpoint.trim_end_matches('/');
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(4))
        .timeout_read(Duration::from_secs(180))
        .build();

    let (route, mut body) = if let Some(ref_path) = reference_image {
        let ref_bytes = std::fs::read(ref_path).map_err(|e| format!("read reference image: {e}"))?;
        let b64 = base64_encode(&ref_bytes);
        (
            format!("{base}/sdapi/v1/img2img"),
            serde_json::json!({
                "init_images": [b64],
                "denoising_strength": 0.62,
                "prompt": prompt,
                "negative_prompt": negative,
                "width": res,
                "height": res,
                "steps": 24,
                "cfg_scale": 7.0,
                "seed": seed as i64,
                "sampler_name": "DPM++ 2M",
            }),
        )
    } else {
        (
            format!("{base}/sdapi/v1/txt2img"),
            serde_json::json!({
                "prompt": prompt,
                "negative_prompt": negative,
                "width": res,
                "height": res,
                "steps": 24,
                "cfg_scale": 7.0,
                "seed": seed as i64,
                "sampler_name": "DPM++ 2M",
            }),
        )
    };
    let _ = &mut body;

    let body_str = serde_json::to_string(&body).map_err(|e| format!("Serialize SD payload: {e}"))?;
    let resp = agent
        .post(&route)
        .set("Content-Type", "application/json")
        .send_string(&body_str)
        .map_err(|e| {
            format!("Stable Diffusion WebUI request to {route} failed: {e}. Ensure WebUI is running with `--api`.")
        })?;
    let json: serde_json::Value = serde_json::from_reader(resp.into_reader())
        .map_err(|e| format!("Invalid SD WebUI JSON response: {e}"))?;
    let img_b64 = json["images"][0]
        .as_str()
        .ok_or_else(|| "SD WebUI response contained no generated image.".to_owned())?;
    base64_decode(img_b64)
}

fn call_comfyui(
    endpoint: &str,
    prompt: &str,
    negative: &str,
    res: u32,
    seed: u64,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, String> {
    let base = endpoint.trim_end_matches('/');
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(4))
        .timeout_read(Duration::from_secs(60))
        .build();

    let status = probe_provider(&AiProvider::ComfyUi {
        endpoint: base.to_owned(),
    });
    if !status.reachable {
        return Err(status.detail);
    }
    let ckpt = status
        .detected_models
        .first()
        .cloned()
        .ok_or_else(|| {
            format!("ComfyUI at {base} has no checkpoints installed in models/checkpoints/. Add an SD1.5/SDXL checkpoint to generate.")
        })?;

    let workflow = serde_json::json!({
        "prompt": {
            "3": {
                "class_type": "KSampler",
                "inputs": {
                    "seed": seed % i64::MAX as u64,
                    "steps": 22,
                    "cfg": 7.0,
                    "sampler_name": "euler",
                    "scheduler": "normal",
                    "denoise": 1.0,
                    "model": ["4", 0],
                    "positive": ["6", 0],
                    "negative": ["7", 0],
                    "latent_image": ["5", 0]
                }
            },
            "4": { "class_type": "CheckpointLoaderSimple", "inputs": { "ckpt_name": ckpt } },
            "5": { "class_type": "EmptyLatentImage", "inputs": { "width": res, "height": res, "batch_size": 1 } },
            "6": { "class_type": "CLIPTextEncode", "inputs": { "text": prompt, "clip": ["4", 1] } },
            "7": { "class_type": "CLIPTextEncode", "inputs": { "text": negative, "clip": ["4", 1] } },
            "8": { "class_type": "VAEDecode", "inputs": { "samples": ["3", 0], "vae": ["4", 2] } },
            "9": { "class_type": "SaveImage", "inputs": { "filename_prefix": "concat_sticker", "images": ["8", 0] } }
        }
    });

    let wf_str = serde_json::to_string(&workflow).map_err(|e| format!("Serialize ComfyUI workflow: {e}"))?;
    let queue_resp = agent
        .post(&format!("{base}/prompt"))
        .set("Content-Type", "application/json")
        .send_string(&wf_str)
        .map_err(|e| format!("ComfyUI /prompt failed: {e}"))?;
    let queue_json: serde_json::Value = serde_json::from_reader(queue_resp.into_reader())
        .map_err(|e| format!("ComfyUI invalid response: {e}"))?;
    let prompt_id = queue_json["prompt_id"]
        .as_str()
        .ok_or_else(|| "ComfyUI did not return a prompt_id".to_owned())?
        .to_owned();

    // Poll `/history/{prompt_id}` cleanly up to 180 seconds.
    for _ in 0..360 {
        if cancel.load(Ordering::Relaxed) {
            let _ = agent.post(&format!("{base}/interrupt")).call();
            return Err("AI generation cancelled.".to_owned());
        }
        std::thread::sleep(Duration::from_millis(500));
        if let Ok(hist_resp) = agent.get(&format!("{base}/history/{prompt_id}")).call() {
            let hist: serde_json::Value = serde_json::from_reader(hist_resp.into_reader()).unwrap_or_default();
            if let Some(images) = hist[&prompt_id]["outputs"]["9"]["images"].as_array() {
                if let Some(img) = images.first() {
                    let filename = img["filename"].as_str().unwrap_or_default();
                    let subfolder = img["subfolder"].as_str().unwrap_or("");
                    let img_type = img["type"].as_str().unwrap_or("output");
                    let view_url = format!(
                        "{base}/view?filename={filename}&subfolder={subfolder}&type={img_type}"
                    );
                    let mut bytes = Vec::new();
                    let view_resp = agent
                        .get(&view_url)
                        .call()
                        .map_err(|e| format!("ComfyUI /view download failed: {e}"))?;
                    std::io::Read::read_to_end(&mut view_resp.into_reader(), &mut bytes)
                        .map_err(|e| format!("Read ComfyUI image failed: {e}"))?;
                    return Ok(bytes);
                }
            }
        }
    }
    Err("ComfyUI generation timed out after 180s.".to_owned())
}

fn call_cloud_api(
    endpoint: &str,
    api_key: &str,
    model: &str,
    prompt: &str,
    res: u32,
    transparent_bg: bool,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, String> {
    if api_key.trim().is_empty() {
        return Err("Cloud Image API key is empty. Configure your API key before generating.".to_owned());
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("Cancelled".to_owned());
    }
    let url = format!("{}/images/generations", endpoint.trim_end_matches('/'));
    let size = if res >= 1024 { "1024x1024" } else { "512x512" };
    let mut payload = serde_json::json!({
        "model": model,
        "prompt": prompt,
        "n": 1,
        "size": size,
        "response_format": "b64_json"
    });
    if transparent_bg && model.contains("gpt-image") {
        payload["background"] = serde_json::Value::String("transparent".to_owned());
        payload.as_object_mut().map(|m| m.remove("response_format"));
    }

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(6))
        .timeout_read(Duration::from_secs(120))
        .build();
    let payload_str = serde_json::to_string(&payload).map_err(|e| format!("Serialize cloud payload: {e}"))?;
    let resp = agent
        .post(&url)
        .set("Content-Type", "application/json")
        .set("Authorization", &format!("Bearer {}", api_key.trim()))
        .send_string(&payload_str)
        .map_err(|e| {
            // Never echo API key back in error strings.
            format!("Cloud image generation request failed: {e}")
        })?;
    let json: serde_json::Value = serde_json::from_reader(resp.into_reader())
        .map_err(|e| format!("Invalid cloud API response JSON: {e}"))?;
    if let Some(b64) = json["data"][0]["b64_json"].as_str() {
        return base64_decode(b64);
    }
    if let Some(img_url) = json["data"][0]["url"].as_str() {
        let mut out = Vec::new();
        let img_resp = agent
            .get(img_url)
            .call()
            .map_err(|e| format!("Download generated cloud sticker failed: {e}"))?;
        std::io::Read::read_to_end(&mut img_resp.into_reader(), &mut out)
            .map_err(|e| format!("Read cloud sticker bytes failed: {e}"))?;
        return Ok(out);
    }
    Err("Cloud API response did not include `b64_json` or `url`.".to_owned())
}

/// Applies automatic border-flood-fill background removal (preserving interior
/// white eyes/teeth/highlights), crisp radial sticker outline, drop shadow, and outer glow.
#[allow(clippy::too_many_arguments)]
pub fn post_process_sticker(
    src: &RgbaImage,
    remove_bg: bool,
    outline_thickness: u32,
    outline_color: [u8; 4],
    shadow_radius: u32,
    shadow_opacity: f32,
    glow_radius: u32,
    glow_color: [u8; 4],
    glow_intensity: f32,
) -> RgbaImage {
    let mut base = src.clone();
    if remove_bg {
        base = remove_border_background(&base, 36);
    }
    let w = base.width();
    let h = base.height();
    let mut out = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0]));

    // 1. Distance field from opaque foreground pixels (`a > 40`)
    let r_max = outline_thickness
        .max(glow_radius)
        .max(shadow_radius)
        .min(48) as i32;
    let dist_sq = compute_distance_sq_field(&base, r_max);

    // 2. Outer glow
    if glow_radius > 0 && glow_intensity > 0.01 {
        let g_r = glow_radius as f32;
        for y in 0..h {
            for x in 0..w {
                let d2 = dist_sq[(y * w + x) as usize];
                let d = (d2 as f32).sqrt();
                if d > 0.0 && d <= g_r {
                    let falloff = (1.0 - d / g_r).powf(1.8) * glow_intensity.clamp(0.0, 1.5);
                    let a = ((f32::from(glow_color[3]) * falloff).clamp(0.0, 255.0)) as u8;
                    blend_pixel_over(&mut out, x, y, Rgba([glow_color[0], glow_color[1], glow_color[2], a]));
                }
            }
        }
    }

    // 3. Soft drop shadow shifted (+offset, +offset)
    if shadow_radius > 0 && shadow_opacity > 0.01 {
        let shift = ((shadow_radius as f32) * 0.45).round() as i32;
        let s_r = shadow_radius as f32;
        for y in 0..h {
            for x in 0..w {
                let sx = x as i32 - shift;
                let sy = y as i32 - shift;
                if sx >= 0 && sy >= 0 && sx < w as i32 && sy < h as i32 {
                    let d2 = dist_sq[(sy as u32 * w + sx as u32) as usize];
                    let d = (d2 as f32).sqrt();
                    if d <= s_r {
                        let fade = (1.0 - d / (s_r + 1.0)).powf(1.5) * shadow_opacity.clamp(0.0, 1.0);
                        let a = (255.0 * fade).clamp(0.0, 255.0) as u8;
                        blend_pixel_over(&mut out, x, y, Rgba([0, 0, 0, a]));
                    }
                }
            }
        }
    }

    // 4. Crisp antialiased vinyl sticker outline
    if outline_thickness > 0 && outline_color[3] > 0 {
        let o_r = outline_thickness as f32;
        for y in 0..h {
            for x in 0..w {
                let d2 = dist_sq[(y * w + x) as usize];
                let d = (d2 as f32).sqrt();
                if d <= o_r + 0.75 {
                    let edge = ((o_r + 0.75 - d).clamp(0.0, 1.0) * f32::from(outline_color[3])) as u8;
                    blend_pixel_over(
                        &mut out,
                        x,
                        y,
                        Rgba([outline_color[0], outline_color[1], outline_color[2], edge]),
                    );
                }
            }
        }
    }

    // 5. Composite crisp foreground subject on top
    for y in 0..h {
        for x in 0..w {
            let fg = *base.get_pixel(x, y);
            if fg[3] > 0 {
                blend_pixel_over(&mut out, x, y, fg);
            }
        }
    }

    out
}

/// Flood-fills connected near-uniform border pixels to transparent alpha while
/// feathering anti-aliased boundary pixels so interior whites remain untouched.
pub fn remove_border_background(img: &RgbaImage, tolerance: i32) -> RgbaImage {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return img.clone();
    }
    // Check if image already has meaningful alpha (> 10% transparent pixels)
    let total = (w * h) as usize;
    let already_alpha = img.pixels().filter(|p| p[3] < 245).count();
    if already_alpha * 10 >= total {
        return img.clone();
    }

    // Sample corner average as background color reference
    let corners = [
        *img.get_pixel(0, 0),
        *img.get_pixel(w - 1, 0),
        *img.get_pixel(0, h - 1),
        *img.get_pixel(w - 1, h - 1),
    ];
    let bg = [
        (corners.iter().map(|c| i32::from(c[0])).sum::<i32>() / 4),
        (corners.iter().map(|c| i32::from(c[1])).sum::<i32>() / 4),
        (corners.iter().map(|c| i32::from(c[2])).sum::<i32>() / 4),
    ];

    let mut out = img.clone();
    let mut visited = vec![false; total];
    let mut queue = VecDeque::new();

    for x in 0..w {
        queue.push_back((x, 0));
        queue.push_back((x, h - 1));
    }
    for y in 0..h {
        queue.push_back((0, y));
        queue.push_back((w - 1, y));
    }

    let tol_sq = tolerance * tolerance * 3;
    while let Some((x, y)) = queue.pop_front() {
        let idx = (y * w + x) as usize;
        if visited[idx] {
            continue;
        }
        visited[idx] = true;
        let p = *out.get_pixel(x, y);
        let dr = i32::from(p[0]) - bg[0];
        let dg = i32::from(p[1]) - bg[1];
        let db = i32::from(p[2]) - bg[2];
        let dist2 = dr * dr + dg * dg + db * db;
        if dist2 <= tol_sq {
            out.put_pixel(x, y, Rgba([p[0], p[1], p[2], 0]));
            if x > 0 {
                queue.push_back((x - 1, y));
            }
            if x + 1 < w {
                queue.push_back((x + 1, y));
            }
            if y > 0 {
                queue.push_back((x, y - 1));
            }
            if y + 1 < h {
                queue.push_back((x, y + 1));
            }
        } else if dist2 <= tol_sq * 2 {
            // Soft edge feather
            let t = ((dist2 - tol_sq) as f32 / (tol_sq.max(1) as f32)).clamp(0.0, 1.0);
            out.put_pixel(x, y, Rgba([p[0], p[1], p[2], (f32::from(p[3]) * t) as u8]));
        }
    }
    out
}

fn compute_distance_sq_field(img: &RgbaImage, max_r: i32) -> Vec<u32> {
    let w = img.width() as i32;
    let h = img.height() as i32;
    let inf = ((max_r + 2) * (max_r + 2)) as u32;
    let mut dist = vec![inf; (w * h) as usize];
    let mut queue = VecDeque::new();
    for y in 0..h {
        for x in 0..w {
            if img.get_pixel(x as u32, y as u32)[3] > 32 {
                dist[(y * w + x) as usize] = 0;
                queue.push_back((x, y));
            }
        }
    }
    let dirs = [(-1, 0), (1, 0), (0, -1), (0, 1)];
    // Record nearest solid pixel coordinates via BFS then compute exact squared Euclidean distance
    let mut nearest = vec![(-1i32, -1i32); (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            if dist[(y * w + x) as usize] == 0 {
                nearest[(y * w + x) as usize] = (x, y);
            }
        }
    }
    while let Some((x, y)) = queue.pop_front() {
        let (sx, sy) = nearest[(y * w + x) as usize];
        for (dx, dy) in dirs {
            let nx = x + dx;
            let ny = y + dy;
            if nx < 0 || ny < 0 || nx >= w || ny >= h {
                continue;
            }
            let d2 = ((nx - sx) * (nx - sx) + (ny - sy) * (ny - sy)) as u32;
            if d2 <= inf && d2 < dist[(ny * w + nx) as usize] {
                dist[(ny * w + nx) as usize] = d2;
                nearest[(ny * w + nx) as usize] = (sx, sy);
                queue.push_back((nx, ny));
            }
        }
    }
    dist
}

pub(crate) fn blend_pixel_over(dst: &mut RgbaImage, x: u32, y: u32, src: Rgba<u8>) {
    let sa = f32::from(src[3]) / 255.0;
    if sa <= 0.0 {
        return;
    }
    let bg = *dst.get_pixel(x, y);
    let ba = f32::from(bg[3]) / 255.0;
    let out_a = sa + ba * (1.0 - sa);
    if out_a <= 0.0 {
        return;
    }
    let mix = |s: u8, b: u8| -> u8 {
        ((f32::from(s) * sa + f32::from(b) * ba * (1.0 - sa)) / out_a)
            .clamp(0.0, 255.0) as u8
    };
    dst.put_pixel(
        x,
        y,
        Rgba([
            mix(src[0], bg[0]),
            mix(src[1], bg[1]),
            mix(src[2], bg[2]),
            (out_a * 255.0).clamp(0.0, 255.0) as u8,
        ]),
    );
}

fn random_seed_u64() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(42)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hardware_detection_and_17_styles_work() {
        assert_eq!(AiStyle::ALL.len(), 17);
        let hw = detect_hardware();
        assert!(hw.cpu_threads >= 1);
        assert!(hw.system_ram_mb >= 512);
    }

    #[test]
    fn post_process_removes_white_bg_and_adds_outline() {
        // White background with a bright red square inside
        let mut img = RgbaImage::from_pixel(64, 64, Rgba([255, 255, 255, 255]));
        for y in 20..44 {
            for x in 20..44 {
                img.put_pixel(x, y, Rgba([220, 40, 40, 255]));
            }
        }
        let processed = post_process_sticker(
            &img,
            true,
            4,
            [255, 255, 255, 255],
            3,
            0.4,
            0,
            [0, 255, 255, 255],
            0.0,
        );
        // Corner stays transparent
        assert_eq!(processed.get_pixel(0, 0)[3], 0);
        // Immediate ring around red square gets white outline
        assert!(processed.get_pixel(17, 32)[3] > 200);
        // Core pixel remains red
        assert_eq!(processed.get_pixel(32, 32), &Rgba([220, 40, 40, 255]));
    }

    #[test]
    fn cloud_api_without_key_is_cleanly_rejected() {
        let req = AiStickerRequest {
            prompt: "cute rocket".to_owned(),
            provider: AiProvider::CloudOpenAiCompatible {
                endpoint: "https://api.openai.com/v1".to_owned(),
                api_key: String::new(),
                model: "gpt-image-1".to_owned(),
            },
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let err = generate_stickers(&req, &cancel, |_, _| {}).unwrap_err();
        assert!(err.contains("API key"));
    }
}
