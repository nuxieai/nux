//! Single-source-of-truth nux-engine runtime backend for `nux-capi` (`nux_file_new_empty*`).
//!
//! Backed directly by `nux::engine::{EngineFile, EnginePlayer}` with zero
//! `mechanical_port` allocations.

use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr;
use std::rc::Rc;
use std::thread;

use nux::Factory;
use nux::engine::{
    ApplyError, BatchReceipt, DecodeProblem, EngineDriver, EngineDriverRound, EngineFile,
    EngineFocusInput, EngineInputChange, EnginePlayer, EnginePlayerEvent, EnginePointerEvent,
    EnginePressKind, EngineStepInput, EngineStepOutput, EngineTextEdit, EngineTextEditKind,
    EngineWriter, HbFont, ObjectRef as EngineObjectRef, ScriptEventPayload,
    SwipeDirection as EngineSwipe, VideoAssetEntry,
};
use nux::page_player::{
    CommandRefusal, FieldText, ObjectRef as LegacyObjectRef, SceneObject,
    SwipeDirection as LegacySwipe, SwipeReport,
};

use super::player_driver::{
    CommandOutcome, NUX_SCENE_COMMAND_OBJECT_ID, NUX_SCENE_COMMAND_OBJECT_LOADED,
    NUX_SCENE_COMMAND_REFUSAL_BUFFER, NUX_SCENE_COMMAND_REFUSAL_COMMAND,
    NUX_SCENE_COMMAND_REFUSAL_NONE, NUX_SCENE_COMMAND_REFUSAL_SCHEMA,
    NUX_SCENE_COMMAND_REFUSAL_TARGET, NuxPlayerDriverDriveFn, NuxPlayerDriverReleaseFn,
    NuxPlayerDriverReport, NuxPlayerDriverRound, NuxSceneCommandObject, NuxSceneWriter,
    WriterBackend,
};
use super::video::{NuxVideoInfo, NuxVideoInfoCallback};
use super::{
    HandleKind, NUX_PLAYER_EVENT_PROPERTY_KIND_BOOL, NUX_PLAYER_EVENT_PROPERTY_KIND_NUMBER,
    NUX_PLAYER_EVENT_PROPERTY_KIND_STRING, NUX_PLAYER_POINTER_KIND_DOWN,
    NUX_PLAYER_POINTER_KIND_EXIT, NUX_PLAYER_POINTER_KIND_MOVE, NUX_PLAYER_POINTER_KIND_UP,
    NuxByteView, NuxPlayerEventPropertyView, NuxPlayerPointerHit, NuxPlayerStep, NuxStatus,
    NuxStringView, OwnedPlayerPress, OwnedPlayerSwipe, borrowed_byte_slice, register_handle,
    remove_handle, status_code, with_utf8_view,
};

/// Convert a C ABI [`SceneObject`] into an [`EngineObjectRef`] on flat command-built nux-engine surfaces.
pub(crate) fn scene_object_to_engine_ref(obj: &SceneObject) -> Option<EngineObjectRef> {
    if !obj.path.is_empty() || !obj.rows.is_empty() {
        return None;
    }
    Some(match obj.object {
        LegacyObjectRef::Loaded(local) => EngineObjectRef::Loaded(local),
        LegacyObjectRef::Id(id) => EngineObjectRef::Id(id),
    })
}

/// nux-engine file state backing `nux_file_new_empty*` with zero
/// `mechanical_port` objects.
pub(crate) struct EngineFileBackend {
    pub(crate) engine: RefCell<EngineFile>,
    pub(crate) factory: Rc<RefCell<Box<dyn Factory>>>,
    #[cfg(feature = "scripting")]
    pub(crate) script_host: Rc<RefCell<nux::EngineScriptHost>>,
}

impl EngineFileBackend {
    pub(crate) fn new_empty(
        width: f32,
        height: f32,
        factory: Box<dyn Factory>,
    ) -> Result<Self, NuxStatus> {
        let engine =
            EngineFile::new_empty(width, height).map_err(|_| NuxStatus::InvalidArgument)?;
        Ok(Self {
            engine: RefCell::new(engine),
            factory: Rc::new(RefCell::new(factory)),
            #[cfg(feature = "scripting")]
            script_host: Rc::new(RefCell::new(nux::EngineScriptHost::new())),
        })
    }

    pub(crate) fn register_font(&self, name: &str, bytes: &[u8]) -> Result<(u32, bool), NuxStatus> {
        if name.is_empty() || bytes.is_empty() {
            return Err(NuxStatus::InvalidArgument);
        }
        let font = HbFont::decode(bytes).ok_or(NuxStatus::ImportError)?;
        Ok(self.engine.borrow_mut().register_font(name, font))
    }

