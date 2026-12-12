//! Rust runtime backed only by the pinned translated source owners.
//!
//! [`File::import`] requires the renderer [`RuntimeFactoryHandle`] up front.
//! The imported file and its artboards retain that factory; drawing takes only
//! a [`Renderer`]. The complete upstream-shaped API is available in [`source`].

pub mod async_work;
pub mod blend_mode;
pub mod color;
#[cfg(feature = "legacy-runtime")]
#[doc(hidden)]
pub mod css_layout;
pub mod engine_clock;
pub mod focus_keys;
pub mod layout;
pub mod logging_scripting_context;
pub mod renderer;
pub mod scroll_event;
/// Monotonic engine time in microseconds, also used for scripting deadlines.
pub use engine_clock::now_micros as engine_now_micros;
/// Sets the monotonic clock for the whole engine, including text input,
/// scrolling, and scripting deadlines on import-free Wasm hosts.
#[cfg(all(
    target_arch = "wasm32",
    target_os = "unknown",
    not(feature = "js-host-seed")
))]
pub use engine_clock::set_clock as set_engine_clock;
#[cfg(feature = "legacy-runtime")]
pub mod mechanical_port;
#[cfg(not(feature = "legacy-runtime"))]
#[path = "source_slim.rs"]
pub mod source;
/// Shared test-only scene builders, for this package's tests and the
/// renderer's. The non-default `test-support` feature keeps them out of
/// every shipping build.
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod test_support;
// Lets `test_support` name this crate as its integration tests do.
#[cfg(feature = "test-support")]
extern crate self as nuxie_runtime;

#[cfg(feature = "legacy-runtime")]
pub mod css_text;
#[cfg(feature = "test-support")]
pub mod group_opacity_fixture;
#[cfg(feature = "legacy-runtime")]
pub mod hosted_scene;
#[cfg(feature = "test-support")]
pub mod keyed_rows_fixture;
#[cfg(feature = "legacy-runtime")]
pub mod live_move;
#[cfg(feature = "test-support")]
pub mod live_move_fixture;
#[cfg(feature = "test-support")]
pub mod occurrence_fixture;
/// The layout holds of elements flying in place begun on this thread
/// (css_layout/flight_hold.rs).
#[cfg(feature = "test-support")]
pub fn in_place_holds_begun() -> usize {
    css_layout::flight_hold::holds_begun()
}
/// How many times a sort marked the entries of copies flying in place on
/// this thread (css_layout/lift.rs).
#[cfg(feature = "test-support")]
pub fn in_place_lift_marks() -> usize {
    css_layout::lift::lift_marks()
}
/// Whether a sorted list's entry is the lift entry of a copy flying in
/// place (css_layout/lift.rs).
#[cfg(feature = "test-support")]
pub fn in_place_is_lift_entry(entry: &source::drawable::RuntimeDrawableOccurrence) -> bool {
    css_layout::lift::lift_of(entry).is_some()
}
/// The object a sorted list's entry draws for: itself, or a proxy's owner.
#[cfg(feature = "test-support")]
pub fn drawn_entry_owner(
    entry: &source::drawable::RuntimeDrawableOccurrence,
) -> source::core::CoreHandle {
    match entry {
        source::drawable::RuntimeDrawableOccurrence::Authored(handle) => handle.clone(),
        source::drawable::RuntimeDrawableOccurrence::RuntimeProxy(proxy) => {
            proxy.borrow().owner_handle()
        }
    }
}
#[cfg(feature = "legacy-runtime")]
pub mod animation_follow;
#[cfg(feature = "legacy-runtime")]
pub mod drag_source;
#[cfg(feature = "legacy-runtime")]
pub mod keyed_row_artboard;
#[cfg(feature = "legacy-runtime")]
pub mod page_player;
#[cfg(not(feature = "legacy-runtime"))]
#[path = "page_player_slim.rs"]
pub mod page_player;
#[cfg(feature = "legacy-runtime")]
pub mod property_transition;
#[doc(hidden)]
pub mod script_borrow_check;
#[cfg(feature = "legacy-runtime")]
pub mod script_input_media;
#[cfg(feature = "legacy-runtime")]
pub mod spring_interpolator;
#[cfg(feature = "legacy-runtime")]
pub mod text_decoration;
#[cfg(feature = "legacy-runtime")]
pub mod utils;
pub mod video;

/// Makes a Nuxie-owned type (keys 60000 and up) or, for any other key, the
/// upstream type. Nuxie types share the Rive record grammar and ordinary
/// arena lifecycle.
#[cfg(feature = "legacy-runtime")]
pub(crate) fn make_core(type_key: i32) -> Option<Box<dyn source::core::CoreObject>> {
    match type_key {
        60000 => Some(Box::new(video::VideoAsset::default())),
        60001 => Some(Box::new(video::Video::default())),
        61005 => Some(Box::new(css_text::TextStyleCssText::default())),
        60002 => Some(Box::new(text_decoration::TextStyleDecoration::default())),
        60003 => Some(Box::new(keyed_row_artboard::KeyedRowArtboard::default())),
        60004 => Some(Box::new(spring_interpolator::SpringInterpolator::default())),
        60005 => Some(Box::new(property_transition::PropertyTransition::default())),
        60006 => Some(Box::new(animation_follow::AnimationFollow::default())),
        60007 => Some(Box::new(drag_source::DragSource::default())),
        60008 => Some(Box::new(script_input_media::ScriptInputImage::default())),
        60009 => Some(Box::new(script_input_media::ScriptInputVideo::default())),
        62001 => Some(Box::new(live_move::records::LiveStep::default())),
        62002 => Some(Box::new(live_move::records::LiveStepUnit::default())),
        62003 => Some(Box::new(live_move::records::LiveFlight::default())),
        _ => css_layout::make_core(type_key)
            .or_else(|| source::generated::core_registry::CoreRegistry::make_core_box(type_key)),
    }
}

