//! The steps beneath a `send server` line, compiled: the connector
//! fixture's (`fixtures/connector`), whose `book_call` makes a contact and
//! tells sales in its steps, and whose tests are in its test file,
//! `main.test.pr`. The Experience plan a phone loads holds
//! `book_call` as any `send server` with an answer type and nothing of its
//! steps; the server program answers it with the same parameters and
//! answer shape; and steps change nothing about where the Experience runs.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_compile::{Header, TestKind, compile, compile_with_server, compile_with_tests};
use primer_plan::{AnsweredBy, Place, Plan, PlanKind, RowId, TypeId, TypeKind};

const CONNECTOR: [(&str, &str); 3] = [
    ("main.pr", include_str!("../fixtures/connector/main.pr")),
    ("main.test.pr", include_str!("../fixtures/connector/main.test.pr")),
    ("crm.pr", include_str!("../fixtures/connector/crm.pr")),
];

const HEADER: Header<'static> = Header { app: "app", experience: "connector", version: 1 };

/// The fixture with no steps beneath `book_call` and no test that starts
/// with `call`: `book_call` a `send server` with an answer type and nothing
/// more. Its root's file, then its test file.
fn without_steps() -> (String, String) {
    let main = CONNECTOR[0].1;
    let steps = "  let contact = create_contact(email=email, source=\"coach_offer\")\n  post_message(channel=\"#sales\", text=`New coach call: ${contact.id}`)\n  contact\n";
    assert_eq!(main.matches(steps).count(), 1, "the fixture's steps are as this test writes them");
    let main = main.replacen(steps, "", 1);
    let tests = CONNECTOR[1].1;
    let first = tests.find("\ntest \"booking makes the contact").expect("a test that starts with `call`");
    (main, tests[..first].to_string())
}

/// A type of a plan as text, through every type it reaches and by names,
/// never by a row number of the plan, so types of two plans can be
/// compared: a shape by its fields' names, an enum by its values' names.
fn spelled(plan: &Plan, ty: TypeId) -> String {
    let t = plan.tables();
    match t.types.get(ty.index()) {
        Some(TypeKind::Shape { fields, .. }) => {
            let fields: Vec<String> = fields
                .iter()
                .filter_map(|field| t.fields.get(field.index()))
                .map(|field| format!("{}: {}", t.string(field.name).unwrap_or("?"), spelled(plan, field.ty)))
                .collect();
            format!("{{{}}}", fields.join(", "))
        }
        Some(TypeKind::List(inner)) => format!("[{}]", spelled(plan, *inner)),
        Some(TypeKind::Optional(inner)) => format!("{}?", spelled(plan, *inner)),
        Some(TypeKind::Enum { values }) => {
            let values: Vec<&str> =
                values.iter().filter_map(|value| t.enum_values.get(value.index())).map(|value| t.string(value.name).unwrap_or("?")).collect();
            format!("enum({})", values.join(" "))
        }
        Some(TypeKind::TaggedEnum { variants }) => {
            let variants: Vec<String> = variants
                .iter()
                .filter_map(|vid| t.variants.get(vid.index()))
                .map(|variant| {
                    let name = t.string(variant.name).unwrap_or("?");
                    let fields: Vec<String> = variant
                        .fields
                        .iter()
                        .filter_map(|fid| t.variant_fields.get(fid.index()))
                        .map(|f| format!("{}: {}", t.string(f.name).unwrap_or("?"), spelled(plan, f.ty)))
                        .collect();
                    if fields.is_empty() {
                        name.to_owned()
                    } else {
                        format!("{name}({})", fields.join(", "))
                    }
                })
                .collect();
            format!("tagged_enum({})", variants.join(" | "))
        }
        Some(TypeKind::Map { key, value }) => format!("map({} -> {})", spelled(plan, *key), spelled(plan, *value)),
        Some(kind @ (TypeKind::Number | TypeKind::Boolean | TypeKind::Text | TypeKind::Duration | TypeKind::Moment)) => format!("{kind:?}"),
        None => "?".to_owned(),
    }
}