    pub(crate) fn register_image(
        &self,
        name: &str,
        bytes: &[u8],
        width: f32,
        height: f32,
    ) -> Result<(u32, bool), NuxStatus> {
        if name.is_empty() {
            return Err(NuxStatus::InvalidArgument);
        }
        if bytes.is_empty() {
            if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
                return Err(NuxStatus::InvalidArgument);
            }
            return Ok(self
                .engine
                .borrow_mut()
                .register_image_placeholder(name, width, height));
        }
        let decoded = self
            .factory
            .borrow_mut()
            .decode_image(bytes)
            .map_err(|_| NuxStatus::ImportError)?;
        if decoded.width() == 0 || decoded.height() == 0 {
            return Err(NuxStatus::ImportError);
        }
        Ok(self
            .engine
            .borrow_mut()
            .register_image_sized(name, Rc::from(decoded), width, height))
    }

    pub(crate) fn register_video(
        &self,
        name: &str,
        bytes: Option<&[u8]>,
        source_key: &str,
        content_type: &str,
        width: f32,
        height: f32,
    ) -> Result<(u32, bool), NuxStatus> {
        if name.is_empty()
            || source_key.is_empty()
            || !width.is_finite()
            || !height.is_finite()
            || width < 0.0
            || height < 0.0
        {
            return Err(NuxStatus::InvalidArgument);
        }
        let entry = VideoAssetEntry {
            asset_id: u32::MAX,
            source_key: source_key.to_owned(),
            content_type: content_type.to_owned(),
            duration: 0.0,
            width,
            height,
            encoded_bytes: bytes.map(|b| b.to_vec()),
        };
        Ok(self.engine.borrow_mut().register_video(name, entry))
    }

    #[allow(dead_code)]
    pub(crate) fn register_script(
        &self,
        name: &str,
        bytes: &[u8],
    ) -> Result<(u32, bool), NuxStatus> {
        if name.is_empty() || bytes.is_empty() {
            return Err(NuxStatus::InvalidArgument);
        }
        #[cfg(feature = "scripting")]
        {
            let mut factory = self.factory.borrow_mut();
            self.script_host
                .borrow_mut()
                .register_script(name, bytes, factory.as_mut())
                .map_err(|_| NuxStatus::ImportError)?;
        }
        #[cfg(not(feature = "scripting"))]
        if !nux::engine::ScriptTable::validate_bytecode(bytes) {
            return Err(NuxStatus::ImportError);
        }
        Ok(self
            .engine
            .borrow_mut()
            .register_script(name, bytes.to_vec()))
    }

    /// # Safety
    /// Setting `authorize_native_shader = true` asserts that `bytes` were produced
    /// by a trusted exporter for this exact target platform.
    pub(crate) unsafe fn register_shader(
        &self,
        name: &str,
        bytes: &[u8],
        authorize_native_shader: bool,
    ) -> Result<(u32, bool), NuxStatus> {
        if name.is_empty() || bytes.is_empty() {
            return Err(NuxStatus::InvalidArgument);
        }
        #[cfg(feature = "scripting")]
        {
            // SAFETY: caller forwarded explicit native-shader authority from
            // `register_shader_with_authority_unguarded`.
            unsafe {
                self.script_host
                    .borrow_mut()
                    .register_shader(name, bytes, authorize_native_shader)
            }
            .map_err(|_| NuxStatus::ImportError)?;
        }
        #[cfg(not(feature = "scripting"))]
        {
            let _ = authorize_native_shader;
            // Validate enveloped RSTB magic: leading version byte 0 + 0x5253_5442u32 LE ("BTSR").
            let Some(&[0, m0, m1, m2, m3, ..]) = bytes.get(..11) else {
                return Err(NuxStatus::ImportError);
            };
            let magic = u32::from_le_bytes([m0, m1, m2, m3]);
            if magic != 0x5253_5442 {
                return Err(NuxStatus::ImportError);
            }
        }
        let provenance = if authorize_native_shader {
            // SAFETY: caller forwarded explicit native-shader authority from
            // `register_shader_with_authority_unguarded`.
            unsafe {
                nux::render_api::GpuCanvasShaderProvenance::for_verified_artifact_bytes_unchecked(
                    bytes,
                )
            }
        } else {
            None
        };
        Ok(self.engine.borrow_mut().register_shader_with_provenance(
            name,
            bytes.to_vec(),
            provenance,
        ))
    }

    pub(crate) fn register_model3d(
        &self,
        name: &str,
        bytes: &[u8],
    ) -> Result<(u32, bool), NuxStatus> {
        if name.is_empty() || bytes.is_empty() {
            return Err(NuxStatus::InvalidArgument);
        }
        self.engine
            .borrow_mut()
            .register_model3d_validated(name, bytes)
            .map_err(|_| NuxStatus::ImportError)
    }

    #[allow(dead_code)]
    pub(crate) fn register_model3d_with_id(
        &self,
        asset_id: u32,
        name: &str,
        bytes: &[u8],
    ) -> Result<(u32, bool), NuxStatus> {
        if bytes.is_empty() {
            return Err(NuxStatus::InvalidArgument);
        }
        self.engine
            .borrow_mut()
            .register_model3d_validated_with_id(asset_id, name, bytes)
            .map_err(|_| NuxStatus::ImportError)
    }

    pub(crate) fn register_empty_artboard(
        &self,
        name: &str,
        width: f32,
        height: f32,
    ) -> Result<(usize, bool), NuxStatus> {
        if name.is_empty()
            || !width.is_finite()
            || !height.is_finite()
            || width < 0.0
            || height < 0.0
        {
            return Err(NuxStatus::InvalidArgument);
        }
        let mut engine = self.engine.borrow_mut();
        if let Some(existing) = engine.artboard_index_by_name(name) {
            return Ok((existing, false));
        }
        let idx = engine
            .add_empty_artboard(name, width, height)
            .map_err(|_| NuxStatus::InvalidArgument)?;
        Ok((idx, true))
    }

    pub(crate) fn commit_artboard_instance(
        &self,
        artboard_index: usize,
        occ: &EngineOccurrence,
    ) -> bool {
        let batches = occ.player.recorded_batches().to_vec();
        self.engine
            .borrow_mut()
            .commit_artboard_batches(artboard_index, batches)
    }

    pub(crate) fn instantiate(&self, artboard_index: usize) -> Result<EngineOccurrence, NuxStatus> {
        #[cfg(feature = "scripting")]
        let script_backend: Option<Box<dyn nux::engine::ExternalScriptBackend>> = Some(Box::new(
            nux::EngineScriptBackend::new(Rc::clone(&self.script_host), Rc::clone(&self.factory)),
        ));
        #[cfg(not(feature = "scripting"))]
        let script_backend = None;
        let player = self
            .engine
            .borrow()
            .instantiate_with_script_backend(artboard_index, script_backend)
            .map_err(|_| NuxStatus::InvalidArgument)?;
        Ok(EngineOccurrence {
            player,
            factory: Rc::clone(&self.factory),
            semantics_enabled: false,
            semantic_version: 1,
            last_pointer_timestamps: std::collections::HashMap::new(),
        })
    }
}

/// Live nux-engine scene occurrence shared by `NuxArtboardInstance` and `NuxPlayer`.
pub(crate) struct EngineOccurrence {
    pub(crate) player: EnginePlayer,
    pub(crate) factory: Rc<RefCell<Box<dyn Factory>>>,
    pub(crate) semantics_enabled: bool,
    pub(crate) semantic_version: u64,
    pub(crate) last_pointer_timestamps: std::collections::HashMap<u64, u32>,
}

impl EngineOccurrence {
    pub(crate) fn draw_with_renderer(&mut self, renderer: &mut dyn nux::Renderer) {
        let mut factory = self.factory.borrow_mut();
        let _ = self.player.draw(renderer, factory.as_mut());
    }

