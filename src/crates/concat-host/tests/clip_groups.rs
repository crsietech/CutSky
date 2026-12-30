// SPDX-License-Identifier: AGPL-3.0-or-later
use concat_doc::{
    TICKS_PER_SECOND, Tick,
    commands::{ClipMove, Command, ItemPatch},
    model::{ItemId, MediaId},
};
use concat_doc::{
    TickLen,
    model::{Media, MediaKind, Size},
};
use concat_host::{projects, session::Session};
#[test]
fn dependent_clip_commands_keep_created_ids_through_undo_and_save() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().to_string_lossy();
    let file = |name: &str, seconds: i64| Media {
        path: scratch.path().join(name).to_string_lossy().into_owned(),
        name: name.to_owned(),
        kind: MediaKind::Video,
        size: Size::new(320, 180),
        length: TickLen::new(TICKS_PER_SECOND * seconds),
        ..Media::default()
    };
    let info = projects::create(&root, "Editor", 320, 180, 24, 1, [0, 0, 0, 255]).unwrap();
    let mut s = Session::open_info(&info).unwrap();
    let lane = s
        .document()
        .lanes
        .index()
        .of(s.showing().unwrap())
        .next()
        .unwrap()
        .0;
    let media = file("input.mp4", 1);
    let mid = s
        .apply(&Command::AddMedia { media })
        .unwrap()
        .applied
        .created
        .unwrap()
        .typed::<MediaId>()
        .unwrap();
    let first = s
        .apply(&Command::AddClip {
            media: mid,
            lane,
            start: Tick::ZERO,
            ripple: false,
        })
        .unwrap()
        .applied
        .created
        .unwrap()
        .typed::<ItemId>()
        .unwrap();
    for action in ["duplicate", "paste"] {
        let copy = s
            .apply_grouped(action, &Command::DuplicateClips { items: vec![first] })
            .unwrap()
            .applied
            .created
            .unwrap()
            .typed::<ItemId>()
            .unwrap();
        let start = Tick::new(TICKS_PER_SECOND * 2);
        s.apply_grouped(
            action,
            &Command::Batch {
                commands: vec![
                    Command::MoveClips {
                        moves: vec![ClipMove {
                            item: copy,
                            start,
                            lane: Some(lane),
                        }],
                    },
                    Command::UpdateClip {
                        item: copy,
                        patch: ItemPatch {
                            name: Some("copied".into()),
                            ..Default::default()
                        },
                    },
                ],
            },
        )
        .unwrap();
        s.end_gesture();
        assert_eq!(s.document().items.get(copy).unwrap().start, start);
        s.undo().unwrap();
        assert!(s.document().items.get(copy).is_none());
        s.redo().unwrap();
        assert_eq!(s.document().items.get(copy).unwrap().name, "copied");
        println!("{action} + undo/redo OK");
        if action == "duplicate" {
            s.undo().unwrap();
            continue;
        }
        let media = file("combined.mp4", 3);
        let id = s
            .apply_grouped("compound", &Command::AddMedia { media })
            .unwrap()
            .applied
            .created
            .unwrap()
            .typed::<MediaId>()
            .unwrap();
        let combined = s
            .apply_grouped(
                "compound",
                &Command::Batch {
                    commands: vec![
                        Command::RemoveClips {
                            items: vec![first, copy],
                            ripple: false,
                        },
                        Command::AddClip {
                            media: id,
                            lane,
                            start: Tick::ZERO,
                            ripple: false,
                        },
                    ],
                },
            )
            .unwrap()
            .applied
            .created
            .unwrap()
            .typed::<ItemId>()
            .unwrap();
        s.end_gesture();
        assert!(s.document().items.get(combined).is_some());
        s.undo().unwrap();
        assert!(
            s.document().items.get(first).is_some()
                && s.document().items.get(copy).is_some()
                && s.document().media.get(id).is_none()
        );
        s.redo().unwrap();
        s.save(None).unwrap();
        let reopened = Session::open_info(&info).unwrap();
        assert!(
            reopened.document().items.get(combined).is_some()
                && reopened.document().media.get(id).is_some()
        );
        println!("Compound {id} + undo/redo + save/reopen OK");
    }
}
