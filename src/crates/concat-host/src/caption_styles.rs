// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! Caption styles, as packages: a folder holding `caption.toml`, which
//! says how a caption's words are laid on screen (the layout), how they
//! look (the look), how each word looks by where it stands against the
//! word being said, how the spoken word comes in, and which colours the
//! captions of a lane take in turn.
//!
//! The styles that ship with the app are packages like any other, under
//! `caption-styles/` beside this crate and built into it; the ones a user
//! installs are folders under [`AppDirs::caption_styles`]. Nothing in the
//! app names a style: the picker, the phone and the API list what is
//! here, built-in first.
//!
//! ```toml
//! format = 1
//!
//! [caption]
//! id = "someone.bold"
//! [caption.names]
//! en = "Bold"
//!
//! [layout]
//! chars_per_line = 24
//! lines = 1
//!
//! [look]
//! font_weight = 900
//! outline = "#000000"
//! outline_width = 0.006
//!
//! [words.spoken]
//! color = "#ffd60a"
//! scale = 1.15
//!
//! [motion]
//! kind = "pop"
//! seconds = 0.18
//! ```

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use concat_doc::model::{
    Color, TextCase, Title, VarietyOrder, WordLook, WordLooks, WordMotion, WordMotionKind,
    WordVariety,
};
use serde::Deserialize;

use crate::captions::Layout;
use crate::dirs::AppDirs;

/// The package format this build reads. Bumped when `caption.toml`
/// changes in a way an older build could not read, so a package written
/// for a newer Concat says so rather than loading wrong.
pub const FORMAT: u32 = 1;

/// The author of the styles that ship with the app: `concat.classic`. A
/// package of the user's own may not be under it.
pub const BUILTIN_AUTHOR: &str = "concat";

/// The style a caption is placed in when none is asked for.
pub const CLASSIC: &str = "concat.classic";

/// The built-in styles' files, plain first.
const BUILTIN_SOURCES: &[&str] = &[
    include_str!("../caption-styles/concat.classic/caption.toml"),
    include_str!("../caption-styles/concat.highlight/caption.toml"),
    include_str!("../caption-styles/concat.lyric-bold-poster/caption.toml"),
    include_str!("../caption-styles/concat.lyric-retro-wide/caption.toml"),
    include_str!("../caption-styles/concat.lyric-swipe-glow/caption.toml"),
    include_str!("../caption-styles/concat.lyric-dark-wave/caption.toml"),
    include_str!("../caption-styles/concat.lyric-hip-hop-stack/caption.toml"),
    include_str!("../caption-styles/concat.lyric-scanline/caption.toml"),
    include_str!("../caption-styles/concat.lyric-text-popup/caption.toml"),
    include_str!("../caption-styles/concat.lyric-lyric-scroll/caption.toml"),
    include_str!("../caption-styles/concat.lyric-poem/caption.toml"),
    include_str!("../caption-styles/concat.lyric-vhs-blue/caption.toml"),
    include_str!("../caption-styles/concat.lyric-crt-pink/caption.toml"),
    include_str!("../caption-styles/concat.lyric-rockstar/caption.toml"),
    include_str!("../caption-styles/concat.lyric-gold-flip/caption.toml"),
    include_str!("../caption-styles/concat.lyric-dew-drops/caption.toml"),
    include_str!("../caption-styles/concat.lyric-rainstorm/caption.toml"),
    include_str!("../caption-styles/concat.lyric-wipe-away/caption.toml"),
    include_str!("../caption-styles/concat.lyric-paper-cut/caption.toml"),
    include_str!("../caption-styles/concat.lyric-midnight-player/caption.toml"),
    include_str!("../caption-styles/concat.lyric-bare-type/caption.toml"),
    include_str!("../caption-styles/concat.lyric-ink-type/caption.toml"),
    include_str!("../caption-styles/concat.karaoke/caption.toml"),
    include_str!("../caption-styles/concat.pop/caption.toml"),
    include_str!("../caption-styles/concat.flash/caption.toml"),
    include_str!("../caption-styles/concat.box/caption.toml"),
    include_str!("../caption-styles/concat.subtle/caption.toml"),
    // Lyrics
    include_str!("../caption-styles/concat.lyrics-fade/caption.toml"),
    include_str!("../caption-styles/concat.lyrics-glow/caption.toml"),
    include_str!("../caption-styles/concat.lyrics-minimal/caption.toml"),
    include_str!("../caption-styles/concat.lyrics-neon/caption.toml"),
    // Trending / short-form
    include_str!("../caption-styles/concat.creator-bounce/caption.toml"),
    include_str!("../caption-styles/concat.viral-pill/caption.toml"),
    include_str!("../caption-styles/concat.podcast-bold/caption.toml"),
    include_str!("../caption-styles/concat.street-hype/caption.toml"),
    // Unique / aesthetic
    include_str!("../caption-styles/concat.cine-serif/caption.toml"),
    include_str!("../caption-styles/concat.typewriter/caption.toml"),
    include_str!("../caption-styles/concat.marker-note/caption.toml"),
    include_str!("../caption-styles/concat.retro-pixel/caption.toml"),
    // Pro AI Captions & Animated Lyrics Studio pack (40 total built-ins)
    include_str!("../caption-styles/concat.viral-shorts/caption.toml"),
    include_str!("../caption-styles/concat.hormozi-bold/caption.toml"),
    include_str!("../caption-styles/concat.mrbeast-style/caption.toml"),
    include_str!("../caption-styles/concat.gaming-neon/caption.toml"),
    include_str!("../caption-styles/concat.karaoke-gradient/caption.toml"),
    include_str!("../caption-styles/concat.cinematic-lyrics/caption.toml"),
    include_str!("../caption-styles/concat.spotify-lyrics/caption.toml"),
    include_str!("../caption-styles/concat.glitch/caption.toml"),
    include_str!("../caption-styles/concat.rgb-split/caption.toml"),
    include_str!("../caption-styles/concat.comic-book/caption.toml"),
    include_str!("../caption-styles/concat.minimal-white/caption.toml"),
    include_str!("../caption-styles/concat.instagram-reels/caption.toml"),
    include_str!("../caption-styles/concat.tiktok-bold/caption.toml"),
    include_str!("../caption-styles/concat.anime-style/caption.toml"),
    include_str!("../caption-styles/concat.gradient-fill/caption.toml"),
    include_str!("../caption-styles/concat.floating-words/caption.toml"),
    include_str!("../caption-styles/concat.beat-sync/caption.toml"),
    include_str!("../caption-styles/concat.emotional-zoom/caption.toml"),
    include_str!("../caption-styles/concat.handwritten/caption.toml"),
    include_str!("../caption-styles/concat.dynamic-typo/caption.toml"),
    include_str!("../caption-styles/concat.rap-lyrics/caption.toml"),
];

