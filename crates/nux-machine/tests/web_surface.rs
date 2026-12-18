//! Tests for `nux-machine` cross-surface web transitions (`UNIV-8755`):
//! - native platforms (`ios` / `android`) ignore `event web` entries
//! - crossing `default -> surface="web"` on a native platform holds the native
//!   stack, emits `Effect::OpenWebSurface`, and supports both resume and cancel
//! - non-native platforms (`web` / `""`) render `surface="web"` routes normally
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use nux_machine::{
    Counts, Declined, Effect, Environment, Event, EventKind, Held, Known, Moment, Record,
    RecordId, Side, Trigger, View, WebReturnMode, begin, begin_on_platform, step,
};
use primer_plan::{
    Builder, EntryId, EntrySurface, Place, Plan, Presentation, Provides, RouteSurface, RouterOp,
    SlotId, StackRouteId, Value,
};

struct HybridPlan {
    plan: Plan,
    web_entry: EntryId,
    native_entry: EntryId,
    slot_plan: SlotId,
    slot_paid: SlotId,
    slot_temp: SlotId,
    route_paywall: StackRouteId,
    route_web_checkout: StackRouteId,
    route_thank_you: StackRouteId,
}

fn build_hybrid_plan() -> HybridPlan {
    let mut b = Builder::new("app", "hybrid_web", 1);
    let ty_text = b.text();
    let ty_bool = b.boolean();
    let nav = b.router("nav");
    let slot_plan = b.slot("selected_plan", ty_text, |e| {
        e.text("monthly");
    });
    b.slot_saved(slot_plan);
    b.slot_persist(slot_plan);

    let slot_paid = b.slot("paid", ty_bool, |e| {
        e.boolean(false);
    });
    b.slot_saved(slot_paid);
    b.slot_persist(slot_paid);

    let slot_temp = b.slot("temp_note", ty_text, |e| {
        e.text("init");
    });

    let paywall_comp = b.component("Paywall");
    let web_comp = b.component("WebCheckout");
    let thanks_comp = b.component("ThankYou");

    let route_paywall = b.stack_route("paywall", "/paywall", &[], paywall_comp, Presentation::Push);
    let route_web_checkout = b.stack_route(
        "web_checkout",
        "/checkout/:plan",
        &["plan"],
        web_comp,
        Presentation::Push,
    );
    b.stack_route_surface(route_web_checkout, RouteSurface::Web);
    let route_thank_you = b.stack_route("thank_you", "/thanks", &[], thanks_comp, Presentation::Push);

    let open_paywall = b.action("open_paywall", &[], &[nav], move |e| {
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(route_paywall, 0);
        });
    });

    let open_web_direct = b.action("open_web_direct", &[], &[nav], move |e| {
        e.change_router(nav, RouterOp::Push, |e| {
            e.text("annual").path(route_web_checkout, 1);
        });
    });

    let go_web = b.action("go_web", &[], &[nav, slot_plan, slot_temp], move |e| {
        e.text("annual").store(slot_plan);
        e.text("touched").store(slot_temp);
        e.change_router(nav, RouterOp::Push, |e| {
            e.text("annual").path(route_web_checkout, 1);
        });
    });

    b.handler(paywall_comp, "tap_web", &[], go_web, &[]);

    let web_entry = b.entry(open_web_direct, &[]);
    b.entry_on_event(web_entry, Place::Client, "landed");
    b.entry_surface(web_entry, EntrySurface::Web);

    let native_entry = b.entry(open_paywall, &[]);
    b.entry_on_event(native_entry, Place::Client, "upgrade_tapped");

    // Declare `device` resource so `known_platform` can also be tested without explicit platform arg.
    let device_ty = b.shape(&[
        ("onLine", ty_bool),
        ("prefersReducedMotion", ty_bool),
        ("platform", ty_text),
    ]);
    b.resource("device", device_ty, Place::Client, false);

    let plan = Plan::load(b.finish(), &Provides::nothing()).expect("hybrid plan loads");
    HybridPlan {
        plan,
        web_entry,
        native_entry,
        slot_plan,
        slot_paid,
        slot_temp,
        route_paywall,
        route_web_checkout,
        route_thank_you,
    }
}

fn ios_env() -> Environment {
    Environment {
        platform: "ios".to_owned(),
        ..Environment::default()
    }
}

fn web_env() -> Environment {
    Environment {
        platform: "web".to_owned(),
        ..Environment::default()
    }
}

fn ready_known(plan: &Plan) -> Known {
    let mut known = Known::start(plan.tables()).expect("known");
    known.learn(nux_machine::KnownItem::Fact {
        fact: nux_machine::KnownFact::Here,
        value: Value::Bool(true),
        changed: Moment(0),
        became_true: Some(Moment(0)),
    });
    known.learn(nux_machine::KnownItem::Fact {
        fact: nux_machine::KnownFact::Clear,
        value: Value::Bool(true),
        changed: Moment(0),
        became_true: Some(Moment(0)),
    });
    known
}

