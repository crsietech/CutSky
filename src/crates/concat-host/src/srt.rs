// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! SubRip subtitles: the `.srt` files every Concat reads and writes - the
//! desktop's Captions panel and the phone's, through the API's
//! `captions.import`.
//!
//! A file is a list of blocks parted by blank lines. Each block is a
//! counter, a timing line - `00:01:02,345 --> 00:01:04,000`, hours,
//! minutes, seconds and milliseconds - and the words, one or more lines.
//! Reading is lenient, as players are: a missing counter, a full stop for
//! the comma, a byte-order mark, Windows line ends and whatever follows
//! the end time on its line are all taken. A block with no timing line is
//! passed over. The formatting players draw rather than show - `<i>`,
//! `<b>`, `<u>`, `<s>`, `<font ...>` and `{\an8}`-style override blocks -
//! is taken out of the words, so it never lands on screen as letters.
//!
//! A file's bytes are UTF-8 by far most often, but older subtitles are in
//! the Windows code page of Western Europe and some Windows tools write
//! UTF-16; [`decode`] reads all three.
//!
//! Times are kept in ticks; a millisecond is a whole number of them, so a
//! file read and written again keeps every time it had.

use concat_doc::{TICKS_PER_SECOND, Tick};

/// Ticks in a millisecond.
const TICKS_PER_MS: i64 = TICKS_PER_SECOND / 1000;

/// One subtitle: when it comes up and goes, and its words, a line break
/// between each of its lines.
#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    /// When it comes up.
    pub start: Tick,
    /// When it goes.
    pub end: Tick,
    /// Its words, a line break between each of its lines.
    pub text: String,
}

/// Every cue in a file's text, in the file's order. Text with no timing
/// line in it has no cues.
pub fn parse(text: &str) -> Vec<Cue> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut cues = Vec::new();
    let mut lines = text
        .lines()
        .map(|line| line.trim_end_matches('\r'))
        .peekable();
    while lines.peek().is_some() {
        // One block: everything up to the next blank line.
        let mut block = Vec::new();
        for line in lines.by_ref() {
            if line.trim().is_empty() {
                if block.is_empty() {
                    continue;
                }
                break;
            }
            block.push(line);
        }
        let Some(at) = block.iter().position(|line| timing(line).is_some()) else {
            continue;
        };
        let Some((start, end)) = timing(block[at]) else {
            continue;
        };
        let words: Vec<String> = block[at + 1..]
            .iter()
            .map(|line| plain(line).trim_end().to_owned())
            .filter(|line| !line.trim().is_empty())
            .collect();
        cues.push(Cue {
            start,
            end,
            text: words.join("\n"),
        });
    }
    cues
}