/// One caption style, ready to place captions in.
#[derive(Clone, Debug, PartialEq)]
pub struct CaptionPackage {
    /// What it is asked for by: `author.name`, lower case.
    pub id: String,
    /// The key its name is translated under, for a built-in.
    pub name_key: Option<String>,
    /// Its name by language code; English is always there.
    pub names: BTreeMap<String, String>,
    /// The line its card shows, saying what the style does, by language
    /// code; none for a style that wrote none.
    pub samples: BTreeMap<String, String>,
    /// How its words are laid on screen.
    pub layout: Layout,
    /// Its size as a multiple of the size picked for captions.
    pub size: f64,
    /// The look, as a caption's title with no words, at a size of one.
    pub look: Title,
    /// Whether it ships with the app.
    pub builtin: bool,
    /// The folder it was read from, for one installed.
    pub folder: Option<PathBuf>,
}

/// What `texts` holds for `language`: for its tag as given ("pt-BR"),
/// then for it with less after it ("fr-CA" as "fr"), Chinese as "zh-TW"
/// where it is written traditionally and "zh-Hans" elsewhere; else in
/// English.
fn in_language<'a>(texts: &'a BTreeMap<String, String>, language: &str) -> Option<&'a String> {
    let traditional = ["Hant", "TW", "HK", "MO"]
        .iter()
        .any(|part| language.split(['-', '_']).any(|piece| piece == *part));
    if (language == "zh" || language.starts_with("zh-"))
        && let Some(text) = texts.get(if traditional { "zh-TW" } else { "zh-Hans" })
    {
        return Some(text);
    }
    let mut tag = language.replace('_', "-");
    loop {
        if let Some(text) = texts.get(&tag) {
            return Some(text);
        }
        match tag.rfind('-') {
            Some(cut) => tag.truncate(cut),
            None => break,
        }
    }
    texts.get("en")
}

impl CaptionPackage {
    /// Its name in `language` (a code such as "fr"), or in English where
    /// it has none in that language.
    pub fn name(&self, language: &str) -> &str {
        in_language(&self.names, language).map_or(self.id.as_str(), String::as_str)
    }

