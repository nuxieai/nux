//! The fixed bounds every plan and every evaluation stays inside, so no input
//! can exhaust memory, time or the call stack. The loader refuses a plan that
//! would need more; the machine trips if one is reached anyway.
//!
//! The rule for plans: a plan has one admitted size, the sum of everything in
//! it (one unit per row of every table and per instruction, and each string
//! and constant by its [`crate::Measure`]), capped by [`MAX_PLAN_SIZE`]. The
//! loader measures it first, cheaply, before anything is cloned, walked or
//! hashed. After that every loader pass charges one work meter whose budget
//! is [`LOAD_WORK_PER_UNIT`] times that size, so loading is linear in the
//! size by construction: a pass that does more than expected is a refusal,
//! never unbounded work. The passes are also written to need far less: each
//! code body is checked once however many rows share it, the bodies are
//! disjoint ranges of the code pool, and each feature name is looked up once.
//!
//! The rule for transactions: the step budget is the first thing a
//! transaction (an action, or starting a state) makes, and everything after
//! it, from measuring arguments to the last derive, charges it. So a
//! transaction does work linear in the steps it is charged, which
//! [`MAX_STEPS`] bounds, and holds at most
//! [`MAX_EVAL_SIZE`] at once and [`MAX_STATE_SIZE`] in state and held writes.
//!
//! The rule for a step: its budget is the first thing it makes, and the
//! transaction it runs, if any, charges the same budget. What arrives from
//! outside (an event's values, a saved record's slots, its presented stack,
//! its sends) is measured and bounded before it is copied, type checked or
//! stored: an event's values by [`MAX_EVENT_SIZE`], a saved record by
//! [`MAX_RECORD_SIZE`], the presented stack by [`MAX_PRESENTED`], the told
//! sends by [`MAX_SENDS`] and [`MAX_SENDS_SIZE`], the sends into mutations
//! out or waiting by
//! [`MAX_OUT`], its reads by [`MAX_READS`], what it knows by [`MAX_KNOWN_SIZE`]. An action
//! makes at most [`MAX_REQUESTS`] requests and a step runs at most
//! [`MAX_STEP_ACTIONS`] actions, so one step returns at most
//! [`MAX_EFFECTS`] effects. A step that would leave more sends than
//! a record may hold trips the action instead; a `known` that would leave a
//! record knowing more than it may hold changes nothing. The host raises the
//! generation when the record changes hands, never past [`MAX_GENERATION`].
//!
//! The rule for the view: a component has at most [`MAX_PROPS`] props,
//! [`MAX_COMPONENT_SLOTS`] own slots, [`MAX_COMPONENT_ACTIONS`] own actions,
//! [`MAX_BINDINGS`] bindings, [`MAX_REGIONS`] regions of at most [`MAX_ARMS`]
//! arms, [`MAX_INPUTS`] inputs and [`MAX_ENGINE_EVENTS`] engine events, and a
//! handler or engine event gives at most [`MAX_ARGUMENTS`] arguments. The
//! view is a tree: an arm may instance a component with regions of its own,
//! at most [`MAX_VIEW_DEPTH`] deep, which is also the longest path that names
//! an instance. A `for` mounts at most [`MAX_ROWS`] rows, and one presented
//! instance holds at most [`MAX_INSTANCES`] instances under it; past either
//! is a fault before anything lands. The loader refuses a plan whose nesting
//! is a cycle or deeper than [`MAX_VIEW_DEPTH`], or whose fixed part (every
//! `for` empty) could pass [`MAX_INSTANCES`]. A `scene` effect holds at most
//! [`MAX_SCENE_WRITES`] writes and a step at most [`MAX_STEP_WRITES`]. A view
//! handed in is measured against [`MAX_VIEW_SIZE`] and its counts against
//! the plan before anything in it is copied or compared. Working out the
//! view (step 11) has its own budget, [`MAX_VIEW_STEPS`], which the plan is
//! shown to fit when it is admitted for the fixed part of every route.
//! Admitting a plan has one budget for all of its work,
//! [`MAX_ADMISSION_WORK`].

/// The most values the operand stack holds at once.
pub const MAX_STACK: usize = 256;

/// The most locals one code body declares.
pub const MAX_LOCALS: u16 = 64;

