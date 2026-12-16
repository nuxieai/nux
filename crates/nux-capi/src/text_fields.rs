//! What a host needs to draw an engine text field as the platform's own,
//! read from a step: its look and its text.

use super::player_driver::{
    NUX_SCENE_OBJECT_FIELDS, NUX_SCENE_OBJECT_MIN_SIZE, SceneObjectFieldPlace, read_scene_object,
    scene_object_align,
};
use super::*;
use nux::page_player::SceneObject;

/// The most fields one read takes.
const NUX_PLAYER_TEXT_FIELDS_MAX: usize = 4096;

/// The most bytes one text copy gives.
const NUX_PLAYER_SCENE_TEXT_MAX: usize = 1024 * 1024;

/// One field to read: an engine text input and, when `has_placeholder`
/// is 1, the text that shows its placeholder.
///
/// The record holds two `NuxSceneObject`s by value, so it is not
/// append-only: a field appended to `NuxSceneObject` moves
/// `has_placeholder` and `placeholder`. The record is read as C lays it out
/// from the header the host was built against, found from its own
/// `struct_size` alone: `field` follows `struct_size` at the scene object's
/// alignment, `has_placeholder` follows `field`, `placeholder` follows it at
/// that alignment, and the record ends at a whole number of it, so a record
/// size gives one size of `NuxSceneObject`, `sizeof(NuxSceneObject)` in that
/// header. A record size that gives none is INVALID_STRUCT_SIZE.
/// `field.struct_size` must be that size, and so must
/// `placeholder.struct_size` when `has_placeholder` is 1, or
/// INVALID_STRUCT_SIZE. Padding is never read. Initialize every
/// `struct_size` to its `sizeof`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NuxTextFieldObjects {
    pub struct_size: u32,
    pub field: NuxSceneObject,
    pub has_placeholder: u32,
    pub placeholder: NuxSceneObject,
}

/// Where a host's `NuxTextFieldObjects` holds its parts, as C lays the
/// record out around scene objects `object_size` bytes long (the record's
/// doc).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RecordLayout {
    pub(crate) field: usize,
    pub(crate) has_placeholder: usize,
    pub(crate) placeholder: usize,
    pub(crate) size: usize,
}

impl RecordLayout {
    /// The layout around scene objects `object_size` bytes long: none when
    /// that is below the first size a scene object had or not a whole
    /// number of its alignment, or the layout would not fit in memory.
    pub(crate) fn of(object_size: usize) -> Option<Self> {
        Self::of_in(
            &NUX_SCENE_OBJECT_FIELDS,
            NUX_SCENE_OBJECT_MIN_SIZE,
            object_size,
        )
    }

    /// The layout of a record `size` bytes long, and the size of the scene
    /// objects it holds, worked out from `size` alone: no byte of the
    /// record is read. None when no layout gives that size, or two do.
    pub(crate) fn of_record(size: usize) -> Option<(Self, usize)> {
        let mut found =
            Self::candidates_in(&NUX_SCENE_OBJECT_FIELDS, NUX_SCENE_OBJECT_MIN_SIZE, size);
        match (found.next(), found.next()) {
            (Some(layout), None) => Some(layout),
            _ => None,
        }
    }

    /// `of` for a scene object laid out as `fields`, whose first size was
    /// `first_size`. The tests use it to stand for targets other than this
    /// one.
    pub(crate) fn of_in(
        fields: &[SceneObjectFieldPlace],
        first_size: usize,
        object_size: usize,
    ) -> Option<Self> {
        let align = scene_object_align(fields, object_size);
        if object_size < first_size || !object_size.is_multiple_of(align) {
            return None;
        }
        let flag = std::mem::size_of::<u32>();
        let field = flag.checked_next_multiple_of(align)?;
        let has_placeholder = field.checked_add(object_size)?;
        let placeholder = has_placeholder
            .checked_add(flag)?
            .checked_next_multiple_of(align)?;
        let size = placeholder
            .checked_add(object_size)?
            .checked_next_multiple_of(align.max(std::mem::align_of::<u32>()))?;
        Some(Self {
            field,
            has_placeholder,
            placeholder,
            size,
        })
    }

