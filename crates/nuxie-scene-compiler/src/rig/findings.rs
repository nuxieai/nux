//! Rig findings (file format decision 138,
//! [UNIV-6787](https://universe.basis.dev/issue/UNIV-6787)): what `check`
//! says about a rig whose bone and skin tags all read. Each finding names
//! the part, the point or the bone and says what to change; nothing is left
//! out and the file is never rewritten.
//!
//! - **Still:** a part of a rigged drawing that follows no bone, whose
//!   outline's box overlaps the box of a part that moves, so the two come
//!   apart when the bones turn. Boxes are a stated heuristic for a warning.
//!   A shape a constraint follows moves on its own and is never still.
//! - **Far:** a part none of the bones it follows reaches, while another
//!   bone runs through it, or whose nearest bone is farther from it than
//!   its own size.
//! - **Idle:** a bone that moves nothing, with every bone hanging from it.
//!   An IK chain (file format decision 139) moves something when any bone
//!   it bends does, so its tip is not idle.
//! - **Fold:** a bent path whose outline crosses itself when one bone
//!   turns within its range, and within the limits of each rotation
//!   constraint on it at full strength, which the runtime holds it to.
//!   A fold is one the frames show: the loop it closes is at least
//!   [`MIN_LOOP`] across, a curve of no length crosses nothing, and a
//!   contour every point and handle of which takes the same share of the
//!   turn moves whole, so it folds with nothing that also moves whole
//!   ([UNIV-7073](https://universe.basis.dev/issue/UNIV-7073)). One curve
//!   crossing itself is named as a loop, with where and how big. A path
//!   small beside the bone that bends it is a decoration: off the bone's
//!   joint it is told to move whole, each piece on one bone, and across
//!   the joint to bend as the part under it does, rather than given room
//!   to crease.
//!
//! Findings read the path's own points and curves, not what it paints: a
//! wide stroke, a dash pattern or a hole can look different from what a
//! finding says, and the stress sheet shows the painted result.
//!
//! A bone's range is how far the stress sheet swings it too: the furthest
//! any timeline turns it, and at least [`LEAST_RANGE`]. Everything is worked
//! in the drawing's points, in `f64` and in one fixed order, so a file
//! always gets the same findings.
//!
//! The findings read a typed model of the rig ([`Rig`]), which each
//! compiler fills from its own: the bones, skins and constraints, the
//! timelines that key the bones and the drawing's nodes. Their wording is
//! each compiler's own.

use super::skin::{self, Point, Segment, Weighed};
use super::{bone_start, Bone, Constraint, ConstraintKind, Skin};
use crate::vector_geometry::{VectorContour, VectorGeometry};
use crate::SceneSkinWeight;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

/// How a key's segment eases to the next key, as the compiler's own
/// easing says.
pub trait KeyEasing: Copy {
    /// The segment's value `time` of the way from `from` to `to`, 0 to 1.
    fn segment_value(self, from: f64, to: f64, time: f64) -> f64;

    /// The times within the segment, 0 to 1, where its curve turns back:
    /// where a ring peaks, which samples on a grid can miss.
    fn turning_points(self) -> Vec<f64>;
}

/// The motion the findings read: the rig, and the timelines that key it.
pub struct Motion<'a, K, E> {
    pub bones: &'a [Bone<K>],
    pub skins: &'a [Skin<K>],
    pub constraints: &'a [Constraint<K>],
    pub timelines: &'a [Timeline<'a, K, E>],
}

/// One timeline, as the findings read it: the part of it that plays, in
/// its frames, and what it keys.
pub struct Timeline<'a, K, E> {
    pub work_start: u32,
    pub work_end: u32,
    pub objects: Vec<TimelineObject<'a, K, E>>,
}

/// What a timeline keys on one node.
pub struct TimelineObject<'a, K, E> {
    pub target: &'a K,
    pub tracks: Vec<Track<E>>,
}

/// One keyed property of a node.
pub struct Track<E> {
    pub property: TrackProperty,
    pub keys: Vec<Key<E>>,
}

/// What a track keys, as far as the findings tell them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackProperty {
    /// A number of the drawing's bone at `bone`, its place in the
    /// drawing's own rig: its turn when `rotate`.
    Bone { bone: usize, rotate: bool },
    /// The node's move across.
    TranslateX,
    /// The node's move down.
    TranslateY,
    /// Anything else that moves the node: its place, its size, its turn
    /// or its scale.
    Moves,
    /// What the node paints: its opacity, the paint of its fill or
    /// stroke, or its border's width or color.
    Repaints,
    /// Anything else.
    Other,
}

/// One key of a track.
pub struct Key<E> {
    /// In the timeline's frames.
    pub frame: u32,
    /// Its value, when it is a finite number.
    pub value: Option<f64>,
    /// Shapes the segment leaving this key.
    pub easing: E,
}

/// One node of the page, as the findings read it.
pub struct Node<'a, K> {
    pub key: &'a K,
    pub parent: Option<&'a K>,
    pub children: &'a [K],
    /// Whether it is a drawing (an `<svg>`) whose box the cut check
    /// measures, rather than a component copy or a picture under a mesh.
    pub drawing: bool,
    /// For a drawing and its groups and shapes, what they draw.
    pub vector: Option<Vector<'a>>,
}

/// A node's box in its parent's, and its shape.
pub struct Vector<'a> {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
    /// `None` for the drawing and groups.
    pub shape: Option<Shape<'a>>,
}

/// A shape's paths, in its own box, and its paint.
#[derive(Clone, Copy)]
pub struct Shape<'a> {
    pub geometry: &'a VectorGeometry,
    /// ARGB, with the shape's opacities applied.
    pub fill: Option<u32>,
    pub stroke: Option<ShapeStroke>,
}

/// A shape's stroke paint.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapeStroke {
    /// ARGB, with the shape's opacities applied.
    pub color: u32,
    pub width: f64,
}

/// Where a node's own box stands in the drawing `svg`, in its points: the
/// node's and each enclosing group's offset, up to the drawing.
pub fn place_in_drawing<K: Ord>(nodes: &[Node<'_, K>], positions: &BTreeMap<&K, usize>, svg: &K, node: usize) -> Point {
    let (mut x, mut y) = (0.0, 0.0);
    let mut at_node = Some(node);
    while let Some(n) = at_node.filter(|&n| nodes[n].key != svg) {
        if let Some(vector) = &nodes[n].vector {
            x += vector.left;
            y += vector.top;
        }
        at_node = nodes[n].parent.and_then(|p| positions.get(p).copied());
    }
    (x, y)
}

/// The least a bone is swung each way, in degrees, by the stress sheet and
/// by the fold check.
pub const LEAST_RANGE: f64 = 45.0;

/// The most a bone is swung each way, in degrees: half a turn.
pub const MOST_RANGE: f64 = 180.0;

/// The fold check's steps, in degrees.
const STEP: f64 = 5.0;

/// The narrowest loop the fold check names, in the drawing's points, as
/// the diagonal of its box: one narrower is not drawn, so the frames
/// can't show it.
const MIN_LOOP: f64 = 1.0;

/// How far past a drawing's edge, in its points, a part reaches before the
/// box is said to cut it: less than a point is not seen.
const MIN_CUT: f64 = 1.0;

/// A bone reaches a part when it comes within this share of the part's
/// size (the diagonal of its box), or lies inside it.
const REACH: f64 = 0.1;

/// Straight pieces a curve is cut into to read a part's outline.
const PART_PIECES: usize = 8;

/// How near a line, in the drawing's points, a point of another piece lies
/// on it for the fold check: well under any drawn distance, well over
/// rounding.
const ON_LINE: f64 = 1e-7;

/// The most pairs of straight pieces the fold check compares, over every
/// angle it tries: a denser path is cut coarser, and one too dense for
/// even a piece a curve is not checked, decided from its sizes alone.
const FOLD_BUDGET: usize = 1 << 24;

/// Samples a segment between two keys is read at, ends included, to find
/// how far its easing carries a value past them.
const SEGMENT_SAMPLES: u32 = 64;

/// How far a bone is swung each way to stress it, in degrees: the furthest
/// any timeline turns it from rest, at least [`LEAST_RANGE`] and at most
/// [`MOST_RANGE`]. A turn is read through each segment's easing
/// ([`KeyEasing::segment_value`]), so a curve that overshoots its keys counts as far
/// as it carries the bone. `bone` is its place in the list of bones.
pub fn bone_range<K: Ord + Clone, E: KeyEasing>(motion: &Motion<'_, K, E>, bone: usize) -> f64 {
    let (low, high) = keyed_turns(motion, bone);
    low.abs().max(high).clamp(LEAST_RANGE, MOST_RANGE)
}

/// The furthest any timeline turns `bone` from rest each way, in degrees,
/// read through each segment's easing ([`KeyEasing::segment_value`]) as
/// [`bone_range`] reads it: the lowest turn and the highest, rest (0)
/// among them.
fn keyed_turns<K: Ord + Clone, E: KeyEasing>(motion: &Motion<'_, K, E>, bone: usize) -> (f64, f64) {
    let target = &motion.bones[bone].target;
    // A track names a bone by its place in its own drawing's rig.
    let position = motion.bones[..bone].iter().filter(|b| &b.target == target).count();
    motion
        .timelines
        .iter()
        .flat_map(|t| &t.objects)
        .filter(|o| o.target == target)
        .flat_map(|o| &o.tracks)
        .filter(|track| matches!(track.property, TrackProperty::Bone { bone, rotate: true } if bone == position))
        .flat_map(|track| {
            let number = |key: &Key<E>| key.value;
            let ends = track.keys.iter().filter_map(number);
            let between = track.keys.windows(2).flat_map(move |pair| {
                let (from, to) = (number(&pair[0]), number(&pair[1]));
                // A ring's peaks too, which a short period puts between
                // the grid's samples.
                let times = (0..=SEGMENT_SAMPLES)
                    .map(|i| f64::from(i) / f64::from(SEGMENT_SAMPLES))
                    .chain(pair[0].easing.turning_points());
                times.filter_map(move |time| Some(pair[0].easing.segment_value(from?, to?, time)))
            });
            ends.chain(between)
        })
        .filter(|n| n.is_finite())
        .fold((0.0, 0.0), |(low, high): (f64, f64), n| (low.min(n), high.max(n)))
}

/// One finding about a rig. Bones and skins are by their places in
/// the list of bones and the list of skins; distances are in the
/// drawing's points.
#[derive(Debug, Clone, PartialEq)]
pub enum Finding<K> {
    /// `part` follows no bone, and its outline's box overlaps a moving
    /// part's; `nearest` is the bone nearest it.
    Still { part: K, nearest: usize },
    /// None of the bones `follower` follows (`follows`: for a bent path,
    /// those its weights pull) reaches it: `nearest` is the nearest of
    /// them, `distance` from it, and `through` the drawing's other bones
    /// that do reach it.
    Far { follower: Follower<K>, follows: Vec<usize>, nearest: usize, distance: f64, through: Vec<usize> },
    /// `bone` and every bone in `below` move nothing; `through` lists the
    /// parts they reach that follow no bone that reaches them, each with
    /// the nearest of those bones that reaches it.
    Idle { bone: usize, below: Vec<usize>, through: Vec<(K, usize)> },
    /// Skin `skin`'s path crosses itself when `bone` turns `degrees` from
    /// rest; `curves` are the two curves that cross first, each by the
    /// points it runs between, counted from 1 in the order `d` writes them.
    /// `looped` is where and how wide the loop is when one curve crosses
    /// itself. `decoration` is set when the folding contours are smaller
    /// than `bone`.
    Fold {
        skin: usize,
        bone: usize,
        degrees: f64,
        curves: Option<[(usize, usize); 2]>,
        looped: Option<(Point, f64)>,
        decoration: Option<Decoration>,
    },
    /// Drawing `svg`'s box cuts off `parts` at some pose: `first` holds
    /// each pose that first does, the rest pose alone when it already does,
    /// or else the first such moment of each timeline, and the first other
    /// rest that does. `farthest` is the part that reaches farthest past an
    /// edge, with how far past each edge, left, top, right and bottom, and
    /// the pose it does so at. `room` is how far past each edge any part
    /// reaches at any pose the check measures.
    Cut { svg: K, first: Vec<Seen>, parts: Vec<K>, farthest: (K, Edges, Seen), room: Edges },
}

/// A pose the box check measures, for a finding to name: when the
/// Experience shows it, and the bones it turns.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    /// The timeline that plays it, by its place in
    /// the list of timelines, and how far in, in the timeline's frames
    /// (milliseconds for a time timeline); `None` at rest.
    pub played: Option<(usize, f64)>,
    /// Each bone of the drawing the pose turns away from the rest pose, by
    /// its place, with its turn from its drawn rest in degrees.
    pub turned: Vec<(usize, f64)>,
}

/// How far something reaches past each edge of a drawing's box, left, top,
/// right and bottom, in the drawing's points; 0 where it stays inside.
pub type Edges = [f64; 4];

/// A folding path small beside the bone that bends it, and what it should
/// do instead of folding.
#[derive(Debug, Clone, PartialEq)]
pub enum Decoration {
    /// It lies off the bone's joint, so each piece should move whole on
    /// one bone: each written point's bone, the one nearest the middle of
    /// its contour, when every point is written.
    Whole(Option<String>),
    /// It lies across the bone's joint, so it should bend as the part
    /// under it does.
    Joint,
}

/// What follows bones: a part one bone holds, or a path a skin bends.
#[derive(Debug, Clone, PartialEq)]
pub enum Follower<K> {
    Held { part: K, bone: usize },
    Bent { skin: usize },
}

/// What the findings are worked out from.
pub struct Rig<'a, K, E> {
    pub motion: &'a Motion<'a, K, E>,
    pub nodes: &'a [Node<'a, K>],
    /// Each drawing's points per viewBox number and where the viewBox's
    /// origin lands, as the rig was written with.
    pub viewports: &'a BTreeMap<K, (f64, f64, f64)>,
    /// Each bent path's weights as written, by its skin's place.
    pub weighed: &'a BTreeMap<usize, Weighed>,
}

