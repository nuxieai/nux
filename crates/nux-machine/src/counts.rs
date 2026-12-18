//! One person's counts for a plan's entries (section 6, and the plan
//! format's section 5): how often each entry started, when it last did,
//! whether a record of it is open, and its open goal windows. They live
//! beside any record, since a goal window outlives the record it came from,
//! and they are what `begin` and `goal` read. Beside them each host keeps
//! its own task marks ([`Marks`]), which are not counts.
//!
//! The counts change in exactly four places, each a function that returns
//! new counts only when they change and changes nothing it is handed:
//! `begin`, when it starts a record (`opened`, the record open and nothing
//! counted; a start that faulted as its record was made is counted there);
//! [`noted`], when the host takes in a record's `started`, `shown` or
//! `ended` note (the start counted with the `after entry` windows, the
//! moment first shown with the `after shown` windows, the record no longer
//! open); [`unstarted`], when a start's step ended it `unstarted` (the
//! record no longer open, nothing counted); and `goal`, when it finds a
//! window met or closed. A declined `begin` returns no counts.
//!
//! **A host's own marks.** For each task, whether its `when` held when this
//! host last judged it with no record open ([`Marks`]). Only the side of
//! the `on rest` entry a task `starts` through judges it, at rest, so the
//! marks are that host's own state: saved with it beside the counts, never
//! sent, and never taken from the other side, even when the counts are.
//! They change in two places: `begin_at_rest`, when a task's `when` rises
//! (the marks set to what was read, but a risen task of its own `once`
//! entry that did not start this record and may still start keeps false),
//! and `rested`, when the tasks were judged and none started.
//! A new device's marks are all false, so a `when` already true on it
//! rises there and starts a record of its own.
//!
//! **A start is counted by its note.** The `started` note is made in the
//! step that takes an event's `start`, and in the first step that runs a
//! task's action for a start at rest, so a start whose step changed
//! nothing (it ends `unstarted` and makes no note) is never counted, and a
//! `once` entry is not spent by it. An entry's counts take one `started`
//! note for each record they open (`said`): a second one, a repeat or a
//! late note of a copy the host has moved on from, changes nothing.
//!
//! **What a host keeps together.** `begin` returns the counts with the
//! record they started, and takes a start that faulted into them itself.
//! After every step the host takes that step's notes in with `noted`, or,
//! when the step ended its record `unstarted`, drops the record and takes
//! that in with `unstarted`, and keeps the record and the counts after it
//! as one write: a host that kept the record but lost a note would hold
//! counts with a record open that has ended, and the program would decline
//! every start (`Open`). Counts that do
//! not load are never copied: each function borrows them, looks at no more
//! than their lengths before refusing, and returns nothing.
//!
//! **Their size is bounded by the plan.** One entry's counts per row of
//! `entries`, and at most `MAX_WINDOWS` windows over all of them; one mark
//! per row of `tasks`. Checking the counts (`counts_hold`) compares the
//! number of entries first and adds up the window lists' lengths,
//! stopping past `MAX_WINDOWS`, before it looks inside any: work bounded
//! by the plan's entries and `MAX_WINDOWS`, so it needs no budget that a
//! large plan could use up. The two calls that add windows check
//! room against the same `MAX_WINDOWS` before they return: `noted` for the
//! entry's goals on its `started` note and for its `after shown` ones on
//! its first `shown`.
//!
//! **What loading promises.** As for a record: counts that load are safe
//! to hand to `begin`, `goal` and `noted`. They fit the plan, every bound
//! holds, no call on them panics or does unbounded work, and what a call
//! returns loads again as itself. Loading does not promise some run of
//! calls could have left them. `begin`, `goal` and `noted` check what they
//! are handed in the same way (`counts_hold`), so counts that do not load
//! start nothing, report nothing and are returned as they are.
//!
//! **What saved counts hold.** Nothing the plan determines: a window names
//! its goal, and its close is worked out from the goal's row.
//!
//! | field                                 | kind                       | on loading                                                    |
//! | ------------------------------------- | -------------------------- | ------------------------------------------------------------- |
//! | `plan`                                | names the plan they are for | equal to the plan's                                          |
//! | `now`                                 | free: the latest moment a change was made at | at or after every moment held             |
//! | `entries`                             | free                       | one per entry row                                             |
//! | `starts`, `last_start`                | free                       | at most `MAX_STARTS`; a last start exactly when started       |
//! | `open`                                | free                       | any                                                           |
//! | `said`                                | free: the open record's `started` note was taken | only while open and started             |
//! | `first_shown`                         | free                       | not before a first start                                      |
//! | `windows`: goal, opened, counted      | free                       | none before a first start; a goal of this entry; at most `MAX_WINDOWS` over all entries, with room left for the `after shown` ones of every record open and not yet shown |
//! | a window's close                      | determined by its goal     | worked out (`closes`), not kept                               |