    /// Each layout a record `size` bytes long can have around scene objects
    /// laid out as `fields`, one for each place its field can sit, with the
    /// scene object size it holds. Only `size` is used.
    ///
    /// The field sits at `4` rounded up to the scene object's alignment.
    /// Every part of the record is a whole number of that alignment, and
    /// the gap before `placeholder` is the same as the gap before `field`,
    /// so a record is two halves of that gap and a scene object, and the
    /// scene object is `size / 2 - field` bytes. That size is kept only when
    /// `of_in` lays it out with the field in that place and the record
    /// exactly `size` bytes, so the arithmetic only finds the candidate and
    /// `of_in` decides it.
    ///
    /// On every kind of target a host builds for (64-bit, and 32-bit with a
    /// u64 aligned to 8 or to 4), at most one place survives for any size,
    /// and the record sizes of every header (first size, path, row keys,
    /// created id) each find their own scene object: no size has two
    /// layouts. A test checks this for every size up to four times the
    /// largest record.
    pub(crate) fn candidates_in(
        fields: &[SceneObjectFieldPlace],
        first_size: usize,
        size: usize,
    ) -> impl Iterator<Item = (Self, usize)> + '_ {
        let field_at = |align: usize| std::mem::size_of::<u32>().checked_next_multiple_of(align);
        fields
            .iter()
            .enumerate()
            // One try for each place the field can sit, however many
            // alignments put it there.
            .filter(move |(index, place)| {
                fields.get(..*index).is_some_and(|earlier_fields| {
                    !earlier_fields
                        .iter()
                        .any(|earlier| field_at(earlier.align) == field_at(place.align))
                })
            })
            .filter_map(move |(_, place)| {
                let field = field_at(place.align)?;
                let object_size = (size / 2).checked_sub(field)?;
                Self::of_in(fields, first_size, object_size)
                    .filter(|layout| layout.field == field && layout.size == size)
                    .map(|layout| (layout, object_size))
            })
    }
}

/// The objects the host's record at `record`, `size` bytes long, names:
/// its field, and its placeholder when `has_placeholder` is 1. The layout,
/// and the size of the scene objects in it, come from `size` alone
/// (`RecordLayout::of_record`), before any byte is read. Only then is the
/// field's `struct_size` read, from where that layout puts it, and it must
/// be the size the layout holds. Padding is never read.
///
/// # Safety
/// `record` points to `size` readable bytes, aligned for a `u32`.
unsafe fn read_record(
    record: *const u8,
    size: usize,
) -> Result<(SceneObject, Option<SceneObject>), NuxStatus> {
    let (layout, object_size) =
        RecordLayout::of_record(size).ok_or(NuxStatus::InvalidStructSize)?;
    let u32_at = |offset: usize| unsafe { record.add(offset).cast::<u32>().read() };
    if usize::try_from(u32_at(layout.field)).ok() != Some(object_size) {
        return Err(NuxStatus::InvalidStructSize);
    }
    let object_at = |offset: usize| unsafe { record.add(offset).cast::<NuxSceneObject>() };
    let field = unsafe { read_scene_object(object_at(layout.field)) }?;
    let placeholder = match u32_at(layout.has_placeholder) {
        0 => None,
        1 => {
            if usize::try_from(u32_at(layout.placeholder)).ok() != Some(object_size) {
                return Err(NuxStatus::InvalidStructSize);
            }
            Some(unsafe { read_scene_object(object_at(layout.placeholder)) }?)
        }
        _ => return Err(NuxStatus::InvalidArgument),
    };
    Ok((field, placeholder))
}

/// The first size `NuxTextFieldLook` had, which a host's looks are at
/// least.
const NUX_TEXT_FIELD_LOOK_MIN_SIZE: usize =
    std::mem::offset_of!(NuxTextFieldLook, placeholder_length) + std::mem::size_of::<usize>();