/// The Experience plan holds `book_call` and nothing its steps do: no row
/// of `create_contact` or `post_message`, no `#sales`, no `coach_offer`.
/// `book_call`'s row holds its name, its place, its parameters, its
/// answer type, and that its steps answer it.
#[test]
fn the_experience_plan_holds_no_step() {
    let (plan, _, _) = compile_with_server(&CONNECTOR, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&CONNECTOR)));
    let dump = plan.dump();
    for word in ["create_contact", "post_message", "#sales", "coach_offer", "New coach call"] {
        assert!(!dump.contains(word), "the Experience plan holds `{word}`:\n{dump}");
    }
    let t = plan.tables();
    let rows: Vec<String> = t
        .externs
        .iter()
        .map(|row| {
            let answer = row.answer.map_or_else(|| "none".to_owned(), |answer| spelled(&plan, answer));
            format!(
                "{} {:?} {} {} source={} by={:?}",
                t.string(row.name).unwrap_or("?"),
                row.place,
                spelled(&plan, row.params),
                answer,
                row.source,
                row.by
            )
        })
        .collect();
    assert_eq!(rows, ["book_call Server {email: Text} {id: Text} source=false by=Steps"]);
}

/// Steps and tests that start with `call` change nothing in the Experience
/// plan but who answers `book_call`: the fixture's plan is the plan of the
/// same folder with no steps beneath `book_call` and no such test, row for
/// row, but for `book_call`'s row saying its steps answer it, so where each
/// part runs and whether it needs the server are what they were.
#[test]
fn steps_leave_the_experience_plan_as_it_was() {
    let (with, _, _) = compile_with_server(&CONNECTOR, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&CONNECTOR)));
    let (main, tests) = without_steps();
    let files = [("main.pr", main.as_str()), ("main.test.pr", tests.as_str()), CONNECTOR[2]];
    let (without, server, tests) = compile_with_server(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let dump = with.dump();
    assert_eq!(dump.matches(" by=").count(), 1, "{dump}");
    let marked = dump.lines().find(|line| line.contains(" by=")).expect("a row by steps");
    assert!(marked.starts_with("extern ") && marked.contains(" place=server ") && marked.ends_with(" by=steps"), "{dump}");
    assert_eq!(dump.replacen(" by=steps", "", 1), without.dump());
    assert!(!without.dump().contains(" by="), "{}", without.dump());
    assert!(server.is_none(), "a folder with no steps has no server program");
    assert!(tests.iter().all(|test| test.kind == TestKind::Component));
    // `compile` and `compile_with_tests` write the same plan as
    // `compile_with_server`.
    assert_eq!(compile(&CONNECTOR, "main", &HEADER).map(|plan| plan.dump()).ok(), Some(with.dump()));
    assert_eq!(compile_with_tests(&CONNECTOR, "main", &HEADER).map(|(plan, _)| plan.dump()).ok(), Some(with.dump()));
}

/// The server program answers `book_call` from one entry, which starts
/// on the server; its parameters and answer shape are those of the
/// Experience plan's row for `book_call`.
#[test]
fn the_server_program_answers_the_send_the_experience_plan_names() {
    let (plan, server, tests) = compile_with_server(&CONNECTOR, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&CONNECTOR)));
    let server = server.expect("a server program");
    let s = server.tables();
    assert_eq!(s.header.kind, PlanKind::Server);
    let answering: Vec<_> = s.entries.iter().filter_map(|entry| Some((entry, entry.answers.as_ref()?))).collect();
    assert_eq!(answering.len(), 1, "one entry answers a send");
    let (entry, answers) = answering[0];
    assert_eq!(entry.starts, Place::Server);
    assert_eq!(s.string(answers.send), Some("book_call"));
    let t = plan.tables();
    let row = t.externs.iter().find(|row| t.string(row.name) == Some("book_call")).expect("`book_call`'s row");
    let action = s.actions.get(entry.action.index()).expect("the entry's action");
    assert_eq!(spelled(&server, action.params), spelled(&plan, row.params), "the entry's action takes the send's parameters");
    assert_eq!(answers.answer.map(|ty| spelled(&server, ty)), row.answer.map(|ty| spelled(&plan, ty)), "the same answer shape");
    // The server program holds what the steps do.
    let dump = server.dump();
    for word in ["create_contact", "post_message", "#sales", "coach_offer"] {
        assert!(dump.contains(word), "the server program holds `{word}`");
    }
    // The test file's two tests that play a person, then its two that
    // start with `call`, in order.
    let kinds: Vec<String> = tests
        .iter()
        .map(|test| match &test.kind {
            TestKind::Component => format!("component {}", test.name),
            TestKind::Take => format!("take {}", test.name),
            TestKind::Call { send, .. } => format!("call {send} in {}: {}", test.file, test.name),
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "component a tap books once",
            "component offline says so and can be tried again",
            "call book_call in main.test.pr: booking makes the contact, then tells sales",
            "call book_call in main.test.pr: no contact, no message",
        ]
    );
}

