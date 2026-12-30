// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Concat contributors

//! Microsoft Edge neural text-to-speech via the `edge-tts` CLI/Python package.
//!
//! Zero local model weights required: synthesizes expressive neural voices into
//! a temporary MP3 and decodes via [`concat_media::AudioDecoder`] to 24 kHz mono
//! PCM WAV inside the project's `audio/` folder.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use concat_core::Halt;

/// Model identifier shown in Settings and the Speech pane.
pub const ID: &str = "edge-tts";
/// Output WAV sample rate.
pub const SAMPLE_RATE: u32 = 24_000;

/// One Microsoft Edge Neural voice entry.
pub struct EdgeVoice {
    /// Numeric voice identifier exposed in Concat's speaker list.
    pub id: i32,
    /// Internal key used by [`voice_by_key`].
    pub key: &'static str,
    /// Short language code (`en`, `hi`, `te`, ...).
    pub language: &'static str,
    /// Microsoft Edge neural voice short name (`en-US-AndrewMultilingualNeural`).
    pub short_name: &'static str,
    /// Display name shown in the Speech panel.
    pub display: &'static str,
    /// Language/accent detail shown beside the speaker name.
    pub detail: &'static str,
}

/// Curated catalog of high-quality Microsoft Edge Neural voices across popular languages.
pub const EDGE_VOICES: &[EdgeVoice] = &[
    EdgeVoice {
        id: 17000,
        key: "edge_en_us_andrew",
        language: "en",
        short_name: "en-US-AndrewMultilingualNeural",
        display: "Andrew (Edge Neural)",
        detail: "English (US) · Warm multilingual · male",
    },
    EdgeVoice {
        id: 17001,
        key: "edge_en_us_ava",
        language: "en",
        short_name: "en-US-AvaMultilingualNeural",
        display: "Ava (Edge Neural)",
        detail: "English (US) · Expressive multilingual · female",
    },
    EdgeVoice {
        id: 17002,
        key: "edge_en_us_brian",
        language: "en",
        short_name: "en-US-BrianMultilingualNeural",
        display: "Brian (Edge Neural)",
        detail: "English (US) · Casual narrator · male",
    },
    EdgeVoice {
        id: 17003,
        key: "edge_en_us_emma",
        language: "en",
        short_name: "en-US-EmmaMultilingualNeural",
        display: "Emma (Edge Neural)",
        detail: "English (US) · Clear studio · female",
    },
    EdgeVoice {
        id: 17004,
        key: "edge_en_us_guy",
        language: "en",
        short_name: "en-US-GuyNeural",
        display: "Guy (Edge Neural)",
        detail: "English (US) · Crisp creator · male",
    },
    EdgeVoice {
        id: 17005,
        key: "edge_en_us_jenny",
        language: "en",
        short_name: "en-US-JennyNeural",
        display: "Jenny (Edge Neural)",
        detail: "English (US) · Friendly natural · female",
    },
    EdgeVoice {
        id: 17006,
        key: "edge_en_gb_ryan",
        language: "en",
        short_name: "en-GB-RyanNeural",
        display: "Ryan (Edge Neural)",
        detail: "English (UK) · male",
    },
    EdgeVoice {
        id: 17007,
        key: "edge_en_gb_sonia",
        language: "en",
        short_name: "en-GB-SoniaNeural",
        display: "Sonia (Edge Neural)",
        detail: "English (UK) · female",
    },
    EdgeVoice {
        id: 17008,
        key: "edge_en_in_prabhat",
        language: "en",
        short_name: "en-IN-PrabhatNeural",
        display: "Prabhat (Edge Neural)",
        detail: "English (India) · male",
    },
    EdgeVoice {
        id: 17009,
        key: "edge_en_in_neerja",
        language: "en",
        short_name: "en-IN-NeerjaNeural",
        display: "Neerja (Edge Neural)",
        detail: "English (India) · female",
    },
    EdgeVoice {
        id: 17010,
        key: "edge_hi_in_madhur",
        language: "hi",
        short_name: "hi-IN-MadhurNeural",
        display: "Madhur (हिन्दी Edge)",
        detail: "Hindi (India) · male",
    },
    EdgeVoice {
        id: 17011,
        key: "edge_hi_in_swara",
        language: "hi",
        short_name: "hi-IN-SwaraNeural",
        display: "Swara (हिन्दी Edge)",
        detail: "Hindi (India) · female",
    },
    EdgeVoice {
        id: 17012,
        key: "edge_te_in_mohan",
        language: "te",
        short_name: "te-IN-MohanNeural",
        display: "Mohan (తెలుగు Edge)",
        detail: "Telugu (India) · male",
    },
    EdgeVoice {
        id: 17013,
        key: "edge_te_in_shruti",
        language: "te",
        short_name: "te-IN-ShrutiNeural",
        display: "Shruti (తెలుగు Edge)",
        detail: "Telugu (India) · female",
    },
    EdgeVoice {
        id: 17014,
        key: "edge_es_es_alvaro",
        language: "es",
        short_name: "es-ES-AlvaroNeural",
        display: "Alvaro (Edge Neural)",
        detail: "Spanish (Spain) · male",
    },
    EdgeVoice {
        id: 17015,
        key: "edge_es_es_elvira",
        language: "es",
        short_name: "es-ES-ElviraNeural",
        display: "Elvira (Edge Neural)",
        detail: "Spanish (Spain) · female",
    },
    EdgeVoice {
        id: 17016,
        key: "edge_es_mx_jorge",
        language: "es",
        short_name: "es-MX-JorgeNeural",
        display: "Jorge (Edge Neural)",
        detail: "Spanish (Mexico) · male",
    },
    EdgeVoice {
        id: 17017,
        key: "edge_fr_fr_henri",
        language: "fr",
        short_name: "fr-FR-HenriNeural",
        display: "Henri (Edge Neural)",
        detail: "French · male",
    },
    EdgeVoice {
        id: 17018,
        key: "edge_fr_fr_denise",
        language: "fr",
        short_name: "fr-FR-DeniseNeural",
        display: "Denise (Edge Neural)",
        detail: "French · female",
    },
    EdgeVoice {
        id: 17019,
        key: "edge_de_de_conrad",
        language: "de",
        short_name: "de-DE-ConradNeural",
        display: "Conrad (Edge Neural)",
        detail: "German · male",
    },
    EdgeVoice {
        id: 17020,
        key: "edge_de_de_katja",
        language: "de",
        short_name: "de-DE-KatjaNeural",
        display: "Katja (Edge Neural)",
        detail: "German · female",
    },
    EdgeVoice {
        id: 17021,
        key: "edge_ja_jp_keita",
        language: "ja",
        short_name: "ja-JP-KeitaNeural",
        display: "Keita (Edge Neural)",
        detail: "Japanese · male",
    },
    EdgeVoice {
        id: 17022,
        key: "edge_ja_jp_nanami",
        language: "ja",
        short_name: "ja-JP-NanamiNeural",
        display: "Nanami (Edge Neural)",
        detail: "Japanese · female",
    },
    EdgeVoice {
        id: 17023,
        key: "edge_pt_br_antonio",
        language: "pt",
        short_name: "pt-BR-AntonioNeural",
        display: "Antonio (Edge Neural)",
        detail: "Portuguese (Brazil) · male",
    },
    EdgeVoice {
        id: 17024,
        key: "edge_pt_br_francisca",
        language: "pt",
        short_name: "pt-BR-FranciscaNeural",
        display: "Francisca (Edge Neural)",
        detail: "Portuguese (Brazil) · female",
    },
    EdgeVoice {
        id: 17025,
        key: "edge_ar_sa_hamed",
        language: "ar",
        short_name: "ar-SA-HamedNeural",
        display: "Hamed (Edge Neural)",
        detail: "Arabic · male",
    },
    EdgeVoice {
        id: 17026,
        key: "edge_ar_sa_zariyah",
        language: "ar",
        short_name: "ar-SA-ZariyahNeural",
        display: "Zariyah (Edge Neural)",
        detail: "Arabic · female",
    },
];

