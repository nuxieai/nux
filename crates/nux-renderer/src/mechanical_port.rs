//! Compiled module tree for the pinned source-shaped renderer translation.

// This tree deliberately preserves source declarations, conditional branches,
// C++ naming, and translation-unit imports even when one Rust product
// configuration does not reference them. Pinned upstream source and the
// source-shaped module tree, not Rust's reachability lints, define the port.
#![allow(
    dead_code,
    irrefutable_let_patterns,
    non_upper_case_globals,
    unused_assignments,
    unused_imports,
    unused_macros,
    unused_mut,
    unused_parens,
    unused_unsafe,
    unused_variables
)]

#[doc(hidden)]
#[cfg(all(
    feature = "native-metal-experimental",
    any(
        target_os = "ios",
        target_os = "macos",
        target_os = "tvos",
        target_os = "visionos"
    )
))]
mod target_inventory;

#[doc(hidden)]
mod backend_shader_authority_inventory;

#[path = "mechanical_port/shader-build-authority/renderer_premake5_pls_renderer_lua__build_input.rs"]
pub(crate) mod backend_port_build_pls_renderer;

#[path = "mechanical_port/shader-build-authority/renderer_premake5_lua__build_input.rs"]
pub(crate) mod backend_port_build_renderer;

#[path = "mechanical_port/shader-build-authority/renderer_make_dawn_sh__build_input.rs"]
pub(crate) mod backend_port_dependency_dawn;

#[path = "mechanical_port/shader-build-authority/renderer_make_moltenvk_sh__build_input.rs"]
pub(crate) mod backend_port_dependency_moltenvk;

#[path = "mechanical_port/shader-build-authority/renderer_make_swiftshader_sh__build_input.rs"]
pub(crate) mod backend_port_dependency_swiftshader;

#[cfg(any(test, feature = "shader-build-tools"))]
#[path = "mechanical_port/shader-build-authority/renderer_src_shaders_makefile__build_input.rs"]
pub(crate) mod backend_port_shader_build_graph;

#[cfg(any(test, feature = "shader-build-tools"))]
#[path = "mechanical_port/shader-build-authority/renderer_src_shaders_minify_py__generator.rs"]
pub(crate) mod backend_port_shader_minifier;

#[path = "mechanical_port/shader-build-authority/renderer_src_shaders_spirv_binary_to_header_py__generator.rs"]
pub(crate) mod backend_port_spirv_header_generator;

#[path = "mechanical_port/shader-build-authority/renderer_src_shaders_wgsl_to_header_py__generator.rs"]
pub(crate) mod backend_port_wgsl_header_generator;

