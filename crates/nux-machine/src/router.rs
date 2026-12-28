//! The router's value and its functions.
//!
//! In a plan with a router the stack is the value of one root slot, and
//! nothing else: the record's `presented` list stays empty, and every
//! question the step asks of the stack is answered from this value. The
//! value is an ordinary record of an ordinary shape (the loader checks the
//! slot has it):
//!
//! - the router: `{entries, next}`, the entries bottom first and the id the
//!   next new entry takes;
//! - an entry: `{id, route, params, query}`, its id a number, its route the
//!   row of `stack_routes` by number, its parameter values a list of texts,
//!   and the query of the address it came from, a text: without its `?`,
//!   any `#fragment` cut off, not decoded, and empty when `path` made it;
//! - a place, which `path` makes and an address is matched to (a
//!   location): `{route, params, query}`.
//!
//! Two pages are the same page, for `go` finding one and `open` keeping
//! one, when route, parameters and query are all the same.
//!
//! An entry's id is its instance number in every effect and event. Ids come
//! from `next`, which only grows, so within a record no id is used twice on
//! the stack and they rise up it. An id is one entry's only on the stack:
//! two kept entries may hold the same id (two pushes no action stored, on
//! one router), so an id names an entry only together with its route and
//! arguments, and every use but a `for` key the author writes compares the
//! whole entry.

use primer_plan::limits::{MAX_ENTRY_ID, MAX_PRESENTED};
use primer_plan::{FieldRow, Measure, Number, Presentation, RouterOp, RowId, StackRouteId, Swipe, Tables, Value};

use crate::eval::{Budget, Trip, TripKind};
use crate::event::Instance;

/// The empty stack, whose first entry takes id 1.
pub(crate) fn empty() -> Value {
    Value::Record(vec![Value::List(Vec::new()), number(1)])
}

/// Restores `previous` router entries while preserving `current`'s higher
/// `next` entry ID watermark so any entry kept in another root slot stays
/// strictly below `router.next`.
pub(crate) fn restore_with_watermark(previous: &Value, current: &Value) -> Option<Value> {
    let (prev_entries, prev_next) = parts(previous)?;
    let (_, curr_next) = parts(current)?;
    Some(Value::Record(vec![
        Value::List(prev_entries.to_vec()),
        number(prev_next.max(curr_next)),
    ]))
}

fn number(n: u64) -> Value {
    Value::Number(Number::saturate(n as f64))
}

/// A number that is a whole count, as an id or a row.
fn whole(value: &Value) -> Option<u64> {
    match value {
        Value::Number(n) if n.get() >= 0.0 && n.get().fract() == 0.0 && n.get() <= MAX_ENTRY_ID as f64 => {
            Some(n.get() as u64)
        }
        _ => None,
    }
}

/// The entries of a router value, bottom first, and its next id.
pub(crate) fn parts(router: &Value) -> Option<(&[Value], u64)> {
    match router {
        Value::Record(fields) => match fields.as_slice() {
            [Value::List(entries), next] => Some((entries.as_slice(), whole(next)?)),
            _ => None,
        },
        _ => None,
    }
}

/// Where a page is: its route, its parameter values and its query. Two
/// pages are the same page when all three are.
pub(crate) type At<'a> = (StackRouteId, &'a [Value], &'a str);

/// An entry's id, route, parameter values and query.
pub(crate) fn entry(value: &Value) -> Option<(u64, StackRouteId, &[Value], &str)> {
    match value {
        Value::Record(fields) => match fields.as_slice() {
            [id, route, Value::List(params), Value::Text(query)] => {
                let route = u32::try_from(whole(route)?).ok()?;
                Some((whole(id)?, StackRouteId(route), params.as_slice(), query.as_str()))
            }
            _ => None,
        },
        _ => None,
    }
}

/// A place's route, parameter values and query.
fn place(value: &Value) -> Option<At<'_>> {
    match value {
        Value::Record(fields) => match fields.as_slice() {
            [route, Value::List(params), Value::Text(query)] => {
                Some((StackRouteId(u32::try_from(whole(route)?).ok()?), params.as_slice(), query.as_str()))
            }
            _ => None,
        },
        _ => None,
    }
}

/// The record of an entry with this id, at this page.
fn made_entry(id: u64, (route, params, query): At<'_>) -> Value {
    Value::Record(vec![number(id), number(u64::from(route.0)), Value::List(params.to_vec()), Value::Text(query.to_owned())])
}