impl<K: Ord + Clone, E: KeyEasing> Rig<'_, K, E> {
    fn viewport(&self, svg: &K) -> (f64, f64, f64) {
        self.viewports.get(svg).copied().unwrap_or((1.0, 0.0, 0.0))
    }

    /// Bone `index`'s rest segment in its drawing's points.
    fn segment(&self, index: usize) -> Segment {
        let (scale, e, f) = self.viewport(&self.motion.bones[index].target);
        let points = |(x, y): (f64, f64)| (x * scale + e, y * scale + f);
        (points(bone_start(self.motion.bones, index)), points(self.motion.bones[index].to))
    }

    /// Whether bone `index` is `top` or hangs from it.
    fn under(&self, index: usize, top: usize) -> bool {
        std::iter::successors(Some(index), |&b| self.motion.bones[b].parent).any(|b| b == top)
    }
}

/// Every finding, drawing by drawing in the order their bones are written.
pub fn findings<K: Ord + Clone, E: KeyEasing>(rig: &Rig<'_, K, E>) -> Vec<Finding<K>> {
    let motion = rig.motion;
    let positions: BTreeMap<&K, usize> =
        rig.nodes.iter().enumerate().map(|(i, n)| (n.key, i)).collect();
    let mut drawings: Vec<&K> = Vec::new();
    for bone in motion.bones {
        if !drawings.contains(&&bone.target) {
            drawings.push(&bone.target);
        }
    }
    let mut out = Vec::new();
    // A component copy's or a picture's bones bend its mesh (decision 140),
    // which these findings don't read yet.
    for svg in drawings.into_iter().filter(|svg| {
        positions.get(svg).is_some_and(|&n| rig.nodes[n].vector.is_some())
    }) {
        out.extend(drawing_findings(rig, &positions, svg));
    }
    out
}

fn drawing_findings<K: Ord + Clone, E: KeyEasing>(rig: &Rig<'_, K, E>, positions: &BTreeMap<&K, usize>, svg: &K) -> Vec<Finding<K>> {
    let motion = rig.motion;
    let bones: Vec<usize> = (0..motion.bones.len()).filter(|&i| &motion.bones[i].target == svg).collect();
    let segments: BTreeMap<usize, Segment> = bones.iter().map(|&b| (b, rig.segment(b))).collect();
    let skins: Vec<usize> = (0..motion.skins.len())
        .filter(|&s| motion.skins[s].bones.first().is_some_and(|&b| &motion.bones[b].target == svg))
        .collect();
    // What each part follows: the bone that holds it, or the bones of the
    // skin that bends it.
    let mut followed: BTreeMap<&K, (Follower<K>, Vec<usize>)> = BTreeMap::new();
    for &b in &bones {
        for part in &motion.bones[b].holds {
            followed.insert(part, (Follower::Held { part: part.clone(), bone: b }, vec![b]));
        }
    }
    let pulling: BTreeMap<usize, Vec<usize>> = skins.iter().map(|&s| (s, pulling(rig, s))).collect();
    for &s in &skins {
        followed.insert(&motion.skins[s].target, (Follower::Bent { skin: s }, pulling[&s].clone()));
    }
    // The drawing's parts, in the order they are drawn, with their outlines.
    let parts: Vec<(&K, Outline)> = rig
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.parent == Some(svg) && n.vector.is_some())
        .filter_map(|(i, n)| Some((n.key, outline(rig.nodes, positions, svg, i)?)))
        .collect();
    let reach = |b: usize, outline: &Outline| distance_to(segments[&b], outline);
    let mut out = Vec::new();
    // Parts that lack a bone reaching them, for the idle bones' fix.
    let mut unreached: Vec<&K> = Vec::new();
    for (part, outline) in &parts {
        let Some((follower, follows)) = followed.get(*part) else {
            continue;
        };
        let slack = REACH * outline.size();
        let nearest = follows
            .iter()
            .copied()
            .map(|b| (b, reach(b, outline)))
            .fold(None, |best: Option<(usize, f64)>, (b, d)| match best {
                Some((_, near)) if near <= d => best,
                _ => Some((b, d)),
            });
        let Some((nearest, distance)) = nearest.filter(|&(_, d)| d > slack) else {
            continue;
        };
        let mut through: Vec<usize> = bones
            .iter()
            .copied()
            .filter(|b| !follows.contains(b) && reach(*b, outline) <= slack)
            .collect();
        // The bone that runs most through the part first: its middle
        // nearest the middle of the part's box.
        let middle = ((outline.low.0 + outline.high.0) / 2.0, (outline.low.1 + outline.high.1) / 2.0);
        let off_middle = |b: usize| {
            let (start, tip) = segments[&b];
            ((start.0 + tip.0) / 2.0 - middle.0).hypot((start.1 + tip.1) / 2.0 - middle.1)
        };
        through.sort_by(|&a, &b| off_middle(a).total_cmp(&off_middle(b)));
        if !through.is_empty() || distance > outline.size() {
            unreached.push(*part);
            out.push(Finding::Far { follower: follower.clone(), follows: follows.clone(), nearest, distance, through });
        }
    }
    // A part that follows nothing comes apart from a moving part it lies
    // over. A shape a constraint follows moves on its own, so a hand or a
    // timeline can lead the bones with it.
    let moving: Vec<&Outline> =
        parts.iter().filter(|(part, _)| followed.contains_key(part)).map(|(_, o)| o).collect();
    let led: BTreeSet<&K> = motion.constraints.iter().filter_map(|c| c.target.as_ref()).collect();
    for (part, outline) in &parts {
        if followed.contains_key(part) || led.contains(part) || !moving.iter().any(|m| m.overlaps(outline)) {
            continue;
        }
        let Some(nearest) = bones
            .iter()
            .copied()
            .map(|b| (b, reach(b, outline)))
            .fold(None, |best: Option<(usize, f64)>, (b, d)| match best {
                Some((_, near)) if near <= d => best,
                _ => Some((b, d)),
            })
            .map(|(b, _)| b)
        else {
            continue;
        };
        unreached.push(*part);
        out.push(Finding::Still { part: (*part).clone(), nearest });
    }
    // A bone moves something when a part follows it or a bone below it.
    let direct = |b: usize| !motion.bones[b].holds.is_empty() || pulling.values().any(|bones| bones.contains(&b));
    let mut moves: BTreeMap<usize, bool> = BTreeMap::new();
    // A bone is written before the bones that hang from it.
    for &b in bones.iter().rev() {
        let below = bones.iter().any(|&c| motion.bones[c].parent == Some(b) && moves[&c]);
        moves.insert(b, direct(b) || below);
    }
    // An IK chain turns every bone it bends to bring its tip to the target,
    // so when one of them moves something, the whole chain does.
    loop {
        let mut grew = false;
        for c in motion.constraints {
            if !matches!(c.kind, ConstraintKind::Ik { .. }) || !moves.contains_key(&c.bone) {
                continue;
            }
            let chain = c.moves(&motion.bones);
            if chain.iter().any(|b| moves[b]) {
                for b in chain {
                    grew |= moves.insert(b, true) == Some(false);
                }
            }
        }
        if !grew {
            break;
        }
    }
    for &b in &bones {
        let top = motion.bones[b].parent.is_none_or(|p| moves[&p]);
        if moves[&b] || !top {
            continue;
        }
        let below: Vec<usize> = bones.iter().copied().filter(|&c| c != b && rig.under(c, b)).collect();
        // Each part with the bone of the chain that reaches it, the nearest,
        // the higher bone first when two are as near.
        let through: Vec<(K, usize)> = parts
            .iter()
            .filter(|(part, _)| unreached.contains(part))
            .filter_map(|(part, outline)| {
                std::iter::once(b)
                    .chain(below.iter().copied())
                    .map(|c| (c, reach(c, outline)))
                    .filter(|&(_, d)| d <= REACH * outline.size())
                    .fold(None, |best: Option<(usize, f64)>, (c, d)| match best {
                        Some((_, near)) if near <= d => best,
                        _ => Some((c, d)),
                    })
                    .map(|(c, _)| ((*part).clone(), c))
            })
            .collect();
        out.push(Finding::Idle { bone: b, below, through });
    }
    // A path its bones don't reach bends wherever they swing it, so its
    // folds wait until it bends with bones that run through it.
    let far: Vec<usize> = out
        .iter()
        .filter_map(|f| match f {
            Finding::Far { follower: Follower::Bent { skin }, .. } => Some(*skin),
            _ => None,
        })
        .collect();
    for &s in skins.iter().filter(|s| !far.contains(s)) {
        out.extend(folds(rig, positions, svg, s, &bones));
    }
    out.extend(cuts(rig, positions, svg));
    out
}

/// A part's outline in the drawing's points: its paths' own points and
/// curves, cut into straight pieces, and their box; its box when it draws
/// no path. Findings read this geometry, not what the part paints, so a
/// wide stroke, a dash pattern or a hole can look different from what a
/// finding says; the stress sheet shows the painted result.
struct Outline {
    pieces: Vec<Segment>,
    /// The closed contours, for a bone that lies inside the outline.
    loops: Vec<Vec<Point>>,
    low: Point,
    high: Point,
}

impl Outline {
    /// The diagonal of its box.
    fn size(&self) -> f64 {
        (self.high.0 - self.low.0).hypot(self.high.1 - self.low.1)
    }

    /// Whether the two outlines' boxes overlap: the stated heuristic for a
    /// still part over a moving one.
    fn overlaps(&self, other: &Outline) -> bool {
        self.low.0 < other.high.0
            && other.low.0 < self.high.0
            && self.low.1 < other.high.1
            && other.low.1 < self.high.1
    }

    /// Whether `p` lies inside one of its closed contours.
    fn inside(&self, p: Point) -> bool {
        self.loops.iter().any(|ring| {
            let mut odd = false;
            for (a, b) in ring.iter().zip(ring.iter().skip(1).chain(ring.first())) {
                if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) * (b.0 - a.0) / (b.1 - a.1) {
                    odd = !odd;
                }
            }
            odd
        })
    }
}

