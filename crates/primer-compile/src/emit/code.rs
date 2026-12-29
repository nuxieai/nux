//! One body of code, written before the row that holds it.
//!
//! The emitter works out a body while it may still add rows (a type, a
//! value the host hands in, an extern), which the builder's own body
//! writer cannot do while it holds the builder. So a body is written here
//! first, as a list of [`Op`]s, and copied into the plan when its row is
//! made ([`Code::replay`]). What a body adds to the plan's pools, its text
//! and its constants, is added as it is copied, after the row's name, as
//! a body written through the builder would add them.

use std::cell::RefCell;
use std::collections::BTreeMap;

use primer_plan::limits::{MAX_LOCALS, MAX_MUTATIONS, MAX_NESTING, MAX_OUT, MAX_PRESENTED, MAX_REQUESTS, MAX_SENDS, MAX_STACK, MAX_VALUE_DEPTH};
use primer_plan::{Emitter, ExternId, Instr, Measure, Mode, MutationId, RouterOp, StrId, Value};

use super::typing::{self, Holds, Untyped};
use crate::check::meter::Meter;
use crate::checked::{Checked, TaggedEnumId, Ty};
use crate::refusals::{ACTION_PER_RUN, Kind, LIMIT_PER_RUN};

/// One instruction, or one the builder writes for the emitter because it
/// adds to a pool or a table.
///
/// A text is held by reference to where the program writes it, never
/// copied: a literal is the one leaf of a program whose size no limit
/// bounds, and code worked out in place writes the same literal once for
/// each read.
#[derive(Debug, Clone)]
pub(super) enum Op<'p> {
    I(Instr),
    /// A text, from the string pool.
    Text(&'p str),
    /// A constant, added to the data pool.
    Const(Value),
    /// A record of `args` values, then a send of `ext` whose answer lands
    /// in `mutation`: two instructions.
    SendInto { ext: ExternId, mutation: MutationId, args: u16 },
    /// A record of `args` values, then a told send of `ext`: two
    /// instructions.
    Send { ext: ExternId, args: u16 },
    /// Fires an animator trigger on `object` by its string name: one instruction.
    Fire { object: primer_plan::ObjectId, trigger: &'p str },
}

impl Op<'_> {
    /// How many instructions it is.
    fn len(&self) -> u32 {
        match self {
            Op::I(_) | Op::Text(_) | Op::Const(_) | Op::Fire { .. } => 1,
            Op::SendInto { .. } | Op::Send { .. } => 2,
        }
    }
}

/// A place in a body a jump goes to.
#[derive(Debug, Clone, Copy)]
pub(super) struct Label(usize);

/// Why a body could not be written: it passes one of the plan's limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Past {
    Locals,
    Nesting,
    Stack,
}

/// What the machine counts over one run of a body, as the most any path
/// to a place in the code has made: each is checked by the machine as the
/// run goes, and one past its limit trips the run.
///
/// The counts start at 0, the least the machine starts a run with (a
/// record presents no routes, holds no calls and no sends), and each
/// changes as the machine changes it, so a count past its limit here is a
/// run the machine trips on whatever the record holds. Each count but
/// the sends held is one number every change to it keeps in order, so
/// the most of it over the paths that meet is the most any one of them
/// reaches after. The sends held are a sum over mutations, so where paths
/// meet each mutation is taken to hold the most it holds on any of them:
/// the sum is then at least what any one path holds, and a run that
/// could hold too many on some path is never taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Runs {
    /// Calls of an action prop: the machine takes one a run of a
    /// component's action (`OwnStores.call`).
    props: u32,
    /// Requests: a change of the router, `exit`, a send into a mutation,
    /// a send, `none` assigned to a mutation, `refresh` (`MAX_REQUESTS`).
    requests: u32,
    /// Sends (`MAX_SENDS`).
    sends: u32,
    /// Routes presented, as the machine works it out from none: `push` and
    /// `go` add one, `replace` makes it at least one, `back` takes one,
    /// `empty` makes it none, `open` makes it its route's chain
    /// (`MAX_PRESENTED`).
    presented: u32,
    /// Sends out or waiting in each of the root's mutations, by its row,
    /// as the machine works them out from none: a send into a `queue` or
    /// a `parallel` mutation adds one, a send into one that keeps the
    /// newest leaves the one it makes, and `none` assigned lets go of
    /// those out, all of a `newest` or `parallel` one's and the one a
    /// `queue` has out. Their sum is held to `MAX_OUT` ([`Runs::out`]).
    held: [u16; MAX_MUTATIONS as usize],
}

impl Default for Runs {
    fn default() -> Runs {
        Runs { props: 0, requests: 0, sends: 0, presented: 0, held: [0; MAX_MUTATIONS as usize] }
    }
}

impl Runs {
    /// The most of each, over two paths that meet: for the sends held,
    /// the most of each mutation's.
    fn join(self, other: Runs) -> Runs {
        let mut held = self.held;
        for (held, other) in held.iter_mut().zip(other.held) { // unmetered: one a mutation the plan may hold
            *held = (*held).max(other);
        }
        Runs {
            props: self.props.max(other.props),
            requests: self.requests.max(other.requests),
            sends: self.sends.max(other.sends),
            presented: self.presented.max(other.presented),
            held,
        }
    }

    /// A send into `mutation`, which does what `mode` says with a second.
    fn send_into(&mut self, mutation: MutationId, mode: Mode) {
        let Some(held) = usize::try_from(mutation.0).ok().and_then(|at| self.held.get_mut(at)) else { return };
        *held = match mode {
            Mode::Drop | Mode::Newest => 1,
            Mode::Queue | Mode::Parallel => held.saturating_add(1),
        };
    }

    /// `none` assigned to `mutation`, which does what `mode` says with a
    /// second: the sends out in it let go. A `queue` has at most one out,
    /// as its sends are made one at a time, and keeps those waiting.
    fn clear(&mut self, mutation: MutationId, mode: Mode) {
        let Some(held) = usize::try_from(mutation.0).ok().and_then(|at| self.held.get_mut(at)) else { return };
        *held = match mode {
            Mode::Drop | Mode::Newest | Mode::Parallel => 0,
            Mode::Queue => held.saturating_sub(1),
        };
    }

    /// The sends out or waiting in all the root's mutations.
    fn out(&self) -> u32 {
        self.held.iter().map(|held| u32::from(*held)).sum() // unmetered: one a mutation the plan may hold
    }

