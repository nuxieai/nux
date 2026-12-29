//! Stillwater's source and the shipped library texts read with no
//! refusal, into the declarations they are written to hold.

mod common;

use common::{clean, span, tree};
use primer_compile::syntax::{Declaration, Does, File, Member, Node, Runs, Side, TypeKind};

const MAIN: &str = include_str!("../fixtures/stillwater/main.pr");
const PAYWALL: &str = include_str!("../fixtures/stillwater/paywall.pr");
const PLAN_CARD: &str = include_str!("../fixtures/stillwater/plan-card.pr");
const SCREENS: &str = include_str!("../fixtures/stillwater/screens.pr");
const DONE: &str = include_str!("../fixtures/stillwater/done.pr");
const TESTS: &str = include_str!("../fixtures/stillwater/main.test.pr");

/// A library the compiler ships, by the path a `use` names it with.
fn shipped(path: &str) -> &'static str {
    primer_compile::library(path).unwrap_or_else(|| panic!("no library {path}"))
}

fn names(file: &File) -> Vec<&str> {
    file.declarations
        .iter()
        .map(|declaration| match declaration {
            Declaration::Component(declared) => declared.name.text.as_str(),
            Declaration::Shape(declared) => declared.name.text.as_str(),
            Declaration::Enum(declared) => declared.name.text.as_str(),
            Declaration::TypeAlias(declared) => declared.name.text.as_str(),
            Declaration::Resource(declared) => declared.name.text.as_str(),
            Declaration::Send(declared) => declared.name.text.as_str(),
            Declaration::Function(declared) => declared.name.text.as_str(),
            Declaration::Operation(declared) => declared.name.text.as_str(),
            Declaration::Derive(declared) => declared.name.text.as_str(),
            Declaration::Style(declared) => declared.name.text.as_str(),
            Declaration::Event(declared) => declared.name.text.as_str(),
            Declaration::Theme(_) => "theme",
            Declaration::Font(_) => "font",
            Declaration::Keyframes(declared) => declared.name.text.as_str(),
            Declaration::Haptic(declared) => declared.name.text.as_str(),
            Declaration::Tag(declared) => declared.name.text.as_str(),
        })
        .collect()
}

/// What each `use` brings in, and from where.
fn uses(file: &File) -> Vec<(Vec<&str>, &str)> {
    file.uses
        .iter()
        .map(|declared| (declared.names.iter().map(|name| name.name.text.as_str()).collect(), declared.from.text.as_str()))
        .collect()
}

/// The ids of a view's elements, in the order written.
fn ids(nodes: &[Node], into: &mut Vec<String>) {
    for node in nodes {
        match node {
            Node::Element(element) => {
                for attribute in &element.attributes {
                    if attribute.name.text == "id" {
                        into.push(tree(&attribute.value));
                    }
                }
                ids(&element.children, into);
            }
            Node::If { then, otherwise, .. } | Node::IfCase { then, otherwise, .. } => {
                ids(then, into);
                ids(otherwise.as_ref().map_or(&[][..], |branch| branch.nodes.as_slice()), into);
            }
            Node::For { body, .. } => ids(body, into),
            Node::Match { cases, .. } => cases.iter().for_each(|case| ids(&case.nodes, into)),
        }
    }
}

fn view_ids(file: &File, component: &str) -> Vec<String> {
    let mut found = Vec::new();
    for declaration in &file.declarations {
        let Declaration::Component(declared) = declaration else { continue };
        if declared.name.text != component {
            continue;
        }
        for member in &declared.members {
            if let Member::View { nodes, .. } = member {
                ids(nodes, &mut found);
            }
        }
    }
    found
}