/// Every node under `top`, `top` first.
fn under<K: Ord + Clone>(nodes: &[Node<'_, K>], positions: &BTreeMap<&K, usize>, top: usize) -> Vec<usize> {
    let mut found = Vec::new();
    let mut stack = vec![top];
    while let Some(node) = stack.pop() {
        found.push(node);
        stack.extend(nodes[node].children.iter().filter_map(|c| positions.get(c).copied()));
    }
    found
}

/// A contour's points along its curves, `pieces` to a curve, from each
/// vertex's point and in and out handles; a closed contour ends where it
/// starts.
fn polyline(vertices: &[[Point; 3]], closed: bool, pieces: usize) -> Vec<Point> {
    let Some(first) = vertices.first() else {
        return Vec::new();
    };
    let mut out = vec![first[0]];
    let count = vertices.len();
    let curves = if closed { count } else { count.saturating_sub(1) };
    for at in 0..curves {
        let [from, _, out_handle] = vertices[at];
        let [to, in_handle, _] = vertices[(at + 1) % count];
        for piece in 1..=pieces {
            out.push(skin::bezier([from, out_handle, in_handle, to], piece as f64 / pieces as f64));
        }
    }
    out
}

/// Whether a path is filled: an open contour of it is then closed by the
/// straight edge SVG closes it with.
fn filled(shape: &Shape<'_>) -> bool {
    shape.fill.is_some() || shape.geometry.fill_gradient.is_some()
}

/// A contour's line, an open contour of a filled path closed by a straight
/// edge back to its start.
fn closed_line(mut line: Vec<Point>, closed: bool, filled: bool) -> Vec<Point> {
    if filled && !closed {
        if let Some(&start) = line.first() {
            line.push(start);
        }
    }
    line
}

fn outline<K: Ord + Clone>(nodes: &[Node<'_, K>], positions: &BTreeMap<&K, usize>, svg: &K, top: usize) -> Option<Outline> {
    let mut pieces = Vec::new();
    let mut loops = Vec::new();
    for node in under(nodes, positions, top) {
        let Some(shape) = nodes[node].vector.as_ref().and_then(|v| v.shape.as_ref()) else {
            continue;
        };
        let place = place_in_drawing(nodes, positions, svg, node);
        let filled = filled(shape);
        for contour in &shape.geometry.contours {
            let vertices: Vec<[Point; 3]> = contour.vertices.iter().map(|v| skin::positions(place, v)).collect();
            let line = closed_line(polyline(&vertices, contour.closed, PART_PIECES), contour.closed, filled);
            pieces.extend(line.windows(2).map(|w| (w[0], w[1])));
            if (contour.closed || filled) && line.len() > 2 {
                loops.push(line);
            }
        }
    }
    if pieces.is_empty() {
        let vector = nodes[top].vector.as_ref()?;
        let (x, y) = place_in_drawing(nodes, positions, svg, top);
        let corners = vec![(x, y), (x + vector.width, y), (x + vector.width, y + vector.height), (x, y + vector.height)];
        pieces.extend(corners.iter().zip(corners.iter().skip(1).chain(corners.first())).map(|(a, b)| (*a, *b)));
        loops.push(corners);
    }
    let ends = pieces.iter().flat_map(|(a, b)| [*a, *b]);
    let low = ends.clone().fold((f64::INFINITY, f64::INFINITY), |l, p| (l.0.min(p.0), l.1.min(p.1)));
    let high = ends.fold((f64::NEG_INFINITY, f64::NEG_INFINITY), |h, p| (h.0.max(p.0), h.1.max(p.1)));
    (low.0 <= high.0 && low.1 <= high.1).then_some(Outline { pieces, loops, low, high })
}

/// Which side of the line through `a` and `b` the point `p` lies on.
fn side(a: Point, b: Point, p: Point) -> f64 {
    skin::cross((b.0 - a.0, b.1 - a.1), (p.0 - a.0, p.1 - a.1))
}

/// Whether two segments meet, touching included.
fn meet(a: Segment, b: Segment) -> bool {
    let (d1, d2) = (side(b.0, b.1, a.0), side(b.0, b.1, a.1));
    let (d3, d4) = (side(a.0, a.1, b.0), side(a.0, a.1, b.1));
    d1 * d2 <= 0.0 && d3 * d4 <= 0.0 && (d1 != 0.0 || d2 != 0.0 || d3 != 0.0 || d4 != 0.0)
}

/// Whether two pieces of a path cross or touch: each reaches the other's
/// line from both sides or ends on it, a point within [`ON_LINE`] of a line
/// counting as on it. A crossing that falls exactly on the points a curve
/// is cut at counts, and pieces along one line, as a straight curve is
/// cut, do not.
fn touch(a: Segment, b: Segment) -> bool {
    let length = |s: Segment| (s.1.0 - s.0.0).hypot(s.1.1 - s.0.1);
    let (la, lb) = (length(a), length(b));
    if la == 0.0 || lb == 0.0 {
        return false;
    }
    let sign = |d: f64| if d.abs() < ON_LINE { 0 } else if d > 0.0 { 1 } else { -1 };
    let (d1, d2) = (sign(side(b.0, b.1, a.0) / lb), sign(side(b.0, b.1, a.1) / lb));
    let (d3, d4) = (sign(side(a.0, a.1, b.0) / la), sign(side(a.0, a.1, b.1) / la));
    d1 * d2 <= 0 && d3 * d4 <= 0 && (d1, d2, d3, d4) != (0, 0, 0, 0)
}

fn point_distance(p: Point, segment: Segment) -> f64 {
    let q = skin::nearest(p, segment);
    (q.0 - p.0).hypot(q.1 - p.1)
}

/// How far a bone's segment is from a part's outline: 0 when it touches it
/// or lies inside it.
fn distance_to(bone: Segment, outline: &Outline) -> f64 {
    if outline.inside(bone.0) || outline.inside(bone.1) {
        return 0.0;
    }
    outline
        .pieces
        .iter()
        .map(|&piece| {
            if meet(bone, piece) {
                0.0
            } else {
                point_distance(bone.0, piece)
                    .min(point_distance(bone.1, piece))
                    .min(point_distance(piece.0, bone))
                    .min(point_distance(piece.1, bone))
            }
        })
        .fold(f64::INFINITY, f64::min)
}

/// The angles a bone is turned to, in degrees, smallest first, each way:
/// every [`STEP`] up to its range, and its range itself.
fn angles(range: f64) -> Vec<f64> {
    let mut magnitudes: Vec<f64> = (1..).map(|n| n as f64 * STEP).take_while(|&m| m < range).collect();
    magnitudes.push(range);
    magnitudes.into_iter().flat_map(|m| [m, -m]).collect()
}

/// The angles bone `bone` ends at, in degrees from rest, smallest first,
/// when its keys turn it anywhere within `range` each way ([`angles`]),
/// after its constraints. The runtime applies a bone's constraints in the
/// order they are written, so the turns it can end at run through them in
/// that order: a rotation or transform that follows a target, or a follow
/// path turned along its path, may turn it anywhere again; a rotation's
/// limits at full strength move it into them, and at less strength part of
/// the way. An IK chain the bone sits above the tip of turns it after all
/// of its own constraints. A constraint at no strength changes nothing.
fn ends<K: Ord + Clone, E: KeyEasing>(motion: &Motion<'_, K, E>, bone: usize, range: f64) -> Vec<f64> {
    let full = (-range, range);
    let mut reach = full;
    for c in motion.constraints.iter().filter(|c| c.bone == bone && c.strength > 0.0) {
        if turns_toward_target(c) {
            reach = full;
        }
        if let ConstraintKind::Rotation { min, max, .. } = c.kind {
            let clamp = |d: f64| d.max(min.unwrap_or(f64::NEG_INFINITY)).min(max.unwrap_or(f64::INFINITY));
            let held = (clamp(reach.0), clamp(reach.1));
            reach = if c.strength >= 1.0 { held } else { (reach.0.min(held.0), reach.1.max(held.1)) };
        }
    }
    if bent_from_below(motion, bone) {
        reach = full;
    }
    let mut out: Vec<f64> = angles(range).into_iter().filter(|&d| d >= reach.0 && d <= reach.1).collect();
    // Limits can hold the bone at a turn the steps don't reach.
    for end in [reach.0, reach.1] {
        if end != 0.0 && !out.contains(&end) {
            out.push(end);
        }
    }
    out.sort_by(|a, b| a.abs().total_cmp(&b.abs()).then(b.total_cmp(a)));
    out
}

/// Whether an IK chain whose tip is another bone bends `bone`, after all of
/// its own constraints.
fn bent_from_below<K: Ord + Clone, E: KeyEasing>(motion: &Motion<'_, K, E>, bone: usize) -> bool {
    motion.constraints.iter().any(|c| {
        c.bone != bone && c.strength > 0.0 && matches!(c.kind, ConstraintKind::Ik { .. }) && c.moves(&motion.bones).contains(&bone)
    })
}

/// Whether constraint `c` may turn its bone anywhere, following a target:
/// a rotation that copies one, a transform, IK, or a follow path turned
/// along its path.
fn turns_toward_target<K: Ord + Clone>(c: &Constraint<K>) -> bool {
    c.target.is_some()
        && match c.kind {
            ConstraintKind::Rotation { copy, .. } => copy.is_some_and(|copy| copy != 0.0),
            ConstraintKind::Transform | ConstraintKind::Ik { .. } => true,
            ConstraintKind::FollowPath { orient, .. } => orient,
            _ => false,
        }
}

/// Bone `bone`'s drawn angle in its parent's frame, in degrees: the angle
/// Rive's limits are written from (the compiler adds the bone's rest to
/// each), and so the angle their wrap is read at.
fn rest_angle<K: Ord + Clone, E: KeyEasing>(motion: &Motion<'_, K, E>, bone: usize) -> f64 {
    let angle = |b: usize| {
        let (from, to) = (bone_start(motion.bones, b), motion.bones[b].to);
        (to.1 - from.1).atan2(to.0 - from.0).to_degrees()
    };
    angle(bone) - motion.bones[bone].parent.map_or(0.0, angle)
}

/// How near, in degrees, an angle must come to the half turn opposite a
/// pair of limits' centre for the check to measure a bone at both limits
/// ([`shown_turns`]). There the runtime's answer turns on rounding: it
/// reads the angle from a decomposed `f32` matrix, which near a half turn
/// lands a few millionths of a degree either side of it, after an `f32`
/// timeline value of a few ten-thousandths more. Half a degree is far
/// past both, and still well inside the 5 degree steps a pose is asked
/// in.
const HALF_TURN_BAND: f64 = 0.5;

/// The turns bone `bone` may show when a pose turns it `degrees`, judged
/// only where the runtime's answer is that the bone ends on its limits:
/// each rotation limit with no target, at full strength, in the order
/// they are written, reads the bone's angle within the turn centred on the
/// limits and holds it into them, as Rive's rotation constraint does
/// (`RotationConstraint::constrain`, whose limits are in the bone's
/// parent's frame). One turn, or two where the angle lands within
/// [`HALF_TURN_BAND`] of the half turn opposite the limits' centre: the
/// runtime may read it on either side there, so the check measures both.
/// None for a bone the check does not judge this way: any other
/// constraint on it, a limit at less than full strength (the runtime
/// blends that part of the way, by angles it reads from the whole
/// drawing's pose), or an IK chain below it, which the box check solves on
/// its own where it can ([`reach_for`]). The test
/// `the_box_check_judges_a_turn_only_where_the_runtime_shows_it` in
/// experience-editor-bridge holds this against the runtime.
#[doc(hidden)]
pub fn shown_turns<K: Ord + Clone, E: KeyEasing>(motion: &Motion<'_, K, E>, bone: usize, degrees: f64) -> Option<Vec<f64>> {
    if bent_from_below(motion, bone) {
        return None;
    }
    let rest = rest_angle(motion, bone);
    let mut turns = vec![degrees];
    for c in motion.constraints.iter().filter(|c| c.bone == bone && c.strength > 0.0) {
        let ConstraintKind::Rotation { min, max, .. } = c.kind else {
            return None;
        };
        if c.target.is_some() || c.strength < 1.0 {
            return None;
        }
        let (min, max) = (min.map(|m| rest + m), max.map(|m| rest + m));
        let Some(center) = (match (min, max) {
            (Some(min), Some(max)) => Some((min + max) * 0.5),
            (None, Some(edge)) | (Some(edge), None) => Some(edge),
            (None, None) => None,
        }) else {
            continue;
        };
        let hold = |from: f64| {
            let mut held = from + center;
            if let Some(max) = max {
                held = held.min(max);
            }
            if let Some(min) = min {
                held = held.max(min);
            }
            held - rest
        };
        let mut next: Vec<f64> = Vec::new();
        for turn in turns {
            let mut from = rest + turn - center;
            from -= 360.0 * ((from + 180.0) / 360.0).floor();
            let mut sides = vec![hold(from)];
            if 180.0 - from.abs() <= HALF_TURN_BAND {
                sides.push(hold(from - 360.0f64.copysign(from)));
            }
            for side in sides {
                if !next.contains(&side) {
                    next.push(side);
                }
            }
        }
        turns = next;
    }
    Some(turns)
}

/// Bone `bone`'s angles in its parent's frame, in degrees, when a pose
/// turns it `degrees` from its drawn rest, as the box check measures it
/// ([`shown_turns`]): one, or both limits at a half turn from their
/// centre; None when the check does not judge it.
pub fn shown_angles<K: Ord + Clone, E: KeyEasing>(motion: &Motion<'_, K, E>, bone: usize, degrees: f64) -> Option<Vec<f64>> {
    let rest = rest_angle(motion, bone);
    shown_turns(motion, bone, degrees).map(|turns| turns.into_iter().map(|turn| rest + turn).collect())
}

/// The bones of skin `s` that pull some point of its path: those its
/// weights give a share. A bone a skin names with no share moves nothing.
fn pulling<K: Ord + Clone, E: KeyEasing>(rig: &Rig<'_, K, E>, s: usize) -> Vec<usize> {
    let skin = &rig.motion.skins[s];
    let Some((weights, _)) = rig.weighed.get(&s) else {
        return skin.bones.clone();
    };
    let mut pulls = vec![false; skin.bones.len()];
    for w in weights.iter().flatten() {
        for (values, indices) in [(w.values, w.indices), (w.in_values, w.in_indices), (w.out_values, w.out_indices)] {
            for slot in 0..4 {
                let tendon = ((indices >> (8 * slot)) & 0xff) as usize;
                if (values >> (8 * slot)) & 0xff > 0 && tendon > 0 {
                    if let Some(pull) = pulls.get_mut(tendon - 1) {
                        *pull = true;
                    }
                }
            }
        }
    }
    skin.bones.iter().zip(pulls).filter(|(_, pull)| *pull).map(|(&b, _)| b).collect()
}

/// A share, 0 to 1, of a packed weight's pull on the tendons `moved`.
fn share(values: u32, indices: u32, moved: &[bool]) -> f64 {
    (0..4)
        .map(|slot| {
            let byte = (values >> (8 * slot)) & 0xff;
            let tendon = ((indices >> (8 * slot)) & 0xff) as usize;
            if tendon > 0 && moved.get(tendon - 1).copied().unwrap_or(false) { f64::from(byte) } else { 0.0 }
        })
        .sum::<f64>()
        / 255.0
}

/// Where the bent path folds over itself: for each bone that turns some of
/// its tendons and not others, the smallest turn within its range at which
/// two of its curves cross that did not at rest, closing a loop at least
/// [`MIN_LOOP`] across. Turning a bone
/// turns each tendon under it about the bone's start, so a point moves by
/// its share of pull on those tendons, as Rive's skin blends them.
fn folds<K: Ord + Clone, E: KeyEasing>(rig: &Rig<'_, K, E>, positions: &BTreeMap<&K, usize>, svg: &K, s: usize, bones: &[usize]) -> Vec<Finding<K>> {
    let motion = rig.motion;
    let skin = &motion.skins[s];
    let (Some((weights, _)), Some(&node)) = (rig.weighed.get(&s), positions.get(&skin.target)) else {
        return Vec::new();
    };
    let Some(geometry) = rig.nodes[node].vector.as_ref().and_then(|v| v.shape.as_ref()).map(|shape| &shape.geometry) else {
        return Vec::new();
    };
    if weights.len() != geometry.contours.len() {
        return Vec::new();
    }
    let place = place_in_drawing(rig.nodes, positions, svg, node);
    // A filled path's open contour is closed by a straight edge, which
    // folds with the rest of its outline.
    let fill = rig.nodes[node].vector.as_ref().and_then(|v| v.shape.as_ref()).is_some_and(filled);
    let contours: Vec<(bool, Vec<[Point; 3]>)> = geometry
        .contours
        .iter()
        .map(|c| (c.closed, c.vertices.iter().map(|v| skin::positions(place, v)).collect()))
        .collect();
    // The bones that bend the path: each turns some of its tendons and not
    // all of them.
    let turning: Vec<(usize, Vec<bool>)> = bones
        .iter()
        .map(|&k| (k, skin.bones.iter().map(|&t| rig.under(t, k)).collect::<Vec<bool>>()))
        .filter(|(_, moved)| moved.contains(&true) && moved.contains(&false))
        .collect();
    if turning.is_empty() {
        return Vec::new();
    }
    let tries: usize = 1 + turning.iter().map(|&(k, _)| ends(motion, k, bone_range(motion, k)).len()).sum::<usize>();
    let curves: usize = contours
        .iter()
        .map(|(closed, v)| if *closed { v.len() } else { v.len().saturating_sub(1) })
        .sum();
    let Some(pieces) = [PART_PIECES, 4, 2, 1].into_iter().find(|&p| {
        let n = curves * p;
        (n * n / 2).saturating_mul(tries) <= FOLD_BUDGET
    }) else {
        return Vec::new();
    };
    let written = skin::written_points(&geometry.contours, &skin.order);
    // The path's straight pieces with `turn` applied, each with its
    // contour and the curve it is a piece of.
    let flatten = |turn: Option<(Point, f64, &[bool])>| -> Vec<(Segment, usize, usize)> {
        let mut out = Vec::new();
        for (c, (closed, vertices)) in contours.iter().enumerate() {
            let moved: Vec<[Point; 3]> = vertices
                .iter()
                .zip(&weights[c])
                .map(|(v, w)| match turn {
                    None => *v,
                    Some((pivot, radians, tendons)) => {
                        let (sin, cos) = radians.sin_cos();
                        let swing = |p: Point, share: f64| {
                            let (dx, dy) = (p.0 - pivot.0, p.1 - pivot.1);
                            let turned = (pivot.0 + cos * dx - sin * dy, pivot.1 + sin * dx + cos * dy);
                            (p.0 + share * (turned.0 - p.0), p.1 + share * (turned.1 - p.1))
                        };
                        [
                            swing(v[0], share(w.values, w.indices, tendons)),
                            swing(v[1], share(w.in_values, w.in_indices, tendons)),
                            swing(v[2], share(w.out_values, w.out_indices, tendons)),
                        ]
                    }
                })
                .collect();
            let line = closed_line(polyline(&moved, *closed, pieces), *closed, fill);
            // A piece of no length draws nothing and has no direction to
            // cross with, such as each piece of the curve of no length that
            // closes a contour already back at its start: rounding a turn
            // would give it one.
            for (i, w) in line.windows(2).enumerate() {
                if (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1) >= ON_LINE {
                    out.push(((w[0], w[1]), c, i / pieces));
                }
            }
        }
        out
    };
    // The pieces that cross, each pair with the two curves they are
    // pieces of. A crossing slides along its curves as the path bends, so
    // a fold is two curves that cross where they did not at rest. Pieces
    // next to each other along a contour share a point, as do the first
    // and last of a contour that ends where it starts, and are not a
    // crossing.
    type Curve = (usize, usize);
    // Whether each contour's line ends where it starts.
    let rings: Vec<bool> = contours.iter().map(|(closed, _)| *closed || fill).collect();
    let crossings = |lines: &[(Segment, usize, usize)]| -> Vec<(usize, usize, [Curve; 2])> {
        let contour = |i: usize| lines[i].1;
        let neighbors = |i: usize, j: usize| {
            contour(i) == contour(j)
                && (j == i + 1
                    || (rings[contour(i)]
                        && (i == 0 || contour(i - 1) != contour(i))
                        && (j + 1 == lines.len() || contour(j + 1) != contour(j))))
        };
        let mut found = Vec::new();
        for i in 0..lines.len() {
            for j in i + 1..lines.len() {
                if !neighbors(i, j) && touch(lines[i].0, lines[j].0) {
                    found.push((i, j, [(lines[i].1, lines[i].2), (lines[j].1, lines[j].2)]));
                }
            }
        }
        found
    };
    let at_rest = flatten(None);
    let rest: BTreeSet<[Curve; 2]> = crossings(&at_rest).into_iter().map(|(_, _, pair)| pair).collect();
    // Each contour's box at rest, round its curves and not only its points.
    let boxes: Vec<(Point, Point)> = (0..contours.len())
        .map(|c| bounds(at_rest.iter().filter(|line| line.1 == c).flat_map(|line| [line.0.0, line.0.1])))
        .collect();
    let diagonal = |(low, high): (Point, Point)| (high.0 - low.0).hypot(high.1 - low.1);
    // How wide the loop is that a crossing of two pieces of one contour
    // closes: the outline from the crossing round to it again, the shorter
    // way on a contour that ends where it starts. Pieces of two contours
    // close no loop. `spans` gives the box round the ends of any run of
    // pieces at once, so each crossing costs the same however long its
    // contour.
    let loop_across = |lines: &[(Segment, usize, usize)], spans: &Spans, i: usize, j: usize| -> Option<(Point, f64)> {
        let c = lines[i].1;
        if lines[j].1 != c {
            return None;
        }
        let at = crossing(lines[i].0, lines[j].0);
        let across = |runs: &[Range<usize>]| {
            diagonal(runs.iter().filter_map(|run| spans.of(run.clone())).fold((at, at), |(l, h), (low, high)| {
                ((l.0.min(low.0), l.1.min(low.1)), (h.0.max(high.0), h.1.max(high.1)))
            }))
        };
        let inner = across(&[i..j]);
        let size = if rings[c] {
            let first = lines.partition_point(|line| line.1 < c);
            let end = lines.partition_point(|line| line.1 <= c);
            inner.min(across(&[first..i, j..end]))
        } else {
            inner
        };
        Some((at, size))
    };
    // Whether contour `c` moves whole under a turn of `tendons`: every
    // point and handle takes the same share of it, so the contour turns
    // and grows or shrinks as one and keeps its shape. Such a contour
    // never crosses itself, and two of them crossing are two parts that
    // meet, not a bend that folds.
    let moves_whole = |c: usize, tendons: &[bool]| {
        let mut shares = weights[c]
            .iter()
            .flat_map(|w| [(w.values, w.indices), (w.in_values, w.in_indices), (w.out_values, w.out_indices)])
            .map(|(values, indices)| share(values, indices, tendons));
        let first = shares.next().unwrap_or(0.0);
        shares.all(|s| s == first)
    };
    // Each written point's bone when every piece of the path moves whole:
    // the bone nearest the middle of the contour the point is on. A point
    // the path writes and doesn't draw has no contour, so then there is no
    // list to give.
    let one_bone_each = || -> Option<String> {
        let written = written.as_ref()?;
        let mut names: Vec<Option<&str>> = vec![None; skin.written];
        for (c, points) in written.iter().enumerate() {
            let (low, high) = boxes[c];
            let middle = ((low.0 + high.0) / 2.0, (low.1 + high.1) / 2.0);
            let bone = skin.bones.iter().copied().fold(None, |best: Option<(usize, f64)>, b| {
                let d = point_distance(middle, rig.segment(b));
                match best {
                    Some((_, near)) if near <= d => best,
                    _ => Some((b, d)),
                }
            });
            // A stroked open path is drawn as one contour a segment, so
            // two contours can share a written point; when they would give
            // it different bones, no one list moves each piece whole.
            let name = bone.map(|(b, _)| motion.bones[b].name.as_str());
            for &point in points {
                let slot = names.get_mut(point)?;
                if slot.is_some() && *slot != name {
                    return None;
                }
                *slot = name;
            }
        }
        names.into_iter().collect::<Option<Vec<&str>>>().map(|names| names.join(", "))
    };
    let mut out = Vec::new();
    for (k, tendons) in &turning {
        let pivot = rig.segment(*k).0;
        for degrees in ends(motion, *k, bone_range(motion, *k)) {
            let lines = flatten(Some((pivot, degrees.to_radians(), tendons.as_slice())));
            let whole: Vec<bool> = (0..contours.len()).map(|c| moves_whole(c, tendons)).collect();
            let spans = Spans::new(lines.iter().map(|line| line.0.1));
            // A loop narrower than a point is not drawn, so it is no fold.
            let Some((i, j, looped)) = crossings(&lines)
                .iter()
                .filter(|(_, _, pair)| !rest.contains(pair) && !(whole[pair[0].0] && whole[pair[1].0]))
                .map(|&(i, j, _)| (i, j, loop_across(&lines, &spans, i, j)))
                .find(|(_, _, looped)| looped.is_none_or(|(_, size)| size >= MIN_LOOP))
            else {
                continue;
            };
            let curve = |(_, c, at): (Segment, usize, usize)| {
                let points = written.as_ref()?.get(c)?;
                let count = points.len();
                Some((points.get(at)? + 1, points.get((at + 1) % count)? + 1))
            };
            let curves = curve(lines[i]).zip(curve(lines[j])).map(|(a, b)| [a, b]);
            // A curve crossing itself is a loop, said with where and how big.
            let looped = looped.filter(|_| (lines[i].1, lines[i].2) == (lines[j].1, lines[j].2));
            // The path is a decoration when each of its contours is smaller
            // than the bone that bends it, and one that folds lies across
            // the bone's joint when the joint is inside its box.
            let (start, tip) = rig.segment(*k);
            let length = (tip.0 - start.0).hypot(tip.1 - start.1);
            let small = boxes.iter().filter(|b| b.0.0 <= b.1.0).all(|&b| diagonal(b) < length);
            let across = [lines[i].1, lines[j].1].iter().any(|&c| {
                let (low, high) = boxes[c];
                (low.0..=high.0).contains(&start.0) && (low.1..=high.1).contains(&start.1)
            });
            let decoration = match (small, across) {
                (false, _) => None,
                (true, true) => Some(Decoration::Joint),
                (true, false) => Some(Decoration::Whole(one_bone_each())),
            };
            out.push(Finding::Fold { skin: s, bone: *k, degrees, curves, looped, decoration });
            break;
        }
    }
    out
}

/// One contour a part paints, in the drawing's points: whether it is
/// closed, its points and handles, and the stroke drawn along it.
struct Drawn {
    closed: bool,
    vertices: Vec<[Point; 3]>,
    stroke: Option<Stroke>,
}

/// A stroke as Rive draws it: half its width out each side of its path,
/// and its cap and join by Rive's numbers (cap 0 butt, 1 round, 2 square;
/// join 0 miter, 1 round, 2 bevel), and whether a dash pattern cuts it.
#[derive(Debug, Clone, Copy)]
struct Stroke {
    half: f64,
    cap: u32,
    join: u32,
    dashed: bool,
}

/// Rive's miter limit, the SVG default: a miter join whose tip would lie
/// more than this many half widths from its corner is drawn as a bevel.
const MITER_LIMIT: f64 = 4.0;

/// What a shape paints, at `place` in the drawing: its contours where it
/// fills, and the contours its stroke runs along, with the stroke, a
/// dashed one by the whole path its dashes lie on ([`painted_extremes`]).
/// Nothing when it paints neither.
fn painted(place: Point, shape: &Shape<'_>) -> Vec<Drawn> {
    let read = |contours: &[VectorContour], stroke: Option<Stroke>| {
        contours
            .iter()
            .map(move |c| Drawn { closed: c.closed, vertices: c.vertices.iter().map(|v| skin::positions(place, v)).collect(), stroke })
            .collect::<Vec<_>>()
    };
    let mut out = Vec::new();
    if shape.fill.is_some() {
        out.extend(read(&shape.geometry.contours, None));
    }
    if let Some(stroke) = stroke_of(shape) {
        out.extend(read(&shape.geometry.contours, Some(stroke)));
    }
    out
}

/// A shape's stroke, when it draws one: wide, and not wholly clear, by
/// its color or, when it is painted with a gradient, by every stop.
fn stroke_of(shape: &Shape<'_>) -> Option<Stroke> {
    let stroke = shape.stroke?;
    let painted = stroke.color >> 24 != 0 && shape.geometry.stroke_gradient.as_ref().is_none_or(|g| g.stops.iter().any(|stop| stop.color >> 24 != 0));
    (stroke.width > 0.0 && painted).then_some(Stroke { half: stroke.width / 2.0, cap: shape.geometry.stroke_cap, join: shape.geometry.stroke_join, dashed: shape.geometry.stroke_contours.is_some() })
}

/// What a rig carries in one `<svg>`: each part a bone holds, with that
/// bone and the nodes under it, and each path a skin bends, with its
/// weights and the bones they pull, each by what it paints at rest in the
/// drawing's points.
enum Carried<'a, K> {
    Held { part: &'a K, bone: usize, drawn: Vec<Drawn>, nodes: Vec<&'a K> },
    Bent { part: &'a K, skin: usize, drawn: Vec<(Drawn, Option<&'a Vec<SceneSkinWeight>>)>, pulls: Vec<usize> },
}