#[test]
fn native_clients_ignore_event_web_entries_while_web_accepts_them() {
    let h = build_hybrid_plan();
    let counts = Counts::new(&h.plan);
    let known = ready_known(&h.plan);
    let held = Held::default();
    let web_trigger = Trigger::Event {
        name: "landed".to_owned(),
        fields: Vec::new(),
    };
    let native_trigger = Trigger::Event {
        name: "upgrade_tapped".to_owned(),
        fields: Vec::new(),
    };

    // Native iOS & Android decline `event web` with `Declined::OtherSide`.
    assert_eq!(
        begin_on_platform(
            &h.plan,
            &counts,
            &known,
            &held,
            h.web_entry,
            &web_trigger,
            Side::Client,
            Moment(100),
            RecordId(1),
            None,
            Some("ios"),
        )
        .unwrap_err(),
        Declined::OtherSide
    );
    assert_eq!(
        begin_on_platform(
            &h.plan,
            &counts,
            &known,
            &held,
            h.web_entry,
            &web_trigger,
            Side::Client,
            Moment(100),
            RecordId(1),
            None,
            Some("android"),
        )
        .unwrap_err(),
        Declined::OtherSide
    );

    // Also declined via `begin(...)` when `known` reports `device.platform = "ios"`.
    let mut ios_known = known.clone();
    ios_known.learn(nux_machine::KnownItem::Resource {
        resource: primer_plan::ResourceId(0),
        state: nux_machine::ResourceState::Ready(Value::Record(vec![
            Value::Bool(true),
            Value::Bool(false),
            Value::Text("ios".to_owned()),
        ])),
        changed: Moment(50),
    });
    assert_eq!(
        begin(
            &h.plan,
            &counts,
            &ios_known,
            &held,
            h.web_entry,
            &web_trigger,
            Side::Client,
            Moment(100),
            RecordId(1),
            None,
        )
        .unwrap_err(),
        Declined::OtherSide
    );

    // Web and unspecified platforms accept `event web`.
    assert!(begin_on_platform(
        &h.plan,
        &counts,
        &known,
        &held,
        h.web_entry,
        &web_trigger,
        Side::Client,
        Moment(100),
        RecordId(1),
        None,
        Some("web"),
    )
    .is_ok());

    // Native iOS accepts `event client`.
    assert!(begin_on_platform(
        &h.plan,
        &counts,
        &known,
        &held,
        h.native_entry,
        &native_trigger,
        Side::Client,
        Moment(100),
        RecordId(1),
        None,
        Some("ios"),
    )
    .is_ok());
}

fn start_on_paywall(h: &HybridPlan, env: Environment) -> (Record, View, nux_machine::Instance) {
    let counts = Counts::new(&h.plan);
    let known = ready_known(&h.plan);
    let held = Held::default();
    let trigger = Trigger::Event {
        name: "upgrade_tapped".to_owned(),
        fields: Vec::new(),
    };
    let begun = begin_on_platform(
        &h.plan,
        &counts,
        &known,
        &held,
        h.native_entry,
        &trigger,
        Side::Client,
        Moment(100),
        RecordId(1),
        None,
        Some(env.platform.as_str()),
    )
    .expect("native start");
    let view = View {
        environment: env,
        ..View::default()
    };
    let res = step(&h.plan, begun.record, view, begun.event);
    assert_eq!(res.record.stack().len(), 1);
    let instance = res.record.stack()[0].instance;
    (res.record, res.view, instance)
}

#[test]
fn native_transition_onto_web_route_emits_open_web_surface_holds_stack_and_resumes() {
    let h = build_hybrid_plan();
    let (record, view, paywall_instance) = start_on_paywall(&h, ios_env());

    // Tap handler pushes `web_checkout` (surface="web") after setting `selected_plan = "annual"`.
    let tap = Event {
        now: Moment(200),
        side: Side::Client,
        plan: h.plan.name(),
        generation: record.generation(),
        kind: EventKind::Scene {
            instance: paywall_instance,
            path: Vec::new(),
            heard: nux_machine::Heard::Handler(primer_plan::HandlerId(0)),
            values: Vec::new(),
        },
    };
    let handed_off = step(&h.plan, record, view, tap);

    // Emits OpenWebSurface with route, named params, and persisted slots; does NOT pop or present web route.
    assert!(
        !handed_off
            .effects
            .iter()
            .any(|e| matches!(e, Effect::Present { .. } | Effect::Pop { .. })),
        "native stack must stay held without Present/Pop: {:?}",
        handed_off.effects
    );
    assert!(
        handed_off.effects.contains(&Effect::OpenWebSurface {
            route: h.route_web_checkout,
            params: vec![("plan".to_owned(), "annual".to_owned())],
            query: String::new(),
            persisted_state: vec![
                (h.slot_plan, Value::Text("annual".to_owned())),
                (h.slot_paid, Value::Bool(false)),
            ],
        }),
        "expected OpenWebSurface effect, got: {:?}",
        handed_off.effects
    );
    assert!(handed_off.record.web_surface_waiting().is_some());
    assert_eq!(handed_off.record.stack().len(), 1);
    assert_eq!(
        handed_off.record.stack()[0].shown,
        nux_machine::Shown::Entry(h.route_paywall)
    );
    assert_eq!(
        handed_off.record.slot(h.slot_plan),
        Some(&Value::Text("annual".to_owned()))
    );

    // Resume from completed web session onto native `thank_you` with `paid = true`.
    let resume = Event {
        now: Moment(300),
        side: Side::Client,
        plan: h.plan.name(),
        generation: handed_off.record.generation(),
        kind: EventKind::WebSurfaceResume {
            route: h.route_thank_you,
            params: Vec::new(),
            persisted_state: vec![(h.slot_paid, Value::Bool(true))],
            mode: WebReturnMode::Replace,
        },
    };
    let resumed = step(&h.plan, handed_off.record, handed_off.view, resume);
    assert!(resumed.record.web_surface_waiting().is_none());
    assert_eq!(resumed.record.slot(h.slot_paid), Some(&Value::Bool(true)));
    assert_eq!(resumed.record.stack().len(), 1);
    assert_eq!(
        resumed.record.stack()[0].shown,
        nux_machine::Shown::Entry(h.route_thank_you)
    );
    assert!(resumed
        .effects
        .iter()
        .any(|e| matches!(e, Effect::Pop { instance } if *instance == paywall_instance)));
    assert!(resumed
        .effects
        .iter()
        .any(|e| matches!(e, Effect::Present { route, .. } if route.0 == h.route_thank_you.0)));
    assert!(resumed.effects.contains(&Effect::Save {
        generation: resumed.record.generation(),
        slots: vec![(h.slot_paid, Value::Bool(true))],
    }));
}