/// How deeply `map` and `filter` regions nest inside one body.
pub const MAX_NESTING: u32 = 8;

/// How deeply a value nests (`some`, records and lists inside each other).
/// It also bounds the recursion of the derived `Clone`, `PartialEq` and
/// `Debug` of a value the machine made. Dropping a value never recurses.
pub const MAX_VALUE_DEPTH: u32 = 32;

/// The largest value: one unit per value in it, plus one per byte of text.
pub const MAX_VALUE_SIZE: u32 = 65_536;

/// The total size of a state: every slot and every derive. A transaction's
/// held writes are bounded by the same budget. Passing it is a fault, found
/// before anything past it is allocated.
pub const MAX_STATE_SIZE: u32 = 1 << 20;

/// The total size of the values one evaluation holds at once: its stack,
/// its locals, and the lists its regions are reading and building.
pub const MAX_EVAL_SIZE: u32 = 1 << 20;

/// The work one transaction does (an action and the derives recomputed after
/// it, or a state's starting values and derives): one unit per instruction
/// and per local a body declares, plus the size of every value it copies or
/// compares. Code has no loops, but
/// `map` inside `map` multiplies, so the work is bounded here as well.
pub const MAX_STEPS: u32 = 1 << 22;

/// The largest admitted plan size, in units: room for a real program many
/// times over (a few hundred screens' worth of rows, code and text), and
/// small enough that checking and naming a plan stays cheap.
pub const MAX_PLAN_SIZE: u32 = 1 << 22;

/// The loader's work budget per unit of admitted plan size. Checking and
/// naming an honest plan takes a few dozen units of work per unit (the name
/// hashes a text dump of up to about eighty bytes per row); this leaves room
/// for that several times over.
pub const LOAD_WORK_PER_UNIT: u64 = 256;

/// The most routes presented at once. A `go` past it trips its action. In a
/// plan with a router, the most entries its stack may hold as a step ends:
/// a step that would leave more trips the action that made them.
pub const MAX_PRESENTED: u32 = 32;

/// The most parameters a route of the router names in its path.
pub const MAX_ROUTE_PARAMS: u32 = 8;

/// The most detents a row of the router's stack lists.
pub const MAX_DETENTS: u32 = 4;

/// The largest id the router gives an entry: past it, a number would no
/// longer be exact. A function that would give a larger one trips.
pub const MAX_ENTRY_ID: u64 = 1 << 53;

/// The most requests one action makes. One more trips it.
pub const MAX_REQUESTS: u32 = 64;

/// The most tasks a plan has. A task runs its action at most once in a
/// step, and is looked at at most once more than the tasks that fire.
pub const MAX_TASKS: u32 = 64;

/// The most actions one step runs: the event's; one for an owed entry it
/// settles (the entry's `do` or its `else`), of which a record owes at most
/// one; up to one per task for owed tasks settled in the step; and up to one
/// per task firing in the step (a rearmed timed task can both settle a prior
/// owed obligation and fire its new arming in one step).
pub const MAX_STEP_ACTIONS: u32 = 1 + 1 + 2 * MAX_TASKS;

/// The most effects one step returns: a `note` when a record starts; for
/// each request of each action it runs at most three (a `go` with `replace`
/// pops, presents and notes; a send into a mutation emits one `call`; a told
/// send emits none); a
/// `pop` for each presented route a `closed` removes; one `scene` for each
/// presented instance; a `dismiss`, a `note` and an `end` when the record
/// ends; one `wake at`; one `save`; and one `hand over`. An answer to a
/// send into a `queue` mutation makes the next send waiting, one `call`, in
/// place of the start's `note`, since that step starts no record. The look
/// at the reads, once in a step, emits one `call` for each read it asks.
///
/// The slots a `save` lists are at most the plan's slots, each once, and
/// their values are slots of the record, inside [`MAX_STATE_SIZE`].
pub const MAX_EFFECTS: u32 = 7 + 3 * MAX_REQUESTS * MAX_STEP_ACTIONS + 2 * MAX_PRESENTED + MAX_READS;

/// The most props one component has.
pub const MAX_PROPS: u32 = 64;

/// The most own slots one component has.
pub const MAX_COMPONENT_SLOTS: u32 = 64;

