//! Turning a model by dragging: the rules the 3D card's viewer
//! (plans/3d-node-layer-5-viewer-design.md, section 2.1) and Play's device
//! (plans/device-frame-play-turning-design.md, B2 and decision 49) share, so
//! the two feel the same (decision 15 of plans/device-frame-models-plan.md).
//! The drag is three.js r180's OrbitControls: a drag across the viewer's
//! height is a full turn on both axes, side to side has no limit, and up and
//! down stops just short of straight up or down. What the viewer draws
//! follows the pointer directly. Let go, the model keeps turning with the
//! speed of the flick, measured over the drag's last 80 ms by the pointer's
//! own clock, and slows down as a flicked iOS scroll view does until it
//! stops. A press that never strays more than a few pixels from where it
//! went down is a click, not a flick, and leaves no spin.
//!
//! A `Turn` is what the viewer sees the model do, in degrees: yaw about the
//! viewer's vertical axis (positive turns the model's right edge away), then
//! pitch about the horizontal axis (positive tips its top away). A drag turns
//! the model the way the pointer moves, as if it held the model's front:
//! right turns its right edge away and down tips its top towards the viewer.
//! An orbiting camera turns the other way to show the same.

/// A drag across the viewer's height turns the model this far, on both
/// axes: three.js turns by 2π times the drag over the element's height.
pub const DEGREES_PER_HEIGHT: f32 = 360.0;

/// The up-and-down turn stops this far short of straight up or down, in
/// degrees: three.js keeps its polar angle 0.000001 radians from each pole.
pub const PITCH_LIMIT_DEGREES: f32 = 90.0 - 0.000_001 * (180.0 / std::f32::consts::PI);

/// A release leaves the model turning at the drag's average speed over this
/// last stretch before letting go, in seconds by the pointer's own clock:
/// about five pointer moves at 60 a second, enough to even out one move's
/// jitter and short enough to be the speed of the flick itself. Held still
/// this long before letting go, the model does not spin.
pub const FLICK_SECONDS: f64 = 0.08;

/// A press whose pointer stays within this many CSS pixels of where it went
/// down, along both axes, is a click, not a flick: let go, it leaves no
/// spin. A click or a tap often slips a pixel or two in a few milliseconds,
/// which measured as a flick would set the model drifting. It is the radius
/// within which the dashboard's gesture controller still counts a press as
/// a click toward a double-click (`DOUBLE_CLICK_RADIUS_PX`).
pub const CLICK_SLOP_PIXELS: f32 = 6.0;

/// The fastest a flick sets a model turning, in degrees a second: five turns
/// a second, 30 degrees a frame at 60 frames a second, so each frame still
/// shows the model a twelfth of a turn on from the last instead of a blur.
pub const SPIN_LIMIT_DEGREES_PER_SECOND: f32 = 1800.0;

/// The share of its speed a spin keeps each millisecond: the normal
/// deceleration rate of a flicked iOS scroll view
/// (`UIScrollView.DecelerationRate.normal`). A spin keeps 13.5% of its speed
/// after a second and turns, in all, as far as its starting speed would in
/// half a second.
pub const SPIN_KEPT_PER_MILLISECOND: f32 = 0.998;

/// Slower than this, in degrees a second, a spin has stopped: a sixtieth of a
/// second would turn the model under 0.01 degrees, under half a device pixel
/// at the edge of a model drawn 5000 device pixels across.
pub const SPIN_STOPPED_DEGREES_PER_SECOND: f32 = 0.6;

/// A model's turn as the viewer sees it, in degrees (see the module docs).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Turn {
    pub yaw_degrees: f32,
    pub pitch_degrees: f32,
}

impl Turn {
    pub const FLAT: Self = Self {
        yaw_degrees: 0.0,
        pitch_degrees: 0.0,
    };

    /// This turn carried on by a drag `across` and `down` a viewer `height`
    /// tall, all three in the same unit. Side to side has no limit; up and
    /// down stops at `PITCH_LIMIT_DEGREES` either way.
    pub fn dragged(self, across: f32, down: f32, height: f32) -> Self {
        if !height.is_finite() || height <= 0.0 || !across.is_finite() || !down.is_finite() {
            return self;
        }
        let per_unit = DEGREES_PER_HEIGHT / height;
        Self {
            yaw_degrees: self.yaw_degrees + across * per_unit,
            pitch_degrees: (self.pitch_degrees - down * per_unit)
                .clamp(-PITCH_LIMIT_DEGREES, PITCH_LIMIT_DEGREES),
        }
    }