use primer_plan::limits::MAX_STARTS;
use primer_plan::{EntryId, Plan, PlanName, RowId};

use crate::effect::NoteKind;
use crate::event::Moment;
use crate::fault::Fault;

/// One person's counts for one entry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EntryCounts {
    pub starts: u64,
    pub last_start: Option<Moment>,
    /// The moment the record of the last start first showed something.
    pub first_shown: Option<Moment>,
    /// Whether that record is open (provisional choice 4: one record of an
    /// entry at a time).
    pub open: bool,
    /// Whether the open record's `started` note has been taken: its start is
    /// counted. Never set with no record open.
    pub said: bool,
}

/// One person's counts for every entry of a plan, as plain data.
#[derive(Clone, Debug, PartialEq)]
pub struct Counts {
    pub plan: PlanName,
    /// The latest moment a change to them was made at.
    pub now: Option<Moment>,
    /// One per row of `entries`, in order.
    pub entries: Vec<EntryCounts>,
}

impl Counts {
    /// No entry started yet.
    pub fn new(plan: &Plan) -> Counts {
        Counts {
            plan: plan.name(),
            now: None,
            entries: vec![EntryCounts::default(); plan.tables().entries.len()],
        }
    }

    /// Check counts against their plan. Refused with `record.mismatch`,
    /// never repaired, when they break the table in this module's note.
    pub fn load(plan: &Plan, counts: Counts) -> Result<Counts, Fault> {
        if counts_hold(plan, &counts) {
            Ok(counts)
        } else {
            Err(Fault::mismatch())
        }
    }

    pub fn entry(&self, entry: EntryId) -> Option<&EntryCounts> {
        self.entries.get(entry.index())
    }

    /// Whether a record of any entry is open (provisional choice 4: one
    /// record of a program at a time).
    pub fn any_open(&self) -> bool {
        self.entries.iter().any(|e| e.open)
    }
}

/// A host's own task marks, one per row of `tasks`, in order: whether its
/// `when` held when this host last judged it with no record open
/// (`begin_at_rest` and `rested`). A task starts a record only when its
/// `when` holds and its mark is false, so one that stays true starts one
/// record. Kept by the host beside its counts and saved with its state,
/// never sent: the side of the entry a task `starts` through is the only
/// one that judges it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marks {
    pub held: Vec<bool>,
}

impl Marks {
    /// No task judged: every mark false, as on a new device.
    pub fn new(plan: &Plan) -> Marks {
        Marks {
            held: vec![false; plan.tables().tasks.len()],
        }
    }

    /// Check marks against their plan: one per task row. Refused with
    /// `record.mismatch`, never repaired.
    pub fn load(plan: &Plan, marks: Marks) -> Result<Marks, Fault> {
        if marks_hold(plan, &marks) {
            Ok(marks)
        } else {
            Err(Fault::mismatch())
        }
    }
}

/// The one place marks are checked: one per row of `tasks`.
pub(crate) fn marks_hold(plan: &Plan, marks: &Marks) -> bool {
    marks.held.len() == plan.tables().tasks.len()
}

/// Whether counts with no record open have room for one more start of an
/// entry whose counts are `held`: the same bound loading checks.
pub(crate) fn room_for_start(held: &EntryCounts) -> bool {
    held.starts < MAX_STARTS
}