    pub(crate) fn visit_videos(
        &self,
        callback: NuxVideoInfoCallback,
        user_data: *mut c_void,
    ) -> Result<(), NuxStatus> {
        let Some(callback) = callback else {
            return Err(NuxStatus::NullArgument);
        };
        for (vid, entry) in self.player.scene.videos.live_videos() {
            if self
                .player
                .scene
                .tree
                .any_in_ancestry_has_flag(entry.node, nux::engine::NodeFlags::ASLEEP)
            {
                continue;
            }
            let asset = self.player.scene.videos.asset(entry.asset_id);
            let source_key = asset.map_or("", |a| a.source_key.as_str());
            let content_type = asset.map_or("", |a| a.content_type.as_str());
            let embedded = asset.and_then(|a| a.encoded_bytes.as_deref());
            let component_name = self.player.scene.node_name(entry.node).unwrap_or("");
            let info = NuxVideoInfo {
                struct_size: u32::try_from(std::mem::size_of::<NuxVideoInfo>()).unwrap_or(u32::MAX),
                component_id: vid.as_usize(),
                asset_id: entry.asset_id,
                generation: entry.seek_generation,
                state: entry.state as u32,
                position_seconds: entry.position,
                volume: entry.volume,
                rate: entry.playback_rate,
                muted: u32::from(entry.muted),
                wants_play: u32::from(entry.wants_play()),
                audio_policy: entry.audio_policy,
                source_key: NuxStringView {
                    data: source_key.as_ptr().cast(),
                    len: source_key.len(),
                },
                content_type: NuxStringView {
                    data: content_type.as_ptr().cast(),
                    len: content_type.len(),
                },
                embedded_bytes: NuxByteView {
                    data: embedded.map_or(ptr::null(), |b| b.as_ptr()),
                    len: embedded.map_or(0, |b| b.len()),
                },
                component_name: NuxStringView {
                    data: component_name.as_ptr().cast(),
                    len: component_name.len(),
                },
                priority: entry.priority,
                readiness: entry.readiness,
                source_artboard_index: 0,
                source_component_id: vid.as_usize(),
            };
            super::with_platform_callback(|| unsafe { callback(user_data, &info) });
        }
        Ok(())
    }
}

/// C-ABI host driver adapter implementing [`EngineDriver`] for nux-engine players.
pub(crate) struct EngineCDriver {
    pub(crate) context: *mut c_void,
    pub(crate) drive: NuxPlayerDriverDriveFn,
    pub(crate) release: Option<NuxPlayerDriverReleaseFn>,
}

impl Drop for EngineCDriver {
    fn drop(&mut self) {
        if let Some(release) = self.release {
            unsafe { release(self.context) };
        }
    }
}

pub(crate) fn build_driver_prop_storage(
    events: &[EnginePlayerEvent],
) -> Vec<Vec<NuxPlayerEventPropertyView>> {
    const PAYLOAD_PROP_NAME: &[u8] = b"payload";
    const SCROLL_INDEX_PROP_NAME: &[u8] = b"index";
    let mut prop_storage: Vec<Vec<NuxPlayerEventPropertyView>> =
        Vec::with_capacity(events.len());
    for ev in events {
        let props = match ev {
            EnginePlayerEvent::ScriptEvent(sev) => match &sev.payload {
                ScriptEventPayload::None => Vec::new(),
                ScriptEventPayload::Number(n) => vec![NuxPlayerEventPropertyView {
                    struct_size: u32::try_from(
                        std::mem::size_of::<NuxPlayerEventPropertyView>(),
                    )
                    .unwrap_or(u32::MAX),
                    kind: NUX_PLAYER_EVENT_PROPERTY_KIND_NUMBER,
                    name: NuxStringView {
                        data: PAYLOAD_PROP_NAME.as_ptr().cast(),
                        len: PAYLOAD_PROP_NAME.len(),
                    },
                    number_value: *n as f32,
                    ..NuxPlayerEventPropertyView::default()
                }],
                ScriptEventPayload::Bool(b) => vec![NuxPlayerEventPropertyView {
                    struct_size: u32::try_from(
                        std::mem::size_of::<NuxPlayerEventPropertyView>(),
                    )
                    .unwrap_or(u32::MAX),
                    kind: NUX_PLAYER_EVENT_PROPERTY_KIND_BOOL,
                    name: NuxStringView {
                        data: PAYLOAD_PROP_NAME.as_ptr().cast(),
                        len: PAYLOAD_PROP_NAME.len(),
                    },
                    bool_value: *b,
                    ..NuxPlayerEventPropertyView::default()
                }],
                ScriptEventPayload::String(s) => vec![NuxPlayerEventPropertyView {
                    struct_size: u32::try_from(
                        std::mem::size_of::<NuxPlayerEventPropertyView>(),
                    )
                    .unwrap_or(u32::MAX),
                    kind: NUX_PLAYER_EVENT_PROPERTY_KIND_STRING,
                    name: NuxStringView {
                        data: PAYLOAD_PROP_NAME.as_ptr().cast(),
                        len: PAYLOAD_PROP_NAME.len(),
                    },
                    string_value: NuxByteView {
                        data: if s.is_empty() {
                            ptr::null()
                        } else {
                            s.as_ptr()
                        },
                        len: s.len(),
                    },
                    ..NuxPlayerEventPropertyView::default()
                }],
            },
            EnginePlayerEvent::ScrollSnap(snap) => vec![NuxPlayerEventPropertyView {
                struct_size: u32::try_from(std::mem::size_of::<NuxPlayerEventPropertyView>())
                    .unwrap_or(u32::MAX),
                kind: NUX_PLAYER_EVENT_PROPERTY_KIND_NUMBER,
                name: NuxStringView {
                    data: SCROLL_INDEX_PROP_NAME.as_ptr().cast(),
                    len: SCROLL_INDEX_PROP_NAME.len(),
                },
                number_value: snap.index as f32,
                integer_value: u64::from(snap.index),
                ..NuxPlayerEventPropertyView::default()
            }],
            _ => Vec::new(),
        };
        prop_storage.push(props);
    }
    prop_storage
}