#[test]
fn native_web_surface_cancel_rolls_back_slots_and_keeps_native_route_mounted() {
    let h = build_hybrid_plan();
    let (record, view, paywall_instance) = start_on_paywall(&h, ios_env());

    let tap = Event {
        now: Moment(200),
        side: Side::Client,
        plan: h.plan.name(),
        generation: record.generation(),
        kind: EventKind::Scene {
            instance: paywall_instance,
            path: Vec::new(),
            heard: nux_machine::Heard::Handler(primer_plan::HandlerId(0)),
            values: Vec::new(),
        },
    };
    let handed_off = step(&h.plan, record, view, tap);
    assert_eq!(
        handed_off.record.slot(h.slot_plan),
        Some(&Value::Text("annual".to_owned()))
    );
    assert_eq!(
        handed_off.record.slot(h.slot_temp),
        Some(&Value::Text("touched".to_owned()))
    );

    // Cancel rolls back both persisted and non-persisted slots written in the transition step.
    let cancel = Event {
        now: Moment(250),
        side: Side::Client,
        plan: h.plan.name(),
        generation: handed_off.record.generation(),
        kind: EventKind::WebSurfaceCancel,
    };
    let cancelled = step(&h.plan, handed_off.record, handed_off.view, cancel);
    assert!(cancelled.record.web_surface_waiting().is_none());
    assert_eq!(
        cancelled.record.slot(h.slot_plan),
        Some(&Value::Text("monthly".to_owned()))
    );
    assert_eq!(
        cancelled.record.slot(h.slot_temp),
        Some(&Value::Text("init".to_owned()))
    );
    assert_eq!(cancelled.record.stack().len(), 1);
    assert_eq!(
        cancelled.record.stack()[0].shown,
        nux_machine::Shown::Entry(h.route_paywall)
    );
    assert!(!cancelled
        .effects
        .iter()
        .any(|e| matches!(e, Effect::Present { .. } | Effect::Pop { .. })));
    assert!(cancelled.effects.contains(&Effect::Save {
        generation: cancelled.record.generation(),
        slots: vec![(h.slot_plan, Value::Text("monthly".to_owned()))],
    }));
}

#[test]
fn web_surface_resume_works_after_save_reload_and_refuses_invalid_targets() {
    let h = build_hybrid_plan();
    let (record, view, paywall_instance) = start_on_paywall(&h, ios_env());

    // Simulate OS kill + reload from `Saved` (in-memory `web_wait` is None).
    let saved = record.save();
    let reloaded = Record::load(&h.plan, saved).expect("reload saved record");
    assert!(reloaded.web_surface_waiting().is_none());

    // Refuses resuming to a `surface="web"` route.
    let bad_route = Event {
        now: Moment(300),
        side: Side::Client,
        plan: h.plan.name(),
        generation: reloaded.generation(),
        kind: EventKind::WebSurfaceResume {
            route: h.route_web_checkout,
            params: vec![Value::Text("annual".to_owned())],
            persisted_state: Vec::new(),
            mode: WebReturnMode::Replace,
        },
    };
    let rejected = step(&h.plan, reloaded.clone(), view.clone(), bad_route);
    assert!(rejected.effects.is_empty());

    // Refuses updating a non-`persist` slot.
    let bad_slot = Event {
        now: Moment(300),
        side: Side::Client,
        plan: h.plan.name(),
        generation: reloaded.generation(),
        kind: EventKind::WebSurfaceResume {
            route: h.route_thank_you,
            params: Vec::new(),
            persisted_state: vec![(h.slot_temp, Value::Text("hack".to_owned()))],
            mode: WebReturnMode::Replace,
        },
    };
    let rejected = step(&h.plan, reloaded.clone(), view.clone(), bad_slot);
    assert!(rejected.effects.is_empty());

    // Valid post-relaunch resume applies persisted state and transitions to `thank_you`.
    let valid_resume = Event {
        now: Moment(300),
        side: Side::Client,
        plan: h.plan.name(),
        generation: reloaded.generation(),
        kind: EventKind::WebSurfaceResume {
            route: h.route_thank_you,
            params: Vec::new(),
            persisted_state: vec![(h.slot_paid, Value::Bool(true))],
            mode: WebReturnMode::Replace,
        },
    };
    let resumed = step(&h.plan, reloaded, view, valid_resume);
    assert_eq!(resumed.record.slot(h.slot_paid), Some(&Value::Bool(true)));
    assert_eq!(
        resumed.record.stack()[0].shown,
        nux_machine::Shown::Entry(h.route_thank_you)
    );
    assert!(resumed
        .effects
        .iter()
        .any(|e| matches!(e, Effect::Pop { instance } if *instance == paywall_instance)));
}

#[test]
fn non_native_platform_renders_web_routes_normally_without_open_web_surface() {
    let h = build_hybrid_plan();
    let (record, view, paywall_instance) = start_on_paywall(&h, web_env());

    let tap = Event {
        now: Moment(200),
        side: Side::Client,
        plan: h.plan.name(),
        generation: record.generation(),
        kind: EventKind::Scene {
            instance: paywall_instance,
            path: Vec::new(),
            heard: nux_machine::Heard::Handler(primer_plan::HandlerId(0)),
            values: Vec::new(),
        },
    };
    let pushed = step(&h.plan, record, view, tap);
    assert!(
        !pushed
            .effects
            .iter()
            .any(|e| matches!(e, Effect::OpenWebSurface { .. })),
        "web platform must render web routes directly"
    );
    assert_eq!(pushed.record.stack().len(), 2);
    assert_eq!(
        pushed.record.stack()[1].shown,
        nux_machine::Shown::Entry(h.route_web_checkout)
    );
    assert!(pushed
        .effects
        .iter()
        .any(|e| matches!(e, Effect::Present { route, .. } if route.0 == h.route_web_checkout.0)));
}