/// The later of the counts' clock and `now`: the clock after a change made
/// at `now`.
pub(crate) fn later(clock: Option<Moment>, now: Moment) -> Option<Moment> {
    Some(clock.map_or(now, |clock| clock.max(now)))
}

/// The table in the module's note, the one place counts are checked: by
/// loading, and by `begin` and `noted` on what they are handed.
pub(crate) fn counts_hold(plan: &Plan, counts: &Counts) -> bool {
    let t = plan.tables();
    if counts.plan != plan.name() || counts.entries.len() != t.entries.len() {
        return false;
    }
    let by_now = |m: Moment| counts.now.is_some_and(|now| m <= now);
    for e in &counts.entries {
        if e.starts > MAX_STARTS {
            return false;
        }
        let started = e.starts > 0;
        if started != e.last_start.is_some() {
            return false;
        }
        if !started && e.first_shown.is_some() {
            return false;
        }
        // A `started` note taken is a start counted, of the record open.
        if e.said && !(e.open && started) {
            return false;
        }
        if !e.last_start.is_none_or(by_now) || !e.first_shown.is_none_or(by_now) {
            return false;
        }
    }
    true
}

/// The counts after `begin` starts a record of `entry` at `now`: the
/// record open, nothing counted. The start is counted when its `started`
/// note is taken ([`noted`]). `begin` has checked there is room.
pub(crate) fn opened(counts: &Counts, entry: EntryId, now: Moment) -> Counts {
    let mut after = counts.clone();
    after.now = later(counts.now, now);
    if let Some(e) = after.entries.get_mut(entry.index()) {
        e.open = true;
        e.said = false;
    }
    after
}

/// The open record's start counted at `now`: one more start, the last at
/// `now`, nothing shown yet, and its note taken. `None` when the counts
/// after would pass the bounds loading checks.
pub(crate) fn counted(plan: &Plan, counts: &Counts, entry: EntryId, now: Moment) -> Option<Counts> {
    let mut after = counts.clone();
    after.now = later(counts.now, now);
    let changed = after.entries.get_mut(entry.index())?;
    changed.starts = changed.starts.saturating_add(1);
    changed.last_start = Some(now);
    changed.first_shown = None;
    changed.said = true;
    counts_hold(plan, &after).then_some(after)
}

/// A record's note, made at `now`, taken into the counts for its entry,
/// while a record of that entry is open: `started` counts the start (one
/// more, the last at `now`, nothing shown yet), once for each record
/// opened; the first `shown` sets the moment first shown; `ended` marks
/// no record open.
pub fn noted(plan: &Plan, counts: &Counts, entry: EntryId, kind: NoteKind, now: Moment) -> Option<Counts> {
    if !counts_hold(plan, counts) {
        return None;
    }
    let e = counts.entries.get(entry.index())?;
    if !e.open {
        return None;
    }
    let mut after = match kind {
        NoteKind::Started if e.said => return None,
        NoteKind::Started => return counted(plan, counts, entry, now),
        // Shown once, and only after the record's start was counted.
        NoteKind::Shown if e.first_shown.is_some() || !e.said => return None,
        NoteKind::Shown => {
            let mut after = counts.clone();
            let changed = after.entries.get_mut(entry.index())?;
            changed.first_shown = Some(now);
            after
        }
        NoteKind::Ended => {
            let mut after = counts.clone();
            let changed = after.entries.get_mut(entry.index())?;
            changed.open = false;
            changed.said = false;
            after
        }
    };
    after.now = later(counts.now, now);
    Some(after)
}

/// The counts after a start's step ended its record `unstarted`: the record
/// is dropped, so no record of `entry` is open, and nothing is counted,
/// since that step made no `started` note. `None` when the counts do not
/// load or no record of `entry` is open.
pub fn unstarted(plan: &Plan, counts: &Counts, entry: EntryId) -> Option<Counts> {
    if !counts_hold(plan, counts) {
        return None;
    }
    if !counts.entries.get(entry.index())?.open {
        return None;
    }
    let mut after = counts.clone();
    let changed = after.entries.get_mut(entry.index())?;
    changed.open = false;
    changed.said = false;
    Some(after)
}
