// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Concat contributors

//! Motion Graphics Studio pane inside the Library view.
//!
//! Renders HyperFrames (HTML/CSS/SVG + GSAP) scenes or Remotion React
//! compositions into ProRes 4444 alpha overlays (`yuva444p10le`) or H.264
//! clips and drops them directly at the timeline playhead.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use concat_core::Halt;
use concat_doc::commands::Command as DocCommand;
use concat_doc::model::MediaId;
use concat_host::media::{self, MediaSummary};

use crate::doc_view;
use crate::host::spawn_long_in_project;
use crate::studio::Studio;

#[derive(Clone, Debug)]
pub enum MotionMsg {
    Shown(bool),
    EngineChanged(usize),
    PresetChanged(usize),
    TitleEdited(String),
    SubtitleEdited(String),
    AccentEdited(String),
    ThemeChanged(usize),
    DurationChanged(f32),
    TransparentChanged(bool),
    CustomPathEdited(String),
    CompositionEdited(String),
    BrowseSource,
    SourcePicked(Option<PathBuf>),
    RenderToTimeline,
    Cancel,
    RefreshTools,
    ToolsChecked {
        hyperframes: bool,
        remotion: bool,
        edge_tts: bool,
    },
    OpenSkillsFolder,
    Finished(Box<Result<MediaSummary, Halt>>),
}

pub struct MotionPane {
    pub shown: bool,
    pub engine: usize,
    pub preset: usize,
    pub title: String,
    pub subtitle: String,
    pub accent_color: String,
    pub theme_index: usize,
    pub duration: f32,
    pub transparent_bg: bool,
    pub custom_path: String,
    pub composition: String,
    pub running: bool,
    pub status: String,
    pub error: String,
    pub hyperframes_ready: bool,
    pub remotion_ready: bool,
    pub edge_tts_ready: bool,
    tools_checked: bool,
    landing: f64,
    cancel: Option<Arc<AtomicBool>>,
}

impl Default for MotionPane {
    fn default() -> Self {
        Self {
            shown: false,
            engine: 0,
            preset: 0,
            title: "STOP OVERPAYING".to_owned(),
            subtitle: "3 FREE AI TOOLS".to_owned(),
            accent_color: "#E11D48".to_owned(),
            theme_index: 0,
            duration: 3.0,
            transparent_bg: true,
            custom_path: String::new(),
            composition: "Main".to_owned(),
            running: false,
            status: String::new(),
            error: String::new(),
            hyperframes_ready: false,
            remotion_ready: false,
            edge_tts_ready: false,
            tools_checked: false,
            landing: 0.0,
            cancel: None,
        }
    }
}

