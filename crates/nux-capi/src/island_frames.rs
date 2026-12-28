//! Where a host places a platform view over a box, read from a step.

use super::player_driver::{NUX_SCENE_OBJECT_MIN_SIZE, read_scene_object};
use super::*;

/// The most boxes one read takes.
const NUX_PLAYER_ISLAND_FRAMES_MAX: usize = 4096;

/// One clip a box draws under: a rectangle in its own space, which
/// `transform` takes to the root artboard's, as [a, b, c, d, tx, ty].
/// `bounded_x` and `bounded_y` are 1 for an axis the clip cuts and 0 for
/// one it does not: that axis is unbounded, and its `min` and `max` are 0
/// and carry no meaning. `radii` are x then y for the top left, top right,
/// bottom right and bottom left corners; all 0 unless both axes are
/// bounded. `transform` may skew or mirror. Initialize `struct_size` to
/// `sizeof(NuxIslandClip)`.
/// Canonical 0/1 flags.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NuxIslandClip {
    pub struct_size: u32,
    pub transform: [f32; 6],
    pub bounded_x: u32,
    pub bounded_y: u32,
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
    pub radii: [f32; 8],
}

impl NuxIslandClip {
    /// Every number it carries.
    fn numbers(&self) -> impl Iterator<Item = f32> + '_ {
        self.transform
            .iter()
            .copied()
            .chain([self.min_x, self.min_y, self.max_x, self.max_y])
            .chain(self.radii.iter().copied())
    }
}

/// Where a host places a platform view over one box, copied out of a
/// step. Matrices use [a, b, c, d, tx, ty]: x' = a*x + c*y + tx.
/// `world_transform` maps the box's layout space into the root
/// artboard's, turns, skews and mirrors included, and a host places the
/// view under all of it; `frame_*` and `content_*` are in the box's layout
/// space. `clip_count` is how many clips the box draws under, and
/// `clip_first` is where they start in the clip buffer
/// `nux_player_island_frames` fills, outermost first. Both hold their true
/// values whether or not the buffer was long enough to take the clips.
/// Only clips that can cut what the surface shows are listed: the surface
/// is the root artboard's laid-out frame, the size
/// `nux_player_layout_size_set` gives it, and a layer that holds the
/// whole surface cuts nothing and is not listed. The host clips its
/// island views to the surface itself: a field partly past the
/// surface's edge still reads `visible` and lists no layer for that
/// edge.
/// `placeable` is 0 only when a clip is no rectangle with rounded corners;
/// the host then hides the view, and `clip_count` is 0. When `visible` is
/// 0, the host hides the view whatever `placeable` and the clips are, and
/// the clips carry no meaning.
/// A box under a copy flying in place reads as the flight draws it: under
/// its pose, at its opacity, and cut by the clips it draws under.
/// Canonical 0/1 flags.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NuxIslandFrame {
    pub struct_size: u32,
    pub render_revision: u64,
    pub world_transform: [f32; 6],
    pub frame_min_x: f32,
    pub frame_min_y: f32,
    pub frame_max_x: f32,
    pub frame_max_y: f32,
    pub content_min_x: f32,
    pub content_min_y: f32,
    pub content_max_x: f32,
    pub content_max_y: f32,
    pub visible: u32,
    pub opacity: f32,
    pub clip_first: u32,
    pub clip_count: u32,
    pub placeable: u32,
    /// Non-zero when an active top-layer `overlay` covers this island (and the
    /// island is not inside that overlay), telling the host to yield platform
    /// view hit-testing to the engine overlay layer.
    pub covered_by_overlay: u32,
}

impl NuxIslandFrame {
    /// Every number it carries.
    fn numbers(&self) -> impl Iterator<Item = f32> + '_ {
        self.world_transform.iter().copied().chain([
            self.frame_min_x,
            self.frame_min_y,
            self.frame_max_x,
            self.frame_max_y,
            self.content_min_x,
            self.content_min_y,
            self.content_max_x,
            self.content_max_y,
            self.opacity,
        ])
    }
}

/// The first size `NuxIslandClip` had, which a host's clips are at least.
const NUX_ISLAND_CLIP_MIN_SIZE: usize =
    std::mem::offset_of!(NuxIslandClip, radii) + std::mem::size_of::<[f32; 8]>();

/// The first size `NuxIslandFrame` had, which a host's frames are at least.
const NUX_ISLAND_FRAME_MIN_SIZE: usize =
    std::mem::offset_of!(NuxIslandFrame, placeable) + std::mem::size_of::<u32>();

/// The step check both reads make: `step` must be this player's and name
/// its current render revision.
fn step_is_current(player: &NuxPlayer, step: &NuxPlayerStepResult) -> bool {
    step.status == NuxStatus::Ok
        && step
            .occurrence
            .upgrade()
            .is_some_and(|owner| Rc::ptr_eq(&owner, &player.artboard))
        && step.scheduling.render_revision != 0
        && step.scheduling.render_revision == player.artboard.render_revision.get()
}

