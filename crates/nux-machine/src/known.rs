//! What a record knows (section 2's `known`): for each resource its state
//! and the moment that last changed; for each fact the host hands in, `here`
//! and `clear` among them, its value, the moment it last changed and the
//! moment it last became true. The host gives every moment; the step never
//! stamps them.
//!
//! What a record knows is bounded by `MAX_KNOWN_SIZE`: one unit for `here`,
//! `clear`, each resource and each fact, plus the size of each value held.
//! The loader refuses a plan whose new record would know more, a saved record
//! past it is refused, and a `known` that would pass it changes nothing.

use primer_plan::limits::MAX_KNOWN_SIZE;
use primer_plan::{FactId, Measure, Place, ResourceId, RowId, Tables, TypeKind, Value};

use crate::eval::Budget;
use crate::event::{Moment, Side};

/// A resource's state.
#[derive(Clone, Debug, PartialEq)]
pub enum ResourceState {
    Loading,
    Ready(Value),
    Failed,
    /// Not told here: what only her device knows, as the server's record
    /// holds it once it has taken the record back (an `arrive` on the
    /// server, [`Known::give_back_holders_own`]). No value, never changed;
    /// a host never hands it in. It reads as `none` and its state as
    /// `loading`, and a derive that reads it is open ([`crate::eval`]).
    Open,
}

impl ResourceState {
    /// The word a program reads it as, one of [`primer_plan::RESOURCE_STATES`]:
    /// an open resource reads as loading.
    pub(crate) fn word(&self) -> &'static str {
        match self {
            ResourceState::Loading | ResourceState::Open => "loading",
            ResourceState::Ready(_) => "ready",
            ResourceState::Failed => "failed",
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            ResourceState::Loading => "loading",
            ResourceState::Ready(_) => "ready",
            ResourceState::Failed => "failed",
            ResourceState::Open => "open",
        }
    }
}

/// A resource as the record knows it. `changed` is `None` for a resource no
/// `known` has given: it is loading.
#[derive(Clone, Debug, PartialEq)]
pub struct ResourceKnown {
    pub state: ResourceState,
    pub changed: Option<Moment>,
}

/// A fact as the record knows it. `changed` is `None` for a fact no `known`
/// has given: it holds its starting value.
#[derive(Clone, Debug, PartialEq)]
pub struct FactKnown {
    pub value: Value,
    pub changed: Option<Moment>,
    pub became_true: Option<Moment>,
}

impl FactKnown {
    fn start(value: Value) -> FactKnown {
        FactKnown {
            value,
            changed: None,
            became_true: None,
        }
    }
}

/// Everything a record knows.
#[derive(Clone, Debug, PartialEq)]
pub struct Known {
    /// One per row of `resources`, in order.
    pub resources: Vec<ResourceKnown>,
    /// One per row of `facts`, in order.
    pub facts: Vec<FactKnown>,
    pub here: FactKnown,
    pub clear: FactKnown,
}

/// Which fact a `known` item gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KnownFact {
    Here,
    Clear,
    Fact(FactId),
}

/// One new value in a `known` event, with its moments as the host gave them.
#[derive(Clone, Debug, PartialEq)]
pub enum KnownItem {
    Resource {
        resource: ResourceId,
        state: ResourceState,
        changed: Moment,
    },
    Fact {
        fact: KnownFact,
        value: Value,
        changed: Moment,
        became_true: Option<Moment>,
    },
}

/// Whether a fact's value and moments go together: a moment it became true
/// only for a boolean and only once it has changed, never after its last
/// change; and a boolean that is true became true at its last change. The
/// one rule, for a `known` item (step 1) and a saved record alike.
pub(crate) fn fact_holds(boolean: bool, value: &Value, changed: Option<Moment>, became_true: Option<Moment>) -> bool {
    let Some(changed) = changed else {
        return became_true.is_none();
    };
    if became_true.is_some_and(|at| at > changed) {
        return false;
    }
    if !boolean {
        return became_true.is_none();
    }
    match value {
        Value::Bool(true) => became_true == Some(changed),
        Value::Bool(false) => true,
        _ => false,
    }
}

/// Whether a holder of a record, her device or the server, keeps its own
/// of the row `item` names, which the record takes whole when it changes
/// hands and never compares with what it held (the build plan's 2.8 and
/// 2.11): `here` and `clear` always, and a fact or resource row the plan
/// marks holder-owned (`holder`). The one rule: the machine knows no row by
/// its name.
pub fn holders_own(t: &Tables, item: &KnownItem) -> bool {
    match item {
        KnownItem::Fact {
            fact: KnownFact::Here | KnownFact::Clear,
            ..
        } => true,
        KnownItem::Fact {
            fact: KnownFact::Fact(id),
            ..
        } => t.facts.get(id.index()).is_some_and(|row| row.holder),
        KnownItem::Resource { resource, .. } => t.resources.get(resource.index()).is_some_and(|row| row.holder),
    }
}

