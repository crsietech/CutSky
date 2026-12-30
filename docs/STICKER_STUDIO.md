# Concat AI Sticker Studio

Concat includes a built-in **AI Sticker Studio** in the main editor sidebar (**Stickers** tab alongside Library, Audio, Text, AI, Transitions, Effects, Filters, and Shapes).

## Features Overview

1. **Professional Sticker Library (`concat-stickers/src/catalog.rs`, `library.rs`)**
   - 31 categories including *For You*, *Trending*, *AI Stickers*, *Animated Stickers*, *Recently Used*, *Favorites*, *Emojis*, *Memes and Reactions*, *Social Media*, *Like, Share and Subscribe*, *YouTube and Gaming*, *Instagram and Reels*, *TikTok Style*, and more.
   - 640+ built-in vector/SVG and animated viral sticker assets (560+ static SVG assets and 80+ animated viral/UI assets), with search, static/animated/trending/favorites/recent/my-stickers filters, adjustable thumbnail sizes, transparent checkerboard previews, and pack management (`.concatpack.json` import/export).
2. **AI Sticker Generator (`concat-stickers/src/ai.rs`)**
   - 17 style presets (`3D Cartoon`, `Kawaii`, `Anime`, `Pixel Art`, `Clay Style`, `Flat Vector`, `Comic`, `Realistic`, `Neon`, `Cyberpunk`, `Minimal`, `Hand Drawn`, `Emoji`, `Gaming`, `Holographic`, `Watercolor`, `Glassmorphism`).
   - Controls for prompt, negative prompt, reference image upload, transparent background + automatic cutout, outline thickness/color, shadow & glow, variations (`1–6`), resolution (`256`, `512`, `1024`), seed control, Save to My Stickers, and Direct Add to Timeline.
3. **Offline Procedural Animated Sticker Generator (`concat-stickers/src/procedural.rs`)**
   - 27 procedural animation presets (`Bounce`, `Pop`, `Shake`, `Wiggle`, `Spin`, `Float`, `Pulse`, `Blink`, `Stretch`, `Squash`, `Swing`, `Jump`, `Elastic bounce`, `Breathing`, `Heartbeat`, `Glow pulse`, `Neon flicker`, `Glitch`, `Zoom in and out`, `Explosion`, `Confetti`, `Fire particles`, `Lightning`, `Sparkles`, `Liquid motion`, `Magnetic movement`, `3D rotation`).
   - Works 100% offline with Seamless Loop, Reverse, and Ping-Pong playback, selectable FPS (`12`, `24`, `30`, `60`), duration, intensity, and multi-format export (`PNG`, `GIF`, `Animated WebP`, `APNG`, `ProRes 4444 MOV`, `WebM Alpha`).
4. **Sticker Animation Inspector, Anchor Pivot & Keyframes (`concat-core`, `concat-doc`, `clip-inspector.slint`)**
   - Combined In (20 `Move` presets), Out (20 `Move` presets), and Loop (13 `Cycle` presets) animations with Delay, Speed, Intensity, Direction, Easing (`Linear`, `EaseIn`, `EaseOut`, `EaseInOut`, `Elastic`, `Bounce`), and Loop Count (`0` = infinite).
   - Anchor point (`Anchor X/Y`) pivoting for scale and rotation, Lock/Unlock, Hide/Show, flips, blend modes, keyframes, and non-destructive Group/Compound (`Ctrl+Shift+C` groups clips via `group_id` without triggering unintended video export).
5. **AI Motion Tracking (`studio/inspector.rs`)**
   - Attach stickers to `Face`, `Eyes`, `Head`, `Hands`, `Body`, `Object`, or `Moving Vehicle` targets using `concat_footage::tracking`, with smoothing, offset, scale/rotation tracking, and clear-tracking controls.
6. **Smart AI Auto Stickers (`concat-stickers/src/suggestions.rs`)**
   - Scans local transcript/caption cues, music beat timestamps, scene cuts, and object tags to propose timestamped sticker placements. Suggestions are non-destructive and require explicit user approval (`Approve`, `Reject`, `Approve All`).
7. **Custom Sticker Maker (`concat-stickers/src/maker.rs`)**
   - Validates and imports `PNG`, `JPEG`, `WebP`, `Animated WebP`, `GIF`, `SVG` (script-sanitized), `APNG`, `Lottie JSON` (pure-Rust vector rasterizer), and alpha-channel `MOV`/`WebM` video.
   - Captures video frames, desktop screenshots, or webcam frames via FFmpeg, plus editable text stickers, background removal, manual eraser strokes, edge refine, outline, shadow, and glow.

---

## Configuring AI Sticker Providers

Concat does **not** silently download multi-gigabyte models or send data to paid cloud APIs without explicit user configuration.

### 1. ComfyUI (Local — Default)
- **Default endpoint:** `http://127.0.0.1:8188`
- Start ComfyUI locally before generating:
  - On 4 GB VRAM GPUs: `python main.py --lowvram`
  - Concat probes `/object_info/CheckpointLoaderSimple` to detect installed checkpoints automatically.

### 2. Stable Diffusion WebUI / Forge (Local)
- **Default endpoint:** `http://127.0.0.1:7860`
- Launch WebUI or Forge with the API flag enabled:
  - `webui-user.bat` / `launch.py` with `--api` (add `--medvram` or `--lowvram` on 4–6 GB VRAM GPUs).
  - Concat probes `/sdapi/v1/sd-models` and lists detected models.

### 3. Cloud OpenAI-Compatible Image API
- Provide your endpoint URL (e.g. `https://api.openai.com/v1/images/generations` or compatible gateway), model name, and explicit API key in the **AI Generate** panel.
- Requests without an API key are rejected locally with a clear error message.

### Hardware & Low-VRAM Behavior
Concat queries system memory (`GlobalMemoryStatusEx` on Windows) and GPU VRAM (`nvidia-smi` when present):
- **<= 4.5 GB VRAM (or no NVIDIA GPU detected):** Automatically enables **Low-VRAM 4 GB Mode**, caps base diffusion resolution to `512px` (or `256px`), and cleanly upscales when `1024px` export is requested.
- **>= 8 GB VRAM:** Enables native `1024px` local generation.

---

## Extending AI Sticker Studio

- **Add built-in stickers or categories:** Edit `src/crates/concat-stickers/src/catalog.rs` and append entries to `static_templates()` or `animated_viral_templates()` using existing `CATEGORY_SLUGS`.
- **Add procedural animations:** Add a variant to `ProceduralPreset` in `src/crates/concat-stickers/src/procedural.rs` and implement its transform/particle evaluation in `eval_transform` / `render_preset_frame`.
- **Add AI styles or providers:** Extend `AiStyle` or `AiProvider` in `src/crates/concat-stickers/src/ai.rs`.
- **Customize sticker metadata & project schema:** Extend `StickerMeta` or `MotionOpts` in `src/crates/concat-doc/src/model/item.rs` and add corresponding `over!` rules in `src/crates/concat-doc/src/file/form.rs` to keep `.concat` files backward-compatible.