#[test]
fn stillwater_root_reads_into_its_declarations() {
    let file = clean(MAIN);
    assert_eq!(uses(&file), [
        (vec!["product", "purchase", "restore", "Purchase"], "nux/store"),
        (vec!["customer", "access", "track"], "nuxie/person"),
        (vec!["assigned", "exposed"], "nuxie/experiments"),
        (vec!["Paywall", "Choice"], "paywall"),
        (vec!["Offer", "Thanks"], "screens"),
        (vec!["Done"], "done"),
        (vec!["app"], "nux/app"),
    ]);
    assert_eq!(names(&file), ["onboarding_completed", "Customer", "Stillwater"]);
    let Some(Declaration::Component(root)) = file.declarations.get(2) else { panic!() };
    let kinds: Vec<String> = root
        .members
        .iter()
        .map(|member| match member {
            Member::Props { .. } => "props".to_string(),
            Member::State(declared) => format!("state {}", declared.name.text),
            Member::Derive(declared) => format!("derive {}", declared.name.text),
            Member::Action(declared) => format!("action {}", declared.name.text),
            Member::View { .. } => "view".to_string(),
            Member::Table(_) => "routes".to_string(),
            Member::Goal(_) => "goal".to_string(),
            Member::Hearing(declared) => format!("on {}", declared.event.text),
            Member::Task(declared) => format!("task {}", declared.name.text),
            Member::Test(declared) => format!("test {}", declared.name.text),
            Member::Mutation(declared) => format!("mutation {}", declared.name.text),
            Member::Asked(declared) => format!("resource {}", declared.name.text),
            Member::Animator(_) => "animator".to_string(),
            Member::Slot { .. } => "slot".to_string(),
            Member::Resource(_) | Member::Send(_) => "library".to_string(),
        })
        .collect();
    assert_eq!(kinds, [
        "resource who",
        "resource pro",
        "resource annual_product",
        "resource monthly_product",
        "resource offer_product",
        "state plan",
        "state asked",
        "state offer_due",
        "state ready",
        "state offer_ahead",
        "state offer_live",
        "state purchase_failed",
        "mutation bought",
        "resource headline",
        "derive headline_text",
        "derive chosen",
        "derive yearly",
        "derive monthly_choice",
        "derive offer_choice",
        "derive offered",
        "on onboarding_completed",
        "action start",
        "task begin",
        "action decide",
        "action choose",
        "action buy",
        "action buy_offer",
        "action restore_purchases",
        "action purchased",
        "action close",
        "task offer_missed",
        "task offer_starts",
        "action skip_offer",
        "action begin_offer",
        "task offer_ends",
        "action end_offer",
        "task offer_time",
        "task evening_offer",
        "task offer_lapses",
        "action offer_ready",
        "action show_offer",
        "action give_up",
        "action decline",
        "action finish",
        "view",
    ]);

    // Each product is one read of `product`, on a line of its own.
    let Some(Member::Asked(annual)) = root.members.get(2) else { panic!() };
    assert_eq!(annual.span, span(24, 3, 24, 87));
    assert_eq!(tree(&annual.call), "(call product ios=\"stillwater.pro.yearly\" android=\"pro:yearly\")");

    // The routes, in the table at the top of the file.
    let [table] = file.tables.as_slice() else { panic!("one table") };
    assert_eq!(table.name.text, "nav");
    let paths: Vec<(&str, &str)> = table.rows.iter().map(|row| (row.name.text.as_str(), row.path.text.as_str())).collect();
    assert_eq!(paths, [("paywall", "/paywall"), ("offer", "/offer"), ("thanks", "/thanks"), ("done", "/done")]);

    // The root's view: the stack, each route's row a component and how it
    // is presented.
    let Some(Member::View { nodes, .. }) = root.members.last() else { panic!("the view last") };
    let [Node::For { body, .. }] = nodes.as_slice() else { panic!("one `for`") };
    let rows: Vec<(String, &str, Option<String>, usize)> = body
        .iter()
        .map(|page| {
            let Node::If { condition, then, otherwise: None, .. } = page else { panic!("a line for each page: {page:?}") };
            let [Node::Element(row)] = then.as_slice() else { panic!("one row") };
            let presentation = row.attributes.iter().find(|attribute| attribute.name.text == "presentation").map(|attribute| tree(&attribute.value));
            (tree(condition), row.tag.text.as_str(), presentation, row.arguments.as_ref().map_or(0, Vec::len))
        })
        .collect();
    let page = |route: &str| format!("(== (. e name) {route:?})");
    assert_eq!(rows, [
        (page("paywall"), "Paywall", Some("\"sheet\"".to_string()), 9),
        (page("offer"), "Offer", Some("\"sheet\"".to_string()), 4),
        (page("thanks"), "Thanks", Some("\"sheet\"".to_string()), 1),
        (page("done"), "Done", None, 1),
    ]);

    for (at, hour) in [(30, 20), (31, 18), (34, 20), (36, 18)] {
        let Some(Member::Task(task)) = root.members.get(at) else { panic!("{at}") };
        let runs = task.schedule.as_ref().map(|schedule| schedule.runs);
        assert!(matches!(runs, Some(Runs::AfterNext { time, .. }) if (time.hour, time.minute) == (hour, 0)), "{at}");
    }
    let Some(Member::Task(evening)) = root.members.get(37) else { panic!() };
    assert_eq!(evening.when.as_ref().map(tree).as_deref(), Some("ready"));
    assert!(matches!(evening.schedule.as_ref().map(|schedule| schedule.runs), Some(Runs::Change)));
    let Some(Member::Task(lapses)) = root.members.get(38) else { panic!() };
    assert_eq!(lapses.when.as_ref().map(tree).as_deref(), Some("(and ready (not (. app open)))"));
    assert!(matches!(lapses.schedule.as_ref().map(|schedule| schedule.runs), Some(Runs::After(length)) if length.count == 6));

}

