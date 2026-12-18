//! Where a rig's bones rest and what each part carries (file format
//! decisions 136, 137 and 139): each bone's rest pose in its parent's
//! frame, the chain of bones a held part or a bent path carries its own
//! copy of, and, for a mount, the bind matrix of each tendon and the holder
//! a held part's paint hangs from.
//!
//! A part follows a bone by being under it, and the order of a drawing's
//! parts decides what is painted over what, so each held part and each bent
//! path carries its own copy of the bones from the rig's root down to those
//! it follows. Every copy rests and moves as the drawing's.

use super::{bone_start, Bone, Constraint, ConstraintKind, Point, Skin};
use crate::portable_math::PortableMath;
use crate::SceneRigLink;
use std::collections::{BTreeMap, BTreeSet};

/// The bones of one drawing, in the order the rig lists them: each by its
/// position in the list of every drawing's bones, and its place in this
/// drawing's rig.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DrawingBones {
    /// Each bone's position in the whole list, in rig order.
    pub bones: Vec<usize>,
    /// Each bone's place in this rig, by its position in the whole list.
    pub at: BTreeMap<usize, usize>,
}

/// The bones of `bones` that belong to `drawing`.
pub fn drawing_bones<K: PartialEq>(bones: &[Bone<K>], drawing: &K) -> DrawingBones {
    let rig: Vec<usize> = (0..bones.len()).filter(|&i| &bones[i].target == drawing).collect();
    let at = rig.iter().enumerate().map(|(p, &i)| (i, p)).collect();
    DrawingBones { bones: rig, at }
}

/// One bone's rest pose as Rive's bone holds it, in its parent bone's
/// frame (the drawing's, for a bone at the top): where it starts, its turn
/// in radians, the short way round, and its length, in the drawing's
/// points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RestPose {
    pub x: f64,
    pub y: f64,
    pub rotation: f64,
    pub length: f64,
}

/// Each bone of `rig`'s rest pose, by its place in the rig. `points` takes
/// a point in the drawing's viewBox numbers to the drawing's points. The
/// rig lists a bone after the bone it hangs from.
pub fn rest_poses<K>(bones: &[Bone<K>], rig: &DrawingBones, points: impl Fn(Point) -> Point) -> Vec<RestPose> {
    // Each bone's rest pose: its start and its turn in the drawing, then
    // the same in its parent bone's frame.
    let mut world: Vec<(Point, f64)> = Vec::new();
    let mut local: Vec<RestPose> = Vec::new();
    for &i in &rig.bones {
        let bone = &bones[i];
        let start = points(bone_start(bones, i));
        let tip = points(bone.to);
        let (dx, dy) = (tip.0 - start.0, tip.1 - start.1);
        let turn = dy.atan2(dx);
        let length = dx.hypot(dy);
        let up = bone.parent.map(|p| rig.at[&p]);
        let (x, y, rotation) = match up {
            None => (start.0, start.1, turn),
            Some(up) => {
                let ((ux, uy), up_turn) = world[up];
                let (sin, cos) = (-up_turn).sin_cos();
                let (rx, ry) = (start.0 - ux, start.1 - uy);
                let rotation = turn - up_turn;
                (cos * rx - sin * ry, sin * rx + cos * ry, rotation)
            }
        };
        // A turn reads the short way round.
        let rotation =
            (rotation + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
        world.push((start, turn));
        local.push(RestPose { x, y, rotation, length });
    }
    local
}

/// The bones from the rig's root down to the bone at place `p`, by place,
/// the root first: the chain a part that bone holds carries.
pub fn chain<K>(bones: &[Bone<K>], rig: &DrawingBones, p: usize) -> Vec<usize> {
    let mut chain: Vec<usize> =
        std::iter::successors(Some(p), |&q| bones[rig.bones[q]].parent.map(|up| rig.at[&up])).collect();
    chain.reverse();
    chain
}

/// The constraints on `rig`'s bones, each with its bone's place in the rig.
pub fn rig_constraints<'c, K>(constraints: &'c [Constraint<K>], rig: &DrawingBones) -> Vec<(&'c Constraint<K>, usize)> {
    constraints.iter().filter_map(|c| Some((c, *rig.at.get(&c.bone)?))).collect()
}

