//! Every comparison whose answer can change with the clock alone gives the
//! exact moment it changes, or the plan does not load. Each case puts a
//! value worked out from `now` through one instruction (or a short chain of
//! them, out to the ends of the `i64` range) and compares it with fixed
//! values by each of the six comparisons, as a derive of a record started at
//! several moments. Where the plan loads, the record's wake is checked
//! against the machine itself: the derive's answer is the same one
//! millisecond before the wake and different at it, and with no wake it
//! never changes, out to the end of the range.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use nux_machine::{Event, EventKind, Moment, Record, RecordId, Side, View, step};
use primer_plan::{Builder, DeriveId, Emitter, EntryId, LoadError, Plan, Presentation, Problem, Provides, Value};

const MIN: i64 = i64::MIN;
const MAX: i64 = i64::MAX;

/// What a case's value is, to pick constants of the same kind.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Moment,
    Duration,
    /// An optional holding a moment.
    SomeMoment,
    /// An optional holding a duration.
    SomeDuration,
}

/// What a case expects of the loader.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Expect {
    Loads,
    Refused(Problem),
}

struct Case {
    name: &'static str,
    kind: Kind,
    expect: Expect,
    /// Pushes the value, given a spare local.
    write: Box<dyn Fn(&mut Emitter, u16)>,
}

fn case(name: &'static str, kind: Kind, expect: Expect, write: impl Fn(&mut Emitter, u16) + 'static) -> Case {
    Case { name, kind, expect, write: Box::new(write) }
}

fn cases() -> Vec<Case> {
    use Expect::{Loads, Refused};
    use Kind::{Duration, Moment, SomeDuration, SomeMoment};
    let dropped = Refused(Problem::TimeDropped);
    let misused = Refused(Problem::TimeMisused);
    vec![
        case("now", Moment, Loads, |e, _| {
            e.now();
        }),
        case("now plus 0", Moment, Loads, |e, _| {
            e.now().duration(0).add();
        }),
        case("now plus 1", Moment, Loads, |e, _| {
            e.now().duration(1).add();
        }),
        case("now less 1", Moment, Loads, |e, _| {
            e.now().duration(1).subtract();
        }),
        case("the largest duration plus now", Moment, Loads, |e, _| {
            e.duration(MAX).now().add();
        }),
        case("now less the largest duration", Moment, Loads, |e, _| {
            e.now().duration(MAX).subtract();
        }),
        case("now plus the smallest duration", Moment, Loads, |e, _| {
            e.now().duration(MIN).add();
        }),
        case("now past the top and back", Moment, Loads, |e, _| {
            e.now().duration(MAX).add().duration(MAX).subtract();
        }),
        case("now past the bottom and back", Moment, Loads, |e, _| {
            e.now().duration(MIN).add().duration(MIN).subtract();
        }),
        case("now less a moment", Duration, Loads, |e, _| {
            e.now().moment(1_000).subtract();
        }),
        case("now less the smallest moment", Duration, Loads, |e, _| {
            e.now().moment(MIN).subtract();
        }),
        case("since 0", Duration, Loads, |e, _| {
            e.moment(0).since();
        }),
        case("since the largest moment", Duration, Loads, |e, _| {
            e.moment(MAX).since();
        }),
        case("since the smallest moment", Duration, Loads, |e, _| {
            e.moment(MIN).since();
        }),
        case("since the smallest moment, plus the smallest duration", Duration, Loads, |e, _| {
            e.moment(MIN).since().duration(MIN).add();
        }),
        case("since of a fact derive that is true", SomeDuration, Loads, |e, _| {
            // Row 1 is `on`, true from the start: none until a step stamps
            // it, then the time since.
            e.since_fact(primer_plan::FactRef::Derive(DeriveId(1)));
        }),
        case("some of now", SomeMoment, Loads, |e, _| {
            e.now().some();
        }),
        case("some of now, taken out and wrapped again", SomeMoment, Loads, |e, _| {
            e.now().some().unwrap().some();
        }),
        case("now through a local", Moment, Loads, |e, local| {
            e.now().set_local(local).get_local(local);
        }),
        case("now through a derive", Moment, Loads, |e, _| {
            e.derive(DeriveId(0));
        }),
        case("now through a derive, plus a duration", Moment, Loads, |e, _| {
            e.derive(DeriveId(0)).duration(MAX).add();
        }),
        case("now on one path of two", Moment, Loads, |e, _| {
            e.or_else(
                |e| {
                    e.now().some();
                },
                |e| {
                    e.moment(0);
                },
            );
        }),
        case("now in a record, then its field", Moment, dropped, |e, _| {
            e.now().record(1).field(0);
        }),
        case("now in a list, then its item", SomeMoment, dropped, |e, _| {
            e.now().list(1).number(0.0).item();
        }),
        case("a region that gives now", SomeMoment, dropped, |e, local| {
            e.number(1.0).list(1).map(local, |e| {
                e.now();
            });
            e.number(0.0).item();
        }),
        case("now in a local, then in a record", Moment, dropped, |e, local| {
            e.now().set_local(local).get_local(local).record(1).field(0);
        }),
        case("since of now", Duration, misused, |e, _| {
            e.now().since();
        }),
        case("now plus now", Moment, misused, |e, _| {
            e.now().now().add();
        }),
        case("a moment less now", Duration, misused, |e, _| {
            e.moment(0).now().subtract();
        }),
        case("since 0, doubled", Duration, misused, |e, _| {
            e.moment(0).since().number(2.0).multiply();
        }),
        case("since 0, halved", Duration, misused, |e, _| {
            e.moment(0).since().number(2.0).divide();
        }),
        case("since 0, negated", Duration, misused, |e, _| {
            e.moment(0).since().negate();
        }),
    ]
}

