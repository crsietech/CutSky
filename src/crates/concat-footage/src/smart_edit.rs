// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Smart editing automation helpers that complement `pauses`, `fillers`,
//! `moments`, `shots`, `diarize`, and `reframe`:
//!
//! - **Repeated sentence detection** (normalized token Jaccard similarity)
//! - **Automatic chapter generation** (YouTube-valid `00:00`+ chapters)
//! - **B-roll cutaway suggestions** (long talking-head span detection)
//! - **Shorts & Reels planner** (`15`, `30`, `45`, `60` s sentence-safe clips
//!   with opening hook detection, *estimated* engagement score, suggested title,
//!   and hashtags — never claiming guaranteed virality).

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

/// One timed transcript sentence/segment in source seconds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptSpan {
    /// Segment start time in seconds.
    pub start: f64,
    /// Segment end time in seconds.
    pub end: f64,
    /// Segment text.
    pub text: String,
}

/// A flagged pair of repeated sentences (e.g. retakes / stumbled restarts).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepeatedTake {
    /// Index of the earlier sentence.
    pub first_index: usize,
    /// Index of the repeated later sentence.
    pub repeat_index: usize,
    /// Token Jaccard similarity (`0..=1`).
    pub similarity: f32,
    /// Suggested range to remove (defaults to the earlier stumble).
    pub remove_start: f64,
    /// End of the suggested range to remove.
    pub remove_end: f64,
}

/// An auto-generated chapter marker starting at `00:00`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chapter {
    /// Chapter start time in seconds.
    pub start: f64,
    /// Human-readable chapter title.
    pub title: String,
}

/// A suggested cutaway B-roll window on a long uninterrupted talking-head span.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BRollCue {
    /// Suggested insert start time in seconds.
    pub start: f64,
    /// Suggested insert end time in seconds.
    pub end: f64,
    /// Suggested search query derived from spoken keywords.
    pub query: String,
}

/// A candidate short-form clip planned for `15`, `30`, `45`, or `60` seconds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortCandidate {
    /// Target duration bucket in seconds (`15`, `30`, `45`, or `60`).
    pub bucket_seconds: u32,
    /// Clip start time in seconds (aligned to a sentence boundary).
    pub start: f64,
    /// Clip end time in seconds (aligned to a sentence boundary).
    pub end: f64,
    /// Opening line used as hook.
    pub hook: String,
    /// Suggested title derived from the hook/keywords.
    pub suggested_title: String,
    /// Suggested hashtags derived from top keywords.
    pub hashtags: Vec<String>,
    /// Heuristic *estimated* engagement score (`0..=100`, not guaranteed virality).
    pub estimated_score: u8,
}

const STOP: &[&str] = &[
    "the", "and", "for", "with", "that", "this", "from", "have", "your", "just", "about", "what",
    "when", "where", "which", "there", "their", "they", "them", "will", "would", "could", "should",
    "been", "were", "into", "over", "also", "more", "very", "like", "then", "than", "some", "here",
    "are", "was", "you", "our", "but", "not", "all", "can", "out", "one", "two",
];

fn tokens(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .map(|w| w.to_lowercase())
        .filter(|w| w.chars().count() >= 2)
        .collect()
}

fn keywords(text: &str, max_count: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw in text.split(|c: char| !c.is_alphanumeric()) {
        let low = raw.to_lowercase();
        if low.chars().count() < 4 || STOP.contains(&low.as_str()) {
            continue;
        }
        if seen.insert(low.clone()) {
            out.push(low);
            if out.len() >= max_count {
                break;
            }
        }
    }
    out
}

