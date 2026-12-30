// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Concat contributors

//! Smart AI Auto Stickers Analyzer:
//! Scans local transcript/caption cues, music beat timestamps, scene cuts, and
//! tracked object/face labels to propose timestamped sticker placements.
//! Never modifies the project automatically; users review, approve, reject,
//! or replace each suggestion in the editor UI.

use serde::{Deserialize, Serialize};

use crate::catalog;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SuggestionTrigger {
    SpokenKeyword,
    EmotionalReaction,
    SceneChange,
    MusicBeat,
    ProductMention,
    GamingHighlight,
    CallToAction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SuggestionStatus {
    Pending,
    Approved,
    Rejected,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptCue {
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineSignals {
    pub cues: Vec<TranscriptCue>,
    pub beat_times_sec: Vec<f64>,
    pub scene_cuts_sec: Vec<f64>,
    pub object_tags: Vec<(f64, String)>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StickerSuggestion {
    pub id: String,
    pub sticker_id: String,
    pub sticker_name: String,
    pub trigger: SuggestionTrigger,
    pub reason: String,
    pub start_sec: f64,
    pub duration_sec: f64,
    /// Suggested position fraction `(0.0..=1.0, 0.0..=1.0)`
    pub x: f32,
    pub y: f32,
    pub confidence: f32,
    pub status: SuggestionStatus,
}

struct Rule {
    keywords: &'static [&'static str],
    sticker_id: &'static str,
    trigger: SuggestionTrigger,
    reason_prefix: &'static str,
    x: f32,
    y: f32,
    duration_sec: f64,
}

const RULES: &[Rule] = &[
    Rule {
        keywords: &["subscribe", "sub to", "hit the sub", "channel"],
        sticker_id: "stk.viral.subscribe-btn",
        trigger: SuggestionTrigger::CallToAction,
        reason_prefix: "Spoken CTA detected",
        x: 0.5,
        y: 0.78,
        duration_sec: 2.2,
    },
    Rule {
        keywords: &["bell", "notification", "notify"],
        sticker_id: "stk.viral.bell-notify",
        trigger: SuggestionTrigger::CallToAction,
        reason_prefix: "Notification bell mention",
        x: 0.75,
        y: 0.22,
        duration_sec: 1.8,
    },
    Rule {
        keywords: &["like this", "smash like", "thumbs up", "leave a like"],
        sticker_id: "stk.viral.like-click",
        trigger: SuggestionTrigger::CallToAction,
        reason_prefix: "Like prompt detected",
        x: 0.26,
        y: 0.76,
        duration_sec: 1.8,
    },
    Rule {
        keywords: &["follow", "follow for more"],
        sticker_id: "stk.viral.follow-more",
        trigger: SuggestionTrigger::CallToAction,
        reason_prefix: "Follow callout",
        x: 0.5,
        y: 0.78,
        duration_sec: 2.0,
    },
    Rule {
        keywords: &["link in bio", "link below", "the link", "description"],
        sticker_id: "stk.viral.link-in-bio",
        trigger: SuggestionTrigger::ProductMention,
        reason_prefix: "Link CTA mentioned",
        x: 0.5,
        y: 0.74,
        duration_sec: 2.2,
    },
    Rule {
        keywords: &["comment", "let me know"],
        sticker_id: "stk.viral.comment-link",
        trigger: SuggestionTrigger::CallToAction,
        reason_prefix: "Comment engagement cue",
        x: 0.5,
        y: 0.76,
        duration_sec: 2.0,
    },
    Rule {
        keywords: &["website", "search", "google", "url", ".com", "app"],
        sticker_id: "stk.viral.animated-search",
        trigger: SuggestionTrigger::ProductMention,
        reason_prefix: "Website or app reference",
        x: 0.5,
        y: 0.26,
        duration_sec: 2.4,
    },
    Rule {
        keywords: &["save this", "bookmark"],
        sticker_id: "stk.viral.save-video",
        trigger: SuggestionTrigger::CallToAction,
        reason_prefix: "Save reminder mentioned",
        x: 0.78,
        y: 0.72,
        duration_sec: 2.0,
    },
    Rule {
        keywords: &["wait for it", "hold on", "watch till the end", "watch until the end"],
        sticker_id: "stk.viral.wait-for-it",
        trigger: SuggestionTrigger::SpokenKeyword,
        reason_prefix: "Retention hook phrase",
        x: 0.5,
        y: 0.24,
        duration_sec: 2.0,
    },
    Rule {
        keywords: &["mind blown", "insane", "crazy", "unbelievable", "omg", "what"],
        sticker_id: "stk.viral.mind-blown",
        trigger: SuggestionTrigger::EmotionalReaction,
        reason_prefix: "High-surprise reaction",
        x: 0.74,
        y: 0.28,
        duration_sec: 1.5,
    },
    Rule {
        keywords: &["funny", "haha", "lol", "hilarious", "laugh"],
        sticker_id: "stk.viral.laughing-emoji",
        trigger: SuggestionTrigger::EmotionalReaction,
        reason_prefix: "Humorous moment",
        x: 0.72,
        y: 0.28,
        duration_sec: 1.6,
    },
    Rule {
        keywords: &["dead", "bro", "bruh", "rip", "fail"],
        sticker_id: "stk.viral.skull-reaction",
        trigger: SuggestionTrigger::EmotionalReaction,
        reason_prefix: "Deadpan meme reaction",
        x: 0.72,
        y: 0.26,
        duration_sec: 1.5,
    },
    Rule {
        keywords: &["shocked", "no way", "wait what"],
        sticker_id: "stk.viral.shocked-emoji",
        trigger: SuggestionTrigger::EmotionalReaction,
        reason_prefix: "Shock expression cue",
        x: 0.28,
        y: 0.26,
        duration_sec: 1.5,
    },
    Rule {
        keywords: &["victory", "won", "clutch", "gg", "champion"],
        sticker_id: "stk.viral.gaming-victory",
        trigger: SuggestionTrigger::GamingHighlight,
        reason_prefix: "Victory gaming highlight",
        x: 0.5,
        y: 0.25,
        duration_sec: 2.0,
    },
    Rule {
        keywords: &["level up", "upgrade", "xp", "achievement", "unlocked"],
        sticker_id: "stk.viral.level-up",
        trigger: SuggestionTrigger::GamingHighlight,
        reason_prefix: "Level up / achievement",
        x: 0.5,
        y: 0.25,
        duration_sec: 2.0,
    },
    Rule {
        keywords: &["breaking", "news", "urgent", "announcement"],
        sticker_id: "stk.viral.breaking-news",
        trigger: SuggestionTrigger::SpokenKeyword,
        reason_prefix: "Announcement cue",
        x: 0.5,
        y: 0.2,
        duration_sec: 2.2,
    },
    Rule {
        keywords: &["money", "revenue", "profit", "dollar", "$", "cash"],
        sticker_id: "stk.viral.money-rain",
        trigger: SuggestionTrigger::ProductMention,
        reason_prefix: "Money / revenue topic",
        x: 0.5,
        y: 0.35,
        duration_sec: 1.8,
    },
];

/// Generates non-destructive sticker placement suggestions from project timeline signals.
pub fn analyze_suggestions(signals: &TimelineSignals) -> Vec<StickerSuggestion> {
    let mut out = Vec::new();
    let mut seq = 1u32;

    // 1. Transcript & caption cue keyword detection
    for cue in &signals.cues {
        let lower = cue.text.to_ascii_lowercase();
        for rule in RULES {
            if rule.keywords.iter().any(|k| lower.contains(k)) {
                let name = catalog::find(rule.sticker_id)
                    .map(|s| s.name.clone())
                    .unwrap_or_else(|| rule.sticker_id.to_owned());
                out.push(StickerSuggestion {
                    id: format!("sug-{seq:03}"),
                    sticker_id: rule.sticker_id.to_owned(),
                    sticker_name: name,
                    trigger: rule.trigger.clone(),
                    reason: format!("{}: \"{}\"", rule.reason_prefix, cue.text.trim()),
                    start_sec: cue.start_sec.max(0.0),
                    duration_sec: (cue.end_sec - cue.start_sec).clamp(1.2, rule.duration_sec),
                    x: rule.x,
                    y: rule.y,
                    confidence: 0.92,
                    status: SuggestionStatus::Pending,
                });
                seq += 1;
                break;
            }
        }
    }

    // 2. Object tags / face events
    for (t, tag) in &signals.object_tags {
        let lower = tag.to_ascii_lowercase();
        let (sid, reason) = if lower.contains("face") || lower.contains("head") {
            ("stk.viral.pointing-arrow", format!("Subject `{tag}` framed — highlight pointer"))
        } else if lower.contains("product") || lower.contains("phone") || lower.contains("laptop") {
            ("stk.viral.red-circle", format!("Product/device `{tag}` highlighted"))
        } else {
            ("stk.viral.question-marks", format!("Detected `{tag}` cue"))
        };
        if let Some(item) = catalog::find(sid) {
            out.push(StickerSuggestion {
                id: format!("sug-{seq:03}"),
                sticker_id: sid.to_owned(),
                sticker_name: item.name.clone(),
                trigger: SuggestionTrigger::ProductMention,
                reason,
                start_sec: t.max(0.0),
                duration_sec: 1.6,
                x: 0.5,
                y: 0.45,
                confidence: 0.78,
                status: SuggestionStatus::Pending,
            });
            seq += 1;
        }
    }

    // 3. Music beat drops (spaced >= 3.0s apart so timeline isn't flooded)
    let mut last_beat = -10.0f64;
    for &beat in &signals.beat_times_sec {
        if beat - last_beat >= 3.0 {
            last_beat = beat;
            out.push(StickerSuggestion {
                id: format!("sug-{seq:03}"),
                sticker_id: "stk.viral.explosion-fx".to_owned(),
                sticker_name: "Explosion Impact".to_owned(),
                trigger: SuggestionTrigger::MusicBeat,
                reason: format!("Strong audio beat at {beat:.2}s"),
                start_sec: (beat - 0.12).max(0.0),
                duration_sec: 1.0,
                x: 0.5,
                y: 0.5,
                confidence: 0.81,
                status: SuggestionStatus::Pending,
            });
            seq += 1;
        }
    }

    // 4. Scene cut energy pops (spaced >= 4.0s apart)
    let mut last_cut = -10.0f64;
    for &cut in &signals.scene_cuts_sec {
        if cut > 0.4 && cut - last_cut >= 4.0 {
            last_cut = cut;
            out.push(StickerSuggestion {
                id: format!("sug-{seq:03}"),
                sticker_id: "stk.viral.glitch-reaction".to_owned(),
                sticker_name: catalog::find("stk.viral.glitch-reaction")
                    .map(|s| s.name.clone())
                    .unwrap_or_else(|| "Glitch Reaction".to_owned()),
                trigger: SuggestionTrigger::SceneChange,
                reason: format!("Scene change transition at {cut:.2}s"),
                start_sec: cut,
                duration_sec: 1.1,
                x: 0.5,
                y: 0.35,
                confidence: 0.74,
                status: SuggestionStatus::Pending,
            });
            seq += 1;
        }
    }

    out.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analyzes_transcript_beats_and_cuts_cleanly() {
        let signals = TimelineSignals {
            cues: vec![
                TranscriptCue {
                    start_sec: 1.2,
                    end_sec: 3.1,
                    text: "Don't forget to subscribe and check the link in bio!".to_owned(),
                },
                TranscriptCue {
                    start_sec: 5.5,
                    end_sec: 7.0,
                    text: "Wait for it, that clutch victory was mind blown".to_owned(),
                },
            ],
            beat_times_sec: vec![4.0, 4.5, 8.2],
            scene_cuts_sec: vec![4.8],
            object_tags: vec![(9.0, "phone".to_owned())],
        };
        let suggestions = analyze_suggestions(&signals);
        assert!(suggestions.iter().any(|s| s.sticker_id == "stk.viral.subscribe-btn"));
        assert!(suggestions.iter().any(|s| s.sticker_id == "stk.viral.wait-for-it"));
        assert!(suggestions.iter().any(|s| s.trigger == SuggestionTrigger::MusicBeat));
        assert!(suggestions.iter().any(|s| s.trigger == SuggestionTrigger::SceneChange));
        assert!(suggestions.iter().all(|s| s.status == SuggestionStatus::Pending));
    }
}