/// The comparisons, each written after the value and a constant.
const COMPARISONS: [(&str, fn(&mut Emitter)); 6] = [
    ("<", |e| {
        e.less();
    }),
    ("<=", |e| {
        e.less_or_equal();
    }),
    (">", |e| {
        e.greater();
    }),
    (">=", |e| {
        e.greater_or_equal();
    }),
    ("==", |e| {
        e.equal();
    }),
    ("!=", |e| {
        e.not_equal();
    }),
];

/// The moments records start at.
const STARTS: [i64; 4] = [MIN + 10, -5, 1_000, MAX - 10];

/// Fixed values to compare with, around `start` and the ends of the range.
fn constants(start: i64) -> Vec<i64> {
    let mut out = vec![MIN, MIN + 1, MIN + 20, -1, 0, 1, 990, 1_000, 1_005, MAX - 20, MAX - 1, MAX];
    for d in [-1, 0, 1, 7] {
        out.push(start.saturating_add(d));
        out.push(start.saturating_sub(1_000).saturating_add(d));
    }
    out.sort_unstable();
    out.dedup();
    out
}

fn constant(e: &mut Emitter, kind: Kind, c: i64) {
    match kind {
        Kind::Moment => {
            e.moment(c);
        }
        Kind::Duration => {
            e.duration(c);
        }
        Kind::SomeMoment => {
            e.moment(c).some();
        }
        Kind::SomeDuration => {
            e.duration(c).some();
        }
    }
}

/// A plan with derives `then = now` (row 0), `on = true` marked as a fact
/// (row 1), and `answer` (row 2): the case's value compared with `c`.
fn plan(case: &Case, compare: fn(&mut Emitter), c: i64) -> Result<Plan, LoadError> {
    let mut b = Builder::new("app", "time", 1);
    let boolean = b.boolean();
    let moment = b.moment();
    b.derive("then", moment, |e| {
        e.now();
    });
    b.derive_fact("on", |e| {
        e.boolean(true);
    });
    b.derive("answer", boolean, |e| {
        let local = e.local();
        (case.write)(e, local);
        constant(e, case.kind, c);
        compare(e);
    });
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    b.entry(open, &[]);
    Plan::load(b.finish(), &Provides::nothing())
}

fn at(plan: &Plan, record: &Record, now: i64, kind: EventKind) -> Record {
    let event =
        Event { now: Moment(now), side: Side::Client, plan: plan.name(), generation: record.generation(), kind };
    let result = step(plan, record.clone(), View::default(), event);
    assert_eq!(result.record.ended(), None);
    assert_eq!(result.record.now(), Some(Moment(now)));
    result.record
}

const ANSWER: DeriveId = DeriveId(2);