/// A line of words without the formatting players draw: the tags of
/// italics, bold, underline, strike-through and font, in any case, and
/// override blocks such as `{\an8}`. Anything else in angle brackets or
/// braces - "<3", "a < b" - is words, and stays.
fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find(['<', '{']) {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let skip = if let Some(inside) = tail.strip_prefix('<') {
            // To the bracket that closes it, if one does before another
            // opens.
            inside
                .find(['>', '<'])
                .filter(|end| inside[*end..].starts_with('>') && is_format_tag(&inside[..*end]))
                .map(|end| end + 1)
        } else if tail.starts_with("{\\") {
            tail.find('}')
        } else {
            None
        };
        match skip {
            Some(end) => rest = &tail[end + 1..],
            None => {
                out.push_str(&tail[..1]);
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Whether the inside of `<...>` is a formatting tag: one of the few that
/// SubRip players draw, opening or closing, in any case, and a font with
/// its attributes. The name comes straight after the bracket, as in a
/// tag, so "a < b and c > d" is words.
fn is_format_tag(inside: &str) -> bool {
    let name = inside.strip_prefix('/').unwrap_or(inside);
    ["i", "b", "u", "s", "font"]
        .iter()
        .any(|tag| name.eq_ignore_ascii_case(tag))
        || name
            .get(..5)
            .is_some_and(|head| head.eq_ignore_ascii_case("font "))
}

/// A subtitle file's bytes as text: UTF-16 when it starts with that
/// encoding's byte-order mark, in either byte order; UTF-8 when the bytes
/// are UTF-8, with or without its mark; and otherwise Windows-1252, the
/// code page most older Western subtitles were saved in, whose every byte
/// is a letter - read as UTF-8 each accented letter was a replacement
/// mark. Nothing in the bytes is lost to an error.
pub fn decode(bytes: &[u8]) -> String {
    if let Some(units) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(units, u16::from_le_bytes);
    }
    if let Some(units) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(units, u16::from_be_bytes);
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => bytes.iter().map(|byte| windows_1252(*byte)).collect(),
    }
}

/// UTF-16 code units, two bytes each in the order `unit` reads them, as
/// text; a lone half of a pair, or an odd byte at the end, is a
/// replacement mark.
fn utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> String {
    let units = bytes.chunks(2).map(|pair| match pair {
        [a, b] => unit([*a, *b]),
        _ => 0xFFFD,
    });
    char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

/// A byte of Windows-1252 as the letter it stands for. Latin-1 but for
/// 0x80 to 0x9F, where the code page keeps its typographer's marks; the
/// five it leaves unassigned stand for themselves, as browsers read them.
fn windows_1252(byte: u8) -> char {
    const HIGH: [char; 32] = [
        '\u{20AC}', '\u{81}', '\u{201A}', '\u{192}', '\u{201E}', '\u{2026}', '\u{2020}',
        '\u{2021}', '\u{2C6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8D}', '\u{17D}',
        '\u{8F}', '\u{90}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}',
        '\u{2014}', '\u{2DC}', '\u{2122}', '\u{161}', '\u{203A}', '\u{153}', '\u{9D}', '\u{17E}',
        '\u{178}',
    ];
    match byte {
        0x80..=0x9F => HIGH[usize::from(byte - 0x80)],
        _ => char::from(byte),
    }
}

/// The two times of a timing line, if it is one.
fn timing(line: &str) -> Option<(Tick, Tick)> {
    let (from, rest) = line.split_once("-->")?;
    let to = rest.split_whitespace().next()?;
    Some((time(from.trim())?, time(to)?))
}

/// `HH:MM:SS,mmm` - or with a full stop - as a tick. The hours may be
/// any number of digits, and the fraction fewer than three.
fn time(text: &str) -> Option<Tick> {
    let (clock, fraction) = text.split_once([',', '.']).unwrap_or((text, "0"));
    let mut parts = clock.split(':');
    let (hours, minutes, seconds) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let number = |digits: &str| -> Option<i64> {
        (!digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()))
            .then(|| digits.parse().ok())
            .flatten()
    };
    let (hours, minutes, seconds) = (number(hours)?, number(minutes)?, number(seconds)?);
    let fraction = fraction.get(..fraction.len().min(3))?;
    let millis = number(fraction)? * 10_i64.pow(3 - fraction.len() as u32);
    let total = ((hours * 60 + minutes) * 60 + seconds)
        .checked_mul(1000)?
        .checked_add(millis)?;
    Some(Tick::new(total.checked_mul(TICKS_PER_MS)?))
}

/// A tick as `HH:MM:SS,mmm`, to the nearest millisecond; before zero is
/// zero.
fn clock(t: Tick) -> String {
    let millis = (t.get().max(0) + TICKS_PER_MS / 2) / TICKS_PER_MS;
    let (seconds, millis) = (millis / 1000, millis % 1000);
    format!(
        "{:02}:{:02}:{:02},{millis:03}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

/// Cues as a SubRip file, numbered from one. A blank line inside a cue's
/// words would end it early in any reader, so it is left out.
pub fn write(cues: &[Cue]) -> String {
    let mut out = String::new();
    for (index, cue) in cues.iter().enumerate() {
        out.push_str(&format!(
            "{}\n{} --> {}\n",
            index + 1,
            clock(cue.start),
            clock(cue.end)
        ));
        for line in cue.text.lines().filter(|line| !line.trim().is_empty()) {
            out.push_str(line);
            out.push('\n');
        }
        out.push('\n');
    }
    out
}

/// Auto-detects WebVTT, ASS/SSA, SRT, or synced LRC lyrics and parses cues.
pub fn parse_any(text: &str) -> Vec<Cue> {
    let clean = text.strip_prefix('\u{feff}').unwrap_or(text);
    let head = clean.trim_start();
    if head.starts_with("WEBVTT") {
        parse_vtt(clean)
    } else if clean.lines().any(|line| {
        let trimmed = line.trim_start();
        trimmed.eq_ignore_ascii_case("[Script Info]") || trimmed.starts_with("Dialogue:")
    }) {
        parse_ass(clean)
    } else if clean.contains("-->") {
        parse(clean)
    } else {
        parse_lrc(clean)
    }
}

/// Parses WebVTT subtitles (`HH:MM:SS.mmm` or `MM:SS.mmm`), skipping `NOTE`,
/// `STYLE`, and `REGION` blocks and stripping simple inline tags.
pub fn parse_vtt(text: &str) -> Vec<Cue> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut cues = Vec::new();
    let mut lines = text
        .lines()
        .map(|line| line.trim_end_matches('\r'))
        .peekable();
    while lines.peek().is_some() {
        let mut block = Vec::new();
        for line in lines.by_ref() {
            if line.trim().is_empty() {
                if block.is_empty() {
                    continue;
                }
                break;
            }
            block.push(line);
        }
        let Some(first) = block.first() else {
            continue;
        };
        let head = first.trim();
        if head.starts_with("WEBVTT")
            || head == "NOTE"
            || head.starts_with("NOTE ")
            || head == "STYLE"
            || head == "REGION"
        {
            continue;
        }
        let Some(at) = block.iter().position(|line| vtt_timing(line).is_some()) else {
            continue;
        };
        let Some((start, end)) = vtt_timing(block[at]) else {
            continue;
        };
        let words: Vec<String> = block[at + 1..]
            .iter()
            .map(|line| vtt_plain(line).trim_end().to_owned())
            .filter(|line| !line.trim().is_empty())
            .collect();
        if !words.is_empty() {
            cues.push(Cue {
                start,
                end,
                text: words.join("\n"),
            });
        }
    }
    cues
}

fn vtt_timing(line: &str) -> Option<(Tick, Tick)> {
    let (from, rest) = line.split_once("-->")?;
    let to = rest.split_whitespace().next()?;
    Some((vtt_time(from.trim())?, vtt_time(to)?))
}

fn vtt_time(text: &str) -> Option<Tick> {
    if text.matches(':').count() == 1 {
        time(&format!("00:{text}"))
    } else {
        time(text)
    }
}

fn vtt_plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 1..];
        if let Some(end) = tail.find('>') {
            let tag = tail[..end].trim();
            let looks_like_tag = tag.starts_with('/')
                || tag.starts_with("v ")
                || tag.starts_with("c.")
                || tag == "c"
                || tag.starts_with("lang ")
                || is_format_tag(tag);
            if looks_like_tag {
                rest = &tail[end + 1..];
                continue;
            }
        }
        out.push('<');
        rest = tail;
    }
    out.push_str(rest);
    out
}

