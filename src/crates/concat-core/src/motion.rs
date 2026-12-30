// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! A clip's moves: how it comes on, how it goes off, and what it does in
//! between.
//!
//! A move is applied where the clip is placed, after its keys: it moves,
//! turns, scales and fades the whole picture in the frame, so a small
//! picture slides as a card and a title pops as a title - never the pixels
//! inside a fixed box. Every move is a pure function of the clip's own time
//! and length, so a frame drawn cold is the frame played into.
//!
//! An entrance and an exit are the two halves of one motion through rest:
//! [`Move::pose`] at `s` from -1 (arriving) through 0 (at rest) to 1
//! (gone). "Slide Left" comes on moving left and goes off moving left;
//! "Zoom In" grows into place and grows on out of it. A loop runs the
//! whole clip, under both.

/// How a clip comes on or goes off. Named for the way it moves.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Move {
    /// Fades through.
    Fade,
    /// Travels left a whole frame.
    SlideLeft,
    /// Travels right a whole frame.
    SlideRight,
    /// Travels up a whole frame.
    SlideUp,
    /// Travels down a whole frame.
    SlideDown,
    /// Grows: from small into place, and on past it.
    ZoomIn,
    /// Shrinks: from large into place, and on to small.
    ZoomOut,
    /// Springs up from nothing past its size and settles; goes with a
    /// little wind-up.
    Pop,
    /// Falls: in from above with a bounce, out below under gravity.
    Drop,
    /// Floats up a little as it fades.
    Rise,
    /// Turns a whole turn clockwise as it grows or shrinks.
    Spin,
    /// Turns over like a card about its upright.
    Flip,
    /// Swings in like a sign on a hook; drops off its hinge on the way out.
    Swing,
    /// Squashed flat and wide, springing back to shape.
    Squash,
    /// Overshooting elastic spring arrival or release.
    Elastic,
    /// Digital glitch horizontal split and flash.
    Glitch,
    /// Soft atmospheric scale and opacity reveal/exit.
    BlurReveal,
    /// Smooth cross-dissolve fade.
    Dissolve,
    /// Stepped pixel shrink disappear / appear.
    PixelDisappear,
    /// Clean scale shrink to zero.
    Shrink,
}

impl Move {
    /// Every move, in the order the picker lists them.
    pub const ALL: [Move; 20] = [
        Move::Fade,
        Move::SlideLeft,
        Move::SlideRight,
        Move::SlideUp,
        Move::SlideDown,
        Move::ZoomIn,
        Move::ZoomOut,
        Move::Pop,
        Move::Drop,
        Move::Rise,
        Move::Spin,
        Move::Flip,
        Move::Swing,
        Move::Squash,
        Move::Elastic,
        Move::Glitch,
        Move::BlurReveal,
        Move::Dissolve,
        Move::PixelDisappear,
        Move::Shrink,
    ];