    /// The same turn with its yaw within half a turn of flat, so a way back
    /// to flat never goes the long way round.
    pub fn nearest_flat(self) -> Self {
        let yaw = (self.yaw_degrees + 180.0).rem_euclid(360.0) - 180.0;
        Self {
            yaw_degrees: yaw,
            ..self
        }
    }

    fn towards(self, goal: Self, share: f32) -> Self {
        Self {
            yaw_degrees: self.yaw_degrees + (goal.yaw_degrees - self.yaw_degrees) * share,
            pitch_degrees: self.pitch_degrees + (goal.pitch_degrees - self.pitch_degrees) * share,
        }
    }
}

/// How fast a let-go model turns on by itself, in degrees a second each way.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spin {
    pub yaw_degrees_per_second: f32,
    pub pitch_degrees_per_second: f32,
}

/// How long a spin lasts, in seconds: the time over which its speed falls to
/// 1/e of what it was, and so the time its starting speed would take to turn
/// it as far as it turns in all.
fn spin_seconds() -> f64 {
    -1.0 / (1000.0 * f64::from(SPIN_KEPT_PER_MILLISECOND).ln())
}

impl Spin {
    pub const STILL: Self = Self {
        yaw_degrees_per_second: 0.0,
        pitch_degrees_per_second: 0.0,
    };

    /// A spin starting at these speeds, in the flick's direction but no
    /// faster than `SPIN_LIMIT_DEGREES_PER_SECOND` in all; a way slower than
    /// `SPIN_STOPPED_DEGREES_PER_SECOND` does not spin.
    pub fn starting(yaw_degrees_per_second: f32, pitch_degrees_per_second: f32) -> Self {
        if !yaw_degrees_per_second.is_finite() || !pitch_degrees_per_second.is_finite() {
            return Self::STILL;
        }
        let speed = yaw_degrees_per_second.hypot(pitch_degrees_per_second);
        let share = if speed > SPIN_LIMIT_DEGREES_PER_SECOND {
            SPIN_LIMIT_DEGREES_PER_SECOND / speed
        } else {
            1.0
        };
        let way = |speed: f32| {
            let speed = speed * share;
            if speed.abs() < SPIN_STOPPED_DEGREES_PER_SECOND {
                0.0
            } else {
                speed
            }
        };
        Self {
            yaw_degrees_per_second: way(yaw_degrees_per_second),
            pitch_degrees_per_second: way(pitch_degrees_per_second),
        }
    }

    /// Whether the model still turns.
    pub fn spinning(&self) -> bool {
        *self != Self::STILL
    }

    /// How fast the model turns, in degrees a second, both ways together.
    pub fn degrees_per_second(&self) -> f32 {
        self.yaw_degrees_per_second
            .hypot(self.pitch_degrees_per_second)
    }

    /// `turn` carried on `seconds` by this spin, which slows down as it goes.
    /// Each way stops exactly where its speed falls below
    /// `SPIN_STOPPED_DEGREES_PER_SECOND`. Up and down stops at
    /// `PITCH_LIMIT_DEGREES`, which takes all of that way's spin: the model
    /// stays there, with no bounce. It moves along the path the spin takes
    /// in time, so it turns as far, and stops at the same place, whatever
    /// the frame rate.
    pub fn advance(&mut self, turn: Turn, seconds: f32) -> Turn {
        let seconds = if seconds.is_finite() {
            f64::from(seconds.max(0.0))
        } else {
            0.0
        };
        let kept = f64::from(SPIN_KEPT_PER_MILLISECOND).powf(seconds * 1000.0);
        let lasting = spin_seconds();
        let stopped = f64::from(SPIN_STOPPED_DEGREES_PER_SECOND);
        // How far one way turns this step; it leaves that way's speed after
        // the step.
        let way = |speed: &mut f32| -> f32 {
            let now = f64::from(*speed);
            let after = now * kept;
            let travelled = if after.abs() < stopped {
                // It slows below the stop within this step: it turns as far
                // as it does until then, and stops there.
                *speed = 0.0;
                (now.abs() - stopped).max(0.0) * lasting * now.signum()
            } else {
                *speed = after as f32;
                (now - after) * lasting
            };
            travelled as f32
        };
        let yaw = turn.yaw_degrees + way(&mut self.yaw_degrees_per_second);
        let pitch = turn.pitch_degrees + way(&mut self.pitch_degrees_per_second);
        let held = pitch.clamp(-PITCH_LIMIT_DEGREES, PITCH_LIMIT_DEGREES);
        if held != pitch {
            self.pitch_degrees_per_second = 0.0;
        }
        Turn {
            yaw_degrees: yaw,
            pitch_degrees: held,
        }
    }
}

