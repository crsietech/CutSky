// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors
//! Gestures in flight: drags, trims and moves, previewed on the echo.
//!
//! A drag on the lanes is previewed by making the edit it would end in on
//! the document as it stands, without recording it: the echo is what the
//! release would leave, by the same rules, so where a clip is drawn is
//! where it lands.

use super::*;

/// How far a pressed clip must travel before it moves or trims.
const DRAG_DEAD_ZONE: f32 = 4.0;

fn in_dead_zone(seconds: f32, pixels: f32, seconds_per_pixel: f32) -> bool {
    seconds.abs() / seconds_per_pixel.max(f32::EPSILON) < DRAG_DEAD_ZONE
        && pixels.abs() < DRAG_DEAD_ZONE
}

/// Every start moved by one shift, held so the earliest is not before
/// zero: the group keeps its shape against the start of the timeline.
fn shifted_starts(starts: &[Tick], shift: TickDur) -> Vec<Tick> {
    let earliest = starts.iter().copied().min().unwrap_or(Tick::ZERO);
    let shift = shift.max(Tick::ZERO - earliest);
    starts.iter().map(|start| *start + shift).collect()
}

/// One command as itself, several as one batch: one undo step either way.
fn one_or_batch(mut commands: Vec<Command>) -> Command {
    if commands.len() == 1 {
        commands.remove(0)
    } else {
        Command::Batch { commands }
    }
}

/// How far, on screen, a clip dragged into a neighbour still rests against
/// it on the lane under the pointer before it is lifted to the lane above.
const REST_PIXELS: f32 = 24.0;

/// How near a lifted clip must come back before it rests on the lane again:
/// less than `REST_PIXELS`, so the edge between the two cannot flicker.
const SETTLE_PIXELS: f32 = 12.0;

/// Where a dragged clip whose span on its lane is taken rests instead: at
/// `free`, the nearest start there that fits, when that is within reach of
/// where the pointer `wanted` it, measured on screen. `None` when it is too
/// far, and the clip is lifted to the lane above by the document's rule.
/// A clip pushed a hair into its neighbour stays on its lane (#943, #961).
fn resting_start(wanted: Tick, free: Tick, seconds_per_pixel: f32, lifted: bool) -> Option<Tick> {
    let away = doc_view::dur_secs(free - wanted).abs() as f32 / seconds_per_pixel.max(f32::EPSILON);
    let reach = if lifted { SETTLE_PIXELS } else { REST_PIXELS };
    (away <= reach).then_some(free)
}

/// Row change for a vertical drag delta `pixels`, holding `0` inside a
/// sticky deadband so horizontal single-lane adjustments never hop onto
/// neighbouring thin tracks from small pointer drift.
fn sticky_row_delta(lanes: &[f32], anchor_row: i32, pixels: f32) -> i32 {
    if lanes.is_empty() {
        return 0;
    }
    let current_h = lanes
        .get(anchor_row.max(0) as usize)
        .copied()
        .unwrap_or(52.0);
    let vertical_deadband = (current_h * 0.65).max(28.0);
    if pixels.abs() < vertical_deadband {
        return 0;
    }
    nearest_row(lanes, row_top(lanes, anchor_row) + pixels) - anchor_row
}