// The pinned WebGPU product compiles GL's load_store_actions_ext.cpp as a
// direct source dependency. Keep its exclusive WebGL2 owner in the assigned
// target and compile that prerequisite for WebGPU as well.
#[cfg(any(
    feature = "native-webgpu-experimental",
    feature = "native-webgl2-experimental"
))]
pub(crate) mod webgl2 {
    #[cfg(all(
        feature = "native-webgl2-experimental",
        target_arch = "wasm32",
        target_os = "unknown"
    ))]
    #[path = "browser_provider.rs"]
    mod browser_provider;
    #[cfg(all(
        feature = "native-webgl2-experimental",
        target_arch = "wasm32",
        target_os = "unknown"
    ))]
    #[path = "product_root.rs"]
    mod product_root;
    #[cfg(all(
        feature = "webgl2-test-support",
        target_arch = "wasm32",
        target_os = "unknown"
    ))]
    #[path = "scratch_pass_browser_tests.rs"]
    pub(crate) mod scratch_pass_browser_tests;
    // This module is the Rust equivalent of the source's member/friend
    // boundary. Only the cross-backend load/store dependency and opaque
    // ContextGL type escape; coupled GL owner records stay unnameable outside
    // this translation zone.
    #[path = "renderer_include_rive_renderer_gl_gl_state_hpp__decl.rs"]
    mod gl_state_decl;
    #[path = "renderer_src_gl_gl_state_cpp__impl.rs"]
    mod gl_state_impl;
    #[path = "renderer_include_rive_renderer_gl_gl_utils_hpp__decl.rs"]
    mod gl_utils_decl;
    #[path = "renderer_src_gl_gl_utils_cpp__impl.rs"]
    mod gl_utils_impl;
    #[path = "renderer_include_rive_renderer_gl_gles3_hpp__decl.rs"]
    mod gles3_decl;
    #[path = "renderer_include_rive_renderer_gl_load_gles_extensions_hpp__decl.rs"]
    mod load_gles_extensions_decl;
    #[path = "renderer_include_rive_renderer_gl_load_store_actions_ext_hpp__decl.rs"]
    pub(crate) mod load_store_actions_ext_decl;
    #[path = "renderer_src_gl_load_store_actions_ext_cpp__impl.rs"]
    pub(crate) mod load_store_actions_ext_impl;
    #[path = "renderer_src_ore_gl_ore_bind_group_gl_hpp__decl.rs"]
    mod ore_bind_group_gl_decl;
    #[path = "renderer_src_ore_gl_ore_bind_group_gl_cpp__impl.rs"]
    mod ore_bind_group_gl_impl;
    #[path = "renderer_src_ore_gl_ore_buffer_gl_hpp__decl.rs"]
    mod ore_buffer_gl_decl;
    #[path = "renderer_src_ore_gl_ore_buffer_gl_cpp__impl.rs"]
    mod ore_buffer_gl_impl;
    #[cfg(feature = "ore-gl")]
    #[path = "renderer_include_rive_renderer_ore_ore_context_gl_hpp__decl.rs"]
    mod ore_context_gl_decl;
    #[cfg(feature = "ore-gl")]
    #[path = "renderer_src_ore_gl_ore_context_gl_cpp__impl.rs"]
    mod ore_context_gl_impl;
    #[path = "renderer_src_ore_gl_ore_pipeline_gl_hpp__decl.rs"]
    mod ore_pipeline_gl_decl;
    #[path = "renderer_src_ore_gl_ore_pipeline_gl_cpp__impl.rs"]
    mod ore_pipeline_gl_impl;
    #[cfg(feature = "ore-gl")]
    #[path = "renderer_src_ore_gl_ore_render_pass_gl_hpp__decl.rs"]
    mod ore_render_pass_gl_decl;
    #[cfg(feature = "ore-gl")]
    #[path = "renderer_src_ore_gl_ore_render_pass_gl_cpp__impl.rs"]
    mod ore_render_pass_gl_impl;
    #[path = "renderer_src_ore_gl_ore_sampler_gl_hpp__decl.rs"]
    mod ore_sampler_gl_decl;
    #[path = "renderer_src_ore_gl_ore_sampler_gl_cpp__impl.rs"]
    mod ore_sampler_gl_impl;
    #[path = "renderer_src_ore_gl_ore_shader_module_gl_hpp__decl.rs"]
    mod ore_shader_module_gl_decl;
    #[path = "renderer_src_ore_gl_ore_shader_module_gl_cpp__impl.rs"]
    mod ore_shader_module_gl_impl;
    #[path = "renderer_src_ore_gl_ore_texture_gl_hpp__decl.rs"]
    mod ore_texture_gl_decl;
    #[path = "renderer_src_ore_gl_ore_texture_gl_cpp__impl.rs"]
    mod ore_texture_gl_impl;
    #[cfg(feature = "ore-gl")]
    #[path = "renderer_src_gl_pls_impl_webgl_cpp__impl.rs"]
    mod pls_impl_webgl_impl;
    #[path = "renderer_include_rive_renderer_gl_render_buffer_gl_impl_hpp__decl.rs"]
    mod render_buffer_gl_impl_decl;
    #[path = "renderer_src_gl_render_buffer_gl_impl_cpp__impl.rs"]
    mod render_buffer_gl_impl_impl;
    #[cfg(feature = "ore-gl")]
    #[path = "renderer_include_rive_renderer_gl_render_context_gl_impl_hpp__decl.rs"]
    mod render_context_gl_decl;
    #[cfg(feature = "ore-gl")]
    #[path = "renderer_src_gl_render_context_gl_impl_cpp__impl.rs"]
    mod render_context_gl_impl;
    #[cfg(feature = "ore-gl")]
    #[path = "renderer_include_rive_renderer_gl_render_target_gl_hpp__decl.rs"]
    mod render_target_gl_decl;
    #[cfg(feature = "ore-gl")]
    #[path = "renderer_src_gl_render_target_gl_cpp__impl.rs"]
    mod render_target_gl_impl;

    #[cfg(feature = "ore-gl")]
    pub(crate) use ore_context_gl_decl::ContextGL;
    #[cfg(all(
        feature = "native-webgl2-experimental",
        target_arch = "wasm32",
        target_os = "unknown"
    ))]
    pub(crate) use product_root::WebGl2ProductBackend;
}

