//! An opened link's address: the matcher's rules over a router's table,
//! the query an entry keeps and `query` reads, what is taken, and the
//! `navigate` input's step.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use nux_machine::{
    Effect, Event, EventKind, Heard, Moment, Record, RecordId, Side, StepResult, View, matched, navigate, settle, step,
    takes,
};
use primer_plan::{
    Builder, EntryId, Frequency, HandlerId, Plan, Presentation, Provides, RouterOp, SlotId, StackRouteId,
    Value,
};

/// How the plan's root hears `navigate`, if it does.
#[derive(Clone, Copy, PartialEq)]
enum Hears {
    /// No `on navigate` line.
    Nothing,
    /// `on navigate` running `nav = go(nav, to)`.
    Go,
    /// `on navigate` running `nav = open(nav, to)`.
    Open,
    /// `on navigate` with `once` beneath it, running `go`.
    GoOnce,
}

/// The scenario's plan: a router `nav` with `home` at `/` and `plans` at
/// `/plans`, then `detail` at `/detail/:id`, `special` at `/detail/new`
/// (after `detail`, so `detail` wins), `file` at `/files/:dir/:name`, and,
/// with `notfound`, a `notfound` row at `/notfound`. `Plans` shows
/// `query(e, "code")` as its one prop. The start pushes `home`; `Home`
/// has a handler that pushes `path("plans")` and one that exits.
struct Nav {
    plan: Plan,
    nav: SlotId,
    home: StackRouteId,
    plans: StackRouteId,
    detail: StackRouteId,
    file: StackRouteId,
    notfound: Option<StackRouteId>,
    to_plans: HandlerId,
    leave: HandlerId,
    hears: Option<EntryId>,
}

fn nav_plan(hears: Hears, notfound: bool) -> Nav {
    let mut b = Builder::new("app", "nav", 1);
    let text = b.text();
    let nav = b.router("nav");
    let home_view = b.component("Home");
    let plans_view = b.component("Plans");
    let page = b.component("Page");
    let code = b.value_prop(plans_view, "code", text);
    let home = b.stack_route("home", "/", &[], home_view, Presentation::Push);
    let plans = b.stack_route("plans", "/plans", &[], plans_view, Presentation::Sheet);
    let detail = b.stack_route("detail", "/detail/:id", &["id"], page, Presentation::Push);
    b.stack_route("special", "/detail/new", &[], page, Presentation::Push);
    let file = b.stack_route("file", "/files/:dir/:name", &["dir", "name"], page, Presentation::Push);
    let notfound = notfound.then(|| b.stack_route("notfound", "/notfound", &[], page, Presentation::Push));
    b.stack_fill_value(plans, code, |e| {
        e.param(0).router_query("code");
    });
    let start = b.action("start", &[], &[nav], move |e| {
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(home, 0);
        });
    });
    let push_plans = b.action("push_plans", &[], &[nav], move |e| {
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(plans, 0);
        });
    });
    let to_plans = b.handler(home_view, "to_plans", &[], push_plans, &[]);
    let exit = b.action("leave", &[], &[], |e| {
        e.exit();
    });
    let leave = b.handler(home_view, "leave", &[], exit, &[]);
    b.entry(start, &[]);
    let hears = match hears {
        Hears::Nothing => None,
        Hears::Go | Hears::Open | Hears::GoOnce => {
            let location = b.location_type();
            let op = if hears == Hears::Open { RouterOp::Open } else { RouterOp::Go };
            let follow = b.action("follow", &[("to", location)], &[nav], move |e| {
                e.change_router(nav, op, |e| {
                    e.param(0);
                });
            });
            let entry = b.entry(follow, &[]);
            b.entry_on_event(entry, primer_plan::Place::Client, "navigate");
            if hears == Hears::GoOnce {
                b.entry_frequency(entry, Frequency::Once);
            }
            b.router_navigate(entry);
            Some(entry)
        }
    };
    if let Some(row) = notfound {
        b.router_notfound(row);
    }
    Nav {
        plan: Plan::load(b.finish(), &Provides::nothing()).unwrap(),
        nav,
        home,
        plans,
        detail,
        file,
        notfound,
        to_plans,
        leave,
        hears,
    }
}