impl MotionPane {
    pub fn update(&mut self, msg: MotionMsg, studio: &mut Studio) {
        match msg {
            MotionMsg::Shown(on) => {
                self.shown = on;
                if on && !self.tools_checked {
                    self.tools_checked = true;
                    check_tools_async();
                }
            }
            MotionMsg::EngineChanged(i) => {
                self.engine = i.min(1);
                self.error.clear();
            }
            MotionMsg::PresetChanged(i) => {
                self.preset = i.min(4);
                self.error.clear();
            }
            MotionMsg::TitleEdited(t) => self.title = t,
            MotionMsg::SubtitleEdited(t) => self.subtitle = t,
            MotionMsg::AccentEdited(t) => self.accent_color = t,
            MotionMsg::ThemeChanged(i) => self.theme_index = i.min(1),
            MotionMsg::DurationChanged(d) => self.duration = d.clamp(1.0, 15.0),
            MotionMsg::TransparentChanged(on) => self.transparent_bg = on,
            MotionMsg::CustomPathEdited(t) => self.custom_path = t,
            MotionMsg::CompositionEdited(t) => self.composition = t,
            MotionMsg::BrowseSource => {
                let engine = self.engine;
                crate::host::spawn_long(
                    move || {
                        if engine == 0 {
                            rfd::FileDialog::new()
                                .add_filter("HTML scene", &["html", "htm"])
                                .pick_file()
                        } else {
                            rfd::FileDialog::new().pick_folder()
                        }
                    },
                    |studio, _, _, picked| {
                        studio.handle(crate::panes::Msg::Motion(MotionMsg::SourcePicked(picked)));
                    },
                );
            }
            MotionMsg::SourcePicked(Some(path)) => {
                self.custom_path = path.to_string_lossy().into_owned();
                self.preset = 4;
            }
            MotionMsg::SourcePicked(None) => {}
            MotionMsg::RefreshTools => {
                self.tools_checked = true;
                check_tools_async();
            }
            MotionMsg::ToolsChecked {
                hyperframes,
                remotion,
                edge_tts,
            } => {
                self.hyperframes_ready = hyperframes;
                self.remotion_ready = remotion;
                self.edge_tts_ready = edge_tts;
            }
            MotionMsg::OpenSkillsFolder => {
                let dir = skills_folder();
                if let Err(err) = opener::open(&dir) {
                    self.error = format!("Could not open {}: {err}", dir.display());
                }
            }
            MotionMsg::Cancel => {
                if let Some(flag) = &self.cancel {
                    flag.store(true, Ordering::Relaxed);
                }
                self.status = "Cancelling render…".to_owned();
            }
            MotionMsg::RenderToTimeline => self.start_render(studio),
            MotionMsg::Finished(res) => {
                self.running = false;
                self.cancel = None;
                match *res {
                    Ok(summary) => {
                        self.error.clear();
                        let label = Path::new(&summary.path)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(&summary.path);
                        self.status = format!("Added {label} to timeline");
                        let media = summary.to_new_media();
                        let created = studio.apply(DocCommand::AddMedia { media });
                        let media_id = created.and_then(|id| id.typed::<MediaId>()).or_else(|| {
                            doc_view::media_at_path(studio.committed(), &summary.path)
                                .map(|(id, _)| id)
                        });
                        if let Some(media) = media_id {
                            studio.apply(DocCommand::AddClipAtFirstFree {
                                media,
                                start: doc_view::tick(self.landing),
                            });
                            studio.notify("Motion graphic added to timeline", false);
                        }
                    }
                    Err(Halt::Cancelled) => {
                        self.status = "Render cancelled".to_owned();
                    }
                    Err(Halt::Failed(err)) => {
                        self.status.clear();
                        self.error = err.clone();
                        studio.notify(&err, true);
                    }
                }
            }
        }
    }

    fn start_render(&mut self, studio: &mut Studio) {
        if self.running {
            return;
        }
        let Some(project_root) = studio
            .session
            .as_ref()
            .map(|s| PathBuf::from(s.path()))
        else {
            self.error = "Open a project before rendering motion graphics".to_owned();
            return;
        };
        if self.preset == 4 && self.custom_path.trim().is_empty() {
            self.error = "Select a custom HTML file or Remotion project folder first".to_owned();
            return;
        }

        let (width, height, fps) = timeline_frame(studio);
        self.landing = f64::from(studio.playhead);
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(Arc::clone(&cancel));
        self.running = true;
        self.error.clear();
        self.status = if self.engine == 0 {
            format!("Rendering HyperFrames {}x{} @ {}fps…", width, height, fps)
        } else {
            format!("Rendering Remotion {}x{} @ {}fps…", width, height, fps)
        };

        let spec = RenderSpec {
            project_root,
            data_dir: studio.host.dirs.data.clone(),
            engine: self.engine,
            preset: self.preset,
            title: self.title.clone(),
            subtitle: self.subtitle.clone(),
            accent: sanitize_hex(&self.accent_color),
            dark_theme: self.theme_index == 1,
            duration: self.duration.clamp(1.0, 15.0),
            transparent: self.transparent_bg,
            custom_path: self.custom_path.trim().to_owned(),
            composition: if self.composition.trim().is_empty() {
                "Main".to_owned()
            } else {
                self.composition.trim().to_owned()
            },
            width,
            height,
            fps,
        };

        spawn_long_in_project(
            move || -> Result<MediaSummary, Halt> {
                let out_path = render_job(spec, &cancel)?;
                media::probe(&out_path.to_string_lossy()).map_err(Halt::from)
            },
            |studio, _, _, result| {
                studio.handle(crate::panes::Msg::Motion(MotionMsg::Finished(Box::new(
                    result,
                ))));
            },
        );
    }
}