/// Marshal engine round events into C-ABI [`NuxPlayerDriverReport`] views.
///
/// Returned reports borrow directly from `events` and `prop_storage` (which
/// must have matching lengths); callers must keep both slices alive and
/// unmodified for as long as the returned reports are read.
pub(crate) fn build_driver_reports(
    events: &[EnginePlayerEvent],
    prop_storage: &[Vec<NuxPlayerEventPropertyView>],
) -> Vec<NuxPlayerDriverReport> {
    const EVENT_CORE_TYPE: u32 = nux::engine::motion::TYPE_EVENT as u32;
    const CHANGE_EVENT_NAME: &[u8] = b"change";
    const SUBMIT_EVENT_NAME: &[u8] = b"submit";
    const BLUR_EVENT_NAME: &[u8] = b"blur";
    const DISMISS_EVENT_NAME: &[u8] = b"dismiss";
    let mut reports: Vec<NuxPlayerDriverReport> = Vec::with_capacity(events.len());
    let mut reported_event_idx = 0usize;
    for (ev, props) in events.iter().zip(prop_storage.iter()) {
        match ev {
            EnginePlayerEvent::Reported(name) => {
                let idx = reported_event_idx;
                reported_event_idx = reported_event_idx.saturating_add(1);
                reports.push(NuxPlayerDriverReport {
                    struct_size: u32::try_from(std::mem::size_of::<NuxPlayerDriverReport>())
                        .unwrap_or(u32::MAX),
                    event_local_index: idx,
                    event_core_type: EVENT_CORE_TYPE,
                    name: NuxStringView {
                        data: name.as_ptr().cast(),
                        len: name.len(),
                    },
                    url: NuxStringView::default(),
                    target: NuxStringView::default(),
                    seconds_delay: 0.0,
                    has_source_artboard_global_id: false,
                    source_artboard_global_id: 0,
                    has_listener_target: false,
                    listener_target_local_id: 0,
                    path: ptr::null(),
                    path_len: 0,
                    list_items: ptr::null(),
                    list_item_count: 0,
                    properties: ptr::null(),
                    property_count: 0,
                    property_stride: std::mem::size_of::<NuxPlayerEventPropertyView>(),
                    row_keys: ptr::null(),
                    row_key_count: 0,
                    has_field_text: false,
                    field_text: NuxStringView::default(),
                    has_motion_ended: false,
                    motion_ended: 0,
                    has_created_target: false,
                    created_target_id: 0,
                });
            }
            EnginePlayerEvent::ScriptEvent(sev) => {
                let idx = reported_event_idx;
                reported_event_idx = reported_event_idx.saturating_add(1);
                let (
                    has_listener_target,
                    listener_target_local_id,
                    has_created_target,
                    created_target_id,
                ) = match sev.object {
                    Some(EngineObjectRef::Loaded(local)) => (true, local as usize, false, 0),
                    Some(EngineObjectRef::Id(cid)) => (false, 0, true, cid),
                    None => (false, 0, false, 0),
                };
                reports.push(NuxPlayerDriverReport {
                    struct_size: u32::try_from(std::mem::size_of::<NuxPlayerDriverReport>())
                        .unwrap_or(u32::MAX),
                    event_local_index: idx,
                    event_core_type: u32::from(nux::engine::scene3d::TYPE_SCENE3D_EVENT_SLOT),
                    name: NuxStringView {
                        data: if sev.name.is_empty() {
                            ptr::null()
                        } else {
                            sev.name.as_ptr().cast()
                        },
                        len: sev.name.len(),
                    },
                    url: NuxStringView::default(),
                    target: NuxStringView::default(),
                    seconds_delay: 0.0,
                    has_source_artboard_global_id: false,
                    source_artboard_global_id: 0,
                    has_listener_target,
                    listener_target_local_id,
                    path: ptr::null(),
                    path_len: 0,
                    list_items: ptr::null(),
                    list_item_count: 0,
                    properties: if props.is_empty() {
                        ptr::null()
                    } else {
                        props.as_ptr()
                    },
                    property_count: props.len(),
                    property_stride: std::mem::size_of::<NuxPlayerEventPropertyView>(),
                    row_keys: ptr::null(),
                    row_key_count: 0,
                    has_field_text: false,
                    field_text: NuxStringView::default(),
                    has_motion_ended: false,
                    motion_ended: 0,
                    has_created_target,
                    created_target_id,
                });
            }
            EnginePlayerEvent::Press(press) => {
                // Forward only custom text-field `Change` and `Submit` presses
                // through the player driver so `nux-machine` handles them in
                // the same frame. `Tap` and `Slide` flow via `step.presses` ->
                // `nux_machine_scene_press` / `nux_machine_scene_slide` and
                // must NOT be double-delivered here.
                let (name_bytes, has_field_text, field_text) = match press.kind {
                    EnginePressKind::Change => {
                        let Some(text) = press.text.as_deref() else {
                            continue;
                        };
                        (
                            CHANGE_EVENT_NAME,
                            true,
                            NuxStringView {
                                data: if text.is_empty() {
                                    ptr::null()
                                } else {
                                    text.as_ptr().cast()
                                },
                                len: text.len(),
                            },
                        )
                    }
                    EnginePressKind::Submit => (SUBMIT_EVENT_NAME, false, NuxStringView::default()),
                    EnginePressKind::Blur => (BLUR_EVENT_NAME, false, NuxStringView::default()),
                    EnginePressKind::Dismiss => (DISMISS_EVENT_NAME, false, NuxStringView::default()),
                    EnginePressKind::Tap | EnginePressKind::Slide => continue,
                };
                let (
                    has_listener_target,
                    listener_target_local_id,
                    has_created_target,
                    created_target_id,
                ) = match press.object {
                    Some(EngineObjectRef::Loaded(local)) => (true, local as usize, false, 0),
                    Some(EngineObjectRef::Id(cid)) => (false, 0, true, cid),
                    None => continue,
                };
                let idx = reported_event_idx;
                reported_event_idx = reported_event_idx.saturating_add(1);
                reports.push(NuxPlayerDriverReport {
                    struct_size: u32::try_from(std::mem::size_of::<NuxPlayerDriverReport>())
                        .unwrap_or(u32::MAX),
                    event_local_index: idx,
                    event_core_type: EVENT_CORE_TYPE,
                    name: NuxStringView {
                        data: name_bytes.as_ptr().cast(),
                        len: name_bytes.len(),
                    },
                    url: NuxStringView::default(),
                    target: NuxStringView::default(),
                    seconds_delay: 0.0,
                    has_source_artboard_global_id: false,
                    source_artboard_global_id: 0,
                    has_listener_target,
                    listener_target_local_id,
                    path: ptr::null(),
                    path_len: 0,
                    list_items: ptr::null(),
                    list_item_count: 0,
                    properties: ptr::null(),
                    property_count: 0,
                    property_stride: std::mem::size_of::<NuxPlayerEventPropertyView>(),
                    row_keys: ptr::null(),
                    row_key_count: 0,
                    has_field_text,
                    field_text,
                    has_motion_ended: false,
                    motion_ended: 0,
                    has_created_target,
                    created_target_id,
                });
            }
            EnginePlayerEvent::ScrollSnap(snap) => {
                // Forward snapped `<scroll>` index commits through the player
                // driver so `nux-machine` invokes `change(index)` in the same
                // frame with zero C-ABI struct changes.
                let (
                    has_listener_target,
                    listener_target_local_id,
                    has_created_target,
                    created_target_id,
                ) = match snap.object {
                    Some(EngineObjectRef::Loaded(local)) => (true, local as usize, false, 0),
                    Some(EngineObjectRef::Id(cid)) => (false, 0, true, cid),
                    None => continue,
                };
                let idx = reported_event_idx;
                reported_event_idx = reported_event_idx.saturating_add(1);
                reports.push(NuxPlayerDriverReport {
                    struct_size: u32::try_from(std::mem::size_of::<NuxPlayerDriverReport>())
                        .unwrap_or(u32::MAX),
                    event_local_index: idx,
                    event_core_type: u32::from(nux::engine::scroll::TYPE_SCROLL_CONSTRAINT),
                    name: NuxStringView {
                        data: CHANGE_EVENT_NAME.as_ptr().cast(),
                        len: CHANGE_EVENT_NAME.len(),
                    },
                    url: NuxStringView::default(),
                    target: NuxStringView::default(),
                    seconds_delay: 0.0,
                    has_source_artboard_global_id: false,
                    source_artboard_global_id: 0,
                    has_listener_target,
                    listener_target_local_id,
                    path: ptr::null(),
                    path_len: 0,
                    list_items: ptr::null(),
                    list_item_count: 0,
                    properties: if props.is_empty() {
                        ptr::null()
                    } else {
                        props.as_ptr()
                    },
                    property_count: props.len(),
                    property_stride: std::mem::size_of::<NuxPlayerEventPropertyView>(),
                    row_keys: ptr::null(),
                    row_key_count: 0,
                    has_field_text: false,
                    field_text: NuxStringView::default(),
                    has_motion_ended: false,
                    motion_ended: 0,
                    has_created_target,
                    created_target_id,
                });
            }
            _ => {}
        }
    }
    reports
}