    /// The move's name in documents and the API.
    pub fn name(self) -> &'static str {
        match self {
            Move::Fade => "fade",
            Move::SlideLeft => "slide-left",
            Move::SlideRight => "slide-right",
            Move::SlideUp => "slide-up",
            Move::SlideDown => "slide-down",
            Move::ZoomIn => "zoom-in",
            Move::ZoomOut => "zoom-out",
            Move::Pop => "pop",
            Move::Drop => "drop",
            Move::Rise => "rise",
            Move::Spin => "spin",
            Move::Flip => "flip",
            Move::Swing => "swing",
            Move::Squash => "squash",
            Move::Elastic => "elastic",
            Move::Glitch => "glitch",
            Move::BlurReveal => "blur-reveal",
            Move::Dissolve => "dissolve",
            Move::PixelDisappear => "pixel-disappear",
            Move::Shrink => "shrink",
        }
    }

    /// The move a name spells, ignoring case; None for any other.
    pub fn parse(name: &str) -> Option<Move> {
        Move::ALL
            .into_iter()
            .find(|candidate| candidate.name().eq_ignore_ascii_case(name.trim()))
    }

    /// The pose at `s`: -1 arriving, 0 at rest, 1 gone; eased already.
    pub fn pose(self, s: f64) -> Pose {
        let s = s.clamp(-1.0, 1.0);
        let gone = s.abs();
        // Coming on decelerates into place; going off accelerates away.
        let travel = if s < 0.0 {
            -(1.0 - ease_out(1.0 - gone))
        } else {
            ease_in(gone)
        };
        let mut pose = Pose::REST;
        match self {
            Move::Fade => pose.opacity = 1.0 - gone,
            Move::SlideLeft => pose.dx = -travel,
            Move::SlideRight => pose.dx = travel,
            Move::SlideUp => pose.dy = -travel,
            Move::SlideDown => pose.dy = travel,
            Move::ZoomIn => {
                pose.scale = (travel * 1.2).exp2();
                pose.opacity = 1.0 - travel.abs().powf(1.5);
            }
            Move::ZoomOut => {
                pose.scale = (-travel * 1.2).exp2();
                pose.opacity = 1.0 - travel.abs().powf(1.5);
            }
            Move::Pop => {
                if s < 0.0 {
                    let p = 1.0 - gone;
                    pose.scale = back_out(p).max(0.0);
                    pose.opacity = (p * 5.0).min(1.0);
                } else {
                    pose.scale = 1.0 - back_in(gone);
                    pose.opacity = ((1.0 - gone) * 5.0).min(1.0);
                }
            }
            Move::Drop => {
                if s < 0.0 {
                    pose.dy = -(1.0 - bounce_out(1.0 - gone)) * 1.1;
                } else {
                    pose.dy = gone * gone * 1.2;
                }
            }
            Move::Rise => {
                pose.dy = -travel * 0.12;
                pose.opacity = 1.0 - travel.abs();
            }
            Move::Spin => {
                pose.rotation = travel * 360.0;
                pose.scale = (1.0 - travel.abs()).max(0.0);
                pose.opacity = 1.0 - travel.abs().powi(3);
            }
            Move::Flip => pose.stretch_x = (travel * std::f64::consts::FRAC_PI_2).cos(),
            Move::Swing => {
                if s < 0.0 {
                    let p = 1.0 - gone;
                    pose.rotation = -40.0 * (1.0 - p).powi(2) * (p * 11.0).cos();
                    pose.opacity = (p * 4.0).min(1.0);
                } else {
                    pose.rotation = -35.0 * gone * gone;
                    pose.dy = gone.powi(3) * 1.3;
                }
            }
            Move::Squash => {
                if s < 0.0 {
                    let p = elastic_out(1.0 - gone);
                    pose.stretch_x = 1.0 + (1.0 - p) * 1.4;
                    pose.stretch_y = p.max(0.0);
                    pose.opacity = ((1.0 - gone) * 6.0).min(1.0);
                } else {
                    pose.stretch_x = 1.0 + gone * 0.8;
                    pose.stretch_y = 1.0 - gone;
                }
            }
            Move::Elastic => {
                if s < 0.0 {
                    let p = elastic_out(1.0 - gone);
                    pose.scale = p.max(0.0);
                    pose.opacity = ((1.0 - gone) * 5.0).min(1.0);
                } else {
                    pose.scale = (1.0 - gone).max(0.0);
                    pose.opacity = 1.0 - gone;
                }
            }
            Move::Glitch => {
                let jitter = (s * 43.0).sin();
                pose.dx = travel * 0.08 * jitter;
                pose.dy = travel * 0.025 * (s * 67.0).cos();
                pose.stretch_x = 1.0 + travel.abs() * 0.32 * jitter.abs();
                pose.opacity = ((1.0 - travel.abs() * 0.85)
                    * if jitter.abs() > 0.72 { 0.4 } else { 1.0 })
                .clamp(0.0, 1.0);
            }
            Move::BlurReveal | Move::Dissolve => {
                pose.scale = 1.0 + travel.abs() * 0.07;
                pose.opacity = (1.0 - gone).clamp(0.0, 1.0);
            }
            Move::PixelDisappear => {
                let step = (gone * 8.0).floor() / 8.0;
                pose.scale = (1.0 - step * 0.38).max(0.05);
                pose.opacity = (1.0 - step).clamp(0.0, 1.0);
            }
            Move::Shrink => {
                pose.scale = (1.0 - gone).max(0.0);
                pose.opacity = (1.0 - gone * 0.85).clamp(0.0, 1.0);
            }
        }
        pose
    }
}

