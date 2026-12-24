//! Which native page an entry on the stack is in: the one rule, read from
//! each entry's presentation. The first entry of the stack is always the
//! bottom of its own native page, whatever its word. Every later entry
//! whose presentation is drawn inside the page beneath it
//! ([`Presentation::in_scene`]: `fade`, `none`, `move`) belongs to the
//! native page of the entry beneath it. Any other entry (`push`, `sheet`,
//! `cover`) starts a native page. So a native page is a run of entries: its
//! bottom, which a host presents, then the in-scene rows drawn over it.

use primer_plan::{Presentation, ResolvedSystemBars, RowId, StackRouteRow, Tables, Value, property};

use crate::record::{OnStack, Shown};
use crate::view::View;

/// The index of the bottom entry of the native page the entry at `index`
/// of `stack` (bottom first) is in. `None` at or past the top.
pub fn bottom(t: &Tables, stack: &[OnStack], index: usize) -> Option<usize> {
    stack.get(index)?;
    let mut at = index;
    while at > 0 && stack.get(at).is_some_and(|on| in_scene(t, on.shown)) {
        at = at.saturating_sub(1);
    }
    Some(at)
}

/// The index of the top entry of the native page the entry at `index` of
/// `stack` (bottom first) is in: the last of the in-scene rows over it, or
/// the entry itself when none is. `None` at or past the top.
pub fn top(t: &Tables, stack: &[OnStack], index: usize) -> Option<usize> {
    stack.get(index)?;
    let over = stack.iter().skip(index.saturating_add(1)).take_while(|on| in_scene(t, on.shown)).count();
    Some(index.saturating_add(over))
}

/// How an entry on the stack is presented, and its row of the stack in a
/// plan with a router.
pub(crate) fn presented(t: &Tables, shown: Shown) -> Option<(Presentation, Option<&StackRouteRow>)> {
    match shown {
        Shown::Route(route) => t.routes.get(route.index()).map(|row| (row.presentation, None)),
        Shown::Entry(route) => t.stack_routes.get(route.index()).map(|row| (row.presentation, Some(row))),
    }
}

/// Whether an entry is drawn inside the page beneath it. An entry whose
/// row is not in the plan starts a native page.
fn in_scene(t: &Tables, shown: Shown) -> bool {
    presented(t, shown).is_some_and(|(presentation, _)| presentation.in_scene())
}