/// The most own actions one component has.
pub const MAX_COMPONENT_ACTIONS: u32 = 256;

/// The most bindings one component has.
pub const MAX_BINDINGS: u32 = 256;

/// The most regions one component has.
pub const MAX_REGIONS: u32 = 64;

/// The most arms one region has: a `for` has one, an `if` or its hidden form
/// one or two, a `match` up to this.
pub const MAX_ARMS: u32 = 64;

/// The most animator and script inputs one component has.
pub const MAX_INPUTS: u32 = 256;

/// The most `engine_events` rows one component has.
pub const MAX_ENGINE_EVENTS: u32 = 256;

/// The most arguments one handler or engine event gives what it does, so
/// the work of a `scene` that trips in its first argument does not grow
/// with the rest.
pub const MAX_ARGUMENTS: u32 = 64;

/// How deeply instances nest under a presented one: the most steps of a
/// path, each a region and a key. The loader refuses a plan whose arms could
/// nest deeper.
pub const MAX_VIEW_DEPTH: u32 = 8;

/// The most rows one `for` mounts. A list one longer is a fault in step 11,
/// before anything lands.
pub const MAX_ROWS: u32 = 256;

/// The most instances one presented instance holds under it, over all its
/// regions and depths. Passing it is a fault in step 11, before anything
/// lands. The loader refuses a plan in which one component's fixed part
/// (every `for` empty) could pass it.
pub const MAX_INSTANCES: u32 = 4096;

/// The most writes one `scene` effect holds: the structure, the property and
/// input writes and the triggers of one presented instance's tree. Passing it
/// is a fault in step 11, before anything lands.
pub const MAX_SCENE_WRITES: u32 = 1 << 16;

/// The most writes one step emits, over all its `scene` effects. Passing it
/// is a fault in step 11, before anything lands.
pub const MAX_STEP_WRITES: u32 = 1 << 17;

/// The total size of a view: every instance's own slots, the last value of
/// each of its props, the last value written for each of its bindings and
/// inputs and each row's key and item, by their sizes, plus one unit per
/// instance, one per region and one for each row's index. A view handed in
/// past it is not read: the step builds the view again from the record. A
/// step that would leave a larger one is a fault.
pub const MAX_VIEW_SIZE: u32 = 1 << 21;

/// The work the view's part of a step does (step 11, working out the props
/// and bindings of every presented instance), on a budget of its own. The
/// machine's `load_plan` refuses a plan in which presenting
/// [`MAX_PRESENTED`] instances of its costliest route over a new record would
/// need more.
pub const MAX_VIEW_STEPS: u32 = MAX_STEPS;

/// The bits of [`MAX_INSTANCES`] plus one: the most times settling charges
/// each instance and each key's size for sorting one tree's keys and
/// finding two with one place.
const SORT_FACTOR: u32 = u32::BITS - MAX_INSTANCES.leading_zeros() + 1;

/// The work settling a view handed in may do (the machine's `settle`). It
/// charges one unit per instance and per entry of its state, each value and
/// key twice by its size (measured, then checked), the sort of each tree's
/// keys before it runs, and each presented instance's lookup. A view a step
/// returned never needs more: step 11 charged at least the instances and
/// entries of that view to [`MAX_VIEW_STEPS`], its values and keys are inside
/// [`MAX_VIEW_SIZE`], and its trees inside [`MAX_PRESENTED`] times
/// [`MAX_INSTANCES`] instances. A view that would need more starts again
/// from the instance where it ran out, so settling never works past this,
/// however large the view handed in.
pub const MAX_SETTLE_WORK: u32 = MAX_VIEW_STEPS
    + 2 * MAX_VIEW_SIZE
    + SORT_FACTOR * (MAX_PRESENTED * MAX_INSTANCES + MAX_VIEW_SIZE)
    + MAX_PRESENTED * MAX_PRESENTED;

/// The work of admitting a plan once it has loaded (the machine's
/// `load_plan`): checking what a new record knows, every entry's `if` and
/// every goal's condition, making the new record, and presenting each route
/// once over it. One budget for all of it, so admission costs at most this
/// however many rows the plan has. A plan that needs more is refused
/// (`TooMuchWork`, field `admission`, at the row where it ran out).
pub const MAX_ADMISSION_WORK: u32 = 1 << 25;

