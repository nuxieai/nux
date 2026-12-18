//! The weights of a path that bends across bones (file format decision
//! 137): how strongly each point, and each of its curve handles, follows
//! each bone, packed as Rive's `CubicWeight` holds them.
//!
//! A point the file doesn't weigh is weighed here, from where it rests: it
//! pulls on each bone by the inverse fourth power of its distance to the
//! bone's rest segment, counting only the bones it can see without crossing
//! the path's outline. A point on a limb follows the bone it lies along,
//! and at a joint the pull passes from one bone to the next over a band as
//! wide as the limb is thick, as both segments are about as near there.
//!
//! A curve handle is weighed where it rests by the same rule, among only
//! the bones the two points of its curve follow
//! ([UNIV-7072](https://universe.basis.dev/issue/UNIV-7072)): it shapes that
//! curve alone, so a bone neither end follows would drag the curve between
//! ends that stay, and a small part on one bone would smear when another
//! turns. A handle at a joint, whose ends follow both bones, still blends.
//! Everything is worked in `f64` in one fixed order, so a drawing weighs
//! the same on every machine.

use crate::SceneSkinWeight;
// One formula weighs a bent path's points and a mesh's (decision 140).
pub(crate) use crate::rig_mesh::{inverse_fourth, nearest, pack};
use crate::vector_geometry::{VectorContour, VectorGeometry};

pub use super::Point;

/// A bone's rest segment in the drawing's points: its start and its tip.
pub type Segment = (Point, Point);

/// How many straight pieces each curve of the path is cut into, at most,
/// for the test of what a point can see and to find where a dash lies.
const PIECES: usize = 16;

/// The most straight pieces the weighing tests a line against, in all:
/// about a tenth of a second. A denser path is cut into fewer pieces, and
/// one too dense for even a piece a curve is weighed without the test of
/// what a point can see. Worked from the path's sizes alone, so the same
/// path always weighs the same.
const BUDGET: usize = 1 << 25;

/// What a skin's weights are worked out from.
pub struct Skinned<'a> {
    /// Where the path's own box stands in the drawing.
    pub place: Point,
    pub geometry: &'a VectorGeometry,
    /// Where each point of the contours `d` draws comes from in what `d`
    /// writes.
    pub order: &'a [Vec<usize>],
    /// The bones it bends with, in tendon order.
    pub bones: &'a [Segment],
    /// The file's weights by written point, each bone by tendon; empty
    /// when it states none.
    pub stated: &'a [Option<Vec<(usize, f64)>>],
}

/// Each fill contour's weights and, when the stroke has contours of its
/// own, theirs; `None` when the path's contours are not the ones its `d`
/// writes.
pub type Weighed = (Vec<Vec<SceneSkinWeight>>, Option<Vec<Vec<SceneSkinWeight>>>);

/// A point's pulls by tendon, before they are packed.
type Pulls = Vec<(usize, f64)>;

