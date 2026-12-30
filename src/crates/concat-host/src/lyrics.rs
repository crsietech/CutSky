// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Lyrics Studio helpers: manual lyric parsing, bilingual track splitting,
//! tap-to-sync timestamp recording, explicit low-confidence syllable splitting,
//! multilingual keyword highlighting, punctuation/case cleanup, 1–8 word
//! grouping, and social-platform safe-zone geometry.

use concat_doc::model::{TimedWord, word_spans};
use serde::{Deserialize, Serialize};

/// One parsed lyric line, optionally paired with a translation line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricLine {
    /// Original lyric line text.
    pub original: String,
    /// Optional paired translation line text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation: Option<String>,
    /// Start time in milliseconds when stamped (never guessed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f64_wrap::Secs>,
    /// End time in milliseconds when stamped (never guessed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<f64_wrap::Secs>,
    /// `true` only when aligned from real audio/user tap/timestamped file;
    /// `false` whenever interpolated or unaligned so the UI can flag review.
    #[serde(default)]
    pub confident: bool,
}

mod f64_wrap {
    pub type Secs = u64; // stored as integer milliseconds so LyricLine derives Eq cleanly
}

/// Parses pasted lyric text into structured lines. Blank lines are skipped.
/// Bilingual lines separated by `||` or ` // ` are split into `original` and
/// `translation`. No timestamps are fabricated.
pub fn parse_manual_lyrics(raw: &str) -> Vec<LyricLine> {
    raw.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            let split = line
                .split_once("||")
                .or_else(|| line.split_once(" // "))
                .map(|(a, b)| (a.trim().to_owned(), Some(b.trim().to_owned()).filter(|s| !s.is_empty())));
            let (original, translation) = split.unwrap_or_else(|| (line.to_owned(), None));
            LyricLine {
                original,
                translation,
                start: None,
                end: None,
                confident: false,
            }
        })
        .collect()
}

/// Tap-to-sync state machine: stamps real timeline playhead positions onto
/// lyric lines one tap at a time during playback. Unstamped lines remain
/// `start = None, end = None, confident = false`.
#[derive(Clone, Debug, Default)]
pub struct TapSyncSession {
    /// All lyric lines in this session.
    pub lines: Vec<LyricLine>,
    /// Index of the next line to stamp.
    pub cursor: usize,
}

impl TapSyncSession {
    /// Builds a fresh session from pasted lyric text (no guessed timestamps).
    pub fn from_text(raw: &str) -> Self {
        Self {
            lines: parse_manual_lyrics(raw),
            cursor: 0,
        }
    }

    /// Stamps the current playback position `seconds` as the start of the
    /// current line (and closes the previous line at `seconds` when later).
    /// Returns the index stamped, or `None` when all lines are done.
    pub fn tap(&mut self, seconds: f64) -> Option<usize> {
        if self.cursor >= self.lines.len() || !seconds.is_finite() {
            return None;
        }
        let ms = (seconds.max(0.0) * 1000.0).round() as u64;
        let idx = self.cursor;
        if idx > 0
            && let Some(prev_start) = self.lines[idx - 1].start
            && ms > prev_start
        {
            self.lines[idx - 1].end = Some(ms);
        }
        self.lines[idx].start = Some(ms);
        self.lines[idx].confident = true;
        self.cursor += 1;
        Some(idx)
    }

    /// Finishes the final stamped line at `end_seconds` (if later than start).
    pub fn finish(&mut self, end_seconds: f64) {
        if self.cursor == 0 || !end_seconds.is_finite() {
            return;
        }
        let last = self.cursor - 1;
        let ms = (end_seconds.max(0.0) * 1000.0).round() as u64;
        if let Some(start) = self.lines[last].start {
            self.lines[last].end = Some(ms.max(start + 250));
        }
    }

    /// Returns `true` when every lyric line has been tapped.
    pub fn is_complete(&self) -> bool {
        self.cursor >= self.lines.len()
    }
}

/// Optional syllable-level span inside a word (always marked `confident: false`
/// when heuristically estimated so callers warn the user for manual review).
#[derive(Clone, Debug, PartialEq)]
pub struct SyllableSpan {
    /// Syllable text slice.
    pub text: String,
    /// Estimated start time in seconds.
    pub start: f64,
    /// Estimated end time in seconds.
    pub end: f64,
    /// Always `false` for heuristic syllable estimates.
    pub confident: bool,
}