/// Grows `have`, bones by place in `rig`, to the bones a copy holding them
/// needs: with any bone an IK chain bends, the chain's tip and every bone
/// above it. `constraints` are the rig's ([`rig_constraints`]).
pub fn close_over_ik<K>(
    bones: &[Bone<K>],
    rig: &DrawingBones,
    constraints: &[(&Constraint<K>, usize)],
    have: &mut BTreeSet<usize>,
) {
    loop {
        let mut grew = false;
        for &(c, tip) in constraints {
            if !matches!(c.kind, ConstraintKind::Ik { .. }) || have.contains(&tip) {
                continue;
            }
            if c.moves(bones).iter().any(|b| have.contains(&rig.at[b])) {
                for b in std::iter::successors(Some(c.bone), |&b| bones[b].parent) {
                    grew |= have.insert(rig.at[&b]);
                }
            }
        }
        if !grew {
            break;
        }
    }
}

/// The bones, by place in `rig`, a bent path carries its own copy of:
/// every bone from the root down to each it bends with, and what an IK
/// chain needs ([`close_over_ik`]).
pub fn skin_carries<K>(
    bones: &[Bone<K>],
    rig: &DrawingBones,
    constraints: &[(&Constraint<K>, usize)],
    skin: &Skin<K>,
) -> BTreeSet<usize> {
    let mut carried: BTreeSet<usize> = skin
        .bones
        .iter()
        .flat_map(|&i| std::iter::successors(Some(i), |&b| bones[b].parent))
        .map(|i| rig.at[&i])
        .collect();
    close_over_ik(bones, rig, constraints, &mut carried);
    carried
}

/// A 2D affine transform as Rive's `Mat2D` holds it: the x axis, the y
/// axis, then the translation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Affine(pub [f32; 6]);

impl Affine {
    pub const IDENTITY: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    /// A node's local transform: a move to `(x, y)`, a turn, then a
    /// stretch, as Rive composes them.
    pub fn node(x: f32, y: f32, rotation: f32, scale_x: f32, scale_y: f32) -> Self {
        let (sin, cos) = rotation.portable_sin_cos();
        Self([cos * scale_x, sin * scale_x, -sin * scale_y, cos * scale_y, x, y])
    }

    /// `self * inner`: `inner` applied first.
    pub fn then(self, inner: Self) -> Self {
        let [a, b, c, d, e, f] = self.0;
        let [ia, ib, ic, id, ie, iff] = inner.0;
        Self([
            a * ia + c * ib,
            b * ia + d * ib,
            a * ic + c * id,
            b * ic + d * id,
            a * ie + c * iff + e,
            b * ie + d * iff + f,
        ])
    }
}

/// Each bone of a bent shape's copy at rest in the shape's points, in the
/// order `links` lists them: the bone it hangs from among those listed
/// before it, `None` for a root of the copy, and its rest pose, which is
/// Rive's bind matrix for a tendon on it. The copy stands in a frame at
/// `frame` in the shape. A link lists a bone after the bone it hangs from.
pub fn bind_poses(links: &[SceneRigLink], frame: (f32, f32)) -> Vec<(Option<usize>, Affine)> {
    let mut rest: BTreeMap<usize, Affine> = BTreeMap::new();
    let mut out = Vec::with_capacity(links.len());
    for link in links {
        let up = link.parent.filter(|up| rest.contains_key(up));
        let outer = up.map_or(Affine::node(frame.0, frame.1, 0.0, 1.0, 1.0), |up| rest[&up]);
        let pose = outer.then(Affine::node(link.x, link.y, link.rotation, 1.0, 1.0));
        rest.insert(link.index, pose);
        out.push((up, pose));
    }
    out
}