/// Resolves the effective system status bar and home/navigation bar appearance
/// for the entry at `index` of `stack`, combining static component root
/// metadata, live reactive `status-bar=` / `home-bar=` bindings, WCAG backdrop
/// contrast, device `env(dark)`, and sheet segment rules.
pub fn system_bars(t: &Tables, stack: &[OnStack], view: &View, index: usize) -> Option<ResolvedSystemBars> {
    let entry = stack.get(index)?;
    let component = match entry.shown {
        Shown::Route(route) => t.routes.get(route.index()).map(|row| row.component),
        Shown::Entry(route) => t.stack_routes.get(route.index()).map(|row| row.component),
    }?;
    let row = t.components.get(component.index())?;

    // Determine whether this presentation belongs to a sheet segment
    // (either directly presented as a sheet or pushed inside a sheet).
    let mut is_sheet = false;
    let mut cursor = bottom(t, stack, index);
    while let Some(at) = cursor {
        match stack.get(at).and_then(|on| presented(t, on.shown)).map(|(pres, _)| pres) {
            Some(Presentation::Sheet) => {
                is_sheet = true;
                break;
            }
            Some(Presentation::Push) if at > 0 => {
                cursor = bottom(t, stack, at.saturating_sub(1));
            }
            _ => break,
        }
    }

    let mut status_override: Option<&str> = None;
    let mut home_override: Option<&str> = None;
    if let Some(state) = view.of(entry.instance).and_then(|iv| iv.state.as_ref())
        && let Some(bindings) = t.bindings_of(component)
    {
        for (offset, binding) in bindings.iter().enumerate() {
            if binding.object != row.root {
                continue;
            }
            let Some(key) = t.string(binding.key) else {
                continue;
            };
            if key == property::words::STATUS_BAR {
                if let Some(Some(Value::Text(text))) = state.written.get(offset) {
                    status_override = Some(text.as_str());
                }
            } else if key == property::words::HOME_BAR {
                if let Some(Some(Value::Text(text))) = state.written.get(offset) {
                    home_override = Some(text.as_str());
                }
            }
        }
    }

    Some(row.system_bars.resolve(status_override, home_override, row.canvas, view.environment.dark, is_sheet))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::indexing_slicing, clippy::unwrap_used)]

    use super::*;
    use crate::event::Instance;
    use primer_plan::{Builder, StackRouteId};

    /// A router plan with one route of each word a row of the stack takes.
    struct Fixture {
        t: Tables,
        push: StackRouteId,
        sheet: StackRouteId,
        cover: StackRouteId,
        fade: StackRouteId,
        none: StackRouteId,
        moved: StackRouteId,
    }

    fn fixture() -> Fixture {
        let mut b = Builder::new("app", "pages", 1);
        let page = b.component("Page");
        b.router("nav");
        let push = b.stack_route("push", "/", &[], page, Presentation::Push);
        let sheet = b.stack_route("sheet", "/sheet", &[], page, Presentation::Sheet);
        let cover = b.stack_route("cover", "/cover", &[], page, Presentation::Cover);
        let fade = b.stack_route("fade", "/fade", &[], page, Presentation::Fade);
        let none = b.stack_route("none", "/none", &[], page, Presentation::None);
        let moved = b.stack_route("move", "/move", &[], page, Presentation::Custom);
        Fixture {
            t: b.finish(),
            push,
            sheet,
            cover,
            fade,
            none,
            moved,
        }
    }

    fn stack(routes: &[StackRouteId]) -> Vec<OnStack> {
        (1u64..)
            .zip(routes)
            .map(|(instance, route)| OnStack { shown: Shown::Entry(*route), instance: Instance(instance) })
            .collect()
    }

    /// Each entry's (bottom, top).
    fn pages(t: &Tables, stack: &[OnStack]) -> Vec<(usize, usize)> {
        (0..stack.len()).map(|index| (bottom(t, stack, index).unwrap(), top(t, stack, index).unwrap())).collect()
    }

    #[test]
    fn past_the_top_is_no_answer() {
        let f = fixture();
        let s = stack(&[f.push]);
        assert_eq!(bottom(&f.t, &s, 1), None);
        assert_eq!(top(&f.t, &s, 1), None);
        assert_eq!(bottom(&f.t, &[], 0), None);
    }

    #[test]
    fn the_first_entry_is_its_own_pages_bottom_whatever_its_word() {
        let f = fixture();
        for first in [f.push, f.sheet, f.cover, f.fade, f.none, f.moved] {
            let s = stack(&[first, f.fade]);
            assert_eq!(pages(&f.t, &s), [(0, 1), (0, 1)]);
        }
    }

    #[test]
    fn an_in_scene_row_belongs_to_the_page_beneath_it() {
        let f = fixture();
        let s = stack(&[f.push, f.sheet, f.fade, f.none, f.push, f.fade, f.cover]);
        assert_eq!(pages(&f.t, &s), [(0, 0), (1, 3), (1, 3), (1, 3), (4, 5), (4, 5), (6, 6)]);
    }

    /// A `move` row is in the page beneath it as a `fade` row is, over a
    /// push, a sheet and a cover, and over another `move` row.
    #[test]
    fn a_move_row_belongs_to_the_page_beneath_it() {
        let f = fixture();
        let s = stack(&[f.push, f.moved, f.sheet, f.moved, f.moved, f.cover, f.fade, f.moved]);
        assert_eq!(pages(&f.t, &s), [(0, 1), (0, 1), (2, 4), (2, 4), (2, 4), (5, 7), (5, 7), (5, 7)]);
    }

    #[test]
    fn push_sheet_and_cover_each_start_a_page() {
        let f = fixture();
        let s = stack(&[f.cover, f.push, f.sheet, f.cover]);
        assert_eq!(pages(&f.t, &s), [(0, 0), (1, 1), (2, 2), (3, 3)]);
    }

    #[test]
    fn a_plan_with_routes_follows_the_same_rule() {
        let mut b = Builder::new("app", "routes", 1);
        let page = b.component("Page");
        let home = b.route("home", page, Presentation::Push);
        let faded = b.route("faded", page, Presentation::Fade);
        let sheet = b.route("sheet", page, Presentation::Sheet);
        let t = b.finish();
        let route = |route, instance| OnStack { shown: Shown::Route(route), instance: Instance(instance) };
        let s = [route(home, 1), route(faded, 2), route(sheet, 3), route(faded, 4)];
        assert_eq!(pages(&t, &s), [(0, 1), (0, 1), (2, 3), (2, 3)]);
    }

    #[test]
    fn an_entry_whose_row_is_not_in_the_plan_starts_a_page() {
        let f = fixture();
        let mut s = stack(&[f.push, f.fade]);
        s[1].shown = Shown::Entry(StackRouteId(99));
        assert_eq!(pages(&f.t, &s), [(0, 0), (1, 1)]);
    }
}