/// `warm` answers with a mood, `enum<"calm", "busy">`, and nobody on the
/// phone calls it: the server program writes its steps before `book`'s and
/// numbers the mood first, the tier, `enum<"gold", "silver", "bronze">`,
/// after it, while the Experience plan never reads the mood and numbers the
/// tier first. `book` takes a tier and an optional one and answers with a
/// tier in a record in a list.
const TIERS: &str = "\
event client started()

shape Weather
  mood: enum<\"calm\", \"busy\">

shape Seat
  tier: enum<\"gold\", \"silver\", \"bronze\">
  row: number

shape Booking
  seats: Seat[]
  upgrade: option<enum<\"gold\", \"silver\", \"bronze\">>

send warm(m: enum<\"calm\", \"busy\">): Weather  needs server
  Weather(mood=m)


send book(tier: enum<\"gold\", \"silver\", \"bronze\">, upgrade: option<enum<\"gold\", \"silver\", \"bronze\">>): Booking  needs server
  Booking(seats=[Seat(tier=tier, row=1)], upgrade=upgrade)

component App
  mutation booked: Booking

  on started
    start

  action start
    send booked = book(tier=\"silver\", upgrade=some(\"bronze\"))
";

/// The two plans give the tier other numbers, and `book`'s entry still takes
/// the parameters and gives the answer the Experience plan's row names: the
/// same shapes, the same field names, the same enum values in the same
/// order. Both plans are of the same app, Experience and version.
#[test]
fn the_entry_and_the_row_agree_by_shape_and_names_when_their_numbers_differ() {
    let files = [("main.pr", TIERS)];
    let (plan, server, _) = compile_with_server(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let server = server.expect("a server program");
    let (t, s) = (plan.tables(), server.tables());
    let row = t.externs.iter().find(|row| t.string(row.name) == Some("book")).expect("`book`'s row");
    let entry = s.entries.iter().find(|entry| entry.answers.is_some_and(|answers| s.string(answers.send) == Some("book"))).expect("`book`'s entry");
    let action = s.actions.get(entry.action.index()).expect("the entry's action");
    let tier = |plan: &Plan, params: TypeId| plan.tables().fields_of(params).expect("parameters")[0].ty;
    assert_ne!(tier(&plan, row.params), tier(&server, action.params), "the two plans number the tier alike");
    assert_eq!(spelled(&server, action.params), "{tier: enum(gold silver bronze), upgrade: enum(gold silver bronze)?}");
    assert_eq!(spelled(&server, action.params), spelled(&plan, row.params));
    assert_eq!(
        entry.answers.and_then(|answers| answers.answer).map(|ty| spelled(&server, ty)),
        row.answer.map(|ty| spelled(&plan, ty)),
        "the same answer shape"
    );
    let header = |plan: &Plan| {
        let t = plan.tables();
        (t.header.level, t.string(t.header.app).map(str::to_owned), t.string(t.header.experience).map(str::to_owned), t.header.version)
    };
    assert_eq!(header(&server), header(&plan), "one app, Experience and version");
}

/// A root that does nothing the tests below look at.
const ROOT: &str = "event client started()\n\ncomponent App\n  on started\n    leave\n  action leave\n    exit\n";

const DONE: &str = "shape Done\n  ok: boolean\n";

/// What compiling `files` refuses, each as its id, its file, the name at
/// its place and its message.
fn refusals_of(files: &[(&str, &str)]) -> Vec<(String, String, String, String)> {
    let refused = match compile_with_server(files, "main", &HEADER) {
        Ok(_) => panic!("expected refusals, and the plans were written"),
        Err(refused) => refused,
    };
    assert!(refused.faults.is_empty(), "{refused:#?}");
    refused
        .refusals
        .iter()
        .map(|refusal| {
            let text = files.iter().find(|(path, _)| path.strip_suffix(".pr") == Some(refusal.file.as_str())).map_or("", |(_, text)| *text);
            let line = text.lines().nth(refusal.at.start.line.saturating_sub(1) as usize).unwrap_or("");
            let at: String = line.chars().skip(refusal.at.start.column.saturating_sub(1) as usize).take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            (refusal.id.to_owned(), refusal.file.clone(), at, refusal.message.clone())
        })
        .collect()
}

/// The words `host.one_name` gives two declarations of one name, as a
/// component's two sends get them.
fn one_name(word: &str, name: &str, other: &str) -> String {
    format!("the host knows a `{word}` by its name alone, and `{name}` is also declared in `{other}`: rename one of them")
}

/// Two files each declare `send server work(): Done` with steps of their
/// own. The host finds the entry that answers a send by its name, so one
/// of them is refused as two sends of one name are, even though only a
/// test calls `work`, `b`'s, which the root's file brings in.
#[test]
fn two_sends_with_steps_of_one_name_are_refused() {
    let a = format!("{DONE}\nsend work(): Done  needs server\n  Done(ok=true)\n");
    let b = format!("{DONE}\nsend work(): Done  needs server\n  Done(ok=false)\n");
    let main = format!("use work from \"b\"\n\n{ROOT}");
    let files = [("main.pr", main.as_str()), ("main.test.pr", "test \"b's work\"\n  call work\n"), ("a.pr", a.as_str()), ("b.pr", b.as_str())];
    assert_eq!(refusals_of(&files), [("host.one_name".to_owned(), "b".to_owned(), "send".to_owned(), one_name("send", "work", "a"))]);
}

/// The same for a told send with steps and a send with an answer type
/// and steps of the same name: the host knows both by the name alone.
#[test]
fn a_told_send_and_an_answered_send_with_steps_of_one_name_are_refused() {
    let a = "send note(text: string)  needs server\nsend work(text: string)  needs server\n  note(text=text)\n";
    let b = format!("{DONE}\nsend work(text: string): Done  needs server\n  Done(ok=true)\n");
    let files = [("main.pr", ROOT), ("a.pr", a), ("b.pr", b.as_str())];
    assert_eq!(refusals_of(&files), [("host.one_name".to_owned(), "a".to_owned(), "send".to_owned(), one_name("send", "work", "b"))]);
}

/// The Experience plan's row for `work` is `a`'s, which has no steps;
/// `b`'s `work` has steps. The server would answer the phone's `work`
/// with `b`'s steps, so `b`'s is refused.
#[test]
fn an_entry_of_another_declaration_than_the_experience_plan_s_row_is_refused() {
    let main = "\
use work, Done from \"a\"

event client started()

component App
  mutation done: Done
  on started
    start
  action start
    send done = work()
";
    let a = format!("{DONE}\nsend work(): Done  needs server\n");
    let b = format!("{DONE}\nsend work(): Done  needs server\n  Done(ok=true)\n");
    let files = [("main.pr", main), ("a.pr", a.as_str()), ("b.pr", b.as_str())];
    assert_eq!(refusals_of(&files), [("host.one_name".to_owned(), "b".to_owned(), "send".to_owned(), one_name("send", "work", "a"))]);
}

/// `start`'s steps wait for `a`'s `x`, which has no steps, while `b`'s `x`
/// has steps: the server would run `b`'s steps for the call, so the
/// call is refused where it is written.
#[test]
fn a_step_that_calls_another_declaration_than_the_entry_of_its_name_is_refused() {
    let a = format!("{DONE}\nsend x(): Done  needs server\n");
    let b = format!("{DONE}\nsend x(): Done  needs server\n  Done(ok=true)\n");
    let c = "use x, Done from \"a\"\n\nsend start(): Done  needs server\n  let d = x()\n  d\n";
    let files = [("main.pr", ROOT), ("a.pr", a.as_str()), ("b.pr", b.as_str()), ("c.pr", c)];
    assert_eq!(refusals_of(&files), [("host.one_name".to_owned(), "c".to_owned(), "let".to_owned(), one_name("send", "x", "b"))]);
}

/// What a step may name, by kind, as written in the table's programs:
/// its kind, the name or call, and its type.
const NAMED: [(&str, &str, &str); 14] = [
    ("parameter", "email", "string"),
    ("let", "given", "string"),
    ("send server, no answer type", "note(text=\"x\")", "none"),
    ("send server, no answer type, with steps", "log(text=\"x\")", "none"),
    ("send server with an answer type", "create(email=email)", "Contact"),
    ("send server with an answer type and steps", "make(email=email)", "Contact"),
    ("source server", "lookup(email=email)", "Contact"),
    ("source client", "nearby(email=email)", "Contact"),
    ("send client with an answer type", "ask(email=email)", "Contact"),
    ("send client, no answer type", "ping(text=\"x\")", "none"),
    ("fn", "twice(x=2)", "number"),
    ("shape constructor", "Contact(id=\"x\")", "Contact"),
    ("derive at the top of a file", "limit", "number"),
    ("resource a host hands in", "rate", "number"),
];

/// Where a step may write a name: the value of a `let`, a line of its
/// own, an argument, a condition, and the last line of a send that
/// answers a `Contact`.
const POSITIONS: [&str; 5] = ["let", "own", "arg", "cond", "last"];

/// The declarations every program of the table holds.
const TABLE_DECLS: &str = "\
shape Contact
  id: string

send note(text: string)  needs server
send log(text: string)  needs server
  note(text=text)
send create(email: string): Contact  needs server
send make(email: string): Contact  needs server
  Contact(id=email)
source lookup(email: string): Contact  needs server
source nearby(email: string): Contact  needs client
send ask(email: string): Contact  needs client
send ping(text: string)  needs client
send keep_contact(c: Contact)  needs server
send keep_text(t: string)  needs server
send keep_number(n: number)  needs server
derive limit = 3
fn twice(x: number): number = x * 2
resource rate: number  needs server
";

/// The program that writes `x`, of type `ty`, at `position` in a send's
/// steps.
fn table_program(x: &str, ty: &str, position: &str) -> String {
    let (keep, cond) = match ty {
        "string" => (format!("keep_text(t={x})"), format!("{x} == \"a\"")),
        "Contact" => (format!("keep_contact(c={x})"), format!("{x}.id == \"a\"")),
        "number" => (format!("keep_number(n={x})"), format!("{x} > 1")),
        _ => (format!("keep_text(t={x})"), x.to_string()),
    };
    let body = match position {
        "let" => format!("send probe(email: string)  needs server\n  let given = \"x\"\n  let v = {x}\n"),
        "own" => format!("send probe(email: string)  needs server\n  let given = \"x\"\n  {x}\n"),
        "arg" => format!("send probe(email: string)  needs server\n  let given = \"x\"\n  {keep}\n"),
        "cond" => format!("send probe(email: string)  needs server\n  let given = \"x\"\n  if {cond}\n    note(text=\"y\")\n"),
        _ => format!("send probe(email: string): Contact  needs server\n  let given = \"x\"\n  {x}\n"),
    };
    format!("{TABLE_DECLS}\n{body}\n{ROOT}")
}

/// What each name of [`NAMED`] gets at each of [`POSITIONS`], written
/// exactly.
const REACHED: [[&str; 5]; 14] = [
        ["ok", "steps.unused", "ok", "ok", "steps.answer"],
        ["ok", "steps.unused", "ok", "ok", "steps.answer"],
        ["steps.let", "ok", "steps.let", "steps.let", "steps.answer"],
        ["steps.let", "ok", "steps.let", "steps.let", "steps.answer"],
        ["ok", "steps.unused", "steps.unused", "steps.unused", "steps.unused"],
        ["ok", "steps.unused", "steps.unused", "steps.unused", "steps.unused"],
        ["ok", "steps.unused", "steps.unused", "steps.unused", "steps.unused"],
        ["steps.reach", "steps.reach", "steps.reach", "steps.reach", "steps.reach"],
        ["steps.reach", "steps.reach", "steps.reach", "steps.reach", "steps.reach"],
        ["steps.reach", "steps.reach", "steps.reach", "steps.reach", "steps.reach"],
        ["ok", "steps.unused", "ok", "ok", "steps.answer"],
        ["ok", "steps.unused", "ok", "ok", "ok"],
        ["steps.reach", "steps.reach", "steps.reach", "steps.reach", "steps.reach"],
        ["steps.reach", "steps.reach", "steps.reach", "steps.reach", "steps.reach"],
];

/// Every kind of name a step may reach, at every place a step may write
/// it: each cell accepted, or refused with one of the steps' own
/// refusals, never one whose fix is written for a component. The last
/// line answers a `Contact`, so a name of another type there is the
/// answer's refusal.
#[test]
fn every_name_a_step_reaches_at_every_place() {
    let mut wrong = Vec::new();
    for ((kind, x, ty), row) in NAMED.iter().zip(REACHED) {
        for (position, want) in POSITIONS.iter().zip(row) {
            let main = table_program(x, ty, position);
            let files = [("main.pr", main.as_str())];
            let got: Vec<String> = match compile_with_server(&files, "main", &HEADER) {
                Ok(_) => vec!["ok".to_owned()],
                Err(refused) => {
                    assert!(refused.faults.is_empty(), "{kind} / {position}: {refused:#?}");
                    refused.refusals.iter().map(|refusal| format!("{}: {}", refusal.id, refusal.message)).collect()
                }
            };
            let ids: Vec<&str> = got.iter().map(|said| said.split(':').next().unwrap_or("")).collect();
            if ids != [want] {
                wrong.push(format!("{kind} / {position}: expected {want}, found {}", got.join(" | ")));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Every name of [`NAMED`], written with a letter more at every place of
/// [`POSITIONS`], is answered as that name written exactly there: where
/// the name is accepted (and where only the answer's type is refused), the
/// edit to it; where the steps refuse the name for what it is, no edit.
#[test]
fn a_name_spelled_near_one_a_step_reaches_is_answered_as_that_name_written() {
    let mut wrong = Vec::new();
    for ((kind, x, ty), row) in NAMED.iter().zip(REACHED) {
        let name = x.split('(').next().unwrap_or(x);
        let word = format!("{name}q");
        let misspelled = x.replacen(name, &word, 1);
        for (position, exact) in POSITIONS.iter().zip(row) {
            let main = table_program(&misspelled, ty, position);
            let files = [("main.pr", main.as_str())];
            let Err(refused) = compile_with_server(&files, "main", &HEADER) else {
                wrong.push(format!("{kind} / {position}: `{word}` compiles"));
                continue;
            };
            let unknown: Vec<_> = refused.refusals.iter().filter(|refusal| refusal.id == "name.unknown").collect();
            let [unknown] = unknown.as_slice() else {
                wrong.push(format!("{kind} / {position}: not one `name.unknown`: {:#?}", refused.refusals));
                continue;
            };
            let edit = unknown.write.as_ref().map(|edit| edit.text.as_str());
            // A told send written last is refused for what it is, a step
            // and not the answer; any other `steps.answer` is the answer's
            // type, of a name accepted there.
            let told_last = *position == "last" && kind.contains("no answer type");
            let meant = (exact == "ok" || (exact == "steps.answer" && !told_last)).then_some(name);
            if edit != meant {
                wrong.push(format!("{kind} / {position}: written exactly, {exact}; `{word}` gets the edit {edit:?}: {}", unknown.message));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// `let result = lookupp(…)` in the steps, with `source server lookup` in
/// reach: `let result = lookup(…)` is waited for there, so the edit is to
/// it, and edited, the program compiles. The steps hold no resource of
/// the root to ask it from.
#[test]
fn a_let_of_steps_spelled_near_a_source_of_the_server_gets_the_edit_to_it() {
    let main = format!("source lookup(email: string): number  needs server

send probe(email: string)  needs server
  let result = lookupp(email=email)

{ROOT}");
    let refused = compile_with_server(&[("main.pr", main.as_str())], "main", &HEADER).expect_err("`lookupp` is refused");
    let [refusal] = refused.refusals.as_slice() else { panic!("{refused:#?}") };
    assert_eq!(refusal.id, "name.unknown", "{refusal:#?}");
    assert_eq!(refusal.write.as_ref().map(|edit| edit.text.as_str()), Some("lookup"), "{refusal:#?}");
    let edited = main.replacen("lookupp", "lookup", 1);
    if let Err(refused) = compile_with_server(&[("main.pr", edited.as_str())], "main", &HEADER) {
        panic!("edited to `lookup`, it is refused: {refused:#?}");
    }
}

/// Each form of value an author writes as a whole line or after `let x =`:
/// its name, the lines that write it, and its type.
const FORMS: [(&str, &str, &str); 8] = [
    ("conditional", "vip ? Contact(id=\"a\") : Contact(id=\"b\")", "Contact"),
    ("match", "match (vip ? some(tier) : none) { case none => Contact(id=\"g\"), case some(t) => Contact(id=\"s\") }", "Contact"),
    ("constructor", "Contact(id=\"x\")", "Contact"),
    ("template", "`x ${email}`", "string"),
    ("call", "twice(x=2)", "number"),
    ("parenthesized", "(Contact(id=\"x\"))", "Contact"),
    ("negative number", "-1", "number"),
    ("none", "none", "option<Contact>"),
];

const FORM_DECLS: &str = "\
shape Contact
  id: string

fn twice(x: number): number = x * 2
send keep_contact(c: Contact)  needs server
send keep_text(t: string)  needs server
send keep_number(n: number)  needs server
send keep_maybe(c: option<Contact>)  needs server
";

/// `lines` indented by `by` spaces, each line.
fn indented(lines: &str, by: usize) -> String {
    lines.lines().map(|line| format!("{}{line}\n", " ".repeat(by))).collect()
}

/// The told send that keeps a value of `ty`, called with `v`.
fn keep(ty: &str) -> &'static str {
    match ty {
        "Contact" => "keep_contact(c=v)",
        "string" => "keep_text(t=v)",
        "number" => "keep_number(n=v)",
        _ => "keep_maybe(c=v)",
    }
}

/// What compiling one file says: `ok`, or the ids it refuses with.
fn said(main: &str) -> String {
    let files = [("main.pr", main)];
    match compile_with_server(&files, "main", &HEADER) {
        Ok(_) => "ok".to_owned(),
        Err(refused) => {
            assert!(refused.faults.is_empty(), "{refused:#?}");
            refused.refusals.iter().map(|refusal| refusal.id).collect::<Vec<_>>().join(" ")
        }
    }
}

/// Each form is read the same as the last line of steps, as the value of
/// a `let` in steps and as the value of a `let` in an action: the last
/// line answers a `Contact`, so a form of another type is the answer's
/// refusal, which says the line was read as a value.
#[test]
fn each_form_of_value_reads_the_same_as_the_last_line_and_as_a_let() {
    let params = "email: string, vip: boolean, tier: enum<\"gold\", \"silver\">";
    let mut wrong = Vec::new();
    for (form, lines, ty) in FORMS {
        let last = format!("{FORM_DECLS}\nsend probe({params}): Contact  needs server\n{}\n{ROOT}", indented(lines, 2));
        let in_steps = format!("{FORM_DECLS}\nsend probe({params})  needs server\n  let v =\n{}  {}\n\n{ROOT}", indented(lines, 4), keep(ty));
        let in_action = format!(
            "event client started()\n\n{FORM_DECLS}\ncomponent App\n  on started\n    begin\n  action begin\n    let email = \"a\"\n    let vip = true\n    let tier = \"gold\"\n    let v =\n{}    {}\n",
            indented(lines, 6),
            keep(ty)
        );
        let want_last = if ty == "Contact" { "ok" } else { "steps.answer" };
        let (last, in_steps, in_action) = (said(&last), said(&in_steps), said(&in_action));
        if last != want_last || in_steps != in_action || (form != "none" && in_steps != "ok") {
            wrong.push(format!("{form}: last line {last} (expected {want_last}), steps `let` {in_steps}, action `let` {in_action}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A block `if` last, each branch ending in a value, is a step and not
/// the answer: refused where it starts, with the conditional value to
/// write in its place.
#[test]
fn a_block_if_last_is_refused_with_the_conditional_value_to_write() {
    let main = format!(
        "{FORM_DECLS}\nsend probe(vip: boolean): Contact  needs server\n  if vip\n    Contact(id=\"vip\")\n  else\n    Contact(id=\"regular\")\n\n{ROOT}"
    );
    let refusals = refusals_of(&[("main.pr", main.as_str())]);
    let (id, file, at, message) = &refusals[0];
    assert_eq!((id.as_str(), file.as_str(), at.as_str()), ("steps.answer", "main", "if"), "{refusals:#?}");
    assert!(message.contains("`condition ? one : other`"), "{message}");
    let fixed = format!(
        "{FORM_DECLS}\nsend probe(vip: boolean): Contact  needs server\n  vip ? Contact(id=\"vip\") : Contact(id=\"regular\")\n\n{ROOT}"
    );
    assert_eq!(said(&fixed), "ok");
}

/// `outer`'s steps wait for `inner`, a send with steps of its own, whose
/// steps wait for `lookup`, which the app's own server answers. The root
/// sends both `outer` and `inner`, so each plan has a row for `inner`.
const NESTED: &str = "\
event client started()

shape Done
  ok: boolean

send lookup(): Done  needs server

send inner(): Done  needs server
  let d = lookup()
  d

send outer(): Done  needs server
  let d = inner()
  d

component App
  mutation first: Done
  mutation second: Done

  on started
    start

  action start
    send first = outer()
    send second = inner()
";

/// The two plans agree on which names are answered by steps: in each, a
/// row is answered by steps exactly when the server program has an entry
/// that answers its name, so a name with a row in both is answered alike.
#[test]
fn the_two_plans_agree_on_which_names_are_steps() {
    let nested = [("main.pr", NESTED)];
    for files in [&CONNECTOR[..], &nested[..]] {
        let (plan, server, _) = compile_with_server(files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(files)));
        let server = server.expect("a server program");
        let s = server.tables();
        let answered: Vec<&str> = s.entries.iter().filter_map(|entry| s.string(entry.answers?.send)).collect();
        for plan in [&plan, &server] {
            let t = plan.tables();
            for row in &t.externs {
                let name = t.string(row.name).unwrap_or("?");
                assert_eq!(row.by == AnsweredBy::Steps, answered.contains(&name), "`{name}` in the {:?} plan", t.header.kind);
            }
        }
    }
    let (plan, server, _) = compile_with_server(&nested, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&nested)));
    let server = server.expect("a server program");
    let steps = |plan: &Plan| -> Vec<String> {
        let t = plan.tables();
        t.externs.iter().filter(|row| row.by == AnsweredBy::Steps).filter_map(|row| t.string(row.name).map(str::to_owned)).collect()
    };
    assert_eq!(steps(&plan), ["outer", "inner"]);
    assert_eq!(steps(&server), ["inner"]);
}

/// A `let` in steps of a source that declares no answer type states its
/// own, as a read does: `let contact: Contact = find_contact(…)`. The
/// server program holds the source with no answer type and the `let`'s
/// answer in a mutation of the type written.
#[test]
fn a_let_of_a_source_with_no_answer_type_states_its_own() {
    let crm = format!("{}source find_contact(email: string)  needs server\n", CONNECTOR[2].1);
    let main = CONNECTOR[0].1.replacen(
        "  let contact = create_contact(email=email, source=\"coach_offer\")\n",
        "  let contact: Contact = find_contact(email=email)\n",
        1,
    );
    let main = main.replacen("use create_contact, post_message, Contact from \"crm\"", "use find_contact, post_message, Contact from \"crm\"", 1);
    let files = [("main.pr", main.as_str()), ("crm.pr", crm.as_str())];
    let (_, server, _) = compile_with_server(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let server = server.expect("a server program");
    let t = server.tables();
    let source = t.externs.iter().find(|row| t.string(row.name) == Some("find_contact")).expect("the source's row");
    assert!(source.source);
    assert_eq!(source.answer, None);
    let types: Vec<String> = t.mutations.iter().map(|row| spelled(&server, row.ty)).collect();
    assert!(types.contains(&"{id: Text}".to_owned()), "the `let` lands in a mutation of `Contact`: {types:?}");
}