/// Plans horizontal same-lane moves for `before` (`rows == 0`) without
/// jumping clips onto upper tracks. When `magnetic || free_position`,
/// dragging forward/backward pushes or swaps neighbours cleanly on the same
/// lane; otherwise clips glide between gaps and stop against neighbours on
/// their own lane.
fn plan_single_lane_moves(
    doc: &Doc,
    before: &[(ItemId, Item)],
    shift: TickDur,
    magnetic: bool,
    free_position: bool,
) -> (Vec<ClipMove>, Option<bool>) {
    let ids: Vec<ItemId> = before.iter().map(|(id, _)| *id).collect();
    let starts: Vec<Tick> = before.iter().map(|(_, item)| item.start).collect();
    let earliest = starts.iter().copied().min().unwrap_or(Tick::ZERO);
    let applied_shift = shift.max(Tick::ZERO - earliest);
    let targets: Vec<Tick> = starts.iter().map(|s| *s + applied_shift).collect();

    if before
        .iter()
        .zip(&targets)
        .all(|((_, item), start)| doc_view::is_free(doc, item.lane, *start, item.len, &ids))
    {
        let moves = before
            .iter()
            .zip(targets)
            .map(|((id, item), start)| ClipMove {
                item: *id,
                start,
                lane: Some(item.lane),
            })
            .collect();
        return (moves, Some(false));
    }

    if !magnetic && !free_position {
        if let [only] = before {
            let free = doc_view::nearest_free_start(
                doc,
                only.1.lane,
                targets[0],
                only.1.len,
                &ids,
            );
            return (
                vec![ClipMove {
                    item: only.0,
                    start: free,
                    lane: Some(only.1.lane),
                }],
                Some(false),
            );
        }
        // Keep multi-clip / grouped selection aligned together on its lanes.
        let mut candidates = vec![TickDur::ZERO];
        for (_, item) in before {
            for (uid, u) in doc_view::on_lane(doc, item.lane) {
                if ids.contains(&uid) {
                    continue;
                }
                let u_end = doc_view::end(u);
                candidates.push(u.start - doc_view::end(item));
                candidates.push(u_end - item.start);
            }
        }
        let min_shift = Tick::ZERO - earliest;
        let best = candidates
            .into_iter()
            .filter(|s| {
                *s >= min_shift
                    && ((applied_shift >= TickDur::ZERO && *s >= TickDur::ZERO && *s <= applied_shift)
                        || (applied_shift < TickDur::ZERO && *s <= TickDur::ZERO && *s >= applied_shift))
            })
            .filter(|s| {
                before.iter().all(|(_, item)| {
                    doc_view::is_free(doc, item.lane, item.start + *s, item.len, &ids)
                })
            })
            .min_by_key(|s| (applied_shift - *s).get().unsigned_abs())
            .unwrap_or(TickDur::ZERO);
        let moves = before
            .iter()
            .map(|(id, item)| ClipMove {
                item: *id,
                start: item.start + best,
                lane: Some(item.lane),
            })
            .collect();
        return (moves, Some(false));
    }

    // Magnetic / free single-line push & reorder per lane.
    let mut lanes: Vec<LaneId> = Vec::new();
    for (_, item) in before {
        if !lanes.contains(&item.lane) {
            lanes.push(item.lane);
        }
    }
    let mut all_moves: Vec<ClipMove> = Vec::new();
    for lane in lanes {
        let mut lane_moving: Vec<(ItemId, &Item, Tick)> = before
            .iter()
            .zip(&targets)
            .filter(|((_, item), _)| item.lane == lane)
            .map(|((id, item), start)| (*id, item, *start))
            .collect();
        lane_moving.sort_by_key(|(_, item, _)| item.start);
        if lane_moving
            .iter()
            .all(|(_, item, start)| doc_view::is_free(doc, lane, *start, item.len, &ids))
        {
            for (id, _, start) in lane_moving {
                all_moves.push(ClipMove {
                    item: id,
                    start,
                    lane: Some(lane),
                });
            }
            continue;
        }
        let unselected: Vec<(ItemId, &Item)> = doc_view::on_lane(doc, lane)
            .filter(|(uid, _)| !ids.contains(uid))
            .collect();
        solve_lane_magnetic_or_free(lane, &lane_moving, &unselected, applied_shift, &mut all_moves);
    }
    (all_moves, Some(false))
}

