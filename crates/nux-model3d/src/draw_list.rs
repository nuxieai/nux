//! Flattens the default scene into one draw per primitive and measures the
//! model at rest: the box around every drawn vertex, each placed by its
//! node or, when skinned, by its joints.
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

/// Compact cache map backed by a shared `HashMap<u64, u32>` index, dense inline
/// `entries` storage (zero per-entry `Vec` allocation), and a separate overflow
/// list for rare 64-bit hash collisions.
struct BucketMap<K, V> {
    index: HashMap<u64, u32>,
    entries: Vec<(K, V)>,
    collisions: Vec<(u64, K, V)>,
}

impl<K: Eq + Hash, V> BucketMap<K, V> {
    fn new() -> Self {
        Self {
            index: HashMap::new(),
            entries: Vec::new(),
            collisions: Vec::new(),
        }
    }

    /// Upper-bound byte charge for one new entry covering both the dense
    /// `entries` Vec (up to 2x amortized capacity) and the shared
    /// `HashMap<u64, u32>` index table (up to 2x capacity + control byte).
    const fn entry_budget_bytes() -> usize {
        2 * size_of::<(K, V)>() + 2 * (size_of::<(u64, u32)>() + 1)
    }

    fn hash_key(key: &K) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut h);
        h.finish()
    }

    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.collisions.is_empty()
    }

    fn contains_key(&self, key: &K) -> bool {
        self.get(key).is_some()
    }

    fn get(&self, key: &K) -> Option<&V> {
        let h = Self::hash_key(key);
        let &slot = self.index.get(&h)?;
        if let Some((k, v)) = self.entries.get(slot as usize)
            && k == key
        {
            return Some(v);
        }
        self.collisions
            .iter()
            .find(|(ch, k, _)| *ch == h && k == key)
            .map(|(_, _, v)| v)
    }

    fn insert(&mut self, key: K, value: V) {
        let h = Self::hash_key(&key);
        if let Some(&slot) = self.index.get(&h) {
            if let Some((k, existing)) = self.entries.get_mut(slot as usize)
                && *k == key
            {
                *existing = value;
                return;
            }
            if let Some((_, _, existing)) = self
                .collisions
                .iter_mut()
                .find(|(ch, k, _)| *ch == h && *k == key)
            {
                *existing = value;
            } else {
                self.collisions.push((h, key, value));
            }
            return;
        }
        let slot = self.entries.len() as u32;
        self.entries.push((key, value));
        self.index.insert(h, slot);
    }
}

use super::budget::Budget;
use super::error::{ReadError, ReadResult};
use super::math::{self, Matrix};
use super::model::{Bounds, Draw, Model, Primitive, SkipReason};

/// Measuring the model places every vertex of every draw, so a node tree
/// that places one large mesh many times could ask for billions of steps.
/// A read stops here, far past what a card draws; a skinned vertex counts
/// once for each set of joints that moves it.
const MOST_PLACED_VERTICES: usize = 1 << 26;