/// The most bytes admission allocates for each unit of work it charges,
/// past what the new record and what it knows take (which the plan's own
/// size bounds). Each unit is charged before what it pays for is made, and
/// none pays for more than this. An evaluation is charged a unit for each
/// instruction and each local it declares, and a value a unit for each
/// value in it and each byte of text: each unit holds at most one stack
/// entry, local or value (at most 128 bytes), twice over while its vector
/// grows. A worked-out instance is charged at least three units (its rows,
/// its place, and its path's step or, presented, its tree) and allocates
/// its node twice over, its path's and marks' headers and three copies of
/// its task, under 1,536 bytes. A write is charged at least two units for at
/// most three of its copies. The machine checks those sizes when it is
/// compiled. So admitting a plan allocates at most this many times
/// [`MAX_ADMISSION_WORK`] bytes in all (16 GiB, freed route by route), and
/// in proportion to the work it did when it is refused.
pub const ADMISSION_BYTES_PER_UNIT: u32 = 512;

/// The total size of the values one event carries.
pub const MAX_EVENT_SIZE: u32 = 1 << 20;

/// The most told sends and held exposures combined a record holds before
/// delivery. A send past it trips its action.
pub const MAX_SENDS: u32 = 256;

/// The total size of the arguments of the told sends and held exposures a
/// record holds.
pub const MAX_SENDS_SIZE: u32 = 1 << 20;

/// The most mutations a plan has.
pub const MAX_MUTATIONS: u32 = 64;

/// The most sends into mutations a record has out or waiting their turn at
/// once, over all of its mutations. A send past it trips its action, as a
/// told send past [`MAX_SENDS`] does. What each mutation holds (its value, its
/// failure) and each waiting send's arguments is one value inside the size
/// rule, [`MAX_VALUE_SIZE`].
pub const MAX_OUT: u32 = 32;

/// The most reads a plan has. Each read has at most one ask out, so a record
/// has at most this many asks out at once, beside the sends of
/// [`MAX_OUT`]. What each read holds (its answer and the arguments it
/// answers, its failure and the arguments it failed for, the arguments of
/// its ask out) is each one value inside the size rule, [`MAX_VALUE_SIZE`].
/// The rows of `prepared` are bounded by it too: at most one for each read.
pub const MAX_READS: u32 = 32;

/// Declarative resource retry policy bounds (`retry=backoff(N, base=..., max=...)`).
/// Enforced by both the compiler and the plan loader (`load_externs.rs`).
pub const MIN_RETRY_ATTEMPTS: u8 = 1;
pub const MAX_RETRY_ATTEMPTS: u8 = 10;
pub const MIN_RETRY_BASE_MS: i64 = 1;
pub const MAX_RETRY_BASE_MS: i64 = 60_000;
pub const MAX_RETRY_MAX_MS: i64 = 300_000;

/// The most a record knows: one unit for `here`, `clear`, each resource and
/// each host fact, plus the size of each value held. The loader refuses a
/// plan whose new record would know more.
pub const MAX_KNOWN_SIZE: u32 = 1 << 20;

/// The largest saved record: the sizes of its slots, one unit for each
/// presented route, one for each told send or held exposure plus the size of
/// its arguments (together inside [`MAX_SENDS`] and [`MAX_SENDS_SIZE`]),
/// what it knows, one for
/// each task plus the size of its key's last value (a value, so inside the
/// size rule), one for the owed action plus the size of its arguments, one
/// for each mutation plus its value and its failure, one for each send
/// into a mutation out or waiting plus a waiting one's arguments, and one
/// for each read plus its answer, its failure, and the arguments its answer
/// answers, its failure failed for and its ask out was made with, and one
/// for how it ended plus a call's answer or failure, each inside the size
/// rule. The owed action is the entry's `do`, its arguments the fields of
/// the `start`, so they are at most [`MAX_EVENT_SIZE`]. A
/// record a step returns always fits, since each part is inside its own
/// limit. Its stamps, one per derive, are bounded by the plan.
pub const MAX_RECORD_SIZE: u32 = MAX_STATE_SIZE
    + MAX_PRESENTED
    + MAX_SENDS
    + MAX_SENDS_SIZE
    + MAX_KNOWN_SIZE
    + MAX_TASKS * (1 + MAX_VALUE_SIZE)
    + 1
    + MAX_EVENT_SIZE
    + MAX_MUTATIONS * (1 + 2 * MAX_VALUE_SIZE)
    + MAX_OUT * (1 + MAX_VALUE_SIZE)
    + MAX_READS * (1 + 6 * MAX_VALUE_SIZE)
    + 1
    + MAX_VALUE_SIZE;