#[derive(Clone, Copy, Debug)]
enum Runner {
    Direct,
    Python,
    PyLauncher,
    Python3,
}

static CACHED_RUNNER: Mutex<Option<Option<Runner>>> = Mutex::new(None);

fn command_for(runner: Runner) -> Command {
    let mut cmd = match runner {
        Runner::Direct => Command::new("edge-tts"),
        Runner::Python => {
            let mut c = Command::new("python");
            c.args(["-m", "edge_tts"]);
            c
        }
        Runner::PyLauncher => {
            let mut c = Command::new("py");
            c.args(["-m", "edge_tts"]);
            c
        }
        Runner::Python3 => {
            let mut c = Command::new("python3");
            c.args(["-m", "edge_tts"]);
            c
        }
    };
    // Use a per-editor wheel when supplied, without installing into the
    // user's Python environment or letting a project shadow the package.
    if !matches!(runner, Runner::Direct)
        && let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let wheel = dir.join("edge_tts-7.4.3-py3-none-any.whl");
        if wheel.is_file() {
            cmd.env("PYTHONPATH", wheel).env("PYTHONSAFEPATH", "1").current_dir(dir);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

fn detect_runner() -> Option<Runner> {
    if let Ok(guard) = CACHED_RUNNER.lock()
        && let Some(cached) = *guard
    {
        return cached;
    }
    let found = [
        Runner::Python,
        Runner::PyLauncher,
        Runner::Python3,
        Runner::Direct,
    ]
    .into_iter()
    .find(|&runner| {
        command_for(runner)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    });
    if let Ok(mut guard) = CACHED_RUNNER.lock() {
        *guard = Some(found);
    }
    found
}

/// Returns `true` when `edge-tts` CLI / Python module is runnable on this machine.
pub fn available() -> bool {
    detect_runner().is_some()
}

/// Ensures `edge-tts` is installed via `pip install --upgrade edge-tts` when missing.
pub fn install() -> Result<(), Halt> {
    if available() {
        return Ok(());
    }
    for py in ["python", "py", "python3"] {
        let mut cmd = Command::new(py);
        cmd.args(["-m", "pip", "install", "--upgrade", "edge-tts"]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        if let Ok(out) = cmd.output()
            && out.status.success()
        {
            if let Ok(mut guard) = CACHED_RUNNER.lock() {
                *guard = None;
            }
            if available() {
                return Ok(());
            }
        }
    }
    Err(Halt::Failed(
        "could not find or install Python edge-tts (run `pip install edge-tts`)".to_owned(),
    ))
}

/// Finds an [`EdgeVoice`] by its numeric id.
pub fn voice_by_id(id: i32) -> Option<&'static EdgeVoice> {
    EDGE_VOICES.iter().find(|v| v.id == id)
}

/// Finds an [`EdgeVoice`] by its internal key (such as `"edge_en_us_andrew"`).
pub fn voice_by_key(key: &str) -> Option<&'static EdgeVoice> {
    EDGE_VOICES.iter().find(|v| v.key == key)
}

/// Formats a speed multiplier (`0.5..=2.0`) as an Edge TTS `--rate` percentage string.
pub fn format_rate(speed: f32) -> String {
    let pct = ((speed.clamp(0.5, 2.0) - 1.0) * 100.0).round() as i32;
    if pct >= 0 {
        format!("+{pct}%")
    } else {
        format!("{pct}%")
    }
}

struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Synthesizes `text` using Microsoft Edge TTS into 24 kHz mono `f32` samples.
pub fn speak(
    voice_id: i32,
    text: &str,
    speed: f32,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(f32),
) -> Result<Vec<f32>, Halt> {
    let runner = detect_runner().ok_or_else(|| {
        Halt::Failed("edge-tts is not available (install with `pip install edge-tts`)".to_owned())
    })?;
    let voice = voice_by_id(voice_id)
        .ok_or_else(|| Halt::Failed(format!("unknown Edge TTS voice {voice_id}")))?;
    if cancel.load(Ordering::Relaxed) {
        return Err(Halt::Cancelled);
    }

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_dir = std::env::temp_dir();
    let txt_path = tmp_dir.join(format!("concat-edge-tts-{}-{stamp}.txt", std::process::id()));
    let mp3_path = tmp_dir.join(format!("concat-edge-tts-{}-{stamp}.mp3", std::process::id()));
    let _guard_txt = TempFile(txt_path.clone());
    let _guard_mp3 = TempFile(mp3_path.clone());

    std::fs::write(&txt_path, text.as_bytes())
        .map_err(|e| Halt::Failed(format!("could not write temporary Edge TTS script: {e}")))?;

    let rate = format_rate(speed);
    progress(0.15);
    let mut child = command_for(runner)
        .env("PYTHONUTF8", "1")
        .args(["--voice", voice.short_name])
        .arg(format!("--rate={rate}"))
        .args(["--file"])
        .arg(&txt_path)
        .args(["--write-media"])
        .arg(&mp3_path)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| Halt::Failed(format!("could not start edge-tts: {e}")))?;

    // A Python traceback can fill a Windows pipe before the child exits.
    let stderr = child.stderr.take().expect("piped stderr");
    let reader = std::thread::spawn(move || {
        use std::io::Read;
        let mut tail = Vec::new();
        let mut stream = stderr;
        let mut buf = [0u8; 4096];
        while let Ok(n) = stream.read(&mut buf) {
            if n == 0 { break; }
            tail.extend_from_slice(&buf[..n]);
            tail.drain(..tail.len().saturating_sub(8192));
        }
        String::from_utf8_lossy(&tail).lines().rev()
            .find(|line| !line.trim().is_empty()).unwrap_or("").to_owned()
    });
    let started = std::time::Instant::now();
    loop {
        let cancelled = cancel.load(Ordering::Relaxed);
        if cancelled || started.elapsed() > Duration::from_secs(120 + text.len() as u64 / 10) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(if cancelled { Halt::Cancelled } else {
                Halt::Failed("Edge TTS timed out. Check your internet connection and retry.".into())
            });
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    let reason = reader.join().unwrap_or_default();
                    if reason.contains("403") {
                        return Err(Halt::Failed("Microsoft rejected the Edge TTS connection (403). Check your system clock, network and Edge TTS version.".into()));
                    }
                    let reason = reason.split("url=").next().unwrap_or_default();
                    return Err(Halt::Failed(format!("Edge TTS failed ({status}). Check internet and voice availability. {reason}")));
                }
                break;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Halt::Failed(format!("edge-tts wait error: {e}")));
            }
        }
    }

    progress(0.8);
    let options = concat_media::AudioOptions {
        rate: SAMPLE_RATE,
        channels: 1,
        format: concat_media::SampleFormat::F32,
        ..Default::default()
    };
    let mut decoder = concat_media::AudioDecoder::open(&mp3_path, &options)
        .map_err(|e| Halt::Failed(format!("could not decode Edge TTS audio: {e}")))?;
    let samples = decoder
        .collect_f32()
        .map_err(|e| Halt::Failed(format!("could not decode Edge TTS samples: {e}")))?;
    if samples.is_empty() {
        return Err(Halt::Failed("Edge TTS produced empty audio".to_owned()));
    }
    progress(1.0);
    Ok(samples)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_lookup_and_rate_formatting() {
        assert_eq!(format_rate(1.0), "+0%");
        assert_eq!(format_rate(1.25), "+25%");
        assert_eq!(format_rate(0.75), "-25%");
        assert_eq!(format_rate(2.0), "+100%");
        assert_eq!(format_rate(0.5), "-50%");

        let andrew = voice_by_id(17000).expect("default edge voice");
        assert_eq!(andrew.short_name, "en-US-AndrewMultilingualNeural");
        assert_eq!(voice_by_key(andrew.key).map(|v| v.id), Some(17000));
        assert!(EDGE_VOICES.iter().all(|v| voice_by_id(v.id).is_some()));
    }
}