    /// The category used by the Captions picker filter tabs:
    /// `"lyrics"`, `"trending"`, `"gaming"`, `"aesthetic"`, `"custom"`, or `"classic"`.
    pub fn category(&self) -> &'static str {
        if !self.builtin {
            return "custom";
        }
        match self.id.as_str() {
            id if id.starts_with("concat.lyric-") => "lyrics",
            "concat.karaoke"
            | "concat.karaoke-gradient"
            | "concat.cinematic-lyrics"
            | "concat.spotify-lyrics"
            | "concat.lyrics-fade"
            | "concat.lyrics-glow"
            | "concat.lyrics-minimal"
            | "concat.lyrics-neon"
            | "concat.rap-lyrics"
            | "concat.emotional-zoom" => "lyrics",
            "concat.pop"
            | "concat.flash"
            | "concat.creator-bounce"
            | "concat.viral-pill"
            | "concat.viral-shorts"
            | "concat.hormozi-bold"
            | "concat.mrbeast-style"
            | "concat.instagram-reels"
            | "concat.tiktok-bold"
            | "concat.podcast-bold"
            | "concat.street-hype"
            | "concat.beat-sync"
            | "concat.dynamic-typo" => "trending",
            "concat.gaming-neon"
            | "concat.glitch"
            | "concat.rgb-split"
            | "concat.retro-pixel"
            | "concat.anime-style"
            | "concat.comic-book" => "gaming",
            "concat.cine-serif"
            | "concat.typewriter"
            | "concat.marker-note"
            | "concat.minimal-white"
            | "concat.gradient-fill"
            | "concat.floating-words"
            | "concat.handwritten" => "aesthetic",
            _ => "classic",
        }
    }

    /// Exports this template as a portable JSON object suitable for sharing,
    /// backup, or MCP template interchange.
    pub fn to_json(&self) -> serde_json::Value {
        let hex = |c: Color| format!("#{:02x}{:02x}{:02x}{:02x}", c.r, c.g, c.b, c.a);
        let word_json = |w: &WordLook| {
            serde_json::json!({
                "color": w.color.map(hex),
                "plate": w.plate.map(hex),
                "scale": w.scale,
                "opacity": w.opacity,
                "outline": w.stroke_color.map(hex),
                "fontWeight": w.font_weight,
            })
        };
        let motion_json = self
            .look
            .word_looks
            .as_ref()
            .and_then(|wl| wl.motion.as_ref())
            .map(|m| {
                serde_json::json!({
                    "kind": m.kind.as_str(),
                    "seconds": m.seconds,
                    "intensity": m.intensity,
                    "delay": m.delay,
                    "easing": match m.easing {
                        concat_doc::model::MotionEasing::Linear => "linear",
                        concat_doc::model::MotionEasing::EaseIn => "ease-in",
                        concat_doc::model::MotionEasing::EaseOut
                        | concat_doc::model::MotionEasing::Unknown(_) => "ease-out",
                        concat_doc::model::MotionEasing::Ease => "ease",
                        concat_doc::model::MotionEasing::Spring => "spring",
                    },
                    "exitKind": m.exit_kind.as_ref().map(|k| k.as_str()),
                    "exitSeconds": m.exit_seconds,
                })
            });
        let variety_json = self
            .look
            .word_looks
            .as_ref()
            .and_then(|wl| wl.variety.as_ref())
            .map(|v| {
                serde_json::json!({
                    "spokenColors": v.colors.iter().copied().map(hex).collect::<Vec<_>>(),
                    "order": match v.order {
                        VarietyOrder::Shuffle => "shuffle",
                        _ => "sequence",
                    },
                })
            });
        serde_json::json!({
            "format": FORMAT,
            "id": self.id,
            "name": self.name("en"),
            "category": self.category(),
            "builtin": self.builtin,
            "layout": {
                "charsPerLine": self.layout.chars_per_line,
                "lines": self.layout.lines,
                "wordsPerLine": self.layout.words_per_line,
                "maxSeconds": self.layout.max_seconds,
            },
            "look": {
                "fontFamily": self.look.font_family,
                "fontWeight": self.look.font_weight,
                "size": self.size,
                "color": hex(self.look.color),
                "case": match self.look.case {
                    TextCase::Upper => "upper",
                    TextCase::Lower => "lower",
                    TextCase::Sentence => "sentence",
                    _ => "original",
                },
                "outline": (self.look.stroke_width > 0.0).then(|| hex(self.look.stroke_color)),
                "outlineWidth": self.look.stroke_width,
                "shadow": self.look.shadow,
                "plate": self.look.plate.map(hex),
                "plateRadius": self.look.plate_radius,
                "lineHeight": self.look.line_height,
            },
            "words": self.look.word_looks.as_ref().map(|wl| serde_json::json!({
                "upcoming": word_json(&wl.upcoming),
                "spoken": word_json(&wl.spoken),
                "said": word_json(&wl.said),
                "keyword": word_json(&wl.keyword),
                "otherLine": word_json(&wl.other_line),
            })),
            "motion": motion_json,
            "variety": variety_json,
        })
    }

    /// Serializes this package as a valid `caption.toml` file (user templates
    /// must not use the reserved `concat.` author prefix).
    pub fn to_toml(&self) -> String {
        let hex = |c: Color| format!("#{:02x}{:02x}{:02x}{:02x}", c.r, c.g, c.b, c.a);
        let mut lines = vec![
            format!("format = {FORMAT}"),
            String::new(),
            "[caption]".to_owned(),
            format!("id = {:?}", self.id),
            "[caption.names]".to_owned(),
            format!("en = {:?}", self.name("en")),
            String::new(),
            "[layout]".to_owned(),
            format!("chars_per_line = {}", self.layout.chars_per_line),
            format!("lines = {}", self.layout.lines),
        ];
        if let Some(wpl) = self.layout.words_per_line {
            lines.push(format!("words_per_line = {wpl}"));
        }
        lines.push(format!("max_seconds = {}", self.layout.max_seconds));
        lines.extend([
            String::new(),
            "[look]".to_owned(),
            format!("font_family = {:?}", self.look.font_family),
            format!("font_weight = {}", self.look.font_weight),
            format!("size = {}", self.size),
            format!("color = {:?}", hex(self.look.color)),
            format!(
                "case = {:?}",
                match self.look.case {
                    TextCase::Upper => "upper",
                    TextCase::Lower => "lower",
                    TextCase::Sentence => "sentence",
                    _ => "original",
                }
            ),
            format!("shadow = {}", self.look.shadow),
            format!("line_height = {}", self.look.line_height),
            format!("plate_radius = {}", self.look.plate_radius),
        ]);
        if self.look.stroke_width > 0.0 {
            lines.push(format!("outline = {:?}", hex(self.look.stroke_color)));
            lines.push(format!("outline_width = {}", self.look.stroke_width));
        }
        if let Some(plate) = self.look.plate {
            lines.push(format!("plate = {:?}", hex(plate)));
        }
        if let Some(wl) = &self.look.word_looks {
            let push_word = |out: &mut Vec<String>, name: &str, w: &WordLook| {
                if w.is_empty() {
                    return;
                }
                out.push(String::new());
                out.push(format!("[words.{name}]"));
                if let Some(c) = w.color {
                    out.push(format!("color = {:?}", hex(c)));
                }
                if let Some(p) = w.plate {
                    out.push(format!("plate = {:?}", hex(p)));
                }
                if let Some(s) = w.scale {
                    out.push(format!("scale = {s}"));
                }
                if let Some(o) = w.opacity {
                    out.push(format!("opacity = {o}"));
                }
                if let Some(sc) = w.stroke_color {
                    out.push(format!("outline = {:?}", hex(sc)));
                }
                if let Some(fw) = w.font_weight {
                    out.push(format!("font_weight = {fw}"));
                }
            };
            push_word(&mut lines, "upcoming", &wl.upcoming);
            push_word(&mut lines, "spoken", &wl.spoken);
            push_word(&mut lines, "said", &wl.said);
            push_word(&mut lines, "keyword", &wl.keyword);
            push_word(&mut lines, "other_line", &wl.other_line);
            if let Some(m) = &wl.motion {
                lines.push(String::new());
                lines.push("[motion]".to_owned());
                lines.push(format!("kind = {:?}", m.kind.as_str()));
                lines.push(format!("seconds = {}", m.seconds));
                lines.push(format!("intensity = {}", m.intensity));
                lines.push(format!("delay = {}", m.delay));
                lines.push(format!(
                    "easing = {:?}",
                    match m.easing {
                        concat_doc::model::MotionEasing::Linear => "linear",
                        concat_doc::model::MotionEasing::EaseIn => "ease-in",
                        concat_doc::model::MotionEasing::EaseOut
                        | concat_doc::model::MotionEasing::Unknown(_) => "ease-out",
                        concat_doc::model::MotionEasing::Ease => "ease",
                        concat_doc::model::MotionEasing::Spring => "spring",
                    }
                ));
                if let Some(ek) = &m.exit_kind {
                    lines.push(format!("exit_kind = {:?}", ek.as_str()));
                    lines.push(format!("exit_seconds = {}", m.exit_seconds));
                }
            }
            if let Some(v) = &wl.variety {
                lines.push(String::new());
                lines.push("[variety]".to_owned());
                let cols: Vec<String> = v.colors.iter().copied().map(hex).collect();
                lines.push(format!("spoken_colors = {cols:?}"));
                lines.push(format!(
                    "order = {:?}",
                    match v.order {
                        VarietyOrder::Shuffle => "shuffle",
                        _ => "sequence",
                    }
                ));
            }
        }
        lines.push(String::new());
        lines.join("\n")
    }

    /// Parses a portable JSON template produced by [`Self::to_json`] (validates
    /// through the same strict TOML package validator).
    pub fn from_json(value: &serde_json::Value) -> Result<CaptionPackage, PackageError> {
        let obj = value.as_object().ok_or_else(|| PackageError {
            id: None,
            message: "template JSON must be an object".to_owned(),
        })?;
        let id = obj
            .get("id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("user.custom")
            .to_owned();
        let name = obj
            .get("name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("Custom Template");
        let safe_id = if id.starts_with(&format!("{BUILTIN_AUTHOR}.")) {
            format!("user.{}", id.trim_start_matches("concat."))
        } else {
            id
        };
        let mut toml_lines = vec![
            format!("format = {FORMAT}"),
            "[caption]".to_owned(),
            format!("id = {safe_id:?}"),
            "[caption.names]".to_owned(),
            format!("en = {name:?}"),
        ];
        if let Some(layout) = obj.get("layout").and_then(serde_json::Value::as_object) {
            toml_lines.push("[layout]".to_owned());
            if let Some(v) = layout.get("charsPerLine").and_then(serde_json::Value::as_u64) {
                toml_lines.push(format!("chars_per_line = {v}"));
            }
            if let Some(v) = layout.get("lines").and_then(serde_json::Value::as_u64) {
                toml_lines.push(format!("lines = {v}"));
            }
            if let Some(v) = layout.get("wordsPerLine").and_then(serde_json::Value::as_u64) {
                toml_lines.push(format!("words_per_line = {v}"));
            }
            if let Some(v) = layout.get("maxSeconds").and_then(serde_json::Value::as_f64) {
                toml_lines.push(format!("max_seconds = {v}"));
            }
        }
        if let Some(look) = obj.get("look").and_then(serde_json::Value::as_object) {
            toml_lines.push("[look]".to_owned());
            if let Some(v) = look.get("fontFamily").and_then(serde_json::Value::as_str) {
                toml_lines.push(format!("font_family = {v:?}"));
            }
            if let Some(v) = look.get("fontWeight").and_then(serde_json::Value::as_f64) {
                toml_lines.push(format!("font_weight = {v}"));
            }
            if let Some(v) = look.get("size").and_then(serde_json::Value::as_f64) {
                toml_lines.push(format!("size = {v}"));
            }
            if let Some(v) = look.get("color").and_then(serde_json::Value::as_str) {
                toml_lines.push(format!("color = {v:?}"));
            }
            if let Some(v) = look.get("case").and_then(serde_json::Value::as_str) {
                toml_lines.push(format!("case = {v:?}"));
            }
            if let Some(v) = look.get("outline").and_then(serde_json::Value::as_str) {
                toml_lines.push(format!("outline = {v:?}"));
            }
            if let Some(v) = look.get("outlineWidth").and_then(serde_json::Value::as_f64) {
                toml_lines.push(format!("outline_width = {v}"));
            }
            if let Some(v) = look.get("shadow").and_then(serde_json::Value::as_bool) {
                toml_lines.push(format!("shadow = {v}"));
            }
            if let Some(v) = look.get("plate").and_then(serde_json::Value::as_str) {
                toml_lines.push(format!("plate = {v:?}"));
            }
            if let Some(v) = look.get("plateRadius").and_then(serde_json::Value::as_f64) {
                toml_lines.push(format!("plate_radius = {v}"));
            }
            if let Some(v) = look.get("lineHeight").and_then(serde_json::Value::as_f64) {
                toml_lines.push(format!("line_height = {v}"));
            }
        }
        if let Some(words) = obj.get("words").and_then(serde_json::Value::as_object) {
            for (json_key, toml_key) in [
                ("upcoming", "upcoming"),
                ("spoken", "spoken"),
                ("said", "said"),
                ("keyword", "keyword"),
                ("otherLine", "other_line"),
            ] {
                if let Some(w) = words.get(json_key).and_then(serde_json::Value::as_object) {
                    let mut section = Vec::new();
                    if let Some(v) = w.get("color").and_then(serde_json::Value::as_str) {
                        section.push(format!("color = {v:?}"));
                    }
                    if let Some(v) = w.get("plate").and_then(serde_json::Value::as_str) {
                        section.push(format!("plate = {v:?}"));
                    }
                    if let Some(v) = w.get("scale").and_then(serde_json::Value::as_f64) {
                        section.push(format!("scale = {v}"));
                    }
                    if let Some(v) = w.get("opacity").and_then(serde_json::Value::as_f64) {
                        section.push(format!("opacity = {v}"));
                    }
                    if let Some(v) = w.get("outline").and_then(serde_json::Value::as_str) {
                        section.push(format!("outline = {v:?}"));
                    }
                    if let Some(v) = w.get("fontWeight").and_then(serde_json::Value::as_f64) {
                        section.push(format!("font_weight = {v}"));
                    }
                    if !section.is_empty() {
                        toml_lines.push(format!("[words.{toml_key}]"));
                        toml_lines.extend(section);
                    }
                }
            }
        }
        if let Some(motion) = obj.get("motion").and_then(serde_json::Value::as_object) {
            toml_lines.push("[motion]".to_owned());
            if let Some(v) = motion.get("kind").and_then(serde_json::Value::as_str) {
                toml_lines.push(format!("kind = {v:?}"));
            }
            if let Some(v) = motion.get("seconds").and_then(serde_json::Value::as_f64) {
                toml_lines.push(format!("seconds = {v}"));
            }
            if let Some(v) = motion.get("intensity").and_then(serde_json::Value::as_f64) {
                toml_lines.push(format!("intensity = {v}"));
            }
            if let Some(v) = motion.get("delay").and_then(serde_json::Value::as_f64) {
                toml_lines.push(format!("delay = {v}"));
            }
            if let Some(v) = motion.get("easing").and_then(serde_json::Value::as_str) {
                toml_lines.push(format!("easing = {v:?}"));
            }
            if let Some(v) = motion.get("exitKind").and_then(serde_json::Value::as_str) {
                toml_lines.push(format!("exit_kind = {v:?}"));
            }
            if let Some(v) = motion.get("exitSeconds").and_then(serde_json::Value::as_f64) {
                toml_lines.push(format!("exit_seconds = {v}"));
            }
        }
        if let Some(variety) = obj.get("variety").and_then(serde_json::Value::as_object)
            && let Some(cols) = variety
                .get("spokenColors")
                .and_then(serde_json::Value::as_array)
        {
            let list: Vec<String> = cols
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(|s| format!("{s:?}"))
                .collect();
            if !list.is_empty() {
                toml_lines.push("[variety]".to_owned());
                toml_lines.push(format!("spoken_colors = [{}]", list.join(", ")));
                if let Some(ord) = variety.get("order").and_then(serde_json::Value::as_str) {
                    toml_lines.push(format!("order = {ord:?}"));
                }
            }
        }
        CaptionPackage::parse(&toml_lines.join("\n"), false)
    }

    /// Saves a user-defined template as `<dir>/<slug>/caption.toml`.
    pub fn save_custom(dirs: &AppDirs, package: &CaptionPackage) -> Result<PathBuf, PackageError> {
        let safe_id = package
            .id
            .strip_prefix(&format!("{BUILTIN_AUTHOR}."))
            .map(|rest| format!("user.{rest}"))
            .unwrap_or_else(|| package.id.clone());
        let mut copy = package.clone();
        copy.id = safe_id.clone();
        copy.builtin = false;
        copy.name_key = None;
        let toml = copy.to_toml();
        // Validate round-trip before writing to disk.
        CaptionPackage::parse(&toml, false)?;
        let slug = safe_id.replace('.', "-");
        let folder = dirs.caption_styles().join(slug);
        std::fs::create_dir_all(&folder).map_err(|e| PackageError {
            id: Some(safe_id.clone()),
            message: format!("{}: {e}", folder.display()),
        })?;
        let file = folder.join("caption.toml");
        std::fs::write(&file, toml).map_err(|e| PackageError {
            id: Some(safe_id),
            message: format!("{}: {e}", file.display()),
        })?;
        Ok(file)
    }

    /// The line its card shows in `language`, or in English where it has
    /// none in that language; none where it wrote none at all.
    pub fn sample(&self, language: &str) -> Option<&str> {
        in_language(&self.samples, language).map(String::as_str)
    }

    /// The style as a caption's title with no words, at `font_size` (the
    /// size picked) times its own size.
    pub fn title(&self, font_size: f64) -> Title {
        Title {
            font_size: font_size * self.size,
            ..self.look.clone()
        }
    }

    /// The package `source` describes, as one of the built-ins when
    /// `builtin`. Every error says what is wrong and where.
    pub fn parse(source: &str, builtin: bool) -> Result<CaptionPackage, PackageError> {
        let file: File = toml::from_str(source).map_err(|error| PackageError {
            id: None,
            message: error.to_string(),
        })?;
        let id = file.caption.id.clone();
        let fail = |message: String| PackageError {
            id: Some(id.clone()),
            message,
        };
        if file.format > FORMAT {
            return Err(fail(format!(
                "written for a newer Concat (format {}); this one reads format {FORMAT}",
                file.format
            )));
        }
        if file.format == 0 {
            return Err(fail("`format` starts at 1".to_owned()));
        }
        let well_named = id.split_once('.').is_some_and(|(author, name)| {
            let part = |part: &str| {
                !part.is_empty()
                    && part
                        .chars()
                        .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
            };
            part(author) && part(name)
        });
        if !well_named {
            return Err(fail(format!(
                "`{id}` is not an id: `author.name`, lower-case letters, digits and dashes"
            )));
        }
        let author_is_ours = id.starts_with(&format!("{BUILTIN_AUTHOR}."));
        if author_is_ours && !builtin {
            return Err(fail(format!(
                "`{id}` is under `{BUILTIN_AUTHOR}.`, the author of the styles that ship with \
                 the app; a style of your own is `author.name`"
            )));
        }
        if file.caption.name_key.is_some() && !builtin {
            return Err(fail(
                "`name_key` is for the styles that ship with the app; a style of your own names \
                 itself in `[caption.names]`"
                    .to_owned(),
            ));
        }
        if file
            .caption
            .names
            .get("en")
            .is_none_or(|name| name.trim().is_empty())
        {
            return Err(fail(
                "`[caption.names]` needs `en`, its name in English".to_owned(),
            ));
        }
        let layout = file.layout.unwrap_or_default().layout().map_err(&fail)?;
        let (look, size) = file.look.title().map_err(&fail)?;
        let word_looks = WordLooks {
            upcoming: file.words.upcoming.look("words.upcoming").map_err(&fail)?,
            spoken: file.words.spoken.look("words.spoken").map_err(&fail)?,
            said: file.words.said.look("words.said").map_err(&fail)?,
            keyword: file.words.keyword.look("words.keyword").map_err(&fail)?,
            other_line: file
                .words
                .other_line
                .look("words.other_line")
                .map_err(&fail)?,
            motion: file
                .motion
                .map(MotionTable::motion)
                .transpose()
                .map_err(&fail)?,
            variety: file
                .variety
                .map(VarietyTable::variety)
                .transpose()
                .map_err(&fail)?,
        };
        Ok(CaptionPackage {
            id: id.clone(),
            name_key: file.caption.name_key,
            names: file.caption.names,
            samples: file.caption.samples,
            layout,
            size,
            look: Title {
                word_looks: (!word_looks.is_plain()).then(|| Box::new(word_looks)),
                ..look
            },
            builtin,
            folder: None,
        })
    }

    /// The package in `folder`, which holds its `caption.toml`.
    pub fn from_folder(folder: &Path) -> Result<CaptionPackage, PackageError> {
        let path = folder.join("caption.toml");
        let source = std::fs::read_to_string(&path).map_err(|error| PackageError {
            id: None,
            message: format!("{}: {error}", path.display()),
        })?;
        let mut package = CaptionPackage::parse(&source, false).map_err(|error| PackageError {
            message: format!("{}: {}", path.display(), error.message),
            ..error
        })?;
        package.folder = Some(folder.to_path_buf());
        Ok(package)
    }
}

/// Why a package was not loaded.
#[derive(Clone, Debug, PartialEq)]
pub struct PackageError {
    /// The package's id, where it got that far.
    pub id: Option<String>,
    /// What is wrong.
    pub message: String,
}

impl std::fmt::Display for PackageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.id {
            Some(id) => write!(f, "caption style {id}: {}", self.message),
            None => write!(f, "caption style: {}", self.message),
        }
    }
}