/// Where a drag has put the model lately, by the pointer's own clock: what
/// the spin a release leaves is measured from.
#[derive(Clone, Debug, PartialEq)]
pub struct DragTrail {
    /// The model's turn and when the pointer put it there, in seconds,
    /// oldest first: the press, then each move, back to the newest one at
    /// least `FLICK_SECONDS` before the latest.
    points: Vec<(f64, Turn)>,
    /// Where the pointer went down, in CSS pixels, while it has stayed
    /// within `CLICK_SLOP_PIXELS` of it: the drag is still a click. `None`
    /// once it has gone further, after which it is a drag for good.
    click: Option<(f32, f32)>,
}

impl DragTrail {
    /// A drag pressed at `seconds` on the pointer's clock, at `point` in CSS
    /// pixels, on a model at `turn`.
    pub fn pressed(seconds: f64, point: (f32, f32), turn: Turn) -> Self {
        Self {
            points: vec![(if seconds.is_finite() { seconds } else { 0.0 }, turn)],
            click: Some(point),
        }
    }

    /// The drag moved the pointer to `point`, in CSS pixels, and the model
    /// to `turn`, at `seconds`. A time before the latest one counts as the
    /// latest.
    pub fn moved(&mut self, seconds: f64, point: (f32, f32), turn: Turn) {
        if let Some(press) = self.click
            && ((point.0 - press.0).abs() > CLICK_SLOP_PIXELS
                || (point.1 - press.1).abs() > CLICK_SLOP_PIXELS)
        {
            self.click = None;
        }
        let seconds = self.at_or_after_latest(seconds);
        self.points.push((seconds, turn));
        let horizon = seconds - FLICK_SECONDS;
        if let Some(oldest) = self.points.iter().rposition(|(at, _)| *at <= horizon) {
            self.points.drain(..oldest);
        }
    }

    /// The spin a release at `seconds` leaves the model with: the drag's
    /// average speed over the last `FLICK_SECONDS` before it, or since the
    /// press if that was later. A pointer held still that long before
    /// letting go leaves none, and a shorter pause leaves less. A click, a
    /// press that never strayed past `CLICK_SLOP_PIXELS`, leaves none.
    pub fn spin_at(&self, seconds: f64) -> Spin {
        if self.click.is_some() {
            return Spin::STILL;
        }
        let release = self.at_or_after_latest(seconds);
        let Some(&(_, last)) = self.points.last() else {
            return Spin::STILL;
        };
        let from = release - FLICK_SECONDS;
        let (start_seconds, start) = match self.points.iter().rposition(|(at, _)| *at <= from) {
            // Still since before the stretch began.
            Some(index) if index + 1 == self.points.len() => return Spin::STILL,
            // Where the model was as the stretch began, between the two
            // points either side of it.
            Some(index) => {
                let ((before_at, before), (after_at, after)) =
                    (self.points[index], self.points[index + 1]);
                (
                    from,
                    before.towards(after, ((from - before_at) / (after_at - before_at)) as f32),
                )
            }
            None => self.points[0],
        };
        let span = release - start_seconds;
        if span <= 0.0 {
            return Spin::STILL;
        }
        let per_second = |moved: f32| (f64::from(moved) / span) as f32;
        Spin::starting(
            per_second(last.yaw_degrees - start.yaw_degrees),
            per_second(last.pitch_degrees - start.pitch_degrees),
        )
    }