/// Stillwater's test file reads into its tests, and nothing else.
#[test]
fn stillwater_test_file_reads_into_its_tests() {
    let file = clean(TESTS);
    assert!(file.uses.is_empty() && file.declarations.is_empty());
    let names: Vec<&str> = file.tests.iter().map(|test| test.name.text.as_str()).collect();
    assert_eq!(names, [
        "the offer waits for her to come back",
        "an offer nobody came back for is given up",
        "she already paid on her tablet",
        "she buys the plan chosen when the paywall opens",
        "a purchase that does not go through says so",
        "a busy buy button takes no press",
        "the trial's terms open and close",
        "the evening offer joins the plans while she looks",
        "the evening offer leaves when it ends",
        "an offer missed while she was away is skipped",
        "an offer she comes back to in time leaves at 20:00",
        "a paywall first opened after 18:00 has no offer tonight",
        "a new person with no plan yet sees the paywall",
        "the paywall waits for her answers",
        "someone who paid is shown nothing, though her answers come late",
        "the paywall waits for the store's answer",
        "the start still decides when the store fails",
    ]);
    let first = &file.tests[0];
    assert_eq!(first.steps.len(), 18);
    assert!(matches!(&first.steps[1].does, Does::Given { .. }));
    assert!(matches!(&first.steps[2].does, Does::Given { .. }));
    assert!(matches!(&first.steps[8].does, Does::ExpectText { target, .. } if target.id.text == "title"));
    assert!(matches!(first.steps[12].does, Does::ExpectRoute(None)));
    assert!(matches!(first.steps[13].does, Does::ExpectHeld(held) if held.side == Side::Server));
}

#[test]
fn stillwater_components_carry_the_ids_of_the_hand_built_objects() {
    let paywall = clean(PAYWALL);
    assert_eq!(uses(&paywall), [(vec!["Product"], "nux/store"), (vec!["PlanCard"], "plan-card")]);
    assert_eq!(names(&paywall), ["Choice", "theme", "Mark", "Title", "Buy", "BuyLabel", "Note", "Link", "LinkLabel", "Paywall"]);
    assert_eq!(view_ids(&paywall, "Paywall"), [
        "\"header\"",
        "\"title\"",
        "\"page\"",
        "\"buy\"",
        "\"error\"",
        "\"footer\"",
        "\"close\"",
        "\"restore\"",
        "\"details\"",
        "\"terms\""
    ]);
    let card = clean(PLAN_CARD);
    assert!(uses(&card).is_empty());
    assert_eq!(names(&card), ["Card", "Radio", "CardText", "PlanCard"]);
    assert_eq!(view_ids(&card, "PlanCard"), ["\"price\""]);
    let screens = clean(SCREENS);
    assert_eq!(names(&screens), ["Offer", "Thanks"]);
    assert_eq!(view_ids(&screens, "Offer"), ["\"price\"", "\"buy\"", "\"close\""]);
    assert_eq!(view_ids(&screens, "Thanks"), ["\"close\""]);
    let done = clean(DONE);
    assert_eq!(view_ids(&done, "Done"), ["\"close\""]);
}