/// What a holder hands in on an `arrive` ([`holders_own`]): each
/// holder-owned row `holder` has learned, as it has it, whole, its value and
/// its moments, in row order (`here`, `clear`, the facts, the resources). A
/// row it never learned is not handed in: the `arrive` gives it back to its
/// start ([`Known::give_back_holders_own`]).
pub fn holders_items(t: &Tables, holder: &Known) -> Vec<KnownItem> {
    let fact = |fact: KnownFact, held: &FactKnown| {
        held.changed.map(|changed| KnownItem::Fact {
            fact,
            value: held.value.clone(),
            changed,
            became_true: held.became_true,
        })
    };
    let mut items: Vec<KnownItem> = [fact(KnownFact::Here, &holder.here), fact(KnownFact::Clear, &holder.clear)].into_iter().flatten().collect();
    for (i, (held, row)) in holder.facts.iter().zip(&t.facts).enumerate() {
        if row.holder {
            items.extend(fact(KnownFact::Fact(FactId(u32::try_from(i).unwrap_or(u32::MAX))), held));
        }
    }
    for (i, (held, row)) in holder.resources.iter().zip(&t.resources).enumerate() {
        if let Some(changed) = held.changed.filter(|_| row.holder) {
            items.push(KnownItem::Resource {
                resource: ResourceId(u32::try_from(i).unwrap_or(u32::MAX)),
                state: held.state.clone(),
                changed,
            });
        }
    }
    items
}

/// What `mine` knows that `record` does not: each value that differs from
/// the record's, in value or in any moment it carries, and changed no
/// earlier. A device gives it to its copy as news; a host reads it for its
/// own record too.
pub fn news_of(mine: &Known, record: &Known) -> Vec<KnownItem> {
    let newer = |a: Option<Moment>, b: Option<Moment>| a.is_some() && a >= b;
    let mut items = Vec::new();
    let facts = [(KnownFact::Here, &mine.here, &record.here), (KnownFact::Clear, &mine.clear, &record.clear)]
        .into_iter()
        .chain(
            mine.facts
                .iter()
                .zip(&record.facts)
                .enumerate()
                .map(|(i, (a, b))| (KnownFact::Fact(FactId(u32::try_from(i).unwrap_or(u32::MAX))), a, b)),
        );
    for (fact, a, b) in facts {
        if let Some(changed) = a.changed.filter(|_| a != b && newer(a.changed, b.changed)) {
            items.push(KnownItem::Fact {
                fact,
                value: a.value.clone(),
                changed,
                became_true: a.became_true,
            });
        }
    }
    for (i, (a, b)) in mine.resources.iter().zip(&record.resources).enumerate() {
        if let Some(changed) = a.changed.filter(|_| a != b && newer(a.changed, b.changed)) {
            items.push(KnownItem::Resource {
                resource: ResourceId(u32::try_from(i).unwrap_or(u32::MAX)),
                state: a.state.clone(),
                changed,
            });
        }
    }
    items
}

/// Whether a type row is `boolean`.
pub(crate) fn is_boolean(t: &Tables, ty: primer_plan::TypeId) -> bool {
    matches!(t.type_kind(ty), Some(TypeKind::Boolean))
}

/// The size a value counts for in what a record knows, or `None` past the
/// size rule. A walk that stops at the rule.
fn value_size_with(value: &Value, max_value_size: u32) -> Option<u32> {
    value.measure_with(max_value_size).map(|m: Measure| m.size)
}

impl Known {
    /// What a new record knows: every resource loading, every fact at its
    /// starting value, `here` and `clear` false, nothing changed. `None` on
    /// a plan whose starting values are missing, which the loader refuses.
    /// A host starts what it knows of a person from here too.
    pub fn start(t: &Tables) -> Option<Known> {
        let mut facts = Vec::with_capacity(t.facts.len());
        for row in &t.facts {
            facts.push(FactKnown::start(t.data.get(row.start.index())?.clone()));
        }
        Some(Known {
            resources: t
                .resources
                .iter()
                .map(|_| ResourceKnown {
                    state: ResourceState::Loading,
                    changed: None,
                })
                .collect(),
            facts,
            here: FactKnown::start(Value::Bool(false)),
            clear: FactKnown::start(Value::Bool(false)),
        })
    }

