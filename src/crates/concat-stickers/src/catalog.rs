// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Concat contributors

//! Built-in 640+ original SVG & animated viral sticker catalog across all 31
//! categories required by Concat AI Sticker Studio.

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

/// Exact 31 categories for the Sticker Studio sidebar.
pub const CATEGORIES: &[&str] = &[
    "For You",
    "Trending",
    "AI Stickers",
    "Animated Stickers",
    "Recently Used",
    "Favorites",
    "Emojis",
    "Memes and Reactions",
    "Social Media",
    "Like, Share and Subscribe",
    "YouTube and Gaming",
    "Instagram and Reels",
    "TikTok Style",
    "Arrows and Pointers",
    "Highlights and Circles",
    "Speech Bubbles",
    "Comic Effects",
    "Fire and Smoke",
    "Lightning and Energy",
    "Hearts and Love",
    "Neon and Glow",
    "3D Stickers",
    "Hand-Drawn Stickers",
    "Doodles",
    "Shapes and Symbols",
    "Particles and Sparkles",
    "Celebration and Confetti",
    "Technology and AI",
    "Business and Marketing",
    "Seasonal and Festival",
    "Custom Imported Stickers",
];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StickerItem {
    pub id: String,
    pub name: String,
    pub category: String,
    pub tags: Vec<String>,
    pub animated: bool,
    pub trending: bool,
    pub default_enter: Option<String>,
    pub default_loop: Option<String>,
    pub default_exit: Option<String>,
    pub default_duration: f64,
    pub editable_text: Option<String>,
    pub primary_color: String,
    pub accent_color: String,
    pub font_family: String,
    pub optional_sfx: Option<String>,
    pub author: String,
    pub license: String,
    pub width: u32,
    pub height: u32,
    pub svg: String,
}