/// Parses synced LRC song lyrics (`[mm:ss.xx]` or `[mm:ss.xxx]`), honoring
/// multiple timestamps per line and optional `[offset:ms]`.
pub fn parse_lrc(text: &str) -> Vec<Cue> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut offset_ms: i64 = 0;
    let mut stamped: Vec<(i64, String)> = Vec::new();
    for raw in text.lines() {
        let mut rest = raw.trim();
        let mut line_times = Vec::new();
        while let Some(tail) = rest.strip_prefix('[') {
            let Some(close) = tail.find(']') else {
                break;
            };
            let inside = &tail[..close];
            if let Some(ms) = lrc_time_ms(inside) {
                line_times.push(ms);
                rest = &tail[close + 1..];
            } else if let Some(val) = inside
                .strip_prefix("offset:")
                .and_then(|s| s.trim().parse::<i64>().ok())
            {
                offset_ms = val;
                rest = &tail[close + 1..];
                line_times.clear();
                break;
            } else {
                break;
            }
        }
        let lyric = strip_lrc_inline_tags(rest).trim().to_owned();
        if line_times.is_empty() || lyric.is_empty() {
            continue;
        }
        for ms in line_times {
            stamped.push(((ms + offset_ms).max(0), lyric.clone()));
        }
    }
    stamped.sort_by_key(|(ms, _)| *ms);
    let mut cues = Vec::with_capacity(stamped.len());
    for (idx, (start_ms, line)) in stamped.iter().enumerate() {
        let end_ms = stamped
            .get(idx + 1)
            .map(|(next_ms, _)| (*next_ms).max(start_ms + 250))
            .unwrap_or(start_ms + 4000);
        cues.push(Cue {
            start: Tick::new(start_ms.saturating_mul(TICKS_PER_MS)),
            end: Tick::new(end_ms.saturating_mul(TICKS_PER_MS)),
            text: line.clone(),
        });
    }
    cues
}

fn lrc_time_ms(tag: &str) -> Option<i64> {
    let (mins, secs_part) = tag.trim().split_once(':')?;
    if mins.is_empty() || !mins.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let m: i64 = mins.parse().ok()?;
    let (secs, frac) = secs_part.split_once(['.', ':']).unwrap_or((secs_part, "0"));
    if secs.is_empty() || !secs.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let s: i64 = secs.parse().ok()?;
    let frac = &frac[..frac.len().min(3)];
    if !frac.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let frac_ms = if frac.is_empty() {
        0
    } else {
        frac.parse::<i64>().ok()? * 10_i64.pow(3 - frac.len() as u32)
    };
    Some(((m * 60 + s) * 1000) + frac_ms)
}

fn strip_lrc_inline_tags(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 1..];
        if let Some(close) = tail.find('>')
            && lrc_time_ms(&tail[..close]).is_some()
        {
            rest = &tail[close + 1..];
            continue;
        }
        out.push('<');
        rest = tail;
    }
    out.push_str(rest);
    out
}

/// Parses SubStation Alpha (`.ass`/`.ssa`) `Dialogue:` events, stripping
/// `{...}` override blocks and converting `\N`/`\n` to line breaks.
pub fn parse_ass(text: &str) -> Vec<Cue> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut start_col = 1usize;
    let mut end_col = 2usize;
    let mut text_col = 9usize;
    let mut cols = 10usize;
    let mut in_events = false;
    let mut cues = Vec::new();
    for raw in text.lines().map(|l| l.trim_end_matches('\r')) {
        let trimmed = raw.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_events = trimmed.eq_ignore_ascii_case("[Events]");
            continue;
        }
        if let Some(fmt) = trimmed.strip_prefix("Format:")
            && (in_events || trimmed.contains("Start"))
        {
            let names: Vec<&str> = fmt.split(',').map(str::trim).collect();
            if let (Some(s), Some(e), Some(t)) = (
                names.iter().position(|n| n.eq_ignore_ascii_case("Start")),
                names.iter().position(|n| n.eq_ignore_ascii_case("End")),
                names.iter().position(|n| n.eq_ignore_ascii_case("Text")),
            ) {
                start_col = s;
                end_col = e;
                text_col = t;
                cols = names.len();
            }
            continue;
        }
        let Some(body) = trimmed.strip_prefix("Dialogue:") else {
            continue;
        };
        let parts: Vec<&str> = body.splitn(cols.max(text_col + 1), ',').collect();
        let (Some(s_str), Some(e_str), Some(t_str)) =
            (parts.get(start_col), parts.get(end_col), parts.get(text_col))
        else {
            continue;
        };
        let (Some(start), Some(end)) = (time(s_str.trim()), time(e_str.trim())) else {
            continue;
        };
        let cleaned = ass_plain(t_str);
        if !cleaned.trim().is_empty() {
            cues.push(Cue {
                start,
                end,
                text: cleaned,
            });
        }
    }
    cues
}

