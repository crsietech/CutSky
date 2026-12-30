// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors
//! Edits from the menus and the tray.

use concat_doc::commands::{ItemPatch, MIN_LEN};
use concat_doc::model::{MediaOrigin, TimeMap};
use concat_footage::diarize;
use concat_footage::edits::window;
use concat_footage::multicam;
use concat_footage::people::People;
use concat_footage::reframe;
use concat_footage::shots::{Shots, SplitOptions, split_command};
use concat_footage::tracking;
use concat_host::face_filters::{self, FaceFilter};
use std::sync::atomic::AtomicBool;

use super::*;

#[path = "sticker_follow.rs"]
mod sticker_follow;

enum VideoPass {
    Follow(concat_host::object_tools::Follow),
    Face(FaceFilter, f32),
    Other(concat_host::object_tools::Tool),
}

/// Which side of the playhead Delete Left and Delete Right take away.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlayheadSide {
    /// Everything before it.
    Left,
    /// Everything after it.
    Right,
}



/// Monotonic counter so concurrent/rapid face filter renders never collide on filename.
static FACE_JOB_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Removes an existing `[S1] `–`[S9] ` diarization prefix before relabeling.
fn strip_speaker_prefix(text: &str) -> &str {
    let bytes = text.as_bytes();
    if bytes.len() >= 5
        && bytes[0] == b'['
        && bytes[1] == b'S'
        && bytes[2].is_ascii_digit()
        && bytes[3] == b']'
        && bytes[4] == b' '
    {
        &text[5..]
    } else {
        text
    }
}

/// Whether `at` is inside an item, at least the shortest clip from either
/// end: where a cut can be made.
fn cuts(item: &Item, at: Tick) -> bool {
    item.start + MIN_LEN < at && at + MIN_LEN < doc_view::end(item)
}

/// The cut Delete Left or Delete Right makes of each item `at` runs
/// through: a head trim up to it, or a tail trim back to it, closing the
/// lane behind with `ripple`. Later items first, so a ripple of one never
/// moves another still to be cut. `None` when `at` runs through none.
pub(super) fn delete_to_playhead(
    doc: &Doc,
    ids: &[ItemId],
    at: Tick,
    side: PlayheadSide,
    ripple: bool,
) -> Option<Command> {
    let mut cut: Vec<(ItemId, &Item)> = ids
        .iter()
        .filter_map(|id| Some((*id, doc_view::item(doc, *id)?)))
        .filter(|(_, item)| cuts(item, at))
        .collect();
    if cut.is_empty() {
        return None;
    }
    cut.sort_by_key(|(id, item)| std::cmp::Reverse((item.start, *id)));
    let commands: Vec<Command> = cut
        .into_iter()
        .map(|(id, item)| match side {
            PlayheadSide::Left => Command::TrimClip {
                item: id,
                edge: TrimEdge::Head,
                delta: at - item.start,
                ripple,
            },
            PlayheadSide::Right => Command::TrimClip {
                item: id,
                edge: TrimEdge::Tail,
                delta: at - doc_view::end(item),
                ripple,
            },
        })
        .collect();
    Some(match commands.len() {
        1 => commands.into_iter().next()?,
        _ => Command::Batch { commands },
    })
}

/// An effect as a copy holds it: its keys moved by `shift` onto the
/// copy's content time. It is given a new id by the edit it goes in, so
/// a tie to one of the source's masks cannot follow it and is let go.
pub(super) fn shifted_effect(effect: &model::Effect, shift: TickDur) -> model::Effect {
    let mut effect = effect.clone();
    effect.mask = None;
    for param in effect.params.values_mut() {
        for key in &mut param.keys {
            key.at += shift;
        }
    }
    effect
}

/// A mask as a copy holds it, its keys moved by `shift`.
pub(super) fn shifted_mask(mask: &model::Mask, shift: TickDur) -> model::Mask {
    let mut mask = mask.clone();
    let each = |number: &mut model::Animated<f64>| {
        for key in &mut number.keys {
            key.at += shift;
        }
    };
    for number in [
        &mut mask.x,
        &mut mask.y,
        &mut mask.scale,
        &mut mask.rotation,
        &mut mask.feather,
        &mut mask.expand,
        &mut mask.opacity,
    ] {
        each(number);
    }
    if let model::MaskSource::Shape {
        width,
        height,
        roundness,
        ..
    } = &mut mask.source
    {
        for number in [width, height, roundness] {
            each(number);
        }
    }
    mask
}

/// The edit that puts down the first piece of a copy of `source` on
/// `lane`, where nothing on it lies after: the whole of its file for a
/// cut, the title, figure, layer or transition for the rest. `None` for
/// what cannot be copied.
pub(super) fn lay_copy(doc: &Doc, source: &Item, lane: LaneId) -> Option<Command> {
    let start = doc_view::lane_end(doc, lane);
    Some(match &source.content {
        Content::Media(cut) => Command::AddClip {
            media: cut.media,
            lane,
            start,
            ripple: false,
        },
        Content::Title(title) => Command::AddTextClip {
            start,
            len: Some(source.len),
            lane: Some(lane),
            above: false,
            offset_y: Some(source.picture.offset_y.value),
            title: Some(title.clone()),
        },
        Content::Shape(style) => Command::AddShapeClip {
            start,
            len: Some(source.len),
            name: source.name.clone(),
            style: Some(style.clone()),
            lane: Some(lane),
            above: false,
        },
        Content::Layer | Content::SoundLayer => {
            let sound = matches!(source.content, Content::SoundLayer);
            let chain = if sound {
                &source.filters
            } else {
                &source.effects
            };
            Command::AddLayerClip {
                start,
                len: Some(source.len),
                package: doc_view::chain(chain).first()?.package.clone(),
                name: source.name.clone(),
                sound,
                lane: Some(lane),
            }
        }
        Content::Transition(effect) => Command::AddTransitionClip {
            start,
            len: Some(source.len),
            package: effect.package.clone(),
            name: source.name.clone(),
            lane: Some(lane),
        },
        Content::Nest(_) | Content::Unknown { .. } => return None,
    })
}

/// The edits, made in order as one batch, that make `laid` - just put
/// down by [`lay_copy`] with nothing after it on its lane - into a copy of
/// `source` on `lane` at `at`: its footage and its pace, its place, and
/// then everything else it has.
///
/// The footage is cut at the laid clip's own pace, the tail before the
/// head so the head never meets the shortest-clip limit; then the clip is
/// retimed, which works the length out from the footage; and then it is
/// moved, to the free start on the lane nearest `at`, so no other clip
/// moves or is cut. Every edit is plain, never magnetic. The keys follow
/// onto the copy's own content time.
pub(super) fn shape_copy(
    doc: &Doc,
    source: &Item,
    laid_id: ItemId,
    lane: LaneId,
    at: Tick,
) -> Vec<Command> {
    let Some(laid) = doc_view::item(doc, laid_id) else {
        return Vec::new();
    };
    let mut edits = Vec::new();
    let trim = |edge: TrimEdge, delta: TickDur| Command::TrimClip {
        item: laid_id,
        edge,
        delta,
        ripple: false,
    };
    // Where the copy's content time will start: what its window's offset
    // comes to once the head is cut.
    let mut offset = laid.offset;
    let still = doc_view::kind(doc, source) == Kind::Image;
    match (&source.content, still) {
        (Content::Media(_), false) => {
            if let (Some((from, span)), Some((laid_from, laid_span))) =
                (doc_view::covered(source), doc_view::covered(laid))
            {
                let off_the_tail = (from + span) - (laid_from + laid_span);
                if off_the_tail != TickDur::ZERO {
                    edits.push(trim(TrimEdge::Tail, off_the_tail));
                }
                let off_the_head = from - laid_from;
                if off_the_head != TickDur::ZERO {
                    edits.push(trim(TrimEdge::Head, off_the_head));
                    offset += off_the_head;
                }
            }
            match doc_view::time_map(source) {
                Some(TimeMap::Keyed { .. }) => {
                    if let Some(curve) = concat_doc::commands::speed_graph(source) {
                        edits.push(Command::SetClipSpeedCurve {
                            item: laid_id,
                            curve: Some(curve),
                            ripple: false,
                        });
                    }
                }
                Some(TimeMap::Linear { speed, .. }) if *speed != model::Speed::NORMAL => {
                    edits.push(Command::SetClipSpeed {
                        item: laid_id,
                        speed: *speed,
                        ripple: false,
                    });
                }
                _ => {}
            }
        }
        // A still has no footage to cut: it is held exactly as long.
        _ => {
            let longer = source.len.dur() - laid.len.dur();
            if longer != TickDur::ZERO {
                edits.push(trim(TrimEdge::Tail, longer));
            }
        }
    }
    let start = doc_view::nearest_free_start(doc, lane, at, source.len, &[laid_id]);
    edits.push(Command::MoveClips {
        moves: vec![ClipMove {
            item: laid_id,
            start,
            lane: Some(lane),
        }],
    });
    edits.extend(match_commands(source, laid_id, offset - source.offset));
    edits
}

/// The edits that take `copy` - a whole copy of `source` the document
/// made beside it - to `lane` at the free start nearest `at`, named as a
/// copy unless it is a title, whose name follows its words.
pub(super) fn move_copy(
    doc: &Doc,
    source: &Item,
    copy: ItemId,
    lane: LaneId,
    at: Tick,
) -> Vec<Command> {
    let start = doc_view::nearest_free_start(doc, lane, at, source.len, &[copy]);
    let mut edits = vec![Command::MoveClips {
        moves: vec![ClipMove {
            item: copy,
            start,
            lane: Some(lane),
        }],
    }];
    if doc_view::title(source).is_none() {
        edits.push(Command::UpdateClip {
            item: copy,
            patch: ItemPatch {
                name: Some(format!("{} copy", source.name)),
                ..ItemPatch::default()
            },
        });
    }
    edits
}

/// The edits that make `copy` like `source` in everything but its place
/// and its footage, its keys moved by `shift` onto its own content time.
/// The whole of it goes, not a list of fields: masks, cutouts,
/// stabilizing, voices, backgrounds and keys included. A title's name
/// follows its words; anything else says it is a copy. Two things stay
/// behind: the transition on the cut into the source, and a tie to what
/// its sound was detached from.
pub(super) fn match_commands(source: &Item, copy: ItemId, shift: TickDur) -> Vec<Command> {
    let picture = &source.picture;
    let mut edits = vec![Command::SetClipTransform {
        item: copy,
        offset_x: Some(picture.offset_x.value),
        offset_y: Some(picture.offset_y.value),
        rotation: Some(picture.rotation.value),
        scale: Some(picture.scale.value),
        stretch_x: Some(picture.stretch_x.value),
        stretch_y: Some(picture.stretch_y.value),
    }];
    let title = doc_view::title(source).cloned();
    let patch = ItemPatch {
        stream: match &source.content {
            Content::Media(cut) => Some(cut.stream),
            _ => None,
        },
        background: Some(picture.background.clone()),
        blend: Some(picture.blend.clone()),
        crop: Some(picture.crop),
        fade_in: Some(source.sound.fade_in),
        fade_out: Some(source.sound.fade_out),
        filters: Some(
            doc_view::chain(&source.filters)
                .into_iter()
                .map(|effect| shifted_effect(effect, shift))
                .collect(),
        ),
        effects: Some(
            doc_view::chain(&source.effects)
                .into_iter()
                .map(|effect| shifted_effect(effect, shift))
                .collect(),
        ),
        flip_h: Some(picture.flip_h),
        flip_v: Some(picture.flip_v),
        masks: Some(
            doc_view::masks(&source.masks)
                .into_iter()
                .map(|mask| shifted_mask(mask, shift))
                .collect(),
        ),
        motion: Some(picture.motion.clone()),
        muted: Some(source.sound.muted),
        name: title.is_none().then(|| format!("{} copy", source.name)),
        opacity: Some(picture.opacity.value),
        keep_pitch: Some(source.sound.keep_pitch),
        shape: doc_view::shape(source).cloned(),
        title,
        cut_in: Some(None),
        volume: Some(source.sound.volume.value),
        ..ItemPatch::default()
    };
    edits.push(Command::UpdateClip { item: copy, patch });
    if picture.cutout.is_some() {
        edits.push(Command::SetClipCutout {
            item: copy,
            cutout: picture.cutout.clone(),
        });
    }
    if picture.stabilize.is_some() {
        edits.push(Command::SetClipStabilize {
            item: copy,
            stabilize: picture.stabilize.clone(),
        });
    }
    if source.sound.voice.is_some() {
        edits.push(Command::SetClipVoice {
            item: copy,
            voice: source.sound.voice.clone(),
        });
    }
    for property in doc_view::KEY_PROPERTIES {
        for key in &doc_view::animated(source, property).keys {
            edits.push(Command::SetClipKey {
                item: copy,
                property,
                at: key.at + shift,
                value: key.value,
                ease: key.ease.clone(),
            });
        }
    }
    edits
}