impl StickerItem {
    /// Generates an SVG reflecting customized text, colors, and font when editable.
    pub fn render_svg(
        &self,
        text_override: Option<&str>,
        primary_override: Option<&str>,
        accent_override: Option<&str>,
        font_override: Option<&str>,
    ) -> String {
        let mut out = self.svg.clone();
        if let Some(p) = primary_override
            && !p.is_empty()
        {
            out = out.replace(&self.primary_color, p);
        }
        if let Some(a) = accent_override
            && !a.is_empty()
        {
            out = out.replace(&self.accent_color, a);
        }
        if let Some(f) = font_override
            && !f.is_empty()
        {
            out = out.replace(&self.font_family, f);
        }
        if let (Some(orig), Some(custom)) = (&self.editable_text, text_override) {
            let clean = xml_escape(custom);
            out = out.replace(&xml_escape(orig), &clean);
        }
        out
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn svg_wrap(w: u32, h: u32, body: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">{body}</svg>"#
    )
}

#[derive(Clone, Copy)]
enum GlyphKind {
    PillBadge,
    EmojiFace,
    BurstComic,
    Arrow,
    CircleMark,
    SpeechBubble,
    Flame,
    Lightning,
    Heart,
    NeonFrame,
    Cube3D,
    SparkleCluster,
    ConfettiSet,
    TechChip,
    ChartBar,
    ProgressBar,
    SearchBar,
    Crown,
    HandNote,
    Bell,
    Cursor,
    Countdown,
    LeafStar,
}

#[allow(clippy::too_many_arguments)]
fn build_svg(
    kind: GlyphKind,
    label: &str,
    sub: &str,
    primary: &str,
    accent: &str,
    font: &str,
) -> (u32, u32, String) {
    let t = xml_escape(label);
    let s = xml_escape(sub);
    match kind {
        GlyphKind::PillBadge => {
            let body = format!(
                r##"<defs><filter id="sh"><feDropShadow dx="0" dy="8" stdDeviation="8" flood-color="#000" flood-opacity="0.35"/></filter></defs>
<rect x="28" y="88" width="456" height="128" rx="64" fill="{primary}" stroke="#FFFFFF" stroke-width="8" filter="url(#sh)"/>
<circle cx="92" cy="152" r="24" fill="{accent}"/>
<polygon points="84,139 84,165 107,152" fill="#FFFFFF"/>
<text x="285" y="168" text-anchor="middle" font-family="{font},Arial Black,sans-serif" font-weight="900" font-size="44" fill="#FFFFFF" letter-spacing="1">{t}</text>"##
            );
            (512, 304, svg_wrap(512, 304, &body))
        }
        GlyphKind::EmojiFace => {
            let expr = match label {
                "SHOCKED" | "OMG" => r##"<ellipse cx="145" cy="155" rx="22" ry="30" fill="#FFF"/><ellipse cx="255" cy="155" rx="22" ry="30" fill="#FFF"/><circle cx="145" cy="158" r="10" fill="#0D0D0D"/><circle cx="255" cy="158" r="10" fill="#0D0D0D"/><ellipse cx="200" cy="255" rx="34" ry="44" fill="#0D0D0D" stroke="#FFF" stroke-width="6"/>"##,
                "LAUGH" | "HAHA" => r##"<path d="M118 165 Q145 130 172 165" stroke="#0D0D0D" stroke-width="14" fill="none" stroke-linecap="round"/><path d="M228 165 Q255 130 282 165" stroke="#0D0D0D" stroke-width="14" fill="none" stroke-linecap="round"/><path d="M122 215 Q200 315 278 215 Z" fill="#FFFFFF" stroke="#0D0D0D" stroke-width="10"/><path d="M150 258 Q200 285 250 258 Z" fill="{accent}"/>"##,
                "SKULL" | "DEAD" => r##"<circle cx="152" cy="175" r="28" fill="#0D0D0D"/><circle cx="248" cy="175" r="28" fill="#0D0D0D"/><polygon points="200,205 184,235 216,235" fill="#0D0D0D"/><rect x="150" y="255" width="22" height="32" rx="6" fill="#0D0D0D"/><rect x="189" y="255" width="22" height="32" rx="6" fill="#0D0D0D"/><rect x="228" y="255" width="22" height="32" rx="6" fill="#0D0D0D"/>"##,
                "MINDBLOWN" | "MIND BLOWN" => r##"<path d="M90 130 C130 35 270 35 310 130" fill="{accent}" stroke="#0D0D0D" stroke-width="10"/><circle cx="145" cy="185" r="20" fill="#0D0D0D"/><circle cx="255" cy="185" r="20" fill="#0D0D0D"/><circle cx="200" cy="255" r="26" fill="#0D0D0D"/><polygon points="75,75 100,40 120,85" fill="#FFE600"/><polygon points="325,75 300,40 280,85" fill="#FFE600"/>"##,
                _ => r##"<circle cx="148" cy="168" r="18" fill="#0D0D0D"/><circle cx="252" cy="168" r="18" fill="#0D0D0D"/><path d="M138 228 Q200 278 262 228" stroke="#0D0D0D" stroke-width="14" fill="none" stroke-linecap="round"/>"##,
            };
            let body = format!(
                r##"<circle cx="200" cy="200" r="160" fill="{primary}" stroke="#FFFFFF" stroke-width="14"/><circle cx="200" cy="200" r="154" fill="{primary}" stroke="#0D0D0D" stroke-width="8"/>{expr}<rect x="70" y="324" width="260" height="54" rx="27" fill="{accent}" stroke="#FFFFFF" stroke-width="5"/><text x="200" y="360" text-anchor="middle" font-family="{font},Arial Black,sans-serif" font-weight="900" font-size="26" fill="#FFFFFF">{t}</text>"##
            );
            (400, 400, svg_wrap(400, 400, &body))
        }
        GlyphKind::BurstComic => {
            let body = format!(
                r##"<polygon points="256,18 308,92 396,46 382,138 480,152 406,222 474,302 376,308 386,396 296,356 256,438 206,356 118,396 132,308 34,302 104,222 28,152 126,138 112,46 200,92" fill="{primary}" stroke="#0D0D0D" stroke-width="12" stroke-linejoin="round"/>
<polygon points="256,56 298,116 370,78 360,152 440,164 380,222 436,288 356,292 364,364 290,330 256,398 214,330 142,364 152,292 72,288 128,222 68,164 148,152 138,78 210,116" fill="{accent}" stroke="#FFFFFF" stroke-width="6"/>
<text x="256" y="232" text-anchor="middle" font-family="{font},Arial Black,sans-serif" font-weight="900" font-size="56" fill="#FFFFFF" stroke="#0D0D0D" stroke-width="5" paint-order="stroke">{t}</text>
<text x="256" y="280" text-anchor="middle" font-family="{font},Arial Black,sans-serif" font-weight="800" font-size="24" fill="#FFFFFF">{s}</text>"##
            );
            (512, 456, svg_wrap(512, 456, &body))
        }
        GlyphKind::Arrow => {
            let body = format!(
                r##"<path d="M56 196 L300 196 L300 112 L462 240 L300 368 L300 284 L56 284 Z" fill="{primary}" stroke="#FFFFFF" stroke-width="14" stroke-linejoin="round"/>
<path d="M56 196 L300 196 L300 112 L462 240 L300 368 L300 284 L56 284 Z" fill="{primary}" stroke="#0D0D0D" stroke-width="6" stroke-linejoin="round"/>
<text x="198" y="254" text-anchor="middle" font-family="{font},Arial Black,sans-serif" font-weight="900" font-size="34" fill="#FFFFFF">{t}</text>"##
            );
            (512, 480, svg_wrap(512, 480, &body))
        }
        GlyphKind::CircleMark => {
            let body = format!(
                r##"<ellipse cx="256" cy="256" rx="205" ry="155" transform="rotate(-8 256 256)" fill="none" stroke="{primary}" stroke-width="24" stroke-linecap="round" stroke-dasharray="1120 120"/>
<ellipse cx="256" cy="256" rx="188" ry="140" transform="rotate(6 256 256)" fill="none" stroke="{accent}" stroke-width="10" stroke-linecap="round" opacity="0.85"/>
<text x="256" y="268" text-anchor="middle" font-family="{font},Arial Black,sans-serif" font-weight="900" font-size="40" fill="{primary}">{t}</text>"##
            );
            (512, 512, svg_wrap(512, 512, &body))
        }
        GlyphKind::SpeechBubble => {
            let body = format!(
                r##"<path d="M48 60 H464 Q488 60 488 84 V268 Q488 292 464 292 H198 L122 368 L138 292 H48 Q24 292 24 268 V84 Q24 60 48 60 Z" fill="{primary}" stroke="#0D0D0D" stroke-width="12" stroke-linejoin="round"/>
<rect x="44" y="80" width="120" height="32" rx="16" fill="{accent}"/>
<text x="104" y="103" text-anchor="middle" font-family="{font},Arial,sans-serif" font-weight="900" font-size="18" fill="#FFFFFF">{s}</text>
<text x="256" y="206" text-anchor="middle" font-family="{font},Arial Black,sans-serif" font-weight="900" font-size="48" fill="#0D0D0D">{t}</text>"##
            );
            (512, 400, svg_wrap(512, 400, &body))
        }
        GlyphKind::Flame => {
            let body = format!(
                r##"<path d="M200 24 C252 104 332 152 332 252 C332 328 274 378 200 378 C126 378 68 328 68 252 C68 186 112 132 146 92 C148 134 176 144 186 116 C198 84 196 52 200 24 Z" fill="{primary}" stroke="#FFFFFF" stroke-width="12"/>
<path d="M200 132 C232 178 272 208 272 262 C272 308 240 342 200 342 C160 342 128 308 128 262 C128 220 156 186 180 158 C184 186 198 182 200 132 Z" fill="{accent}"/>
<text x="200" y="302" text-anchor="middle" font-family="{font},Arial Black,sans-serif" font-weight="900" font-size="36" fill="#FFFFFF" stroke="#0D0D0D" stroke-width="5" paint-order="stroke">{t}</text>"##
            );
            (400, 400, svg_wrap(400, 400, &body))
        }
        GlyphKind::Lightning => {
            let body = format!(
                r##"<polygon points="244,24 102,226 198,226 154,386 310,174 214,174" fill="{primary}" stroke="#FFFFFF" stroke-width="14" stroke-linejoin="round"/>
<polygon points="244,24 102,226 198,226 154,386 310,174 214,174" fill="{primary}" stroke="{accent}" stroke-width="6" stroke-linejoin="round"/>
<text x="200" y="218" text-anchor="middle" font-family="{font},Arial Black,sans-serif" font-weight="900" font-size="32" fill="#0D0D0D">{t}</text>"##
            );
            (400, 410, svg_wrap(400, 410, &body))
        }
        GlyphKind::Heart => {
            let body = format!(
                r##"<path d="M200 356 C188 346 46 244 46 142 C46 82 94 40 148 40 C178 40 194 56 200 72 C206 56 222 40 252 40 C306 40 354 82 354 142 C354 244 212 346 200 356 Z" fill="{primary}" stroke="#FFFFFF" stroke-width="12"/>
<path d="M104 114 Q124 84 156 84" stroke="{accent}" stroke-width="14" fill="none" stroke-linecap="round" opacity="0.65"/>
<text x="200" y="198" text-anchor="middle" font-family="{font},Arial Black,sans-serif" font-weight="900" font-size="38" fill="#FFFFFF">{t}</text>"##
            );
            (400, 400, svg_wrap(400, 400, &body))
        }
        GlyphKind::NeonFrame => {
            let body = format!(
                r##"<rect x="24" y="48" width="464" height="204" rx="34" fill="#0D0D0D" stroke="{primary}" stroke-width="10"/>
<rect x="38" y="62" width="436" height="176" rx="24" fill="none" stroke="{accent}" stroke-width="4"/>
<text x="256" y="164" text-anchor="middle" font-family="{font},Arial Black,sans-serif" font-weight="900" font-size="52" fill="{primary}">{t}</text>
<text x="256" y="210" text-anchor="middle" font-family="{font},Arial,sans-serif" font-weight="800" font-size="22" fill="{accent}" letter-spacing="4">{s}</text>"##
            );
            (512, 300, svg_wrap(512, 300, &body))
        }
        GlyphKind::Cube3D => {
            let body = format!(
                r##"<polygon points="200,36 346,112 200,188 54,112" fill="{accent}" stroke="#0D0D0D" stroke-width="8"/>
<polygon points="54,112 200,188 200,362 54,286" fill="{primary}" stroke="#0D0D0D" stroke-width="8"/>
<polygon points="346,112 200,188 200,362 346,286" fill="#0D0D0D" stroke="#FFFFFF" stroke-width="6"/>
<text x="200" y="124" text-anchor="middle" font-family="{font},Arial Black,sans-serif" font-weight="900" font-size="34" fill="#FFFFFF">{t}</text>"##
            );
            (400, 400, svg_wrap(400, 400, &body))
        }
        GlyphKind::SparkleCluster => {
            let body = format!(
                r##"<path d="M200 24 L232 152 L360 184 L232 216 L200 344 L168 216 L40 184 L168 152 Z" fill="{primary}" stroke="#FFFFFF" stroke-width="8"/>
<path d="M326 42 L340 88 L386 102 L340 116 L326 162 L312 116 L266 102 L312 88 Z" fill="{accent}"/>
<circle cx="88" cy="306" r="20" fill="{accent}"/>
<text x="200" y="196" text-anchor="middle" font-family="{font},Arial Black,sans-serif" font-weight="900" font-size="28" fill="#0D0D0D">{t}</text>"##
            );
            (400, 400, svg_wrap(400, 400, &body))
        }
        GlyphKind::ConfettiSet => {
            let body = format!(
                r##"<rect x="64" y="64" width="38" height="22" rx="6" transform="rotate(24 83 75)" fill="{primary}"/>
<rect x="312" y="72" width="42" height="20" rx="6" transform="rotate(-32 333 82)" fill="{accent}"/>
<circle cx="150" cy="110" r="16" fill="#FFE600"/>
<circle cx="272" cy="312" r="18" fill="{primary}"/>
<polygon points="200,110 260,310 110,275" fill="{accent}" stroke="#0D0D0D" stroke-width="8" stroke-linejoin="round"/>
<text x="210" y="216" text-anchor="middle" font-family="{font},Arial Black,sans-serif" font-weight="900" font-size="34" fill="#FFFFFF" stroke="#0D0D0D" stroke-width="5" paint-order="stroke">{t}</text>"##
            );
            (400, 400, svg_wrap(400, 400, &body))
        }
        GlyphKind::TechChip => {
            let body = format!(
                r##"<rect x="76" y="76" width="248" height="248" rx="34" fill="#0D0D0D" stroke="{primary}" stroke-width="10"/>
<rect x="112" y="112" width="176" height="176" rx="20" fill="{primary}" opacity="0.22" stroke="{accent}" stroke-width="4"/>
<path d="M130 40 V76 M200 40 V76 M270 40 V76 M130 324 V360 M200 324 V360 M270 324 V360 M40 130 H76 M40 200 H76 M40 270 H76 M324 130 H360 M324 200 H360 M324 270 H360" stroke="{primary}" stroke-width="12" stroke-linecap="round"/>
<text x="200" y="214" text-anchor="middle" font-family="{font},Arial Black,sans-serif" font-weight="900" font-size="48" fill="#FFFFFF">{t}</text>"##
            );
            (400, 400, svg_wrap(400, 400, &body))
        }
        GlyphKind::ChartBar => {
            let body = format!(
                r##"<rect x="28" y="36" width="384" height="288" rx="28" fill="#FFFFFF" stroke="#0D0D0D" stroke-width="10"/>
<rect x="74" y="190" width="54" height="90" rx="10" fill="#EAE1D0" stroke="#0D0D0D" stroke-width="5"/>
<rect x="158" y="138" width="54" height="142" rx="10" fill="{accent}" stroke="#0D0D0D" stroke-width="5"/>
<rect x="242" y="88" width="54" height="192" rx="10" fill="{primary}" stroke="#0D0D0D" stroke-width="5"/>
<path d="M74 164 L184 114 L268 74 L352 60" stroke="#0D0D0D" stroke-width="8" fill="none" stroke-linecap="round"/>
<circle cx="352" cy="60" r="14" fill="{primary}"/>
<text x="220" y="310" text-anchor="middle" font-family="{font},Arial Black,sans-serif" font-weight="900" font-size="24" fill="#0D0D0D">{t}</text>"##
            );
            (440, 360, svg_wrap(440, 360, &body))
        }
        GlyphKind::ProgressBar => {
            let body = format!(
                r##"<rect x="24" y="76" width="464" height="128" rx="28" fill="#0D0D0D" stroke="{primary}" stroke-width="6"/>
<text x="52" y="122" font-family="{font},Arial,sans-serif" font-weight="900" font-size="24" fill="#FFFFFF">{t}</text>
<text x="460" y="122" text-anchor="end" font-family="{font},Arial Black,sans-serif" font-weight="900" font-size="24" fill="{accent}">{s}</text>
<rect x="52" y="146" width="408" height="28" rx="14" fill="#27272A"/>
<rect x="52" y="146" width="318" height="28" rx="14" fill="{primary}"/>"##
            );
            (512, 280, svg_wrap(512, 280, &body))
        }
        GlyphKind::SearchBar => {
            let body = format!(
                r##"<rect x="24" y="88" width="464" height="104" rx="52" fill="#FFFFFF" stroke="#0D0D0D" stroke-width="10"/>
<circle cx="88" cy="140" r="22" fill="none" stroke="{primary}" stroke-width="8"/>
<line x1="104" y1="156" x2="122" y2="174" stroke="{primary}" stroke-width="8" stroke-linecap="round"/>
<text x="148" y="152" font-family="{font},Arial,sans-serif" font-weight="800" font-size="32" fill="#0D0D0D">{t}</text>
<rect x="372" y="106" width="96" height="68" rx="34" fill="{primary}"/>
<text x="420" y="150" text-anchor="middle" font-family="{font},Arial Black,sans-serif" font-weight="900" font-size="22" fill="#FFFFFF">GO</text>"##
            );
            (512, 280, svg_wrap(512, 280, &body))
        }
        GlyphKind::Crown => {
            let body = format!(
                r##"<polygon points="48,300 48,116 144,200 200,88 256,200 352,116 352,300" fill="{primary}" stroke="#0D0D0D" stroke-width="12" stroke-linejoin="round"/>
<rect x="48" y="300" width="304" height="44" rx="14" fill="{accent}" stroke="#0D0D0D" stroke-width="10"/>
<circle cx="200" cy="80" r="18" fill="{accent}" stroke="#0D0D0D" stroke-width="6"/>
<text x="200" y="274" text-anchor="middle" font-family="{font},Arial Black,sans-serif" font-weight="900" font-size="36" fill="#0D0D0D">{t}</text>"##
            );
            (400, 380, svg_wrap(400, 380, &body))
        }
        GlyphKind::HandNote => {
            let body = format!(
                r##"<rect x="34" y="42" width="332" height="296" rx="18" transform="rotate(-3 200 190)" fill="#FFFBEB" stroke="#0D0D0D" stroke-width="10"/>
<path d="M74 252 Q196 226 320 250" stroke="{primary}" stroke-width="10" fill="none" stroke-linecap="round"/>
<text x="200" y="156" text-anchor="middle" font-family="{font},Comic Sans MS,sans-serif" font-weight="900" font-size="42" fill="#0D0D0D">{t}</text>
<text x="200" y="206" text-anchor="middle" font-family="{font},Comic Sans MS,sans-serif" font-weight="700" font-size="24" fill="{accent}">{s}</text>"##
            );
            (400, 380, svg_wrap(400, 380, &body))
        }
        GlyphKind::Bell => {
            let body = format!(
                r##"<path d="M200 44 C132 44 96 96 96 168 V244 L64 284 H336 L304 244 V168 C304 96 268 44 200 44 Z" fill="{primary}" stroke="#0D0D0D" stroke-width="12" stroke-linejoin="round"/>
<circle cx="200" cy="320" r="34" fill="{accent}" stroke="#0D0D0D" stroke-width="10"/>
<circle cx="304" cy="92" r="34" fill="{accent}" stroke="#FFFFFF" stroke-width="6"/>
<text x="304" y="102" text-anchor="middle" font-family="{font},Arial Black,sans-serif" font-weight="900" font-size="28" fill="#FFFFFF">1</text>"##
            );
            (400, 380, svg_wrap(400, 380, &body))
        }
        GlyphKind::Cursor => {
            let body = format!(
                r##"<circle cx="144" cy="144" r="64" fill="none" stroke="{accent}" stroke-width="10" stroke-dasharray="20 14"/>
<polygon points="144,144 144,336 202,282 252,364 294,342 242,258 316,258" fill="#FFFFFF" stroke="#0D0D0D" stroke-width="12" stroke-linejoin="round"/>
<rect x="210" y="54" width="166" height="58" rx="29" fill="{primary}" stroke="#FFFFFF" stroke-width="5"/>
<text x="293" y="92" text-anchor="middle" font-family="{font},Arial Black,sans-serif" font-weight="900" font-size="24" fill="#FFFFFF">{t}</text>"##
            );
            (400, 400, svg_wrap(400, 400, &body))
        }
        GlyphKind::Countdown => {
            let body = format!(
                r##"<circle cx="200" cy="200" r="150" fill="#0D0D0D" stroke="{primary}" stroke-width="20"/>
<circle cx="200" cy="200" r="126" fill="none" stroke="{accent}" stroke-width="8" stroke-dasharray="560 240" stroke-linecap="round"/>
<text x="200" y="238" text-anchor="middle" font-family="{font},Arial Black,sans-serif" font-weight="900" font-size="112" fill="#FFFFFF">{t}</text>
<text x="200" y="286" text-anchor="middle" font-family="{font},Arial,sans-serif" font-weight="800" font-size="22" fill="{primary}" letter-spacing="3">{s}</text>"##
            );
            (400, 400, svg_wrap(400, 400, &body))
        }
        GlyphKind::LeafStar => {
            let body = format!(
                r##"<circle cx="200" cy="200" r="152" fill="{primary}" stroke="#0D0D0D" stroke-width="10"/>
<polygon points="200,76 234,154 318,162 254,218 274,300 200,254 126,300 146,218 82,162 166,154" fill="{accent}" stroke="#FFFFFF" stroke-width="6"/>
<text x="200" y="212" text-anchor="middle" font-family="{font},Arial Black,sans-serif" font-weight="900" font-size="26" fill="#0D0D0D">{t}</text>"##
            );
            (400, 400, svg_wrap(400, 400, &body))
        }
    }
}

fn push_viral(out: &mut Vec<StickerItem>) {
    let specs: &[(&str, &str, &str, GlyphKind, &str, &str, &str, &str, &str, &str, Option<&str>)] = &[
        ("subscribe-btn", "Animated Subscribe Button", "Like, Share and Subscribe", GlyphKind::PillBadge, "SUBSCRIBE", "PLAY", "#E11D48", "#0D0D0D", "pop", "pulse", Some("bell")),
        ("like-click", "Like Button Click", "Like, Share and Subscribe", GlyphKind::Cursor, "LIKE!", "", "#2563EB", "#E11D48", "pop", "bounce", Some("click")),
        ("bell-notify", "Notification Bell", "Like, Share and Subscribe", GlyphKind::Bell, "1", "BELL", "#F59E0B", "#E11D48", "swing", "wiggle", Some("bell")),
        ("follow-more", "Follow For More", "Social Media", GlyphKind::PillBadge, "FOLLOW +", "MORE", "#0D0D0D", "#E11D48", "slide-up", "pulse", Some("pop")),
        ("comment-link", "Comment For Link", "Instagram and Reels", GlyphKind::SpeechBubble, "COMMENT", "AUTO DM", "#FFFFFF", "#E11D48", "pop", "float", Some("pop")),
        ("save-video", "Save This Video", "Instagram and Reels", GlyphKind::PillBadge, "SAVE THIS", "NOW", "#111827", "#E11D48", "zoom-in", "heartbeat", Some("click")),
        ("breaking-news", "Breaking News", "TikTok Style", GlyphKind::NeonFrame, "BREAKING", "LIVE ALERT", "#E11D48", "#FFFFFF", "glitch", "flicker", Some("impact")),
        ("wait-for-it", "Wait For It", "TikTok Style", GlyphKind::Countdown, "3", "WAIT FOR IT", "#E11D48", "#FFE600", "pop", "pulse", Some("tick")),
        ("watch-until-end", "Watch Until The End", "For You", GlyphKind::PillBadge, "WATCH END", "100%", "#0D0D0D", "#E11D48", "slide-left", "bounce", None),
        ("mind-blown", "Mind-Blown Reaction", "Emojis", GlyphKind::EmojiFace, "MIND BLOWN", "", "#FACC15", "#E11D48", "pop", "shake", Some("boom")),
        ("shocked-emoji", "Shocked Emoji", "Emojis", GlyphKind::EmojiFace, "SHOCKED", "", "#FACC15", "#E11D48", "elastic", "wiggle", Some("whoosh")),
        ("laughing-emoji", "Animated Laughing Emoji", "Emojis", GlyphKind::EmojiFace, "LAUGH", "", "#FACC15", "#EF4444", "bounce", "bounce", Some("pop")),
        ("skull-reaction", "Skull Reaction", "Memes and Reactions", GlyphKind::EmojiFace, "DEAD", "", "#E5E7EB", "#0D0D0D", "drop", "jitter", Some("boom")),
        ("question-marks", "Question Marks ???", "Memes and Reactions", GlyphKind::BurstComic, "???", "WAIT WHAT", "#7C3AED", "#EC4899", "pop", "wiggle", Some("pop")),
        ("loading-progress", "Loading Progress Bar", "Technology and AI", GlyphKind::ProgressBar, "LOADING...", "78%", "#E11D48", "#22C55E", "fade", "pulse", None),
        ("animated-search", "Animated Search Bar", "Technology and AI", GlyphKind::SearchBar, "ai tools...", "SEARCH", "#E11D48", "#0D0D0D", "slide-up", "float", Some("click")),
        ("website-visit", "Website Visit Card", "Business and Marketing", GlyphKind::SearchBar, "visit.link", "OPEN", "#0D0D0D", "#E11D48", "zoom-in", "pulse", Some("click")),
        ("link-in-bio", "Link In Bio", "Instagram and Reels", GlyphKind::PillBadge, "LINK IN BIO", "TAP", "#E11D48", "#FFFFFF", "rise", "float", Some("pop")),
        ("swipe-up", "Swipe Up Arrow", "Instagram and Reels", GlyphKind::Arrow, "SWIPE UP", "", "#E11D48", "#FFFFFF", "slide-up", "bounce", Some("whoosh")),
        ("red-circle", "Red Circle Highlight", "Highlights and Circles", GlyphKind::CircleMark, "LOOK HERE", "", "#E11D48", "#FCA5A5", "zoom-in", "pulse", None),
        ("pointing-arrow", "Animated Pointing Arrow", "Arrows and Pointers", GlyphKind::Arrow, "CHECK THIS", "", "#E11D48", "#0D0D0D", "slide-left", "bounce", Some("whoosh")),
        ("mouse-click", "Mouse Click Animation", "Arrows and Pointers", GlyphKind::Cursor, "CLICK", "", "#E11D48", "#3B82F6", "pop", "pulse", Some("click")),
        ("finger-tap", "Finger Tapping Animation", "Arrows and Pointers", GlyphKind::Cursor, "TAP HERE", "", "#10B981", "#0D0D0D", "drop", "bounce", Some("click")),
        ("gaming-victory", "Gaming Victory", "YouTube and Gaming", GlyphKind::Crown, "VICTORY", "GG EZ", "#FACC15", "#22C55E", "pop", "float", Some("fanfare")),
        ("gaming-defeat", "Gaming Defeat", "YouTube and Gaming", GlyphKind::BurstComic, "DEFEAT", "TRY AGAIN", "#991B1B", "#0D0D0D", "drop", "shake", Some("boom")),
        ("level-up", "Level Up Animation", "YouTube and Gaming", GlyphKind::Arrow, "LEVEL UP", "", "#8B5CF6", "#FACC15", "rise", "glow-pulse", Some("fanfare")),
        ("achievement-unlocked", "Achievement Unlocked", "YouTube and Gaming", GlyphKind::NeonFrame, "ACHIEVEMENT", "UNLOCKED", "#22C55E", "#FACC15", "slide-down", "pulse", Some("chime")),
        ("donation-popup", "Donation Pop-Up", "YouTube and Gaming", GlyphKind::SpeechBubble, "$50 DONO", "NEW TIP!", "#DCFCE7", "#16A34A", "pop", "bounce", Some("coin")),
        ("live-badge", "Live Streaming Badge", "YouTube and Gaming", GlyphKind::PillBadge, "LIVE", "REC", "#DC2626", "#FFFFFF", "fade", "flicker", None),
        ("countdown-timer", "Countdown Timer", "Trending", GlyphKind::Countdown, "05", "SECONDS", "#E11D48", "#FFFFFF", "zoom-in", "heartbeat", Some("tick")),
        ("money-rain", "Money Rain", "Business and Marketing", GlyphKind::ConfettiSet, "$$$", "PROFIT", "#16A34A", "#FACC15", "drop", "float", Some("coin")),
        ("explosion-fx", "Explosion Effect", "Comic Effects", GlyphKind::BurstComic, "BOOM!", "MAX IMPACT", "#F97316", "#E11D48", "pop", "explosion", Some("boom")),
        ("glitch-reaction", "Glitch Reaction", "Neon and Glow", GlyphKind::NeonFrame, "GLITCH!", "ERROR 404", "#06B6D4", "#EC4899", "glitch", "glitch", Some("glitch")),
        ("viral-meme", "Viral Meme Reaction", "Memes and Reactions", GlyphKind::BurstComic, "NO WAY!", "REAL?!", "#E11D48", "#0D0D0D", "squash", "wiggle", Some("pop")),
    ];

    for (slug, name, cat, kind, lbl, sub, prim, acc, enter, lp, sfx) in specs {
        let (w, h, svg) = build_svg(*kind, lbl, sub, prim, acc, "Arial Black");
        out.push(StickerItem {
            id: format!("stk.viral.{slug}"),
            name: (*name).to_owned(),
            category: (*cat).to_owned(),
            tags: vec![
                "viral".to_owned(),
                "trending".to_owned(),
                (*cat).to_lowercase(),
                (*slug).replace('-', " "),
            ],
            animated: true,
            trending: true,
            default_enter: Some((*enter).to_owned()),
            default_loop: Some((*lp).to_owned()),
            default_exit: Some("fade".to_owned()),
            default_duration: 3.0,
            editable_text: Some((*lbl).to_owned()),
            primary_color: (*prim).to_owned(),
            accent_color: (*acc).to_owned(),
            font_family: "Arial Black".to_owned(),
            optional_sfx: sfx.map(str::to_owned),
            author: "Concat Studio".to_owned(),
            license: "CC0 / Concat Original".to_owned(),
            width: w,
            height: h,
            svg,
        });
    }
}

fn category_pack_specs() -> &'static [(&'static str, GlyphKind, &'static [&'static str])] {
    &[
        ("For You", GlyphKind::PillBadge, &["WATCH NOW", "MUST SEE", "PRO TIP", "SECRET", "NEW DROP", "TRY THIS", "VIRAL", "BEST PICK", "HOT TAKE", "GAME CHANGER", "FREE", "STEP 1", "STEP 2", "STEP 3", "PART 1", "PART 2", "DO THIS", "STOP", "YES", "FACTS"]),
        ("Trending", GlyphKind::BurstComic, &["TRENDING", "VIRAL HIT", "1M VIEWS", "HYPE", "CLUTCH", "INSANE", "OMG", "WHOA", "WIN", "GOAT", "FIRE", "LEGEND", "TOP 1%", "GLOW UP", "UNREAL", "NO CAP", "W", "BOOM", "WAIT", "NEXT LEVEL"]),
        ("AI Stickers", GlyphKind::TechChip, &["AI", "LLM", "GPT", "AGENT", "PROMPT", "NEURAL", "BOT", "VEO", "GEN AI", "VISION", "MODEL", "SYNTH", "VOICE", "CUTOUT", "TRACK", "CLOUD", "GPU", "AUTO", "SMART", "FUTURE"]),
        ("Animated Stickers", GlyphKind::SparkleCluster, &["MAGIC", "GLOW", "SHINE", "SPARK", "POP", "PULSE", "BOUNCE", "ZOOM", "SPIN", "FLOAT", "WIGGLE", "FLASH", "WAVE", "TWINKLE", "BURST", "RADIANT", "AURA", "VIBE", "ENERGY", "FLOW"]),
        ("Emojis", GlyphKind::EmojiFace, &["SMILE", "SHOCKED", "LAUGH", "MIND BLOWN", "COOL", "CRY", "LOVE", "WINK", "ANGRY", "STAR EYES", "THINKING", "NERD", "PARTY", "SLEEPY", "YUM", "SUS", "ANGEL", "DEVIL", "BOSS", "HAPPY"]),
        ("Memes and Reactions", GlyphKind::BurstComic, &["BRUH", "DEAD", "WHAT?!", "CAP", "FACT", "SUS", "OOF", "YEET", "RIP", "GG", "BONK", "STONKS", "PANIK", "KALM", "NAHH", "FRFR", "WAIT", "POV:", "REAL", "VALID"]),
        ("Social Media", GlyphKind::PillBadge, &["SHARE", "REPOST", "DM ME", "TAG A FRIEND", "COMMENT", "LINK BELOW", "NEW POST", "STORY", "REEL", "SHORTS", "CHANNEL", "CREATOR", "STUDIO", "LIVE", "ONLINE", "BIO", "PROFILE", "PING", "JOIN", "VIP"]),
        ("Like, Share and Subscribe", GlyphKind::PillBadge, &["LIKE", "SHARE", "SUBSCRIBE", "HIT BELL", "THUMBS UP", "SUBSCRIBED", "THANKS", "JOIN CLUB", "SUPPORT", "TURN ON", "ALL ALERTS", "FAN", "CREATOR", "DROP LIKE", "SMASH IT", "RATE 5", "SAVE POST", "FAVORITE", "WATCH", "MORE"]),
        ("YouTube and Gaming", GlyphKind::Crown, &["GG", "XP +100", "MVP", "CLUTCH", "BOSS", "LOOT", "ULTRA", "HEADSHOT", "COMBO", "SPEEDRUN", "QUEST", "RANK UP", "STREAK", "HIGH SCORE", "PLAYER 1", "READY", "SPAWN", "CRIT!", "WIN!", "CHAMP"]),
        ("Instagram and Reels", GlyphKind::SpeechBubble, &["REELS", "COLLAB", "OUTFIT", "AESTHETIC", "SAVE THIS", "LINK BIO", "ASK ME", "POLL", "STORY", "CLOSE FRIENDS", "GUIDE", "DROP", "MINIMAL", "TREND", "AUDIO", "TEMPLATE", "CHECK", "FILTER", "TAG", "INSPO"]),
        ("TikTok Style", GlyphKind::NeonFrame, &["FYP", "TREND", "DUET", "STITCH", "PART 2", "WAIT FOR IT", "STORYTIME", "GRWM", "UNBOXING", "REVIEW", "HACK", "TIPS", "EXPOSED", "SECRET", "TESTED", "WORTH IT", "RANKING", "REACT", "GLOW", "EDIT"]),
        ("Arrows and Pointers", GlyphKind::Arrow, &["HERE", "LOOK", "NEXT", "THIS WAY", "UP", "DOWN", "TAP", "CLICK", "DRAG", "FOCUS", "KEY", "TARGET", "MOVE", "GO", "WATCH", "OPEN", "TRY", "START", "POINT", "ARROW"]),
        ("Highlights and Circles", GlyphKind::CircleMark, &["CIRCLE", "SPOT", "FOCUS", "NOTE", "DETAIL", "CHECK", "PROOF", "CLUE", "PRICE", "BUTTON", "READ", "ZONE", "MARK", "FRAME", "SELECT", "RING", "PIN", "WARN", "TIP", "KEY"]),
        ("Speech Bubbles", GlyphKind::SpeechBubble, &["HEY!", "LISTEN", "WAIT!", "TRUE!", "SECRET:", "TIPS:", "NOTE:", "IDEA!", "Q&A", "ASK!", "REPLY", "WHY?", "HOW?", "YES!", "NOPE", "OKAY", "WOW!", "READ", "FACT", "SOON"]),
        ("Comic Effects", GlyphKind::BurstComic, &["POW!", "BAM!", "ZAP!", "BOOM!", "CRASH!", "WHOOSH!", "SNAP!", "POP!", "KAPOW!", "WHAM!", "SMASH!", "BANG!", "CRACK!", "ZIP!", "SPLASH!", "CLANG!", "ZOOM!", "FLASH!", "STRIKE!", "KA-CHING!"]),
        ("Fire and Smoke", GlyphKind::Flame, &["FIRE", "HOT", "LIT", "BLAZE", "BURN", "SPARK", "HEAT", "IGNITE", "ROAST", "SMOKE", "STEAM", "CLOUD", "ASH", "EMBER", "INFERNO", "FLAME", "SIZZLE", "TORCH", "GLOW", "WILDFIRE"]),
        ("Lightning and Energy", GlyphKind::Lightning, &["ZAP", "VOLT", "SHOCK", "TURBO", "BOOST", "POWER", "CHARGE", "SURGE", "FAST", "FLASH", "THUNDER", "BOLT", "SPARK", "PULSE", "SPEED", "MAX", "HYPER", "NITRO", "AMP", "CORE"]),
        ("Hearts and Love", GlyphKind::Heart, &["LOVE", "XOXO", "CRUSH", "BAE", "HEART", "CUTE", "SWEET", "THANKS", "BESTIE", "SOUL", "WARM", "JOY", "HUG", "ADORE", "FAVE", "PURE", "BLISS", "MINE", "DREAM", "CARE"]),
        ("Neon and Glow", GlyphKind::NeonFrame, &["OPEN", "NIGHT", "CYBER", "LASER", "GLOW", "SYNTH", "RETRO", "ARCADE", "DISCO", "NEON", "VIBE", "MATRIX", "GRID", "PULSE", "HYPER", "ULTRA", "ELECTRIC", "RADON", "UV", "PRISM"]),
        ("3D Stickers", GlyphKind::Cube3D, &["3D", "BOX", "CUBE", "BLOCK", "STACK", "LAYER", "DEPTH", "GLASS", "CARD", "TILE", "PRISM", "SPACE", "POP", "EXTRUDE", "SHIFT", "SHADOW", "SOLID", "MINT", "VAULT", "GEM"]),
        ("Hand-Drawn Stickers", GlyphKind::HandNote, &["NOTE!", "TODO", "IMPORTANT", "MY PICK", "DOODLE", "SKETCH", "SIGNED", "HANDMADE", "REAL", "HONEST", "DRAFT", "CHECK", "DIARY", "MARKER", "INK", "PEN", "CHALK", "LINE", "STAR", "HEART"]),
        ("Doodles", GlyphKind::HandNote, &["ZIGZAG", "SWIRL", "SQUIGGLE", "STAR", "CLOUD", "RAINBOW", "SMILEY", "ARROW", "CROWN", "SPARK", "CHECK", "CROSS", "WAVE", "SPIRAL", "FLOWER", "LEAF", "SUN", "MOON", "LIGHT", "DOTS"]),
        ("Shapes and Symbols", GlyphKind::LeafStar, &["STAR", "BADGE", "SEAL", "MEDAL", "RING", "HEX", "PENTAGON", "DIAMOND", "PLUS", "CHECK", "PLAY", "PAUSE", "SHIELD", "FLAG", "LOCK", "KEY", "ANCHOR", "BOLT", "GLOBE", "INFINITY"]),
        ("Particles and Sparkles", GlyphKind::SparkleCluster, &["GLITTER", "STARDUST", "FAIRIES", "SHIMMER", "BOKEH", "CONFETTI", "ORBS", "SNOW", "PETALS", "ASHES", "FIREFLIES", "FLARE", "HALO", "PRISM", "DUST", "COMET", "METEOR", "TWINKLE", "AURA", "GLEAM"]),
        ("Celebration and Confetti", GlyphKind::ConfettiSet, &["CONGRATS", "PARTY!", "100K!", "CHEERS", "HAPPY BDAY", "GOAL!", "MILESTONE", "CELEBRATE", "AWARD", "WINNER", "FESTIVAL", "FIESTA", "SPARKLE", "TOAST", "HOORAY", "BONUS", "PRIZE", "GIFT", "SURPRISE", "DONE!"]),
        ("Technology and AI", GlyphKind::TechChip, &["CODE", "API", "RUST", "CLOUD", "GPU", "4K", "60FPS", "JSON", "CLI", "CPU", "DATA", "SYNC", "BUILD", "DEPLOY", "SERVER", "MCP", "PIXEL", "RENDER", "EXPORT", "TECH"]),
        ("Business and Marketing", GlyphKind::ChartBar, &["ROI +300%", "GROWTH", "SALES", "B2B", "LAUNCH", "OFFER", "50% OFF", "FREE", "LIMITED", "CTA", "CONVERT", "FUNNEL", "BRAND", "REVENUE", "PROFIT", "SCALE", "KPI", "DEAL", "PRO", "VIP"]),
        ("Seasonal and Festival", GlyphKind::LeafStar, &["HOLIDAY", "NEW YEAR", "WINTER", "SPRING", "SUMMER", "AUTUMN", "DIWALI", "GIFT", "LANTERN", "FESTIVE", "SPOOKY", "VALENTINE", "THANKS", "EID", "HANUKKAH", "MOON", "SNOW", "FIREWORK", "BLOOM", "HARVEST"]),
    ]
}