fn ass_plain(raw: &str) -> String {
    let mut no_tags = String::with_capacity(raw.len());
    let mut depth = 0usize;
    for ch in raw.chars() {
        match ch {
            '{' => depth += 1,
            '}' if depth > 0 => depth -= 1,
            _ if depth == 0 => no_tags.push(ch),
            _ => {}
        }
    }
    no_tags
        .replace("\\N", "\n")
        .replace("\\n", "\n")
        .replace("\\h", " ")
        .trim()
        .to_owned()
}

/// Writes cues as a WebVTT file (`HH:MM:SS.mmm --> HH:MM:SS.mmm`).
pub fn write_vtt(cues: &[Cue]) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for cue in cues {
        out.push_str(&format!(
            "{} --> {}\n",
            clock(cue.start).replace(',', "."),
            clock(cue.end).replace(',', ".")
        ));
        for line in cue.text.lines().filter(|line| !line.trim().is_empty()) {
            out.push_str(line);
            out.push('\n');
        }
        out.push('\n');
    }
    out
}

/// Writes cues as synced LRC lyrics (`[mm:ss.xx]line`).
pub fn write_lrc(cues: &[Cue]) -> String {
    let mut out = String::new();
    for cue in cues {
        let millis = (cue.start.get().max(0) + TICKS_PER_MS / 2) / TICKS_PER_MS;
        let mins = millis / 60_000;
        let secs = (millis / 1000) % 60;
        let cs = (millis % 1000) / 10;
        let joined = cue
            .text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if !joined.is_empty() {
            out.push_str(&format!("[{mins:02}:{secs:02}.{cs:02}]{joined}\n"));
        }
    }
    out
}