/// The location of a route, its parameter values and a query, as `path`
/// and an address make one.
pub(crate) fn location(route: StackRouteId, params: Vec<Value>, query: String) -> Value {
    Value::Record(vec![number(u64::from(route.0)), Value::List(params), Value::Text(query)])
}

/// The place `path` makes of a route and its parameter values, each a
/// text: its query is empty.
pub(crate) fn path(t: &Tables, route: StackRouteId, params: Vec<Value>) -> Result<Value, TripKind> {
    let row = t.stack_routes.get(route.index()).ok_or(TripKind::BadIndex { table: "stack_routes" })?;
    if row.params.len as usize != params.len() {
        return Err(TripKind::BadArguments);
    }
    if let Some(other) = params.iter().find(|value| !matches!(value, Value::Text(_))) {
        return Err(TripKind::WrongKind {
            expected: "text",
            found: other.kind(),
        });
    }
    Ok(location(route, params, String::new()))
}

fn not_router(value: &Value) -> TripKind {
    TripKind::WrongKind {
        expected: "router",
        found: value.kind(),
    }
}

/// One of the router's functions over a router (`push`, `back`, `replace`,
/// `go` or `empty`; `open` is [`open`]) and, for `push`, `replace` and `go`, a place. Pure: the stack changes only when an action stores
/// what this gives in the router's slot. The work is the caller's to
/// charge: the router's size, and the place's.
pub(crate) fn change(op: RouterOp, router: Value, place_value: Option<&Value>) -> Result<Value, TripKind> {
    let (entries, next) = parts(&router).ok_or_else(|| not_router(&router))?;
    let mut entries = entries.to_vec();
    let mut next = next;
    let new_entry = |next: &mut u64| -> Result<Value, TripKind> {
        let value = place_value.ok_or(TripKind::StackUnderflow)?;
        let at = place(value).ok_or(TripKind::WrongKind {
            expected: "place",
            found: value.kind(),
        })?;
        let id = *next;
        if id >= MAX_ENTRY_ID {
            return Err(TripKind::ValueLimit);
        }
        *next = id.saturating_add(1);
        Ok(made_entry(id, at))
    };
    match op {
        RouterOp::Push => {
            let made = new_entry(&mut next)?;
            entries.push(made);
        }
        RouterOp::Back => {
            entries.pop();
        }
        // No entries and the same next id, as `emptied` leaves it.
        RouterOp::Empty => {
            entries.clear();
        }
        RouterOp::Replace => {
            entries.pop();
            let made = new_entry(&mut next)?;
            entries.push(made);
        }
        RouterOp::Go => {
            let value = place_value.ok_or(TripKind::StackUnderflow)?;
            let wanted = place(value).ok_or(TripKind::WrongKind {
                expected: "place",
                found: value.kind(),
            })?;
            let at = |entry: &Value| entry_at(entry) == Some(wanted);
            match entries.iter().rposition(at) {
                // The top entry is that place: unchanged. One below: the
                // entries over the nearest such one go.
                Some(found) => entries.truncate(found.saturating_add(1)),
                None => {
                    let made = new_entry(&mut next)?;
                    entries.push(made);
                }
            }
        }
        RouterOp::New
        | RouterOp::Path { .. }
        | RouterOp::Open
        | RouterOp::Top
        | RouterOp::Depth
        | RouterOp::EntryId
        | RouterOp::EntryRoute
        | RouterOp::EntryParam(_)
        | RouterOp::EntryPresented
        | RouterOp::Query(_) => return Err(TripKind::BadCode),
    }
    Ok(Value::Record(vec![Value::List(entries), number(next)]))
}

/// One page of the chain `open` puts up: its row, where each of its
/// parameter values is among the place's own values, and whether it is the
/// place's own page, which keeps the place's query; a page beneath it has
/// the empty query.
pub(crate) type Page = (StackRouteId, Vec<usize>, bool);

