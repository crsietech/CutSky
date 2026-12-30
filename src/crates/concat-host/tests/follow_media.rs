// SPDX-License-Identifier: AGPL-3.0-or-later
//! Run against a directory of short test clips. Keep the output for pixel checks.
use concat_host::{
    face_filters::{FaceFilter, render},
    object_tools::{Follow, Tool, render_cropped, render_follow},
};
use std::{path::PathBuf, sync::atomic::AtomicBool};
fn root() -> PathBuf {
    PathBuf::from(std::env::var_os("CONCAT_FOLLOW_QA").unwrap())
}

#[test]
#[ignore = "requires face.mp4 (frontal portrait and audio)"]
fn face_effects_and_follow() {
    let d = root();
    let src = d.join("face.mp4");
    let cancel = AtomicBool::new(false);
    let mut failures = vec![];
    for filter in [
        FaceFilter::Smooth,
        FaceFilter::Whiten,
        FaceFilter::Beauty,
        FaceFilter::Blur,
        FaceFilter::Spotlight,
        FaceFilter::Eyes,
        FaceFilter::EyeContact,
    ] {
        let out = d.join(format!("{filter:?}.mp4"));
        let result = render(&src, 0., 0.5, filter, &out, &cancel, &mut |_| {});
        eprintln!("{filter:?} {result:?}");
        if let Err(err) = result {
            if filter != FaceFilter::EyeContact || !err.to_string().contains("No correctable gaze")
            {
                failures.push(format!("{filter:?}"));
            }
        } else {
            assert!(concat_media::probe(&out).unwrap().audio.is_some());
        }
    }
    for (name, kind) in [("follow", Follow::Face), ("eye", Follow::Eyes)] {
        render_follow(
            &src,
            0.,
            0.5,
            &d.join(format!("{name}.mp4")),
            kind,
            None,
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
#[ignore = "requires move.mp4 with two moving patches and no face"]
fn track_and_reject_missing_face() {
    let d = root();
    let src = d.join("move.mp4");
    let cancel = AtomicBool::new(false);
    let bad = d.join("absent.mp4");
    assert!(render_follow(&src, 0., 1., &bad, Follow::Face, None, &cancel, &mut |_| {}).is_err());
    assert!(!bad.exists());
    render_follow(
        &src,
        0.,
        1.,
        &d.join("point.mp4"),
        Follow::Point(136. / 320., 0.5),
        None,
        &cancel,
        &mut |_| {},
    )
    .unwrap();
    render_cropped(
        &src,
        0.,
        1.,
        &d.join("regions.mov"),
        Tool::Subjects {
            points: vec![(125. / 320., 0.5), (239. / 320., 40. / 180.)],
            erase: vec![],
            cut: true,
            tolerance: 45.,
            ai: false,
        },
        None,
        &mut |_| {},
    )
    .unwrap();

    use concat_media::{DecodeOptions, Decoder, FrameSource};
    let mut point =
        Decoder::open(d.join("point.mp4"), &DecodeOptions::default().in_software()).unwrap();
    let mut regions = Decoder::open(
        d.join("regions.mov"),
        &DecodeOptions::default().in_software(),
    )
    .unwrap();
    for i in 0..24 {
        let f = point.next_frame().unwrap().unwrap();
        let red: Vec<_> = (0..320)
            .filter(|&x| {
                let px = f.pixel(x, 90).unwrap();
                px[0] > 170 && px[1] < 140
            })
            .collect();
        assert!(red.len() > 20);
        let center = red.iter().sum::<u32>() as f32 / red.len() as f32;
        assert!(
            (center - 159.5).abs() < 2.0,
            "frame {i} lost point at {center}"
        );
        let f = regions.next_frame().unwrap().unwrap();
        assert!(f.pixel(125 + i * 2, 90).unwrap()[3] > 128);
        assert!(f.pixel(239 - i, 40).unwrap()[3] > 128);
        assert!(f.pixel(10, 10).unwrap()[3] < 16);
    }
}

#[test]
#[ignore = "requires the two-patch clip generated with scripts/follow_fixture.py"]
fn visible_crop_does_not_restore_the_second_subject() {
    use concat_media::{DecodeOptions, Decoder, FrameSource};
    let d = root();
    let out = d.join("crop.mov");
    let crop = concat_doc::model::Crop {
        left: 0.,
        top: 0.,
        right: 0.375,
        bottom: 0.,
    };
    render_cropped(
        &d.join("move.mp4"),
        0.,
        1.,
        &out,
        Tool::Subjects {
            points: vec![(125. / 200., 0.5)],
            erase: vec![],
            cut: true,
            tolerance: 45.,
            ai: false,
        },
        Some(crop),
        &mut |_| {},
    )
    .unwrap();
    let mut decoder = Decoder::open(out, &DecodeOptions::default().in_software()).unwrap();
    for i in 0..24 {
        let f = decoder.next_frame().unwrap().unwrap();
        assert!(f.pixel(125 + i * 2, 90).unwrap()[3] > 128);
        assert!(f.pixel(239 - i, 40).unwrap()[3] < 16);
    }
}