/// Writes cues as an ASS v4.00+ subtitle script.
pub fn write_ass(cues: &[Cue]) -> String {
    let ass_clock = |t: Tick| {
        let millis = (t.get().max(0) + TICKS_PER_MS / 2) / TICKS_PER_MS;
        let total_s = millis / 1000;
        let cs = (millis % 1000) / 10;
        format!(
            "{}:{:02}:{:02}.{cs:02}",
            total_s / 3600,
            (total_s / 60) % 60,
            total_s % 60
        )
    };
    let mut out = String::from(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n\
         [V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Hanken Grotesk,64,&H00FFFFFF,&H0000D6FF,&H00000000,&H80000000,-1,0,0,0,100,100,0,0,1,3,1,2,40,40,60,1\n\n\
         [Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for cue in cues {
        let text = cue
            .text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\\N");
        if !text.is_empty() {
            out.push_str(&format!(
                "Dialogue: 0,{},{},Default,,0,0,0,,{text}\n",
                ass_clock(cue.start),
                ass_clock(cue.end)
            ));
        }
    }
    out
}

/// One word with an explicit start/end timestamp inside a [`TimedCue`].
#[derive(Clone, Debug, PartialEq)]
pub struct TimedWordSpan {
    /// Word text.
    pub text: String,
    /// Explicit word start tick.
    pub start: Tick,
    /// Explicit word end tick.
    pub end: Tick,
}

/// A subtitle or lyric cue that preserves word-level karaoke timestamps
/// (Enhanced LRC `<mm:ss.xx>word`, ASS `{\kNN}`/`{\kfNN}`) and optional
/// bilingual translation (`Original || Translation`).
#[derive(Clone, Debug, PartialEq)]
pub struct TimedCue {
    /// Cue start tick.
    pub start: Tick,
    /// Cue end tick.
    pub end: Tick,
    /// Primary cue text.
    pub text: String,
    /// Explicit word-level timestamps when present.
    pub words: Vec<TimedWordSpan>,
    /// Optional paired translation text.
    pub translation: Option<String>,
}

/// Parses Enhanced LRC (`[mm:ss.xx]<mm:ss.xx>word <mm:ss.xx>word2`) preserving
/// every explicit word-level timestamp. Falls back cleanly to line-level cues
/// without inventing fake word timings.
pub fn parse_lrc_enhanced(text: &str) -> Vec<TimedCue> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut offset_ms: i64 = 0;
    let mut rows: Vec<(i64, String, Vec<(i64, String)>)> = Vec::new();
    for raw in text.lines() {
        let mut rest = raw.trim();
        let mut line_times = Vec::new();
        while let Some(tail) = rest.strip_prefix('[') {
            let Some(close) = tail.find(']') else {
                break;
            };
            let inside = &tail[..close];
            if let Some(ms) = lrc_time_ms(inside) {
                line_times.push(ms);
                rest = &tail[close + 1..];
            } else if let Some(val) = inside
                .strip_prefix("offset:")
                .and_then(|s| s.trim().parse::<i64>().ok())
            {
                offset_ms = val;
                rest = &tail[close + 1..];
                line_times.clear();
                break;
            } else {
                break;
            }
        }
        if line_times.is_empty() || rest.trim().is_empty() {
            continue;
        }
        let inline_words = parse_lrc_word_tags(rest);
        let plain = strip_lrc_inline_tags(rest).trim().to_owned();
        if plain.is_empty() {
            continue;
        }
        for ms in line_times {
            let shifted_words = inline_words
                .iter()
                .map(|(w_ms, w_txt)| ((w_ms + offset_ms).max(0), w_txt.clone()))
                .collect();
            rows.push(((ms + offset_ms).max(0), plain.clone(), shifted_words));
        }
    }
    rows.sort_by_key(|(ms, _, _)| *ms);
    let mut out = Vec::with_capacity(rows.len());
    for (idx, (start_ms, full_text, inline)) in rows.iter().enumerate() {
        let end_ms = rows
            .get(idx + 1)
            .map(|(next_ms, _, _)| (*next_ms).max(start_ms + 250))
            .unwrap_or(start_ms + 4000);
        let (orig, translation) = full_text
            .split_once("||")
            .map(|(a, b)| (a.trim().to_owned(), Some(b.trim().to_owned()).filter(|s| !s.is_empty())))
            .unwrap_or_else(|| (full_text.clone(), None));
        let mut words = Vec::new();
        for (wi, (w_ms, w_txt)) in inline.iter().enumerate() {
            let w_end = inline
                .get(wi + 1)
                .map(|(n_ms, _)| (*n_ms).max(*w_ms + 40))
                .unwrap_or(end_ms.max(*w_ms + 80));
            words.push(TimedWordSpan {
                text: w_txt.clone(),
                start: Tick::new(w_ms.saturating_mul(TICKS_PER_MS)),
                end: Tick::new(w_end.saturating_mul(TICKS_PER_MS)),
            });
        }
        out.push(TimedCue {
            start: Tick::new(start_ms.saturating_mul(TICKS_PER_MS)),
            end: Tick::new(end_ms.saturating_mul(TICKS_PER_MS)),
            text: orig,
            words,
            translation,
        });
    }
    out
}

fn parse_lrc_word_tags(line: &str) -> Vec<(i64, String)> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(open) = rest.find('<') {
        let tail = &rest[open + 1..];
        let Some(close) = tail.find('>') else {
            break;
        };
        let tag = &tail[..close];
        if let Some(ms) = lrc_time_ms(tag) {
            let after = &tail[close + 1..];
            let next_tag = after.find('<').unwrap_or(after.len());
            let word = after[..next_tag].trim();
            if !word.is_empty() {
                out.push((ms, word.to_owned()));
            }
            rest = &after[next_tag..];
        } else {
            rest = &tail[close + 1..];
        }
    }
    out
}

/// Parses ASS/SSA `Dialogue:` lines including karaoke word durations
/// (`{\kNN}`, `{\kfNN}`, `{\koNN}` in centiseconds).
pub fn parse_ass_karaoke(text: &str) -> Vec<TimedCue> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut start_col = 1usize;
    let mut end_col = 2usize;
    let mut text_col = 9usize;
    let mut cols = 10usize;
    let mut in_events = false;
    let mut out = Vec::new();
    for raw in text.lines().map(|l| l.trim_end_matches('\r')) {
        let trimmed = raw.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_events = trimmed.eq_ignore_ascii_case("[Events]");
            continue;
        }
        if let Some(fmt) = trimmed.strip_prefix("Format:")
            && (in_events || trimmed.contains("Start"))
        {
            let names: Vec<&str> = fmt.split(',').map(str::trim).collect();
            if let (Some(s), Some(e), Some(t)) = (
                names.iter().position(|n| n.eq_ignore_ascii_case("Start")),
                names.iter().position(|n| n.eq_ignore_ascii_case("End")),
                names.iter().position(|n| n.eq_ignore_ascii_case("Text")),
            ) {
                start_col = s;
                end_col = e;
                text_col = t;
                cols = names.len();
            }
            continue;
        }
        let Some(body) = trimmed.strip_prefix("Dialogue:") else {
            continue;
        };
        let parts: Vec<&str> = body.splitn(cols.max(text_col + 1), ',').collect();
        let (Some(s_str), Some(e_str), Some(t_str)) =
            (parts.get(start_col), parts.get(end_col), parts.get(text_col))
        else {
            continue;
        };
        let (Some(start), Some(end)) = (time(s_str.trim()), time(e_str.trim())) else {
            continue;
        };
        let (plain, words) = parse_ass_karaoke_text(t_str, start);
        if !plain.trim().is_empty() {
            out.push(TimedCue {
                start,
                end,
                text: plain,
                words,
                translation: None,
            });
        }
    }
    out
}