impl std::error::Error for PackageError {}

/// The styles that ship with the app, plain first.
pub fn builtins() -> &'static [CaptionPackage] {
    static BUILTINS: OnceLock<Vec<CaptionPackage>> = OnceLock::new();
    BUILTINS.get_or_init(|| {
        BUILTIN_SOURCES
            .iter()
            .map(|source| {
                CaptionPackage::parse(source, true).expect("a built-in caption style loads")
            })
            .collect()
    })
}

/// Every style installed under `dir`, a folder each, by id, and why each
/// folder that is not one was not loaded. An id met twice is the first.
pub fn load_dir(dir: &Path) -> (Vec<CaptionPackage>, Vec<PackageError>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (Vec::new(), Vec::new());
    };
    let mut folders: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.join("caption.toml").is_file())
        .collect();
    folders.sort();
    let (mut packages, mut errors) = (Vec::<CaptionPackage>::new(), Vec::new());
    for folder in folders {
        match CaptionPackage::from_folder(&folder) {
            Ok(package) if packages.iter().any(|held| held.id == package.id) => {
                errors.push(PackageError {
                    message: format!("{}: another folder has this id", folder.display()),
                    id: Some(package.id),
                });
            }
            Ok(package) => packages.push(package),
            Err(error) => errors.push(error),
        }
    }
    packages.sort_by(|a, b| a.id.cmp(&b.id));
    (packages, errors)
}

