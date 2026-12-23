//! Narrow trusted authored-data seam for the Android product distribution.
//!
//! Android ships `nux-capi` directly, so its explicit trusted-WGSL entrypoint
//! lives in this feature-gated leaf. The portable configured-import symbols
//! remain product-neutral and cannot assert trusted-exporter provenance.

#[cfg(feature = "android-authored-wgsl")]
use super::{NuxFile, NuxStatus, NuxStringView};

/// Register or update caller-authenticated enveloped RSTB shader bytes by name
/// directly on `file` with trusted WGSL-exporter provenance for native Android
/// Vulkan SPIR-V execution.
///
/// This function performs no package or signature verification. The Android
/// caller must verify the signed release envelope before selecting this
/// entrypoint, and must establish that the shader payload came from the trusted
/// exporter. Works identically whether called before or after
/// [`super::nux_file_register_script`].
///
/// # Safety
///
/// The pointers and lengths must satisfy the same contract as
/// [`super::nux_file_register_shader`].
#[unsafe(no_mangle)]
#[cfg(feature = "android-authored-wgsl")]
pub unsafe extern "C" fn nux_file_register_shader_with_trusted_wgsl(
    file: *mut NuxFile,
    name: NuxStringView,
    bytes: *const u8,
    len: usize,
) -> NuxStatus {
    super::ffi_guard(NuxStatus::RuntimeError, || unsafe {
        super::register_shader_with_authority_unguarded(file, name, bytes, len, true)
    })
}

#[cfg(all(test, feature = "android-authored-wgsl"))]
mod tests {
    use std::any::Any;
    use std::cell::Cell;
    use std::ptr;
    use std::rc::Rc;
    use std::sync::Arc;

    use nux::render_api::RawPath;
    use nux::{
        ColorInt, Factory, FillRule, GpuCanvasError, GpuCanvasShader, ImageDecodeError,
        PersistentFactory, RenderBuffer, RenderBufferFlags, RenderBufferType,
        RenderGpuCanvasShader, RenderImage, RenderPaint, RenderPath, RenderShader,
    };
    use nux_luau_compiler::functions::luau_compile::luau_compile;
    use nux_render_api::RecordingFactory;
    use nux_schema::definition_by_name;

    use super::*;
    use crate::NuxStringView;

    const SCRIPT: &[u8] = br#"
return function(context)
    local shader = context:shader("scene")
    local pipeline = GPUPipeline.new {
        vertex = { module = shader, entryPoint = "vs_main" },
        fragment = { module = shader, entryPoint = "fs_main" },
        vertexLayout = {},
        colorTargets = { { format = "rgba8unorm" } },
    }
    return { draw = function(self, renderer) end }
end
"#;

    const PINNED_GPU_CANVAS_WGSL: &str =
        include_str!("../tests/fixtures/univ-2781-gpu-canvas.wgsl");
    // Authored test reflection for the pinned WGSL source, emitted with the
    // current v3/allocator-v2 header; not an unchanged historical RSTB blob.
    const PINNED_GPU_CANVAS_BINDING_MAP: &[u8] = &[
        0x03, 0x02, 0x0e, 0x00, 0x01, 0x00, 0x00, 0x00, 9, 0, 0, 0, 0x00, 0x00, 0x00, 0x02, 0x00,
        0xff, 0xff, 0x00, 0x00, 0xff, 0xff, 0x00, 0x00, 0x00,
    ];

    fn compile_luau(source: &[u8]) -> Vec<u8> {
        nux_luau_common::set_all_flags(true);
        let mut output_size = 0;
        let output = luau_compile(
            source.as_ptr().cast(),
            source.len(),
            ptr::null_mut(),
            &mut output_size,
        );
        assert!(!output.is_null());
        // SAFETY: luaur returns a valid allocation containing output_size bytes.
        unsafe { std::slice::from_raw_parts(output.cast(), output_size) }.to_vec()
    }

