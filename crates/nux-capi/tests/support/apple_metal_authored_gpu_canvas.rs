//! Exercise the real Apple CAPI import/player/drawable route, without replacing
//! its selected ORE context or replay host with a test implementation.
use super::{assert_result, operation, readable_layer, render, renderer, scheduling, string_view};
use nux_capi::*;
use nux_runtime::page_player::command_buffer::encode_commands;
use nux_runtime::page_player::{Command, CommandValue, ObjectRef};
use nux_schema::definition_by_name;
use objc2::rc::{Retained, autoreleasepool};
use objc2_metal::{MTLBuffer, MTLDevice, MTLResourceOptions};
use std::ffi::c_void;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use runtime_test_support::authored_msl_gpu_canvas::{
    EXPECTED_PIXEL, HEIGHT, WIDTH, imported_file, script_payload, shader_payload,
};

fn imported_player(renderer: *mut NuxRenderer, native_authority: bool) -> *mut NuxPlayer {
    let bytes = imported_file();
    let host = NuxHostCommandImportConfig {
        module_name: string_view("bridge"),
        ..NuxHostCommandImportConfig::default()
    };
    let config = NuxFileImportConfig {
        host_commands: &host,
        ..NuxFileImportConfig::default()
    };
    let mut file = ptr::null_mut();
    let mut result = ptr::null_mut();
    // SAFETY: the shared repository fixture is the trusted exporter boundary
    // for these exact reviewed MSL/RSTB/Luau bytes. The comparison import uses
    // the same script authorization and bytes but grants no native-code proof.
    let status = unsafe {
        if native_authority {
            nux_file_import_metal_with_trusted_native_shaders(
                renderer,
                bytes.as_ptr(),
                bytes.len(),
                &config,
                &raw mut file,
                &raw mut result,
            )
        } else {
            nux_file_import_metal(
                renderer,
                bytes.as_ptr(),
                bytes.len(),
                &config,
                &raw mut file,
                &raw mut result,
            )
        }
    };
    unsafe { assert_result(result, NuxStatus::Ok) };
    assert_eq!(status, NuxStatus::Ok);
    let mut artboard = ptr::null_mut();
    assert_eq!(
        unsafe { nux_artboard_instance_new(file, 0, &raw mut artboard) },
        NuxStatus::Ok
    );
    let mut player = ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_new_static(artboard, &raw mut player) },
        NuxStatus::Ok
    );
    assert!(scheduling(player, 0.0).render_required);
    // The player must retain the native File, scripts, recorder and resources
    // after the embedding releases both independent import handles.
    assert_eq!(
        unsafe { nux_artboard_instance_free(artboard) },
        NuxStatus::Ok
    );
    assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
    player
}

unsafe extern "C" fn completed(context: *mut c_void) {
    // SAFETY: one Arc strong reference is transferred into each operation;
    // the CAPI completion contract consumes it exactly once on its queue.
    let count = unsafe { Arc::from_raw(context.cast::<AtomicUsize>()) };
    count.fetch_add(1, Ordering::Release);
}

fn assert_pixels(pixels: &[u8], stride: usize, expected_bgra: [u8; 4], frame: usize) {
    assert_eq!(pixels.len(), stride * (HEIGHT as usize));
    for y in 0..(HEIGHT as usize) {
        let row = &pixels[y * stride..y * stride + (WIDTH as usize) * 4];
        let mismatch = row
            .chunks_exact(4)
            .enumerate()
            .find(|(_, pixel)| *pixel != expected_bgra);
        assert!(
            mismatch.is_none(),
            "CAPI frame {frame} row {y} pixel mismatch: {mismatch:?}; expected {expected_bgra:?}"
        );
    }
}