/// Splits a word into heuristic vowel-cluster syllables spread across
/// `start..end`. Always sets `confident: false` — never pretends to be forced
/// acoustic alignment!
pub fn estimate_syllables(word: &str, start: f64, end: f64) -> Vec<SyllableSpan> {
    let trimmed = word.trim();
    if trimmed.is_empty() || !start.is_finite() || !end.is_finite() || end <= start {
        return Vec::new();
    }
    let is_vowel = |c: char| {
        matches!(
            c.to_ascii_lowercase(),
            'a' | 'e' | 'i' | 'o' | 'u' | 'y'
        ) || ('\u{0C05}'..='\u{0C14}').contains(&c) // Telugu vowels
            || ('\u{0C3E}'..='\u{0C4C}').contains(&c) // Telugu vowel signs
            || ('\u{0B85}'..='\u{0B94}').contains(&c) // Tamil vowels
            || ('\u{0BBE}'..='\u{0BCC}').contains(&c) // Tamil vowel signs
            || ('\u{0905}'..='\u{0914}').contains(&c) // Devanagari vowels
            || ('\u{093E}'..='\u{094C}').contains(&c) // Devanagari matras
    };
    let chars: Vec<char> = trimmed.chars().collect();
    let mut parts: Vec<String> = Vec::new();
    let mut buf = String::new();
    let mut seen_vowel = false;
    for (idx, &ch) in chars.iter().enumerate() {
        buf.push(ch);
        if is_vowel(ch) {
            seen_vowel = true;
            let next_is_vowel = chars.get(idx + 1).is_some_and(|&n| is_vowel(n));
            if !next_is_vowel && idx + 2 < chars.len() {
                parts.push(std::mem::take(&mut buf));
                seen_vowel = false;
            }
        }
    }
    if !buf.is_empty() {
        if let Some(last) = parts.last_mut()
            && !seen_vowel
        {
            last.push_str(&buf);
        } else {
            parts.push(buf);
        }
    }
    if parts.is_empty() {
        return Vec::new();
    }
    let total = (end - start).max(0.05);
    let step = total / parts.len() as f64;
    parts
        .into_iter()
        .enumerate()
        .map(|(i, text)| SyllableSpan {
            text,
            start: start + i as f64 * step,
            end: start + (i + 1) as f64 * step,
            confident: false,
        })
        .collect()
}

/// Multilingual stop-words excluded from automatic keyword highlighting.
const STOP_WORDS: &[&str] = &[
    // English
    "a", "an", "the", "and", "or", "but", "if", "in", "on", "at", "to", "for", "of", "with", "by",
    "from", "as", "is", "are", "was", "were", "be", "been", "this", "that", "these", "those", "it",
    "its", "you", "your", "we", "our", "they", "their", "he", "she", "i", "my", "me", "so", "do",
    "did", "not", "no", "yes", "just", "very", "can", "will", "would", "could", "should", "have",
    "has", "had",
    // Telugu (common particles/pronouns)
    "ఈ", "ఆ", "ఒక", "మరియు", "కానీ", "అని", "కోసం", "లో", "నుండి", "నేను", "నువ్వు", "మీరు", "అది", "ఇది",
    // Tamil (common particles/pronouns)
    "ஒரு", "மற்றும்", "ஆனால்", "இது", "அது", "நான்", "நீ", "நீங்கள்", "என்று",
    // Hindi (common particles/pronouns)
    "और", "लेकिन", "यह", "वह", "एक", "में", "से", "को", "का", "की", "के", "है", "हैं", "था", "थे",
];