fn solve_lane_magnetic_or_free(
    lane: LaneId,
    moving: &[(ItemId, &Item, Tick)],
    unselected: &[(ItemId, &Item)],
    applied_shift: TickDur,
    out: &mut Vec<ClipMove>,
) {
    let m_from = moving.iter().map(|(_, _, st)| *st).min().unwrap_or(Tick::ZERO);
    let m_to = moving
        .iter()
        .map(|(_, it, st)| *st + it.len)
        .max()
        .unwrap_or(Tick::ZERO);
    let orig_first = moving.first().map(|(_, it, _)| it.start).unwrap_or(Tick::ZERO);

    let overlaps_moving = |u_start: Tick, u_end: Tick, targets: &[(ItemId, Tick, TickLen)]| {
        targets
            .iter()
            .any(|(_, st, len)| *st < u_end && (*st + *len) > u_start)
    };

    if applied_shift >= TickDur::ZERO {
        let mut target_rects: Vec<(ItemId, Tick, TickLen)> =
            moving.iter().map(|(id, it, st)| (*id, *st, it.len)).collect();
        let colliding: Vec<&(ItemId, &Item)> = unselected
            .iter()
            .filter(|(_, u)| overlaps_moving(u.start, doc_view::end(u), &target_rects))
            .collect();

        // If the whole dragged selection started before the first colliding clip
        // and its leading edge moved past that clip's midpoint, reorder past it
        // (and any contiguous earlier passed clips) on the same lane.
        if let Some((_, pivot)) = colliding.first()
            && moving.iter().all(|(_, it, _)| doc_view::end(it) <= pivot.start)
            && m_from >= pivot.start + TickDur::new(pivot.len.get() / 2)
        {
            let mut passed: Vec<(ItemId, Tick, Tick)> = Vec::new();
            let mut cursor = orig_first;
            for (uid, u) in unselected {
                let u_end = doc_view::end(u);
                if u_end <= orig_first {
                    continue;
                }
                let u_mid = u.start + TickDur::new(u.len.get() / 2);
                if m_from >= u_mid && overlaps_moving(u.start, u_end, &[(moving[0].0, orig_first, (m_from - orig_first).to_len().unwrap_or(u.len))])
                    || (u.start >= pivot.start && m_from >= u_mid)
                {
                    let new_start = cursor;
                    cursor = new_start + u.len;
                    passed.push((*uid, new_start, cursor));
                }
            }
            if !passed.is_empty() {
                let shift_after = cursor.max(m_from) - m_from;
                target_rects = moving
                    .iter()
                    .map(|(id, it, st)| (*id, *st + shift_after, it.len))
                    .collect();
                for (id, st, _) in &target_rects {
                    out.push(ClipMove {
                        item: *id,
                        start: *st,
                        lane: Some(lane),
                    });
                }
                let mut prev_end = Tick::ZERO;
                for (uid, u) in unselected {
                    if let Some((_, pst, pend)) = passed.iter().find(|(pid, _, _)| pid == uid) {
                        out.push(ClipMove {
                            item: *uid,
                            start: *pst,
                            lane: Some(lane),
                        });
                        prev_end = *pend;
                        continue;
                    }
                    let u_end = doc_view::end(u);
                    if u_end <= orig_first {
                        prev_end = u_end;
                        continue;
                    }
                    let mut st = u.start.max(prev_end);
                    for (_, mst, mlen) in &target_rects {
                        let mend = *mst + *mlen;
                        if st < mend && st + u.len > *mst {
                            st = mend;
                        }
                    }
                    if st != u.start {
                        out.push(ClipMove {
                            item: *uid,
                            start: st,
                            lane: Some(lane),
                        });
                    }
                    prev_end = st + u.len;
                }
                return;
            }
        }

        // Push forward: keep moving clips at their target times and cascade any
        // colliding downstream unselected clips right on the same lane.
        for (id, st, _) in &target_rects {
            out.push(ClipMove {
                item: *id,
                start: *st,
                lane: Some(lane),
            });
        }
        let mut prev_end = Tick::ZERO;
        for (uid, u) in unselected {
            let u_end = doc_view::end(u);
            if u_end <= m_from && !overlaps_moving(u.start, u_end, &target_rects) {
                prev_end = u_end;
                continue;
            }
            let mut st = u.start.max(prev_end);
            for (_, mst, mlen) in &target_rects {
                let mend = *mst + *mlen;
                if st < mend && st + u.len > *mst {
                    st = mend;
                }
            }
            if st != u.start {
                out.push(ClipMove {
                    item: *uid,
                    start: st,
                    lane: Some(lane),
                });
            }
            prev_end = st + u.len;
        }
        return;
    }

    // Moving left (applied_shift < 0): try sliding overlapping earlier clips left
    // into slack before Tick::ZERO; if blocked, either swap past midpoint or stop flush.
    let mut u_starts: Vec<Tick> = unselected.iter().map(|(_, u)| u.start).collect();
    let mut right_edge = m_from;
    let mut left_ok = true;
    for idx in (0..unselected.len()).rev() {
        let (_, u) = unselected[idx];
        if u.start >= orig_first && u.start + u.len > m_to {
            continue;
        }
        if doc_view::end(u) <= orig_first || overlaps_moving(u.start, doc_view::end(u), &moving.iter().map(|(id, it, st)| (*id, *st, it.len)).collect::<Vec<_>>()) {
            let desired_max_end = right_edge;
            if u_starts[idx] + u.len > desired_max_end {
                let needed_start = desired_max_end - u.len.dur();
                if needed_start < Tick::ZERO {
                    left_ok = false;
                    break;
                }
                u_starts[idx] = needed_start;
            }
            right_edge = u_starts[idx];
        }
    }
    if left_ok {
        for (id, _, st) in moving {
            out.push(ClipMove {
                item: *id,
                start: *st,
                lane: Some(lane),
            });
        }
        for (idx, (uid, u)) in unselected.iter().enumerate() {
            if u_starts[idx] != u.start {
                out.push(ClipMove {
                    item: *uid,
                    start: u_starts[idx],
                    lane: Some(lane),
                });
            }
        }
        return;
    }

    // Blocked at timeline start: either swap before the collided left clip when dragged
    // past its midpoint, or stop flush at its end so nothing jumps onto upper tracks.
    let target_rects: Vec<(ItemId, Tick, TickLen)> =
        moving.iter().map(|(id, it, st)| (*id, *st, it.len)).collect();
    if let Some((_, blocker)) = unselected
        .iter()
        .rev()
        .find(|(_, u)| doc_view::end(u) <= orig_first && overlaps_moving(u.start, doc_view::end(u), &target_rects))
    {
        let b_mid = blocker.start + TickDur::new(blocker.len.get() / 2);
        if m_from < b_mid {
            let swap_shift = blocker.start - orig_first;
            let swapped: Vec<(ItemId, Tick, TickLen)> = moving
                .iter()
                .map(|(id, it, _)| (*id, it.start + swap_shift, it.len))
                .collect();
            for (id, st, _) in &swapped {
                out.push(ClipMove {
                    item: *id,
                    start: *st,
                    lane: Some(lane),
                });
            }
            let mut prev_end = swapped
                .iter()
                .map(|(_, st, len)| *st + *len)
                .max()
                .unwrap_or(blocker.start);
            for (uid, u) in unselected {
                if doc_view::end(u) <= blocker.start {
                    continue;
                }
                let mut st = u.start.max(prev_end);
                for (_, mst, mlen) in &swapped {
                    let mend = *mst + *mlen;
                    if st < mend && st + u.len > *mst {
                        st = mend;
                    }
                }
                if st != u.start {
                    out.push(ClipMove {
                        item: *uid,
                        start: st,
                        lane: Some(lane),
                    });
                }
                prev_end = st + u.len;
            }
        } else {
            let flush_shift = doc_view::end(blocker) - orig_first;
            for (id, it, _) in moving {
                out.push(ClipMove {
                    item: *id,
                    start: it.start + flush_shift,
                    lane: Some(lane),
                });
            }
        }
    } else {
        for (id, it, _) in moving {
            out.push(ClipMove {
                item: *id,
                start: it.start,
                lane: Some(lane),
            });
        }
    }
}