impl<K> Carried<'_, K> {
    fn part(&self) -> &K {
        match self {
            Carried::Held { part, .. } | Carried::Bent { part, .. } => part,
        }
    }
}

/// What the shapes under `top` paint, in drawing `svg`'s points; a part
/// with no shape, such as a picture, by the corners of its box.
fn drawn<K: Ord + Clone>(nodes: &[Node<'_, K>], positions: &BTreeMap<&K, usize>, svg: &K, top: usize) -> Vec<Drawn> {
    let mut out = Vec::new();
    let mut shapes = false;
    for node in under(nodes, positions, top) {
        let Some(shape) = nodes[node].vector.as_ref().and_then(|v| v.shape.as_ref()) else {
            continue;
        };
        shapes = true;
        out.extend(painted(place_in_drawing(nodes, positions, svg, node), shape));
    }
    if !shapes {
        if let Some(vector) = nodes[top].vector.as_ref() {
            let (x, y) = place_in_drawing(nodes, positions, svg, top);
            let corners = [(x, y), (x + vector.width, y), (x + vector.width, y + vector.height), (x, y + vector.height)];
            out.push(Drawn { closed: true, vertices: corners.iter().map(|&c| [c, c, c]).collect(), stroke: None });
        }
    }
    out
}

/// The parts drawing `svg`'s bones carry, held parts first, in the order
/// their bones and skins are written. None when `svg` is not an `<svg>`:
/// a component copy or a picture under a mesh draws outside its box.
fn carried<'a, K: Ord + Clone, E: KeyEasing>(rig: &Rig<'a, K, E>, positions: &BTreeMap<&K, usize>, svg: &K) -> Option<(Point, Vec<Carried<'a, K>>)> {
    let motion = rig.motion;
    let drawing = &rig.nodes[*positions.get(svg)?];
    if !drawing.drawing {
        return None;
    }
    let vector = drawing.vector.as_ref()?;
    let mut out = Vec::new();
    for (b, bone) in motion.bones.iter().enumerate().filter(|(_, bone)| &bone.target == svg) {
        for part in &bone.holds {
            let Some(&node) = positions.get(part) else {
                continue;
            };
            let nodes = under(rig.nodes, positions, node).into_iter().map(|n| rig.nodes[n].key).collect();
            out.push(Carried::Held { part, bone: b, drawn: drawn(rig.nodes, positions, svg, node), nodes });
        }
    }
    for (s, skin) in motion.skins.iter().enumerate() {
        if !skin.bones.first().is_some_and(|&b| &motion.bones[b].target == svg) {
            continue;
        }
        let Some(&node) = positions.get(&skin.target) else {
            continue;
        };
        let Some(shape) = rig.nodes[node].vector.as_ref().and_then(|v| v.shape.as_ref()) else {
            continue;
        };
        if shape.fill.is_none() && stroke_of(shape).is_none() {
            continue;
        }
        let place = place_in_drawing(rig.nodes, positions, svg, node);
        // The check measures what the compiler writes, bent as the runtime
        // bends it: the path, its stroke along it whole, and a dashed
        // stroke's dashes too, which carry weights of their own and can
        // leave the bent path where its ends follow different bones
        // (UNIV-6897). Each is bounded by its centreline grown by the
        // furthest its caps reach ([`painted_extremes`]).
        let stroke = stroke_of(shape);
        let read = |contours: &[VectorContour], weights: Option<&'a Vec<Vec<SceneSkinWeight>>>| {
            let weights = weights.filter(|w| w.len() == contours.len());
            contours
                .iter()
                .enumerate()
                .map(move |(c, contour)| (Drawn { closed: contour.closed, vertices: contour.vertices.iter().map(|v| skin::positions(place, v)).collect(), stroke }, weights.map(|w| &w[c])))
                .collect::<Vec<_>>()
        };
        let (fill_weights, dash_weights) = rig.weighed.get(&s).map_or((None, None), |(fill, dashes)| (Some(fill), dashes.as_ref()));
        let mut drawn = read(&shape.geometry.contours, fill_weights);
        if let (Some(dashes), Some(_)) = (&shape.geometry.stroke_contours, stroke) {
            drawn.extend(read(dashes, dash_weights));
        }
        out.push(Carried::Bent { part: &skin.target, skin: s, drawn, pulls: pulling(rig, s) });
    }
    Some(((vector.width, vector.height), out))
}

