//! What one host has counted of the person's `track`s, for the `count`
//! facts a plan reads (UNIV-7260). Beside the step, as [`crate::begin`] is:
//! pure, and the same code on her device and on the server.
//!
//! **The rule.** `count` on a host answers the last number the server told
//! it for that count, plus the tracks the host itself has made that the
//! number does not hold. A host never told anything starts from 0. On the
//! server, which is told nothing, the number is set only by hand (a test's
//! `given`), and every `track` it takes is its own.
//!
//! **Which tracks a number holds.** Every item a device says to the server
//! has a number, and the server keeps the last number it took from each
//! device (`taken`). The server tells a count with that device's `taken`:
//! the number holds every track the device said through it, so the device
//! drops its own tracks numbered at or below it. A track the device has not
//! said yet ([`Item::Waiting`]) has no number, so no number holds it, and
//! it stays added; it takes its number as it is said ([`Tally::numbered`]).
//! No track is added twice, and none is lost.
//!
//! A host that is told only by hand, the server, numbers its own tracks
//! with [`Tally::order`]: every track it takes until it is next told is
//! numbered alike, one past the last number it was told through, so being
//! told holds all of them and none after.
//!
//! **Moments.** A span (`count("x", within=7d)`) is judged on the host's
//! own clock: a track counts while `now` is less than its moment plus the
//! span. A track's moment is kept only while some count row of its name has
//! a span it could still be inside. Older than the longest such span it
//! folds ([`Folded`]): it loses its moment and keeps only its place in the
//! order, so a number told later still drops exactly the tracks it holds.
//! A name no row counts with a span is folded as it is tracked. Nothing is
//! capped.
//!
//! **What is kept, and what is worked out.** The tally keeps what it was
//! told and the tracks; the number a count row answers is worked out from
//! them, here and only here (`Tally::counts`). No host keeps the sum
//! beside what it knows: a host's `Known` holds each count as a fact, and
//! it learns a new number by the door every fact comes in, handed the
//! numbers that moved by [`Tally::news`], the one way out of the tally.
//! Every host calls it, and only where its tally changed or its clock
//! moved.
//!
//! **Told when.** Each number told is kept with the moment, on the host's
//! clock, it was told. A count told after a moment is not the tally's to
//! answer for that moment: a device replaying a closed app's wakes reads
//! such a count from what it knew then.
//!
//! **Keys.** What a host was told is kept by the count's event and span,
//! not by the plan's row, so it outlives a new version of the plan. A
//! version that adds a longer span for a name finds the tracks folded
//! before it without their moments: they count for no span row.

use std::collections::{BTreeMap, BTreeSet};

use primer_plan::{AnsweredBy, FactId, Plan, RowId, Tables, Value};

use crate::effect::SentId;
use crate::event::Moment;
use crate::known::{Known, KnownFact, KnownItem};
use crate::record::Sent;

/// The library whose `count` and `track` the tally reads, as a `use` names
/// it.
pub const PERSON: &str = "nuxie/person";

/// The function a count row's call is of.
pub const COUNT: &str = "count";

/// The send a track is.
pub const TRACK: &str = "track";

/// What one host has counted of the person's tracks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    /// The last number the host was told for each count, by the count's
    /// event and span, in the order first told.
    pub told: Vec<Told>,
    /// The tracks this host made whose moments it keeps, in the order made.
    pub own: Vec<Track>,
    /// The tracks this host made that have folded, by name, in the order a
    /// name first folded.
    pub folded: Vec<Folded>,
}

/// The last number a host was told for one count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Told {
    /// The event the count counts.
    pub event: String,
    /// Its span, in whole milliseconds, when it has one.
    pub within: Option<i64>,
    /// The number.
    pub number: u64,
    /// The last of this host's item numbers the number holds.
    pub through: u64,
    /// The moment, on this host's clock, it was told.
    pub at: Moment,
}

/// A track this host made, with its moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Track {
    /// The name it tracked.
    pub name: String,
    /// The moment of the step that told it, on this host's clock.
    pub at: Moment,
    /// Its place in the order.
    pub item: Item,
}

/// A track's place in the order of what its host says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    /// It has this item number.
    Numbered(u64),
    /// It is not said yet: the told send, by its id, waits to be said.
    Waiting(SentId),
}

