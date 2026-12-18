//! The rig arithmetic both compilers share (file format decisions 136 to
//! 139): a drawing's bones, the paths that bend across them and the bone
//! constraints, as a typed model either compiler fills from what its author
//! wrote, and what is worked out from it when compiling.
//!
//! - [`skin`] weighs a bent path's points and handles.
//! - [`pose`] works out each bone's rest pose, the chain of bones each held
//!   part and each bent path carries, and the bind matrices and holders a
//!   mount gives them.
//! - [`findings`] says what is wrong with a rig: a part far from its bone,
//!   a still part over a moving one, an idle bone, a fold, a pose the
//!   drawing's box cuts off.
//!
//! Every model type names the parts of a drawing by `K`, the compiler's own
//! key for an element. Points are in the drawing's viewBox numbers, as its
//! paths are written.

pub mod findings;
pub mod pose;
pub mod skin;

/// A point in a drawing.
pub type Point = (f64, f64);

/// One bone of a drawing's rig. A bone that writes `from` is Rive's
/// `RootBone` and stands there; one that doesn't is a `Bone` and starts at
/// its parent's tip.
#[derive(Debug, Clone, PartialEq)]
pub struct Bone<K> {
    pub name: String,
    /// The drawing it belongs to.
    pub target: K,
    /// The bone it hangs from, by position in the list of bones.
    pub parent: Option<usize>,
    /// Where it starts, when it stands on its own.
    pub from: Option<Point>,
    pub to: Point,
    /// The parts that follow it, each directly inside its drawing.
    pub holds: Vec<K>,
}

/// Where bone `index` starts: its own `from`, or its parent's tip.
pub fn bone_start<K>(bones: &[Bone<K>], index: usize) -> Point {
    let bone = &bones[index];
    match (bone.from, bone.parent) {
        (Some(from), _) => from,
        (None, Some(parent)) => bones[parent].to,
        (None, None) => bone.to,
    }
}

/// A path of a drawing that bends across some of its bones, Rive's `Skin`
/// on each of its contours.
#[derive(Debug, Clone, PartialEq)]
pub struct Skin<K> {
    /// The path, directly inside its drawing.
    pub target: K,
    /// The bones it bends with, by position in the list of bones, in the
    /// order the author names them: Rive's tendon order.
    pub bones: Vec<usize>,
    /// Each point's weights as the author states them, in the order the
    /// path's `d` writes its points: each bone by its place in
    /// [`Self::bones`], with its pull. `None` is a point the compiler
    /// weighs. Empty when none are stated.
    pub weights: Vec<Option<Vec<(usize, f64)>>>,
    /// Where each point the path draws comes from in what its `d` writes:
    /// for each contour, each point's place in that order.
    pub order: Vec<Vec<usize>>,
    /// How many points the path's `d` writes, those it doesn't draw
    /// included: how many entries `weights` takes.
    pub written: usize,
}

/// One bone constraint, Rive's constraint of the same kind on its bone.
/// Numbers are as the author writes them: degrees, the drawing's viewBox
/// numbers, shares.
#[derive(Debug, Clone, PartialEq)]
pub struct Constraint<K> {
    /// The bone it moves, by position in the list of bones: for IK, the
    /// tip of the chain it bends.
    pub bone: usize,
    pub kind: ConstraintKind,
    /// The shape drawn in a drawing it follows, whose point is the middle
    /// of its box. `None` only for a rotation, translation or scale that
    /// holds its bone within limits.
    pub target: Option<K>,
    /// How much of its effect shows, 0 to 1: Rive's `strength`.
    pub strength: f64,
    /// Whether it reads its target and writes its bone in the bone's
    /// parent's frame rather than the drawing's: Rive's source and
    /// destination space.
    pub local: bool,
}

/// What a [`Constraint`] does, with the numbers the author writes.
#[derive(Debug, Clone, PartialEq)]
pub enum ConstraintKind {
    /// IK: bends `bones` bones, the tip and those above it, so the tip
    /// reaches the target.
    Ik { bones: usize, invert: bool },
    /// Distance: keeps the bone's start within `distance` of the target.
    Distance { distance: f64, mode: DistanceMode },
    /// Rotation: copies a share of the target's turn (`None` copies none)
    /// and holds the turn within `min` and `max` degrees of its rest.
    Rotation { copy: Option<f64>, offset: bool, min: Option<f64>, max: Option<f64> },
    /// Translation: per axis, x then y, as rotation does; limits are
    /// viewBox numbers from rest.
    Translation { copy: [Option<f64>; 2], offset: bool, min: [Option<f64>; 2], max: [Option<f64>; 2] },
    /// Scale: per axis, as translation; limits are factors of the bone's
    /// size.
    Scale { copy: [Option<f64>; 2], offset: bool, min: [Option<f64>; 2], max: [Option<f64>; 2] },
    /// Transform: moves the bone onto the middle of the target's box,
    /// turned and sized as the target is.
    Transform,
    /// Follow path: stands the bone `distance` of the way along the
    /// target's path, turned with it when `orient`.
    FollowPath { distance: f64, orient: bool, offset: bool },
}

/// Where a distance constraint keeps its bone: Rive's distance modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DistanceMode {
    Closer,
    Further,
    Exact,
}

impl<K> Constraint<K> {
    /// The bones it turns or moves itself: an IK chain from its top down
    /// to its tip, or the one bone. The bones under them follow.
    pub fn moves(&self, rig: &[Bone<K>]) -> Vec<usize> {
        let count = match self.kind {
            ConstraintKind::Ik { bones, .. } => bones,
            _ => 1,
        };
        let mut chain: Vec<usize> =
            std::iter::successors(Some(self.bone), |&b| rig[b].parent).take(count).collect();
        chain.reverse();
        chain
    }
}