/// What a clip does over its whole length, again and again.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Cycle {
    /// Swells a little and settles.
    Pulse,
    /// Two quick beats, then rest.
    Heartbeat,
    /// Bobs up and down with a slight tilt.
    Float,
    /// Rocks back and forth quickly.
    Wiggle,
    /// Leans side to side, slowly.
    Sway,
    /// Twitches in place.
    Jitter,
    /// Turns round and round.
    Spin,
    /// Dims and returns now and then, like a failing bulb.
    Flicker,
    /// Fades a little and back, slowly.
    Breathe,
    /// Vertical elastic bounce hop.
    Bounce,
    /// Quick horizontal/vertical shake.
    Shake,
    /// Pendulum swing on top hinge.
    Swing,
    /// Luminous scale/opacity radiance pulse.
    Glow,
}

impl Cycle {
    /// Every loop, in the order the picker lists them.
    pub const ALL: [Cycle; 13] = [
        Cycle::Pulse,
        Cycle::Heartbeat,
        Cycle::Float,
        Cycle::Wiggle,
        Cycle::Sway,
        Cycle::Jitter,
        Cycle::Spin,
        Cycle::Flicker,
        Cycle::Breathe,
        Cycle::Bounce,
        Cycle::Shake,
        Cycle::Swing,
        Cycle::Glow,
    ];

    /// The loop's name in documents and the API.
    pub fn name(self) -> &'static str {
        match self {
            Cycle::Pulse => "pulse",
            Cycle::Heartbeat => "heartbeat",
            Cycle::Float => "float",
            Cycle::Wiggle => "wiggle",
            Cycle::Sway => "sway",
            Cycle::Jitter => "jitter",
            Cycle::Spin => "spin",
            Cycle::Flicker => "flicker",
            Cycle::Breathe => "breathe",
            Cycle::Bounce => "bounce",
            Cycle::Shake => "shake",
            Cycle::Swing => "swing",
            Cycle::Glow => "glow",
        }
    }

    /// The loop a name spells, ignoring case; None for any other.
    pub fn parse(name: &str) -> Option<Cycle> {
        Cycle::ALL
            .into_iter()
            .find(|candidate| candidate.name().eq_ignore_ascii_case(name.trim()))
    }

    /// The pose `phase` cycles in (a whole number is a lap), at `amount`
    /// (1 as designed, 0 still, 2 twice as much).
    pub fn pose(self, phase: f64, amount: f64) -> Pose {
        let a = amount.max(0.0);
        let turn = std::f64::consts::TAU * phase;
        let lap = phase - phase.floor();
        let mut pose = Pose::REST;
        match self {
            Cycle::Pulse => pose.scale = 1.0 + 0.06 * a * (0.5 - 0.5 * turn.cos()),
            Cycle::Heartbeat => {
                let beat = |at: f64| (-((lap - at) / 0.045).powi(2)).exp();
                pose.scale = 1.0 + 0.09 * a * (beat(0.1) + 0.7 * beat(0.28));
            }
            Cycle::Float => {
                pose.dy = -0.02 * a * turn.sin();
                pose.rotation = 1.5 * a * (turn + 1.0).sin();
            }
            Cycle::Wiggle => pose.rotation = 6.0 * a * (turn * 2.0).sin(),
            Cycle::Sway => {
                pose.rotation = 4.0 * a * turn.sin();
                pose.dx = 0.012 * a * turn.sin();
            }
            Cycle::Jitter => {
                let step = (phase * 12.0).floor();
                pose.dx = 0.008 * a * (unit(step, 1) * 2.0 - 1.0);
                pose.dy = 0.008 * a * (unit(step, 2) * 2.0 - 1.0);
                pose.rotation = 0.8 * a * (unit(step, 3) * 2.0 - 1.0);
            }
            Cycle::Spin => pose.rotation = if a > 0.0 { 360.0 * lap } else { 0.0 },
            Cycle::Flicker => {
                let step = (phase * 10.0).floor();
                if unit(step, 4) > 0.65 {
                    pose.opacity = (1.0 - 0.6 * a).clamp(0.0, 1.0);
                }
            }
            Cycle::Breathe => {
                pose.opacity = (1.0 - 0.35 * a * (0.5 - 0.5 * turn.cos())).clamp(0.0, 1.0);
            }
            Cycle::Bounce => {
                let hop = (lap * std::f64::consts::PI).sin().abs();
                pose.dy = -0.05 * a * hop;
                pose.stretch_y = 1.0 - 0.08 * a * (1.0 - hop);
                pose.stretch_x = 1.0 + 0.06 * a * (1.0 - hop);
            }
            Cycle::Shake => {
                pose.dx = 0.018 * a * (turn * 3.0).sin();
                pose.dy = 0.008 * a * (turn * 5.0).cos();
                pose.rotation = 2.0 * a * (turn * 3.0).cos();
            }
            Cycle::Swing => {
                pose.rotation = 12.0 * a * turn.sin();
            }
            Cycle::Glow => {
                pose.scale = 1.0 + 0.045 * a * (0.5 - 0.5 * turn.cos());
                pose.opacity = (1.0 - 0.14 * a * (0.5 + 0.5 * turn.cos())).clamp(0.0, 1.0);
            }
        }
        pose
    }
}