#[cfg(feature = "legacy-runtime")]
mod host_animation;
#[cfg(feature = "legacy-runtime")]
mod host_artboard;
#[cfg(feature = "legacy-runtime")]
mod host_assets;
#[cfg(not(feature = "legacy-runtime"))]
#[path = "host_assets_slim.rs"]
mod host_assets;
#[cfg(feature = "legacy-runtime")]
mod host_geometry;
#[cfg(feature = "legacy-runtime")]
mod host_semantics;
#[cfg(feature = "legacy-runtime")]
mod host_state_machine;
#[cfg(feature = "legacy-runtime")]
mod host_viewmodel;
#[cfg(feature = "legacy-runtime")]
mod scripting;
#[cfg(not(feature = "legacy-runtime"))]
#[path = "scripting_slim.rs"]
mod scripting;
#[cfg(feature = "legacy-runtime")]
#[path = "host_text.rs"]
mod text;
#[cfg(feature = "legacy-runtime")]
#[path = "host_viewmodel/cell.rs"]
pub mod view_model_cell;

// Internal module path used by the approved scripting boundary.
#[cfg(feature = "legacy-runtime")]
pub(crate) use host_state_machine as state_machine;

#[cfg(feature = "legacy-runtime")]
pub use host_animation::*;
#[cfg(feature = "legacy-runtime")]
pub use host_artboard::*;
pub use host_assets::*;
#[cfg(feature = "legacy-runtime")]
pub use host_geometry::*;
#[cfg(feature = "legacy-runtime")]
pub use host_semantics::*;
#[cfg(feature = "legacy-runtime")]
pub use host_state_machine::*;
#[cfg(feature = "legacy-runtime")]
pub use host_viewmodel::*;
#[cfg(not(feature = "legacy-runtime"))]
pub use nux_kernels::owner_token::HostOwnerToken;
pub use scripting::*;
#[cfg(feature = "legacy-runtime")]
pub use text::*;

pub use async_work::work_pool::*;
pub use async_work::work_task::*;
#[cfg(feature = "legacy-runtime")]
pub use mechanical_port::source;
#[cfg(feature = "legacy-runtime")]
pub use mechanical_port::source::advance_flags::AdvanceFlags;
#[cfg(feature = "legacy-runtime")]
pub use mechanical_port::source::animation::state_machine_instance::{
    RuntimeStateMachineInstanceHandle, RuntimeStateMachineInstanceWeakHandle,
};
#[cfg(feature = "legacy-runtime")]
pub use mechanical_port::source::artboard::{
    Artboard, RuntimeArtboardInstanceHandle, RuntimeArtboardInstanceWeakHandle,
};
#[cfg(feature = "legacy-runtime")]
pub use mechanical_port::source::component_dirt::ComponentDirt;
#[cfg(feature = "legacy-runtime")]
pub use mechanical_port::source::core::CoreHandle;
#[cfg(feature = "legacy-runtime")]
pub use mechanical_port::source::factory::{Factory, RuntimeFactoryHandle};
#[cfg(feature = "legacy-runtime")]
pub use mechanical_port::source::file::{
    File, ImportResult, RuntimeFileHandle, RuntimeFileWeakHandle,
};
#[cfg(feature = "legacy-runtime")]
pub use mechanical_port::source::file_asset_loader::{FileAssetLoader, FileAssetLoaderRef};
#[cfg(feature = "legacy-runtime")]
pub use mechanical_port::source::input::gamepad_batch::{
    GAMEPAD_BATCH_MAX_AXES, GAMEPAD_BATCH_MAX_BUTTONS, GAMEPAD_BATCH_WIRE_VERSION,
};
#[cfg(not(feature = "legacy-runtime"))]
pub const GAMEPAD_BATCH_WIRE_VERSION: u32 = 2;
#[cfg(not(feature = "legacy-runtime"))]
pub const GAMEPAD_BATCH_MAX_BUTTONS: u8 = 32;
#[cfg(not(feature = "legacy-runtime"))]
pub const GAMEPAD_BATCH_MAX_AXES: u8 = 16;
#[cfg(feature = "legacy-runtime")]
pub use mechanical_port::source::lua::scripting_vm::RuntimeScriptingVmHandle;
#[cfg(feature = "legacy-runtime")]
pub use mechanical_port::source::profiler::rive_profile::*;
#[cfg(feature = "legacy-runtime")]
pub use mechanical_port::source::semantic::semantic_snapshot::*;
pub use nuxie_audio::{
    AudioArtboardId, AudioDecodeError, AudioEngine, AudioEngineError, AudioFormat, AudioReader,
    AudioRenderer, AudioRendererNode, AudioSound, AudioSource,
};
pub use nuxie_render_api::{Mat2D, PersistentFactoryContext, Renderer};

#[cfg(all(test, feature = "legacy-runtime"))]
mod host_public_api_tests;

#[cfg(all(test, feature = "legacy-runtime"))]
mod frame_probe_test;

#[cfg(all(test, feature = "legacy-runtime"))]
mod ignore_marks_test;

#[cfg(all(test, feature = "legacy-runtime"))]
mod press_gathering_tests;
#[cfg(all(test, feature = "legacy-runtime"))]
mod pressed_look_tests;