/// Read `count` boxes' island frames from the state named by `step`, in
/// order, into `out`, and the clips each draws under into `clips`, as
/// `nux_player_text_run_geometry` reads a text run: the step must be this
/// player's and name its current render revision, or HANDLE_MISMATCH. Each
/// box is a scene object, as a driver writes one. Each array steps by the
/// `struct_size` its first element carries, the `sizeof` of the header the
/// host was built against: every element must carry that size, and it must
/// be at least the struct's first size, or INVALID_STRUCT_SIZE. As for a
/// single struct, a box's fields past its size read as their defaults (an
/// older box names a loaded object), and a frame or clip is written up to
/// the smaller of its size and this runtime's. NOT_FOUND when a box names
/// nothing, INVALID_ARGUMENT when it names something that is not a box.
///
/// `clips` takes every box's clips, box after box, each box's outermost
/// first; it holds `clip_capacity` of them. `*out_clip_total` is how many
/// clips there are in all, set on every return; it is 0 until every box
/// reads. There is no cap on it. A NULL `clips` with `clip_capacity` 0 asks
/// for the total. When `*out_clip_total` is more than `clip_capacity`, the
/// frames are still written and the call returns OK, but nothing is
/// written to `clips`: that comparison is how a host knows. Each frame's
/// `clip_first` and `clip_count` hold their true values either way, so a
/// host can size the buffer from the total and read again. The `clips`
/// that would be written step by their first one's size, as above, or
/// INVALID_STRUCT_SIZE. No frame or clip is written unless every box reads
/// and every element is the right size. Changes nothing in the scene.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_island_frames(
    player: *const NuxPlayer,
    step: *const NuxPlayerStepResult,
    boxes: *const NuxSceneObject,
    count: usize,
    out: *mut NuxIslandFrame,
    clips: *mut NuxIslandClip,
    clip_capacity: usize,
    out_clip_total: *mut usize,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_clip_total.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe {
            *out_clip_total = 0;
        }
        if clips.is_null() && clip_capacity != 0 {
            return NuxStatus::NullArgument;
        }
        let _player = enter_status_handle!(player, HandleKind::Player);
        let _step = enter_status_handle!(step, HandleKind::PlayerStepResult);
        let player = unsafe { &*player };
        let step = unsafe { &*step };
        let _occurrence = match enter_occurrence(&player.artboard) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        if let Err(status) = player
            .artboard
            .refresh_renderer_domain_invalidation()
            .and_then(|()| player.artboard.refresh_bound_view_model_invalidation())
        {
            player.artboard.poisoned.set(true);
            return status;
        }
        if !step_is_current(player, step) {
            return NuxStatus::HandleMismatch;
        }
        if count > NUX_PLAYER_ISLAND_FRAMES_MAX {
            return NuxStatus::LimitExceeded;
        }
        if count == 0 {
            return NuxStatus::Ok;
        }
        if boxes.is_null() || out.is_null() {
            return NuxStatus::NullArgument;
        }
        // Each array steps by the size its first element carries.
        let box_stride =
            match unsafe { sized_array_stride(boxes, count, NUX_SCENE_OBJECT_MIN_SIZE) } {
                Ok(stride) => stride,
                Err(status) => return status,
            };
        let out_stride =
            match unsafe { sized_array_stride(out.cast_const(), count, NUX_ISLAND_FRAME_MIN_SIZE) }
            {
                Ok(stride) => stride,
                Err(status) => return status,
            };
        let objects = match (0..count)
            .map(|index| unsafe {
                read_scene_object(sized_array_element(boxes, box_stride, index))
            })
            .collect::<Result<Vec<_>, _>>()
        {
            Ok(objects) => objects,
            Err(status) => return status,
        };
        let mut frames = Vec::with_capacity(count);
        let mut layers = Vec::new();
        if let Some(engine_cell) = player.artboard.engine.as_ref() {
            let Ok(engine) = engine_cell.try_borrow() else {
                return NuxStatus::ReentrantCall;
            };
            for object in &objects {
                let Some(obj_ref) = super::engine_backend::scene_object_to_engine_ref(object)
                else {
                    return NuxStatus::NotFound;
                };
                let island = match engine.player.scene.island_frame(obj_ref) {
                    Ok(island) => island,
                    Err(nux::engine::EngineIslandError::NotFound) => return NuxStatus::NotFound,
                    Err(nux::engine::EngineIslandError::NotABox) => {
                        return NuxStatus::InvalidArgument;
                    }
                };
                let (Ok(clip_first), Ok(clip_count)) = (
                    u32::try_from(layers.len()),
                    u32::try_from(island.clips.len()),
                ) else {
                    return NuxStatus::LimitExceeded;
                };
                let frame = NuxIslandFrame {
                    struct_size: std::mem::size_of::<NuxIslandFrame>() as u32,
                    render_revision: step.scheduling.render_revision,
                    world_transform: *island.world.values(),
                    frame_min_x: island.frame.min_x,
                    frame_min_y: island.frame.min_y,
                    frame_max_x: island.frame.max_x,
                    frame_max_y: island.frame.max_y,
                    content_min_x: island.content.min_x,
                    content_min_y: island.content.min_y,
                    content_max_x: island.content.max_x,
                    content_max_y: island.content.max_y,
                    visible: u32::from(island.visible),
                    opacity: island.opacity,
                    clip_first,
                    clip_count,
                    placeable: u32::from(island.placeable),
                    covered_by_overlay: u32::from(island.covered_by_overlay),
                };
                if !frame.numbers().all(f32::is_finite) {
                    return NuxStatus::RuntimeError;
                }
                for layer in &island.clips {
                    let clip = NuxIslandClip {
                        struct_size: std::mem::size_of::<NuxIslandClip>() as u32,
                        transform: *layer.space.values(),
                        bounded_x: u32::from(layer.bounded_x),
                        bounded_y: u32::from(layer.bounded_y),
                        min_x: layer.min_x,
                        min_y: layer.min_y,
                        max_x: layer.max_x,
                        max_y: layer.max_y,
                        radii: layer.radii,
                    };
                    if !clip.numbers().all(f32::is_finite) {
                        return NuxStatus::RuntimeError;
                    }
                    layers.push(clip);
                }
                frames.push(frame);
            }
        } else {
            {
                return NuxStatus::NotFound;
            }
        }
        if u32::try_from(layers.len()).is_err() {
            return NuxStatus::LimitExceeded;
        }
        unsafe {
            *out_clip_total = layers.len();
        }
        let fits = layers.len() <= clip_capacity;
        let clip_stride = if fits && !layers.is_empty() {
            match unsafe {
                sized_array_stride(clips.cast_const(), layers.len(), NUX_ISLAND_CLIP_MIN_SIZE)
            } {
                Ok(stride) => stride,
                Err(status) => return status,
            }
        } else {
            0
        };
        // Every element's size was checked above, so no write is refused.
        for (index, frame) in frames.iter().enumerate() {
            let at = unsafe { sized_array_element(out.cast_const(), out_stride, index) };
            if let Err(status) =
                unsafe { write_caller_struct(at.cast_mut(), frame, NUX_ISLAND_FRAME_MIN_SIZE) }
            {
                return status;
            }
        }
        if fits {
            for (index, clip) in layers.iter().enumerate() {
                let at = unsafe { sized_array_element(clips.cast_const(), clip_stride, index) };
                if let Err(status) =
                    unsafe { write_caller_struct(at.cast_mut(), clip, NUX_ISLAND_CLIP_MIN_SIZE) }
                {
                    return status;
                }
            }
        }
        NuxStatus::Ok
    })
}