#[test]
fn direct_native_to_web_start_is_checkpointable_and_restorable() {
    let mut b = Builder::new("app", "direct_web", 1);
    let ty_bool = b.boolean();
    let nav = b.router("nav");
    let slot_paid = b.slot("paid", ty_bool, |e| {
        e.boolean(false);
    });
    b.slot_saved(slot_paid);
    b.slot_persist(slot_paid);

    let web_comp = b.component("WebCheckout");
    let thanks_comp = b.component("ThankYou");
    let route_web = b.stack_route("checkout", "/checkout", &[], web_comp, Presentation::Push);
    b.stack_route_surface(route_web, RouteSurface::Web);
    let route_thanks = b.stack_route("thanks", "/thanks", &[], thanks_comp, Presentation::Push);

    let open_web = b.action("open_web", &[], &[nav], move |e| {
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(route_web, 0);
        });
    });
    let entry = b.entry(open_web, &[]);
    b.entry_on_event(entry, Place::Client, "start_checkout");
    let plan = Plan::load(b.finish(), &Provides::nothing()).expect("load direct_web plan");

    let counts = Counts::new(&plan);
    let known = ready_known(&plan);
    let view = View {
        environment: ios_env(),
        ..View::default()
    };
    let trigger = Trigger::Event {
        name: "start_checkout".to_owned(),
        fields: Vec::new(),
    };
    let begun = begin_on_platform(
        &plan,
        &counts,
        &known,
        &Held::default(),
        entry,
        &trigger,
        Side::Client,
        Moment(100),
        RecordId(10),
        None,
        Some("ios"),
    )
    .expect("begin on iOS");
    let started = step(
        &plan,
        begun.record,
        view.clone(),
        Event {
            now: Moment(100),
            side: Side::Client,
            plan: plan.name(),
            generation: 0,
            kind: EventKind::Start {
                entry,
                fields: Vec::new(),
            },
        },
    );
    assert!(started.record.ended().is_none());
    assert!(started.record.web_surface_waiting().is_some());
    assert!(started.record.stack().is_empty());
    assert!(started
        .effects
        .iter()
        .any(|e| matches!(e, Effect::OpenWebSurface { route, .. } if *route == route_web)));

    // Both `Record::load(plan, record.save())` and `Record::give(&plan)` must succeed!
    let saved = started.record.save();
    let reloaded = Record::load(&plan, saved).expect("direct web start checkpoint must load");
    assert!(reloaded.web_surface_waiting().is_some());
    let mut for_give = started.record.clone();
    let given = for_give.give(&plan).expect("standalone give checkpoint must load");
    assert!(given.web_surface_waiting().is_some());

    // Reloaded record can resume to a native route cleanly.
    let resumed = step(
        &plan,
        reloaded,
        started.view,
        Event {
            now: Moment(200),
            side: Side::Client,
            plan: plan.name(),
            generation: 0,
            kind: EventKind::WebSurfaceResume {
                route: route_thanks,
                params: Vec::new(),
                persisted_state: vec![(slot_paid, Value::Bool(true))],
                mode: WebReturnMode::Push,
            },
        },
    );
    assert!(resumed.record.ended().is_none());
    assert!(resumed.record.web_surface_waiting().is_none());
    assert_eq!(resumed.record.slot(slot_paid), Some(&Value::Bool(true)));
    assert_eq!(resumed.record.stack().len(), 1);
    assert_eq!(resumed.record.stack()[0].shown, nux_machine::Shown::Entry(route_thanks));
}

#[test]
fn handoff_settles_tasks_against_held_native_router_and_loads_cleanly() {
    let mut b = Builder::new("app", "held_task", 1);
    let ty_bool = b.boolean();
    let nav = b.router("nav");
    let flag = b.slot("reminded", ty_bool, |e| {
        e.boolean(false);
    });

    let paywall_comp = b.component("Paywall");
    let web_comp = b.component("WebCheckout");
    let route_paywall = b.stack_route("paywall", "/paywall", &[], paywall_comp, Presentation::Push);
    let route_web = b.stack_route("checkout", "/checkout", &[], web_comp, Presentation::Push);
    b.stack_route_surface(route_web, RouteSurface::Web);

    let open_paywall = b.action("open_paywall", &[], &[nav], move |e| {
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(route_paywall, 0);
        });
    });
    let go_web = b.action("go_web", &[], &[nav], move |e| {
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(route_web, 0);
        });
    });
    let remind = b.action("remind", &[], &[flag], move |e| {
        e.boolean(true).store(flag);
    });

    b.handler(paywall_comp, "buy", &[], go_web, &[]);

    // Task `when depth(nav) > 1` armed after 60s.
    let cond_depth_gt_1 = b.derive("depth_gt_1", ty_bool, move |e| {
        e.slot(nav).router_depth().number(1.0).greater();
    });
    b.task(
        "remind_deep",
        move |e| {
            e.derive(cond_depth_gt_1);
        },
        primer_plan::TaskSchedule::After(60_000),
        remind,
    );
    let entry = b.entry(open_paywall, &[]);
    b.entry_on_event(entry, Place::Client, "opened");
    let plan = Plan::load(b.finish(), &Provides::nothing()).expect("load held_task");

    let counts = Counts::new(&plan);
    let known = ready_known(&plan);
    let view = View {
        environment: ios_env(),
        ..View::default()
    };
    let trigger = Trigger::Event {
        name: "opened".to_owned(),
        fields: Vec::new(),
    };
    let begun = begin_on_platform(
        &plan,
        &counts,
        &known,
        &Held::default(),
        entry,
        &trigger,
        Side::Client,
        Moment(100),
        RecordId(11),
        None,
        Some("ios"),
    )
    .expect("begin");
    let started = step(
        &plan,
        begun.record,
        view,
        Event {
            now: Moment(100),
            side: Side::Client,
            plan: plan.name(),
            generation: 0,
            kind: EventKind::Start {
                entry,
                fields: Vec::new(),
            },
        },
    );
    let paywall_instance = started.record.stack()[0].instance;
    let handoff = step(
        &plan,
        started.record,
        started.view,
        Event {
            now: Moment(200),
            side: Side::Client,
            plan: plan.name(),
            generation: 0,
            kind: EventKind::Scene {
                instance: paywall_instance,
                path: Vec::new(),
                heard: nux_machine::Heard::Handler(primer_plan::HandlerId(0)),
                values: Vec::new(),
            },
        },
    );
    assert!(handoff.record.ended().is_none());
    assert!(handoff.record.web_surface_waiting().is_some());
    assert_eq!(handoff.record.wake(), None, "task must not arm against prospective web depth");
    assert!(
        Record::load(&plan, handoff.record.save()).is_ok(),
        "saved record after handoff must remain settled and load cleanly"
    );
}