struct RenderSpec {
    project_root: PathBuf,
    data_dir: PathBuf,
    engine: usize,
    preset: usize,
    title: String,
    subtitle: String,
    accent: String,
    dark_theme: bool,
    duration: f32,
    transparent: bool,
    custom_path: String,
    composition: String,
    width: u32,
    height: u32,
    fps: u32,
}

fn timeline_frame(studio: &Studio) -> (u32, u32, u32) {
    let doc = studio.doc();
    if let Some(frame) = doc_view::showing(doc)
        .and_then(|id| doc.sequences.get(id))
        .map(|tl| &tl.frame)
    {
        let fps = (frame.rate.num() / frame.rate.den().max(1)).clamp(12, 60);
        return (frame.width.get(), frame.height.get(), fps);
    }
    (1080, 1920, 24)
}

fn sanitize_hex(input: &str) -> String {
    let s = input.trim();
    if s.starts_with('#') && (s.len() == 7 || s.len() == 4) {
        s.to_owned()
    } else {
        "#E11D48".to_owned()
    }
}

fn skills_folder() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors() {
            let cand = ancestor.join(".agents").join("skills");
            if cand.is_dir() {
                return cand;
            }
        }
    }
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".agents")
        .join("skills")
}

fn bg_command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

fn check_tools_async() {
    crate::host::spawn_long(
        move || {
            let hyperframes = bg_command("python")
                .args(["-c", "import playwright; print('ok')"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            let remotion = bg_command("npx")
                .args(["--version"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            let edge_tts = concat_speech::edge_tts::available();
            (hyperframes, remotion, edge_tts)
        },
        |studio, _, _, (hyperframes, remotion, edge_tts)| {
            studio.handle(crate::panes::Msg::Motion(MotionMsg::ToolsChecked {
                hyperframes,
                remotion,
                edge_tts,
            }));
        },
    );
}

fn find_ffmpeg() -> String {
    if let Some(dir) = std::env::var_os("FFMPEG_DIR") {
        let cand = PathBuf::from(dir).join("bin").join("ffmpeg.exe");
        if cand.is_file() {
            return cand.to_string_lossy().into_owned();
        }
    }
    if let Some(dir) = option_env!("FFMPEG_DIR") {
        let cand = PathBuf::from(dir).join("bin").join("ffmpeg.exe");
        if cand.is_file() {
            return cand.to_string_lossy().into_owned();
        }
    }
    "ffmpeg".to_owned()
}

fn wait_with_cancel(
    mut child: std::process::Child,
    cancel: &AtomicBool,
    label: &str,
) -> Result<(), Halt> {
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Halt::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    return Ok(());
                }
                let mut err = String::new();
                if let Some(mut stderr) = child.stderr.take() {
                    use std::io::Read;
                    let _ = stderr.read_to_string(&mut err);
                }
                let trimmed = err.trim();
                return Err(Halt::Failed(if trimmed.is_empty() {
                    format!("{label} exited with {status}")
                } else {
                    format!("{label} failed: {}", trimmed.lines().last().unwrap_or(trimmed))
                }));
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(75)),
            Err(e) => return Err(Halt::Failed(format!("{label} wait error: {e}"))),
        }
    }
}