/// Detects repeated sentences (retakes / restarts) within a sliding window of
/// `lookahead` segments where normalized token Jaccard similarity meets
/// `min_similarity` (typical `0.65`).
pub fn detect_repeated_sentences(
    spans: &[TranscriptSpan],
    lookahead: usize,
    min_similarity: f32,
) -> Vec<RepeatedTake> {
    let thresh = min_similarity.clamp(0.3, 1.0);
    let sets: Vec<HashSet<String>> = spans.iter().map(|s| tokens(&s.text)).collect();
    let mut out = Vec::new();
    for i in 0..spans.len() {
        if sets[i].len() < 3 {
            continue;
        }
        let upper = (i + 1 + lookahead).min(spans.len());
        for j in (i + 1)..upper {
            if sets[j].len() < 3 {
                continue;
            }
            let inter = sets[i].intersection(&sets[j]).count() as f32;
            let union = sets[i].union(&sets[j]).count() as f32;
            if union <= 0.0 {
                continue;
            }
            let sim = inter / union;
            if sim >= thresh {
                out.push(RepeatedTake {
                    first_index: i,
                    repeat_index: j,
                    similarity: sim,
                    remove_start: spans[i].start,
                    remove_end: spans[i].end,
                });
                break;
            }
        }
    }
    out
}

