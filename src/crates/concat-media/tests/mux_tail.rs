// SPDX-License-Identifier: AGPL-3.0-or-later
//! The last decoded B-frame can have an earlier timestamp than a preceding frame.
use std::path::Path;
use std::process::Command;

fn audio_duration(path: &Path) -> f64 {
    let result = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=duration",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(result.status.success());
    String::from_utf8(result.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

#[test]
#[ignore = "requires FFmpeg CLI with libx264 and ffprobe"]
fn b_frames_keep_the_final_audio_packets() {
    let root = tempfile::tempdir().unwrap();
    let input = root.path().join("input.mp4");
    let output = root.path().join("output.mp4");
    let status = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=24:duration=4",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=4",
            "-c:v",
            "libx264",
            "-x264-params",
            "bframes=3:b-adapt=0:b-pyramid=none",
            "-c:a",
            "aac",
        ])
        .arg(&input)
        .status()
        .unwrap();
    assert!(status.success());
    concat_media::audio::mux(&input, &input, &output).unwrap();
    let delta = audio_duration(&input) - audio_duration(&output);
    assert!(delta.abs() < 0.022, "audio duration changed by {delta}s");
}