/// The largest counter a saved record may hold.
pub const MAX_COUNTER: u64 = 1 << 62;

/// The largest generation a saved record may hold. A record at it is not
/// handed over again: the host keeps it.
pub const MAX_GENERATION: u32 = 1 << 30;

/// The most numbers one step takes from the counter: a `note` when the
/// record starts, an instance and a `note` for each `go` of each action it
/// runs (a send takes one id), and a `note` when it ends. An
/// answer to a send into a `queue` mutation makes the send waiting next,
/// which takes one id; that step starts no record, so it fits the `note`
/// kept for a start. The machine looks at the reads once in a step, and
/// the look asks each read at most once, an id each. An answer to an
/// `assigned(...)` read may also flush up to [`MAX_SENDS`] held `exposed`
/// sends, an id each.
pub const MAX_STEP_NUMBERS: u64 = 2 + 2 * MAX_REQUESTS as u64 * MAX_STEP_ACTIONS as u64 + MAX_READS as u64 + MAX_SENDS as u64;

/// The numbers kept back for ending a record: a `note` when it starts and one
/// when it ends. A record that has not ended holds at most
/// `MAX_COUNTER - END_NUMBERS`, so it can always end inside [`MAX_COUNTER`].
pub const END_NUMBERS: u64 = 2;

/// The largest counter a record that has not ended may hold.
pub const MAX_OPEN_COUNTER: u64 = MAX_COUNTER - END_NUMBERS;

/// The longest time limit an Experience's goal may hold: 90 days in
/// milliseconds. The compiler and the loader hold a goal's `within_ms`
/// inside `0 < within_ms <= MAX_GOAL_WITHIN_MS`.
pub const MAX_GOAL_WITHIN_MS: i64 = 90 * 24 * 60 * 60 * 1000;

/// The most starts the counts for one entry hold. `begin` declines one more.
pub const MAX_STARTS: u64 = 1 << 62;

/// Raised structural loader bounds for desktop application and Workspace Tool targets.
pub const DESKTOP_MAX_PROPS: u32 = 128;
pub const DESKTOP_MAX_COMPONENT_SLOTS: u32 = 128;
pub const DESKTOP_MAX_COMPONENT_ACTIONS: u32 = 512;
pub const DESKTOP_MAX_BINDINGS: u32 = 512;
pub const DESKTOP_MAX_REGIONS: u32 = 128;
pub const DESKTOP_MAX_INPUTS: u32 = 512;
pub const DESKTOP_MAX_ENGINE_EVENTS: u32 = 512;
pub const DESKTOP_MAX_VIEW_DEPTH: u32 = 16;
pub const DESKTOP_MAX_INSTANCES: u32 = 16_384;

/// Raised runtime execution bounds for sandboxed Workspace Tools.
pub const WORKSPACE_TOOL_MAX_ROWS: u32 = 1024;
pub const WORKSPACE_TOOL_MAX_READS: u32 = 64;
pub const WORKSPACE_TOOL_MAX_VALUE_SIZE: u32 = 262_144;

/// Named host/target admission budget governing structural plan limits.
///
/// Primer is a single unified language; admission limits are chosen by the
/// target runtime/host (mobile SDKs always enforce [`AdmissionBudget::Mobile`]),
/// never by a language dialect profile.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum AdmissionBudget {
    /// Strict mobile / customer Experience safety caps (default for `Plan::load`).
    #[default]
    Mobile,
    /// Raised structural limits for desktop applications and first-party panels.
    Desktop,
    /// Raised structural and runtime limits for sandboxed Workspace Tools.
    WorkspaceTool,
}