fn num(n: f64) -> Value {
    Value::number(n).unwrap()
}

fn location(route: StackRouteId, params: &[&str], query: &str) -> Value {
    Value::Record(vec![
        num(f64::from(route.0)),
        Value::List(params.iter().map(|p| Value::text(*p)).collect()),
        Value::text(query),
    ])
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

    fn deliver(&mut self, kind: EventKind) -> Vec<Effect> {
        let event = Event {
            now: Moment(self.now),
            side: Side::Client,
            plan: self.nav.plan.name(),
            generation: self.record.generation(),
            kind,
        };
        self.now += 1_000;
        let StepResult { record, view, effects } = step(&self.nav.plan, self.record.clone(), self.view.clone(), event);
        assert_eq!(Record::load(&self.nav.plan, record.save()).as_ref().ok(), Some(&record));
        self.record = record;
        self.view = view;
        effects
    }

    /// Started by the entry that pushes `home`.
    fn started(nav: Nav) -> Run {
        let mut run = Run::new(nav);
        run.deliver(EventKind::Start {
            entry: EntryId(0),
            fields: vec![],
        });
        run
    }

    /// `address` opened now: whether it was taken, and the step's effects.
    fn navigate(&mut self, address: &str) -> (bool, Vec<Effect>) {
        let (result, taken) = navigate(&self.nav.plan, self.record.clone(), self.view.clone(), Moment(self.now), address);
        self.now += 1_000;
        assert_eq!(Record::load(&self.nav.plan, result.record.save()).as_ref().ok(), Some(&result.record));
        self.record = result.record;
        self.view = result.view;
        (taken, result.effects)
    }

    /// The stack, bottom first: each entry's route and id.
    fn stack(&self) -> Vec<(StackRouteId, u64)> {
        self.record
            .stack()
            .iter()
            .map(|on| match on.shown {
                nux_machine::Shown::Entry(route) => (route, on.instance.0),
                nux_machine::Shown::Route(_) => panic!("a route in a plan with a router"),
            })
            .collect()
    }

    /// The top page's first prop, as its view worked it out.
    fn top_prop(&self) -> Value {
        let top = self.view.instances.last().unwrap();
        top.state.as_ref().unwrap().props[0].clone()
    }

    /// The top entry in the router's value.
    fn top_entry(&self) -> Value {
        match &self.record.save().slots[self.nav.nav.0 as usize] {
            Value::Record(fields) => match &fields[0] {
                Value::List(entries) => entries.last().unwrap().clone(),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
    }

    fn press(&mut self, handler: HandlerId) {
        let instance = self.record.stack().last().unwrap().instance;
        self.deliver(EventKind::Scene {
            instance,
            path: vec![],
            heard: Heard::Handler(handler),
            values: vec![],
        });
    }

    /// The address taken changes nothing: the same record, view and no
    /// effects.
    fn unchanged(&mut self, address: &str, taken: bool) {
        let (record, view) = (self.record.clone(), self.view.clone());
        let (was, effects) = self.navigate(address);
        assert_eq!(was, taken, "{address}");
        assert!(effects.is_empty(), "{effects:?}");
        assert_eq!(self.record, record);
        assert_eq!(self.view, view);
    }
}

// The matcher.

#[test]
fn a_path_is_matched_segment_by_segment() {
    let nav = nav_plan(Hears::Go, false);
    let t = nav.plan.tables();
    assert_eq!(matched(t, "/"), Some(location(nav.home, &[], "")));
    assert_eq!(matched(t, ""), Some(location(nav.home, &[], "")));
    assert_eq!(matched(t, "/plans"), Some(location(nav.plans, &[], "")));
    assert_eq!(matched(t, "/files/a/b"), Some(location(nav.file, &["a", "b"], "")));
    assert_eq!(matched(t, "/plans/more"), None);
    assert_eq!(matched(t, "/files/a"), None);
    assert_eq!(matched(t, "/PLANS"), None);
}

#[test]
fn a_parameter_takes_one_segment_and_is_decoded() {
    let nav = nav_plan(Hears::Go, false);
    let t = nav.plan.tables();
    assert_eq!(matched(t, "/detail/7"), Some(location(nav.detail, &["7"], "")));
    assert_eq!(matched(t, "/detail/a%20b%2Fc"), Some(location(nav.detail, &["a b/c"], "")));
    assert_eq!(matched(t, "/detail/caf%C3%A9"), Some(location(nav.detail, &["café"], "")));
    assert_eq!(matched(t, "/detail/a+b"), Some(location(nav.detail, &["a+b"], "")));
    assert_eq!(matched(t, "/detail/a/b"), None);
    assert_eq!(matched(t, "/detail//"), None);
    assert_eq!(matched(t, "/files//b"), None);
}

#[test]
fn a_fixed_segment_is_compared_decoded() {
    let nav = nav_plan(Hears::Go, false);
    let t = nav.plan.tables();
    assert_eq!(matched(t, "/pl%61ns"), Some(location(nav.plans, &[], "")));
    assert_eq!(matched(t, "/%70lans"), Some(location(nav.plans, &[], "")));
}

#[test]
fn a_trailing_slash_is_ignored() {
    let nav = nav_plan(Hears::Go, false);
    let t = nav.plan.tables();
    assert_eq!(matched(t, "/plans/"), Some(location(nav.plans, &[], "")));
    assert_eq!(matched(t, "/detail/7/"), Some(location(nav.detail, &["7"], "")));
    assert_eq!(matched(t, "/plans//"), None);
}

#[test]
fn the_query_and_the_fragment_are_ignored_for_the_match_and_the_query_is_kept() {
    let nav = nav_plan(Hears::Go, false);
    let t = nav.plan.tables();
    assert_eq!(matched(t, "/plans?code=FRIEND"), Some(location(nav.plans, &[], "code=FRIEND")));
    assert_eq!(matched(t, "/plans?code=x+y%21#top"), Some(location(nav.plans, &[], "code=x+y%21")));
    assert_eq!(matched(t, "/plans#top?code=x"), Some(location(nav.plans, &[], "")));
    assert_eq!(matched(t, "/plans/?a=1"), Some(location(nav.plans, &[], "a=1")));
    assert_eq!(matched(t, "/?a=%zz"), Some(location(nav.home, &[], "a=%zz")));
}

#[test]
fn the_first_row_that_matches_wins() {
    let nav = nav_plan(Hears::Go, false);
    let t = nav.plan.tables();
    // `special` at `/detail/new` comes after `detail` at `/detail/:id`.
    assert_eq!(matched(t, "/detail/new"), Some(location(nav.detail, &["new"], "")));
}

#[test]
fn no_match_gives_the_notfound_row_with_the_query() {
    let nav = nav_plan(Hears::Go, true);
    let t = nav.plan.tables();
    let notfound = nav.notfound.unwrap();
    assert_eq!(matched(t, "/nowhere?x=1#f"), Some(location(notfound, &[], "x=1")));
    assert_eq!(matched(t, "/detail/a/b"), Some(location(notfound, &[], "")));
    assert_eq!(matched(t, "/notfound"), Some(location(notfound, &[], "")));
    assert_eq!(matched(t, "/plans"), Some(location(nav.plans, &[], "")));
}

#[test]
fn no_match_and_no_notfound_row_is_none() {
    let nav = nav_plan(Hears::Go, false);
    let t = nav.plan.tables();
    assert_eq!(matched(t, "/nowhere"), None);
    assert!(!takes(t, "/nowhere"));
}

#[test]
fn an_address_longer_than_a_text_value_is_none() {
    let nav = nav_plan(Hears::Go, true);
    let t = nav.plan.tables();
    // A text value is at most 65535 bytes.
    let longest = format!("/plans?{}", "a".repeat(65_535 - 7));
    assert_eq!(longest.len(), 65_535);
    assert_eq!(matched(t, &longest), Some(location(nav.plans, &[], &longest[7..])));
    let over = format!("{longest}a");
    assert_eq!(matched(t, &over), None);
    assert!(!takes(t, &over));
}

#[test]
fn a_segment_that_does_not_decode_to_text_is_none() {
    // Even with a `notfound` row: the address is not one the table can
    // read.
    let nav = nav_plan(Hears::Go, true);
    let t = nav.plan.tables();
    assert_eq!(matched(t, "/detail/%FF"), None);
    assert_eq!(matched(t, "/detail/%zz"), None);
    assert_eq!(matched(t, "/detail/100%"), None);
    assert_eq!(matched(t, "/nowhere/%C3"), None);
    assert!(!takes(t, "/detail/%FF"));
}

#[test]
fn an_address_is_taken_only_when_the_root_hears_navigate() {
    let nav = nav_plan(Hears::Nothing, true);
    let t = nav.plan.tables();
    assert!(matched(t, "/plans").is_some());
    assert!(!takes(t, "/plans"));
    let nav = nav_plan(Hears::Go, true);
    assert!(takes(nav.plan.tables(), "/plans"));
    assert!(takes(nav.plan.tables(), "/nowhere"));
}

// The scenario.

#[test]
fn an_opened_link_reaches_the_plans_page_with_its_code() {
    let mut run = Run::started(nav_plan(Hears::Go, false));
    assert_eq!(run.stack(), [(run.nav.home, 1)]);
    let (taken, _) = run.navigate("/plans?code=FRIEND");
    assert!(taken);
    assert_eq!(run.stack(), [(run.nav.home, 1), (run.nav.plans, 2)]);
    assert_eq!(
        run.top_entry(),
        Value::Record(vec![num(2.0), num(f64::from(run.nav.plans.0)), Value::List(vec![]), Value::text("code=FRIEND")])
    );
    assert_eq!(run.top_prop(), Value::text("FRIEND"));
}

#[test]
fn the_same_page_pushed_by_path_has_an_empty_query() {
    let mut run = Run::started(nav_plan(Hears::Go, false));
    run.press(run.nav.to_plans);
    assert_eq!(run.stack(), [(run.nav.home, 1), (run.nav.plans, 2)]);
    assert_eq!(
        run.top_entry(),
        Value::Record(vec![num(2.0), num(f64::from(run.nav.plans.0)), Value::List(vec![]), Value::text("")])
    );
    assert_eq!(run.top_prop(), Value::text(""));
}

#[test]
fn query_gives_the_first_value_of_its_name_decoded() {
    let mut run = Run::started(nav_plan(Hears::Go, false));
    let (taken, _) = run.navigate("/plans?a=1&code=x+y%21&code=z");
    assert!(taken);
    assert_eq!(run.top_prop(), Value::text("x y!"));
    let mut run = Run::started(nav_plan(Hears::Go, false));
    run.navigate("/plans?a=1");
    assert_eq!(run.top_prop(), Value::text(""));
    let mut run = Run::started(nav_plan(Hears::Go, false));
    run.navigate("/plans?code=%FFok");
    assert_eq!(run.top_prop(), Value::text("\u{FFFD}ok"));
}

// Taken or not.

#[test]
fn with_no_on_navigate_nothing_is_taken_and_nothing_changes() {
    let mut run = Run::started(nav_plan(Hears::Nothing, true));
    run.unchanged("/plans", false);
    run.unchanged("/nowhere", false);
}

#[test]
fn a_match_is_taken() {
    let mut run = Run::started(nav_plan(Hears::Go, false));
    let (taken, effects) = run.navigate("/detail/7");
    assert!(taken);
    assert!(effects.iter().any(|effect| matches!(effect, Effect::Present { .. })), "{effects:?}");
    assert_eq!(run.stack(), [(run.nav.home, 1), (run.nav.detail, 2)]);
}

#[test]
fn no_match_with_a_notfound_row_is_taken_and_shows_it() {
    let mut run = Run::started(nav_plan(Hears::Go, true));
    let (taken, _) = run.navigate("/nowhere");
    assert!(taken);
    assert_eq!(run.stack(), [(run.nav.home, 1), (run.nav.notfound.unwrap(), 2)]);
}

#[test]
fn no_match_without_a_notfound_row_is_not_taken_and_nothing_changes() {
    let mut run = Run::started(nav_plan(Hears::Go, false));
    run.unchanged("/nowhere", false);
}

/// The `on navigate` line, `once`, started this record: it has been spent
/// here, so the address is taken and nothing changes.
#[test]
fn a_spent_once_is_taken_and_nothing_changes() {
    let nav = nav_plan(Hears::GoOnce, false);
    let entry = nav.hears.unwrap();
    let home = nav.home;
    let mut run = Run::new(nav);
    run.deliver(EventKind::Start {
        entry,
        fields: vec![location(home, &[], "")],
    });
    assert_eq!(run.stack(), [(home, 1)]);
    run.unchanged("/plans", true);
    assert_eq!(run.stack(), [(home, 1)]);
}

/// A record that has ended takes nothing, and nor does one that has not
/// started.
#[test]
fn an_ended_record_takes_nothing() {
    let mut run = Run::started(nav_plan(Hears::Go, false));
    run.press(run.nav.leave);
    assert!(run.record.ended().is_some());
    run.unchanged("/plans", false);
    let mut fresh = Run::new(nav_plan(Hears::Go, false));
    fresh.unchanged("/plans", false);
}

// Same page.

#[test]
fn go_treats_a_page_with_another_query_as_another_page() {
    let mut run = Run::started(nav_plan(Hears::Go, false));
    run.navigate("/plans?code=A");
    run.navigate("/plans?code=B");
    assert_eq!(run.stack(), [(run.nav.home, 1), (run.nav.plans, 2), (run.nav.plans, 3)]);
    // The same query again: `go` finds that page and the one over it goes.
    run.navigate("/plans?code=A");
    assert_eq!(run.stack(), [(run.nav.home, 1), (run.nav.plans, 2)]);
    assert_eq!(run.top_prop(), Value::text("A"));
}

#[test]
fn open_treats_a_page_with_another_query_as_another_page() {
    let mut run = Run::started(nav_plan(Hears::Open, false));
    run.navigate("/plans?code=A");
    assert_eq!(run.stack(), [(run.nav.plans, 2)]);
    // The same page: kept, with its id.
    run.navigate("/plans?code=A");
    assert_eq!(run.stack(), [(run.nav.plans, 2)]);
    // Another query: a new page.
    run.navigate("/plans?code=B");
    assert_eq!(run.stack(), [(run.nav.plans, 3)]);
    assert_eq!(run.top_prop(), Value::text("B"));
}

/// A `navigate` event the step refuses on the server, and before the
/// record has started.
#[test]
fn a_navigate_is_for_a_client_and_a_record_that_has_started() {
    let nav = nav_plan(Hears::Go, false);
    let record = Record::new(&nav.plan, RecordId(7)).unwrap();
    let name = nav.plan.name();
    let event = move |side: Side, record: &Record| Event {
        now: Moment(5_000),
        side,
        plan: name,
        generation: record.generation(),
        kind: EventKind::Navigate {
            address: "/plans".to_owned(),
        },
    };
    let fresh = step(&nav.plan, record.clone(), View::default(), event(Side::Client, &record));
    assert_eq!(fresh.record, record);
    assert!(fresh.effects.is_empty());
    let mut run = Run::new(nav);
    run.deliver(EventKind::Start {
        entry: EntryId(0),
        fields: vec![],
    });
    let server = step(&run.nav.plan, run.record.clone(), View::default(), event(Side::Server, &run.record));
    assert_eq!(server.record, run.record);
    assert!(server.effects.is_empty());
}

/// A raw step of a `navigate` event, past the address input, on a record
/// that has not started and on one that has ended: the step's check
/// refuses it, so the record comes back as it was handed, with no effects,
/// and the view handed (a stale one, holding the started run's page) comes
/// back settled against that record, whose stack is empty.
#[test]
fn a_raw_navigate_step_on_an_unstarted_or_ended_record_is_refused_and_changes_nothing() {
    let stale = Run::started(nav_plan(Hears::Go, true)).view;
    assert!(!stale.instances.is_empty());
    let fresh = Run::new(nav_plan(Hears::Go, true));
    let mut ended = Run::started(nav_plan(Hears::Go, true));
    ended.press(ended.nav.leave);
    assert!(ended.record.ended().is_some());
    for (what, run) in [("not started", &fresh), ("ended", &ended)] {
        let event = Event {
            now: Moment(run.now),
            side: Side::Client,
            plan: run.nav.plan.name(),
            generation: run.record.generation(),
            kind: EventKind::Navigate {
                address: "/plans".to_owned(),
            },
        };
        let result = step(&run.nav.plan, run.record.clone(), stale.clone(), event);
        assert_eq!(result.record, run.record, "{what}");
        assert!(result.effects.is_empty(), "{what}: {:?}", result.effects);
        assert_eq!(result.view, settle(&run.nav.plan, &run.record, stale.clone()), "{what}");
        assert!(result.view.instances.is_empty(), "{what}: {:?}", result.view);
    }
}

// A location with no `on navigate` line.

/// A builder-made plan whose router row names its location type and whose
/// root hears no address: `Home`'s prop `to` is a location, which its route
/// fills with `path("detail", "7")`; its `go` handler hands the prop to the
/// root action `follow`, which takes a location and does `go` with it. The
/// press shows the page the location names, with its parameter.
#[test]
fn a_location_passed_as_a_prop_and_handed_to_an_action_goes_with_no_on_navigate() {
    let mut b = Builder::new("app", "located", 1);
    let nav = b.router("nav");
    let ty = b.location_type();
    let home_view = b.component("Home");
    let page = b.component("Page");
    let to = b.value_prop(home_view, "to", ty);
    let home = b.stack_route("home", "/", &[], home_view, Presentation::Push);
    let detail = b.stack_route("detail", "/detail/:id", &["id"], page, Presentation::Push);
    b.stack_fill_value(home, to, move |e| {
        e.text("7").path(detail, 1);
    });
    let start = b.action("start", &[], &[nav], move |e| {
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(home, 0);
        });
    });
    let follow = b.action("follow", &[("to", ty)], &[nav], move |e| {
        e.change_router(nav, RouterOp::Go, |e| {
            e.param(0);
        });
    });
    let go = b.handler(home_view, "go", &[], follow, &[&|e| {
        e.prop(0);
    }]);
    b.entry(start, &[]);
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    assert_eq!(plan.tables().router.unwrap().navigate, None);
    assert_eq!(plan.tables().location_type(), Some(ty));
    let client = |record: &Record, now: i64, kind: EventKind| Event {
        now: Moment(now),
        side: Side::Client,
        plan: plan.name(),
        generation: record.generation(),
        kind,
    };
    let routes = |record: &Record| -> Vec<StackRouteId> {
        record
            .stack()
            .iter()
            .map(|on| match on.shown {
                nux_machine::Shown::Entry(route) => route,
                nux_machine::Shown::Route(_) => panic!("a route in a plan with a router"),
            })
            .collect()
    };
    let record = Record::new(&plan, RecordId(7)).unwrap();
    let begin = EventKind::Start {
        entry: EntryId(0),
        fields: vec![],
    };
    let started = step(&plan, record.clone(), View::default(), client(&record, 1_000, begin));
    assert_eq!(routes(&started.record), [home]);
    // `Home` is up, its prop the location `path` made.
    let shown = started.view.instances.last().unwrap();
    assert_eq!(shown.state.as_ref().unwrap().props[0], location(detail, &["7"], ""));
    let instance = started.record.stack().last().unwrap().instance;
    let press = EventKind::Scene {
        instance,
        path: vec![],
        heard: Heard::Handler(go),
        values: vec![],
    };
    let pressed = step(&plan, started.record.clone(), started.view, client(&started.record, 2_000, press));
    assert!(pressed.effects.iter().any(|effect| matches!(effect, Effect::Present { .. })), "{:?}", pressed.effects);
    assert_eq!(routes(&pressed.record), [home, detail]);
    let entry = match &pressed.record.save().slots[nav.0 as usize] {
        Value::Record(fields) => match &fields[0] {
            Value::List(entries) => entries.last().unwrap().clone(),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    assert_eq!(entry, Value::Record(vec![num(2.0), num(f64::from(detail.0)), Value::List(vec![Value::text("7")]), Value::text("")]));
    assert_eq!(Record::load(&plan, pressed.record.save()).as_ref().ok(), Some(&pressed.record));
}

/// How a case's record is made before the address comes.
#[derive(Clone, Copy)]
enum Before {
    /// Started by the entry that pushes `home`.
    Started,
    /// Started by the `on navigate` line itself, with `home`'s location.
    StartedByNavigate,
    /// Started, then ended by an `exit`.
    Ended,
}

/// The taken-or-not cases, in one table: what `takes` answers from the
/// plan alone (what `nux_machine_navigate_would` asks) and what the
/// address input reports (what `nux_machine_navigate` asks), and whether
/// the step changed anything. They agree on every case with a record open;
/// a record that has ended takes nothing, while the plan alone still says
/// the address would be taken: the host answers false itself when no
/// Experience is showing, before it asks.
#[test]
fn takes_and_the_address_input_agree_on_every_case() {
    struct Case {
        name: &'static str,
        hears: Hears,
        notfound: bool,
        before: Before,
        address: &'static str,
        would: bool,
        taken: bool,
        changes: bool,
    }
    let cases = [
        Case { name: "no on navigate", hears: Hears::Nothing, notfound: true, before: Before::Started, address: "/plans", would: false, taken: false, changes: false },
        Case { name: "a match", hears: Hears::Go, notfound: false, before: Before::Started, address: "/plans?code=FRIEND", would: true, taken: true, changes: true },
        Case { name: "no match, notfound", hears: Hears::Go, notfound: true, before: Before::Started, address: "/nowhere", would: true, taken: true, changes: true },
        Case { name: "no match, no notfound", hears: Hears::Go, notfound: false, before: Before::Started, address: "/nowhere", would: false, taken: false, changes: false },
        Case { name: "a spent once", hears: Hears::GoOnce, notfound: false, before: Before::StartedByNavigate, address: "/plans", would: true, taken: true, changes: false },
        Case { name: "an ended record", hears: Hears::Go, notfound: false, before: Before::Ended, address: "/plans", would: true, taken: false, changes: false },
    ];
    for case in cases {
        let nav = nav_plan(case.hears, case.notfound);
        let mut run = match case.before {
            Before::Started | Before::Ended => Run::started(nav),
            Before::StartedByNavigate => {
                let entry = nav.hears.unwrap();
                let home = nav.home;
                let mut run = Run::new(nav);
                run.deliver(EventKind::Start {
                    entry,
                    fields: vec![location(home, &[], "")],
                });
                run
            }
        };
        if let Before::Ended = case.before {
            run.press(run.nav.leave);
            assert!(run.record.ended().is_some());
        }
        let would = takes(run.nav.plan.tables(), case.address);
        let (record, view) = (run.record.clone(), run.view.clone());
        let (taken, effects) = run.navigate(case.address);
        assert_eq!(would, case.would, "{}: takes", case.name);
        assert_eq!(taken, case.taken, "{}: taken", case.name);
        if run.record.ended().is_none() {
            assert_eq!(would, taken, "{}: takes and the input disagree", case.name);
        }
        let changed = !effects.is_empty() || run.record != record || run.view != view;
        assert_eq!(changed, case.changes, "{}: changed", case.name);
    }
}
