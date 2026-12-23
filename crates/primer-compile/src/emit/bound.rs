//! A key's eased segment held at a property's bound, as CSS holds an
//! animated value to the range its property takes.
//!
//! **Where a curve passes a bound.** A `cubic-bezier()` whose `y1` or `y2`
//! is outside 0 to 1 passes the ends of its segment: `opacity` eased from
//! 0 to 1 along `cubic-bezier(0, 2, 1, 2)` would reach 1.625. CSS holds the
//! value a property takes to its range, so a browser draws 1 there. The
//! segment is cut where its curve crosses a bound of the property's range
//! ([`ValueKind::range`](primer_plan::property::ValueKind::range)): the curve up to the
//! crossing, a hold at the bound while the curve is past it, then the curve
//! after, each crossing found exactly on the curve and put on the nearest
//! whole frame, a millisecond. A stretch past the bound that starts and
//! ends inside one frame holds nothing.
//!
//! **The pieces.** Each part of the curve inside the range is the part of
//! the same cubic between its two crossings, cut from it on both axes, and
//! written as a value curve (`CubicValue`): its controls hold the values
//! themselves, so a part that starts and ends at the same value, which a
//! curve that passes a bound and comes back to end on it gives, still
//! draws. A part's time controls can fall outside 0 to 1 while its time
//! still only moves forward, which is the shape the scene takes
//! ([`super::animation_graph::cubic_time_moves_forward`]). A stretch past the
//! bound is a held key at the bound, followed by a key at the bound too,
//! so it holds whichever way the timeline plays.
//!
//! **Bounded.** A segment's two bounds each cross a cubic at most three
//! times, so a segment becomes at most seven pieces, and finding the
//! crossings is a fixed number of steps.

use super::animation_graph::{KeyFrameInterpolation, cubic_time_moves_forward};

/// How many times a crossing's bracket is halved: past 64 its two ends are
/// neighbors among the doubles between 0 and 1 that matter here.
const HALVINGS: usize = 64;

/// How far a part's time controls are first drawn toward a straight time
/// when rounding them steps their time back, a share of the way: well
/// under what rounding to an `f32` moves them. Each try after draws them
/// twice as far, so [`STRAIGHTENINGS`] tries reach the straight time.
const FIRST_STRAIGHTENING: f64 = 1.0 / (1u64 << 40) as f64;
const STRAIGHTENINGS: usize = 42;

/// One key of a track: its frame, its value, and the curve to the next.
pub(super) type Key = (f32, f32, KeyFrameInterpolation);

/// Where along a part of the curve each piece ends: its parameter, and,
/// for a crossing, the bound it crosses.
#[derive(Clone, Copy)]
struct Cut {
    at: f64,
    bound: Option<f64>,
}

/// A cubic's coordinate at `t`, by its four points.
pub(super) fn cubic([p0, p1, p2, p3]: [f64; 4], t: f64) -> f64 {
    let s = 1.0 - t;
    s * s * s * p0 + 3.0 * s * s * t * p1 + 3.0 * s * t * t * p2 + t * t * t * p3
}

/// The parameter where a cubic of the points `[0, x1, x2, 1]`, whose time
/// only moves forward, reaches the normalized time `x`.
pub(super) fn along(x1: f64, x2: f64, x: f64) -> f64 {
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..HALVINGS { // unmetered: a fixed count
        let middle = 0.5 * (low + high);
        if cubic([0.0, x1, x2, 1.0], middle) < x {
            low = middle;
        } else {
            high = middle;
        }
    }
    0.5 * (low + high)
}