fn render_job(spec: RenderSpec, cancel: &AtomicBool) -> Result<PathBuf, Halt> {
    let motion_dir = spec.project_root.join("motion");
    std::fs::create_dir_all(&motion_dir)
        .map_err(|e| Halt::Failed(format!("could not create {}: {e}", motion_dir.display())))?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let ext = if spec.transparent { "mov" } else { "mp4" };
    let out_file = motion_dir.join(format!("motion-{stamp}.{ext}"));

    if spec.engine == 0 {
        let html_path = if spec.preset == 4 {
            let p = PathBuf::from(&spec.custom_path);
            if p.is_dir() {
                p.join("index.html")
            } else {
                p
            }
        } else {
            let generated = motion_dir.join(format!("scene-{stamp}.html"));
            std::fs::write(&generated, build_hyperframes_html(&spec))
                .map_err(|e| Halt::Failed(format!("could not write HTML scene: {e}")))?;
            generated
        };
        render_html_via_playwright(&html_path, &out_file, &spec, cancel)?;
    } else {
        render_remotion(&out_file, &spec, stamp, cancel)?;
    }
    Ok(out_file)
}

fn render_html_via_playwright(
    html_path: &Path,
    out_file: &Path,
    spec: &RenderSpec,
    cancel: &AtomicBool,
) -> Result<(), Halt> {
    let tmp_frames = std::env::temp_dir().join(format!(
        "concat-hf-frames-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&tmp_frames)
        .map_err(|e| Halt::Failed(format!("could not create frame dir: {e}")))?;
    let runner_py = tmp_frames.join("render.py");
    let ffmpeg = find_ffmpeg();
    let py_code = r#"import os, sys, subprocess
from playwright.sync_api import Error as BrowserError, sync_playwright

html_path, frames_dir, out_file, ffmpeg = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4]
width, height, fps = int(sys.argv[5]), int(sys.argv[6]), int(sys.argv[7])
duration = float(sys.argv[8])
transparent = sys.argv[9] == "1"

n_frames = max(1, int(round(duration * fps)))
url = "file:///" + os.path.abspath(html_path).replace("\\", "/")
with sync_playwright() as p:
    try:
        browser = p.chromium.launch()
    except BrowserError as error:
        if not sys.platform.startswith("win") or os.path.isfile(p.chromium.executable_path):
            raise
        for channel in ("chrome", "msedge"):
            try:
                browser = p.chromium.launch(channel=channel)
                break
            except BrowserError:
                continue
        else:
            raise error
    page = browser.new_page(viewport={"width": width, "height": height}, device_scale_factor=1)
    page.goto(url, wait_until="load")
    for i in range(n_frames):
        t = i / fps
        page.evaluate(f"if (typeof window.renderAt === 'function') window.renderAt({t:.4f}, {duration:.4f});")
        page.screenshot(path=os.path.join(frames_dir, f"f_{i:04d}.png"), omit_background=transparent)
    browser.close()

cmd = [ffmpeg, "-y", "-framerate", str(fps), "-i", os.path.join(frames_dir, "f_%04d.png")]
if transparent:
    cmd += ["-c:v", "prores_ks", "-profile:v", "4444", "-pix_fmt", "yuva444p10le", out_file]
else:
    cmd += ["-c:v", "h264_nvenc", "-cq", "16", "-pix_fmt", "yuv420p", out_file]
res = subprocess.run(cmd)
if res.returncode != 0 and not transparent:
    cmd = [ffmpeg, "-y", "-framerate", str(fps), "-i", os.path.join(frames_dir, "f_%04d.png"), "-c:v", "libopenh264", "-b:v", "8M", "-pix_fmt", "yuv420p", out_file]
    subprocess.run(cmd, check=True)
elif res.returncode != 0:
    sys.exit(res.returncode)
"#;
    std::fs::write(&runner_py, py_code)
        .map_err(|e| Halt::Failed(format!("could not write HyperFrames runner: {e}")))?;

    let child = bg_command("python")
        .arg(&runner_py)
        .arg(html_path)
        .arg(&tmp_frames)
        .arg(out_file)
        .arg(&ffmpeg)
        .arg(spec.width.to_string())
        .arg(spec.height.to_string())
        .arg(spec.fps.to_string())
        .arg(format!("{:.2}", spec.duration))
        .arg(if spec.transparent { "1" } else { "0" })
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            Halt::Failed(format!(
                "could not launch Python Playwright renderer (`pip install playwright`): {e}"
            ))
        })?;
    let res = wait_with_cancel(child, cancel, "HyperFrames render");
    let _ = std::fs::remove_dir_all(&tmp_frames);
    res
}

