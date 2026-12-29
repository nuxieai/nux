//! The checker's one work meter.
//!
//! A `check` call is given a budget of work: [`WORK_PER_BYTE`] units for
//! each byte of every file it reads (those handed in, the libraries their
//! `use`s name, and a library read for the names it declares once a read
//! needs them, [`Meter::read`]), its path and its text, and
//! [`WORK_FLOOR`] more.
//! Reading a file's path is charged once, when the checker takes the file
//! in; a refusal names its file by position, and only the refusals kept
//! are written out with their path. Every loop in the checker
//! charges the meter one unit an iteration, through [`Meter::each`] or a
//! [`Meter::charge`] at the top of its body; every recursion over a tree
//! charges one unit a node; and everything the checker allocates whose size
//! is not the text being read (a list with a slot for each prop of the
//! component a row presents, the writes of an action another runs, the
//! values of an enum a file brings in, a refusal's message) charges its
//! size before it is made. A type costs one unit: it is a chain of at most
//! `MAX_VALUE_DEPTH` nodes and one more (`limit.type_nesting`), since each
//! holds at most one other (an action takes at most one value, and a shape
//! is named by its id), so copying, comparing or showing one is bounded
//! work.
//!
//! **What one unit pays for.** A unit pays for a bounded amount of work,
//! and that rests on one invariant: each step a unit is charged for
//! touches at most a bounded number of names and paths, a type, and a
//! node, and each of those is bounded in size. A name is at most
//! [`MAX_NAME_BYTES`] bytes and a path at most [`MAX_PATH_BYTES`], both
//! refused by the reader past that, so hashing, copying, comparing or
//! quoting one costs a constant. Anything whose size is not bounded that
//! way is charged by its size where it is made: a refusal's message, a
//! path a condition narrows (built from as many names as the read
//! chains), a slot for each prop or field. Text literals are not names:
//! each is copied once, when the expression that holds it is typed. The
//! one literal hashed or quoted is the name given to `nuxie/person`'s
//! `track` or `count`: the walk for `count.after_track` hashes it once
//! where it is written, charged a unit a byte, and then holds it as a
//! number, so nothing copies or compares the text for each action that
//! runs another; a message that quotes it is charged by its length.
//!
//! When the budget is spent, every loop stops at its next charge, every
//! recursion gives what was refused, every charge after fails, so nothing
//! more is refused, and `check` gives what it refused before with one
//! refusal more, `limit.work`. So whatever a program holds, the checker's work
//! is at most a fixed multiple of the budget, which is linear in what it
//! reads. Programs whose checking grows as the product of two counts
//! (the rows of `routes` times the props of what they present, literals
//! of a shape times its fields) are
//! checked while that product fits the budget, and refused past it.
//!
//! A loop that does not charge stands out: the test at the end of this
//! file reads the checker's sources and requires every `for`, `while` and
//! `loop`, and every walk of an iterator, to go through [`Meter::each`] or
//! to charge, or to say on the line why it need not (`// unmetered:`).
//!
//! [`WORK_PER_BYTE`]: crate::limits::WORK_PER_BYTE
//! [`WORK_FLOOR`]: crate::limits::WORK_FLOOR
//! [`MAX_NAME_BYTES`]: crate::limits::MAX_NAME_BYTES
//! [`MAX_PATH_BYTES`]: crate::limits::MAX_PATH_BYTES

use std::cell::Cell;

use crate::limits::{WORK_FLOOR, WORK_PER_BYTE};
use crate::syntax::{Pos, Span};

/// Checking or emitting phase attributed to work charges on [`Meter`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum WorkPhase {
    Other = 0,
    Declare = 1,
    Imports = 2,
    Types = 3,
    Bodies = 4,
    Derives = 5,
    Reads = 6,
    Flow = 7,
    Steps = 8,
    Operations = 9,
    Keyframes = 10,
    Media = 11,
    Views = 12,
    Tests = 13,
    Capabilities = 14,
    Assemble = 15,
    EmitValues = 16,
    EmitComponents = 17,
    EmitRoutes = 18,
    EmitActions = 19,
    EmitSteps = 20,
    EmitTests = 21,
    EmitRecordings = 22,
    EmitScene = 23,
    EmitFinish = 24,
}

impl WorkPhase {
    pub(crate) const COUNT: usize = 25;

