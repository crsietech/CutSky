// SPDX-License-Identifier: AGPL-3.0-or-later
//! Dialogue scripts are validated before loading a voice. Each turn is
//! synthesized separately and joined in order into one project WAV.
use crate::tts::{SpeakRequest, SpeakResult, wav_bytes};
use concat_core::Halt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Parse one numbered speaker per nonempty line. Preserve colons in speech.
pub fn parse(script: &str, count: usize) -> Result<Vec<(usize, String)>, String> {
    let mut turns = Vec::new();
    for (i, line) in script.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let error = || {
            format!(
                "Line {} needs a speaker from 1 to {count} and words, e.g. 1: Hello",
                i + 1
            )
        };
        let (role, text) = line.split_once(':').ok_or_else(error)?;
        let index = role
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|n| *n > 0 && *n <= count)
            .ok_or_else(error)?;
        if text.trim().is_empty() {
            return Err(error());
        }
        turns.push((index - 1, text.trim().into()));
    }
    if turns.is_empty() {
        return Err("Enter a dialogue first.".into());
    }
    Ok(turns)
}

struct Partial(PathBuf);
impl Drop for Partial {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Consume freshly synthesized temporary turns, resampling to a common rate.
/// The callback must return a new, disposable WAV belonging to this request.
pub fn generate(
    requests: &[SpeakRequest],
    gap_ms: u32,
    cancel: &AtomicBool,
    mut speak: impl FnMut(usize, &SpeakRequest) -> Result<SpeakResult, Halt>,
) -> Result<SpeakResult, Halt> {
    use std::io::{Seek, SeekFrom, Write};
    let first = requests
        .first()
        .ok_or_else(|| Halt::from("Empty dialogue"))?;
    let audio = Path::new(&first.project).join("audio");
    if !concat_host::projects::is_project(Path::new(&first.project)) {
        return Err(Halt::from("Open a project first"));
    }
    std::fs::create_dir_all(&audio).map_err(|e| Halt::from(e.to_string()))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let target = audio.join(format!("dialogue-{stamp}.wav"));
    let path = target.with_extension("partial");
    let io = |e: std::io::Error| Halt::from(e.to_string());
    let file = std::fs::File::create_new(&path).map_err(io)?;
    let temp = Partial(path);
    let mut file = file;
    let rate = 24000;
    let options = concat_media::AudioOptions {
        rate,
        channels: 1,
        format: concat_media::SampleFormat::F32,
        ..Default::default()
    };
    let silence = vec![0u8; gap_ms.min(3000) as usize * 48];
    file.write_all(&wav_bytes(&[], rate)).map_err(io)?;
    for (i, request) in requests.iter().enumerate() {
        if cancel.load(Ordering::Acquire) {
            return Err(Halt::Cancelled);
        }
        let spoken = speak(i, request).map_err(|e| match e {
            Halt::Cancelled => Halt::Cancelled,
            Halt::Failed(s) => Halt::Failed(format!("Dialogue turn {} failed: {s}", i + 1)),
        })?;
        let part = PathBuf::from(spoken.path);
        if part.parent() != Some(audio.as_path())
            || !part
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("speech-"))
        {
            return Err(Halt::from("Unexpected speech output path"));
        }
        let part = Partial(part);
        if cancel.load(Ordering::Acquire) {
            return Err(Halt::Cancelled);
        }
        let pcm = concat_media::AudioDecoder::open(&part.0, &options)
            .and_then(|mut d| d.collect_f32())
            .map_err(|e| Halt::from(e.to_string()))?;
        if pcm.is_empty() {
            return Err(Halt::from("A speaker returned empty audio"));
        }
        if i != 0 {
            file.write_all(&silence).map_err(io)?;
        }
        file.write_all(&wav_bytes(&pcm, rate)[44..]).map_err(io)?;
    }
    let bytes = u32::try_from(file.stream_position().map_err(io)? - 44)
        .ok()
        .filter(|n| *n <= u32::MAX - 36)
        .ok_or_else(|| Halt::from("Dialogue exceeds the WAV size limit"))?;
    file.seek(SeekFrom::Start(4)).map_err(io)?;
    file.write_all(&(bytes + 36).to_le_bytes()).map_err(io)?;
    file.seek(SeekFrom::Start(40)).map_err(io)?;
    file.write_all(&bytes.to_le_bytes()).map_err(io)?;
    file.flush().map_err(io)?;
    drop(file);
    if cancel.load(Ordering::Acquire) {
        return Err(Halt::Cancelled);
    }
    std::fs::rename(&temp.0, &target).map_err(io)?;
    Ok(SpeakResult {
        path: target.to_string_lossy().into_owned(),
        duration: f64::from(bytes) / 48000.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dialogue_preserves_order_and_languages() {
        assert_eq!(
            parse("1: Hello!\n\n2: నమస్కారం\n1: Time: 5", 2).unwrap(),
            vec![
                (0, "Hello!".into()),
                (1, "నమస్కారం".into()),
                (0, "Time: 5".into())
            ]
        );
        for bad in ["", "hello", "0: hi", "3: hi", "2:  "] {
            assert!(parse(bad, 2).is_err());
        }
    }
    #[test]
    #[ignore = "requires installed English Pocket voices and a scratch project"]
    fn dialogue_pocket() {
        let project = std::env::var("CONCAT_DIALOGUE_PROJECT").unwrap();
        let dirs = concat_host::AppDirs::locate().unwrap();
        let engine = crate::tts::Speech::new();
        let requests: Vec<_> = parse("1: Are you ready?\n2: Yes, let's go!", 2)
            .unwrap()
            .into_iter()
            .map(|(id, text)| SpeakRequest {
                model_id: crate::tts::POCKET_ID.into(),
                voice: 4000 + id as i32,
                text,
                speed: 1.0,
                reference: None,
                ref_text: None,
                project: project.clone(),
            })
            .collect();
        let mut durations = vec![];
        let output = generate(&requests, 250, &AtomicBool::new(false), |_, r| {
            let s = engine.speak(&dirs, r, |_| {})?;
            durations.push(s.duration);
            Ok(s)
        })
        .unwrap();
        assert_eq!(durations.len(), 2);
        assert!((output.duration - durations.iter().sum::<f64>() - 0.25).abs() < 0.02);
        println!("{} {} seconds", output.path, output.duration);
    }
}