fn render_remotion(
    out_file: &Path,
    spec: &RenderSpec,
    stamp: u128,
    cancel: &AtomicBool,
) -> Result<(), Halt> {
    let remotion_dir = if spec.preset == 4 {
        PathBuf::from(&spec.custom_path)
    } else {
        let dir = spec.data_dir.join("remotion-studio");
        ensure_remotion_workspace(&dir, spec, stamp)?;
        dir
    };
    if !remotion_dir.join("package.json").is_file() {
        return Err(Halt::Failed(format!(
            "{} has no package.json Remotion project",
            remotion_dir.display()
        )));
    }
    let comp = if spec.preset == 4 {
        spec.composition.as_str()
    } else {
        "ConcatPreset"
    };
    let mut cmd = bg_command("npx");
    cmd.current_dir(&remotion_dir)
        .args(["--yes", "remotion", "render", comp])
        .arg(out_file)
        .arg(format!("--width={}", spec.width))
        .arg(format!("--height={}", spec.height))
        .arg(format!("--fps={}", spec.fps));
    if spec.transparent {
        cmd.args([
            "--codec=prores",
            "--prores-profile=4444",
            "--pixel-format=yuva444p10le",
        ]);
    } else {
        cmd.args(["--codec=h264"]);
    }
    let child = cmd
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| Halt::Failed(format!("could not launch Remotion CLI (`npx remotion`): {e}")))?;
    wait_with_cancel(child, cancel, "Remotion render")
}

