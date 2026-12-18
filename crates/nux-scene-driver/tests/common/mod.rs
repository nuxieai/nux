//! Shared `nux-engine` test harness utilities for `nux-scene-driver` integration tests.
//!
//! Every test runs directly on the shipping `nux-engine` command-tree runtime
//! (`EngineFile` + `EnginePlayer` + `Scene`), with zero `legacy-runtime` or
//! `mechanical_port` dependency.
#![allow(dead_code, clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::cell::RefCell;
use std::rc::Rc;

use primer_plan::{ComponentId, Plan, RowId};
use nux_scene_driver::{Operation, PressReport, PressTarget, SwipeDirection, SwipeReport, SwipeTarget};
use primer_plan::SceneAsset;
use primer_plan::property::Written;
use nux::engine::scroll::{
    SwipeDirection as EngineSwipeDirection, SwipeReport as EngineSwipeReport,
};
use nux::engine::{
    EngineFile, EnginePlayer, EnginePressKind, EngineWriter, HbFont, NodeIdx, NodeKind,
    ObjectRef as EngineObjectRef, PressReport as EnginePressReport, Scene, SemanticNodeSnapshot,
    VideoAssetEntry,
};
use nux::{EngineScriptBackend, EngineScriptHost};
use nux_render_api::{Factory, PersistentFactory, RecordingFactory};

pub const FONT: &[u8] =
    include_bytes!("../../../../fixtures/fonts/roboto-input.ttf");

/// Default PNG header + IHDR bytes carrying `(width, height)` for placeholder images.
pub fn fake_png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend(13u32.to_be_bytes());
    bytes.extend(b"IHDR");
    bytes.extend(width.to_be_bytes());
    bytes.extend(height.to_be_bytes());
    bytes.extend([8, 6, 0, 0, 0]);
    bytes.extend([0, 0, 0, 0]);
    bytes
}

/// Asset bytes returned by a test fixture loader for a compiled [`SceneAsset`].
pub enum AssetBytes<'a> {
    Bytes(&'a [u8]),
    Owned(Vec<u8>),
    ImagePlaceholder { width: f32, height: f32 },
    VideoPlaceholder { width: f32, height: f32 },
    Skip,
}

