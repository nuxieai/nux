//! The loader's check of time: where a value worked out from `now` may go.
//!
//! The machine marks such a value (`now`, `since`, `since` of a fact, and
//! what is worked out from them) with its offset from `now`, and works out
//! exactly when a comparison of it with a fixed value changes its answer by
//! time alone: the horizon that schedules the next wake. That holds for a
//! closed set of shapes, so the rule is:
//!
//! - A marked value may be added to, or have a fixed value taken from it;
//!   be wrapped in an optional or taken out of one; be kept in a local; be
//!   returned; or be compared with a fixed value. These keep the mark, or,
//!   for a comparison, give the exact moment the answer changes.
//! - What the machine trips on is refused everywhere: two marked values
//!   added, taken one from the other or compared; a marked value taken from
//!   a fixed one; a marked value multiplied, divided, negated or given to
//!   `since`.
//! - Any other use (putting it in a record or a list, a region's item,
//!   storing, sending, passing it, or any instruction that does not take a
//!   time) keeps the value but not that it changes with time. That is
//!   refused in a derive, in a condition (an exit's, a task's `when`, key
//!   or moment, a goal's) and in a read's `when` and arguments, where the
//!   horizon is needed (a value handed to a source as it is would keep the
//!   moment of one ask); an action's, an
//!   argument's, an entry's `if`'s and a component's (its own slots'
//!   starts, its own actions, its bindings and the values its routes give
//!   its props) values are read once, at the moment they run, so there it
//!   is allowed. Which is which is decided in one place
//!   (`load::Reference::time`), over the one list of bodies every check of
//!   code runs over (`load::bodies`).
//!
//! The check follows each body forward, as the stack check does, with one
//! bit per stack value: whether it may be marked on some path. Where paths
//! meet, the bits are joined. A local is marked if any store to it in the
//! body may be, worked out again until that settles (at most once per
//! local). A derive's reads are marked if its body may return a marked
//! value; derives are checked in row order, as each reads only earlier
//! ones. So a plan that loads never loses a mark where a horizon is needed,
//! and never trips the machine's time rule. Each distinct body is followed
//! once per round, and every instruction and every copy of the stack bits
//! is charged to the loader's work meter.

use crate::compact_map::EncodedMap;

use crate::ids::RowId;
use crate::instr::Instr;
use crate::load::{Among, Malformed, Meter, Owner, Problem, Reference, Time};
use crate::tables::Tables;

/// What following one body found.
#[derive(Clone, Copy, Default)]
struct TimeUse {
    /// The first use the machine would trip on.
    misused: Option<usize>,
    /// The first use that keeps a marked value but not its mark.
    dropped: Option<usize>,
    /// Whether the body may return a marked value.
    returns: bool,
}

impl TimeUse {
    fn misuse(&mut self, pc: usize) {
        self.misused.get_or_insert(pc);
    }

    fn drop_at(&mut self, pc: usize) {
        self.dropped.get_or_insert(pc);
    }
}

/// Run after every body has passed its own checks, so jumps, regions,
/// locals, derive reads and stack depths are known to be in order.
pub(crate) fn check_time(t: &Tables, bodies: &[Reference], meter: &mut Meter) -> Result<(), Malformed> {
    let mut found: EncodedMap<(u32, u32, u16), TimeUse> = EncodedMap::new();
    // The derives first, in row order (the list holds them so), since each
    // reads only earlier ones.
    let derives = bodies.iter().filter(|r| matches!(r.owner, Owner::Worked(Among::Derive(_))));
    let mut derive_marks: Vec<bool> = Vec::with_capacity(t.derives.len());
    for reference in derives {
        let used = check(t, reference, &derive_marks, &mut found, meter)?;
        derive_marks.push(used.returns);
    }
    for reference in bodies.iter().filter(|r| !matches!(r.owner, Owner::Worked(Among::Derive(_)))) {
        check(t, reference, &derive_marks, &mut found, meter)?;
    }
    Ok(())
}

fn check(
    t: &Tables,
    reference: &Reference,
    derive_marks: &[bool],
    found: &mut EncodedMap<(u32, u32, u16), TimeUse>,
    meter: &mut Meter,
) -> Result<TimeUse, Malformed> {
    let fail = |at: usize, problem: Problem| Malformed {
        table: reference.table,
        row: u32::try_from(reference.row).unwrap_or(u32::MAX),
        field: reference.field,
        at: Some(u32::try_from(at).unwrap_or(u32::MAX)),
        problem,
    };
    let code = reference.code;
    let key = (code.start, code.len, code.locals);
    let used = match found.get(&key) {
        Some(used) => *used,
        None => {
            let body = t.body(code).unwrap_or(&[]);
            let used = follow(body, derive_marks, meter).ok_or_else(|| fail(0, Problem::TooMuchWork))?;
            found.insert(key, used);
            used
        }
    };
    if let Some(at) = used.misused {
        return Err(fail(at, Problem::TimeMisused));
    }
    if reference.time() == Time::Horizon {
        if let Some(at) = used.dropped {
            return Err(fail(at, Problem::TimeDropped));
        }
    }
    Ok(used)
}