impl Studio {
    // ── gestures ──

    /// A press resolves the selection before anything moves, so a drag that
    /// starts on an already-selected clip carries the whole set.
    pub fn clip_pressed(&mut self, id: &str, additive: bool, edge: i32) {
        let Some(clip) = self.clip(id).cloned() else {
            return;
        };
        if self.lane_locked(clip.lane) {
            return;
        }
        // Whatever the inspector still holds for the clip selected until
        // now lands before the selection moves: a commit flushed after the
        // change would look for it on the newly selected clip and lose it.
        self.flush_commit();
        self.end_audition();
        self.media_focused = false;
        // A press on a transition's seam or handles selects the transition,
        // not the clip it rides into; a drag there still sets its length.
        if edge == 2
            && let Some(transition) = clip.cut_in.as_ref()
        {
            self.selection.clear();
            self.transition_selected = Some(id.to_owned());
            self.begin_echo();
            self.gesture = Gesture::TransitionResize {
                clip: id.to_owned(),
                original_duration: doc_view::len_secs(transition.len) as f32,
            };
            return;
        }
        self.transition_selected = None;
        let already = self.selection.iter().any(|held| held == id);
        let group_ids: Vec<String> = clip
            .picture
            .sticker
            .as_ref()
            .and_then(|s| s.group_id.as_deref())
            .map(|gid| {
                self.clips()
                    .into_iter()
                    .filter(|(_, other)| {
                        !self.lane_locked(other.lane)
                            && other
                                .picture
                                .sticker
                                .as_ref()
                                .and_then(|s| s.group_id.as_deref())
                                == Some(gid)
                    })
                    .map(|(cid, _)| cid)
                    .collect()
            })
            .unwrap_or_default();
        self.selection = if additive {
            if already {
                self.selection
                    .iter()
                    .filter(|held| held.as_str() != id)
                    .cloned()
                    .collect()
            } else {
                let mut next = self.selection.clone();
                next.push(id.to_owned());
                next
            }
        } else if already {
            let mut next = self.selection.clone();
            if edge < 0 && group_ids.len() >= 2 {
                for gid in group_ids {
                    if !next.contains(&gid) {
                        next.push(gid);
                    }
                }
            }
            next
        } else if group_ids.len() >= 2 {
            group_ids
        } else {
            vec![id.to_owned()]
        };

        self.begin_echo();
        // An edge trims. Pressed on a clip in a selection of several, it
        // trims them all at that end, as far as the pressed one goes: it
        // used to move the selection instead (#965).
        if edge >= 0 {
            let with = if self.selection.iter().any(|held| held == id) {
                self.selection
                    .iter()
                    .filter(|held| held.as_str() != id)
                    .filter(|held| {
                        self.clip(held)
                            .is_some_and(|other| !self.lane_locked(other.lane))
                    })
                    .cloned()
                    .collect()
            } else {
                Vec::new()
            };
            self.gesture = Gesture::Trim {
                clip: id.to_owned(),
                edge: if edge == 0 { Edge::Start } else { Edge::End },
                start: doc_view::start_s(&clip) as f32,
                duration: doc_view::len_s(&clip) as f32,
                started: false,
                with,
            };
            return;
        }
        // What moves is what is selected, and nothing else. A detached
        // sound is a clip of its own: it goes where it is dragged, and its
        // picture stays, as any two clips do. It used to travel with its
        // picture, which made Detach a split in name only (#265); the link
        // between them is kept for Reattach, not for the drag.
        let moving = if self.selection.iter().any(|held| held == id) {
            self.selection.clone()
        } else {
            vec![id.to_owned()]
        };
        let origins = moving
            .iter()
            .filter_map(|clip_id| {
                let clip = self.clip(clip_id)?;
                Some(MoveOrigin {
                    clip: clip_id.clone(),
                    row: self.row_of_lane(clip.lane),
                })
            })
            .collect();
        self.gesture = Gesture::Move {
            primary: id.to_owned(),
            origins,
            lanes: self.lane_heights(),
            started: false,
            lifted: false,
        };
    }

    /// The echo as the document would be after `command`, by the
    /// document's own rules; the document as it is when they refuse it.
    fn preview_edit(&mut self, command: &Command) {
        let shown = doc_view::preview(&self.document, command)
            .unwrap_or_else(|| Doc::clone(&self.document));
        self.echo = Some(shown);
    }