impl AdmissionBudget {
    /// Canonical lowercase budget name used in `nux.toml` and manifests.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mobile => "mobile",
            Self::Desktop => "desktop",
            Self::WorkspaceTool => "workspace-tool",
        }
    }

    /// Parses a canonical budget name (`"mobile"`, `"desktop"`, or `"workspace-tool"`).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "mobile" => Some(Self::Mobile),
            "desktop" => Some(Self::Desktop),
            "workspace-tool" => Some(Self::WorkspaceTool),
            _ => None,
        }
    }
}

/// Structural loader and runtime execution limits parameterized by [`AdmissionBudget`].
///
/// Mobile SDKs always load with [`PlanLimits::mobile`], keeping every mobile
/// safety cap unchanged. Desktop apps and Workspace Tools opt into raised
/// limits via [`PlanLimits::for_budget`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanLimits {
    pub budget: AdmissionBudget,
    pub max_plan_size: u32,
    pub max_props: u32,
    pub max_component_slots: u32,
    pub max_component_actions: u32,
    pub max_bindings: u32,
    pub max_regions: u32,
    pub max_inputs: u32,
    pub max_engine_events: u32,
    pub max_view_depth: u32,
    pub max_instances: u32,
    pub max_rows: u32,
    pub max_reads: u32,
    pub max_value_size: u32,
}

impl PlanLimits {
    /// Strict mobile Experience limits (the default enforced by `Plan::load`).
    pub const fn mobile() -> Self {
        Self {
            budget: AdmissionBudget::Mobile,
            max_plan_size: MAX_PLAN_SIZE,
            max_props: MAX_PROPS,
            max_component_slots: MAX_COMPONENT_SLOTS,
            max_component_actions: MAX_COMPONENT_ACTIONS,
            max_bindings: MAX_BINDINGS,
            max_regions: MAX_REGIONS,
            max_inputs: MAX_INPUTS,
            max_engine_events: MAX_ENGINE_EVENTS,
            max_view_depth: MAX_VIEW_DEPTH,
            max_instances: MAX_INSTANCES,
            max_rows: MAX_ROWS,
            max_reads: MAX_READS,
            max_value_size: MAX_VALUE_SIZE,
        }
    }

    /// Raised structural limits for desktop applications and first-party panels.
    pub const fn desktop() -> Self {
        Self {
            budget: AdmissionBudget::Desktop,
            max_plan_size: MAX_PLAN_SIZE,
            max_props: DESKTOP_MAX_PROPS,
            max_component_slots: DESKTOP_MAX_COMPONENT_SLOTS,
            max_component_actions: DESKTOP_MAX_COMPONENT_ACTIONS,
            max_bindings: DESKTOP_MAX_BINDINGS,
            max_regions: DESKTOP_MAX_REGIONS,
            max_inputs: DESKTOP_MAX_INPUTS,
            max_engine_events: DESKTOP_MAX_ENGINE_EVENTS,
            max_view_depth: DESKTOP_MAX_VIEW_DEPTH,
            max_instances: DESKTOP_MAX_INSTANCES,
            max_rows: MAX_ROWS,
            max_reads: MAX_READS,
            max_value_size: MAX_VALUE_SIZE,
        }
    }

    /// Tuned structural and runtime limits for sandboxed Workspace Tools.
    pub const fn workspace_tool() -> Self {
        Self {
            budget: AdmissionBudget::WorkspaceTool,
            max_rows: WORKSPACE_TOOL_MAX_ROWS,
            max_reads: WORKSPACE_TOOL_MAX_READS,
            max_value_size: WORKSPACE_TOOL_MAX_VALUE_SIZE,
            ..Self::desktop()
        }
    }

    /// Returns the [`PlanLimits`] for `budget`.
    pub const fn for_budget(budget: AdmissionBudget) -> Self {
        match budget {
            AdmissionBudget::Mobile => Self::mobile(),
            AdmissionBudget::Desktop => Self::desktop(),
            AdmissionBudget::WorkspaceTool => Self::workspace_tool(),
        }
    }

    /// Returns the explicit [`AdmissionBudget`] tier for these limits.
    pub const fn budget(&self) -> AdmissionBudget {
        self.budget
    }

    /// Derived ceiling on effects returned by a single machine step.
    pub const fn max_effects(self) -> u32 {
        7u32.saturating_add(3u32.saturating_mul(MAX_REQUESTS).saturating_mul(MAX_STEP_ACTIONS))
            .saturating_add(2u32.saturating_mul(MAX_PRESENTED))
            .saturating_add(self.max_reads)
    }