pub fn weigh(skin: &Skinned<'_>) -> Option<Weighed> {
    let contours = &skin.geometry.contours;
    let written = written_points(contours, skin.order)?;
    let dashes = skin.geometry.stroke_contours.as_deref().unwrap_or(&[]);
    let (pieces, sight) = resolution(contours, dashes, skin.bones.len());
    let outline: Vec<Segment> = if sight {
        flatten(skin.place, contours, pieces, true).into_iter().map(|piece| piece.line).collect()
    } else {
        Vec::new()
    };
    let stated = |at: usize| skin.stated.get(at).and_then(Option::as_ref);
    let all: Vec<usize> = (0..skin.bones.len()).collect();
    // Each point's pulls, then its in and out handles'. A stated point's
    // handles go with it; a solved handle keeps to the bones its curve's
    // two points follow.
    let pulls: Vec<Vec<[Pulls; 3]>> = contours
        .iter()
        .zip(&written)
        .map(|(contour, points)| {
            let rest: Vec<[Point; 3]> = contour.vertices.iter().map(|v| positions(skin.place, v)).collect();
            let own: Vec<(Pulls, bool)> = rest
                .iter()
                .zip(points)
                .map(|(at_rest, &at)| match stated(at) {
                    Some(pulls) => (pulls.clone(), true),
                    None => (solve(at_rest[0], skin.bones, &outline, &all), false),
                })
                .collect();
            let count = own.len();
            (0..count)
                .map(|i| {
                    let (point, is_stated) = &own[i];
                    if *is_stated {
                        return [point.clone(), point.clone(), point.clone()];
                    }
                    // The in handle shapes the curve from the point before;
                    // the out handle the curve to the next. An open
                    // contour's first in handle and last out handle shape
                    // nothing and keep to the point's own bones.
                    let before = if i > 0 { Some(i - 1) } else { contour.closed.then(|| count - 1) };
                    let after = if i + 1 < count { Some(i + 1) } else { contour.closed.then_some(0) };
                    let handle = |p: Point, other: Option<usize>| {
                        let mut among = followed(point);
                        among.extend(other.map(|o| followed(&own[o].0)).unwrap_or_default());
                        among.sort_unstable();
                        among.dedup();
                        solve(p, skin.bones, &outline, &among)
                    };
                    [point.clone(), handle(rest[i][1], before), handle(rest[i][2], after)]
                })
                .collect()
        })
        .collect();
    let fill: Vec<Vec<SceneSkinWeight>> = pulls
        .iter()
        .map(|points| {
            points
                .iter()
                .map(|[point, handle_in, handle_out]| weight(pack(point), pack(handle_in), pack(handle_out)))
                .collect()
        })
        .collect();
    // A dashed stroke's own points bend with the path they lie on: each
    // takes the pulls of the curve under it, blended as the curve blends
    // its two points and their handles there. That is exact where they
    // follow the same bones and close where they don't: one blend of bone
    // transforms can't keep a point on a curve whose ends follow different
    // bones (UNIV-6897).
    let stroke: Option<Vec<Vec<SceneSkinWeight>>> = skin.geometry.stroke_contours.as_ref().map(|dashed| {
        let track = flatten(skin.place, contours, pieces, false);
        dashed
            .iter()
            .map(|contour| {
                contour
                    .vertices
                    .iter()
                    .map(|vertex| uniform(pack(&under(positions(skin.place, vertex)[0], &track, &pulls))))
                    .collect()
            })
            .collect()
    });
    Some((fill, stroke))
}

/// How many pieces each curve is cut into, and whether the weighing tests
/// what each point can see, within [`BUDGET`]: each point and handle tests
/// each bone against the closed outline, and each dash point looks along
/// every curve for where it lies.
fn resolution(contours: &[VectorContour], dashes: &[VectorContour], bones: usize) -> (usize, bool) {
    let curves = |closed_only: bool| -> usize {
        contours
            .iter()
            .filter(|c| c.closed || !closed_only)
            .map(|c| if c.closed { c.vertices.len() } else { c.vertices.len().saturating_sub(1) })
            .sum()
    };
    let points: usize = contours.iter().map(|c| c.vertices.len()).sum();
    let dash_points: usize = dashes.iter().map(|c| c.vertices.len()).sum();
    let sight = (3 * points * bones).saturating_mul(curves(true));
    let track = dash_points.saturating_mul(curves(false));
    match BUDGET / sight.saturating_add(track).max(1) {
        0 => ((BUDGET / track.max(1)).clamp(1, PIECES), false),
        pieces => (pieces.min(PIECES), true),
    }
}

/// One straight piece of a curve of the path: its ends, the contour and
/// the point the curve leaves, and how far along the curve it runs.
struct Piece {
    line: Segment,
    contour: usize,
    from: usize,
    span: (f64, f64),
}

/// The path's curves cut into `pieces` straight pieces each, the closed
/// contours' only when `closed_only`: an open contour encloses nothing and
/// hides nothing.
fn flatten(place: Point, contours: &[VectorContour], pieces: usize, closed_only: bool) -> Vec<Piece> {
    let mut out = Vec::new();
    for (index, contour) in contours.iter().enumerate() {
        if contour.vertices.len() < 2 || (closed_only && !contour.closed) {
            continue;
        }
        let count = contour.vertices.len();
        let curves = if contour.closed { count } else { count - 1 };
        for at in 0..curves {
            let [from, _, out_handle] = positions(place, &contour.vertices[at]);
            let [to, in_handle, _] = positions(place, &contour.vertices[(at + 1) % count]);
            let mut previous = (from, 0.0);
            for piece in 1..=pieces {
                let t = piece as f64 / pieces as f64;
                let next = bezier([from, out_handle, in_handle, to], t);
                out.push(Piece { line: (previous.0, next), contour: index, from: at, span: (previous.1, t) });
                previous = (next, t);
            }
        }
    }
    out
}

/// The cubic's four Bernstein weights at `t`.
fn bernstein(t: f64) -> [f64; 4] {
    let u = 1.0 - t;
    [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t]
}

pub(crate) fn bezier(control: [Point; 4], t: f64) -> Point {
    let b = bernstein(t);
    (
        (0..4).map(|i| b[i] * control[i].0).sum(),
        (0..4).map(|i| b[i] * control[i].1).sum(),
    )
}