#[test]
fn mixed_surface_stack_with_web_beneath_native_top_faults_without_presenting_web() {
    let mut b = Builder::new("app", "mixed_stack", 1);
    let nav = b.router("nav");
    let home_comp = b.component("Home");
    let quiz_comp = b.component("Quiz");
    let route_home = b.stack_route("home", "/home", &[], home_comp, Presentation::Push);
    let route_quiz = b.stack_route("quiz", "/quiz", &[], quiz_comp, Presentation::Push);
    b.stack_route_surface(route_quiz, RouteSurface::Web);

    let push_mixed = b.action("push_mixed", &[], &[nav], move |e| {
        e.slot(nav)
            .path(route_quiz, 0)
            .router_push()
            .path(route_home, 0)
            .router_push()
            .store(nav);
    });
    let entry = b.entry(push_mixed, &[]);
    b.entry_on_event(entry, Place::Client, "opened");
    let plan = Plan::load(b.finish(), &Provides::nothing()).expect("load mixed_stack");

    let counts = Counts::new(&plan);
    let known = ready_known(&plan);
    let view = View {
        environment: ios_env(),
        ..View::default()
    };
    let trigger = Trigger::Event {
        name: "opened".to_owned(),
        fields: Vec::new(),
    };
    let begun = begin_on_platform(
        &plan,
        &counts,
        &known,
        &Held::default(),
        entry,
        &trigger,
        Side::Client,
        Moment(100),
        RecordId(12),
        None,
        Some("ios"),
    )
    .expect("begin");
    let res = step(
        &plan,
        begun.record,
        view,
        Event {
            now: Moment(100),
            side: Side::Client,
            plan: plan.name(),
            generation: 0,
            kind: EventKind::Start {
                entry,
                fields: Vec::new(),
            },
        },
    );
    assert_eq!(
        res.record.ended(),
        Some(nux_machine::Ending::Fault(nux_machine::FaultCode::ActionCheck))
    );
    assert!(
        !res.effects
            .iter()
            .any(|e| matches!(e, Effect::Present { .. } | Effect::OpenWebSurface { .. })),
        "must never present a buried web route natively: {:?}",
        res.effects
    );
}

#[test]
fn web_cancel_preserves_intervening_slot_updates_and_ignores_duplicate_handoffs() {
    let mut b = Builder::new("app", "cancel_scope", 1);
    let ty_text = b.text();
    let ty_bool = b.boolean();
    let nav = b.router("nav");
    let slot_plan = b.slot("selected_plan", ty_text, |e| {
        e.text("monthly");
    });
    b.slot_saved(slot_plan);
    b.slot_persist(slot_plan);
    let slot_other = b.slot("newsletter", ty_bool, |e| {
        e.boolean(false);
    });
    b.slot_saved(slot_other);
    b.slot_persist(slot_other);

    let paywall_comp = b.component("Paywall");
    let web_comp = b.component("WebCheckout");
    let route_paywall = b.stack_route("paywall", "/paywall", &[], paywall_comp, Presentation::Push);
    let route_web = b.stack_route("checkout", "/checkout", &[], web_comp, Presentation::Push);
    b.stack_route_surface(route_web, RouteSurface::Web);

    let open_paywall = b.action("open_paywall", &[], &[nav], move |e| {
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(route_paywall, 0);
        });
    });
    let go_web = b.action("go_web", &[], &[nav, slot_plan], move |e| {
        e.text("annual").store(slot_plan);
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(route_web, 0);
        });
    });
    let go_web_second = b.action("go_web_second", &[], &[nav, slot_plan], move |e| {
        e.text("weekly").store(slot_plan);
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(route_web, 0);
        });
    });
    let toggle_other = b.action("toggle_other", &[], &[slot_other], move |e| {
        e.boolean(true).store(slot_other);
    });

    b.handler(paywall_comp, "buy", &[], go_web, &[]);
    b.handler(paywall_comp, "buy2", &[], go_web_second, &[]);
    b.handler(paywall_comp, "opt_in", &[], toggle_other, &[]);

    let entry = b.entry(open_paywall, &[]);
    b.entry_on_event(entry, Place::Client, "opened");
    let plan = Plan::load(b.finish(), &Provides::nothing()).expect("load cancel_scope");

    let counts = Counts::new(&plan);
    let known = ready_known(&plan);
    let view = View {
        environment: ios_env(),
        ..View::default()
    };
    let trigger = Trigger::Event {
        name: "opened".to_owned(),
        fields: Vec::new(),
    };
    let begun = begin_on_platform(
        &plan,
        &counts,
        &known,
        &Held::default(),
        entry,
        &trigger,
        Side::Client,
        Moment(100),
        RecordId(13),
        None,
        Some("ios"),
    )
    .expect("begin");
    let started = step(
        &plan,
        begun.record,
        view,
        Event {
            now: Moment(100),
            side: Side::Client,
            plan: plan.name(),
            generation: 0,
            kind: EventKind::Start {
                entry,
                fields: Vec::new(),
            },
        },
    );
    let inst = started.record.stack()[0].instance;

    // 1. First checkout tap sets `selected_plan = "annual"` and opens web.
    let first = step(
        &plan,
        started.record,
        started.view,
        Event {
            now: Moment(200),
            side: Side::Client,
            plan: plan.name(),
            generation: 0,
            kind: EventKind::Scene {
                instance: inst,
                path: Vec::new(),
                heard: nux_machine::Heard::Handler(primer_plan::HandlerId(0)),
                values: Vec::new(),
            },
        },
    );
    assert!(first
        .effects
        .iter()
        .any(|e| matches!(e, Effect::OpenWebSurface { .. })));
    assert_eq!(first.record.slot(slot_plan), Some(&Value::Text("annual".to_owned())));

    // 2. Duplicate checkout tap while waiting must NOT emit a second handoff or overwrite rollback.
    let dup = step(
        &plan,
        first.record,
        first.view,
        Event {
            now: Moment(250),
            side: Side::Client,
            plan: plan.name(),
            generation: 0,
            kind: EventKind::Scene {
                instance: inst,
                path: Vec::new(),
                heard: nux_machine::Heard::Handler(primer_plan::HandlerId(1)),
                values: Vec::new(),
            },
        },
    );
    assert!(
        !dup.effects
            .iter()
            .any(|e| matches!(e, Effect::OpenWebSurface { .. })),
        "duplicate tap must not emit second OpenWebSurface"
    );
    assert_eq!(
        dup.record.slot(slot_plan),
        Some(&Value::Text("annual".to_owned())),
        "duplicate tap must not clobber state"
    );

    // 3. Intervening unrelated persisted write (`newsletter = true`) while waiting.
    let intervening = step(
        &plan,
        dup.record,
        dup.view,
        Event {
            now: Moment(300),
            side: Side::Client,
            plan: plan.name(),
            generation: 0,
            kind: EventKind::Scene {
                instance: inst,
                path: Vec::new(),
                heard: nux_machine::Heard::Handler(primer_plan::HandlerId(2)),
                values: Vec::new(),
            },
        },
    );
    assert_eq!(intervening.record.slot(slot_other), Some(&Value::Bool(true)));

    // 4. Cancel rolls back `selected_plan` to `"monthly"` while preserving `newsletter = true`.
    let cancelled = step(
        &plan,
        intervening.record,
        intervening.view,
        Event {
            now: Moment(400),
            side: Side::Client,
            plan: plan.name(),
            generation: 0,
            kind: EventKind::WebSurfaceCancel,
        },
    );
    assert!(cancelled.record.web_surface_waiting().is_none());
    assert_eq!(
        cancelled.record.slot(slot_plan),
        Some(&Value::Text("monthly".to_owned())),
        "original handoff write must roll back"
    );
    assert_eq!(
        cancelled.record.slot(slot_other),
        Some(&Value::Bool(true)),
        "unrelated intervening persisted write must be preserved"
    );
}

