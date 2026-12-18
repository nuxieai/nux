//! Laying a mesh over a component copy or a picture (file format decision
//! 140), and the weights that bind a point to bones, which the bent paths
//! of decision 137 share: each point pulls on the bones by the inverse
//! fourth power of its distance to each, packed as Rive packs a weight.

use crate::{SceneRig, SceneRigMesh};

pub type Point = (f64, f64);

/// A bone at rest, from its start to its tip.
pub type Segment = (Point, Point);

/// The most bones one point pulls on, as Rive's weights hold them.
const MOST: usize = 4;

/// The most points a mesh lays: Rive's triangles name them in 16 bits.
pub const MOST_MESH_POINTS: usize = 1 << 16;

/// The point of a segment nearest `p`.
pub fn nearest(p: Point, (a, b): Segment) -> Point {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = dx * dx + dy * dy;
    if length == 0.0 {
        return a;
    }
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / length).clamp(0.0, 1.0);
    (a.0 + t * dx, a.1 + t * dy)
}

/// How strongly a point follows each bone, given its distance to each: the
/// inverse fourth power of the distance, summing to one. A point on a bone
/// follows it, and any other bone it touches too.
pub fn inverse_fourth(distances: &[f64]) -> Vec<f64> {
    let closest = distances.iter().copied().fold(f64::INFINITY, f64::min);
    let pulls: Vec<f64> = distances
        .iter()
        .map(|&distance| {
            if closest <= 1e-9 {
                if distance <= 1e-9 { 1.0 } else { 0.0 }
            } else {
                (closest / distance).powi(4)
            }
        })
        .collect();
    let total: f64 = pulls.iter().sum();
    pulls.into_iter().map(|pull| pull / total).collect()
}

/// A point's pulls as Rive packs them: its four strongest, a byte each out
/// of 255 that add up to exactly 255, each with its tendon counted from 1.
/// What rounding leaves goes to the largest remainders, the earlier bone
/// first on a tie, so the same pulls always pack the same.
pub fn pack(pulls: &[(usize, f64)]) -> (u32, u32) {
    let mut kept: Vec<(usize, f64)> =
        pulls.iter().copied().filter(|&(_, pull)| pull > 0.0).collect();
    kept.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    kept.truncate(MOST);
    let total: f64 = kept.iter().map(|(_, pull)| pull).sum();
    if kept.is_empty() || total <= 0.0 {
        // Nothing to follow: the first bone, as Rive's default weight.
        return (255, 1);
    }
    let shares: Vec<f64> = kept.iter().map(|(_, pull)| pull / total * 255.0).collect();
    let mut bytes: Vec<u32> = shares.iter().map(|share| share.floor() as u32).collect();
    let left = 255 - bytes.iter().sum::<u32>();
    let mut by_remainder: Vec<usize> = (0..kept.len()).collect();
    by_remainder.sort_by(|&a, &b| {
        let (ra, rb) = (shares[a] - shares[a].floor(), shares[b] - shares[b].floor());
        rb.total_cmp(&ra).then(kept[a].0.cmp(&kept[b].0))
    });
    for &at in by_remainder.iter().take(left as usize) {
        bytes[at] += 1;
    }
    let (mut values, mut indices) = (0u32, 0u32);
    for (slot, (&(tendon, _), &byte)) in kept.iter().zip(&bytes).enumerate() {
        if byte == 0 {
            continue;
        }
        values |= byte << (8 * slot);
        indices |= (tendon as u32 + 1) << (8 * slot);
    }
    (values, indices)
}

/// Each bone of a rig at rest, from its start to its tip, in the host's
/// points. A bone's `x`, `y` are in its parent bone's frame: a root bone's
/// own place, or its parent's tip, which they repeat.
pub fn rest_segments(rig: &SceneRig) -> Vec<Segment> {
    let mut frames: Vec<(Point, f64)> = Vec::with_capacity(rig.bones.len());
    let mut segments = Vec::with_capacity(rig.bones.len());
    for bone in &rig.bones {
        let (lx, ly) = (f64::from(bone.x), f64::from(bone.y));
        let (start, turn) = match bone.parent.and_then(|p| frames.get(p).copied()) {
            None => ((lx, ly), f64::from(bone.rotation)),
            Some(((ox, oy), angle)) => {
                let (sin, cos) = angle.sin_cos();
                ((ox + cos * lx - sin * ly, oy + sin * lx + cos * ly), angle + f64::from(bone.rotation))
            }
        };
        let length = f64::from(bone.length);
        let tip = (start.0 + turn.cos() * length, start.1 + turn.sin() * length);
        frames.push((start, turn));
        segments.push((start, tip));
    }
    segments
}