/// Set or clear a host-reported intrinsic natural size (`width`, `height`) in
/// points for a `LayoutBox` island. When `has_size` is `1`, `width` and
/// `height` must be finite and non-negative; when `has_size` is `0`, any
/// previously set natural size is cleared and `width`/`height` are ignored.
/// Layout settles on the next `nux_player_step`. A changed natural size
/// invalidates the rendered frame.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_island_natural_size_set(
    player: *mut NuxPlayer,
    object: *const NuxSceneObject,
    has_size: u32,
    width: f32,
    height: f32,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if has_size > 1 {
            return NuxStatus::InvalidArgument;
        }
        let size = if has_size == 1 {
            if !width.is_finite() || !height.is_finite() || width < 0.0 || height < 0.0 {
                return NuxStatus::InvalidArgument;
            }
            Some((width, height))
        } else {
            None
        };
        let _player = enter_status_handle!(player, HandleKind::Player);
        let player = unsafe { &*player };
        let _occurrence = match enter_occurrence(&player.artboard) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        let object = match unsafe { read_scene_object(object) } {
            Ok(object) => object,
            Err(status) => return status,
        };
        let Some(engine_cell) = player.artboard.engine.as_ref() else {
            return NuxStatus::NotFound;
        };
        let changed = {
            let Ok(mut engine) = engine_cell.try_borrow_mut() else {
                return NuxStatus::ReentrantCall;
            };
            let Some(obj_ref) = super::engine_backend::scene_object_to_engine_ref(&object) else {
                return NuxStatus::NotFound;
            };
            match engine.player.scene.set_island_natural_size(obj_ref, size) {
                Ok(changed) => changed,
                Err(nux::engine::EngineIslandError::NotFound) => return NuxStatus::NotFound,
                Err(nux::engine::EngineIslandError::NotABox) => {
                    return NuxStatus::InvalidArgument;
                }
            }
        };
        player
            .artboard
            .commit_runtime_change(changed)
            .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}