/// The chain `open` puts up for a place: the rows its row is nested under,
/// outermost first, then its own. Each page holds no values, only where its
/// values are among the place's: the place's row holds its own in order,
/// and a parent's are those its child's `fills` name, by position, among
/// the child's (the loader holds `fills` to one position per parameter of
/// the parent, each among the child's own). No name is read. At most
/// `MAX_PRESENTED` pages, as many as the stack may hold: a longer chain
/// trips as a 33rd page presented does.
///
/// The work: one row read per page, and per parent one position read and
/// one looked up per parameter of the parent, at most `MAX_ROUTE_PARAMS`
/// (8). So at most `1 + MAX_ROUTE_PARAMS` units per page, and the caller's
/// charge of the chain's length counts it to within that fixed factor; the
/// place's own positions are one per value of the place, counted by the
/// place's size.
pub(crate) fn chain(t: &Tables, place_value: &Value) -> Result<Vec<Page>, TripKind> {
    let (route, params, _) = place(place_value).ok_or(TripKind::WrongKind {
        expected: "place",
        found: place_value.kind(),
    })?;
    let row = |route: StackRouteId| t.stack_routes.get(route.index()).ok_or(TripKind::BadIndex { table: "stack_routes" });
    let mut chain: Vec<Page> = vec![(route, (0..params.len()).collect(), true)];
    let mut at = row(route)?;
    while let Some(parent) = at.parent {
        if chain.len() >= MAX_PRESENTED as usize {
            return Err(TripKind::PresentedLimit);
        }
        let below = chain.last().map(|(_, positions, _)| positions.as_slice()).unwrap_or_default();
        let positions = at
            .fills
            .iter()
            .map(|fill| below.get(usize::from(*fill)).copied().ok_or(TripKind::BadIndex { table: "stack_routes" }))
            .collect::<Result<Vec<usize>, TripKind>>()?;
        chain.push((parent, positions, false));
        at = row(parent)?;
    }
    chain.reverse();
    Ok(chain)
}

/// The values a page of `chain` holds, as the place's own: the place's
/// value at each of its positions.
fn page_values<'a>(params: &'a [Value], positions: &'a [usize]) -> impl Iterator<Item = Option<&'a Value>> + 'a {
    positions.iter().map(move |at| params.get(*at))
}

/// The query a page of `chain` holds: the place's for its own page, empty
/// for a page beneath it.
fn page_query(query: &str, own: bool) -> &str {
    if own { query } else { "" }
}

/// What `open` of `place_value` over `router` leaves, worked out before
/// anything is copied: how many entries at the bottom of the stack it
/// keeps, and the measure of the router it gives, so the caller charges
/// the copies before [`open`] makes them, as a `concat` is charged.
///
/// The entries kept are those at the bottom of the stack that are the
/// chain's first pages: the same route, the same parameter values and the
/// same query at the same position. From the first that differs every page is a new
/// entry with an id from the counter, since ids rise up the stack; past
/// the largest id is a value limit, as for a `push`, and so is a router
/// past the size rule.
///
/// The work: comparing reads each compared entry once and, of the place,
/// no more of a value than the entry's own (equality stops at the shorter
/// text), so at most the stack's size; measuring the kept entries reads
/// them once more, at most the stack's size again; and each new page is
/// measured by one text length per value, at most `MAX_ROUTE_PARAMS` per
/// page, counted by the chain's length. All of it is in what the caller
/// already charged: the stack's size, the place's and the chain's length.
pub(crate) fn open_measure(router: &Value, place_value: &Value, chain: &[Page], max_value_size: u32) -> Result<(usize, Measure), TripKind> {
    let (entries, next) = parts(router).ok_or_else(|| not_router(router))?;
    let (_, params, query) = place(place_value).ok_or(TripKind::WrongKind {
        expected: "place",
        found: place_value.kind(),
    })?;
    let same = |entry: &Value, (route, positions, own): &Page| match entry_at(entry) {
        Some((at, held, kept)) => {
            at == *route
                && held.len() == positions.len()
                && held.iter().zip(page_values(params, positions)).all(|(held, value)| Some(held) == value)
                && kept == page_query(query, *own)
        }
        None => false,
    };
    let shared = entries.iter().zip(chain).take_while(|&(entry, page)| same(entry, page)).count();
    let fresh = chain.len().saturating_sub(shared) as u64;
    if fresh > 0 && next.saturating_add(fresh) > MAX_ENTRY_ID {
        return Err(TripKind::ValueLimit);
    }
    let mut measures: Vec<Measure> = Vec::with_capacity(chain.len());
    for entry in entries.iter().take(shared) {
        measures.push(entry.measure_with(max_value_size).ok_or(TripKind::ValueLimit)?);
    }
    for (_, positions, own) in chain.iter().skip(shared) {
        let values = page_values(params, positions)
            .map(|value| {
                value
                    .and_then(|v| v.measure_with(max_value_size))
                    .ok_or(TripKind::BadIndex { table: "stack_routes" })
            })
            .collect::<Result<Vec<Measure>, TripKind>>()?;
        let query = Measure::text(page_query(query, *own).len());
        measures.push(Measure::holding([Measure::LEAF, Measure::LEAF, Measure::holding(values), query]));
    }
    let measure = Measure::holding([Measure::holding(measures), Measure::LEAF]);
    if !measure.admitted_with(max_value_size) {
        return Err(TripKind::ValueLimit);
    }
    Ok((shared, measure))
}