    fn property_key(type_name: &str, property_name: &str) -> u16 {
        let definition = definition_by_name(type_name).expect("fixture type exists");
        definition
            .properties
            .iter()
            .chain(definition.ancestors.iter().flat_map(|ancestor| {
                definition_by_name(ancestor)
                    .expect("fixture ancestor exists")
                    .properties
                    .iter()
            }))
            .find(|property| property.name == property_name)
            .expect("fixture property exists")
            .key
            .int
    }

    fn put_string(bytes: &mut Vec<u8>, value: &str) {
        bytes.extend_from_slice(&(value.len() as u16).to_le_bytes());
        bytes.extend_from_slice(value.as_bytes());
    }

    fn shader_payload() -> Vec<u8> {
        let mut source = vec![2, 0];
        put_string(&mut source, "vs_main");
        put_string(&mut source, "vs_main");
        source.push(1);
        put_string(&mut source, "fs_main");
        put_string(&mut source, "fs_main");
        source.extend_from_slice(&(PINNED_GPU_CANVAS_WGSL.len() as u32).to_le_bytes());
        source.extend_from_slice(PINNED_GPU_CANVAS_WGSL.as_bytes());

        let mut payload = vec![0];
        payload.extend_from_slice(&0x5253_5442u32.to_le_bytes());
        payload.extend_from_slice(&4u16.to_le_bytes());
        payload.extend_from_slice(&[2, 0, 0]);
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&(source.len() as u32).to_le_bytes());
        payload.push(16);
        payload.extend_from_slice(&(source.len() as u32).to_le_bytes());
        payload.extend_from_slice(&(PINNED_GPU_CANVAS_BINDING_MAP.len() as u32).to_le_bytes());
        payload.extend(source);
        payload.extend_from_slice(PINNED_GPU_CANVAS_BINDING_MAP);
        payload
    }

    struct ShaderOccurrence(nux_ore_metal::gpu_resource::AnyResourceHandle);

    impl RenderGpuCanvasShader for ShaderOccurrence {
        fn ore_shader_entry(
            &self,
            _stage: nux_render_api::GpuCanvasShaderStage,
            _physical_entry: &str,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            Some(self.0.clone())
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    struct ShaderProbeFactory {
        inner: RecordingFactory,
        shader_count: Rc<Cell<usize>>,
        gpu: runtime_test_support::recording_gpu::RecordingGpu,
    }

    impl Factory for ShaderProbeFactory {
        fn is_render_context(&self) -> bool {
            true
        }

        fn ore(&mut self) -> Option<nux_render_api::OreContextHandle> {
            Some(self.gpu.context.clone())
        }

        fn make_render_buffer(
            &mut self,
            buffer_type: RenderBufferType,
            flags: RenderBufferFlags,
            size_in_bytes: usize,
        ) -> Box<dyn RenderBuffer> {
            self.inner
                .make_render_buffer(buffer_type, flags, size_in_bytes)
        }

        fn make_linear_gradient(
            &mut self,
            sx: f32,
            sy: f32,
            ex: f32,
            ey: f32,
            colors: &[ColorInt],
            stops: &[f32],
        ) -> Box<dyn RenderShader> {
            self.inner
                .make_linear_gradient(sx, sy, ex, ey, colors, stops)
        }

        fn make_radial_gradient(
            &mut self,
            cx: f32,
            cy: f32,
            radius: f32,
            colors: &[ColorInt],
            stops: &[f32],
        ) -> Box<dyn RenderShader> {
            self.inner
                .make_radial_gradient(cx, cy, radius, colors, stops)
        }

        fn make_render_path(&mut self, path: RawPath, fill_rule: FillRule) -> Box<dyn RenderPath> {
            self.inner.make_render_path(path, fill_rule)
        }

        fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
            self.inner.make_empty_render_path()
        }

        fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
            self.inner.make_render_paint()
        }

        fn decode_image(&mut self, data: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
            self.inner.decode_image(data)
        }

        fn make_gpu_canvas_shader(
            &mut self,
            shader: &GpuCanvasShader,
        ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
            self.shader_count.set(
                self.shader_count
                    .get()
                    .checked_add(1)
                    .expect("fixture shader count overflow"),
            );
            Ok(Arc::new(ShaderOccurrence(
                self.gpu.shader(self.shader_count.get() as u64, shader),
            )))
        }
    }

    fn string_view(value: &str) -> NuxStringView {
        NuxStringView {
            data: value.as_ptr().cast(),
            len: value.len(),
        }
    }

    #[derive(Clone, Copy)]
    enum EmptySurfaceShaderMode {
        TrustedBeforeScript,
        TrustedAfterScript,
        PortableBeforeScript,
        PortableAfterScript,
        TrustedOverwrittenByPortableBeforeScript,
        TrustedOverwrittenByPortableSameBytesAfterScript,
        TrustedSiblingPreservedAfterPortableSameBytesOverwrite,
        TrustedPreservedAfterFailedPortableReplacement,
        TrustedBeforeFailedScriptThenValidScript,
    }

    struct MountOnceDriver {
        commands: Option<Vec<u8>>,
        applied_status: Option<NuxStatus>,
        applied_refusal: Option<u32>,
        applied_reason: String,
    }

    unsafe extern "C" fn mount_once_drive(
        context: *mut std::ffi::c_void,
        round: *const crate::NuxPlayerDriverRound,
        writer: *mut crate::NuxSceneWriter,
    ) -> NuxStatus {
        let driver = unsafe { &mut *context.cast::<MountOnceDriver>() };
        if unsafe { (*round).index } != 0 {
            return NuxStatus::Ok;
        }
        let Some(bytes) = driver.commands.take() else {
            return NuxStatus::Ok;
        };
        let target = crate::NuxSceneObject {
            struct_size: u32::try_from(std::mem::size_of::<crate::NuxSceneObject>())
                .expect("NuxSceneObject size fits in u32"),
            local_id: 0,
            path: ptr::null(),
            path_len: 0,
            row_keys: ptr::null(),
            row_key_count: 0,
            object_kind: crate::NUX_SCENE_COMMAND_OBJECT_LOADED,
            created_id: 0,
        };
        let mut outcome = crate::NuxSceneCommandOutcome {
            struct_size: u32::try_from(std::mem::size_of::<crate::NuxSceneCommandOutcome>())
                .expect("NuxSceneCommandOutcome size fits in u32"),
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
            crate::nux_scene_writer_apply_commands(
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

    fn run_empty_surface_shader_probe(mode: EmptySurfaceShaderMode) -> (bool, usize) {
        use runtime_test_support::nxcb_wire::{WireCommandBuffer, WireObjectRef};

        let shader = shader_payload();
        let mut script = vec![0];
        script.extend(compile_luau(SCRIPT));
        let broken_script = [0u8, 0xff, 0xfe, 0xfd];

        let shader_count = Rc::new(Cell::new(0));
        let factory = PersistentFactory::new(ShaderProbeFactory {
            inner: RecordingFactory::new(),
            shader_count: Rc::clone(&shader_count),
            gpu: runtime_test_support::recording_gpu::RecordingGpu::new(),
        });
        let raw_file = crate::create_empty_file_with_factory(
            32.0,
            24.0,
            Box::new(factory),
            crate::RendererDomainBinding::Callbacks {
                table: Arc::new(crate::NuxRenderCallbacks::default()),
                factory: PersistentFactory::new(crate::CallbackFactory::new(
                    crate::NuxRenderCallbacks::default(),
                )),
            },
        )
        .expect("empty surface file");
        let handle = Box::into_raw(Box::new(raw_file));
        crate::register_handle(handle, crate::HandleKind::File, std::thread::current().id());

        let register_trusted_named = |file: *mut NuxFile, name: &str| unsafe {
            assert_eq!(
                nux_file_register_shader_with_trusted_wgsl(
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
                crate::nux_file_register_shader(
                    file,
                    string_view(name),
                    shader.as_ptr(),
                    shader.len(),
                ),
                NuxStatus::Ok
            );
        };
        let register_trusted = |file: *mut NuxFile| register_trusted_named(file, "scene");
        let register_portable = |file: *mut NuxFile| register_portable_named(file, "scene");
        let register_script = |file: *mut NuxFile| unsafe {
            assert_eq!(
                crate::nux_file_register_script(
                    file,
                    string_view("ShaderProbe"),
                    script.as_ptr(),
                    script.len(),
                ),
                NuxStatus::Ok
            );
        };
        let bad_rstb = [0u8, b'N', b'O', b'P', b'E'];

        match mode {
            EmptySurfaceShaderMode::TrustedBeforeScript => {
                register_trusted(handle);
                register_script(handle);
            }
            EmptySurfaceShaderMode::TrustedAfterScript => {
                register_script(handle);
                register_trusted(handle);
            }
            EmptySurfaceShaderMode::PortableBeforeScript => {
                register_portable(handle);
                register_script(handle);
            }
            EmptySurfaceShaderMode::PortableAfterScript => {
                register_script(handle);
                register_portable(handle);
            }
            EmptySurfaceShaderMode::TrustedOverwrittenByPortableBeforeScript => {
                register_trusted(handle);
                register_portable(handle);
                register_script(handle);
            }
            EmptySurfaceShaderMode::TrustedOverwrittenByPortableSameBytesAfterScript => {
                register_trusted(handle);
                register_script(handle);
                register_portable(handle);
            }
            EmptySurfaceShaderMode::TrustedSiblingPreservedAfterPortableSameBytesOverwrite => {
                register_trusted_named(handle, "other");
                register_trusted_named(handle, "scene");
                register_script(handle);
                register_portable_named(handle, "other");
            }
            EmptySurfaceShaderMode::TrustedPreservedAfterFailedPortableReplacement => {
                register_trusted(handle);
                register_script(handle);
                assert_eq!(
                    unsafe {
                        crate::nux_file_register_shader(
                            handle,
                            string_view("scene"),
                            bad_rstb.as_ptr(),
                            bad_rstb.len(),
                        )
                    },
                    NuxStatus::ImportError
                );
            }
            EmptySurfaceShaderMode::TrustedBeforeFailedScriptThenValidScript => {
                register_trusted(handle);
                assert_eq!(
                    unsafe {
                        crate::nux_file_register_script(
                            handle,
                            string_view("BrokenProbe"),
                            broken_script.as_ptr(),
                            broken_script.len(),
                        )
                    },
                    NuxStatus::ImportError
                );
                register_script(handle);
            }
        }

        let mut artboard = ptr::null_mut();
        assert_eq!(
            unsafe { crate::nux_artboard_instance_new(handle, 0, &raw mut artboard) },
            NuxStatus::Ok
        );
        let mut player = ptr::null_mut();
        assert_eq!(
            unsafe { crate::nux_player_new_default(artboard, &raw mut player) },
            NuxStatus::Ok
        );

        let kind = |name: &str| definition_by_name(name).expect("schema type").type_key.int;
        let mut builder = WireCommandBuffer::new(crate::NUX_SCENE_COMMAND_SCHEMA_DIGEST);
        builder
            .create(
                1,
                kind("LayoutComponent"),
                Some(WireObjectRef::Loaded(0)),
                None,
            )
            .create(
                2,
                kind("LayoutComponentStyle"),
                Some(WireObjectRef::Id(1)),
                None,
            )
            .set_id(
                WireObjectRef::Id(1),
                property_key("LayoutComponent", "styleId"),
                WireObjectRef::Id(2),
            )
            .create(
                10,
                kind("ScriptedDrawable"),
                Some(WireObjectRef::Id(1)),
                Some(WireObjectRef::Id(2)),
            )
            .set_asset(
                WireObjectRef::Id(10),
                property_key("ScriptedDrawable", "scriptAssetId"),
                "ShaderProbe",
            );
        let mut driver = MountOnceDriver {
            commands: Some(builder.finish()),
            applied_status: None,
            applied_refusal: None,
            applied_reason: String::new(),
        };
        let table = crate::NuxPlayerDriver {
            struct_size: u32::try_from(std::mem::size_of::<crate::NuxPlayerDriver>())
                .expect("NuxPlayerDriver size fits in u32"),
            context: (&raw mut driver).cast(),
            drive: Some(mount_once_drive),
            release: None,
        };
        assert_eq!(
            unsafe { crate::nux_player_driver_set(player, &table) },
            NuxStatus::Ok
        );
        let input = crate::NuxPlayerStep {
            elapsed_seconds: 0.0,
            ..crate::NuxPlayerStep::default()
        };
        let mut step_result = ptr::null_mut();
        assert_eq!(
            unsafe { crate::nux_player_step(player, &input, &raw mut step_result) },
            NuxStatus::Ok
        );
        assert_eq!(
            unsafe { crate::nux_player_step_result_free(step_result) },
            NuxStatus::Ok
        );
        assert_eq!(
            driver.applied_status,
            Some(NuxStatus::Ok),
            "command batch failed: refusal={:?} reason={}",
            driver.applied_refusal,
            driver.applied_reason
        );
        assert_eq!(
            driver.applied_refusal,
            Some(crate::NUX_SCENE_COMMAND_REFUSAL_NONE),
            "command batch refused: {}",
            driver.applied_reason
        );
        assert_eq!(
            unsafe { crate::nux_player_driver_clear(player) },
            NuxStatus::Ok
        );

        let initialized = {
            let ab = unsafe { &*artboard };
            ab.occurrence
                .engine
                .as_ref()
                .expect("engine occurrence")
                .borrow()
                .player
                .scene
                .scripts
                .has_initialized_script()
        };
        assert_eq!(unsafe { crate::nux_player_free(player) }, NuxStatus::Ok);
        assert_eq!(
            unsafe { crate::nux_artboard_instance_free(artboard) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { crate::nux_file_free(handle) }, NuxStatus::Ok);
        (initialized, shader_count.get())
    }

    #[test]
    fn empty_surface_only_trusted_wgsl_registration_builds_the_pinned_gpu_canvas_pipeline() {
        for mode in [
            EmptySurfaceShaderMode::TrustedBeforeScript,
            EmptySurfaceShaderMode::TrustedAfterScript,
            EmptySurfaceShaderMode::TrustedSiblingPreservedAfterPortableSameBytesOverwrite,
            EmptySurfaceShaderMode::TrustedPreservedAfterFailedPortableReplacement,
            EmptySurfaceShaderMode::TrustedBeforeFailedScriptThenValidScript,
        ] {
            let (initialized, shader_count) = run_empty_surface_shader_probe(mode);
            assert!(
                initialized,
                "trusted empty-surface WGSL shader registration must initialize ScriptedDrawable"
            );
            assert_eq!(shader_count, 1);
        }

        for mode in [
            EmptySurfaceShaderMode::PortableBeforeScript,
            EmptySurfaceShaderMode::PortableAfterScript,
            EmptySurfaceShaderMode::TrustedOverwrittenByPortableBeforeScript,
            EmptySurfaceShaderMode::TrustedOverwrittenByPortableSameBytesAfterScript,
        ] {
            let (initialized, shader_count) = run_empty_surface_shader_probe(mode);
            assert!(
                !initialized,
                "portable shader registration must not mint Android Vulkan SPIR-V provenance"
            );
            assert_eq!(shader_count, 0);
        }
    }
}