#[cfg(feature = "native-webgpu-experimental")]
pub(crate) mod webgpu {
    // Keep raw WebGPU handles, ManuallyDrop graphs, caches, and paired
    // texture/view owners inside one source-member/friend translation zone.
    // The crate sees only the opaque ContextWGPU root below.
    #[cfg(all(test, feature = "renderer-webgpu", not(target_family = "wasm")))]
    #[path = "fake_device_test.rs"]
    mod fake_device_test;
    #[path = "renderer_src_webgpu_wagyu_port_src_library_webgpu_stubs_js__compat_build_input.rs"]
    mod library_webgpu_stubs_build_input;
    #[path = "renderer_src_webgpu_wagyu_port_src_library_webgpu_wagyu_stubs_js__compat_build_input.rs"]
    mod library_webgpu_wagyu_stubs_build_input;
    #[path = "renderer_src_ore_wgpu_ore_bind_group_layout_wgpu_hpp__decl.rs"]
    mod ore_bind_group_layout_wgpu_decl;
    #[path = "renderer_src_ore_wgpu_ore_bind_group_wgpu_hpp__decl.rs"]
    mod ore_bind_group_wgpu_decl;
    #[path = "renderer_src_ore_wgpu_ore_bind_group_wgpu_cpp__impl.rs"]
    mod ore_bind_group_wgpu_impl;
    #[path = "renderer_src_ore_wgpu_ore_buffer_wgpu_hpp__decl.rs"]
    mod ore_buffer_wgpu_decl;
    #[path = "renderer_src_ore_wgpu_ore_buffer_wgpu_cpp__impl.rs"]
    mod ore_buffer_wgpu_impl;
    #[path = "renderer_include_rive_renderer_ore_ore_context_wgpu_hpp__decl.rs"]
    mod ore_context_wgpu_decl;
    #[path = "renderer_src_ore_wgpu_ore_context_wgpu_cpp__impl.rs"]
    mod ore_context_wgpu_impl;
    #[path = "renderer_src_ore_wgpu_ore_pipeline_wgpu_hpp__decl.rs"]
    mod ore_pipeline_wgpu_decl;
    #[path = "renderer_src_ore_wgpu_ore_pipeline_wgpu_cpp__impl.rs"]
    mod ore_pipeline_wgpu_impl;
    #[path = "renderer_src_ore_wgpu_ore_render_pass_wgpu_hpp__decl.rs"]
    mod ore_render_pass_wgpu_decl;
    #[path = "renderer_src_ore_wgpu_ore_render_pass_wgpu_cpp__impl.rs"]
    mod ore_render_pass_wgpu_impl;
    #[path = "renderer_src_ore_wgpu_ore_sampler_wgpu_hpp__decl.rs"]
    mod ore_sampler_wgpu_decl;
    #[path = "renderer_src_ore_wgpu_ore_sampler_wgpu_cpp__impl.rs"]
    mod ore_sampler_wgpu_impl;
    #[path = "renderer_src_ore_wgpu_ore_shader_module_wgpu_hpp__decl.rs"]
    mod ore_shader_module_wgpu_decl;
    #[path = "renderer_src_ore_wgpu_ore_shader_module_wgpu_cpp__impl.rs"]
    mod ore_shader_module_wgpu_impl;
    #[path = "renderer_src_ore_wgpu_ore_texture_wgpu_hpp__decl.rs"]
    mod ore_texture_wgpu_decl;
    #[path = "renderer_src_ore_wgpu_ore_texture_wgpu_cpp__impl.rs"]
    mod ore_texture_wgpu_impl;
    #[path = "renderer_src_ore_wgpu_ore_wgpu_layout_hpp__decl.rs"]
    mod ore_wgpu_layout_decl;
    #[path = "renderer_include_rive_renderer_webgpu_render_context_webgpu_impl_hpp__decl.rs"]
    mod render_context_webgpu_decl;
    #[path = "renderer_src_webgpu_render_context_webgpu_impl_cpp__impl.rs"]
    mod render_context_webgpu_impl;
    #[path = "renderer_src_webgpu_webgpu_compat_h__decl.rs"]
    mod webgpu_compat_decl;
    #[path = "renderer_src_webgpu_wagyu_port_include_webgpu_webgpu_cpp_chained_struct_h__decl.rs"]
    mod webgpu_cpp_chained_struct_decl;
    #[path = "renderer_src_webgpu_wagyu_port_include_webgpu_webgpu_cpp_h__decl.rs"]
    mod webgpu_cpp_decl;
    #[path = "renderer_src_webgpu_wagyu_port_include_webgpu_webgpu_h__decl.rs"]
    mod webgpu_decl;
    #[path = "renderer_src_webgpu_wagyu_port_include_webgpu_webgpu_enum_class_bitmasks_h__decl.rs"]
    mod webgpu_enum_class_bitmasks_decl;
    #[path = "renderer_src_webgpu_wagyu_port_src_webgpu_c__impl.rs"]
    mod webgpu_impl;
    #[path = "renderer_src_webgpu_wagyu_port_webgpu_port_py__generator.rs"]
    mod webgpu_port_generator;
    #[path = "renderer_src_webgpu_wagyu_port_include_webgpu_webgpu_wagyu_h__decl.rs"]
    mod webgpu_wagyu_decl;