/// One laid point: where it stands in the host's points from its top-left
/// corner, the spot of the host it shows, and its packed weight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LaidVertex {
    pub x: f32,
    pub y: f32,
    pub u: f32,
    pub v: f32,
    pub values: u32,
    pub indices: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LaidMesh {
    pub vertices: Vec<LaidVertex>,
    pub triangles: Vec<[u16; 3]>,
}

impl SceneRigMesh {
    /// The mesh laid over a host `width` by `height` points, with each
    /// point's weight: as stated, or worked out from the bones it bends
    /// with. `None` when the host has no size, a tendon names no bone, or
    /// the points and triangles make no mesh.
    pub fn lay(&self, rig: &SceneRig, width: f32, height: f32) -> Option<LaidMesh> {
        if !(width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0) {
            return None;
        }
        let rest = rest_segments(rig);
        let bones: Vec<Segment> = self
            .tendons
            .iter()
            .map(|&i| rest.get(i).copied())
            .collect::<Option<_>>()?;
        if bones.is_empty() {
            return None;
        }
        let (points, triangles) = match self.grid {
            Some([cols, rows]) => grid(cols, rows, width, height)?,
            None => (
                self.points.iter().map(|&[x, y]| (f64::from(x), f64::from(y))).collect(),
                self.triangles.clone(),
            ),
        };
        if points.len() < 3 || points.len() > MOST_MESH_POINTS || triangles.is_empty() {
            return None;
        }
        if triangles.iter().flatten().any(|&corner| usize::from(corner) >= points.len()) {
            return None;
        }
        let vertices = points
            .iter()
            .enumerate()
            .map(|(at, &p)| {
                let stated = self.weights.get(at).and_then(Option::as_ref);
                let (values, indices) = match stated {
                    Some(pulls) => pack(
                        &pulls
                            .iter()
                            .filter(|(tendon, _)| *tendon < bones.len())
                            .map(|&(tendon, pull)| (tendon, f64::from(pull)))
                            .collect::<Vec<_>>(),
                    ),
                    None => {
                        let distances: Vec<f64> = bones
                            .iter()
                            .map(|&bone| {
                                let q = nearest(p, bone);
                                (q.0 - p.0).hypot(q.1 - p.1)
                            })
                            .collect();
                        let pulls: Vec<(usize, f64)> =
                            inverse_fourth(&distances).into_iter().enumerate().collect();
                        pack(&pulls)
                    }
                };
                LaidVertex {
                    x: p.0 as f32,
                    y: p.1 as f32,
                    u: (p.0 / f64::from(width)).clamp(0.0, 1.0) as f32,
                    v: (p.1 / f64::from(height)).clamp(0.0, 1.0) as f32,
                    values,
                    indices,
                }
            })
            .collect();
        Some(LaidMesh { vertices, triangles })
    }
}