    /// Derived ceiling on a saved record's total measured size.
    pub const fn max_record_size(self) -> u32 {
        let one_val = 1u32.saturating_add(self.max_value_size);
        let two_vals = 1u32.saturating_add(2u32.saturating_mul(self.max_value_size));
        let six_vals = 1u32.saturating_add(6u32.saturating_mul(self.max_value_size));
        MAX_STATE_SIZE
            .saturating_add(MAX_PRESENTED)
            .saturating_add(MAX_SENDS)
            .saturating_add(MAX_SENDS_SIZE)
            .saturating_add(MAX_KNOWN_SIZE)
            .saturating_add(MAX_TASKS.saturating_mul(one_val))
            .saturating_add(1)
            .saturating_add(MAX_EVENT_SIZE)
            .saturating_add(MAX_MUTATIONS.saturating_mul(two_vals))
            .saturating_add(MAX_OUT.saturating_mul(one_val))
            .saturating_add(self.max_reads.saturating_mul(six_vals))
            .saturating_add(1)
            .saturating_add(self.max_value_size)
    }

    /// Derived ceiling on work performed while settling a handed-in view.
    pub const fn max_settle_work(self) -> u32 {
        let sort_factor = u32::BITS.saturating_sub(self.max_instances.leading_zeros()).saturating_add(1);
        MAX_VIEW_STEPS
            .saturating_add(2u32.saturating_mul(MAX_VIEW_SIZE))
            .saturating_add(
                sort_factor.saturating_mul(
                    MAX_PRESENTED
                        .saturating_mul(self.max_instances)
                        .saturating_add(MAX_VIEW_SIZE),
                ),
            )
            .saturating_add(MAX_PRESENTED.saturating_mul(MAX_PRESENTED))
    }

    /// Derived ceiling on counter IDs consumed by a single machine step.
    pub const fn max_step_numbers(self) -> u64 {
        2u64.saturating_add(2u64.saturating_mul(MAX_REQUESTS as u64).saturating_mul(MAX_STEP_ACTIONS as u64))
            .saturating_add(self.max_reads as u64)
            .saturating_add(MAX_SENDS as u64)
    }
}

impl Default for PlanLimits {
    fn default() -> Self {
        Self::mobile()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admission_budget_round_trips_distinct_tiers() {
        for budget in [
            AdmissionBudget::Mobile,
            AdmissionBudget::Desktop,
            AdmissionBudget::WorkspaceTool,
        ] {
            assert_eq!(AdmissionBudget::parse(budget.as_str()), Some(budget));
            assert_eq!(PlanLimits::for_budget(budget).budget(), budget);
        }
        assert_ne!(
            PlanLimits::for_budget(AdmissionBudget::WorkspaceTool),
            PlanLimits::for_budget(AdmissionBudget::Desktop)
        );
    }

    #[test]
    fn mobile_derived_limits_match_constants_and_workspace_tool_raises_runtime_bounds() {
        let mobile = PlanLimits::mobile();
        assert_eq!(mobile.max_rows, MAX_ROWS);
        assert_eq!(mobile.max_reads, MAX_READS);
        assert_eq!(mobile.max_value_size, MAX_VALUE_SIZE);
        assert_eq!(mobile.max_effects(), MAX_EFFECTS);
        assert_eq!(mobile.max_record_size(), MAX_RECORD_SIZE);
        assert_eq!(mobile.max_settle_work(), MAX_SETTLE_WORK);
        assert_eq!(mobile.max_step_numbers(), MAX_STEP_NUMBERS);

        let tool = PlanLimits::workspace_tool();
        assert_eq!(tool.max_rows, WORKSPACE_TOOL_MAX_ROWS);
        assert_eq!(tool.max_reads, WORKSPACE_TOOL_MAX_READS);
        assert_eq!(tool.max_value_size, WORKSPACE_TOOL_MAX_VALUE_SIZE);
        assert!(tool.max_rows > mobile.max_rows);
        assert!(tool.max_reads > mobile.max_reads);
        assert!(tool.max_value_size > mobile.max_value_size);
        assert!(tool.max_record_size() < u32::MAX / 4);
        assert!(tool.max_settle_work() < u32::MAX / 4);
    }
}