/// Opens an empty command-tree [`EngineFile`] and registers all compiled
/// [`SceneAsset`] entries using `resolve`.
pub fn open_empty_file(
    width: f32,
    height: f32,
    assets: &[SceneAsset],
    factory: &mut dyn Factory,
    script_host: Option<&Rc<RefCell<EngineScriptHost>>>,
    mut resolve: impl FnMut(&SceneAsset) -> AssetBytes<'_>,
) -> EngineFile {
    let mut file = EngineFile::new_empty(width, height).expect("valid empty surface size");
    for asset in assets {
        match asset {
            SceneAsset::PlatformFont { italic } => {
                let bytes = match resolve(asset) {
                    AssetBytes::Bytes(b) => b.to_vec(),
                    AssetBytes::Owned(b) => b,
                    AssetBytes::Skip => continue,
                    _ => FONT.to_vec(),
                };
                if let Some(font) = HbFont::decode(&bytes) {
                    if *italic {
                        file.register_font("System Italic", font.clone());
                    } else {
                        file.register_font("System", font.clone());
                        file.register_font("", font.clone());
                    }
                }
            }
            SceneAsset::Font { path, .. } => {
                let bytes = match resolve(asset) {
                    AssetBytes::Bytes(b) => b.to_vec(),
                    AssetBytes::Owned(b) => b,
                    AssetBytes::Skip => continue,
                    _ => FONT.to_vec(),
                };
                let font = HbFont::decode(&bytes)
                    .unwrap_or_else(|| panic!("could not decode font `{path}`"));
                file.register_font(path.as_str(), font);
            }
            SceneAsset::Picture { path, width, height, .. } => match resolve(asset) {
                AssetBytes::Bytes(b) if !b.is_empty() => {
                    let decoded = factory
                        .decode_image(b)
                        .unwrap_or_else(|err| panic!("decode image `{path}`: {err}"));
                    file.register_image_sized(
                        path.as_str(),
                        Rc::from(decoded),
                        *width as f32,
                        *height as f32,
                    );
                }
                AssetBytes::Owned(b) if !b.is_empty() => {
                    let decoded = factory
                        .decode_image(&b)
                        .unwrap_or_else(|err| panic!("decode image `{path}`: {err}"));
                    file.register_image_sized(
                        path.as_str(),
                        Rc::from(decoded),
                        *width as f32,
                        *height as f32,
                    );
                }
                AssetBytes::ImagePlaceholder { width: w, height: h } => {
                    file.register_image_placeholder(path.as_str(), w, h);
                }
                AssetBytes::Skip => {}
                _ => {
                    let w = if *width > 0 { *width as f32 } else { 1.0 };
                    let h = if *height > 0 { *height as f32 } else { 1.0 };
                    file.register_image_placeholder(path.as_str(), w, h);
                }
            },
            SceneAsset::Video { path, width, height, .. } => {
                let (encoded, w, h) = match resolve(asset) {
                    AssetBytes::Bytes(b) => (Some(b.to_vec()), *width as f32, *height as f32),
                    AssetBytes::Owned(b) => (Some(b), *width as f32, *height as f32),
                    AssetBytes::VideoPlaceholder { width: w, height: h } => (None, w, h),
                    AssetBytes::Skip => continue,
                    _ => (None, *width as f32, *height as f32),
                };
                file.register_video(
                    path.as_str(),
                    VideoAssetEntry {
                        asset_id: u32::MAX,
                        source_key: path.clone(),
                        content_type: "video/mp4".to_owned(),
                        duration: 0.0,
                        width: w,
                        height: h,
                        encoded_bytes: encoded,
                    },
                );
            }
            SceneAsset::Script { path, .. } => {
                let bytes = match resolve(asset) {
                    AssetBytes::Bytes(b) => b.to_vec(),
                    AssetBytes::Owned(b) => b,
                    AssetBytes::Skip => continue,
                    _ => continue,
                };
                if let Some(host) = script_host {
                    host.borrow_mut()
                        .register_script(path.as_str(), &bytes, factory)
                        .unwrap_or_else(|err| panic!("register script `{path}`: {err}"));
                }
                file.register_script(path.as_str(), bytes);
            }
            SceneAsset::Shader { path } => {
                match resolve(asset) {
                    AssetBytes::Bytes(b) => {
                        file.register_shader(path.as_str(), b.to_vec());
                    }
                    AssetBytes::Owned(b) => {
                        file.register_shader(path.as_str(), b);
                    }
                    _ => {}
                }
            }
            SceneAsset::Model3d { path } => {
                match resolve(asset) {
                    AssetBytes::Bytes(b) => {
                        file.register_model3d(path.as_str(), b.to_vec());
                    }
                    AssetBytes::Owned(b) => {
                        file.register_model3d(path.as_str(), b);
                    }
                    _ => {}
                }
            }
            SceneAsset::Audio { .. } => {}
        }
    }
    if let Some(font) = HbFont::decode(FONT) {
        file.register_font("", font);
    }
    file
}

/// Instantiates artboard 0 of `file`, optionally wiring an [`EngineScriptBackend`].
pub fn instantiate_player(
    file: &EngineFile,
    script_host: Option<&Rc<RefCell<EngineScriptHost>>>,
    script_factory: Option<&Rc<RefCell<Box<dyn Factory>>>>,
) -> EnginePlayer {
    let backend = match (script_host, script_factory) {
        (Some(host), Some(factory)) => Some(Box::new(EngineScriptBackend::new(
            Rc::clone(host),
            Rc::clone(factory),
        )) as Box<dyn nux::engine::ExternalScriptBackend>),
        _ => None,
    };
    file.instantiate_with_script_backend(0, backend)
        .expect("instantiate artboard 0")
}