fn palettes() -> &'static [(&'static str, &'static str)] {
    &[
        ("#E11D48", "#0D0D0D"),
        ("#0D0D0D", "#E11D48"),
        ("#2563EB", "#FACC15"),
        ("#16A34A", "#F5F0E6"),
        ("#F97316", "#FFE600"),
        ("#8B5CF6", "#EC4899"),
        ("#06B6D4", "#0D0D0D"),
        ("#FACC15", "#E11D48"),
    ]
}

fn build_catalog() -> Vec<StickerItem> {
    let mut items = Vec::with_capacity(720);
    push_viral(&mut items);
    push_character_stickers(&mut items);

    let pals = palettes();
    let loops = ["pulse", "float", "bounce", "wiggle", "heartbeat", "glow", "shake", "spin"];
    let enters = ["pop", "fade", "slide-up", "zoom-in", "elastic", "slide-left"];

    for (cat_idx, (cat, kind, words)) in category_pack_specs().iter().enumerate() {
        for (word_idx, word) in words.iter().enumerate() {
            let (prim, acc) = pals[(cat_idx + word_idx) % pals.len()];
            let slug = format!(
                "{}_{}",
                cat.to_lowercase()
                    .chars()
                    .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                    .collect::<String>(),
                word_idx
            );
            // Alternate static & animated variants; produce cleanly >= 20 stickers per category (~560 + 34 viral + extra dynamic sets = 640+)
            let animated = (word_idx % 5 == 0) || *cat == "Animated Stickers";
            let (w, h, svg) = build_svg(*kind, word, cat, prim, acc, "Arial Black");
            items.push(StickerItem {
                id: format!("stk.{slug}"),
                name: format!("{} · {}", word, cat),
                category: (*cat).to_owned(),
                tags: vec![
                    (*cat).to_lowercase(),
                    (*word).to_lowercase(),
                    if animated { "animated" } else { "static" }.to_owned(),
                ],
                animated,
                trending: word_idx < 2 || *cat == "Trending",
                default_enter: Some(enters[(cat_idx + word_idx) % enters.len()].to_owned()),
                default_loop: animated.then(|| loops[(cat_idx + word_idx) % loops.len()].to_owned()),
                default_exit: Some("fade".to_owned()),
                default_duration: if animated { 2.5 } else { 3.0 },
                editable_text: Some((*word).to_owned()),
                primary_color: prim.to_owned(),
                accent_color: acc.to_owned(),
                font_family: "Arial Black".to_owned(),
                optional_sfx: None,
                author: "Concat Studio".to_owned(),
                license: "CC0 / Concat Original".to_owned(),
                width: w,
                height: h,
                svg,
            });
        }
    }

    // Extra animated procedural combos so total exceeds 500 static + 100 animated comfortably.
    let anim_themes = [
        ("Neon Burst", "Neon and Glow", GlyphKind::NeonFrame, "ULTRA", "GLOW"),
        ("Spark Trail", "Particles and Sparkles", GlyphKind::SparkleCluster, "SHINE", "FX"),
        ("Zap Bolt", "Lightning and Energy", GlyphKind::Lightning, "ZAP", "FAST"),
        ("Pop Flame", "Fire and Smoke", GlyphKind::Flame, "LIT", "HOT"),
        ("3D Bounce", "3D Stickers", GlyphKind::Cube3D, "CUBE", "3D"),
        ("Party Pop", "Celebration and Confetti", GlyphKind::ConfettiSet, "YAY", "PARTY"),
        ("Cyber Chip", "Technology and AI", GlyphKind::TechChip, "GPU", "AI"),
        ("KPI Rise", "Business and Marketing", GlyphKind::ChartBar, "10X", "ROI"),
    ];
    for idx in 0..48 {
        let (title, cat, kind, lbl, sub) = anim_themes[idx % anim_themes.len()];
        let (prim, acc) = pals[(idx + 3) % pals.len()];
        let lp = loops[idx % loops.len()];
        let (w, h, svg) = build_svg(kind, &format!("{lbl} {}", idx + 1), sub, prim, acc, "Arial Black");
        items.push(StickerItem {
            id: format!("stk.anim_fx.{idx}"),
            name: format!("{title} #{:02} ({lp})", idx + 1),
            category: cat.to_owned(),
            tags: vec!["animated".to_owned(), lp.to_owned(), cat.to_lowercase()],
            animated: true,
            trending: idx < 12,
            default_enter: Some("pop".to_owned()),
            default_loop: Some(lp.to_owned()),
            default_exit: Some("fade".to_owned()),
            default_duration: 2.5,
            editable_text: Some(format!("{lbl} {}", idx + 1)),
            primary_color: prim.to_owned(),
            accent_color: acc.to_owned(),
            font_family: "Arial Black".to_owned(),
            optional_sfx: None,
            author: "Concat Studio".to_owned(),
            license: "CC0 / Concat Original".to_owned(),
            width: w,
            height: h,
            svg,
        });
    }

    let static_themes = [
        ("Shapes and Symbols", GlyphKind::LeafStar, "BADGE"),
        ("Business and Marketing", GlyphKind::ChartBar, "GROWTH"),
        ("Technology and AI", GlyphKind::TechChip, "CHIP"),
        ("Doodles", GlyphKind::HandNote, "SKETCH"),
        ("Hearts and Love", GlyphKind::Heart, "LOVE"),
        ("Arrows and Pointers", GlyphKind::Arrow, "POINT"),
        ("Highlights and Circles", GlyphKind::CircleMark, "SPOT"),
        ("Speech Bubbles", GlyphKind::SpeechBubble, "TALK"),
    ];
    for idx in 0..80 {
        let (cat, kind, lbl) = static_themes[idx % static_themes.len()];
        let (prim, acc) = pals[(idx + 1) % pals.len()];
        let (w, h, svg) = build_svg(kind, &format!("{lbl} {}", idx + 1), cat, prim, acc, "Arial Black");
        items.push(StickerItem {
            id: format!("stk.static_pack.{idx}"),
            name: format!("{lbl} #{:02} · {cat}", idx + 1),
            category: cat.to_owned(),
            tags: vec!["static".to_owned(), lbl.to_lowercase(), cat.to_lowercase()],
            animated: false,
            trending: false,
            default_enter: Some("fade".to_owned()),
            default_loop: None,
            default_exit: Some("fade".to_owned()),
            default_duration: 3.0,
            editable_text: Some(format!("{lbl} {}", idx + 1)),
            primary_color: prim.to_owned(),
            accent_color: acc.to_owned(),
            font_family: "Arial Black".to_owned(),
            optional_sfx: None,
            author: "Concat Studio".to_owned(),
            license: "CC0 / Concat Original".to_owned(),
            width: w,
            height: h,
            svg,
        });
    }

    items
}