fn render_two_frames(native_authority: bool) {
    autoreleasepool(|_| {
        let renderer = renderer(WIDTH, HEIGHT);
        let player = imported_player(renderer, native_authority);
        let surface = readable_layer(renderer, WIDTH, HEIGHT);
        let device = surface.device().expect("Metal device");
        let stride = ((WIDTH as usize) * 4).div_ceil(256) * 256;
        let length = stride * (HEIGHT as usize);
        let readback = device
            .newBufferWithLength_options(length, MTLResourceOptions::StorageModeShared)
            .expect("shared readback buffer");
        for frame in 0..2 {
            if frame != 0 {
                scheduling(player, 1.0 / 60.0);
            }
            let drawable = surface
                .nextDrawable()
                .expect("required live Metal drawable");
            let completion = Arc::new(AtomicUsize::new(0));
            let mut operation = operation(
                NUX_METAL_DRAWABLE_STATE_AVAILABLE,
                Retained::as_ptr(&drawable).cast_mut().cast(),
            );
            operation.clear_color = 0xff11_2233;
            operation.readback_buffer = Retained::as_ptr(&readback).cast_mut().cast();
            operation.readback_bytes_per_row = stride;
            operation.completion_context = Arc::into_raw(completion.clone()).cast_mut().cast();
            operation.completion_callback = Some(completed);
            let outcome = unsafe { render(renderer, player, operation, NuxStatus::Ok) };
            assert_eq!(outcome.disposition, NUX_RENDERER_DISPOSITION_PRESENTED);
            assert_eq!(outcome.health, NUX_RENDERER_HEALTH_HEALTHY);
            assert_eq!((outcome.pixel_width, outcome.pixel_height), (WIDTH, HEIGHT));
            let deadline = Instant::now() + Duration::from_secs(30);
            while completion.load(Ordering::Acquire) == 0 && Instant::now() < deadline {
                std::thread::yield_now();
            }
            assert_eq!(completion.load(Ordering::Acquire), 1, "frame completion");
            let pixels = unsafe {
                std::slice::from_raw_parts(readback.contents().as_ptr().cast::<u8>(), length)
            };
            if native_authority {
                assert!(
                    outcome.draw_calls > 0,
                    "the GPUCanvas image must reach the drawable"
                );
                let [red, green, blue, alpha] = EXPECTED_PIXEL;
                assert_pixels(pixels, stride, [blue, green, red, alpha], frame);
            } else {
                // e949 lookup returns nil when no permitted native shader can
                // be built. The generator's assertion is logged and leaves the
                // scripted drawable inert; the CAPI may still present its clear.
                assert_eq!(
                    outcome.draw_calls, 0,
                    "generic trust must not execute native GPU work"
                );
                assert_pixels(pixels, stride, [0x33, 0x22, 0x11, 0xff], frame);
            }
        }
        assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
        assert_eq!(unsafe { nux_renderer_free(renderer) }, NuxStatus::Ok);
    });
}

#[test]
fn trusted_gpu_canvas_replays_to_real_drawables_after_import_handles_are_released() {
    render_two_frames(true);
}

#[test]
fn generic_script_trust_cannot_render_native_gpu_canvas() {
    render_two_frames(false);
}

fn schema_type_key(name: &str) -> u16 {
    definition_by_name(name).expect("schema type").type_key.int
}

fn schema_property_key(owner: &str, name: &str) -> u16 {
    let def = definition_by_name(owner).expect("schema owner");
    std::iter::once(def)
        .chain(def.ancestors.iter().filter_map(|a| definition_by_name(a)))
        .flat_map(|d| d.properties)
        .find(|p| p.name == name)
        .expect("schema property")
        .key
        .int
}

struct MountOnceDriver {
    commands: Option<Vec<u8>>,
    applied_status: Option<NuxStatus>,
    applied_refusal: Option<u32>,
    applied_reason: String,
}