pub(super) fn flatten(model: &Model, budget: &Budget) -> ReadResult<(Vec<Draw>, Bounds)> {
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
        seen: Vec::new(),
        rigid: BucketMap::new(),
        referenced: BucketMap::new(),
        skinned: BucketMap::new(),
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
            let morph_weights = model.rest_morph_weights_slice(node_index);
            let skin = node.skin.filter(|_| !primitive.influences.is_empty());
            let (world, drawn, mirrored) = match skin {
                Some(skin) => {
                    if !skinning[skin].iter().all(finite) {
                        return Err(beyond_any_size());
                    }
                    let (drawn, mirrored) = measure.skinned(
                        (mesh, primitive_index, skin),
                        primitive,
                        morph_weights,
                        &skinning[skin],
                    )?;
                    (math::IDENTITY, drawn, mirrored)
                }
                None => {
                    let world = worlds[node_index];
                    if !finite(&world) {
                        return Err(beyond_any_size());
                    }
                    let drawn = measure.rigid(node_index, primitive, morph_weights, &world)?;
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
        return Err(skipped
            .map_or(ReadError::NoTriangles, |reason| ReadError::Undrawable {
                reason,
            })
            .boxed());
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
    /// Reusable per-vertex marker scratch buffer for deduplicating primitive
    /// indices; always all-`false` between calls to `ensure_referenced`.
    seen: Vec<bool>,
    /// The vertices each node has placed, by node, position array, and index set.
    rigid: BucketMap<(usize, usize, usize, usize), ()>,
    /// Deduplicated referenced vertex indices per `(positions_ptr, indices_ptr, indices_len)`
    /// so repeated node instances transform each referenced vertex once.
    referenced: BucketMap<(usize, usize, usize), Vec<u32>>,
    /// What each skinned primitive measured, by mesh, primitive and skin.
    skinned: BucketMap<(usize, usize, usize), (Bounds, bool)>,
}

impl Measure<'_> {
    /// The box around a primitive's vertices placed by its node's `world`;
    /// empty when the node has placed the same unmorphed vertices already.
    fn rigid(
        &mut self,
        node: usize,
        primitive: &Primitive,
        morph_weights: &[f32],
        world: &Matrix,
    ) -> ReadResult<Bounds> {
        let active_targets = collect_active_position_morphs(primitive, morph_weights);
        let has_morph = !active_targets.is_empty();
        let vertices = primitive.positions.as_ptr().cast::<()>() as usize;
        let indices_ptr = primitive.indices.as_ptr().cast::<()>() as usize;
        let indices_len = primitive.indices.len();
        let key = (node, vertices, indices_ptr, indices_len);
        let mut bounds = Bounds::EMPTY;
        // Bypass deduplication when position morphs are active because two
        // primitives on the same node can share base positions/indices while
        // carrying distinct morph target deltas.
        if has_morph || !self.rigid.contains_key(&key) {
            let ref_key = self.ensure_referenced(primitive)?;
            let unique_len = self.referenced.get(&ref_key).map_or(0, Vec::len);
            let per_vertex_work = 1usize
                .checked_add(active_targets.len())
                .ok_or_else(ReadError::too_large)?;
            let steps = unique_len
                .checked_mul(per_vertex_work)
                .ok_or_else(ReadError::too_large)?;
            self.charge_steps(steps)?;
            if !has_morph {
                self.budget.charge(Some(
                    BucketMap::<(usize, usize, usize, usize), ()>::entry_budget_bytes(),
                ))?;
                self.rigid.insert(key, ());
            }
            if let Some(unique) = self.referenced.get(&ref_key) {
                for &index in unique {
                    let vi = index as usize;
                    if let Some(&base) = primitive.positions.get(vi) {
                        let position = if has_morph {
                            apply_active_position_morphs(vi, base, &active_targets)
                        } else {
                            base
                        };
                        bounds.include(placed(math::transform_point(world, position))?);
                    }
                }
            }
        }
        Ok(bounds)
    }

    fn ensure_referenced(&mut self, primitive: &Primitive) -> ReadResult<(usize, usize, usize)> {
        let ref_key = (
            primitive.positions.as_ptr().cast::<()>() as usize,
            primitive.indices.as_ptr().cast::<()>() as usize,
            primitive.indices.len(),
        );
        if !self.referenced.contains_key(&ref_key) {
            let scan_steps = primitive
                .indices
                .len()
                .checked_mul(2)
                .ok_or_else(ReadError::too_large)?;
            self.charge_steps(scan_steps)?;
            let positions_len = primitive.positions.len();
            if positions_len > self.seen.len() {
                self.budget.charge_for::<bool>(positions_len)?;
                self.seen = Vec::new();
                self.seen
                    .try_reserve_exact(positions_len)
                    .map_err(|_| ReadError::too_large())?;
                self.seen.resize(positions_len, false);
            }
            let seen = &mut self.seen[..positions_len];
            let mut unique_count = 0usize;
            for &index in primitive.indices.iter() {
                if let Some(slot) = seen.get_mut(index as usize)
                    && !*slot
                {
                    *slot = true;
                    unique_count += 1;
                }
            }
            let map_entry_bytes =
                BucketMap::<(usize, usize, usize), Vec<u32>>::entry_budget_bytes();
            let unique_bytes = unique_count
                .checked_mul(size_of::<u32>())
                .and_then(|bytes| bytes.checked_add(map_entry_bytes));
            let mut unique = Vec::new();
            if self.budget.charge(unique_bytes).is_err()
                || unique.try_reserve_exact(unique_count).is_err()
            {
                for &index in primitive.indices.iter() {
                    if let Some(slot) = seen.get_mut(index as usize) {
                        *slot = false;
                    }
                }
                return Err(ReadError::too_large());
            }
            for &index in primitive.indices.iter() {
                if let Some(slot) = seen.get_mut(index as usize)
                    && *slot
                {
                    *slot = false;
                    unique.push(index);
                }
            }
            self.referenced.insert(ref_key, unique);
        }
        Ok(ref_key)
    }

    fn skinned(
        &mut self,
        key: (usize, usize, usize),
        primitive: &Primitive,
        morph_weights: &[f32],
        skinning: &[Matrix],
    ) -> ReadResult<(Bounds, bool)> {
        let active_targets = collect_active_position_morphs(primitive, morph_weights);
        let has_morph = !active_targets.is_empty();
        if !has_morph && let Some(measured) = self.skinned.get(&key) {
            return Ok(*measured);
        }
        let ref_key = self.ensure_referenced(primitive)?;
        let unique_len = self.referenced.get(&ref_key).map_or(0, Vec::len);
        let per_vertex_work = primitive
            .influences
            .len()
            .max(1)
            .checked_add(active_targets.len())
            .ok_or_else(ReadError::too_large)?;
        let steps = unique_len
            .checked_mul(per_vertex_work)
            .ok_or_else(ReadError::too_large)?;
        self.charge_steps(steps)?;
        if !has_morph {
            self.budget.charge(Some(
                BucketMap::<(usize, usize, usize), (Bounds, bool)>::entry_budget_bytes(),
            ))?;
        }
        let unique = self
            .referenced
            .get(&ref_key)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let measured = skinned(primitive, unique, &active_targets, skinning)?;
        if !has_morph {
            self.skinned.insert(key, measured);
        }
        Ok(measured)
    }

    fn charge_steps(&mut self, steps: usize) -> ReadResult<()> {
        self.placed = self
            .placed
            .checked_add(steps)
            .filter(|placed| *placed <= MOST_PLACED_VERTICES)
            .ok_or_else(ReadError::too_large)?;
        Ok(())
    }
}

fn collect_active_position_morphs<'a>(
    primitive: &'a Primitive,
    morph_weights: &[f32],
) -> Vec<(&'a [[f32; 3]], f32)> {
    if primitive.morph_targets.is_empty() || morph_weights.is_empty() {
        return Vec::new();
    }
    primitive
        .morph_targets
        .iter()
        .zip(morph_weights.iter().copied())
        .filter_map(|(target, weight)| {
            if weight.is_finite() && weight != 0.0 {
                target.positions.as_deref().map(|deltas| (deltas, weight))
            } else {
                None
            }
        })
        .collect()
}