    pub(crate) const ALL: [Self; Self::COUNT] = [
        Self::Other,
        Self::Declare,
        Self::Imports,
        Self::Types,
        Self::Bodies,
        Self::Derives,
        Self::Reads,
        Self::Flow,
        Self::Steps,
        Self::Operations,
        Self::Keyframes,
        Self::Media,
        Self::Views,
        Self::Tests,
        Self::Capabilities,
        Self::Assemble,
        Self::EmitValues,
        Self::EmitComponents,
        Self::EmitRoutes,
        Self::EmitActions,
        Self::EmitSteps,
        Self::EmitTests,
        Self::EmitRecordings,
        Self::EmitScene,
        Self::EmitFinish,
    ];

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Other => "general",
            Self::Declare => "declarations",
            Self::Imports => "imports",
            Self::Types => "types",
            Self::Bodies => "function bodies",
            Self::Derives => "states and derives",
            Self::Reads => "resources",
            Self::Flow => "actions and flow",
            Self::Steps => "server steps",
            Self::Operations => "operations",
            Self::Keyframes => "keyframes",
            Self::Media => "media assets",
            Self::Views => "views",
            Self::Tests => "tests and takes",
            Self::Capabilities => "capabilities",
            Self::Assemble => "assembly",
            Self::EmitValues => "plan values",
            Self::EmitComponents => "plan components",
            Self::EmitRoutes => "plan routes",
            Self::EmitActions => "plan actions",
            Self::EmitSteps => "plan server steps",
            Self::EmitTests => "plan tests",
            Self::EmitRecordings => "plan recordings",
            Self::EmitScene => "plan scene",
            Self::EmitFinish => "plan finish",
        }
    }
}

/// Active source declaration or expression scope tracked on [`Meter`] with
/// zero heap allocation so `limit.work` reports the exact offending span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ActiveScope {
    pub file: usize,
    pub span: Span,
    pub phase: WorkPhase,
}

/// What a `check` call spent, and what it was given. Exposed so tests can
/// require that no program takes more than its budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Work {
    /// Units charged, at most `budget + 1`: the charge that found the
    /// budget spent is counted as one more.
    pub spent: u64,
    /// The units the program's size gives it.
    pub budget: u64,
}

impl Work {
    /// Whether the budget ran out, and the program was refused as
    /// `limit.work`.
    pub fn exhausted(&self) -> bool {
        self.spent > self.budget
    }
}

/// The budget for a program of `bytes` bytes, files and libraries, each
/// its path and its text.
pub(crate) fn budget(bytes: usize) -> u64 {
    let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
    bytes.saturating_mul(WORK_PER_BYTE).saturating_add(WORK_FLOOR)
}

pub(crate) struct Meter {
    spent: Cell<u64>,
    budget: Cell<u64>,
    phase: Cell<WorkPhase>,
    active: Cell<Option<ActiveScope>>,
    exhausted_at: Cell<Option<ActiveScope>>,
    exhausted_phase: Cell<WorkPhase>,
    phase_spend: [Cell<u64>; WorkPhase::COUNT],
}

/// Restores the previous active [`WorkPhase`] on drop.
pub(crate) struct PhaseGuard<'m> {
    meter: &'m Meter,
    prev: WorkPhase,
}

impl Drop for PhaseGuard<'_> {
    fn drop(&mut self) {
        self.meter.phase.set(self.prev);
    }
}

/// Restores the previous active [`ActiveScope`] on drop.
pub(crate) struct ScopeGuard<'m> {
    meter: &'m Meter,
    prev: Option<ActiveScope>,
}

impl Drop for ScopeGuard<'_> {
    fn drop(&mut self) {
        self.meter.active.set(self.prev);
    }
}

fn non_empty_span(span: Span) -> bool {
    let whole = Span::new(Pos::new(1, 1), Pos::new(1, 1));
    span != Span::default() && span != whole && span.start < span.end
}

impl Meter {
    pub(crate) fn new(budget: u64) -> Self {
        Self {
            spent: Cell::new(0),
            budget: Cell::new(budget),
            phase: Cell::new(WorkPhase::Other),
            active: Cell::new(None),
            exhausted_at: Cell::new(None),
            exhausted_phase: Cell::new(WorkPhase::Other),
            phase_spend: [const { Cell::new(0) }; WorkPhase::COUNT],
        }
    }

    /// Sets the active phase directly (zero drop guard, zero stack overhead).
    /// Clears any active span from the previous phase so stale spans never
    /// bleed across phase boundaries.
    pub(crate) fn set_phase(&self, phase: WorkPhase) {
        self.phase.set(phase);
        self.active.set(None);
    }