/// A text field's look, copied out of a step. Colors are ARGB.
/// `font_asset` is the index, in the file's assets, of the font it draws
/// with, a font binding's choice included, or UINT32_MAX when it draws
/// with none. `font_from_host` is 1 when the font that draws was given by
/// the host and has no index in the file's assets; `font_asset` is then
/// UINT32_MAX. `has_weight` is 0 when its style sets no `wght`. `align`
/// is 0 left, 1 right, 2 center. `max_characters` is 0 for no limit; a
/// field in CSS content counts it in UTF-16 code units, as the web's
/// `maxlength` does, and one made in Rive in code points.
/// `value_length` and `placeholder_length` are UTF-8 bytes, for
/// `nux_player_scene_text_copy`. Canonical 0/1 flags.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NuxTextFieldLook {
    pub struct_size: u32,
    pub render_revision: u64,
    pub font_asset: u32,
    pub font_from_host: u32,
    pub font_size: f32,
    pub has_weight: u32,
    pub weight: f32,
    pub letter_spacing: f32,
    pub color: u32,
    pub has_placeholder: u32,
    pub placeholder_color: u32,
    pub align: u32,
    pub obscured: u32,
    pub max_characters: u32,
    pub disabled: u32,
    pub value_length: usize,
    pub placeholder_length: usize,
}

/// Read `count` fields' looks from the state named by `step`, in order,
/// into `out`, as `nux_player_island_frames` reads boxes: the step must
/// be this player's and name its current render revision, or
/// HANDLE_MISMATCH. NOT_FOUND when an object names nothing,
/// INVALID_ARGUMENT when a field is not a text input or a placeholder
/// is not a text. Both arrays step by the `struct_size` their first element
/// carries, as `nux_player_island_frames`'s do: every element must carry
/// it, a record must be laid out as its doc says and a look be at least its
/// struct's first size, or INVALID_STRUCT_SIZE; a look is written up to
/// the smaller of its size and this runtime's. `out` is written only when
/// every field reads. Changes nothing in the scene.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_text_fields(
    player: *const NuxPlayer,
    step: *const NuxPlayerStepResult,
    fields: *const NuxTextFieldObjects,
    count: usize,
    out: *mut NuxTextFieldLook,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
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
        if step.status != NuxStatus::Ok
            || !step
                .occurrence
                .upgrade()
                .is_some_and(|owner| Rc::ptr_eq(&owner, &player.artboard))
            || step.scheduling.render_revision == 0
            || step.scheduling.render_revision != player.artboard.render_revision.get()
        {
            return NuxStatus::HandleMismatch;
        }
        if count > NUX_PLAYER_TEXT_FIELDS_MAX {
            return NuxStatus::LimitExceeded;
        }
        if count == 0 {
            return NuxStatus::Ok;
        }
        if fields.is_null() || out.is_null() {
            return NuxStatus::NullArgument;
        }
        // Each array steps by the size its first element carries.
        let minimum =
            RecordLayout::of(NUX_SCENE_OBJECT_MIN_SIZE).map_or(usize::MAX, |layout| layout.size);
        let field_stride = match unsafe { sized_array_stride(fields, count, minimum) } {
            Ok(stride) => stride,
            Err(status) => return status,
        };
        let out_stride = match unsafe {
            sized_array_stride(out.cast_const(), count, NUX_TEXT_FIELD_LOOK_MIN_SIZE)
        } {
            Ok(stride) => stride,
            Err(status) => return status,
        };
        let mut objects = Vec::with_capacity(count);
        for index in 0..count {
            let record = unsafe { sized_array_element(fields, field_stride, index) };
            match unsafe { read_record(record.cast(), field_stride) } {
                Ok(read) => objects.push(read),
                Err(status) => return status,
            }
        }
        let mut looks = Vec::with_capacity(count);
        if let Some(engine_cell) = player.artboard.engine.as_ref() {
            let Ok(engine) = engine_cell.try_borrow() else {
                return NuxStatus::ReentrantCall;
            };
            for (field, placeholder) in &objects {
                let Some(field_ref) = super::engine_backend::scene_object_to_engine_ref(field)
                else {
                    return NuxStatus::NotFound;
                };
                let ph_ref = match placeholder.as_ref() {
                    None => None,
                    Some(ph) => match super::engine_backend::scene_object_to_engine_ref(ph) {
                        Some(r) => Some(r),
                        None => return NuxStatus::NotFound,
                    },
                };
                let look = match engine.player.scene.text_field_look(field_ref, ph_ref) {
                    Ok(look) => look,
                    Err(nux::engine::EngineTextFieldError::NotFound) => {
                        return NuxStatus::NotFound;
                    }
                    Err(
                        nux::engine::EngineTextFieldError::NotATextInput
                        | nux::engine::EngineTextFieldError::NotAText
                        | nux::engine::EngineTextFieldError::NotText,
                    ) => return NuxStatus::InvalidArgument,
                };
                if ![
                    look.font_size,
                    look.weight.unwrap_or(0.0),
                    look.letter_spacing,
                ]
                .iter()
                .all(|number| number.is_finite())
                {
                    return NuxStatus::RuntimeError;
                }
                looks.push(NuxTextFieldLook {
                    struct_size: std::mem::size_of::<NuxTextFieldLook>() as u32,
                    render_revision: step.scheduling.render_revision,
                    font_asset: look.font_asset.unwrap_or(u32::MAX),
                    font_from_host: u32::from(look.font_from_host),
                    font_size: look.font_size,
                    has_weight: u32::from(look.weight.is_some()),
                    weight: look.weight.unwrap_or(0.0),
                    letter_spacing: look.letter_spacing,
                    color: look.color,
                    has_placeholder: u32::from(look.placeholder_color.is_some()),
                    placeholder_color: look.placeholder_color.unwrap_or(0),
                    align: look.align,
                    obscured: u32::from(look.obscured),
                    max_characters: look.max_characters,
                    disabled: u32::from(look.disabled),
                    value_length: look.value_len,
                    placeholder_length: look.placeholder_len,
                });
            }
        } else {
            {
                return NuxStatus::NotFound;
            }
        }
        // Every element's size was checked above, so no write is refused.
        for (index, look) in looks.iter().enumerate() {
            let at = unsafe { sized_array_element(out.cast_const(), out_stride, index) };
            if let Err(status) =
                unsafe { write_caller_struct(at.cast_mut(), look, NUX_TEXT_FIELD_LOOK_MIN_SIZE) }
            {
                return status;
            }
        }
        NuxStatus::Ok
    })
}

