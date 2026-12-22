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
}

impl Meter {
    pub(crate) fn new(budget: u64) -> Self {
        Self { spent: Cell::new(0), budget: Cell::new(budget) }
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
        let units = u64::try_from(units).unwrap_or(u64::MAX);
        let spent = self.spent.get().saturating_add(units);
        if spent > self.budget.get() {
            self.spent.set(self.budget.get().saturating_add(1));
            return false;
        }
        self.spent.set(spent);
        true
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