/// Every style there is: the built-ins, then those installed under
/// `dirs`, read again only when their folder has changed. A package that
/// does not load is left out and logged.
pub fn all(dirs: &AppDirs) -> Vec<CaptionPackage> {
    /// The folder read, when it last changed, and what was in it.
    type Held = (PathBuf, Option<SystemTime>, Vec<CaptionPackage>);
    static HELD: Mutex<Option<Held>> = Mutex::new(None);
    let dir = dirs.caption_styles();
    let stamp = std::fs::metadata(&dir)
        .and_then(|meta| meta.modified())
        .ok();
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((was, when, packages)) = held.as_ref()
        && *was == dir
        && *when == stamp
    {
        return packages.clone();
    }
    let (installed, errors) = load_dir(&dir);
    for error in errors {
        log::warn!("{error}");
    }
    let mut packages = builtins().to_vec();
    packages.extend(installed);
    *held = Some((dir, stamp, packages.clone()));
    packages
}

/// The style `id` names among [`all`], if one does.
pub fn find(dirs: &AppDirs, id: &str) -> Option<CaptionPackage> {
    if let Some(builtin) = builtins().iter().find(|package| package.id == id) {
        return Some(builtin.clone());
    }
    all(dirs).into_iter().find(|package| package.id == id)
}