#[test]
fn every_comparison_with_time_wakes_exactly_when_its_answer_changes_or_is_refused() {
    let mut checked = 0;
    for case in cases() {
        for (name, compare) in COMPARISONS {
            // Optionals only compare for equality.
            let optional = matches!(case.kind, Kind::SomeMoment | Kind::SomeDuration);
            if optional && !matches!(name, "==" | "!=") {
                continue;
            }
            for start in STARTS {
                for c in constants(start) {
                    let what = format!("{} {name} {c}, from {start}", case.name);
                    let plan = match (plan(&case, compare, c), case.expect) {
                        (Ok(plan), Expect::Loads) => plan,
                        (Err(LoadError::Malformed(m)), Expect::Refused(problem)) => {
                            assert_eq!(m.problem, problem, "{what}: {m}");
                            continue;
                        }
                        (other, expect) => panic!("{what}: expected {expect:?}, got {:?}", other.map(|_| ())),
                    };
                    let fresh = Record::new(&plan, RecordId(1)).unwrap();
                    let started = at(&plan, &fresh, start, EventKind::Start { entry: EntryId(0), fields: vec![] });
                    let answer = started.derive(ANSWER).cloned().unwrap();
                    let nothing = || EventKind::Known { items: vec![] };
                    match started.wake() {
                        Some(wake) => {
                            assert!(wake.0 > start, "{what}: a wake at {wake:?}");
                            if wake.0 - 1 > start {
                                let before = at(&plan, &started, wake.0 - 1, nothing());
                                assert_eq!(before.derive(ANSWER), Some(&answer), "{what}: changed before {wake:?}");
                            }
                            let woken = at(&plan, &started, wake.0, EventKind::Wake);
                            assert_ne!(woken.derive(ANSWER), Some(&answer), "{what}: unchanged at {wake:?}");
                        }
                        None => {
                            for later in [start + 1, start.saturating_add(1_000), MAX - 1, MAX] {
                                if later <= start {
                                    continue;
                                }
                                let then = at(&plan, &started, later, nothing());
                                assert_eq!(then.derive(ANSWER), Some(&answer), "{what}: changed by {later}");
                            }
                        }
                    }
                    checked += 1;
                }
            }
        }
    }
    assert!(checked > 1_000, "{checked}");
}

/// A marked value is what plain evaluation gives at that `now`: `now` plus
/// the largest duration is held at the top of the range, and less it again
/// is 0, for every `now` from 0 on. So `== 1000` never holds, and nothing
/// wakes for it.
#[test]
fn a_time_held_at_an_end_of_the_range_on_the_way_stays_held() {
    let cases = cases();
    let back = cases.iter().find(|c| c.name == "now past the top and back").unwrap();
    let plan = plan(back, COMPARISONS[4].1, 1_000).unwrap();
    let fresh = Record::new(&plan, RecordId(1)).unwrap();
    let started = at(&plan, &fresh, 1_000, EventKind::Start { entry: EntryId(0), fields: vec![] });
    assert_eq!(started.derive(ANSWER), Some(&Value::Bool(false)));
    assert_eq!(started.wake(), None);
}

/// A step of a chain of fixed shifts.
#[derive(Clone, Copy, Debug)]
enum Shift {
    Add(i64),
    Subtract(i64),
}

/// What a chain starts from: `now`, or `since` of a fixed moment.
#[derive(Clone, Copy, Debug)]
enum From {
    Now,
    Since(i64),
}

/// A chain: its start, its shifts, and, for a moment, a fixed moment taken
/// from it at the end (giving a duration).
#[derive(Clone, Debug)]
struct Chain {
    from: From,
    shifts: Vec<Shift>,
    less_moment: Option<i64>,
}

impl Chain {
    /// Whether the value is a moment (else a duration).
    fn moment(&self) -> bool {
        matches!(self.from, From::Now) && self.less_moment.is_none()
    }

    /// Plain evaluation at a fixed `now`: every step saturating at the ends
    /// of the range, as unmarked arithmetic does.
    fn plain(&self, now: i64) -> i64 {
        let mut x = match self.from {
            From::Now => now,
            From::Since(m) => now.saturating_sub(m),
        };
        for shift in &self.shifts {
            x = match *shift {
                Shift::Add(d) => x.saturating_add(d),
                Shift::Subtract(d) => x.saturating_sub(d),
            };
        }
        match self.less_moment {
            Some(m) => x.saturating_sub(m),
            None => x,
        }
    }

    fn write(&self, e: &mut Emitter) {
        match self.from {
            From::Now => {
                e.now();
            }
            From::Since(m) => {
                e.moment(m).since();
            }
        }
        for shift in &self.shifts {
            match *shift {
                Shift::Add(d) => {
                    e.duration(d).add();
                }
                Shift::Subtract(d) => {
                    e.duration(d).subtract();
                }
            }
        }
        if let Some(m) = self.less_moment {
            e.moment(m).subtract();
        }
    }
}