/// `open`: the router with its stack replaced by `chain` (bottom first),
/// keeping the `shared` entries at its bottom with their ids, and so their
/// state, and making every other page a new entry with the next id, as
/// [`open_measure`] worked out. The stack already the chain is given back
/// as it is. Pure, as the other functions are; it copies exactly what
/// [`open_measure`] measured, which the caller charges first.
pub(crate) fn open(router: Value, place_value: &Value, chain: Vec<Page>, shared: usize) -> Result<Value, TripKind> {
    let (entries, mut next) = parts(&router).ok_or_else(|| not_router(&router))?;
    let (_, params, query) = place(place_value).ok_or(TripKind::WrongKind {
        expected: "place",
        found: place_value.kind(),
    })?;
    let mut opened: Vec<Value> = entries.iter().take(shared).cloned().collect();
    for (route, positions, own) in chain.into_iter().skip(shared) {
        if next >= MAX_ENTRY_ID {
            return Err(TripKind::ValueLimit);
        }
        let values = page_values(params, &positions)
            .map(|value| value.cloned().ok_or(TripKind::BadIndex { table: "stack_routes" }))
            .collect::<Result<Vec<Value>, TripKind>>()?;
        opened.push(made_entry(next, (route, &values, page_query(query, own))));
        next = next.saturating_add(1);
    }
    Ok(Value::Record(vec![Value::List(opened), number(next)]))
}

/// The settle: what a store of `value` to the router's slot leaves, which
/// holds `current`. Walking `value`'s entries from the bottom, an entry is
/// kept when no entry beneath it was re-made, its id is above the one
/// beneath it, and either `current` holds the same entry (id, route and
/// parameter values) or its id is at or past `current`'s next id, which
/// no entry of the record has had. Any other entry is re-made with the
/// next id from the counter, and every entry above it too: an entry that
/// left and comes back in an old value is a new visit. The next id is the
/// largest of `current`'s, `value`'s and one past the largest id now in
/// it, so it never goes down. A value the functions made from `current`
/// keeps every id. A value that is not a router, or holds something that
/// is not an entry, is given back as it is, for the commit to refuse.
/// The work is the caller's to charge: the two stacks' lengths.
pub(crate) fn settle(current: &Value, value: Value) -> Result<Value, TripKind> {
    let (Some((held, next)), Some((entries, given))) = (parts(current), parts(&value)) else {
        return Ok(value);
    };
    if !entries.iter().all(|e| entry(e).is_some()) {
        return Ok(value);
    }
    let mut settled = Vec::with_capacity(entries.len());
    let mut counter = next;
    let mut below = 0;
    let mut remade = false;
    for value in entries {
        let Some((id, route, params, query)) = entry(value) else {
            return Err(TripKind::BadCode);
        };
        let same = || {
            held.binary_search_by_key(&id, |e| entry(e).map_or(0, |(id, _, _, _)| id))
                .ok()
                .and_then(|at| held.get(at))
                .is_some_and(|e| e == value)
        };
        let kept = !remade && id > below && id < MAX_ENTRY_ID && (id >= next || same());
        if kept {
            counter = counter.max(id.saturating_add(1));
            below = id;
            settled.push(value.clone());
        } else {
            if counter >= MAX_ENTRY_ID {
                return Err(TripKind::ValueLimit);
            }
            remade = true;
            below = counter;
            settled.push(made_entry(counter, (route, params, query)));
            counter = counter.saturating_add(1);
        }
    }
    Ok(Value::Record(vec![Value::List(settled), number(counter.max(given))]))
}

/// The page an entry is at: its route, parameter values and query.
fn entry_at(value: &Value) -> Option<At<'_>> {
    entry(value).map(|(_, route, params, query)| (route, params, query))
}

/// The top entry as an optional, and the depth.
pub(crate) fn top(router: &Value) -> Result<Value, TripKind> {
    let (entries, _) = parts(router).ok_or_else(|| not_router(router))?;
    Ok(entries.last().cloned().map_or(Value::None, Value::some))
}