/// The tracks of one name that have folded: no moments, only their places
/// in the order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folded {
    /// The name.
    pub name: String,
    /// By item number, lowest first: how many folded tracks have it. On her
    /// device each number is one track; the server numbers every track
    /// between two tellings alike.
    pub numbered: Vec<FoldedAt>,
    /// The folded tracks not said yet, by their told sends' ids.
    pub waiting: Vec<SentId>,
}

/// How many folded tracks of a name have one item number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FoldedAt {
    pub number: u64,
    pub tracks: u64,
}

/// The event and span of a count row: what its call of `nuxie/person`'s
/// `count` is handed, as the plan holds it (`FactRow::call`). None for any
/// other fact.
pub fn count_of(t: &Tables, fact: FactId) -> Option<(&str, Option<i64>)> {
    let call = t.facts.get(fact.index())?.call?;
    if t.string(call.library) != Some(PERSON) || t.string(call.function) != Some(COUNT) {
        return None;
    }
    let start = usize::try_from(call.arguments.start).ok()?;
    let end = usize::try_from(call.arguments.end()?).ok()?;
    let arguments = t.data.get(start..end)?;
    let Some(Value::Text(event)) = arguments.first() else {
        return None;
    };
    let within = match arguments.get(1) {
        Some(Value::Duration(ms)) => Some(*ms),
        _ => None,
    };
    Some((event.as_str(), within))
}

/// The raw name a told send tracks, when it is a send of `nuxie/person`'s
/// `track`, found by its row: the text its first parameter is given,
/// including names Nuxie reserves for its own events (`$...`,
/// [`crate::reserved`]).
pub fn raw_tracked_name<'s>(t: &Tables, sent: &'s Sent) -> Option<&'s str> {
    let row = t.externs.get(sent.send.index())?;
    let AnsweredBy::Library(by) = row.by else {
        return None;
    };
    if t.string(by) != Some(PERSON) || t.string(row.name) != Some(TRACK) {
        return None;
    }
    match sent.fields.first() {
        Some(Value::Text(name)) => Some(name.as_str()),
        _ => None,
    }
}

/// The name a told send tracks, when it is a send of `nuxie/person`'s
/// `track`, found by its row: the text its first parameter is given,
/// excluding names Nuxie reserves for its own events (`$...`,
/// [`crate::reserved`]).
pub fn tracked_name<'s>(t: &Tables, sent: &'s Sent) -> Option<&'s str> {
    raw_tracked_name(t, sent).filter(|name| !crate::events::reserved(name))
}

/// Each count row of the plan, with its event and span.
fn count_rows(t: &Tables) -> impl Iterator<Item = (FactId, &str, Option<i64>)> {
    (0..t.facts.len()).filter_map(move |at| {
        let fact = FactId(u32::try_from(at).ok()?);
        let (event, within) = count_of(t, fact)?;
        Some((fact, event, within))
    })
}

/// The counts `plan` reads, matching `apps/nuxie-device`'s `device_plans.counts`
/// shape: for each event name, its positive window durations in milliseconds,
/// sorted and deduplicated (an empty set for an unbounded `count(event)` only).
pub fn plan_counts(plan: &Plan) -> BTreeMap<String, BTreeSet<i64>> {
    let mut counts: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
    for (_, event, within) in count_rows(plan.tables()) {
        let windows = counts.entry(event.to_owned()).or_default();
        if let Some(window) = within.filter(|window| *window > 0) {
            windows.insert(window);
        }
    }
    counts
}

/// Whether a track made at `at` is inside the span `within` at `now`.
fn inside(at: Moment, within: i64, now: Moment) -> bool {
    at.0.saturating_add(within) > now.0
}

impl Item {
    /// Whether a number told through `through` leaves it out.
    fn above(self, through: u64) -> bool {
        match self {
            Item::Numbered(number) => number > through,
            Item::Waiting(_) => true,
        }
    }
}

impl Folded {
    fn new(name: &str) -> Folded {
        Folded { name: name.to_owned(), numbered: Vec::new(), waiting: Vec::new() }
    }