impl Studio {
    // ── edits from menus and the tray ──

    /// Split at `at`: every selected clip the instant runs through, or every
    /// clip at all when nothing is selected.
    pub fn split_at(&mut self, at: f32, only_selected: bool) {
        let at = doc_view::tick(f64::from(at));
        let victims: Vec<ItemId> = doc_view::items(self.doc())
            .into_iter()
            .filter(|(id, item)| {
                cuts(item, at)
                    && (!only_selected
                        || self.selection.is_empty()
                        || self.selection.contains(&id.to_string()))
                    && !self.lane_locked(item.lane)
            })
            .map(|(id, _)| id)
            .collect();
        if !victims.is_empty() {
            self.apply(Command::SplitClips { items: victims, at });
        }
    }

    /// Delete Left / Delete Right, Q and W: the selected clips the
    /// playhead runs through lose everything before it, or everything
    /// after it, as one undo step. With nothing selected, the one clip
    /// under the playhead is cut; with several there and none chosen, a
    /// notice asks for one rather than guessing - a caption over the
    /// picture is as much "the clip" as the picture is. The lane closes
    /// behind the cut only on a magnetic timeline, as any trim's does.
    /// https://github.com/jub0t/Concat/issues/400
    pub fn delete_to_playhead(&mut self, side: PlayheadSide) {
        let at = doc_view::tick(f64::from(self.playhead));
        let under: Vec<String> = doc_view::items(self.doc())
            .into_iter()
            .filter(|(_, item)| cuts(item, at) && !self.lane_locked(item.lane))
            .map(|(id, _)| id.to_string())
            .collect();
        let targets: Vec<String> = if self.selection.is_empty() {
            if under.len() > 1 {
                self.notify(&t("studio.selectClipToCut"), true);
                return;
            }
            under
        } else {
            under
                .into_iter()
                .filter(|id| self.selection.contains(id))
                .collect()
        };
        self.delete_clips_to_playhead(&targets, side);
    }

    /// The cut itself, on these clips; see [`Self::delete_to_playhead`].
    /// A Delete Left ends with the playhead on the frame it was showing,
    /// which a magnetic cut has moved back to the clip's start.
    pub(super) fn delete_clips_to_playhead(&mut self, ids: &[String], side: PlayheadSide) {
        let at = doc_view::tick(f64::from(self.playhead));
        let ids: Vec<String> = ids
            .iter()
            .filter(|id| {
                self.clip(id)
                    .is_some_and(|clip| !self.lane_locked(clip.lane))
            })
            .cloned()
            .collect();
        let typed: Vec<ItemId> = ids.iter().filter_map(|id| doc_view::parse(id)).collect();
        let Some(command) = delete_to_playhead(self.doc(), &typed, at, side, self.prefs.magnetic())
        else {
            self.notify(&t("studio.parkPlayheadInsideClip"), true);
            return;
        };
        self.flush_commit();
        let command = doc_view::sweep_strays(&self.document, command, &typed);
        self.apply(command);
        if side == PlayheadSide::Left {
            let start = ids
                .iter()
                .filter_map(|id| self.clip(id))
                .map(|clip| clip.start)
                .min();
            if let Some(start) = start
                && start < at
            {
                self.seek(doc_view::secs(start) as f32);
            }
        }
    }

    /// Save Video Frame As: the frame under the playhead, drawn at the
    /// output's full size rather than the monitor's, written as a PNG
    /// where the person says - offered in the project's frames folder -
    /// and put in the bin, selected, so it can go straight onto a lane as
    /// a freeze frame. The dialog opens on the next turn of the loop, as
    /// every dialog reached from a right-click menu must.
    /// https://github.com/jub0t/Concat/issues/238
    pub fn save_frame_as(&mut self) {
        if self.playing {
            self.pause();
        }
        let Some((clips, settings)) = self.preview_clips() else {
            return;
        };
        let Some(project_dir) = self
            .session
            .as_ref()
            .map(|session| std::path::PathBuf::from(session.path()))
        else {
            return;
        };
        let (width, height) = self.output_size();
        let frame = doc_view::sequence(self.doc()).map(|sequence| sequence.frame.clone());
        let (color_space, canvas) =
            frame.map_or((concat_export::ColorSpace::Sdr, [0, 0, 0, 255]), |f| {
                (
                    concat_export::ColorSpace::of(&f.color),
                    [f.canvas.r, f.canvas.g, f.canvas.b, f.canvas.a],
                )
            });
        let spec = concat_host::preview::FrameSpec {
            time: f64::from(self.playhead),
            width,
            height,
            moving: false,
            proxy: false,
            color_space,
            canvas,
            nearest: false,
        };
        let monitor = self.host.monitor.clone();
        let out_dir = project_dir.join("frames");
        let suggested = format!(
            "frame-{}.png",
            frames_timecode(self.playhead, self.frame_rate()).replace(':', ".")
        );
        let title = t("lib.saveFrame");
        let family = t("lib.pngImage");
        // With the studio unborrowed too; see `host::after_dialog`.
        crate::host::after_dialog(
            move || {
                let chosen = crate::platform::save_file(
                    &title,
                    &out_dir,
                    &suggested,
                    (family.as_str(), &["png"]),
                )?;
                Some(
                    if chosen
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
                    {
                        chosen
                    } else {
                        chosen.with_extension("png")
                    },
                )
            },
            move |studio, _, _, file| {
                let written = file.to_string_lossy().into_owned();
                studio.notify(&t("studio.savingFrame"), false);
                spawn_in_project(
                    move || -> Result<concat_host::media::MediaSummary, String> {
                        let pixels = monitor.frame(clips, &settings, spec)?;
                        let image = image::RgbaImage::from_raw(width, height, pixels)
                            .ok_or_else(|| "the frame came back the wrong size".to_owned())?;
                        if let Some(parent) = file.parent() {
                            std::fs::create_dir_all(parent).map_err(|error| {
                                format!("could not create {}: {error}", parent.display())
                            })?;
                        }
                        image.save(&file).map_err(|error| error.to_string())?;
                        concat_host::media::probe(&file.to_string_lossy())
                    },
                    move |studio, _, _, result| match result {
                        Ok(summary) => {
                            let media = summary.to_new_media();
                            let path = media.path.clone();
                            let minted = studio
                                .apply(Command::AddMedia { media })
                                .and_then(|id| id.typed::<MediaId>())
                                .or_else(|| studio.media_at_path(&path))
                                .map(|id| id.to_string());
                            studio.media.filter = MediaFilter::All;
                            studio.media.selected.clear();
                            if let Some(id) = minted {
                                studio.media.selected.insert(id);
                            }
                            studio.media_jump += 1;
                            studio.notify(&tf("studio.frameSaved", &[&written]), false);
                        }
                        Err(error) => {
                            log::warn!(
                                "export: saving the frame failed: {error}; it is not in the bin"
                            );
                            studio.notify(&tf("studio.couldNotSaveFrame", &[&error]), true);
                        }
                    },
                );
            },
        );
    }

    /// The file of the bin at a path, if the bin has it.
    pub(super) fn media_at_path(&self, path: &str) -> Option<MediaId> {
        doc_view::bin(self.doc())
            .find(|(_, media)| media.path == path)
            .map(|(id, _)| id)
    }

    /// The volume line on clip `id` dragged to `gain`: written the way the
    /// inspector's knob writes it - the constant, or a key at the playhead
    /// once the volume rides - and committed as the knob's moves are, one
    /// undo step a drag. The clip need not be selected.
    pub fn clip_volume(&mut self, id: &str, gain: f32) {
        let Some(clip) = self.clip(id) else {
            return;
        };
        if self.lane_locked(clip.lane) {
            return;
        }
        let at = doc_view::content_at(clip, doc_view::tick(f64::from(self.playhead)));
        // An edit still waiting to land on other clips - words typed into a
        // title a moment ago - lands first; otherwise this drag took over
        // its echo and its targets, and the words went with them (audit
        // 2026-10-04, #9). The drag's own moves share one commit.
        if self.commit_pending && self.commit_targets != [id] {
            self.flush_commit();
        }
        self.commit_targets = vec![id.to_owned()];
        self.begin_echo();
        self.echo_edit(id, |clip| {
            doc_view::write_at(
                doc_view::animated_mut(clip, KeyProperty::Volume),
                f64::from(gain).clamp(0.0, 2.0),
                at,
            );
        });
        self.clip_commit();
    }

    /// A fade knob on clip `id` dragged: its fade in, or with `out` its fade
    /// out, to `seconds`, up to half the clip as the inspector's knob holds
    /// it. Committed as the volume line's drag is, one undo step a drag.
    pub fn clip_fade(&mut self, id: &str, out: bool, seconds: f32) {
        let Some(clip) = self.clip(id) else {
            return;
        };
        if self.lane_locked(clip.lane) {
            return;
        }
        if self.commit_pending && self.commit_targets != [id] {
            self.flush_commit();
        }
        self.commit_targets = vec![id.to_owned()];
        self.begin_echo();
        self.echo_edit(id, |clip| {
            let half = TickDur::new(clip.len.get() / 2);
            let fade = doc_view::dur(f64::from(seconds)).clamp(TickDur::ZERO, half);
            if out {
                clip.sound.fade_out = fade;
            } else {
                clip.sound.fade_in = fade;
            }
        });
        self.clip_commit();
    }

    /// The split tool pressed clip `id` at `seconds`: one cut, on the
    /// frame nearest the press, unless it is within a frame of either end
    /// or the lane is locked.
    /// https://github.com/jub0t/Concat/issues/241
    pub fn split_clip_at(&mut self, id: &str, seconds: f32) {
        let (Some(item), Some(clip)) = (doc_view::parse::<ItemId>(id), self.clip(id)) else {
            return;
        };
        if self.lane_locked(clip.lane) {
            return;
        }
        let pressed = doc_view::tick(f64::from(seconds));
        let at = doc_view::sequence(self.doc())
            .and_then(|sequence| sequence.frame.rate.snap(pressed, concat_doc::Snap::Nearest))
            .unwrap_or(pressed);
        if !cuts(clip, at) {
            return;
        }
        self.flush_commit();
        self.apply(Command::SplitClips {
            items: vec![item],
            at,
        });
    }

    /// Delete: the selection goes, and the hole stays unless the timeline
    /// is magnetic.
    pub fn delete_selected(&mut self) {
        // A selected transition goes on its own, leaving a plain cut.
        if self.selected_transition().is_some() {
            self.remove_transition();
            return;
        }
        let magnetic = self.prefs.magnetic();
        self.remove_selected(magnetic);
    }

    /// Ripple delete (⇧⌫): the selection goes and each lane closes behind
    /// it, so a rough cut needs no dragging-left after every deletion.
    /// https://github.com/jub0t/Concat/issues/106
    pub fn ripple_delete_selected(&mut self) {
        if self.selected_transition().is_some() {
            self.remove_transition();
            return;
        }
        self.remove_selected(true);
    }

    pub(super) fn remove_selected(&mut self, ripple: bool) {
        let doomed: Vec<ItemId> = self
            .selection
            .iter()
            .filter(|id| {
                self.clip(id)
                    .is_some_and(|clip| !self.lane_locked(clip.lane))
            })
            .filter_map(|id| doc_view::parse(id))
            .collect();
        if !doomed.is_empty() {
            self.apply(Command::RemoveClips {
                items: doomed,
                ripple,
            });
        }
        self.selection.clear();
    }

