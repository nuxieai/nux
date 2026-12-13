//! Flattens the default scene into one draw per primitive and measures the
//! model at rest: the box around every drawn vertex, each placed by its
//! node or, when skinned, by its joints.
use std::collections::{BTreeMap, BTreeSet};

use super::budget::Budget;
use super::error::ReadError;
use super::math::{self, Matrix};
use super::model::{Bounds, Draw, Model, Primitive, SkipReason};

/// Measuring the model places every vertex of every draw, so a node tree
/// that places one large mesh many times could ask for billions of steps.
/// A read stops here, far past what a card draws; a skinned vertex counts
/// once for each set of joints that moves it.
const MOST_PLACED_VERTICES: usize = 1 << 26;

pub(super) fn flatten(model: &Model, budget: &Budget) -> Result<(Vec<Draw>, Bounds), ReadError> {
    // Each node's rest transform and world, whether it is visited, and its
    // turn on the stack after the scene's top nodes.
    budget.charge(
        model
            .nodes
            .len()
            .checked_mul(2 * size_of::<Matrix>() + size_of::<bool>() + size_of::<usize>()),
    )?;
    budget.charge_for::<usize>(model.scene.len())?;
    let worlds = model.world_matrices(&model.rest_locals());
    let joints = model.skins.iter().map(|skin| skin.joints.len()).sum();
    budget.charge_for::<Vec<Matrix>>(model.skins.len())?;
    budget.charge_for::<Matrix>(joints)?;
    // A joint's skinning matrix at rest: its world times its inverse bind.
    let skinning: Vec<Vec<Matrix>> = model
        .skins
        .iter()
        .map(|skin| {
            skin.joints
                .iter()
                .zip(&skin.inverse_bind_matrices)
                .map(|(joint, inverse_bind)| math::multiply(&worlds[*joint], inverse_bind))
                .collect()
        })
        .collect();

    // The first primitive each mesh leaves out, and why.
    budget.charge_for::<Option<SkipReason>>(model.meshes.len())?;
    let mut left_out = vec![None; model.meshes.len()];
    for skipped in model.skipped.iter().rev() {
        left_out[skipped.mesh] = Some(skipped.reason);
    }

    let mut draws = Vec::new();
    let mut bounds = Bounds::EMPTY;
    let mut measure = Measure {
        budget,
        placed: 0,
        rigid: BTreeSet::new(),
        referenced: BTreeMap::new(),
        skinned: BTreeMap::new(),
    };
    // Why the first mesh the scene places leaves a primitive out, which is
    // the reason to give when nothing draws.
    let mut skipped = None;
    let mut visited = vec![false; model.nodes.len()];
    let mut stack: Vec<usize> = model.scene.iter().rev().copied().collect();
    while let Some(node_index) = stack.pop() {
        // A scene may list a node and one of its descendants; draw it once.
        if std::mem::replace(&mut visited[node_index], true) {
            continue;
        }
        let node = &model.nodes[node_index];
        stack.extend(node.children.iter().rev());
        let Some(mesh) = node.mesh else {
            continue;
        };
        skipped = skipped.or(left_out[mesh]);
        for (primitive_index, primitive) in model.meshes[mesh].primitives.iter().enumerate() {
            if primitive.indices.is_empty() {
                continue;
            }
            let skin = node.skin.filter(|_| !primitive.influences.is_empty());
            let (world, drawn, mirrored) = match skin {
                Some(skin) => {
                    if !skinning[skin].iter().all(finite) {
                        return Err(beyond_any_size());
                    }
                    let (drawn, mirrored) = measure.skinned(
                        (mesh, primitive_index, skin),
                        primitive,
                        &skinning[skin],
                    )?;
                    (math::IDENTITY, drawn, mirrored)
                }
                None => {
                    let world = worlds[node_index];
                    if !finite(&world) {
                        return Err(beyond_any_size());
                    }
                    let drawn = measure.rigid(node_index, primitive, &world)?;
                    (world, drawn, math::determinant3(&world) < 0.0)
                }
            };
            bounds.union(&drawn);
            // A small node tree can place one mesh of many primitives many
            // times, so draws count too.
            budget.charge_for::<Draw>(1)?;
            draws.push(Draw {
                node: node_index,
                mesh,
                primitive: primitive_index,
                material: primitive.material,
                world,
                skin,
                mirrored,
            });
        }
    }
    if draws.is_empty() || bounds.is_empty() {
        return Err(
            skipped.map_or(ReadError::NoTriangles, |reason| ReadError::Undrawable {
                reason,
            }),
        );
    }
    Ok((draws, bounds))
}