#[test]
fn handoff_defers_open_until_settled_and_suppresses_web_present_on_exit() {
    let mut b = Builder::new("app", "settled_handoff", 1);
    let ty_bool = b.boolean();
    let nav = b.router("nav");
    let started_flag = b.slot("started", ty_bool, |e| {
        e.boolean(false);
    });
    let paid_flag = b.slot("paid", ty_bool, |e| {
        e.boolean(false);
    });
    b.slot_saved(paid_flag);
    b.slot_persist(paid_flag);

    let paywall_comp = b.component("Paywall");
    let web_comp = b.component("WebCheckout");
    let route_paywall = b.stack_route("paywall", "/paywall", &[], paywall_comp, Presentation::Push);
    let route_web = b.stack_route("checkout", "/checkout", &[], web_comp, Presentation::Push);
    b.stack_route_surface(route_web, RouteSurface::Web);

    let open_paywall = b.action("open_paywall", &[], &[nav], move |e| {
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(route_paywall, 0);
        });
    });
    let go_web = b.action("go_web", &[], &[nav, started_flag], move |e| {
        e.boolean(true).store(started_flag);
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(route_web, 0);
        });
    });
    let go_web_and_exit = b.action("go_web_and_exit", &[], &[nav], move |e| {
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(route_web, 0);
        });
        e.exit();
    });
    let mark_paid = b.action("mark_paid", &[], &[paid_flag], move |e| {
        e.boolean(true).store(paid_flag);
    });
    b.task(
        "sync_paid",
        move |e| {
            e.slot(started_flag);
        },
        primer_plan::TaskSchedule::Change,
        mark_paid,
    );
    b.handler(paywall_comp, "buy", &[], go_web, &[]);
    b.handler(paywall_comp, "abort", &[], go_web_and_exit, &[]);

    let entry = b.entry(open_paywall, &[]);
    b.entry_on_event(entry, Place::Client, "opened");
    let plan = Plan::load(b.finish(), &Provides::nothing()).expect("load settled_handoff");

    let counts = Counts::new(&plan);
    let known = ready_known(&plan);
    let view = View {
        environment: ios_env(),
        ..View::default()
    };
    let trigger = Trigger::Event {
        name: "opened".to_owned(),
        fields: Vec::new(),
    };
    let begun = begin_on_platform(
        &plan,
        &counts,
        &known,
        &Held::default(),
        entry,
        &trigger,
        Side::Client,
        Moment(100),
        RecordId(20),
        None,
        Some("ios"),
    )
    .expect("begin");
    let started = step(
        &plan,
        begun.record,
        view,
        Event {
            now: Moment(100),
            side: Side::Client,
            plan: plan.name(),
            generation: 0,
            kind: EventKind::Start {
                entry,
                fields: Vec::new(),
            },
        },
    );
    let inst = started.record.stack()[0].instance;

    // 1. Reactive `change` task sets `paid = true` during settlement; `OpenWebSurface`
    // must carry the FINAL settled `paid = true`.
    let handoff = step(
        &plan,
        started.record.clone(),
        started.view.clone(),
        Event {
            now: Moment(200),
            side: Side::Client,
            plan: plan.name(),
            generation: 0,
            kind: EventKind::Scene {
                instance: inst,
                path: Vec::new(),
                heard: nux_machine::Heard::Handler(primer_plan::HandlerId(0)),
                values: Vec::new(),
            },
        },
    );
    assert!(
        handoff.effects.contains(&Effect::OpenWebSurface {
            route: route_web,
            params: Vec::new(),
            query: String::new(),
            persisted_state: vec![(paid_flag, Value::Bool(true))],
        }),
        "OpenWebSurface must carry post-settlement persisted_state: {:?}",
        handoff.effects
    );

    // 2. Pushing a web route then calling `exit` must NOT emit native `Present`
    // for the web route and must NOT emit `OpenWebSurface`.
    let exited = step(
        &plan,
        started.record,
        started.view,
        Event {
            now: Moment(200),
            side: Side::Client,
            plan: plan.name(),
            generation: 0,
            kind: EventKind::Scene {
                instance: inst,
                path: Vec::new(),
                heard: nux_machine::Heard::Handler(primer_plan::HandlerId(1)),
                values: Vec::new(),
            },
        },
    );
    assert_eq!(exited.record.ended(), Some(nux_machine::Ending::Exited));
    assert!(
        !exited
            .effects
            .iter()
            .any(|e| matches!(e, Effect::Present { .. } | Effect::OpenWebSurface { .. })),
        "terminal exit must suppress web route Present and OpenWebSurface: {:?}",
        exited.effects
    );
}

