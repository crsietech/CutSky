// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! NLE timeline interchange: CMX 3600 `.edl`, OpenTimelineIO `.otio` JSON,
//! and Final Cut Pro XML `.fcpxml` export, plus `.edl` and `.otio` import.
//!
//! All times convert between Concat's integer [`Tick`]s and frame/rational
//! representations without loss at common frame rates.

use std::path::Path;

use concat_doc::model::{Content, MediaId, Model};
use concat_doc::{TICKS_PER_SECOND, Tick};
use serde_json::{Value, json};

/// One flattened video/audio cut entry for interchange.
#[derive(Clone, Debug, PartialEq)]
pub struct Cut {
    /// One-based edit event number.
    pub index: usize,
    /// CMX 3600 eight-character reel identifier.
    pub reel: String,
    /// Display clip/file name.
    pub name: String,
    /// Source file path on disk.
    pub path: String,
    /// True when the cut comes from an audio-only media item.
    pub is_audio: bool,
    /// One-based track number in the active sequence.
    pub track: usize,
    /// Source in-point tick.
    pub src_in: Tick,
    /// Source out-point tick.
    pub src_out: Tick,
    /// Record (timeline) in-point tick.
    pub rec_in: Tick,
    /// Record (timeline) out-point tick.
    pub rec_out: Tick,
    /// Playback speed ratio (`1.0` for normal speed).
    pub speed: f64,
}

/// One clip read back from an `.edl` or `.otio` file.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportedCut {
    /// Clip name or reel label.
    pub name: String,
    /// Resolved local path, when present in the file.
    pub path: Option<String>,
    /// Source in-point in seconds.
    pub src_in_secs: f64,
    /// Source out-point in seconds.
    pub src_out_secs: f64,
    /// Record (timeline) in-point in seconds.
    pub rec_in_secs: f64,
    /// Record (timeline) out-point in seconds.
    pub rec_out_secs: f64,
}