    /// The first count past what the machine takes in one run.
    /// A second call of an action prop is past the language's rule
    /// (`action.per_run`); every other count is past a limit of the
    /// machine's (`limit.per_run`).
    fn past(self) -> Option<(Kind, &'static str, u32, u32)> {
        if self.props > 1 {
            Some((ACTION_PER_RUN, "call of an action prop", self.props, 1))
        } else if self.requests > MAX_REQUESTS {
            Some((
                LIMIT_PER_RUN,
                "requests (changes to the router, `exit`, sends, mutations cleared and resources refreshed)",
                self.requests,
                MAX_REQUESTS,
            ))
        } else if self.sends > MAX_SENDS {
            Some((LIMIT_PER_RUN, "sends", self.sends, MAX_SENDS))
        } else if self.out() > MAX_OUT {
            Some((LIMIT_PER_RUN, "sends out or waiting in its mutations at once", self.out(), MAX_OUT))
        } else if self.presented > MAX_PRESENTED {
            Some((LIMIT_PER_RUN, "pages presented at once", self.presented, MAX_PRESENTED))
        } else {
            None
        }
    }
}

/// What the count of an instruction needs beyond the instruction
/// ([`Code::ran_with`]): the mode of the mutation a send goes into or a
/// clear empties, or how many pages an `open` puts up.
#[derive(Debug, Clone, Copy)]
enum With {
    Nothing,
    Mode(Mode),
    Chain(u32),
}

/// What holds on one path to where the next instruction lands: the type
/// of each value on the stack, whether each may change with time
/// ([`Code::time`]), the locals set on every path here, and what the run has
/// counted ([`Runs`]). Two paths that meet must hold one stack; a value
/// changes with time where it may on either, the locals set are those set
/// on both, and the counts the most of either. So one pass over the code,
/// joining at each label, finds what every path holds, in work linear in
/// the code: the stack is bounded by `MAX_STACK`, the locals by
/// `MAX_LOCALS` (64, one bit each), and the counts by `MAX_MUTATIONS`.
#[derive(Debug, Clone, PartialEq)]
struct Path {
    stack: Vec<Ty>,
    timed: Vec<bool>,
    set: u64,
    runs: Runs,
    /// Locals currently narrowed to a specific verified tagged-enum variant
    /// `(enum_id, variant_index)` inside a `match` / `if case` branch.
    narrow_locals: BTreeMap<u16, (TaggedEnumId, usize)>,
}

impl Path {
    fn start() -> Path {
        Path { stack: Vec::new(), timed: Vec::new(), set: 0, runs: Runs::default(), narrow_locals: BTreeMap::new() }
    }

    fn bit(local: u16) -> u64 {
        1u64.checked_shl(u32::from(local)).unwrap_or(0)
    }
}

/// A body being written, and the plan type of each value it holds as it
/// is written ([`super::typing`]): every instruction goes through that
/// layer as it is added, and the first one the machine would not take is
/// kept ([`Code::untyped`]). What the machine holds over a whole run of
/// the body (one call of an action prop, a local set before it is read,
/// the counts it limits) is followed path by path ([`Path`]).
pub(super) struct Code<'p> {
    program: &'p Checked,
    meter: &'p Meter,
    ops: Vec<Op<'p>>,
    /// Instructions so far: where the next one lands.
    len: u32,
    locals: u16,
    /// Each label's place once placed.
    places: Vec<Option<u32>>,
    /// Each jump written, by its op, and where it goes.
    jumps: Vec<(usize, Label)>,
    /// How deeply `map` regions nest where the next instruction lands.
    nesting: u32,
    /// What holds on the paths to where the next instruction lands, or
    /// `None` after a jump, until a label some jump reaches is placed.
    path: Option<Path>,
    /// What holds on the paths to each label, from the jumps to it.
    arrives: Vec<Option<Path>>,
    /// What each local holds once set.
    local_types: Vec<Option<Ty>>,
    /// Each open region: how deep the stack is below it.
    regions: Vec<usize>,
    /// The first instruction the machine would not take.
    untyped: Option<Untyped>,
    /// Whether the row this body is written for is read again as time
    /// passes, so a value worked out from `since` must keep that it
    /// changes with time ([`Code::time`]).
    watched: bool,
    /// The locals a value that changes with time is set to.
    timed_locals: u64,
    /// Whether the body reads the clock: `since`, or a derive row that is
    /// a length of time from it ([`Code::reads_clock`]).
    clock: bool,
}

impl<'p> Code<'p> {
    pub(super) fn new(program: &'p Checked, meter: &'p Meter) -> Self {
        Self {
            program,
            meter,
            ops: Vec::new(),
            len: 0,
            locals: 0,
            places: Vec::new(),
            jumps: Vec::new(),
            nesting: 0,
            path: Some(Path::start()),
            arrives: Vec::new(),
            local_types: Vec::new(),
            regions: Vec::new(),
            untyped: None,
            watched: false,
            timed_locals: 0,
            clock: false,
        }
    }

    /// Marks the body as one read again as time passes: a derive's, a
    /// condition's (an exit's, a task's `when` or key, a goal's), or a
    /// resource's `when` or what it asks with.
    pub(super) fn watch(&mut self) {
        self.watched = true;
    }

    /// Whether the value on top of the stack may change with time: what a
    /// derive row's body gives, which a read of the row gives in turn.
    pub(super) fn top_timed(&self) -> bool {
        self.path.as_ref().and_then(|path| path.timed.last()).copied().unwrap_or(false)
    }

    /// Whether the body reads the clock: `since` of a moment or a fact, or
    /// a derive row whose value changes with time. Such a body gives a value
    /// that is only right at the moment it runs, compared or not.
    pub(super) fn reads_clock(&self) -> bool {
        self.clock
    }

    /// A use the machine trips on, kept as the mistake.
    fn combined(&mut self) {
        self.untyped.get_or_insert(Untyped::Time { combined: true });
    }

    /// A value that changes with time used as it is now: kept as the
    /// mistake where the body is read again as time passes.
    fn kept(&mut self) {
        if self.watched {
            self.untyped.get_or_insert(Untyped::Time { combined: false });
        }
    }

    /// Takes `count` values' marks of time; one that changes with time is
    /// kept as it is now.
    fn take_timed(&mut self, count: usize) {
        let Some(path) = self.path.as_mut() else { return };
        let from = path.timed.len().saturating_sub(count);
        let kept = path.timed.split_off(from).contains(&true);
        if kept {
            self.kept();
        }
    }

