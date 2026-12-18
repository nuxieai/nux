//! Routers, stack routes, presentations and detents in a checked program.

#[allow(unused_imports)]
use primer_plan::{RouterOp, TextStyle};
#[allow(unused_imports)]
use std::sync::Arc;

#[allow(unused_imports)]
use crate::syntax::{Duration, Mode, Name, Operator, RouteSurface, Side, Span, Text, TimeOfDay};
#[allow(unused_imports)]
use crate::words;
#[allow(unused_imports)]
use super::*;

/// The root's `routes` table: the root state that holds the stack, and a
/// row for each route.
#[derive(Debug, Clone, PartialEq)]
pub struct RouterDecl {
    pub span: Span,
    pub name: Name,
    /// The root state that holds it, by position.
    pub state: usize,
    pub routes: Vec<StackRouteDecl>,
    /// The route named `notfound`, by position: the one shown for an
    /// opened link's address that matches no route.
    pub notfound: Option<usize>,
}

impl RouterDecl {
    /// How many pages `open` of `route` puts up: the route and every row
    /// it is nested under, however far out. The one place the chain's
    /// length is counted. A parent is always an earlier route, so the walk
    /// ends; it takes at most one step for each route.
    pub fn chain(&self, route: usize) -> u32 {
        let mut length: u32 = 1;
        let mut at = self.routes.get(route).and_then(|route| route.parent);
        for _ in &self.routes {
            let Some(parent) = at else { break };
            length = length.saturating_add(1);
            at = self.routes.get(parent).and_then(|route| route.parent);
        }
        length
    }
}

/// One route of the stack and the row of the root's view that shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct StackRouteDecl {
    pub span: Span,
    pub name: Name,
    /// Its path as written.
    pub path: String,
    /// Its parameters' names, in the order its path writes them.
    pub params: Vec<String>,
    pub component: ComponentId,
    pub presentation: Presentation,
    /// Where its row writes the value of `presentation=`, in the root's
    /// file, when it does.
    pub presentation_at: Option<Span>,
    pub detents: Vec<Detent>,
    pub swipe: SwipeDecl,
    /// Optional 0-arg root action run when a `presentation="custom"` or `presentation="fade"` route finishes landing (`presentationend=`).
    pub presentationend: Option<usize>,
    /// Optional explicit enter/exit timing for `presentation="custom"` or `presentation="fade"` (`presentation-timing=`).
    pub timing: Option<primer_plan::PresentationTiming>,
    /// What the row gives each prop of the component, in the props' order.
    pub fills: Vec<Fill>,
    /// Which surface renders this route (`default` or `web`).
    pub surface: RouteSurface,
    /// The route its row is nested under, by position: always an earlier
    /// one. `None` at the table's own depth.
    pub parent: Option<usize>,
    /// For each parameter of the parent, in the order the parent's path
    /// writes them, the position of the parameter of that name in this
    /// route's own: how `open` fills the page beneath. Empty with no
    /// parent.
    pub parent_fills: Vec<u8>,
}

/// A height a sheet rests at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Detent {
    Medium,
    Large,
    Points(f64),
    Percent(f64),
    FitContent,
}

/// What a swipe on a row of the stack does: a swipe down on a sheet's
/// row, an edge swipe on a push's, or an interactive gesture on `custom`/`fade`.
#[derive(Debug, Clone, PartialEq)]
pub enum SwipeDecl {
    Unsaid,
    None,
    Control { id: String, mode: primer_plan::SwipeMode },
}

/// How a route is presented.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presentation {
    Push,
    Sheet,
    Cover,
    Fade,
    None,
    Custom,
}

impl Presentation {
    /// The plan's presentation of the same word, which says whether it is
    /// drawn inside the page beneath ([`primer_plan::Presentation::in_scene`]).
    pub fn plan(self) -> primer_plan::Presentation {
        match self {
            Presentation::Push => primer_plan::Presentation::Push,
            Presentation::Sheet => primer_plan::Presentation::Sheet,
            Presentation::Cover => primer_plan::Presentation::Cover,
            Presentation::Fade => primer_plan::Presentation::Fade,
            Presentation::None => primer_plan::Presentation::None,
            Presentation::Custom => primer_plan::Presentation::Custom,
        }
    }
}