/// The part of a cubic between `from` and `to` along it, as its own four
/// points (de Casteljau's cut, twice).
pub(super) fn part(points: [f64; 4], from: f64, to: f64) -> [f64; 4] {
    let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
    let cut = |[p0, p1, p2, p3]: [f64; 4], t: f64| {
        let (a, b, c) = (lerp(p0, p1, t), lerp(p1, p2, t), lerp(p2, p3, t));
        let (d, e) = (lerp(a, b, t), lerp(b, c, t));
        let f = lerp(d, e, t);
        ([p0, a, d, f], [f, e, c, p3])
    };
    let after = if from > 0.0 { cut(points, from).1 } else { points };
    if to >= 1.0 {
        return after;
    }
    cut(after, (to - from) / (1.0 - from)).0
}

/// Where between 0 and 1 a cubic of the points `[0, y1, y2, 1]` turns:
/// the roots of its derivative, a quadratic, in order.
pub(super) fn turns(y1: f64, y2: f64) -> Vec<f64> {
    // `B'(u) / 3 = a u² + b u + c`.
    let (a, b, c) = (3.0 * y1 - 3.0 * y2 + 1.0, 2.0 * y2 - 4.0 * y1, y1);
    let mut roots = Vec::new();
    if a == 0.0 {
        if b != 0.0 {
            roots.push(-c / b);
        }
    } else {
        let discriminant = b * b - 4.0 * a * c;
        if discriminant >= 0.0 {
            let q = -0.5 * (b + b.signum() * discriminant.sqrt());
            roots.push(q / a);
            if q != 0.0 {
                roots.push(c / q);
            }
        }
    }
    roots.retain(|root| *root > 0.0 && *root < 1.0); // unmetered: two at most
    roots.sort_by(f64::total_cmp); // unmetered: two at most
    roots
}

/// The least and the most a cubic curve with the time controls `y1` and
/// `y2` eases to between its two keys, as a share of the way from the
/// first to the second: 0 and 1 for a curve that stays between them.
pub(crate) fn reach(y1: f64, y2: f64) -> (f64, f64) {
    let points = [0.0, y1, y2, 1.0];
    // unmetered: two turns at most
    turns(y1, y2).into_iter().map(|t| cubic(points, t)).fold((0.0, 1.0), |(least, most), y| (least.min(y), most.max(y)))
}

/// Where `value` crosses `bound` between `from` and `to`, along which it
/// only rises or only falls: none when it is on one side at both ends.
pub(super) fn crossing(value: &dyn Fn(f64) -> f64, bound: f64, from: f64, to: f64) -> Option<f64> {
    let (start, end) = (value(from) - bound, value(to) - bound);
    if !(start < 0.0 && end > 0.0 || start > 0.0 && end < 0.0) {
        return None;
    }
    let (mut low, mut high) = (from, to);
    for _ in 0..HALVINGS { // unmetered: a fixed count
        let middle = 0.5 * (low + high);
        if (value(middle) - bound > 0.0) == (start > 0.0) {
            low = middle;
        } else {
            high = middle;
        }
    }
    Some(0.5 * (low + high))
}

/// How a piece of a cut segment plays from its first frame.
#[derive(Clone, Copy)]
enum Piece {
    /// The cubic's own part between these two parameters.
    Part([f64; 2]),
    /// Held at a bound, past the range.
    Past,
    /// Straight from the segment's own key to a bound, or back.
    Straight,
}

/// The least whole frame the scene stores (an `f32`) after `frame`: the
/// next whole number, or past 2^24, where an `f32` holds only some whole
/// numbers, the next one it holds. `None` past the largest.
fn after(frame: f32) -> Option<f32> {
    let next = (f64::from(frame).floor() + 1.0) as f32;
    let next = if next > frame { next } else { frame.next_up() };
    next.is_finite().then_some(next)
}

/// The greatest whole frame the scene stores before `frame`, as
/// [`after`] finds the least after it.
fn before(frame: f32) -> Option<f32> {
    let next = (f64::from(frame).ceil() - 1.0) as f32;
    let next = if next < frame { next } else { frame.next_down() };
    next.is_finite().then_some(next)
}

/// A number as the scene stores it, an `f32`, held to the largest of its
/// sign ([`crate::check::held_number`]). A `NaN` stays one.
pub(super) fn stored(number: f64) -> f32 {
    crate::check::held_number(number).map_or(f32::NAN, |number| number as f32)
}