/// Applies one `nux-scene-driver` [`Operation`] through `EngineWriter`.
pub fn write_operation(scene: &mut EngineWriter<'_>, operation: &Operation) -> Result<(), String> {
    match operation {
        Operation::Set { path, local_id, property, value } => {
            if !path.is_empty() {
                return Err("nested artboard paths are unsupported on empty command surfaces".into());
            }
            let target = EngineObjectRef::Loaded(*local_id);
            if scene.scene().resolve_ref(target).is_none() {
                return Err(format!("missing target Loaded({local_id}) for property {property}"));
            }
            apply_written(scene, target, *property, value);
            Ok(())
        }
        Operation::SetCreated { path, id, property, value } => {
            if !path.is_empty() {
                return Err("nested artboard paths are unsupported on empty command surfaces".into());
            }
            let target = EngineObjectRef::Id(*id);
            if scene.scene().resolve_ref(target).is_none() {
                return Err(format!("missing target Id({id}) for property {property}"));
            }
            apply_written(scene, target, *property, value);
            Ok(())
        }
        Operation::Commands { path, buffer } => {
            if !path.is_empty() {
                return Err("nested artboard paths are unsupported on empty command surfaces".into());
            }
            scene.apply_command_buffer(buffer).map(drop).map_err(|err| format!("{err:?}"))
        }
        other => Err(format!("legacy operation unsupported on empty command surfaces: {other:?}")),
    }
}

fn apply_written(
    scene: &mut EngineWriter<'_>,
    target: EngineObjectRef,
    property: u16,
    value: &Written,
) {
    match value {
        Written::Number(v) => {
            let _ = scene.set_number(target, property, *v);
        }
        Written::Unsigned(v) => {
            let _ = scene.set_unsigned(target, property, *v);
        }
        Written::Bool(v) => {
            let _ = scene.set_bool(target, property, *v);
        }
        Written::Color(v) => {
            let _ = scene.set_color(target, property, *v);
        }
        Written::Text(v) => {
            let _ = scene.set_text(target, property, v);
        }
    }
}

/// Converts a round's engine press reports into `nux_scene_driver::PressReport`s.
pub fn round_presses(presses: &[EnginePressReport]) -> Vec<(EnginePressKind, PressReport<'static>)> {
    let mut out = Vec::with_capacity(presses.len());
    for press in presses {
        let Some(object) = press.object else { continue };
        let target = match object {
            EngineObjectRef::Loaded(local_id) => PressTarget::Loaded(local_id),
            EngineObjectRef::Id(id) => PressTarget::Created(id),
        };
        out.push((press.kind, PressReport { target, path: &[] }));
    }
    out
}

/// Converts a round's committed engine swipes into `nux_scene_driver::SwipeReport`s.
pub fn round_swipes(scene: &Scene, swipes: &[EngineSwipeReport]) -> Vec<SwipeReport<'static>> {
    let mut out = Vec::with_capacity(swipes.len());
    for swipe in swipes {
        let target = match scene.node_command_id(swipe.node.0) {
            Some(id) => SwipeTarget::Created(id),
            None => SwipeTarget::Loaded(swipe.node.0),
        };
        let direction = match swipe.direction {
            EngineSwipeDirection::Right => SwipeDirection::Right,
            EngineSwipeDirection::Left => SwipeDirection::Left,
            EngineSwipeDirection::Down => SwipeDirection::Down,
            EngineSwipeDirection::Up => SwipeDirection::Up,
        };
        out.push(SwipeReport { target, direction, path: &[] });
    }
    out
}

/// Returns the first live node slot matching `name` (preferring layout boxes).
pub fn find_slot_by_name(scene: &Scene, name: &str) -> Option<u32> {
    let mut fallback = None;
    for idx in 0..scene.tree.slot_count() {
        let node = NodeIdx(idx as u32);
        if !scene.tree.is_idx_alive(node) {
            continue;
        }
        if scene.node_name(node) == Some(name) {
            if scene.tree.kind(node) == NodeKind::Box {
                return Some(idx as u32);
            }
            if fallback.is_none() {
                fallback = Some(idx as u32);
            }
        }
    }
    fallback
}

/// Returns all live node slots matching `name` in slot order.
pub fn find_all_slots_by_name(scene: &Scene, name: &str) -> Vec<u32> {
    let mut out = Vec::new();
    for idx in 0..scene.tree.slot_count() {
        let node = NodeIdx(idx as u32);
        if scene.tree.is_idx_alive(node) && scene.node_name(node) == Some(name) {
            out.push(idx as u32);
        }
    }
    out
}

