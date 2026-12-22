//! What a swipe a host lets a person make on a presentation does: the one
//! rule, read from the plan's `swipe_controls`, the view, and which native
//! page each entry is in ([`crate::page`]). It is pure and takes no step;
//! its caller delivers the answer, a press as the event a reported tap
//! makes and a close as `closed`.
//!
//! Down, on a sheet: in a plan with `routes`, the sheet closes. In a plan
//! with a router, a sheet whose row says `swipe=none`, or says nothing (a
//! sheet the machine's `closed` does not take off the stack), stays.
//! Otherwise the page read is the top entry of the sheet's part of the
//! stack: the sheet, then the pushes over it, with the rows drawn inside
//! the sheet's page and theirs, up to any cover or sheet. The control is
//! the row of `swipe_controls` for that entry's component and the id the
//! sheet's row names: with no such row, or with a side of it not showing,
//! the sheet closes, with everything over it; showing and disabled, it
//! stays; showing and enabled, it is pressed on that entry.
//!
//! Back, on a pushed page: the push must have an entry beneath it, and its
//! native page must be the top one of the stack, so only rows drawn inside
//! it are over it. In a plan with `routes` it stays, and so does a push
//! whose row says `swipe=none`. A row that says nothing closes the pushed
//! page, with the rows drawn inside it. A row that names a control reads it
//! on the top entry of the push's page: with no such control there, or one
//! not showing, the page closes; disabled, it stays; enabled, it is pressed
//! on that entry.

use primer_plan::{
    ComponentId, HandlerId, Presentation, RowId, SwipeControlRow, SwipeDisabled, Swipe, Tables, Value,
};

use crate::event::Instance;
use crate::page::{self, presented};
use crate::record::{OnStack, Shown};
use crate::view::View;

/// A swipe a host lets a person make on a presentation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
    /// Down, on a sheet.
    Down,
    /// From the edge, on a pushed page.
    Back,
}

/// What a swipe does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwipeDoes {
    /// Nothing: the presentation stays, and nothing is delivered.
    Stays,
    /// The control its row names is pressed: `handler` of the page
    /// `instance`, heard as a tap on it is.
    Presses { instance: Instance, handler: HandlerId },
    /// The presentation `instance` closes.
    Closes { instance: Instance },
}

/// What `gesture` on the entry at `index` of `stack` (bottom first) would
/// do now, as the plan's tables and `view` say. For [`Gesture::Down`],
/// `index` is the sheet dragged; for [`Gesture::Back`], the pushed page,
/// its own entry and not a row drawn inside it. `None` at or past the top.
pub fn swipe_would(t: &Tables, stack: &[OnStack], view: &View, index: usize, gesture: Gesture) -> Option<SwipeDoes> {
    let at = *stack.get(index)?;
    Some(match gesture {
        Gesture::Down => down(t, stack, view, index, at),
        Gesture::Back => back(t, stack, view, index, at),
    })
}

fn down(t: &Tables, stack: &[OnStack], view: &View, index: usize, at: OnStack) -> SwipeDoes {
    let closes = SwipeDoes::Closes { instance: at.instance };
    match presented(t, at.shown) {
        Some((Presentation::Sheet, None)) => {
            // A plan with `routes`: the sheet names no control.
            closes
        }
        Some((Presentation::Sheet, Some(row))) => {
            let Swipe::Control { id, .. } = row.swipe else {
                return SwipeDoes::Stays;
            };
            // The top entry of the sheet's part: the top of the sheet's page, then
            // the top of each pushed page over it, up to the first cover or sheet.
            let Some(mut top) = page::top(t, stack, index) else {
                return closes;
            };
            loop {
                let next = top.saturating_add(1);
                let pushed = stack.get(next).and_then(|over| presented(t, over.shown)).is_some_and(|(how, _)| how == Presentation::Push);
                match page::top(t, stack, next) {
                    Some(over) if pushed => top = over,
                    _ => break,
                }
            }
            let Some(on) = stack.get(top).copied() else {
                return closes;
            };
            let Some(component) = component_of(t, on.shown) else {
                return closes;
            };
            pressed(t, view, on.instance, component, id).unwrap_or(closes)
        }
        Some((Presentation::Custom | Presentation::Fade, Some(row))) => {
            let Swipe::Control { id, mode: primer_plan::SwipeMode::Down } = row.swipe else {
                return SwipeDoes::Stays;
            };
            if index == 0 || index.saturating_add(1) != stack.len() {
                return SwipeDoes::Stays;
            }
            let Some(component) = component_of(t, at.shown) else {
                return closes;
            };
            pressed(t, view, at.instance, component, id).unwrap_or(closes)
        }
        _ => SwipeDoes::Stays,
    }
}

