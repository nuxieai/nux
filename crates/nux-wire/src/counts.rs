//! One person's counts for a plan ([`Counts`], [`EntryCounts`])
//! and a host's task marks ([`Marks`]).

use nux_machine::{Counts, EntryCounts, Marks};
use primer_plan::limits::{MAX_PLAN_SIZE, MAX_TASKS};
use primer_plan::PlanName;

use crate::part::{read_moment_optional, write_moment_optional};
use crate::{Reader, WireError, Writer};

/// The fewest bytes an entry's counts take, and a mark takes.
pub(crate) const ENTRY_BYTES: usize = 8 + 1 + 1 + 1 + 1;
pub(crate) const MARK_BYTES: usize = 1;

pub(crate) fn write_counts(w: &mut Writer, counts: &Counts) -> Result<(), WireError> {
    let Counts { plan, now, entries } = counts;
    w.u64(plan.0);
    write_moment_optional(w, *now);
    w.list("entries", entries, MAX_PLAN_SIZE, write_entry)
}

pub(crate) fn read_counts(r: &mut Reader<'_>) -> Result<Counts, WireError> {
    let plan = PlanName(r.u64()?);
    let now = read_moment_optional(r)?;
    let entries = r.list("entries", MAX_PLAN_SIZE, ENTRY_BYTES, read_entry)?;
    Ok(Counts { plan, now, entries })
}

/// One entry's counts: its starts, the moment of the last start, the
/// moment that start first showed something, and whether its record is open
/// and its start said.
fn write_entry(w: &mut Writer, entry: &EntryCounts) -> Result<(), WireError> {
    let EntryCounts {
        starts,
        last_start,
        first_shown,
        open,
        said,
    } = entry;
    w.u64(*starts);
    write_moment_optional(w, *last_start);
    write_moment_optional(w, *first_shown);
    w.flag(*open);
    w.flag(*said);
    Ok(())
}

fn read_entry(r: &mut Reader<'_>) -> Result<EntryCounts, WireError> {
    let starts = r.u64()?;
    let last_start = read_moment_optional(r)?;
    let first_shown = read_moment_optional(r)?;
    let open = r.flag()?;
    let said = r.flag()?;
    Ok(EntryCounts {
        starts,
        last_start,
        first_shown,
        open,
        said,
    })
}

/// The marks: one yes or no per task, in order.
pub(crate) fn write_marks(w: &mut Writer, marks: &Marks) -> Result<(), WireError> {
    let Marks { held } = marks;
    w.list("marks", held, MAX_TASKS, |w, mark| {
        w.flag(*mark);
        Ok(())
    })
}

pub(crate) fn read_marks(r: &mut Reader<'_>) -> Result<Marks, WireError> {
    let held = r.list("marks", MAX_TASKS, MARK_BYTES, Reader::flag)?;
    Ok(Marks { held })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;

    fn bytes(write: impl FnOnce(&mut Writer) -> Result<(), WireError>) -> usize {
        let mut w = crate::writer(Kind::Value);
        assert_eq!(write(&mut w), Ok(()));
        w.finish().len().saturating_sub(crate::HEADER_LEN)
    }

    /// The fewest bytes of an entry and a mark are what their
    /// emptiest forms write.
    #[test]
    fn the_fewest_bytes_are_the_emptiest_forms() {
        assert_eq!(bytes(|w| write_entry(w, &EntryCounts::default())), ENTRY_BYTES);
        assert_eq!(bytes(|w| write_marks(w, &Marks { held: vec![false] })), 4 + MARK_BYTES);
    }
}