#[test]
fn the_library_texts_read_into_their_declarations() {
    let store = clean(shipped("nux/store"));
    assert_eq!(
        names(&store),
        [
            "Product",
            "Purchase",
            primer_compile::library::REVIEW_OUTCOME_SHAPE,
            primer_compile::library::STORE_SHEET_OUTCOME_SHAPE,
            "product",
            "purchase",
            "restore",
            primer_compile::library::REQUEST_REVIEW.1,
            primer_compile::library::MANAGE_SUBSCRIPTIONS.1,
            primer_compile::library::REDEEM_OFFER_CODE.1,
        ]
    );
    fn need_texts(clause: &primer_compile::syntax::NeedsClause) -> Vec<&str> {
        clause.items.iter().map(|entry| entry.pattern.as_str()).collect()
    }
    for index in [5, 6] {
        let Some(Declaration::Send(send)) = store.declarations.get(index) else { panic!() };
        assert!(send.place.is_none());
        assert_eq!(need_texts(&send.needs), ["ui", "client"]);
        assert!(matches!(send.answer.as_ref().map(|answer| &answer.kind), Some(TypeKind::Named(name)) if name == "Purchase"));
    }
    let Some(Declaration::Send(review)) = store.declarations.get(7) else { panic!() };
    assert!(review.place.is_none());
    assert_eq!(need_texts(&review.needs), ["ui", "client"]);
    assert!(matches!(review.answer.as_ref().map(|answer| &answer.kind), Some(TypeKind::Named(name)) if name == primer_compile::library::REVIEW_OUTCOME_SHAPE));
    for index in [8, 9] {
        let Some(Declaration::Send(sheet)) = store.declarations.get(index) else { panic!() };
        assert!(sheet.place.is_none());
        assert_eq!(need_texts(&sheet.needs), ["ui", "client"]);
        assert!(matches!(sheet.answer.as_ref().map(|answer| &answer.kind), Some(TypeKind::Named(name)) if name == primer_compile::library::STORE_SHEET_OUTCOME_SHAPE));
    }

    let person = clean(shipped("nuxie/person"));
    assert_eq!(names(&person), ["last_seen", "away", "customer", "access", "count", "sum", "last", "track", "update_customer", "unset_customer"]);
    for index in [4, 5, 6] {
        let Some(Declaration::Send(source)) = person.declarations.get(index) else { panic!() };
        assert!(source.source);
        assert!(source.place.is_none());
        assert_eq!(need_texts(&source.needs), ["cloud"]);
    }
    for index in [8, 9] {
        let Some(Declaration::Send(send)) = person.declarations.get(index) else { panic!() };
        assert!(!send.source);
        assert!(send.place.is_none());
        assert_eq!(need_texts(&send.needs), ["cloud"]);
        assert!(send.answer.is_none());
    }

    let segments = clean(shipped("nuxie/segments"));
    assert_eq!(names(&segments), ["in_segment"]);

    let experiments = clean(shipped("nuxie/experiments"));
    assert_eq!(names(&experiments), ["assigned", "exposed"]);

    let app = clean(shipped("nux/app"));
    assert_eq!(
        names(&app),
        [
            "App",
            "Device",
            primer_compile::library::PERMISSION_STATUS_SHAPE,
            primer_compile::library::LIMITED_PERMISSION_STATUS_SHAPE,
            primer_compile::library::LOCATION_PERMISSION_STATUS_SHAPE,
            primer_compile::library::APP_SETTINGS_OUTCOME_SHAPE,
            "app",
            "device",
            "app_opened",
            "app_installed",
            "app_updated",
            "app_backgrounded",
            "navigate",
            primer_compile::library::NOTIFICATION_STATUS.1,
            primer_compile::library::REQUEST_NOTIFICATION_PERMISSION.1,
            primer_compile::library::TRACKING_STATUS.1,
            primer_compile::library::REQUEST_TRACKING_PERMISSION.1,
            primer_compile::library::CAMERA_STATUS.1,
            primer_compile::library::REQUEST_CAMERA_PERMISSION.1,
            primer_compile::library::MICROPHONE_STATUS.1,
            primer_compile::library::REQUEST_MICROPHONE_PERMISSION.1,
            primer_compile::library::PHOTOS_STATUS.1,
            primer_compile::library::REQUEST_PHOTOS_PERMISSION.1,
            primer_compile::library::PHOTOS_ADD_ONLY_STATUS.1,
            primer_compile::library::REQUEST_PHOTOS_ADD_ONLY_PERMISSION.1,
            primer_compile::library::LOCATION_STATUS.1,
            primer_compile::library::REQUEST_LOCATION_PERMISSION.1,
            primer_compile::library::REQUEST_BACKGROUND_LOCATION_PERMISSION.1,
            primer_compile::library::CONTACTS_STATUS.1,
            primer_compile::library::REQUEST_CONTACTS_PERMISSION.1,
            primer_compile::library::CALENDAR_STATUS.1,
            primer_compile::library::REQUEST_CALENDAR_PERMISSION.1,
            primer_compile::library::REMINDERS_STATUS.1,
            primer_compile::library::REQUEST_REMINDERS_PERMISSION.1,
            primer_compile::library::BLUETOOTH_STATUS.1,
            primer_compile::library::REQUEST_BLUETOOTH_PERMISSION.1,
            primer_compile::library::MOTION_STATUS.1,
            primer_compile::library::REQUEST_MOTION_PERMISSION.1,
            primer_compile::library::LOCAL_NETWORK_STATUS.1,
            primer_compile::library::REQUEST_LOCAL_NETWORK_PERMISSION.1,
            primer_compile::library::SPEECH_RECOGNITION_STATUS.1,
            primer_compile::library::REQUEST_SPEECH_RECOGNITION_PERMISSION.1,
            primer_compile::library::SCREEN_TIME_STATUS.1,
            primer_compile::library::REQUEST_SCREEN_TIME_PERMISSION.1,
            primer_compile::library::EXACT_ALARM_STATUS.1,
            primer_compile::library::REQUEST_EXACT_ALARM_PERMISSION.1,
            primer_compile::library::BATTERY_OPTIMIZATION_STATUS.1,
            primer_compile::library::REQUEST_IGNORE_BATTERY_OPTIMIZATIONS.1,
            primer_compile::library::USAGE_ACCESS_STATUS.1,
            primer_compile::library::REQUEST_USAGE_ACCESS_PERMISSION.1,
            primer_compile::library::OVERLAY_STATUS.1,
            primer_compile::library::REQUEST_OVERLAY_PERMISSION.1,
            primer_compile::library::OPEN_LINK.1,
            primer_compile::library::OPEN_APP_SETTINGS.1,
        ]
    );
    let Some(Declaration::Resource(app_res)) = app.declarations.get(6) else { panic!() };
    assert!(app_res.place.is_none());
    assert!(app_res.needs.is_empty());
    let Some(Declaration::Resource(device)) = app.declarations.get(7) else { panic!() };
    assert!(device.place.is_none());
    assert_eq!(need_texts(&device.needs), ["device"]);
    for (index, is_source, expected_needs) in [
        (13, true, vec!["device"]),
        (14, false, vec!["ui", "device"]),
        (15, true, vec!["device"]),
        (16, false, vec!["ui", "device"]),
    ] {
        let Some(Declaration::Send(call)) = app.declarations.get(index) else { panic!() };
        assert_eq!(call.source, is_source);
        assert!(call.place.is_none());
        assert_eq!(need_texts(&call.needs), expected_needs);
        assert!(matches!(
            call.answer.as_ref().map(|answer| &answer.kind),
            Some(TypeKind::Named(name)) if name == primer_compile::library::PERMISSION_STATUS_SHAPE
        ));
    }

    let responses = clean(shipped("nuxie/responses"));
    assert_eq!(names(&responses), ["submit", "response"]);
    let Some(Declaration::Send(submit)) = responses.declarations.first() else { panic!() };
    assert!(submit.place.is_none());
    assert_eq!(need_texts(&submit.needs), ["cloud"]);
    assert!(submit.answer.is_none());
    let Some(Declaration::Send(response)) = responses.declarations.get(1) else { panic!() };
    assert!(response.place.is_none());
    assert_eq!(need_texts(&response.needs), ["cloud"]);
    assert!(response.answer.is_none());

    let records = clean(shipped("nuxie/records"));
    assert_eq!(names(&records), ["publicRecords", "publicRecord", "customerRecords", "customerRecord"]);
    for (decl, expected_cap) in records.declarations.iter().zip([
        "records.public.<type_handle>",
        "records.public.<type_handle>",
        "records.customer.<type_handle>",
        "records.customer.<type_handle>",
    ]) {
        let Declaration::Send(source) = decl else { panic!() };
        assert!(source.source);
        assert!(source.place.is_none());
        assert!(source.answer.is_none());
        assert_eq!(need_texts(&source.needs), ["cloud", expected_cap]);
    }

    let realtime = clean(shipped("nuxie/realtime"));
    assert_eq!(names(&realtime), ["watchTopic"]);
    let Some(Declaration::Send(watch)) = realtime.declarations.first() else { panic!() };
    assert!(watch.source);
    assert!(watch.place.is_none());
    assert!(watch.answer.is_some());
    assert_eq!(need_texts(&watch.needs), ["cloud", "realtime.<tool>.<topic>"]);

    let messages = clean(shipped("nuxie/messages"));
    assert_eq!(names(&messages), ["push", "email", "sms"]);
    for decl in &messages.declarations {
        let Declaration::Send(send) = decl else { panic!() };
        assert!(send.place.is_none());
        assert_eq!(need_texts(&send.needs), ["cloud"]);
        assert!(send.answer.is_none());
        assert!(!send.source);
    }
}