/// Deterministically flags high-emphasis words as keywords (numbers,
/// uppercase acronyms, exclamations, or longest non-stopword per line).
pub fn mark_keywords(text: &str, existing: &[TimedWord]) -> Vec<TimedWord> {
    let spans = word_spans(text);
    if spans.is_empty() {
        return Vec::new();
    }
    let mut best_idx: Option<(usize, usize)> = None;
    let mut out = Vec::with_capacity(spans.len());
    for (idx, (word, from, to)) in spans.iter().enumerate() {
        let bare = word.trim_matches(|c: char| !c.is_alphanumeric() && !c.is_ascii_digit());
        let lower = bare.to_lowercase();
        let is_stop = bare.is_empty() || STOP_WORDS.contains(&lower.as_str());
        let has_digit = bare.chars().any(|c| c.is_ascii_digit());
        let all_caps = bare.chars().count() >= 2
            && bare.chars().all(|c| !c.is_alphabetic() || c.is_uppercase());
        let excited = word.ends_with('!') || word.ends_with('?');
        let auto_kw = !is_stop && (has_digit || all_caps || excited);
        if !is_stop {
            let len = bare.chars().count();
            if len >= 5 && best_idx.is_none_or(|(_, bl)| len > bl) {
                best_idx = Some((idx, len));
            }
        }
        let prior = existing.iter().find(|w| w.from == *from);
        out.push(TimedWord {
            start: prior.map_or(0.0, |w| w.start),
            end: prior.map_or(0.0, |w| w.end),
            from: *from,
            to: *to,
            keyword: auto_kw || prior.is_some_and(|w| w.keyword),
        });
    }
    // If nothing explicitly stood out, highlight the longest content word.
    if !out.iter().any(|w| w.keyword)
        && let Some((idx, _)) = best_idx
    {
        out[idx].keyword = true;
    }
    out
}

/// Cleans spacing around punctuation and capitalizes sentence starts without
/// altering non-Latin scripts (Telugu, Tamil, Hindi, CJK, Arabic).
pub fn polish_caption_text(raw: &str) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::with_capacity(collapsed.len());
    let mut cap_next = true;
    for ch in collapsed.chars() {
        if matches!(ch, ',' | '.' | '!' | '?' | ';' | ':') && out.ends_with(' ') {
            out.pop();
        }
        if cap_next && ch.is_ascii_lowercase() {
            out.push(ch.to_ascii_uppercase());
            cap_next = false;
        } else {
            out.push(ch);
            if matches!(ch, '.' | '!' | '?') {
                cap_next = true;
            } else if !ch.is_whitespace() && !matches!(ch, '"' | '\'' | '(' | '[') {
                cap_next = false;
            }
        }
    }
    out
}

/// Splits words into clean groups of `1..=8` words per caption.
pub fn group_words_max(words: &[String], max_words: usize) -> Vec<String> {
    let cap = max_words.clamp(1, 8);
    let mut groups = Vec::new();
    let mut current: Vec<&str> = Vec::with_capacity(cap);
    for w in words {
        let trimmed = w.trim();
        if trimmed.is_empty() {
            continue;
        }
        current.push(trimmed);
        let ends_sentence = trimmed.ends_with(['.', '!', '?', '।', '…']);
        if current.len() >= cap || ends_sentence {
            groups.push(current.join(" "));
            current.clear();
        }
    }
    if !current.is_empty() {
        groups.push(current.join(" "));
    }
    groups
}

/// Supported social-platform safe-zone presets (fractions of frame width/height).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SafeZonePlatform {
    /// No overlay.
    None,
    /// 9:16 YouTube Shorts UI safe zone.
    YouTubeShorts,
    /// 9:16 Instagram Reels UI safe zone.
    InstagramReels,
    /// 9:16 TikTok UI safe zone.
    TikTok,
    /// 16:9 YouTube landscape title-safe zone.
    YouTubeLandscape,
    /// 1:1 social square safe zone.
    Square,
    /// 4:5 Instagram portrait safe zone.
    InstagramPortrait,
}

/// Safe rectangle in normalized frame coordinates (`0..=1`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SafeZoneRect {
    /// Left margin fraction (`0..=1`).
    pub left: f32,
    /// Top margin fraction (`0..=1`).
    pub top: f32,
    /// Right boundary fraction (`0..=1`).
    pub right: f32,
    /// Bottom boundary fraction (`0..=1`).
    pub bottom: f32,
    /// Human-readable label.
    pub label: &'static str,
}