/// Copy the words `object` holds in the state named by `step`, a text
/// input's text or a text's, as UTF-8 with no terminator, into `buffer`,
/// as `nux_player_field_string_copy` copies: `*out_length` is the length
/// it needs; a null `buffer` with `capacity` 0 asks for it;
/// LIMIT_EXCEEDED copies nothing when `capacity` is short or the text is
/// over 1 MiB. A password's text is copied too: the host shows it in a
/// secure field and must never log it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_scene_text_copy(
    player: *const NuxPlayer,
    step: *const NuxPlayerStepResult,
    object: *const NuxSceneObject,
    buffer: *mut u8,
    capacity: usize,
    out_length: *mut usize,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_length.is_null() || (buffer.is_null() && capacity != 0) {
            return NuxStatus::NullArgument;
        }
        unsafe {
            *out_length = 0;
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
        if step.status != NuxStatus::Ok
            || !step
                .occurrence
                .upgrade()
                .is_some_and(|owner| Rc::ptr_eq(&owner, &player.artboard))
            || step.scheduling.render_revision == 0
            || step.scheduling.render_revision != player.artboard.render_revision.get()
        {
            return NuxStatus::HandleMismatch;
        }
        let object = match unsafe { read_scene_object(object) } {
            Ok(object) => object,
            Err(status) => return status,
        };
        let text = if let Some(engine_cell) = player.artboard.engine.as_ref() {
            let Ok(engine) = engine_cell.try_borrow() else {
                return NuxStatus::ReentrantCall;
            };
            let Some(obj_ref) = super::engine_backend::scene_object_to_engine_ref(&object) else {
                return NuxStatus::NotFound;
            };
            match engine.player.scene.scene_text(obj_ref) {
                Ok(text) => text,
                Err(nux::engine::EngineTextFieldError::NotFound) => return NuxStatus::NotFound,
                Err(_) => return NuxStatus::InvalidArgument,
            }
        } else {
            {
                return NuxStatus::NotFound;
            }
        };
        if text.len() > NUX_PLAYER_SCENE_TEXT_MAX {
            return NuxStatus::LimitExceeded;
        }
        unsafe {
            *out_length = text.len();
        }
        if buffer.is_null() && capacity == 0 {
            return NuxStatus::Ok;
        }
        if capacity < text.len() {
            return NuxStatus::LimitExceeded;
        }
        if !text.is_empty() {
            unsafe { ptr::copy_nonoverlapping(text.as_ptr(), buffer, text.len()) };
        }
        NuxStatus::Ok
    })
}