/// Places vertices to measure the model, each set once: exporters write
/// one primitive per material over the same vertices, and a skinned
/// primitive stands where its skin puts it whichever node places it.
struct Measure<'a> {
    budget: &'a Budget,
    /// Vertices placed so far, against `MOST_PLACED_VERTICES`.
    placed: usize,
    /// The vertices each node has placed, by node, position array, and index set.
    rigid: BTreeSet<(usize, usize, usize, usize)>,
    /// Deduplicated referenced vertex indices per `(positions_ptr, indices_ptr, indices_len)`
    /// so repeated node instances transform each referenced vertex once.
    referenced: BTreeMap<(usize, usize, usize), Vec<u32>>,
    /// What each skinned primitive measured, by mesh, primitive and skin.
    skinned: BTreeMap<(usize, usize, usize), (Bounds, bool)>,
}

impl Measure<'_> {
    /// The box around a primitive's vertices placed by its node's `world`;
    /// empty when the node has placed the same vertices already.
    fn rigid(
        &mut self,
        node: usize,
        primitive: &Primitive,
        world: &Matrix,
    ) -> Result<Bounds, ReadError> {
        let vertices = primitive.positions.as_ptr().cast::<()>() as usize;
        let indices_ptr = primitive.indices.as_ptr().cast::<()>() as usize;
        let indices_len = primitive.indices.len();
        let key = (node, vertices, indices_ptr, indices_len);
        let mut bounds = Bounds::EMPTY;
        if !self.rigid.contains(&key) {
            let ref_key = (vertices, indices_ptr, indices_len);
            if !self.referenced.contains_key(&ref_key) {
                self.charge_steps(indices_len)?;
                let mut seen = vec![false; primitive.positions.len()];
                let mut unique = Vec::new();
                for &index in primitive.indices.iter() {
                    let idx = index as usize;
                    if let Some(slot) = seen.get_mut(idx)
                        && !*slot
                    {
                        *slot = true;
                        unique.push(index);
                    }
                }
                let unique_bytes = unique.len().checked_mul(size_of::<u32>()).and_then(|b| {
                    b.checked_add(2 * size_of::<((usize, usize, usize), Vec<u32>)>())
                });
                self.budget.charge(unique_bytes)?;
                self.referenced.insert(ref_key, unique);
            }
            let unique_len = self.referenced.get(&ref_key).map_or(0, Vec::len);
            self.charge_steps(unique_len)?;
            self.budget
                .charge(Some(2 * size_of::<(usize, usize, usize, usize)>()))?;
            self.rigid.insert(key);
            if let Some(unique) = self.referenced.get(&ref_key) {
                for &index in unique {
                    if let Some(&position) = primitive.positions.get(index as usize) {
                        bounds.include(placed(math::transform_point(world, position))?);
                    }
                }
            }
        }
        Ok(bounds)
    }

    fn ensure_referenced(
        &mut self,
        primitive: &Primitive,
    ) -> Result<(usize, usize, usize), ReadError> {
        let ref_key = (
            primitive.positions.as_ptr() as usize,
            primitive.indices.as_ptr() as usize,
            primitive.indices.len(),
        );
        if !self.referenced.contains_key(&ref_key) {
            self.charge_steps(primitive.indices.len())?;
            let mut seen = vec![false; primitive.positions.len()];
            let mut unique = Vec::new();
            for &index in primitive.indices.iter() {
                let idx = index as usize;
                if let Some(slot) = seen.get_mut(idx)
                    && !*slot
                {
                    *slot = true;
                    unique.push(index);
                }
            }
            let unique_bytes = unique
                .len()
                .checked_mul(size_of::<u32>())
                .and_then(|b| b.checked_add(2 * size_of::<((usize, usize, usize), Vec<u32>)>()));
            self.budget.charge(unique_bytes)?;
            self.referenced.insert(ref_key, unique);
        }
        Ok(ref_key)
    }

    fn skinned(
        &mut self,
        key: (usize, usize, usize),
        primitive: &Primitive,
        skinning: &[Matrix],
    ) -> Result<(Bounds, bool), ReadError> {
        if let Some(measured) = self.skinned.get(&key) {
            return Ok(*measured);
        }
        let ref_key = self.ensure_referenced(primitive)?;
        let unique_len = self.referenced.get(&ref_key).map_or(0, Vec::len);
        let steps = unique_len
            .checked_mul(primitive.influences.len().max(1))
            .ok_or(ReadError::TooLarge)?;
        self.charge_steps(steps)?;
        self.budget.charge(Some(
            2 * size_of::<((usize, usize, usize), (Bounds, bool))>(),
        ))?;
        let unique = self
            .referenced
            .get(&ref_key)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let measured = skinned(primitive, unique, skinning)?;
        self.skinned.insert(key, measured);
        Ok(measured)
    }

    fn charge_steps(&mut self, steps: usize) -> Result<(), ReadError> {
        self.placed = self
            .placed
            .checked_add(steps)
            .filter(|placed| *placed <= MOST_PLACED_VERTICES)
            .ok_or(ReadError::TooLarge)?;
        Ok(())
    }
}