    /// Enters `phase` until the returned guard drops (zero allocation).
    pub(crate) fn enter_phase(&self, phase: WorkPhase) -> PhaseGuard<'_> {
        let prev = self.phase.replace(phase);
        self.active.set(None);
        PhaseGuard { meter: self, prev }
    }

    /// Records the currently active source span without creating a drop guard,
    /// keeping recursive expression frames free of extra stack slots.
    #[inline(never)]
    pub(crate) fn note_span(&self, file: usize, span: Span) {
        if non_empty_span(span) {
            self.active.set(Some(ActiveScope { file, span, phase: self.phase.get() }));
        }
    }

    /// Enters an active source span under the current phase until the returned
    /// guard drops (zero allocation). Empty or default spans keep the outer scope.
    pub(crate) fn enter_span(&self, file: usize, span: Span) -> ScopeGuard<'_> {
        let prev = self.active.get();
        if non_empty_span(span) {
            self.active.set(Some(ActiveScope { file, span, phase: self.phase.get() }));
        }
        ScopeGuard { meter: self, prev }
    }

    /// Adds `bytes` more read, a path and its text, to the budget, as
    /// every byte read gives: a library read once checking has started.
    pub(crate) fn read(&self, bytes: usize) {
        let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
        self.budget.set(self.budget.get().saturating_add(bytes.saturating_mul(WORK_PER_BYTE)));
    }

    /// Charges `units`. Gives `false`, and charges nothing more ever,
    /// once the budget is spent.
    pub(crate) fn charge(&self, units: usize) -> bool {
        let current = self.spent.get();
        let budget = self.budget.get();
        if current > budget {
            return false;
        }
        let units = u64::try_from(units).unwrap_or(u64::MAX);
        let phase = self.phase.get();
        if let Some(slot) = self.phase_spend.get(phase as usize) {
            slot.set(slot.get().saturating_add(units));
        }
        let spent = current.saturating_add(units);
        if spent > budget {
            self.exhausted_phase.set(phase);
            self.exhausted_at.set(self.active.get());
            self.spent.set(budget.saturating_add(1));
            return false;
        }
        self.spent.set(spent);
        true
    }

    /// The active source scope captured when the budget was first exhausted.
    pub(crate) fn exhausted_scope(&self) -> Option<ActiveScope> {
        self.exhausted_at.get().or_else(|| self.active.get())
    }

    /// The phase active when the budget was first exhausted.
    pub(crate) fn exhausted_phase(&self) -> WorkPhase {
        if self.out() {
            self.exhausted_phase.get()
        } else {
            self.phase.get()
        }
    }

    /// Top `max` non-zero spending phases sorted descending by units spent.
    /// Called only on cold `limit.work` reporting paths.
    pub(crate) fn top_phases(&self, max: usize) -> Vec<(&'static str, u64)> {
        let mut rows: Vec<(&'static str, u64)> = Vec::new();
        for phase in WorkPhase::ALL { // unmetered: fixed WorkPhase::COUNT cold diagnostic summary
            let units = self.phase_spend.get(phase as usize).map_or(0, Cell::get);
            if units > 0 {
                rows.push((phase.label(), units));
            }
        }
        rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0))); // unmetered: fixed WorkPhase::COUNT cold diagnostic summary
        rows.truncate(max);
        rows
    }

    /// Formats a compact diagnostic breakdown of top-spending phases.
    pub(crate) fn top_phases_summary(&self, max: usize) -> String {
        let top = self.top_phases(max);
        if top.is_empty() {
            return String::new();
        }
        let mut out = String::new();
        for (idx, (label, units)) in top.iter().enumerate() { // unmetered: bounded by max <= WorkPhase::COUNT
            if idx > 0 {
                out.push_str(", ");
            }
            out.push_str(&format!("{label}: {units}"));
        }
        out
    }

    /// Whether `units` more can be charged without spending the budget:
    /// for work that is left undone, not refused, when there is no room
    /// for it.
    pub(crate) fn room(&self, units: usize) -> bool {
        let units = u64::try_from(units).unwrap_or(u64::MAX);
        self.spent.get().saturating_add(units) <= self.budget.get()
    }

    /// Whether the budget is spent.
    pub(crate) fn out(&self) -> bool {
        self.spent.get() > self.budget.get()
    }

    /// `items`, charging one unit for each, and ending early once the
    /// budget is spent.
    pub(crate) fn each<I: IntoIterator>(&self, items: I) -> Each<'_, I::IntoIter> {
        Each { meter: self, items: items.into_iter() } // unmetered: `Each` charges for each item
    }

    pub(crate) fn work(&self) -> Work {
        Work { spent: self.spent.get(), budget: self.budget.get() }
    }
}

