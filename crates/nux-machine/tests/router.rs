//! A plan with a router: the stack is the router slot's value and nothing
//! else, and what a step asks of the host is worked out by comparing the
//! stack as the step began with the stack as it ends. One test per state
//! and input of the study's table 2.2 for `push`, `replace`, `back` and
//! `exit`, and for `go` on top, below and absent; then ids, the `shown`
//! note, the depth bound, late events, the view, and hand over; then
//! `closed` on each kind of row (`swipes`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use nux_machine::{
    Effect, Ending, Event, EventKind, FaultCode, Heard, Instance, KnownFact, KnownItem, Moment, NoteKind, OnStack,
    Place, Record, RecordId, Shown, Side, StepResult, View, step,
};
use primer_plan::limits::MAX_PRESENTED;
use primer_plan::{
    ActionId, Builder, EntryId, HandlerId, Plan, Presentation, Provides, RouteId, RouterOp, SlotId, StackRouteId,
    TaskSchedule, Value,
};

/// The plan: a router `nav` with `home` at `/` (push), `detail` at
/// `/detail/:id` (sheet, its title the entry's id parameter) and `pane` at
/// `/pane` (cover). Every route shows `Page` but `detail`, which shows
/// `Detail`; both carry a handler for each action, so a press on the top
/// runs it.
struct Nav {
    plan: Plan,
    nav: SlotId,
    home: StackRouteId,
    detail: StackRouteId,
    pane: StackRouteId,
    /// By name, the handler of the top instance's component that runs the
    /// action.
    handlers: Vec<(&'static str, HandlerId, HandlerId)>,
}

const ACTIONS: [&str; 12] =
    ["open_a", "go_a", "go_b", "go_home", "to_pane", "swap", "back", "bounce", "leave", "fill", "empty", "reset"];

fn nav_plan(needs_server: bool, task: bool) -> Nav {
    let mut b = Builder::new("app", "nav", 1);
    b.needs_server(needs_server);
    let text = b.text();
    let nav = b.router("nav");
    let page = b.component("Page");
    let detail_view = b.component("Detail");
    let title = b.value_prop(detail_view, "title", text);
    let home = b.stack_route("home", "/", &[], page, Presentation::Push);
    let detail = b.stack_route("detail", "/detail/:id", &["id"], detail_view, Presentation::Sheet);
    let pane = b.stack_route("pane", "/pane", &[], page, Presentation::Cover);
    b.stack_fill_value(detail, title, |e| {
        e.param(0).entry_param(0);
    });
    let place = move |e: &mut primer_plan::Emitter, route: StackRouteId, id: Option<&str>| {
        if let Some(id) = id {
            e.text(id);
        }
        e.path(route, u16::from(id.is_some()));
    };
    let change = |b: &mut Builder, name: &str, op: RouterOp, route: StackRouteId, id: Option<&'static str>| {
        b.action(name, &[], &[nav], move |e| {
            e.change_router(nav, op, |e| place(e, route, id));
        })
    };
    let start = change(&mut b, "start", RouterOp::Push, home, None);
    let mut actions: Vec<(&'static str, ActionId)> = vec![
        ("open_a", change(&mut b, "open_a", RouterOp::Push, detail, Some("a"))),
        ("go_a", change(&mut b, "go_a", RouterOp::Go, detail, Some("a"))),
        ("go_b", change(&mut b, "go_b", RouterOp::Go, detail, Some("b"))),
        ("go_home", change(&mut b, "go_home", RouterOp::Go, home, None)),
        ("to_pane", change(&mut b, "to_pane", RouterOp::Push, pane, None)),
        ("swap", change(&mut b, "swap", RouterOp::Replace, pane, None)),
        ("back", change(&mut b, "back", RouterOp::Back, home, None)),
    ];
    // A push and a back of the same entry, in one store.
    actions.push((
        "bounce",
        b.action("bounce", &[], &[nav], move |e| {
            e.router_value(nav);
            place(e, pane, None);
            e.router_push().router_back().store(nav);
        }),
    ));
    actions.push((
        "leave",
        b.action("leave", &[], &[], |e| {
            e.exit();
        }),
    ));
    // Up to `MAX_PRESENTED` entries from one: as many pushes as fill it.
    actions.push((
        "fill",
        b.action("fill", &[], &[nav], move |e| {
            e.router_value(nav);
            for _ in 1..MAX_PRESENTED {
                place(e, home, None);
                e.router_push();
            }
            e.store(nav);
        }),
    ));
    actions.push(("empty", change(&mut b, "empty", RouterOp::Empty, home, None)));
    // An empty, then a push, in one store.
    actions.push((
        "reset",
        b.action("reset", &[], &[nav], move |e| {
            e.router_value(nav).router_empty();
            place(e, detail, Some("a"));
            e.router_push().store(nav);
        }),
    ));
    let handlers = actions
        .iter()
        .map(|(name, action)| (*name, b.handler(page, name, &[], *action, &[]), b.handler(detail_view, name, &[], *action, &[])))
        .collect();
    b.entry(start, &[]);
    // An entry that only exits, with nothing up.
    let named = |name: &str| actions.iter().find(|(n, _)| *n == name).unwrap().1;
    b.entry(named("leave"), &[]);
    // Entries that start on an empty stack: 2 a replace, 3 a back; 4 a
    // push and 5 a replace owed until she is here.
    b.entry(named("swap"), &[]);
    b.entry(named("back"), &[]);
    let owed_push = b.entry(start, &[]);
    b.entry_within(owed_push, 60_000);
    let owed_swap = b.entry(named("swap"), &[]);
    b.entry_within(owed_swap, 60_000);
    // 6: an empty, on an empty stack.
    b.entry(named("empty"), &[]);
    // 7: a push and a back of the same entry, in one store.
    b.entry(named("bounce"), &[]);
    if task {
        // A task that keeps the record open once the stack is empty.
        let wait = b.action("wait", &[], &[], |_| {});
        b.task("hold", |e| {
            e.boolean(true);
        }, TaskSchedule::After(60_000), wait);
    }
    assert_eq!(ACTIONS.len(), actions.len());
    Nav {
        plan: Plan::load(b.finish(), &Provides::nothing()).unwrap(),
        nav,
        home,
        detail,
        pane,
        handlers,
    }
}

/// A plan, a record and a clock, stepped by hand on a client.
struct Run {
    nav: Nav,
    record: Record,
    view: View,
    now: i64,
}

impl Run {
    fn new(nav: Nav) -> Run {
        let record = Record::new(&nav.plan, RecordId(7)).unwrap();
        Run {
            nav,
            record,
            view: View::default(),
            now: 1_000,
        }
    }

    fn event(&self, kind: EventKind) -> Event {
        Event {
            now: Moment(self.now),
            side: Side::Client,
            plan: self.nav.plan.name(),
            generation: self.record.generation(),
            kind,
        }
    }

    fn deliver(&mut self, kind: EventKind) -> Vec<Effect> {
        let event = self.event(kind);
        self.now += 1_000;
        let StepResult { record, view, effects } = step(&self.nav.plan, self.record.clone(), self.view.clone(), event);
        // The view has one tree per entry, in stack order, kept by id.
        let instances: Vec<Instance> = view.instances.iter().map(|v| v.instance).collect();
        let stack: Vec<Instance> = record.stack().iter().map(|p| p.instance).collect();
        assert_eq!(instances, stack);
        // One fact in one place: the record keeps no second list.
        assert!(record.presented().is_empty());
        // A record a step leaves loads as itself.
        assert_eq!(Record::load(&self.nav.plan, record.save()).as_ref().ok(), Some(&record));
        self.record = record;
        self.view = view;
        effects
    }

    fn start(&mut self) -> Vec<Effect> {
        self.start_at(0)
    }

    fn start_at(&mut self, entry: u32) -> Vec<Effect> {
        self.deliver(EventKind::Start {
            entry: EntryId(entry),
            fields: vec![],
        })
    }

    /// The handler for `name` on the top instance's component.
    fn handler(&self, name: &str) -> HandlerId {
        let top = *self.record.stack().last().unwrap();
        let (_, page, detail) = self.nav.handlers.iter().find(|(n, _, _)| *n == name).unwrap();
        if top.shown == Shown::Entry(self.nav.detail) { *detail } else { *page }
    }

    fn press(&mut self, name: &str) -> Vec<Effect> {
        let instance = self.top();
        let handler = self.handler(name);
        self.deliver(EventKind::Scene {
            instance,
            path: vec![],
            heard: Heard::Handler(handler),
            values: vec![],
        })
    }

    fn top(&self) -> Instance {
        self.record.stack().last().unwrap().instance
    }

    fn stack(&self) -> Vec<(StackRouteId, u64)> {
        self.record
            .stack()
            .iter()
            .map(|OnStack { shown, instance }| match shown {
                Shown::Entry(route) => (*route, instance.0),
                Shown::Route(_) => panic!("a route in a plan with a router"),
            })
            .collect()
    }

    /// An event step 1 must refuse: the record and view come back exactly
    /// as they went in, with no effects.
    fn refused(&self, kind: EventKind) {
        let event = self.event(kind);
        let result = step(&self.nav.plan, self.record.clone(), self.view.clone(), event);
        assert_eq!(result.record, self.record);
        assert_eq!(result.view, self.view);
        assert!(result.effects.is_empty(), "{:?}", result.effects);
    }
}

fn kinds(effects: &[Effect]) -> Vec<&'static str> {
    effects
        .iter()
        .map(|effect| match effect {
            Effect::Note { kind, .. } => match kind {
                NoteKind::Started => "note started",
                NoteKind::Shown => "note shown",
                NoteKind::Ended => "note ended",
            },
            other => other.name(),
        })
        .collect()
}

fn present(route: StackRouteId, instance: u64, presentation: Presentation) -> Effect {
    Effect::Present {
        route: RouteId(route.0),
        instance: Instance(instance),
        presentation,
    }
}

fn pop(instance: u64) -> Effect {
    Effect::Pop { instance: Instance(instance) }
}

/// Nothing presented, a push: a new entry with a new id, the host told
/// `present` with the row's presentation, and the `shown` note the first
/// time, with the record's first moment shown.
#[test]
fn a_push_on_an_empty_stack_presents_and_writes_shown() {
    let mut run = Run::new(nav_plan(false, false));
    assert_eq!(run.record.first_shown(), None);
    let effects = run.start();
    assert_eq!(kinds(&effects), ["note started", "present", "note shown", "wake_at"]);
    assert_eq!(effects[1], present(run.nav.home, 1, Presentation::Push));
    assert_eq!(run.stack(), [(run.nav.home, 1)]);
    assert_eq!(run.record.first_shown(), Some(Moment(1_000)));
}

/// One presented, a push: a second entry on top, the `shown` note not
/// written again. The same route twice is two entries.
#[test]
fn a_push_on_top_presents_and_the_same_route_twice_is_two_entries() {
    let mut run = Run::new(nav_plan(false, false));
    run.start();
    let effects = run.press("open_a");
    assert_eq!(effects, [present(run.nav.detail, 2, Presentation::Sheet), Effect::WakeAt { at: None }]);
    let effects = run.press("open_a");
    assert_eq!(effects, [present(run.nav.detail, 3, Presentation::Sheet), Effect::WakeAt { at: None }]);
    assert_eq!(run.stack(), [(run.nav.home, 1), (run.nav.detail, 2), (run.nav.detail, 3)]);
    assert_eq!(run.record.first_shown(), Some(Moment(1_000)));
}

/// One presented, a replace: the top goes (`pop`) and a new one comes
/// (`present`), in that order, with a new id. Several presented: the top
/// only.
#[test]
fn a_replace_pops_the_top_then_presents_its_successor() {
    let mut run = Run::new(nav_plan(false, false));
    run.start();
    let effects = run.press("swap");
    assert_eq!(effects, [pop(1), present(run.nav.pane, 2, Presentation::Cover), Effect::WakeAt { at: None }]);
    assert_eq!(run.stack(), [(run.nav.pane, 2)]);

    let mut run = Run::new(nav_plan(false, false));
    run.start();
    run.press("open_a");
    let effects = run.press("swap");
    assert_eq!(effects, [pop(2), present(run.nav.pane, 3, Presentation::Cover), Effect::WakeAt { at: None }]);
    assert_eq!(run.stack(), [(run.nav.home, 1), (run.nav.pane, 3)]);
}

/// Nothing presented, a replace: it pushes, and the `shown` note is
/// written. A back: nothing, so the start changed nothing and its record
/// ends `unstarted`, with no note.
#[test]
fn on_an_empty_stack_a_replace_pushes_and_a_back_does_nothing() {
    let mut run = Run::new(nav_plan(false, false));
    let effects = run.start_at(2);
    assert_eq!(kinds(&effects), ["note started", "present", "note shown", "wake_at"]);
    assert_eq!(effects[1], present(run.nav.pane, 1, Presentation::Cover));
    assert_eq!(run.stack(), [(run.nav.pane, 1)]);

    let mut run = Run::new(nav_plan(false, false));
    let effects = run.start_at(3);
    assert_eq!(kinds(&effects), ["end"]);
    assert!(run.record.stack().is_empty());
    assert_eq!(run.record.ended(), Some(Ending::Unstarted));
}

/// Rule 1 with a router: a start that pushes an entry and backs it leaves
/// the stack as a fresh record has it, though the router's next id has
/// moved on, so it did not happen: its one effect is the end, `unstarted`.
/// A start that pushes and stays has started.
#[test]
fn a_start_that_pushes_and_backs_did_not_happen_and_one_that_pushes_has_started() {
    let mut run = Run::new(nav_plan(false, false));
    let effects = run.start_at(7);
    assert_eq!(effects, [Effect::End { reason: Ending::Unstarted }]);
    assert_eq!(run.record.ended(), Some(Ending::Unstarted));
    assert!(run.record.stack().is_empty());

    let mut run = Run::new(nav_plan(false, false));
    let effects = run.start_at(0);
    assert_eq!(kinds(&effects), ["note started", "present", "note shown", "wake_at"]);
    assert_eq!(run.record.ended(), None);
    assert_eq!(run.stack(), [(run.nav.home, 1)]);
}

fn here_and_clear(now: i64) -> EventKind {
    let fact = |fact| KnownItem::Fact {
        fact,
        value: Value::Bool(true),
        changed: Moment(now),
        became_true: Some(Moment(now)),
    };
    EventKind::Known {
        items: vec![fact(KnownFact::Here), fact(KnownFact::Clear)],
    }
}

/// Nothing presented and she is not known to be here: a push or a replace
/// is owed, not run, since its action can grow the router; once she is
/// here with `clear`, it runs and presents.
#[test]
fn a_push_or_a_replace_with_nothing_presented_is_owed_until_she_is_here() {
    let nav = nav_plan(false, false);
    let cases = [(4, nav.home, Presentation::Push), (5, nav.pane, Presentation::Cover)];
    for (entry, route, presentation) in cases {
        let mut run = Run::new(nav_plan(false, false));
        let effects = run.start_at(entry);
        assert!(effects.iter().all(|e| !matches!(e, Effect::Present { .. })), "{effects:?}");
        assert!(run.record.stack().is_empty());
        assert!(!run.record.owed().is_empty());
        let effects = run.deliver(here_and_clear(run.now));
        assert!(run.record.owed().is_empty());
        assert_eq!(run.stack(), [(route, 1)]);
        assert!(effects.contains(&present(route, 1, presentation)), "{effects:?}");
    }
}