/// Follow a body until the locals it may mark settle: each round marks at
/// least one more, and there are at most 64.
fn follow(body: &[Instr], derive_marks: &[bool], meter: &mut Meter) -> Option<TimeUse> {
    let mut locals: u64 = 0;
    loop {
        let mut walker = Walker { body, derive_marks, locals, stored: 0, used: TimeUse::default(), meter: &mut *meter };
        let end = body.len();
        let returns = walker.block(0, end, Vec::new())?;
        let Walker { stored, mut used, .. } = walker;
        if stored & !locals == 0 {
            used.returns = returns;
            return Some(used);
        }
        locals |= stored;
    }
}

struct Walker<'a, 'm> {
    body: &'a [Instr],
    derive_marks: &'a [bool],
    /// The locals that may hold a marked value.
    locals: u64,
    /// The locals a marked value may be stored in, this round.
    stored: u64,
    used: TimeUse,
    meter: &'m mut Meter,
}

fn bit(index: u16) -> u64 {
    1u64.checked_shl(u32::from(index)).unwrap_or(0)
}

/// Join two paths' stack bits. The stack check made their depths equal.
fn join(a: Option<Vec<bool>>, b: Option<Vec<bool>>) -> Option<Vec<bool>> {
    match (a, b) {
        (Some(mut a), Some(b)) => {
            for (x, y) in a.iter_mut().zip(b) {
                *x |= y;
            }
            Some(a)
        }
        (a, None) => a,
        (None, b) => b,
    }
}

impl Walker<'_, '_> {
    /// Follow `lo..hi` from a stack of `entry`, returning whether what it
    /// ends with may be marked. `None` once the meter runs out.
    fn block(&mut self, lo: usize, hi: usize, entry: Vec<bool>) -> Option<bool> {
        let mut current = Some(entry);
        let mut pending: EncodedMap<usize, Vec<bool>> = EncodedMap::new();
        let mut ends = false;
        let mut pc = lo;
        while pc < hi {
            let arrived = pending.remove(&pc);
            let cost = current.as_ref().map_or(0, Vec::len).saturating_add(arrived.as_ref().map_or(0, Vec::len));
            if !self.meter.take(cost.saturating_add(1)) {
                return None;
            }
            let next = pc.saturating_add(1);
            let Some(mut stack) = join(current.take(), arrived) else {
                // No path reaches it.
                pc = next;
                continue;
            };
            let instr = *self.body.get(pc)?;
            match instr {
                Instr::Jump(target) => {
                    self.reach(&mut pending, target as usize, stack)?;
                    pc = next;
                    continue;
                }
                Instr::JumpIfFalse(target) => {
                    self.pop_dropping(&mut stack, 1, pc);
                    self.reach(&mut pending, target as usize, stack.clone())?;
                }
                Instr::JumpIfNone(target) => {
                    let marked = stack.pop().unwrap_or(false);
                    self.reach(&mut pending, target as usize, stack.clone())?;
                    stack.push(marked);
                }
                Instr::Return | Instr::EndRegion => {
                    ends |= stack.pop().unwrap_or(false);
                    pc = next;
                    continue;
                }
                Instr::Map { len, .. } | Instr::Filter { len, .. } => {
                    // The list is taken; each pass starts on an empty stack,
                    // and what the passes give is kept in a list.
                    self.pop_dropping(&mut stack, 1, pc);
                    let end = next.saturating_add(len as usize);
                    if self.block(next, end, Vec::new())? {
                        self.used.drop_at(end.saturating_sub(1));
                    }
                    stack.push(false);
                    current = Some(stack);
                    pc = end;
                    continue;
                }
                other => self.step(other, &mut stack, pc),
            }
            current = Some(stack);
            pc = next;
        }
        Some(ends)
    }

    fn reach(&mut self, pending: &mut EncodedMap<usize, Vec<bool>>, target: usize, stack: Vec<bool>) -> Option<()> {
        if !self.meter.take(stack.len()) {
            return None;
        }
        let joined = join(pending.remove(&target), Some(stack))?;
        pending.insert(target, joined);
        Some(())
    }

    /// Take `count` values; a marked one is dropped.
    fn pop_dropping(&mut self, stack: &mut Vec<bool>, count: u32, pc: usize) {
        for _ in 0..count {
            if stack.pop().unwrap_or(false) {
                self.used.drop_at(pc);
            }
        }
    }