    /// Every holder-owned row ([`holders_own`]) back to its start, as a new
    /// record knows it ([`Known::start`]), on `side`: `here` and `clear`
    /// false, a marked fact its starting value, a marked resource loading,
    /// none of them changed. On the server a marked `client` resource is
    /// then open ([`Known::open_holders_own`]): what only her device knows is
    /// not told there, so it is not read as empty. An `arrive` does this
    /// before it learns its items, so nothing another holder knew survives
    /// the record changing hands; a host does it to what it knows of a
    /// person as a new device is made, on the client.
    pub fn give_back_holders_own(&mut self, t: &Tables, side: Side) {
        self.here = FactKnown::start(Value::Bool(false));
        self.clear = FactKnown::start(Value::Bool(false));
        for (held, row) in self.facts.iter_mut().zip(&t.facts) {
            if row.holder
                && let Some(start) = t.data.get(row.start.index())
            {
                *held = FactKnown::start(start.clone());
            }
        }
        for (held, row) in self.resources.iter_mut().zip(&t.resources) {
            if row.holder {
                *held = ResourceKnown {
                    state: ResourceState::Loading,
                    changed: None,
                };
            }
        }
        if side == Side::Server {
            self.open_holders_own(t);
        }
    }

    /// The server's side of the give-back: each holder-owned `client`
    /// resource open ([`ResourceState::Open`]), with no moment, whatever was
    /// held. Only her device knows it, so the server is never told it and
    /// does not read it as empty. An `arrive` on the server does this as it
    /// gives back ([`Known::give_back_holders_own`]), and every record the
    /// server starts holds it from its start (`begin` on the server, a join
    /// there among it, `Record::forwarded`, and the server's step of a
    /// `start`, so a record made fresh holds it too). Nothing else changes: `here`,
    /// `clear` and a marked fact are the server's own, as its host hands
    /// them in.
    pub fn open_holders_own(&mut self, t: &Tables) {
        for (held, row) in self.resources.iter_mut().zip(&t.resources) {
            if row.holder && row.from == Place::Client {
                *held = ResourceKnown {
                    state: ResourceState::Open,
                    changed: None,
                };
            }
        }
    }

    /// What is known as a record started on `side` holds it: on the server
    /// with what only her device knows open ([`Known::open_holders_own`]),
    /// on a client as handed in.
    pub fn as_started_on(&self, t: &Tables, side: Side) -> Known {
        let mut known = self.clone();
        if side == Side::Server {
            known.open_holders_own(t);
        }
        known
    }

    /// What is known once every holder-owned row is given back on `side`
    /// ([`Known::give_back_holders_own`]), and its size, from `size`, the
    /// size before: each row given back counts its start in place of what
    /// it held. `None` past the size rule.
    pub(crate) fn given_back(&self, t: &Tables, side: Side, size: u32, max_value_size: u32) -> Option<(Known, u32)> {
        let mut back = self.clone();
        back.give_back_holders_own(t, side);
        let size = self.resized(&back, size, max_value_size)?;
        Some((back, size))
    }

    /// What is known once what only her device knows is open
    /// ([`Known::open_holders_own`]), and its size, from `size`, the size
    /// before: the server's step of a `start` holds it so. `None` past the
    /// size rule.
    pub(crate) fn opened(&self, t: &Tables, size: u32, max_value_size: u32) -> Option<(Known, u32)> {
        let mut open = self.clone();
        open.open_holders_own(t);
        let size = self.resized(&open, size, max_value_size)?;
        Some((open, size))
    }

    /// The size of `after`, from `size`, this one's: each entry that differs
    /// counts its own in place of this one's. `None` past the size rule.
    fn resized(&self, after: &Known, size: u32, max_value_size: u32) -> Option<u32> {
        let mut size = size;
        let facts = [(&self.here, &after.here), (&self.clear, &after.clear)].into_iter().chain(self.facts.iter().zip(&after.facts));
        for (before, after) in facts {
            if before != after {
                size = size
                    .saturating_sub(Known::fact_size_with(before, max_value_size)?)
                    .saturating_add(Known::fact_size_with(after, max_value_size)?);
            }
        }
        for (before, after) in self.resources.iter().zip(&after.resources) {
            if before != after {
                size = size
                    .saturating_sub(Known::resource_size_with(before, max_value_size)?)
                    .saturating_add(Known::resource_size_with(after, max_value_size)?);
            }
        }
        Some(size)
    }