/// The record has ended: a press and a start are refused at step 1.
#[test]
fn an_ended_record_refuses_every_event() {
    let mut run = Run::new(nav_plan(false, false));
    run.start();
    let instance = run.top();
    let handler = run.handler("open_a");
    run.press("leave");
    assert_eq!(run.record.ended(), Some(Ending::Exited));
    run.refused(EventKind::Scene {
        instance,
        path: vec![],
        heard: Heard::Handler(handler),
        values: vec![],
    });
    run.refused(EventKind::Start {
        entry: EntryId(0),
        fields: vec![],
    });
}

/// Several presented, a back: the top only. One presented, a back: `pop`,
/// and with nothing else keeping it the record finishes.
#[test]
fn a_back_pops_the_top_and_the_last_back_finishes_the_record() {
    let mut run = Run::new(nav_plan(false, false));
    run.start();
    run.press("open_a");
    let effects = run.press("back");
    assert_eq!(effects, [pop(2), Effect::WakeAt { at: None }]);
    assert_eq!(run.stack(), [(run.nav.home, 1)]);
    let effects = run.press("back");
    assert_eq!(kinds(&effects), ["pop", "note ended", "end"]);
    assert_eq!(effects[0], pop(1));
    assert_eq!(run.record.ended(), Some(Ending::Finished));
}

/// Ids come from the router's counter and are never used again: a back
/// then a push gives a new id.
#[test]
fn ids_are_never_used_again_after_a_back_and_a_push() {
    let mut run = Run::new(nav_plan(false, false));
    run.start();
    run.press("open_a");
    run.press("back");
    let effects = run.press("open_a");
    assert_eq!(effects[0], present(run.nav.detail, 3, Presentation::Sheet));
    assert_eq!(run.stack(), [(run.nav.home, 1), (run.nav.detail, 3)]);
}

/// A `go` to the place on top changes nothing.
#[test]
fn a_go_to_the_top_changes_nothing() {
    let mut run = Run::new(nav_plan(false, false));
    run.start();
    run.press("open_a");
    let effects = run.press("go_a");
    assert_eq!(effects, [Effect::WakeAt { at: None }]);
    assert_eq!(run.stack(), [(run.nav.home, 1), (run.nav.detail, 2)]);
}

/// A `go` to a place below: the entries over the nearest such one go, top
/// first. To the bottom: all but it.
#[test]
fn a_go_to_a_place_below_pops_what_is_over_it() {
    let mut run = Run::new(nav_plan(false, false));
    run.start();
    run.press("open_a");
    run.press("to_pane");
    run.press("to_pane");
    let effects = run.press("go_a");
    assert_eq!(effects, [pop(4), pop(3), Effect::WakeAt { at: None }]);
    assert_eq!(run.stack(), [(run.nav.home, 1), (run.nav.detail, 2)]);
    let effects = run.press("go_home");
    assert_eq!(effects, [pop(2), Effect::WakeAt { at: None }]);
    assert_eq!(run.stack(), [(run.nav.home, 1)]);
}

/// A `go` to a place nowhere on the stack pushes it; the same route with
/// another parameter value is another place.
#[test]
fn a_go_to_a_place_not_on_the_stack_pushes_it() {
    let mut run = Run::new(nav_plan(false, false));
    run.start();
    run.press("open_a");
    let effects = run.press("go_b");
    assert_eq!(effects, [present(run.nav.detail, 3, Presentation::Sheet), Effect::WakeAt { at: None }]);
    // `go_a` finds `a` below `b`.
    let effects = run.press("go_a");
    assert_eq!(effects, [pop(3), Effect::WakeAt { at: None }]);
}

/// A step that pushes an entry and backs it tells the host nothing, and the
/// id it took is spent.
#[test]
fn a_push_and_a_back_of_the_same_entry_in_one_step_emit_nothing() {
    let mut run = Run::new(nav_plan(false, false));
    run.start();
    let effects = run.press("bounce");
    assert_eq!(effects, [Effect::WakeAt { at: None }]);
    let effects = run.press("open_a");
    assert_eq!(effects[0], present(run.nav.detail, 3, Presentation::Sheet));
}

/// `exit` with something up: one `dismiss`, then the end, and the stack is
/// left empty. A start whose action only exits, with nothing up, changed
/// nothing: no `dismiss`, and it ends `unstarted`.
#[test]
fn exit_dismisses_once_when_the_stack_is_not_empty() {
    let mut run = Run::new(nav_plan(false, false));
    run.start();
    run.press("open_a");
    let effects = run.press("leave");
    assert_eq!(kinds(&effects), ["dismiss", "note ended", "end"]);
    assert_eq!(effects[0], Effect::Dismiss { reason: None });
    assert_eq!(effects[2], Effect::End { reason: Ending::Exited });
    assert!(run.record.stack().is_empty());
    assert!(!run.record.shows());

    let mut run = Run::new(nav_plan(false, false));
    let effects = run.deliver(EventKind::Start {
        entry: EntryId(1),
        fields: vec![],
    });
    assert_eq!(effects, [Effect::End { reason: Ending::Unstarted }]);
}

/// A plan with a router whose `do`s push a page and exit in the same step
/// (UNIV-7486): entry 0 only that, entry 1 with a slot written too, entry
/// 2 a push alone. A press on the page pushes another and exits.
struct Leaving {
    plan: Plan,
    nav: SlotId,
    pane: StackRouteId,
    push_leave: HandlerId,
}

fn leaving_plan() -> Leaving {
    let mut b = Builder::new("app", "leaving", 1);
    let num = b.number();
    let nav = b.router("nav");
    let mark = b.slot("mark", num, |e| {
        e.number(0.0);
    });
    let page = b.component("Page");
    let pane = b.stack_route("pane", "/pane", &[], page, Presentation::Sheet);
    let push = move |e: &mut primer_plan::Emitter| {
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(pane, 0);
        });
    };
    let push_leave = b.action("push_leave", &[], &[nav], move |e| {
        push(e);
        e.exit();
    });
    let mark_push_leave = b.action("mark_push_leave", &[], &[nav, mark], move |e| {
        e.number(1.0).store(mark);
        push(e);
        e.exit();
    });
    let open = b.action("open", &[], &[nav], push);
    let text = b.text();
    let ask = b.declare_told("ask", &[("q", text)], primer_plan::Place::Client);
    let tell_push_leave = b.action("tell_push_leave", &[], &[nav], move |e| {
        e.text("left").send(ask, 1);
        push(e);
        e.exit();
    });
    let handler = b.handler(page, "push_leave", &[], push_leave, &[]);
    b.entry(push_leave, &[]);
    b.entry(mark_push_leave, &[]);
    b.entry(open, &[]);
    b.entry(tell_push_leave, &[]);
    Leaving {
        plan: Plan::load(b.finish(), &Provides::nothing()).unwrap(),
        nav,
        pane,
        push_leave: handler,
    }
}

/// One step of a `Leaving` plan on a client; the record it leaves loads
/// as itself.
fn leaving_step(leaving: &Leaving, record: Record, view: View, now: i64, kind: EventKind) -> (Record, View, Vec<Effect>) {
    let event = Event {
        now: Moment(now),
        side: Side::Client,
        plan: leaving.plan.name(),
        generation: record.generation(),
        kind,
    };
    let StepResult { record, view, effects } = step(&leaving.plan, record, view, event);
    assert_eq!(Record::load(&leaving.plan, record.save()).as_ref().ok(), Some(&record));
    (record, view, effects)
}

fn leaving_start(leaving: &Leaving, entry: u32) -> (Record, View, Vec<Effect>) {
    let record = Record::new(&leaving.plan, RecordId(7)).unwrap();
    leaving_step(leaving, record, View::default(), 1_000, EventKind::Start {
        entry: EntryId(entry),
        fields: vec![],
    })
}

/// A start whose action pushes a page and whose `exit` runs in the same
/// step changed nothing: the `exit` takes every page away, so the stack is
/// not looked at. Its one effect is the end, `unstarted`; nothing is
/// presented, popped or dismissed. The record is left with its stack
/// empty, the router's next id moved on, and no first moment shown, and it
/// loads as itself.
#[test]
fn a_start_that_pushes_and_exits_in_one_step_did_not_happen() {
    let leaving = leaving_plan();
    let (record, _, effects) = leaving_start(&leaving, 0);
    assert_eq!(effects, [Effect::End { reason: Ending::Unstarted }]);
    assert_eq!(record.ended(), Some(Ending::Unstarted));
    assert!(record.stack().is_empty());
    assert!(!record.shows());
    assert_eq!(record.first_shown(), None);
    match record.slot(leaving.nav) {
        Some(Value::Record(fields)) => {
            assert_eq!(fields[0], Value::List(Vec::new()));
            assert!(matches!(&fields[1], Value::Number(next) if next.get() == 2.0), "{:?}", fields[1]);
        }
        other => panic!("{other:?}"),
    }
}

/// The same start with a slot written too changed something: it is a
/// counted start that exited, its page presented and then dismissed, as
/// an `exit` after something changed always was.
#[test]
fn a_start_that_writes_a_slot_pushes_and_exits_is_a_counted_start_that_exited() {
    let leaving = leaving_plan();
    let (record, _, effects) = leaving_start(&leaving, 1);
    assert_eq!(kinds(&effects), ["note started", "present", "note shown", "dismiss", "note ended", "end"]);
    assert_eq!(effects[1], present(leaving.pane, 1, Presentation::Sheet));
    assert_eq!(effects[3], Effect::Dismiss { reason: None });
    assert_eq!(effects[5], Effect::End { reason: Ending::Exited });
    assert_eq!(record.ended(), Some(Ending::Exited));
    assert!(record.stack().is_empty());
}

/// A start that tells a send, pushes and exits has changed something: it
/// is counted, and it exits with the page it pushed presented and
/// dismissed.
#[test]
fn a_start_that_tells_a_send_pushes_and_exits_is_a_counted_start_that_exited() {
    let leaving = leaving_plan();
    let (record, _, effects) = leaving_start(&leaving, 3);
    assert!(effects.contains(&present(leaving.pane, 1, Presentation::Sheet)), "{effects:?}");
    assert!(effects.contains(&Effect::Dismiss { reason: None }), "{effects:?}");
    assert_eq!(effects.last(), Some(&Effect::End { reason: Ending::Exited }));
    assert_eq!(record.ended(), Some(Ending::Exited));
    assert!(record.stack().is_empty());
}

/// A push and an `exit` in a later step, not the start, is an exit as
/// before: the page it pushed is presented, then everything is dismissed.
#[test]
fn a_push_and_an_exit_after_the_start_exits_as_before() {
    let leaving = leaving_plan();
    let (record, view, effects) = leaving_start(&leaving, 2);
    assert_eq!(kinds(&effects), ["note started", "present", "note shown", "wake_at"]);
    let instance = record.stack().last().unwrap().instance;
    let (record, _, effects) = leaving_step(&leaving, record, view, 2_000, EventKind::Scene {
        instance,
        path: vec![],
        heard: Heard::Handler(leaving.push_leave),
        values: vec![],
    });
    assert_eq!(kinds(&effects), ["present", "dismiss", "note ended", "end"]);
    assert_eq!(effects[0], present(leaving.pane, 2, Presentation::Sheet));
    assert_eq!(effects[3], Effect::End { reason: Ending::Exited });
    assert_eq!(record.ended(), Some(Ending::Exited));
    assert!(record.stack().is_empty());
}

/// `MAX_PRESENTED` entries are allowed, and a replace at that depth; one
/// more lands nothing and ends the record in `action.check`, with one
/// `dismiss` for what was up.
#[test]
fn the_entry_past_the_limit_lands_nothing_and_ends_in_action_check() {
    let mut run = Run::new(nav_plan(false, false));
    run.start();
    let effects = run.press("fill");
    assert_eq!(effects.len(), MAX_PRESENTED as usize);
    assert_eq!(run.stack().len(), MAX_PRESENTED as usize);
    let effects = run.press("swap");
    assert_eq!(kinds(&effects), ["pop", "present", "wake_at"]);
    // A back at that depth is allowed, and the push that fills it again.
    let effects = run.press("back");
    assert_eq!(kinds(&effects), ["pop", "wake_at"]);
    let effects = run.press("to_pane");
    assert_eq!(kinds(&effects), ["present", "wake_at"]);
    let before = run.stack();
    let effects = run.press("open_a");
    assert_eq!(kinds(&effects), ["dismiss", "note ended", "end"]);
    assert_eq!(run.record.ended(), Some(Ending::Fault(FaultCode::ActionCheck)));
    assert_eq!(before.len(), MAX_PRESENTED as usize);
}

/// In a plan with a router a `closed` on a row no swipe closes fails step
/// 1 and changes nothing: here a sheet that says nothing of a swipe. Every
/// kind of row is in `mod swipes`.
#[test]
fn a_closed_on_a_sheet_that_says_nothing_is_refused() {
    let mut run = Run::new(nav_plan(false, false));
    run.start();
    run.press("open_a");
    run.refused(EventKind::Closed { instance: Instance(2) });
}

/// A `scene` or `place` for an id no longer on the stack changes nothing.
#[test]
fn a_late_scene_or_place_changes_nothing() {
    let mut run = Run::new(nav_plan(false, false));
    run.start();
    run.press("open_a");
    let handler = run.handler("back");
    run.press("back");
    run.refused(EventKind::Scene {
        instance: Instance(2),
        path: vec![],
        heard: Heard::Handler(handler),
        values: vec![],
    });
    run.refused(EventKind::Place {
        instance: Instance(2),
        place: Place::default(),
    });
    // The entry still on the stack takes its place.
    let effects = run.deliver(EventKind::Place {
        instance: Instance(1),
        place: Place::default(),
    });
    assert!(!effects.is_empty());
}

/// A row's fills are worked out with the entry in hand: the detail's title
/// is its entry's `id` parameter.
#[test]
fn a_rows_fill_reads_the_entry_it_is_drawn_for() {
    let mut run = Run::new(nav_plan(false, false));
    run.start();
    run.press("open_a");
    let top = run.view.instances.last().unwrap();
    assert_eq!(top.instance, Instance(2));
    assert_eq!(top.state.as_ref().unwrap().props[0], Value::text("a"));
}

/// A client hands the record over only with an empty stack: a task keeps
/// it open once the last entry is gone.
#[test]
fn a_client_hands_over_only_with_an_empty_stack() {
    let mut run = Run::new(nav_plan(true, true));
    let effects = run.start();
    assert_ne!(effects.last(), Some(&Effect::HandOver));
    let effects = run.press("back");
    assert_eq!(effects[0], pop(1));
    assert_eq!(effects.last(), Some(&Effect::HandOver));
    assert_eq!(run.record.ended(), None);
}

/// An `empty` on an empty stack changes nothing and tells the host
/// nothing, and does not end a record something else keeps open.
#[test]
fn an_empty_on_an_empty_stack_changes_nothing() {
    let mut run = Run::new(nav_plan(false, true));
    let effects = run.start_at(6);
    let told: Vec<&Effect> = effects
        .iter()
        .filter(|e| matches!(e, Effect::Pop { .. } | Effect::Present { .. } | Effect::Dismiss { .. }))
        .collect();
    assert!(told.is_empty(), "{effects:?}");
    assert!(run.record.stack().is_empty());
    assert_eq!(run.record.first_shown(), None);
    assert_eq!(run.record.ended(), None);
}