/// What a held part's paint hangs from under the last bone of `chain`:
/// the inverse of that bone's rest pose, as a node's place and turn in the
/// bone's frame, so the part rests where it is drawn. The bones stand in a
/// frame at `frame` in the part. `None` for an empty chain.
pub fn holder(chain: &[SceneRigLink], frame: (f32, f32)) -> Option<(f32, f32, f32)> {
    if chain.is_empty() {
        return None;
    }
    // The followed bone's rest pose in the drawing, chained from the root:
    // where it starts and which way it points. Each link's `x`, `y` are in
    // its parent bone's frame.
    let (mut x, mut y, mut turn) = (0.0f32, 0.0f32, 0.0f32);
    for link in chain {
        let (sin, cos) = turn.portable_sin_cos();
        x += cos * link.x - sin * link.y;
        y += sin * link.x + cos * link.y;
        turn += link.rotation;
    }
    // Undo the frame's offset and the bone's rest pose:
    // T(-frame) * T(start) * R(turn) * H = I.
    let (sin, cos) = (-turn).portable_sin_cos();
    let (dx, dy) = (-frame.0 - x, -frame.1 - y);
    Some((cos * dx - sin * dy, sin * dx + cos * dy, -turn))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bone(target: &str, parent: Option<usize>, from: Option<Point>, to: Point) -> Bone<String> {
        Bone { name: String::new(), target: target.to_owned(), parent, from, to, holds: Vec::new() }
    }

    fn link(index: usize, parent: Option<usize>, x: f32, y: f32, rotation: f32) -> SceneRigLink {
        SceneRigLink { index, parent, name: String::new(), root: parent.is_none(), x, y, rotation, length: 1.0 }
    }

    /// Worked by hand: a root along x from (10, 0) to (20, 0), and a bone
    /// from its tip up to (20, 10), which rests a quarter turn from it at
    /// the parent's length along the parent; a drawing twice as big puts
    /// everything twice as far.
    #[test]
    fn a_bone_rests_in_its_parents_frame() {
        let bones = vec![bone("a", None, Some((10.0, 0.0)), (20.0, 0.0)), bone("a", Some(0), None, (20.0, 10.0))];
        let rig = drawing_bones(&bones, &"a".to_owned());
        let poses = rest_poses(&bones, &rig, |(x, y)| (x * 2.0, y * 2.0));
        assert_eq!(poses[0], RestPose { x: 20.0, y: 0.0, rotation: 0.0, length: 20.0 });
        assert!((poses[1].x - 20.0).abs() < 1e-12 && poses[1].y.abs() < 1e-12, "{poses:?}");
        assert!((poses[1].rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-12, "{poses:?}");
        assert_eq!(poses[1].length, 20.0);
    }

    /// A turn of three quarters reads as a quarter the other way: a bone
    /// pointing up from the tip of one pointing left is three quarters
    /// back from it, and rests a quarter on.
    #[test]
    fn a_turn_reads_the_short_way_round() {
        let bones = vec![bone("a", None, Some((10.0, 0.0)), (0.0, 0.0)), bone("a", Some(0), None, (0.0, -10.0))];
        let rig = drawing_bones(&bones, &"a".to_owned());
        let poses = rest_poses(&bones, &rig, |p| p);
        assert!((poses[1].rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-12, "{poses:?}");
    }

    /// Only the drawing's own bones are its rig, each by its place in it,
    /// and a held part's chain runs from the root down to its bone.
    #[test]
    fn a_chain_runs_from_the_root_of_the_drawings_own_rig() {
        let bones = vec![
            bone("other", None, Some((0.0, 0.0)), (1.0, 0.0)),
            bone("a", None, Some((0.0, 0.0)), (1.0, 0.0)),
            bone("a", Some(1), None, (2.0, 0.0)),
            bone("a", Some(2), None, (3.0, 0.0)),
        ];
        let rig = drawing_bones(&bones, &"a".to_owned());
        assert_eq!(rig.bones, [1, 2, 3]);
        assert_eq!(chain(&bones, &rig, 2), [0, 1, 2]);
        assert_eq!(chain(&bones, &rig, 0), [0]);
    }

    /// A copy holding the top of a two-bone IK chain also needs its tip;
    /// one holding neither needs nothing more.
    #[test]
    fn a_copy_holding_an_ik_chain_needs_its_tip() {
        let bones = vec![
            bone("a", None, Some((0.0, 0.0)), (1.0, 0.0)),
            bone("a", Some(0), None, (2.0, 0.0)),
            bone("a", Some(1), None, (3.0, 0.0)),
            bone("a", None, Some((5.0, 0.0)), (6.0, 0.0)),
        ];
        let ik = Constraint {
            bone: 2,
            kind: ConstraintKind::Ik { bones: 2, invert: false },
            target: Some("t".to_owned()),
            strength: 1.0,
            local: false,
        };
        let constraints = [ik];
        let rig = drawing_bones(&bones, &"a".to_owned());
        let on_rig = rig_constraints(&constraints, &rig);
        let mut have: BTreeSet<usize> = [0, 1].into();
        close_over_ik(&bones, &rig, &on_rig, &mut have);
        assert_eq!(have, [0, 1, 2].into());
        let mut apart: BTreeSet<usize> = [3].into();
        close_over_ik(&bones, &rig, &on_rig, &mut apart);
        assert_eq!(apart, [3].into());
        let skin = Skin { target: "p".to_owned(), bones: vec![1], weights: Vec::new(), order: Vec::new(), written: 0 };
        assert_eq!(skin_carries(&bones, &rig, &on_rig, &skin), [0, 1, 2].into());
    }

    /// Worked by hand: a root at (2, 0) in a frame at (1, 1), and a bone a
    /// quarter turn from it at (3, 0) in its frame, rest at (3, 1) and at
    /// (6, 1) pointing down, the matrix of each a move then a turn.
    #[test]
    fn a_tendons_bind_matrix_is_its_bones_rest_in_the_shape() {
        let quarter = std::f32::consts::FRAC_PI_2;
        let poses = bind_poses(&[link(0, None, 2.0, 0.0, 0.0), link(1, Some(0), 3.0, 0.0, quarter)], (1.0, 1.0));
        assert_eq!(poses[0], (None, Affine([1.0, 0.0, -0.0, 1.0, 3.0, 1.0])));
        let (up, Affine([xx, xy, yx, yy, tx, ty])) = poses[1];
        assert_eq!(up, Some(0));
        for (got, want) in [(xx, 0.0), (xy, 1.0), (yx, -1.0), (yy, 0.0), (tx, 6.0), (ty, 1.0)] {
            assert!((got - want).abs() < 1e-6, "{:?}", poses[1]);
        }
        // A parent not listed before is no parent: the link is a root.
        assert_eq!(bind_poses(&[link(1, Some(0), 3.0, 0.0, 0.0)], (0.0, 0.0))[0].0, None);
    }

    /// The holder undoes the bone's rest pose: a bone at (4, 0) turned a
    /// quarter, in a frame at (-1, 0), holds its paint at (0, 3) turned a
    /// quarter back.
    #[test]
    fn a_holder_undoes_its_bones_rest_pose() {
        let quarter = std::f32::consts::FRAC_PI_2;
        assert_eq!(holder(&[], (0.0, 0.0)), None);
        let (x, y, rotation) = holder(&[link(0, None, 4.0, 0.0, quarter)], (-1.0, 0.0)).unwrap();
        assert!(x.abs() < 1e-6 && (y - 3.0).abs() < 1e-6 && (rotation + quarter).abs() < 1e-6, "{x} {y} {rotation}");
    }
}
