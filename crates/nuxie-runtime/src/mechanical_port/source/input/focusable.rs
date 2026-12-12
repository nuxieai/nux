pub use crate::focus_keys::*;

#[cfg(feature = "legacy-runtime")]
use crate::mechanical_port::source::{
    animation::listener_invocation::ListenerInvocation, core::CoreHandle,
    semantic::semantic_snapshot::Bounds,
};

#[cfg(feature = "legacy-runtime")]
pub trait Focusable {
    fn focusable_artboard(&self) -> Option<CoreHandle> {
        None
    }
    fn key_input(
        &mut self,
        key: Key,
        modifiers: KeyModifiers,
        is_pressed: bool,
        is_repeat: bool,
    ) -> bool;
    fn capture_key_input(
        &mut self,
        _key: Key,
        _modifiers: KeyModifiers,
        _is_pressed: bool,
        _is_repeat: bool,
    ) -> bool {
        false
    }
    fn text_input(&mut self, text: &str) -> bool;
    /// `Some("")` consumes lookup (secure input); `None` searches ancestors.
    fn selected_text(&self) -> Option<String> {
        None
    }
    /// Whether this focusable consumes typed text.
    fn accepts_text_input(&self) -> bool {
        false
    }
    /// Native occurrence used to release this wrapper before synchronous actions.
    fn gamepad_dispatch_owner(&self) -> Option<CoreHandle> {
        None
    }
    fn gamepad_dispatch(
        &mut self,
        _invocation: &ListenerInvocation,
        _out_dispatched_scripted_drawable: Option<&mut Option<CoreHandle>>,
    ) -> bool {
        false
    }
    fn focused(&mut self);
    fn blurred(&mut self);
    fn world_position(&self) -> Option<(f32, f32)> {
        None
    }
    fn world_bounds(&self) -> Option<Bounds> {
        None
    }
    fn is_eligible_for_focus_traversal(&self) -> bool {
        true
    }
    fn accepts_keyboard_input(&self) -> bool {
        false
    }
    fn blurs_on_outside_press(&self) -> bool {
        false
    }
    fn hit_test_focusable(
        &mut self,
        position: crate::mechanical_port::source::math::vec2d::Vec2D,
    ) -> bool {
        self.world_bounds().is_some_and(|bounds| {
            position.x >= bounds.min_x
                && position.x <= bounds.max_x
                && position.y >= bounds.min_y
                && position.y <= bounds.max_y
        })
    }
}