/// Easing curve selector for In / Out / Loop motion timing.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Default)]
pub enum MotionEase {
    /// Constant velocity (matches native Move curves directly).
    #[default]
    Linear,
    /// Starts slow, accelerates.
    EaseIn,
    /// Starts fast, decelerates smoothly.
    EaseOut,
    /// Smooth acceleration and deceleration.
    EaseInOut,
    /// Spring overshoot.
    Elastic,
    /// Bouncing settle.
    Bounce,
}

impl MotionEase {
    /// Evaluates normalized progress `t in 0..=1`.
    pub fn apply(self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        match self {
            MotionEase::Linear => t,
            MotionEase::EaseIn => t * t * t,
            MotionEase::EaseOut => 1.0 - (1.0 - t).powi(3),
            MotionEase::EaseInOut => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
                }
            }
            MotionEase::Elastic => elastic_out(t),
            MotionEase::Bounce => {
                if t < 1.0 / 2.75 {
                    7.5625 * t * t
                } else if t < 2.0 / 2.75 {
                    let u = t - 1.5 / 2.75;
                    7.5625 * u * u + 0.75
                } else if t < 2.5 / 2.75 {
                    let u = t - 2.25 / 2.75;
                    7.5625 * u * u + 0.9375
                } else {
                    let u = t - 2.625 / 2.75;
                    7.5625 * u * u + 0.984375
                }
            }
        }
    }

    /// Name used in project files and the API.
    pub fn name(self) -> &'static str {
        match self {
            MotionEase::Linear => "linear",
            MotionEase::EaseIn => "ease-in",
            MotionEase::EaseOut => "ease-out",
            MotionEase::EaseInOut => "ease-in-out",
            MotionEase::Elastic => "elastic",
            MotionEase::Bounce => "bounce",
        }
    }

    /// Parses an easing name; falls back to `Linear` when unrecognized.
    pub fn parse(name: &str) -> MotionEase {
        match name.trim().to_ascii_lowercase().as_str() {
            "ease-in" | "easein" => MotionEase::EaseIn,
            "ease-out" | "easeout" => MotionEase::EaseOut,
            "ease-in-out" | "easeinout" | "ease" => MotionEase::EaseInOut,
            "elastic" => MotionEase::Elastic,
            "bounce" => MotionEase::Bounce,
            _ => MotionEase::Linear,
        }
    }
}

/// Per-phase inspector controls for Enter, Exit, or Loop animations.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct MotionOpts {
    /// Start delay in seconds (`0.0..=5.0`).
    pub delay: f64,
    /// Playback speed multiplier (`0.2..=4.0`, default `1.0`).
    pub speed: f64,
    /// Effect intensity multiplier (`0.0..=3.0`, default `1.0`).
    pub intensity: f64,
    /// Direction angle offset in degrees or sign (`-180.0..=180.0`, default `0.0`).
    pub direction: f64,
    /// Easing curve applied to the normalized progress.
    pub easing: MotionEase,
    /// Optional finite loop count (`None` = infinite loop).
    pub loop_count: Option<u32>,
}