    /// The loader's rule of time (`primer-plan`, `load_time`), followed as the
    /// code is written, so no plan the emitter makes is refused for it. A
    /// value worked out from `since` changes with time: the machine works out
    /// exactly when a comparison of it with a fixed value changes its answer,
    /// for a closed set of uses. It may have a fixed length of time added to it
    /// or taken from it, be wrapped in an optional or taken out of one, be kept
    /// in a local, be returned, or be compared with a fixed value. Two of them
    /// added, taken one from the other or compared, one taken from a fixed
    /// value, or one multiplied, divided or negated, is a use the machine
    /// trips on ([`Untyped::Time`], `combined`). Any other use keeps the value
    /// of one moment; where the body is read again as time passes
    /// ([`Code::watch`]) that would go stale, and is refused too.
    ///
    /// This is what `instr` does to whether each value changes with time.
    /// `timed` is whether a read of a derive row gives such a value.
    fn time(&mut self, instr: &Instr, timed: bool) {
        if matches!(instr, Instr::Now | Instr::Since | Instr::SinceFact(_)) || (timed && matches!(instr, Instr::Derive(_))) {
            self.clock = true;
        }
        let locals = self.timed_locals;
        let Some(path) = self.path.as_mut() else { return };
        let stack = &mut path.timed;
        let pop = |stack: &mut Vec<bool>| stack.pop().unwrap_or(false);
        let mut combined = false;
        let mut kept = false;
        let mut stored = None;
        let pushed = match instr {
            Instr::Now | Instr::SinceFact(_) => Some(true),
            Instr::Derive(_) => Some(timed),
            Instr::Local(local) => Some(locals & Path::bit(*local) != 0),
            Instr::SetLocal(local) => {
                if pop(stack) {
                    stored = Some(*local);
                }
                None
            }
            Instr::Some | Instr::Unwrap => Some(pop(stack)),
            Instr::Since => {
                combined = pop(stack);
                Some(true)
            }
            Instr::Add | Instr::Subtract => {
                let right = pop(stack);
                let left = pop(stack);
                match (left, right) {
                    (false, false) => Some(false),
                    (true, false) | (false, true) if matches!(instr, Instr::Add) => Some(true),
                    (true, false) => Some(true),
                    _ => {
                        combined = true;
                        Some(false)
                    }
                }
            }
            Instr::Multiply | Instr::Divide | Instr::Remainder => {
                let right = pop(stack);
                let left = pop(stack);
                combined = left || right;
                Some(false)
            }
            Instr::Negate => {
                combined = pop(stack);
                Some(false)
            }
            Instr::Equal | Instr::NotEqual | Instr::Less | Instr::LessOrEqual | Instr::Greater | Instr::GreaterOrEqual => {
                let right = pop(stack);
                let left = pop(stack);
                combined = left && right;
                Some(false)
            }
            other => {
                let (pops, pushes) = other.stack_effect().unwrap_or((0, 0));
                for _ in 0..pops { // unmetered: an instruction's operands, at most MAX_STACK
                    kept |= pop(stack);
                }
                for _ in 0..pushes { // unmetered: as above
                    stack.push(false);
                }
                None
            }
        };
        if let Some(timed) = pushed {
            stack.push(timed);
        }
        if let Some(local) = stored {
            self.timed_locals |= Path::bit(local);
        }
        if combined {
            self.combined();
        }
        if kept {
            self.kept();
        }
    }

    fn add(&mut self, op: Op<'p>) {
        self.measured_all();
        self.len = self.len.saturating_add(op.len());
        self.ops.push(op);
    }

    /// In a build with debug assertions, the proof that every value this
    /// code holds was held to the machine's bound where it was made: while
    /// the code so far is one the machine takes, no value on the stack and
    /// in no local is more than [`MAX_VALUE_DEPTH`] levels deep. A value
    /// made deeper by a place that did not measure it, which the machine
    /// would trip on, is the emitter's fault, so every program the tests
    /// compile shows it. Not run in a build without them: it is the same
    /// count the typing layer made.
    fn measured_all(&mut self) {
        if !cfg!(debug_assertions) || self.untyped.is_some() {
            return;
        }
        let program = self.program;
        let held = self.path.iter().flat_map(|path| &path.stack).chain(self.local_types.iter().flatten()); // unmetered: at most MAX_STACK and MAX_LOCALS, only with debug assertions
        let deepest = held.map(|ty| program.depth(ty)).max().unwrap_or(0);
        if deepest > MAX_VALUE_DEPTH {
            self.untyped = Some(Untyped::Fault(format!("a value {deepest} levels deep held where nothing measured it, and a value is at most {MAX_VALUE_DEPTH} levels deep")));
        }
    }

    /// The path, where code is reached; a mistake kept when it is not.
    fn reached_path(&mut self) -> Option<&mut Path> {
        if self.untyped.is_some() {
            return None;
        }
        if self.path.is_none() {
            self.untyped = Some(Untyped::Fault("code written where no path reaches".to_string()));
        }
        self.path.as_mut()
    }

    /// The stack, where code is reached; a mistake kept when it is not.
    fn reached(&mut self) -> Option<&mut Vec<Ty>> {
        self.reached_path().map(|path| &mut path.stack)
    }

    /// Types `instr` ([`typing::apply`]) and follows what it does to the
    /// run ([`Code::ran`]), keeping the first mistake.
    fn typed(&mut self, instr: &Instr, hint: Option<&Ty>) {
        self.typed_timed(instr, hint, false);
    }

    /// As [`Code::typed`], where a read of a derive row gives a value that
    /// changes with time when `timed` says.
    fn typed_timed(&mut self, instr: &Instr, hint: Option<&Ty>, timed: bool) {
        self.typed_only(instr, hint, timed);
        self.ran(instr);
    }

    /// What [`Code::typed_timed`] works out of `instr`'s values, without
    /// what it does to the run ([`Code::ran`]).
    fn typed_only(&mut self, instr: &Instr, hint: Option<&Ty>, timed: bool) {
        self.typed_holding(instr, hint, timed, None);
    }

    /// [`Code::typed_only`], where the value `instr` leaves is held one
    /// level deeper than its type at the place `holds` names: a value too
    /// deep is refused as that place's.
    fn typed_holding(&mut self, instr: &Instr, hint: Option<&Ty>, timed: bool, holds: Option<Holds<'_>>) {
        let program = self.program;
        let mut locals = core::mem::take(&mut self.local_types);
        if let Some(stack) = self.reached() {
            match typing::apply(program, instr, hint, stack, &mut locals) {
                Ok(()) => {}
                Err(Untyped::TooDeep { levels, holds: None }) => self.untyped = Some(Untyped::TooDeep { levels, holds: holds.map(Holds::kept) }),
                Err(untyped) => self.untyped = Some(untyped),
            }
        }
        self.local_types = locals;
        if self.untyped.is_none() {
            self.time(instr, timed);
        }
    }