/// An `empty` on three entries: three `pop`s, top first, and no `dismiss`.
/// It does not end the record by itself: with a task keeping it, it lives
/// on; with nothing keeping it, the ending rule finishes it, still with no
/// `dismiss`.
#[test]
fn an_empty_pops_every_entry_top_first_and_dismisses_nothing() {
    let mut run = Run::new(nav_plan(false, true));
    run.start();
    run.press("open_a");
    run.press("to_pane");
    let effects = run.press("empty");
    assert_eq!(effects[..3], [pop(3), pop(2), pop(1)]);
    assert!(!effects.iter().any(|e| matches!(e, Effect::Dismiss { .. } | Effect::End { .. })), "{effects:?}");
    assert!(run.record.stack().is_empty());
    assert_eq!(run.record.ended(), None);

    let mut run = Run::new(nav_plan(false, false));
    run.start();
    run.press("open_a");
    run.press("to_pane");
    let effects = run.press("empty");
    assert_eq!(kinds(&effects), ["pop", "pop", "pop", "note ended", "end"]);
    assert_eq!(effects[..3], [pop(3), pop(2), pop(1)]);
    assert_eq!(run.record.ended(), Some(Ending::Finished));
}

/// A push after an `empty` takes a new id: the router keeps its next id.
#[test]
fn a_push_after_an_empty_takes_a_new_id() {
    let mut run = Run::new(nav_plan(false, false));
    run.start();
    run.press("open_a");
    run.press("to_pane");
    let effects = run.press("reset");
    assert_eq!(
        effects,
        [pop(3), pop(2), pop(1), present(run.nav.detail, 4, Presentation::Sheet), Effect::WakeAt { at: None }]
    );
    assert_eq!(run.stack(), [(run.nav.detail, 4)]);
}

/// The router slot is in the record and starts empty; a saved record keeps
/// its entries and next id, and one that names an entry its plan has no
/// row for is refused.
#[test]
fn a_saved_router_round_trips_and_a_wrong_one_is_refused() {
    let mut run = Run::new(nav_plan(false, false));
    run.start();
    run.press("open_a");
    let saved = run.record.save();
    assert_eq!(
        saved.slots[run.nav.nav.0 as usize],
        Value::Record(vec![
            Value::List(vec![
                Value::Record(vec![num(1.0), num(0.0), Value::List(vec![]), Value::text("")]),
                Value::Record(vec![num(2.0), num(1.0), Value::List(vec![Value::text("a")]), Value::text("")]),
            ]),
            num(3.0),
        ])
    );
    let mut wrong = saved.clone();
    wrong.slots[run.nav.nav.0 as usize] = Value::Record(vec![
        Value::List(vec![Value::Record(vec![num(1.0), num(9.0), Value::List(vec![]), Value::text("")])]),
        num(2.0),
    ]);
    assert!(Record::load(&run.nav.plan, wrong).is_err());
}

/// A record that has not started holds its starting values, the router's
/// compared by its entries alone: one whose stack is empty but whose next
/// id has moved on loads, and one with an entry on its stack does not.
#[test]
fn an_unstarted_record_loads_only_with_an_empty_stack() {
    let nav = nav_plan(false, false);
    let slot = nav.nav.0 as usize;
    let fresh = Record::new(&nav.plan, RecordId(7)).unwrap().save();
    let mut moved = fresh.clone();
    moved.slots[slot] = Value::Record(vec![Value::List(vec![]), num(4.0)]);
    assert!(Record::load(&nav.plan, moved).is_ok());
    let mut stacked = fresh;
    stacked.slots[slot] = Value::Record(vec![
        Value::List(vec![Value::Record(vec![num(1.0), num(0.0), Value::List(vec![]), Value::text("")])]),
        num(2.0),
    ]);
    assert!(Record::load(&nav.plan, stacked).is_err());
}

fn num(n: f64) -> Value {
    Value::number(n).unwrap()
}

/// `closed` in a plan with a router. The host sends it for an entry whose
/// swipe closed it with no control to press; the machine takes that entry
/// and every entry over it off when the row lets a swipe close it, and
/// refuses it otherwise.
mod swipes {
    use super::*;
    use primer_plan::{DeriveId, Swipe};

    /// Every row shows `Page`, which has a handler for each `to_` action,
    /// which pushes the row and notes that something was opened; entry `i`
    /// starts by pushing row `i` alone.
    const ROWS: [(&str, Presentation, Option<&str>); 7] = [
        // A push that says nothing of a swipe: its edge swipe pops it.
        ("page", Presentation::Push, None),
        ("still", Presentation::Push, Some("none")),
        ("step", Presentation::Push, Some("close")),
        ("sheet", Presentation::Sheet, Some("close")),
        ("fixed", Presentation::Sheet, Some("none")),
        ("loose", Presentation::Sheet, None),
        ("pane", Presentation::Cover, Some("close")),
    ];

    struct Swipes {
        plan: Plan,
        nav: SlotId,
        depth: DeriveId,
        routes: Vec<StackRouteId>,
        handlers: Vec<HandlerId>,
    }

    /// The plan, a task keeping the record open once the stack is empty;
    /// with `exits`, each entry exits once a `to_` action has run and one
    /// entry is left, a condition that reads the router.
    fn swipes(exits: bool) -> Swipes {
        let mut b = Builder::new("app", "swipes", 1);
        let number = b.number();
        let flag = b.boolean();
        let nav = b.router("nav");
        let opened = b.slot("opened", flag, |e| {
            e.boolean(false);
        });
        let depth = b.derive("depth", number, |e| {
            e.slot(nav).router_depth();
        });
        let page = b.component("Page");
        let mut routes = Vec::new();
        let mut starts = Vec::new();
        let mut actions = Vec::new();
        for (name, presentation, swipe) in ROWS {
            let route = b.stack_route(name, &format!("/{name}"), &[], page, presentation);
            match swipe {
                None => {}
                Some("none") => {
                    b.swipe(route, Swipe::None);
                }
                Some(control) => {
                    b.swipe_control(route, control);
                }
            }
            let first = b.action(&format!("start_{name}"), &[], &[nav], move |e| {
                e.change_router(nav, RouterOp::Push, |e| {
                    e.path(route, 0);
                });
            });
            let push = b.action(&format!("to_{name}"), &[], &[nav, opened], move |e| {
                e.change_router(nav, RouterOp::Push, |e| {
                    e.path(route, 0);
                });
                e.boolean(true).store(opened);
            });
            routes.push(route);
            starts.push(first);
            actions.push(push);
        }
        let handlers = ROWS.iter().zip(&actions).map(|((name, ..), action)| b.handler(page, name, &[], *action, &[])).collect();
        let once_back = move |e: &mut primer_plan::Emitter| {
            let no = e.label();
            let end = e.label();
            e.slot(opened).jump_if_false(no);
            e.slot(nav).router_depth().number(1.0).equal().jump(end);
            e.place(no).boolean(false);
            e.place(end);
        };
        for action in &starts {
            if exits {
                b.entry(*action, &[&once_back]);
            } else {
                b.entry(*action, &[]);
            }
        }
        let wait = b.action("wait", &[], &[], |_| {});
        b.task("hold", |e| {
            e.boolean(true);
        }, TaskSchedule::After(60_000), wait);
        Swipes {
            plan: Plan::load(b.finish(), &Provides::nothing()).unwrap(),
            nav,
            depth,
            routes,
            handlers,
        }
    }

    fn row(name: &str) -> usize {
        ROWS.iter().position(|(n, ..)| *n == name).unwrap()
    }

    struct Run {
        s: Swipes,
        record: Record,
        view: View,
        now: i64,
    }

    impl Run {
        /// A record started by pushing `first`, at instance 1.
        fn new(s: Swipes, first: &str) -> Run {
            let record = Record::new(&s.plan, RecordId(7)).unwrap();
            let mut run = Run {
                s,
                record,
                view: View::default(),
                now: 1_000,
            };
            run.deliver(EventKind::Start {
                entry: EntryId(row(first) as u32),
                fields: vec![],
            });
            run
        }

        fn event(&self, kind: EventKind) -> Event {
            Event {
                now: Moment(self.now),
                side: Side::Client,
                plan: self.s.plan.name(),
                generation: self.record.generation(),
                kind,
            }
        }

        fn deliver(&mut self, kind: EventKind) -> Vec<Effect> {
            let event = self.event(kind);
            self.now += 1_000;
            let StepResult { record, view, effects } = step(&self.s.plan, self.record.clone(), self.view.clone(), event);
            let instances: Vec<Instance> = view.instances.iter().map(|v| v.instance).collect();
            let stack: Vec<Instance> = record.stack().iter().map(|p| p.instance).collect();
            assert_eq!(instances, stack);
            assert!(record.presented().is_empty());
            // A record a step leaves loads as itself: its derives are the
            // ones its slots give.
            assert_eq!(Record::load(&self.s.plan, record.save()).as_ref().ok(), Some(&record));
            self.record = record;
            self.view = view;
            effects
        }

        /// A press on the top entry that pushes `name`.
        fn push(&mut self, name: &str) {
            let instance = self.record.stack().last().unwrap().instance;
            let effects = self.deliver(EventKind::Scene {
                instance,
                path: vec![],
                heard: Heard::Handler(self.s.handlers[row(name)]),
                values: vec![],
            });
            assert!(effects.iter().any(|e| matches!(e, Effect::Present { .. })), "{effects:?}");
        }

        fn closed(&mut self, instance: u64) -> Vec<Effect> {
            self.deliver(EventKind::Closed { instance: Instance(instance) })
        }

        fn refused(&self, instance: u64) {
            let event = self.event(EventKind::Closed { instance: Instance(instance) });
            let result = step(&self.s.plan, self.record.clone(), self.view.clone(), event);
            assert_eq!(result.record, self.record);
            assert_eq!(result.view, self.view);
            assert!(result.effects.is_empty(), "{:?}", result.effects);
        }

        /// The stack, each entry by its row's name and its id.
        fn stack(&self) -> Vec<(&'static str, u64)> {
            self.record
                .stack()
                .iter()
                .map(|OnStack { shown, instance }| match shown {
                    Shown::Entry(route) => (ROWS[self.s.routes.iter().position(|r| r == route).unwrap()].0, instance.0),
                    Shown::Route(_) => panic!("a route in a plan with a router"),
                })
                .collect()
        }

        /// A cut: the step's effects are one `pop` for each id given, in
        /// that order, then the wake, then `hand over` when the cut left
        /// nothing on the stack (step 13: this client copy shows nothing,
        /// owes nothing, has no task due and awaits nothing, so it has
        /// ended its Client Experience; the task keeps the record itself);
        /// no action ran, so the counter, the told sends and every slot but
        /// the router are as they were; and the derive reading the router's
        /// depth was worked out again.
        fn cuts(&mut self, instance: u64, popped: &[u64]) {
            let counter = self.record.counter();
            let slots: Vec<Value> = self.record.state().slots().to_vec();
            let effects = self.closed(instance);
            let pops: Vec<Effect> = popped.iter().map(|i| pop(*i)).collect();
            assert_eq!(effects[..pops.len()], pops[..], "{effects:?}");
            let rest: &[&str] = if self.record.stack().is_empty() {
                &["wake_at", "hand_over"]
            } else {
                &["wake_at"]
            };
            assert_eq!(kinds(&effects[pops.len()..]), rest, "{effects:?}");
            assert_eq!(self.record.counter(), counter);
            assert!(self.record.sends().is_empty());
            let nav = self.s.nav.0 as usize;
            for (i, (before, after)) in slots.iter().zip(self.record.state().slots()).enumerate() {
                if i != nav {
                    assert_eq!(before, after, "slot {i}");
                }
            }
            let depth = self.record.stack().len() as f64;
            assert_eq!(self.record.derive(self.s.depth), Some(&num(depth)));
            assert_eq!(self.record.ended(), None);
        }
    }

    /// A sheet alone, its swipe a control: its entry leaves, the record
    /// lives on (a task keeps it), and the router keeps its next id.
    #[test]
    fn a_sheet_alone_leaves() {
        let mut run = Run::new(swipes(false), "sheet");
        run.cuts(1, &[1]);
        assert!(run.stack().is_empty());
        assert_eq!(run.next_id(), num(2.0));
    }

    /// A sheet with two pushes over it: all three leave, top first.
    #[test]
    fn a_sheet_with_two_pushes_over_it_leaves_with_them() {
        let mut run = Run::new(swipes(false), "sheet");
        run.push("page");
        run.push("step");
        assert_eq!(run.stack(), [("sheet", 1), ("page", 2), ("step", 3)]);
        run.cuts(1, &[3, 2, 1]);
        assert!(run.stack().is_empty());
    }

    /// A sheet under another sheet: closing the lower takes both.
    #[test]
    fn closing_a_sheet_under_a_sheet_takes_both() {
        let mut run = Run::new(swipes(false), "page");
        run.push("sheet");
        run.push("sheet");
        run.cuts(2, &[3, 2]);
        assert_eq!(run.stack(), [("page", 1)]);
    }

    /// A push over a push: closing the top takes it alone; closing the
    /// lower takes both.
    #[test]
    fn a_push_over_a_push() {
        let mut run = Run::new(swipes(false), "page");
        run.push("step");
        run.push("page");
        run.cuts(3, &[3]);
        assert_eq!(run.stack(), [("page", 1), ("step", 2)]);
        run.push("page");
        run.cuts(2, &[4, 2]);
        assert_eq!(run.stack(), [("page", 1)]);
    }

    /// A push at the bottom of the stack leaves too: no gesture there sends
    /// a `closed`, so the host never sends one, and the machine does not
    /// look.
    #[test]
    fn a_push_at_the_bottom_leaves() {
        let mut run = Run::new(swipes(false), "page");
        run.cuts(1, &[1]);
        assert!(run.stack().is_empty());
    }

    /// Rows no swipe closes: a push whose swipe is `none`, a sheet whose
    /// swipe is `none` or not said, and a cover, even one naming a
    /// control. Each refused, on top and below.
    #[test]
    fn a_row_no_swipe_closes_is_refused() {
        for name in ["still", "fixed", "loose", "pane"] {
            let mut run = Run::new(swipes(false), name);
            run.refused(1);
            run.push("page");
            run.refused(1);
            assert_eq!(run.stack(), [(name, 1), ("page", 2)]);
            let mut run = Run::new(swipes(false), "page");
            run.push(name);
            run.refused(2);
        }
    }

    /// An instance not on the stack: one never given, and one that has
    /// left.
    #[test]
    fn an_instance_not_on_the_stack_is_refused() {
        let mut run = Run::new(swipes(false), "page");
        run.push("sheet");
        run.refused(9);
        run.cuts(2, &[2]);
        run.refused(2);
    }