    /// The size of one resource's entry under an explicit `max_value_size`.
    pub(crate) fn resource_size_with(known: &ResourceKnown, max_value_size: u32) -> Option<u32> {
        match &known.state {
            ResourceState::Ready(value) => value_size_with(value, max_value_size).map(|size| size.saturating_add(1)),
            ResourceState::Loading | ResourceState::Failed | ResourceState::Open => Some(1),
        }
    }

    /// The size of one fact's entry under an explicit `max_value_size`.
    pub(crate) fn fact_size_with(known: &FactKnown, max_value_size: u32) -> Option<u32> {
        value_size_with(&known.value, max_value_size).map(|size| size.saturating_add(1))
    }

    /// The fact a `known` item names.
    pub(crate) fn fact(&self, fact: KnownFact) -> Option<&FactKnown> {
        match fact {
            KnownFact::Here => Some(&self.here),
            KnownFact::Clear => Some(&self.clear),
            KnownFact::Fact(id) => self.facts.get(id.index()),
        }
    }

    /// Step 2 for one item checked in step 1: its value and moments replace
    /// the stored ones. A host keeps what it knows of a person the same way.
    pub fn learn(&mut self, item: KnownItem) {
        match item {
            KnownItem::Resource {
                resource,
                state,
                changed,
            } => {
                if let Some(known) = self.resources.get_mut(resource.index()) {
                    *known = ResourceKnown {
                        state,
                        changed: Some(changed),
                    };
                }
            }
            KnownItem::Fact {
                fact,
                value,
                changed,
                became_true,
            } => {
                let known = match fact {
                    KnownFact::Here => Some(&mut self.here),
                    KnownFact::Clear => Some(&mut self.clear),
                    KnownFact::Fact(id) => self.facts.get_mut(id.index()),
                };
                if let Some(known) = known {
                    *known = FactKnown {
                        value,
                        changed: Some(changed),
                        became_true,
                    };
                }
            }
        }
    }

    /// Whether what a saved record knows is one a step could have left over
    /// this plan, with the record's last `now`: one entry per row, each
    /// value measured before it is type checked, the total inside
    /// `MAX_KNOWN_SIZE`, every moment at or before `now` (so none at all
    /// when there is no `now`), an entry never changed still at its start
    /// (a resource loading or open, and an open one never changed), and each
    /// fact's moments going together. The total, or `None`.
    pub(crate) fn holds(&self, t: &Tables, now: Option<Moment>, budget: &mut Budget) -> Option<u32> {
        if self.resources.len() != t.resources.len() || self.facts.len() != t.facts.len() {
            return None;
        }
        let by_now = |m: Option<Moment>| m.is_none_or(|m| now.is_some_and(|now| m <= now));
        let mut total: u32 = 2;
        let mut add = |size: u32, budget: &mut Budget| -> Option<()> {
            total = total.saturating_add(size);
            // Once for measuring, once for fitting.
            budget.take_opt(size.saturating_mul(2))?;
            (total <= MAX_KNOWN_SIZE).then_some(())
        };
        let max_val = budget.max_value_size();
        for (known, row) in self.resources.iter().zip(&t.resources) {
            add(Known::resource_size_with(known, max_val)?, budget)?;
            let fits = match &known.state {
                ResourceState::Ready(value) => t.fits_with(value, row.ty, max_val),
                ResourceState::Loading | ResourceState::Failed | ResourceState::Open => true,
            };
            // Open only as an `arrive` leaves it: never changed.
            let started = match known.state {
                ResourceState::Open => known.changed.is_none(),
                ResourceState::Loading => true,
                ResourceState::Ready(_) | ResourceState::Failed => known.changed.is_some(),
            };
            if !fits || !started || !by_now(known.changed) {
                return None;
            }
        }
        for (known, row) in self.facts.iter().zip(&t.facts) {
            add(Known::fact_size_with(known, max_val)?, budget)?;
            let start = t.data.get(row.start.index())?;
            if known.changed.is_none() {
                budget.take_opt(value_size_with(start, max_val)?)?;
                if known.value != *start {
                    return None;
                }
            }
            if !t.fits_with(&known.value, row.ty, max_val)
                || !fact_holds(is_boolean(t, row.ty), &known.value, known.changed, known.became_true)
                || !by_now(known.changed)
            {
                return None;
            }
        }
        for core in [&self.here, &self.clear] {
            let boolean = matches!(core.value, Value::Bool(_));
            let start = core.changed.is_some() || core.value == Value::Bool(false);
            if !boolean || !start || !fact_holds(true, &core.value, core.changed, core.became_true) || !by_now(core.changed) {
                return None;
            }
        }
        Some(total)
    }
}