    /// What `instr` does to the run on this path: a local set, or read
    /// only where every path has set it; a call of an action prop, a
    /// request, a send, routes presented, sends held in a mutation, each
    /// counted, and the first past what one run takes kept as a mistake
    /// ([`Untyped::PerRun`]). None of these is made inside a `map` region,
    /// where the machine takes none.
    fn ran(&mut self, instr: &Instr) {
        self.ran_with(instr, With::Nothing);
    }

    /// [`Self::ran`], for a send into a mutation of `mode`.
    fn ran_into(&mut self, instr: &Instr, mode: Option<Mode>) {
        self.ran_with(instr, mode.map_or(With::Nothing, With::Mode));
    }

    /// [`Self::ran`], with what the count of `instr` needs beyond it
    /// ([`With`]).
    fn ran_with(&mut self, instr: &Instr, with: With) {
        let nested = self.nesting > 0;
        let mode = match with {
            With::Mode(mode) => Some(mode),
            With::Nothing | With::Chain(_) => None,
        };
        let chain = match with {
            With::Chain(chain) => Some(chain),
            With::Nothing | With::Mode(_) => None,
        };
        // An `open` written with no chain to count, which no place does.
        let mut unchained = false;
        let Some(path) = self.reached_path() else { return };
        let runs = &mut path.runs;
        let request = |runs: &mut Runs| runs.requests = runs.requests.saturating_add(1);
        match instr {
            Instr::SetLocal(local) => {
                path.set |= Path::bit(*local);
                path.narrow_locals.remove(local);
                return;
            }
            Instr::Local(local) => {
                if path.set & Path::bit(*local) == 0 {
                    self.untyped = Some(Untyped::Fault(format!("local {local} read on a path that has not set it")));
                }
                return;
            }
            Instr::CallProp(_) => runs.props = runs.props.saturating_add(1),
            // The plan's instructions of the old routes: never written
            // since the router form.
            Instr::Go { .. } | Instr::Back | Instr::Dismiss => {
                self.untyped = Some(Untyped::Fault("an instruction of the old routes, never written since the router form".to_string()));
                return;
            }
            Instr::Router(RouterOp::Push | RouterOp::Go) => {
                request(runs);
                runs.presented = runs.presented.saturating_add(1);
            }
            Instr::Router(RouterOp::Replace) => {
                request(runs);
                runs.presented = runs.presented.max(1);
            }
            Instr::Router(RouterOp::Back) => {
                request(runs);
                runs.presented = runs.presented.saturating_sub(1);
            }
            Instr::Router(RouterOp::Empty) => {
                request(runs);
                runs.presented = 0;
            }
            // `open` leaves the stack its route's chain, however many
            // were showing.
            Instr::Router(RouterOp::Open) => {
                request(runs);
                match chain {
                    Some(chain) => runs.presented = chain,
                    None => unchained = true,
                }
            }
            // A call's answer is a request, as `exit` is.
            Instr::Exit | Instr::Answer => request(runs),
            Instr::SendInto { mutation, .. } => {
                request(runs);
                if let Some(mode) = mode {
                    runs.send_into(*mutation, mode);
                }
            }
            Instr::ClearMutation(mutation) => {
                request(runs);
                if let Some(mode) = mode {
                    runs.clear(*mutation, mode);
                }
            }
            Instr::Send(_) => {
                request(runs);
                runs.sends = runs.sends.saturating_add(1);
            }
            Instr::Refresh(_) => request(runs),
            _ => return,
        }
        let past = path.runs.past();
        if unchained {
            self.untyped = Some(Untyped::Fault("`open` written with no chain to count".to_string()));
        } else if nested {
            self.untyped = Some(Untyped::Fault("a request or a call of an action prop inside a `map` region".to_string()));
        } else if let Some((kind, what, observed, most)) = past {
            self.untyped = Some(Untyped::PerRun { kind, what, observed, most });
        }
    }

    /// An instruction whose operands alone decide what it gives.
    pub(super) fn i(&mut self, instr: Instr) {
        self.typed(&instr, None);
        self.add(Op::I(instr));
    }

    /// `none` assigned to `mutation`, which does what `mode` says with a
    /// second send.
    pub(super) fn clear_mutation(&mut self, mutation: MutationId, mode: Mode) {
        let instr = Instr::ClearMutation(mutation);
        self.typed_only(&instr, None, false);
        self.ran_into(&instr, Some(mode));
        self.add(Op::I(instr));
    }

    /// `open`, of a place whose route's chain is `chain` pages long
    /// ([`crate::checked::RouterDecl::chain`]): the stack it leaves holds
    /// that many.
    pub(super) fn router_open(&mut self, chain: u32) {
        let instr = Instr::Router(RouterOp::Open);
        self.typed_only(&instr, None, false);
        self.ran_with(&instr, With::Chain(chain));
        self.add(Op::I(instr));
    }

    /// `refresh` of a resource that asks a source: a request.
    pub(super) fn refresh(&mut self, read: primer_plan::ReadId) {
        let instr = Instr::Refresh(read);
        self.typed_only(&instr, None, false);
        self.ran(&instr);
        self.add(Op::I(instr));
    }

    /// `fire <trigger>` inside a component action: fires an animator trigger on `object`.
    pub(super) fn fire(&mut self, object: primer_plan::ObjectId, trigger: &'p str) {
        let instr = Instr::Fire { object, trigger: primer_plan::StrId(0) };
        self.typed_only(&instr, None, false);
        self.add(Op::Fire { object, trigger });
    }

    /// `haptic <preset> [intensity=<num>]` inside a client or component action.
    pub(super) fn haptic(&mut self, has_intensity: bool) {
        let instr = Instr::Haptic { has_intensity };
        self.typed_only(&instr, None, false);
        self.add(Op::I(instr));
    }

    /// The values a resource asks its source `source` with, its declared
    /// values on the stack: the plan's body makes the record of them.
    pub(super) fn asks_with(&mut self, source: &str, declared: &[&Ty]) {
        self.hand(declared, source, "a source");
    }

