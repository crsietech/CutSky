// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Rendering the session to a file.
//!
//! The rendering is `concat-export`'s; what is here is the seam the window
//! uses: the session flattens itself, the window adds the destination and
//! the quality, and the one export that can run at a time reports through a
//! callback and stops through a flag.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use concat_core::Halt;
use concat_export::{ExportClip, ExportRequest, Reporter, render_on};
pub use concat_media::{ColorRange, RateMode, VideoCodec};
pub use concat_render::WgpuCompositor;

use crate::jobs::{Job, SingleFlight};
use crate::session::Session;

/// What the window decides about an export: where it goes, how good it is,
/// and any rasterised titles rejoining as image clips.
#[derive(Clone, Debug, Default)]
pub struct ExportSpec {
    /// The file to write.
    pub output: String,
    /// Constant rate factor; lower is better quality and a bigger file.
    pub crf: u8,
    /// The x264 speed/size preset name, e.g. "medium".
    pub preset: String,
    /// What to encode to.
    pub codec: VideoCodec,
    /// Ten bits a channel rather than eight.
    pub ten_bit: bool,
    /// VBR (the CRF carries the quality) or CBR (the bitrate is the
    /// target). VBR by default, so the sheet's Advanced section being off
    /// means the file is what it always was.
    pub rate_mode: concat_media::RateMode,
    /// Target bitrate in kbps, used when `rate_mode` is CBR.
    pub bitrate_kbps: u32,
    /// The levels the file is written in and tagged with. Video range,
    /// 16-235, unless the sheet's Advanced section says full.
    /// https://github.com/jub0t/Concat/issues/103
    pub color_range: ColorRange,
    /// An HDR timeline written as HDR, its own HLG or PQ, rather than
    /// tone-mapped to SDR. Nothing for an SDR timeline.
    pub hdr: bool,
}

/// One progress report: which frame of how many, in which stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    /// Frames done.
    pub frame: i64,
    /// Frames in total.
    pub total: i64,
    /// What the exporter is doing: "rendering", "mixing audio", "muxing";
    /// "rendering in software" ([`concat_export::RENDERING_IN_SOFTWARE`])
    /// when the hardware encoder stopped part way and the video is being
    /// rendered again from its first frame on the CPU, the frame count
    /// back at nothing.
    pub stage: &'static str,
}

/// The session flattened into a request the engine can render.
pub fn request(session: &Session, spec: &ExportSpec, titles: Vec<ExportClip>) -> ExportRequest {
    request_for(
        &session.document(),
        std::path::Path::new(session.path()),
        spec,
        titles,
    )
}

/// [`request`] from a copy of the edit and its folder rather than the
/// session, for a thread of the export's own: the window hands over a
/// snapshot and goes on answering while the flattening is done. The
/// frame and rate of the sequence showing; an empty request when the
/// document shows none.
pub fn request_for(
    project: &concat_doc::Document<concat_doc::model::Model>,
    project_dir: &std::path::Path,
    spec: &ExportSpec,
    titles: Vec<ExportClip>,
) -> ExportRequest {
    let showing = project.view.showing;
    let frame = showing
        .and_then(|sequence| project.sequences.get(sequence))
        .map_or_else(concat_doc::model::Frame::hd, |sequence| {
            sequence.frame.clone()
        });
    let mut clips = match showing {
        Some(sequence) => concat_export::flatten::clips(project, sequence, Some(project_dir)),
        None => Vec::new(),
    };
    clips.extend(titles);
    let resume = resume_for(project, &clips);
    let canvas = frame.canvas;
    ExportRequest {
        output: spec.output.clone(),
        width: frame.width.get(),
        height: frame.height.get(),
        rate_num: i64::from(frame.rate.num()),
        rate_den: i64::from(frame.rate.den()),
        crf: spec.crf,
        preset: spec.preset.clone(),
        codec: spec.codec,
        ten_bit: spec.ten_bit,
        rate_mode: spec.rate_mode,
        bitrate_kbps: spec.bitrate_kbps,
        color_range: spec.color_range,
        color_space: concat_export::ColorSpace::of(&frame.color),
        hdr: spec.hdr,
        canvas: [canvas.r, canvas.g, canvas.b, canvas.a],
        clips,
        effect_time_offset: 0.0,
        resume,
    }
}