fn back(t: &Tables, stack: &[OnStack], view: &View, index: usize, at: OnStack) -> SwipeDoes {
    let closes = SwipeDoes::Closes { instance: at.instance };
    match presented(t, at.shown) {
        Some((Presentation::Push, Some(row))) => {
            // The push's page must be the top one, with an entry beneath it.
            let Some(top) = page::top(t, stack, index).filter(|top| index > 0 && top.saturating_add(1) == stack.len()) else {
                return SwipeDoes::Stays;
            };
            match row.swipe {
                Swipe::None => SwipeDoes::Stays,
                Swipe::Unsaid => closes,
                Swipe::Control { id, .. } => {
                    let Some(on) = stack.get(top).copied() else {
                        return closes;
                    };
                    let Some(component) = component_of(t, on.shown) else {
                        return closes;
                    };
                    pressed(t, view, on.instance, component, id).unwrap_or(closes)
                }
            }
        }
        Some((Presentation::Custom | Presentation::Fade, Some(row))) => {
            let Swipe::Control { id, mode: primer_plan::SwipeMode::ContentLeft | primer_plan::SwipeMode::EdgeLeft } = row.swipe else {
                return SwipeDoes::Stays;
            };
            if index == 0 || index.saturating_add(1) != stack.len() {
                return SwipeDoes::Stays;
            }
            let Some(component) = component_of(t, at.shown) else {
                return closes;
            };
            pressed(t, view, at.instance, component, id).unwrap_or(closes)
        }
        _ => SwipeDoes::Stays,
    }
}

/// The component an entry on the stack shows.
fn component_of(t: &Tables, shown: Shown) -> Option<ComponentId> {
    match shown {
        Shown::Route(route) => t.routes.get(route.index()).map(|row| row.component),
        Shown::Entry(route) => t.stack_routes.get(route.index()).map(|row| row.component),
    }
}

/// What the control `id` on the page `instance` of `component` does when a
/// swipe presses it: pressed while it shows and is enabled, nothing while
/// it shows and is disabled, and `None` (the swipe closes) when the page
/// has no such control or it is not showing.
fn pressed(t: &Tables, view: &View, instance: Instance, component: ComponentId, id: primer_plan::StrId) -> Option<SwipeDoes> {
    let text = t.string(id)?;
    let (at, control) = t
        .swipe_controls
        .iter()
        .enumerate()
        .find(|(_, row)| row.component == component && t.string(row.id) == Some(text))?;
    let held = view.of(instance)?;
    let state = held.state.as_ref()?;
    let range = t.components.get(component.index())?;
    let sides = t.swipe_sides_of(primer_plan::SwipeControlId(u32::try_from(at).ok()?))?;
    for side in sides {
        let position = side.region.number().checked_sub(range.regions.start)?;
        if state.showing.get(position as usize).copied().flatten() != Some(side.arm) {
            return None;
        }
    }
    // If this page's swipe control lives inside a lowered synthetic slot fill
    // (`{Page}$slot_*`), check live visibility, inner `if`/`match` sides, and
    // `disabled=` on the live nested slot-fill instance instead of the page.
    let comp_name = t.string(range.name)?;
    if let Some((slot_at, slot_control)) = t.swipe_controls.iter().enumerate().find(|(_, row)| {
        row.component != component
            && t.string(row.id) == Some(text)
            && t.components
                .get(row.component.index())
                .and_then(|c| t.string(c.name))
                .and_then(|name| name.strip_prefix(comp_name))
                .is_some_and(|rest| rest.starts_with("$slot_"))
    }) {
        let slot_range = t.components.get(slot_control.component.index())?;
        let slot_sides = t.swipe_sides_of(primer_plan::SwipeControlId(u32::try_from(slot_at).ok()?))?;
        // Deduplicate `slot_sides` once before scanning live instances so an
        // admitted plan with many duplicate `SwipeSide` rows cannot cause
        // O(instances * sides) work; conflicting arms on one region are
        // immediately unsatisfiable.
        let mut required: Vec<(usize, u32)> = Vec::with_capacity(slot_sides.len().min(slot_range.regions.len as usize));
        for side in slot_sides {
            let pos = side.region.number().checked_sub(slot_range.regions.start)? as usize;
            required.push((pos, side.arm));
        }
        primer_plan::compact_sort::sort_unstable(&mut required);
        required.dedup();
        if required.windows(2).any(|pair| matches!(pair, [a, b] if a.0 == b.0)) {
            return None;
        }
        let nested_comps = crate::view::nested_components(t, &held.nested);
        let mut budget = primer_plan::limits::MAX_VIEW_STEPS as usize;
        for (nested, resolved) in held.nested.iter().zip(nested_comps) {
            if budget == 0 {
                return None;
            }
            budget = budget.saturating_sub(1);
            if resolved != Some(slot_control.component) {
                continue;
            }
            let mut showing = true;
            for &(pos, arm) in &required {
                if budget == 0 {
                    return None;
                }
                budget = budget.saturating_sub(1);
                if nested.state.showing.get(pos).copied().flatten() != Some(arm) {
                    showing = false;
                    break;
                }
            }
            if showing {
                return Some(if disabled(slot_control, slot_range.bindings.start, &nested.state.written) {
                    SwipeDoes::Stays
                } else {
                    SwipeDoes::Presses { instance, handler: control.handler }
                });
            }
        }
        return None;
    }
    Some(if disabled(control, range.bindings.start, &state.written) {
        SwipeDoes::Stays
    } else {
        SwipeDoes::Presses { instance, handler: control.handler }
    })
}