    /// An instruction that reads a row or makes a value of the type `ty`
    /// names: a read, `none`, an enum value, a record or a list, a store.
    pub(super) fn of(&mut self, instr: Instr, ty: &Ty) {
        self.typed(&instr, Some(ty));
        self.add(Op::I(instr));
    }

    /// [`Code::of`], for a read the machine gives one level deeper than
    /// the value read, at the place `holds` names: an answer inside its
    /// `some`, a value the host hands in inside its own.
    pub(super) fn of_held(&mut self, instr: Instr, ty: &Ty, holds: Holds<'_>) {
        self.typed_holding(&instr, Some(ty), false, Some(holds));
        self.ran(&instr);
        self.add(Op::I(instr));
    }

    /// The value on top of the stack read as a value of the type `ty`,
    /// which the plan holds as the same value: an entry read as its
    /// `params`. Writes nothing.
    pub(super) fn retype(&mut self, ty: &Ty) {
        if let Some(stack) = self.reached() {
            if let Some(top) = stack.last_mut() {
                *top = ty.clone();
            }
        }
    }

    /// A read of the derive row `derive`, of the type `ty`, which gives a
    /// value that changes with time when its body does (`timed`).
    pub(super) fn derive(&mut self, derive: primer_plan::DeriveId, ty: &Ty, timed: bool) {
        let instr = Instr::Derive(derive);
        self.typed_timed(&instr, Some(ty), timed);
        self.add(Op::I(instr));
    }

    /// Constructs a tagged-enum value for `(of, variant)` from the tag `Text`
    /// and its payload field values on top of the stack, statically verifying
    /// every slot against the variant's declared payload types before emitting
    /// `Instr::Record(1 + arity)`.
    pub(super) fn make_variant(&mut self, of: TaggedEnumId, variant: usize) {
        let program = self.program;
        let Some(declared) = program.tagged_enums.get(of.0).and_then(|info| info.variants.get(variant)) else {
            self.untyped.get_or_insert(Untyped::Fault("a tagged-enum variant that is not declared".to_string()));
            return;
        };
        let total = declared.fields.len().saturating_add(1);
        let Ok(count) = Self::count(total) else {
            self.untyped.get_or_insert(Untyped::Fault("tagged-enum variant exceeds stack limit".to_string()));
            return;
        };
        self.meter.charge(total);
        let mut expected: Vec<&Ty> = Vec::with_capacity(total); // unmetered: charged above
        expected.push(&Ty::Text);
        for field in self.meter.each(&declared.fields) {
            expected.push(&field.ty);
        }
        let Some(stack) = self.reached() else { return };
        let stack_len = stack.len();
        let Some(from) = stack_len.checked_sub(total) else {
            self.untyped.get_or_insert(Untyped::Fault(format!("`Record({count})` takes {total} values from a stack of {stack_len}")));
            return;
        };
        let taken = stack.split_off(from);
        if let Err(untyped) = typing::each_is(&taken, &expected, "Record") {
            self.untyped.get_or_insert(untyped);
            return;
        }
        self.take_timed(total);
        let result_ty = Ty::TaggedEnum(of);
        if let Err(untyped) = typing::measured(program, &result_ty) {
            self.untyped.get_or_insert(untyped);
            return;
        }
        if let Some(path) = self.path.as_mut() {
            path.stack.push(result_ty);
            path.timed.push(false);
        }
        self.add(Op::I(Instr::Record(count)));
    }

    /// Marks `local` as statically narrowed to `(of, variant)` on the active
    /// path (after a verified tag check or exhaustive fallback arm).
    pub(super) fn narrow_local(&mut self, local: u16, of: TaggedEnumId, variant: usize) {
        let program = self.program;
        let valid_variant = program
            .tagged_enums
            .get(of.0)
            .is_some_and(|info| variant < info.variants.len());
        if !valid_variant {
            self.untyped.get_or_insert(Untyped::Fault("narrowed tagged-enum variant out of bounds".to_string()));
            return;
        }
        let held = self.local_types.get(usize::from(local)).and_then(Option::as_ref);
        if held != Some(&Ty::TaggedEnum(of)) {
            self.untyped.get_or_insert(Untyped::Fault(format!("narrowed local {local} does not hold tagged enum {of:?}")));
            return;
        }
        if let Some(path) = self.reached_path() {
            if path.set & Path::bit(local) == 0 {
                self.untyped.get_or_insert(Untyped::Fault(format!("narrowed local {local} is not set on this path")));
                return;
            }
            path.narrow_locals.insert(local, (of, variant));
        }
    }

    /// Clears any narrowed-variant assumption on `local`.
    pub(super) fn clear_narrow_local(&mut self, local: u16) {
        if let Some(path) = self.path.as_mut() {
            path.narrow_locals.remove(&local);
        }
    }

    /// Reads payload field `field_index` (`0..variant.fields.len()`) from a
    /// local statically narrowed to a specific tagged-enum variant, emitting
    /// `Local(local); Field(1 + field_index)` verified against the variant's
    /// declared payload type.
    pub(super) fn variant_field(&mut self, local: u16, field_index: usize) {
        let program = self.program;
        let Some(path) = self.reached_path() else { return };
        if path.set & Path::bit(local) == 0 {
            self.untyped.get_or_insert(Untyped::Fault(format!("local {local} read before it is set")));
            return;
        }
        let Some(&(of, variant)) = path.narrow_locals.get(&local) else {
            self.untyped.get_or_insert(Untyped::Fault(format!(
                "tagged-enum payload field {field_index} read from unnarrowed local {local}"
            )));
            return;
        };
        let Some(field_ty) = program
            .tagged_enums
            .get(of.0)
            .and_then(|info| info.variants.get(variant))
            .and_then(|v| v.fields.get(field_index))
            .map(|f| f.ty.clone())
        else {
            self.untyped.get_or_insert(Untyped::Fault(format!(
                "payload field {field_index} out of bounds for tagged enum {of:?} variant {variant}"
            )));
            return;
        };
        let Ok(slot_idx) = u16::try_from(field_index.saturating_add(1)) else {
            self.untyped.get_or_insert(Untyped::Fault("payload field index exceeds u16".to_string()));
            return;
        };
        if let Err(untyped) = typing::measured(program, &field_ty) {
            self.untyped.get_or_insert(untyped);
            return;
        }
        let local_timed = self.timed_locals & Path::bit(local) != 0;
        if local_timed {
            self.kept();
        }
        if let Some(path) = self.path.as_mut() {
            path.stack.push(field_ty);
            path.timed.push(false);
        }
        self.add(Op::I(Instr::Local(local)));
        self.add(Op::I(Instr::Field(slot_idx)));
    }

