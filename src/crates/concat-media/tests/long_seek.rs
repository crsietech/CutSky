// SPDX-License-Identifier: AGPL-3.0-or-later
use concat_core::time::Rational;
use concat_media::{DecodeOptions, Decoder, FrameSource, SeekableSource, probe};

#[test]
#[ignore = "set CONCAT_LONG_VIDEO to an A/V clip at least ten minutes long"]
fn long_video_back_and_forth() {
    let path = std::env::var_os("CONCAT_LONG_VIDEO").unwrap();
    let info = probe(&path).unwrap();
    assert!(info.duration.unwrap() >= Rational::from_int(600));
    assert!(info.audio.is_some());
    let video = info.require_video().unwrap();
    let mut decoder = Decoder::open(&path, &DecodeOptions::default()).unwrap();
    for second in [0, 598, 30, 480, 2, 300, 0] {
        let at = Rational::from_int(second);
        decoder.seek(at).unwrap();
        let frame = decoder.next_frame().unwrap().expect("frame after seek");
        assert_eq!((frame.width(), frame.height()), (video.width, video.height));
        let pos = decoder.position().unwrap();
        assert!(
            pos >= at - Rational::new(1, 10) && pos <= at + Rational::new(1, 10),
            "seek to {second}s landed at {pos:?}"
        );
    }
}