#[test]
fn handoff_preserves_router_watermark_and_deep_link_query_and_bounds_cancel_size() {
    let mut b = Builder::new("app", "query_and_size", 1);
    let ty_text = b.text();
    let nav = b.router("nav");
    let (_, entry_ty) = b.router_types();
    let opt_entry = b.optional(entry_ty);
    let saved_entry = b.slot("saved_entry", opt_entry, |e| {
        e.none();
    });
    let big_a = b.slot("big_a", ty_text, |e| {
        e.text(&"a".repeat(64_000));
    });
    let big_b = b.slot("big_b", ty_text, |e| {
        e.text("");
    });
    // 15 filler slots of 64_000 bytes each (total initial ~1_024_000 <= MAX_STATE_SIZE = 1_048_576).
    for i in 0..15 {
        b.slot(&format!("pad_{i}"), ty_text, |e| {
            e.text(&"p".repeat(64_000));
        });
    }

    let paywall_comp = b.component("Paywall");
    let web_comp = b.component("WebCheckout");
    let route_paywall = b.stack_route("paywall", "/paywall", &[], paywall_comp, Presentation::Push);
    let route_web = b.stack_route("checkout", "/checkout", &[], web_comp, Presentation::Push);
    b.stack_route_surface(route_web, RouteSurface::Web);

    let open_paywall = b.action("open_paywall", &[], &[nav], move |e| {
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(route_paywall, 0);
        });
    });
    let (_, _, loc_ty) = {
        let (r_ty, e_ty) = b.router_types();
        let l_ty = b.location_type();
        (r_ty, e_ty, l_ty)
    };
    let on_nav = b.action("on_nav", &[("to", loc_ty)], &[nav, saved_entry, big_a], move |e| {
        let target = e.local();
        e.slot(nav)
            .param(0)
            .router_open()
            .set_local(target);
        e.get_local(target).router_top().store(saved_entry);
        e.text("").store(big_a);
        e.get_local(target).store(nav);
    });
    let fill_b = b.action("fill_b", &[], &[big_b], move |e| {
        e.text(&"b".repeat(64_000)).store(big_b);
    });
    b.handler(paywall_comp, "fill_b", &[], fill_b, &[]);

    let nav_entry = b.entry(on_nav, &[]);
    b.entry_on_event(nav_entry, Place::Client, "navigate");
    b.router_navigate(nav_entry);
    let entry = b.entry(open_paywall, &[]);
    b.entry_on_event(entry, Place::Client, "opened");
    let plan = Plan::load(b.finish(), &Provides::nothing()).expect("load query_and_size");

    let counts = Counts::new(&plan);
    let known = ready_known(&plan);
    let view = View {
        environment: ios_env(),
        ..View::default()
    };
    let trigger = Trigger::Event {
        name: "opened".to_owned(),
        fields: Vec::new(),
    };
    let begun = begin_on_platform(
        &plan,
        &counts,
        &known,
        &Held::default(),
        entry,
        &trigger,
        Side::Client,
        Moment(100),
        RecordId(21),
        None,
        Some("ios"),
    )
    .expect("begin");
    let started = step(
        &plan,
        begun.record,
        view,
        Event {
            now: Moment(100),
            side: Side::Client,
            plan: plan.name(),
            generation: 0,
            kind: EventKind::Start {
                entry,
                fields: Vec::new(),
            },
        },
    );
    let inst = started.record.stack()[0].instance;

    // Navigate deep-link `/checkout?code=welcome` -> retains entry in `saved_entry`,
    // shrinks `big_a`, preserves router watermark, and carries `query="code=welcome"`.
    let nav_res = step(
        &plan,
        started.record,
        started.view,
        Event {
            now: Moment(200),
            side: Side::Client,
            plan: plan.name(),
            generation: 0,
            kind: EventKind::Navigate {
                address: "/checkout?code=welcome".to_owned(),
            },
        },
    );
    assert!(
        nav_res.effects.contains(&Effect::OpenWebSurface {
            route: route_web,
            params: Vec::new(),
            query: "code=welcome".to_owned(),
            persisted_state: Vec::new(),
        }),
        "deep-link query must be preserved on OpenWebSurface: {:?}",
        nav_res.effects
    );
    assert!(
        Record::load(&plan, nav_res.record.save()).is_ok(),
        "saved record with retained entry must load because router next ID watermark is preserved"
    );

    // Intervening update fills `big_b` with 55_000 bytes (total ~55_000 <= MAX_STATE_SIZE=65536).
    let grown = step(
        &plan,
        nav_res.record,
        nav_res.view,
        Event {
            now: Moment(300),
            side: Side::Client,
            plan: plan.name(),
            generation: 0,
            kind: EventKind::Scene {
                instance: inst,
                path: Vec::new(),
                heard: nux_machine::Heard::Handler(primer_plan::HandlerId(0)),
                values: Vec::new(),
            },
        },
    );
    assert!(grown.record.ended().is_none());

    // Cancelling now would restore `big_a` (20_000 bytes) alongside `big_b` (55_000 bytes)
    // exceeding MAX_STATE_SIZE (65_536); admission must reject cleanly instead of producing
    // an unloadable record!
    let cancel_ev = Event {
        now: Moment(400),
        side: Side::Client,
        plan: plan.name(),
        generation: 0,
        kind: EventKind::WebSurfaceCancel,
    };
    assert!(
        !nux_machine::accepts(&plan, &grown.record, &grown.view, &cancel_ev),
        "oversized cancel must be rejected at admission"
    );
    let rejected = step(&plan, grown.record, grown.view, cancel_ev);
    assert!(rejected.effects.is_empty());
    assert!(Record::load(&plan, rejected.record.save()).is_ok());
}