    #[path = "product_root.rs"]
    mod product_root;

    pub(crate) use ore_context_wgpu_decl::ContextWGPU;
    pub(crate) use product_root::WebGpuProductBackend;
}

#[cfg(feature = "native-vulkan-experimental")]
pub(crate) mod vulkan {
    #[path = "renderer_rive_vk_bootstrap_include_rive_vk_bootstrap_vulkan_frame_sync_coordinator_hpp__decl.rs"]
    mod frame_sync_coordinator_decl;
    #[path = "renderer_rive_vk_bootstrap_src_vulkan_frame_synchronizer_cpp__impl.rs"]
    mod frame_synchronizer_impl;
    // Vulkan native handles and reverse-teardown owner graphs are a sealed
    // translation zone. The crate sees only the opaque ContextVulkan root.
    #[path = "renderer_src_vulkan_common_layouts_hpp__decl.rs"]
    mod common_layouts_decl;
    #[path = "renderer_src_vulkan_draw_pipeline_layout_vulkan_hpp__decl.rs"]
    mod draw_pipeline_layout_vulkan_decl;
    #[path = "renderer_src_vulkan_draw_pipeline_layout_vulkan_cpp__impl.rs"]
    mod draw_pipeline_layout_vulkan_impl;
    #[path = "renderer_src_vulkan_draw_pipeline_vulkan_hpp__decl.rs"]
    mod draw_pipeline_vulkan_decl;
    #[path = "renderer_src_vulkan_draw_pipeline_vulkan_cpp__impl.rs"]
    mod draw_pipeline_vulkan_impl;
    #[path = "renderer_src_vulkan_draw_shader_vulkan_hpp__decl.rs"]
    mod draw_shader_vulkan_decl;
    #[path = "renderer_src_vulkan_draw_shader_vulkan_cpp__impl.rs"]
    mod draw_shader_vulkan_impl;
    #[path = "renderer_src_ore_vulkan_ore_bind_group_layout_vulkan_hpp__decl.rs"]
    mod ore_bind_group_layout_vulkan_decl;
    #[path = "renderer_src_ore_vulkan_ore_bind_group_vulkan_hpp__decl.rs"]
    mod ore_bind_group_vulkan_decl;
    #[path = "renderer_src_ore_vulkan_ore_bind_group_vulkan_cpp__impl.rs"]
    mod ore_bind_group_vulkan_impl;
    #[path = "renderer_src_ore_vulkan_ore_buffer_vulkan_hpp__decl.rs"]
    mod ore_buffer_vulkan_decl;
    #[path = "renderer_src_ore_vulkan_ore_buffer_vulkan_cpp__impl.rs"]
    mod ore_buffer_vulkan_impl;
    #[path = "renderer_include_rive_renderer_ore_ore_context_vulkan_hpp__decl.rs"]
    mod ore_context_vulkan_decl;
    #[path = "renderer_src_ore_vulkan_ore_context_vulkan_cpp__impl.rs"]
    mod ore_context_vulkan_impl;
    #[path = "renderer_src_ore_vulkan_ore_pipeline_vulkan_hpp__decl.rs"]
    mod ore_pipeline_vulkan_decl;
    #[path = "renderer_src_ore_vulkan_ore_pipeline_vulkan_cpp__impl.rs"]
    mod ore_pipeline_vulkan_impl;
    #[path = "renderer_src_ore_vulkan_ore_render_pass_vulkan_hpp__decl.rs"]
    mod ore_render_pass_vulkan_decl;
    #[path = "renderer_src_ore_vulkan_ore_render_pass_vulkan_cpp__impl.rs"]
    mod ore_render_pass_vulkan_impl;
    #[path = "renderer_src_ore_vulkan_ore_sampler_vulkan_hpp__decl.rs"]
    mod ore_sampler_vulkan_decl;
    #[path = "renderer_src_ore_vulkan_ore_sampler_vulkan_cpp__impl.rs"]
    mod ore_sampler_vulkan_impl;
    #[path = "renderer_src_ore_vulkan_ore_shader_module_vulkan_hpp__decl.rs"]
    mod ore_shader_module_vulkan_decl;
    #[path = "renderer_src_ore_vulkan_ore_shader_module_vulkan_cpp__impl.rs"]
    mod ore_shader_module_vulkan_impl;
    #[path = "renderer_src_ore_vulkan_ore_texture_vulkan_hpp__decl.rs"]
    mod ore_texture_vulkan_decl;
    #[path = "renderer_src_ore_vulkan_ore_texture_vulkan_cpp__impl.rs"]
    mod ore_texture_vulkan_impl;
    #[path = "renderer_src_ore_vulkan_ore_vulkan_dsl_hpp__decl.rs"]
    mod ore_vulkan_dsl;
    #[path = "renderer_src_vulkan_pipeline_manager_vulkan_hpp__decl.rs"]
    mod pipeline_manager_vulkan_decl;
    #[path = "renderer_src_vulkan_pipeline_manager_vulkan_cpp__impl.rs"]
    mod pipeline_manager_vulkan_impl;
    #[path = "product_root.rs"]
    mod product_root;
    #[path = "renderer_include_rive_renderer_vulkan_render_context_vulkan_impl_hpp__decl.rs"]
    mod render_context_vulkan_decl;
    #[path = "renderer_src_vulkan_render_context_vulkan_impl_cpp__impl.rs"]
    mod render_context_vulkan_impl;
    #[path = "renderer_src_vulkan_render_pass_vulkan_hpp__decl.rs"]
    mod render_pass_vulkan_decl;
    #[path = "renderer_src_vulkan_render_pass_vulkan_cpp__impl.rs"]
    mod render_pass_vulkan_impl;
    #[path = "renderer_include_rive_renderer_vulkan_render_target_vulkan_hpp__decl.rs"]
    mod render_target_vulkan_decl;
    #[path = "renderer_src_vulkan_render_target_vulkan_cpp__impl.rs"]
    mod render_target_vulkan_impl;
    #[path = "renderer_include_rive_renderer_vulkan_vkutil_hpp__decl.rs"]
    mod vkutil_decl;
    #[path = "renderer_src_vulkan_vkutil_cpp__impl.rs"]
    mod vkutil_impl;
    #[cfg(test)]
    #[path = "vulkan_allocation_failure_test.rs"]
    mod vulkan_allocation_failure_test;
    #[cfg(test)]
    #[path = "msaa_strokes_pipeline_test.rs"]
    mod msaa_strokes_pipeline_test;
    #[cfg(test)]
    #[path = "msaa_strokes_cull_test.rs"]
    mod msaa_strokes_cull_test;
    #[path = "renderer_include_rive_renderer_vulkan_vulkan_context_hpp__decl.rs"]
    mod vulkan_context_decl;
    #[path = "renderer_src_vulkan_vulkan_context_cpp__impl.rs"]
    mod vulkan_context_impl;
    #[path = "renderer_src_vulkan_vulkan_memory_allocator_cpp__impl.rs"]
    mod vulkan_memory_allocator_impl;
    #[path = "renderer_src_vulkan_vulkan_shaders_hpp__decl.rs"]
    mod vulkan_shaders_decl;
    #[path = "renderer_src_vulkan_vulkan_shaders_cpp__impl.rs"]
    mod vulkan_shaders_impl;