/// An iterator that charges a [`Meter`] for each item.
pub(crate) struct Each<'m, I> {
    meter: &'m Meter,
    items: I,
}

impl<I: Iterator> Iterator for Each<'_, I> {
    type Item = I::Item;

    fn next(&mut self) -> Option<I::Item> {
        if !self.meter.charge(1) {
            return None;
        }
        self.items.next()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The checker's sources, each up to its tests.
    const SOURCES: [(&str, &str); 21] = [
        ("mod.rs", include_str!("mod.rs")),
        ("capabilities.rs", include_str!("capabilities.rs")),
        ("expr.rs", include_str!("expr.rs")),
        ("flow.rs", include_str!("flow.rs")),
        ("graph.rs", include_str!("graph.rs")),
        ("types.rs", include_str!("types.rs")),
        ("scope.rs", include_str!("scope.rs")),
        ("names.rs", include_str!("names.rs")),
        ("meter.rs", include_str!("meter.rs")),
        ("view.rs", include_str!("view.rs")),
        ("test.rs", include_str!("test.rs")),
        ("near.rs", include_str!("near.rs")),
        ("look.rs", include_str!("look.rs")),
        ("rules.rs", include_str!("rules.rs")),
        ("symbol.rs", include_str!("symbol.rs")),
        ("motion.rs", include_str!("motion.rs")),
        ("svg.rs", include_str!("svg.rs")),
        ("gradient.rs", include_str!("gradient.rs")),
        ("tags.rs", include_str!("tags.rs")),
        ("shadow.rs", include_str!("shadow.rs")),
        ("operations.rs", include_str!("operations.rs")),
    ];

    /// What starts a loop, or walks or allocates by a count that may not be
    /// the text's.
    const LOOPS: [&str; 16] = [
        ".iter()", ".iter_mut()", ".into_iter()", ".chars()", ".zip(", ".flat_map(", ".windows(", ".keys()", ".values()",
        ".drain(", ".extend(", ".to_vec()", ".sort", "with_capacity(", ".repeat(", ".join(",
    ];

    /// A line passes when it charges the meter or goes through it, or says
    /// why it need not; or the line before charges or says so; or, for the
    /// head of a loop, its first line charges.
    fn passes(line: &str) -> bool {
        line.contains("each(") || line.contains("charge(") || line.contains("unmetered:")
    }

    fn loops(code: &str) -> bool {
        let trimmed = code.trim_start();
        let for_loop = (trimmed.starts_with("for ") && trimmed.contains(" in "))
            || trimmed.starts_with("while ")
            || trimmed.starts_with("loop {");
        let repeated = code.contains("vec![") && code.contains("; ");
        for_loop || repeated || LOOPS.iter().any(|pattern| code.contains(pattern))
    }

    #[test]
    fn every_loop_in_the_checker_charges_the_meter() {
        let mut uncharged = Vec::new();
        for (file, source) in SOURCES {
            let lines: Vec<&str> = source.lines().take_while(|line| !line.starts_with("#[cfg(test)]")).collect();
            for (index, line) in lines.iter().enumerate() {
                let code = line.split("//").next().unwrap_or_default();
                if code.trim().is_empty() || !loops(code) {
                    continue;
                }
                let before = index.checked_sub(1).and_then(|before| lines.get(before)).copied().unwrap_or_default();
                let after = lines.get(index.saturating_add(1)).copied().unwrap_or_default();
                let head = code.trim_end().ends_with('{');
                let charged_before = before.contains("charge(") || before.contains("unmetered:");
                let charged_first = head && after.contains("charge(");
                if !(passes(line) || charged_before || charged_first) {
                    uncharged.push(format!("{file}:{}: {}", index.saturating_add(1), line.trim()));
                }
            }
        }
        assert!(uncharged.is_empty(), "loops that do not charge the meter:\n{}", uncharged.join("\n"));
    }

    #[test]
    fn the_meter_stops_once_the_budget_is_spent() {
        let meter = Meter::new(10);
        assert_eq!(meter.each(0..100).count(), 10);
        assert!(meter.out());
        assert!(!meter.charge(1));
        assert_eq!(meter.work(), Work { spent: 11, budget: 10 });
        let meter = Meter::new(10);
        assert!(meter.charge(10));
        assert!(!meter.out());
        assert!(!meter.charge(usize::MAX));
        assert_eq!(meter.work().spent, 11);
    }
}