#[test]
fn handoff_reworks_after_mutation_send_captures_settlement_rollback_and_holds_native_stack() {
    let mut b = Builder::new("app", "round3_handoff", 1);
    let ty_bool = b.boolean();
    let ty_text = b.text();
    let nav = b.router("nav");
    let (_, entry_ty) = b.router_types();
    let opt_entry_ty = b.optional(entry_ty);
    let saved_entry = b.slot("saved_entry", opt_entry_ty, |e| {
        e.none();
    });
    let flag = b.slot("flag", ty_bool, |e| {
        e.boolean(false);
    });
    b.slot_saved(flag);
    b.slot_persist(flag);
    let task_slot = b.slot("task_slot", ty_text, |e| {
        e.text("init");
    });
    b.slot_saved(task_slot);
    b.slot_persist(task_slot);

    let sync_shape = b.shape(&[("ok", ty_bool)]);
    let ext = b.declare_answered("sync_checkout", &[], Place::Server, sync_shape);
    let mut_id = b.mutation("sync_mut", sync_shape, primer_plan::Mode::Newest, None);
    let is_pending = b.derive("sync_pending", ty_bool, move |e| {
        e.mutation_pending(mut_id);
    });

    let paywall_comp = b.component("Paywall");
    let other_comp = b.component("OtherNative");
    let web_comp = b.component("WebCheckout");
    let route_paywall = b.stack_route("paywall", "/paywall", &[], paywall_comp, Presentation::Push);
    let route_other = b.stack_route("other", "/other", &[], other_comp, Presentation::Push);
    let route_web = b.stack_route("checkout", "/checkout", &[], web_comp, Presentation::Push);
    b.stack_route_surface(route_web, RouteSurface::Web);

    let open_paywall = b.action("open_paywall", &[], &[nav], move |e| {
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(route_paywall, 0);
        });
    });
    let go_web = b.action("go_web", &[], &[nav, flag], move |e| {
        e.boolean(true).store(flag);
        e.send_into(ext, mut_id, 0);
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(route_web, 0);
        });
    });
    // Same-step task triggered by `pending(sync_mut)` writes `task_slot` and
    // attempts to push `other` onto the held native stack.
    let on_pending = b.action("on_pending", &[], &[nav, task_slot], move |e| {
        e.text("from_task").store(task_slot);
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(route_other, 0);
        });
    });
    b.task(
        "watch_pending",
        move |e| {
            e.derive(is_pending);
        },
        primer_plan::TaskSchedule::Change,
        on_pending,
    );
    b.handler(paywall_comp, "buy", &[], go_web, &[]);

    let entry = b.entry(open_paywall, &[]);
    b.entry_on_event(entry, Place::Client, "opened");
    let provides = Provides::nothing().performing([("sync_checkout", Place::Server)]);
    let plan = Plan::load(b.finish(), &provides).expect("load round3_handoff");

    let counts = Counts::new(&plan);
    let known = ready_known(&plan);
    let view = View {
        environment: ios_env(),
        ..View::default()
    };
    let trigger = Trigger::Event {
        name: "opened".to_owned(),
        fields: Vec::new(),
    };
    let begun = begin_on_platform(
        &plan,
        &counts,
        &known,
        &Held::default(),
        entry,
        &trigger,
        Side::Client,
        Moment(100),
        RecordId(31),
        None,
        Some("ios"),
    )
    .expect("begin");
    let started = step(
        &plan,
        begun.record,
        view,
        Event {
            now: Moment(100),
            side: Side::Client,
            plan: plan.name(),
            generation: 0,
            kind: EventKind::Start {
                entry,
                fields: Vec::new(),
            },
        },
    );
    let paywall_inst = started.record.stack()[0].instance;

    let handoff = step(
        &plan,
        started.record,
        started.view,
        Event {
            now: Moment(200),
            side: Side::Client,
            plan: plan.name(),
            generation: 0,
            kind: EventKind::Scene {
                instance: paywall_inst,
                path: Vec::new(),
                heard: nux_machine::Heard::Handler(primer_plan::HandlerId(0)),
                values: Vec::new(),
            },
        },
    );
    assert!(handoff.record.ended().is_none());
    assert!(handoff.record.web_surface_waiting().is_some());
    // Native stack must stay held at `[paywall]` (not replaced by `other`).
    assert_eq!(handoff.record.stack().len(), 1);
    assert_eq!(handoff.record.stack()[0].shown, nux_machine::Shown::Entry(route_paywall));
    // `pending(sync_mut)` settled after `apply`, firing `on_pending` in the
    // same step and carrying `task_slot = "from_task"` in `OpenWebSurface`.
    assert!(
        handoff.effects.contains(&Effect::OpenWebSurface {
            route: route_web,
            params: Vec::new(),
            query: String::new(),
            persisted_state: vec![
                (flag, Value::Bool(true)),
                (task_slot, Value::Text("from_task".to_owned())),
            ],
        }),
        "expected OpenWebSurface with settled task_slot, got: {:?}",
        handoff.effects
    );

    // Crafted checkpoint carrying a rollback entry ID >= router watermark must fail load.
    let mut forged = handoff.record.save();
    let bad_entry = Value::Record(vec![
        Value::number(999.0).expect("num"),
        Value::number(0.0).expect("num"),
        Value::List(Vec::new()),
        Value::Text(String::new()),
    ]);
    if let Some(wait) = forged.web_wait.as_mut() {
        wait.rollback_slots.push(nux_machine::WebRollbackSlot {
            slot: saved_entry,
            before: Value::Some(Box::new(bad_entry)),
            after: Value::None,
        });
    }
    assert!(
        Record::load(&plan, forged).is_err(),
        "crafted rollback_slots with entry id >= router watermark must be rejected"
    );

    // Cancelling rolls back BOTH the handoff action's `flag` AND the same-step
    // settlement task's `task_slot`.
    let cancelled = step(
        &plan,
        handoff.record,
        handoff.view,
        Event {
            now: Moment(300),
            side: Side::Client,
            plan: plan.name(),
            generation: 0,
            kind: EventKind::WebSurfaceCancel,
        },
    );
    assert!(cancelled.record.web_surface_waiting().is_none());
    let saved = cancelled.record.save();
    assert_eq!(saved.slots[flag.0 as usize], Value::Bool(false));
    assert_eq!(saved.slots[task_slot.0 as usize], Value::Text("init".to_owned()));
}
