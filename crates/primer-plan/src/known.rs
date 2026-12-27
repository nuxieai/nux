//! What a plan knows from outside, and its tasks: the rows of `resources`,
//! `facts` and `tasks` (format section 3), and which fact `since` reads.

use crate::ids::{ActionId, DataId, DeriveId, EntryId, FactId, Rows, StrId, TypeId};
use crate::instr::Code;
use crate::tables::Place;

/// A row of `resources`: typed data coming in. A record knows each one as
/// loading, ready with a value of `ty`, or failed, and the moment that last
/// changed.
#[derive(Clone, Debug, PartialEq)]
pub struct ResourceRow {
    pub name: StrId,
    pub ty: TypeId,
    /// The side whose host hands it in: `resource client` or `resource server`.
    pub from: Place,
    /// Whether the host app sets it by name.
    pub host_sets: bool,
    /// Whether it is holder-owned: each holder of a record keeps its own of
    /// this row, which the record takes whole when it changes hands, never
    /// compared with what the record held.
    pub holder: bool,
}

/// A row of `facts`: a value the host works out and hands in through
/// `known` (a fact over history, or one only the server knows). A fact the
/// step works out itself is a derive.
#[derive(Clone, Debug, PartialEq)]
pub struct FactRow {
    pub name: StrId,
    pub ty: TypeId,
    /// The value a new record starts with: a constant of type `ty`.
    pub start: DataId,
    /// Whether it is holder-owned: each holder of a record keeps its own of
    /// this row, which the record takes whole when it changes hands, never
    /// compared with what the record held.
    pub holder: bool,
    /// The call it answers, when it is a read of a library's `source
    /// server` the server works out, such as `count("offer_shown")`: what a
    /// host works the value out from. None for any other fact.
    pub call: Option<FactCall>,
}

/// A call of a function the server answers, as the fact that answers it
/// asks it: which function, and what each of its parameters is given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FactCall {
    /// The path of the file that declares the function: `nuxie/person`
    /// for `count`, a library Nuxie ships.
    pub library: StrId,
    /// The function's name: `count`.
    pub function: StrId,
    /// The function's parameters, as a shape: one field for each, in the
    /// order declared, named as declared, of its type.
    pub params: TypeId,
    /// What the call gives each parameter, by position, a row of the data
    /// pool for each field of `params`: a value of the field's type, and
    /// for a field of type `option<T>` either a value of `T` or `none`, `none`
    /// when the call leaves it out or gives `none`.
    pub arguments: Rows<DataId>,
}

/// When a task, while it is armed, runs its action.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Schedule {
    /// Once, this many milliseconds after it armed. More than zero.
    After(i64),
    /// Once, at a moment: a body giving `option<moment>`, read when the task arms,
    /// and again each pass while it reads `none`.
    AfterMoment(Code),
    /// Again and again, this many milliseconds apart, the first that long
    /// after it armed. More than zero.
    Every(i64),
    /// Once, in the step its `when` becomes true.
    Change,
}

/// A row of `tasks`.
#[derive(Clone, Debug, PartialEq)]
pub struct TaskRow {
    pub name: StrId,
    /// Gives a boolean: the task is armed while it is true.
    pub when: Code,
    /// Gives a string, number, boolean or enum value: when it changes while
    /// the task is armed, the task starts again.
    pub key: Option<Code>,
    pub schedule: Schedule,
    /// The action it runs. It takes no parameters.
    pub action: ActionId,
    /// Its `when` or key reads what only the person's phone knows, which
    /// the server is never told: the server never reads its bodies and
    /// never arms it (the machine document, section 4, step 7).
    pub phone: bool,
    /// The `on rest` entry it starts a record through, when it can start
    /// one: its side's shared row, or its own row, which names it. The
    /// side that judges its `when` with no record open is that entry's.
    /// None for a task that cannot start one. A task marked her phone's
    /// starts only on a client.
    pub starts: Option<EntryId>,
    /// Its waiting condition, a boolean the compiler works out from `when`:
    /// each part that reads a fact is given the answer that helps `when`
    /// come true, and every other part is kept. It reads no fact itself,
    /// only state, the clock and `since` of anything. None for a standing
    /// task, one the machine finds could run from the start
    /// (`true_at_start` in `nux-machine`): it never keeps an Experience by
    /// waiting. The loader
    /// checks it as it checks `when`, and no more: that it reads no fact
    /// outside `since` is the compiler's rule.
    pub waits: Option<Code>,
    /// A fixed duration in milliseconds for owed delivery when this timed
    /// task's action needs a client and comes due while away (`within <dur>`).
    pub within: Option<i64>,
    /// The action run instead once that `within` deadline expires while away
    /// (`else <action>`). Takes no parameters.
    pub else_: Option<ActionId>,
}

/// Which fact `since` reads the moment it last became true of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FactRef {
    /// The core fact `app.open`.
    AppOpen,
    /// The core fact `clear`.
    Clear,
    /// A boolean fact the host hands in.
    Host(FactId),
    /// A boolean derive marked as a fact.
    Derive(DeriveId),
}