/// Whether a showing control takes no press: a fixed `disabled=true`, or
/// the binding its `disabled=` is written to last wrote true.
fn disabled(control: &SwipeControlRow, first_binding: u32, written: &[Option<Value>]) -> bool {
    match control.disabled {
        SwipeDisabled::Never => false,
        SwipeDisabled::Always => true,
        SwipeDisabled::Bound(binding) => binding
            .number()
            .checked_sub(first_binding)
            .and_then(|offset| written.get(offset as usize))
            .is_some_and(|value| *value == Some(Value::Bool(true))),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::indexing_slicing, clippy::unwrap_used)]

    use super::*;
    use crate::view::{ComponentView, InstanceView, Place};
    use primer_plan::{Arm, Builder, PressDisabled, RegionKind, StackRouteId};

    /// A router plan: a first page `home`; sheets whose swipe presses
    /// `done`, showing `Page` (`modal`), `Other`, `Locked` and `Bound`; a
    /// cover; a sheet of `Page` that says `swipe=none`; a push that says
    /// nothing (`plain`) and a push of `Step` whose swipe presses `done`;
    /// and rows drawn inside the page beneath, a `fade`, a `none` and a
    /// `move` of `Step` and of `Other`. `Page` has `done` under an `if`'s else (arm
    /// 1); `Other` has none; `Locked` has it always disabled; `Bound` has
    /// it disabled by its binding; `Step` has it enabled.
    struct Fixture {
        t: Tables,
        home: StackRouteId,
        modal: StackRouteId,
        other: StackRouteId,
        locked: StackRouteId,
        bound: StackRouteId,
        cover: StackRouteId,
        none: StackRouteId,
        plain: StackRouteId,
        step: StackRouteId,
        fade_step: StackRouteId,
        fade_other: StackRouteId,
        cut_step: StackRouteId,
        cut_other: StackRouteId,
        move_step: StackRouteId,
        move_other: StackRouteId,
    }

    const PAGE_TAP: HandlerId = HandlerId(11);
    const LOCKED_TAP: HandlerId = HandlerId(12);
    const BOUND_TAP: HandlerId = HandlerId(13);
    const STEP_TAP: HandlerId = HandlerId(14);

    fn fixture() -> Fixture {
        let mut b = Builder::new("app", "swipes", 1);
        let page = b.component("Page");
        let other = b.component("Other");
        let locked = b.component("Locked");
        let bound = b.component("Bound");
        let step = b.component("Step");
        let page_done = b.object(page, "done");
        let page_box = b.object(page, "box");
        let region = b.region(page, RegionKind::If, page_box, |e| {
            e.boolean(false);
        }, &[Arm::Object(page_box), Arm::Object(page_done)]);
        b.swipe_press(page, "done", page_done, PAGE_TAP, &[(region, 1)], PressDisabled::Never);
        let locked_done = b.object(locked, "done");
        b.swipe_press(locked, "done", locked_done, LOCKED_TAP, &[], PressDisabled::Always);
        let bound_done = b.object(bound, "done");
        b.bind(bound, bound_done, primer_plan::DISABLED_KEY, |e| {
            e.boolean(true);
        });
        b.swipe_press(bound, "done", bound_done, BOUND_TAP, &[], PressDisabled::Bound);
        let step_done = b.object(step, "done");
        b.swipe_press(step, "done", step_done, STEP_TAP, &[], PressDisabled::Never);
        b.router("nav");
        let home = b.stack_route("home", "/", &[], other, Presentation::Push);
        let modal = b.stack_route("modal", "/modal", &[], page, Presentation::Sheet);
        b.swipe_control(modal, "done");
        let other_sheet = b.stack_route("other", "/other", &[], other, Presentation::Sheet);
        b.swipe_control(other_sheet, "done");
        let locked_sheet = b.stack_route("locked", "/locked", &[], locked, Presentation::Sheet);
        b.swipe_control(locked_sheet, "done");
        let bound_sheet = b.stack_route("bound", "/bound", &[], bound, Presentation::Sheet);
        b.swipe_control(bound_sheet, "done");
        let cover = b.stack_route("cover", "/cover", &[], other, Presentation::Cover);
        let none = b.stack_route("none", "/none", &[], page, Presentation::Sheet);
        b.swipe(none, Swipe::None);
        let plain = b.stack_route("plain", "/plain", &[], other, Presentation::Push);
        let step_route = b.stack_route("step", "/step", &[], step, Presentation::Push);
        b.swipe_control(step_route, "done");
        let fade_step = b.stack_route("fade_step", "/fade_step", &[], step, Presentation::Fade);
        let fade_other = b.stack_route("fade_other", "/fade_other", &[], other, Presentation::Fade);
        let cut_step = b.stack_route("cut_step", "/cut_step", &[], step, Presentation::None);
        let cut_other = b.stack_route("cut_other", "/cut_other", &[], other, Presentation::None);
        let move_step = b.stack_route("move_step", "/move_step", &[], step, Presentation::Custom);
        let move_other = b.stack_route("move_other", "/move_other", &[], other, Presentation::Custom);
        Fixture {
            t: b.finish(),
            home,
            modal,
            other: other_sheet,
            locked: locked_sheet,
            bound: bound_sheet,
            cover,
            none,
            plain,
            step: step_route,
            fade_step,
            fade_other,
            cut_step,
            cut_other,
            move_step,
            move_other,
        }
    }

    fn on(route: StackRouteId, instance: u64) -> OnStack {
        OnStack { shown: Shown::Entry(route), instance: Instance(instance) }
    }

    /// A worked-out view of `instance`, with these regions showing and
    /// these bindings written.
    fn shown(instance: u64, showing: Vec<Option<u32>>, written: Vec<Option<Value>>) -> InstanceView {
        InstanceView {
            instance: Instance(instance),
            place: Place::default(),
            state: Some(ComponentView {
                slots: Vec::new(),
                props: Vec::new(),
                item: None,
                written,
                inputs: Vec::new(),
                made: vec![None; showing.len()],
                made_with: None,
                exit_defs: Vec::new(),
                follow_defs: Vec::new(),
                shared_defs: Vec::new(),
                follow_motions: Vec::new(),
                motion_defs: Vec::new(),
                live_motions: Vec::new(),
                carry_easing: None,
                carry_defs: None,
                showing,
                fresh: false,
            }),
            nested: Vec::new(),
            next_id: 1,
            asleep: false,
        }
    }

    fn view(instances: Vec<InstanceView>) -> View {
        View { instances, ..View::default() }
    }

    fn presses(instance: u64, handler: HandlerId) -> Option<SwipeDoes> {
        Some(SwipeDoes::Presses { instance: Instance(instance), handler })
    }

    fn closes(instance: u64) -> Option<SwipeDoes> {
        Some(SwipeDoes::Closes { instance: Instance(instance) })
    }

    #[test]
    fn past_the_top_is_no_answer() {
        let f = fixture();
        let stack = [on(f.home, 1)];
        assert_eq!(swipe_would(&f.t, &stack, &View::default(), 1, Gesture::Down), None);
        assert_eq!(swipe_would(&f.t, &stack, &View::default(), 1, Gesture::Back), None);
        assert_eq!(swipe_would(&f.t, &[], &View::default(), 0, Gesture::Down), None);
    }

    #[test]
    fn down_on_what_is_not_a_sheet_stays() {
        let f = fixture();
        let stack = [on(f.home, 1), on(f.cover, 2), on(f.plain, 3)];
        for index in 0..3 {
            assert_eq!(swipe_would(&f.t, &stack, &View::default(), index, Gesture::Down), Some(SwipeDoes::Stays));
        }
    }

    #[test]
    fn down_on_a_sheet_whose_row_says_none_or_nothing_stays() {
        let f = fixture();
        let stack = [on(f.home, 1), on(f.none, 2)];
        assert_eq!(swipe_would(&f.t, &stack, &view(vec![shown(2, vec![Some(1)], vec![])]), 1, Gesture::Down), Some(SwipeDoes::Stays));
        // A sheet row that says nothing, as a hand-made plan may have.
        let mut t = f.t.clone();
        t.stack_routes[f.modal.index()].swipe = Swipe::Unsaid;
        let stack = [on(f.home, 1), on(f.modal, 2)];
        assert_eq!(swipe_would(&t, &stack, &view(vec![shown(2, vec![Some(1)], vec![])]), 1, Gesture::Down), Some(SwipeDoes::Stays));
    }

    #[test]
    fn down_presses_a_showing_enabled_control() {
        let f = fixture();
        let stack = [on(f.home, 1), on(f.modal, 2)];
        assert_eq!(swipe_would(&f.t, &stack, &view(vec![shown(2, vec![Some(1)], vec![])]), 1, Gesture::Down), presses(2, PAGE_TAP));
    }

    #[test]
    fn down_closes_where_a_side_is_not_showing() {
        let f = fixture();
        let stack = [on(f.home, 1), on(f.modal, 2)];
        // The `if`'s first side shows, not the else the control is on.
        assert_eq!(swipe_would(&f.t, &stack, &view(vec![shown(2, vec![Some(0)], vec![])]), 1, Gesture::Down), closes(2));
        // Not worked out yet: nothing shows.
        assert_eq!(swipe_would(&f.t, &stack, &view(vec![shown(2, vec![None], vec![])]), 1, Gesture::Down), closes(2));
        // No state at all.
        assert_eq!(swipe_would(&f.t, &stack, &View::default(), 1, Gesture::Down), closes(2));
    }

    #[test]
    fn down_closes_where_the_page_has_no_such_control() {
        let f = fixture();
        let stack = [on(f.home, 1), on(f.other, 2)];
        assert_eq!(swipe_would(&f.t, &stack, &view(vec![shown(2, vec![], vec![])]), 1, Gesture::Down), closes(2));
    }

    #[test]
    fn down_stays_on_a_disabled_control() {
        let f = fixture();
        let stack = [on(f.home, 1), on(f.locked, 2)];
        assert_eq!(swipe_would(&f.t, &stack, &view(vec![shown(2, vec![], vec![])]), 1, Gesture::Down), Some(SwipeDoes::Stays));
        let stack = [on(f.home, 1), on(f.bound, 2)];
        let written = |value: Option<Value>| view(vec![shown(2, vec![], vec![value])]);
        assert_eq!(swipe_would(&f.t, &stack, &written(Some(Value::Bool(true))), 1, Gesture::Down), Some(SwipeDoes::Stays));
        assert_eq!(swipe_would(&f.t, &stack, &written(Some(Value::Bool(false))), 1, Gesture::Down), presses(2, BOUND_TAP));
        // Not written yet: enabled.
        assert_eq!(swipe_would(&f.t, &stack, &written(None), 1, Gesture::Down), presses(2, BOUND_TAP));
    }

    #[test]
    fn down_reads_the_page_on_top_of_the_sheets_part() {
        let f = fixture();
        // The sheet's page is `Other`, with no control; the push over it
        // has one: the push's control is pressed.
        let stack = [on(f.home, 1), on(f.other, 2), on(f.step, 3)];
        let views = view(vec![shown(2, vec![], vec![]), shown(3, vec![], vec![])]);
        assert_eq!(swipe_would(&f.t, &stack, &views, 1, Gesture::Down), presses(3, STEP_TAP));
        // A push whose page has no such control: the sheet closes.
        let stack = [on(f.home, 1), on(f.modal, 2), on(f.plain, 3)];
        let views = view(vec![shown(2, vec![Some(1)], vec![]), shown(3, vec![], vec![])]);
        assert_eq!(swipe_would(&f.t, &stack, &views, 1, Gesture::Down), closes(2));
        // A cover over the sheet ends its part: the sheet's own page is read.
        let stack = [on(f.home, 1), on(f.modal, 2), on(f.cover, 3), on(f.step, 4)];
        let views = view(vec![shown(2, vec![Some(1)], vec![]), shown(4, vec![], vec![])]);
        assert_eq!(swipe_would(&f.t, &stack, &views, 1, Gesture::Down), presses(2, PAGE_TAP));
        // So does a sheet over it.
        let stack = [on(f.home, 1), on(f.modal, 2), on(f.other, 3)];
        assert_eq!(swipe_would(&f.t, &stack, &views, 1, Gesture::Down), presses(2, PAGE_TAP));
    }

    #[test]
    fn down_reads_a_fade_none_or_move_row_over_the_sheet() {
        let f = fixture();
        for (with, without) in [(f.fade_step, f.fade_other), (f.cut_step, f.cut_other), (f.move_step, f.move_other)] {
            // The sheet's page is `Other`, with no control; the row drawn
            // over it has one: it is pressed on that row.
            let stack = [on(f.home, 1), on(f.other, 2), on(with, 3)];
            let views = view(vec![shown(2, vec![], vec![]), shown(3, vec![], vec![])]);
            assert_eq!(swipe_would(&f.t, &stack, &views, 1, Gesture::Down), presses(3, STEP_TAP));
            // The row has no such control: the sheet closes, the row with it.
            let stack = [on(f.home, 1), on(f.modal, 2), on(without, 3)];
            let views = view(vec![shown(2, vec![Some(1)], vec![]), shown(3, vec![], vec![])]);
            assert_eq!(swipe_would(&f.t, &stack, &views, 1, Gesture::Down), closes(2));
            // A row drawn inside a push over the sheet: that row is read.
            let stack = [on(f.home, 1), on(f.other, 2), on(f.plain, 3), on(with, 4)];
            let views = view(vec![shown(2, vec![], vec![]), shown(3, vec![], vec![]), shown(4, vec![], vec![])]);
            assert_eq!(swipe_would(&f.t, &stack, &views, 1, Gesture::Down), presses(4, STEP_TAP));
        }
    }

    #[test]
    fn a_cover_or_sheet_over_the_sheet_still_ends_its_part() {
        let f = fixture();
        // Over the sheet's own page, a cover or a sheet and then a row drawn
        // inside it: the sheet's own page is read.
        for above in [f.cover, f.other] {
            let stack = [on(f.home, 1), on(f.modal, 2), on(above, 3), on(f.fade_step, 4)];
            let views = view(vec![shown(2, vec![Some(1)], vec![]), shown(4, vec![], vec![])]);
            assert_eq!(swipe_would(&f.t, &stack, &views, 1, Gesture::Down), presses(2, PAGE_TAP));
        }
        // A row drawn inside the sheet's page, then a cover with a push: the
        // row is read, and nothing past the cover.
        let stack = [on(f.home, 1), on(f.other, 2), on(f.fade_step, 3), on(f.cover, 4), on(f.step, 5)];
        let views = view(vec![shown(2, vec![], vec![]), shown(3, vec![], vec![]), shown(5, vec![], vec![])]);
        assert_eq!(swipe_would(&f.t, &stack, &views, 1, Gesture::Down), presses(3, STEP_TAP));
    }

    #[test]
    fn back_on_a_pushed_page_with_a_row_drawn_inside_it() {
        let f = fixture();
        let views = view(vec![shown(2, vec![], vec![]), shown(3, vec![], vec![])]);
        for (with, without) in [(f.fade_step, f.fade_other), (f.cut_step, f.cut_other), (f.move_step, f.move_other)] {
            // The push says nothing: it closes, the row with it.
            assert_eq!(swipe_would(&f.t, &[on(f.home, 1), on(f.plain, 2), on(with, 3)], &views, 1, Gesture::Back), closes(2));
            // It names a control the row on top shows, enabled: pressed on
            // that row.
            assert_eq!(swipe_would(&f.t, &[on(f.home, 1), on(f.step, 2), on(with, 3)], &views, 1, Gesture::Back), presses(3, STEP_TAP));
            // The row on top has no such control: the push closes, though
            // its own page has it.
            assert_eq!(swipe_would(&f.t, &[on(f.home, 1), on(f.step, 2), on(without, 3)], &views, 1, Gesture::Back), closes(2));
            // It says `swipe=none`.
            let mut t = f.t.clone();
            t.stack_routes[f.step.index()].swipe = Swipe::None;
            assert_eq!(swipe_would(&t, &[on(f.home, 1), on(f.step, 2), on(with, 3)], &views, 1, Gesture::Back), Some(SwipeDoes::Stays));
            // The row itself is not a pushed page.
            assert_eq!(swipe_would(&f.t, &[on(f.home, 1), on(f.plain, 2), on(with, 3)], &views, 2, Gesture::Back), Some(SwipeDoes::Stays));
            // A row drawn inside the first page leaves it the first page.
            assert_eq!(swipe_would(&f.t, &[on(f.home, 1), on(with, 2)], &views, 0, Gesture::Back), Some(SwipeDoes::Stays));
            // A native page over the push's page: the push is not on top.
            let stack = [on(f.home, 1), on(f.plain, 2), on(with, 3), on(f.step, 4)];
            assert_eq!(swipe_would(&f.t, &stack, &views, 1, Gesture::Back), Some(SwipeDoes::Stays));
        }
    }

    #[test]
    fn back_on_what_is_not_a_pushed_page_on_top_stays() {
        let f = fixture();
        let views = view(vec![shown(2, vec![], vec![]), shown(3, vec![], vec![])]);
        // The first page of the Experience.
        assert_eq!(swipe_would(&f.t, &[on(f.step, 1)], &views, 0, Gesture::Back), Some(SwipeDoes::Stays));
        // A sheet and a cover are not pushes.
        let stack = [on(f.home, 1), on(f.modal, 2)];
        assert_eq!(swipe_would(&f.t, &stack, &views, 1, Gesture::Back), Some(SwipeDoes::Stays));
        let stack = [on(f.home, 1), on(f.cover, 2)];
        assert_eq!(swipe_would(&f.t, &stack, &views, 1, Gesture::Back), Some(SwipeDoes::Stays));
        // A push that is not on top.
        let stack = [on(f.home, 1), on(f.step, 2), on(f.plain, 3)];
        assert_eq!(swipe_would(&f.t, &stack, &views, 1, Gesture::Back), Some(SwipeDoes::Stays));
    }

    #[test]
    fn back_follows_the_pushs_own_row() {
        let f = fixture();
        let views = view(vec![shown(2, vec![], vec![])]);
        // It says nothing: the page pops.
        assert_eq!(swipe_would(&f.t, &[on(f.home, 1), on(f.plain, 2)], &views, 1, Gesture::Back), closes(2));
        // It names a control the page shows, enabled: pressed.
        assert_eq!(swipe_would(&f.t, &[on(f.home, 1), on(f.step, 2)], &views, 1, Gesture::Back), presses(2, STEP_TAP));
        // It says `swipe=none`.
        let mut t = f.t.clone();
        t.stack_routes[f.step.index()].swipe = Swipe::None;
        assert_eq!(swipe_would(&t, &[on(f.home, 1), on(f.step, 2)], &views, 1, Gesture::Back), Some(SwipeDoes::Stays));
    }

    #[test]
    fn back_closes_where_the_control_is_missing_or_hidden_and_stays_while_disabled() {
        let f = fixture();
        let mut t = f.t.clone();
        // The push shows `Page`, whose `done` is under an `if`'s else.
        t.stack_routes[f.step.index()].component = t.stack_routes[f.modal.index()].component;
        let stack = [on(f.home, 1), on(f.step, 2)];
        assert_eq!(swipe_would(&t, &stack, &view(vec![shown(2, vec![Some(0)], vec![])]), 1, Gesture::Back), closes(2));
        assert_eq!(swipe_would(&t, &stack, &view(vec![shown(2, vec![Some(1)], vec![])]), 1, Gesture::Back), presses(2, PAGE_TAP));
        // `Other` has no such control.
        t.stack_routes[f.step.index()].component = t.stack_routes[f.other.index()].component;
        assert_eq!(swipe_would(&t, &stack, &view(vec![shown(2, vec![], vec![])]), 1, Gesture::Back), closes(2));
        // `Locked` has it disabled.
        t.stack_routes[f.step.index()].component = t.stack_routes[f.locked.index()].component;
        assert_eq!(swipe_would(&t, &stack, &view(vec![shown(2, vec![], vec![])]), 1, Gesture::Back), Some(SwipeDoes::Stays));
    }

    #[test]
    fn a_plan_with_routes_closes_a_sheet_and_takes_no_swipe_back() {
        let mut b = Builder::new("app", "routes", 1);
        let page = b.component("Page");
        let home = b.route("home", page, Presentation::Push);
        let sheet = b.route("sheet", page, Presentation::Sheet);
        let more = b.route("more", page, Presentation::Push);
        let t = b.finish();
        let route = |route, instance| OnStack { shown: Shown::Route(route), instance: Instance(instance) };
        let stack = [route(home, 1), route(sheet, 2), route(more, 3)];
        assert_eq!(swipe_would(&t, &stack, &View::default(), 1, Gesture::Down), closes(2));
        assert_eq!(swipe_would(&t, &stack, &View::default(), 0, Gesture::Down), Some(SwipeDoes::Stays));
        assert_eq!(swipe_would(&t, &stack, &View::default(), 2, Gesture::Down), Some(SwipeDoes::Stays));
        assert_eq!(swipe_would(&t, &stack, &View::default(), 2, Gesture::Back), Some(SwipeDoes::Stays));
        assert_eq!(swipe_would(&t, &stack, &View::default(), 1, Gesture::Back), Some(SwipeDoes::Stays));
    }

    #[test]
    fn slot_swipe_deduplicates_sides_and_rejects_conflicts_within_budget() {
        use crate::event::{Key, Step};
        use crate::view::Nested;
        use primer_plan::PressDisabled;

        let mut b = Builder::new("app", "slot_swipes", 1);
        let page = b.component("Page");
        let card = b.component("Card");
        let slot_fill = b.component("Page$slot_0");
        let other = b.component("Other");

        let card_slot_holder = b.object(card, "slot");
        let card_children_region = b.children_when(card, card_slot_holder, primer_plan::Seat { after: None, order: 0 }, |e| {
            e.boolean(true);
        });

        let page_card_host = b.object(page, "card");
        let page_card_region = b.use_of(page, page_card_host, Arm::Component(card, &[]));
        let page_card_arm = primer_plan::ArmId(0);
        b.arm_slot(page_card_arm, slot_fill, &[]);

        let slot_done = b.object(slot_fill, "done");
        let slot_box = b.object(slot_fill, "box");
        let slot_region = b.region(slot_fill, RegionKind::If, slot_box, |e| {
            e.boolean(false);
        }, &[Arm::Object(slot_box), Arm::Object(slot_done)]);

        // Page's swipe control delegates to `Page$slot_0`'s control with many
        // duplicate `SwipeSide` rows for the same `(slot_region, 1)` guard.
        let page_dummy = b.object(page, "proxy");
        b.swipe_press(page, "done", page_dummy, PAGE_TAP, &[], PressDisabled::Never);
        let dup_sides = vec![(slot_region, 1); 64];
        b.swipe_press(slot_fill, "done", slot_done, PAGE_TAP, &dup_sides, PressDisabled::Never);

        b.router("nav");
        let home = b.stack_route("home", "/", &[], other, Presentation::Push);
        let modal = b.stack_route("modal", "/modal", &[], page, Presentation::Sheet);
        b.swipe_control(modal, "done");
        let t = b.finish();

        let make_nested_state = |showing: Vec<Option<u32>>| ComponentView {
            slots: Vec::new(),
            props: Vec::new(),
            item: None,
            written: Vec::new(),
            inputs: Vec::new(),
            made: vec![None; showing.len()],
            made_with: None,
            exit_defs: Vec::new(),
            follow_defs: Vec::new(),
            shared_defs: Vec::new(),
            follow_motions: Vec::new(),
            motion_defs: Vec::new(),
            live_motions: Vec::new(),
            carry_easing: None,
            carry_defs: None,
            showing,
            fresh: false,
        };
        let mut page_view = shown(2, vec![Some(0)], vec![]);
        page_view.nested = vec![
            Nested {
                parent: None,
                step: Step { region: page_card_region, key: Key::Arm(0) },
                state: make_nested_state(vec![Some(0)]),
            },
            Nested {
                parent: Some(0),
                step: Step { region: card_children_region, key: Key::Arm(0) },
                state: make_nested_state(vec![Some(1)]),
            },
        ];
        let stack = [on(home, 1), on(modal, 2)];

        // Duplicate `SwipeSide` entries collapse to a single check and press cleanly.
        assert_eq!(swipe_would(&t, &stack, &view(vec![page_view.clone()]), 1, Gesture::Down), presses(2, PAGE_TAP));

        // Conflicting arms `(slot_region, 0)` and `(slot_region, 1)` on the same
        // region are rejected immediately as unsatisfiable -> sheet falls back to closing.
        let mut t_conflict = t.clone();
        if let Some(last) = t_conflict.swipe_sides.last_mut() {
            last.arm = 0;
        }
        assert_eq!(swipe_would(&t_conflict, &stack, &view(vec![page_view]), 1, Gesture::Down), closes(2));

        // When live nested instances exceed the work budget (`MAX_VIEW_STEPS`),
        // scanning stops boundedly and falls back to closing.
        let mut huge_page = shown(2, vec![Some(0)], vec![]);
        let dummy = Nested {
            parent: None,
            step: Step { region: page_card_region, key: Key::Arm(0) },
            state: make_nested_state(vec![Some(0)]),
        };
        let mut nested = vec![dummy; (primer_plan::limits::MAX_VIEW_STEPS as usize) + 4];
        nested.push(Nested {
            parent: Some(0),
            step: Step { region: card_children_region, key: Key::Arm(0) },
            state: make_nested_state(vec![Some(1)]),
        });
        huge_page.nested = nested;
        assert_eq!(swipe_would(&t, &stack, &view(vec![huge_page]), 1, Gesture::Down), closes(2));
    }
}