/// Step-named UTF-16 editing and composition state for one `TextInput`.
/// Canonical 0/1 flags for `focused`, `obscured`, and `has_marked`.
/// Initialize `struct_size` to `sizeof(NuxTextInputState)`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NuxTextInputState {
    pub struct_size: u32,
    pub render_revision: u64,
    pub focused: u32,
    pub obscured: u32,
    pub utf16_length: u32,
    pub selection_start: u32,
    pub selection_end: u32,
    pub has_marked: u32,
    pub marked_start: u32,
    pub marked_end: u32,
}

const NUX_TEXT_INPUT_STATE_MIN_SIZE: usize =
    std::mem::offset_of!(NuxTextInputState, marked_end) + std::mem::size_of::<u32>();

/// World-space rectangle for a `TextInput` caret or selection run, read from a step.
/// `writing_direction` is 0 for left-to-right and 1 for right-to-left.
/// `contains_start` and `contains_end` are canonical 0/1 flags.
/// Initialize `struct_size` to `sizeof(NuxTextInputRect)`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NuxTextInputRect {
    pub struct_size: u32,
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
    pub writing_direction: u32,
    pub contains_start: u32,
    pub contains_end: u32,
}

const NUX_TEXT_INPUT_RECT_MIN_SIZE: usize =
    std::mem::offset_of!(NuxTextInputRect, contains_end) + std::mem::size_of::<u32>();

fn text_input_step_is_current(player: &NuxPlayer, step: &NuxPlayerStepResult) -> bool {
    step.status == NuxStatus::Ok
        && step
            .occurrence
            .upgrade()
            .is_some_and(|owner| Rc::ptr_eq(&owner, &player.artboard))
        && step.scheduling.render_revision != 0
        && step.scheduling.render_revision == player.artboard.render_revision.get()
}