impl Default for MotionOpts {
    fn default() -> Self {
        Self {
            delay: 0.0,
            speed: 1.0,
            intensity: 1.0,
            direction: 0.0,
            easing: MotionEase::Linear,
            loop_count: None,
        }
    }
}

impl MotionOpts {
    fn scaled_pose(self, mut pose: Pose) -> Pose {
        let k = self.intensity.clamp(0.0, 3.0);
        if (k - 1.0).abs() > 1e-4 {
            pose.dx *= k;
            pose.dy *= k;
            pose.rotation *= k;
            pose.scale = (1.0 + (pose.scale - 1.0) * k).max(0.0);
            pose.stretch_x = (1.0 + (pose.stretch_x - 1.0) * k).max(0.001);
            pose.stretch_y = (1.0 + (pose.stretch_y - 1.0) * k).max(0.001);
            pose.opacity = (1.0 - (1.0 - pose.opacity) * k).clamp(0.0, 1.0);
        }
        if self.direction.abs() > 1e-4 {
            let (s, c) = self.direction.to_radians().sin_cos();
            let (dx, dy) = (pose.dx, pose.dy);
            pose.dx = dx * c - dy * s;
            pose.dy = dx * s + dy * c;
        }
        pose
    }
}

/// An entrance or an exit: which move, over how many seconds.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Moving {
    /// The move.
    pub kind: Move,
    /// Seconds it takes.
    pub seconds: f64,
}

/// A loop: which, how many seconds a lap, and how much.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Looping {
    /// The loop.
    pub kind: Cycle,
    /// Seconds a lap takes.
    pub seconds: f64,
    /// How much of it: 1 as designed.
    pub amount: f64,
}

/// A clip's entrance, exit and loop, any of them.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Motion {
    /// How it comes on.
    pub enter: Option<Moving>,
    /// How it goes off.
    pub exit: Option<Moving>,
    /// What it does all along.
    pub cycle: Option<Looping>,
    /// Entrance timing/intensity/easing options.
    pub enter_opts: MotionOpts,
    /// Exit timing/intensity/easing options.
    pub exit_opts: MotionOpts,
    /// Loop timing/intensity/direction/count options.
    pub cycle_opts: MotionOpts,
}

impl Motion {
    /// True when it does nothing.
    pub fn is_empty(&self) -> bool {
        self.enter.is_none() && self.exit.is_none() && self.cycle.is_none()
    }

    /// The pose `local` seconds into a clip `length` seconds long. An
    /// entrance and an exit that would overlap on a short clip share it,
    /// each shortened by the same factor, and In/Loop/Out compose cleanly.
    pub fn pose_at(&self, local: f64, length: f64) -> Pose {
        let length = length.max(0.0);
        let local = local.clamp(0.0, length);
        let enter_sp = self.enter_opts.speed.clamp(0.2, 4.0);
        let exit_sp = self.exit_opts.speed.clamp(0.2, 4.0);
        let enter = self.enter.map_or(0.0, |m| m.seconds.max(0.0) / enter_sp);
        let exit = self.exit.map_or(0.0, |m| m.seconds.max(0.0) / exit_sp);
        let fit = if enter + exit > length && enter + exit > 0.0 {
            length / (enter + exit)
        } else {
            1.0
        };
        let mut pose = Pose::REST;
        if let Some(moving) = self.enter {
            let delay = self.enter_opts.delay.clamp(0.0, (length - 0.05).max(0.0));
            let span = (enter * fit).min((length - delay).max(0.0));
            if local < delay {
                pose = pose.then(self.enter_opts.scaled_pose(moving.kind.pose(-1.0)));
            } else if span > 0.0 && local - delay < span {
                let raw_t = ((local - delay) / span).clamp(0.0, 1.0);
                let eased = self.enter_opts.easing.apply(raw_t);
                pose = pose.then(self.enter_opts.scaled_pose(moving.kind.pose(eased - 1.0)));
            }
        }
        if let Some(moving) = self.exit {
            let delay = self.exit_opts.delay.clamp(0.0, (length - 0.05).max(0.0));
            let span = (exit * fit).min((length - delay).max(0.0));
            let left = (length - delay) - local;
            if span > 0.0 && left >= 0.0 && left < span {
                let raw_t = (1.0 - left / span).clamp(0.0, 1.0);
                let eased = self.exit_opts.easing.apply(raw_t);
                pose = pose.then(self.exit_opts.scaled_pose(moving.kind.pose(eased)));
            } else if left < 0.0 {
                pose = pose.then(self.exit_opts.scaled_pose(moving.kind.pose(1.0)));
            }
        }
        if let Some(looping) = self.cycle {
            let delay = self.cycle_opts.delay.clamp(0.0, length);
            if local >= delay {
                let speed = self.cycle_opts.speed.clamp(0.2, 4.0);
                let lap = (looping.seconds / speed).max(0.05);
                let elapsed = local - delay;
                let dir = if self.cycle_opts.direction < 0.0 { -1.0 } else { 1.0 };
                let phase = (elapsed / lap) * dir;
                let within_count = match self.cycle_opts.loop_count {
                    Some(max_loops) if max_loops > 0 => (elapsed / lap) < f64::from(max_loops),
                    _ => true,
                };
                if within_count {
                    pose = pose.then(
                        self.cycle_opts.scaled_pose(
                            looping.kind.pose(phase, looping.amount * self.cycle_opts.intensity),
                        ),
                    );
                }
            }
        }
        pose
    }
}