unsafe extern "C" fn mount_once_drive(
    context: *mut c_void,
    round: *const NuxPlayerDriverRound,
    writer: *mut NuxSceneWriter,
) -> NuxStatus {
    let driver = unsafe { &mut *context.cast::<MountOnceDriver>() };
    if unsafe { (*round).index } != 0 {
        return NuxStatus::Ok;
    }
    let Some(bytes) = driver.commands.take() else {
        return NuxStatus::Ok;
    };
    let target = NuxSceneObject {
        struct_size: u32::try_from(std::mem::size_of::<NuxSceneObject>()).unwrap(),
        local_id: 0,
        path: ptr::null(),
        path_len: 0,
        row_keys: ptr::null(),
        row_key_count: 0,
        object_kind: NUX_SCENE_COMMAND_OBJECT_LOADED,
        created_id: 0,
    };
    let mut outcome = NuxSceneCommandOutcome {
        struct_size: u32::try_from(std::mem::size_of::<NuxSceneCommandOutcome>()).unwrap(),
        refusal: u32::MAX,
        problem: 0,
        has_command_index: false,
        command_index: 0,
        has_byte_offset: false,
        byte_offset: 0,
        reason: NuxStringView::default(),
        revision: 0,
        rebuilt: false,
        created: ptr::null(),
        created_count: 0,
        dropped: ptr::null(),
        dropped_count: 0,
        moved: ptr::null(),
        moved_count: 0,
        played: ptr::null(),
        played_count: 0,
        ended: ptr::null(),
        ended_count: 0,
    };
    let status = unsafe {
        nux_scene_writer_apply_commands(
            writer,
            &target,
            bytes.as_ptr(),
            bytes.len(),
            &raw mut outcome,
        )
    };
    driver.applied_status = Some(status);
    driver.applied_refusal = Some(outcome.refusal);
    if !outcome.reason.data.is_null() && outcome.reason.len > 0 {
        let slice = unsafe {
            std::slice::from_raw_parts(outcome.reason.data.cast::<u8>(), outcome.reason.len)
        };
        driver.applied_reason = String::from_utf8_lossy(slice).into_owned();
    }
    NuxStatus::Ok
}

#[derive(Clone, Copy)]
enum EmptySurfaceRegistration {
    TrustedShaderBeforeScript,
    TrustedShaderAfterScript,
    PortableShaderBeforeScript,
    PortableShaderAfterScript,
    TrustedOverwrittenByPortableBeforeScript,
    TrustedOverwrittenByPortableSameBytesAfterScript,
    TrustedSiblingPreservedAfterPortableSameBytesOverwrite,
    TrustedPreservedAfterFailedPortableReplacement,
}

impl EmptySurfaceRegistration {
    fn expects_native_draw(self) -> bool {
        matches!(
            self,
            Self::TrustedShaderBeforeScript
                | Self::TrustedShaderAfterScript
                | Self::TrustedSiblingPreservedAfterPortableSameBytesOverwrite
                | Self::TrustedPreservedAfterFailedPortableReplacement
        )
    }
}