    /// A freeze frame at the playhead on a picture clip.
    ///
    /// Video extracts a lossless PNG still into the project cache; images reuse
    /// their media. The engine command splits the clip, inserts the hold, and
    /// ripples the rest of the lane.
    pub fn freeze_at_playhead(&mut self) {
        let at = doc_view::tick(f64::from(self.playhead));
        let target = self
            .menu_target
            .clone()
            .or_else(|| self.sole_selection())
            .filter(|id| {
                self.clip(id).is_some_and(|clip| {
                    matches!(self.kind(clip), Kind::Video | Kind::Image) && cuts(clip, at)
                })
            });
        // Nothing to freeze says what would be: a picture clip under the
        // playhead. One that is there on a locked track says that instead,
        // since moving the playhead would not help.
        if let Some(clip) = target.as_deref().and_then(|id| self.clip(id))
            && self.lane_locked(clip.lane)
        {
            self.notify(&t("studio.freezeTrackLocked"), true);
            return;
        }
        let Some((id, clip)) = target.and_then(|id| {
            let clip = self.clip(&id)?.clone();
            Some((doc_view::parse::<ItemId>(&id)?, clip))
        }) else {
            self.notify(&t("studio.parkPlayheadToFreeze"), true);
            return;
        };

        let still = if self.kind(&clip) == Kind::Video {
            let (Some(media), Some(session)) = (
                doc_view::media_of(self.doc(), &clip).cloned(),
                self.session.as_ref(),
            ) else {
                return;
            };
            let source_time = doc_view::source_second(&clip, doc_view::secs(at));
            let range = media.range.as_ref().and_then(concat_export::engine_range);
            match media::freeze_still(
                session.path(),
                &media.path,
                &id.to_string(),
                source_time,
                range,
            ) {
                Ok(still) => Some(still),
                Err(error) => {
                    self.notify(&error, true);
                    return;
                }
            }
        } else {
            None
        };

        let created = self.apply_making(Command::FreezeFrame {
            item: id,
            at,
            len: Some(doc_view::len(1.0)),
            still,
        });
        if let Some(id) = created {
            self.selection = vec![id];
        }
    }

    /// CapCut-style automatic scene splitting: detects hard cuts, fades, and
    /// dissolves inside the clip's shown source window on a background thread
    /// and applies every frame-snapped split as one undoable step.
    pub fn auto_split_clip(&mut self, id: &str) {
        let Some(item_id) = doc_view::parse::<ItemId>(id) else {
            return;
        };
        let Some(clip) = self.clip(id).cloned() else {
            return;
        };
        if self.lane_locked(clip.lane) {
            self.notify(&t("studio.autoSplitTrackLocked"), true);
            return;
        }
        if self.kind(&clip) != Kind::Video {
            self.notify(&t("studio.autoSplitVideoOnly"), true);
            return;
        }
        let Some(media) = doc_view::media_of(self.doc(), &clip).cloned() else {
            return;
        };
        let Some(span) = window(&clip) else {
            return;
        };
        let dirs = self.host.dirs.clone();
        let path = std::path::PathBuf::from(media.path);
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        self.notify(&t("studio.autoSplitRunning"), false);
        let (task, mut report) = self.activity.begin("Auto split");
        crate::host::spawn_long_in_project(
            move || {
                let cancel = AtomicBool::new(false);
                Shots::within(&dirs, &path, span, threads, &cancel, &mut report)
            },
            move |studio, _, _, result| {
                studio.activity.finish(task, &result);
                match result {
                    Ok(shots) => {
                        let Some(cmd) =
                            split_command(studio.doc(), item_id, &shots, SplitOptions::default())
                        else {
                            studio.notify(&t("studio.autoSplitNone"), false);
                            return;
                        };
                        let cuts = match &cmd {
                            Command::Batch { commands } => commands.len(),
                            _ => 1,
                        };
                        let _asked = Asked::by("auto split");
                        if studio.apply_ok(cmd) {
                            studio.notify(&tf("studio.autoSplitDone", &[&cuts]), false);
                        }
                    }
                    Err(concat_core::Halt::Cancelled) => {}
                    Err(concat_core::Halt::Failed(error)) => {
                        studio.notify(&error, true);
                    }
                }
            },
        );
    }

    /// Auto audio ducking: lowers `id`'s volume to ~25% (-12 dB) with smooth
    /// attack/hold/release keyframes whenever any other audible clip overlaps.
    pub fn auto_duck_clip(&mut self, id: &str) {
        let Some(target) = self.clip(id).cloned() else {
            return;
        };
        if self.lane_locked(target.lane) {
            self.notify(&t("studio.autoDuckTrackLocked"), true);
            return;
        }
        let target_start = target.start.get();
        let target_end = target.end().unwrap_or(target.start).get();
        let mut ranges: Vec<(i64, i64)> = doc_view::items(self.doc())
            .into_iter()
            .filter(|(other_id, other)| {
                other_id.to_string() != id
                    && other.lane != target.lane
                    && self.clip_has_sound(other)
            })
            .filter_map(|(_, other)| {
                let s = other.start.get().max(target_start);
                let e = other.end().unwrap_or(other.start).get().min(target_end);
                (e > s).then_some((s, e))
            })
            .collect();
        if ranges.is_empty() {
            self.notify(&t("studio.autoDuckNoDialogue"), false);
            return;
        }
        ranges.sort_unstable();
        let merge_gap = doc_view::dur(0.45).get();
        let mut merged: Vec<(i64, i64)> = Vec::new();
        for (s, e) in ranges {
            if let Some(last) = merged.last_mut()
                && s <= last.1 + merge_gap
            {
                last.1 = last.1.max(e);
            } else {
                merged.push((s, e));
            }
        }
        let attack = doc_view::dur(0.15).get();
        let release = doc_view::dur(0.45).get();
        let duck_level = 0.25_f64;
        let base_level = doc_view::value_at(&target.sound.volume, Tick::ZERO).clamp(0.05, 2.0);
        let duck_count = merged.len();
        self.flush_commit();
        self.commit_targets = vec![id.to_owned()];
        self.begin_echo();
        self.echo_edit(id, |clip| {
            let mut points = vec![(
                doc_view::content_at(clip, Tick::new(target_start)),
                base_level,
            )];
            for (s, e) in &merged {
                let pre = (*s - attack).max(target_start);
                let post = (*e + release).min(target_end);
                points.push((doc_view::content_at(clip, Tick::new(pre)), base_level));
                points.push((doc_view::content_at(clip, Tick::new(*s)), duck_level));
                points.push((doc_view::content_at(clip, Tick::new(*e)), duck_level));
                points.push((doc_view::content_at(clip, Tick::new(post)), base_level));
            }
            let ride = doc_view::animated_mut(clip, KeyProperty::Volume);
            for (at, level) in points {
                doc_view::write_at(ride, level, at);
            }
        });
        self.clip_commit();
        self.notify(&tf("studio.autoDuckDone", &[&duck_count]), false);
    }

    /// One-click Long-to-Shorts workflow: switches the sequence to vertical
    /// 9:16 (1080×1920), selects the trending `Creator Bounce` caption style,
    /// and runs auto-reframe on the clip so the subject stays centered.
    pub fn make_short_from_clip(&mut self, id: &str) {
        let Some((seq_id, seq)) = self.doc().sequences.rows().iter().next() else {
            return;
        };
        let mut frame = seq.frame.clone();
        frame.width = std::num::NonZeroU32::new(1080).unwrap_or(frame.width);
        frame.height = std::num::NonZeroU32::new(1920).unwrap_or(frame.height);
        let _ = self.apply(Command::SetTimelineVideo {
            sequence: seq_id,
            frame,
        });
        self.prefs.caption_look = Some("concat.creator-bounce".to_owned());
        self.prefs.save(&self.host.dirs);
        self.auto_reframe_clip(id);
        self.notify(&t("studio.makeShortStarted"), false);
    }

    /// Switches the active sequence canvas to a social export preset
    /// (e.g. 1920×1080, 1080×1920, 1080×1080, 1080×1350).
    pub fn set_social_frame(&mut self, width: u32, height: u32) {
        let Some((seq_id, seq)) = self.doc().sequences.rows().iter().next() else {
            return;
        };
        let mut frame = seq.frame.clone();
        frame.width = std::num::NonZeroU32::new(width).unwrap_or(frame.width);
        frame.height = std::num::NonZeroU32::new(height).unwrap_or(frame.height);
        if self.apply_ok(Command::SetTimelineVideo {
            sequence: seq_id,
            frame,
        }) {
            self.notify(&tf("studio.framePresetApplied", &[&width, &height]), false);
        }
    }

    /// Tracks cumulative camera motion (pan, zoom, rotation) across a video
    /// clip and writes undoable transform keyframes.
    pub fn track_clip_camera(&mut self, id: &str) {
        self.run_clip_tracker(id);
    }

    /// Follow the center when invoked from the context menu.
    pub fn track_clip_point(&mut self, id: &str) {
        self.follow_point(id,0.5,0.5);
    }

    pub fn follow_point(&mut self,id:&str,x:f32,y:f32) {
        self.process_video(id,VideoPass::Follow(concat_host::object_tools::Follow::Point(x,y)));
    }

    /// Follows the largest detected face (BlazeFace) with damped pan + zoom.
    pub fn face_follow_clip(&mut self, id: &str) {
        self.process_video(id,VideoPass::Follow(concat_host::object_tools::Follow::Face));
    }

    /// CapCut-style Eye-Tracking Camera: locks smoothly onto the tracked eye
    /// midpoint at upper-third framing (`y = 0.38`) with damped pan + zoom.
    pub fn eye_follow_clip(&mut self, id: &str) {
        self.process_video(id,VideoPass::Follow(concat_host::object_tools::Follow::Eyes));
    }

    fn run_clip_tracker(&mut self, id: &str) {
        let Some(item_id) = doc_view::parse::<ItemId>(id) else {
            return;
        };
        let Some(clip) = self.clip(id).cloned() else {
            return;
        };
        if self.lane_locked(clip.lane) {
            self.notify(&t("studio.trackLocked"), true);
            return;
        }
        if self.kind(&clip) != Kind::Video {
            self.notify(&t("studio.trackVideoOnly"), true);
            return;
        }
        let Some(media) = doc_view::media_of(self.doc(), &clip).cloned() else {
            return;
        };
        let Some((src_start, src_end)) = window(&clip) else {
            return;
        };
        let Some(session)=self.session.as_ref() else {return;};
        let path = std::path::Path::new(session.path()).join(&media.path);
        let job_id=id.to_owned();
        self.notify(&t("studio.trackCameraRunning"), false);
        let (task, mut report) = self.activity.begin("Camera tracking");
        crate::host::spawn_long_in_project(
            move || tracking::track_camera(&path,src_start,src_end,&AtomicBool::new(false),&mut report),
            move |studio, _, _, result| {
                studio.activity.finish(task, &result);
                match result {
                    Ok(keys) => {
                        if studio.clip(&job_id)!=Some(&clip) || studio.lane_locked(clip.lane) {
                            studio.activity.failed();
                            studio.notify("Clip changed during tracking. Try again.",true);
                            return;
                        }
                        if !keys.iter().any(|k| k.offset_x.abs()>0.001 || k.offset_y.abs()>0.001 ||
                            (k.scale-1.0).abs()>0.001 || k.rotation_deg.abs()>0.05) {
                            studio.notify(&t("studio.trackNoMotion"),false);
                            return;
                        }
                        let Some(cmd) =
                            tracking::command(studio.doc(), item_id, &keys, true, true)
                        else {
                            studio.notify(&t("studio.trackNoMotion"), false);
                            return;
                        };
                        let count = keys.len();
                        let _asked = Asked::by("motion tracking");
                        if studio.apply_ok(cmd) {
                            studio.request_preview();
                            studio.notify(&tf("studio.trackDone", &[&count]), false);
                        }
                    }
                    Err(concat_core::Halt::Cancelled) => {}
                    Err(concat_core::Halt::Failed(error)) => studio.notify(&error, true),
                }
            },
        );
    }

    /// Renders a BlazeFace-powered face filter onto a processed MP4 copy and
    /// swaps the clip to show it (single undoable step).
    pub fn apply_face_filter(&mut self, id: &str, filter: FaceFilter) {
        self.apply_face_filter_strength(id, filter, 1.0);
    }

    /// Renders a BlazeFace-powered face filter at `strength` (`0.1..=1.5`).
    pub fn apply_face_filter_strength(&mut self, id: &str, filter: FaceFilter, strength: f32) {
        self.process_video(id, VideoPass::Face(filter, strength))
    }

    pub fn object_source(&self, id: &str) -> Option<(String, std::path::PathBuf, f64)> {
        let clip = self.clip(id)?;
        let media = doc_view::media_of(self.doc(), clip)?;
        let (start, end) = window(clip)?;
        let path = std::path::Path::new(self.session.as_ref()?.path()).join(&media.path);
        Some((
            format!("{id}:{start}:{end}:{}:{:?}", path.display(),clip.picture.crop),
            path,
            start,
        ))
    }