/// Where a skinned primitive's vertices sit at rest, and whether what
/// places most of them mirrors. Each vertex moves by the blend of its
/// joints' skinning matrices by their weights, which are scaled to sum to
/// one as three.js scales them: by the sum of their sizes, and a vertex
/// with no weight at all follows the joint in its first slot. Otherwise a
/// slot with no weight is ignored, whatever joint it names.
fn skinned(
    primitive: &Primitive,
    referenced: &[u32],
    skinning: &[Matrix],
) -> Result<(Bounds, bool), ReadError> {
    let skinning_of = |joint: u16| {
        skinning.get(usize::from(joint)).ok_or_else(|| {
            ReadError::damaged("a vertex is bound to a joint its skin does not have")
        })
    };
    let mut bounds = Bounds::EMPTY;
    let mut mirrored = 0usize;
    let mut counted = 0usize;
    for &index in referenced {
        let vertex = index as usize;
        let Some(&position) = primitive.positions.get(vertex) else {
            continue;
        };
        counted += 1;
        let mut blend = [0.0; 16];
        let mut total = 0.0_f32;
        for influences in &primitive.influences {
            let slots = influences.joints[vertex]
                .into_iter()
                .zip(influences.weights[vertex]);
            for (joint, weight) in slots.filter(|(_, weight)| *weight != 0.0) {
                for (blended, element) in blend.iter_mut().zip(skinning_of(joint)?) {
                    *blended += element * weight;
                }
                total += weight.abs();
            }
        }
        let scale = total.recip();
        let blend = if scale.is_finite() {
            blend.map(|element| element * scale)
        } else {
            *skinning_of(primitive.influences[0].joints[vertex][0])?
        };
        if math::determinant3(&blend) < 0.0 {
            mirrored += 1;
        }
        bounds.include(placed(math::transform_point(&blend, position))?);
    }
    Ok((bounds, mirrored * 2 > counted))
}

fn finite(matrix: &Matrix) -> bool {
    matrix.iter().all(|value| value.is_finite())
}

/// A point the transforms moved, refused when they sent it past any number.
/// `Bounds` skips a coordinate that is not a number, so without this a draw
/// placed nowhere would pass beside a good one.
fn placed(point: [f32; 3]) -> Result<[f32; 3], ReadError> {
    if point.iter().all(|value| value.is_finite()) {
        Ok(point)
    } else {
        Err(beyond_any_size())
    }
}

fn beyond_any_size() -> ReadError {
    ReadError::damaged("its transforms place it beyond any size")
}