    /// One more folded track at `number`, in its place.
    fn add(&mut self, number: u64) {
        match self.numbered.iter().position(|step| step.number >= number) {
            Some(at) => match self.numbered.get_mut(at) {
                Some(step) if step.number == number => step.tracks = step.tracks.saturating_add(1),
                _ => self.numbered.insert(at, FoldedAt { number, tracks: 1 }),
            },
            None => self.numbered.push(FoldedAt { number, tracks: 1 }),
        }
    }

    /// How many of its tracks a number told through `through` leaves out.
    fn above(&self, through: u64) -> u64 {
        let numbered = self.numbered.iter().filter(|step| step.number > through).fold(0u64, |sum, step| sum.saturating_add(step.tracks));
        numbered.saturating_add(u64::try_from(self.waiting.len()).unwrap_or(u64::MAX))
    }

    fn is_empty(&self) -> bool {
        self.numbered.is_empty() && self.waiting.is_empty()
    }
}

impl Tally {
    /// A host that has counted nothing and been told nothing.
    pub fn new() -> Tally {
        Tally::default()
    }

    /// The item number a host that is told only by hand gives each track
    /// it takes now: one past the last number it was told through, so the
    /// next telling holds every track taken before it, and none after.
    pub fn order(&self) -> u64 {
        self.told.iter().map(|told| told.through).max().unwrap_or(0).saturating_add(1)
    }

    /// The host told `sent` in a step at `now`: when it is a `track`
    /// ([`tracked_name`]), of any non-reserved name, it is kept under its
    /// name, with its item number, or waiting to be said when it has none
    /// yet. Then every track whose moment no span needs any longer folds.
    /// Whether it was a counted track.
    pub fn tracked(&mut self, t: &Tables, sent: &Sent, now: Moment, number: Option<u64>) -> bool {
        let Some(name) = tracked_name(t, sent) else {
            return false;
        };
        let item = number.map_or(Item::Waiting(sent.id), Item::Numbered);
        self.own.push(Track { name: name.to_owned(), at: now, item });
        self.fold(t, now);
        true
    }

    /// The told send `sent` was said under the item number `number`: the
    /// track waiting for it takes it. Nothing for a send that is no track
    /// this host is waiting to say.
    pub fn numbered(&mut self, sent: SentId, number: u64) {
        if let Some(track) = self.own.iter_mut().find(|track| track.item == Item::Waiting(sent)) {
            track.item = Item::Numbered(number);
            return;
        }
        for folded in &mut self.folded {
            if let Some(at) = folded.waiting.iter().position(|id| *id == sent) {
                folded.waiting.remove(at);
                folded.add(number);
                return;
            }
        }
    }

    /// The host was told `number` for the count row `fact` at `now`,
    /// holding every track it said through its item number `through`: it
    /// replaces what
    /// it was told for that count, unless what it holds was told through a
    /// later item. A number through an earlier item is older than the one
    /// held, however late it arrives (the answer to an earlier item told
    /// after a later one's), and changes nothing: the tracks it leaves out
    /// were dropped when the later number held them. Then each of its
    /// tracks every count of its name holds is dropped: one numbered at or
    /// below the least `through` among the plan's count rows of that name,
    /// a row never told counting as told through 0. A track of a name no
    /// row counts is dropped once the latest number told holds it. Whether
    /// `fact` is a count row.
    pub fn told(&mut self, t: &Tables, fact: FactId, number: u64, through: u64, now: Moment) -> bool {
        let Some((event, within)) = count_of(t, fact) else {
            return false;
        };
        match self.told.iter_mut().find(|told| told.event == event && told.within == within) {
            Some(told) if through < told.through => return true,
            Some(told) => {
                told.number = number;
                told.through = through;
                told.at = now;
            }
            None => self.told.push(Told { event: event.to_owned(), within, number, through, at: now }),
        }
        let bounds: Vec<(String, u64)> = self
            .own
            .iter()
            .map(|track| track.name.as_str())
            .chain(self.folded.iter().map(|folded| folded.name.as_str()))
            .map(|name| (name.to_owned(), self.held(t, name)))
            .collect();
        let bound = |name: &str| bounds.iter().find(|(held, _)| held == name).map_or(0, |(_, bound)| *bound);
        self.own.retain(|track| track.item.above(bound(&track.name)));
        for folded in &mut self.folded {
            let through = bound(&folded.name);
            folded.numbered.retain(|step| step.number > through);
        }
        self.folded.retain(|folded| !folded.is_empty());
        true
    }