impl EngineDriver for EngineCDriver {
    fn drive(
        &mut self,
        round: EngineDriverRound<'_>,
        writer: &mut EngineWriter<'_>,
    ) -> Result<(), String> {
        let prop_storage = build_driver_prop_storage(round.events);
        let reports = build_driver_reports(round.events, &prop_storage);
        let round_view = NuxPlayerDriverRound {
            struct_size: u32::try_from(std::mem::size_of::<NuxPlayerDriverRound>())
                .unwrap_or(u32::MAX),
            index: round.index,
            reports: if reports.is_empty() {
                ptr::null()
            } else {
                reports.as_ptr()
            },
            report_count: reports.len(),
            report_stride: std::mem::size_of::<NuxPlayerDriverReport>(),
        };
        let writer_ptr = Box::into_raw(Box::new(NuxSceneWriter {
            backend: WriterBackend::Engine(
                (writer as *mut EngineWriter<'_>).cast::<EngineWriter<'static>>(),
            ),
            outcomes: Vec::new(),
        }));
        register_handle(writer_ptr, HandleKind::SceneWriter, thread::current().id());
        let status = unsafe { (self.drive)(self.context, &round_view, writer_ptr) };
        let removed = remove_handle(writer_ptr, HandleKind::SceneWriter);
        unsafe { drop(Box::from_raw(writer_ptr)) };
        if let Err(err_status) = removed {
            return Err(format!(
                "player driver writer could not be closed: {}",
                status_code(err_status)
            ));
        }
        if status == NuxStatus::Ok {
            Ok(())
        } else {
            Err(format!("player driver returned {}", status_code(status)))
        }
    }
}

fn engine_ref_to_c_object(r: EngineObjectRef) -> NuxSceneCommandObject {
    match r {
        EngineObjectRef::Loaded(idx) => NuxSceneCommandObject {
            kind: NUX_SCENE_COMMAND_OBJECT_LOADED,
            reserved: 0,
            value: u64::from(idx),
        },
        EngineObjectRef::Id(id) => NuxSceneCommandObject {
            kind: NUX_SCENE_COMMAND_OBJECT_ID,
            reserved: 0,
            value: id,
        },
    }
}

pub(crate) struct EngineCommandApplyOutcome {
    pub(crate) status: NuxStatus,
    pub(crate) stored: CommandOutcome,
    pub(crate) refusal: u32,
    pub(crate) problem: u32,
    pub(crate) command_index: Option<usize>,
    pub(crate) byte_offset: Option<usize>,
    pub(crate) revision: u64,
    pub(crate) rebuilt: bool,
}

pub(crate) fn apply_engine_commands(
    writer: &mut EngineWriter<'_>,
    target: Result<SceneObject, CommandRefusal>,
    bytes: &[u8],
) -> EngineCommandApplyOutcome {
    let target = match target {
        Ok(t) => t,
        Err(refusal) => {
            let status = match refusal {
                CommandRefusal::Target(err) => super::player_driver::write_status_pub(err),
                CommandRefusal::Batch(_) | CommandRefusal::Buffer(_) => NuxStatus::InvalidArgument,
            };
            return EngineCommandApplyOutcome {
                status,
                stored: CommandOutcome {
                    reason: refusal.to_string(),
                    created: Vec::new(),
                    dropped: Vec::new(),
                    moved: Vec::new(),
                    played: Vec::new(),
                    ended: Vec::new(),
                },
                refusal: NUX_SCENE_COMMAND_REFUSAL_TARGET,
                problem: refusal.problem_code(),
                command_index: refusal.command_index(),
                byte_offset: refusal.byte_offset(),
                revision: 0,
                rebuilt: false,
            };
        }
    };
    if !target.path.is_empty() || !target.rows.is_empty() {
        return EngineCommandApplyOutcome {
            status: NuxStatus::NotFound,
            stored: CommandOutcome {
                reason: "nested artboard paths are not supported on nux-engine surfaces".to_owned(),
                created: Vec::new(),
                dropped: Vec::new(),
                moved: Vec::new(),
                played: Vec::new(),
                ended: Vec::new(),
            },
            refusal: NUX_SCENE_COMMAND_REFUSAL_TARGET,
            problem: 0,
            command_index: None,
            byte_offset: None,
            revision: 0,
            rebuilt: false,
        };
    }

    match writer.apply_command_buffer(bytes) {
        Ok(BatchReceipt {
            revision,
            structural_changed,
            created,
            dropped,
            moved,
            played,
            ended,
            ..
        }) => EngineCommandApplyOutcome {
            status: NuxStatus::Ok,
            stored: CommandOutcome {
                reason: String::new(),
                created,
                dropped: dropped.into_iter().map(engine_ref_to_c_object).collect(),
                moved: moved.into_iter().map(engine_ref_to_c_object).collect(),
                played,
                ended,
            },
            refusal: NUX_SCENE_COMMAND_REFUSAL_NONE,
            problem: 0,
            command_index: None,
            byte_offset: None,
            revision,
            rebuilt: structural_changed,
        },
        Err(ApplyError::Decode(err)) => {
            let refusal = if matches!(err.problem, DecodeProblem::SchemaMismatch { .. }) {
                NUX_SCENE_COMMAND_REFUSAL_SCHEMA
            } else {
                NUX_SCENE_COMMAND_REFUSAL_BUFFER
            };
            EngineCommandApplyOutcome {
                status: NuxStatus::InvalidArgument,
                stored: CommandOutcome {
                    reason: err.to_string(),
                    created: Vec::new(),
                    dropped: Vec::new(),
                    moved: Vec::new(),
                    played: Vec::new(),
                    ended: Vec::new(),
                },
                refusal,
                problem: err.problem.code(),
                command_index: err.command,
                byte_offset: Some(err.offset),
                revision: 0,
                rebuilt: false,
            }
        }
        Err(ApplyError::Batch(err)) => EngineCommandApplyOutcome {
            status: NuxStatus::InvalidArgument,
            stored: CommandOutcome {
                reason: err.to_string(),
                created: Vec::new(),
                dropped: Vec::new(),
                moved: Vec::new(),
                played: Vec::new(),
                ended: Vec::new(),
            },
            refusal: NUX_SCENE_COMMAND_REFUSAL_COMMAND,
            problem: err.problem.code(),
            command_index: Some(err.command),
            byte_offset: None,
            revision: 0,
            rebuilt: false,
        },
    }
}

pub(crate) struct EngineStepConverted {
    pub(crate) out: EngineStepOutput,
    pub(crate) pointer_results: Vec<NuxPlayerPointerHit>,
    pub(crate) taken_pointers: Vec<i32>,
    pub(crate) presses: Vec<OwnedPlayerPress>,
    pub(crate) swipes: Vec<OwnedPlayerSwipe>,
    pub(crate) presentation_drags: Vec<super::OwnedPlayerPresentationDrag>,
    pub(crate) focus_input_results: Vec<u32>,
    pub(crate) runtime_dirty: bool,
}

pub(crate) fn run_engine_step(
    occ: &mut EngineOccurrence,
    player_kind: super::NuxPlayerKind,
    motion_id: Option<u64>,
    step: &NuxPlayerStep,
) -> Result<EngineStepConverted, NuxStatus> {
    if !step.elapsed_seconds.is_finite() || step.elapsed_seconds < 0.0 {
        return Err(NuxStatus::InvalidArgument);
    }

    let mut input_changes = Vec::new();
    if step.input_count > 0 {
        if step.input_count > super::NUX_PLAYER_STEP_MAX_INPUTS {
            return Err(NuxStatus::LimitExceeded);
        }
        let slice = unsafe { super::borrowed_slice(step.inputs, step.input_count)? };
        let mut total_name_bytes = 0usize;
        for item in slice {
            if item.name.len > super::NUX_PLAYER_STEP_MAX_INPUT_NAME_BYTES {
                return Err(NuxStatus::LimitExceeded);
            }
            total_name_bytes = total_name_bytes
                .checked_add(item.name.len)
                .filter(|total| *total <= super::MAX_PLAYER_STEP_INPUT_NAME_BYTES_TOTAL)
                .ok_or(NuxStatus::LimitExceeded)?;
            let name = with_utf8_view(item.name, str::to_owned)?;
            if name.is_empty() {
                return Err(NuxStatus::InvalidArgument);
            }
            match item.kind {
                super::NUX_PLAYER_INPUT_KIND_BOOL => {
                    if item.bool_value > 1 {
                        return Err(NuxStatus::InvalidArgument);
                    }
                    input_changes.push(EngineInputChange::Bool {
                        name,
                        value: item.bool_value != 0,
                    });
                }
                super::NUX_PLAYER_INPUT_KIND_NUMBER => {
                    if !item.number_value.is_finite() {
                        return Err(NuxStatus::InvalidArgument);
                    }
                    input_changes.push(EngineInputChange::Number {
                        name,
                        value: item.number_value,
                    });
                }
                super::NUX_PLAYER_INPUT_KIND_TRIGGER => {
                    input_changes.push(EngineInputChange::Trigger { name });
                }
                _ => return Err(NuxStatus::InvalidArgument),
            }
        }
    }

    let mut pointer_events = Vec::new();
    let mut pointer_ids = Vec::new();
    let mut next_pointer_timestamps: Option<std::collections::HashMap<u64, u32>> = None;
    if step.pointer_count > 0 {
        if step.pointer_count > super::NUX_PLAYER_STEP_MAX_POINTERS {
            return Err(NuxStatus::LimitExceeded);
        }
        let slice = unsafe { super::borrowed_slice(step.pointers, step.pointer_count)? };
        let mut ts_map = occ.last_pointer_timestamps.clone();
        for ev in slice {
            if !ev.x.is_finite() || !ev.y.is_finite() {
                return Err(NuxStatus::InvalidArgument);
            }
            pointer_ids.push(ev.pointer_id);
            let ptr_key = u64::from(ev.pointer_id as u32);
            match ev.kind {
                NUX_PLAYER_POINTER_KIND_DOWN => {
                    if ev.timestamp_seconds.is_finite() {
                        ts_map.insert(ptr_key, ev.timestamp_seconds.to_bits());
                    }
                    pointer_events.push(EnginePointerEvent::Down {
                        x: ev.x,
                        y: ev.y,
                        pointer_id: ev.pointer_id,
                    });
                }
                NUX_PLAYER_POINTER_KIND_MOVE => {
                    let prev_ts = ts_map.get(&ptr_key).copied().map(f32::from_bits);
                    let dt = match prev_ts {
                        Some(prev)
                            if ev.timestamp_seconds.is_finite() && ev.timestamp_seconds > prev =>
                        {
                            ev.timestamp_seconds - prev
                        }
                        _ => 0.0,
                    };
                    if let Some(prev) = prev_ts
                        && ev.timestamp_seconds.is_finite()
                        && ev.timestamp_seconds >= prev
                    {
                        ts_map.insert(ptr_key, ev.timestamp_seconds.to_bits());
                    }
                    pointer_events.push(EnginePointerEvent::Move {
                        x: ev.x,
                        y: ev.y,
                        dt,
                        pointer_id: ev.pointer_id,
                    });
                }
                NUX_PLAYER_POINTER_KIND_UP => {
                    let prev_ts = ts_map.remove(&ptr_key).map(f32::from_bits);
                    let release_idle_dt = match prev_ts {
                        Some(prev)
                            if ev.timestamp_seconds.is_finite() && ev.timestamp_seconds > prev =>
                        {
                            ev.timestamp_seconds - prev
                        }
                        _ => 0.0,
                    };
                    pointer_events.push(EnginePointerEvent::UpWithIdle {
                        x: ev.x,
                        y: ev.y,
                        idle_dt: release_idle_dt,
                        pointer_id: ev.pointer_id,
                    });
                }
                NUX_PLAYER_POINTER_KIND_EXIT => {
                    ts_map.remove(&ptr_key);
                    pointer_events.push(EnginePointerEvent::Cancel {
                        pointer_id: ev.pointer_id,
                    });
                }
                _ => return Err(NuxStatus::InvalidArgument),
            }
        }
        next_pointer_timestamps = Some(ts_map);
    }

    let mut focus_inputs = Vec::new();
    if step.focus_input_count > 0 {
        if step.focus_input_count > super::NUX_PLAYER_STEP_MAX_FOCUS_INPUTS {
            return Err(NuxStatus::LimitExceeded);
        }
        let slice = unsafe { super::borrowed_slice(step.focus_inputs, step.focus_input_count)? };
        let mut total_text_bytes = 0usize;
        for fi in slice {
            match fi.kind {
                super::NUX_PLAYER_FOCUS_KIND_TEXT => {
                    if fi.text.len > super::NUX_PLAYER_STEP_MAX_TEXT_BYTES {
                        return Err(NuxStatus::LimitExceeded);
                    }
                    total_text_bytes = total_text_bytes
                        .checked_add(fi.text.len)
                        .filter(|total| *total <= super::NUX_PLAYER_STEP_MAX_TEXT_BYTES_TOTAL)
                        .ok_or(NuxStatus::LimitExceeded)?;
                    let bytes = unsafe { borrowed_byte_slice(fi.text.data.cast(), fi.text.len) }?;
                    let text = std::str::from_utf8(bytes)
                        .map_err(|_| NuxStatus::InvalidArgument)?
                        .to_owned();
                    focus_inputs.push(EngineFocusInput::InsertText(text));
                }
                super::NUX_PLAYER_FOCUS_KIND_KEY => {
                    if fi.key_code > u32::from(u16::MAX)
                        || fi.modifiers & !15 != 0
                        || fi.pressed > 1
                        || fi.repeat > 1
                    {
                        return Err(NuxStatus::InvalidArgument);
                    }
                    focus_inputs.push(map_focus_key(fi.key_code, fi.modifiers, fi.pressed != 0));
                }
                super::NUX_PLAYER_FOCUS_KIND_NEXT => {
                    focus_inputs.push(EngineFocusInput::AdvanceFocus { reverse: false });
                }
                super::NUX_PLAYER_FOCUS_KIND_PREVIOUS => {
                    focus_inputs.push(EngineFocusInput::AdvanceFocus { reverse: true });
                }
                super::NUX_PLAYER_FOCUS_KIND_CLEAR => {
                    focus_inputs.push(EngineFocusInput::SetFocus(None));
                }
                _ => return Err(NuxStatus::InvalidArgument),
            }
        }
    }

    let mut text_edits = Vec::new();
    if step.text_edit_count > 0 {
        if step.text_edit_count > super::NUX_PLAYER_STEP_MAX_TEXT_EDITS {
            return Err(NuxStatus::LimitExceeded);
        }
        if step.text_edits.is_null() {
            return Err(NuxStatus::NullArgument);
        }
        let stride = unsafe {
            super::sized_array_stride(
                step.text_edits,
                step.text_edit_count,
                super::NUX_PLAYER_TEXT_EDIT_MIN_SIZE,
            )
        }?;
        let mut total_edit_bytes = 0usize;
        for index in 0..step.text_edit_count {
            let edit_ptr = unsafe { super::sized_array_element(step.text_edits, stride, index) };
            let edit = unsafe { &*edit_ptr };
            let scene_obj = unsafe { super::player_driver::read_scene_object(&edit.target) }?;
            let Some(target) = scene_object_to_engine_ref(&scene_obj) else {
                return Err(NuxStatus::NotFound);
            };
            let kind = match edit.kind {
                super::NUX_PLAYER_TEXT_EDIT_FOCUS => EngineTextEditKind::Focus,
                super::NUX_PLAYER_TEXT_EDIT_BLUR => EngineTextEditKind::Blur,
                super::NUX_PLAYER_TEXT_EDIT_SELECT => EngineTextEditKind::Select {
                    start: edit.sel_start as usize,
                    end: edit.sel_end as usize,
                },
                super::NUX_PLAYER_TEXT_EDIT_REPLACE => {
                    if edit.text.len > super::NUX_PLAYER_STEP_MAX_TEXT_BYTES {
                        return Err(NuxStatus::LimitExceeded);
                    }
                    total_edit_bytes = total_edit_bytes
                        .checked_add(edit.text.len)
                        .filter(|total| *total <= super::NUX_PLAYER_STEP_MAX_TEXT_BYTES_TOTAL)
                        .ok_or(NuxStatus::LimitExceeded)?;
                    let bytes =
                        unsafe { borrowed_byte_slice(edit.text.data.cast(), edit.text.len) }?;
                    let text = std::str::from_utf8(bytes)
                        .map_err(|_| NuxStatus::InvalidArgument)?
                        .to_owned();
                    EngineTextEditKind::Replace {
                        start: edit.range_start as usize,
                        end: edit.range_end as usize,
                        text,
                    }
                }
                super::NUX_PLAYER_TEXT_EDIT_MARK => {
                    if edit.text.len > super::NUX_PLAYER_STEP_MAX_TEXT_BYTES {
                        return Err(NuxStatus::LimitExceeded);
                    }
                    total_edit_bytes = total_edit_bytes
                        .checked_add(edit.text.len)
                        .filter(|total| *total <= super::NUX_PLAYER_STEP_MAX_TEXT_BYTES_TOTAL)
                        .ok_or(NuxStatus::LimitExceeded)?;
                    let bytes =
                        unsafe { borrowed_byte_slice(edit.text.data.cast(), edit.text.len) }?;
                    let text = std::str::from_utf8(bytes)
                        .map_err(|_| NuxStatus::InvalidArgument)?
                        .to_owned();
                    EngineTextEditKind::Mark {
                        text,
                        sel_start: edit.sel_start as usize,
                        sel_end: edit.sel_end as usize,
                    }
                }
                super::NUX_PLAYER_TEXT_EDIT_COMMIT => EngineTextEditKind::Commit,
                super::NUX_PLAYER_TEXT_EDIT_CANCEL => EngineTextEditKind::Cancel,
                _ => return Err(NuxStatus::InvalidArgument),
            };
            text_edits.push(EngineTextEdit { target, kind });
        }
    }

    if !input_changes.is_empty() {
        if player_kind != super::NuxPlayerKind::StateMachine {
            return Err(NuxStatus::NotFound);
        }
        let Some(mid) = motion_id else {
            return Err(NuxStatus::NotFound);
        };
        let input_count = occ.player.scene.motions.motion_input_count(mid);
        for change in &input_changes {
            let (name, expected_kind) = match change {
                EngineInputChange::Bool { name, .. } => (name.as_str(), 0u8),
                EngineInputChange::Number { name, .. } => (name.as_str(), 1u8),
                EngineInputChange::Trigger { name } => (name.as_str(), 2u8),
            };
            let found = (0..input_count).any(|idx| {
                occ.player
                    .scene
                    .motions
                    .motion_input_at(mid, idx)
                    .is_some_and(|(n, k)| n == name && k == expected_kind)
            });
            if !found {
                return Err(NuxStatus::NotFound);
            }
        }
    }

    if step.focus_input_count > 0 && player_kind != super::NuxPlayerKind::StateMachine {
        return Err(NuxStatus::NotFound);
    }

    if let Some(ts_map) = next_pointer_timestamps {
        occ.last_pointer_timestamps = ts_map;
    }

    let rev_before = occ.player.scene.revision();
    let out = occ
        .player
        .step(&EngineStepInput {
            dt: step.elapsed_seconds,
            input_changes,
            pointer_events,
            focus_inputs,
            text_edits,
        })
        .map_err(|_| NuxStatus::RuntimeError)?;

    let focus_input_results: Vec<u32> = out.focus_handled.iter().map(|&h| u32::from(h)).collect();

    let pointer_results: Vec<NuxPlayerPointerHit> = pointer_ids
        .iter()
        .map(|_| {
            if out.pointer_hit {
                NuxPlayerPointerHit::Hit
            } else {
                NuxPlayerPointerHit::None
            }
        })
        .collect();
    let taken_pointers: Vec<i32> = out.taken_pointer_ids.clone();

    let presses: Vec<OwnedPlayerPress> = out
        .presses
        .iter()
        .filter_map(|p| {
            let obj = match p.object? {
                EngineObjectRef::Loaded(idx) => LegacyObjectRef::Loaded(idx),
                EngineObjectRef::Id(id) => LegacyObjectRef::Id(id),
            };
            let kind = match p.kind {
                EnginePressKind::Tap => super::NUX_PLAYER_PRESS_TAP,
                EnginePressKind::Change => super::NUX_PLAYER_PRESS_CHANGE,
                EnginePressKind::Submit => super::NUX_PLAYER_PRESS_SUBMIT,
                EnginePressKind::Slide => super::NUX_PLAYER_PRESS_SLIDE,
                EnginePressKind::Blur => super::NUX_PLAYER_PRESS_BLUR,
                EnginePressKind::Dismiss => super::NUX_PLAYER_PRESS_DISMISS,
            };
            Some(OwnedPlayerPress::from_engine(
                kind,
                obj,
                p.text.as_deref().map(FieldText::new),
                p.value,
            ))
        })
        .collect();

    let swipes: Vec<OwnedPlayerSwipe> = out
        .swipes
        .iter()
        .filter_map(|s| {
            let obj = match s.object? {
                EngineObjectRef::Loaded(idx) => LegacyObjectRef::Loaded(idx),
                EngineObjectRef::Id(id) => LegacyObjectRef::Id(id),
            };
            let dir = match s.direction {
                EngineSwipe::Right => LegacySwipe::Right,
                EngineSwipe::Left => LegacySwipe::Left,
                EngineSwipe::Down => LegacySwipe::Down,
                EngineSwipe::Up => LegacySwipe::Up,
            };
            Some(OwnedPlayerSwipe::from_report(SwipeReport {
                direction: dir,
                object: obj,
                path: Vec::new(),
                rows: Vec::new(),
            }))
        })
        .collect();

    let presentation_drags: Vec<super::OwnedPlayerPresentationDrag> = out
        .presentation_drags
        .iter()
        .filter_map(|pd| {
            let obj = match pd.object? {
                EngineObjectRef::Loaded(idx) => LegacyObjectRef::Loaded(idx),
                EngineObjectRef::Id(id) => LegacyObjectRef::Id(id),
            };
            Some(super::OwnedPlayerPresentationDrag {
                object: obj,
                phase: pd.phase as u32,
                progress: pd.progress,
                velocity: pd.velocity,
                commit: pd.commit,
            })
        })
        .collect();

    let rev_after = occ.player.scene.revision();
    let runtime_dirty = rev_after != rev_before
        || out.driver_wrote
        || out.advance.transforms_updated > 0
        || out.advance.layout.rects_changed > 0
        || out.advance.motion.writes_emitted > 0
        || out.owes_time;

    if runtime_dirty {
        occ.semantic_version = occ.semantic_version.saturating_add(1);
    }

    Ok(EngineStepConverted {
        out,
        pointer_results,
        taken_pointers,
        presses,
        swipes,
        presentation_drags,
        focus_input_results,
        runtime_dirty,
    })
}

/// Map a GLFW-numbered key code + modifier bitmask (`Shift=1, Ctrl=2, Alt=4, Meta=8`)
/// into an [`EngineFocusInput`]. Key releases always pass through.
fn map_focus_key(key_code: u32, modifiers: u32, pressed: bool) -> EngineFocusInput {
    if !pressed {
        return EngineFocusInput::PassThroughKey;
    }
    let shift = (modifiers & 1) != 0;
    let cmd_or_ctrl = (modifiers & (2 | 8)) != 0;
    let no_alt = (modifiers & 4) == 0;
    match key_code {
        // GLFW Escape (256) -> dismiss topmost anchored overlay + restore focus
        256 if !cmd_or_ctrl && no_alt => EngineFocusInput::Escape,
        // GLFW Enter (257) / Keypad Enter (335) -> Submit
        257 | 335 if !cmd_or_ctrl && no_alt => EngineFocusInput::Submit,
        // GLFW Tab (258) -> AdvanceFocus (Shift+Tab reverses)
        258 if !cmd_or_ctrl && no_alt => EngineFocusInput::AdvanceFocus { reverse: shift },
        // GLFW Backspace (259)
        259 => EngineFocusInput::Backspace,
        // GLFW Delete (261)
        261 => EngineFocusInput::DeleteForward,
        // GLFW Right (262) / Left (263) + Shift / Cmd/Ctrl
        262 => EngineFocusInput::MoveCaret {
            direction: 1,
            to_boundary: cmd_or_ctrl,
            extend_selection: shift,
        },
        263 => EngineFocusInput::MoveCaret {
            direction: -1,
            to_boundary: cmd_or_ctrl,
            extend_selection: shift,
        },
        // GLFW Home (268) / End (269) + Shift
        268 => EngineFocusInput::MoveCaret {
            direction: -1,
            to_boundary: true,
            extend_selection: shift,
        },
        269 => EngineFocusInput::MoveCaret {
            direction: 1,
            to_boundary: true,
            extend_selection: shift,
        },
        // Cmd/Ctrl + A -> SelectAll
        65 if cmd_or_ctrl && !shift && no_alt => EngineFocusInput::SelectAll,
        // Cmd/Ctrl + Z -> Undo; Cmd/Ctrl + Shift + Z -> Redo
        90 if cmd_or_ctrl && !shift && no_alt => EngineFocusInput::Undo,
        90 if cmd_or_ctrl && shift && no_alt => EngineFocusInput::Redo,
        _ => EngineFocusInput::PassThroughKey,
    }
}