/// Extracts ordered timeline cuts from the active sequence of `doc`.
pub fn cuts_of(doc: &Model) -> (String, f64, Vec<Cut>) {
    let Some((seq_id, seq)) = doc.sequences.rows().iter().next() else {
        return ("Concat".to_owned(), 30.0, Vec::new());
    };
    let fps = {
        let f = seq.frame.rate.display_per_second();
        if f.is_finite() && f > 0.0 { f } else { 30.0 }
    };
    let title = if seq.name.trim().is_empty() {
        "Concat".to_owned()
    } else {
        seq.name.clone()
    };
    let lane_order: Vec<_> = doc
        .lanes
        .rows()
        .iter()
        .filter(|(_, lane)| lane.sequence == seq_id)
        .map(|(id, _)| id)
        .collect();
    let mut cuts = Vec::new();
    for item in doc.items.rows().values() {
        let Content::Media(media_cut) = &item.content else {
            continue;
        };
        let Some(media) = doc.media.get(media_cut.media) else {
            continue;
        };
        let track = lane_order
            .iter()
            .position(|lane_id| *lane_id == item.lane)
            .map_or(1, |idx| idx + 1);
        let speed = media_cut.time.pace_at(Tick::ZERO).unwrap_or(1.0);
        let rec_in = item.start;
        let rec_out = item.end().unwrap_or(rec_in);
        let src_in = media_cut.time.source_at(Tick::ZERO).unwrap_or(Tick::ZERO);
        let src_len = ((rec_out - rec_in).get() as f64 * speed.abs()).round() as i64;
        let src_out = Tick::new(src_in.get().saturating_add(src_len.max(1)));
        let stem = Path::new(&media.path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("clip");
        let reel = make_reel(stem, cuts.len() + 1);
        cuts.push(Cut {
            index: 0,
            reel,
            name: stem.to_owned(),
            path: media.path.clone(),
            is_audio: matches!(media.kind, concat_doc::model::MediaKind::Audio),
            track,
            src_in,
            src_out,
            rec_in,
            rec_out,
            speed,
        });
    }
    cuts.sort_by_key(|c| (c.rec_in.get(), c.track));
    for (i, cut) in cuts.iter_mut().enumerate() {
        cut.index = i + 1;
    }
    (title, fps, cuts)
}

fn make_reel(stem: &str, idx: usize) -> String {
    let cleaned: String = stem
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect::<String>()
        .to_ascii_uppercase();
    if cleaned.is_empty() {
        format!("AX{idx:06}")
    } else {
        format!("{cleaned:<8}")
    }
}

fn smpte(tick: Tick, fps: f64) -> String {
    let base = fps.round().max(1.0) as i64;
    let total_frames = ((tick.get().max(0) as f64 / TICKS_PER_SECOND as f64) * fps).round() as i64;
    let ff = total_frames % base;
    let total_s = total_frames / base;
    let ss = total_s % 60;
    let mm = (total_s / 60) % 60;
    let hh = total_s / 3600;
    format!("{hh:02}:{mm:02}:{ss:02}:{ff:02}")
}

fn parse_smpte(tc: &str, fps: f64) -> Option<f64> {
    let mut parts = tc.trim().split([':', ';']);
    let hh: f64 = parts.next()?.parse().ok()?;
    let mm: f64 = parts.next()?.parse().ok()?;
    let ss: f64 = parts.next()?.parse().ok()?;
    let ff: f64 = parts.next()?.parse().ok()?;
    Some(hh * 3600.0 + mm * 60.0 + ss + ff / fps.max(1.0))
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn file_url(path: &str) -> String {
    let norm = path.replace('\\', "/");
    if norm.starts_with("file://") {
        norm
    } else if norm.len() >= 2 && norm.as_bytes()[1] == b':' {
        format!("file:///{norm}")
    } else {
        format!("file://{norm}")
    }
}

/// Writes cuts as CMX 3600 `.edl`.
pub fn write_edl(title: &str, fps: f64, cuts: &[Cut]) -> String {
    let mut out = format!("TITLE: {}\nFCM: NON-DROP FRAME\n\n", title.trim());
    for cut in cuts {
        let track = if cut.is_audio { "A" } else { "V" };
        out.push_str(&format!(
            "{:03}  {} {:<5} C        {} {} {} {}\n",
            cut.index,
            cut.reel,
            track,
            smpte(cut.src_in, fps),
            smpte(cut.src_out, fps),
            smpte(cut.rec_in, fps),
            smpte(cut.rec_out, fps),
        ));
        if (cut.speed - 1.0).abs() > 0.001 {
            out.push_str(&format!(
                "M2   {} {:>5.1}                {}\n",
                cut.reel,
                cut.speed * fps,
                smpte(cut.src_in, fps),
            ));
        }
        out.push_str(&format!("* FROM CLIP NAME: {}\n", cut.name));
        out.push_str(&format!("* SOURCE FILE: {}\n\n", cut.path));
    }
    out
}

/// Writes cuts as OpenTimelineIO `.otio` JSON (`Timeline.1`).
pub fn write_otio(title: &str, fps: f64, cuts: &[Cut]) -> String {
    let rt = |t: Tick| {
        let secs = t.get().max(0) as f64 / TICKS_PER_SECOND as f64;
        json!({
            "OTIO_SCHEMA": "RationalTime.1",
            "rate": fps,
            "value": (secs * fps).round()
        })
    };
    let tr = |start: Tick, end: Tick| {
        let dur = Tick::new((end - start).get().max(1));
        json!({
            "OTIO_SCHEMA": "TimeRange.1",
            "start_time": rt(start),
            "duration": rt(dur)
        })
    };
    let to_clip = |cut: &Cut| {
        json!({
            "OTIO_SCHEMA": "Clip.1",
            "name": cut.name,
            "source_range": tr(cut.src_in, cut.src_out),
            "media_reference": {
                "OTIO_SCHEMA": "ExternalReference.1",
                "target_url": file_url(&cut.path),
                "available_range": tr(Tick::new(0), cut.src_out)
            }
        })
    };
    let video_items: Vec<Value> = cuts.iter().filter(|c| !c.is_audio).map(to_clip).collect();
    let audio_items: Vec<Value> = cuts.iter().filter(|c| c.is_audio).map(to_clip).collect();
    let timeline = json!({
        "OTIO_SCHEMA": "Timeline.1",
        "name": title,
        "tracks": {
            "OTIO_SCHEMA": "Stack.1",
            "name": "tracks",
            "children": [
                { "OTIO_SCHEMA": "Track.1", "name": "V1", "kind": "Video", "children": video_items },
                { "OTIO_SCHEMA": "Track.1", "name": "A1", "kind": "Audio", "children": audio_items }
            ]
        }
    });
    serde_json::to_string_pretty(&timeline).unwrap_or_else(|_| "{}".to_owned())
}

/// Writes cuts as FCPXML 1.9 `.fcpxml`.
pub fn write_fcpxml(title: &str, fps: f64, width: u32, height: u32, cuts: &[Cut]) -> String {
    let fps_int = fps.round().max(1.0) as i64;
    let total_end = cuts
        .iter()
        .map(|c| c.rec_out.get())
        .max()
        .unwrap_or(0)
        .max(0);
    let fcpx_t = |t: Tick| {
        let frames = ((t.get().max(0) as f64 / TICKS_PER_SECOND as f64) * fps).round() as i64;
        format!("{frames}/{fps_int}s")
    };
    let mut resources = format!(
        "    <format id=\"r1\" name=\"FFVideoFormat{}p{fps_int}\" frameDuration=\"1/{fps_int}s\" width=\"{width}\" height=\"{height}\"/>\n",
        height
    );
    let mut assets = std::collections::BTreeMap::<String, String>::new();
    for cut in cuts {
        if !assets.contains_key(&cut.path) {
            let id = format!("r{}", assets.len() + 2);
            resources.push_str(&format!(
                "    <asset id=\"{id}\" name=\"{}\" src=\"{}\" hasVideo=\"{}\" hasAudio=\"1\"/>\n",
                xml_escape(&cut.name),
                xml_escape(&file_url(&cut.path)),
                if cut.is_audio { "0" } else { "1" }
            ));
            assets.insert(cut.path.clone(), id);
        }
    }
    let mut spine = String::new();
    for cut in cuts.iter().filter(|c| !c.is_audio) {
        let ref_id = assets.get(&cut.path).map(String::as_str).unwrap_or("r2");
        let dur = Tick::new((cut.rec_out - cut.rec_in).get().max(1));
        spine.push_str(&format!(
            "            <asset-clip name=\"{}\" ref=\"{ref_id}\" offset=\"{}\" start=\"{}\" duration=\"{}\"/>\n",
            xml_escape(&cut.name),
            fcpx_t(cut.rec_in),
            fcpx_t(cut.src_in),
            fcpx_t(dur)
        ));
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE fcpxml>\n\
         <fcpxml version=\"1.9\">\n\
         \x20 <resources>\n{resources}\x20 </resources>\n\
         \x20 <library>\n\
         \x20   <event name=\"{}\">\n\
         \x20     <project name=\"{}\">\n\
         \x20       <sequence format=\"r1\" duration=\"{}\">\n\
         \x20         <spine>\n{spine}\x20         </spine>\n\
         \x20       </sequence>\n\
         \x20     </project>\n\
         \x20   </event>\n\
         \x20 </library>\n\
         </fcpxml>\n",
        xml_escape(title),
        xml_escape(title),
        fcpx_t(Tick::new(total_end))
    )
}

/// Dispatches export format by `path` extension (`.edl`, `.otio`, `.fcpxml`).
pub fn write_for_path(path: &Path, title: &str, fps: f64, width: u32, height: u32, cuts: &[Cut]) -> String {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("otio") => write_otio(title, fps, cuts),
        Some("fcpxml" | "xml") => write_fcpxml(title, fps, width, height, cuts),
        _ => write_edl(title, fps, cuts),
    }
}

/// Parses CMX 3600 `.edl` edit lines and `* FROM CLIP NAME:` / `* SOURCE FILE:` comments.
pub fn parse_edl(text: &str, fps: f64) -> Vec<ImportedCut> {
    let mut out = Vec::<ImportedCut>::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(name) = trimmed.strip_prefix("* FROM CLIP NAME:") {
            if let Some(last) = out.last_mut() {
                last.name = name.trim().to_owned();
            }
            continue;
        }
        if let Some(src) = trimmed.strip_prefix("* SOURCE FILE:") {
            if let Some(last) = out.last_mut() {
                last.path = Some(src.trim().to_owned());
            }
            continue;
        }
        let toks: Vec<&str> = trimmed.split_whitespace().collect();
        if toks.len() >= 8 && toks[0].chars().all(|c| c.is_ascii_digit()) {
            let Some(src_in) = parse_smpte(toks[4], fps) else { continue };
            let Some(src_out) = parse_smpte(toks[5], fps) else { continue };
            let Some(rec_in) = parse_smpte(toks[6], fps) else { continue };
            let Some(rec_out) = parse_smpte(toks[7], fps) else { continue };
            out.push(ImportedCut {
                name: toks[1].to_owned(),
                path: None,
                src_in_secs: src_in,
                src_out_secs: src_out,
                rec_in_secs: rec_in,
                rec_out_secs: rec_out,
            });
        }
    }
    out
}