    /// One instruction that falls through.
    fn step(&mut self, instr: Instr, stack: &mut Vec<bool>, pc: usize) {
        let pop = |stack: &mut Vec<bool>| stack.pop().unwrap_or(false);
        let pushed = match instr {
            Instr::Now | Instr::SinceFact(_) => true,
            Instr::Derive(derive) => self.derive_marks.get(derive.index()).copied().unwrap_or(false),
            Instr::Local(index) => self.locals & bit(index) != 0,
            Instr::SetLocal(index) => {
                if pop(stack) {
                    self.stored |= bit(index);
                }
                return;
            }
            Instr::Some | Instr::Unwrap => pop(stack),
            Instr::Since => {
                if pop(stack) {
                    self.used.misuse(pc);
                }
                true
            }
            Instr::Add | Instr::Subtract => {
                let b = pop(stack);
                let a = pop(stack);
                match (instr, a, b) {
                    (_, false, false) => false,
                    (Instr::Add, true, false) | (Instr::Add, false, true) | (Instr::Subtract, true, false) => true,
                    _ => {
                        self.used.misuse(pc);
                        false
                    }
                }
            }
            Instr::Multiply | Instr::Divide | Instr::Remainder => {
                let b = pop(stack);
                let a = pop(stack);
                if a || b {
                    self.used.misuse(pc);
                }
                false
            }
            Instr::Negate => {
                if pop(stack) {
                    self.used.misuse(pc);
                }
                false
            }
            Instr::Equal
            | Instr::NotEqual
            | Instr::Less
            | Instr::LessOrEqual
            | Instr::Greater
            | Instr::GreaterOrEqual => {
                let b = pop(stack);
                let a = pop(stack);
                if a && b {
                    self.used.misuse(pc);
                }
                false
            }
            other => {
                // Everything else takes no time: a marked operand is kept
                // as it is now, or is an operand of the wrong kind.
                let (pops, pushes) = other.stack_effect().unwrap_or((0, 0));
                self.pop_dropping(stack, pops, pc);
                for _ in 0..pushes {
                    stack.push(false);
                }
                return;
            }
        };
        stack.push(pushed);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]
mod tests {
    //! Every body kind the view added reaches the time check: one that
    //! compares two times worked out from `now` is refused at its own row.
    //! (The read check refuses `now` in all of them but a route's fill
    //! first, so these call the time check on its own.)
    use super::check_time;
    use crate::flow::{Does, Presentation};
    use crate::limits::MAX_PLAN_SIZE;
    use crate::load::{Meter, Problem, Table, bodies};
    use crate::tables::Tables;
    use crate::{Builder, Emitter};

    fn misuse(e: &mut Emitter) {
        e.now().now().equal();
    }

    /// A component `Card` with one row of each kind, the one named by
    /// `bad` misusing time.
    fn card(bad: Table) -> Tables {
        let mut b = Builder::new("app", "time", 1);
        let boolean = b.boolean();
        let card = b.component("Card");
        let shown = b.value_prop(card, "shown", boolean);
        let pick = |e: &mut Emitter, table: Table| {
            if bad == table {
                misuse(e);
            } else {
                e.boolean(true);
            }
        };
        b.own_slot(card, "open", boolean, |e| pick(e, Table::ComponentSlots));
        b.component_action(card, "toggle", &[], |e| {
            if bad == Table::ComponentActions {
                misuse(e);
                e.store_own(0);
            }
        });
        let heading = b.object(card, "heading");
        b.bind(card, heading, "visible", |e| pick(e, Table::Bindings));
        b.on(card, heading, "tap", &[], Does::Action(0), &[]);
        let leave = b.action("leave", &[("ok", boolean)], &[], |e| {
            e.exit();
        });
        b.handler(card, "press", &[], leave, &[&|e| pick(e, Table::Arguments)]);
        let route = b.route("card", card, Presentation::Push);
        b.fill_value(route, shown, |e| pick(e, Table::RouteProps));
        b.finish()
    }

    #[test]
    fn every_body_kind_of_the_view_passes_the_time_check() {
        let time = |t: &Tables| {
            let mut meter = Meter::new(MAX_PLAN_SIZE);
            let bodies = bodies(t, &mut meter).unwrap();
            check_time(t, &bodies, &mut meter)
        };
        time(&card(Table::Header)).unwrap();
        for (table, field) in [
            (Table::ComponentSlots, "start"),
            (Table::ComponentActions, "body"),
            (Table::Bindings, "value"),
            (Table::Arguments, "body"),
            (Table::RouteProps, "value"),
        ] {
            let m = time(&card(table)).expect_err(field);
            assert_eq!((m.table, m.row, m.field, m.problem), (table, 0, field, Problem::TimeMisused), "{m}");
        }
    }
}