    #[cfg(target_os = "android")]
    #[path = "android_surface.rs"]
    mod android_surface;
    #[cfg(any(test, target_os = "android"))]
    #[path = "hardware_buffer/mod.rs"]
    pub(crate) mod hardware_buffer;
    #[path = "surface_config.rs"]
    mod surface_config;
    #[path = "surface_swapchain.rs"]
    mod surface_swapchain;
    #[path = "surface_transfer.rs"]
    mod surface_transfer;

    pub(crate) use ore_context_vulkan_decl::ContextVulkan;
    pub(crate) use product_root::VulkanProductBackend;
}

pub(crate) mod source {
    pub(crate) mod decoders {
        pub(crate) mod include {
            pub(crate) mod rive {
                pub(crate) mod decoders {
                    pub(crate) mod astc_footprints_hpp;
                }
            }
        }
    }

    pub(crate) mod include {
        pub(crate) mod utils {
            pub(crate) mod lite_rtti_hpp;
        }

        pub(crate) mod rive {
            pub(crate) mod factory_hpp;
            pub(crate) mod gpu_texture_format_hpp;
            pub(crate) mod refcnt_hpp;
            pub(crate) mod renderer_hpp;
            pub(crate) mod rive_types_hpp;

            pub(crate) mod shapes {
                pub(crate) mod paint {
                    pub(crate) mod image_sampler_hpp;
                }
            }
        }
    }