    pub fn auto_cut_silence(&mut self, id: &str) {
        use concat_footage::edits::{Cuts,plan};
        self.flush_commit();
        let Some(clip) = self.clip(id).cloned() else { return; };
        if self.lane_locked(clip.lane) || !doc_view::has_sound(self.doc(), &clip) { return; }
        let Some(item) = doc_view::parse::<ItemId>(id) else {return;};
        let Some((_,path,from))=self.object_source(id) else {return;};
        let Some((_,to))=window(&clip) else {return;};
        let revision=self.revision;
        let (task,mut report)=self.activity.begin("Auto cut silence");
        crate::host::spawn_long_in_project(
            move || concat_footage::pauses::quiet_sections(&path,from,to,&mut report),
            move |studio,_,_,result| {
                studio.activity.end(task,if result.is_ok(){1}else{2});
                let source=match result {
                    Ok(source)=>source,
                    Err(error)=>{studio.notify(&error,true);return;}
                };
                studio.flush_commit();
                if studio.revision!=revision || studio.lane_locked(clip.lane) {
                    studio.notify("Timeline changed. Run Auto cut silence again.",true);
                    return;
                }
                let edit=plan(studio.committed(), &[Cuts{clip:item,source}]);
                let saved=doc_view::dur_secs(edit.saved());
                let count=edit.spans.len();
                if saved+0.08 >= doc_view::len_s(&clip) || count==0 {
                    studio.notify("No safe silence cuts found. Clip unchanged.",false);
                    return;
                }
                if let Some(command)=edit.command() {
                    studio.pause();
                    if studio.apply_ok(command) {
                        studio.request_preview();
                        studio.notify(&format!("Removed {count} pauses ({saved:.2} s). Ctrl+Z restores them."),false);
                    }
                }
            }
        );
    }

    pub fn auto_exposure(&mut self, id: &str) {
        self.flush_commit();
        let Some(item_id) = doc_view::parse::<ItemId>(id) else {
            return;
        };
        let Some((key, path, start)) = self.object_source(id) else {
            self.notify("Select a video clip to adjust brightness.", true);
            return;
        };
        let id = id.to_owned();
        let revision = self.revision;
        let (task, _) = self.activity.begin("Auto brightness");
        crate::host::spawn_long_in_project(
            move || concat_host::object_tools::preview(&path, start).map(|frame| {
                concat_host::object_tools::exposure_stops(&frame)
            }),
            move |studio, _, _, result| {
                studio.activity.end(task, if result.is_ok() { 1 } else { 2 });
                if studio.revision != revision
                    || studio.clip(&id).is_none()
                    || studio.object_source(&id).map(|s| s.0).as_ref() != Some(&key)
                {
                    return;
                }
                match result {
                    Ok(stops) => {
                        let Some(clip) = studio.clip(&id).cloned() else {
                            return;
                        };
                        if studio.lane_locked(clip.lane) {
                            return;
                        }
                        let mut chain: Vec<Effect> = doc_view::chain_owned(&clip.effects);
                        let pos = chain
                            .iter()
                            .position(|link| link.package == "concat.adjust");
                        let index = match pos {
                            Some(index) => index,
                            None => {
                                chain.insert(0, doc_view::new_effect("concat.adjust"));
                                0
                            }
                        };
                        doc_view::set_param(&mut chain[index], "exposure", f64::from(stops));
                        let _asked = Asked::by("auto brightness");
                        if studio.apply_ok(Command::UpdateClip {
                            item: item_id,
                            patch: ItemPatch {
                                effects: Some(chain),
                                ..ItemPatch::default()
                            },
                        }) {
                            studio.request_preview();
                            studio.notify(&format!("Exposure adjusted to {stops:+.2} stops."), false);
                        }
                    }
                    Err(error) => studio.notify(&error, true),
                }
            },
        );
    }

    pub fn object_preview(&mut self, id: &str) {
        use slint::ComponentHandle;
        let Some((key, path, start)) = self.object_source(id) else {
            return;
        };
        let id = id.to_owned();
        let crop=self.clip(&id).and_then(|clip|clip.picture.crop);
        let (task, _) = self.activity.begin("Load first frame");
        crate::host::spawn_long_in_project(
            move || concat_host::object_tools::cropped_preview(&path, start,crop),
            move |studio, app, _, result| {
                studio
                    .activity
                    .end(task, if result.is_ok() { 1 } else { 2 });
                if studio.selection.first() != Some(&id)
                    || studio.object_source(&id).map(|s| s.0).as_ref() != Some(&key)
                {
                    return;
                }
                match result {
                    Ok(frame) => {
                        let g = app.global::<crate::ui::BeautyStudio>();
                        g.set_show_mask(false);
                        g.set_mark_version(g.get_mark_version().wrapping_add(1));
                        g.set_first_frame(crate::host::image_of(&frame));
                        g.set_aspect(frame.width() as f32 / frame.height() as f32);
                        g.set_marks(Default::default());
                        g.set_source_key(key.into());
                    }
                    Err(e) => studio.notify(&e, true),
                }
            },
        );
    }

    pub fn check_objects(&mut self,id:&str,points:Vec<(f32,f32)>,erase:Vec<(f32,f32)>,version:i32){
        use slint::ComponentHandle;
        let Some((key,path,start))=self.object_source(id) else{return;};
        let crop=self.clip(id).and_then(|clip|clip.picture.crop);
        let (task,_)=self.activity.begin("Check selection");
        crate::host::spawn_long_in_project(
            move || concat_host::object_tools::selection_preview(&path,start,&points,&erase,crop),
            move |studio,app,_,result|{
                studio.activity.finish(task,&result);
                let g=app.global::<crate::ui::BeautyStudio>();
                if g.get_source_key().as_str()!=key || g.get_mark_version()!=version{return;}
                match result{
                    Ok(frame)=>{g.set_mask_preview(crate::host::image_of(&frame));g.set_show_mask(true);}
                    Err(concat_core::Halt::Failed(e))=>studio.notify(&e,true),
                    _=>{}
                }
            }
        );
    }

    pub fn apply_tool(&mut self, id: &str, tool: concat_host::object_tools::Tool) {
        self.process_video(id, VideoPass::Other(tool))
    }