fn empty_surface_player(
    renderer: *mut NuxRenderer,
    mode: EmptySurfaceRegistration,
) -> *mut NuxPlayer {
    let shader = shader_payload();
    let script = script_payload();
    let mut file = ptr::null_mut();
    let mut result = ptr::null_mut();
    let status = unsafe {
        nux_file_new_empty_metal(
            renderer,
            WIDTH as f32,
            HEIGHT as f32,
            &raw mut file,
            &raw mut result,
        )
    };
    unsafe { assert_result(result, NuxStatus::Ok) };
    assert_eq!(status, NuxStatus::Ok);

    let register_trusted_named = |file: *mut NuxFile, name: &str| unsafe {
        assert_eq!(
            nux_file_register_shader_with_trusted_native_shaders(
                file,
                string_view(name),
                shader.as_ptr(),
                shader.len(),
            ),
            NuxStatus::Ok
        );
    };
    let register_portable_named = |file: *mut NuxFile, name: &str| unsafe {
        assert_eq!(
            nux_file_register_shader(file, string_view(name), shader.as_ptr(), shader.len()),
            NuxStatus::Ok
        );
    };
    let register_trusted = |file: *mut NuxFile| register_trusted_named(file, "scene");
    let register_portable = |file: *mut NuxFile| register_portable_named(file, "scene");
    let register_script = |file: *mut NuxFile| unsafe {
        assert_eq!(
            nux_file_register_script(
                file,
                string_view("OreMetalProbe"),
                script.as_ptr(),
                script.len(),
            ),
            NuxStatus::Ok
        );
    };
    let bad_rstb = [0u8, b'N', b'O', b'P', b'E'];

    match mode {
        EmptySurfaceRegistration::TrustedShaderBeforeScript => {
            register_trusted(file);
            register_script(file);
        }
        EmptySurfaceRegistration::TrustedShaderAfterScript => {
            register_script(file);
            register_trusted(file);
        }
        EmptySurfaceRegistration::PortableShaderBeforeScript => {
            register_portable(file);
            register_script(file);
        }
        EmptySurfaceRegistration::PortableShaderAfterScript => {
            register_script(file);
            register_portable(file);
        }
        EmptySurfaceRegistration::TrustedOverwrittenByPortableBeforeScript => {
            register_trusted(file);
            register_portable(file);
            register_script(file);
        }
        EmptySurfaceRegistration::TrustedOverwrittenByPortableSameBytesAfterScript => {
            register_trusted(file);
            register_script(file);
            register_portable(file);
        }
        EmptySurfaceRegistration::TrustedSiblingPreservedAfterPortableSameBytesOverwrite => {
            register_trusted_named(file, "other");
            register_trusted_named(file, "scene");
            register_script(file);
            register_portable_named(file, "other");
        }
        EmptySurfaceRegistration::TrustedPreservedAfterFailedPortableReplacement => {
            register_trusted(file);
            register_script(file);
            assert_eq!(
                unsafe {
                    nux_file_register_shader(
                        file,
                        string_view("scene"),
                        bad_rstb.as_ptr(),
                        bad_rstb.len(),
                    )
                },
                NuxStatus::ImportError
            );
        }
    }

    let mut artboard = ptr::null_mut();
    assert_eq!(
        unsafe { nux_artboard_instance_new(file, 0, &raw mut artboard) },
        NuxStatus::Ok
    );
    let mut player = ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_new_default(artboard, &raw mut player) },
        NuxStatus::Ok
    );

    let build = vec![
        Command::Create {
            id: 1,
            kind: schema_type_key("LayoutComponent"),
            parent: Some(ObjectRef::Loaded(0)),
            after: None,
        },
        Command::Create {
            id: 2,
            kind: schema_type_key("LayoutComponentStyle"),
            parent: Some(ObjectRef::Id(1)),
            after: None,
        },
        Command::Set {
            object: ObjectRef::Id(1),
            property: schema_property_key("LayoutComponent", "styleId"),
            value: CommandValue::Id(ObjectRef::Id(2)),
        },
        Command::Create {
            id: 10,
            kind: schema_type_key("ScriptedDrawable"),
            parent: Some(ObjectRef::Id(1)),
            after: Some(ObjectRef::Id(2)),
        },
        Command::Set {
            object: ObjectRef::Id(10),
            property: schema_property_key("ScriptedDrawable", "scriptAssetId"),
            value: CommandValue::Asset("OreMetalProbe".to_owned()),
        },
    ];
    let mut driver = MountOnceDriver {
        commands: Some(encode_commands(&build).expect("encode ScriptedDrawable mount")),
        applied_status: None,
        applied_refusal: None,
        applied_reason: String::new(),
    };
    let table = NuxPlayerDriver {
        struct_size: u32::try_from(std::mem::size_of::<NuxPlayerDriver>()).unwrap(),
        context: (&raw mut driver).cast(),
        drive: Some(mount_once_drive),
        release: None,
    };
    assert_eq!(
        unsafe { nux_player_driver_set(player, &table) },
        NuxStatus::Ok
    );
    assert!(scheduling(player, 0.0).render_required);
    assert_eq!(
        driver.applied_status,
        Some(NuxStatus::Ok),
        "command batch failed: refusal={:?} reason={}",
        driver.applied_refusal,
        driver.applied_reason
    );
    assert_eq!(
        driver.applied_refusal,
        Some(NUX_SCENE_COMMAND_REFUSAL_NONE),
        "command batch refused: {}",
        driver.applied_reason
    );
    assert_eq!(unsafe { nux_player_driver_clear(player) }, NuxStatus::Ok);

    assert_eq!(
        unsafe { nux_artboard_instance_free(artboard) },
        NuxStatus::Ok
    );
    assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
    player
}