/// The pulls of the path's curve nearest `p`, where it lies on it: the
/// curve's point, its out handle, the next point's in handle and that
/// point, blended by their Bernstein weights there. The first piece wins a
/// tie.
fn under(p: Point, track: &[Piece], pulls: &[Vec<[Pulls; 3]>]) -> Pulls {
    let mut best: Option<(f64, &Piece, f64)> = None;
    for piece in track {
        let q = nearest(p, piece.line);
        let distance = (q.0 - p.0).hypot(q.1 - p.1);
        if best.is_none_or(|(d, ..)| distance < d) {
            let (a, b) = piece.line;
            let length = (b.0 - a.0).hypot(b.1 - a.1);
            let s = if length == 0.0 { 0.0 } else { (q.0 - a.0).hypot(q.1 - a.1) / length };
            best = Some((distance, piece, piece.span.0 + s * (piece.span.1 - piece.span.0)));
        }
    }
    let Some((_, piece, t)) = best else {
        return Vec::new();
    };
    let points = &pulls[piece.contour];
    let (from, to) = (&points[piece.from], &points[(piece.from + 1) % points.len()]);
    let mut blend: Pulls = Vec::new();
    for (share, pulls) in bernstein(t).into_iter().zip([&from[0], &from[2], &to[1], &to[0]]) {
        for &(tendon, pull) in pulls {
            match blend.iter_mut().find(|(t, _)| *t == tendon) {
                Some((_, sum)) => *sum += share * pull,
                None => blend.push((tendon, share * pull)),
            }
        }
    }
    blend.sort_by_key(|&(tendon, _)| tendon);
    blend
}

/// Each drawn point's place among the points `d` writes, matched to the
/// path's contours: as written, or with a stroked open polyline cut into
/// its segments, as the SVG compile draws it.
pub(crate) fn written_points(contours: &[VectorContour], order: &[Vec<usize>]) -> Option<Vec<Vec<usize>>> {
    let mut out = Vec::new();
    let mut at = 0;
    for points in order {
        if contours.get(at).is_some_and(|c| c.vertices.len() == points.len()) {
            out.push(points.clone());
            at += 1;
            continue;
        }
        let pieces = points.len().checked_sub(1).filter(|&n| n >= 2)?;
        if contours.get(at..at + pieces)?.iter().any(|c| c.vertices.len() != 2) {
            return None;
        }
        out.extend(points.windows(2).map(<[usize]>::to_vec));
        at += pieces;
    }
    (at == contours.len()).then_some(out)
}

/// A point of the path in the drawing's points, then the ends of its in
/// and out handles.
pub(crate) fn positions(place: Point, vertex: &crate::vector_geometry::VectorVertex) -> [Point; 3] {
    let point = (place.0 + f64::from(vertex.x), place.1 + f64::from(vertex.y));
    let handle = |rotation: f32, distance: f32| {
        let (rotation, distance) = (f64::from(rotation), f64::from(distance));
        (point.0 + rotation.cos() * distance, point.1 + rotation.sin() * distance)
    };
    [
        point,
        handle(vertex.in_rotation, vertex.in_distance),
        handle(vertex.out_rotation, vertex.out_distance),
    ]
}

pub(crate) fn cross(a: Point, b: Point) -> f64 {
    a.0 * b.1 - a.1 * b.0
}

/// Whether the line of sight from `p` to `q` crosses the outline, apart
/// from where it leaves `p` and reaches `q`, which may lie on it.
fn hidden(p: Point, q: Point, outline: &[Segment]) -> bool {
    const EDGE: f64 = 1e-6;
    let r = (q.0 - p.0, q.1 - p.1);
    outline.iter().any(|&(a, b)| {
        let s = (b.0 - a.0, b.1 - a.1);
        let denominator = cross(r, s);
        if denominator.abs() < 1e-12 {
            return false;
        }
        let ap = (a.0 - p.0, a.1 - p.1);
        let t = cross(ap, s) / denominator;
        let u = cross(ap, r) / denominator;
        t > EDGE && t < 1.0 - EDGE && (0.0..=1.0).contains(&u)
    })
}