    fn at_or_after_latest(&self, seconds: f64) -> f64 {
        let latest = self.points.last().map_or(f64::NEG_INFINITY, |(at, _)| *at);
        if seconds.is_finite() {
            seconds.max(latest)
        } else {
            latest.max(0.0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32, within: f32) -> bool {
        (a - b).abs() <= within
    }

    #[test]
    fn a_drag_across_the_viewer_s_height_is_a_full_turn_on_both_axes() {
        // Right turns the right edge away; a quarter of the height is a
        // quarter turn, in any unit.
        let across = Turn::FLAT.dragged(250.0, 0.0, 1000.0);
        assert!(
            close(across.yaw_degrees, 90.0, 1e-4) && across.pitch_degrees == 0.0,
            "{across:?}"
        );
        assert_eq!(Turn::FLAT.dragged(0.25, 0.0, 1.0), across);
        // A whole height across is a whole turn, and side to side goes on.
        let twice = Turn::FLAT.dragged(2000.0, 0.0, 1000.0);
        assert!(close(twice.yaw_degrees, 720.0, 1e-3), "{twice:?}");
        // Up tips the top away; down tips it towards the viewer.
        assert!(close(
            Turn::FLAT.dragged(0.0, -50.0, 1000.0).pitch_degrees,
            18.0,
            1e-4
        ));
        assert!(close(
            Turn::FLAT.dragged(0.0, 50.0, 1000.0).pitch_degrees,
            -18.0,
            1e-4
        ));
        // A drag carries on from where the model is.
        let on = Turn {
            yaw_degrees: 30.0,
            pitch_degrees: 10.0,
        }
        .dragged(-100.0, 0.0, 1000.0);
        assert!(
            close(on.yaw_degrees, -6.0, 1e-4) && on.pitch_degrees == 10.0,
            "{on:?}"
        );
        // A viewer with no height turns nothing.
        assert_eq!(on.dragged(10.0, 10.0, 0.0), on);
    }

    #[test]
    fn up_and_down_stops_just_short_of_straight_up_or_down() {
        assert!(PITCH_LIMIT_DEGREES < 90.0 && PITCH_LIMIT_DEGREES > 89.999);
        let up = Turn::FLAT.dragged(0.0, -900.0, 1000.0);
        assert_eq!(up.pitch_degrees, PITCH_LIMIT_DEGREES);
        let down = Turn::FLAT.dragged(0.0, 900.0, 1000.0);
        assert_eq!(down.pitch_degrees, -PITCH_LIMIT_DEGREES);
        // Past the stop, coming back turns at once: the stop holds the
        // model, not the drag.
        let back = up.dragged(0.0, 50.0, 1000.0);
        assert!(close(back.pitch_degrees, 90.0 - 18.0, 1e-3), "{back:?}");
    }

    #[test]
    fn the_shortest_way_back_to_flat_never_goes_round() {
        let nearest = |yaw: f32| {
            Turn {
                yaw_degrees: yaw,
                pitch_degrees: 5.0,
            }
            .nearest_flat()
        };
        assert!(close(nearest(700.0).yaw_degrees, -20.0, 1e-3));
        assert!(close(nearest(-200.0).yaw_degrees, 160.0, 1e-3));
        assert!(close(nearest(30.0).yaw_degrees, 30.0, 1e-5));
        assert_eq!(nearest(700.0).pitch_degrees, 5.0);
    }

    /// Where the pointer is once it has turned the model from flat to
    /// `turn` in a viewer 3600 CSS pixels tall: ten pixels a degree.
    fn pointer(turn: Turn) -> (f32, f32) {
        (turn.yaw_degrees * 10.0, -turn.pitch_degrees * 10.0)
    }

    fn pressed(seconds: f64, turn: Turn) -> DragTrail {
        DragTrail::pressed(seconds, pointer(turn), turn)
    }

    fn moved(trail: &mut DragTrail, seconds: f64, turn: Turn) {
        trail.moved(seconds, pointer(turn), turn);
    }

    /// A drag pressed at `start` seconds that turns the model `per_move`
    /// each sixtieth of a second for `moves` moves, and when its last move
    /// was.
    fn steady_drag(start: f64, per_move: Turn, moves: usize) -> (DragTrail, f64) {
        let mut trail = pressed(start, Turn::FLAT);
        let mut turn = Turn::FLAT;
        let mut at = start;
        for _ in 0..moves {
            at += 1.0 / 60.0;
            turn = Turn {
                yaw_degrees: turn.yaw_degrees + per_move.yaw_degrees,
                pitch_degrees: turn.pitch_degrees + per_move.pitch_degrees,
            };
            moved(&mut trail, at, turn);
        }
        (trail, at)
    }

    fn spin_close(spin: Spin, want: (f32, f32), within: f32) -> bool {
        close(spin.yaw_degrees_per_second, want.0, within)
            && close(spin.pitch_degrees_per_second, want.1, within)
    }

    #[test]
    fn a_release_spins_the_model_at_the_drag_s_speed_over_its_last_80_ms() {
        // Three degrees across and one up each sixtieth of a second is 180
        // and 60 degrees a second, on a pointer clock hours in.
        let start = 4.0 * 3600.0;
        let (trail, last) = steady_drag(
            start,
            Turn {
                yaw_degrees: 3.0,
                pitch_degrees: 1.0,
            },
            30,
        );
        let spin = trail.spin_at(last);
        assert!(spin_close(spin, (180.0, 60.0), 0.05), "{spin:?}");
        // Only the last stretch counts: a drag that was fast and slowed to a
        // degree a move for its last 80 ms spins at 60 degrees a second.
        let (mut trail, mut at) = steady_drag(
            start,
            Turn {
                yaw_degrees: 20.0,
                pitch_degrees: 0.0,
            },
            20,
        );
        let mut yaw = 400.0;
        for _ in 0..6 {
            at += 1.0 / 60.0;
            yaw += 1.0;
            moved(
                &mut trail,
                at,
                Turn {
                    yaw_degrees: yaw,
                    pitch_degrees: 0.0,
                },
            );
        }
        assert!(
            spin_close(trail.spin_at(at), (60.0, 0.0), 0.05),
            "{:?}",
            trail.spin_at(at)
        );
        // A quick flick from a still press is measured since the press: 30
        // degrees in 40 ms is 750 degrees a second.
        let mut flick = pressed(start, Turn::FLAT);
        for (ms, yaw) in [(10.0, 5.0), (20.0, 12.0), (30.0, 20.0), (40.0, 30.0)] {
            moved(
                &mut flick,
                start + ms / 1000.0,
                Turn {
                    yaw_degrees: yaw,
                    pitch_degrees: 0.0,
                },
            );
        }
        assert!(
            spin_close(flick.spin_at(start + 0.04), (750.0, 0.0), 0.5),
            "{:?}",
            flick.spin_at(start + 0.04)
        );
        // Moves far apart: where the model was 80 ms before letting go lies
        // between them. 40 degrees in 200 ms is 200 degrees a second; let go
        // 20 ms after that move, the last 80 ms held 60 ms of it, so 150.
        let mut sparse = pressed(0.0, Turn::FLAT);
        moved(
            &mut sparse,
            0.2,
            Turn {
                yaw_degrees: 40.0,
                pitch_degrees: 0.0,
            },
        );
        assert!(
            spin_close(sparse.spin_at(0.22), (150.0, 0.0), 0.05),
            "{:?}",
            sparse.spin_at(0.22)
        );
        // A press let go without a move leaves the model still.
        assert_eq!(
            pressed(start, Turn::FLAT).spin_at(start + 0.01),
            Spin::STILL
        );
        assert_eq!(pressed(start, Turn::FLAT).spin_at(start), Spin::STILL);
    }

    #[test]
    fn a_pause_before_letting_go_leaves_no_spin() {
        let (trail, last) = steady_drag(
            10.0,
            Turn {
                yaw_degrees: 6.0,
                pitch_degrees: -2.0,
            },
            40,
        );
        assert!(trail.spin_at(last).spinning());
        // Held still for the whole stretch, or longer, it does not spin.
        assert_eq!(trail.spin_at(last + FLICK_SECONDS), Spin::STILL);
        assert_eq!(trail.spin_at(last + 0.3), Spin::STILL);
        // A shorter pause leaves the share of the stretch it was moving.
        let half = trail.spin_at(last + FLICK_SECONDS / 2.0);
        assert!(spin_close(half, (180.0, -60.0), 0.05), "{half:?}");
        // A release time before the last move counts as the last move.
        assert_eq!(trail.spin_at(last - 1.0), trail.spin_at(last));
    }

    #[test]
    fn a_click_that_slips_a_few_pixels_leaves_no_spin() {
        // A click beside the model on a 1080 px Play area that slips a pixel
        // 5 ms after the press and lets go 10 ms after it has turned the
        // model a third of a degree: measured as a flick, 33 degrees a
        // second, which would turn it 16 more. It is a click.
        let height = 1080.0;
        let mut slip = DragTrail::pressed(0.0, (500.0, 300.0), Turn::FLAT);
        slip.moved(0.005, (501.0, 300.0), Turn::FLAT.dragged(1.0, 0.0, height));
        assert_eq!(slip.spin_at(0.01), Spin::STILL);
        // Up to six pixels either way, however quickly, it is still a click.
        let mut edge = DragTrail::pressed(0.0, (500.0, 300.0), Turn::FLAT);
        edge.moved(0.03, (506.0, 294.0), Turn::FLAT.dragged(6.0, -6.0, height));
        assert_eq!(edge.spin_at(0.06), Spin::STILL);
        // A seventh pixel makes it a flick.
        edge.moved(0.04, (507.0, 294.0), Turn::FLAT.dragged(7.0, -6.0, height));
        assert!(edge.spin_at(0.04).spinning());
        // Once past, it stays a drag: brought back to where it went down
        // and let go moving, it spins the way it was going.
        let mut back = DragTrail::pressed(0.0, (500.0, 300.0), Turn::FLAT);
        back.moved(0.1, (540.0, 300.0), Turn::FLAT.dragged(40.0, 0.0, height));
        back.moved(0.15, (502.0, 300.0), Turn::FLAT.dragged(2.0, 0.0, height));
        let spin = back.spin_at(0.15);
        assert!(spin.yaw_degrees_per_second < -100.0, "{spin:?}");
    }

    #[test]
    fn a_flick_never_sets_the_model_turning_faster_than_five_turns_a_second() {
        // A flick 400 px right and 200 px up in 20 ms, across a 1000 px Play
        // area, is 7200 and 3600 degrees a second: it starts at the limit,
        // in the flick's direction.
        let mut trail = pressed(0.0, Turn::FLAT);
        moved(&mut trail, 0.02, Turn::FLAT.dragged(400.0, -200.0, 1000.0));
        let spin = trail.spin_at(0.02);
        assert!(
            close(
                spin.degrees_per_second(),
                SPIN_LIMIT_DEGREES_PER_SECOND,
                0.01
            ),
            "{spin:?}"
        );
        assert!(
            close(
                spin.pitch_degrees_per_second / spin.yaw_degrees_per_second,
                0.5,
                1e-4
            ),
            "{spin:?}"
        );
        assert!(close(
            Spin::starting(-9000.0, 0.0).yaw_degrees_per_second,
            -1800.0,
            1e-3
        ));
        // Slower than the stop either way, that way does not spin at all.
        assert_eq!(Spin::starting(0.5, -0.5), Spin::STILL);
        assert_eq!(
            Spin::starting(90.0, 0.3),
            Spin {
                yaw_degrees_per_second: 90.0,
                pitch_degrees_per_second: 0.0
            }
        );
        assert_eq!(Spin::starting(f32::NAN, 10.0), Spin::STILL);
    }

    /// Spins `spin` on from `turn` at `hertz` until it stops, and returns
    /// where it stopped and after how long.
    fn spin_out(mut spin: Spin, mut turn: Turn, hertz: f32) -> (Turn, f32) {
        let mut seconds = 0.0;
        while spin.spinning() {
            turn = spin.advance(turn, 1.0 / hertz);
            seconds += 1.0 / hertz;
            assert!(seconds < 10.0, "still spinning after 10 s: {spin:?}");
        }
        (turn, seconds)
    }

    #[test]
    fn a_spin_slows_as_a_flicked_ios_scroll_view_does_and_stops_where_it_falls_below_the_stop() {
        // A second on, it keeps 0.998 to the thousandth of its speed.
        let mut spin = Spin::starting(360.0, -120.0);
        let after = spin.advance(Turn::FLAT, 1.0);
        let kept = 0.998f32.powi(1000);
        assert!(
            spin_close(spin, (360.0 * kept, -120.0 * kept), 0.01),
            "{spin:?}"
        );
        // It has turned as far as the speed it lost would in 0.4995 s.
        let lasting = -1.0 / (1000.0 * 0.998f32.ln());
        assert!(
            close(after.yaw_degrees, 360.0 * (1.0 - kept) * lasting, 0.01),
            "{after:?}"
        );
        // It stops where its speed falls to 0.6 degrees a second: after
        // 0.4995 s times ln(360 / 0.6), having turned (360 - 0.6) times
        // 0.4995 s in all.
        let (stopped, seconds) = spin_out(Spin::starting(360.0, 0.0), Turn::FLAT, 60.0);
        assert!(
            close(seconds, lasting * (360.0f32 / 0.6).ln(), 1.0 / 60.0),
            "{seconds}"
        );
        assert!(
            close(stopped.yaw_degrees, (360.0 - 0.6) * lasting, 0.01),
            "{stopped:?}"
        );
        // How far it turns in all grows with the flick: a gentle 100 px a
        // second across a 1000 px Play area (36 degrees a second) turns it
        // 18 degrees, and one at the limit two and a half turns.
        let total = |speed: f32| {
            spin_out(Spin::starting(speed, 0.0), Turn::FLAT, 60.0)
                .0
                .yaw_degrees
        };
        assert!(close(total(36.0), 17.68, 0.01), "{}", total(36.0));
        assert!(close(
            total(720.0),
            2.0 * total(360.0) + 0.6 * lasting,
            0.02
        ));
        let hardest = -total(-SPIN_LIMIT_DEGREES_PER_SECOND) / 360.0;
        assert!(close(hardest, 2.497, 0.001), "{hardest} turns");
    }

    #[test]
    fn a_spin_turns_as_far_and_stops_in_the_same_place_at_30_60_and_120_frames_a_second() {
        let from = Turn {
            yaw_degrees: 15.0,
            pitch_degrees: -10.0,
        };
        let spin = Spin::starting(1500.0, 400.0);
        let (sixty, sixty_seconds) = spin_out(spin, from, 60.0);
        for hertz in [30.0, 120.0, 144.0] {
            let (other, seconds) = spin_out(spin, from, hertz);
            assert!(
                close(other.yaw_degrees, sixty.yaw_degrees, 0.02),
                "{hertz} Hz: {other:?} {sixty:?}"
            );
            assert!(
                close(other.pitch_degrees, sixty.pitch_degrees, 0.02),
                "{hertz} Hz: {other:?} {sixty:?}"
            );
            assert!(
                close(seconds, sixty_seconds, 1.0 / 30.0),
                "{hertz} Hz: {seconds} {sixty_seconds}"
            );
        }
        // Uneven frames land in the same place too.
        let mut uneven = spin;
        let mut turn = from;
        let mut step = 0;
        while uneven.spinning() {
            turn = uneven.advance(turn, [0.004, 0.016, 0.033, 0.009, 0.0][step % 5]);
            step += 1;
        }
        assert!(
            close(turn.yaw_degrees, sixty.yaw_degrees, 0.02),
            "{turn:?} {sixty:?}"
        );
        assert!(
            close(turn.pitch_degrees, sixty.pitch_degrees, 0.02),
            "{turn:?} {sixty:?}"
        );
    }

    #[test]
    fn a_spin_that_reaches_the_up_and_down_stop_is_taken_there_with_no_bounce() {
        // Tipped 80 degrees and flicked further up, the top would turn past
        // straight up: it stops at the limit and stays there while the side
        // to side spin carries on.
        let mut spin = Spin::starting(600.0, 300.0);
        let mut turn = Turn {
            yaw_degrees: 0.0,
            pitch_degrees: 80.0,
        };
        let mut highest = turn.pitch_degrees;
        let mut held_at = None;
        while spin.spinning() {
            turn = spin.advance(turn, 1.0 / 60.0);
            assert!(
                turn.pitch_degrees >= highest,
                "no bounce: {turn:?} after {highest}"
            );
            highest = turn.pitch_degrees;
            if turn.pitch_degrees == PITCH_LIMIT_DEGREES && held_at.is_none() {
                assert_eq!(
                    spin.pitch_degrees_per_second, 0.0,
                    "the stop takes the up and down spin"
                );
                assert!(spin.yaw_degrees_per_second > 0.0);
                held_at = Some(turn.yaw_degrees);
            }
        }
        assert_eq!(turn.pitch_degrees, PITCH_LIMIT_DEGREES);
        assert!(
            turn.yaw_degrees > held_at.expect("it reached the stop") + 10.0,
            "{turn:?}"
        );
        // Side to side it went as far as it would have without the stop.
        let (free, _) = spin_out(Spin::starting(600.0, 0.0), Turn::FLAT, 60.0);
        assert!(
            close(turn.yaw_degrees, free.yaw_degrees, 0.01),
            "{turn:?} {free:?}"
        );
        // Flicked down from the bottom stop, it goes nowhere that way.
        let mut down = Spin::starting(0.0, -200.0);
        let bottom = Turn {
            yaw_degrees: 0.0,
            pitch_degrees: -PITCH_LIMIT_DEGREES,
        };
        assert_eq!(down.advance(bottom, 1.0 / 60.0), bottom);
        assert!(!down.spinning());
    }
}