    /// A text, from the string pool.
    pub(super) fn text(&mut self, text: &'p str) {
        if let Some(path) = self.reached_path() {
            path.stack.push(Ty::Text);
            path.timed.push(false);
        }
        self.add(Op::Text(text));
    }

    /// An enum's value of the type `ty`, which the plan holds as its word:
    /// the word, from the string pool.
    pub(super) fn word(&mut self, word: &'p str, ty: &Ty) {
        if let Some(path) = self.reached_path() {
            path.stack.push(ty.clone());
            path.timed.push(false);
        }
        self.add(Op::Text(word));
    }

    /// The value of the enum `of` at `position` in its set, as its word
    /// ([`Code::word`]); false, writing nothing, for a position past its
    /// values.
    pub(super) fn member(&mut self, of: crate::checked::EnumId, position: usize) -> bool {
        let program = self.program;
        let Some(word) = program.members(of).get(position) else { return false };
        self.word(word, &Ty::Enum(of));
        true
    }

    /// A constant of the type `ty`.
    pub(super) fn constant(&mut self, value: Value, ty: &Ty) {
        self.typed(&Instr::Const(primer_plan::DataId(0)), Some(ty));
        self.add(Op::Const(value));
    }

    /// The declared values of a call, taken from the stack into the one
    /// record the machine hands `to` (`Record`, then the call): a send's,
    /// a send into a mutation's, a source's and an action prop's. The
    /// record is one level deeper than the deepest value it holds, so it is
    /// held to the machine's bound here, as `to`'s ([`Holds::Handed`]).
    fn hand(&mut self, declared: &[&Ty], to: &str, what: &str) {
        let program = self.program;
        let Some(stack) = self.reached() else { return };
        let Some(from) = stack.len().checked_sub(declared.len()) else {
            self.untyped = Some(Untyped::Fault(format!("{what} takes more values than the stack holds")));
            return;
        };
        let taken = stack.split_off(from);
        if let Err(untyped) = typing::each_is(&taken, declared, what) {
            self.untyped = Some(untyped);
        }
        self.take_timed(declared.len());
        let record = Measure::holding(declared.iter().map(|ty| Measure { size: 1, depth: program.depth(ty) })); // unmetered: the values taken, each charged as it was written
        if record.depth > MAX_VALUE_DEPTH {
            self.untyped.get_or_insert(Untyped::TooDeep { levels: record.depth, holds: Some(Holds::Handed(to).kept()) });
        }
    }

    /// A send of `ext`, named `to`, into `mutation`, which does what
    /// `mode` says with a second, its declared values `declared` on the
    /// stack.
    pub(super) fn send_into(&mut self, ext: ExternId, to: &str, mutation: MutationId, mode: Mode, declared: &[&Ty]) {
        self.hand(declared, to, "a send");
        self.ran_into(&Instr::SendInto { ext, mutation }, Some(mode));
        let args = u16::try_from(declared.len()).unwrap_or(u16::MAX);
        self.add(Op::SendInto { ext, mutation, args });
    }

    /// A told send of `ext`, named `to`, its declared values on the stack.
    pub(super) fn send(&mut self, ext: ExternId, to: &str, declared: &[&Ty]) {
        self.hand(declared, to, "a send");
        self.ran(&Instr::Send(ext));
        let args = u16::try_from(declared.len()).unwrap_or(u16::MAX);
        self.add(Op::Send { ext, args });
    }

    /// A run of the action prop at `position`, named `to`, the values it
    /// takes on the stack: a record of them, then the call.
    pub(super) fn call_prop(&mut self, position: u16, to: &str, declared: &[&Ty]) {
        self.hand(declared, to, "an action prop");
        self.ran(&Instr::CallProp(position));
        let count = u16::try_from(declared.len()).unwrap_or(u16::MAX);
        self.add(Op::I(Instr::Record(count)));
        self.add(Op::I(Instr::CallProp(position)));
    }

    /// How many values the stack holds where the next instruction lands.
    pub(super) fn depth(&self) -> Option<usize> {
        self.path.as_ref().map(|path| path.stack.len())
    }

    /// The top value's type, where code is reached.
    pub(super) fn top(&self) -> Option<&Ty> {
        self.path.as_ref().and_then(|path| path.stack.last())
    }

    /// The first instruction the machine would not take, taken.
    pub(super) fn untyped(&mut self) -> Option<Untyped> {
        self.untyped.take()
    }

    pub(super) fn label(&mut self) -> Label {
        self.places.push(None);
        self.arrives.push(None);
        Label(self.places.len().saturating_sub(1))
    }

    /// What holds on the path from here to `label`, joined with what
    /// holds on the paths that reach it already: one stack each time.
    fn arrive(&mut self, label: Label, path: Path) {
        self.meter.charge(path.stack.len());
        let Some(arrives) = self.arrives.get_mut(label.0) else { return };
        match arrives {
            Some(known) if known.stack != path.stack => {
                let message = format!("a label reached with a stack of {:?} and of {:?}", known.stack, path.stack);
                self.untyped.get_or_insert(Untyped::Fault(message));
            }
            Some(known) => {
                for (known, timed) in known.timed.iter_mut().zip(&path.timed) { // unmetered: as long as the stack, charged above
                    *known |= *timed;
                }
                known.set &= path.set;
                known.runs = known.runs.join(path.runs); // unmetered: a count a mutation the plan may hold, not a list
                known.narrow_locals.retain(|k, v| path.narrow_locals.get(k) == Some(v)); // unmetered: bounded by MAX_LOCALS
            }
            None => *arrives = Some(path),
        }
    }

    pub(super) fn place(&mut self, label: Label) {
        if let Some(place) = self.places.get_mut(label.0) {
            *place = Some(self.len);
        }
        if let Some(path) = self.path.take() {
            self.arrive(label, path);
        }
        self.path = self.arrives.get(label.0).cloned().flatten();
    }

    fn jump_to(&mut self, instr: Instr, label: Label) {
        self.jumps.push((self.ops.len(), label));
        self.add(Op::I(instr));
    }

    pub(super) fn jump(&mut self, label: Label) {
        if self.reached_path().is_some() {
            if let Some(path) = self.path.take() {
                self.arrive(label, path);
            }
        }
        self.path = None;
        self.jump_to(Instr::Jump(0), label);
    }