/// How strongly a point at `p` follows each bone of `among`, by tendon: the
/// inverse fourth power of its distance to each of them it can see, or to
/// every one of them when it sees none, summing to one.
pub(crate) fn solve(p: Point, bones: &[Segment], outline: &[Segment], among: &[usize]) -> Vec<(usize, f64)> {
    let near: Vec<(usize, f64, Point)> = among
        .iter()
        .map(|&tendon| {
            let q = nearest(p, bones[tendon]);
            (tendon, (q.0 - p.0).hypot(q.1 - p.1), q)
        })
        .collect();
    let seen: Vec<bool> = near.iter().map(|&(_, _, q)| !hidden(p, q, outline)).collect();
    let any = seen.contains(&true);
    let counted: Vec<(usize, f64)> =
        near.iter().zip(&seen).filter(|&(_, &sees)| sees || !any).map(|(&(t, d, _), _)| (t, d)).collect();
    let distances: Vec<f64> = counted.iter().map(|&(_, d)| d).collect();
    counted.into_iter().map(|(t, _)| t).zip(inverse_fourth(&distances)).collect()
}

/// The tendons a point's pulls give a share once packed into bytes: a pull
/// too small for a byte moves nothing, so it follows nothing.
fn followed(pulls: &Pulls) -> Vec<usize> {
    let (values, indices) = pack(pulls);
    (0..4)
        .filter(|slot| (values >> (8 * slot)) & 0xff > 0)
        .map(|slot| ((indices >> (8 * slot)) & 0xff) as usize - 1)
        .collect()
}

fn weight(point: (u32, u32), handle_in: (u32, u32), handle_out: (u32, u32)) -> SceneSkinWeight {
    SceneSkinWeight {
        values: point.0,
        indices: point.1,
        in_values: handle_in.0,
        in_indices: handle_in.1,
        out_values: handle_out.0,
        out_indices: handle_out.1,
    }
}