/// A grid of `cols` by `rows` cells over the host: its points row by row
/// from the top-left, and two triangles per cell.
fn grid(cols: u32, rows: u32, width: f32, height: f32) -> Option<(Vec<Point>, Vec<[u16; 3]>)> {
    let (cols, rows) = (usize::try_from(cols).ok()?, usize::try_from(rows).ok()?);
    if cols == 0 || rows == 0 || (cols + 1).checked_mul(rows + 1)? > MOST_MESH_POINTS {
        return None;
    }
    let mut points = Vec::with_capacity((cols + 1) * (rows + 1));
    for row in 0..=rows {
        for col in 0..=cols {
            points.push((
                col as f64 / cols as f64 * f64::from(width),
                row as f64 / rows as f64 * f64::from(height),
            ));
        }
    }
    let mut triangles = Vec::with_capacity(cols * rows * 2);
    for row in 0..rows {
        for col in 0..cols {
            let a = u16::try_from(row * (cols + 1) + col).ok()?;
            let b = a + 1;
            let d = u16::try_from((row + 1) * (cols + 1) + col).ok()?;
            let e = d + 1;
            triangles.push([a, b, e]);
            triangles.push([a, e, d]);
        }
    }
    Some((points, triangles))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SceneRigBone;

    fn bone(parent: Option<usize>, root: bool, x: f32, y: f32, rotation: f32, length: f32) -> SceneRigBone {
        SceneRigBone { name: String::new(), parent, root, x, y, rotation, length }
    }

    /// Worked by hand: a root bone from (10, 90) pointing up 40, and a bone
    /// from its tip pointing up 40 more.
    #[test]
    fn a_rig_rests_where_its_bones_say() {
        let rig = SceneRig {
            scale: 1.0,
            bones: vec![
                bone(None, true, 10.0, 90.0, -std::f32::consts::FRAC_PI_2, 40.0),
                // A bone repeats its parent's tip, its length and 0.
                bone(Some(0), false, 40.0, 0.0, 0.0, 40.0),
            ],
            constraints: Vec::new(),
        };
        let segments = rest_segments(&rig);
        let close = |a: Point, b: Point| (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4;
        assert!(close(segments[0].0, (10.0, 90.0)) && close(segments[0].1, (10.0, 50.0)));
        assert!(close(segments[1].0, (10.0, 50.0)) && close(segments[1].1, (10.0, 10.0)));
    }

    /// A 2 by 1 grid over a 100 by 50 host: six points row by row, four
    /// triangles, each point showing the spot it stands on.
    #[test]
    fn a_grid_lays_its_points_row_by_row() {
        let rig = SceneRig { scale: 1.0, bones: vec![bone(None, true, 0.0, 0.0, 0.0, 10.0)], constraints: Vec::new() };
        let mesh = SceneRigMesh {
            tendons: vec![0],
            grid: Some([2, 1]),
            points: Vec::new(),
            triangles: Vec::new(),
            weights: Vec::new(),
            resolution: None,
        };
        let laid = mesh.lay(&rig, 100.0, 50.0).expect("a mesh");
        let at: Vec<(f32, f32, f32, f32)> =
            laid.vertices.iter().map(|v| (v.x, v.y, v.u, v.v)).collect();
        assert_eq!(
            at,
            vec![
                (0.0, 0.0, 0.0, 0.0),
                (50.0, 0.0, 0.5, 0.0),
                (100.0, 0.0, 1.0, 0.0),
                (0.0, 50.0, 0.0, 1.0),
                (50.0, 50.0, 0.5, 1.0),
                (100.0, 50.0, 1.0, 1.0),
            ]
        );
        assert_eq!(laid.triangles, vec![[0, 1, 4], [0, 4, 3], [1, 2, 5], [1, 5, 4]]);
        assert!(laid.vertices.iter().all(|v| (v.values, v.indices) == (255, 1)));
    }

    /// Worked by hand: a point 10 from one bone and 20 from the other pulls
    /// 16 to 1, which packs as 240 and 15 of 255.
    #[test]
    fn a_point_pulls_by_the_inverse_fourth_power_of_its_distance() {
        let rig = SceneRig {
            scale: 1.0,
            bones: vec![
                bone(None, true, 0.0, 0.0, 0.0, 100.0),
                bone(None, true, 0.0, 30.0, 0.0, 100.0),
            ],
            constraints: Vec::new(),
        };
        let mesh = SceneRigMesh {
            tendons: vec![0, 1],
            grid: None,
            points: vec![[50.0, 10.0], [0.0, 0.0], [100.0, 30.0]],
            triangles: vec![[0, 1, 2]],
            weights: vec![None, Some(vec![(1, 1.0)]), None],
            resolution: None,
        };
        let laid = mesh.lay(&rig, 100.0, 30.0).expect("a mesh");
        assert_eq!((laid.vertices[0].values, laid.vertices[0].indices), (240 | 15 << 8, 1 | 2 << 8));
        // Stated: the second bone whole.
        assert_eq!((laid.vertices[1].values, laid.vertices[1].indices), (255, 2));
        // On the second bone's tip.
        assert_eq!((laid.vertices[2].values, laid.vertices[2].indices), (255, 2));
    }

    #[test]
    fn a_triangle_past_the_points_lays_no_mesh() {
        let rig = SceneRig { scale: 1.0, bones: vec![bone(None, true, 0.0, 0.0, 0.0, 10.0)], constraints: Vec::new() };
        let mesh = SceneRigMesh {
            tendons: vec![0],
            grid: None,
            points: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            triangles: vec![[0, 1, 3]],
            weights: Vec::new(),
            resolution: None,
        };
        assert_eq!(mesh.lay(&rig, 10.0, 10.0), None);
    }

    #[test]
    fn pulls_pack_into_four_bytes_that_add_up_to_255() {
        let (values, indices) = pack(&[(0, 1.0), (1, 1.0), (2, 1.0)]);
        let bytes: Vec<u32> = (0..4).map(|slot| (values >> (8 * slot)) & 0xff).collect();
        assert_eq!(bytes.iter().sum::<u32>(), 255);
        assert_eq!(bytes, vec![85, 85, 85, 0]);
        assert_eq!(indices, 1 | 2 << 8 | 3 << 16);
    }
}