fn apply_active_position_morphs(
    vertex: usize,
    mut position: [f32; 3],
    active_targets: &[(&[[f32; 3]], f32)],
) -> [f32; 3] {
    for &(deltas, weight) in active_targets {
        if let Some(delta) = deltas.get(vertex) {
            position[0] += weight * delta[0];
            position[1] += weight * delta[1];
            position[2] += weight * delta[2];
        }
    }
    position
}

/// Where a skinned primitive's vertices sit at rest, and whether what
/// places most of them mirrors. Each vertex moves by its morph target deltas
/// (when active) and then by the blend of its joints' skinning matrices by
/// their weights, which are scaled to sum to one as three.js scales them.
fn skinned(
    primitive: &Primitive,
    referenced: &[u32],
    active_targets: &[(&[[f32; 3]], f32)],
    skinning: &[Matrix],
) -> ReadResult<(Bounds, bool)> {
    let skinning_of = |joint: u16| {
        skinning.get(usize::from(joint)).ok_or_else(|| {
            ReadError::damaged_box("a vertex is bound to a joint its skin does not have")
        })
    };
    let has_morph = !active_targets.is_empty();
    let mut bounds = Bounds::EMPTY;
    let mut mirrored = 0usize;
    let mut counted = 0usize;
    for &index in referenced {
        let vertex = index as usize;
        let Some(&base) = primitive.positions.get(vertex) else {
            continue;
        };
        let position = if has_morph {
            apply_active_position_morphs(vertex, base, active_targets)
        } else {
            base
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
fn placed(point: [f32; 3]) -> ReadResult<[f32; 3]> {
    if point.iter().all(|value| value.is_finite()) {
        Ok(point)
    } else {
        Err(beyond_any_size())
    }
}

#[cold]
#[inline(never)]
fn beyond_any_size() -> Box<ReadError> {
    ReadError::damaged_box("its transforms place it beyond any size")
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::model::{Influences, Mesh, Node, Skin, Transform};

    fn test_primitive(positions: Vec<[f32; 3]>, indices: Vec<u32>, skinned: bool) -> Primitive {
        let influences = if skinned {
            vec![Influences {
                joints: Arc::from(vec![[0, 0, 0, 0]; positions.len()]),
                weights: Arc::from(vec![[1.0, 0.0, 0.0, 0.0]; positions.len()]),
            }]
        } else {
            Vec::new()
        };
        Primitive {
            index_in_file: 0,
            positions: Arc::from(positions),
            normals: None,
            tangents: None,
            tex_coords: Vec::new(),
            colors: None,
            influences,
            indices: Arc::from(indices),
            material: None,
            bounds: Bounds::EMPTY,
            morph_targets: Vec::new(),
        }
    }

    fn test_model(position_count: usize, skinned: bool) -> Model {
        let mut positions = vec![[999.0, 999.0, 999.0]; position_count];
        positions[0] = [0.0, 0.0, 0.0];
        positions[1] = [2.0, 0.0, 0.0];
        positions[2] = [0.0, 3.0, 0.0];
        let primitive = test_primitive(positions, vec![0, 1, 2], skinned);
        let skins = if skinned {
            vec![Skin {
                name: None,
                joints: vec![0],
                inverse_bind_matrices: vec![math::IDENTITY],
                skeleton: Some(0),
            }]
        } else {
            Vec::new()
        };
        Model {
            meshes: vec![Mesh {
                name: None,
                primitives: vec![primitive],
                weights: Vec::new(),
                morph_target_count: 0,
                morph_target_names: Vec::new(),
            }],
            materials: Vec::new(),
            textures: Vec::new(),
            images: Vec::new(),
            nodes: vec![Node {
                name: None,
                parent: None,
                children: Vec::new(),
                transform: Transform::Matrix(math::IDENTITY),
                mesh: Some(0),
                skin: skinned.then_some(0),
                weights: None,
            }],
            scene: vec![0],
            skins,
            animations: Vec::new(),
            draws: Vec::new(),
            bounds: Bounds::EMPTY,
            skipped: Vec::new(),
            order: vec![0],
        }
    }

    fn new_measure(budget: &Budget) -> Measure<'_> {
        Measure {
            budget,
            placed: 0,
            seen: Vec::new(),
            rigid: BucketMap::new(),
            referenced: BucketMap::new(),
            skinned: BucketMap::new(),
        }
    }

    #[test]
    fn ensure_referenced_charges_seen_and_unique_before_allocating() {
        let position_count = 2048;
        let primitive = test_primitive(
            vec![[0.0, 0.0, 0.0]; position_count],
            vec![500, 10, 500, 1024, 10, 9999],
            false,
        );
        let seen_bytes = position_count * size_of::<bool>();
        let map_entry_bytes =
            BucketMap::<(usize, usize, usize), Vec<u32>>::entry_budget_bytes();
        let unique_bytes = 3 * size_of::<u32>() + map_entry_bytes;
        let total_bytes = seen_bytes + unique_bytes;

        // Fails before allocating `seen` when budget cannot cover scratch space.
        let too_small_for_seen = Budget::new(seen_bytes - 1);
        let mut measure = new_measure(&too_small_for_seen);
        assert_eq!(
            measure.ensure_referenced(&primitive).map_err(|e| *e),
            Err(ReadError::TooLarge)
        );
        assert_eq!(too_small_for_seen.remaining(), seen_bytes - 1);
        assert!(measure.seen.is_empty());
        assert!(measure.referenced.is_empty());

        // Fails before allocating `unique` when budget covers `seen` only partially past it,
        // and leaves reusable `seen` flags cleared.
        let too_small_for_unique = Budget::new(total_bytes - 1);
        let mut measure = new_measure(&too_small_for_unique);
        assert_eq!(
            measure.ensure_referenced(&primitive).map_err(|e| *e),
            Err(ReadError::TooLarge)
        );
        assert_eq!(too_small_for_unique.remaining(), unique_bytes - 1);
        assert!(measure.seen.iter().all(|&flag| !flag));
        assert!(measure.referenced.is_empty());

        // Succeeds with exact budget, exact capacity, and caches subsequent lookups.
        let exact = Budget::new(total_bytes);
        let mut measure = new_measure(&exact);
        let key = measure
            .ensure_referenced(&primitive)
            .expect("exact budget should cover index scratch and unique list");
        assert_eq!(exact.remaining(), 0);
        assert_eq!(measure.placed, primitive.indices.len() * 2);
        assert!(measure.seen.iter().all(|&flag| !flag));
        let unique = measure.referenced.get(&key).expect("referenced key");
        assert_eq!(unique.as_slice(), &[500, 10, 1024]);
        assert_eq!(unique.capacity(), 3);
        assert_eq!(measure.ensure_referenced(&primitive), Ok(key));
        assert_eq!(exact.remaining(), 0);

        // Smaller primitive reusing the larger `seen` buffer still ignores indices past its own length.
        let smaller = test_primitive(vec![[0.0, 0.0, 0.0]; 16], vec![3, 100, 3, 7], false);
        let smaller_unique_bytes = 2 * size_of::<u32>() + map_entry_bytes;
        let reuse_budget = Budget::new(total_bytes + smaller_unique_bytes);
        let mut measure = new_measure(&reuse_budget);
        let _ = measure
            .ensure_referenced(&primitive)
            .expect("first succeeds");
        let small_key = measure
            .ensure_referenced(&smaller)
            .expect("second reuses seen scratch without charging seen again");
        assert_eq!(reuse_budget.remaining(), 0);
        let small_unique = measure
            .referenced
            .get(&small_key)
            .expect("small referenced key");
        assert_eq!(small_unique.as_slice(), &[3, 7]);
        assert_eq!(small_unique.capacity(), 2);
        assert!(measure.seen.iter().all(|&flag| !flag));

        // Growing a nonempty `seen` scratch buffer charges the full replacement block before allocating.
        let small_seen_bytes = 16 * size_of::<bool>();
        let small_total = small_seen_bytes + smaller_unique_bytes;
        let short_for_full_seen = Budget::new(small_total + seen_bytes - 1);
        let mut measure = new_measure(&short_for_full_seen);
        let _ = measure
            .ensure_referenced(&smaller)
            .expect("initial smaller primitive succeeds");
        assert_eq!(
            measure.ensure_referenced(&primitive).map_err(|e| *e),
            Err(ReadError::TooLarge)
        );
        assert_eq!(short_for_full_seen.remaining(), seen_bytes - 1);
        assert_eq!(measure.seen.len(), 16);

        let full_growth_budget = Budget::new(small_total + total_bytes);
        let mut measure = new_measure(&full_growth_budget);
        let _ = measure
            .ensure_referenced(&smaller)
            .expect("initial smaller primitive succeeds");
        let grown_key = measure
            .ensure_referenced(&primitive)
            .expect("growing scratch succeeds when full replacement is budgeted");
        assert_eq!(full_growth_budget.remaining(), 0);
        assert_eq!(measure.seen.len(), position_count);
        assert_eq!(measure.seen.capacity(), position_count);
        assert!(measure.seen.iter().all(|&flag| !flag));
        assert_eq!(
            measure
                .referenced
                .get(&grown_key)
                .expect("grown referenced key")
                .as_slice(),
            &[500, 10, 1024]
        );
    }

    #[test]
    fn flatten_reuses_index_scratch_across_primitives_sharing_positions() {
        let position_count = 16_384;
        let primitive_count = 32;
        let mut positions = vec![[999.0, 999.0, 999.0]; position_count];
        for i in 0..primitive_count {
            let base = i * 3;
            positions[base] = [i as f32, 0.0, 0.0];
            positions[base + 1] = [i as f32 + 1.0, 0.0, 0.0];
            positions[base + 2] = [i as f32, 2.0, 0.0];
        }
        positions[position_count - 1] = [primitive_count as f32, 4.0, 0.0];
        let shared_positions: Arc<[[f32; 3]]> = Arc::from(positions);

        let mut primitives = Vec::with_capacity(primitive_count);
        for i in 0..primitive_count {
            let base = (i * 3) as u32;
            let third = if i == primitive_count - 1 {
                (position_count - 1) as u32
            } else {
                base + 2
            };
            primitives.push(Primitive {
                index_in_file: i,
                positions: Arc::clone(&shared_positions),
                normals: None,
                tangents: None,
                tex_coords: Vec::new(),
                colors: None,
                influences: Vec::new(),
                indices: Arc::from([base, base + 1, third]),
                material: None,
                bounds: Bounds::EMPTY,
                morph_targets: Vec::new(),
            });
        }
        let model = Model {
            meshes: vec![Mesh {
                name: None,
                primitives,
                weights: Vec::new(),
                morph_target_count: 0,
                morph_target_names: Vec::new(),
            }],
            materials: Vec::new(),
            textures: Vec::new(),
            images: Vec::new(),
            nodes: vec![Node {
                name: None,
                parent: None,
                children: Vec::new(),
                transform: Transform::Matrix(math::IDENTITY),
                mesh: Some(0),
                skin: None,
                weights: None,
            }],
            scene: vec![0],
            skins: Vec::new(),
            animations: Vec::new(),
            draws: Vec::new(),
            bounds: Bounds::EMPTY,
            skipped: Vec::new(),
            order: vec![0],
        };

        let probe_limit = 1 << 20;
        let probe = Budget::new(probe_limit);
        let (draws, bounds) = flatten(&model, &probe).expect("shared-positions model succeeds");
        assert_eq!(draws.len(), primitive_count);
        assert_eq!(bounds.min, [0.0, 0.0, 0.0]);
        assert_eq!(bounds.max, [primitive_count as f32, 4.0, 0.0]);

        let exact_cost = probe_limit - probe.remaining();
        let single_seen_bytes = position_count * size_of::<bool>();
        assert!(
            exact_cost >= single_seen_bytes,
            "flatten must charge index scratch space at least once"
        );
        assert!(
            exact_cost < 2 * single_seen_bytes,
            "shared-positions primitives must reuse index scratch instead of charging it per primitive (charged={exact_cost}, single_seen={single_seen_bytes})"
        );

        let short = Budget::new(exact_cost - 1);
        assert_eq!(
            flatten(&model, &short).map_err(|e| *e),
            Err(ReadError::TooLarge)
        );

        let exact = Budget::new(exact_cost);
        let (draws, bounds) = flatten(&model, &exact).expect("exact budget succeeds");
        assert_eq!(draws.len(), primitive_count);
        assert_eq!(bounds.min, [0.0, 0.0, 0.0]);
        assert_eq!(bounds.max, [primitive_count as f32, 4.0, 0.0]);
        assert_eq!(exact.remaining(), 0);
    }

    #[test]
    fn flatten_charges_index_scratch_space_for_rigid_and_skinned_primitives() {
        for skinned in [false, true] {
            let position_count = 4096;
            let model = test_model(position_count, skinned);

            let probe_limit = 1 << 20;
            let probe = Budget::new(probe_limit);
            let (draws, bounds) = flatten(&model, &probe).expect("generous budget succeeds");
            assert_eq!(draws.len(), 1);
            assert_eq!(bounds.min, [0.0, 0.0, 0.0]);
            assert_eq!(bounds.max, [2.0, 3.0, 0.0]);

            let exact_cost = probe_limit - probe.remaining();
            assert!(
                exact_cost >= position_count * size_of::<bool>() + 3 * size_of::<u32>(),
                "flatten must charge index dedup scratch space (skinned={skinned})"
            );

            let short = Budget::new(exact_cost - 1);
            assert_eq!(
                flatten(&model, &short).map_err(|e| *e),
                Err(ReadError::TooLarge)
            );

            let exact = Budget::new(exact_cost);
            let (draws, bounds) = flatten(&model, &exact).expect("exact budget succeeds");
            assert_eq!(draws.len(), 1);
            assert_eq!(bounds.min, [0.0, 0.0, 0.0]);
            assert_eq!(bounds.max, [2.0, 3.0, 0.0]);
            assert_eq!(exact.remaining(), 0);
        }
    }

    #[test]
    fn rigid_bounds_do_not_skip_second_primitive_sharing_positions_with_different_morph_deltas() {
        use crate::model::MorphTarget;

        let shared_positions: Arc<[[f32; 3]]> =
            Arc::from([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
        let shared_indices: Arc<[u32]> = Arc::from([0, 1, 2]);
        let prim_a = Primitive {
            index_in_file: 0,
            positions: Arc::clone(&shared_positions),
            normals: None,
            tangents: None,
            tex_coords: Vec::new(),
            colors: None,
            influences: Vec::new(),
            indices: Arc::clone(&shared_indices),
            material: None,
            bounds: Bounds::EMPTY,
            morph_targets: vec![MorphTarget {
                positions: Some(Arc::from([[0.0, 0.0, 0.0]; 3])),
                normals: None,
                tangents: None,
            }],
        };
        let prim_b = Primitive {
            index_in_file: 1,
            positions: shared_positions,
            normals: None,
            tangents: None,
            tex_coords: Vec::new(),
            colors: None,
            influences: Vec::new(),
            indices: shared_indices,
            material: None,
            bounds: Bounds::EMPTY,
            morph_targets: vec![MorphTarget {
                positions: Some(Arc::from([[0.0, 0.0, 5.0]; 3])),
                normals: None,
                tangents: None,
            }],
        };
        let model = Model {
            meshes: vec![Mesh {
                name: None,
                primitives: vec![prim_a, prim_b],
                weights: vec![1.0],
                morph_target_count: 1,
                morph_target_names: Vec::new(),
            }],
            materials: Vec::new(),
            textures: Vec::new(),
            images: Vec::new(),
            nodes: vec![Node {
                name: None,
                parent: None,
                children: Vec::new(),
                transform: Transform::Matrix(math::IDENTITY),
                mesh: Some(0),
                skin: None,
                weights: None,
            }],
            scene: vec![0],
            skins: Vec::new(),
            animations: Vec::new(),
            draws: Vec::new(),
            bounds: Bounds::EMPTY,
            skipped: Vec::new(),
            order: vec![0],
        };

        let budget = Budget::new(1 << 20);
        let (_draws, bounds) = flatten(&model, &budget).expect("flatten succeeds");
        assert!(
            (bounds.max[2] - 5.0).abs() < 1e-5,
            "second primitive's Z=5 morph delta must expand resting bounds, got {bounds:?}"
        );
    }
}