fn uniform(packed: (u32, u32)) -> SceneSkinWeight {
    weight(packed, packed, packed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOTH: [usize; 2] = [0, 1];

    /// Worked by hand: a point midway between two bones' ends pulls on
    /// both alike; one twice as far from the second pulls on the first
    /// 16 to 1.
    #[test]
    fn a_point_pulls_by_the_inverse_fourth_power_of_its_distance() {
        let bones = [((0.0, 0.0), (10.0, 0.0)), ((20.0, 0.0), (30.0, 0.0))];
        assert_eq!(solve((15.0, 0.0), &bones, &[], &BOTH), vec![(0, 0.5), (1, 0.5)]);
        let skewed = solve((40.0 / 3.0, 0.0), &bones, &[], &BOTH);
        assert!((skewed[0].1 - 16.0 / 17.0).abs() < 1e-12, "{skewed:?}");
        assert!((skewed[1].1 - 1.0 / 17.0).abs() < 1e-12, "{skewed:?}");
    }

    /// A point on a bone follows it alone.
    #[test]
    fn a_point_on_a_bone_follows_it() {
        let bones = [((0.0, 0.0), (10.0, 0.0)), ((10.0, 0.0), (10.0, 10.0))];
        assert_eq!(solve((5.0, 0.0), &bones, &[], &BOTH), vec![(0, 1.0), (1, 0.0)]);
        // The joint touches both.
        assert_eq!(solve((10.0, 0.0), &bones, &[], &BOTH), vec![(0, 0.5), (1, 0.5)]);
    }

    /// A bone behind the outline is not counted: the tip of a hook drawn
    /// back beside the first bone follows the bone it hangs from.
    #[test]
    fn a_bone_behind_the_outline_pulls_on_nothing() {
        let bones = [((0.0, 0.0), (10.0, 0.0)), ((20.0, 0.0), (30.0, 0.0))];
        let wall = [((15.0, -10.0), (15.0, 10.0))];
        assert_eq!(solve((16.0, 5.0), &bones, &wall, &BOTH), vec![(1, 1.0)]);
        // Hidden from both, it counts both.
        let walls = [((15.0, -10.0), (15.0, 10.0)), ((17.0, -10.0), (17.0, 10.0))];
        assert_eq!(solve((16.0, 0.0), &bones, &walls, &BOTH).len(), 2);
    }

    /// A handle is weighed among the bones it is given: the out handle at
    /// (26, 27) of the issue's spot round (24, 30), whose outline at y 28
    /// stands between it and the shoulder under it, sees only the elbow, so
    /// among both bones it follows the elbow alone, as the handles of
    /// [UNIV-7072](https://universe.basis.dev/issue/UNIV-7072) did. Among
    /// the bones its curve's points follow, the shoulder alone, it follows
    /// the shoulder.
    #[test]
    fn a_handle_is_weighed_among_the_bones_it_is_given() {
        let bones = [((8.0, 30.0), (50.0, 30.0)), ((50.0, 30.0), (88.0, 30.0))];
        let outline = [((20.0, 28.0), (30.0, 28.0))];
        assert_eq!(solve((26.0, 27.0), &bones, &outline, &BOTH), vec![(1, 1.0)]);
        assert_eq!(solve((26.0, 27.0), &bones, &outline, &[0]), vec![(0, 1.0)]);
        // A pull too small for a byte is followed by nothing.
        assert_eq!(followed(&vec![(0, 0.999), (1, 0.001)]), vec![0]);
        assert_eq!(followed(&vec![(0, 0.5), (1, 0.5)]), vec![0, 1]);
    }

    fn straight(points: &[(f32, f32)], closed: bool) -> VectorContour {
        VectorContour {
            closed,
            vertices: points
                .iter()
                .map(|&(x, y)| crate::vector_geometry::VectorVertex {
                    x,
                    y,
                    in_rotation: 0.0,
                    in_distance: 0.0,
                    out_rotation: 0.0,
                    out_distance: 0.0,
                })
                .collect(),
        }
    }

    /// Worked by hand: on a straight curve from a point on the first bone
    /// to one on the second, whose handles rest on their points, a dash
    /// point halfway (x 5) takes the Bernstein weights 1/8, 3/8, 3/8 and
    /// 1/8, so half of each; a quarter of the way along the curve (x 1.5625,
    /// as 10 (3t² - 2t³) puts it) takes 27/64 + 27/64 of the first. A path
    /// whose points all follow one bone has dashes that follow it too.
    #[test]
    fn a_dash_point_takes_the_pulls_of_the_curve_under_it() {
        let contours = [straight(&[(0.0, 0.0), (10.0, 0.0)], false)];
        let track = flatten((0.0, 0.0), &contours, PIECES, false);
        let ends: [Pulls; 2] = [vec![(0, 1.0)], vec![(1, 1.0)]];
        let pulls = vec![ends.iter().map(|p| [p.clone(), p.clone(), p.clone()]).collect::<Vec<_>>()];
        let half = under((5.0, 0.0), &track, &pulls);
        assert!((half[0].1 - 0.5).abs() < 1e-12 && (half[1].1 - 0.5).abs() < 1e-12, "{half:?}");
        let quarter = under((1.5625, 0.0), &track, &pulls);
        assert!((quarter[0].1 - 54.0 / 64.0).abs() < 1e-12, "{quarter:?}");
        let one = vec![[vec![(0, 1.0)], vec![(0, 1.0)], vec![(0, 1.0)]]; 2];
        assert_eq!(under((7.0, 0.0), &track, &[one]), vec![(0, 1.0)]);
    }

    /// A small path is cut finely and tested for sight; one too dense for
    /// the budget is weighed without the test, from its sizes alone.
    #[test]
    fn the_weighing_stays_within_its_budget() {
        let square = straight(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)], true);
        assert_eq!(resolution(&[square], &[], 2), (PIECES, true));
        let dense: Vec<(f32, f32)> = (0..4000).map(|i| (i as f32, (i % 2) as f32)).collect();
        let (pieces, sight) = resolution(&[straight(&dense, true)], &[], 255);
        assert!(!sight && pieces >= 1, "{pieces} {sight}");
        let (pieces, sight) = resolution(&[straight(&dense[..400], true)], &[], 8);
        assert!(sight && pieces < PIECES, "{pieces} {sight}");
        assert!(3 * 400 * 8 * 400 * pieces <= BUDGET);
    }

    /// Packed pulls add up to 255 exactly, strongest first, at most four.
    #[test]
    fn pulls_pack_into_four_bytes_that_add_up_to_255() {
        assert_eq!(pack(&[(0, 1.0)]), (255, 1));
        assert_eq!(pack(&[(0, 0.5), (1, 0.5)]), (128 | 127 << 8, 1 | 2 << 8));
        let thirds = pack(&[(2, 1.0 / 3.0), (0, 1.0 / 3.0), (1, 1.0 / 3.0)]);
        assert_eq!(thirds, (85 | 85 << 8 | 85 << 16, 1 | 2 << 8 | 3 << 16));
        // Five pulls keep the four strongest, renormalized.
        let five = pack(&[(0, 0.3), (1, 0.25), (2, 0.2), (3, 0.15), (4, 0.1)]);
        let bytes: Vec<u32> = (0..4).map(|s| five.0 >> (8 * s) & 0xff).collect();
        assert_eq!(bytes.iter().sum::<u32>(), 255);
        assert_eq!(five.1, 1 | 2 << 8 | 3 << 16 | 4 << 24);
        // A pull too small for a byte leaves its slot empty.
        assert_eq!(pack(&[(0, 0.999), (1, 0.001)]), (255, 1));
    }
}