    /// The pointer moved: the echo follows it.
    pub fn clip_dragged(&mut self, seconds: f32, pixels: f32) {
        let mut gesture = std::mem::replace(&mut self.gesture, Gesture::None);
        if let Gesture::Move { started, .. } | Gesture::Trim { started, .. } = &mut gesture
            && !*started
        {
            if in_dead_zone(seconds, pixels, self.lanes.seconds_per_pixel) {
                self.gesture = gesture;
                return;
            }
            *started = true;
        }
        let mut now_lifted = None;
        match &gesture {
            Gesture::Move {
                primary,
                origins,
                lanes,
                lifted,
                ..
            } => {
                let Some(anchor) = origins.iter().find(|origin| &origin.clip == primary) else {
                    self.gesture = gesture;
                    return;
                };
                let threshold = 8.0 * f64::from(self.lanes.seconds_per_pixel);
                // Where each clip was at the press, exactly: the echo
                // already holds the last move.
                let before: Vec<(ItemId, Item)> = origins
                    .iter()
                    .filter_map(|origin| {
                        let id = doc_view::parse::<ItemId>(&origin.clip)?;
                        Some((id, doc_view::item(self.committed(), id)?.clone()))
                    })
                    .collect();
                let rows = sticky_row_delta(lanes, anchor.row, pixels);
                let count = doc_view::lanes(self.committed()).len() as i32;
                // The lane each clip lands on: the pointer's rows away from
                // its own, or its own when that one is locked.
                let lands_on: Vec<LaneId> = before
                    .iter()
                    .map(|(_, item)| {
                        let row = (self.row_of_lane(item.lane) + rows).clamp(0, count - 1);
                        self.row_track(row)
                            .filter(|lane| !self.lane_locked(*lane))
                            .unwrap_or(item.lane)
                    })
                    .collect();
                // Every moving clip's two edges, where the pointer would
                // put them, and the shift that lands the nearest on a target.
                let moving: Vec<&str> = origins.iter().map(|origin| origin.clip.as_str()).collect();
                let edges: Vec<(f64, LaneId)> = before
                    .iter()
                    .zip(&lands_on)
                    .flat_map(|((_, item), lane)| {
                        let start = doc_view::start_s(item) + f64::from(seconds);
                        [(start, *lane), (start + doc_view::len_s(item), *lane)]
                    })
                    .collect();
                let shift = f64::from(seconds)
                    + if self.free_clip_position {
                        0.0
                    } else {
                        self.snap_shift(&edges, threshold, &moving)
                    };
                let same_lane_horizontal = rows == 0
                    && before
                        .iter()
                        .zip(&lands_on)
                        .all(|((_, item), lane)| item.lane == *lane);
                let (moves, ids) = if same_lane_horizontal {
                    let (moves, rest) = plan_single_lane_moves(
                        self.committed(),
                        &before,
                        doc_view::dur(shift),
                        self.prefs.magnetic(),
                        self.free_clip_position,
                    );
                    now_lifted = rest;
                    let ids: Vec<ItemId> = moves.iter().map(|m| m.item).collect();
                    (moves, ids)
                } else {
                    let starts: Vec<Tick> = before.iter().map(|(_, item)| item.start).collect();
                    let landed_at = shifted_starts(&starts, doc_view::dur(shift));
                    let mut moves: Vec<ClipMove> = before
                        .iter()
                        .zip(landed_at)
                        .zip(lands_on)
                        .map(|(((id, _), start), lane)| ClipMove {
                            item: *id,
                            start,
                            lane: Some(lane),
                        })
                        .collect();
                    let ids: Vec<ItemId> = before.iter().map(|(id, _)| *id).collect();
                    // One clip pushed into a neighbour rests against it on the
                    // lane under the pointer, and is lifted to the lane above
                    // only once pushed well in. A group keeps its shape and
                    // goes by the document's rule alone.
                    if let ([only], [(_, item)]) = (moves.as_mut_slice(), before.as_slice())
                        && let Some(lane) = only.lane
                    {
                        let doc = self.committed();
                        if doc_view::is_free(doc, lane, only.start, item.len, &ids) {
                            now_lifted = Some(false);
                        } else if self.free_clip_position {
                            now_lifted = Some(true);
                        } else {
                            let free =
                                doc_view::nearest_free_start(doc, lane, only.start, item.len, &ids);
                            match resting_start(only.start, free, self.lanes.seconds_per_pixel, *lifted)
                            {
                                Some(rest) => {
                                    only.start = rest;
                                    now_lifted = Some(false);
                                }
                                None => now_lifted = Some(true),
                            }
                        }
                    }
                    (moves, ids)
                };
                let command =
                    doc_view::sweep_strays(&self.document, Command::MoveClips { moves }, &ids);
                // The echo shows where the clips will land by the
                // document's own rule, or back where they started when it
                // would refuse the move.
                self.preview_edit(&command);
            }
            Gesture::Trim {
                clip,
                edge,
                start,
                duration,
                with,
                ..
            } => {
                let (id, edge) = (clip.clone(), *edge);
                let (start, duration) = (*start, *duration);
                let threshold = 8.0 * self.lanes.seconds_per_pixel;
                let Some(item) = doc_view::parse::<ItemId>(&id) else {
                    self.gesture = gesture;
                    return;
                };
                // The trim the release will make, previewed by the same
                // rules: it stops at the neighbours, at the ends of the
                // footage and at the shortest clip, and a magnetic one
                // moves what follows instead.
                let (trim_edge, delta) = if edge == Edge::Start {
                    let at = if self.free_clip_position {
                        start + seconds
                    } else {
                        self.snapped(start + seconds, threshold, &id, true)
                    };
                    (TrimEdge::Head, at - start)
                } else {
                    let at = if self.free_clip_position {
                        start + duration + seconds
                    } else {
                        self.snapped(start + duration + seconds, threshold, &id, self.prefs.trim_follow)
                    };
                    (TrimEdge::Tail, at - (start + duration))
                };
                let items: Vec<ItemId> = std::iter::once(item)
                    .chain(
                        with.iter()
                            .filter_map(|other| doc_view::parse::<ItemId>(other)),
                    )
                    .collect();
                let trims = items
                    .iter()
                    .map(|item| Command::TrimClip {
                        item: *item,
                        edge: trim_edge,
                        delta: doc_view::dur(f64::from(delta)),
                        // A left handle moves the in-point in the available gap.
                        // Only ripple an extension at zero, where there is no earlier timeline.
                        ripple: !self.free_clip_position
                            && self.prefs.magnetic
                            && (edge == Edge::End
                                || (delta < 0.0
                                    && doc_view::item(self.committed(), *item)
                                        .is_some_and(|c| c.start == Tick::ZERO))),
                    })
                    .collect();
                let command = doc_view::sweep_strays(&self.document, one_or_batch(trims), &items);
                self.preview_edit(&command);
                // Trim follow: the playhead on the new first frame, or on
                // the new last frame - one frame inside the edge, since at
                // the edge itself the clip has already ended and the
                // monitor would show what comes after it.
                if (self.prefs.trim_follow || edge == Edge::Start)
                    && let Some(trimmed) = self.clip(&id)
                {
                    let (first, end) = (doc_view::start_s(trimmed), doc_view::end_s(trimmed));
                    if edge == Edge::Start {
                        self.seek(first as f32);
                    } else {
                        let frame = 1.0 / f64::from(self.frame_rate().max(1.0));
                        self.seek((end - frame).max(first) as f32);
                    }
                }
            }
            Gesture::TransitionResize {
                clip,
                original_duration,
            } => {
                let id = clip.clone();
                let original_duration = *original_duration;
                if let Some(clip_ref) = self.clip(&id).cloned() {
                    let wanted = f64::from((original_duration + seconds).max(0.0));
                    if let Some(duration) = self.transition_duration(&clip_ref, wanted) {
                        self.echo_edit(&id, |echo_clip| {
                            if let Some(cut) = echo_clip.cut_in.as_mut() {
                                cut.len = doc_view::len(duration);
                            }
                        });
                    }
                }
            }
            // A stage gesture is the monitor's; the lanes have nothing to
            // add to it.
            Gesture::None
            | Gesture::StageMove { .. }
            | Gesture::StageScale { .. }
            | Gesture::StageRotate { .. }
            | Gesture::StageStretch { .. }
            | Gesture::StageCrop { .. }
            | Gesture::TextWidth { .. }
            | Gesture::TextHeight { .. }
            | Gesture::StageMask { .. }
            | Gesture::Paint { .. } => {}
        }
        if let (Some(now), Gesture::Move { lifted, .. }) = (now_lifted, &mut gesture) {
            *lifted = now;
        }
        self.gesture = gesture;
    }