    pub(super) fn jump_if_false(&mut self, label: Label) {
        self.typed(&Instr::JumpIfFalse(0), None);
        if let Some(path) = self.reached_path().cloned() {
            self.arrive(label, path);
        }
        self.jump_to(Instr::JumpIfFalse(0), label);
    }

    /// Goes to `label` with the optional on the stack taken when it is
    /// `none`; goes on with what it holds when it is not.
    pub(super) fn jump_if_none(&mut self, label: Label) {
        let taken = self.reached().map(|stack| typing::pop(stack, "JumpIfNone"));
        match taken {
            Some(Ok(Ty::Optional(inner))) => {
                let timed = self.path.as_mut().and_then(|path| path.timed.pop()).unwrap_or(false);
                if let Some(path) = self.path.clone() {
                    self.arrive(label, path);
                }
                if let Some(path) = self.path.as_mut() {
                    path.stack.push(*inner);
                    path.timed.push(timed);
                }
            }
            Some(Ok(other)) => self.untyped = Some(Untyped::Fault(format!("`JumpIfNone` of a {other:?}"))),
            Some(Err(untyped)) => self.untyped = Some(untyped),
            None => {}
        }
        self.jump_to(Instr::JumpIfNone(0), label);
    }

    /// A new local of this body, within the plan's limit.
    pub(super) fn local(&mut self) -> Result<u16, Past> {
        if self.locals >= MAX_LOCALS {
            return Err(Past::Locals);
        }
        let local = self.locals;
        self.locals = self.locals.saturating_add(1);
        self.local_types.push(None);
        Ok(local)
    }

    /// How many values a record or a list of `count` takes, within what
    /// the stack holds at once.
    pub(super) fn count(count: usize) -> Result<u16, Past> {
        if count > MAX_STACK {
            return Err(Past::Stack);
        }
        u16::try_from(count).map_err(|_| Past::Stack)
    }

    /// Starts a `map` region over the list on the stack, its item in
    /// `item`. Gives where the region's head is, for [`Code::end_map`].
    pub(super) fn start_map(&mut self, item: u16) -> Result<(usize, u32), Past> {
        if self.nesting >= MAX_NESTING {
            return Err(Past::Nesting);
        }
        self.nesting = self.nesting.saturating_add(1);
        let taken = self.reached().map(|stack| typing::pop(stack, "Map"));
        if taken.is_some() {
            self.take_timed(1);
        }
        match taken {
            Some(Ok(Ty::List(element))) => {
                match self.local_types.get_mut(usize::from(item)) {
                    Some(held @ None) => *held = Some(*element),
                    _ => self.untyped = Some(Untyped::Fault(format!("a region's item in local {item}, which is not new"))),
                }
                // Set for each item, inside the region only: over an empty
                // list it is never set.
                if let Some(path) = self.path.as_mut() {
                    path.set |= Path::bit(item);
                }
                let depth = self.depth().unwrap_or(0);
                self.regions.push(depth);
            }
            Some(Ok(other)) => self.untyped = Some(Untyped::Fault(format!("a region over a {other:?}"))),
            Some(Err(untyped)) => self.untyped = Some(untyped),
            None => {}
        }
        let head = (self.ops.len(), self.len);
        self.add(Op::I(Instr::Map { item, len: 0 }));
        Ok(head)
    }

    /// Ends the region started at `head`: its end, and its length written
    /// into its head. The region leaves the list of what it gave.
    pub(super) fn end_map(&mut self, head: (usize, u32), item: u16) {
        let below = self.regions.pop();
        let taken = self.reached().map(|stack| typing::pop(stack, "EndRegion"));
        if taken.is_some() {
            self.take_timed(1);
        }
        match (taken, below) {
            (Some(Ok(made)), Some(below)) if self.depth() == Some(below) => {
                let list = Ty::List(Box::new(made));
                if let Err(untyped) = typing::measured(self.program, &list) {
                    self.untyped = Some(untyped);
                }
                if let Some(path) = self.path.as_mut() {
                    path.stack.push(list);
                    path.timed.push(false);
                    path.set &= !Path::bit(item);
                }
            }
            (Some(Err(untyped)), _) => self.untyped = Some(untyped),
            (None, _) => {}
            _ => self.untyped = Some(Untyped::Fault("a region that does not leave one value".to_string())),
        }
        self.add(Op::I(Instr::EndRegion));
        self.nesting = self.nesting.saturating_sub(1);
        let len = self.len.saturating_sub(head.1).saturating_sub(1);
        if let Some(op) = self.ops.get_mut(head.0) {
            *op = Op::I(Instr::Map { item, len });
        }
    }

    /// Starts a `filter` region over the list on the stack, its item in
    /// `item`. Gives where the region's head is, for [`Code::end_filter`].
    pub(super) fn start_filter(&mut self, item: u16) -> Result<(usize, u32), Past> {
        if self.nesting >= MAX_NESTING {
            return Err(Past::Nesting);
        }
        self.nesting = self.nesting.saturating_add(1);
        let taken = self.reached().map(|stack| typing::pop(stack, "Filter"));
        if taken.is_some() {
            self.take_timed(1);
        }
        match taken {
            Some(Ok(Ty::List(element))) => {
                match self.local_types.get_mut(usize::from(item)) {
                    Some(held @ None) => *held = Some(*element),
                    _ => self.untyped = Some(Untyped::Fault(format!("a region's item in local {item}, which is not new"))),
                }
                if let Some(path) = self.path.as_mut() {
                    path.set |= Path::bit(item);
                }
                let depth = self.depth().unwrap_or(0);
                self.regions.push(depth);
            }
            Some(Ok(other)) => self.untyped = Some(Untyped::Fault(format!("a region over a {other:?}"))),
            Some(Err(untyped)) => self.untyped = Some(untyped),
            None => {}
        }
        let head = (self.ops.len(), self.len);
        self.add(Op::I(Instr::Filter { item, len: 0 }));
        Ok(head)
    }

