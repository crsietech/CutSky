<p align="center"><img src="assets/icons/cutsky.png" width="96" alt="CutSky icon"></p>

# CutSky

CutSky is an open-source desktop video editor maintained by [Ramesh](https://github.com/crsietech). Cut a sequence, clean up dialogue, generate captions, track a subject and export a finished video from the same project.

[Downloads](https://github.com/crsietech/CutSky/releases) · [Browse 280 presets](docs/CATALOG.md) · [Sticker Studio](docs/STICKER_STUDIO.md) · [Report a problem](https://github.com/crsietech/CutSky/issues) · [Website](https://crsie.com)

![CutSky with automatic captions, lyric styles, single-voice narration and the video timeline](assets/cutsky-captions.png)

### Explore the editor

<details>
<summary>Write dialogue for multiple speakers</summary>

Assign a voice to each speaker, then set the pause between lines. This example uses Elizabeth and Mark with a quarter-second pause.

![Two-speaker dialogue settings beside the CutSky video preview](assets/cutsky-dialogue.png)

</details>

<details>
<summary>Split scenes, remove silence and track a subject</summary>

Right-click a timeline clip to find automatic scene splitting, silence removal, vertical reframing, face tracking and audio tools.

![CutSky clip menu showing automatic edits, tracking and voice controls](assets/cutsky-clip-tools.png)

</details>

<details>
<summary>Export a timeline or selected clips</summary>

Choose the export range, frame rate, codec and bitrate. The preview shows one selected clip at 1080p and 24 fps using H.264.

![CutSky export settings with a selected clip, video preview and output summary](assets/cutsky-export.png)

</details>

<details>
<summary>Browse text presets</summary>

![CutSky on Windows with text presets, video preview, clip controls and timeline](assets/cutsky-text.jpg)

</details>

<details>
<summary>View the media library and timeline</summary>

![CutSky Showcase project with the source clip, timeline thumbnails and audio waveform](assets/cutsky-editor.jpg)

</details>

## Get the desktop app · 0.2.14 preview 1

Check [Releases](https://github.com/crsietech/CutSky/releases) for published files and [Actions](https://github.com/crsietech/CutSky/actions/workflows/cutsky.yml) for build progress. Only files attached to a release are available for public download. This is a preview. Back up existing projects before editing them.

| System | Build target | How to open it |
| --- | --- | --- |
| Windows | [x64 installer](https://github.com/crsietech/CutSky/releases/download/v0.2.14-preview.1/CutSky-0.2.14-windows-x86_64-Setup.exe) | Run the unsigned setup, then search Start for **CutSky**. |
| macOS | [Intel x64 disk image](https://github.com/crsietech/CutSky/releases/download/v0.2.14-preview.1/CutSky-macos-x86_64.dmg) | Open the DMG and copy CutSky to Applications. This preview is not notarized. A native Apple silicon build is unavailable. |
| Linux | [x64 archive](https://github.com/crsietech/CutSky/releases/download/v0.2.14-preview.1/CutSky-0.2.14-linux-x86_64.tar.gz) · [ARM64 archive](https://github.com/crsietech/CutSky/releases/download/v0.2.14-preview.1/CutSky-0.2.14-linux-aarch64.tar.gz) | Extract the whole archive and run `./CutSky` inside it. Keep the adjacent libraries in place. |

Each package has a matching SHA-256 checksum on the [release page](https://github.com/crsietech/CutSky/releases/tag/v0.2.14-preview.1). The desktop releases do not include Android or iOS apps. The preview has no automatic installer updates.

## Start a project

1. Choose **New project**, set a frame rate and choose a canvas. Try 16:9 for a landscape edit or 9:16 for a vertical clip.
2. Import media, drag it to a timeline track and trim the ends. Select a clip to open its controls.
3. Add a title or generate captions. Scrub the preview to check timing, especially after a speed change.
4. Export a short test first to check audio, masks and color on the target device. The **Documentation** link opens the bundled offline guide.

## What you can do

| Area | Tools and examples |
| --- | --- |
| Timeline | Stack video, audio, titles and shapes. Split, trim, ripple, merge, group or ungroup clips. Use a magnetic timeline, multiple sequences, project templates and undo. |
| Timing and animation | Adjust speed curves, reverse footage, freeze frames and animate position, scale, rotation, opacity, volume and effect parameters. Set anchor points, easing and entrance, exit or loop animations. |
| Background removal | Choose automatic, person or object selection. Refine the result with **Add object**, **Remove object**, brush or eraser. Feather fades inward. Edge cleanup also runs on custom selections. |
| Masks and compositing | Stack keyframed masks, use chroma key, remove a flat backdrop, adjust color tolerance, crop, flip and combine layers with blend modes. |
| Tracking | Mark points inside the visible crop, follow faces or eyes, track camera movement, spotlight selected subjects or attach stickers. Camera and sticker tracking create editable motion keys. |
| Portraits and repair | Adjust brightness, smooth skin, apply makeup or reshape features, brighten eyes, adjust eye contact, blur faces, stabilize shots and enhance soft footage. |
| Color and effects | Inspect the RGB parade, luma waveform, histogram and vectorscope. Try Film Damage, Motion Trails, Cinematic Bars, Portrait Relight, Radial Blur, RGB Split or Speed Lines. |
| Titles and graphics | Style text with strokes, shadows, backgrounds and multilingual fonts, including Telugu. Build shapes with gradients and outlines. |
| Captions and lyrics | Transcribe speech, choose caption or lyric styles, adjust words per line and import or export SRT subtitles. Check word timing manually for singing. |
| Audio | Record voiceovers, cut silence, isolate speech, reduce noise, normalize loudness, change pitch, fade clips and apply voice effects. |
| Narration and dialogue | Generate a single voice or assign speakers and pauses to dialogue lines. Use saved voice samples, system voices, Kokoro, OmniVoice, Piper Telugu or online Edge TTS where available. Use samples with permission. |
| Stickers | Search 734 built-in stickers, including 222 marked as animated. Choose from 38 animation presets. Make stickers from images or text, animate them, track placement or review suggested additions. **AI Gen** supports configured ComfyUI, WebUI and compatible cloud providers. |
| Motion graphics | Edit template text and colors or render custom HTML and Remotion projects. Use transparent ProRes 4444 overlays or full-frame graphics. |
| Exchange and export | Import cuts from OTIO or EDL. Export OTIO, EDL or FCPXML. Check transitions and effects after interchange. Video encoding options depend on the OS and installed hardware. |
| Workspace | Customize keyboard shortcuts, layout, language and GPU use. Follow long jobs in the activity display. Advanced users can enable the local editing API. |

### Browse the included styles

[The catalog](docs/CATALOG.md) lists **54 video effects, 57 filters, 29 transitions, 25 audio effects, 60 caption and lyric styles and 55 title presets**. Each name links to the actual preset definition.

### Refine a cutout

Select the clip and open **Remove BG**. Run automatic removal first. Choose **Add object** to keep a missing object, or **Remove object** to exclude one. Mark the object in the preview and choose **Apply selection**. This changes the cutout mask. It does not reconstruct scenery hidden behind an object.

Use the brush and eraser for manual fixes. Increase **Feather** to soften the inside edge or set it to zero for a sharper outline. Check fast motion and occlusions at several points in the clip.

### Requirements and privacy

- Basic timeline editing works locally. Some models, effects and libraries need an initial download. Smart selection needs the brush model.
- Edge TTS and cloud sticker generation send input to the chosen service. For local work, choose offline voices and local sticker providers. Keep provider keys out of projects and issue reports.
- HTML motion rendering requires Python, Playwright, a compatible browser and an FFmpeg executable. Remotion requires Node.js and the project dependencies. Only render projects you trust.
- Point, face and eye follow can produce replacement media. Undo restores the previous reference. Generic sticker tracking follows image detail at the selected location and can drift when the subject disappears.

[Keyboard shortcuts](docs/KEYBOARD_SHORTCUTS.md) · [Automation and MCP](docs/MCP.md) · [Diagnostic logs](docs/LOGGING.md)

## Build and verify

Install the [pinned Rust toolchain](src/rust-toolchain.toml), a C++ compiler, CMake, libclang and FFmpeg development libraries. On Windows point `FFMPEG_DIR` at a shared FFmpeg build with headers and import libraries. See the [desktop workflow](.github/workflows/cutsky.yml) for platform packages, ONNX Runtime and packaging steps.

```sh
cd src
cargo build --locked --profile quick -p concat --bin concat
cargo test --locked --lib -p concat-doc -p concat-effects -p concat-export -p concat-stickers -p concat-vision
```

The workspace keeps the original crate and binary name `concat`. The packaging step applies the CutSky name. On Windows, these five library suites reported **312 passed, 2 ignored** on 30 December 2026. These checks cover components. They do not verify every model, GPU, operating system or interactive workflow.

## Credits and support

CutSky is an independent fork of [Concat](https://github.com/jub0t/Concat) by Jareer Abdullah and contributors. CutSky changes © 2026 Ramesh. See the [AGPL-3.0-or-later license](LICENSE), [third-party notices](THIRD_PARTY_NOTICES.md) and [upstream documentation](https://github.com/jub0t/Concat#readme).

[Email Ramesh](mailto:crsietech@gmail.com) or [open an issue](https://github.com/crsietech/CutSky/issues) with your version, operating system, steps to reproduce and expected result. Remove private media and personal paths before attaching logs.