fn ensure_remotion_workspace(dir: &Path, spec: &RenderSpec, _stamp: u128) -> Result<(), Halt> {
    let src_dir = dir.join("src");
    std::fs::create_dir_all(&src_dir)
        .map_err(|e| Halt::Failed(format!("could not create {}: {e}", src_dir.display())))?;
    let pkg = dir.join("package.json");
    if !pkg.is_file() {
        std::fs::write(
            &pkg,
            r#"{
  "name": "concat-remotion-studio",
  "version": "1.0.0",
  "private": true,
  "dependencies": {
    "react": "^19.0.0",
    "react-dom": "^19.0.0",
    "remotion": "latest",
    "@remotion/cli": "latest"
  }
}
"#,
        )
        .map_err(|e| Halt::Failed(format!("could not write package.json: {e}")))?;
        let status = bg_command("npm")
            .current_dir(dir)
            .args(["install"])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .status()
            .map_err(|e| Halt::Failed(format!("could not run npm install: {e}")))?;
        if !status.success() {
            return Err(Halt::Failed(
                "npm install failed bootstrapping Remotion workspace".to_owned(),
            ));
        }
    }
    let frames = (spec.duration * spec.fps as f32).round().max(24.0) as u32;
    let bg = if spec.transparent {
        "transparent"
    } else if spec.dark_theme {
        "#0D0D0D"
    } else {
        "#F5F0E6"
    };
    let card_bg = if spec.dark_theme { "#18181B" } else { "#FFFFFF" };
    let ink = if spec.dark_theme { "#FFFFFF" } else { "#0D0D0D" };
    let title = spec.title.replace('`', "'").replace('\\', "\\\\");
    let subtitle = spec.subtitle.replace('`', "'").replace('\\', "\\\\");
    let tsx = format!(
        r#"import React from "react";
import {{AbsoluteFill, Composition, registerRoot, spring, useCurrentFrame, useVideoConfig}} from "remotion";

const Preset: React.FC = () => {{
  const frame = useCurrentFrame();
  const {{fps, durationInFrames}} = useVideoConfig();
  const enter = spring({{frame, fps, config: {{damping: 14, stiffness: 160}}}});
  const exit = frame > durationInFrames - 8 ? Math.max(0, (durationInFrames - frame) / 8) : 1;
  const scale = (0.86 + 0.14 * enter) * (0.94 + 0.06 * exit);
  const y = (1 - enter) * 44;

  return (
    <AbsoluteFill style={{{{backgroundColor: "{bg}", justifyContent: "center", alignItems: "center", fontFamily: "Segoe UI, Inter, sans-serif"}}}}>
      <div style={{{{
        transform: `translateY(${{y}}px) scale(${{scale}})`,
        opacity: enter * exit,
        background: "{card_bg}",
        color: "{ink}",
        borderRadius: 32,
        borderLeft: "18px solid {accent}",
        padding: "36px 48px",
        maxWidth: "84%",
        boxShadow: "0 28px 70px rgba(0,0,0,0.28)",
      }}}}>
        <div style={{{{fontSize: 24, fontWeight: 900, letterSpacing: 3, color: "{accent}", marginBottom: 10}}}}>{subtitle}</div>
        <div style={{{{fontSize: 64, fontWeight: 950, lineHeight: 1.05}}}}> {title} </div>
      </div>
    </AbsoluteFill>
  );
}};

export const RemotionRoot: React.FC = () => (
  <Composition id="ConcatPreset" component={{Preset}} durationInFrames={{{frames}}} fps={{{fps}}} width={{{w}}} height={{{h}}} />
);
registerRoot(RemotionRoot);
"#,
        bg = bg,
        card_bg = card_bg,
        ink = ink,
        accent = spec.accent,
        subtitle = subtitle,
        title = title,
        frames = frames,
        fps = spec.fps,
        w = spec.width,
        h = spec.height
    );
    std::fs::write(src_dir.join("index.tsx"), tsx)
        .map_err(|e| Halt::Failed(format!("could not write Remotion TSX: {e}")))?;
    Ok(())
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn build_hyperframes_html(spec: &RenderSpec) -> String {
    let bg = if spec.transparent {
        "transparent"
    } else if spec.dark_theme {
        "#0D0D0D"
    } else {
        "#F5F0E6"
    };
    let card_bg = if spec.dark_theme { "#141417" } else { "#FFFFFF" };
    let ink = if spec.dark_theme { "#FFFFFF" } else { "#0D0D0D" };
    let muted = if spec.dark_theme { "#A1A1AA" } else { "#6B655B" };
    let border = if spec.dark_theme { "rgba(255,255,255,0.14)" } else { "#0D0D0D" };
    let title = html_escape(&spec.title);
    let subtitle = html_escape(&spec.subtitle);

    let preset_html = match spec.preset {
        1 => format!(
            r#"<div id="card" style="width:76%;margin:auto;background:{card_bg};color:{ink};border:4px solid {border};border-radius:34px;padding:40px 46px;box-shadow:0 30px 75px rgba(0,0,0,0.28);">
  <div style="font-size:24px;font-weight:900;letter-spacing:3px;color:{accent};">{subtitle}</div>
  <div id="num" style="font-size:112px;font-weight:950;line-height:1;margin:12px 0;">0</div>
  <div style="font-size:34px;font-weight:800;color:{muted};">{title}</div>
</div>
<script>
  window.renderAt = function(t, dur) {{
    const s = Math.min(1, Math.max(0, 1 - Math.exp(-7*t)*Math.cos(10*t)));
    const ex = Math.min(1, Math.max(0, (dur - t) / 0.18));
    const el = document.getElementById('card');
    el.style.opacity = s * ex;
    el.style.transform = `translateY(${{(1-s)*50}}px) scale(${{0.85+0.15*s}})`;
    const p = Math.min(1, t / Math.max(0.5, dur * 0.55));
    document.getElementById('num').textContent = Math.round(100 * (1 - Math.pow(1-p, 3))) + '%';
  }};
</script>"#,
            accent = spec.accent
        ),
        2 => format!(
            r#"<div id="card" style="position:absolute;left:64px;bottom:220px;background:{card_bg};color:{ink};border-left:14px solid {accent};border-radius:24px;padding:24px 34px;box-shadow:0 24px 60px rgba(0,0,0,0.26);max-width:78%;">
  <div style="font-size:20px;font-weight:900;letter-spacing:3px;color:{accent};">{subtitle}</div>
  <div style="font-size:44px;font-weight:950;margin-top:4px;">{title}</div>
</div>
<script>
  window.renderAt = function(t, dur) {{
    const s = Math.min(1, Math.max(0, 1 - Math.exp(-7.5*t)*Math.cos(11*t)));
    const ex = Math.min(1, Math.max(0, (dur - t) / 0.18));
    const el = document.getElementById('card');
    el.style.opacity = s * ex;
    el.style.transform = `translateX(${{(1-s)*-90}}px)`;
  }};
</script>"#,
            accent = spec.accent
        ),
        3 => format!(
            r#"<div id="card" style="width:78%;margin:auto;background:{card_bg};color:{ink};border:4px solid {border};border-radius:32px;padding:34px 40px;box-shadow:0 28px 70px rgba(0,0,0,0.26);">
  <div style="display:flex;justify-content:space-between;align-items:center;">
    <span style="font-size:24px;font-weight:900;color:{muted};">{title}</span>
    <span style="background:{accent};color:#FFF;padding:8px 18px;border-radius:999px;font-size:20px;font-weight:900;">{subtitle}</span>
  </div>
  <svg viewBox="0 0 600 180" style="width:100%;margin-top:18px;">
    <path id="line" d="M 16 156 C 140 144, 210 72, 330 68 C 440 64, 510 28, 584 18" stroke="{accent}" stroke-width="10" fill="none" stroke-linecap="round" stroke-dasharray="700" stroke-dashoffset="700"/>
  </svg>
</div>
<script>
  window.renderAt = function(t, dur) {{
    const s = Math.min(1, Math.max(0, 1 - Math.exp(-7*t)*Math.cos(10*t)));
    const ex = Math.min(1, Math.max(0, (dur - t) / 0.18));
    const el = document.getElementById('card');
    el.style.opacity = s * ex;
    el.style.transform = `scale(${{0.88+0.12*s}})`;
    const p = Math.min(1, Math.max(0, (t - 0.2) / Math.max(0.5, dur * 0.6)));
    document.getElementById('line').style.strokeDashoffset = 700 * (1 - (1 - Math.pow(1-p, 3)));
  }};
</script>"#,
            accent = spec.accent
        ),
        _ => format!(
            r#"<div id="card" style="width:80%;margin:auto;text-align:center;background:{card_bg};color:{ink};border:4px solid {border};border-radius:36px;padding:44px 48px;box-shadow:0 32px 80px rgba(0,0,0,0.3);">
  <div style="display:inline-block;background:{accent};color:#FFF;padding:10px 26px;border-radius:999px;font-size:24px;font-weight:900;letter-spacing:3px;">{subtitle}</div>
  <div style="font-size:74px;font-weight:950;line-height:1.03;margin-top:22px;letter-spacing:-1.5px;">{title}</div>
</div>
<script>
  window.renderAt = function(t, dur) {{
    const s = Math.min(1, Math.max(0, 1 - Math.exp(-7.5*t)*Math.cos(11*t)));
    const ex = Math.min(1, Math.max(0, (dur - t) / 0.18));
    const el = document.getElementById('card');
    el.style.opacity = s * ex;
    el.style.transform = `translateY(${{(1-s)*56}}px) scale(${{0.84+0.16*s}})`;
  }};
</script>"#,
            accent = spec.accent
        ),
    };

    format!(
        r#"<!DOCTYPE html>
<html><head><style>
* {{ box-sizing:border-box; margin:0; padding:0; }}
html, body {{
  width:{w}px; height:{h}px; overflow:hidden; background:{bg};
  display:flex; align-items:center; justify-content:center;
  font-family:'Segoe UI','Inter','Bahnschrift',sans-serif;
}}
</style></head>
<body>
{preset_html}
</body></html>"#,
        w = spec.width,
        h = spec.height,
        bg = bg,
        preset_html = preset_html
    )
}