/// Generates YouTube-compatible chapters starting at `00:00` with at least
/// `min_chapter_seconds` (clamped `>= 10.0`) spacing between chapters.
pub fn generate_chapters(spans: &[TranscriptSpan], min_chapter_seconds: f64) -> Vec<Chapter> {
    if spans.is_empty() {
        return Vec::new();
    }
    let min_gap = min_chapter_seconds.max(10.0);
    let title_for = |text: &str, fallback: &str| {
        let kws = keywords(text, 3);
        if kws.is_empty() {
            fallback.to_owned()
        } else {
            kws.into_iter()
                .map(|w| {
                    let mut chars = w.chars();
                    match chars.next() {
                        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                        None => String::new(),
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        }
    };
    let mut chapters = vec![Chapter {
        start: 0.0,
        title: title_for(&spans[0].text, "Intro"),
    }];
    let mut last_start = 0.0;
    for idx in 1..spans.len() {
        let prev = &spans[idx - 1];
        let cur = &spans[idx];
        let gap = cur.start - prev.end;
        let elapsed = cur.start - last_start;
        if elapsed >= min_gap && (gap >= 1.2 || elapsed >= min_gap * 2.5) {
            chapters.push(Chapter {
                start: cur.start.max(last_start + 10.0),
                title: title_for(&cur.text, &format!("Section {}", chapters.len() + 1)),
            });
            last_start = cur.start;
        }
    }
    chapters
}

/// Suggests B-roll cutaway windows inside unbroken spoken stretches lasting
/// at least `min_span_seconds` (e.g. `6.0`).
pub fn suggest_broll(spans: &[TranscriptSpan], min_span_seconds: f64) -> Vec<BRollCue> {
    let min_dur = min_span_seconds.max(3.0);
    let mut out = Vec::new();
    for s in spans {
        let dur = s.end - s.start;
        if dur >= min_dur {
            let kws = keywords(&s.text, 3);
            if !kws.is_empty() {
                out.push(BRollCue {
                    start: s.start + 0.5,
                    end: (s.start + (dur * 0.65).min(4.5)).min(s.end),
                    query: kws.join(" "),
                });
            }
        }
    }
    out
}

/// Plans sentence-safe candidate short clips for target duration `bucket`
/// (`15`, `30`, `45`, or `60` seconds). Scores are heuristic estimates
/// (`0..=100`) and do not guarantee virality.
pub fn plan_shorts(spans: &[TranscriptSpan], bucket_seconds: u32, max_clips: usize) -> Vec<ShortCandidate> {
    let bucket = match bucket_seconds {
        0..=20 => 15,
        21..=37 => 30,
        38..=52 => 45,
        _ => 60,
    };
    let target = f64::from(bucket);
    let hook_terms = [
        "how", "why", "secret", "mistake", "never", "stop", "best", "top", "hack", "tip", "watch",
        "wait", "truth", "free", "fast", "learn", "guide", "new",
    ];
    let mut candidates = Vec::new();
    for start_idx in 0..spans.len() {
        let s0 = &spans[start_idx];
        let mut end_idx = start_idx;
        while end_idx + 1 < spans.len() && (spans[end_idx].end - s0.start) < target * 0.85 {
            end_idx += 1;
        }
        let dur = spans[end_idx].end - s0.start;
        if dur < (target * 0.45).max(5.0) || dur > target * 1.25 {
            continue;
        }
        let hook = s0.text.trim();
        let hook_low = hook.to_lowercase();
        let has_hook_word = hook_terms.iter().any(|t| hook_low.contains(t));
        let has_number = hook.chars().any(|c| c.is_ascii_digit());
        let has_punch = hook.contains('?') || hook.contains('!');
        let joined = spans[start_idx..=end_idx]
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let words = joined.split_whitespace().count() as f64;
        let wps = words / dur.max(1.0);
        let mut score: i32 = 42;
        if has_hook_word {
            score += 18;
        }
        if has_number {
            score += 10;
        }
        if has_punch {
            score += 10;
        }
        if (2.0..=3.6).contains(&wps) {
            score += 12;
        }
        if (dur - target).abs() <= target * 0.15 {
            score += 8;
        }
        let kws = keywords(&joined, 5);
        let hashtags = kws.iter().map(|k| format!("#{k}")).collect();
        let suggested_title = if hook.chars().count() > 60 {
            let cut: String = hook.chars().take(57).collect();
            format!("{cut}...")
        } else {
            hook.to_owned()
        };
        candidates.push(ShortCandidate {
            bucket_seconds: bucket,
            start: s0.start,
            end: spans[end_idx].end,
            hook: hook.to_owned(),
            suggested_title,
            hashtags,
            estimated_score: score.clamp(0, 100) as u8,
        });
    }
    candidates.sort_by(|a, b| b.estimated_score.cmp(&a.estimated_score));
    // Greedy non-overlapping selection.
    let mut picked: Vec<ShortCandidate> = Vec::new();
    for cand in candidates {
        if picked.iter().any(|p| cand.start < p.end && cand.end > p.start) {
            continue;
        }
        picked.push(cand);
        if picked.len() >= max_clips {
            break;
        }
    }
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(start: f64, end: f64, text: &str) -> TranscriptSpan {
        TranscriptSpan {
            start,
            end,
            text: text.to_owned(),
        }
    }

    #[test]
    fn repeated_sentence_detection_catches_retakes() {
        let spans = vec![
            span(0.0, 2.5, "So today we are going to edit faster"),
            span(2.6, 5.2, "So today we are going to edit much faster"),
            span(5.5, 8.0, "Completely different sentence about audio mixing"),
        ];
        let repeats = detect_repeated_sentences(&spans, 3, 0.65);
        assert_eq!(repeats.len(), 1);
        assert_eq!(repeats[0].first_index, 0);
        assert_eq!(repeats[0].repeat_index, 1);
    }

    #[test]
    fn chapters_start_at_zero_and_respect_min_spacing() {
        let spans = vec![
            span(0.0, 5.0, "Welcome to video editing tips"),
            span(5.2, 11.0, "First let us talk about captions"),
            span(14.0, 22.0, "Now lighting setups and softbox tricks"),
            span(25.0, 35.0, "Audio cleanup and noise reduction"),
        ];
        let chapters = generate_chapters(&spans, 10.0);
        assert!(!chapters.is_empty());
        assert_eq!(chapters[0].start, 0.0);
        for pair in chapters.windows(2) {
            assert!(pair[1].start - pair[0].start >= 10.0);
        }
    }

    #[test]
    fn shorts_planner_and_broll_suggestions_stay_sentence_aligned() {
        let spans = vec![
            span(0.0, 7.0, "Stop making these 3 editing mistakes today! Here is the fast secret workflow for creators."),
            span(7.2, 14.8, "Clean audio and punchy captions keep viewers watching until the end of every video clip."),
            span(15.0, 22.5, "Export in 9:16 portrait resolution using safe zones for Shorts and Reels."),
        ];
        let broll = suggest_broll(&spans, 6.0);
        assert_eq!(broll.len(), 3);
        let shorts = plan_shorts(&spans, 15, 2);
        assert!(!shorts.is_empty());
        assert_eq!(shorts[0].bucket_seconds, 15);
        assert!(shorts[0].estimated_score >= 60);
        assert!(!shorts[0].hashtags.is_empty());
    }
}