/// Parses OpenTimelineIO `.otio` JSON clip ranges and `target_url` paths.
pub fn parse_otio(text: &str) -> Result<Vec<ImportedCut>, String> {
    let val: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let rt_secs = |node: Option<&Value>| -> f64 {
        let Some(node) = node else { return 0.0 };
        let value = node.get("value").and_then(Value::as_f64).unwrap_or(0.0);
        let rate = node.get("rate").and_then(Value::as_f64).unwrap_or(30.0);
        if rate > 0.0 { value / rate } else { 0.0 }
    };
    let tracks = val
        .pointer("/tracks/children")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    for track in tracks {
        let mut cursor = 0.0;
        let children = track
            .get("children")
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        for item in children {
            let schema = item.get("OTIO_SCHEMA").and_then(Value::as_str).unwrap_or("");
            let range = item.get("source_range");
            let start = rt_secs(range.and_then(|r| r.get("start_time")));
            let dur = rt_secs(range.and_then(|r| r.get("duration")));
            if schema.starts_with("Clip") {
                let raw_url = item
                    .pointer("/media_reference/target_url")
                    .and_then(Value::as_str)
                    .map(|u| {
                        u.strip_prefix("file:///")
                            .or_else(|| u.strip_prefix("file://"))
                            .unwrap_or(u)
                            .to_owned()
                    });
                out.push(ImportedCut {
                    name: item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("clip")
                        .to_owned(),
                    path: raw_url,
                    src_in_secs: start,
                    src_out_secs: start + dur,
                    rec_in_secs: cursor,
                    rec_out_secs: cursor + dur,
                });
            }
            cursor += dur;
        }
    }
    Ok(out)
}

