//! Offline / import-time `.riv` → `NXCB` command-tree converter (`nux-riv-convert`).
//!
//! Decodes legacy `.riv` files using `nux-binary` and lowers their embedded
//! assets, scene graphs (shapes, paths, vertices, paints, text, images, bones,
//! skins, IK/transform constraints, layout boxes, scroll/semantics), linear
//! animations, and input-driven state machines into standalone `NXCB` command
//! buffers ready for [`nux_engine::Scene::apply_command_buffer`].
//!
//! Zero dependency on `mechanical_port`: retired `.riv`-only constructs
//! (`ViewModel*`, `DataBind*`, `DataConverter*`, `StateMachineListener*`,
//! `ArtboardComponentList`, `NestedArtboard`, `KeyedRowHost`) are skipped with
//! explicit [`ConvertDiagnostic`] entries.

#![deny(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        clippy::unreachable,
        clippy::arithmetic_side_effects,
        clippy::unwrap_in_result
    )
)]

use nux_engine::compact_hash_map::{CompactU64HashMap, CompactU64HashSet};

use nux_binary::{FieldValue, RuntimeFile, RuntimeObject};
use nux_engine::motion::{MotionPart, PROP_KEYED_OBJECT_ID};
use nux_engine::nxcb::NxcbBuilder;
use nux_engine::player::{EngineArtboardDef, EngineFile, EngineMotionMeta};
use nux_engine::scene::{
    PROP_LAYOUT_CLIP, PROP_LAYOUT_HEIGHT, PROP_LAYOUT_WIDTH, PROP_PARENT_ID, TYPE_LAYOUT_COMPONENT,
};
use nux_engine::video::VideoAssetEntry;
use nux_engine::{CommandId, ObjectRef};
use nux_kernels::css_layout::keys as css_keys;
use nux_kernels::text::font_hb::HbFont;
use nux_schema::{FieldKind, definition_by_type_key, property_by_key_in_hierarchy};