    /// The last item number every count of `name` holds: the least
    /// `through` among the plan's count rows of that name, a row never told
    /// counting as 0; for a name no row counts, the latest any number told
    /// holds.
    fn held(&self, t: &Tables, name: &str) -> u64 {
        let rows: Vec<Option<i64>> = count_rows(t).filter(|(_, event, _)| *event == name).map(|(_, _, within)| within).collect();
        if rows.is_empty() {
            return self.told.iter().map(|told| told.through).max().unwrap_or(0);
        }
        rows.iter()
            .map(|within| self.told.iter().find(|told| told.event == name && told.within == *within).map_or(0, |told| told.through))
            .min()
            .unwrap_or(0)
    }

    /// The longest span among the plan's count rows of `name`, none when
    /// no row counts it with one.
    fn longest(t: &Tables, name: &str) -> Option<i64> {
        count_rows(t).filter(|(_, event, _)| *event == name).filter_map(|(_, _, within)| within).max()
    }

    /// Fold each track no span needs the moment of at `now`: older than
    /// the longest span of its name, or of a name no row counts with one.
    fn fold(&mut self, t: &Tables, now: Moment) {
        let own = core::mem::take(&mut self.own);
        for track in own {
            if Tally::longest(t, &track.name).is_some_and(|within| inside(track.at, within, now)) {
                self.own.push(track);
                continue;
            }
            let at = match self.folded.iter().position(|folded| folded.name == track.name) {
                Some(at) => at,
                None => {
                    self.folded.push(Folded::new(&track.name));
                    self.folded.len().saturating_sub(1)
                }
            };
            if let Some(folded) = self.folded.get_mut(at) {
                match track.item {
                    Item::Numbered(number) => folded.add(number),
                    Item::Waiting(id) => folded.waiting.push(id),
                }
            }
        }
    }

    /// The number each count row of the plan answers at `now`: what the
    /// host was told for it, or 0, plus its own tracks of that name the
    /// told number does not hold, those inside the row's span when it has
    /// one. The one place the number is worked out, read only by
    /// [`Tally::news`]. A track folds as the host next tracks, not here:
    /// counting writes nothing, and a folded track counts as the moment it
    /// lost would have.
    fn counts(&self, t: &Tables, now: Moment) -> Vec<(FactId, u64)> {
        count_rows(t)
            .map(|(fact, event, within)| {
                let told = self.told.iter().find(|told| told.event == event && told.within == within);
                let (base, through) = told.map_or((0, 0), |told| (told.number, told.through));
                let own = self
                    .own
                    .iter()
                    .filter(|track| track.name == event && track.item.above(through))
                    .filter(|track| within.is_none_or(|within| inside(track.at, within, now)))
                    .count();
                let own = u64::try_from(own).unwrap_or(u64::MAX);
                // A folded track is outside every span of its name.
                let folded = match within {
                    Some(_) => 0,
                    None => self.folded.iter().filter(|folded| folded.name == event).map(|folded| folded.above(through)).fold(0u64, u64::saturating_add),
                };
                (fact, base.saturating_add(own).saturating_add(folded))
            })
            .collect()
    }