/// Returns `[left, top, width, height]` world bounds of `slot`.
pub fn world_bounds(scene: &Scene, slot: u32) -> Option<[f32; 4]> {
    let aabb = scene.node_world_bounds(slot)?;
    Some([aabb.min_x, aabb.min_y, aabb.max_x - aabb.min_x, aabb.max_y - aabb.min_y])
}

/// Returns `[left, top, width, height]` world bounds of the first live node named `name`.
pub fn bounds_by_name(scene: &Scene, name: &str) -> Option<[f32; 4]> {
    let slot = find_slot_by_name(scene, name)?;
    world_bounds(scene, slot)
}

/// Returns `[x, y, width, height]` solved layout rect of `slot`.
pub fn layout_rect(scene: &Scene, slot: u32) -> Option<[f32; 4]> {
    let r = scene.node_layout_rect(slot)?;
    Some([r.x, r.y, r.width, r.height])
}

/// Returns `[x, y, width, height]` solved layout rect of the first live node named `name`.
pub fn layout_rect_by_name(scene: &Scene, name: &str) -> Option<[f32; 4]> {
    let slot = find_slot_by_name(scene, name)?;
    layout_rect(scene, slot)
}

/// Draws `player` into a fresh `RecordingFactory` and returns its command stream.
pub fn draw_stream(player: &mut EnginePlayer) -> String {
    let mut factory = RecordingFactory::new();
    let mut renderer = factory.make_renderer();
    player.draw(&mut renderer, &mut factory);
    factory.stream()
}

/// Draws `player` using a caller-owned `PersistentFactory<RecordingFactory>` and returns the stream.
pub fn draw_stream_with_factory(
    player: &mut EnginePlayer,
    factory: &mut PersistentFactory<RecordingFactory>,
) -> String {
    let rec = RecordingFactory::new();
    let mut renderer = rec.make_renderer();
    player.draw(&mut renderer, factory);
    rec.stream()
}

/// Draws `player` using a caller-owned `PersistentFactory<RecordingFactory>` and returns the
/// canonical recording stream (which includes image dimensions `drawImage image={id=...,width=...,height=...}`).
pub fn draw_canonical_stream_with_factory(
    player: &mut EnginePlayer,
    factory: &mut PersistentFactory<RecordingFactory>,
) -> String {
    let rec = RecordingFactory::new();
    let mut renderer = rec.make_renderer();
    player.draw(&mut renderer, factory);
    rec.canonical_recording().stream().to_owned()
}

/// Returns all live semantic snapshot nodes for `player`.
pub fn semantic_snapshot(player: &EnginePlayer) -> Vec<SemanticNodeSnapshot> {
    player.semantic_snapshot()
}

/// Finds the first live `Paint` / `SolidColor` color (`0xAARRGGBB`) inside `slot`'s subtree.
pub fn solid_color_in_subtree(scene: &Scene, slot: u32) -> Option<u32> {
    let mut stack = vec![slot];
    while let Some(cur) = stack.pop() {
        let node = NodeIdx(cur);
        if !scene.tree.is_idx_alive(node) {
            continue;
        }
        if scene.tree.kind(node) == NodeKind::Paint {
            let pid = nux::engine::PaintId(scene.tree.payload(node));
            if let Some(paint) = scene.shapes.paint(pid) {
                return Some(paint.color);
            }
        }
        if let Some(nux::engine::OwnedPropertyValue::Color(c)) =
            scene.read_property(cur, 37, nux::engine::DriverPropertyKind::Color)
        {
            return Some(c);
        }
        let children = scene.node_children(cur);
        for child in children.into_iter().rev() {
            stack.push(child);
        }
    }
    None
}

/// Finds a component ID by name in `plan`.
pub fn component_by_name(plan: &Plan, name: &str) -> ComponentId {
    let t = plan.tables();
    (0..t.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| t.string(t.components[one.index()].name) == Some(name))
        .unwrap_or_else(|| panic!("component {name:?} not found"))
}
