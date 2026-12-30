// SPDX-License-Identifier: AGPL-3.0-or-later
use concat_doc::{
    Tick,
    model::{BrushTool, Stroke, Subject},
};
use concat_host::{Brushes, RegionRequest};
use concat_vision::{Mask, MaskStore, strokes};
use std::path::PathBuf;

#[test]
#[ignore = "requires scripts/follow_fixture.py output and the two packaged SlimSAM models"]
fn add_and_remove_in_project_relative_media() {
    let project = PathBuf::from(std::env::var_os("CONCAT_SELECT_QA").unwrap());
    let brushes = Brushes::new(&project);
    let mut edits = Vec::new();
    let mut regions = Vec::new();
    for (tool, x, y) in [
        (BrushTool::SmartBrush, 136., 90.),
        (BrushTool::SmartEraser, 239., 40.),
    ] {
        let request = RegionRequest {
            project: project.clone(),
            media_path: "move.mp4".into(),
            media_size: (320, 180),
            still: false,
            subject: Subject::Auto,
            ranges: vec![(0., 0.21)],
            stroke: Stroke {
                at: Some(Tick::ZERO),
                tool,
                size: 0.04,
                points: vec![[x / 320., y / 180.]],
            },
        };
        brushes.read(&request, &mut |_| {}).unwrap();
        assert!(!request.outstanding());
        regions.push(MaskStore::open(&request.dir()));
        edits.push(request.stroke);
    }
    let mut auto = Mask::filled(320, 180, 0);
    for y in 29..51 {
        auto.bytes_mut()[y * 320 + 228..y * 320 + 250].fill(255);
    }
    for at in [0., 0.1] {
        let result = strokes::paint(&auto, &edits, 320. / 180., &|stroke| {
            regions[usize::from(stroke.tool == BrushTool::SmartEraser)].mask_at(at)
        });
        assert_eq!(result.at(136, 90), 255);
        assert_eq!(result.at(239, 40), 0);
        assert_eq!(result.at(30, 30), 0);
    }
}