/// A map of the drawing's points onto themselves: `p` goes to
/// (a x + c y + e, b x + d y + f), for [a, b, c, d, e, f].
type Affine = [f64; 6];

/// The map that turns the drawing `radians` about `pivot`.
fn turn_about(pivot: Point, radians: f64) -> Affine {
    let (sin, cos) = radians.sin_cos();
    [cos, sin, -sin, cos, pivot.0 - cos * pivot.0 + sin * pivot.1, pivot.1 - sin * pivot.0 - cos * pivot.1]
}

/// Where map `m` takes `p`.
fn apply(m: &Affine, p: Point) -> Point {
    (m[0] * p.0 + m[2] * p.1 + m[4], m[1] * p.0 + m[3] * p.1 + m[5])
}

/// `outer` after `inner`: what `inner` moves, `outer` then moves.
fn after(outer: &Affine, inner: &Affine) -> Affine {
    [
        outer[0] * inner[0] + outer[2] * inner[1],
        outer[1] * inner[0] + outer[3] * inner[1],
        outer[0] * inner[2] + outer[2] * inner[3],
        outer[1] * inner[2] + outer[3] * inner[3],
        outer[0] * inner[4] + outer[2] * inner[5] + outer[4],
        outer[1] * inner[4] + outer[3] * inner[5] + outer[5],
    ]
}

/// Where each bone carries what follows it, by its place, with each bone
/// turned `turns` degrees from its drawn rest about its own joint: a bone
/// that hangs from another turns with it first, as Rive's bones do.
fn bone_maps<K: Ord + Clone, E: KeyEasing>(rig: &Rig<'_, K, E>, turns: &[f64]) -> Vec<Affine> {
    let bones = &rig.motion.bones;
    let mut maps: Vec<Option<Affine>> = vec![None; bones.len()];
    fn map<K: Ord + Clone, E: KeyEasing>(rig: &Rig<'_, K, E>, turns: &[f64], maps: &mut [Option<Affine>], b: usize) -> Affine {
        if let Some(m) = maps[b] {
            return m;
        }
        let own = turn_about(rig.segment(b).0, turns.get(b).copied().unwrap_or(0.0).to_radians());
        let m = match rig.motion.bones[b].parent {
            Some(parent) => after(&map(rig, turns, maps, parent), &own),
            None => own,
        };
        maps[b] = Some(m);
        m
    }
    (0..bones.len()).map(|b| map(rig, turns, &mut maps, b)).collect()
}

/// Where a point pulled by a skin's tendons goes: each tendon's share of
/// it, from its packed `values` and `indices`, moved by that tendon's
/// bone, and any share left over staying put, as Rive's skin blends it.
fn blend(p: Point, values: u32, indices: u32, tendons: &[Affine]) -> Point {
    let (mut x, mut y, mut total) = (0.0, 0.0, 0.0);
    for slot in 0..4 {
        let weight = f64::from((values >> (8 * slot)) & 0xff) / 255.0;
        let tendon = ((indices >> (8 * slot)) & 0xff) as usize;
        if weight > 0.0 && tendon > 0 {
            if let Some(m) = tendons.get(tendon - 1) {
                let moved = apply(m, p);
                x += weight * moved.0;
                y += weight * moved.1;
                total += weight;
            }
        }
    }
    (x + (1.0 - total) * p.0, y + (1.0 - total) * p.1)
}

/// The times, as fractions of a cubic, where it turns back on `axis` (0
/// for x, 1 for y): the roots of its derivative strictly inside it.
fn turns_back(curve: [Point; 4], axis: usize) -> Vec<f64> {
    let [p0, p1, p2, p3] = curve.map(|p| if axis == 0 { p.0 } else { p.1 });
    // The derivative over 3: a t² + b t + c.
    let (c0, c1, c2) = (p1 - p0, p2 - p1, p3 - p2);
    let (a, b, c) = (c0 - 2.0 * c1 + c2, 2.0 * (c1 - c0), c0);
    let roots: Vec<f64> = if a.abs() < 1e-12 {
        if b.abs() < 1e-12 { Vec::new() } else { vec![-c / b] }
    } else {
        let disc = b * b - 4.0 * a * c;
        if disc < 0.0 {
            Vec::new()
        } else {
            let root = disc.sqrt();
            vec![(-b + root) / (2.0 * a), (-b - root) / (2.0 * a)]
        }
    };
    roots.into_iter().filter(|t| *t > 0.0 && *t < 1.0).collect()
}

/// Whether a stroke reaching `r` each side of `curve` folds over itself on
/// the inside of its bend: whether `r` times the curve's curvature passes
/// 1 anywhere inside it. A straight cubic, its points and handles on one
/// line, has no bend. Any other is read at 64 even times and at each peak
/// among them, found by narrowing on it; where the curve all but stands
/// still, as at a handle drawn on its point, the bend read is rounding,
/// not the curve's, and is not read.
fn stroke_folds(curve: [Point; 4], r: f64) -> bool {
    const TIMES: usize = 64;
    let [p0, p1, p2, p3] = curve;
    let size = curve.iter().map(|p| (p.0 - p0.0).hypot(p.1 - p0.1)).fold(0.0, f64::max);
    let off = |p: Point| (p.0 - p0.0, p.1 - p0.1);
    let flat = [(p1, p2), (p1, p3), (p2, p3)].iter().all(|&(a, b)| skin::cross(off(a), off(b)).abs() <= 1e-9 * size * size);
    if size < 1e-9 || flat {
        return false;
    }
    let bend = |t: f64| {
        let u = 1.0 - t;
        let on = |a: f64, b: f64, c: f64, d: f64| {
            (3.0 * (u * u * (b - a) + 2.0 * u * t * (c - b) + t * t * (d - c)), 6.0 * (u * (c - 2.0 * b + a) + t * (d - 2.0 * c + b)))
        };
        let ((dx, ddx), (dy, ddy)) = (on(p0.0, p1.0, p2.0, p3.0), on(p0.1, p1.1, p2.1, p3.1));
        let speed = dx.hypot(dy);
        if speed < 1e-6 * size {
            return 0.0;
        }
        r * skin::cross((dx, dy), (ddx, ddy)).abs() / speed.powi(3)
    };
    let read: Vec<f64> = (0..=TIMES).map(|i| bend(i as f64 / TIMES as f64)).collect();
    (0..=TIMES).any(|i| {
        if read[i] > 1.0 {
            return true;
        }
        // A peak rises above at least one side, so a level run of
        // readings is not narrowed on at every one of them.
        let (left, right) = (if i == 0 { f64::NEG_INFINITY } else { read[i - 1] }, if i == TIMES { f64::NEG_INFINITY } else { read[i + 1] });
        let peak = read[i] >= left && read[i] >= right && (read[i] > left || read[i] > right);
        if !peak {
            return false;
        }
        let (mut low, mut high) = (i.saturating_sub(1) as f64 / TIMES as f64, (i + 1).min(TIMES) as f64 / TIMES as f64);
        for _ in 0..60 {
            let (a, b) = (low + (high - low) * 0.382, low + (high - low) * 0.618);
            if bend(a) < bend(b) {
                low = a;
            } else {
                high = b;
            }
        }
        bend((low + high) / 2.0) > 1.0
    })
}

/// The cubics a contour draws, each by its point, its handles and the
/// point it ends at.
fn cubics(vertices: &[[Point; 3]], closed: bool) -> impl Iterator<Item = [Point; 4]> + '_ {
    let count = vertices.len();
    let curves = if closed { count } else { count.saturating_sub(1) };
    (0..curves).map(move |at| {
        let [from, _, out_handle] = vertices[at];
        let [to, in_handle, _] = vertices[(at + 1) % count];
        [from, out_handle, in_handle, to]
    })
}

/// The points that bound a contour's curves exactly: each curve's ends
/// and, on each axis, where it turns back ([`turns_back`]). A turned or
/// bent curve is still the cubic of its moved points and handles, so this
/// is its box at any pose.
fn curve_extremes(vertices: &[[Point; 3]], closed: bool) -> Vec<Point> {
    let mut out: Vec<Point> = vertices.first().map(|v| v[0]).into_iter().collect();
    for curve in cubics(vertices, closed) {
        out.push(curve[3]);
        for axis in 0..2 {
            out.extend(turns_back(curve, axis).into_iter().map(|t| skin::bezier(curve, t)));
        }
    }
    out
}

/// The unit direction of the first of `along` that has a length.
fn heading(along: [Point; 3]) -> Option<Point> {
    along.into_iter().find_map(|d| {
        let length = d.0.hypot(d.1);
        (length > 1e-9).then(|| (d.0 / length, d.1 / length))
    })
}

/// The four ways along the axes.
const AXES: [Point; 4] = [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)];