fn parse_ass_karaoke_text(raw: &str, start: Tick) -> (String, Vec<TimedWordSpan>) {
    let mut words = Vec::new();
    let mut cur_ticks = start.get();
    let mut rest = raw;
    let mut pending_dur_ms: Option<i64> = None;
    let mut plain = String::new();
    while let Some(open) = rest.find('{') {
        let before = &rest[..open];
        if !before.trim().is_empty() {
            let chunk = before.replace("\\N", "\n").replace("\\n", "\n").replace("\\h", " ");
            if let Some(dur_ms) = pending_dur_ms.take() {
                let txt = chunk.trim();
                if !txt.is_empty() {
                    let w_start = cur_ticks;
                    let w_end = cur_ticks.saturating_add(dur_ms.saturating_mul(TICKS_PER_MS));
                    words.push(TimedWordSpan {
                        text: txt.to_owned(),
                        start: Tick::new(w_start),
                        end: Tick::new(w_end),
                    });
                    cur_ticks = w_end;
                }
            }
            plain.push_str(&chunk);
        } else {
            plain.push_str(before);
        }
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find('}') else {
            rest = "";
            break;
        };
        let tag_body = &after_open[..close];
        // Match `\kfNN`, `\koNN`, `\Knn`, `\kNN` (centiseconds).
        for part in tag_body.split('\\').skip(1) {
            let digits_str = part
                .strip_prefix("kf")
                .or_else(|| part.strip_prefix("ko"))
                .or_else(|| part.strip_prefix('K'))
                .or_else(|| part.strip_prefix('k'));
            if let Some(ds) = digits_str {
                let num_len = ds.chars().take_while(|c| c.is_ascii_digit()).count();
                if num_len > 0
                    && let Ok(cs) = ds[..num_len].parse::<i64>()
                {
                    pending_dur_ms = Some(cs * 10);
                }
            }
        }
        rest = &after_open[close + 1..];
    }
    if !rest.is_empty() {
        let chunk = rest.replace("\\N", "\n").replace("\\n", "\n").replace("\\h", " ");
        if let Some(dur_ms) = pending_dur_ms.take() {
            let txt = chunk.trim();
            if !txt.is_empty() {
                let w_end = cur_ticks.saturating_add(dur_ms.saturating_mul(TICKS_PER_MS));
                words.push(TimedWordSpan {
                    text: txt.to_owned(),
                    start: Tick::new(cur_ticks),
                    end: Tick::new(w_end),
                });
            }
        }
        plain.push_str(&chunk);
    }
    (plain.trim().to_owned(), words)
}

/// Auto-detects SRT, WebVTT, ASS/SSA (with karaoke `\kf`), or Enhanced LRC
/// and returns [`TimedCue`]s preserving explicit word timestamps.
pub fn parse_any_timed(text: &str) -> Vec<TimedCue> {
    let clean = text.strip_prefix('\u{feff}').unwrap_or(text);
    let head = clean.trim_start();
    if head.starts_with("WEBVTT") {
        parse_vtt(clean)
            .into_iter()
            .map(|c| TimedCue {
                start: c.start,
                end: c.end,
                text: c.text,
                words: Vec::new(),
                translation: None,
            })
            .collect()
    } else if clean.lines().any(|line| {
        let trimmed = line.trim_start();
        trimmed.eq_ignore_ascii_case("[Script Info]") || trimmed.starts_with("Dialogue:")
    }) {
        parse_ass_karaoke(clean)
    } else if clean.contains("-->") {
        parse(clean)
            .into_iter()
            .map(|c| TimedCue {
                start: c.start,
                end: c.end,
                text: c.text,
                words: Vec::new(),
                translation: None,
            })
            .collect()
    } else {
        parse_lrc_enhanced(clean)
    }
}

/// Writes timed cues as Enhanced LRC (`[mm:ss.xx]<mm:ss.xx>word ...`).
pub fn write_lrc_enhanced(cues: &[TimedCue]) -> String {
    let fmt = |t: Tick| {
        let millis = (t.get().max(0) + TICKS_PER_MS / 2) / TICKS_PER_MS;
        let mins = millis / 60_000;
        let secs = (millis / 1000) % 60;
        let cs = (millis % 1000) / 10;
        format!("{mins:02}:{secs:02}.{cs:02}")
    };
    let mut out = String::new();
    for cue in cues {
        if cue.words.is_empty() {
            let joined = cue.text.lines().map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
            if !joined.is_empty() {
                out.push_str(&format!("[{}]{joined}\n", fmt(cue.start)));
            }
        } else {
            let words = cue
                .words
                .iter()
                .map(|w| format!("<{}>{}", fmt(w.start), w.text.trim()))
                .collect::<Vec<_>>()
                .join(" ");
            out.push_str(&format!("[{}]{words}\n", fmt(cue.start)));
        }
        if let Some(tr) = cue.translation.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            out.push_str(&format!("[{}]{tr}\n", fmt(cue.start)));
        }
    }
    out
}