static CATALOG: OnceLock<Vec<StickerItem>> = OnceLock::new();

/// Returns every built-in sticker (`>600` total, `>100` animated).
pub fn all() -> &'static [StickerItem] {
    CATALOG.get_or_init(build_catalog)
}

/// Finds a built-in sticker by id.
pub fn find(id: &str) -> Option<&'static StickerItem> {
    all().iter().find(|s| s.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_meets_minimum_counts_and_categories() {
        let items = all();
        let animated = items.iter().filter(|s| s.animated).count();
        let static_cnt = items.iter().filter(|s| !s.animated).count();
        assert!(
            items.len() >= 600,
            "expected >= 600 total stickers, got {}",
            items.len()
        );
        assert!(
            static_cnt >= 500,
            "expected >= 500 static stickers, got static={static_cnt}, animated={animated}"
        );
        assert!(animated >= 100, "expected >= 100 animated stickers, got {animated}");
        assert_eq!(CATEGORIES.len(), 31);
        for item in items.iter().take(25) {
            assert!(item.svg.starts_with("<svg"));
        }
        let chars: Vec<&StickerItem> = items
            .iter()
            .filter(|s| s.id.starts_with("stk.char."))
            .collect();
        assert!(chars.len() >= 12, "expected >= 12 cartoon/anime character stickers");
        for item in &chars {
            let opts = resvg::usvg::Options::default();
            resvg::usvg::Tree::from_str(&item.svg, &opts)
                .unwrap_or_else(|e| panic!("invalid character svg {}: {e}", item.id));
        }
    }
}