    /// While she is away (`here` false) a `closed` cuts as it does while she
    /// is here: no action runs, so nothing is owed.
    #[test]
    fn a_closed_cuts_while_she_is_away() {
        let mut run = Run::new(swipes(false), "page");
        run.push("sheet");
        run.deliver(EventKind::Known {
            items: vec![KnownItem::Fact {
                fact: KnownFact::Here,
                value: Value::Bool(false),
                changed: Moment(run.now),
                became_true: None,
            }],
        });
        run.cuts(2, &[2]);
        assert_eq!(run.stack(), [("page", 1)]);
        assert!(run.record.owed().is_empty());
    }

    /// An exit condition that reads the router is checked over the cut
    /// stack: what is left is popped and dismissed, and the record exits.
    #[test]
    fn an_exit_that_holds_after_the_cut_ends_the_record() {
        let mut run = Run::new(swipes(true), "page");
        run.push("sheet");
        let effects = run.closed(2);
        assert_eq!(kinds(&effects), ["pop", "dismiss", "note ended", "end"]);
        assert_eq!(effects[0], pop(2));
        assert_eq!(run.record.ended(), Some(Ending::Exited));
    }

    impl Run {
        /// The router's next id.
        fn next_id(&self) -> Value {
            match self.record.slot(self.s.nav) {
                Some(Value::Record(fields)) => fields[1].clone(),
                other => panic!("{other:?}"),
            }
        }
    }
}

/// A router handed to a component and handed back: the store settles it
/// against the stack the record holds (`router::settle`), so an id is never
/// used for a second visit.
mod settle {
    use super::*;
    use primer_plan::Does;

    /// The plan: `home` at `/` (push) and `detail` at `/detail/:id`
    /// (sheet), both shown by `Page`, which is handed the router as `nav`,
    /// keeps a copy of it in its own slot `saved`, and hands routers back
    /// through `commit`, which every row fills with the root's `commit`,
    /// an action that stores what it is handed in the router's slot.
    /// `Page` has a control for each: `push` (on `nav`), `keep`, `restore`
    /// (`saved` itself), `again` (a push on `saved`) and `back` (the
    /// root's `back`).
    struct Kept {
        plan: Plan,
        home: StackRouteId,
        detail: StackRouteId,
        commit: ActionId,
        handlers: Vec<(&'static str, HandlerId)>,
    }

    fn kept_plan() -> Kept {
        let mut b = Builder::new("app", "kept", 1);
        let nav = b.router("nav");
        let (router, _) = b.router_types();
        let page = b.component("Page");
        let nav_prop = b.value_prop(page, "nav", router);
        let commit_prop = b.action_prop(page, "commit", &[("value", router)]);
        let saved = b.own_slot(page, "saved", router, |e| {
            e.prop(nav_prop);
        });
        let home = b.stack_route("home", "/", &[], page, Presentation::Push);
        let detail = b.stack_route("detail", "/detail/:id", &["id"], page, Presentation::Sheet);
        let commit = b.action("commit", &[("value", router)], &[nav], |e| {
            e.param(0).store(nav);
        });
        let start = b.action("start", &[], &[nav], move |e| {
            e.router_value(nav).path(home, 0).router_push().store(nav);
        });
        let back = b.action("back", &[], &[nav], move |e| {
            e.router_value(nav).router_back().store(nav);
        });
        for route in [home, detail] {
            b.stack_fill_value(route, nav_prop, |e| {
                e.slot(nav);
            });
            b.stack_fill_action(route, commit_prop, commit, &[]);
        }
        let keep = b.component_action(page, "keep", &[], |e| {
            e.prop(nav_prop).store_own(saved);
        });
        let mut handlers = Vec::new();
        let object = b.object(page, "push");
        handlers.push(("push", b.on(page, object, "tap", &[], Does::Prop(commit_prop), &[&|e| {
            e.prop(nav_prop).text("a").path(detail, 1).router_push();
        }])));
        let object = b.object(page, "restore");
        handlers.push(("restore", b.on(page, object, "tap", &[], Does::Prop(commit_prop), &[&|e| {
            e.own(saved);
        }])));
        let object = b.object(page, "again");
        handlers.push(("again", b.on(page, object, "tap", &[], Does::Prop(commit_prop), &[&|e| {
            e.own(saved).text("b").path(detail, 1).router_push();
        }])));
        let object = b.object(page, "keep");
        handlers.push(("keep", b.on(page, object, "tap", &[], Does::Action(keep), &[])));
        handlers.push(("back", b.handler(page, "back", &[], back, &[])));
        b.entry(start, &[]);
        Kept {
            plan: Plan::load(b.finish(), &Provides::nothing()).unwrap(),
            home,
            detail,
            commit,
            handlers,
        }
    }

    struct Run {
        kept: Kept,
        record: Record,
        view: View,
        now: i64,
    }

    impl Run {
        fn new() -> Run {
            let kept = kept_plan();
            let record = Record::new(&kept.plan, RecordId(7)).unwrap();
            let mut run = Run { kept, record, view: View::default(), now: 1_000 };
            let effects = run.deliver(EventKind::Start { entry: EntryId(0), fields: vec![] });
            assert_eq!(effects[1], present(run.kept.home, 1, Presentation::Push));
            run
        }

        fn deliver(&mut self, kind: EventKind) -> Vec<Effect> {
            let event = Event {
                now: Moment(self.now),
                side: Side::Client,
                plan: self.kept.plan.name(),
                generation: self.record.generation(),
                kind,
            };
            self.now += 1_000;
            let StepResult { record, view, effects } = step(&self.kept.plan, self.record.clone(), self.view.clone(), event);
            assert_eq!(record.ended(), None, "{effects:?}");
            let instances: Vec<Instance> = view.instances.iter().map(|v| v.instance).collect();
            let stack: Vec<Instance> = record.stack().iter().map(|p| p.instance).collect();
            assert_eq!(instances, stack);
            assert_eq!(Record::load(&self.kept.plan, record.save()).as_ref().ok(), Some(&record));
            self.record = record;
            self.view = view;
            effects
        }

        /// A press of `name` on the page of the entry with this id.
        fn press(&mut self, on: u64, name: &str) -> Vec<Effect> {
            let handler = self.kept.handlers.iter().find(|(n, _)| *n == name).unwrap().1;
            self.deliver(EventKind::Scene {
                instance: Instance(on),
                path: vec![],
                heard: Heard::Handler(handler),
                values: vec![],
            })
        }

        fn stack(&self) -> Vec<(StackRouteId, u64)> {
            self.record
                .stack()
                .iter()
                .map(|OnStack { shown, instance }| match shown {
                    Shown::Entry(route) => (*route, instance.0),
                    Shown::Route(_) => panic!("a route in a plan with a router"),
                })
                .collect()
        }
    }

    fn wake() -> Effect {
        Effect::WakeAt { at: None }
    }

    /// Storing a handed router presents, so `commit` needs the person's
    /// phone, as `push` does.
    #[test]
    fn storing_a_handed_router_presents() {
        let kept = kept_plan();
        assert!(kept.plan.presents(kept.commit));
    }

    /// Section 1's hole, step by step: a copy of `{[1, 2], next 3}` is
    /// kept; the app pushes entry 3 and goes back, leaving next 4; a push
    /// on the copy gives `{[1, 2, 3], next 4}`, whose entry 3 is another
    /// page. Stored back, that entry is a new visit: it gets id 4, the host
    /// is told to present 4, and the next push gets 5.
    #[test]
    fn a_stale_router_stored_back_gives_the_returning_entry_a_new_id() {
        let mut run = Run::new();
        let (home, detail) = (run.kept.home, run.kept.detail);
        assert_eq!(run.press(1, "push"), [present(detail, 2, Presentation::Sheet), wake()]);
        assert_eq!(run.press(1, "keep"), [wake()]);
        assert_eq!(run.press(2, "push"), [present(detail, 3, Presentation::Sheet), wake()]);
        assert_eq!(run.press(3, "back"), [pop(3), wake()]);
        assert_eq!(run.press(1, "again"), [present(detail, 4, Presentation::Sheet), wake()]);
        assert_eq!(run.stack(), [(home, 1), (detail, 2), (detail, 4)]);
        assert_eq!(run.press(4, "push"), [present(detail, 5, Presentation::Sheet), wake()]);
    }

    /// A kept copy equal to the stack, entry for entry, is the same
    /// router: stored, it changes nothing, and the host is told nothing.
    /// One whose next id is lower does not lower the record's: the next
    /// push takes the id after the last one given out.
    #[test]
    fn an_equal_copy_stored_changes_nothing_and_the_counter_never_goes_down() {
        let mut run = Run::new();
        let (home, detail) = (run.kept.home, run.kept.detail);
        run.press(1, "push");
        run.press(1, "keep");
        assert_eq!(run.press(1, "restore"), [wake()]);
        assert_eq!(run.stack(), [(home, 1), (detail, 2)]);
        // The copy's next id is 3; the record's becomes 4.
        run.press(2, "push");
        run.press(3, "back");
        assert_eq!(run.press(1, "restore"), [wake()]);
        assert_eq!(run.stack(), [(home, 1), (detail, 2)]);
        assert_eq!(run.press(2, "push"), [present(detail, 4, Presentation::Sheet), wake()]);
    }

    /// A stale copy that reorders nothing but holds entries that have left:
    /// `[1, 2, 3]` kept, then the stack made `[1, 4, 5]`. Stored back,
    /// entry 1 is kept, and from 2 up every entry is re-made: `[1, 6, 7]`.
    /// The host is told to pop 5 and 4, top first, then present 6 and 7.
    #[test]
    fn a_stale_copy_re_mints_from_the_middle_up() {
        let mut run = Run::new();
        let (home, detail) = (run.kept.home, run.kept.detail);
        run.press(1, "push");
        run.press(2, "push");
        assert_eq!(run.press(1, "keep"), [wake()]);
        run.press(3, "back");
        run.press(2, "back");
        assert_eq!(run.press(1, "push"), [present(detail, 4, Presentation::Sheet), wake()]);
        assert_eq!(run.press(4, "push"), [present(detail, 5, Presentation::Sheet), wake()]);
        let effects = run.press(1, "restore");
        assert_eq!(
            effects,
            [pop(5), pop(4), present(detail, 6, Presentation::Sheet), present(detail, 7, Presentation::Sheet), wake()]
        );
        assert_eq!(run.stack(), [(home, 1), (detail, 6), (detail, 7)]);
        assert_eq!(run.press(7, "push"), [present(detail, 8, Presentation::Sheet), wake()]);
    }

    /// The settle compares the whole entry, never its id alone. A copy
    /// `{[1], next 2}` is kept; the app pushes `detail` "a" as entry 2; a
    /// push of `detail` "b" on the copy gives `{[1, 2], next 3}`, whose
    /// entry 2 is "b" while the stack's entry 2 is "a". Stored back, that
    /// entry is not the stack's: it is made anew as entry 3, the host is
    /// told to pop 2 and present 3, and the next push takes 4.
    #[test]
    fn a_copy_whose_entry_has_the_id_of_another_on_the_stack_has_it_made_anew() {
        let mut run = Run::new();
        let (home, detail) = (run.kept.home, run.kept.detail);
        assert_eq!(run.press(1, "keep"), [wake()]);
        assert_eq!(run.press(1, "push"), [present(detail, 2, Presentation::Sheet), wake()]);
        assert_eq!(run.press(1, "again"), [pop(2), present(detail, 3, Presentation::Sheet), wake()]);
        assert_eq!(run.stack(), [(home, 1), (detail, 3)]);
        let entry = |id: f64, route: StackRouteId, params: &[&str]| {
            Value::Record(vec![num(id), num(f64::from(route.0)), Value::List(params.iter().map(|p| Value::text(*p)).collect()), Value::text("")])
        };
        assert_eq!(
            run.record.save().slots[0],
            Value::Record(vec![Value::List(vec![entry(1.0, home, &[]), entry(3.0, detail, &["b"])]), num(4.0)])
        );
        assert_eq!(run.press(3, "push"), [present(detail, 4, Presentation::Sheet), wake()]);
    }

    /// A kept copy the client changed so that an entry is not one a step
    /// could make: its route not a whole row number, a row the plan does not
    /// have, or a row with another count of parameters. Such an entry does
    /// not fit the entries' type, so the copy does not fit its own slot:
    /// the page is started again from its props as the view is settled,
    /// its copy is the router the record holds, and storing it changes
    /// nothing. The edited entry never reaches the record.
    #[test]
    fn a_copy_holding_an_entry_no_step_makes_is_never_stored() {
        let routes = [1.0000000002328306, 9.0, 0.0];
        for route in routes {
            let mut run = Run::new();
            run.press(1, "push");
            run.press(1, "keep");
            // `saved`, `Page`'s one own slot, on the page of entry 1: the
            // router's entries, then its next id; entry 2 is `detail`.
            let state = run.view.instances[0].state.as_mut().unwrap();
            let Value::Record(router) = &mut state.slots[0] else { panic!("{:?}", state.slots[0]) };
            let Value::List(entries) = &mut router[0] else { panic!("{router:?}") };
            let Value::Record(fields) = &mut entries[1] else { panic!("{entries:?}") };
            fields[1] = Value::number(route).unwrap();
            let handler = run.kept.handlers.iter().find(|(n, _)| *n == "restore").unwrap().1;
            let event = Event {
                now: Moment(run.now),
                side: Side::Client,
                plan: run.kept.plan.name(),
                generation: run.record.generation(),
                kind: EventKind::Scene {
                    instance: Instance(1),
                    path: vec![],
                    heard: Heard::Handler(handler),
                    values: vec![],
                },
            };
            let settled = nux_machine::settle(&run.kept.plan, &run.record, run.view.clone());
            assert_eq!(settled.instances[0].state, None, "route {route}");
            let before = run.record.save().slots;
            let StepResult { record, .. } = step(&run.kept.plan, run.record.clone(), run.view.clone(), event);
            assert_eq!(record.ended(), None, "route {route}");
            assert_eq!(record.save().slots, before, "route {route}");
            assert_eq!(Record::load(&run.kept.plan, record.save()).as_ref(), Ok(&record), "route {route}");
        }
    }
}

/// An entry kept outside the stack: in a root slot of the optional of the
/// entries' type, of a list of them, and in a shape's field. What a kept
/// entry holds is checked by the fit of a value to its type, wherever it
/// comes in; that its id is one the router has given out is checked where
/// the record is whole (at a commit and at load) and at the door (an
/// action's arguments).
mod kept {
    use super::*;
    use primer_plan::Does;

    /// The plan: `home` at `/` (push) and `detail` at `/detail/:id`
    /// (sheet), both shown by `Page`, which is handed the router as `nav`
    /// and its entry as `entry`. The root keeps an entry in `kept` (an
    /// optional entry), `listed` (a list of entries) and `field` (a shape
    /// whose first field is an optional entry). `Page` keeps its entry in
    /// its own slots `held`, `many` and `inner`, of the same three types.
    /// Its controls: `keep` (the root's `keep`, which keeps the top entry
    /// in all three root slots), `hand` (its three own slots handed to the
    /// root's `hand`, which stores them in the root's three), `adopt` (a
    /// push on the router it is handed, handed to the root's `adopt`, which
    /// keeps that router's top in `kept` and does not store the router),
    /// `open` (a push of `detail` "a") and `back`.
    struct Kept {
        plan: Plan,
        kept: SlotId,
        listed: SlotId,
        field: SlotId,
        home: StackRouteId,
        detail: StackRouteId,
        handlers: Vec<(&'static str, HandlerId)>,
    }