    /// The pointer let go: the whole gesture becomes one command.
    pub fn clip_released(&mut self) {
        let gesture = std::mem::replace(&mut self.gesture, Gesture::None);
        let Some(echo) = self.echo.take() else {
            return;
        };
        match gesture {
            Gesture::Move { .. } => {
                let moves: Vec<ClipMove> = doc_view::items(self.committed())
                    .into_iter()
                    .filter_map(|(id, before)| {
                        let after = doc_view::item(&echo, id)?;
                        (after.start != before.start || after.lane != before.lane).then_some(
                            ClipMove {
                                item: id,
                                start: after.start,
                                lane: Some(after.lane),
                            },
                        )
                    })
                    .collect();
                // A press and a release with no drag between them is a
                // click: nothing moved, and a MoveClips of the clips onto
                // their own places is still an undo step and still a pass
                // through the rules, which can put a clip elsewhere.
                // https://github.com/jub0t/Concat/issues/247
                if moved_any(&moves, |id| doc_view::item(self.committed(), id)) {
                    let ids: Vec<ItemId> = moves.iter().map(|wanted| wanted.item).collect();
                    let command =
                        doc_view::sweep_strays(&self.document, Command::MoveClips { moves }, &ids);
                    self.apply(command);
                }
            }
            Gesture::Trim {
                clip, edge, with, started, ..
            } => {
                // Each clip's own trim, read off the echo: the pressed one
                // and the rest of the selection went as far as each could.
                let trims: Vec<(ItemId, TickDur)> = std::iter::once(&clip)
                    .chain(with.iter())
                    .filter_map(|id| {
                        let id = doc_view::parse::<ItemId>(id)?;
                        let after = doc_view::item(&echo, id)?;
                        let before = doc_view::item(self.committed(), id)?;
                        // The window moves with a head trim whatever closes
                        // up behind it; a tail trim is the length alone.
                        let delta = match edge {
                            Edge::Start => after.offset - before.offset,
                            Edge::End => after.len.dur() - before.len.dur(),
                        };
                        (delta != TickDur::ZERO).then_some((id, delta))
                    })
                    .collect();
                if trims.is_empty() && started && edge == Edge::Start {
                    self.notify("Left trim stopped at the source limit, timeline start or previous clip.", false);
                }
                if !trims.is_empty() {
                    let items: Vec<ItemId> = trims.iter().map(|(id, _)| *id).collect();
                    let commands = trims
                        .into_iter()
                        .map(|(item, delta)| Command::TrimClip {
                            item,
                            edge: match edge {
                                Edge::Start => TrimEdge::Head,
                                Edge::End => TrimEdge::Tail,
                            },
                            delta,
                            ripple: !self.free_clip_position && self.prefs.magnetic && (edge == Edge::End ||
                                (delta < TickDur::ZERO && doc_view::item(self.committed(), item)
                                    .is_some_and(|c| c.start == Tick::ZERO))),
                        })
                        .collect();
                    let command =
                        doc_view::sweep_strays(&self.document, one_or_batch(commands), &items);
                    self.apply(command);
                    if edge == Edge::Start
                        && let Some(start) = self.clip(&clip).map(doc_view::start_s)
                    {
                        self.seek(start as f32);
                    }
                }
            }
            Gesture::TransitionResize {
                clip,
                original_duration,
            } => {
                let Some(after) = doc_view::item_by(&echo, &clip) else {
                    return;
                };
                let new_duration = after
                    .cut_in
                    .as_ref()
                    .map_or(0.0, |cut| doc_view::len_secs(cut.len));
                if (new_duration - f64::from(original_duration)).abs() > 1e-4 {
                    self.set_clip_transition_duration(&clip, new_duration);
                }
            }
            Gesture::None => {}
            // Not a lane gesture: hand it back untouched, echo and all.
            other @ (Gesture::StageMove { .. }
            | Gesture::StageScale { .. }
            | Gesture::StageRotate { .. }
            | Gesture::StageStretch { .. }
            | Gesture::StageCrop { .. }
            | Gesture::TextWidth { .. }
            | Gesture::TextHeight { .. }
            | Gesture::StageMask { .. }
            | Gesture::Paint { .. }) => {
                self.echo = Some(echo);
                self.gesture = other;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use concat_doc::commands::{ClipMove, Command};
    use concat_doc::model::{ItemId, MediaKind};

    use super::{
        in_dead_zone, plan_single_lane_moves, resting_start, shifted_starts, sticky_row_delta,
    };
    use crate::doc_view::{self, bench::Bench, dur, tick};

    /// #943, #961: at 0.01 s a pixel, a clip pushed 10 px into its
    /// neighbour rests against it; 30 px in, it is lifted; once lifted it
    /// comes down only within 12 px, so 20 px keeps it up.
    #[test]
    fn a_clip_pushed_a_little_into_a_neighbour_rests_against_it() {
        let free = tick(5.0);
        assert_eq!(resting_start(tick(4.9), free, 0.01, false), Some(free));
        assert_eq!(resting_start(tick(4.7), free, 0.01, false), None);
        assert_eq!(resting_start(tick(4.8), free, 0.01, true), None);
        assert_eq!(resting_start(tick(4.9), free, 0.01, true), Some(free));
        // The same 10 px is a longer time zoomed out, and still rests.
        assert_eq!(resting_start(tick(4.0), free, 0.1, false), Some(free));
    }

    #[test]
    fn a_wobbling_click_is_not_a_drag() {
        let spp = 0.25;
        assert!(in_dead_zone(3.0 * spp, -3.0, spp));
        assert!(!in_dead_zone(4.0 * spp, 0.0, spp));
        assert!(!in_dead_zone(0.0, 4.0, spp));
    }

    #[test]
    fn a_group_keeps_its_shape_against_the_start() {
        let starts = [tick(1.0), tick(3.0)];
        assert_eq!(
            shifted_starts(&starts, dur(2.0)),
            vec![tick(3.0), tick(5.0)]
        );
        assert_eq!(
            shifted_starts(&starts, dur(-4.0)),
            vec![tick(0.0), tick(2.0)]
        );
    }

    #[test]
    fn sticky_row_delta_holds_single_lane_across_thin_upper_tracks() {
        // Two thin overlay/text lanes above a tall main video lane (row 2).
        let lanes = [28.0, 28.0, 64.0];
        // Even 24 px of upward hand jitter must keep row 2 locked.
        assert_eq!(sticky_row_delta(&lanes, 2, -16.0), 0);
        assert_eq!(sticky_row_delta(&lanes, 2, -24.0), 0);
        assert_eq!(sticky_row_delta(&lanes, 2, 24.0), 0);
        // Pulling cleanly out of the lane (>= 65% of 64 px) moves up a track.
        assert!(sticky_row_delta(&lanes, 2, -45.0) < 0);
    }

    fn apply_moves(bench: &mut Bench, moves: Vec<ClipMove>) {
        bench.apply(&Command::MoveClips { moves });
    }

    fn assert_single_lane(
        bench: &Bench,
        lanes_before: usize,
        lane: concat_doc::model::LaneId,
        ids: &[ItemId],
    ) {
        assert_eq!(
            doc_view::lanes(bench.doc()).len(),
            lanes_before,
            "single-line move must never spawn an upper track"
        );
        for id in ids {
            let item = doc_view::item(bench.doc(), *id).expect("clip exists");
            assert_eq!(item.lane, lane, "clip {id:?} stayed on the main lane");
        }
    }

    #[test]
    fn single_lane_forward_push_keeps_auto_cut_slices_on_one_line() {
        let mut bench = Bench::new();
        let lanes_before = doc_view::lanes(bench.doc()).len();
        let lane = bench.main_lane();
        let media = bench.add_media("talk.mp4", MediaKind::Video, 2.0);
        let c1 = bench.add_clip(media, lane, 0.0);
        let c2 = bench.add_clip(media, lane, 2.0);
        let c3 = bench.add_clip(media, lane, 4.0);

        let before = vec![(c1, doc_view::item(bench.doc(), c1).unwrap().clone())];
        let (moves, lifted) = plan_single_lane_moves(bench.doc(), &before, dur(1.0), true, true);
        assert_eq!(lifted, Some(false));
        apply_moves(&mut bench, moves);

        assert_single_lane(&bench, lanes_before, lane, &[c1, c2, c3]);
        assert_eq!(doc_view::item(bench.doc(), c1).unwrap().start, tick(1.0));
        assert_eq!(doc_view::item(bench.doc(), c2).unwrap().start, tick(3.0));
        assert_eq!(doc_view::item(bench.doc(), c3).unwrap().start, tick(5.0));
    }

    #[test]
    fn single_lane_reorder_and_back_stops_never_lift_to_upper_track() {
        let mut bench = Bench::new();
        let lanes_before = doc_view::lanes(bench.doc()).len();
        let lane = bench.main_lane();
        let media = bench.add_media("talk.mp4", MediaKind::Video, 2.0);
        let c1 = bench.add_clip(media, lane, 0.0);
        let c2 = bench.add_clip(media, lane, 2.0);
        let c3 = bench.add_clip(media, lane, 4.0);

        // Drag c2 left slightly into c1 -> clamps flush on the same lane without lifting.
        let before_c2 = vec![(c2, doc_view::item(bench.doc(), c2).unwrap().clone())];
        let (moves, lifted) =
            plan_single_lane_moves(bench.doc(), &before_c2, dur(-0.5), true, false);
        assert_eq!(lifted, Some(false));
        apply_moves(&mut bench, moves);
        assert_single_lane(&bench, lanes_before, lane, &[c1, c2, c3]);
        assert_eq!(doc_view::item(bench.doc(), c2).unwrap().start, tick(2.0));

        // Drag c2 past c1's midpoint (< 1.0s) -> swaps [c2][c1][c3] cleanly on one lane.
        let before_c2 = vec![(c2, doc_view::item(bench.doc(), c2).unwrap().clone())];
        let (moves, _) = plan_single_lane_moves(bench.doc(), &before_c2, dur(-1.5), true, true);
        apply_moves(&mut bench, moves);
        assert_single_lane(&bench, lanes_before, lane, &[c1, c2, c3]);
        assert_eq!(doc_view::item(bench.doc(), c2).unwrap().start, tick(0.0));
        assert_eq!(doc_view::item(bench.doc(), c1).unwrap().start, tick(2.0));
        assert_eq!(doc_view::item(bench.doc(), c3).unwrap().start, tick(4.0));
    }

    #[test]
    fn single_lane_multi_clip_group_moves_front_and_back_together_on_one_line() {
        let mut bench = Bench::new();
        let lanes_before = doc_view::lanes(bench.doc()).len();
        let lane = bench.main_lane();
        let media = bench.add_media("talk.mp4", MediaKind::Video, 2.0);
        let c1 = bench.add_clip(media, lane, 0.0);
        let c2 = bench.add_clip(media, lane, 4.0);
        let c3 = bench.add_clip(media, lane, 6.0);

        // Select [c2, c3] and slide them back into the 2s..4s gap together in default mode.
        let before_group = vec![
            (c2, doc_view::item(bench.doc(), c2).unwrap().clone()),
            (c3, doc_view::item(bench.doc(), c3).unwrap().clone()),
        ];
        let (moves, lifted) =
            plan_single_lane_moves(bench.doc(), &before_group, dur(-3.0), false, false);
        assert_eq!(lifted, Some(false));
        apply_moves(&mut bench, moves);

        assert_single_lane(&bench, lanes_before, lane, &[c1, c2, c3]);
        assert_eq!(doc_view::item(bench.doc(), c1).unwrap().start, tick(0.0));
        assert_eq!(doc_view::item(bench.doc(), c2).unwrap().start, tick(2.0));
        assert_eq!(doc_view::item(bench.doc(), c3).unwrap().start, tick(4.0));
    }
}