/// Where a move has the picture: moved by `dx` frame widths and `dy` frame
/// heights, its scale and stretches multiplied, turned by `rotation`
/// degrees clockwise, its opacity multiplied.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pose {
    /// Across, in frame widths.
    pub dx: f64,
    /// Down, in frame heights.
    pub dy: f64,
    /// A factor on the scale.
    pub scale: f64,
    /// Degrees clockwise.
    pub rotation: f64,
    /// A factor on the opacity.
    pub opacity: f64,
    /// A factor on the width alone.
    pub stretch_x: f64,
    /// A factor on the height alone.
    pub stretch_y: f64,
}

impl Pose {
    /// No move at all.
    pub const REST: Pose = Pose {
        dx: 0.0,
        dy: 0.0,
        scale: 1.0,
        rotation: 0.0,
        opacity: 1.0,
        stretch_x: 1.0,
        stretch_y: 1.0,
    };

    /// This pose with `other` on top of it.
    pub fn then(self, other: Pose) -> Pose {
        Pose {
            dx: self.dx + other.dx,
            dy: self.dy + other.dy,
            scale: self.scale * other.scale,
            rotation: self.rotation + other.rotation,
            opacity: self.opacity * other.opacity,
            stretch_x: self.stretch_x * other.stretch_x,
            stretch_y: self.stretch_y * other.stretch_y,
        }
    }
}

fn ease_out(p: f64) -> f64 {
    1.0 - (1.0 - p).powi(3)
}

fn ease_in(p: f64) -> f64 {
    p * p * p
}

/// Past the end and back: an overshoot of about a tenth.
fn back_out(p: f64) -> f64 {
    let c = 1.70158;
    let q = p - 1.0;
    1.0 + (c + 1.0) * q.powi(3) + c * q * q
}

/// A wind-up before the move: dips below nought first.
fn back_in(p: f64) -> f64 {
    let c = 1.70158;
    (c + 1.0) * p.powi(3) - c * p * p
}

/// A ball dropped on a floor, landing at one.
fn bounce_out(p: f64) -> f64 {
    let n = 7.5625;
    let d = 2.75;
    if p < 1.0 / d {
        n * p * p
    } else if p < 2.0 / d {
        let q = p - 1.5 / d;
        n * q * q + 0.75
    } else if p < 2.5 / d {
        let q = p - 2.25 / d;
        n * q * q + 0.9375
    } else {
        let q = p - 2.625 / d;
        n * q * q + 0.984375
    }
}

/// A spring let go at nought, ringing down onto one.
fn elastic_out(p: f64) -> f64 {
    if p <= 0.0 {
        return 0.0;
    }
    if p >= 1.0 {
        return 1.0;
    }
    1.0 - (-7.0 * p).exp() * (p * 14.0).cos()
}