    fn kept_plan() -> Kept {
        let mut b = Builder::new("app", "kept", 1);
        let nav = b.router("nav");
        let (router, entry) = b.router_types();
        let num = b.number();
        let maybe = b.optional(entry);
        let entries = b.list(entry);
        let holder = b.shape(&[("kept", maybe), ("n", num)]);
        let kept = b.slot("kept", maybe, |e| {
            e.none();
        });
        let listed = b.slot("listed", entries, |e| {
            e.list(0);
        });
        let field = b.slot("field", holder, |e| {
            e.none().number(0.0).record(2);
        });
        let page = b.component("Page");
        let nav_prop = b.value_prop(page, "nav", router);
        let entry_prop = b.value_prop(page, "entry", entry);
        let hand_prop = b.action_prop(page, "hand", &[("kept", maybe), ("listed", entries), ("field", holder)]);
        let adopt_prop = b.action_prop(page, "adopt", &[("value", router)]);
        let held = b.own_slot(page, "held", maybe, |e| {
            e.prop(entry_prop).some();
        });
        let many = b.own_slot(page, "many", entries, |e| {
            e.prop(entry_prop).list(1);
        });
        let inner = b.own_slot(page, "inner", holder, |e| {
            e.prop(entry_prop).some().number(1.0).record(2);
        });
        let home = b.stack_route("home", "/", &[], page, Presentation::Push);
        let detail = b.stack_route("detail", "/detail/:id", &["id"], page, Presentation::Sheet);
        let hand = b.action("hand", &[("kept", maybe), ("listed", entries), ("field", holder)], &[kept, listed, field], |e| {
            e.param(0).store(kept);
            e.param(1).store(listed);
            e.param(2).store(field);
        });
        let adopt = b.action("adopt", &[("value", router)], &[kept], |e| {
            e.param(0).router_top().store(kept);
        });
        let start = b.action("start", &[], &[nav], move |e| {
            e.router_value(nav).path(home, 0).router_push().store(nav);
        });
        let open = b.action("open", &[], &[nav], move |e| {
            e.router_value(nav).text("a").path(detail, 1).router_push().store(nav);
        });
        let back = b.action("back", &[], &[nav], move |e| {
            e.router_value(nav).router_back().store(nav);
        });
        let keep = b.action("keep", &[], &[kept, listed, field], move |e| {
            e.slot(nav).router_top().store(kept);
            let missing = e.label();
            let end = e.label();
            e.slot(nav).router_top().jump_if_none(missing).list(1).jump(end);
            e.place(missing).list(0);
            e.place(end).store(listed);
            e.slot(nav).router_top().number(2.0).record(2).store(field);
        });
        for route in [home, detail] {
            b.stack_fill_value(route, nav_prop, |e| {
                e.slot(nav);
            });
            b.stack_fill_value(route, entry_prop, |e| {
                e.param(0);
            });
            b.stack_fill_action(route, hand_prop, hand, &[]);
            b.stack_fill_action(route, adopt_prop, adopt, &[]);
        }
        let mut handlers = Vec::new();
        let object = b.object(page, "hand");
        handlers.push((
            "hand",
            b.on(page, object, "tap", &[], Does::Prop(hand_prop), &[
                &|e| {
                    e.own(held);
                },
                &|e| {
                    e.own(many);
                },
                &|e| {
                    e.own(inner);
                },
            ]),
        ));
        let object = b.object(page, "adopt");
        handlers.push((
            "adopt",
            b.on(page, object, "tap", &[], Does::Prop(adopt_prop), &[&|e| {
                e.prop(nav_prop).text("b").path(detail, 1).router_push();
            }]),
        ));
        handlers.push(("keep", b.handler(page, "keep", &[], keep, &[])));
        handlers.push(("open", b.handler(page, "open", &[], open, &[])));
        handlers.push(("back", b.handler(page, "back", &[], back, &[])));
        b.entry(start, &[]);
        let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
        assert_eq!(plan.kept_slots(), [kept, listed, field]);
        Kept {
            plan,
            kept,
            listed,
            field,
            home,
            detail,
            handlers,
        }
    }

    struct Run {
        kept: Kept,
        record: Record,
        view: View,
        now: i64,
    }

    impl Run {
        fn new() -> Run {
            let kept = kept_plan();
            let record = Record::new(&kept.plan, RecordId(7)).unwrap();
            let mut run = Run { kept, record, view: View::default(), now: 1_000 };
            let (result, _) = run.step(EventKind::Start { entry: EntryId(0), fields: vec![] });
            run.take(result);
            run
        }

        /// One step, not yet taken: what it gave, and the record it began
        /// with.
        fn step(&mut self, kind: EventKind) -> (StepResult, Record) {
            let event = Event {
                now: Moment(self.now),
                side: Side::Client,
                plan: self.kept.plan.name(),
                generation: self.record.generation(),
                kind,
            };
            self.now += 1_000;
            (step(&self.kept.plan, self.record.clone(), self.view.clone(), event), self.record.clone())
        }

        /// Keep a step's result: the record goes on and loads again as
        /// itself.
        fn take(&mut self, result: StepResult) {
            let StepResult { record, view, effects } = result;
            assert_eq!(record.ended(), None, "{effects:?}");
            assert_eq!(Record::load(&self.kept.plan, record.save()).as_ref().ok(), Some(&record));
            self.record = record;
            self.view = view;
        }

        fn scene(&self, on: u64, name: &str) -> EventKind {
            let handler = self.kept.handlers.iter().find(|(n, _)| *n == name).unwrap().1;
            EventKind::Scene {
                instance: Instance(on),
                path: vec![],
                heard: Heard::Handler(handler),
                values: vec![],
            }
        }

        /// A press of `name` on the page of the entry with this id, which
        /// leaves the record going.
        fn press(&mut self, on: u64, name: &str) {
            let kind = self.scene(on, name);
            let (result, _) = self.step(kind);
            self.take(result);
        }

        /// A press that ends the record: its fault, and the record it
        /// leaves loads again as itself.
        fn faults(&mut self, on: u64, name: &str) -> Option<Ending> {
            let kind = self.scene(on, name);
            let (StepResult { record, .. }, _) = self.step(kind);
            assert_eq!(Record::load(&self.kept.plan, record.save()).as_ref(), Ok(&record));
            record.ended()
        }

        fn slot(&self, slot: SlotId) -> Value {
            self.record.save().slots[slot.0 as usize].clone()
        }
    }

    fn entry(id: f64, route: StackRouteId, params: &[&str]) -> Value {
        Value::Record(vec![num(id), num(f64::from(route.0)), Value::List(params.iter().map(|p| Value::text(*p)).collect()), Value::text("")])
    }

    /// The entry in a value of one of the three kept types: an optional
    /// entry, a list of entries (its first), or the shape holding an
    /// optional entry first.
    fn entry_in(value: &mut Value) -> &mut Vec<Value> {
        let inner = match value {
            Value::Some(inner) => inner.as_mut(),
            Value::List(items) => &mut items[0],
            Value::Record(fields) => match &mut fields[0] {
                Value::Some(inner) => inner.as_mut(),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        };
        match inner {
            Value::Record(fields) => fields,
            other => panic!("{other:?}"),
        }
    }

    /// The three edits of a kept entry that make it one no step makes: a
    /// route that is no row, a row that takes another count of parameters
    /// (`home` takes none, the entry holds one), and a route that is not a
    /// whole number.
    const EDITS: [(&str, f64); 3] = [("no row", 9.0), ("another count", 0.0), ("not whole", 1.0000000002328306)];

    /// A saved record whose kept entry no step of the plan could make does
    /// not load, in each of the three places, and nor does one whose kept
    /// entry has an id at or far past the router's next id, which the
    /// router has not given out. One whose kept entry was given out and has since left
    /// the stack loads.
    #[test]
    fn a_kept_entry_is_refused_at_load_unless_a_step_could_have_kept_it() {
        let mut run = Run::new();
        run.press(1, "open");
        run.press(2, "keep");
        let (kept, listed, field) = (run.kept.kept, run.kept.listed, run.kept.field);
        assert_eq!(run.slot(kept), Value::some(entry(2.0, run.kept.detail, &["a"])));
        assert_eq!(run.slot(listed), Value::List(vec![entry(2.0, run.kept.detail, &["a"])]));
        assert_eq!(run.slot(field), Value::Record(vec![Value::some(entry(2.0, run.kept.detail, &["a"])), num(2.0)]));
        let saved = run.record.save();
        assert!(Record::load(&run.kept.plan, saved.clone()).is_ok());
        for slot in [kept, listed, field] {
            for (why, route) in EDITS {
                let mut hostile = saved.clone();
                entry_in(&mut hostile.slots[slot.0 as usize])[1] = num(route);
                assert!(Record::load(&run.kept.plan, hostile).is_err(), "{why}, slot {slot:?}");
            }
            // The next id is 3, and an id far past it. Only a commit gives
            // an id out.
            for id in [3.0, 1_000.0] {
                let mut hostile = saved.clone();
                entry_in(&mut hostile.slots[slot.0 as usize])[0] = num(id);
                assert!(Record::load(&run.kept.plan, hostile).is_err(), "id {id}, slot {slot:?}");
            }
        }
        // Entry 2 leaves the stack and stays kept.
        run.press(2, "back");
        assert_eq!(run.slot(kept), Value::some(entry(2.0, run.kept.detail, &["a"])));
        assert_eq!(run.record.stack().len(), 1);
    }

    /// Keeping an entry a `push` made and no action stored moves the
    /// router's next id past it: a page pushes `detail` "b" on the router
    /// it is handed and hands it to `adopt`, which keeps its top without
    /// storing the router. The new entry's id, 2, is the router's next id,
    /// so the commit moves the next id to 3 and writes the router's slot
    /// with it, its stack as it was. The step presents nothing, dismisses
    /// nothing and writes nothing to the scene: its one effect is the
    /// wake. The router's slot is marked as written, so the page's `nav`
    /// prop, which reads it, is worked out again and holds the next id 3;
    /// nothing in the scene reads it. The record saves and loads as
    /// itself, and a later push takes id 3, past the kept entry's.
    #[test]
    fn keeping_an_entry_of_a_push_no_action_stored_gives_out_its_id() {
        let mut run = Run::new();
        let nav = |run: &Run| run.record.save().slots[0].clone();
        assert_eq!(nav(&run), Value::Record(vec![Value::List(vec![entry(1.0, run.kept.home, &[])]), num(2.0)]));
        let written = run.view.instances[0].state.as_ref().map(|state| state.written.clone());
        let kind = run.scene(1, "adopt");
        let (result, _) = run.step(kind);
        assert_eq!(result.effects, [Effect::WakeAt { at: None }]);
        let page = result.view.instances[0].state.as_ref().unwrap();
        assert_eq!(page.props[0], Value::Record(vec![Value::List(vec![entry(1.0, run.kept.home, &[])]), num(3.0)]));
        assert_eq!(Some(page.written.clone()), written);
        run.take(result);
        assert_eq!(run.slot(run.kept.kept), Value::some(entry(2.0, run.kept.detail, &["b"])));
        assert_eq!(nav(&run), Value::Record(vec![Value::List(vec![entry(1.0, run.kept.home, &[])]), num(3.0)]));
        assert_eq!(run.record.stack().len(), 1);
        run.press(1, "open");
        assert_eq!(
            nav(&run),
            Value::Record(vec![Value::List(vec![entry(1.0, run.kept.home, &[]), entry(3.0, run.kept.detail, &["a"])]), num(4.0)])
        );
        assert_eq!(run.slot(run.kept.kept), Value::some(entry(2.0, run.kept.detail, &["b"])));
    }

    /// A page's own slots are the client's. Edited so the entry they keep
    /// is one no step makes, they do not fit, so the page starts again from
    /// its props and hands the root the entry the stack holds. Edited to an
    /// id the router has not given out, at its next id or far past it, they
    /// fit, and the door refuses them: the action trips. Edited to an id given out and since popped,
    /// they come in and are kept, and reading that entry reads the numbers
    /// and texts it holds.
    #[test]
    fn a_kept_entry_a_page_edits_is_started_again_or_refused_at_the_door() {
        let home = kept_plan().home;
        let real = entry(1.0, home, &[]);
        for own in 0..3 {
            for (why, route) in EDITS {
                let mut run = Run::new();
                let state = run.view.instances[0].state.as_mut().unwrap();
                // The real entry is `home`, which takes no parameter: one
                // given makes another count.
                let fields = entry_in(&mut state.slots[own]);
                fields[1] = num(route);
                if route == 0.0 {
                    fields[2] = Value::List(vec![Value::text("a")]);
                }
                run.press(1, "hand");
                assert_eq!(run.slot(run.kept.kept), Value::some(real.clone()), "{why}, own slot {own}");
                assert_eq!(run.slot(run.kept.listed), Value::List(vec![real.clone()]), "{why}, own slot {own}");
            }
            // The next id is 2, and an id far past it: the door is strict.
            for id in [2.0, 1_000.0] {
                let mut run = Run::new();
                let state = run.view.instances[0].state.as_mut().unwrap();
                entry_in(&mut state.slots[own])[0] = num(id);
                assert_eq!(run.faults(1, "hand"), Some(Ending::Fault(FaultCode::ActionCheck)), "id {id}, own slot {own}");
            }

            // Entry 2 given out and popped: the next id is 3.
            let mut run = Run::new();
            run.press(1, "open");
            run.press(2, "back");
            let state = run.view.instances[0].state.as_mut().unwrap();
            let fields = entry_in(&mut state.slots[own]);
            fields[0] = num(2.0);
            fields[1] = num(f64::from(run.kept.detail.0));
            fields[2] = Value::List(vec![Value::text("a")]);
            run.press(1, "hand");
            let popped = entry(2.0, run.kept.detail, &["a"]);
            let held = match own {
                0 => run.slot(run.kept.kept),
                1 => run.slot(run.kept.listed),
                _ => run.slot(run.kept.field),
            };
            let mut found = held.clone();
            assert_eq!(Value::Record(entry_in(&mut found).clone()), popped, "own slot {own}");
            assert_eq!(run.record.stack().len(), 1);
        }
    }
}

/// A router value anywhere but the router's slot is held to a stack's own
/// rules (its ids rise, each below its own next id, which is in bounds) at
/// load and at the door, and its entries are not held to the router slot's
/// next id: a `push` no action stored rightly holds its new entry there.
mod kept_routers {
    use super::*;
    use primer_plan::Does;
    use primer_plan::limits::MAX_ENTRY_ID;

    /// The plan: `home` at `/` (push) and `detail` at `/detail/:id`, both
    /// shown by `Page`, handed the router as `nav`. The root keeps a router
    /// value in `other` (an optional router), `many` (a list of routers)
    /// and `field` (a shape whose first field is an optional router), which
    /// no code of the plan fills: only what a page hands the root's `hand`
    /// does. `Page` has own slots of the same three types, all empty at its
    /// start, and `saved`, a copy of the router it is handed. Its controls:
    /// `hand` (its three own slots handed to the root's `hand`), `look`
    /// (`saved` handed to the root's `look`, which takes a router and
    /// stores nothing) and `push` (a push on the router it is handed,
    /// handed to `look`).
    struct Kept {
        plan: Plan,
        slots: [SlotId; 3],
        home: StackRouteId,
        detail: StackRouteId,
        handlers: Vec<(&'static str, HandlerId)>,
    }