/// A part's time controls as the scene stores them, its time moving only
/// forward: a part of a curve whose time does keeps it, and rounding each
/// to an `f32` can make a part that stops for an instant step back by a
/// rounding's width, so such a part is drawn toward a straight time,
/// `(1/3, 2/3)`, as little as keeps it forward. The controls whose time
/// moves forward are the points where a straight line in `t` stays at 0
/// or above, a convex set the straight time is inside.
pub(super) fn forward(x1: f64, x2: f64) -> (f32, f32) {
    let (straight1, straight2) = (1.0 / 3.0, 2.0 / 3.0);
    let mut toward = 0.0;
    for _ in 0..STRAIGHTENINGS { // unmetered: a fixed count
        let (one, two) = (stored(x1 + (straight1 - x1) * toward), stored(x2 + (straight2 - x2) * toward));
        if cubic_time_moves_forward(one, two) {
            return (one, two);
        }
        toward = if toward == 0.0 { FIRST_STRAIGHTENING } else { (toward * 2.0).min(1.0) };
    }
    (straight1 as f32, straight2 as f32)
}

/// The keys from `from` to just before `to` of a segment from the key
/// `(from, start)` to the key `(to, end)` along `cubic-bezier(x1, y1, x2,
/// y2)`, of a number held to `range`, where its curve passes a bound of
/// it: `None` where it passes none, and the segment stays one key.
pub(super) fn held(from: f32, start: f32, to: f32, end: f32, [x1, y1, x2, y2]: [f32; 4], (least, most): (Option<f64>, Option<f64>)) -> Option<Vec<Key>> {
    let (y1, y2) = (f64::from(y1), f64::from(y2));
    if least.is_none() && most.is_none() || start == end || (0.0..=1.0).contains(&y1) && (0.0..=1.0).contains(&y2) || to <= from {
        return None;
    }
    let (v0, v1) = (f64::from(start), f64::from(end));
    let values = [v0, v0 + (v1 - v0) * y1, v0 + (v1 - v0) * y2, v1];
    let times = [0.0, f64::from(x1), f64::from(x2), 1.0];
    let value = |u: f64| cubic(values, u);
    // Each stretch along which the value only rises or only falls, and
    // where it crosses each bound in it.
    let mut ends = vec![0.0];
    ends.extend(turns(y1, y2)); // unmetered: two at most
    ends.push(1.0);
    let mut cuts = vec![Cut { at: 0.0, bound: None }];
    for bound in [least, most].into_iter().flatten() { // unmetered: two at most
        for stretch in ends.windows(2) { // unmetered: three at most
            if let Some(at) = crossing(&value, bound, stretch[0], stretch[1]) {
                cuts.push(Cut { at, bound: Some(bound) });
            }
        }
    }
    cuts.sort_by(|a, b| a.at.total_cmp(&b.at)); // unmetered: seven at most
    cuts.push(Cut { at: 1.0, bound: None });
    // Whether each piece between two cuts is past a bound, by its middle.
    let past = |from: f64, to: f64| {
        let middle = value(0.5 * (from + to));
        least.is_some_and(|least| middle < least) || most.is_some_and(|most| middle > most)
    };
    if !cuts.windows(2).any(|pair| past(pair[0].at, pair[1].at)) { // unmetered: seven at most
        return None;
    }
    // The first and last whole frames the scene stores (an `f32`, which
    // past 2^24 holds only every second whole number or fewer) strictly
    // between the segment's own two. A segment with none, such as one of
    // one frame, has no frame between its keys to put a crossing on: it
    // eases straight from one key to the next, inside the range as both
    // are.
    let (Some(lowest), Some(highest)) = (after(from), before(to)) else {
        return Some(vec![(from, start, KeyFrameInterpolation::Linear)]);
    };
    if lowest > highest {
        return Some(vec![(from, start, KeyFrameInterpolation::Linear)]);
    }
    // Each cut on its nearest frame the scene stores, a crossing on one
    // between the segment's own, so the segment's keys keep their values.
    let (f0, f1) = (f64::from(from), f64::from(to));
    let frames: Vec<f32> = cuts // unmetered: seven at most
        .iter()
        .map(|cut| match cut.bound {
            None if cut.at <= 0.0 => from,
            None => to,
            Some(_) => ((f0 + cubic(times, cut.at) * (f1 - f0)).round() as f32).clamp(lowest, highest),
        })
        .collect();
    // The bound a piece past the range is held at: the one its curve is
    // past at its middle, whichever bound its ends were cut at (two
    // crossings can fall on one parameter, in either order).
    let beyond = |from: f64, to: f64| {
        let middle = value(0.5 * (from + to));
        match least {
            Some(least) if middle < least => least,
            _ => most.unwrap_or(middle),
        }
    };
    // Each piece that lasts a frame or more, from its first frame: the
    // value it starts at, the value its curve ends at, and where along the
    // curve it lies when it is inside the range. A piece inside one frame
    // gives way to the next on that frame.
    let mut pieces: Vec<(f32, f32, f32, Piece)> = Vec::new();
    for at in 0..cuts.len() - 1 { // unmetered: seven at most
        let (first, last) = (cuts[at], cuts[at + 1]);
        if frames[at] == frames[at + 1] {
            continue;
        }
        let (starts, ends) = (first.bound.map_or(start, |bound| bound as f32), last.bound.map_or(end, |bound| bound as f32));
        let key = match (first.bound, last.bound) {
            (None, _) => Some(start),
            (_, None) => Some(end),
            _ => None,
        };
        let piece = if !past(first.at, last.at) {
            (frames[at], starts, ends, Piece::Part([first.at, last.at]))
        } else if key.is_some_and(|key| f64::from(key) != beyond(first.at, last.at)) {
            // A piece from the segment's own key to its first crossing, or
            // from its last to the key, is past only the bound its key sits
            // on. Past the other, it seems so only where its crossing was
            // found a hair beyond the true one (a curve that leaves within a
            // millionth of a frame): it keeps its key's value and eases
            // straight to the bound.
            (frames[at], starts, ends, Piece::Straight)
        } else {
            let held = beyond(first.at, last.at) as f32;
            (frames[at], held, held, Piece::Past)
        };
        pieces.push(piece);
    }
    // Each piece eases to the value the next key holds, the segment's end
    // after the last: a part of the curve, or a hold.
    let mut keys = Vec::new();
    for (at, (frame, starts, ends, inside)) in pieces.iter().enumerate() { // unmetered: seven at most
        let next = pieces.get(at + 1).map_or(end, |next| next.1);
        let interpolation = match inside {
            Piece::Past => KeyFrameInterpolation::Hold,
            Piece::Straight => KeyFrameInterpolation::Linear,
            Piece::Part([first, last]) => {
                let (piece, span) = (part(values, *first, *last), part(times, *first, *last));
                let length = span[3] - span[0];
                if length > 0.0 && *ends == next {
                    let (x1, x2) = forward((span[1] - span[0]) / length, (span[2] - span[0]) / length);
                    KeyFrameInterpolation::CubicValue { x1, y1: stored(piece[1]), x2, y2: stored(piece[2]) }
                } else {
                    // Its end gave way to a piece past the other bound on
                    // the same frame: it eases straight to that, inside
                    // the range as both ends are.
                    KeyFrameInterpolation::Linear
                }
            }
        };
        keys.push((*frame, *starts, interpolation));
    }
    Some(keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The value the keys `keys`, then `(to, end)`, give at `frame`, as the
    /// runtime plays each kind of key.
    fn played(keys: &[Key], to: f32, end: f32, frame: f64) -> f64 {
        let at = keys.iter().rposition(|key| f64::from(key.0) <= frame).expect("a key at or before");
        let (from, start, interpolation) = &keys[at];
        let (next, last) = keys.get(at + 1).map_or((to, end), |next| (next.0, next.1));
        let share = (frame - f64::from(*from)) / (f64::from(next) - f64::from(*from));
        let (start, last) = (f64::from(*start), f64::from(last));
        match interpolation {
            KeyFrameInterpolation::Hold => start,
            KeyFrameInterpolation::Linear => start + (last - start) * share,
            KeyFrameInterpolation::CubicValue { x1, y1, x2, y2 } => {
                cubic([start, f64::from(*y1), f64::from(*y2), last], along(f64::from(*x1), f64::from(*x2), share))
            }
            other => panic!("a part written as {other:?}"),
        }
    }

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    /// Over random curves CSS writes (time controls from 0 to 1, value
    /// controls from -3 to 3) between random keys of an opacity, every
    /// key is inside 0 to 1, every part's time only moves forward, and the
    /// keys play as CSS's value does, the curve held to 0 to 1, away from
    /// the frames a crossing was put on. Some parts' time controls fall
    /// outside 0 to 1.
    #[test]
    fn random_curves_play_as_the_curve_held_to_its_range() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        let (mut cut, mut outside) = (0, 0);
        let (from, to) = (0.0_f32, 100_000.0_f32);
        for _ in 0..4000 {
            let curve = [rng.next(), rng.next() * 6.0 - 3.0, rng.next(), rng.next() * 6.0 - 3.0].map(|n| n as f32);
            let (start, end) = (rng.next() as f32, rng.next() as f32);
            let Some(keys) = held(from, start, to, end, curve, (Some(0.0), Some(1.0))) else { continue };
            cut += 1;
            assert_eq!(keys[0].0, from, "{curve:?}");
            for (frame, value, interpolation) in &keys {
                assert!((0.0..=1.0).contains(value), "{curve:?}: {keys:?}");
                assert!(*frame >= from && *frame < to);
                if let KeyFrameInterpolation::CubicValue { x1, x2, .. } = interpolation {
                    assert!(cubic_time_moves_forward(*x1, *x2), "{curve:?}: {keys:?}");
                    outside += usize::from(!(0.0..=1.0).contains(x1) || !(0.0..=1.0).contains(x2));
                }
            }
            let [x1, y1, x2, y2] = curve.map(f64::from);
            let (v0, v1) = (f64::from(start), f64::from(end));
            for step in 1..200 {
                let frame = f64::from(to) * f64::from(step) / 200.0;
                if keys.iter().any(|key| (f64::from(key.0) - frame).abs() < 2.0) {
                    continue;
                }
                let u = along(x1, x2, frame / f64::from(to));
                let css = cubic([v0, v0 + (v1 - v0) * y1, v0 + (v1 - v0) * y2, v1], u).clamp(0.0, 1.0);
                let written = played(&keys, to, end, frame);
                assert!((written - css).abs() < 2e-3, "{curve:?} {start} {end} at {frame}: {written} != {css}: {keys:?}");
            }
        }
        assert!(cut > 1000, "{cut}");
        assert!(outside > 0, "a part with a time control outside 0 to 1");
    }

    /// The part of `cubic-bezier(0.995, 0.009, 0.148, 1.372)` from 1 to 0
    /// before it reaches 0 at `u = 0.7478619` has its time controls at
    /// 1.1947828 and 0.7354080, and is written with them; from there the
    /// opacity holds at 0 to the end, 623ms into a 1000ms segment.
    #[test]
    fn a_part_keeps_a_time_control_past_one() {
        let keys = held(0.0, 1.0, 1000.0, 0.0, [0.995, 0.009, 0.148, 1.372], (Some(0.0), Some(1.0))).expect("cut");
        let [(0.0, 1.0, KeyFrameInterpolation::CubicValue { x1, x2, .. }), (623.0, 0.0, KeyFrameInterpolation::Hold)] = keys[..] else { panic!("{keys:?}") };
        assert!((x1 - 1.194_782_8).abs() < 1e-6 && (x2 - 0.735_408).abs() < 1e-6, "{keys:?}");
    }

    /// Past 2^24 a frame is stored as an `f32` that holds only every
    /// second whole number: `cubic-bezier(0, 2, 1, 2)` from 0 to 1 between
    /// frames 18000000 and 18000004 passes 1 where `6u(1-u) + u³ = 1`, at
    /// `u = 0.2087122`, whose time `3u² - 2u³ = 0.1124990` is 0.45 frames
    /// in. Held to a frame after the first, that is 18000001, which no
    /// `f32` holds; the crossing goes on 18000002, the one frame the scene
    /// stores between the two, and the segment's first key keeps its frame
    /// and its value. With no stored frame between (18000000 to 18000002),
    /// it eases straight.
    #[test]
    fn a_crossing_goes_on_a_frame_the_scene_stores() {
        let keys = held(18_000_000.0, 0.0, 18_000_004.0, 1.0, [0.0, 2.0, 1.0, 2.0], (Some(0.0), Some(1.0))).expect("cut");
        assert_eq!(keys.iter().map(|key| key.0).collect::<Vec<_>>(), [18_000_000.0, 18_000_002.0], "{keys:?}");
        assert_eq!((keys[0].1, keys[1].1, &keys[1].2), (0.0, 1.0, &KeyFrameInterpolation::Hold), "{keys:?}");
        let keys = held(18_000_000.0, 0.0, 18_000_002.0, 1.0, [0.0, 2.0, 1.0, 2.0], (Some(0.0), Some(1.0))).expect("cut");
        assert_eq!(keys, [(18_000_000.0, 0.0, KeyFrameInterpolation::Linear)]);
    }

    /// `cubic-bezier(0.2, 1e30, 0.8, -1e30)` from 0 to 1: its value is
    /// `3u(1-u)(1-2u)·1e30 + u³`, far above 1 before `u = 0.5` and far
    /// below 0 after, so it passes 1 and 0 at one parameter, as a double
    /// finds them. Each stretch is held at the bound its curve is past: 1
    /// before the middle (500ms) and 0 after it, to the last frame before
    /// it comes back to end at 1.
    #[test]
    fn crossings_at_one_parameter_hold_each_stretch_at_its_own_bound() {
        let keys = held(0.0, 0.0, 1000.0, 1.0, [0.2, 1e30, 0.8, -1e30], (Some(0.0), Some(1.0))).expect("cut");
        let held: Vec<(f32, f32)> = keys.iter().filter(|key| key.2 == KeyFrameInterpolation::Hold).map(|key| (key.0, key.1)).collect();
        assert_eq!(held, [(1.0, 1.0), (500.0, 0.0)], "{keys:?}");
        // It leaves 0 within a millionth of a frame, a hair before where
        // its crossing is found: the first key keeps its 0 and eases
        // straight to the hold.
        assert_eq!(keys[0], (0.0, 0.0, KeyFrameInterpolation::Linear), "{keys:?}");
        for frame in [250.0, 750.0, 900.0] {
            let u = along(0.2, 0.8, frame / 1000.0);
            let css = (3.0 * u * (1.0 - u) * (1.0 - 2.0 * u) * 1e30 + u * u * u).clamp(0.0, 1.0);
            assert_eq!(played(&keys, 1000.0, 1.0, frame), css, "at {frame}: {keys:?}");
        }
    }

    /// A segment of one frame has none between its keys for a crossing,
    /// and eases straight from one to the next.
    #[test]
    fn a_segment_of_one_frame_eases_straight() {
        let keys = held(10.0, 0.0, 11.0, 1.0, [0.0, 2.0, 1.0, 2.0], (Some(0.0), Some(1.0))).expect("cut");
        assert_eq!(keys, [(10.0, 0.0, KeyFrameInterpolation::Linear)]);
    }
}