/// Read UTF-16 editing and composition state for `object` from the state named
/// by `step`. Stale or foreign steps return `HANDLE_MISMATCH`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_text_input_state(
    player: *const NuxPlayer,
    step: *const NuxPlayerStepResult,
    object: *const NuxSceneObject,
    out: *mut NuxTextInputState,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out.is_null() {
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
        if !text_input_step_is_current(player, step) {
            return NuxStatus::HandleMismatch;
        }
        let object = match unsafe { read_scene_object(object) } {
            Ok(object) => object,
            Err(status) => return status,
        };
        let Some(engine_cell) = player.artboard.engine.as_ref() else {
            return NuxStatus::NotFound;
        };
        let Ok(engine) = engine_cell.try_borrow() else {
            return NuxStatus::ReentrantCall;
        };
        let Some(obj_ref) = super::engine_backend::scene_object_to_engine_ref(&object) else {
            return NuxStatus::NotFound;
        };
        let state = match engine.player.scene.text_input_state(obj_ref) {
            Ok(state) => state,
            Err(nux::engine::EngineTextFieldError::NotFound) => return NuxStatus::NotFound,
            Err(_) => return NuxStatus::InvalidArgument,
        };
        let (Ok(utf16_length), Ok(selection_start), Ok(selection_end)) = (
            u32::try_from(state.utf16_length),
            u32::try_from(state.selection_start),
            u32::try_from(state.selection_end),
        ) else {
            return NuxStatus::LimitExceeded;
        };
        let (has_marked, marked_start, marked_end) = match state.marked {
            Some((ms, me)) => match (u32::try_from(ms), u32::try_from(me)) {
                (Ok(s), Ok(e)) => (1, s, e),
                _ => return NuxStatus::LimitExceeded,
            },
            None => (0, 0, 0),
        };
        let value = NuxTextInputState {
            struct_size: std::mem::size_of::<NuxTextInputState>() as u32,
            render_revision: step.scheduling.render_revision,
            focused: u32::from(state.focused),
            obscured: u32::from(state.obscured),
            utf16_length,
            selection_start,
            selection_end,
            has_marked,
            marked_start,
            marked_end,
        };
        unsafe { write_caller_struct(out, &value, NUX_TEXT_INPUT_STATE_MIN_SIZE) }
            .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

/// Read the world-space caret rectangle at `utf16_offset` inside `object` from
/// the state named by `step`. Stale or foreign steps return `HANDLE_MISMATCH`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_text_input_caret_rect(
    player: *const NuxPlayer,
    step: *const NuxPlayerStepResult,
    object: *const NuxSceneObject,
    utf16_offset: u32,
    out: *mut NuxTextInputRect,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out.is_null() {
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
        if !text_input_step_is_current(player, step) {
            return NuxStatus::HandleMismatch;
        }
        let object = match unsafe { read_scene_object(object) } {
            Ok(object) => object,
            Err(status) => return status,
        };
        let Some(engine_cell) = player.artboard.engine.as_ref() else {
            return NuxStatus::NotFound;
        };
        let Ok(engine) = engine_cell.try_borrow() else {
            return NuxStatus::ReentrantCall;
        };
        let Some(obj_ref) = super::engine_backend::scene_object_to_engine_ref(&object) else {
            return NuxStatus::NotFound;
        };
        let rect = match engine
            .player
            .scene
            .text_input_caret_rect(obj_ref, utf16_offset as usize)
        {
            Ok(rect) => rect,
            Err(nux::engine::EngineTextFieldError::NotFound) => return NuxStatus::NotFound,
            Err(_) => return NuxStatus::InvalidArgument,
        };
        if ![rect.min_x, rect.min_y, rect.max_x, rect.max_y]
            .iter()
            .all(|v| v.is_finite())
        {
            return NuxStatus::RuntimeError;
        }
        let value = NuxTextInputRect {
            struct_size: std::mem::size_of::<NuxTextInputRect>() as u32,
            min_x: rect.min_x,
            min_y: rect.min_y,
            max_x: rect.max_x,
            max_y: rect.max_y,
            writing_direction: rect.writing_direction,
            contains_start: u32::from(rect.contains_start),
            contains_end: u32::from(rect.contains_end),
        };
        unsafe { write_caller_struct(out, &value, NUX_TEXT_INPUT_RECT_MIN_SIZE) }
            .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

/// Read world-space selection rectangles for UTF-16 range `[start_utf16, end_utf16)`
/// inside `object` from the state named by `step`. `*out_total` is always written;
/// pass NULL `out` with `capacity == 0` to query the count. When `*out_total > capacity`,
/// returns `OK` without writing into `out`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_text_input_selection_rects(
    player: *const NuxPlayer,
    step: *const NuxPlayerStepResult,
    object: *const NuxSceneObject,
    start_utf16: u32,
    end_utf16: u32,
    out: *mut NuxTextInputRect,
    capacity: usize,
    out_total: *mut usize,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_total.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe {
            *out_total = 0;
        }
        if out.is_null() && capacity != 0 {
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
        if !text_input_step_is_current(player, step) {
            return NuxStatus::HandleMismatch;
        }
        let object = match unsafe { read_scene_object(object) } {
            Ok(object) => object,
            Err(status) => return status,
        };
        let Some(engine_cell) = player.artboard.engine.as_ref() else {
            return NuxStatus::NotFound;
        };
        let Ok(engine) = engine_cell.try_borrow() else {
            return NuxStatus::ReentrantCall;
        };
        let Some(obj_ref) = super::engine_backend::scene_object_to_engine_ref(&object) else {
            return NuxStatus::NotFound;
        };
        let rects = match engine.player.scene.text_input_selection_rects(
            obj_ref,
            start_utf16 as usize,
            end_utf16 as usize,
        ) {
            Ok(rects) => rects,
            Err(nux::engine::EngineTextFieldError::NotFound) => return NuxStatus::NotFound,
            Err(_) => return NuxStatus::InvalidArgument,
        };
        let mut out_rects = Vec::with_capacity(rects.len());
        for rect in &rects {
            if ![rect.min_x, rect.min_y, rect.max_x, rect.max_y]
                .iter()
                .all(|v| v.is_finite())
            {
                return NuxStatus::RuntimeError;
            }
            out_rects.push(NuxTextInputRect {
                struct_size: std::mem::size_of::<NuxTextInputRect>() as u32,
                min_x: rect.min_x,
                min_y: rect.min_y,
                max_x: rect.max_x,
                max_y: rect.max_y,
                writing_direction: rect.writing_direction,
                contains_start: u32::from(rect.contains_start),
                contains_end: u32::from(rect.contains_end),
            });
        }
        unsafe {
            *out_total = out_rects.len();
        }
        if out_rects.is_empty() || out_rects.len() > capacity {
            return NuxStatus::Ok;
        }
        let stride = match unsafe {
            sized_array_stride(
                out.cast_const(),
                out_rects.len(),
                NUX_TEXT_INPUT_RECT_MIN_SIZE,
            )
        } {
            Ok(stride) => stride,
            Err(status) => return status,
        };
        for (index, rect) in out_rects.iter().enumerate() {
            let at = unsafe { sized_array_element(out.cast_const(), stride, index) };
            if let Err(status) =
                unsafe { write_caller_struct(at.cast_mut(), rect, NUX_TEXT_INPUT_RECT_MIN_SIZE) }
            {
                return status;
            }
        }
        NuxStatus::Ok
    })
}