    fn kept_plan() -> Kept {
        let mut b = Builder::new("app", "kept routers", 1);
        let nav = b.router("nav");
        let (router, _) = b.router_types();
        let num = b.number();
        let maybe = b.optional(router);
        let listed = b.list(router);
        let holder = b.shape(&[("r", maybe), ("n", num)]);
        let other = b.slot("other", maybe, |e| {
            e.none();
        });
        let many = b.slot("many", listed, |e| {
            e.list(0);
        });
        let field = b.slot("field", holder, |e| {
            e.none().number(0.0).record(2);
        });
        let page = b.component("Page");
        let nav_prop = b.value_prop(page, "nav", router);
        let hand_prop = b.action_prop(page, "hand", &[("other", maybe), ("many", listed), ("field", holder)]);
        let look_prop = b.action_prop(page, "look", &[("value", router)]);
        let own_other = b.own_slot(page, "other", maybe, |e| {
            e.none();
        });
        let own_many = b.own_slot(page, "many", listed, |e| {
            e.list(0);
        });
        let own_field = b.own_slot(page, "field", holder, |e| {
            e.none().number(0.0).record(2);
        });
        let saved = b.own_slot(page, "saved", router, |e| {
            e.prop(nav_prop);
        });
        let home = b.stack_route("home", "/", &[], page, Presentation::Push);
        let detail = b.stack_route("detail", "/detail/:id", &["id"], page, Presentation::Sheet);
        let hand = b.action("hand", &[("other", maybe), ("many", listed), ("field", holder)], &[other, many, field], |e| {
            e.param(0).store(other);
            e.param(1).store(many);
            e.param(2).store(field);
        });
        let look = b.action("look", &[("value", router)], &[], |_| {});
        let start = b.action("start", &[], &[nav], move |e| {
            e.router_value(nav).path(home, 0).router_push().store(nav);
        });
        for route in [home, detail] {
            b.stack_fill_value(route, nav_prop, |e| {
                e.slot(nav);
            });
            b.stack_fill_action(route, hand_prop, hand, &[]);
            b.stack_fill_action(route, look_prop, look, &[]);
        }
        let mut handlers = Vec::new();
        let object = b.object(page, "hand");
        handlers.push((
            "hand",
            b.on(page, object, "tap", &[], Does::Prop(hand_prop), &[
                &|e| {
                    e.own(own_other);
                },
                &|e| {
                    e.own(own_many);
                },
                &|e| {
                    e.own(own_field);
                },
            ]),
        ));
        let object = b.object(page, "look");
        handlers.push((
            "look",
            b.on(page, object, "tap", &[], Does::Prop(look_prop), &[&|e| {
                e.own(saved);
            }]),
        ));
        let object = b.object(page, "push");
        handlers.push((
            "push",
            b.on(page, object, "tap", &[], Does::Prop(look_prop), &[&|e| {
                e.prop(nav_prop).text("a").path(detail, 1).router_push();
            }]),
        ));
        b.entry(start, &[]);
        let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
        assert_eq!(plan.kept_slots(), [other, many, field]);
        Kept {
            plan,
            slots: [other, many, field],
            home,
            detail,
            handlers,
        }
    }

    struct Run {
        kept: Kept,
        record: Record,
        view: View,
        now: i64,
    }

    impl Run {
        /// Started: the stack holds `home` as entry 1, and the next id is 2.
        fn new() -> Run {
            let kept = kept_plan();
            let record = Record::new(&kept.plan, RecordId(7)).unwrap();
            let mut run = Run { kept, record, view: View::default(), now: 1_000 };
            let result = run.step(EventKind::Start { entry: EntryId(0), fields: vec![] });
            run.take(result);
            run
        }

        fn step(&mut self, kind: EventKind) -> StepResult {
            let event = Event {
                now: Moment(self.now),
                side: Side::Client,
                plan: self.kept.plan.name(),
                generation: self.record.generation(),
                kind,
            };
            self.now += 1_000;
            step(&self.kept.plan, self.record.clone(), self.view.clone(), event)
        }

        /// Keep a step's result: the record goes on and loads again as
        /// itself.
        fn take(&mut self, result: StepResult) {
            let StepResult { record, view, effects } = result;
            assert_eq!(record.ended(), None, "{effects:?}");
            assert_eq!(Record::load(&self.kept.plan, record.save()).as_ref().ok(), Some(&record));
            self.record = record;
            self.view = view;
        }

        fn scene(&self, name: &str) -> EventKind {
            let handler = self.kept.handlers.iter().find(|(n, _)| *n == name).unwrap().1;
            EventKind::Scene {
                instance: Instance(1),
                path: vec![],
                heard: Heard::Handler(handler),
                values: vec![],
            }
        }

        /// A press on the page of entry 1 that leaves the record going.
        fn press(&mut self, name: &str) {
            let kind = self.scene(name);
            let result = self.step(kind);
            self.take(result);
        }

        /// A press that ends the record: how, and the record it leaves
        /// loads again as itself.
        fn faults(&mut self, name: &str) -> Option<Ending> {
            let kind = self.scene(name);
            let StepResult { record, .. } = self.step(kind);
            assert_eq!(Record::load(&self.kept.plan, record.save()).as_ref(), Ok(&record));
            record.ended()
        }

        /// The page's own slot at this position, as the view holds it.
        fn own(&mut self, at: usize) -> &mut Value {
            &mut self.view.instances[0].state.as_mut().unwrap().slots[at]
        }
    }

    fn entry(id: f64, route: StackRouteId, params: &[&str]) -> Value {
        Value::Record(vec![num(id), num(f64::from(route.0)), Value::List(params.iter().map(|p| Value::text(*p)).collect()), Value::text("")])
    }

    /// A router value of `home` entries with these ids and this next id.
    fn stack(home: StackRouteId, ids: &[f64], next: f64) -> Value {
        Value::Record(vec![Value::List(ids.iter().map(|id| entry(*id, home, &[])).collect()), num(next)])
    }

    /// The router value in each of the three kept places: the optional, the
    /// list (its one item), and the shape's first field.
    fn placed(value: &Value) -> [Value; 3] {
        [
            Value::some(value.clone()),
            Value::List(vec![value.clone()]),
            Value::Record(vec![Value::some(value.clone()), num(1.0)]),
        ]
    }

    /// Router values that fit the router's type but are no stack: ids that
    /// do not rise, an id at its own next id, an id past it, and a next id
    /// of 0 and past `MAX_ENTRY_ID`.
    fn hostile(home: StackRouteId) -> [(&'static str, Value); 5] {
        [
            ("ids that do not rise", stack(home, &[2.0, 1.0], 3.0)),
            ("an id at its own next id", stack(home, &[1.0, 3.0], 3.0)),
            ("an id past its own next id", stack(home, &[4.0], 3.0)),
            ("a next id of 0", stack(home, &[], 0.0)),
            ("a next id past the largest", stack(home, &[], MAX_ENTRY_ID as f64 * 2.0)),
        ]
    }

    /// The router as a `push` of `detail` "a" on the stack leaves it, not
    /// stored: entry 2 at the router slot's next id, its own next id 3.
    fn pushed(kept: &Kept) -> Value {
        Value::Record(vec![Value::List(vec![entry(1.0, kept.home, &[]), entry(2.0, kept.detail, &["a"])]), num(3.0)])
    }

    /// A saved record that keeps a router value no stack could be does not
    /// load, in a second slot, a list and a shape's field. One that keeps
    /// what an unstored `push` gives, whose new entry is at the router
    /// slot's next id, loads.
    #[test]
    fn a_router_kept_outside_its_slot_loads_only_as_a_stack() {
        let mut run = Run::new();
        let honest = pushed(&run.kept);
        for (at, value) in placed(&honest).into_iter().enumerate() {
            *run.own(at) = value;
        }
        run.press("hand");
        let saved = run.record.save();
        for (slot, value) in run.kept.slots.iter().zip(placed(&honest)) {
            assert_eq!(saved.slots[slot.0 as usize], value, "slot {slot:?}");
        }
        for (why, bad) in hostile(run.kept.home) {
            for (slot, value) in run.kept.slots.iter().zip(placed(&bad)) {
                let mut edited = saved.clone();
                edited.slots[slot.0 as usize] = value;
                assert!(Record::load(&run.kept.plan, edited).is_err(), "{why}, slot {slot:?}");
            }
        }
    }

    /// A router value a page hands in is let in only as a stack: in the
    /// three places and as an action's argument. The page's own slots are
    /// the client's; edited to a router value no stack could be, they still
    /// fit the router's type, so the page keeps them, and the door refuses
    /// them: the action trips. An unstored `push`, in each place, comes in.
    #[test]
    fn a_router_a_page_hands_in_is_let_in_only_as_a_stack() {
        let home = kept_plan().home;
        for (why, bad) in hostile(home) {
            for (at, value) in placed(&bad).into_iter().enumerate() {
                let mut run = Run::new();
                *run.own(at) = value;
                assert_eq!(run.faults("hand"), Some(Ending::Fault(FaultCode::ActionCheck)), "{why}, own slot {at}");
            }
            let mut run = Run::new();
            *run.own(3) = bad;
            assert_eq!(run.faults("look"), Some(Ending::Fault(FaultCode::ActionCheck)), "{why}, an argument");
        }
        for at in 0..3 {
            let mut run = Run::new();
            let honest = pushed(&run.kept);
            *run.own(at) = placed(&honest)[at].clone();
            run.press("hand");
            assert_eq!(run.record.save().slots[run.kept.slots[at].0 as usize], placed(&honest)[at], "own slot {at}");
        }
        let mut run = Run::new();
        run.press("push");
        run.press("look");
        assert_eq!(run.record.stack().len(), 1, "nothing was stored");
    }
}

/// `open`: the stack replaced by a place's chain, the rows its row is
/// nested under, outermost first, then its own. What it shares with the
/// stack from the bottom keeps its ids and its pages' state; the rest of
/// the stack is popped top first and the rest of the chain presented
/// bottom first, each as its own row says.
mod open {
    use super::*;
    use primer_plan::Does;

    /// The plan: `home` at `/` (push); `list` at `/list/:shelf` (sheet),
    /// nested under `home`; `item` at `/item/:id/:shelf` (push), nested
    /// under `list`, its parameters in another order than `list`'s (its
    /// second fills `list`'s first); and
    /// `other` at `/other` (cover), nested under nothing. Every row shows
    /// `Page`, whose own slot `count` starts at 0 and whose `bump` adds one
    /// to it. Entry 0 pushes `other`; entry 1 opens item 7 on shelf `a`.
    struct Nested {
        plan: Plan,
        nav: SlotId,
        home: StackRouteId,
        list: StackRouteId,
        item: StackRouteId,
        other: StackRouteId,
        handlers: Vec<(&'static str, HandlerId)>,
    }

    fn nested_plan() -> Nested {
        let mut b = Builder::new("app", "nested", 1);
        let number = b.number();
        let nav = b.router("nav");
        let page = b.component("Page");
        let count = b.own_slot(page, "count", number, |e| {
            e.number(0.0);
        });
        let bump = b.component_action(page, "bump", &[], move |e| {
            e.own(count).number(1.0).add().store_own(count);
        });
        let home = b.stack_route("home", "/", &[], page, Presentation::Push);
        let list = b.stack_route("list", "/list/:shelf", &["shelf"], page, Presentation::Sheet);
        let item = b.stack_route("item", "/item/:id/:shelf", &["id", "shelf"], page, Presentation::Push);
        let other = b.stack_route("other", "/other", &[], page, Presentation::Cover);
        b.stack_route_parent(list, home, &[]).stack_route_parent(item, list, &[1]);
        let change = |b: &mut Builder, name: &str, op: RouterOp, route: StackRouteId, params: &'static [&'static str]| {
            b.action(name, &[], &[nav], move |e| {
                e.change_router(nav, op, |e| {
                    for param in params {
                        e.text(param);
                    }
                    e.path(route, params.len() as u16);
                });
            })
        };
        let actions = [
            ("start", change(&mut b, "start", RouterOp::Push, other, &[])),
            ("item_7a", change(&mut b, "item_7a", RouterOp::Open, item, &["7", "a"])),
            ("item_8a", change(&mut b, "item_8a", RouterOp::Open, item, &["8", "a"])),
            ("item_7c", change(&mut b, "item_7c", RouterOp::Open, item, &["7", "c"])),
            ("list_a", change(&mut b, "list_a", RouterOp::Open, list, &["a"])),
            ("open_other", change(&mut b, "open_other", RouterOp::Open, other, &[])),
            ("push_other", change(&mut b, "push_other", RouterOp::Push, other, &[])),
        ];
        let mut handlers: Vec<(&'static str, HandlerId)> =
            actions.iter().map(|(name, action)| (*name, b.handler(page, name, &[], *action, &[]))).collect();
        let object = b.object(page, "bump");
        handlers.push(("bump", b.on(page, object, "tap", &[], Does::Action(bump), &[])));
        b.entry(actions[0].1, &[]);
        b.entry(actions[1].1, &[]);
        Nested {
            plan: Plan::load(b.finish(), &Provides::nothing()).unwrap(),
            nav,
            home,
            list,
            item,
            other,
            handlers,
        }
    }

    struct Run {
        nested: Nested,
        record: Record,
        view: View,
        now: i64,
    }

    impl Run {
        /// A record started by entry `entry`.
        fn started(entry: u32) -> (Run, Vec<Effect>) {
            let nested = nested_plan();
            let record = Record::new(&nested.plan, RecordId(7)).unwrap();
            let mut run = Run { nested, record, view: View::default(), now: 1_000 };
            let effects = run.deliver(EventKind::Start { entry: EntryId(entry), fields: vec![] });
            (run, effects)
        }

        fn deliver(&mut self, kind: EventKind) -> Vec<Effect> {
            let event = Event {
                now: Moment(self.now),
                side: Side::Client,
                plan: self.nested.plan.name(),
                generation: self.record.generation(),
                kind,
            };
            self.now += 1_000;
            let StepResult { record, view, effects } = step(&self.nested.plan, self.record.clone(), self.view.clone(), event);
            assert_eq!(record.ended(), None, "{effects:?}");
            let instances: Vec<Instance> = view.instances.iter().map(|v| v.instance).collect();
            let stack: Vec<Instance> = record.stack().iter().map(|p| p.instance).collect();
            assert_eq!(instances, stack);
            assert_eq!(Record::load(&self.nested.plan, record.save()).as_ref().ok(), Some(&record));
            self.record = record;
            self.view = view;
            effects
        }

        /// A press of `name` on the page of the entry with this id.
        fn press(&mut self, on: u64, name: &str) -> Vec<Effect> {
            let handler = self.nested.handlers.iter().find(|(n, _)| *n == name).unwrap().1;
            self.deliver(EventKind::Scene {
                instance: Instance(on),
                path: vec![],
                heard: Heard::Handler(handler),
                values: vec![],
            })
        }

