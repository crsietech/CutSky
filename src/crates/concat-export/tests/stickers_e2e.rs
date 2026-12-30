// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Concat contributors

//! End-to-end acceptance tests for Advanced AI Sticker Studio:
//! - Vertical 1080x1920 & 4K (3840x2160) export with overlapping SVG, editable text,
//!   offline procedural animated (ProRes 4444 alpha MOV), and motion-tracked keyframed stickers
//! - Trim from both sides, undo/redo, anchor pivot, group_id, and full project save/restore.

use std::sync::atomic::AtomicBool;

use concat_core::frame::Frame;
use concat_core::time::FrameRate;
use concat_doc::commands::{Applied, Command, Edge, ItemPatch, KeyProperty, run};
use concat_doc::model::{
    Ease, ItemId, Loop, Media, MediaId, MediaKind, Model, Motion, MotionOpts, Move, Size,
    StickerMeta,
};
use concat_doc::{
    Budget, Document, Entry as Step, History, Origin, TICKS_PER_SECOND, Tick, TickDur, TickLen,
    file,
};
use concat_export::{ColorSpace, ExportRequest, Reporter, flatten, render};
use concat_media::{
    DecodeOptions, Decoder, EncodeOptions, Encoder, FrameSink, FrameSource, RateMode, VideoCodec,
    probe,
};
use concat_stickers::catalog;
use concat_stickers::maker::{TextStickerSpec, build_text_sticker_svg};
use concat_stickers::procedural::{
    ExportFormat, PlaybackMode, ProceduralPreset, ProceduralSpec, export_frames, render_frames,
};
use image::{DynamicImage, Rgba, RgbaImage};

type Hist = History<Model, Command, ()>;

fn sec(s: f64) -> Tick {
    Tick::new((s * TICKS_PER_SECOND as f64).round() as i64)
}
fn dur(s: f64) -> TickDur {
    TickDur::new((s * TICKS_PER_SECOND as f64).round() as i64)
}
fn len(s: f64) -> TickLen {
    TickLen::new((s * TICKS_PER_SECOND as f64).round() as i64).unwrap()
}

fn exec(h: &mut Hist, cmd: Command) -> Applied {
    let before = h.current().clone();
    let out = run(&before, &cmd, Origin(0)).expect("command succeeds");
    if let Some(commit) = out.commit {
        let _ = h.record(commit, Step::new(vec![cmd], (), ())).unwrap();
    }
    out.applied
}

