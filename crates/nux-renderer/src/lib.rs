//! Renderer implementations behind the `nux-render-api` trait boundary.
//!
//! Every product renderer is selected explicitly. This crate contains no
//! legacy Rust-WGPU renderer and does not provide automatic backend fallback.

use nux_render_api::authored_ore_shader;
pub mod deferred;
mod renderer_types;
mod stack_vector;
pub use renderer_types::{BackendWorkMetrics, RenderMode, RendererError};

#[cfg(any(
    feature = "native-vulkan-experimental",
    feature = "renderer-vulkan",
    feature = "renderer-webgpu",
    feature = "renderer-webgl2",
    feature = "renderer-metal"
))]
mod exact_source_adapter;

#[cfg(any(
    feature = "native-ore-vulkan-experimental",
    feature = "renderer-webgpu",
    feature = "renderer-webgl2"
))]
mod exact_gpu_canvas;

#[cfg(feature = "renderer-vulkan")]
mod native_vulkan;
#[cfg(feature = "renderer-vulkan")]
pub use native_vulkan::{NativeVulkanFactory, NativeVulkanFrame};
#[cfg(all(feature = "renderer-vulkan", target_os = "android"))]
pub use native_vulkan::{NativeVulkanPresentation, NativeVulkanSurfaceAdmission};

#[cfg(feature = "renderer-webgpu")]
mod native_webgpu;
#[cfg(any(
    all(
        feature = "renderer-webgpu",
        target_arch = "wasm32",
        target_os = "unknown"
    ),
    all(feature = "native-vulkan-experimental", target_os = "android")
))]
pub use external_image::ExternalImageTextures;
#[cfg(all(feature = "native-vulkan-experimental", target_os = "android"))]
pub use mechanical_port::vulkan::hardware_buffer::{hardware_buffer_size, VideoColor, VideoMatrix};
#[cfg(feature = "native-vulkan-experimental")]
mod video_frame_geometry;
#[cfg(feature = "renderer-webgpu")]
pub use native_webgpu::{NativeWebGpuFactory, NativeWebGpuFrame};
#[cfg(feature = "native-vulkan-experimental")]
pub use video_frame_geometry::VideoFrameGeometry;

#[cfg(any(
    test,
    all(
        feature = "renderer-webgpu",
        target_arch = "wasm32",
        target_os = "unknown"
    ),
    all(feature = "native-vulkan-experimental", target_os = "android")
))]
mod external_image;

#[cfg(all(
    feature = "renderer-webgl2",
    target_arch = "wasm32",
    target_os = "unknown"
))]
mod native_webgl2;
#[cfg(all(
    feature = "renderer-webgl2",
    target_arch = "wasm32",
    target_os = "unknown"
))]
pub use native_webgl2::{WebGl2Factory, WebGl2Frame};

#[cfg(all(
    feature = "webgl2-test-support",
    target_arch = "wasm32",
    target_os = "unknown"
))]
pub use mechanical_port::webgl2::scratch_pass_browser_tests::run_scratch_pass_browser_tests;

mod tessellation_relocation;

#[cfg(all(
    feature = "with-rive-tools",
    any(
        feature = "native-vulkan-experimental",
        feature = "native-webgpu-experimental",
        feature = "native-webgl2-experimental",
        all(
            feature = "native-metal-experimental",
            any(
                target_os = "ios",
                target_os = "macos",
                target_os = "tvos",
                target_os = "visionos"
            )
        )
    )
))]
#[doc(hidden)]
pub fn verify_streaming_relocation_and_arena_invariants() {
    mechanical_port::source::renderer::include::rive::renderer::trivial_block_allocator_hpp::verify_allocator_invariants();
    mechanical_port::source::renderer::src::draw_cpp::verify_clockwise_atomic_split_relocation_and_clip_cull();
}

#[cfg(all(feature = "renderer-metal", test))]
mod feather_lut;

#[cfg(all(any(feature = "renderer-metal", feature = "renderer-vulkan"), test))]
mod scoped_fade_frame;

include!("native_root.rs");