/// The points that bound what a contour paints exactly: its curves
/// ([`curve_extremes`]) and, where a stroke runs along it, the stroke's
/// edges as Rive draws them. A stroke's edge lies half its width out from
/// its path, so it reaches furthest on an axis half a width past where a
/// curve turns back on that axis, or at the end of a curve: each side of
/// each end, the outer point of each join where the path turns (a miter's
/// tip within [`MITER_LIMIT`], a round join's arc, nothing more for a
/// bevel), and each cap at an open end (a square cap's corners, a round
/// cap's arc, nothing more for a butt). A dashed stroke and a contour with
/// no length are bounded instead by their whole path grown by the
/// furthest their caps reach, with each miter's tip.
fn painted_extremes(drawn: &Drawn) -> Vec<Point> {
    let mut out = curve_extremes(&drawn.vertices, drawn.closed);
    let Some(stroke) = drawn.stroke else {
        return out;
    };
    let r = stroke.half;
    let along = |p: Point, d: Point, by: f64| (p.0 + d.0 * by, p.1 + d.1 * by);
    // Each curve that has a length, with its heading where it leaves its
    // start and where it reaches its end.
    let curves: Vec<([Point; 4], Point, Point)> = cubics(&drawn.vertices, drawn.closed)
        .filter_map(|c| {
            let less = |a: Point, b: Point| (a.0 - b.0, a.1 - b.1);
            let leaves = heading([less(c[1], c[0]), less(c[2], c[0]), less(c[3], c[0])])?;
            let reaches = heading([less(c[3], c[2]), less(c[3], c[1]), less(c[3], c[0])])?;
            Some((c, leaves, reaches))
        })
        .collect();
    // A dashed stroke, or a contour with no length, is not drawn edge by
    // edge: its whole path is grown on every side by the furthest any
    // dash's or dot's edge can lie from it, half the width for a round or
    // butt cap and half the width times √2 for a square cap's corner (for
    // a closed dot, the cap its join stands for: a miter's is square).
    // Every dash and dot lies within that, whatever the pattern and however
    // the path is bent; a dashed square cap is overstated by at most 0.41
    // of half the width. Its miters' tips are added below.
    let padded = stroke.dashed || curves.is_empty();
    if padded {
        let square = if drawn.closed && curves.is_empty() { stroke.join == 0 } else { stroke.cap == 2 };
        let pad = if square { r * std::f64::consts::SQRT_2 } else { r };
        let centre = out.clone();
        out.extend(centre.iter().flat_map(|&p| AXES.map(|u| along(p, u, pad))));
    }
    // The half circle of the stroke's edge round `p` on the side `d`
    // points to: its points on the axes.
    let half_circle = |out: &mut Vec<Point>, p: Point, d: Point| {
        for u in AXES {
            if u.0 * d.0 + u.1 * d.1 >= 0.0 {
                out.push(along(p, u, r));
            }
        }
    };
    // An arc of the stroke's edge round `p`, from `from` to `to` turning
    // the shorter way, less than half a turn: its points on the axes.
    let arc = |out: &mut Vec<Point>, p: Point, from: Point, to: Point| {
        let turn = skin::cross(from, to);
        for u in AXES {
            let within = skin::cross(from, u) * turn >= 0.0 && skin::cross(u, to) * turn >= 0.0 && (u.0 * (from.0 + to.0) + u.1 * (from.1 + to.1)) > 0.0;
            if within {
                out.push(along(p, u, r));
            }
        }
    };
    // A solid stroke is measured exactly while half its width times its
    // curve's curvature stays at or below 1: then its edge runs alongside
    // the curve and is farthest out only where the curve turns back along
    // an axis, at its ends, caps and joins. Past 1 the edge on the inside
    // of the bend folds over itself and can reach farther anywhere along
    // it, so a curve that folds is bounded by its own extent grown by half
    // the width on every side, which holds every point of the stroke.
    for &(curve, leaves, reaches) in curves.iter().filter(|_| !padded) {
        if stroke_folds(curve, r) {
            let mut extent = vec![curve[0], curve[3]];
            for axis in 0..2 {
                extent.extend(turns_back(curve, axis).into_iter().map(|t| skin::bezier(curve, t)));
            }
            out.extend(extent.iter().flat_map(|&p| AXES.map(|u| along(p, u, r))));
            continue;
        }
        for axis in 0..2 {
            let u = if axis == 0 { (1.0, 0.0) } else { (0.0, 1.0) };
            for t in turns_back(curve, axis) {
                let p = skin::bezier(curve, t);
                out.extend([along(p, u, r), along(p, u, -r)]);
            }
        }
        for (p, d) in [(curve[0], leaves), (curve[3], reaches)] {
            let normal = (d.1, -d.0);
            out.extend([along(p, normal, r), along(p, normal, -r)]);
        }
    }
    let joins = if drawn.closed { curves.len() } else { curves.len().saturating_sub(1) };
    for at in 0..joins {
        let (into, out_of) = (curves[at].2, curves[(at + 1) % curves.len()].1);
        let p = curves[(at + 1) % curves.len()].0[0];
        let turn = skin::cross(into, out_of);
        let straight = into.0 * out_of.0 + into.1 * out_of.1;
        if turn.abs() < 1e-9 {
            // Straight on draws no join; turning straight back, a round
            // join draws a half circle past the point.
            if straight < 0.0 && stroke.join == 1 {
                half_circle(&mut out, p, into);
            }
            continue;
        }
        // The outer side, away from the turn.
        let side = turn.signum();
        let (a, b) = ((side * into.1, -side * into.0), (side * out_of.1, -side * out_of.0));
        match stroke.join {
            1 => arc(&mut out, p, a, b),
            0 => {
                let middle = (a.0 + b.0, a.1 + b.1);
                let length = middle.0.hypot(middle.1);
                // The cosine of half the turn.
                let ratio = length / 2.0;
                if length > 1e-9 && ratio * MITER_LIMIT >= 1.0 {
                    out.push(along(p, (middle.0 / length, middle.1 / length), r / ratio));
                }
            }
            _ => {}
        }
    }
    if !drawn.closed && !padded {
        if let (Some(&(first, leaves, _)), Some(&(last, _, reaches))) = (curves.first(), curves.last()) {
            for (p, d) in [(first[0], (-leaves.0, -leaves.1)), (last[3], reaches)] {
                let normal = (d.1, -d.0);
                match stroke.cap {
                    1 => half_circle(&mut out, p, d),
                    2 => {
                        let end = along(p, d, r);
                        out.extend([along(end, normal, r), along(end, normal, -r)]);
                    }
                    _ => {}
                }
            }
        }
    }
    out
}

/// Where each bone of a drawing stands in one pose, by its place in
/// the list of bones: its turn from its drawn rest about its own joint,
/// in degrees, or `None` where the check does not know where it stands. A
/// bone of another drawing stands at 0.
pub type Stance = Vec<Option<f64>>;

/// How far a target moves between two of the box check's samples of a
/// timeline, at most, in the drawing's points.
const TARGET_STEP: f64 = 2.0;

/// The most samples the box check reads between two keys of a timeline.
const MOST_SAMPLES: usize = 1024;

/// An IK chain the box check solves as the runtime does
/// (`IKConstraint::constrain`): at full strength, one bone or two in a row
/// (the tip starting at the top's tip), no other constraint on its bones,
/// and its target a shape of the drawing that no bone holds or bends, at
/// `rest` in the drawing's points.
struct Chain<K> {
    /// Top first.
    bones: Vec<usize>,
    target: K,
    invert: bool,
    rest: Point,
}

/// What the box check knows of a drawing's rig before any pose: the bones
/// it never knows, those an IK chain it does not solve bends, and the
/// chains it solves, a chain after those above it.
#[doc(hidden)]
pub struct Posing<K> {
    svg: K,
    unknown: Vec<bool>,
    chains: Vec<Chain<K>>,
}

/// Where constraint target `target` stands at rest in the drawing's
/// points, the middle of its box, as Rive follows it: when it is a shape
/// drawn in `svg` that no bone holds and no skin bends, with nothing above
/// it that a bone holds. None otherwise.
fn target_point<K: Ord + Clone, E: KeyEasing>(rig: &Rig<'_, K, E>, positions: &BTreeMap<&K, usize>, svg: &K, target: &K) -> Option<Point> {
    let motion = rig.motion;
    let node = *positions.get(target)?;
    let vector = rig.nodes[node].vector.as_ref()?;
    let mut at = Some(node);
    loop {
        let key = rig.nodes[at?].key;
        if key == svg {
            break;
        }
        if motion.bones.iter().any(|b| b.holds.contains(key)) || motion.skins.iter().any(|s| &s.target == key) {
            return None;
        }
        at = rig.nodes[at?].parent.and_then(|p| positions.get(p).copied());
    }
    let (x, y) = place_in_drawing(rig.nodes, positions, svg, node);
    Some((x + vector.width / 2.0, y + vector.height / 2.0))
}

#[doc(hidden)]
pub fn posing<K: Ord + Clone, E: KeyEasing>(rig: &Rig<'_, K, E>, positions: &BTreeMap<&K, usize>, svg: &K) -> Posing<K> {
    let motion = rig.motion;
    let mut unknown = vec![false; motion.bones.len()];
    let live: Vec<(usize, &Constraint<K>)> =
        motion.constraints.iter().enumerate().filter(|(_, c)| c.strength > 0.0 && &motion.bones[c.bone].target == svg).collect();
    let mut chains = Vec::new();
    for &(i, c) in &live {
        let ConstraintKind::Ik { bones: count, invert } = c.kind else {
            continue;
        };
        let chain = c.moves(&motion.bones);
        let alone = chain.iter().all(|b| live.iter().all(|&(j, other)| j == i || !other.moves(&motion.bones).contains(b)));
        let in_a_row = match chain[..] {
            [_] => true,
            [top, tip] => motion.bones[tip].parent == Some(top) && bone_start(motion.bones, tip) == motion.bones[top].to,
            _ => false,
        };
        let rest = c.target.as_ref().and_then(|t| target_point(rig, positions, svg, t));
        match (rest, &c.target) {
            (Some(rest), Some(target)) if c.strength >= 1.0 && chain.len() == count && alone && in_a_row => {
                chains.push(Chain { bones: chain, target: target.clone(), invert, rest });
            }
            _ => {
                for b in chain {
                    unknown[b] = true;
                }
            }
        }
    }
    let depth = |b: usize| std::iter::successors(Some(b), |&b| motion.bones[b].parent).count();
    chains.sort_by_key(|chain| depth(chain.bones[0]));
    Posing { svg: svg.clone(), unknown, chains }
}

/// One moment the box check poses a drawing at: the turn asked of each
/// bone, by its place; the bones whose other numbers a timeline keys, which
/// the check does not know; how far each chain's target has moved from
/// rest, in the drawing's points, `None` where the check does not know;
/// and the nodes a timeline moves by their own tracks, whose parts are not
/// measured.
#[doc(hidden)]
pub struct Moment<K> {
    asked: Vec<f64>,
    keyed: Vec<bool>,
    moved: Vec<Option<Point>>,
    still: BTreeSet<K>,
}

/// Every bone at its drawn rest and every target where it is drawn.
#[doc(hidden)]
pub fn rest_moment<K: Ord + Clone, E: KeyEasing>(motion: &Motion<'_, K, E>, posing: &Posing<K>) -> Moment<K> {
    let bones = motion.bones.len();
    Moment { asked: vec![0.0; bones], keyed: vec![false; bones], moved: vec![Some((0.0, 0.0)); posing.chains.len()], still: BTreeSet::new() }
}

/// The stances a moment may show: one with each bone at the first turn
/// its rotation limits may show ([`shown_turns`]), then, one bone at a
/// time, each other turn they may show, with each IK chain solved
/// ([`reach_for`]). A bone the check does not know, and every bone that
/// hangs from it, is `None`.
#[doc(hidden)]
pub fn stances<K: Ord + Clone, E: KeyEasing>(rig: &Rig<'_, K, E>, posing: &Posing<K>, moment: &Moment<K>) -> Vec<Stance> {
    chosen_stances(rig, posing, moment).into_iter().map(|(_, stance)| stance).collect()
}

/// Which of a moment's stances one is ([`stances`]): `None` for the first,
/// else the bone held at another turn its limits may show, and which.
pub type Choice = Option<(usize, usize)>;

/// The stances a moment may show ([`stances`]), each with which it is, so
/// a stance is followed from one moment to the next by the same choice of
/// limits, not by whichever stance stands nearest.
fn chosen_stances<K: Ord + Clone, E: KeyEasing>(rig: &Rig<'_, K, E>, posing: &Posing<K>, moment: &Moment<K>) -> Vec<(Choice, Stance)> {
    let motion = rig.motion;
    let chained: BTreeSet<usize> = posing.chains.iter().flat_map(|c| c.bones.iter().copied()).collect();
    let shown: Vec<Option<Vec<f64>>> = (0..motion.bones.len())
        .map(|b| {
            if motion.bones[b].target != posing.svg || chained.contains(&b) {
                Some(vec![0.0])
            } else if posing.unknown[b] || moment.keyed[b] {
                None
            } else {
                shown_turns(motion, b, moment.asked[b])
            }
        })
        .collect();
    let base: Stance = shown.iter().map(|turns| turns.as_ref().map(|t| t[0])).collect();
    let mut out = vec![(None, base.clone())];
    for (b, turns) in shown.iter().enumerate() {
        for (k, &turn) in turns.iter().flatten().enumerate().skip(1) {
            let mut other = base.clone();
            other[b] = Some(turn);
            out.push((Some((b, k)), other));
        }
    }
    for (_, stance) in &mut out {
        let settle = |stance: &mut Stance| {
            for b in 0..motion.bones.len() {
                if motion.bones[b].parent.is_some_and(|p| stance[p].is_none()) {
                    stance[b] = None;
                }
            }
        };
        settle(stance);
        for (c, chain) in posing.chains.iter().enumerate() {
            let top = chain.bones[0];
            let target = moment.moved[c].map(|(dx, dy)| (chain.rest.0 + dx, chain.rest.1 + dy));
            let stands = motion.bones[top].parent.is_none_or(|p| stance[p].is_some()) && !chain.bones.iter().any(|&b| moment.keyed[b]);
            match target.filter(|_| stands) {
                Some(target) => {
                    for (&b, turn) in chain.bones.iter().zip(reach_for(rig, stance, chain, target)) {
                        stance[b] = Some(turn);
                    }
                }
                None => {
                    for &b in &chain.bones {
                        stance[b] = None;
                    }
                }
            }
        }
        settle(stance);
    }
    out
}

/// The turns from their drawn rest, in degrees, that IK chain `chain`
/// gives its bones, top first, when its target is at `target` and the
/// bones above it stand as `stance` says, as Rive's IK constraint solves
/// it at full strength (`IKConstraint::solve1` and `solve2`): one bone
/// points at the target; two meet it by the law of cosines, bending the
/// way `invert` says, reaching straight for a target out of reach. Each
/// angle is in its bone's parent's frame, as Rive writes it.
fn reach_for<K: Ord + Clone, E: KeyEasing>(rig: &Rig<'_, K, E>, stance: &Stance, chain: &Chain<K>, target: Point) -> Vec<f64> {
    use std::f64::consts::PI;
    let motion = rig.motion;
    let maps = bone_maps(rig, &stance.iter().map(|t| t.unwrap_or(0.0)).collect::<Vec<_>>());
    let drawn = |b: usize| {
        let (start, tip) = rig.segment(b);
        (tip.1 - start.1).atan2(tip.0 - start.0)
    };
    let length = |b: usize| {
        let (start, tip) = rig.segment(b);
        (tip.0 - start.0).hypot(tip.1 - start.1)
    };
    let top = chain.bones[0];
    // The frame the top is turned in: its parent's, as it stands now.
    let frame = motion.bones[top].parent.map_or(0.0, |p| drawn(p) + maps[p][1].atan2(maps[p][0]));
    let joint = apply(&maps[top], rig.segment(top).0);
    let (sin, cos) = (-frame).sin_cos();
    let (dx, dy) = (target.0 - joint.0, target.1 - joint.1);
    let to = (cos * dx - sin * dy, sin * dx + cos * dy);
    let aim = to.1.atan2(to.0);
    let rest = |b: usize| rest_angle(motion, b).to_radians();
    let local = match chain.bones[..] {
        [_] => vec![aim],
        [_, tip] => {
            let (a, b, c) = (length(tip), length(top), to.0.hypot(to.1));
            let at_top = ((c * c + (b * b - a * a)) / (2.0 * b * c)).min(1.0).max(-1.0).acos();
            let at_joint = ((a * a + b * b - c * c) / (2.0 * a * b)).min(1.0).max(-1.0).acos();
            if chain.invert { vec![aim - at_top, PI - at_joint] } else { vec![at_top + aim, at_joint - PI] }
        }
        _ => unreachable!("the check solves chains of one bone or two"),
    };
    chain.bones.iter().zip(local).map(|(&b, angle)| (angle - rest(b)).to_degrees()).collect()
}