/// Like [`request_for`], for a chosen subset of the showing sequence's
/// items (`only`): the selected clips alone, shifted so the earliest
/// starts at zero while keeping the timeline's frame grid and effect clock
/// via `effect_time_offset`, and padded up to whole frames so the end of
/// the selection is never clipped short.
///
/// The lane's hide and mute are not baked in — each selected clip renders
/// visibly with its own mute — and `resume` is `None` so a subset export
/// never collides with a full timeline's parts cache.
pub fn request_for_selection(
    project: &concat_doc::Document<concat_doc::model::Model>,
    project_dir: &std::path::Path,
    spec: &ExportSpec,
    titles: Vec<(concat_doc::model::ItemId, ExportClip)>,
    only: &[concat_doc::model::ItemId],
) -> ExportRequest {
    let showing = project.view.showing;
    let frame = showing
        .and_then(|sequence| project.sequences.get(sequence))
        .map_or_else(concat_doc::model::Frame::hd, |sequence| {
            sequence.frame.clone()
        });
    let mut clips = Vec::new();
    let mut origin = 0.0;
    if let Some(sequence) = showing {
        let lanes: Vec<_> = project.lanes.index().of(sequence).map(|(id, _)| id).collect();
        let selected: Vec<_> = only
            .iter()
            .filter_map(|id| {
                let item = project.items.get(*id)?;
                lanes.contains(&item.lane).then_some((*id, item))
            })
            .collect();
        if let Some(from) = selected.iter().map(|(_, item)| item.start).min() {
            origin = from.display_seconds();
            // Pair each flattened clip with the item it came from so a
            // clip's own mute is preserved while lane hide/mute are not
            // baked into an explicit clip export.
            for (id, item) in &selected {
                let single = [*id];
                let flattened = concat_export::flatten::clips_of(
                    project,
                    sequence,
                    Some(&single),
                    Some(project_dir),
                );
                for mut clip in flattened {
                    clip.start -= origin;
                    clip.hidden = false;
                    clip.muted = item.sound.muted;
                    clips.push(clip);
                }
            }
            // Keep only painted title/shape clips that belong to `only`.
            for (id, mut clip) in titles {
                if only.contains(&id) {
                    clip.start -= origin;
                    clip.hidden = false;
                    clips.push(clip);
                }
            }
            // Pad up to the next whole frame so the exported file reaches
            // the end of the selection regardless of tick alignment.
            if let Some(to) = selected.iter().map(|(_, item)| item.start + item.len).max() {
                let ticks = i128::from((to - from).get());
                let num = i128::from(frame.rate.num());
                let den = i128::from(frame.rate.den()).max(1);
                let (covered, per_frame) = (
                    ticks * num,
                    i128::from(concat_doc::TICKS_PER_SECOND) * den,
                );
                if covered > 0 && covered % per_frame != 0 {
                    let frames = covered / per_frame + 1;
                    let padded = (frames * den) as f64 / num as f64;
                    let top = clips.iter().map(|clip| clip.track + 1).max().unwrap_or(0);
                    clips.push(ExportClip {
                        hidden: true,
                        muted: true,
                        volume: 0.0,
                        has_audio: Some(false),
                        ..ExportClip::blank(concat_export::ClipKind::Layer, 0.0, padded, top)
                    });
                }
            }
        }
    }
    let canvas = frame.canvas;
    ExportRequest {
        output: spec.output.clone(),
        width: frame.width.get(),
        height: frame.height.get(),
        rate_num: i64::from(frame.rate.num()),
        rate_den: i64::from(frame.rate.den()),
        crf: spec.crf,
        preset: spec.preset.clone(),
        codec: spec.codec,
        ten_bit: spec.ten_bit,
        rate_mode: spec.rate_mode,
        bitrate_kbps: spec.bitrate_kbps,
        color_range: spec.color_range,
        color_space: concat_export::ColorSpace::of(&frame.color),
        hdr: spec.hdr,
        canvas: [canvas.r, canvas.g, canvas.b, canvas.a],
        clips,
        effect_time_offset: origin,
        resume: None,
    }
}

/// What the edit is, so an export of it that stops is taken up where it
/// stopped (see `concat_export::parts`): the project as it would be saved,
/// and every file its clips read by size and time of change, so a file
/// replaced under the same name is not taken for the one already drawn.
/// None when the project will not write, and the export starts over.
fn resume_for(
    project: &concat_doc::Document<concat_doc::model::Model>,
    clips: &[ExportClip],
) -> Option<concat_export::parts::Resume> {
    let mut text = concat_doc::file::write(project);
    let mut paths: Vec<&str> = clips.iter().map(|clip| clip.path.as_str()).collect();
    paths.sort_unstable();
    paths.dedup();
    for path in paths {
        let stamp = std::fs::metadata(path)
            .map(|meta| (meta.len(), meta.modified().ok()))
            .ok();
        text.push_str(&format!("\n{path} {stamp:?}"));
    }
    Some(concat_export::parts::Resume {
        key: concat_export::parts::digest(&text),
        ..Default::default()
    })
}

/// Renders `request` and returns the path written, reporting through
/// `progress` and stopping at the next frame once `cancel` is set, which
/// ends it with [`Halt::Cancelled`]. Blocks for the whole render: run it on
/// its own thread. Draws on a device of its own; [`run_on`] draws on one
/// the caller lends.
pub fn run(
    request: &ExportRequest,
    cancel: &AtomicBool,
    progress: impl FnMut(Progress),
) -> Result<String, Halt> {
    run_on(request, None, cancel, progress)
}