/// A number in 0..1 from a step and a stream, the same on every machine.
fn unit(step: f64, stream: u32) -> f64 {
    let mut h = (step as i64 as u32) ^ stream.wrapping_mul(0x9e37_79b9);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    f64::from(h) / f64::from(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn every_move_is_at_rest_at_rest() {
        for kind in Move::ALL {
            assert_eq!(kind.pose(0.0), Pose::REST, "{kind:?}");
        }
    }

    #[test]
    fn a_slide_comes_on_and_goes_off_the_way_it_is_named() {
        assert!(
            close(Move::SlideLeft.pose(-1.0).dx, 1.0),
            "arrives from the right"
        );
        assert!(
            close(Move::SlideLeft.pose(1.0).dx, -1.0),
            "leaves to the left"
        );
        assert!(
            close(Move::SlideUp.pose(-1.0).dy, 1.0),
            "arrives from below"
        );
    }

    #[test]
    fn an_entrance_and_an_exit_frame_the_clip() {
        let motion = Motion {
            enter: Some(Moving {
                kind: Move::Fade,
                seconds: 0.5,
            }),
            exit: Some(Moving {
                kind: Move::Fade,
                seconds: 0.5,
            }),
            cycle: None,
            ..Default::default()
        };
        assert!(close(motion.pose_at(0.0, 4.0).opacity, 0.0));
        assert!(close(motion.pose_at(0.25, 4.0).opacity, 0.5));
        assert_eq!(motion.pose_at(2.0, 4.0), Pose::REST);
        assert!(close(motion.pose_at(3.75, 4.0).opacity, 0.5));
        assert!(close(motion.pose_at(4.0, 4.0).opacity, 0.0));
    }

    #[test]
    fn a_short_clip_shares_itself_between_entrance_and_exit() {
        let motion = Motion {
            enter: Some(Moving {
                kind: Move::Fade,
                seconds: 1.0,
            }),
            exit: Some(Moving {
                kind: Move::Fade,
                seconds: 1.0,
            }),
            cycle: None,
            ..Default::default()
        };
        // One second long: each gets half, so the middle is at rest.
        assert!(close(motion.pose_at(0.5, 1.0).opacity, 1.0));
        assert!(close(motion.pose_at(0.25, 1.0).opacity, 0.5));
    }

    #[test]
    fn a_loop_comes_back_to_where_it_began() {
        // Jitter and Flicker are random steps by design, not laps.
        for kind in Cycle::ALL
            .into_iter()
            .filter(|kind| !matches!(kind, Cycle::Jitter | Cycle::Flicker))
        {
            let a = kind.pose(0.0, 1.0);
            let b = kind.pose(3.0, 1.0);
            assert!(close(a.scale, b.scale) && close(a.dy, b.dy), "{kind:?}");
        }
    }

    #[test]
    fn a_clip_slides_in_and_fades_out_where_it_is_placed() {
        use crate::time::Rational;
        use crate::timeline::{Clip, MediaRef};
        let mut clip = Clip::new(
            MediaRef::new("a.mp4"),
            Rational::from_int(2),
            Rational::from_int(4),
        );
        clip.motion = Some(Motion {
            enter: Some(Moving {
                kind: Move::SlideLeft,
                seconds: 1.0,
            }),
            exit: Some(Moving {
                kind: Move::Fade,
                seconds: 1.0,
            }),
            cycle: None,
            ..Default::default()
        });
        // Its first frame is a whole frame to the right; by a second in it is home.
        assert!(close(
            clip.transform_at(Rational::from_int(2)).offset_x,
            1.0
        ));
        assert!(close(
            clip.transform_at(Rational::from_int(3)).offset_x,
            0.0
        ));
        assert!((clip.opacity_at(Rational::from_int(4)) - 1.0).abs() < 1e-6);
        assert!((clip.opacity_at(Rational::new(11, 2)) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn names_read_back() {
        for kind in Move::ALL {
            assert_eq!(Move::parse(kind.name()), Some(kind));
        }
        for kind in Cycle::ALL {
            assert_eq!(Cycle::parse(kind.name()), Some(kind));
        }
    }
}