/// The plain style, which every caption without one is placed in.
pub fn classic() -> &'static CaptionPackage {
    builtins()
        .iter()
        .find(|package| package.id == CLASSIC)
        .expect("the classic caption style ships")
}

// ----- the file -----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    format: u32,
    caption: Meta,
    #[serde(default)]
    layout: Option<LayoutTable>,
    #[serde(default)]
    look: LookTable,
    #[serde(default)]
    words: WordsTable,
    #[serde(default)]
    motion: Option<MotionTable>,
    #[serde(default)]
    variety: Option<VarietyTable>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Meta {
    id: String,
    #[serde(default)]
    name_key: Option<String>,
    #[serde(default)]
    names: BTreeMap<String, String>,
    #[serde(default)]
    samples: BTreeMap<String, String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct LayoutTable {
    chars_per_line: Option<u32>,
    lines: Option<u32>,
    words_per_line: Option<u32>,
    max_seconds: Option<f64>,
}

impl LayoutTable {
    fn layout(self) -> Result<Layout, String> {
        let base = Layout::SHORT;
        let layout = Layout {
            chars_per_line: self.chars_per_line.unwrap_or(base.chars_per_line),
            lines: self.lines.unwrap_or(base.lines),
            words_per_line: self.words_per_line,
            max_seconds: self.max_seconds.unwrap_or(base.max_seconds),
        };
        within(
            "layout.chars_per_line",
            layout.chars_per_line.into(),
            1.0,
            200.0,
        )?;
        within("layout.lines", layout.lines.into(), 1.0, 6.0)?;
        if let Some(words) = layout.words_per_line {
            within("layout.words_per_line", words.into(), 1.0, 50.0)?;
        }
        within("layout.max_seconds", layout.max_seconds, 0.5, 30.0)?;
        Ok(layout)
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct LookTable {
    font_family: Option<String>,
    font_weight: Option<f64>,
    size: Option<f64>,
    color: Option<String>,
    case: Option<String>,
    outline: Option<String>,
    outline_width: Option<f64>,
    #[serde(default)]
    shadow: bool,
    plate: Option<String>,
    plate_radius: Option<f64>,
    line_height: Option<f64>,
}

impl LookTable {
    /// The look as a title at a size of one, and the size.
    fn title(self) -> Result<(Title, f64), String> {
        let base = Title::default();
        let size = self.size.unwrap_or(1.0);
        within("look.size", size, 0.1, 10.0)?;
        let font_weight = self.font_weight.unwrap_or(700.0);
        within("look.font_weight", font_weight, 100.0, 900.0)?;
        let outline_width = self.outline_width.unwrap_or(0.0);
        within("look.outline_width", outline_width, 0.0, 0.1)?;
        let line_height = self.line_height.unwrap_or(base.line_height);
        within("look.line_height", line_height, 0.5, 4.0)?;
        let plate_radius = self.plate_radius.unwrap_or(base.plate_radius);
        within("look.plate_radius", plate_radius, 0.0, 1.0)?;
        let case = match self.case.as_deref() {
            None | Some("original") => TextCase::Original,
            Some("upper") => TextCase::Upper,
            Some("lower") => TextCase::Lower,
            Some("sentence") => TextCase::Sentence,
            Some(other) => {
                return Err(format!(
                    "look.case: `{other}` is not upper, lower, sentence or original"
                ));
            }
        };
        let title = Title {
            content: String::new(),
            font_family: self
                .font_family
                .filter(|family| !family.trim().is_empty())
                .unwrap_or(base.font_family),
            font_size: 1.0,
            font_weight,
            color: color("look.color", self.color.as_deref())?.unwrap_or(Color::WHITE),
            case,
            line_height,
            stroke_color: color("look.outline", self.outline.as_deref())?.unwrap_or(Color::BLACK),
            stroke_width: if self.outline.is_some() {
                outline_width
            } else {
                0.0
            },
            shadow: self.shadow,
            plate: color("look.plate", self.plate.as_deref())?,
            plate_radius,
            ..base
        };
        Ok((title, size))
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct WordsTable {
    #[serde(default)]
    upcoming: WordTable,
    #[serde(default)]
    spoken: WordTable,
    #[serde(default)]
    said: WordTable,
    #[serde(default)]
    keyword: WordTable,
    #[serde(default)]
    other_line: WordTable,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct WordTable {
    color: Option<String>,
    plate: Option<String>,
    scale: Option<f64>,
    opacity: Option<f64>,
    outline: Option<String>,
    font_weight: Option<f64>,
}

impl WordTable {
    fn look(self, table: &str) -> Result<WordLook, String> {
        if let Some(scale) = self.scale {
            within(&format!("{table}.scale"), scale, 0.1, 10.0)?;
        }
        if let Some(opacity) = self.opacity {
            within(&format!("{table}.opacity"), opacity, 0.0, 1.0)?;
        }
        if let Some(weight) = self.font_weight {
            within(&format!("{table}.font_weight"), weight, 100.0, 900.0)?;
        }
        Ok(WordLook {
            color: color(&format!("{table}.color"), self.color.as_deref())?,
            plate: color(&format!("{table}.plate"), self.plate.as_deref())?,
            scale: self.scale,
            opacity: self.opacity,
            stroke_color: color(&format!("{table}.outline"), self.outline.as_deref())?,
            font_weight: self.font_weight,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MotionTable {
    kind: String,
    seconds: Option<f64>,
    intensity: Option<f64>,
    delay: Option<f64>,
    easing: Option<String>,
    exit_kind: Option<String>,
    exit_seconds: Option<f64>,
}

impl MotionTable {
    fn motion(self) -> Result<WordMotion, String> {
        let kind = WordMotionKind::parse(&self.kind).ok_or_else(|| {
            format!(
                "motion.kind: `{}` is not a supported animation kind",
                self.kind
            )
        })?;
        let seconds = self.seconds.unwrap_or(0.2);
        within("motion.seconds", seconds, 0.0, 5.0)?;
        let intensity = self.intensity.unwrap_or(1.0);
        within("motion.intensity", intensity, 0.1, 3.0)?;
        let delay = self.delay.unwrap_or(0.0);
        within("motion.delay", delay, 0.0, 2.0)?;
        let easing = match self.easing.as_deref() {
            None | Some("ease-out") => concat_doc::model::MotionEasing::EaseOut,
            Some("linear") => concat_doc::model::MotionEasing::Linear,
            Some("ease-in") => concat_doc::model::MotionEasing::EaseIn,
            Some("ease") => concat_doc::model::MotionEasing::Ease,
            Some("spring") | Some("elastic") => concat_doc::model::MotionEasing::Spring,
            Some(other) => {
                return Err(format!(
                    "motion.easing: `{other}` is not linear, ease-in, ease-out, ease or spring"
                ));
            }
        };
        let exit_kind = self
            .exit_kind
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|s| {
                WordMotionKind::parse(s).ok_or_else(|| {
                    format!("motion.exit_kind: `{s}` is not a supported animation kind")
                })
            })
            .transpose()?;
        let exit_seconds = self.exit_seconds.unwrap_or(0.0);
        within("motion.exit_seconds", exit_seconds, 0.0, 2.0)?;
        Ok(WordMotion {
            kind,
            seconds,
            intensity,
            delay,
            easing,
            exit_kind,
            exit_seconds,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VarietyTable {
    spoken_colors: Vec<String>,
    order: Option<String>,
}

impl VarietyTable {
    fn variety(self) -> Result<WordVariety, String> {
        if self.spoken_colors.is_empty() || self.spoken_colors.len() > 16 {
            return Err("variety.spoken_colors: one to sixteen colours".to_owned());
        }
        let colors = self
            .spoken_colors
            .iter()
            .map(|text| {
                color("variety.spoken_colors", Some(text))
                    .map(|color| color.unwrap_or(Color::WHITE))
            })
            .collect::<Result<Vec<Color>, String>>()?;
        let order = match self.order.as_deref() {
            None | Some("sequence") => VarietyOrder::Sequence,
            Some("shuffle") => VarietyOrder::Shuffle,
            Some(other) => {
                return Err(format!(
                    "variety.order: `{other}` is not sequence or shuffle"
                ));
            }
        };
        Ok(WordVariety { colors, order })
    }
}

/// `text` as a colour, `#rrggbb` or `#rrggbbaa`; none for none.
fn color(field: &str, text: Option<&str>) -> Result<Option<Color>, String> {
    let Some(text) = text else {
        return Ok(None);
    };
    let [r, g, b, a] = concat_export::rgba::parse_hex(text.trim())
        .ok_or_else(|| format!("{field}: `{text}` is not a #rrggbb or #rrggbbaa colour"))?;
    Ok(Some(Color { r, g, b, a }))
}

/// Whether `value` is from `low` to `high`, said as an error for `field`.
fn within(field: &str, value: f64, low: f64, high: f64) -> Result<(), String> {
    if value.is_finite() && (low..=high).contains(&value) {
        Ok(())
    } else {
        Err(format!("{field}: {value} is not from {low} to {high}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use concat_doc::model::WordTime;

    #[test]
    fn every_built_in_loads_and_classic_is_first_and_plain() {
        let builtins = builtins();
        assert_eq!(builtins.len(), 60);
        let lyrics: Vec<_> = builtins.iter().filter(|p| p.id.starts_with("concat.lyric-")).collect();
        assert_eq!(lyrics.len(), 20);
        for style in lyrics {
            assert_eq!(style.category(), "lyrics");
            assert!(style.look.word_looks.as_ref().unwrap().motion.is_some());
        }
        assert_eq!(builtins[0].id, CLASSIC);
        assert!(builtins[0].look.word_looks.is_none(), "classic is plain");
        for package in builtins {
            assert!(package.builtin);
            let key = package.name_key.as_deref().unwrap_or_default();
            assert!(key.starts_with("captionStyle."), "{}", package.id);
            assert!(!package.name("en").is_empty());
            assert_eq!(package.name("xx"), package.name("en"));
        }
        let find = |id: &str| builtins.iter().find(|p| p.id == id).unwrap();
        let karaoke = find("concat.karaoke").look.word_looks.clone().unwrap();
        assert!(
            karaoke.upcoming.opacity.is_some_and(|o| o < 1.0),
            "upcoming dims"
        );
        assert!(karaoke.said.is_empty(), "said stays as the caption");
        let pop = find("concat.pop").look.word_looks.clone().unwrap();
        assert_eq!(pop.motion.map(|m| m.kind), Some(WordMotionKind::Pop));
        assert!(builtins.iter().any(|p| {
            p.layout.lines == 2
                && p.look
                    .word_looks
                    .as_ref()
                    .is_some_and(|l| !l.other_line.is_empty())
        }));
        assert!(builtins.iter().any(|p| {
            p.look
                .word_looks
                .as_ref()
                .is_some_and(|l| l.variety.is_some())
        }));
    }

    const OWN: &str = r##"
format = 1

[caption]
id = "someone.bold"
[caption.names]
en = "Bold"
fr = "Gras"

[layout]
chars_per_line = 24
lines = 2
words_per_line = 3

[look]
font_weight = 900
size = 1.2
case = "upper"
outline = "#000000"
outline_width = 0.006

[words.spoken]
color = "#ffd60a"
scale = 1.15

[words.other_line]
opacity = 0.5

[motion]
kind = "bounce"

[variety]
spoken_colors = ["#ff0000", "#00ff00"]
order = "shuffle"
"##;

    #[test]
    fn a_package_of_one_s_own_is_read_whole() {
        let package = CaptionPackage::parse(OWN, false).expect("loads");
        assert_eq!(package.id, "someone.bold");
        assert_eq!(package.name("fr"), "Gras");
        assert_eq!(package.name("de"), "Bold");
        assert_eq!(
            package.layout,
            Layout {
                chars_per_line: 24,
                lines: 2,
                words_per_line: Some(3),
                max_seconds: Layout::SHORT.max_seconds,
            }
        );
        let title = package.title(0.05);
        assert!((title.font_size - 0.06).abs() < 1e-12);
        assert_eq!(title.case, TextCase::Upper);
        assert!(title.stroke_width > 0.0 && title.font_weight == 900.0);
        let looks = title.word_looks.expect("word looks");
        let spoken = looks.resolve(WordTime::Spoken, false, true);
        assert_eq!(spoken.color, Some(Color::rgb(0xff, 0xd6, 0x0a)));
        assert_eq!(spoken.opacity, Some(0.5), "the other line dims it");
        assert_eq!(
            looks.motion.map(|m| (m.kind, m.seconds)),
            Some((WordMotionKind::Bounce, 0.2))
        );
        // Verify JSON template export/import round-trip!
        let json = package.to_json();
        let reparsed = CaptionPackage::from_json(&json).expect("json round-trip");
        assert_eq!(reparsed.id, package.id);
        assert_eq!(reparsed.layout, package.layout);
        assert_eq!(looks.variety.map(|v| v.order), Some(VarietyOrder::Shuffle));
    }

    #[test]
    fn a_bad_package_is_refused_and_says_why() {
        let cases = [
            ("format = 1", "format = 7", "newer Concat"),
            ("id = \"someone.bold\"", "id = \"concat.mine\"", "ship with"),
            ("id = \"someone.bold\"", "id = \"Bold\"", "not an id"),
            (
                "id = \"someone.bold\"",
                "id = \"someone.bold\"\nname_key = \"x\"",
                "name_key",
            ),
            ("en = \"Bold\"\n", "", "`en`"),
            (
                "font_weight = 900",
                "font_weight = 1900",
                "look.font_weight",
            ),
            ("kind = \"bounce\"", "kind = \"twirl\"", "motion.kind"),
            ("order = \"shuffle\"", "order = \"random\"", "variety.order"),
            ("scale = 1.15", "scale = 15", "words.spoken.scale"),
            ("lines = 2", "lines = 2\nrows = 3", "unknown field"),
            ("color = \"#ffd60a\"", "color = \"gold\"", "colour"),
        ];
        for (find, with, said) in cases {
            let source = OWN.replacen(find, with, 1);
            assert_ne!(source, OWN, "{find}");
            let error = CaptionPackage::parse(&source, false).expect_err(with);
            assert!(error.to_string().contains(said), "{with}: {error}");
        }
    }

    #[test]
    fn installed_styles_come_after_the_built_ins_and_a_bad_one_is_left_out() {
        let root = tempfile::tempdir().unwrap();
        let dirs = AppDirs::under(root.path());
        let dir = dirs.caption_styles();
        std::fs::create_dir_all(dir.join("bold")).unwrap();
        std::fs::write(dir.join("bold").join("caption.toml"), OWN).unwrap();
        std::fs::create_dir_all(dir.join("broken")).unwrap();
        std::fs::write(dir.join("broken").join("caption.toml"), "format = 1").unwrap();
        let (installed, errors) = load_dir(&dir);
        assert_eq!(installed.len(), 1);
        assert_eq!(
            installed[0].folder.as_deref(),
            Some(dir.join("bold").as_path())
        );
        assert_eq!(errors.len(), 1, "{errors:?}");
        let every = all(&dirs);
        let count = builtins().len();
        assert_eq!(every.len(), count + 1);
        assert_eq!(every[0].id, CLASSIC);
        assert_eq!(every[count].id, "someone.bold");
        assert!(find(&dirs, "someone.bold").is_some());
        assert!(find(&dirs, "concat.pop").is_some());
        assert!(find(&dirs, "nobody.none").is_none());
    }
}
