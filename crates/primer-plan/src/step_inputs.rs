//! The step contract of a row drawn inside the page beneath it
//! ([`crate::Presentation::in_scene`]): the names of the two inputs the
//! compiler gives the machine of each component such a row presents, the
//! numbers written to them, and the events that machine fires when a half
//! of a step ends. The compiler writes them into the scene, and the scene
//! driver writes and hears them; no host spells them. They are not part of
//! a plan's bytes.

/// The number input a host writes to start a half of a step: one of the
/// three phases below.
pub const PHASE_INPUT: &str = "nx_phase";

/// The number input that says which step the phase belongs to.
pub const STEP_INPUT: &str = "nx_step";

/// The phase of a row at rest, in no step.
pub const PHASE_IDLE: f32 = 0.0;

/// The phase of a row arriving on top of the page.
pub const PHASE_ENTERING: f32 = 1.0;

/// The phase of a row leaving the top of the page.
pub const PHASE_EXITING: f32 = 2.0;

/// The step number of the plain fade: the step of a `fade` row, and the
/// step a `move` row plays when nothing flies.
pub const FADE_STEP: f32 = 1.0;

/// The step number of a `move` component's first step that flies.
///
/// The numbering rule: each component a `move` row presents numbers its
/// own steps, so a number is read only with the machine it is written to.
/// It has one step for each component that can be beneath it, in the
/// order the page's rows list those components. A step that flies an
/// element takes the next number from this one up by one ([`move_step`]);
/// a step over a component it shares no element with flies nothing and
/// plays the plain fade, [`FADE_STEP`]. A step serves both directions:
/// the entering half flies from the component beneath, and the exiting
/// half flies back to it.
pub const FIRST_MOVE_STEP: f32 = 2.0;

/// The number of a `move` component's step that is `nth` among its steps
/// that fly, counted from 0.
pub fn move_step(nth: u16) -> f32 {
    FIRST_MOVE_STEP + f32::from(nth)
}

/// The event a row's machine fires when its entering half has ended,
/// whichever step it played.
pub const ENTER_DONE_EVENT: &str = "nx_enter_done";

/// The event a row's machine fires when its exiting half has ended,
/// whichever step it played.
pub const EXIT_DONE_EVENT: &str = "nx_exit_done";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_and_the_phases_are_distinct() {
        let names = [PHASE_INPUT, STEP_INPUT, ENTER_DONE_EVENT, EXIT_DONE_EVENT];
        for (i, a) in names.iter().enumerate() {
            for b in names.iter().skip(i.saturating_add(1)) {
                assert_ne!(a, b);
            }
        }
        assert!((0..4).all(|nth| move_step(nth) > FADE_STEP && move_step(nth) < move_step(nth.saturating_add(1))));
        assert_eq!(move_step(0), FIRST_MOVE_STEP);
        let phases = [PHASE_IDLE, PHASE_ENTERING, PHASE_EXITING];
        for (i, a) in phases.iter().enumerate() {
            for b in phases.iter().skip(i.saturating_add(1)) {
                assert_ne!(a, b);
            }
        }
    }
}