    /// Ends the `filter` region started at `head`: its predicate pops a
    /// boolean and leaves a list of `element_ty`.
    pub(super) fn end_filter(&mut self, head: (usize, u32), item: u16, list_ty: &Ty) {
        let below = self.regions.pop();
        let taken = self.reached().map(|stack| typing::pop(stack, "EndRegion"));
        if taken.is_some() {
            self.take_timed(1);
        }
        match (taken, below) {
            (Some(Ok(Ty::Boolean)), Some(below)) if self.depth() == Some(below) => {
                if let Err(untyped) = typing::measured(self.program, list_ty) {
                    self.untyped = Some(untyped);
                }
                if let Some(path) = self.path.as_mut() {
                    path.stack.push(list_ty.clone());
                    path.timed.push(false);
                    path.set &= !Path::bit(item);
                }
            }
            (Some(Ok(other)), Some(below)) if self.depth() == Some(below) => {
                self.untyped = Some(Untyped::Fault(format!("a filter predicate gave {other:?}, not boolean")));
            }
            (Some(Err(untyped)), _) => self.untyped = Some(untyped),
            (None, _) => {}
            _ => self.untyped = Some(Untyped::Fault("a filter region that does not leave one boolean".to_string())),
        }
        self.add(Op::I(Instr::EndRegion));
        self.nesting = self.nesting.saturating_sub(1);
        let len = self.len.saturating_sub(head.1).saturating_sub(1);
        if let Some(op) = self.ops.get_mut(head.0) {
            *op = Op::I(Instr::Filter { item, len });
        }
    }

    /// The body with every jump pointing at its label's place. A label never
    /// placed points past the body, which the loader refuses; the emitter
    /// places every label it makes.
    pub(super) fn done(mut self) -> Done<'p> {
        for (at, label) in core::mem::take(&mut self.jumps) { // unmetered: one for each jump written, each charged as its op was
            let target = self.places.get(label.0).copied().flatten().unwrap_or(u32::MAX);
            if let Some(Op::I(instr)) = self.ops.get_mut(at) {
                *instr = match *instr {
                    Instr::Jump(_) => Instr::Jump(target),
                    Instr::JumpIfFalse(_) => Instr::JumpIfFalse(target),
                    Instr::JumpIfNone(_) => Instr::JumpIfNone(target),
                    other => other,
                };
            }
        }
        Done { ops: self.ops, locals: self.locals }
    }

    /// An empty body, for a row whose code was refused.
    pub(super) fn nothing() -> Done<'p> {
        Done { ops: Vec::new(), locals: 0 }
    }
}

/// Makes the optional inside an optional on the stack, a `T??` as the
/// machine makes one, the one optional the language reads it as: a `T?`,
/// `none` where either is. `inner` is that `T?`.
pub(super) fn flatten(code: &mut Code<'_>, inner: &Ty) {
    let none = code.label();
    let end = code.label();
    code.jump_if_none(none);
    code.jump(end);
    code.place(none);
    code.of(Instr::None, inner);
    code.place(end);
}

/// A finished body, ready to copy into the plan.
#[derive(Debug, Default)]
pub(super) struct Done<'p> {
    ops: Vec<Op<'p>>,
    locals: u16,
}

/// The string pool as the emitter has filled it: every string it holds,
/// so a text already there is written by its id with no search of the
/// pool. The builder finds a string by looking through the whole pool,
/// so each search is charged by the pool's size ([`scan`]).
#[derive(Debug, Default, Clone)]
pub(super) struct Strings {
    pub(super) known: BTreeMap<String, StrId>,
}

/// What looking a string of `len` bytes up in a pool of `pool` strings
/// costs: one unit for each string compared, and more for a long one.
pub(super) fn scan(pool: usize, len: usize) -> usize {
    pool.saturating_mul(len / 64 + 1)
}

/// What finding a string of `len` bytes among `known` strings kept in
/// order costs: one comparison a level of the tree, each as [`scan`]
/// charges one.
pub(super) fn find(known: usize, len: usize) -> usize {
    let levels = usize::try_from(usize::BITS.saturating_sub(known.leading_zeros())).unwrap_or(usize::MAX);
    scan(levels.saturating_add(1), len)
}

impl Done<'_> {
    /// How many ops it is.
    pub(super) fn len(&self) -> usize {
        self.ops.len()
    }

    /// Whether the body presents or sends into a mutation with a send
    /// `client` says runs on the client: the home the builder gives an
    /// action from its body.
    pub(super) fn needs_client(&self, meter: &Meter, client: impl Fn(ExternId) -> bool) -> bool {
        meter.each(&self.ops).any(|op| match op {
            Op::I(Instr::Router(op)) => op.grows(),
            Op::SendInto { ext, .. } | Op::Send { ext, .. } => client(*ext),
            _ => false,
        })
    }

    /// Copies the body into the plan through the builder's writer: each
    /// local declared, then each op. A text is found among those the pool
    /// holds ([`find`]); one not yet there is added, charged for the
    /// builder's search of the pool ([`scan`]) and for its two copies, the
    /// pool's and the one kept here, a unit a byte.
    pub(super) fn replay(&self, e: &mut Emitter<'_>, strings: &RefCell<Strings>, meter: &Meter) {
        for _ in 0..self.locals { // unmetered: at most MAX_LOCALS
            e.local();
        }
        for op in meter.each(&self.ops) {
            match op {
                Op::I(instr) => {
                    e.raw(*instr);
                }
                Op::Text(text) => {
                    let mut strings = strings.borrow_mut();
                    meter.charge(find(strings.known.len(), text.len()));
                    let id = match strings.known.get(*text) {
                        Some(id) => *id,
                        None => {
                            meter.charge(scan(strings.known.len(), text.len()));
                            meter.charge(text.len().saturating_mul(2));
                            let id = e.string(text);
                            strings.known.insert((*text).to_string(), id);
                            id
                        }
                    };
                    e.raw(Instr::Text(id));
                }
                Op::Const(value) => {
                    // Copied once into the plan, as large as it was
                    // charged when it was made.
                    meter.charge(value.size().map_or(usize::MAX, |size| usize::try_from(size).unwrap_or(usize::MAX)));
                    e.constant(value.clone());
                }
                Op::SendInto { ext, mutation, args } => {
                    e.send_into(*ext, *mutation, *args);
                }
                Op::Send { ext, args } => {
                    e.send(*ext, *args);
                }
                Op::Fire { object, trigger } => {
                    let mut strings = strings.borrow_mut();
                    meter.charge(find(strings.known.len(), trigger.len()));
                    let id = match strings.known.get(*trigger) {
                        Some(id) => *id,
                        None => {
                            meter.charge(scan(strings.known.len(), trigger.len()));
                            meter.charge(trigger.len().saturating_mul(2));
                            let id = e.string(trigger);
                            strings.known.insert((*trigger).to_string(), id);
                            id
                        }
                    };
                    e.raw(Instr::Fire { object: *object, trigger: id });
                }
            }
        }
    }
}