impl SafeZonePlatform {
    /// Returns the normalized safe rectangle for this platform, or `None`.
    pub fn rect(self) -> Option<SafeZoneRect> {
        Some(match self {
            Self::None => return None,
            // 9:16 vertical UI overlays (bottom captions/progress, right action rail, top header).
            Self::YouTubeShorts => SafeZoneRect {
                left: 0.06,
                top: 0.10,
                right: 0.82,
                bottom: 0.78,
                label: "YouTube Shorts (9:16)",
            },
            Self::InstagramReels => SafeZoneRect {
                left: 0.06,
                top: 0.12,
                right: 0.84,
                bottom: 0.76,
                label: "Instagram Reels (9:16)",
            },
            Self::TikTok => SafeZoneRect {
                left: 0.05,
                top: 0.11,
                right: 0.81,
                bottom: 0.74,
                label: "TikTok (9:16)",
            },
            // 16:9 broadcast title-safe margins.
            Self::YouTubeLandscape => SafeZoneRect {
                left: 0.08,
                top: 0.08,
                right: 0.92,
                bottom: 0.86,
                label: "YouTube (16:9)",
            },
            Self::Square => SafeZoneRect {
                left: 0.07,
                top: 0.08,
                right: 0.93,
                bottom: 0.86,
                label: "Square (1:1)",
            },
            Self::InstagramPortrait => SafeZoneRect {
                left: 0.06,
                top: 0.09,
                right: 0.94,
                bottom: 0.82,
                label: "Instagram (4:5)",
            },
        })
    }

    /// Standard pixel dimensions for aspect ratio + resolution tier.
    pub fn aspect_dimensions(aspect: &str, tier: &str) -> (u32, u32) {
        let short_side: u32 = match tier.to_ascii_lowercase().as_str() {
            "720p" => 720,
            "1440p" | "2k" => 1440,
            "4k" | "2160p" => 2160,
            _ => 1080,
        };
        let even = |v: u32| (v + 1) & !1;
        match aspect {
            "9:16" => (short_side, even(short_side * 16 / 9)),
            "1:1" => (short_side, short_side),
            "4:5" => (short_side, even(short_side * 5 / 4)),
            _ => (even(short_side * 16 / 9), short_side), // 16:9 default
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_lyrics_and_tap_sync_never_invent_unstamped_times() {
        let mut session = TapSyncSession::from_text("Line one || Translation one\nLine two\n\nLine three");
        assert_eq!(session.lines.len(), 3);
        assert_eq!(session.lines[0].translation.as_deref(), Some("Translation one"));
        assert!(session.lines[0].start.is_none());
        assert!(!session.lines[0].confident);

        assert_eq!(session.tap(1.2), Some(0));
        assert_eq!(session.tap(3.5), Some(1));
        assert_eq!(session.lines[0].start, Some(1200));
        assert_eq!(session.lines[0].end, Some(3500));
        assert!(session.lines[0].confident);
        // Line 3 was never tapped, so it must stay unaligned & low-confidence!
        assert!(session.lines[2].start.is_none());
        assert!(!session.lines[2].confident);
    }

    #[test]
    fn syllable_splitter_flags_low_confidence_for_multilingual_text() {
        let en = estimate_syllables("wonderful", 0.0, 0.9);
        assert!(en.len() >= 2);
        assert!(en.iter().all(|s| !s.confident));
        let te = estimate_syllables("తెలుగు", 0.0, 0.8);
        assert!(!te.is_empty());
        assert!(te.iter().all(|s| !s.confident));
    }

    #[test]
    fn keywords_polish_grouping_and_safe_zones() {
        assert_eq!(polish_caption_text("hello , world ! next sentence"), "Hello, world! Next sentence");
        let kw = mark_keywords("we made 100 videos today!", &[]);
        assert!(kw.iter().any(|w| w.keyword));
        let words: Vec<String> = ["one", "two", "three", "four", "five"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(group_words_max(&words, 2), vec!["one two", "three four", "five"]);
        assert_eq!(SafeZonePlatform::aspect_dimensions("9:16", "1080p"), (1080, 1920));
        assert_eq!(SafeZonePlatform::aspect_dimensions("4:5", "1080p"), (1080, 1350));
        assert_eq!(SafeZonePlatform::aspect_dimensions("1:1", "720p"), (720, 720));
        assert_eq!(SafeZonePlatform::aspect_dimensions("16:9", "4k"), (3840, 2160));
        assert!(SafeZonePlatform::TikTok.rect().unwrap().bottom < 0.8);
    }
}