/// Whether a track moves the node it keys.
fn moves_its_node(property: &TrackProperty) -> bool {
    matches!(property, TrackProperty::TranslateX | TrackProperty::TranslateY | TrackProperty::Moves)
}

/// Whether a track changes what the node it keys paints: its opacity, or
/// the paint of its fill or stroke, or its border's width or color.
fn repaints_its_node(property: &TrackProperty) -> bool {
    matches!(property, TrackProperty::Repaints)
}

/// What timeline `timeline` keys that the box check poses drawing `svg`
/// by: the rotate track of each bone it turns, by its place; the bones
/// whose other numbers it keys; each chain's target's translate tracks, x
/// then y, `None` where it moves the target another way or moves what the
/// target is drawn in; and the nodes in the drawing it moves or repaints
/// by their own tracks, which the check does not measure while it plays.
#[doc(hidden)]
pub struct Keyed<'t, K, E> {
    pub turns: Vec<(usize, &'t Track<E>)>,
    pub keyed: Vec<bool>,
    pub targets: Vec<Option<[Option<&'t Track<E>>; 2]>>,
    pub still: BTreeSet<K>,
}

/// Whether node `key` is drawn inside `svg`, and the nodes between them,
/// its own first.
fn inside<'n, K: Ord + Clone, E: KeyEasing>(rig: &Rig<'n, K, E>, positions: &BTreeMap<&K, usize>, svg: &K, key: &K) -> Option<Vec<&'n K>> {
    let mut path = Vec::new();
    let mut at = positions.get(key).copied();
    while let Some(n) = at {
        let node = &rig.nodes[n];
        if node.key == svg {
            return Some(path);
        }
        path.push(node.key);
        at = node.parent.and_then(|p| positions.get(p).copied());
    }
    None
}

fn keyed<'t, K: Ord + Clone, E: KeyEasing>(rig: &Rig<'_, K, E>, positions: &BTreeMap<&K, usize>, posing: &Posing<K>, timeline: &'t Timeline<'_, K, E>) -> Keyed<'t, K, E> {
    let motion = rig.motion;
    let svg = &posing.svg;
    let rig_bones: Vec<usize> = (0..motion.bones.len()).filter(|&b| &motion.bones[b].target == svg).collect();
    let mut out = Keyed { turns: Vec::new(), keyed: vec![false; motion.bones.len()], targets: vec![Some([None, None]); posing.chains.len()], still: BTreeSet::new() };
    // What the timeline moves, apart from what it only repaints: a target
    // that fades still stands where it is drawn.
    let mut moved: BTreeSet<K> = BTreeSet::new();
    for object in &timeline.objects {
        if object.target == svg {
            for track in &object.tracks {
                let TrackProperty::Bone { bone, rotate } = track.property else {
                    continue;
                };
                let Some(&b) = rig_bones.get(bone) else {
                    continue;
                };
                if rotate {
                    if !out.turns.iter().any(|(seen, _)| *seen == b) {
                        out.turns.push((b, track));
                    }
                } else {
                    out.keyed[b] = true;
                }
            }
            continue;
        }
        if inside(rig, positions, svg, object.target).is_none() {
            continue;
        }
        if object.tracks.iter().any(|t| repaints_its_node(&t.property)) {
            out.still.insert(object.target.clone());
        }
        let moving: Vec<&Track<E>> = object.tracks.iter().filter(|t| moves_its_node(&t.property)).collect();
        if moving.is_empty() {
            continue;
        }
        out.still.insert(object.target.clone());
        moved.insert(object.target.clone());
        for (c, chain) in posing.chains.iter().enumerate() {
            if &chain.target != object.target {
                continue;
            }
            for track in &moving {
                let axis = match track.property {
                    TrackProperty::TranslateX => Some(0),
                    TrackProperty::TranslateY => Some(1),
                    _ => None,
                };
                if let (Some(axis), Some(axes)) = (axis, out.targets[c].as_mut()) {
                    axes[axis] = Some(*track);
                } else {
                    out.targets[c] = None;
                }
            }
        }
    }
    // A target is moved with what it is drawn in.
    for (c, chain) in posing.chains.iter().enumerate() {
        let above = inside(rig, positions, svg, &chain.target).unwrap_or_default();
        if above.iter().skip(1).any(|key| moved.contains(*key)) {
            out.targets[c] = None;
        }
    }
    out
}

/// A track's value `frame` frames into its timeline, as Rive plays it:
/// its first key's before it, its last key's after it, and between two
/// keys the segment's value through the easing of the key it leaves
/// ([`KeyEasing::segment_value`]).
fn value_at<E: KeyEasing>(track: &Track<E>, frame: f64) -> Option<f64> {
    let number = |key: &Key<E>| key.value;
    let keys = &track.keys;
    let first = keys.first()?;
    if frame <= f64::from(first.frame) {
        return number(first);
    }
    for pair in keys.windows(2) {
        let (from, to) = (f64::from(pair[0].frame), f64::from(pair[1].frame));
        if frame < to {
            let time = if to > from { (frame - from) / (to - from) } else { 1.0 };
            return Some(pair[0].easing.segment_value(number(&pair[0])?, number(&pair[1])?, time));
        }
    }
    number(keys.last()?)
}

/// The frames the box check reads a timeline at, within the part of it
/// that plays: its ends, every key of `tracks` within it, and between two
/// keys evenly, one piece for each step (its second number) of each
/// track's whole travel, read over 64 samples of the stretch and the
/// turning points of its easing ([`KeyEasing::turning_points`]), with the samples
/// where each track is lowest and highest. At most [`MOST_SAMPLES`] between
/// two keys. Even pieces bound a track's average change, not each one; the
/// poses between them are bounded by [`between`].
fn sample_frames<K: Ord + Clone, E: KeyEasing>(timeline: &Timeline<'_, K, E>, tracks: &[(&Track<E>, f64)]) -> Vec<f64> {
    let (start, end) = (f64::from(timeline.work_start), f64::from(timeline.work_end));
    let mut edges = vec![start, end];
    edges.extend(tracks.iter().flat_map(|(t, _)| t.keys.iter().map(|k| f64::from(k.frame))).filter(|&f| f > start && f < end));
    edges.sort_by(f64::total_cmp);
    edges.dedup();
    let mut out = Vec::new();
    for stretch in edges.windows(2) {
        let (from, to) = (stretch[0], stretch[1]);
        let mut pieces = 1usize;
        for &(track, step) in tracks {
            let mut frames: Vec<f64> = (0..=SEGMENT_SAMPLES).map(|i| from + (to - from) * f64::from(i) / f64::from(SEGMENT_SAMPLES)).collect();
            // The segment this stretch lies in rings where its easing turns.
            if let Some(pair) = track.keys.windows(2).find(|p| f64::from(p[0].frame) <= from && to <= f64::from(p[1].frame)) {
                let (a, b) = (f64::from(pair[0].frame), f64::from(pair[1].frame));
                frames.extend(pair[0].easing.turning_points().into_iter().map(|t| a + (b - a) * t).filter(|&f| f > from && f < to));
            }
            frames.sort_by(f64::total_cmp);
            let values: Vec<(f64, f64)> = frames.iter().filter_map(|&f| Some((f, value_at(track, f)?))).collect();
            let travel: f64 = values.windows(2).map(|w| (w[1].1 - w[0].1).abs()).sum();
            pieces = pieces.max((travel / step).ceil().min(MOST_SAMPLES as f64) as usize);
            let low = values.iter().min_by(|a, b| a.1.total_cmp(&b.1));
            let high = values.iter().max_by(|a, b| a.1.total_cmp(&b.1));
            out.extend(low.into_iter().chain(high).map(|&(f, _)| f));
        }
        out.extend((0..pieces).map(|k| from + (to - from) * k as f64 / pieces as f64));
    }
    out.push(end);
    out.sort_by(f64::total_cmp);
    out.dedup();
    out
}

/// The narrowest gap, in frames, the box check halves between two of its
/// samples of a timeline ([`between`]). A bone still turning more than
/// [`STEP`] across a gap this narrow is jumping, as the runtime shows a
/// `step-end` key or a limited bone flipping between its limits: both
/// sides are measured, and nothing between them is shown. Any easing a
/// key can carry turns slower than that, so it is halved until it falls
/// under the step: `cubic-bezier(1, 0, 1, 0)`, the steepest, rises by the
/// cube root of the time left, so 180 degrees over a second falls under 5
/// degrees per gap some 20 halvings in.
const NARROWEST_GAP: f64 = 1e-6;

/// The moment `keyed` shows `frame` frames into its timeline.
fn moment_at<K: Ord + Clone, E: KeyEasing>(motion: &Motion<'_, K, E>, keyed: &Keyed<'_, K, E>, frame: f64) -> Moment<K> {
    let mut asked = vec![0.0; motion.bones.len()];
    for &(b, track) in &keyed.turns {
        asked[b] = value_at(track, frame).unwrap_or(0.0);
    }
    let moved = keyed
        .targets
        .iter()
        .map(|axes| axes.map(|[x, y]| {
            let at = |track: Option<&Track<E>>| track.and_then(|t| value_at(t, frame)).unwrap_or(0.0);
            (at(x), at(y))
        }))
        .collect();
    Moment { asked, keyed: keyed.keyed.clone(), moved, still: keyed.still.clone() }
}

/// How far each part of `carried` reaches past each edge of a box `size`
/// across, from (0, 0), with the bones standing as `stance` says: a held
/// part moves with its bone, and each point and handle of a bent path by
/// its tendons' shares. Measured from the exact box of what it paints
/// ([`painted_extremes`]). `None` for a part the pose does not let the
/// check measure: one a bone it does not know moves, or one under a node
/// in `still`.
fn reach_past<K: Ord + Clone, E: KeyEasing>(rig: &Rig<'_, K, E>, carried: &[Carried<'_, K>], size: Point, stance: &Stance, still: &BTreeSet<K>) -> Vec<Option<Edges>> {
    let maps = bone_maps(rig, &stance.iter().map(|t| t.unwrap_or(0.0)).collect::<Vec<_>>());
    carried
        .iter()
        .map(|c| {
            let moved: Vec<Drawn> = match c {
                Carried::Held { drawn, bone, nodes, .. } => {
                    if stance[*bone].is_none() || nodes.iter().any(|n| still.contains(*n)) {
                        return None;
                    }
                    drawn
                        .iter()
                        .map(|d| Drawn { closed: d.closed, vertices: d.vertices.iter().map(|v| v.map(|p| apply(&maps[*bone], p))).collect(), stroke: d.stroke })
                        .collect()
                }
                Carried::Bent { part, skin, drawn, pulls } => {
                    if pulls.iter().any(|&b| stance[b].is_none()) || still.contains(*part) {
                        return None;
                    }
                    let tendons: Vec<Affine> = rig.motion.skins[*skin].bones.iter().map(|&t| maps[t]).collect();
                    drawn
                        .iter()
                        .map(|(d, weights)| {
                            let vertices: Vec<[Point; 3]> = match weights {
                                Some(weights) => d
                                    .vertices
                                    .iter()
                                    .zip(weights.iter())
                                    .map(|(v, w)| {
                                        [
                                            blend(v[0], w.values, w.indices, &tendons),
                                            blend(v[1], w.in_values, w.in_indices, &tendons),
                                            blend(v[2], w.out_values, w.out_indices, &tendons),
                                        ]
                                    })
                                    .collect(),
                                None => d.vertices.clone(),
                            };
                            Drawn { closed: d.closed, vertices, stroke: d.stroke }
                        })
                        .collect()
                }
            };
            let (low, high) = bounds(moved.iter().flat_map(painted_extremes));
            Some([(-low.0).max(0.0), (-low.1).max(0.0), (high.0 - size.0).max(0.0), (high.1 - size.1).max(0.0)])
        })
        .collect()
}

/// Whether the box cuts what reaches `edges` past it: by a point or more.
fn cut_off(edges: &Edges) -> bool {
    edges.iter().any(|&d| d >= MIN_CUT)
}

/// The bones of drawing `svg` that `stance` turns away from `rest`, by
/// half a degree or more, each with its turn from its drawn rest.
fn turned<K: Ord + Clone, E: KeyEasing>(motion: &Motion<'_, K, E>, svg: &K, stance: &Stance, rest: &Stance) -> Vec<(usize, f64)> {
    (0..motion.bones.len())
        .filter(|&b| &motion.bones[b].target == svg)
        .filter_map(|b| {
            let turn = stance[b]?;
            ((turn - rest[b].unwrap_or(0.0)).abs() >= 0.5).then_some((b, turn))
        })
        .collect()
}