/// A small seeded generator, so a failure names its seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    /// An `i64`, often one at or near an end of the range or of zero.
    fn edgy(&mut self) -> i64 {
        const EDGES: [i64; 9] = [MIN, MIN + 1, -1_000, -1, 0, 1, 1_000, MAX - 1, MAX];
        match self.below(3) {
            0 => EDGES[self.below(EDGES.len() as u64) as usize],
            1 => self.next() as i64,
            _ => (self.next() % 2_000) as i64 - 1_000,
        }
    }

    fn chain(&mut self) -> Chain {
        let from = if self.below(4) == 0 { From::Since(self.edgy()) } else { From::Now };
        let length = self.below(13) as usize;
        let shifts = (0..length)
            .map(|_| {
                let d = self.edgy();
                if self.below(2) == 0 { Shift::Add(d) } else { Shift::Subtract(d) }
            })
            .collect();
        let less_moment = (matches!(from, From::Now) && self.below(4) == 0).then(|| self.edgy());
        Chain { from, shifts, less_moment }
    }
}

/// Derives `v` (row 0), the chain over `now`, and `answer` (row 1): `v cmp c`.
fn chain_plan(chain: &Chain, compare: fn(&mut Emitter), c: i64) -> Plan {
    let mut b = Builder::new("app", "chain", 1);
    let boolean = b.boolean();
    let ty = if chain.moment() { b.moment() } else { b.duration() };
    let v = b.derive("v", ty, |e| chain.write(e));
    b.derive("answer", boolean, |e| {
        e.derive(v);
        if chain.moment() {
            e.moment(c);
        } else {
            e.duration(c);
        }
        compare(e);
    });
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    b.entry(open, &[]);
    Plan::load(b.finish(), &Provides::nothing()).unwrap()
}

fn holds(name: &str, x: i64, c: i64) -> bool {
    match name {
        "<" => x < c,
        "<=" => x <= c,
        ">" => x > c,
        ">=" => x >= c,
        "==" => x == c,
        _ => x != c,
    }
}

/// For random chains of fixed shifts (long ones, and ones through the ends
/// of the range), started at moments that include the ends: the marked value
/// is the plain value at that `now`, and each comparison's wake is the first
/// `now` at which the plain answer changes. Just before it the answer is
/// still now's, at it the answer differs, and at sampled moments between
/// nothing changes; with no wake, nothing changes at sampled later moments.
#[test]
fn a_chain_of_shifts_is_its_plain_value_and_wakes_when_its_plain_answer_changes() {
    let mut rng = Rng(0x7157_2026);
    let mut checked = 0;
    for round in 0..240 {
        let chain = rng.chain();
        let starts = [MIN, MIN + 1, -1, 0, 1_000, MAX - 1, MAX, rng.next() as i64];
        let start = starts[rng.below(starts.len() as u64) as usize];
        let value = chain.plain(start);
        let constants = [value, value.saturating_add(1), value.saturating_sub(1), rng.edgy()];
        for (name, compare) in COMPARISONS {
            let c = constants[rng.below(constants.len() as u64) as usize];
            let what = format!("round {round}: {chain:?} {name} {c}, from {start}");
            let plan = chain_plan(&chain, compare, c);
            let fresh = Record::new(&plan, RecordId(1)).unwrap();
            let started = at(&plan, &fresh, start, EventKind::Start { entry: EntryId(0), fields: vec![] });
            let kind = |x: i64| if chain.moment() { Value::Moment(x) } else { Value::Duration(x) };
            assert_eq!(started.derive(DeriveId(0)), Some(&kind(value)), "{what}: the value");
            let answer = holds(name, value, c);
            assert_eq!(started.derive(DeriveId(1)), Some(&Value::Bool(answer)), "{what}: the answer");
            let plain = |t: i64| holds(name, chain.plain(t), c);
            let mut sample = |from: i64, to: i64| -> Vec<i64> {
                let span = (i128::from(to) - i128::from(from)).max(0) as u128;
                let mut out = vec![from, to];
                if span > 0 {
                    for _ in 0..16 {
                        let off = (u128::from(rng.next()) % span) as i128;
                        out.push((i128::from(from) + off) as i64);
                    }
                }
                out
            };
            match started.wake() {
                Some(wake) => {
                    assert!(wake.0 > start, "{what}: a wake at {wake:?}");
                    assert_ne!(plain(wake.0), answer, "{what}: unchanged at {wake:?}");
                    for t in sample(start.saturating_add(1), wake.0 - 1) {
                        if t > start && t < wake.0 {
                            assert_eq!(plain(t), answer, "{what}: changed at {t}, before {wake:?}");
                        }
                    }
                }
                None => {
                    if start < MAX {
                        for t in sample(start + 1, MAX) {
                            assert_eq!(plain(t), answer, "{what}: changed at {t}, with no wake");
                        }
                    }
                }
            }
            checked += 1;
        }
    }
    assert!(checked >= 1_000, "{checked}");
}