fn render_empty_surface_two_frames(mode: EmptySurfaceRegistration) {
    autoreleasepool(|_| {
        let renderer = renderer(WIDTH, HEIGHT);
        let player = empty_surface_player(renderer, mode);
        let surface = readable_layer(renderer, WIDTH, HEIGHT);
        let device = surface.device().expect("Metal device");
        let stride = ((WIDTH as usize) * 4).div_ceil(256) * 256;
        let length = stride * (HEIGHT as usize);
        let readback = device
            .newBufferWithLength_options(length, MTLResourceOptions::StorageModeShared)
            .expect("shared readback buffer");
        for frame in 0..2 {
            if frame != 0 {
                scheduling(player, 1.0 / 60.0);
            }
            let drawable = surface
                .nextDrawable()
                .expect("required live Metal drawable");
            let completion = Arc::new(AtomicUsize::new(0));
            let mut operation = operation(
                NUX_METAL_DRAWABLE_STATE_AVAILABLE,
                Retained::as_ptr(&drawable).cast_mut().cast(),
            );
            operation.clear_color = 0xff11_2233;
            operation.readback_buffer = Retained::as_ptr(&readback).cast_mut().cast();
            operation.readback_bytes_per_row = stride;
            operation.completion_context = Arc::into_raw(completion.clone()).cast_mut().cast();
            operation.completion_callback = Some(completed);
            let outcome = unsafe { render(renderer, player, operation, NuxStatus::Ok) };
            assert_eq!(outcome.disposition, NUX_RENDERER_DISPOSITION_PRESENTED);
            assert_eq!(outcome.health, NUX_RENDERER_HEALTH_HEALTHY);
            assert_eq!((outcome.pixel_width, outcome.pixel_height), (WIDTH, HEIGHT));
            let deadline = Instant::now() + Duration::from_secs(30);
            while completion.load(Ordering::Acquire) == 0 && Instant::now() < deadline {
                std::thread::yield_now();
            }
            assert_eq!(completion.load(Ordering::Acquire), 1, "frame completion");
            let pixels = unsafe {
                std::slice::from_raw_parts(readback.contents().as_ptr().cast::<u8>(), length)
            };
            if mode.expects_native_draw() {
                assert!(
                    outcome.draw_calls > 0,
                    "trusted empty-surface GPUCanvas image must reach the drawable"
                );
                let [red, green, blue, alpha] = EXPECTED_PIXEL;
                assert_pixels(pixels, stride, [blue, green, red, alpha], frame);
            } else {
                assert_eq!(
                    outcome.draw_calls, 0,
                    "untrusted empty-surface shader must not execute native GPU work"
                );
                assert_pixels(pixels, stride, [0x33, 0x22, 0x11, 0xff], frame);
            }
        }
        assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
        assert_eq!(unsafe { nux_renderer_free(renderer) }, NuxStatus::Ok);
    });
}

#[test]
fn empty_surface_trusted_shader_before_script_renders_native_gpu_canvas() {
    render_empty_surface_two_frames(EmptySurfaceRegistration::TrustedShaderBeforeScript);
}

#[test]
fn empty_surface_trusted_shader_after_script_renders_native_gpu_canvas() {
    render_empty_surface_two_frames(EmptySurfaceRegistration::TrustedShaderAfterScript);
}

#[test]
fn empty_surface_portable_shader_cannot_render_native_gpu_canvas() {
    render_empty_surface_two_frames(EmptySurfaceRegistration::PortableShaderBeforeScript);
    render_empty_surface_two_frames(EmptySurfaceRegistration::PortableShaderAfterScript);
}

#[test]
fn empty_surface_portable_overwrite_clears_pending_native_shader_provenance() {
    render_empty_surface_two_frames(
        EmptySurfaceRegistration::TrustedOverwrittenByPortableBeforeScript,
    );
}

#[test]
fn empty_surface_portable_overwrite_after_script_clears_native_shader_provenance() {
    render_empty_surface_two_frames(
        EmptySurfaceRegistration::TrustedOverwrittenByPortableSameBytesAfterScript,
    );
}

#[test]
fn empty_surface_portable_overwrite_of_sibling_preserves_other_trusted_shader() {
    render_empty_surface_two_frames(
        EmptySurfaceRegistration::TrustedSiblingPreservedAfterPortableSameBytesOverwrite,
    );
}

#[test]
fn empty_surface_failed_portable_replacement_preserves_trusted_shader_provenance() {
    render_empty_surface_two_frames(
        EmptySurfaceRegistration::TrustedPreservedAfterFailedPortableReplacement,
    );
}