fn build_character_svg(archetype: &str, badge: &str, accent: &str) -> (u32, u32, String) {
    let t = xml_escape(badge);
    let body = match archetype {
        "aura_fighter" => format!(
            r##"<defs><radialGradient id="au" cx="50%" cy="48%" r="50%"><stop offset="0%" stop-color="#FDE047" stop-opacity="0.95"/><stop offset="60%" stop-color="#F59E0B" stop-opacity="0.45"/><stop offset="100%" stop-color="#F59E0B" stop-opacity="0"/></radialGradient></defs>
<circle cx="200" cy="195" r="185" fill="url(#au)"/>
<polygon points="200,12 232,74 294,28 278,96 348,86 302,144 358,176 296,204 334,264 268,248 200,290 132,248 66,264 104,204 42,176 98,144 52,86 122,96 106,28 168,74" fill="#FACC15" stroke="#FFFBEB" stroke-width="6" opacity="0.92"/>
<path d="M126 364 C132 288 158 256 200 256 C242 256 268 288 274 364 Z" fill="#F97316" stroke="#0D0D0D" stroke-width="10"/>
<path d="M158 258 L200 326 L242 258" fill="#1D4ED8" stroke="#0D0D0D" stroke-width="8"/>
<rect x="142" y="324" width="116" height="22" rx="8" fill="#1D4ED8" stroke="#0D0D0D" stroke-width="6"/>
<circle cx="200" cy="192" r="56" fill="#FDBA74" stroke="#0D0D0D" stroke-width="9"/>
<polygon points="118,166 134,88 166,128 200,46 234,128 266,88 282,166 254,154 232,126 200,148 168,126 146,154" fill="#FDE047" stroke="#0D0D0D" stroke-width="8" stroke-linejoin="round"/>
<path d="M166 178 L188 188 M234 178 L212 188" stroke="#0D0D0D" stroke-width="7" stroke-linecap="round"/>
<circle cx="176" cy="196" r="7" fill="#0EA5E9"/><circle cx="224" cy="196" r="7" fill="#0EA5E9"/>
<path d="M180 222 Q200 236 220 222" stroke="#0D0D0D" stroke-width="6" fill="none" stroke-linecap="round"/>
<circle cx="312" cy="272" r="38" fill="#38BDF8" stroke="#FFFFFF" stroke-width="8"/>
<circle cx="312" cy="272" r="18" fill="#E0F2FE"/>
<rect x="64" y="348" width="272" height="50" rx="25" fill="{accent}" stroke="#FFFFFF" stroke-width="6"/>
<text x="200" y="381" text-anchor="middle" font-family="Arial Black,sans-serif" font-weight="900" font-size="25" fill="#FFFFFF">{t}</text>"##
        ),
        "ultra_fighter" => format!(
            r##"<circle cx="200" cy="195" r="176" fill="#0EA5E9" opacity="0.22" stroke="#38BDF8" stroke-width="8" stroke-dasharray="28 14"/>
<polygon points="200,20 234,82 298,38 280,104 344,98 296,154 344,200 284,220 200,260 116,220 56,200 104,154 56,98 120,104 102,38 166,82" fill="#E0F2FE" stroke="#0284C7" stroke-width="8"/>
<path d="M128 364 C134 290 158 258 200 258 C242 258 266 290 272 364 Z" fill="#1E3A8A" stroke="#0D0D0D" stroke-width="10"/>
<circle cx="200" cy="192" r="54" fill="#FED7AA" stroke="#0D0D0D" stroke-width="9"/>
<polygon points="122,162 142,88 172,126 200,52 228,126 258,88 278,162 246,144 200,148 154,144" fill="#38BDF8" stroke="#0D0D0D" stroke-width="8" stroke-linejoin="round"/>
<circle cx="176" cy="196" r="8" fill="#0F172A"/><circle cx="224" cy="196" r="8" fill="#0F172A"/>
<path d="M178 220 H222" stroke="#0D0D0D" stroke-width="6" stroke-linecap="round"/>
<rect x="64" y="348" width="272" height="50" rx="25" fill="{accent}" stroke="#FFFFFF" stroke-width="6"/>
<text x="200" y="381" text-anchor="middle" font-family="Arial Black,sans-serif" font-weight="900" font-size="25" fill="#FFFFFF">{t}</text>"##
        ),
        "pirate_captain" => format!(
            r##"<path d="M124 362 C128 282 152 252 200 252 C248 252 272 282 276 362 Z" fill="#EF4444" stroke="#0D0D0D" stroke-width="10"/>
<rect x="140" y="316" width="120" height="24" rx="8" fill="#FACC15" stroke="#0D0D0D" stroke-width="6"/>
<circle cx="200" cy="194" r="58" fill="#FDBA74" stroke="#0D0D0D" stroke-width="9"/>
<path d="M138 168 Q154 128 200 128 Q246 128 262 168" fill="#18181B" stroke="#0D0D0D" stroke-width="6"/>
<ellipse cx="200" cy="138" rx="136" ry="30" fill="#FACC15" stroke="#0D0D0D" stroke-width="9"/>
<path d="M116 132 C124 62 276 62 284 132 Z" fill="#FDE047" stroke="#0D0D0D" stroke-width="9"/>
<rect x="122" y="114" width="156" height="18" rx="6" fill="#DC2626" stroke="#0D0D0D" stroke-width="5"/>
<circle cx="176" cy="192" r="8" fill="#0D0D0D"/><circle cx="224" cy="192" r="8" fill="#0D0D0D"/>
<path d="M164 206 L176 218 M168 202 L180 214" stroke="#991B1B" stroke-width="4" stroke-linecap="round"/>
<path d="M164 220 Q200 252 236 220 Z" fill="#FFFFFF" stroke="#0D0D0D" stroke-width="6"/>
<circle cx="320" cy="242" r="34" fill="#FDBA74" stroke="#0D0D0D" stroke-width="8"/>
<path d="M276 280 L306 254" stroke="#FDBA74" stroke-width="18" stroke-linecap="round"/>
<rect x="64" y="348" width="272" height="50" rx="25" fill="{accent}" stroke="#FFFFFF" stroke-width="6"/>
<text x="200" y="381" text-anchor="middle" font-family="Arial Black,sans-serif" font-weight="900" font-size="25" fill="#FFFFFF">{t}</text>"##
        ),
        "gear_pirate" => format!(
            r##"<circle cx="110" cy="110" r="38" fill="#F8FAFC" stroke="#CBD5E1" stroke-width="6" opacity="0.9"/>
<circle cx="292" cy="116" r="34" fill="#F8FAFC" stroke="#CBD5E1" stroke-width="6" opacity="0.9"/>
<path d="M120 362 C126 280 152 252 200 252 C248 252 274 280 280 362 Z" fill="#DC2626" stroke="#0D0D0D" stroke-width="10"/>
<circle cx="200" cy="196" r="56" fill="#FDBA74" stroke="#0D0D0D" stroke-width="9"/>
<ellipse cx="200" cy="140" rx="126" ry="26" fill="#FACC15" stroke="#0D0D0D" stroke-width="8"/>
<path d="M124 134 C132 72 268 72 276 134 Z" fill="#FDE047" stroke="#0D0D0D" stroke-width="8"/>
<rect x="130" y="118" width="140" height="15" rx="5" fill="#E11D48" stroke="#0D0D0D" stroke-width="4"/>
<circle cx="176" cy="194" r="8" fill="#0D0D0D"/><circle cx="224" cy="194" r="8" fill="#0D0D0D"/>
<path d="M168 222 Q200 248 232 222 Z" fill="#FFFFFF" stroke="#0D0D0D" stroke-width="6"/>
<path d="M242 292 H334" stroke="#FDBA74" stroke-width="24" stroke-linecap="round"/>
<circle cx="344" cy="292" r="36" fill="#FDBA74" stroke="#0D0D0D" stroke-width="9"/>
<polygon points="344,230 356,262 390,262 364,282 374,316 344,296 314,316 324,282 298,262 332,262" fill="#FFE600" opacity="0.65"/>
<rect x="64" y="348" width="272" height="50" rx="25" fill="{accent}" stroke="#FFFFFF" stroke-width="6"/>
<text x="200" y="381" text-anchor="middle" font-family="Arial Black,sans-serif" font-weight="900" font-size="25" fill="#FFFFFF">{t}</text>"##
        ),
        "blue_speedster" => format!(
            r##"<path d="M56 154 H116 M42 198 H104 M64 242 H120" stroke="#38BDF8" stroke-width="10" stroke-linecap="round"/>
<ellipse cx="204" cy="286" rx="46" ry="56" fill="#2563EB" stroke="#0D0D0D" stroke-width="9"/>
<ellipse cx="204" cy="288" rx="26" ry="36" fill="#FED7AA"/>
<ellipse cx="172" cy="346" rx="34" ry="18" fill="#EF4444" stroke="#0D0D0D" stroke-width="7"/>
<ellipse cx="238" cy="346" rx="34" ry="18" fill="#EF4444" stroke="#0D0D0D" stroke-width="7"/>
<rect x="148" y="338" width="118" height="8" rx="4" fill="#FFFFFF"/>
<polygon points="154,124 88,92 128,158 72,158 124,200 78,224 146,232 252,188" fill="#1D4ED8" stroke="#0D0D0D" stroke-width="8" stroke-linejoin="round"/>
<polygon points="168,128 190,82 206,128" fill="#2563EB" stroke="#0D0D0D" stroke-width="7"/>
<polygon points="222,126 250,82 254,134" fill="#2563EB" stroke="#0D0D0D" stroke-width="7"/>
<circle cx="208" cy="184" r="54" fill="#2563EB" stroke="#0D0D0D" stroke-width="9"/>
<ellipse cx="218" cy="206" rx="42" ry="28" fill="#FED7AA" stroke="#0D0D0D" stroke-width="6"/>
<ellipse cx="198" cy="172" rx="16" ry="22" fill="#FFFFFF" stroke="#0D0D0D" stroke-width="5"/>
<ellipse cx="228" cy="172" rx="16" ry="22" fill="#FFFFFF" stroke="#0D0D0D" stroke-width="5"/>
<circle cx="202" cy="174" r="7" fill="#16A34A"/><circle cx="230" cy="174" r="7" fill="#16A34A"/>
<ellipse cx="228" cy="196" rx="9" ry="6" fill="#0D0D0D"/>
<path d="M196 216 Q220 226 244 212" stroke="#0D0D0D" stroke-width="5" fill="none" stroke-linecap="round"/>
<circle cx="326" cy="120" r="28" fill="none" stroke="#FACC15" stroke-width="12"/>
<circle cx="344" cy="196" r="22" fill="none" stroke="#FACC15" stroke-width="10"/>
<rect x="64" y="348" width="272" height="50" rx="25" fill="{accent}" stroke="#FFFFFF" stroke-width="6"/>
<text x="200" y="381" text-anchor="middle" font-family="Arial Black,sans-serif" font-weight="900" font-size="25" fill="#FFFFFF">{t}</text>"##
        ),
        "spin_dash" => format!(
            r##"<circle cx="200" cy="190" r="126" fill="none" stroke="#38BDF8" stroke-width="18" stroke-dasharray="60 28"/>
<circle cx="200" cy="190" r="96" fill="#2563EB" stroke="#0D0D0D" stroke-width="10"/>
<path d="M120 160 L200 94 L274 166 L220 278 L136 246 Z" fill="#1D4ED8" stroke="#60A5FA" stroke-width="6"/>
<circle cx="200" cy="190" r="38" fill="#E0F2FE" opacity="0.85"/>
<circle cx="88" cy="96" r="24" fill="none" stroke="#FACC15" stroke-width="10"/>
<circle cx="322" cy="96" r="24" fill="none" stroke="#FACC15" stroke-width="10"/>
<rect x="64" y="348" width="272" height="50" rx="25" fill="{accent}" stroke="#FFFFFF" stroke-width="6"/>
<text x="200" y="381" text-anchor="middle" font-family="Arial Black,sans-serif" font-weight="900" font-size="25" fill="#FFFFFF">{t}</text>"##
        ),
        "hug_plush" => format!(
            r##"<path d="M96 220 C52 240 44 304 78 332 M304 220 C348 240 356 304 322 332" stroke="#1D4ED8" stroke-width="28" fill="none" stroke-linecap="round"/>
<circle cx="78" cy="332" r="22" fill="#FACC15" stroke="#0D0D0D" stroke-width="7"/>
<circle cx="322" cy="332" r="22" fill="#FACC15" stroke="#0D0D0D" stroke-width="7"/>
<rect x="148" y="218" width="104" height="126" rx="34" fill="#2563EB" stroke="#0D0D0D" stroke-width="9"/>
<polygon points="154,238 200,260 154,282" fill="#3B82F6" stroke="#0D0D0D" stroke-width="6"/>
<polygon points="246,238 200,260 246,282" fill="#3B82F6" stroke="#0D0D0D" stroke-width="6"/>
<circle cx="200" cy="260" r="10" fill="#60A5FA" stroke="#0D0D0D" stroke-width="4"/>
<path d="M120 144 C120 74 280 74 280 144 C280 202 250 226 200 226 C150 226 120 202 120 144 Z" fill="#2563EB" stroke="#0D0D0D" stroke-width="10"/>
<circle cx="164" cy="134" r="20" fill="#FFFFFF" stroke="#0D0D0D" stroke-width="6"/>
<circle cx="236" cy="134" r="20" fill="#FFFFFF" stroke="#0D0D0D" stroke-width="6"/>
<circle cx="166" cy="134" r="9" fill="#0D0D0D"/><circle cx="234" cy="134" r="9" fill="#0D0D0D"/>
<path d="M138 174 Q200 214 262 174 Q248 212 200 212 Q152 212 138 174 Z" fill="#E11D48" stroke="#0D0D0D" stroke-width="6"/>
<polygon points="154,180 164,196 174,182 184,198 194,184 206,198 216,184 226,198 236,182 246,194" fill="#FFFFFF" stroke="#0D0D0D" stroke-width="2"/>
<rect x="64" y="348" width="272" height="50" rx="25" fill="{accent}" stroke="#FFFFFF" stroke-width="6"/>
<text x="200" y="381" text-anchor="middle" font-family="Arial Black,sans-serif" font-weight="900" font-size="25" fill="#FFFFFF">{t}</text>"##
        ),
        "comedy_duo" => format!(
            r##"<ellipse cx="136" cy="274" rx="76" ry="72" fill="#DC2626" stroke="#0D0D0D" stroke-width="9"/>
<path d="M108 210 L164 210 L156 336 L116 336 Z" fill="#FACC15" opacity="0.9"/>
<circle cx="136" cy="166" r="54" fill="#FED7AA" stroke="#0D0D0D" stroke-width="9"/>
<path d="M90 144 Q136 104 182 144 Z" fill="#18181B" stroke="#0D0D0D" stroke-width="6"/>
<circle cx="118" cy="162" r="7" fill="#0D0D0D"/><circle cx="154" cy="162" r="7" fill="#0D0D0D"/>
<path d="M108 188 Q124 176 136 188 Q148 176 164 188" fill="#18181B" stroke="#0D0D0D" stroke-width="5"/>
<rect x="234" y="216" width="84" height="128" rx="28" fill="#0284C7" stroke="#0D0D0D" stroke-width="9"/>
<circle cx="276" cy="154" r="46" fill="#FED7AA" stroke="#0D0D0D" stroke-width="9"/>
<path d="M234 132 Q276 98 318 132 Z" fill="#18181B"/>
<circle cx="258" cy="152" r="14" fill="#FFFFFF" stroke="#0D0D0D" stroke-width="5"/>
<circle cx="294" cy="152" r="14" fill="#FFFFFF" stroke="#0D0D0D" stroke-width="5"/>
<line x1="272" y1="152" x2="280" y2="152" stroke="#0D0D0D" stroke-width="5"/>
<circle cx="258" cy="152" r="5" fill="#0D0D0D"/><circle cx="294" cy="152" r="5" fill="#0D0D0D"/>
<path d="M262 178 Q276 190 290 178" stroke="#0D0D0D" stroke-width="5" fill="none" stroke-linecap="round"/>
<polygon points="74,98 98,58 122,98" fill="#F59E0B" stroke="#0D0D0D" stroke-width="6"/>
<circle cx="326" cy="78" r="18" fill="#FDE047" stroke="#0D0D0D" stroke-width="5"/>
<rect x="50" y="348" width="300" height="50" rx="25" fill="{accent}" stroke="#FFFFFF" stroke-width="6"/>
<text x="200" y="381" text-anchor="middle" font-family="Arial Black,sans-serif" font-weight="900" font-size="23" fill="#FFFFFF">{t}</text>"##
        ),
        "samosa_hero" => format!(
            r##"<ellipse cx="200" cy="268" rx="92" ry="78" fill="#E11D48" stroke="#0D0D0D" stroke-width="10"/>
<path d="M168 206 L232 206 L222 332 L178 332 Z" fill="#FDE047" stroke="#0D0D0D" stroke-width="6"/>
<circle cx="200" cy="152" r="58" fill="#FED7AA" stroke="#0D0D0D" stroke-width="9"/>
<path d="M148 128 Q200 84 252 128 Z" fill="#18181B"/>
<circle cx="178" cy="148" r="8" fill="#0D0D0D"/><circle cx="222" cy="148" r="8" fill="#0D0D0D"/>
<path d="M168 176 Q186 160 200 176 Q214 160 232 176" fill="#18181B" stroke="#0D0D0D" stroke-width="6"/>
<polygon points="312,180 356,256 268,256" fill="#F59E0B" stroke="#0D0D0D" stroke-width="8" stroke-linejoin="round"/>
<rect x="64" y="348" width="272" height="50" rx="25" fill="{accent}" stroke="#FFFFFF" stroke-width="6"/>
<text x="200" y="381" text-anchor="middle" font-family="Arial Black,sans-serif" font-weight="900" font-size="24" fill="#FFFFFF">{t}</text>"##
        ),
        "genius_buddy" => format!(
            r##"<circle cx="200" cy="64" r="28" fill="#FDE047" stroke="#0D0D0D" stroke-width="7"/>
<path d="M164 42 L148 24 M200 26 V10 M236 42 L252 24" stroke="#FACC15" stroke-width="7" stroke-linecap="round"/>
<rect x="150" y="220" width="100" height="126" rx="34" fill="#0EA5E9" stroke="#0D0D0D" stroke-width="9"/>
<circle cx="200" cy="158" r="54" fill="#FED7AA" stroke="#0D0D0D" stroke-width="9"/>
<path d="M150 136 Q200 94 250 136 Z" fill="#18181B"/>
<circle cx="176" cy="158" r="18" fill="#FFFFFF" stroke="#0D0D0D" stroke-width="6"/>
<circle cx="224" cy="158" r="18" fill="#FFFFFF" stroke="#0D0D0D" stroke-width="6"/>
<line x1="194" y1="158" x2="206" y2="158" stroke="#0D0D0D" stroke-width="6"/>
<circle cx="176" cy="158" r="6" fill="#0D0D0D"/><circle cx="224" cy="158" r="6" fill="#0D0D0D"/>
<path d="M180 188 Q200 202 220 188" stroke="#0D0D0D" stroke-width="6" fill="none" stroke-linecap="round"/>
<rect x="64" y="348" width="272" height="50" rx="25" fill="{accent}" stroke="#FFFFFF" stroke-width="6"/>
<text x="200" y="381" text-anchor="middle" font-family="Arial Black,sans-serif" font-weight="900" font-size="24" fill="#FFFFFF">{t}</text>"##
        ),
        "chibi_ninja" => format!(
            r##"<path d="M126 356 C130 282 156 250 200 250 C244 250 270 282 274 356 Z" fill="#1E1B4B" stroke="#0D0D0D" stroke-width="9"/>
<path d="M250 156 L342 128 L322 172 Z" fill="#EF4444" stroke="#0D0D0D" stroke-width="7"/>
<circle cx="200" cy="176" r="58" fill="#1E1B4B" stroke="#0D0D0D" stroke-width="9"/>
<rect x="144" y="132" width="112" height="24" rx="10" fill="#EF4444" stroke="#0D0D0D" stroke-width="6"/>
<rect x="156" y="162" width="88" height="34" rx="14" fill="#FED7AA" stroke="#0D0D0D" stroke-width="5"/>
<circle cx="178" cy="179" r="7" fill="#0D0D0D"/><circle cx="222" cy="179" r="7" fill="#0D0D0D"/>
<polygon points="318,224 330,248 354,260 330,272 318,296 306,272 282,260 306,248" fill="#CBD5E1" stroke="#0D0D0D" stroke-width="6"/>
<rect x="64" y="348" width="272" height="50" rx="25" fill="{accent}" stroke="#FFFFFF" stroke-width="6"/>
<text x="200" y="381" text-anchor="middle" font-family="Arial Black,sans-serif" font-weight="900" font-size="25" fill="#FFFFFF">{t}</text>"##
        ),
        _ => format!(
            r##"<circle cx="200" cy="186" r="144" fill="#FDE047" opacity="0.22" stroke="#FACC15" stroke-width="8"/>
<rect x="136" y="220" width="128" height="122" rx="34" fill="#8B5CF6" stroke="#0D0D0D" stroke-width="9"/>
<circle cx="200" cy="164" r="58" fill="#FED7AA" stroke="#0D0D0D" stroke-width="9"/>
<path d="M140 144 Q166 86 200 110 Q234 86 260 144 Z" fill="#EC4899" stroke="#0D0D0D" stroke-width="7"/>
<polygon points="172,164 178,150 184,164 198,166 186,174 190,188 178,180 166,188 170,174 158,166" fill="#0D0D0D"/>
<polygon points="222,164 228,150 234,164 248,166 236,174 240,188 228,180 216,188 220,174 208,166" fill="#0D0D0D"/>
<path d="M178 196 Q200 214 222 196" stroke="#E11D48" stroke-width="7" fill="none" stroke-linecap="round"/>
<rect x="64" y="348" width="272" height="50" rx="25" fill="{accent}" stroke="#FFFFFF" stroke-width="6"/>
<text x="200" y="381" text-anchor="middle" font-family="Arial Black,sans-serif" font-weight="900" font-size="25" fill="#FFFFFF">{t}</text>"##
        ),
    };
    (400, 420, svg_wrap(400, 420, &body))
}