        /// Each entry's route, id and parameter values, bottom first, read
        /// from the router's slot.
        fn stack(&self) -> Vec<(StackRouteId, u64, Vec<String>)> {
            let Value::Record(fields) = &self.record.save().slots[self.nested.nav.0 as usize] else {
                panic!("the router's slot holds no router");
            };
            let Value::List(entries) = &fields[0] else { panic!("no entries") };
            entries
                .iter()
                .map(|entry| {
                    let Value::Record(parts) = entry else { panic!("not an entry") };
                    let whole = |v: &Value| match v {
                        Value::Number(n) => n.get() as u64,
                        other => panic!("{other:?}"),
                    };
                    let Value::List(params) = &parts[2] else { panic!("no parameters") };
                    let params = params
                        .iter()
                        .map(|p| match p {
                            Value::Text(t) => t.clone(),
                            other => panic!("{other:?}"),
                        })
                        .collect();
                    (StackRouteId(whole(&parts[1]) as u32), whole(&parts[0]), params)
                })
                .collect()
        }

        /// The `count` of the page of the entry with this id.
        fn count(&self, on: u64) -> Value {
            let page = self.view.instances.iter().find(|v| v.instance == Instance(on)).unwrap();
            page.state.as_ref().unwrap().slots[0].clone()
        }
    }

    fn wake() -> Effect {
        Effect::WakeAt { at: None }
    }

    fn texts(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| (*v).to_owned()).collect()
    }

    /// On an empty stack, `open` presents the whole chain bottom first,
    /// each as its row says: `home` pushed, `list` a sheet over it, `item`
    /// pushed over that. Each parent's values are the place's, at the
    /// positions its child's row names: `list`'s shelf is `item`'s second
    /// parameter.
    #[test]
    fn open_on_an_empty_stack_presents_the_chain_and_hands_each_parent_its_values() {
        let (run, effects) = Run::started(1);
        let Nested { home, list, item, .. } = run.nested;
        assert_eq!(kinds(&effects), ["note started", "present", "present", "present", "note shown", "wake_at"]);
        assert_eq!(
            effects[1..4],
            [present(home, 1, Presentation::Push), present(list, 2, Presentation::Sheet), present(item, 3, Presentation::Push)]
        );
        assert_eq!(run.stack(), [(home, 1, texts(&[])), (list, 2, texts(&["a"])), (item, 3, texts(&["7", "a"]))]);
    }

    /// Opening the place already on top over the same chain changes
    /// nothing: no effect but the step's wake, the same ids, the same
    /// state.
    #[test]
    fn opening_the_place_already_on_top_changes_nothing() {
        let (mut run, _) = Run::started(1);
        run.press(3, "bump");
        let before = run.stack();
        assert_eq!(run.press(3, "item_7a"), [wake()]);
        assert_eq!(run.stack(), before);
        assert_eq!(run.count(3), Value::number(1.0).unwrap());
    }

    /// Over a stack that shares the chain's first two places: `home` and
    /// `list` keep their ids and their pages' state, and only the item
    /// changes, popped and presented with a new id. With a page pushed
    /// over it, that page and the old item are popped top first.
    #[test]
    fn open_over_a_shared_prefix_keeps_its_entries_and_their_state() {
        let (mut run, _) = Run::started(1);
        let Nested { home, list, item, other, .. } = run.nested;
        run.press(2, "bump");
        run.press(1, "bump");
        run.press(1, "bump");
        assert_eq!(run.press(3, "item_8a"), [pop(3), present(item, 4, Presentation::Push), wake()]);
        assert_eq!(run.stack(), [(home, 1, texts(&[])), (list, 2, texts(&["a"])), (item, 4, texts(&["8", "a"]))]);
        assert_eq!(run.count(1), Value::number(2.0).unwrap());
        assert_eq!(run.count(2), Value::number(1.0).unwrap());
        assert_eq!(run.count(4), Value::number(0.0).unwrap());

        assert_eq!(run.press(4, "push_other"), [present(other, 5, Presentation::Cover), wake()]);
        // Shelf `c` differs at `list`: from there up, all is new.
        assert_eq!(
            run.press(5, "item_7c"),
            [pop(5), pop(4), pop(2), present(list, 6, Presentation::Sheet), present(item, 7, Presentation::Push), wake()]
        );
        assert_eq!(run.stack(), [(home, 1, texts(&[])), (list, 6, texts(&["c"])), (item, 7, texts(&["7", "c"]))]);
        assert_eq!(run.count(1), Value::number(2.0).unwrap());
        assert_eq!(run.count(6), Value::number(0.0).unwrap());

        // A shorter chain that is the stack's start: what is over it goes.
        let (mut run, _) = Run::started(1);
        assert_eq!(run.press(3, "list_a"), [pop(3), wake()]);
        assert_eq!(run.stack(), [(home, 1, texts(&[])), (list, 2, texts(&["a"]))]);
    }

    /// Over a stack that shares nothing with the chain: every entry is
    /// popped, top first, and the chain presented, bottom first, with new
    /// ids. A row nested under nothing opens alone.
    #[test]
    fn open_over_a_stack_sharing_nothing_replaces_it() {
        let (mut run, effects) = Run::started(0);
        let Nested { home, list, item, other, .. } = run.nested;
        assert_eq!(effects[1], present(other, 1, Presentation::Cover));
        assert_eq!(
            run.press(1, "item_7a"),
            [
                pop(1),
                present(home, 2, Presentation::Push),
                present(list, 3, Presentation::Sheet),
                present(item, 4, Presentation::Push),
                wake()
            ]
        );
        assert_eq!(run.press(4, "open_other"), [pop(4), pop(3), pop(2), present(other, 5, Presentation::Cover), wake()]);
        assert_eq!(run.stack(), [(other, 5, texts(&[]))]);
    }

    /// An action holding `open` presents, so it needs the person's phone,
    /// as one holding `push` does.
    #[test]
    fn an_action_holding_open_presents() {
        let nested = nested_plan();
        let opens = nested.plan.tables().actions.iter().position(|row| nested.plan.tables().string(row.name) == Some("item_7a")).unwrap();
        assert!(nested.plan.presents(ActionId(opens as u32)));
    }

    /// A chain of exactly `MAX_PRESENTED` rows opens whole; one more page
    /// pushed over it in the same store is a 33rd presented: it lands
    /// nothing and ends the record in `action.check`, as a 33rd `push`
    /// does.
    #[test]
    fn a_chain_at_the_limit_opens_and_one_page_past_it_trips() {
        let mut b = Builder::new("app", "deep", 1);
        let nav = b.router("nav");
        let page = b.component("Page");
        let mut above = b.stack_route("level0", "/", &[], page, Presentation::Push);
        for n in 1..MAX_PRESENTED {
            let row = b.stack_route(&format!("level{n}"), &format!("/level/{n}"), &[], page, Presentation::Push);
            b.stack_route_parent(row, above, &[]);
            above = row;
        }
        let deepest = above;
        let opens = b.action("opens", &[], &[nav], move |e| {
            e.change_router(nav, RouterOp::Open, |e| {
                e.path(deepest, 0);
            });
        });
        let past = b.action("past", &[], &[nav], move |e| {
            e.router_value(nav).path(deepest, 0).router_open().path(deepest, 0).router_push().store(nav);
        });
        b.entry(opens, &[]);
        b.entry(past, &[]);
        let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
        let start = |entry: u32| {
            let record = Record::new(&plan, RecordId(7)).unwrap();
            let event = Event {
                now: Moment(1_000),
                side: Side::Client,
                plan: plan.name(),
                generation: record.generation(),
                kind: EventKind::Start { entry: EntryId(entry), fields: vec![] },
            };
            step(&plan, record, View::default(), event)
        };
        let opened = start(0);
        assert_eq!(opened.record.ended(), None);
        assert_eq!(opened.record.stack().len(), MAX_PRESENTED as usize);
        assert_eq!(kinds(&opened.effects).iter().filter(|k| **k == "present").count(), MAX_PRESENTED as usize);
        let tripped = start(1);
        assert_eq!(tripped.record.ended(), Some(Ending::Fault(FaultCode::ActionCheck)));
        assert!(tripped.record.stack().is_empty());
        assert!(!kinds(&tripped.effects).contains(&"present"), "{:?}", tripped.effects);
    }

    /// Each entry's route and parameter values, bottom first, after entry
    /// `entry` of `plan` starts a record, which must not end.
    fn opened(plan: &Plan, nav: SlotId, entry: u32) -> Vec<(StackRouteId, Vec<String>)> {
        let record = Record::new(plan, RecordId(7)).unwrap();
        let event = Event {
            now: Moment(1_000),
            side: Side::Client,
            plan: plan.name(),
            generation: record.generation(),
            kind: EventKind::Start { entry: EntryId(entry), fields: vec![] },
        };
        let StepResult { record, effects, .. } = step(plan, record, View::default(), event);
        assert_eq!(record.ended(), None, "{effects:?}");
        let Value::Record(fields) = &record.save().slots[nav.0 as usize] else {
            panic!("the router's slot holds no router");
        };
        let Value::List(entries) = &fields[0] else { panic!("no entries") };
        entries
            .iter()
            .map(|entry| {
                let Value::Record(parts) = entry else { panic!("not an entry") };
                let Value::Number(route) = &parts[1] else { panic!("no route") };
                let Value::List(params) = &parts[2] else { panic!("no parameters") };
                let params = params
                    .iter()
                    .map(|p| match p {
                        Value::Text(t) => t.clone(),
                        other => panic!("{other:?}"),
                    })
                    .collect();
                (StackRouteId(route.get() as u32), params)
            })
            .collect()
    }

    /// A parent takes its values by the positions its child's row names,
    /// never by the parameters' names. `pair` at `/pair/:a/:b`; `swap` at
    /// `/swap/:b/:a` under it, whose second fills `pair`'s first; `twin`
    /// at `/twin/:a/:a` under it, two parameters of one name, its second
    /// filling `pair`'s first and its first `pair`'s second; and `deep` at
    /// `/deep/:z/:b/:a` under `swap`, its second and third filling
    /// `swap`'s, so `pair`'s come through `swap`'s.
    #[test]
    fn a_parent_takes_its_values_by_position_not_by_name() {
        let mut b = Builder::new("app", "positions", 1);
        let nav = b.router("nav");
        let page = b.component("Page");
        let pair = b.stack_route("pair", "/pair/:a/:b", &["a", "b"], page, Presentation::Push);
        let swap = b.stack_route("swap", "/swap/:b/:a", &["b", "a"], page, Presentation::Push);
        let twin = b.stack_route("twin", "/twin/:a/:a", &["a", "a"], page, Presentation::Sheet);
        let deep = b.stack_route("deep", "/deep/:z/:b/:a", &["z", "b", "a"], page, Presentation::Push);
        b.stack_route_parent(swap, pair, &[1, 0]).stack_route_parent(twin, pair, &[1, 0]).stack_route_parent(deep, swap, &[1, 2]);
        let opens = |b: &mut Builder, name: &str, route: StackRouteId, values: &'static [&'static str]| {
            let action = b.action(name, &[], &[nav], move |e| {
                e.change_router(nav, RouterOp::Open, |e| {
                    for value in values {
                        e.text(value);
                    }
                    e.path(route, values.len() as u16);
                });
            });
            b.entry(action, &[]);
        };
        opens(&mut b, "swap", swap, &["x", "y"]);
        opens(&mut b, "twin", twin, &["p", "q"]);
        opens(&mut b, "deep", deep, &["1", "2", "3"]);
        let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
        assert_eq!(opened(&plan, nav, 0), [(pair, texts(&["y", "x"])), (swap, texts(&["x", "y"]))]);
        assert_eq!(opened(&plan, nav, 1), [(pair, texts(&["q", "p"])), (twin, texts(&["p", "q"]))]);
        assert_eq!(
            opened(&plan, nav, 2),
            [(pair, texts(&["3", "2"])), (swap, texts(&["2", "3"])), (deep, texts(&["1", "2", "3"]))]
        );
    }

    /// A full chain, `MAX_PRESENTED` rows each with `MAX_ROUTE_PARAMS`
    /// parameters whose names are as long as a string may be and the same
    /// but for their last byte, loads, and opening its deepest row puts the
    /// whole chain up within the step's budgets, each page holding the
    /// place's values.
    #[test]
    fn a_full_chain_of_the_longest_names_loads_and_opens_within_the_budgets() {
        use primer_plan::Measure;
        use primer_plan::limits::MAX_ROUTE_PARAMS;
        let mut longest = 1;
        while Measure::text(longest + 1).admitted() {
            longest += 1;
        }
        let names: Vec<String> = (0..MAX_ROUTE_PARAMS).map(|i| format!("{}{i}", "p".repeat(longest - 1))).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let fills: Vec<u8> = (0..MAX_ROUTE_PARAMS).map(|i| i as u8).collect();
        let values: Vec<String> = (0..MAX_ROUTE_PARAMS).map(|i| format!("v{i}")).collect();
        let mut b = Builder::new("app", "longest", 1);
        let nav = b.router("nav");
        let page = b.component("Page");
        let mut rows = vec![b.stack_route("level0", "/", &names, page, Presentation::Push)];
        for n in 1..MAX_PRESENTED {
            let row = b.stack_route(&format!("level{n}"), &format!("/level/{n}"), &names, page, Presentation::Push);
            b.stack_route_parent(row, rows[rows.len() - 1], &fills);
            rows.push(row);
        }
        let deepest = rows[rows.len() - 1];
        let held = values.clone();
        let opens = b.action("opens", &[], &[nav], move |e| {
            e.change_router(nav, RouterOp::Open, |e| {
                for value in &held {
                    e.text(value);
                }
                e.path(deepest, MAX_ROUTE_PARAMS as u16);
            });
        });
        b.entry(opens, &[]);
        let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
        let stack = opened(&plan, nav, 0);
        assert_eq!(stack, rows.iter().map(|row| (*row, values.clone())).collect::<Vec<_>>());
    }