/// Silence warning for unused import on empty helper configs.
#[allow(dead_code)]
fn _unused(_: MediaId) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edl_otio_and_fcpxml_round_trip() {
        let cuts = vec![Cut {
            index: 1,
            reel: "CLIP1   ".into(),
            name: "intro.mp4".into(),
            path: "C:\\videos\\intro.mp4".into(),
            is_audio: false,
            track: 1,
            src_in: Tick::new(0),
            src_out: Tick::new(TICKS_PER_SECOND * 3),
            rec_in: Tick::new(0),
            rec_out: Tick::new(TICKS_PER_SECOND * 3),
            speed: 1.0,
        }];
        let edl = write_edl("Demo", 30.0, &cuts);
        let parsed_edl = parse_edl(&edl, 30.0);
        assert_eq!(parsed_edl.len(), 1);
        assert_eq!(parsed_edl[0].name, "intro.mp4");
        assert_eq!(parsed_edl[0].path.as_deref(), Some("C:\\videos\\intro.mp4"));
        assert!((parsed_edl[0].rec_out_secs - 3.0).abs() < 0.05);

        let otio = write_otio("Demo", 30.0, &cuts);
        let parsed_otio = parse_otio(&otio).expect("valid otio");
        assert_eq!(parsed_otio.len(), 1);
        assert_eq!(parsed_otio[0].name, "intro.mp4");
        assert!((parsed_otio[0].src_out_secs - 3.0).abs() < 0.05);

        let xml = write_fcpxml("Demo", 30.0, 1920, 1080, &cuts);
        assert!(xml.contains("<fcpxml version=\"1.9\">"));
        assert!(xml.contains("name=\"intro.mp4\""));
    }
}