#[test]
fn vertical_1080x1920_and_4k_multi_sticker_export_and_project_roundtrip() {
    if concat_render::WgpuCompositor::new().is_none() {
        eprintln!("no GPU adapter for compositing in this environment; skipping GPU export");
        assert!(std::env::var_os("CONCAT_REQUIRE_EXPORT").is_none(), "GPU adapter unavailable");
        return;
    }

    let dir = std::env::temp_dir().join(format!("concat_stickers_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // 1. Base vertical MP4 clip (0.8s at 30fps)
    let bg_mp4 = dir.join("base_vertical.mp4");
    let Ok(mut enc) = Encoder::create(&bg_mp4, 360, 640, FrameRate::THIRTY, &EncodeOptions::default())
    else {
        assert!(std::env::var_os("CONCAT_REQUIRE_EXPORT").is_none(), "base video encoder failed to open");
        return;
    };
    let mut bg = Frame::black(360, 640);
    bg.fill([24, 24, 32, 255]);
    for _ in 0..24 {
        enc.write_frame(&bg).unwrap();
    }
    enc.finish().unwrap();

    // 2. Write built-in Viral Subscribe SVG + Editable Text Sticker SVG + Offline Procedural Animated ProRes MOV
    let svg_item = catalog::find("stk.viral.subscribe-btn").expect("viral subscribe catalog sticker");
    let svg_path = dir.join("subscribe.svg");
    std::fs::write(&svg_path, &svg_item.svg).unwrap();

    let text_svg = build_text_sticker_svg(&TextStickerSpec {
        text: "WAIT FOR IT".to_owned(),
        ..Default::default()
    });
    let text_path = dir.join("wait_text.svg");
    std::fs::write(&text_path, &text_svg).unwrap();

    let proc_sprite = DynamicImage::ImageRgba8(RgbaImage::from_pixel(64, 64, Rgba([225, 29, 72, 255])));
    let proc_spec = ProceduralSpec {
        preset: ProceduralPreset::Confetti,
        duration: 0.5,
        intensity: 1.2,
        fps: 15,
        playback: PlaybackMode::PingPong,
        transparent: true,
        size: 160,
    };
    let cancel = AtomicBool::new(false);
    let proc_frames = render_frames(&proc_sprite, &proc_spec, &cancel, &mut |_| {}).unwrap();
    let anim_mov = dir.join("confetti_anim.mov");
    export_frames(&proc_frames, proc_spec.fps, ExportFormat::ProResAlphaMov, &anim_mov).unwrap();

    // 3. Build concat_doc Document with undo/redo & trimming verification
    let mut history = History::new(Document::new(), Budget::default());
    exec(&mut history, Command::AddTimeline);

    let m_bg = exec(
        &mut history,
        Command::AddMedia {
            media: Media {
                path: bg_mp4.to_string_lossy().into_owned(),
                name: "base_vertical.mp4".to_owned(),
                kind: MediaKind::Video,
                size: Size::new(360, 640),
                length: Some(len(0.8)),
                ..Media::default()
            },
        },
    )
    .created
    .unwrap()
    .typed::<MediaId>()
    .unwrap();

    let m_svg = exec(
        &mut history,
        Command::AddMedia {
            media: Media {
                path: svg_path.to_string_lossy().into_owned(),
                name: "subscribe.svg".to_owned(),
                kind: MediaKind::Image,
                size: Size::new(560, 190),
                ..Media::default()
            },
        },
    )
    .created
    .unwrap()
    .typed::<MediaId>()
    .unwrap();

    let m_txt = exec(
        &mut history,
        Command::AddMedia {
            media: Media {
                path: text_path.to_string_lossy().into_owned(),
                name: "wait_text.svg".to_owned(),
                kind: MediaKind::Image,
                size: Size::new(640, 220),
                ..Media::default()
            },
        },
    )
    .created
    .unwrap()
    .typed::<MediaId>()
    .unwrap();

    let m_anim = exec(
        &mut history,
        Command::AddMedia {
            media: Media {
                path: anim_mov.to_string_lossy().into_owned(),
                name: "confetti_anim.mov".to_owned(),
                kind: MediaKind::Video,
                size: Size::new(160, 160),
                length: Some(len(0.5)),
                ..Media::default()
            },
        },
    )
    .created
    .unwrap()
    .typed::<MediaId>()
    .unwrap();

    exec(&mut history, Command::AddClipAtFirstFree { media: m_bg, start: sec(0.0) });
    let i_svg = exec(&mut history, Command::AddClipAtFirstFree { media: m_svg, start: sec(0.0) })
        .created
        .unwrap()
        .typed::<ItemId>()
        .unwrap();
    let i_txt = exec(&mut history, Command::AddClipAtFirstFree { media: m_txt, start: sec(0.0) })
        .created
        .unwrap()
        .typed::<ItemId>()
        .unwrap();
    let i_anim = exec(&mut history, Command::AddClipAtFirstFree { media: m_anim, start: sec(0.0) })
        .created
        .unwrap()
        .typed::<ItemId>()
        .unwrap();

    // Trim SVG sticker from both sides then undo/redo to verify synchronization
    exec(
        &mut history,
        Command::TrimClip {
            item: i_svg,
            edge: Edge::Head,
            delta: dur(0.1),
            ripple: false,
        },
    );
    history.undo().unwrap();
    history.redo().unwrap();
    exec(
        &mut history,
        Command::TrimClip {
            item: i_svg,
            edge: Edge::Tail,
            delta: dur(-0.1),
            ripple: false,
        },
    );

    // Configure In/Out/Loop MotionOpts, Anchor pivot, Group ID, Keyframes & Motion Tracking keys
    exec(
        &mut history,
        Command::UpdateClip {
            item: i_svg,
            patch: ItemPatch {
                anchor_x: Some(0.0),
                anchor_y: Some(0.5),
                motion: Some(Motion {
                    enter: Some(Move { name: "elastic".to_owned(), len: len(0.2) }),
                    exit: Some(Move { name: "glitch".to_owned(), len: len(0.15) }),
                    repeat: Some(Loop { name: "bounce".to_owned(), lap: len(0.3), amount: 1.0 }),
                    enter_opts: MotionOpts { easing: "elastic".to_owned(), ..Default::default() },
                    ..Default::default()
                }),
                sticker: Some(Some(StickerMeta {
                    sticker_id: svg_item.id.clone(),
                    group_id: Some("grp-e2e".to_owned()),
                    ..Default::default()
                })),
                ..Default::default()
            },
        },
    );

    // Keyframed text sticker
    for (prop, at, val) in [
        (KeyProperty::OffsetY, sec(0.0), -0.35),
        (KeyProperty::OffsetY, sec(0.5), -0.15),
        (KeyProperty::Scale, sec(0.0), 0.35),
        (KeyProperty::Scale, sec(0.5), 0.55),
    ] {
        exec(
            &mut history,
            Command::SetClipKey {
                item: i_txt,
                property: prop,
                at,
                value: val,
                ease: Ease::LINEAR,
            },
        );
    }

    // Tracked animated procedural sticker with loop wrap 0.5s
    exec(
        &mut history,
        Command::UpdateClip {
            item: i_anim,
            patch: ItemPatch {
                sticker: Some(Some(StickerMeta {
                    sticker_id: "stk.proc.confetti".to_owned(),
                    tracking_target: "face".to_owned(),
                    loop_duration: Some(0.5),
                    group_id: Some("grp-e2e".to_owned()),
                    ..Default::default()
                })),
                ..Default::default()
            },
        },
    );
    for (t, x, y) in [(0.0, -0.15, -0.1), (0.25, 0.05, 0.0), (0.5, 0.15, 0.08)] {
        exec(
            &mut history,
            Command::SetClipKey {
                item: i_anim,
                property: KeyProperty::OffsetX,
                at: sec(t),
                value: x,
                ease: Ease::LINEAR,
            },
        );
        exec(
            &mut history,
            Command::SetClipKey {
                item: i_anim,
                property: KeyProperty::OffsetY,
                at: sec(t),
                value: y,
                ease: Ease::LINEAR,
            },
        );
    }

    // 4. Project save & reopen roundtrip verification
    let proj_file = dir.join("sticker_test.concat");
    let json_text = file::write(history.current());
    std::fs::write(&proj_file, &json_text).unwrap();
    let read_back = std::fs::read(&proj_file).unwrap();
    let opened = file::read(&read_back).expect("reopens saved project");
    let model: &Model = opened.document.tables();
    let restored_svg = model.items.get(i_svg).expect("svg sticker restored");
    assert_eq!(restored_svg.picture.anchor_y, 0.5);
    assert_eq!(
        restored_svg.picture.sticker.as_ref().and_then(|s| s.group_id.as_deref()),
        Some("grp-e2e")
    );
    assert_eq!(restored_svg.picture.motion.enter.as_ref().unwrap().name, "elastic");

    let seq = model.view.showing.unwrap();
    let clips = flatten::clips(model, seq, Some(&dir));
    assert_eq!(clips.len(), 4);

    let codec = VideoCodec::H264;
    if !codec.available() {
        eprintln!("H264 encoder unavailable in FFmpeg; skipping MP4 export step");
        assert!(std::env::var_os("CONCAT_REQUIRE_EXPORT").is_none(), "H.264 unavailable");
        return;
    }

    // 5. Real 1080x1920 Vertical Export
    let out_vertical = dir.join("final_1080x1920.mp4");
    let cancel_exp = AtomicBool::new(false);
    let mut prog = |_: i64, _: i64, _: &'static str| {};
    render(
        &ExportRequest {
            canvas: [0, 0, 0, 255],
            output: out_vertical.to_string_lossy().into_owned(),
            width: 1080,
            height: 1920,
            rate_num: 30,
            rate_den: 1,
            crf: 26,
            preset: "ultrafast".into(),
            codec,
            ten_bit: false,
            rate_mode: RateMode::Vbr,
            bitrate_kbps: 4000,
            color_range: concat_media::ColorRange::Limited,
            color_space: ColorSpace::Sdr,
            hdr: false,
            effect_time_offset: 0.0,
            clips: clips.clone(),
            resume: None,
        },
        Reporter { progress: &mut prog, cancel: &cancel_exp },
    )
    .expect("1080x1920 vertical sticker export succeeds");
    let info_v = probe(&out_vertical).expect("probes 1080x1920 output");
    let vs_v = info_v.video.expect("video stream");
    assert_eq!((vs_v.width, vs_v.height), (1080, 1920));
    let mut dec = Decoder::open(&out_vertical, &DecodeOptions::default()).unwrap();
    let frame_v = dec.next_frame().unwrap().unwrap();
    assert_eq!((frame_v.width(), frame_v.height()), (1080, 1920));

    // 6. Real 4K (3840x2160) Multi-Sticker Export
    let out_4k = dir.join("final_4k_3840x2160.mp4");
    render(
        &ExportRequest {
            canvas: [0, 0, 0, 255],
            output: out_4k.to_string_lossy().into_owned(),
            width: 3840,
            height: 2160,
            rate_num: 30,
            rate_den: 1,
            crf: 28,
            preset: "ultrafast".into(),
            codec,
            ten_bit: false,
            rate_mode: RateMode::Vbr,
            bitrate_kbps: 8000,
            color_range: concat_media::ColorRange::Limited,
            color_space: ColorSpace::Sdr,
            hdr: false,
            effect_time_offset: 0.0,
            clips,
            resume: None,
        },
        Reporter { progress: &mut prog, cancel: &cancel_exp },
    )
    .expect("4K 3840x2160 multi-sticker export succeeds");
    let info_4k = probe(&out_4k).expect("probes 4K output");
    let vs_4k = info_4k.video.expect("video stream");
    assert_eq!((vs_4k.width, vs_4k.height), (3840, 2160));

    let mut dec = Decoder::open(&out_4k, &DecodeOptions::default()).unwrap();
    let frame = dec.next_frame().unwrap().expect("4K file must decode");
    assert_eq!((frame.width(), frame.height()), (3840, 2160));
    drop(dec);
    let _ = std::fs::remove_dir_all(&dir);
}