    pub(crate) mod renderer {
        pub(crate) mod include {
            pub(crate) mod rive {
                pub(crate) mod renderer {
                    pub(crate) mod buffer_ring_hpp;
                    pub(crate) mod draw_hpp;
                    pub(crate) mod gpu_hpp;
                    pub(crate) mod next_ptr_range_hpp;
                    pub(crate) mod range_chunker_hpp;
                    pub(crate) mod trivial_block_allocator_hpp;
                    pub(crate) mod render_canvas_hpp;
                    pub(crate) mod render_context_helper_impl_hpp;
                    pub(crate) mod render_context_hpp;
                    pub(crate) mod render_context_impl_hpp;
                    pub(crate) mod render_target_hpp;
                    pub(crate) mod rive_render_buffer_hpp;
                    pub(crate) mod rive_render_factory_hpp;
                    pub(crate) mod rive_render_image_hpp;
                    pub(crate) mod rive_render_paint_hpp;
                    pub(crate) mod rive_renderer_hpp;
                    pub(crate) mod scoped_autorelease_pool_hpp;
                    pub(crate) mod shader_compilation_mode_hpp;
                    pub(crate) mod texture_hpp;
                    pub(crate) mod triangulation_controller_hpp;

                    #[cfg(all(
                        feature = "native-metal-experimental",
                        any(
                            target_os = "ios",
                            target_os = "macos",
                            target_os = "tvos",
                            target_os = "visionos"
                        )
                    ))]
                    pub(crate) mod metal {
                        pub(crate) mod render_context_metal_impl_h;
                    }
                }
            }
        }

        pub(crate) mod src {
            pub(crate) mod draw_cpp;
            pub(crate) mod gpu_cpp;
            pub(crate) mod gradient_cpp;
            pub(crate) mod gradient_hpp;
            pub(crate) mod image_draw_attributes_hpp;
            pub(crate) mod render_context_cpp;
            pub(crate) mod render_context_helper_impl_cpp;
            pub(crate) mod rive_render_factory_cpp;
            pub(crate) mod rive_render_image_cpp;
            pub(crate) mod rive_render_paint_cpp;
            pub(crate) mod rive_render_path_cpp;
            pub(crate) mod rive_render_path_hpp;
            pub(crate) mod rive_renderer_cpp;
            pub(crate) mod triangulation_controller_cpp;

            #[cfg(all(
                feature = "native-metal-experimental",
                any(
                    target_os = "ios",
                    target_os = "macos",
                    target_os = "tvos",
                    target_os = "visionos"
                )
            ))]
            pub(crate) mod metal {
                pub(crate) mod background_shader_compiler_h;
                pub(crate) mod background_shader_compiler_mm;
                pub(crate) mod render_context_metal_impl_mm;
            }

            pub(crate) mod shaders {
                pub(crate) mod advanced_blend_glsl;
                pub(crate) mod atomic_draw_glsl;
                pub(crate) mod bezier_utils_glsl;
                pub(crate) mod blit_texture_as_draw_glsl;
                pub(crate) mod clear_clockwise_atomic_clip_glsl;
                pub(crate) mod color_ramp_glsl;
                pub(crate) mod common_glsl;
                pub(crate) mod constants_glsl;
                pub(crate) mod draw_clockwise_atomic_borrowed_coverage_frag;
                pub(crate) mod draw_clockwise_atomic_clip_frag;
                pub(crate) mod draw_clockwise_atomic_path_frag;
                pub(crate) mod draw_clockwise_clip_frag;
                pub(crate) mod draw_clockwise_path_frag;
                pub(crate) mod draw_depthstencil_mesh_frag;
                pub(crate) mod draw_depthstencil_path_glsl;
                pub(crate) mod draw_fullscreen_quad_vert;
                pub(crate) mod draw_image_mesh_vert;
                pub(crate) mod draw_input_attachment_frag;
                pub(crate) mod draw_mesh_frag;
                pub(crate) mod draw_msaa_resolve_frag;
                pub(crate) mod draw_path_common_glsl;
                pub(crate) mod draw_path_vert;
                pub(crate) mod draw_raster_order_path_frag;
                pub(crate) mod flush_uniforms_glsl;
                pub(crate) mod glsl_glsl;
                pub(crate) mod gradient_packing_common_glsl;
                pub(crate) mod hlsl_glsl;
                pub(crate) mod init_clockwise_atomic_workaround_frag;
                #[cfg(any(test, feature = "shader-build-tools"))]
                pub(crate) mod makefile;
                pub(crate) mod metal_glsl;
                #[cfg(any(test, feature = "shader-build-tools"))]
                pub(crate) mod minify_py;
                pub(crate) mod pls_load_store_ext_glsl;
                pub(crate) mod render_atlas_glsl;
                pub(crate) mod resolve_atlas_glsl;
                pub(crate) mod rhi_glsl;
                pub(crate) mod specialization_glsl;
                pub(crate) mod stencil_draw_glsl;
                pub(crate) mod tessellate_glsl;

                #[cfg(all(
                    feature = "native-metal-experimental",
                    any(
                        target_os = "ios",
                        target_os = "macos",
                        target_os = "tvos",
                        target_os = "visionos"
                    )
                ))]
                pub(crate) mod metal {
                    pub(crate) mod color_ramp_metal;
                    pub(crate) mod draw_metal;
                    pub(crate) mod generate_draw_combinations_py;
                    pub(crate) mod tessellate_metal;
                }
            }
        }
    }

    pub(crate) mod src {
        pub(crate) mod renderer_cpp;
    }
}
#[cfg(test)]
#[path = "mechanical_port/pls_render_context_test.rs"]
mod pls_render_context_test;
#[cfg(test)]
#[path = "mechanical_port/hairline_batch_test.rs"]
mod hairline_batch_test;

#[cfg(test)]
#[path = "mechanical_port/modulated_opaque_test.rs"]
mod modulated_opaque_test;

#[cfg(test)]
#[path = "mechanical_port/msaa_strokes_test.rs"]
mod msaa_strokes_test;

#[cfg(test)]
#[path = "mechanical_port/empty_draw_test.rs"]
mod empty_draw_test;

#[cfg(test)]
mod next_ptr_range_test;