    /// What a host knowing `known` learns of its counts at `now`: each
    /// count row's number (`Tally::counts`) that `known` does not hold, as
    /// its fact, changed at `now`. A count told after `now` is left out: the
    /// tally holds only its latest number, so it cannot say what the count
    /// was before that ([`Told::at`]). Pure: it writes nothing, and the host
    /// hands what it gives to its own door for what it learns. Each host
    /// calls it where its tally changed (a track after its step, a number
    /// told) or its clock moved, and nowhere else.
    pub fn news(&self, t: &Tables, known: &Known, now: Moment) -> Vec<KnownItem> {
        self.counts(t, now)
            .into_iter()
            .filter(|(fact, _)| {
                count_of(t, *fact).is_none_or(|(event, within)| !self.told.iter().any(|told| told.event == event && told.within == within && told.at > now))
            })
            .filter_map(|(fact, number)| {
                #[allow(clippy::cast_precision_loss)]
                let value = Value::number(number as f64)?;
                let held = known.facts.get(fact.index()).is_some_and(|held| held.value == value);
                (!held).then_some(KnownItem::Fact { fact: KnownFact::Fact(fact), value, changed: now, became_true: None })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::arithmetic_side_effects)]

    use primer_plan::{Builder, Place, Tables, Value};

    use super::*;
    use crate::effect::Id;
    use crate::record::RecordId;

    const DAY: i64 = 24 * 60 * 60 * 1000;

    /// A plan that reads `count("shown")`, `count("closed", within=7d)` and
    /// `count("closed", within=1d)`, and tracks with `track`.
    fn tables() -> (Tables, FactId, FactId, FactId) {
        let mut b = Builder::new("app", "tally", 1);
        let num = b.number();
        let text = b.text();
        let duration = b.duration();
        let within = b.optional(duration);
        let count = |b: &mut Builder, name: &str, event: &str, span: Option<i64>| {
            let fact = b.fact(name, num, Value::number(0.0).unwrap());
            let span = span.map_or(Value::None, Value::Duration);
            b.fact_call(fact, PERSON, COUNT, &[("event", text), ("within", within)], &[Value::text(event), span]);
            fact
        };
        let shown = count(&mut b, "count(\"shown\")", "shown", None);
        let week = count(&mut b, "count(\"closed\", 7d)", "closed", Some(7 * DAY));
        let day = count(&mut b, "count(\"closed\", 1d)", "closed", Some(DAY));
        let track = b.declare_told(TRACK, &[("name", text)], Place::Client);
        b.answered_by_library(track, PERSON);
        b.declare_told("other", &[("name", text)], Place::Client);
        (b.finish(), shown, week, day)
    }

    fn sent(t: &Tables, send: &str, name: &str, counter: u64) -> Sent {
        let at = t.externs.iter().position(|row| t.string(row.name) == Some(send)).unwrap();
        Sent {
            id: Id { record: RecordId(1), generation: 0, counter },
            send: primer_plan::ExternId(u32::try_from(at).unwrap()),
            fields: vec![Value::text(name)],
            cause: None,
        }
    }

    fn count(tally: &Tally, t: &Tables, fact: FactId, now: i64) -> u64 {
        tally.counts(t, Moment(now)).into_iter().find(|(row, _)| *row == fact).map(|(_, number)| number).unwrap()
    }

    #[test]
    fn a_host_never_told_counts_its_own_tracks_from_zero() {
        let (t, shown, ..) = tables();
        let mut tally = Tally::new();
        assert_eq!(count(&tally, &t, shown, 0), 0);
        for counter in 1..=3 {
            assert!(tally.tracked(&t, &sent(&t, TRACK, "shown", counter), Moment(0), None));
        }
        assert_eq!(count(&tally, &t, shown, 0), 3);
    }

    #[test]
    fn a_send_that_is_no_track_is_not_kept() {
        let (t, shown, ..) = tables();
        let mut tally = Tally::new();
        assert!(!tally.tracked(&t, &sent(&t, "other", "shown", 1), Moment(0), Some(1)));
        assert_eq!(tally, Tally::new());
        assert_eq!(count(&tally, &t, shown, 0), 0);
    }

    /// The story of two tracks with no connection: the server's number
    /// holds the first, said and taken, and not the second.
    #[test]
    fn a_number_holds_the_tracks_said_through_its_item_and_no_others() {
        let (t, shown, ..) = tables();
        let mut tally = Tally::new();
        tally.told(&t, shown, 2, 0, Moment(0));
        let first = sent(&t, TRACK, "shown", 1);
        let second = sent(&t, TRACK, "shown", 2);
        tally.tracked(&t, &first, Moment(0), None);
        tally.tracked(&t, &second, Moment(0), None);
        assert_eq!(count(&tally, &t, shown, 0), 4);
        tally.numbered(first.id, 5);
        tally.told(&t, shown, 3, 5, Moment(0));
        assert_eq!(count(&tally, &t, shown, 0), 4, "the server's three and the second");
        tally.numbered(second.id, 6);
        tally.told(&t, shown, 4, 6, Moment(0));
        assert_eq!(count(&tally, &t, shown, 0), 4);
        assert!(tally.own.is_empty() && tally.folded.is_empty(), "{tally:?}");
    }

    /// Two answers told out of their order: the one through the track's
    /// item first, then one from before the track was said. The older
    /// answer is held already, and the number does not go down.
    #[test]
    fn an_answer_older_than_the_number_held_changes_nothing() {
        let (t, shown, ..) = tables();
        let mut tally = Tally::new();
        tally.told(&t, shown, 2, 0, Moment(0));
        let track = sent(&t, TRACK, "shown", 1);
        tally.tracked(&t, &track, Moment(0), None);
        tally.numbered(track.id, 3);
        assert_eq!(count(&tally, &t, shown, 0), 3);
        assert!(tally.told(&t, shown, 3, 3, Moment(0)));
        assert_eq!(count(&tally, &t, shown, 0), 3);
        assert!(tally.told(&t, shown, 2, 1, Moment(0)), "a count row, though its number is older");
        assert_eq!(count(&tally, &t, shown, 0), 3, "{tally:?}");
        assert!(tally.told(&t, shown, 4, 3, Moment(0)), "a later telling through the same item replaces it");
        assert_eq!(count(&tally, &t, shown, 0), 4);
    }

    #[test]
    fn a_track_counts_inside_its_span_on_the_hosts_clock_and_not_after() {
        let (t, _, week, day) = tables();
        let mut tally = Tally::new();
        tally.tracked(&t, &sent(&t, TRACK, "closed", 1), Moment(0), None);
        assert_eq!(count(&tally, &t, week, DAY - 1), 1);
        assert_eq!(count(&tally, &t, day, DAY - 1), 1);
        assert_eq!(count(&tally, &t, day, DAY), 0);
        assert_eq!(count(&tally, &t, week, 7 * DAY - 1), 1);
        assert_eq!(count(&tally, &t, week, 7 * DAY), 0);
    }

    /// Older than the longest span of its name a track folds, losing its
    /// moment and keeping its place, and a number that holds it still
    /// drops it exactly.
    #[test]
    fn a_folded_track_is_dropped_exactly_when_a_number_holds_it() {
        let (t, shown, week, day) = tables();
        let mut tally = Tally::new();
        let a = sent(&t, TRACK, "closed", 1);
        let b = sent(&t, TRACK, "closed", 2);
        tally.tracked(&t, &a, Moment(0), Some(3));
        tally.tracked(&t, &b, Moment(0), None);
        tally.tracked(&t, &sent(&t, TRACK, "shown", 3), Moment(0), Some(4));
        assert!(tally.own.iter().all(|track| track.name == "closed"), "a name no row counts with a span folds at once: {tally:?}");
        assert_eq!(count(&tally, &t, week, 8 * DAY), 0);
        tally.fold(&t, Moment(8 * DAY));
        assert!(tally.own.is_empty(), "{tally:?}");
        let closed = tally.folded.iter().find(|folded| folded.name == "closed").unwrap();
        assert_eq!(closed.numbered, [FoldedAt { number: 3, tracks: 1 }]);
        assert_eq!(closed.waiting, [b.id]);
        tally.numbered(b.id, 7);
        tally.told(&t, week, 0, 3, Moment(0));
        assert!(tally.folded.iter().any(|folded| folded.name == "closed"), "the day's row has not been told: {tally:?}");
        tally.told(&t, day, 0, 5, Moment(0));
        let closed = tally.folded.iter().find(|folded| folded.name == "closed").unwrap();
        assert_eq!(closed.numbered, [FoldedAt { number: 7, tracks: 1 }]);
        tally.told(&t, shown, 9, 4, Moment(0));
        assert_eq!(count(&tally, &t, shown, 8 * DAY), 9);
        assert!(!tally.folded.iter().any(|folded| folded.name == "shown"), "{tally:?}");
    }

    /// A host told only by hand numbers what it takes with `order`: a
    /// telling holds what came before it, and not what comes after.
    #[test]
    fn a_host_told_only_by_hand_is_held_by_each_telling_up_to_it() {
        let (t, shown, ..) = tables();
        let mut tally = Tally::new();
        for counter in 1..=2 {
            let order = tally.order();
            tally.tracked(&t, &sent(&t, TRACK, "shown", counter), Moment(0), Some(order));
        }
        assert_eq!(count(&tally, &t, shown, 0), 2);
        let order = tally.order();
        tally.told(&t, shown, 5, order, Moment(0));
        assert_eq!(count(&tally, &t, shown, 0), 5);
        let order = tally.order();
        tally.tracked(&t, &sent(&t, TRACK, "shown", 3), Moment(0), Some(order));
        assert_eq!(count(&tally, &t, shown, 0), 6);
        let folded = tally.folded.iter().find(|folded| folded.name == "shown").unwrap();
        assert_eq!(folded.numbered, [FoldedAt { number: order, tracks: 1 }]);
    }

    #[test]
    fn a_name_no_row_counts_is_dropped_once_the_latest_number_holds_it() {
        let (t, shown, ..) = tables();
        let mut tally = Tally::new();
        tally.tracked(&t, &sent(&t, TRACK, "elsewhere", 1), Moment(0), Some(1));
        tally.tracked(&t, &sent(&t, TRACK, "elsewhere", 2), Moment(0), Some(3));
        tally.told(&t, shown, 0, 2, Moment(0));
        let folded = tally.folded.iter().find(|folded| folded.name == "elsewhere").unwrap();
        assert_eq!(folded.numbered, [FoldedAt { number: 3, tracks: 1 }]);
    }

    /// The news is each number `known` does not hold, at its moment, and
    /// none of a count told after the moment asked about.
    #[test]
    fn the_news_is_what_known_does_not_hold_and_never_a_number_told_later() {
        let (t, shown, week, day) = tables();
        let mut known = Known::start(&t).unwrap();
        let mut tally = Tally::new();
        assert!(tally.news(&t, &known, Moment(0)).is_empty(), "nothing counted, nothing new");
        tally.tracked(&t, &sent(&t, TRACK, "closed", 1), Moment(0), None);
        let news = tally.news(&t, &known, Moment(DAY - 1));
        let value = Value::number(1.0).unwrap();
        let at = |fact| KnownItem::Fact { fact: KnownFact::Fact(fact), value: value.clone(), changed: Moment(DAY - 1), became_true: None };
        assert_eq!(news, [at(week), at(day)]);
        for item in news {
            known.learn(item);
        }
        assert!(tally.news(&t, &known, Moment(DAY - 1)).is_empty(), "known holds them");
        let aged = tally.news(&t, &known, Moment(DAY));
        assert_eq!(aged.len(), 1, "the day's count drops: {aged:?}");
        assert!(tally.told(&t, shown, 3, 0, Moment(2 * DAY)));
        assert!(!tally.news(&t, &known, Moment(DAY)).iter().any(|item| matches!(item, KnownItem::Fact { fact: KnownFact::Fact(fact), .. } if *fact == shown)));
        assert!(tally.news(&t, &known, Moment(2 * DAY)).iter().any(|item| matches!(item, KnownItem::Fact { fact: KnownFact::Fact(fact), .. } if *fact == shown)));
    }

    #[test]
    fn a_count_row_is_found_by_its_call() {
        let (t, shown, week, _) = tables();
        assert_eq!(count_of(&t, shown), Some(("shown", None)));
        assert_eq!(count_of(&t, week), Some(("closed", Some(7 * DAY))));
        assert_eq!(count_of(&t, FactId(9)), None);
    }

    #[test]
    fn plan_counts_collects_unbounded_windowed_deduped_and_empty_counts() {
        let mut b = Builder::new("app", "tally-plan-counts", 1);
        let num = b.number();
        let text = b.text();
        let duration = b.duration();
        let within = b.optional(duration);
        let zero = Value::number(0.0).unwrap();
        let shown = b.fact("count(\"shown\")", num, zero.clone());
        b.fact_call(shown, PERSON, COUNT, &[("event", text), ("within", within)], &[Value::text("shown"), Value::None]);
        let week = b.fact("count(\"closed\", 7d)", num, zero.clone());
        b.fact_call(week, PERSON, COUNT, &[("event", text), ("within", within)], &[Value::text("closed"), Value::Duration(7 * DAY)]);
        let day = b.fact("count(\"closed\", 1d)", num, zero.clone());
        b.fact_call(day, PERSON, COUNT, &[("event", text), ("within", within)], &[Value::text("closed"), Value::Duration(DAY)]);
        let dup_week = b.fact("count(\"closed\", 7d) dup", num, zero.clone());
        b.fact_call(dup_week, PERSON, COUNT, &[("event", text), ("within", within)], &[Value::text("closed"), Value::Duration(7 * DAY)]);
        let non_positive = b.fact("count(\"zero_window\", 0ms)", num, zero);
        b.fact_call(non_positive, PERSON, COUNT, &[("event", text), ("within", within)], &[Value::text("zero_window"), Value::Duration(0)]);
        let start = b.action("start", &[], &[], |_| {});
        let entry = b.entry(start, &[]);
        let go = b.string("go");
        b.entry_on(entry, Place::Client, primer_plan::On::Event(go));
        let plan = Plan::load(b.finish(), &primer_plan::Provides::nothing()).unwrap();

        let counts = plan_counts(&plan);
        assert_eq!(
            counts,
            BTreeMap::from([
                ("closed".to_owned(), BTreeSet::from([DAY, 7 * DAY])),
                ("shown".to_owned(), BTreeSet::new()),
                ("zero_window".to_owned(), BTreeSet::new()),
            ])
        );

        let mut empty_builder = Builder::new("app", "tally-no-counts", 1);
        let start = empty_builder.action("start", &[], &[], |_| {});
        let entry = empty_builder.entry(start, &[]);
        let go = empty_builder.string("go");
        empty_builder.entry_on(entry, Place::Client, primer_plan::On::Event(go));
        let empty_plan = Plan::load(empty_builder.finish(), &primer_plan::Provides::nothing()).unwrap();
        assert_eq!(plan_counts(&empty_plan), BTreeMap::new());
    }

    #[test]
    fn reserved_track_names_are_excluded_from_tracked_name_and_tally() {
        let mut b = Builder::new("app", "tally-reserved", 1);
        let num = b.number();
        let text = b.text();
        let duration = b.duration();
        let within = b.optional(duration);
        let zero = Value::number(0.0).unwrap();
        let purchase = b.fact("count(\"$purchase_completed\")", num, zero.clone());
        b.fact_call(purchase, PERSON, COUNT, &[("event", text), ("within", within)], &[Value::text("$purchase_completed"), Value::None]);
        let shown = b.fact("count(\"shown\")", num, zero);
        b.fact_call(shown, PERSON, COUNT, &[("event", text), ("within", within)], &[Value::text("shown"), Value::None]);
        let track = b.declare_told(TRACK, &[("name", text)], Place::Client);
        b.answered_by_library(track, PERSON);
        b.declare_told("other", &[("name", text)], Place::Client);
        let t = b.finish();

        let reserved_purchase = sent(&t, TRACK, "$purchase_completed", 1);
        let reserved_started = sent(&t, TRACK, "$experience_started", 2);
        let reserved_bare = sent(&t, TRACK, "$", 3);
        let trailing_dollar = sent(&t, TRACK, "purchase$", 4);
        let non_library = sent(&t, "other", "$purchase_completed", 5);

        assert_eq!(tracked_name(&t, &reserved_purchase), None);
        assert_eq!(tracked_name(&t, &reserved_started), None);
        assert_eq!(tracked_name(&t, &reserved_bare), None);
        assert_eq!(raw_tracked_name(&t, &reserved_purchase), Some("$purchase_completed"));
        assert_eq!(raw_tracked_name(&t, &reserved_started), Some("$experience_started"));
        assert_eq!(raw_tracked_name(&t, &reserved_bare), Some("$"));
        assert_eq!(raw_tracked_name(&t, &non_library), None);
        assert_eq!(tracked_name(&t, &trailing_dollar), Some("purchase$"));

        let mut tally = Tally::new();
        let known = Known::start(&t).unwrap();
        assert!(!tally.tracked(&t, &reserved_purchase, Moment(0), Some(1)));
        assert!(!tally.tracked(&t, &reserved_started, Moment(0), None));
        assert_eq!(tally, Tally::new());
        assert_eq!(count(&tally, &t, purchase, 0), 0);
        assert!(tally.news(&t, &known, Moment(0)).is_empty());

        assert!(tally.tracked(&t, &sent(&t, TRACK, "shown", 6), Moment(0), Some(2)));
        assert_eq!(count(&tally, &t, shown, 0), 1);
        assert_eq!(count(&tally, &t, purchase, 0), 0);
    }
}