/// [`run`] drawing on `compositor` where the caller has one to lend: the
/// window's, a sibling of its monitor's (see `Monitor::sibling`), so the
/// export draws on the device that has drawn the monitor all along rather
/// than opening a second one through the drivers, which on Windows laptops
/// with NVIDIA chips took the app down at the first frame (issue #202).
/// `None` draws as [`run`] does.
pub fn run_on(
    request: &ExportRequest,
    compositor: Option<WgpuCompositor>,
    cancel: &AtomicBool,
    mut progress: impl FnMut(Progress),
) -> Result<String, Halt> {
    // What a death part way through needs to be read: what was asked for,
    // which stage it was in, and how far that stage had got. The stages
    // and every quarter of one are a handful of lines an export.
    let fps = request.rate_num as f64 / request.rate_den.max(1) as f64;
    log::info!(
        "export: {}x{} {fps:.3} fps · {}{} · {} kbps · {} clips",
        request.width,
        request.height,
        request.codec.name(),
        if request.ten_bit { " 10-bit" } else { "" },
        request.bitrate_kbps,
        request.clips.len(),
    );
    let mut stage_now = "";
    let mut quarter = 0;
    let mut reached = (0, 0);
    let mut report = |frame: i64, total: i64, stage: &'static str| {
        if stage != stage_now {
            log::info!("export: {stage} · {total} frames");
            stage_now = stage;
            quarter = 0;
        }
        let now = if total > 0 { frame * 4 / total } else { 0 };
        if (1..4).contains(&now) && now > quarter {
            log::info!("export: {stage} · frame {frame} of {total}");
            quarter = now;
        }
        reached = (frame, total);
        progress(Progress {
            frame,
            total,
            stage,
        });
    };
    let result = render_on(
        request,
        compositor,
        Reporter {
            progress: &mut report,
            cancel,
        },
    );
    // How it ended, and where its time went, is the engine's own line
    // (`render_on`); this adds only how far a stopped one had got.
    if result.is_err() {
        let (frame, total) = reached;
        log::info!("export: stopped in {stage_now} at frame {frame} of {total}");
    }
    result
}

/// The slot for the one export that can run at a time - enforced, not
/// documented: a second export while one runs is refused instead of racing
/// the first for its temp files and cancel flag.
#[derive(Clone, Default)]
pub struct Exporter {
    slot: Arc<SingleFlight>,
}

impl Exporter {
    /// An idle exporter.
    pub fn new() -> Self {
        Self::default()
    }

    /// Claims the slot for a new export, whose cancel flag the render polls.
    pub fn begin(&self) -> Result<Job, String> {
        self.slot.begin("export")
    }

    /// Asks the running export to stop at the next frame. Idle is a no-op.
    pub fn cancel(&self) {
        self.slot.cancel();
    }

    /// Whether an export is running.
    pub fn is_busy(&self) -> bool {
        self.slot.is_busy()
    }
}

#[cfg(test)]
mod tests {
    use concat_doc::commands::Command;
    use concat_doc::model::{ItemId, LaneId};

    use super::{ExportSpec, request_for_selection};
    use crate::test_doc::{Doc, at, video};

    fn place(doc: &mut Doc, media: concat_doc::model::MediaId, lane: LaneId, start: f64) -> ItemId {
        doc.item(Command::AddClip {
            media,
            lane,
            start: at(start),
            ripple: false,
        })
    }

    #[test]
    fn selection_export_shifts_to_zero_and_keeps_only_picked_clips() {
        let mut doc = Doc::new();
        let sequence = doc.model().view.showing.expect("a timeline");
        let lane = doc
            .model()
            .lanes
            .index()
            .of(sequence)
            .next()
            .expect("a lane")
            .0;
        let clip_media = doc.media(video("/clip.mp4", 2.0));
        let _ignored = place(&mut doc, clip_media, lane, 0.0);
        let first = place(&mut doc, clip_media, lane, 3.0);
        let second = place(&mut doc, clip_media, lane, 7.0);
        let spec = ExportSpec {
            output: "out.mp4".into(),
            ..Default::default()
        };
        let mut title_selected = concat_export::ExportClip::blank(
            concat_export::ClipKind::Image,
            4.0,
            1.0,
            1,
        );
        title_selected.path = "title-selected.png".into();
        let mut title_ignored = concat_export::ExportClip::blank(
            concat_export::ClipKind::Image,
            1.0,
            1.0,
            1,
        );
        title_ignored.path = "title-ignored.png".into();

        let req = request_for_selection(
            &doc.0,
            std::path::Path::new("."),
            &spec,
            vec![(first, title_selected), (_ignored, title_ignored)],
            &[first, second],
        );

        assert!(req.resume.is_none(), "selection exports do not share parts cache");
        assert!((req.effect_time_offset - 3.0).abs() < 1e-6);
        assert_eq!(req.clips.len(), 3, "two picked clips + one picked title");
        assert!((req.clips[0].start - 0.0).abs() < 1e-6);
        assert!((req.clips[1].start - 4.0).abs() < 1e-6);
        assert!((req.clips[2].start - 1.0).abs() < 1e-6);
        assert_eq!(req.clips[2].path, "title-selected.png");
    }
}