    #[test]
    fn presentation_end_flips_e_presented_reactively_with_and_without_action_and_respects_lifecycle() {
        use nux_machine::{
            Counts, Effect, Event, EventKind, Held, Known, Moment, Record, RecordId, Side, Trigger, View, begin, step,
        };
        use primer_plan::{Builder, EntryId, Plan, Presentation, Provides, RouterOp, Value};

        // Two routes:
        // - `bare`: has NO `presentationend=` action, passes `presented=e.presented` and
        //   `ready=(e.presented and flag)` to `Screen` (whose binding writes `presented`).
        // - `hooked`: has `presentationend=on_hooked` which copies `top(nav)?.presented` into
        //   slot `saw_true_in_action` and bumps `hook_count`.
        let mut b = Builder::new("app", "e_presented_lifecycle", 1);
        let nav = b.router("nav");
        let bool_ty = b.boolean();
        let num_ty = b.number();
        let flag = b.slot("flag", bool_ty, |e| {
            e.boolean(true);
        });
        let saw_true = b.slot("saw_true", bool_ty, |e| {
            e.boolean(false);
        });
        let hook_count = b.slot("hook_count", num_ty, |e| {
            e.number(0.0);
        });
        let top_presented = b.derive("top_presented", bool_ty, |e| {
            let missing = e.label();
            let done = e.label();
            e.slot(nav)
                .router_top()
                .jump_if_none(missing)
                .entry_presented()
                .jump(done)
                .place(missing)
                .boolean(false)
                .place(done);
        });

        let screen = b.component("Screen");
        let p_pres = b.value_prop(screen, "presented", bool_ty);
        let p_ready = b.value_prop(screen, "ready", bool_ty);
        let obj = b.object(screen, "label");
        b.bind(screen, obj, "presented_out", |e| {
            e.prop(p_pres);
        });
        b.bind(screen, obj, "ready_out", |e| {
            e.prop(p_ready);
        });

        let bare = b.stack_route("bare", "/", &[], screen, Presentation::Cover);
        b.stack_fill_value(bare, p_pres, |e| {
            e.param(0).entry_presented();
        });
        b.stack_fill_value(bare, p_ready, |e| {
            let is_false = e.label();
            let done = e.label();
            e.param(0)
                .entry_presented()
                .jump_if_false(is_false)
                .slot(flag)
                .jump(done)
                .place(is_false)
                .boolean(false)
                .place(done);
        });

        let hooked = b.stack_route("hooked", "/hooked", &[], screen, Presentation::Push);
        b.stack_fill_value(hooked, p_pres, |e| {
            e.param(0).entry_presented();
        });
        b.stack_fill_value(hooked, p_ready, |e| {
            e.derive(top_presented);
        });

        let on_hooked = b.action("on_hooked", &[], &[saw_true, hook_count], |e| {
            e.derive(top_presented).store(saw_true);
            e.slot(hook_count).number(1.0).add().store(hook_count);
        });
        b.stack_route_presentationend(hooked, on_hooked);

        let open_bare = b.action("open_bare", &[], &[nav], |e| {
            e.change_router(nav, RouterOp::Push, |e| {
                e.path(bare, 0);
            });
        });
        let push_hooked = b.action("push_hooked", &[], &[nav], |e| {
            e.change_router(nav, RouterOp::Push, |e| {
                e.path(hooked, 0);
            });
        });
        let pop_top = b.action("pop_top", &[], &[nav], |e| {
            e.change_router(nav, RouterOp::Back, |_| {});
        });
        let replace_bare = b.action("replace_bare", &[], &[nav], |e| {
            e.change_router(nav, RouterOp::Replace, |e| {
                e.path(bare, 0);
            });
        });
        let h_push = b.handler(screen, "push", &[], push_hooked, &[]);
        let h_pop = b.handler(screen, "pop", &[], pop_top, &[]);
        let h_replace = b.handler(screen, "replace", &[], replace_bare, &[]);
        let e0 = b.entry(open_bare, &[]);
        b.entry_on_event(e0, primer_plan::Place::Client, "opened");

        let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
        let mut known = Known::start(plan.tables()).unwrap();
        for fact in [nux_machine::KnownFact::Here, nux_machine::KnownFact::Clear] {
            known.learn(nux_machine::KnownItem::Fact {
                fact,
                value: Value::Bool(true),
                changed: Moment(0),
                became_true: Some(Moment(0)),
            });
        }
        let begun = begin(
            &plan,
            &Counts::new(&plan),
            &known,
            &Held::default(),
            EntryId(0),
            &Trigger::Event { name: "opened".to_owned(), fields: vec![] },
            Side::Client,
            Moment(0),
            RecordId(1),
            None,
        )
        .unwrap();
        let res = step(&plan, begun.record, View::default(), begun.event);
        let mut record = res.record;
        let mut view = res.view;
        let bare_inst_1 = record.stack()[0].instance;

        // 1. Frame 0: `e.presented == false`, derive `top_presented == false`, component props `[false, false]`.
        assert!(!record.is_presentation_settled(bare_inst_1));
        assert_eq!(record.derive(top_presented), Some(&Value::Bool(false)));
        assert_eq!(&view.of(bare_inst_1).unwrap().state.as_ref().unwrap().props[..2], &[Value::Bool(false), Value::Bool(false)]);

        // 2. Delivering `PresentationEnd` on `bare` (which has NO `presentationend=` action!)
        //    atomically flips `e.presented` to `true`, recomputes `top_presented`, and emits
        //    `Effect::Scene` writes updating the live component's props to `[true, true]`.
        let ev = Event {
            now: Moment(10),
            side: Side::Client,
            plan: plan.name(),
            generation: record.generation(),
            kind: EventKind::PresentationEnd { instance: bare_inst_1 },
        };
        let res = step(&plan, record, view, ev);
        record = res.record;
        view = res.view;
        assert!(record.is_presentation_settled(bare_inst_1));
        assert_eq!(record.derive(top_presented), Some(&Value::Bool(true)));
        assert_eq!(&view.of(bare_inst_1).unwrap().state.as_ref().unwrap().props[..2], &[Value::Bool(true), Value::Bool(true)]);
        assert!(
            res.effects.iter().any(|e| matches!(e, Effect::Scene { instance, writes } if *instance == bare_inst_1 && !writes.is_empty())),
            "settling a route without presentationend= must still emit reactive scene writes for e.presented"
        );

        // 3. Duplicate `PresentationEnd` is an idempotent no-op (zero scene writes).
        let dup = Event {
            now: Moment(11),
            side: Side::Client,
            plan: plan.name(),
            generation: record.generation(),
            kind: EventKind::PresentationEnd { instance: bare_inst_1 },
        };
        let res = step(&plan, record, view, dup);
        record = res.record;
        view = res.view;
        assert!(res.effects.is_empty(), "duplicate PresentationEnd must be a pure no-op");

        // 4. Push `hooked` above `bare`: `bare` stays settled (`true`), `hooked` starts unsettled (`false`).
        let push_ev = Event {
            now: Moment(20),
            side: Side::Client,
            plan: plan.name(),
            generation: record.generation(),
            kind: EventKind::Scene { instance: bare_inst_1, path: vec![], heard: nux_machine::Heard::Handler(h_push), values: vec![] },
        };
        let res = step(&plan, record, view, push_ev);
        record = res.record;
        view = res.view;
        let hooked_inst = record.stack()[1].instance;
        assert!(record.is_presentation_settled(bare_inst_1));
        assert!(!record.is_presentation_settled(hooked_inst));
        assert_eq!(record.derive(top_presented), Some(&Value::Bool(false)));
        assert_eq!(&view.of(hooked_inst).unwrap().state.as_ref().unwrap().props[..2], &[Value::Bool(false), Value::Bool(false)]);

        // 5. Settle `hooked`: `e.presented` flips BEFORE `on_hooked` runs, so `on_hooked` reads `top_presented == true`.
        let settle_hooked = Event {
            now: Moment(30),
            side: Side::Client,
            plan: plan.name(),
            generation: record.generation(),
            kind: EventKind::PresentationEnd { instance: hooked_inst },
        };
        let res = step(&plan, record, view, settle_hooked);
        record = res.record;
        view = res.view;
        assert!(record.is_presentation_settled(hooked_inst));
        assert_eq!(record.slot(saw_true), Some(&Value::Bool(true)));
        assert_eq!(record.slot(hook_count), Some(&Value::Number(primer_plan::Number::saturate(1.0))));
        assert_eq!(&view.of(hooked_inst).unwrap().state.as_ref().unwrap().props[..2], &[Value::Bool(true), Value::Bool(true)]);

        // 6. Pop `hooked`: `bare_inst_1` stays settled (`true`) and `hooked_inst` is pruned.
        let pop_ev = Event {
            now: Moment(40),
            side: Side::Client,
            plan: plan.name(),
            generation: record.generation(),
            kind: EventKind::Scene { instance: hooked_inst, path: vec![], heard: nux_machine::Heard::Handler(h_pop), values: vec![] },
        };
        let res = step(&plan, record, view, pop_ev);
        record = res.record;
        view = res.view;
        assert!(record.is_presentation_settled(bare_inst_1));
        assert!(!record.is_presentation_settled(hooked_inst));
        assert_eq!(record.derive(top_presented), Some(&Value::Bool(true)));
        assert_eq!(&view.of(bare_inst_1).unwrap().state.as_ref().unwrap().props[..2], &[Value::Bool(true), Value::Bool(true)]);

        // 7. `replace` creates a new `Instance` starting at `e.presented == false`.
        let replace_ev = Event {
            now: Moment(50),
            side: Side::Client,
            plan: plan.name(),
            generation: record.generation(),
            kind: EventKind::Scene { instance: bare_inst_1, path: vec![], heard: nux_machine::Heard::Handler(h_replace), values: vec![] },
        };
        let res = step(&plan, record, view, replace_ev);
        record = res.record;
        view = res.view;
        let bare_inst_2 = record.stack()[0].instance;
        assert_ne!(bare_inst_2, bare_inst_1);
        assert!(!record.is_presentation_settled(bare_inst_1));
        assert!(!record.is_presentation_settled(bare_inst_2));
        assert_eq!(record.derive(top_presented), Some(&Value::Bool(false)));
        assert_eq!(&view.of(bare_inst_2).unwrap().state.as_ref().unwrap().props[..2], &[Value::Bool(false), Value::Bool(false)]);

        // 8. Save + `Record::load` (process kill + restore) resets ephemeral `settled_presentations` to empty,
        //    and `restore_settled_presentations(&plan, &[])` recomputes derives immediately when clearing marks.
        let settle_2 = Event {
            now: Moment(60),
            side: Side::Client,
            plan: plan.name(),
            generation: record.generation(),
            kind: EventKind::PresentationEnd { instance: bare_inst_2 },
        };
        let res = step(&plan, record, view, settle_2);
        record = res.record;
        assert!(record.is_presentation_settled(bare_inst_2));
        assert_eq!(record.derive(top_presented), Some(&Value::Bool(true)));
        let mut cleared = record.clone();
        cleared.restore_settled_presentations(&plan, &[]).unwrap();
        assert!(!cleared.is_presentation_settled(bare_inst_2));
        assert_eq!(
            cleared.derive(top_presented),
            Some(&Value::Bool(false)),
            "clearing settled_presentations via restore_settled_presentations must recompute derives"
        );
        let restored = Record::load(&plan, record.save()).unwrap();
        assert!(!restored.is_presentation_settled(bare_inst_2));
        assert_eq!(restored.derive(top_presented), Some(&Value::Bool(false)));
    }

    /// When a settled `Entry` is kept in another root slot and then popped from
    /// the router stack, removing its settlement mark MUST immediately recompute
    /// dependent derives and invalidate `Read::EntryPresented` bindings in that
    /// same step.
    #[test]
    fn popping_a_kept_settled_entry_invalidates_presented_derives_and_props() {
        use nux_machine::{
            Counts, Effect, Event, EventKind, Held, Known, Moment, RecordId, Side, Trigger, View, begin, step,
        };
        use primer_plan::{Builder, EntryId, Plan, Presentation, Provides, RouterOp, Value};

        let mut b = Builder::new("app", "kept_entry_invalidation", 1);
        let nav = b.router("nav");
        let (_, entry_ty) = b.router_types();
        let opt_entry = b.optional(entry_ty);
        let bool_ty = b.boolean();
        let kept = b.slot("kept", opt_entry, |e| {
            e.none();
        });
        let kept_presented = b.derive("kept_presented", bool_ty, |e| {
            let missing = e.label();
            let done = e.label();
            e.slot(kept)
                .jump_if_none(missing)
                .entry_presented()
                .jump(done)
                .place(missing)
                .boolean(false)
                .place(done);
        });

        let screen = b.component("Screen");
        let p_kept = b.value_prop(screen, "kept_presented", bool_ty);
        let obj = b.object(screen, "label");
        b.bind(screen, obj, "out", |e| {
            e.prop(p_kept);
        });

        let home = b.stack_route("home", "/", &[], screen, Presentation::Cover);
        b.stack_fill_value(home, p_kept, |e| {
            e.derive(kept_presented);
        });
        let child = b.stack_route("child", "/child", &[], screen, Presentation::Push);
        b.stack_fill_value(child, p_kept, |e| {
            e.derive(kept_presented);
        });

        let start = b.action("start", &[], &[nav], |e| {
            e.router_value(nav)
                .path(home, 0)
                .router_push()
                .path(child, 0)
                .router_push()
                .store(nav);
        });
        let keep_top = b.action("keep_top", &[], &[kept], |e| {
            e.slot(nav).router_top().store(kept);
        });
        let pop_child = b.action("pop_child", &[], &[nav], |e| {
            e.change_router(nav, RouterOp::Back, |_| {});
        });
        let h_keep = b.handler(screen, "keep", &[], keep_top, &[]);
        let h_pop = b.handler(screen, "pop", &[], pop_child, &[]);
        let e0 = b.entry(start, &[]);
        b.entry_on_event(e0, primer_plan::Place::Client, "opened");

        let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
        let mut known = Known::start(plan.tables()).unwrap();
        for fact in [nux_machine::KnownFact::Here, nux_machine::KnownFact::Clear] {
            known.learn(nux_machine::KnownItem::Fact {
                fact,
                value: Value::Bool(true),
                changed: Moment(0),
                became_true: Some(Moment(0)),
            });
        }
        let begun = begin(
            &plan,
            &Counts::new(&plan),
            &known,
            &Held::default(),
            EntryId(0),
            &Trigger::Event { name: "opened".to_owned(), fields: vec![] },
            Side::Client,
            Moment(0),
            RecordId(1),
            None,
        )
        .unwrap();
        let res = step(&plan, begun.record, View::default(), begun.event);
        let mut record = res.record;
        let mut view = res.view;
        let home_inst = record.stack()[0].instance;
        let child_inst = record.stack()[1].instance;
        // Keep `child` in root slot `kept` before settling it.
        let keep_ev = Event {
            now: Moment(5),
            side: Side::Client,
            plan: plan.name(),
            generation: record.generation(),
            kind: EventKind::Scene { instance: child_inst, path: vec![], heard: nux_machine::Heard::Handler(h_keep), values: vec![] },
        };
        let res = step(&plan, record, view, keep_ev);
        record = res.record;
        view = res.view;
        assert_eq!(record.derive(kept_presented), Some(&Value::Bool(false)));

        // Settle `child` (which is also stored in `kept`).
        let settle_child = Event {
            now: Moment(10),
            side: Side::Client,
            plan: plan.name(),
            generation: record.generation(),
            kind: EventKind::PresentationEnd { instance: child_inst },
        };
        let res = step(&plan, record, view, settle_child);
        record = res.record;
        view = res.view;
        assert_eq!(record.derive(kept_presented), Some(&Value::Bool(true)));
        assert_eq!(&view.of(home_inst).unwrap().state.as_ref().unwrap().props[..1], &[Value::Bool(true)]);

        // Pop `child` from `nav` while `kept` still holds the popped `Entry`:
        // `kept_presented` derive AND `home`'s bound prop MUST flip back to `false` in the same step!
        let pop_ev = Event {
            now: Moment(20),
            side: Side::Client,
            plan: plan.name(),
            generation: record.generation(),
            kind: EventKind::Scene { instance: child_inst, path: vec![], heard: nux_machine::Heard::Handler(h_pop), values: vec![] },
        };
        let res = step(&plan, record, view, pop_ev);
        record = res.record;
        view = res.view;
        assert_eq!(record.derive(kept_presented), Some(&Value::Bool(false)));
        assert_eq!(&view.of(home_inst).unwrap().state.as_ref().unwrap().props[..1], &[Value::Bool(false)]);
        assert!(
            res.effects.iter().any(|e| matches!(e, Effect::Scene { instance, writes } if *instance == home_inst && !writes.is_empty())),
            "home must receive reactive scene writes when kept_presented flips true -> false"
        );
    }
}