fn push_character_stickers(out: &mut Vec<StickerItem>) {
    // Stylized original Concat cartoon & anime character artworks inspired by classic
    // anime fighters, pirate adventurers, turbo speedsters, plush huggers, and comedy duos.
    let specs: &[(&str, &str, &str, &str, &str, &str, &str, &str, &[&str])] = &[
        (
            "aura-fighter",
            "Super Aura Fighter (Anime Hero)",
            "Trending",
            "aura_fighter",
            "POWER UP!",
            "#F59E0B",
            "pop",
            "shake",
            &["anime", "cartoon", "character", "fighter", "saiyan", "goku", "powerup", "aura", "viral", "trending"],
        ),
        (
            "ultra-fighter",
            "Ultra Aura Burst (Anime Hero)",
            "Animated Stickers",
            "ultra_fighter",
            "MAX KI!!",
            "#0284C7",
            "zoom-in",
            "glow",
            &["anime", "cartoon", "character", "ultra", "goku", "saiyan", "aura", "energy", "viral", "trending"],
        ),
        (
            "pirate-captain",
            "Straw-Hat Pirate Captain",
            "Trending",
            "pirate_captain",
            "PIRATE KING!",
            "#E11D48",
            "pop",
            "bounce",
            &["anime", "cartoon", "character", "pirate", "strawhat", "onepiece", "one piece", "luffy", "viral", "trending"],
        ),
        (
            "gear-pirate",
            "Rubber Punch Pirate",
            "Animated Stickers",
            "gear_pirate",
            "RUBBER PUNCH",
            "#DC2626",
            "elastic",
            "pulse",
            &["anime", "cartoon", "character", "pirate", "rubber", "punch", "onepiece", "one piece", "luffy", "viral", "trending"],
        ),
        (
            "blue-speedster",
            "Supersonic Blue Runner",
            "Trending",
            "blue_speedster",
            "GOTTA GO FAST",
            "#2563EB",
            "slide-left",
            "shake",
            &["cartoon", "character", "sonic", "speedster", "dash", "gaming", "rings", "viral", "trending"],
        ),
        (
            "spin-dash",
            "Supersonic Spin Dash",
            "YouTube and Gaming",
            "spin_dash",
            "SPIN DASH!",
            "#1D4ED8",
            "spin",
            "spin",
            &["cartoon", "character", "sonic", "spin dash", "turbo", "gaming", "viral", "trending"],
        ),
        (
            "hug-plush",
            "Fuzzy Hug Plushie",
            "Memes and Reactions",
            "hug_plush",
            "FREE HUGS!",
            "#1D4ED8",
            "elastic",
            "wiggle",
            &["cartoon", "character", "huggy", "huggy wuggy", "plush", "monster", "meme", "gaming", "viral", "trending"],
        ),
        (
            "comedy-duo",
            "Comedy Buddies Duo",
            "Trending",
            "comedy_duo",
            "BEST BUDDIES",
            "#E11D48",
            "pop",
            "bounce",
            &["cartoon", "character", "motu", "patlu", "motu patlu", "comedy", "duo", "funny", "viral", "trending"],
        ),
        (
            "samosa-hero",
            "Samosa Power Foodie",
            "Memes and Reactions",
            "samosa_hero",
            "SAMOSA TIME!",
            "#F97316",
            "pop",
            "heartbeat",
            &["cartoon", "character", "motu", "motu patlu", "samosa", "foodie", "comedy", "viral", "trending"],
        ),
        (
            "genius-buddy",
            "Genius Idea Buddy",
            "For You",
            "genius_buddy",
            "GREAT IDEA!",
            "#0EA5E9",
            "zoom-in",
            "float",
            &["cartoon", "character", "patlu", "motu patlu", "idea", "genius", "comedy", "viral", "trending"],
        ),
        (
            "chibi-ninja",
            "Chibi Cyber Ninja",
            "YouTube and Gaming",
            "chibi_ninja",
            "NINJA DASH!",
            "#EF4444",
            "slide-left",
            "bounce",
            &["anime", "cartoon", "character", "ninja", "chibi", "gaming", "dash", "viral", "trending"],
        ),
        (
            "kawaii-star",
            "Kawaii Star Idol",
            "For You",
            "kawaii_star",
            "STAR IDOL!",
            "#EC4899",
            "pop",
            "float",
            &["anime", "cartoon", "character", "kawaii", "idol", "cute", "viral", "trending"],
        ),
    ];

    for (slug, name, cat, arch, badge, accent, enter, lp, tags) in specs {
        let (w, h, svg) = build_character_svg(arch, badge, accent);
        let mut t: Vec<String> = tags.iter().map(|s| (*s).to_owned()).collect();
        t.push("animated".to_owned());
        out.push(StickerItem {
            id: format!("stk.char.{slug}"),
            name: (*name).to_owned(),
            category: (*cat).to_owned(),
            tags: t,
            animated: true,
            trending: true,
            default_enter: Some((*enter).to_owned()),
            default_loop: Some((*lp).to_owned()),
            default_exit: Some("fade".to_owned()),
            default_duration: 3.0,
            editable_text: Some((*badge).to_owned()),
            primary_color: (*accent).to_owned(),
            accent_color: "#FFFFFF".to_owned(),
            font_family: "Arial Black".to_owned(),
            optional_sfx: Some("pop".to_owned()),
            author: "Concat Studio".to_owned(),
            license: "CC0 / Concat Original Inspired".to_owned(),
            width: w,
            height: h,
            svg,
        });
    }
}