pub(crate) fn depth(router: &Value) -> Result<Value, TripKind> {
    let (entries, _) = parts(router).ok_or_else(|| not_router(router))?;
    Ok(number(entries.len() as u64))
}

/// An entry's id, its route's name, a parameter value by position, or the
/// first value of a name in its query ([`crate::address::query_value`]).
pub(crate) fn read(t: &Tables, op: RouterOp, value: &Value) -> Result<Value, TripKind> {
    let (id, route, params, query) = entry(value).ok_or(TripKind::WrongKind {
        expected: "entry",
        found: value.kind(),
    })?;
    match op {
        RouterOp::EntryId => Ok(number(id)),
        RouterOp::EntryRoute => {
            let name = t
                .stack_routes
                .get(route.index())
                .and_then(|row| t.string(row.name))
                .ok_or(TripKind::BadIndex { table: "stack_routes" })?;
            Ok(Value::Text(name.to_owned()))
        }
        RouterOp::EntryParam(position) => {
            params.get(position as usize).cloned().ok_or(TripKind::BadIndex { table: "path_params" })
        }
        RouterOp::Query(name) => {
            let name = t.string(name).ok_or(TripKind::BadIndex { table: "strings" })?;
            Ok(Value::Text(crate::address::query_value(query, name)))
        }
        _ => Err(TripKind::BadCode),
    }
}

/// Whether `value` (a stack entry) has settled its presentation (`e.presented`),
/// checked against `settled` (sorted ascending by [`Instance`]).
pub(crate) fn entry_presented(value: &Value, settled: &[Instance]) -> Result<Value, TripKind> {
    let (id, _, _, _) = entry(value).ok_or(TripKind::WrongKind {
        expected: "entry",
        found: value.kind(),
    })?;
    Ok(Value::Bool(settled.binary_search(&Instance(id)).is_ok()))
}

/// One entry of the stack as the step reads it: its id as its instance,
/// and its route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub instance: Instance,
    pub route: StackRouteId,
}

/// The entries of a router value, bottom first; none for a value that is
/// not one.
pub(crate) fn entries(router: &Value) -> Vec<Entry> {
    let Some((entries, _)) = parts(router) else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(entry)
        .map(|(id, route, _, _)| Entry {
            instance: Instance(id),
            route,
        })
        .collect()
}

/// How many entries a router value holds.
pub(crate) fn count(router: &Value) -> usize {
    parts(router).map_or(0, |(entries, _)| entries.len())
}

/// The entry of a router value with this instance number.
pub(crate) fn find(router: &Value, instance: Instance) -> Option<&Value> {
    let (entries, _) = parts(router)?;
    entries.iter().find(|value| entry(value).is_some_and(|(id, _, _, _)| id == instance.0))
}

/// Whether a `closed` takes an entry of this row off the stack: the row is a
/// sheet whose swipe presses a control, or a push whose swipe is not `none`.
/// The host sends one only when that control was not there to press (or,
/// for a push that says nothing, when the person swiped the page away); the
/// machine trusts it and does not look at the scene. A cover, a row whose
/// swipe is `none` and a sheet that says nothing have no swipe that closes
/// them.
pub(crate) fn closes(t: &Tables, route: StackRouteId) -> bool {
    t.stack_routes.get(route.index()).is_some_and(|row| {
        matches!(
            (row.presentation, row.swipe),
            (Presentation::Sheet | Presentation::Custom | Presentation::Fade, Swipe::Control { .. })
                | (Presentation::Push, Swipe::Unsaid | Swipe::Control { .. })
        )
    })
}

/// The router cut below the entry with this id: that entry and every entry
/// over it gone, its next id as it was. What a `closed` stores. A router
/// that does not hold the entry keeps every entry; a value that is not one
/// is given back as it is.
pub(crate) fn closed_at(router: &Value, instance: Instance) -> Value {
    match router {
        Value::Record(fields) => match fields.as_slice() {
            [Value::List(entries), next] => {
                let kept = entries
                    .iter()
                    .take_while(|value| entry(value).is_none_or(|(id, _, _, _)| id != instance.0))
                    .cloned()
                    .collect();
                Value::Record(vec![Value::List(kept), next.clone()])
            }
            _ => router.clone(),
        },
        _ => router.clone(),
    }
}