    fn process_video(&mut self, id: &str, pass: VideoPass) {
        use concat_host::object_tools::Tool;
        use concat_host::object_tools::Follow;
        self.flush_commit();
        let label = match &pass {
            VideoPass::Follow(Follow::Face) => "tracked-face",
            VideoPass::Follow(Follow::Eyes) => "tracked-eyes",
            VideoPass::Follow(Follow::Point(..)) => "tracked-point",
            VideoPass::Face(filter, _) => filter.slug(),
            VideoPass::Other(Tool::Exposure) => "auto-brightness",
            VideoPass::Other(Tool::Subjects { cut: true, .. } | Tool::Smart { cut: true, .. } | Tool::Backdrop{..}) => "tracked-cutout",
            VideoPass::Other(_) => "tracked-spotlight",
        };

        let ext = if label == "tracked-cutout" {
            "mov"
        } else {
            "mp4"
        };
        if self.face_jobs.contains(id) {
            self.notify(&t("studio.faceFilterBusy"), true);
            return;
        }
        let Some(item_id) = doc_view::parse::<ItemId>(id) else {
            return;
        };
        let Some(clip) = self.clip(id).cloned() else {
            return;
        };
        if self.lane_locked(clip.lane) {
            self.notify(&t("studio.trackLocked"), true);
            return;
        }
        if self.kind(&clip) != Kind::Video {
            self.notify(&t("studio.trackVideoOnly"), true);
            return;
        }
        let Some(media) = doc_view::media_of(self.doc(), &clip).cloned() else {
            return;
        };
        let Some((src_start, src_end)) = window(&clip) else {
            return;
        };
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let duration = (src_end - src_start).max(0.1);
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&media.path, &mut hasher);
        std::hash::Hash::hash(&label, &mut hasher);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let seq = FACE_JOB_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let target = std::path::PathBuf::from(session.path())
            .join("cache")
            .join(format!(
                "{}-{:016x}-{stamp}-{seq}.{ext}",
                label,
                std::hash::Hasher::finish(&hasher)
            ));
        let path = std::path::Path::new(session.path()).join(&media.path);
        let name = media.name.clone();
        let job_key = id.to_owned();
        self.face_jobs.insert(job_key.clone());
        let crop=clip.picture.crop;
        self.notify(&format!("Processing {label}..."), false);
        let (task, mut report) = self.activity.begin(match &pass {
            VideoPass::Follow(_) => "Follow subject",
            VideoPass::Face(filter, _) => match filter {
                FaceFilter::Beauty => "Beauty",
                FaceFilter::Smooth => "Smooth skin",
                FaceFilter::Whiten => "Whiten",
                FaceFilter::Eyes => "Brighten eyes",
                FaceFilter::Blur => "Face blur",
                FaceFilter::Spotlight => "Face spotlight",
                FaceFilter::EyeContact => "Eye contact",
            },
            VideoPass::Other(Tool::Exposure) => "Auto brightness",
            VideoPass::Other(Tool::Subjects { cut: true, .. } | Tool::Smart { cut: true, .. } | Tool::Backdrop{..}) => "Track & remove BG",
            VideoPass::Other(_) => "Track & spotlight",
        });
        crate::host::spawn_long_in_project(
            move || {
                let cancel = AtomicBool::new(false);
                (
                    job_key,
                    match pass {
                        VideoPass::Other(tool) => concat_host::object_tools::render_cropped(
                            &path,
                            src_start,
                            duration,
                            &target,
                            tool,
                            crop,
                            &mut report,
                        ),
                        VideoPass::Follow(kind) => concat_host::object_tools::render_follow(
                            &path,src_start,duration,&target,kind,crop,&cancel,&mut report),
                        VideoPass::Face(filter, strength) => face_filters::render_filter_cropped(
                            &path,
                            src_start,
                            duration,
                            filter,
                            strength,
                            &target,
                            &cancel,
                            &mut report,
                            crop,
                        ),
                    },
                )
            },
            move |studio, _, _, (job_key, result)| {
                studio.face_jobs.remove(&job_key);
                studio.activity.finish(task, &result);
                match result {
                    Ok(out_path) => {
                        let summary = match concat_host::media::probe(&out_path.to_string_lossy()) {
                            Ok(s) => s,
                            Err(e) => {
                                studio.activity.failed();
                                studio.notify(&e, true);
                                return;
                            }
                        };
                        let mut file = summary.to_new_media();
                        file.name = format!("{name} ({})", label);
                        file.origin = Some(MediaOrigin::Processed);
                        let _asked = Asked::by("face filter");
                        if studio.clip(&job_key) != Some(&clip) || studio.lane_locked(clip.lane) {
                            studio.activity.failed();
                            studio.notify(&t("studio.faceFilterApplyFailed"), true);
                            return;
                        }
                        let replace=Command::ReplaceClipMedia {
                            item: item_id,
                            file,
                            enhanced: false,
                            copy_start: TickDur::ZERO,
                            source_start: Some(Tick::ZERO),
                        };
                        let command=if label=="tracked-cutout" && clip.picture.cutout.is_some(){
                            Command::Batch{commands:vec![Command::SetClipCutout{item:item_id,cutout:None},replace]}
                        }else{replace};
                        if studio.apply_ok(command) {
                            studio.host.monitor.forget_plan();
                            studio.request_preview();
                            if label == "eye-contact" {
                                studio.notify("Eye contact applied. Play the clip to review. Ctrl+Z restores the original.",false);
                            } else {
                                studio.notify(&format!("Applied {label}. Ctrl+Z restores the original."), false);
                            }
                        } else {
                            studio.activity.failed();
                            studio.notify(&t("studio.faceFilterApplyFailed"), true);
                        }
                    }
                    Err(concat_core::Halt::Cancelled) => {}
                    Err(concat_core::Halt::Failed(error)) => studio.notify(&error, true),
                }
            },
        );
    }

    /// Renders all CapCut-style Skin sliders + Eye contact toggle onto a
    /// processed MP4 copy in a single pass and replaces the clip (one undo).
    pub fn apply_beauty_studio(
        &mut self,
        id: &str,
        retouch: face_filters::SkinRetouch,
        reshape: concat_host::beauty_studio::FaceReshape,
        makeup: concat_host::beauty_studio::FaceMakeup,
        face_index: Option<usize>,
    ) {
        if self.face_jobs.contains(id) {
            self.notify(&t("studio.faceFilterBusy"), true);
            return;
        }
        let retouch = retouch.clamped();
        let reshape = reshape.clamped();
        let makeup = makeup.clamped();
        if retouch.is_empty() && reshape.is_empty() && makeup.is_empty() {
            self.notify(&t("beauty.noneSelected"), true);
            return;
        }
        let Some(item_id) = doc_view::parse::<ItemId>(id) else {
            return;
        };
        let Some(clip) = self.clip(id).cloned() else {
            return;
        };
        if self.lane_locked(clip.lane) {
            self.notify(&t("studio.trackLocked"), true);
            return;
        }
        if self.kind(&clip) != Kind::Video {
            self.notify(&t("studio.trackVideoOnly"), true);
            return;
        }
        let Some(media) = doc_view::media_of(self.doc(), &clip).cloned() else {
            return;
        };
        let Some((src_start, src_end)) = window(&clip) else {
            return;
        };
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let duration = (src_end - src_start).max(0.1);
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&media.path, &mut hasher);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let seq = FACE_JOB_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let target = std::path::PathBuf::from(session.path())
            .join("cache")
            .join(format!(
                "beauty-{:016x}-{stamp}-{seq}.mp4",
                std::hash::Hasher::finish(&hasher)
            ));
        let path = std::path::Path::new(session.path()).join(&media.path);
        let name = media.name.clone();
        let job_key = id.to_owned();
        self.face_jobs.insert(job_key.clone());
        self.notify(&t("beauty.running"), false);
        let (task, mut report) = self.activity.begin("Beauty Studio");
        crate::host::spawn_long_in_project(
            move || {
                let cancel = AtomicBool::new(false);
                (
                    job_key,
                    concat_host::beauty_studio::render_beauty_studio(
                        &path,
                        src_start,
                        duration,
                        retouch,
                        reshape,
                        makeup,
                        face_index,
                        &target,
                        &cancel,
                        &mut report,
                    ),
                )
            },
            move |studio, _, _, (job_key, result)| {
                studio.face_jobs.remove(&job_key);
                studio.activity.finish(task, &result);
                match result {
                    Ok(out_path) => {
                        let summary = match concat_host::media::probe(&out_path.to_string_lossy()) {
                            Ok(s) => s,
                            Err(e) => {
                                studio.activity.failed();
                                studio.notify(&e, true);
                                return;
                            }
                        };
                        let mut file = summary.to_new_media();
                        file.name = format!("{name} (beauty)");
                        file.origin = Some(MediaOrigin::Processed);
                        let _asked = Asked::by("beauty studio");
                        if studio.clip(&job_key) != Some(&clip) || studio.lane_locked(clip.lane) {
                            studio.activity.failed();
                            studio.notify(&t("studio.faceFilterApplyFailed"), true);
                            return;
                        }
                        if studio.apply_ok(Command::ReplaceClipMedia {
                            item: item_id,
                            file,
                            enhanced: false,
                            copy_start: TickDur::ZERO,
                            source_start: Some(Tick::ZERO),
                        }) {
                            studio.request_preview();
                            studio.notify(&t("beauty.done"), false);
                        } else {
                            studio.activity.failed();
                            studio.notify(&t("studio.faceFilterApplyFailed"), true);
                        }
                    }
                    Err(concat_core::Halt::Cancelled) => {}
                    Err(concat_core::Halt::Failed(error)) => studio.notify(&error, true),
                }
            },
        );
    }

    pub fn apply_skin_retouch(&mut self, id: &str, params: face_filters::SkinRetouch) {
        if self.face_jobs.contains(id) {
            self.notify(&t("studio.faceFilterBusy"), true);
            return;
        }
        let params = params.clamped();
        if params.is_empty() {
            self.notify(&t("studio.retouchNoneSelected"), true);
            return;
        }
        let Some(item_id) = doc_view::parse::<ItemId>(id) else {
            return;
        };
        let Some(clip) = self.clip(id).cloned() else {
            return;
        };
        if self.lane_locked(clip.lane) {
            self.notify(&t("studio.trackLocked"), true);
            return;
        }
        if self.kind(&clip) != Kind::Video {
            self.notify(&t("studio.trackVideoOnly"), true);
            return;
        }
        let Some(media) = doc_view::media_of(self.doc(), &clip).cloned() else {
            return;
        };
        let Some((src_start, src_end)) = window(&clip) else {
            return;
        };
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let duration = (src_end - src_start).max(0.1);
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&media.path, &mut hasher);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let seq = FACE_JOB_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let target = std::path::PathBuf::from(session.path())
            .join("cache")
            .join(format!(
                "retouch-{:016x}-{stamp}-{seq}.mp4",
                std::hash::Hasher::finish(&hasher)
            ));
        let path = std::path::Path::new(session.path()).join(&media.path);
        let name = media.name.clone();
        let job_key = id.to_owned();
        self.face_jobs.insert(job_key.clone());
        self.notify(&t("studio.retouchRunning"), false);
        let (task, mut report) = self.activity.begin("Skin retouch");
        crate::host::spawn_long_in_project(
            move || {
                let cancel = AtomicBool::new(false);
                (
                    job_key,
                    face_filters::render_retouch(
                        &path,
                        src_start,
                        duration,
                        params,
                        &target,
                        &cancel,
                        &mut report,
                    ),
                )
            },
            move |studio, _, _, (job_key, result)| {
                studio.face_jobs.remove(&job_key);
                studio.activity.finish(task, &result);
                match result {
                    Ok(out_path) => {
                        let summary = match concat_host::media::probe(&out_path.to_string_lossy()) {
                            Ok(s) => s,
                            Err(e) => {
                                studio.activity.failed();
                                studio.notify(&e, true);
                                return;
                            }
                        };
                        let mut file = summary.to_new_media();
                        file.name = format!("{name} (retouch)");
                        file.origin = Some(MediaOrigin::Processed);
                        let _asked = Asked::by("skin retouch");
                        if studio.clip(&job_key) != Some(&clip) || studio.lane_locked(clip.lane) {
                            studio.activity.failed();
                            studio.notify(&t("studio.faceFilterApplyFailed"), true);
                            return;
                        }
                        if studio.apply_ok(Command::ReplaceClipMedia {
                            item: item_id,
                            file,
                            enhanced: false,
                            copy_start: TickDur::ZERO,
                            source_start: Some(Tick::ZERO),
                        }) {
                            studio.request_preview();
                            studio.notify(&t("studio.retouchDone"), false);
                        } else {
                            studio.activity.failed();
                            studio.notify(&t("studio.faceFilterApplyFailed"), true);
                        }
                    }
                    Err(concat_core::Halt::Cancelled) => {}
                    Err(concat_core::Halt::Failed(error)) => studio.notify(&error, true),
                }
            },
        );
    }

    /// Clears motion/eye-tracking transform keyframes and resets offset,
    /// scale, and rotation to neutral in one undoable batch.
    pub fn reset_clip_tracking(&mut self, id: &str) {
        let Some(item_id) = doc_view::parse::<ItemId>(id) else {
            return;
        };
        let Some(clip) = self.clip(id).cloned() else {
            return;
        };
        if self.lane_locked(clip.lane) {
            self.notify(&t("studio.trackLocked"), true);
            return;
        }
        let commands = vec![
            Command::ClearClipKeys {
                item: item_id,
                property: KeyProperty::OffsetX,
            },
            Command::ClearClipKeys {
                item: item_id,
                property: KeyProperty::OffsetY,
            },
            Command::ClearClipKeys {
                item: item_id,
                property: KeyProperty::Scale,
            },
            Command::ClearClipKeys {
                item: item_id,
                property: KeyProperty::Rotation,
            },
            Command::SetClipTransform {
                item: item_id,
                offset_x: Some(0.0),
                offset_y: Some(0.0),
                rotation: Some(0.0),
                scale: Some(1.0),
                stretch_x: None,
                stretch_y: None,
            },
        ];
        let _asked = Asked::by("reset tracking");
        if self.apply_ok(Command::Batch { commands }) {
            self.request_preview();
            self.notify(&t("studio.trackingReset"), false);
        }
    }

    /// Synchronizes selected (or all audible multi-lane) clips by audio
    /// onset-energy cross-correlation as one undoable `MoveClips` command.
    pub fn sync_multicam_audio(&mut self) {
        let mut chosen: Vec<(ItemId, LaneId, std::path::PathBuf, f64, f64)> = Vec::new();
        let selected_ids: Vec<ItemId> = self
            .selection
            .iter()
            .filter_map(|s| doc_view::parse::<ItemId>(s))
            .collect();
        let items = doc_view::items(self.doc());
        let candidates: Vec<(ItemId, &Item)> = if selected_ids.len() >= 2 {
            items
                .into_iter()
                .filter(|(id, _)| selected_ids.contains(id))
                .collect()
        } else {
            items
        };
        for (item_id, item) in candidates {
            if !self.clip_has_sound(item) || self.lane_locked(item.lane) {
                continue;
            }
            if chosen.iter().any(|(_, lane, _, _, _)| *lane == item.lane) {
                continue;
            }
            let Some(media) = doc_view::media_of(self.doc(), item) else {
                continue;
            };
            let path = std::path::PathBuf::from(&media.path);
            if !path.is_file() {
                continue;
            }
            chosen.push((
                item_id,
                item.lane,
                path,
                doc_view::secs(item.start),
                doc_view::in_point_s(item),
            ));
        }
        if chosen.len() < 2 {
            self.notify(&t("studio.multicamNeedTwo"), true);
            return;
        }
        self.notify(&tf("studio.multicamRunning", &[&chosen.len()]), false);
        let (task, _) = self.activity.begin("Sync cameras");
        crate::host::spawn_long_in_project(
            move || {
                let cancel = AtomicBool::new(false);
                let mut envs = Vec::with_capacity(chosen.len());
                for (_, _, path, _, _) in &chosen {
                    envs.push(multicam::envelope_of(path, &cancel)?);
                }
                let ref_zero = chosen[0].3 - chosen[0].4;
                let mut offsets = Vec::with_capacity(chosen.len());
                offsets.push(multicam::SyncOffset {
                    item: chosen[0].0,
                    offset_secs: chosen[0].3,
                    confidence: 1.0,
                });
                for i in 1..chosen.len() {
                    let (lag, corr) = multicam::align_envelopes(&envs[0], &envs[i], 30.0);
                    let aligned_start = ref_zero + lag + chosen[i].4;
                    offsets.push(multicam::SyncOffset {
                        item: chosen[i].0,
                        offset_secs: aligned_start,
                        confidence: corr,
                    });
                }
                Ok::<Vec<multicam::SyncOffset>, concat_core::Halt>(offsets)
            },
            move |studio, _, _, result| {
                studio.activity.finish(task, &result);
                match result {
                    Ok(offsets) => {
                        let avg_corr: f32 = offsets[1..].iter().map(|o| o.confidence).sum::<f32>()
                            / (offsets.len() - 1).max(1) as f32;
                        let Some(cmd) = multicam::sync_command(studio.doc(), &offsets) else {
                            return;
                        };
                        let _asked = Asked::by("multicam sync");
                        if studio.apply_ok(cmd) {
                            studio.request_preview();
                            studio.notify(
                                &tf(
                                    "studio.multicamDone",
                                    &[
                                        &offsets.len(),
                                        &format!("{:.0}%", avg_corr.max(0.0) * 100.0),
                                    ],
                                ),
                                false,
                            );
                        }
                    }
                    Err(concat_core::Halt::Cancelled) => {}
                    Err(concat_core::Halt::Failed(error)) => studio.notify(&error, true),
                }
            },
        );
    }

    /// Multi-cam angle switcher: splits overlapping video clips at the
    /// playhead and makes `angle` (0-based across active video lanes) visible
    /// while hiding the other angles in one undoable batch.
    pub fn switch_multicam_angle(&mut self, angle: usize) {
        let at_f32 = self.playhead;
        let at = doc_view::tick(f64::from(at_f32));
        let lane_order = doc_view::lanes(self.doc());
        let has_cut = doc_view::items(self.doc()).iter().any(|(_, item)| {
            self.kind(item) == Kind::Video && !self.lane_locked(item.lane) && cuts(item, at)
        });
        if has_cut {
            self.split_at(at_f32, false);
        }
        let mut active: Vec<(usize, ItemId)> = doc_view::items(self.doc())
            .into_iter()
            .filter(|(_, item)| {
                self.kind(item) == Kind::Video
                    && !self.lane_locked(item.lane)
                    && item.start <= at
                    && doc_view::end(item) > at
            })
            .map(|(id, item)| {
                let rank = lane_order
                    .iter()
                    .position(|l| *l == item.lane)
                    .unwrap_or(usize::MAX);
                (rank, id)
            })
            .collect();
        active.sort_by_key(|(rank, _)| *rank);
        if active.is_empty() {
            self.notify(&t("studio.multicamNoVideo"), false);
            return;
        }
        if angle >= active.len() {
            self.notify(&tf("studio.multicamMissingAngle", &[&(angle + 1)]), false);
            return;
        }
        let commands: Vec<Command> = active
            .into_iter()
            .enumerate()
            .map(|(idx, (_, item))| Command::UpdateClip {
                item,
                patch: ItemPatch {
                    opacity: Some(if idx == angle { 1.0 } else { 0.0 }),
                    ..ItemPatch::default()
                },
            })
            .collect();
        let _asked = Asked::by("multicam angle");
        if self.apply_ok(Command::Batch { commands }) {
            self.request_preview();
            self.notify(&tf("studio.multicamAngleDone", &[&(angle + 1)]), false);
        }
    }

    /// Zero-download offline speaker diarization on text/caption clips using
    /// the longest audible clip as the acoustic reference track.
    pub fn diarize_captions(&mut self) {
        let items = doc_view::items(self.doc());
        let Some((_, audio_clip)) = items
            .iter()
            .filter(|(_, item)| self.clip_has_sound(item))
            .max_by_key(|(_, item)| doc_view::end(item).get() - item.start.get())
        else {
            self.notify(&t("studio.diarizeNoAudio"), true);
            return;
        };
        let Some(media) = doc_view::media_of(self.doc(), audio_clip) else {
            return;
        };
        let audio_path = std::path::PathBuf::from(&media.path);
        let audio_start = doc_view::secs(audio_clip.start);
        let audio_in = doc_view::in_point_s(audio_clip);
        let segments: Vec<(ItemId, f64, f64)> = items
            .iter()
            .filter(|(_, item)| doc_view::title(item).is_some() && !self.lane_locked(item.lane))
            .map(|(id, item)| {
                let s = (doc_view::secs(item.start) - audio_start + audio_in).max(0.0);
                let e =
                    (doc_view::secs(doc_view::end(item)) - audio_start + audio_in).max(s + 0.05);
                (*id, s, e)
            })
            .collect();
        if segments.is_empty() {
            self.notify(&t("studio.diarizeNoCaptions"), false);
            return;
        }
        self.notify(&tf("studio.diarizeRunning", &[&segments.len()]), false);
        let (task, _) = self.activity.begin("Identify speakers");
        crate::host::spawn_long_in_project(
            move || {
                let cancel = AtomicBool::new(false);
                let pcm = diarize::decode_mono(&audio_path, &cancel)?;
                Ok::<(usize, Vec<diarize::SpeakerTag>), concat_core::Halt>(
                    diarize::diarize_segments(&pcm, &segments),
                )
            },
            move |studio, _, _, result| {
                studio.activity.finish(task, &result);
                match result {
                    Ok((speaker_count, tags)) => {
                        let mut commands = Vec::with_capacity(tags.len());
                        for tag in tags {
                            let Some(item) = doc_view::item(studio.doc(), tag.item) else {
                                continue;
                            };
                            let Some(mut title) = doc_view::title(item).cloned() else {
                                continue;
                            };
                            let clean = strip_speaker_prefix(&title.content);
                            title.content = format!("[S{}] {clean}", tag.speaker + 1);
                            title.color = tag.color;
                            commands.push(Command::UpdateClip {
                                item: tag.item,
                                patch: ItemPatch {
                                    title: Some(title),
                                    ..ItemPatch::default()
                                },
                            });
                        }
                        if commands.is_empty() {
                            return;
                        }
                        let _asked = Asked::by("speaker diarization");
                        if studio.apply_ok(Command::Batch { commands }) {
                            studio.request_preview();
                            studio.notify(&tf("studio.diarizeDone", &[&speaker_count]), false);
                        }
                    }
                    Err(concat_core::Halt::Cancelled) => {}
                    Err(concat_core::Halt::Failed(error)) => studio.notify(&error, true),
                }
            },
        );
    }

    /// Exports the active sequence to CMX 3600 `.edl`, OpenTimelineIO `.otio`,
    /// or FCPXML `.fcpxml`.
    pub fn export_interchange(&mut self) {
        let (title, fps, cuts) = concat_host::interchange::cuts_of(self.doc());
        if cuts.is_empty() {
            self.notify(&t("studio.interchangeEmpty"), false);
            return;
        }
        let (width, height) = self.output_size();
        let folder = self
            .session
            .as_ref()
            .map(|s| std::path::PathBuf::from(s.path()))
            .unwrap_or_else(|| std::path::PathBuf::from(crate::studio::home_folder("Documents")));
        let name = format!("{}.otio", title.trim().replace(' ', "_"));
        let dialog_title = t("studio.exportInterchange");
        crate::host::after_dialog(
            move || {
                crate::platform::save_file(
                    &dialog_title,
                    &folder,
                    &name,
                    (
                        "Timeline (*.otio, *.edl, *.fcpxml)",
                        &["otio", "edl", "fcpxml"],
                    ),
                )
            },
            move |studio, _, _, path| {
                let text = concat_host::interchange::write_for_path(
                    &path, &title, fps, width, height, &cuts,
                );
                match std::fs::write(&path, text) {
                    Ok(()) => studio.notify(
                        &tf("studio.interchangeExported", &[&path.display().to_string()]),
                        false,
                    ),
                    Err(error) => studio.notify(&error.to_string(), true),
                }
            },
        );
    }

    /// Imports cuts from an `.edl` or `.otio` timeline into the active track.
    pub fn import_interchange(&mut self) {
        let dialog_title = t("studio.importInterchange");
        crate::host::pick_files_then(
            dialog_title,
            Some(("Timeline (*.otio, *.edl)".to_string(), &["otio", "edl"])),
            |studio, _, _, paths| {
                let Some(path) = paths.first() else { return };
                let Ok(text) = std::fs::read_to_string(path) else {
                    studio.notify(&t("studio.interchangeReadFailed"), true);
                    return;
                };
                let fps = studio.frame_rate();
                let cuts = if path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("otio"))
                {
                    match concat_host::interchange::parse_otio(&text) {
                        Ok(c) => c,
                        Err(e) => {
                            studio.notify(&e, true);
                            return;
                        }
                    }
                } else {
                    concat_host::interchange::parse_edl(&text, fps.into())
                };
                let Some(lane) = doc_view::lanes(studio.doc()).into_iter().next() else {
                    return;
                };
                let mut added = 0usize;
                let mut missing = 0usize;
                for cut in cuts {
                    let Some(raw) = cut.path else {
                        missing += 1;
                        continue;
                    };
                    if !std::path::Path::new(&raw).is_file() {
                        missing += 1;
                        continue;
                    }
                    let media_id = match studio.media_at_path(&raw) {
                        Some(id) => id,
                        None => match concat_host::media::probe(&raw) {
                            Ok(summary) => {
                                let Some(id) = studio
                                    .apply(Command::AddMedia {
                                        media: summary.to_new_media(),
                                    })
                                    .and_then(|id| id.typed::<MediaId>())
                                else {
                                    missing += 1;
                                    continue;
                                };
                                id
                            }
                            Err(_) => {
                                missing += 1;
                                continue;
                            }
                        },
                    };
                    let start = doc_view::tick(cut.rec_in_secs.max(0.0));
                    if studio
                        .apply(Command::AddClip {
                            media: media_id,
                            lane,
                            start,
                            ripple: false,
                        })
                        .is_some()
                    {
                        added += 1;
                    }
                }
                studio.notify(
                    &tf("studio.interchangeImported", &[&added, &missing]),
                    added == 0 && missing > 0,
                );
            },
        );
    }

    /// Standalone auto reframe for one video clip: tracks people across the
    /// clip's shown source window on a background thread and applies
    /// eased `offset` + `scale` keyframes matching the timeline frame shape
    /// as one undoable step.
    pub fn auto_reframe_clip(&mut self, id: &str) {
        let Some(item_id) = doc_view::parse::<ItemId>(id) else {
            return;
        };
        let Some(clip) = self.clip(id).cloned() else {
            return;
        };
        if self.lane_locked(clip.lane) {
            self.notify(&t("studio.autoReframeTrackLocked"), true);
            return;
        }
        if self.kind(&clip) != Kind::Video {
            self.notify(&t("studio.autoReframeVideoOnly"), true);
            return;
        }
        let Some(media) = doc_view::media_of(self.doc(), &clip).cloned() else {
            return;
        };
        let Some(span) = window(&clip) else {
            return;
        };
        let dirs = self.host.dirs.clone();
        let path = std::path::PathBuf::from(media.path);
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        self.notify(&t("studio.autoReframeRunning"), false);
        let (task, mut report) = self.activity.begin("Auto reframe");
        crate::host::spawn_long_in_project(
            move || {
                let cancel = AtomicBool::new(false);
                People::within(&dirs, &path, span, threads, &cancel, &mut report)
            },
            move |studio, _, _, result| {
                studio.activity.finish(task, &result);
                match result {
                    Ok((people, shots)) => {
                        let Some(cmd) = reframe::command(studio.doc(), item_id, &shots, &people)
                        else {
                            studio.notify(&t("studio.autoReframeSameAspect"), false);
                            return;
                        };
                        let _asked = Asked::by("auto reframe");
                        if studio.apply_ok(cmd) {
                            studio.notify(&t("studio.autoReframeDone"), false);
                        }
                    }
                    Err(concat_core::Halt::Cancelled) => {}
                    Err(concat_core::Halt::Failed(error)) => {
                        studio.notify(&error, true);
                    }
                }
            },
        );
    }

    /// Combines two or more selected clips into one compound clip on the lowest track they occupy.
    pub fn compound_selected(&mut self) {
        self.flush_commit();
        if self.selection.len() < 2 {
            self.notify("Select at least two clips to create a compound clip.", true);
            return;
        }
        self.handle(crate::panes::Msg::Export(
            crate::panes::export::ExportMsg::Compound,
        ));
    }

    pub(crate) fn finish_compound(&mut self, revision: u64, folder: &std::path::Path, ids: &[String], path: &str) {
        self.flush_commit();
        if self.revision != revision || self.session.as_ref().is_none_or(|s| std::path::Path::new(s.path()) != folder)
            || ids.iter().any(|id| self.clip(id).is_none_or(|c| self.lane_locked(c.lane))) {
            self.notify("The timeline changed while rendering. The file was saved and the original clips were kept.", true);
            return;
        }
        let doc_lanes = doc_view::lanes(self.doc());
        let picked: Vec<&Item> = ids.iter().filter_map(|id| self.clip(id)).collect();
        let Some(start) = picked.iter().map(|c| c.start).min() else {
            return;
        };
        let Some(lane) = picked
            .iter()
            .min_by_key(|c| {
                (
                    doc_lanes.iter().position(|l| *l == c.lane).unwrap_or(usize::MAX),
                    c.start,
                )
            })
            .map(|c| c.lane)
        else {
            return;
        };
        let items: Vec<ItemId> = ids.iter().filter_map(|id| doc_view::parse(id)).collect();
        if items.len() != ids.len() || items.len() < 2 { return; }
        let summary = match concat_host::media::probe(path) {
            Ok(summary) => summary,
            Err(error) => {
                self.notify(&format!("Cannot read the compound clip. Originals kept. {error}"), true);
                return;
            }
        };
        let media = summary.to_new_media();
        let created = self.apply_within("compound", Command::AddMedia { media })
            .and_then(|id| id.typed::<MediaId>())
            .and_then(|media| self.apply_within("compound", Command::Batch { commands: vec![
                Command::RemoveClips { items, ripple: false },
                Command::AddClip {media, lane, start, ripple: false},
            ]}));
        if let Some(session) = self.session.as_mut() {session.end_gesture();}
        if let Some(item) = created.and_then(|id| id.typed::<ItemId>()) {
            self.selection = vec![item.to_string()];
            self.transition_selected = None;
            self.notify("Compound clip created. Undo restores the original clips.", false);
        }
    }

    /// Groups 2+ selected clips/stickers non-destructively (never triggers video export).
    pub fn group_selected(&mut self) {
        let mut commands = Vec::new();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(1);
        let group_id = format!("grp-{stamp}");
        let mut count = 0usize;
        for id in self.selection.clone() {
            let Some(item_id) = doc_view::parse::<ItemId>(&id) else {
                continue;
            };
            let Some(clip) = self.clip(&id) else {
                continue;
            };
            if self.lane_locked(clip.lane) {
                continue;
            }
            let mut meta = clip.picture.sticker.clone().unwrap_or_default();
            meta.group_id = Some(group_id.clone());
            commands.push(Command::UpdateClip {
                item: item_id,
                patch: ItemPatch {
                    sticker: Some(Some(meta)),
                    ..ItemPatch::default()
                },
            });
            count += 1;
        }
        if count >= 2 {
            let _asked = Asked::by("group");
            self.apply_within("compound", Command::Batch { commands });
            self.notify(&format!("Grouped {count} items non-destructively"), false);
        } else {
            self.notify("Select at least two unlocked clips or stickers to group", true);
        }
    }

    /// Ungroups selected items (and any peers sharing their group ID) without altering timeline cuts or triggering export.
    pub fn ungroup_selected(&mut self) {
        let mut group_ids: Vec<String> = Vec::new();
        for id in &self.selection {
            if let Some(gid) = self
                .clip(id)
                .and_then(|c| c.picture.sticker.as_ref())
                .and_then(|s| s.group_id.as_ref())
                && !group_ids.contains(gid)
            {
                group_ids.push(gid.clone());
            }
        }
        let mut commands = Vec::new();
        for (item_id, clip) in doc_view::items(self.doc()) {
            if self.lane_locked(clip.lane) {
                continue;
            }
            if let Some(mut meta) = clip.picture.sticker.clone()
                && let Some(gid) = meta.group_id.as_ref()
                && (group_ids.contains(gid) || self.selection.contains(&item_id.to_string()))
            {
                meta.group_id = None;
                commands.push(Command::UpdateClip {
                    item: item_id,
                    patch: ItemPatch {
                        sticker: Some(Some(meta)),
                        ..ItemPatch::default()
                    },
                });
            }
        }
        if !commands.is_empty() {
            let _asked = Asked::by("ungroup");
            self.apply_ok(Command::Batch { commands });
            self.notify("Ungrouped selection", false);
        }
    }

    /// Clears tracking keyframes and resets tracking target metadata on `id`.
    pub fn clear_sticker_tracking(&mut self, id: &str) {
        let Some(item_id) = doc_view::parse::<ItemId>(id) else {
            return;
        };
        let Some(clip) = self.clip(id).cloned() else {
            return;
        };
        let mut cmds: Vec<Command> = Vec::new();
        for prop in [KeyProperty::OffsetX, KeyProperty::OffsetY, KeyProperty::Scale, KeyProperty::Rotation] {
            for k in &doc_view::animated(&clip, prop).keys {
                cmds.push(Command::ClearClipKey {
                    item: item_id,
                    property: prop,
                    at: k.at,
                });
            }
        }
        if let Some(mut meta) = clip.picture.sticker {
            meta.tracking_target.clear();
            cmds.push(Command::UpdateClip {
                item: item_id,
                patch: ItemPatch {
                    sticker: Some(Some(meta)),
                    ..ItemPatch::default()
                },
            });
        }
        if !cmds.is_empty() {
            self.apply_ok(Command::Batch { commands: cmds });
            self.notify("Cleared sticker motion tracking keys", false);
        }
    }

    /// Attaches & motion-tracks a sticker onto a subject (`0=Face, 1=Eyes, 2=Head, 3=Hands, 4=Body, 5=Object, 6=Vehicle`)
    /// in the overlapping footage clip beneath it, with smoothing, offset, and lost-target recovery.
    pub fn track_sticker_to_subject(&mut self, id: &str, target: usize) {
        let Some(item_id) = doc_view::parse::<ItemId>(id) else {
            return;
        };
        let Some(sticker) = self.clip(id).cloned() else {
            return;
        };
        if self.lane_locked(sticker.lane) {
            self.notify(&t("studio.trackLocked"), true);
            return;
        }
        let s_start = sticker.start.display_seconds();
        let s_end = s_start + concat_doc::TickDur::from(sticker.len).display_seconds();
        let Some(seq) = doc_view::showing(self.doc()) else {
            return;
        };
        // Find overlapping video clip beneath sticker
        let mut footage: Option<Item> = None;
        for lane in doc_view::lanes_of(self.doc(), seq) {
            for (_, item) in doc_view::on_lane(self.doc(), lane) {
                if item == &sticker || self.kind(item) != Kind::Video {
                    continue;
                }
                let st = item.start.display_seconds();
                let en = st + concat_doc::TickDur::from(item.len).display_seconds();
                if en > s_start + 0.05 && st < s_end - 0.05 {
                    footage = Some(item.clone());
                }
            }
        }
        let Some(video_clip) = footage else {
            self.notify("Place the sticker above a video clip on the timeline to track.", true);
            return;
        };
        let Some(media) = doc_view::media_of(self.doc(), &video_clip).cloned() else {
            return;
        };
        let Some((v_src0, v_src1)) = window(&video_clip) else {
            return;
        };
        let v_tl0 = video_clip.start.display_seconds();
        let overlap_start = s_start.max(v_tl0);
        let overlap_end = s_end.min(v_tl0 + concat_doc::TickDur::from(video_clip.len).display_seconds());
        let speed=(v_src1-v_src0)/(v_tl0 + concat_doc::TickDur::from(video_clip.len).display_seconds()-v_tl0);
        if !speed.is_finite() || speed <= 0.0 {return;}
        let track_src0=v_src0+(overlap_start-v_tl0)*speed;
        let track_src1=(v_src0+(overlap_end-v_tl0)*speed).min(v_src1);
        let meta = sticker.picture.sticker.clone().unwrap_or_default();
        let offset_x = meta.tracking_offset_x;
        let offset_y = meta.tracking_offset_y;
        let x0=sticker.picture.offset_x.value.clamp(-0.48,0.48);
        let y0=sticker.picture.offset_y.value.clamp(-0.48,0.48);
        let smoothing = meta.tracking_smoothing.clamp(0.0, 0.95);
        let track_scale = meta.track_scale;
        let target_name = match target {
            1 => "eyes",
            2 => "head",
            3 => "hands",
            4 => "body",
            5 => "object",
            6 => "vehicle",
            _ => "face",
        };
        let Some(session)=self.session.as_ref() else {return;};
        let path=std::path::Path::new(session.path()).join(&media.path);
        let (task, mut progress) = self.activity.begin(&format!("Tracking sticker to {target_name}"));
        let sticker_id_owned = id.to_owned();
        let sticker_tl_start = s_start;
        let base_scale = sticker.picture.scale.value.max(0.05);
        let track_rotation = meta.track_rotation;

        crate::host::spawn_long_in_project(
            move || -> Result<Vec<(f64, f64, f64, f64, f64)>, concat_core::Halt> {
                let cancel = std::sync::atomic::AtomicBool::new(false);
                let keys = if target<=2 {
                    sticker_follow::face_keys(&path,track_src0,track_src1,target as i32,&mut progress)?
                } else {
                    // Start at the sticker itself. Hand, body and vehicle modes
                    // all follow a user-positioned image patch.
                    let mut keys=tracking::track_point(&path,track_src0,track_src1,
                        (0.5+x0) as f32,(0.5+y0) as f32,&cancel,&mut progress)?;
                    if !keys.iter().any(|k|k.offset_x.hypot(k.offset_y)>0.002) {
                        return Err(concat_core::Halt::from("No motion found. Put the sticker over a distinct moving edge."));
                    }
                    for k in &mut keys {k.offset_x+=x0;k.offset_y+=y0;}
                    keys
                };
                // Exponential smoothing + lost-target hold recovery + target offsets
                let mut out = Vec::with_capacity(keys.len());
                let alpha = 1.0 - smoothing * 0.85;
                let mut sx = 0.0;
                let mut sy = 0.0;
                let mut ss = base_scale;
                let mut sr = 0.0;
                let mut has_prev = false;
                for k in keys {
                    let raw_x = k.offset_x + offset_x;
                    let raw_y = k.offset_y + offset_y;
                    let raw_s = (base_scale * k.scale.max(0.25)).clamp(0.05, 4.0);
                    let raw_r = k.rotation_deg;
                    if !raw_x.is_finite() || !raw_y.is_finite() {
                        if has_prev {
                            let local_t = ((k.at / speed) + (overlap_start - sticker_tl_start)).max(0.0);
                            out.push((local_t, sx, sy, ss, sr));
                        }
                        continue;
                    }
                    if !has_prev {
                        sx = raw_x;
                        sy = raw_y;
                        ss = raw_s;
                        sr = raw_r;
                        has_prev = true;
                    } else {
                        sx += (raw_x - sx) * alpha;
                        sy += (raw_y - sy) * alpha;
                        ss += (raw_s - ss) * alpha;
                        sr += (raw_r - sr) * alpha;
                    }
                    let local_t = ((k.at / speed) + (overlap_start - sticker_tl_start)).max(0.0);
                    out.push((local_t, sx.clamp(-1.5, 1.5), sy.clamp(-1.5, 1.5), ss, sr));
                }
                Ok(out)
            },
            move |studio, _, _, res| {
                studio.activity.end(task, if res.is_ok() { 1 } else { 2 });
                let Some(clip) = studio.clip(&sticker_id_owned).cloned() else {
                    return;
                };
                if clip!=sticker || studio.lane_locked(clip.lane) {
                    studio.activity.failed();
                    studio.notify("Sticker changed. Track again.",true);
                    return;
                }
                match res {
                    Ok(samples) if !samples.is_empty() => {
                        let mut cmds: Vec<Command> = Vec::new();
                        for (t, x, y, sc, rot) in samples {
                            let at = doc_view::tick(t);
                            cmds.push(Command::SetClipKey {
                                item: item_id,
                                property: KeyProperty::OffsetX,
                                at,
                                value: x,
                                ease: concat_doc::model::Ease::LINEAR,
                            });
                            cmds.push(Command::SetClipKey {
                                item: item_id,
                                property: KeyProperty::OffsetY,
                                at,
                                value: y,
                                ease: concat_doc::model::Ease::LINEAR,
                            });
                            if track_scale {
                                cmds.push(Command::SetClipKey {
                                    item: item_id,
                                    property: KeyProperty::Scale,
                                    at,
                                    value: sc,
                                    ease: concat_doc::model::Ease::LINEAR,
                                });
                            }
                            if track_rotation {
                                cmds.push(Command::SetClipKey {
                                    item: item_id,
                                    property: KeyProperty::Rotation,
                                    at,
                                    value: rot.clamp(-180.0, 180.0),
                                    ease: concat_doc::model::Ease::LINEAR,
                                });
                            }
                        }
                        let mut new_meta = clip.picture.sticker.unwrap_or_default();
                        new_meta.tracking_target = target_name.to_owned();
                        cmds.push(Command::UpdateClip {
                            item: item_id,
                            patch: ItemPatch {
                                sticker: Some(Some(new_meta)),
                                ..ItemPatch::default()
                            },
                        });
                        let count = cmds.len();
                        studio.apply_ok(Command::Batch { commands: cmds });
                        studio.notify(&format!("Tracked sticker to `{target_name}` ({count} keys)"), false);
                    }
                    Ok(_) => studio.notify("No trackable target motion detected in overlapping video.", true),
                    Err(e) => studio.notify(&e.to_string(), true),
                }
            },
        );
    }

    /// Duplicate the unlocked selection as one block and select all copies.
    pub fn duplicate_selected(&mut self) {
        let mut sources: Vec<String> = self
            .selection
            .iter()
            .filter(|id| {
                self.clip(id)
                    .is_some_and(|clip| !self.lane_locked(clip.lane))
            })
            .cloned()
            .collect();
        if self.selection.is_empty()
            && let Some(id) = self.menu_target.clone()
            && self
                .clip(&id)
                .is_some_and(|clip| !self.lane_locked(clip.lane))
        {
            sources.push(id);
        }
        let items: Vec<ItemId> = sources
            .iter()
            .filter_map(|id| doc_view::parse(id))
            .collect();
        if items.is_empty() {
            return;
        }
        self.flush_commit();
        let before = self.selection.clone();
        if self
            .apply_within("duplicate", Command::DuplicateClips { items })
            .is_none()
        {
            self.selection = before;
            if let Some(session) = self.session.as_mut() {
                session.end_gesture();
            }
            return;
        }
        // The copies, earliest first, as the edit selects them.
        let copies = self.selection.clone();
        let renames: Vec<Command> = copies
            .iter()
            .filter_map(|id| {
                let copy = self.clip(id)?;
                if doc_view::title(copy).is_some() {
                    return None;
                }
                Some(Command::UpdateClip {
                    item: doc_view::parse(id)?,
                    patch: ItemPatch {
                        name: Some(format!("{} copy", copy.name)),
                        ..ItemPatch::default()
                    },
                })
            })
            .collect();
        if !renames.is_empty() {
            self.apply_within("duplicate", Command::Batch { commands: renames });
        }
        // One step for the lot, and the next Duplicate a step of its own.
        if let Some(session) = self.session.as_mut() {
            session.end_gesture();
        }
        self.selection = copies;
    }

    /// Copy: the selected clips, or `anchor` alone when it is not among
    /// them - the clip a menu was opened on. Each is held with the row of
    /// its lane, so a paste into another timeline lands it on the same row
    /// there; the media is the project's, shared by every timeline. The
    /// held clips are kept in order of their start, the earliest first.
    pub fn copy_clips(&mut self, anchor: Option<&str>) {
        let mut ids: Vec<String> = self.selection.clone();
        if let Some(anchor) = anchor
            && !ids.iter().any(|id| id == anchor)
        {
            ids = vec![anchor.to_owned()];
        }
        let lanes = doc_view::lanes(self.doc());
        let mut held: Vec<Held> = ids
            .iter()
            .filter_map(|id| {
                let clip = self.clip(id)?.clone();
                let row = lanes.iter().position(|lane| *lane == clip.lane)?;
                let media = doc_view::media_of(self.doc(), &clip).cloned();
                Some(Held { row, clip, media })
            })
            .collect();
        if held.is_empty() {
            return;
        }
        held.sort_by(|left, right| {
            left.clip
                .start
                .cmp(&right.clip.start)
                .then(left.row.cmp(&right.row))
        });
        let count = held.len();
        self.clipboard = held;
        self.notify(&format!("Copied {count} clip(s)."), false);
    }

    /// Paste: the held clips as a group, its shape kept, as one undo step.
    /// After `after` and on its lane - the clip a menu was opened on, or
    /// the one selected - with the rest of the group on the rows around it
    /// as they were copied; or, with nothing to follow, at the playhead on
    /// the rows they were copied from. In another timeline the rows are
    /// matched by number (#290). The new clips are selected.
    pub fn paste_clips(&mut self, after: Option<&str>) {
        if self.clipboard.is_empty() {
            return;
        }
        let held = self.clipboard.clone();
        let first_row = held[0].row;
        let lanes = doc_view::lanes(self.doc());
        let (base, shift) = match after.and_then(|id| self.clip(id).cloned()) {
            Some(anchor) => {
                let row = lanes
                    .iter()
                    .position(|lane| *lane == anchor.lane)
                    .unwrap_or(first_row);
                let shift =
                    isize::try_from(row).unwrap_or(0) - isize::try_from(first_row).unwrap_or(0);
                (doc_view::end(&anchor), shift)
            }
            None => (doc_view::tick(f64::from(self.playhead)), 0),
        };
        let mut plan = paste_plan(&held, base, shift, lanes.len(), &|row| {
            lanes.get(row).is_some_and(|lane| self.lane_locked(*lane))
        });
        if plan.iter().any(Option::is_none) {
            self.notify("Unlock a track before pasting.", true);
            return;
        }
        // Find a common gap before placing any copies. Independent snapping
        // can reorder adjacent clips or pull sound out of sync.
        let mut offset = TickDur::ZERO;
        loop {
            let mut next = offset;
            for (source, &(row, start)) in held.iter().zip(plan.iter().flatten()) {
                let at = start + offset;
                for (_, _, end) in self.doc().items.index().overlapping(lanes[row], at, at + source.clip.len) {
                    next = next.max(end - start);
                }
            }
            if next == offset { break; }
            offset = next;
        }
        for (_, start) in plan.iter_mut().flatten() { *start = *start + offset; }
        self.flush_commit();
        let mut created = Vec::new();
        for (held, place) in held.iter().zip(plan) {
            let Some((row, start)) = place else {
                continue;
            };
            let Some(source) = self.held_here(held) else {
                continue;
            };
            if let Some(id) = self.place_copy(&source, lanes[row], start, Some("paste")) {
                created.push(id);
            }
        }
        // One step for the lot, and the next paste a step of its own.
        if let Some(session) = self.session.as_mut() {
            session.end_gesture();
        }
        if !created.is_empty() {
            self.notify(&format!("Pasted {} of {} clip(s).", created.len(), held.len()), false);
            self.selection = created;
        } else {
            self.notify("Could not paste the selected clips.", true);
        }
    }

    /// The held clip as this project knows it: cut from this project's
    /// file for its path - the same one when it was copied here, the one
    /// with the same path when it was copied elsewhere, or the file added
    /// to the bin when this project has not got it. What it names that the
    /// project has not got - an enhanced copy, a background still - is let
    /// go.
    fn held_here(&mut self, held: &Held) -> Option<Item> {
        let mut clip = held.clip.clone();
        if let Some(file) = &held.media {
            let here = match self.media_at_path(&file.path) {
                Some(id) => id,
                None => self
                    .apply_in(
                        Some("paste"),
                        Command::AddMedia {
                            media: file.clone(),
                        },
                    )?
                    .typed::<MediaId>()?,
            };
            if let Content::Media(cut) = &mut clip.content {
                cut.media = here;
            }
        }
        let doc = self.doc();
        if let Content::Media(cut) = &mut clip.content
            && cut
                .enhanced
                .as_ref()
                .is_some_and(|enhanced| doc_view::media(doc, enhanced.copy).is_none())
        {
            cut.enhanced = None;
        }
        if clip
            .picture
            .background
            .as_ref()
            .and_then(model::Background::media)
            .is_some_and(|still| doc_view::media(doc, still).is_none())
        {
            clip.picture.background = None;
        }
        Some(clip)
    }

    /// Lays a copy of `source` on `lane` starting at `start` - its trims,
    /// mix, placement, speed, keys and effects with it - and says the new
    /// clip's id. A copy shows the same stretch of its file at the same
    /// pace; a start that would cover a clip becomes the nearest one on the
    /// lane where the whole copy fits, and no other clip moves.
    ///
    /// A source that is on this timeline as it was held is copied whole by
    /// the document, keys, curve and all, then moved into place; anything
    /// else is laid and shaped (see [`lay_copy`] and [`shape_copy`]).
    /// `gesture` folds the edits into one undo step with whatever else
    /// names it; `None` leaves them steps of their own. A refused edit
    /// shows the reason, leaves no clip behind and says `None`.
    fn place_copy(
        &mut self,
        source: &Item,
        lane: LaneId,
        start: Tick,
        gesture: Option<&str>,
    ) -> Option<String> {
        let same_sequence = doc_view::sequence_of(self.doc(), source)
            == doc_view::lane(self.doc(), lane).map(|lane| lane.sequence);
        let whole = doc_view::id_of(self.doc(), source).filter(|_| same_sequence);
        if let Some(original) = whole {
            let copy = made_item(self.apply_in(
                gesture,
                Command::DuplicateClips {
                    items: vec![original],
                },
            ))?;
            let copy_id = doc_view::parse::<ItemId>(&copy)?;
            let edits = move_copy(self.doc(), source, copy_id, lane, start);
            self.apply_in(gesture, Command::Batch { commands: edits });
            return Some(copy);
        }
        let lay = lay_copy(self.doc(), source, lane)?;
        let created = made_item(self.apply_in(gesture, lay))?;
        let laid = doc_view::parse::<ItemId>(&created)?;
        let shaping = shape_copy(self.doc(), source, laid, lane, start);
        let before = self.revision;
        self.apply_in(gesture, Command::Batch { commands: shaping });
        if self.revision == before {
            // The shaping was refused (and the reason shown): the whole
            // file is not left lying at the lane's end as if it were the
            // copy.
            self.apply_in(
                gesture,
                Command::RemoveClips {
                    items: vec![laid],
                    ripple: false,
                },
            );
            return None;
        }
        Some(created)
    }

    /// What the tray's sound and word tools may do to the selection: one
    /// clip with sound for Captions to start on, one title for Speak to
    /// read. Hints, not gates - both sheets open without them.
    pub(super) fn sound_tools(&self) -> (bool, bool) {
        let Some(clip) = self.sole_selection().and_then(|id| self.clip(&id)) else {
            return (false, false);
        };
        (self.clip_has_sound(clip), self.kind(clip) == Kind::Text)
    }

    /// What the selection offers the tray's picture verbs: a picture on an
    /// unlocked lane, to mirror or turn; with one clip selected, a video or
    /// a still the playhead is inside of, to freeze there; and one video
    /// or sound clip to reverse, while no reverse is running.
    pub(super) fn transform_tools(&self) -> (bool, bool, bool) {
        let at = doc_view::tick(f64::from(self.playhead));
        let sole = self.selection.len() == 1;
        let mut picture = false;
        let mut freezable = false;
        let mut reversible = false;
        for clip in self.selection.iter().filter_map(|id| self.clip(id)) {
            if self.lane_locked(clip.lane) {
                continue;
            }
            let kind = self.kind(clip);
            let video = kind == Kind::Video;
            if sole && self.reverse_jobs.is_empty() && (video || kind == Kind::Audio) {
                reversible = true;
            }
            if kind == Kind::Audio {
                continue;
            }
            picture = true;
            if sole && (video || kind == Kind::Image) && cuts(clip, at) {
                freezable = true;
            }
        }
        (picture, freezable, reversible)
    }

    /// Where a clip's sound is: whether it is a video clip whose sound is
    /// still on its picture, to take off, and whether it is a picture whose
    /// sound is off it - or that sound itself - to put back.
    pub(super) fn sound_placement(&self, clip: &Item) -> (bool, bool) {
        let detached =
            doc_view::id_of(self.doc(), clip).is_some_and(|id| !self.detached_from(id).is_empty());
        let kind = self.kind(clip);
        let video = kind == Kind::Video;
        let tied = clip
            .link
            .as_ref()
            .is_some_and(|link| link.kind == model::LinkKind::SoundOf);
        (
            video && !detached,
            (video && detached) || (kind == Kind::Audio && tied),
        )
    }

    /// Whether the clip has sound to transcribe: an audio clip, or a video
    /// clip whose file carries an audio stream. A silent video is not a
    /// sound source, however much it looks like one.
    pub(crate) fn clip_has_sound(&self, clip: &Item) -> bool {
        match self.kind(clip) {
            Kind::Audio => true,
            Kind::Video => doc_view::has_sound(self.doc(), clip),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc_view::bench::Bench;
    use concat_doc::model::MediaKind;

    #[test]
    fn delete_left_trims_each_head_up_to_the_playhead_latest_first() {
        let mut bench = Bench::new();
        let lane = bench.main_lane();
        let media = bench.add_media("a.mov", MediaKind::Video, 4.0);
        let first = bench.add_clip(media, lane, 0.0);
        let second = bench.add_clip(media, lane, 4.0);
        let at = doc_view::tick(2.0);
        let command =
            delete_to_playhead(bench.doc(), &[first, second], at, PlayheadSide::Left, false);
        // Only the first runs through the playhead.
        match command {
            Some(Command::TrimClip {
                item, edge, delta, ..
            }) => {
                assert_eq!(item, first);
                assert_eq!(edge, TrimEdge::Head);
                assert_eq!(delta, at - Tick::ZERO);
            }
            other => panic!("cut as {other:?}"),
        }
        bench.apply(&command_or_panic(delete_to_playhead(
            bench.doc(),
            &[first],
            at,
            PlayheadSide::Right,
            true,
        )));
        assert_eq!(
            bench.doc().items.get(first).unwrap().len,
            doc_view::len(2.0)
        );
        // Off the ends, nothing is cut: the second clip closed up behind
        // the first, and the playhead is at its head.
        let head = bench.doc().items.get(second).unwrap().start;
        assert_eq!(head, at);
        assert!(
            delete_to_playhead(bench.doc(), &[second], head, PlayheadSide::Left, false).is_none()
        );
    }

    fn command_or_panic(command: Option<Command>) -> Command {
        command.expect("a cut")
    }

    #[test]
    fn a_stranded_transition_is_swept_with_the_move_that_strands_it() {
        let mut bench = Bench::new();
        let lane = bench.main_lane();
        let media = bench.add_media("a.mov", MediaKind::Video, 4.0);
        let clip = bench.add_clip(media, lane, 0.0);
        let over = bench.lane(0);
        let transition = bench
            .apply(&Command::AddTransitionClip {
                start: doc_view::tick(1.0),
                len: Some(doc_view::len(1.0)),
                package: "concat.cross-fade".to_owned(),
                name: "Fade".to_owned(),
                lane: Some(over),
            })
            .created
            .and_then(|id| id.typed::<ItemId>())
            .expect("a transition");
        let away = Command::MoveClips {
            moves: vec![ClipMove {
                item: clip,
                start: doc_view::tick(10.0),
                lane: None,
            }],
        };
        assert!(bench.try_apply(&away).is_err(), "the move alone is refused");
        let swept = doc_view::sweep_strays(&bench.document, away, &[clip]);
        bench.apply(&swept);
        assert!(bench.doc().items.get(transition).is_none());
        assert_eq!(
            bench.doc().items.get(clip).unwrap().start,
            doc_view::tick(10.0)
        );
    }
}