/// Hit-test a world-space point `(x, y)` inside `object` from the state named by
/// `step`, writing the closest UTF-16 code-unit offset into `*out_utf16_offset`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_text_input_offset_at(
    player: *const NuxPlayer,
    step: *const NuxPlayerStepResult,
    object: *const NuxSceneObject,
    x: f32,
    y: f32,
    out_utf16_offset: *mut u32,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_utf16_offset.is_null() {
            return NuxStatus::NullArgument;
        }
        if !x.is_finite() || !y.is_finite() {
            return NuxStatus::InvalidArgument;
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
        if !text_input_step_is_current(player, step) {
            return NuxStatus::HandleMismatch;
        }
        let object = match unsafe { read_scene_object(object) } {
            Ok(object) => object,
            Err(status) => return status,
        };
        let Some(engine_cell) = player.artboard.engine.as_ref() else {
            return NuxStatus::NotFound;
        };
        let Ok(engine) = engine_cell.try_borrow() else {
            return NuxStatus::ReentrantCall;
        };
        let Some(obj_ref) = super::engine_backend::scene_object_to_engine_ref(&object) else {
            return NuxStatus::NotFound;
        };
        let offset = match engine.player.scene.text_input_offset_at(obj_ref, x, y) {
            Ok(offset) => offset,
            Err(nux::engine::EngineTextFieldError::NotFound) => return NuxStatus::NotFound,
            Err(_) => return NuxStatus::InvalidArgument,
        };
        let Ok(offset_u32) = u32::try_from(offset) else {
            return NuxStatus::LimitExceeded;
        };
        unsafe {
            *out_utf16_offset = offset_u32;
        }
        NuxStatus::Ok
    })
}