/// The router without its entries, keeping its next id: what the end of a
/// record leaves.
pub(crate) fn emptied(router: &Value) -> Value {
    let next = parts(router).map_or(1, |(_, next)| next);
    Value::Record(vec![Value::List(Vec::new()), number(next)])
}

/// Whether two router values hold the same entries, their next ids not
/// looked at: rule 1 of step 10 asks this of the router's slot. An entry
/// pushed and then taken off again in the same step leaves only its id
/// used, which nothing the author reads shows. Values that are not both
/// routers are compared whole.
pub(crate) fn same_stack(a: &Value, b: &Value) -> bool {
    match (parts(a), parts(b)) {
        (Some((a, _)), Some((b, _))) => a == b,
        _ => a == b,
    }
}

/// Whether some entry of `after` was not in `before`: every id `before`
/// gave out is below its next, so a new one is at or past it.
pub(crate) fn grew(before: &Value, after: &Value) -> bool {
    let next = parts(before).map_or(0, |(_, next)| next);
    entries(after).iter().any(|entry| entry.instance.0 >= next)
}

/// Whether a router value is a stack the router's slot may hold: at most
/// `MAX_PRESENTED` entries, and a stack in what is a stack's own
/// ([`primer_plan::stack_holds`]: ids rising and each below the next id,
/// which is from 1 to `MAX_ENTRY_ID`), the rule a router value anywhere
/// else is held to as well. That each entry is one a step of this plan
/// could make (its id at least 1 and below `MAX_ENTRY_ID`, its route a
/// row, as many parameters as the row takes, each a text) is the fit of
/// the value to its type (`Tables::fits`), which the caller has checked
/// first. The caller has measured it and charged its size.
pub(crate) fn holds(router: &Value) -> bool {
    count(router) <= MAX_PRESENTED as usize && primer_plan::stack_holds(router)
}

/// A router value with `next` as its next id, its entries kept: what a
/// commit that keeps an entry of a `push` no action stored leaves in the
/// router's slot, its next id moved past that entry's. Only a number changes, so its measure stays. A value
/// that is not a router is left as it is.
pub(crate) fn move_next(router: &mut Value, next: u64) {
    if let Value::Record(fields) = router {
        if let [Value::List(_), at] = fields.as_mut_slice() {
            *at = number(next);
        }
    }
}

/// The router's next id, in a plan with a router whose slot holds one:
/// every entry a step acts on has an id below it.
pub(crate) fn next_of(router: &Value) -> Option<u64> {
    parts(router).map(|(_, next)| next)
}

/// The door: whether every entry `values` bring into a step from outside
/// the record, read as `fields`, has an id the router has given out,
/// below the next id of `router` (the router slot's value as the step
/// began; `None` in a plan with no router, where it holds), and every
/// router value they bring is a stack (`Tables::largest_kept`). The values
/// have been measured (`measures`) and fitted to their fields; each is
/// walked once more, charged by its size.
pub(crate) fn given_out(
    t: &Tables,
    router: Option<&Value>,
    values: &[Value],
    measures: &[Measure],
    fields: &[FieldRow],
    budget: &mut Budget,
) -> Result<bool, Trip> {
    let Some(next) = router.and_then(next_of) else {
        return Ok(true);
    };
    let max_val = budget.max_value_size();
    for ((value, measure), field) in values.iter().zip(measures).zip(fields) {
        budget.spend_value(*measure, 0)?;
        if !t.largest_kept_with(value, field.ty, max_val).is_some_and(|largest| largest < next) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// What the stack's change over a step asks of the host: a `pop` for each
/// entry of `before` not in `after`, top first, then a `present` for each
/// entry of `after` not in `before`, bottom first, with its row's
/// presentation. Both stacks rise by id, so one walk of each finds them.
pub(crate) fn compare(t: &Tables, before: &[Entry], after: &[Entry]) -> (Vec<Instance>, Vec<(Entry, Presentation)>) {
    let kept = |list: &[Entry], entry: &Entry| list.binary_search_by_key(&entry.instance, |e| e.instance).is_ok();
    let left: Vec<Instance> = before.iter().rev().filter(|e| !kept(after, e)).map(|e| e.instance).collect();
    let came = after
        .iter()
        .filter(|e| !kept(before, e))
        .map(|e| {
            let presentation = t
                .stack_routes
                .get(e.route.index())
                .map_or(Presentation::Push, |row| row.presentation);
            (*e, presentation)
        })
        .collect();
    (left, came)
}