/// Every pose the box check measures drawing `svg` at, with when it is
/// seen and the nodes it moves by their own tracks, grouped by where it
/// comes from: the rest pose and each other rest a bone's limits may hold
/// it at, then each timeline that turns a bone of the drawing or moves a
/// target an IK chain follows, sampled over the part of it that plays
/// ([`sample_frames`]) with every bone it keys together, as the Experience
/// plays it. A bone no timeline turns stands at rest, so a box needs no
/// room for a turn the Experience never shows. The rest pose comes first.
fn poses<K: Ord + Clone, E: KeyEasing>(rig: &Rig<'_, K, E>, positions: &BTreeMap<&K, usize>, posing: &Posing<K>) -> Vec<Vec<(Seen, Stance, BTreeSet<K>)>> {
    let motion = rig.motion;
    let rest_stances = stances(rig, posing, &rest_moment(motion, posing));
    let rest = rest_stances[0].clone();
    let at_rest = rest_stances.into_iter().map(|stance| (Seen { played: None, turned: turned(motion, &posing.svg, &stance, &rest) }, stance, BTreeSet::new())).collect();
    let mut out = vec![at_rest];
    for (t, timeline) in motion.timelines.iter().enumerate() {
        let keyed = keyed(rig, positions, posing, timeline);
        let mut tracks: Vec<(&Track<E>, f64)> = keyed.turns.iter().map(|&(_, track)| (track, STEP)).collect();
        tracks.extend(keyed.targets.iter().flatten().flatten().flatten().map(|&track| (track, TARGET_STEP)));
        if tracks.is_empty() {
            continue;
        }
        let sampled: Vec<(f64, Vec<(Choice, Stance)>)> = sample_frames(timeline, &tracks).into_iter().map(|frame| (frame, chosen_stances(rig, posing, &moment_at(motion, &keyed, frame)))).collect();
        // A track's step bounds what it keys, not what a chain solves from
        // it: a target passing close by its chain's joint swings the chain
        // far for a short move. So gaps across which a bone turns more
        // than [`STEP`] are halved too.
        let mut all = Vec::with_capacity(sampled.len());
        let mut budget = MOST_SAMPLES;
        for (at, (frame, found)) in sampled.iter().enumerate() {
            if at > 0 {
                between(rig, posing, &keyed, (sampled[at - 1].0, sampled[at - 1].1.as_slice()), (*frame, found.as_slice()), &mut budget, &mut all);
            }
            all.push((*frame, found.clone()));
        }
        // Where the samples ran out with a gap still turning a bone more
        // than the step, the check has not seen that bone's poses there,
        // as when a track turns a whole turn or more each piece: that bone
        // and the bones below it are not measured while this timeline
        // plays, rather than read at a phase that happens to repeat. A gap
        // halved down to [`NARROWEST_GAP`] is a jump, seen on both sides.
        if budget == 0 {
            let mut unseen = vec![false; motion.bones.len()];
            for pair in all.windows(2) {
                if pair[1].0 - pair[0].0 < NARROWEST_GAP {
                    continue;
                }
                for (bone, unseen) in unseen.iter_mut().enumerate() {
                    *unseen |= unfollowed(&keyed, bone, &pair[0].1, &pair[1].1);
                }
            }
            let below = |b: usize| std::iter::successors(Some(b), |&b| motion.bones[b].parent).any(|a| unseen[a]);
            let hidden: Vec<usize> = (0..motion.bones.len()).filter(|&b| below(b)).collect();
            for (_, found) in &mut all {
                for (_, stance) in found.iter_mut() {
                    for &b in &hidden {
                        stance[b] = None;
                    }
                }
            }
        }
        let mut seen = Vec::new();
        for (frame, found) in all {
            for (_, stance) in found {
                let at = Seen { played: Some((t, frame)), turned: turned(motion, &posing.svg, &stance, &rest) };
                seen.push((at, stance, keyed.still.clone()));
            }
        }
        out.push(seen);
    }
    out
}

/// Whether `bone` turns more than [`STEP`] from stance `a` to stance `b`:
/// by its keyed turn as keyed, a whole turn counted as one, or, for a turn
/// the check solves, the shorter way, as an angle read off a chain jumps
/// by a whole turn where it crosses the half turn.
fn swings<K: Ord + Clone, E: KeyEasing>(keyed: &Keyed<'_, K, E>, bone: usize, a: &Stance, b: &Stance) -> bool {
    let (Some(Some(a)), Some(Some(b))) = (a.get(bone), b.get(bone)) else {
        return false;
    };
    let by_keys = keyed.turns.iter().any(|&(turned, _)| turned == bone);
    let turn = if by_keys { a - b } else { (a - b + 180.0).rem_euclid(360.0) - 180.0 };
    turn.abs() > STEP
}

/// Whether `bone` leaves a stance unfollowed from one moment's stances,
/// `a`, to the next's, `b`. A moment shows more than one stance where a
/// limited bone may stand at either limit, and a bone below it then
/// stands apart in each, so each stance is followed by its own choice of
/// limits: `bone` turns more than [`STEP`] from it to the same choice
/// ([`swings`]), or it is a choice of `bone`'s limits that one moment
/// shows and the other does not, which appears or goes between them.
#[doc(hidden)]
pub fn unfollowed<K: Ord + Clone, E: KeyEasing>(keyed: &Keyed<'_, K, E>, bone: usize, a: &[(Choice, Stance)], b: &[(Choice, Stance)]) -> bool {
    let lost = |from: &[(Choice, Stance)], to: &[(Choice, Stance)]| {
        from.iter().any(|(choice, s)| match to.iter().find(|(other, _)| other == choice) {
            Some((_, t)) => swings(keyed, bone, s, t),
            None => choice.is_some_and(|(held, _)| held == bone),
        })
    };
    lost(a, b) || lost(b, a)
}

/// The moments between two of the box check's samples of a timeline,
/// each with the stances it shows: the gap halved while some bone the
/// check poses turns more than [`STEP`] across it in any of the stances
/// ([`unfollowed`]), down to gaps [`NARROWEST_GAP`] wide and at most
/// `budget` moments in all, in order, the ends left out.
fn between<K: Ord + Clone, E: KeyEasing>(rig: &Rig<'_, K, E>, posing: &Posing<K>, keyed: &Keyed<'_, K, E>, from: (f64, &[(Choice, Stance)]), to: (f64, &[(Choice, Stance)]), budget: &mut usize, out: &mut Vec<(f64, Vec<(Choice, Stance)>)>) {
    let bones = rig.motion.bones.len();
    let swinging = (0..bones).any(|bone| unfollowed(keyed, bone, from.1, to.1));
    if !swinging || to.0 - from.0 < NARROWEST_GAP || *budget == 0 {
        return;
    }
    *budget -= 1;
    let frame = (from.0 + to.0) / 2.0;
    let found = chosen_stances(rig, posing, &moment_at(rig.motion, keyed, frame));
    if found.is_empty() {
        return;
    }
    between(rig, posing, keyed, from, (frame, found.as_slice()), budget, out);
    out.push((frame, found.clone()));
    between(rig, posing, keyed, (frame, found.as_slice()), to, budget, out);
}

/// Where drawing `svg`'s box cuts off a part its bones carry, at any pose
/// the check measures ([`poses`]): at rest alone when the rest pose
/// already cuts one, else the first such pose of each timeline, and the
/// first other rest that does. Also how far past each edge any part
/// reaches at any of those poses, the room the drawing needs.
fn cuts<K: Ord + Clone, E: KeyEasing>(rig: &Rig<'_, K, E>, positions: &BTreeMap<&K, usize>, svg: &K) -> Option<Finding<K>> {
    let (size, carried) = carried(rig, positions, svg)?;
    let posing = posing(rig, positions, svg);
    let mut room: Edges = [0.0; 4];
    let mut first: Vec<Seen> = Vec::new();
    let mut parts: Vec<K> = Vec::new();
    let mut farthest: Option<(K, Edges, Seen)> = None;
    let most = |edges: &Edges| edges.iter().fold(0.0, |m: f64, &d| m.max(d));
    let mut rest_cuts = false;
    for (source, group) in poses(rig, positions, &posing).into_iter().enumerate() {
        let mut found = false;
        for (index, (seen, stance, still)) in group.into_iter().enumerate() {
            let mut cut_here = false;
            for (c, edges) in carried.iter().zip(reach_past(rig, &carried, size, &stance, &still)) {
                let Some(edges) = edges else {
                    continue;
                };
                for (r, &d) in room.iter_mut().zip(&edges) {
                    if d >= MIN_CUT {
                        *r = r.max(d);
                    }
                }
                if !cut_off(&edges) {
                    continue;
                }
                cut_here = true;
                if !parts.contains(c.part()) {
                    parts.push(c.part().clone());
                }
                if farthest.as_ref().is_none_or(|(_, far, _)| most(&edges) > most(far)) {
                    farthest = Some((c.part().clone(), edges, seen.clone()));
                }
            }
            // At rest a cut stands alone: every pose starts from it.
            if cut_here && source == 0 && index == 0 {
                rest_cuts = true;
                first.push(seen.clone());
            }
            if cut_here && !found && !rest_cuts {
                first.push(seen);
            }
            found |= cut_here;
        }
    }
    let farthest = farthest?;
    Some(Finding::Cut { svg: svg.clone(), first, parts, farthest, room })
}
/// The pose the box check measures drawing `svg` at when timeline
/// `timeline`, by its place, has played `frame` of its frames, before any
/// other limit a bone may show there: each bone's turn from its drawn rest
/// in degrees, by its place in the list of bones, `None` for a bone the
/// check does not know, with every bone the timeline keys together and
/// each IK chain solved for where its target stands. A bone of another
/// drawing is 0. None when there is no such drawing or timeline.
pub fn posed_at<K: Ord + Clone, E: KeyEasing>(rig: &Rig<'_, K, E>, svg: &K, timeline: usize, frame: f64) -> Option<Stance> {
    let positions: BTreeMap<&K, usize> = rig.nodes.iter().enumerate().map(|(i, n)| (n.key, i)).collect();
    positions.get(svg)?;
    let posing = posing(rig, &positions, svg);
    let timeline = rig.motion.timelines.get(timeline)?;
    let keyed = keyed(rig, &positions, &posing, timeline);
    let moment = moment_at(rig.motion, &keyed, frame);
    stances(rig, &posing, &moment).into_iter().next()
}

/// The parts a pose carries past their drawing's box, each once: `pose`
/// is a bone by its place in the list of bones and the turn the pose asks
/// of it in degrees, or `None` for every bone at rest. Every bone shows
/// the turn its rotation limits leave it ([`shown_turns`]), at rest too,
/// each IK chain reaches for its target where it is drawn ([`reach_for`]),
/// and a part is named if it is cut at either limit where a bone may show
/// either, one bone at a time ([`stances`]); a drawing whose posed bone
/// the check does not know is left out. Every rigged drawing is read,
/// those the bone isn't in at rest. A part is cut when what it paints
/// reaches a point or more past an edge, as the rig findings judge it.
pub fn cut_at<K: Ord + Clone, E: KeyEasing>(rig: &Rig<'_, K, E>, pose: Option<(usize, f64)>) -> Vec<K> {
    let motion = rig.motion;
    let positions: BTreeMap<&K, usize> = rig.nodes.iter().enumerate().map(|(i, n)| (n.key, i)).collect();
    let mut drawings: Vec<&K> = Vec::new();
    for bone in motion.bones {
        if !drawings.contains(&&bone.target) {
            drawings.push(&bone.target);
        }
    }
    let mut out: Vec<K> = Vec::new();
    for svg in drawings {
        let Some((size, carried)) = carried(rig, &positions, svg) else {
            continue;
        };
        let posing = posing(rig, &positions, svg);
        let mut moment = rest_moment(motion, &posing);
        let posed = pose.filter(|&(b, _)| motion.bones.get(b).is_some_and(|bone| &bone.target == svg));
        if let Some((b, degrees)) = posed {
            moment.asked[b] = degrees;
        }
        let stances = stances(rig, &posing, &moment);
        // A turn the check does not know is not marked.
        if posed.is_some_and(|(b, _)| stances[0][b].is_none()) {
            continue;
        }
        for stance in &stances {
            for (c, edges) in carried.iter().zip(reach_past(rig, &carried, size, stance, &BTreeSet::new())) {
                if edges.is_some_and(|e| cut_off(&e)) && !out.contains(c.part()) {
                    out.push(c.part().clone());
                }
            }
        }
    }
    out
}

/// The box round `points`: its lowest and highest corners.
fn bounds(points: impl Iterator<Item = Point>) -> (Point, Point) {
    points.fold(
        ((f64::INFINITY, f64::INFINITY), (f64::NEG_INFINITY, f64::NEG_INFINITY)),
        |(l, h), p| ((l.0.min(p.0), l.1.min(p.1)), (h.0.max(p.0), h.1.max(p.1))),
    )
}

/// The box round any run of a list of points, each found at once: for
/// each power of two, the box round each run that long.
struct Spans {
    levels: Vec<Vec<(Point, Point)>>,
}

impl Spans {
    fn new(points: impl Iterator<Item = Point>) -> Self {
        let mut levels: Vec<Vec<(Point, Point)>> = vec![points.map(|p| (p, p)).collect()];
        let mut width = 1;
        while width * 2 <= levels[0].len() {
            let below = levels.last().expect("a level");
            let level = (0..=levels[0].len() - width * 2).map(|n| join(below[n], below[n + width])).collect();
            levels.push(level);
            width *= 2;
        }
        Self { levels }
    }

    /// The box round the points of `run`, none for an empty run.
    fn of(&self, run: Range<usize>) -> Option<(Point, Point)> {
        let length = run.end.checked_sub(run.start).filter(|&n| n > 0)?;
        let level = length.ilog2() as usize;
        let level_boxes = &self.levels[level];
        Some(join(level_boxes[run.start], level_boxes[run.end - (1 << level)]))
    }
}

/// The box round two boxes.
fn join(a: (Point, Point), b: (Point, Point)) -> (Point, Point) {
    ((a.0.0.min(b.0.0), a.0.1.min(b.0.1)), (a.1.0.max(b.1.0), a.1.1.max(b.1.1)))
}

/// Where two touching pieces meet: where their lines cross, or, along one
/// line, the end of the first that lies on the second.
fn crossing(a: Segment, b: Segment) -> Point {
    let r = (a.1.0 - a.0.0, a.1.1 - a.0.1);
    let q = (b.1.0 - b.0.0, b.1.1 - b.0.1);
    let denominator = skin::cross(r, q);
    if denominator.abs() < 1e-12 {
        return if point_distance(a.0, b) <= point_distance(a.1, b) { a.0 } else { a.1 };
    }
    let t = skin::cross((b.0.0 - a.0.0, b.0.1 - a.0.1), q) / denominator;
    (a.0.0 + t * r.0, a.0.1 + t * r.1)
}
