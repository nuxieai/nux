//! A path to an object of the engine's scene, laid out as the engine's C
//! interface lays it out (`nux_capi.generated.h`), so a session holds each
//! island's path in the form a host hands the engine, and a host borrows
//! it without copying it.
//!
//! A path through a row of a keyed list is the engine's path segments and,
//! beside them in path order, the row keys of the lists it passes
//! ([`NuxMachineSceneRowKey`]). The types are plain data: a pointer in one
//! is only made here, from memory the session holds, and never read here.

use nux_scene_driver::Segment;

/// The engine's `NuxScenePathSegment`: one nested artboard on the way from
/// the player's artboard, the host's local id in the artboard reached so
/// far and that artboard's id in the file.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NuxMachineScenePathSegment {
    pub artboard_global_id: u32,
    pub local_id: usize,
}

impl NuxMachineScenePathSegment {
    /// `segment` as the engine's, without its row key. None for a host's
    /// local id past what the engine's segment holds.
    pub fn of(segment: &Segment) -> Option<NuxMachineScenePathSegment> {
        Some(NuxMachineScenePathSegment { artboard_global_id: segment.artboard, local_id: usize::try_from(segment.host).ok()? })
    }

    /// The segment as the scene driver reads it, through no row. A host
    /// past what a local id of the records can be is one no table holds,
    /// so the report is not heard.
    pub fn read(&self) -> Segment {
        Segment { artboard: self.artboard_global_id, host: u32::try_from(self.local_id).unwrap_or(u32::MAX), key: None }
    }
}

/// The engine's `NuxByteView`: a run of bytes, read during the call only.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NuxMachineBytes {
    pub data: *const u8,
    pub len: usize,
}

impl NuxMachineBytes {
    /// A view of `bytes`, valid while they stay where they are.
    pub fn of(bytes: &[u8]) -> NuxMachineBytes {
        NuxMachineBytes { data: bytes.as_ptr(), len: bytes.len() }
    }
}

/// The engine's `NuxSceneRowKey`: the row a path goes through in the keyed
/// list whose host is `host_local_id` in the artboard `artboard_global_id`,
/// by its key's bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NuxMachineSceneRowKey {
    pub artboard_global_id: u32,
    pub host_local_id: usize,
    pub key: NuxMachineBytes,
}

/// The engine's `NuxSceneObject`: one object by its local id in the
/// artboard `path` leads to, the engine's own segments; an empty path is
/// the player's root artboard. The row keys name the rows of the keyed
/// lists on the path, in path order. `object_kind` is 0 or
/// `NUX_SCENE_COMMAND_OBJECT_LOADED` (1) for a loaded object named by
/// `local_id`, or `NUX_SCENE_COMMAND_OBJECT_ID` (2) for an object a batch
/// of commands created named by `created_id`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NuxMachineSceneObject {
    pub struct_size: u32,
    pub local_id: usize,
    pub path: *const NuxMachineScenePathSegment,
    pub path_len: usize,
    pub row_keys: *const NuxMachineSceneRowKey,
    pub row_key_count: usize,
    pub created_id: u64,
    pub object_kind: u32,
}