/// Options controlling `.riv` → `NXCB` conversion.
#[derive(Clone, Debug, Default)]
pub struct ConvertOptions {
    /// Convert only this artboard index, or all artboards when `None`.
    pub artboard_index: Option<usize>,
    /// Emit a `Play` command for the first `LinearAnimation` in each artboard.
    pub auto_play_first_animation: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticSeverity {
    /// A retired `.riv`-only object kind was skipped.
    SkippedRetired,
    /// An object or property could not be mapped to `NXCB` and was skipped.
    SkippedUnsupported,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConvertDiagnostic {
    pub severity: DiagnosticSeverity,
    pub artboard_index: usize,
    pub object_index: Option<usize>,
    pub type_name: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConvertedAsset {
    pub asset_id: u32,
    /// Dense 0-based public file-asset ordinal (`file.file_assets()`), when this
    /// asset participates in the public file-asset table.
    pub ordinal: Option<usize>,
    pub type_key: u16,
    pub type_name: String,
    pub name: String,
    pub extension: Option<String>,
    /// Embedded asset bytes when bundled inside the `.riv`, or `None` for host-resolved assets.
    pub bytes: Option<Vec<u8>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionKind {
    LinearAnimation,
    StateMachine,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConvertedMotion {
    pub name: String,
    pub kind: MotionKind,
    pub definition_id: CommandId,
    /// Ordered target `CommandId`s corresponding to remapped `KeyedObject::objectId` slots `0..N`.
    pub targets: Vec<CommandId>,
}

#[derive(Clone, Debug)]
pub struct ConvertedArtboard {
    pub name: String,
    pub width: f32,
    pub height: f32,
    /// `CommandId` of the root `LayoutComponent` wrapper created under `ObjectRef::Loaded(0)`.
    pub wrapper_id: CommandId,
    /// Valid `NXCB` command buffer ready for `nux_engine::Scene::apply_command_buffer`.
    pub nxcb: Vec<u8>,
    pub animations: Vec<ConvertedMotion>,
    pub state_machines: Vec<ConvertedMotion>,
    pub default_state_machine_index: Option<usize>,
    pub object_count: usize,
    /// Sorted `(riv_local_slot, command_id)` table mapping `.riv` artboard-local object
    /// indices to the `CommandId` created in `nxcb`.
    pub local_slot_to_id: Vec<(u32, CommandId)>,
    /// Sorted/deduped `.riv` local object slots that owned a `LayerMask` (type key 154)
    /// child in the source artboard.
    pub layer_mask_parents: Vec<u32>,
    pub diagnostics: Vec<ConvertDiagnostic>,
}

impl ConvertedArtboard {
    /// Look up the `CommandId` emitted for a `.riv` artboard-local object slot.
    pub fn command_id_for_local_slot(&self, local_id: u32) -> Option<CommandId> {
        self.local_slot_to_id
            .binary_search_by_key(&local_id, |&(slot, _)| slot)
            .ok()
            .and_then(|idx| self.local_slot_to_id.get(idx).map(|&(_, id)| id))
    }
}

#[derive(Clone, Debug)]
pub struct ConvertedRiv {
    pub major_version: u64,
    pub minor_version: u64,
    pub assets: Vec<ConvertedAsset>,
    pub artboards: Vec<ConvertedArtboard>,
}

impl ConvertedRiv {
    /// Returns the converted `asset_id` key assigned to the dense public file-asset
    /// `ordinal` (`file.file_assets()[ordinal]`).
    pub fn asset_id_for_ordinal(&self, ordinal: usize) -> Option<u32> {
        self.assets
            .iter()
            .find(|a| a.ordinal == Some(ordinal))
            .map(|a| a.asset_id)
    }
}

#[derive(Debug)]
pub enum ConvertError {
    DecodeRiv(String),
    ArtboardOutOfRange { index: usize, count: usize },
}

impl std::fmt::Display for ConvertError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DecodeRiv(msg) => write!(f, "failed to decode .riv: {msg}"),
            Self::ArtboardOutOfRange { index, count } => {
                write!(f, "artboard index {index} out of range (count {count})")
            }
        }
    }
}

impl std::error::Error for ConvertError {}

/// Decode `.riv` bytes via `nux-binary` and convert to assets + `NXCB` command trees.
pub fn convert_riv_bytes(
    bytes: &[u8],
    options: &ConvertOptions,
) -> Result<ConvertedRiv, ConvertError> {
    let file = nux_binary::read_runtime_file(bytes)
        .map_err(|err| ConvertError::DecodeRiv(err.to_string()))?;
    convert_runtime_file(&file, options)
}

/// Convert an already-decoded [`RuntimeFile`] to assets + `NXCB` command trees.
pub fn convert_runtime_file(
    file: &RuntimeFile,
    options: &ConvertOptions,
) -> Result<ConvertedRiv, ConvertError> {
    let assets = extract_assets(file);
    let total_artboards = file.artboards().len();
    let indices: Vec<usize> = match options.artboard_index {
        Some(idx) => {
            if idx >= total_artboards {
                return Err(ConvertError::ArtboardOutOfRange {
                    index: idx,
                    count: total_artboards,
                });
            }
            vec![idx]
        }
        None => (0..total_artboards).collect(),
    };

    let mut artboards = Vec::with_capacity(indices.len());
    for ab_idx in indices {
        if let Some(converted) = convert_artboard(file, ab_idx, options) {
            artboards.push(converted);
        }
    }

    Ok(ConvertedRiv {
        major_version: file.header.major_version,
        minor_version: file.header.minor_version,
        assets,
        artboards,
    })
}

/// Convert `.riv` bytes directly into a ready-to-instantiate [`EngineFile`] plus
/// its full [`ConvertedRiv`] manifest/diagnostics.
///
/// Embedded `FontAsset`, `ScriptAsset`, and `VideoAsset` entries are registered
/// automatically on the returned `EngineFile`. Embedded `ImageAsset` bytes can be
/// decoded by the host's renderer `Factory` and attached via `file.register_image_with_id`.
pub fn convert_riv_to_engine_file(
    bytes: &[u8],
    options: &ConvertOptions,
) -> Result<(EngineFile, ConvertedRiv), ConvertError> {
    let converted = convert_riv_bytes(bytes, options)?;
    let artboards = converted
        .artboards
        .iter()
        .map(|ab| EngineArtboardDef {
            name: ab.name.clone(),
            width: ab.width,
            height: ab.height,
            init_nxcb: ab.nxcb.clone(),
            animations: ab
                .animations
                .iter()
                .map(|m| EngineMotionMeta {
                    name: m.name.clone(),
                    definition_id: m.definition_id,
                    is_state_machine: false,
                    targets: m.targets.clone(),
                })
                .collect(),
            state_machines: ab
                .state_machines
                .iter()
                .map(|m| EngineMotionMeta {
                    name: m.name.clone(),
                    definition_id: m.definition_id,
                    is_state_machine: true,
                    targets: m.targets.clone(),
                })
                .collect(),
            default_state_machine_index: ab.default_state_machine_index,
        })
        .collect();
    let mut engine_file = EngineFile::from_artboards(artboards);
    for asset in &converted.assets {
        match asset.type_name.as_str() {
            "FontAsset" => {
                if let Some(font_bytes) = asset.bytes.as_deref()
                    && let Some(font) = HbFont::decode(font_bytes)
                {
                    engine_file.register_font_with_id(asset.asset_id, &asset.name, font);
                }
            }
            "ScriptAsset" => {
                if let Some(bc) = asset.bytes.as_ref() {
                    engine_file.register_script_with_id(asset.asset_id, &asset.name, bc.clone());
                }
            }
            "VideoAsset" => {
                engine_file.register_video(
                    &asset.name,
                    VideoAssetEntry {
                        asset_id: asset.asset_id,
                        source_key: asset.name.clone(),
                        content_type: asset
                            .extension
                            .as_deref()
                            .map(|ext| format!("video/{ext}"))
                            .unwrap_or_else(|| "video/mp4".to_owned()),
                        duration: 0.0,
                        width: 0.0,
                        height: 0.0,
                        encoded_bytes: asset.bytes.clone(),
                    },
                );
            }
            "Model3dAsset" => {
                if let Some(glb_bytes) = asset.bytes.as_ref() {
                    engine_file.register_model3d_with_id(
                        asset.asset_id,
                        &asset.name,
                        glb_bytes.clone(),
                    );
                }
            }
            _ => {}
        }
    }
    Ok((engine_file, converted))
}

fn converted_asset_key(obj: &RuntimeObject) -> u32 {
    obj.property("assetId")
        .and_then(|p| match p.value {
            FieldValue::Uint(v) => Some(v as u32),
            FieldValue::Int(v) if v >= 0 => Some(v as u32),
            _ => None,
        })
        .unwrap_or(obj.id)
}

fn extract_assets(file: &RuntimeFile) -> Vec<ConvertedAsset> {
    let mut public_ordinals: CompactU64HashMap<u32, usize> = CompactU64HashMap::new();
    for (ordinal, asset) in file.file_assets().into_iter().enumerate() {
        public_ordinals.insert(asset.id, ordinal);
    }
    let mut out = Vec::new();
    for asset in file.imported_file_assets_with_contents() {
        let obj = asset.asset;
        let asset_id = converted_asset_key(obj);
        let ordinal = public_ordinals.get(&obj.id).copied();
        let name = obj.string_property("name").unwrap_or_default().to_string();
        let extension = file.file_asset_extension_for_type(obj.type_key);
        out.push(ConvertedAsset {
            asset_id,
            ordinal,
            type_key: obj.type_key,
            type_name: obj.type_name.to_string(),
            name,
            extension,
            bytes: asset.bytes().map(|b| b.to_vec()),
        });
    }
    out
}

trait AssetExtHelper {
    fn file_asset_extension_for_type(&self, type_key: u16) -> Option<String>;
}

impl AssetExtHelper for RuntimeFile {
    fn file_asset_extension_for_type(&self, type_key: u16) -> Option<String> {
        let def = definition_by_type_key(type_key)?;
        if def.is_a("FontAsset") {
            Some("ttf".to_string())
        } else if def.is_a("ImageAsset") {
            Some("png".to_string())
        } else if def.is_a("AudioAsset") {
            Some("wav".to_string())
        } else if def.is_a("Model3dAsset") {
            Some("glb".to_string())
        } else {
            None
        }
    }
}

const RETIRED_KINDS: &[&str] = &[
    "NestedArtboard",
    "ArtboardComponentList",
    "KeyedRowHost",
    "DataBind",
    "DataConverter",
    "StateMachineListener",
    "ListenerAction",
    "ListenerInputType",
];

fn is_retired_kind(type_key: u16) -> Option<&'static str> {
    let def = definition_by_type_key(type_key)?;
    if def.name.starts_with("ViewModel") {
        return Some("view models are retired in nux-engine");
    }
    for &name in RETIRED_KINDS {
        if def.is_a(name) {
            return Some("retired .riv-only construct");
        }
    }
    None
}

fn read_f32_prop(obj: &RuntimeObject, key: u16) -> Option<f32> {
    obj.properties
        .iter()
        .rev()
        .find(|p| p.key == key)
        .and_then(|p| match p.value {
            FieldValue::Double(v) => Some(v),
            _ => None,
        })
}

fn read_u32_prop(obj: &RuntimeObject, key: u16) -> Option<u32> {
    obj.properties
        .iter()
        .rev()
        .find(|p| p.key == key)
        .and_then(|p| match p.value {
            FieldValue::Uint(v) => Some(v as u32),
            FieldValue::Int(v) if v >= 0 => Some(v as u32),
            _ => None,
        })
}

fn convert_artboard(
    file: &RuntimeFile,
    artboard_index: usize,
    options: &ConvertOptions,
) -> Option<ConvertedArtboard> {
    let slots = file.artboard_local_object_slots(artboard_index)?;
    let artboard = slots.first().copied().flatten()?;
    let name = artboard
        .string_property("name")
        .unwrap_or_default()
        .to_string();
    let width = read_f32_prop(artboard, PROP_LAYOUT_WIDTH).unwrap_or(0.0);
    let height = read_f32_prop(artboard, PROP_LAYOUT_HEIGHT).unwrap_or(0.0);

    let mut diagnostics = Vec::new();
    let mut builder = NxcbBuilder::new();
    let mut next_id: CommandId = 1;
    let mut alloc_id = || {
        let id = next_id;
        next_id = next_id.saturating_add(1);
        id
    };

    // Wrap artboard contents inside a root LayoutComponent box (id = 1) so all
    // non-layout children satisfy NXCB's `ParentNotNew` batch invariant cleanly.
    let wrapper_id = alloc_id();
    let wrapper_css_id = alloc_id();
    builder
        .create(
            wrapper_id,
            TYPE_LAYOUT_COMPONENT,
            Some(ObjectRef::Loaded(0)),
            None,
        )
        .create(
            wrapper_css_id,
            css_keys::LAYOUT_CSS_STYLE,
            Some(ObjectRef::Id(wrapper_id)),
            None,
        );
    if width.is_finite() && width > 0.0 {
        builder
            .set_unsigned(ObjectRef::Id(wrapper_css_id), css_keys::WIDTH_KIND, 1)
            .set_number(
                ObjectRef::Id(wrapper_css_id),
                css_keys::WIDTH_KIND + 1,
                width,
            );
    }
    if height.is_finite() && height > 0.0 {
        builder
            .set_unsigned(ObjectRef::Id(wrapper_css_id), css_keys::HEIGHT_KIND, 1)
            .set_number(
                ObjectRef::Id(wrapper_css_id),
                css_keys::HEIGHT_KIND + 1,
                height,
            );
    }
    // Rive `Artboard` defaults to `clip = true` (property key 196).
    let artboard_clips = artboard.bool_property("clip").unwrap_or(true);
    if artboard_clips {
        builder.set_bool(ObjectRef::Id(wrapper_id), PROP_LAYOUT_CLIP, true);
    }

    // Classify every artboard-local object (`slots[1..]`).
    let mut component_children: CompactU64HashMap<usize, Vec<usize>> = CompactU64HashMap::new();
    let mut motion_indices: Vec<usize> = Vec::new();
    let mut retired_slots: CompactU64HashSet<usize> = CompactU64HashSet::new();
    let mut layer_mask_parents: Vec<u32> = Vec::new();

    for (local_idx, slot) in slots.iter().enumerate().skip(1) {
        let Some(obj) = slot else {
            continue;
        };
        if obj.type_key == 154 {
            let parent_local = read_u32_prop(obj, PROP_PARENT_ID).unwrap_or(0);
            layer_mask_parents.push(parent_local);
            retired_slots.insert(local_idx);
            diagnostics.push(ConvertDiagnostic {
                severity: DiagnosticSeverity::SkippedUnsupported,
                artboard_index,
                object_index: Some(local_idx),
                type_name: obj.type_name.to_string(),
                message: "LayerMask is not supported as a scene node in nux-engine".to_string(),
            });
            continue;
        }
        if let Some(reason) = is_retired_kind(obj.type_key) {
            retired_slots.insert(local_idx);
            diagnostics.push(ConvertDiagnostic {
                severity: DiagnosticSeverity::SkippedRetired,
                artboard_index,
                object_index: Some(local_idx),
                type_name: obj.type_name.to_string(),
                message: reason.to_string(),
            });
            continue;
        }
        if MotionPart::from_type_key(obj.type_key).is_some() {
            motion_indices.push(local_idx);
            continue;
        }
        let is_component =
            definition_by_type_key(obj.type_key).is_some_and(|def| def.is_a("Component"));
        if !is_component {
            retired_slots.insert(local_idx);
            diagnostics.push(ConvertDiagnostic {
                severity: DiagnosticSeverity::SkippedUnsupported,
                artboard_index,
                object_index: Some(local_idx),
                type_name: obj.type_name.to_string(),
                message: "non-component object is not created as a scene node".to_string(),
            });
            continue;
        }
        let parent_local = read_u32_prop(obj, PROP_PARENT_ID).unwrap_or(0) as usize;
        if let Some(children) = component_children.get_or_insert_with(parent_local, Vec::new) {
            children.push(local_idx);
        }
    }

    // 1. Emit scene components topologically starting from local slot 0 (Artboard -> wrapper_id).
    let mut local_to_cmd: CompactU64HashMap<usize, CommandId> = CompactU64HashMap::new();
    local_to_cmd.insert(0, wrapper_id);
    let mut emitted_components: Vec<(usize, CommandId)> = Vec::new();

    let mut stack: Vec<(usize, CommandId)> = vec![(0, wrapper_id)];
    while let Some((parent_local, parent_cmd)) = stack.pop() {
        let Some(children) = component_children.get(&parent_local) else {
            continue;
        };
        let mut prev_sibling: Option<ObjectRef> = None;
        let mut child_frames = Vec::with_capacity(children.len());
        for &child_local in children {
            if retired_slots.contains(&child_local) {
                continue;
            }
            let Some(obj) = slots.get(child_local).copied().flatten() else {
                continue;
            };
            // Ensure `LayoutComponent` children have a layout-box parent (skip otherwise).
            let child_is_box =
                definition_by_type_key(obj.type_key).is_some_and(|d| d.is_a("LayoutComponent"));
            if child_is_box {
                let parent_is_box = parent_local == 0
                    || slots
                        .get(parent_local)
                        .copied()
                        .flatten()
                        .and_then(|p| definition_by_type_key(p.type_key))
                        .is_some_and(|d| d.is_a("LayoutComponent") || d.is_a("Artboard"));
                if !parent_is_box {
                    diagnostics.push(ConvertDiagnostic {
                        severity: DiagnosticSeverity::SkippedUnsupported,
                        artboard_index,
                        object_index: Some(child_local),
                        type_name: obj.type_name.to_string(),
                        message: "LayoutComponent parent is not a layout box".to_string(),
                    });
                    continue;
                }
            }
            let cmd_id = alloc_id();
            builder.create(
                cmd_id,
                obj.type_key,
                Some(ObjectRef::Id(parent_cmd)),
                prev_sibling,
            );
            prev_sibling = Some(ObjectRef::Id(cmd_id));
            local_to_cmd.insert(child_local, cmd_id);
            emitted_components.push((child_local, cmd_id));
            child_frames.push((child_local, cmd_id));
        }
        // Push in reverse so DFS visits children in original order.
        for frame in child_frames.into_iter().rev() {
            stack.push(frame);
        }
    }

    // 2. Emit `Set` commands for all emitted components (after all `Create`s so forward ID refs resolve!).
    for &(local_idx, cmd_id) in &emitted_components {
        let Some(obj) = slots.get(local_idx).copied().flatten() else {
            continue;
        };
        emit_object_properties(
            &mut builder,
            file,
            obj,
            cmd_id,
            &local_to_cmd,
            artboard_index,
            local_idx,
            &mut diagnostics,
        );
    }

    // 3. Emit motion definitions (`Interpolator`s first, then `LinearAnimation`s & `StateMachine`s).
    let mut interp_local_to_cmd: CompactU64HashMap<usize, CommandId> = CompactU64HashMap::new();
    for &local_idx in &motion_indices {
        let Some(obj) = slots.get(local_idx).copied().flatten() else {
            continue;
        };
        let Some(part) = MotionPart::from_type_key(obj.type_key) else {
            continue;
        };
        if matches!(
            part,
            MotionPart::CubicEase
                | MotionPart::CubicValue
                | MotionPart::Elastic
                | MotionPart::Spring
        ) {
            let cmd_id = alloc_id();
            builder.create(cmd_id, obj.type_key, None, None);
            interp_local_to_cmd.insert(local_idx, cmd_id);
            emit_motion_properties(&mut builder, obj, cmd_id, &interp_local_to_cmd, None);
        }
    }

    // Group linear animations and state machines from the artboard's decoded
    // animation/state-machine tables (`nux_binary` stores them outside the
    // component-only `artboard_local_object_slots`).
    // Use one artboard-shared target list so StateMachines playing any artboard animation share
    // the exact same `KeyedObject::objectId` target indices.
    let mut animations: Vec<ConvertedMotion> = Vec::new();
    let mut state_machines: Vec<ConvertedMotion> = Vec::new();
    let mut shared_targets: Vec<CommandId> = Vec::new();
    let mut shared_target_map: CompactU64HashMap<CommandId, u32> = CompactU64HashMap::new();

    for anim in file.artboard_linear_animations(artboard_index) {
        let anim_cmd = alloc_id();
        builder.create(anim_cmd, anim.object.type_key, None, None);
        let anim_name = anim
            .object
            .string_property("name")
            .unwrap_or_default()
            .to_string();
        animations.push(ConvertedMotion {
            name: anim_name,
            kind: MotionKind::LinearAnimation,
            definition_id: anim_cmd,
            targets: Vec::new(),
        });
        emit_motion_properties(
            &mut builder,
            anim.object,
            anim_cmd,
            &interp_local_to_cmd,
            None,
        );

        for ko in &anim.keyed_objects {
            let target_local = read_u32_prop(ko.object, PROP_KEYED_OBJECT_ID).unwrap_or(0) as usize;
            let mut keyed_object_slot_override: Option<u32> = None;
            if let Some(&target_cmd) = local_to_cmd.get(&target_local) {
                let slot = if let Some(&existing) = shared_target_map.get(&target_cmd) {
                    existing
                } else {
                    let s = shared_targets.len() as u32;
                    shared_targets.push(target_cmd);
                    shared_target_map.insert(target_cmd, s);
                    s
                };
                keyed_object_slot_override = Some(slot);
            }
            let ko_cmd = alloc_id();
            builder.create(ko_cmd, ko.object.type_key, None, None);
            emit_motion_properties(
                &mut builder,
                ko.object,
                ko_cmd,
                &interp_local_to_cmd,
                keyed_object_slot_override,
            );
            for kp in &ko.keyed_properties {
                let kp_cmd = alloc_id();
                builder.create(kp_cmd, kp.object.type_key, None, None);
                emit_motion_properties(&mut builder, kp.object, kp_cmd, &interp_local_to_cmd, None);
                for kf in &kp.key_frames {
                    if MotionPart::from_type_key(kf.object.type_key).is_none() {
                        continue;
                    }
                    let kf_cmd = alloc_id();
                    builder.create(kf_cmd, kf.object.type_key, None, None);
                    emit_motion_properties(
                        &mut builder,
                        kf.object,
                        kf_cmd,
                        &interp_local_to_cmd,
                        None,
                    );
                }
            }
        }
    }

    for sm in file.artboard_state_machine_graphs(artboard_index) {
        let sm_cmd = alloc_id();
        builder.create(sm_cmd, sm.object.type_key, None, None);
        let sm_name = sm
            .object
            .string_property("name")
            .unwrap_or_default()
            .to_string();
        state_machines.push(ConvertedMotion {
            name: sm_name,
            kind: MotionKind::StateMachine,
            definition_id: sm_cmd,
            targets: Vec::new(),
        });
        emit_motion_properties(&mut builder, sm.object, sm_cmd, &interp_local_to_cmd, None);

        for input_opt in &sm.inputs {
            let inp_cmd = alloc_id();
            if let Some(inp) = input_opt
                && MotionPart::from_type_key(inp.type_key).is_some()
            {
                builder.create(inp_cmd, inp.type_key, None, None);
                emit_motion_properties(&mut builder, inp, inp_cmd, &interp_local_to_cmd, None);
            } else {
                // Keep 0-based input indices aligned with TransitionCondition.inputId.
                builder.create(inp_cmd, 59, None, None);
            }
        }

        for layer in &sm.layers {
            let layer_cmd = alloc_id();
            builder.create(layer_cmd, layer.object.type_key, None, None);
            emit_motion_properties(
                &mut builder,
                layer.object,
                layer_cmd,
                &interp_local_to_cmd,
                None,
            );
            for st in &layer.states {
                let st_cmd = alloc_id();
                if let Some(st_obj) = st.object
                    && MotionPart::from_type_key(st_obj.type_key).is_some()
                {
                    builder.create(st_cmd, st_obj.type_key, None, None);
                    emit_motion_properties(
                        &mut builder,
                        st_obj,
                        st_cmd,
                        &interp_local_to_cmd,
                        None,
                    );
                } else {
                    // Keep 0-based state indices aligned with StateTransition.stateToId.
                    builder.create(st_cmd, 61, None, None);
                }
                for tr in &st.transitions {
                    let tr_cmd = alloc_id();
                    builder.create(tr_cmd, tr.object.type_key, None, None);
                    emit_motion_properties(
                        &mut builder,
                        tr.object,
                        tr_cmd,
                        &interp_local_to_cmd,
                        None,
                    );
                    for cond in &tr.conditions {
                        if MotionPart::from_type_key(cond.type_key).is_none() {
                            continue;
                        }
                        let cond_cmd = alloc_id();
                        builder.create(cond_cmd, cond.type_key, None, None);
                        emit_motion_properties(
                            &mut builder,
                            cond,
                            cond_cmd,
                            &interp_local_to_cmd,
                            None,
                        );
                    }
                }
            }
        }
    }

    if animations.is_empty() && state_machines.is_empty() {
        // Mirror upstream `Artboard::initialize` (artboard.cpp): an artboard with
        // no authored animations or state machines synthesizes a default empty
        // "Auto Generated State Machine".
        const TYPE_STATE_MACHINE: u16 = 53;
        const PROP_ANIMATION_NAME: u16 = 55;
        let sm_cmd = alloc_id();
        builder
            .create(sm_cmd, TYPE_STATE_MACHINE, None, None)
            .set_text(
                ObjectRef::Id(sm_cmd),
                PROP_ANIMATION_NAME,
                "Auto Generated State Machine",
            );
        state_machines.push(ConvertedMotion {
            name: "Auto Generated State Machine".to_string(),
            kind: MotionKind::StateMachine,
            definition_id: sm_cmd,
            targets: Vec::new(),
        });
    }

    for anim in &mut animations {
        anim.targets = shared_targets.clone();
    }
    for sm in &mut state_machines {
        sm.targets = shared_targets.clone();
    }
    const PROP_ARTBOARD_DEFAULT_SM_ID: u16 = 236;
    let default_state_machine_index = read_u32_prop(artboard, PROP_ARTBOARD_DEFAULT_SM_ID)
        .map(|idx| idx as usize)
        .filter(|&idx| idx < state_machines.len());

    // Optional auto-play of the first animation.
    if options.auto_play_first_animation
        && let Some(first_anim) = animations.first()
    {
        let play_id = alloc_id();
        let target_refs: Vec<Option<ObjectRef>> = first_anim
            .targets
            .iter()
            .map(|&cid| Some(ObjectRef::Id(cid)))
            .collect();
        builder.play(
            play_id,
            ObjectRef::Id(first_anim.definition_id),
            &target_refs,
        );
    }

    let mut local_slot_to_id: Vec<(u32, CommandId)> = local_to_cmd
        .iter()
        .filter_map(|(slot, &cmd)| u32::try_from(slot).ok().map(|s| (s, cmd)))
        .collect();
    nux_engine::compact_sort::sort_unstable_by_key(&mut local_slot_to_id, |&(slot, _)| slot);
    nux_engine::compact_sort::sort_unstable(&mut layer_mask_parents);
    layer_mask_parents.dedup();

    Some(ConvertedArtboard {
        name,
        width,
        height,
        wrapper_id,
        nxcb: builder.finish(),
        animations,
        state_machines,
        default_state_machine_index,
        object_count: emitted_components.len().saturating_add(2),
        local_slot_to_id,
        layer_mask_parents,
        diagnostics,
    })
}

#[allow(clippy::too_many_arguments)]
fn emit_object_properties(
    builder: &mut NxcbBuilder,
    file: &RuntimeFile,
    obj: &RuntimeObject,
    cmd_id: CommandId,
    local_to_cmd: &CompactU64HashMap<usize, CommandId>,
    artboard_index: usize,
    local_idx: usize,
    diagnostics: &mut Vec<ConvertDiagnostic>,
) {
    let target = ObjectRef::Id(cmd_id);
    for prop in &obj.properties {
        if prop.key == PROP_PARENT_ID {
            continue;
        }
        let Some((_, schema_prop)) = property_by_key_in_hierarchy(obj.type_key, prop.key) else {
            diagnostics.push(ConvertDiagnostic {
                severity: DiagnosticSeverity::SkippedUnsupported,
                artboard_index,
                object_index: Some(local_idx),
                type_name: obj.type_name.to_string(),
                message: format!("property {} ({}) not on schema kind", prop.key, prop.name),
            });
            continue;
        };
        if prop.key == nux_engine::model3d::PROP_MODEL3D_ASSET_ID {
            let raw_idx = match prop.value {
                FieldValue::Uint(v) => u32::try_from(v).ok(),
                FieldValue::Int(v) if v >= 0 => u32::try_from(v).ok(),
                _ => None,
            };
            if let Some(raw_idx) = raw_idx {
                if raw_idx == u32::MAX {
                    builder.set_unsigned(target, prop.key, u32::MAX);
                } else if let Some(asset_obj) = file.file_asset(raw_idx as usize).filter(|asset| {
                    definition_by_type_key(asset.type_key).is_some_and(|d| d.is_a("Model3dAsset"))
                }) {
                    builder.set_unsigned(target, prop.key, converted_asset_key(asset_obj));
                } else if file.file_assets().into_iter().any(|asset| {
                    definition_by_type_key(asset.type_key).is_some_and(|d| d.is_a("Model3dAsset"))
                        && converted_asset_key(asset) == raw_idx
                }) {
                    builder.set_unsigned(target, prop.key, raw_idx);
                }
            }
            continue;
        }
        let is_id_prop =
            schema_prop.declared_type == "Id" && nux_schema::is_id_property_key(prop.key);

        match &prop.value {
            FieldValue::Double(v) => {
                if v.is_finite() && matches!(schema_prop.runtime_type, FieldKind::Double) {
                    builder.set_number(target, prop.key, *v);
                }
            }
            FieldValue::Bool(v) => {
                if matches!(schema_prop.runtime_type, FieldKind::Bool) {
                    builder.set_bool(target, prop.key, *v);
                }
            }
            FieldValue::Color(v) => {
                if matches!(schema_prop.runtime_type, FieldKind::Color) {
                    builder.set_color(target, prop.key, *v);
                }
            }
            FieldValue::String(s) => {
                if matches!(schema_prop.runtime_type, FieldKind::String)
                    && let Some(text) = s.as_str()
                {
                    builder.set_text(target, prop.key, text);
                }
            }
            FieldValue::Bytes(b) => {
                if matches!(schema_prop.runtime_type, FieldKind::Bytes) {
                    builder.set_bytes(target, prop.key, b.as_bytes());
                }
            }
            FieldValue::Uint(v) => {
                if is_id_prop {
                    if let Some(&mapped) = local_to_cmd.get(&(*v as usize)) {
                        builder.set_id(target, prop.key, ObjectRef::Id(mapped));
                    }
                } else if matches!(schema_prop.runtime_type, FieldKind::Uint | FieldKind::Int) {
                    builder.set_unsigned(target, prop.key, *v as u32);
                }
            }
            FieldValue::Int(v) => {
                if is_id_prop {
                    if *v >= 0
                        && let Some(&mapped) = local_to_cmd.get(&(*v as usize))
                    {
                        builder.set_id(target, prop.key, ObjectRef::Id(mapped));
                    }
                } else if matches!(schema_prop.runtime_type, FieldKind::Uint | FieldKind::Int) {
                    builder.set_unsigned(target, prop.key, *v as u32);
                }
            }
            FieldValue::Callback => {}
        }
    }
}

fn emit_motion_properties(
    builder: &mut NxcbBuilder,
    obj: &RuntimeObject,
    cmd_id: CommandId,
    motion_local_to_cmd: &CompactU64HashMap<usize, CommandId>,
    keyed_object_slot_override: Option<u32>,
) {
    let target = ObjectRef::Id(cmd_id);
    if let Some(slot) = keyed_object_slot_override {
        builder.set_unsigned(target, PROP_KEYED_OBJECT_ID, slot);
    }
    for prop in &obj.properties {
        if prop.key == PROP_PARENT_ID {
            continue;
        }
        if prop.key == PROP_KEYED_OBJECT_ID && keyed_object_slot_override.is_some() {
            continue;
        }
        let is_interp_id_prop = matches!(
            prop.key,
            nux_engine::motion::PROP_KEYFRAME_INTERP_ID
                | nux_engine::motion::PROP_TRANSITION_INTERP_ID
        );
        match &prop.value {
            FieldValue::Double(v) => {
                if v.is_finite() {
                    builder.set_number(target, prop.key, *v);
                }
            }
            FieldValue::Bool(v) => {
                builder.set_bool(target, prop.key, *v);
            }
            FieldValue::Color(v) => {
                builder.set_color(target, prop.key, *v);
            }
            FieldValue::String(s) => {
                if let Some(text) = s.as_str() {
                    builder.set_text(target, prop.key, text);
                }
            }
            FieldValue::Bytes(b) => {
                builder.set_bytes(target, prop.key, b.as_bytes());
            }
            FieldValue::Uint(v) => {
                if is_interp_id_prop && let Some(&mapped) = motion_local_to_cmd.get(&(*v as usize))
                {
                    builder.set_id(target, prop.key, ObjectRef::Id(mapped));
                } else {
                    builder.set_unsigned(target, prop.key, *v as u32);
                }
            }
            FieldValue::Int(v) => {
                if is_interp_id_prop
                    && *v >= 0
                    && let Some(&mapped) = motion_local_to_cmd.get(&(*v as usize))
                {
                    builder.set_id(target, prop.key, ObjectRef::Id(mapped));
                } else {
                    builder.set_unsigned(target, prop.key, *v as u32);
                }
            }
            FieldValue::Callback => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nux_engine::Scene;
    use nux_render_api::RecordingFactory;

    #[test]
    fn converts_real_android_gpu_canvas_riv_to_nxcb_and_renders_in_nux_engine() {
        let riv_bytes = include_bytes!("../tests/fixtures/android-gpu-canvas.riv");
        let converted = convert_riv_bytes(
            riv_bytes,
            &ConvertOptions {
                artboard_index: None,
                auto_play_first_animation: true,
            },
        )
        .expect("convert android-gpu-canvas.riv");

        assert!(
            !converted.artboards.is_empty(),
            "expected at least one converted artboard"
        );
        let ab = &converted.artboards[0];
        assert!(ab.width > 0.0 && ab.height > 0.0);
        assert!(ab.object_count > 2);

        let mut scene = Scene::with_size(ab.width, ab.height);
        let receipt = scene
            .apply_command_buffer(&ab.nxcb)
            .expect("converted NXCB must validate and apply cleanly in nux-engine");
        assert!(receipt.structural_changed);
        assert!(!receipt.created.is_empty());

        scene.advance(0.016);
        let mut factory = RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let draw = scene.draw(&mut renderer, &mut factory);
        assert!(
            draw.draw.shapes_drawn > 0 || draw.draw.boxes_drawn > 0 || draw.draw.texts_drawn > 0,
            "expected converted .riv scene to emit draw calls: {draw:?}"
        );
    }

    #[test]
    fn converts_real_published_font_metrics_riv_and_extracts_asset_manifest() {
        let riv_bytes = include_bytes!("../tests/fixtures/published-font-metrics-screen.riv");
        let converted = convert_riv_bytes(riv_bytes, &ConvertOptions::default())
            .expect("convert published-font-metrics/screen.riv");

        assert!(!converted.artboards.is_empty());
        assert!(
            !converted.assets.is_empty(),
            "expected font/media asset manifest entries to be extracted"
        );
        let ab = &converted.artboards[0];
        let mut scene = Scene::with_size(ab.width.max(300.0), ab.height.max(300.0));
        scene
            .apply_command_buffer(&ab.nxcb)
            .expect("converted published-font-metrics NXCB must apply cleanly");
        scene.advance(0.016);
    }

    #[test]
    fn converts_riv_directly_to_engine_file_and_steps_engine_player() {
        use nux_engine::EngineStepInput;

        let riv_bytes = include_bytes!("../tests/fixtures/android-gpu-canvas.riv");
        let (engine_file, converted) = convert_riv_to_engine_file(
            riv_bytes,
            &ConvertOptions {
                artboard_index: None,
                auto_play_first_animation: true,
            },
        )
        .expect("convert riv to EngineFile");
        assert_eq!(engine_file.artboard_count(), converted.artboards.len());

        let mut player = engine_file.instantiate(0).expect("instantiate player");
        let out = player
            .step(&EngineStepInput {
                dt: 0.016,
                ..Default::default()
            })
            .expect("step");
        assert!(out.settled);
        let mut factory = RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let draw = player.draw(&mut renderer, &mut factory);
        assert!(
            draw.draw.shapes_drawn > 0 || draw.draw.boxes_drawn > 0 || draw.draw.texts_drawn > 0
        );
    }

    #[test]
    fn converts_riv_model3d_asset_ordinal_to_registered_asset_key_and_binds_in_engine() {
        use nux_engine::{EngineStepInput, Model3dId};
        use nux_schema::definition_by_name;

        fn push_var_uint(out: &mut Vec<u8>, mut value: u64) {
            loop {
                let mut byte = (value & 0x7f) as u8;
                value >>= 7;
                if value != 0 {
                    byte |= 0x80;
                }
                out.push(byte);
                if value == 0 {
                    break;
                }
            }
        }
        fn push_string(out: &mut Vec<u8>, s: &str) {
            push_var_uint(out, s.len() as u64);
            out.extend_from_slice(s.as_bytes());
        }
        fn push_object(out: &mut Vec<u8>, kind: &str, f: impl FnOnce(&mut Vec<u8>)) {
            let def = definition_by_name(kind).expect("schema def");
            push_var_uint(out, u64::from(def.type_key.int));
            f(out);
            push_var_uint(out, 0);
        }
        fn prop_key(kind: &str, prop: &str) -> u64 {
            let def = definition_by_name(kind).expect("schema def");
            u64::from(
                def.properties
                    .iter()
                    .chain(def.ancestors.iter().flat_map(|anc| {
                        definition_by_name(anc).expect("ancestor").properties.iter()
                    }))
                    .find(|p| p.name == prop)
                    .expect("schema prop")
                    .key
                    .int,
            )
        }

        // Minimal valid GLB triangle.
        let mut bin = Vec::new();
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&f.to_le_bytes());
        }
        let json_str = format!(
            r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
            bin.len()
        );
        let mut json = json_str.into_bytes();
        while json.len() % 4 != 0 {
            json.push(b' ');
        }
        let total = 12 + 8 + json.len() + 8 + bin.len();
        let mut glb = Vec::with_capacity(total);
        glb.extend_from_slice(b"glTF");
        glb.extend_from_slice(&2u32.to_le_bytes());
        glb.extend_from_slice(&(total as u32).to_le_bytes());
        glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        glb.extend_from_slice(&json);
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        glb.extend_from_slice(&bin);

        // Build `.riv` with:
        // - Model3dAsset ordinal 0: authored assetId=7, name="trophy.glb", embedded GLB
        // - Model3dAsset ordinal 1: NO authored assetId, same name="trophy.glb", embedded GLB
        // - Artboard -> LayoutComponent -> two Model3d nodes referencing ordinals 0 and 1.
        let mut riv = b"RIVE".to_vec();
        push_var_uint(&mut riv, 7);
        push_var_uint(&mut riv, 0);
        push_var_uint(&mut riv, 1_824);
        push_var_uint(&mut riv, 0);
        push_object(&mut riv, "Backboard", |_| {});
        push_object(&mut riv, "Model3dAsset", |b| {
            push_var_uint(b, prop_key("Model3dAsset", "assetId"));
            push_var_uint(b, 7);
            push_var_uint(b, prop_key("Model3dAsset", "name"));
            push_string(b, "trophy.glb");
        });
        push_object(&mut riv, "FileAssetContents", |b| {
            push_var_uint(b, prop_key("FileAssetContents", "bytes"));
            push_var_uint(b, glb.len() as u64);
            b.extend_from_slice(&glb);
        });
        push_object(&mut riv, "Model3dAsset", |b| {
            push_var_uint(b, prop_key("Model3dAsset", "name"));
            push_string(b, "trophy.glb");
        });
        push_object(&mut riv, "FileAssetContents", |b| {
            push_var_uint(b, prop_key("FileAssetContents", "bytes"));
            push_var_uint(b, glb.len() as u64);
            b.extend_from_slice(&glb);
        });
        push_object(&mut riv, "Artboard", |b| {
            push_var_uint(b, prop_key("Artboard", "width"));
            b.extend_from_slice(&240.0f32.to_le_bytes());
            push_var_uint(b, prop_key("Artboard", "height"));
            b.extend_from_slice(&240.0f32.to_le_bytes());
        });
        push_object(&mut riv, "LayoutComponent", |b| {
            push_var_uint(b, prop_key("LayoutComponent", "parentId"));
            push_var_uint(b, 0);
        });
        push_object(&mut riv, "Model3d", |b| {
            push_var_uint(b, prop_key("Model3d", "parentId"));
            push_var_uint(b, 1);
            push_var_uint(b, prop_key("Model3d", "modelAssetId"));
            push_var_uint(b, 0);
        });
        push_object(&mut riv, "Model3d", |b| {
            push_var_uint(b, prop_key("Model3d", "parentId"));
            push_var_uint(b, 1);
            push_var_uint(b, prop_key("Model3d", "modelAssetId"));
            push_var_uint(b, 1);
        });

        let (engine_file, converted) = convert_riv_to_engine_file(&riv, &ConvertOptions::default())
            .expect("convert Model3d .riv");
        assert_eq!(converted.asset_id_for_ordinal(0), Some(7));
        let second_key = converted
            .asset_id_for_ordinal(1)
            .expect("second Model3dAsset fallback key");
        assert_ne!(second_key, 7);

        let mut player = engine_file.instantiate(0).expect("instantiate player");
        player
            .step(&EngineStepInput {
                dt: 0.0,
                ..Default::default()
            })
            .expect("step");

        // Both distinct Model3dAssets sharing a name must be registered under their own IDs.
        assert!(player.scene.models.registered_asset(7).is_some());
        assert!(player.scene.models.registered_asset(second_key).is_some());

        // Look up the two converted Model3d nodes (local slots 2 and 3) and confirm their
        // resolved asset_id keys match the registered Model3dAssets.
        let ab = &converted.artboards[0];
        let mut bound_ids = Vec::new();
        for slot in [2u32, 3u32] {
            let cmd_id = ab
                .command_id_for_local_slot(slot)
                .expect("converted Model3d command_id");
            let node = player
                .scene
                .resolve_ref(ObjectRef::Id(cmd_id))
                .expect("resolved Model3d node");
            let mid = Model3dId(player.scene.tree.payload(node));
            bound_ids.push(player.scene.models.model(mid).and_then(|m| m.asset_id));
        }
        assert_eq!(bound_ids, vec![Some(7), Some(second_key)]);
    }
}