/// Writes timed cues as ASS v4.00+ with progressive karaoke `{\kfNN}` tags
/// whenever explicit word timestamps exist.
pub fn write_ass_karaoke(cues: &[TimedCue]) -> String {
    let ass_clock = |t: Tick| {
        let millis = (t.get().max(0) + TICKS_PER_MS / 2) / TICKS_PER_MS;
        let total_s = millis / 1000;
        let cs = (millis % 1000) / 10;
        format!(
            "{}:{:02}:{:02}.{cs:02}",
            total_s / 3600,
            (total_s / 60) % 60,
            total_s % 60
        )
    };
    let mut out = String::from(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n\
         [V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Hanken Grotesk,64,&H0000D6FF,&H00FFFFFF,&H00000000,&H80000000,-1,0,0,0,100,100,0,0,1,3,1,2,40,40,60,1\n\n\
         [Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for cue in cues {
        let text = if cue.words.is_empty() {
            cue.text
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join("\\N")
        } else {
            cue.words
                .iter()
                .map(|w| {
                    let cs = ((w.end.get() - w.start.get()).max(0) / (TICKS_PER_MS * 10)).max(1);
                    format!("{{\\kf{cs}}}{} ", w.text.trim())
                })
                .collect::<String>()
                .trim_end()
                .to_owned()
        };
        if !text.is_empty() {
            out.push_str(&format!(
                "Dialogue: 0,{},{},Default,,0,0,0,,{text}\n",
                ass_clock(cue.start),
                ass_clock(cue.end)
            ));
        }
    }
    out
}

/// Converts [`TimedCue`]s into timeline caption [`concat_doc::commands::Cue`]s,
/// preserving exact character ranges for every timed word.
pub fn to_timed_captions(cues: Vec<TimedCue>) -> Vec<concat_doc::commands::Cue> {
    cues.into_iter()
        .filter(|cue| !cue.text.trim().is_empty())
        .map(|cue| {
            let content = cue.text.trim().to_owned();
            let zero = cue.start.get() as f64 / TICKS_PER_SECOND as f64;
            let mut times = Vec::new();
            let mut search_from = 0usize;
            for w in &cue.words {
                let wt = w.text.trim();
                if wt.is_empty() {
                    continue;
                }
                if let Some(rel) = content[search_from..].find(wt) {
                    let byte_from = search_from + rel;
                    let byte_to = byte_from + wt.len();
                    let char_from = content[..byte_from].chars().count() as u32;
                    let char_to = content[..byte_to].chars().count() as u32;
                    let ws = (w.start.get() as f64 / TICKS_PER_SECOND as f64 - zero).max(0.0);
                    let we = (w.end.get() as f64 / TICKS_PER_SECOND as f64 - zero).max(ws);
                    times.push(concat_doc::model::TimedWord {
                        start: ws,
                        end: we,
                        from: char_from,
                        to: char_to,
                        keyword: false,
                    });
                    search_from = byte_to;
                }
            }
            concat_doc::commands::Cue {
                start: cue.start,
                len: (cue.end - cue.start)
                    .to_len()
                    .unwrap_or(concat_doc::commands::MIN_LEN),
                words: content,
                times,
                heard: None,
            }
        })
        .collect()
}

/// Formats cues according to `path`'s extension (`.vtt`, `.lrc`, `.ass`/`.ssa`,
/// or SubRip `.srt` otherwise).
pub fn write_for_path(path: &std::path::Path, cues: &[Cue]) -> String {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("vtt") => write_vtt(cues),
        Some("lrc") => write_lrc(cues),
        Some("ass" | "ssa") => write_ass(cues),
        _ => write(cues),
    }
}

/// Cues as captions where the file times them, the empty ones left out.
/// A cue shorter than a clip can be gets the shortest a clip is.
pub fn to_captions(cues: Vec<Cue>) -> Vec<concat_doc::commands::Cue> {
    cues.into_iter()
        .filter(|cue| !cue.text.trim().is_empty())
        .map(|cue| concat_doc::commands::Cue {
            start: cue.start,
            len: (cue.end - cue.start)
                .to_len()
                .unwrap_or(concat_doc::commands::MIN_LEN),
            words: cue.text.trim().to_owned(),
            times: Vec::new(),
            heard: None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(millis: i64) -> Tick {
        Tick::new(millis * TICKS_PER_MS)
    }

    #[test]
    fn a_file_reads_as_its_cues() {
        let cues = parse(
            "\u{feff}1\r\n00:00:01,000 --> 00:00:02,500\r\nHello\r\nthere\r\n\r\n\
             2\r\n00:01:02.05 --> 00:01:03,000 X1:10 X2:20\r\nAgain\r\n",
        );
        assert_eq!(
            cues,
            vec![
                Cue {
                    start: ms(1000),
                    end: ms(2500),
                    text: "Hello\nthere".into(),
                },
                Cue {
                    start: ms(62_050),
                    end: ms(63_000),
                    text: "Again".into(),
                },
            ]
        );
    }

    #[test]
    fn what_is_written_reads_back_the_same() {
        let cues = vec![
            Cue {
                start: ms(1000),
                end: ms(1100),
                text: "Olá\nAção".into(),
            },
            Cue {
                start: ms(3_725_000),
                end: ms(3_726_001),
                text: "Fim".into(),
            },
        ];
        let text = write(&cues);
        assert!(text.starts_with("1\n00:00:01,000 --> 00:00:01,100\nOlá\nAção\n\n2\n01:02:05,000"));
        assert_eq!(parse(&text), cues);
    }

    #[test]
    fn a_blank_line_inside_words_is_not_written_and_junk_has_no_cues() {
        let cue = Cue {
            start: ms(0),
            end: ms(1000),
            text: "One\n\nTwo".into(),
        };
        assert_eq!(parse(&write(&[cue]))[0].text, "One\nTwo");
        assert!(parse("not subtitles at all\n\nreally").is_empty());
        assert!(parse("").is_empty());
        assert!(parse("1\n00:00:xx,000 --> 00:00:01,000\nNo\n").is_empty());
    }

    /// The formatting players draw is not words: italics, bold, a font's
    /// colour and an override block go, in any case, a line that was
    /// nothing else goes with them, and brackets that are words stay.
    #[test]
    fn formatting_never_reads_as_words() {
        let cues = parse(
            "1\n00:00:01,000 --> 00:00:02,000\n{\\an8}<i>Up here</i>\n\
             <FONT color=\"#ffff00\">Yellow</FONT> and <B>bold</b>\n\
             <i></i>\n\n\
             2\n00:00:03,000 --> 00:00:04,000\nI <3 you, a < b and c > d\n{not a block}\n",
        );
        assert_eq!(cues[0].text, "Up here\nYellow and bold");
        assert_eq!(cues[1].text, "I <3 you, a < b and c > d\n{not a block}");
    }

    /// UTF-8 with or without its mark, UTF-16 in either byte order by its
    /// mark, and the Windows code page of Western Europe for bytes that
    /// are not UTF-8, accented letters and curly quotes included.
    #[test]
    fn every_encoding_subtitles_come_in_reads() {
        let text = "1\n00:00:01,000 --> 00:00:02,000\nAção, “café”\n";
        assert_eq!(decode(text.as_bytes()), text);
        let marked: Vec<u8> = [0xEF, 0xBB, 0xBF].into_iter().chain(text.bytes()).collect();
        assert_eq!(decode(&marked), text);

        let little: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        assert_eq!(decode(&little), text);
        let big: Vec<u8> = [0xFE, 0xFF]
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_be_bytes))
            .collect();
        assert_eq!(decode(&big), text);
        assert_eq!(parse(&decode(&little))[0].text, "Ação, “café”");

        // "Ação, “café” – Œuvre €5" as Windows-1252 writes it.
        let ansi = b"A\xe7\xe3o, \x93caf\xe9\x94 \x96 \x8cuvre \x805";
        assert_eq!(decode(ansi), "Ação, “café” – Œuvre €5");
    }

    #[test]
    fn vtt_lrc_and_ass_round_trip_through_parse_any() {
        let cues = vec![
            Cue {
                start: ms(1200),
                end: ms(3400),
                text: "First line\nSecond".into(),
            },
            Cue {
                start: ms(5000),
                end: ms(8000),
                text: "Next verse".into(),
            },
        ];

        let vtt = write_vtt(&cues);
        assert_eq!(parse_any(&vtt), cues);
        let short_vtt = "WEBVTT\n\nNOTE ignore\n\n00:02.500 --> 00:04.000\n<v Singer>Hello</v>\n";
        assert_eq!(parse_any(short_vtt)[0].text, "Hello");
        assert_eq!(parse_any(short_vtt)[0].start, ms(2500));

        let ass = write_ass(&cues);
        assert_eq!(parse_any(&ass), cues);
        let tagged = "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.50,Default,,0,0,0,,{\\an8\\b1}Hi\\Nthere\n";
        assert_eq!(parse_any(tagged)[0].text, "Hi\nthere");

        let lrc_raw = "[ti:Song]\n[offset:500]\n[00:01.00][00:10.00]Chorus <00:01.50>line\n[00:04.00]Bridge\n";
        let lrc = parse_any(lrc_raw);
        assert_eq!(lrc.len(), 3);
        assert_eq!(lrc[0].start, ms(1500));
        assert_eq!(lrc[0].text, "Chorus line");
        assert_eq!(lrc[0].end, ms(4500));
        assert_eq!(lrc[2].start, ms(10_500));
        assert_eq!(write_lrc(&cues), "[00:01.20]First line Second\n[00:05.00]Next verse\n");
    }

    #[test]
    fn enhanced_lrc_and_ass_karaoke_preserve_word_timestamps() {
        let elrc = "[00:01.00]<00:01.00>Hello <00:01.40>world || నమస్కారం ప్రపంచం\n[00:02.50]<00:02.50>Next\n";
        let parsed = parse_any_timed(elrc);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].text, "Hello world");
        assert_eq!(parsed[0].translation.as_deref(), Some("నమస్కారం ప్రపంచం"));
        assert_eq!(parsed[0].words.len(), 2);
        assert_eq!(parsed[0].words[0].start, ms(1000));
        assert_eq!(parsed[0].words[1].start, ms(1400));
        let written_lrc = write_lrc_enhanced(&parsed);
        assert!(written_lrc.contains("<00:01.00>Hello <00:01.40>world"));

        let ass_k = write_ass_karaoke(&parsed);
        assert!(ass_k.contains("{\\kf"));
        let reparsed = parse_ass_karaoke(&ass_k);
        assert_eq!(reparsed.len(), 2);
        assert_eq!(reparsed[0].words.len(), 2);
        assert_eq!(reparsed[0].words[0].text, "Hello");
    }
}
