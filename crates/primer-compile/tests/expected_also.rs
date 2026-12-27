//! Where a type was set, said wherever a value does not fit it. For every
//! kind of declaration that sets a type (a state's start and a line that
//! writes it, a prop, a function's parameter and what it gives, a shape's
//! field, an action prop's value, the parameter of a send with an answer
//! type and a field a test answers for it, a told send's parameter, a
//! resource, a value an action receives),
//! and every shape of value that misses it one level down (`none`, a list
//! with an item of another type, a shape written out with a field of
//! another type, a template, an `if` with a branch of another type, a
//! `match` with a case of another type), every refusal of a value that
//! does not fit has, as another place, the name of the declaration that
//! set the type it misses. A shape written out misses the type its field
//! sets, so its other place is that field.
//!
//! A `derive` declares no type, and a `match` is written on lines of its
//! own, so only a function's body holds one here. A test's values are
//! written out, so a test's answer and a resource given in a test are
//! written with no `if` or `match`.

mod support;

use std::io::Write;

use primer_compile::refusals::{Refusal, Refused};
use primer_compile::{Header, compile_with_tests};

const HEADER: Header<'static> = Header { app: "app", experience: "expected", version: 1 };

fn compile(text: &str) -> Result<(), Refused> {
    compile_files(&[("main.pr", text)])
}

fn compile_files(files: &[(&str, &str)]) -> Result<(), Refused> {
    compile_with_tests(files, "main", &HEADER).map(|_| ())
}

/// A declaration that sets a type: a program with `<T>` where the type is
/// declared and `<V>` where a value of it is written (in the program or
/// in its test file), and the text that declares it with the name in it.
struct Declaration {
    what: &'static str,
    text: &'static str,
    declares: (&'static str, &'static str),
    /// The test file, empty when there is none. A value written in a test
    /// is written out.
    tests: &'static str,
    /// Whether the value is a function's whole body, which may be a
    /// `match` on lines of its own.
    body: bool,
}

const DECLARATIONS: &[Declaration] = &[
    Declaration { what: "a state's start", text: "component App\n  state flag = false\n  state s: <T> = <V>\n", declares: ("state s:", "s"), tests: "", body: false },
    Declaration {
        what: "a line that writes a state",
        text: "event client opened()\n\ncomponent App\n  state flag = false\n  state s: <T> = <DEFAULT>\n  on opened\n    begin\n  action begin\n    s = <V>\n    exit\n",
        declares: ("state s:", "s"),
        tests: "",
        body: false,
    },
    Declaration {
        what: "a prop",
        text: "routes nav\n  home \"/\"\n\nevent client opened()\n\ncomponent App\n  state flag = false\n  on opened\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Card(p=<V>)\n\ncomponent Card\n  props\n    p: <T>\n",
        declares: ("    p: ", "p"),
        tests: "",
        body: false,
    },
    Declaration {
        what: "a function's parameter",
        text: "fn f(x: <T>): number = 1\n\ncomponent App\n  state flag = false\n  derive d = f(<V>)\n",
        declares: ("f(x:", "x"),
        tests: "",
        body: false,
    },
    Declaration { what: "what a function gives", text: "fn f(flag: boolean): <T> =<BODY>component App\n", declares: ("fn f(", "f"), tests: "", body: true },
    Declaration {
        what: "a shape's field",
        text: "shape Holder\n  h: <T>\n\ncomponent App\n  state flag = false\n  derive d = Holder(h=<V>)\n",
        declares: ("  h: ", "h"),
        tests: "",
        body: false,
    },
    Declaration {
        what: "an action prop's value",
        text: "routes nav\n  home \"/\"\n\nevent client opened()\n\ncomponent App\n  on opened\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  action finish(x: <T>)\n    exit\n  view\n    for e in stack(nav) key=e.id\n      Card(close=finish)\n\ncomponent Card\n  state flag = false\n  props\n    close: action(<T>)\n  action shut\n    close(<V>)\n",
        declares: ("    close: ", "close"),
        tests: "",
        body: false,
    },
    Declaration {
        what: "the parameter of a send with an answer type",
        text: "event client opened()\n\nshape Got\n  ok: boolean\nsend ask(x: <T>): Got  needs client\n\ncomponent App\n  state flag = false\n  mutation got: Got\n  on opened\n    begin\n  action begin\n    send got = ask(x=<V>)\n",
        declares: ("ask(x:", "x"),
        tests: "",
        body: false,
    },
    Declaration {
        what: "a field a test answers",
        text: "event client opened()\n\nshape Pair\n  x: <T>\nsend ask(): Pair  needs client\n\ncomponent App\n  mutation got: Pair  then finish\n  on opened\n    begin\n  action begin\n    send got = ask()\n  action finish\n    exit\n",
        declares: ("  x: ", "x"),
        tests: "test \"it answers\"\n  event opened\n  ask answers x=<V>\n  expect ended\n",
        body: false,
    },
    Declaration {
        what: "a told send's parameter",
        text: "event client opened()\n\nsend note(x: <T>)  needs server\n\ncomponent App\n  state flag = false\n  on opened\n    begin\n  action begin\n    note(<V>)\n    exit\n",
        declares: ("note(x:", "x"),
        tests: "",
        body: false,
    },
    Declaration {
        what: "a resource",
        text: "event client opened()\n\nresource seen: <T>  needs client\n\ncomponent App\n  derive d = seen\n  on opened\n    begin\n  action begin\n    exit\n",
        declares: ("resource seen:  needs client", "seen"),
        tests: "test \"it reads\"\n  given seen = <V>\n  event opened\n  expect ended\n",
        body: false,
    },
    Declaration {
        what: "a value an action receives",
        text: "event client opened()\n\ncomponent App\n  state flag = false\n  on opened\n    begin\n  action begin\n    noted(<V>)\n    exit\n  action noted(x: <T>)\n    exit\n",
        declares: ("noted(x:", "x"),
        tests: "",
        body: false,
    },
];

/// A shape of value that misses its type one level down: the type
/// declared, the value, what a value of the type is when the program
/// needs one elsewhere, and, for a shape written out, the field whose
/// type it misses.
struct Shape {
    what: &'static str,
    ty: &'static str,
    value: &'static str,
    default: &'static str,
    field: Option<(&'static str, &'static str)>,
    /// Whether it reads `flag` or is written on lines of its own.
    reads: bool,
    lines: bool,
}

const SHAPES: &[Shape] = &[
    Shape { what: "`none`", ty: "number", value: "none", default: "1", field: None, reads: false, lines: false },
    Shape { what: "a list with an item of another type", ty: "number[]", value: "[\"bad\"]", default: "[1]", field: None, reads: false, lines: false },
    Shape { what: "a shape with a field of another type", ty: "Box", value: "Box(v=\"bad\")", default: "Box(v=1)", field: Some(("  v: number", "v")), reads: false, lines: false },
    Shape { what: "a template", ty: "number", value: "`x`", default: "1", field: None, reads: false, lines: false },
    Shape { what: "an `if` with a branch of another type", ty: "number", value: "flag ? 1 : \"bad\"", default: "1", field: None, reads: true, lines: false },
    Shape { what: "a `match` with a case of another type", ty: "number", value: "\n  match (flag ? some(1) : none) { case none => 1, case some(n) => \"bad\" }\n", default: "1", field: None, reads: true, lines: true },
];

/// The line and column of `name`, the last in `pattern`, inside the
/// first `pattern` in `text`.
fn place_of(text: &str, (pattern, name): (&str, &str)) -> Option<(u32, u32)> {
    for (index, line) in text.lines().enumerate() {
        if let Some(at) = line.find(pattern) {
            let within = pattern.rfind(name)?;
            return Some((index as u32 + 1, line[..at + within].chars().count() as u32 + 1));
        }
    }
    None
}

#[test]
fn a_value_that_misses_its_type_names_where_the_type_was_set() {
    let mut failures: Vec<String> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let mut held = 0usize;
    for declaration in DECLARATIONS {
        for shape in SHAPES {
            if (shape.lines && !declaration.body) || (shape.reads && !declaration.tests.is_empty()) {
                skipped.push(format!("{} as {}", shape.what, declaration.what));
                continue;
            }
            let body = if shape.lines { shape.value.to_string() } else { format!(" {}\n", shape.value) };
            let mut text = declaration.text.replace("<T>", shape.ty).replace("<DEFAULT>", shape.default).replace("<BODY>", &body).replace("<V>", shape.value);
            if shape.ty == "Box" {
                text = format!("shape Box\n  v: number\n\n{text}");
            }
            let case = format!("{} as {}", shape.what, declaration.what);
            let Some(set) = place_of(&text, shape.field.unwrap_or(declaration.declares)) else {
                failures.push(format!("{case}: no declaration written:\n{text}"));
                continue;
            };
            let tests = declaration.tests.replace("<V>", shape.value);
            let mut files = vec![("main.pr", text.as_str())];
            if !tests.is_empty() {
                files.push(("main.test.pr", tests.as_str()));
            }
            let refusals: Vec<Refusal> = match compile_files(&files) {
                Ok(()) => {
                    failures.push(format!("{case}: compiles:\n{text}\n{tests}"));
                    continue;
                }
                Err(refused) => refused.refusals,
            };
            let misses: Vec<&Refusal> = refusals.iter().filter(|refusal| refusal.id == "type.mismatch" || refusal.id == "optional.unguarded").collect();
            if misses.is_empty() {
                failures.push(format!("{case}: no value refused for its type: {refusals:#?}\n{text}"));
                continue;
            }
            for refusal in misses {
                held += 1;
                if !refusal.also.iter().any(|also| also.file == "main" && (also.at.start.line, also.at.start.column) == set) {
                    failures.push(format!("{case}: no other place at {set:?}: {refusal:#?}\n{text}"));
                }
            }
        }
    }
    let _ = writeln!(std::io::stderr(), "refusals held: {held}; not written: {skipped:?}");
    let heads: Vec<&str> = failures.iter().filter_map(|failure| failure.lines().next()).collect();
    let shown: Vec<&str> = failures.iter().take(10).map(String::as_str).collect();
    assert!(failures.is_empty(), "{} failures:\n{}\n\n{}", failures.len(), heads.join("\n"), shown.join("\n\n"));
}

/// An action that receives other values than its place hands it: a route
/// row's action, which the prop hands values. The action's declaration is read at
/// its other places too, so the fix says what to write at this place (an
/// action that receives these values and runs the other) and the
/// declaration is only another place, never a change the fix proposes.
#[test]
fn an_action_that_receives_other_values_is_answered_at_its_place() {
    let programs = [
        (
            "a route row's action",
            "routes nav\n  home \"/\"\n\nevent client opened()\n\ncomponent App\n  on opened\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  action finish(x: string)\n    exit\n  view\n    for e in stack(nav) key=e.id\n      Card(close=finish)\n\ncomponent Card\n  props\n    close: action(number)\n  action shut\n    close(1)\n",
            ("action finish", "finish"),
        ),
    ];
    for (what, text, declares) in programs {
        let set = place_of(text, declares).expect("the action is declared");
        let refusals = compile(text).expect_err("the action receives other values").refusals;
        let mismatch: Vec<&Refusal> = refusals.iter().filter(|refusal| refusal.id == "type.mismatch").collect();
        assert_eq!(mismatch.len(), 1, "{what}: {refusals:#?}");
        let refusal = mismatch[0];
        assert!(refusal.also.iter().any(|also| (also.at.start.line, also.at.start.column) == set), "{what}: {refusal:#?}");
        assert!(!refusal.general(), "{what} gives the kind's general remedy: {refusal:#?}");
        assert!(refusal.write.is_none(), "{what} has no one text to write: {refusal:#?}");
    }
}

/// The connector fixture, its tests in `main.test.pr`, with `from` in the
/// test file replaced by `to`. With `booking`, `book_call` and its steps
/// move to `booking.pr`, which the root brings it in from, so a `call`
/// test finds its steps' names in a file that is neither the test file
/// nor the root's.
fn connector_with(booking: bool, from: &str, to: &str) -> Vec<(String, String)> {
    let main = include_str!("../fixtures/connector/main.pr");
    let crm = include_str!("../fixtures/connector/crm.pr");
    let tests = include_str!("../fixtures/connector/main.test.pr");
    assert!(tests.contains(from), "`{from}` in the test file");
    let tests = tests.replacen(from, to, 1);
    let mut files = vec![("main.test.pr".to_string(), tests), ("crm.pr".to_string(), crm.to_string())];
    if booking {
        let (head, rest) = main.split_once("\n\ncomponent Offer").expect("the root after the send");
        let send = head
            .strip_prefix("use create_contact, post_message, Contact from \"crm\"\n\nroutes nav\n  demo \"/\"\n\nevent client offer_requested()\n\n")
            .expect("the send after the `use` line, the table and the event");
        files.push((
            "main.pr".to_string(),
            format!("use book_call from \"booking\"\nuse Contact from \"crm\"\n\nroutes nav\n  demo \"/\"\n\nevent client offer_requested()\n\ncomponent Offer{rest}"),
        ));
        files.push(("booking.pr".to_string(), format!("use create_contact, post_message, Contact from \"crm\"\n\n{send}\n")));
    } else {
        files.push(("main.pr".to_string(), main.to_string()));
    }
    files
}

/// The one refusal of `files`, of `id`, in the test file, and the place
/// it names as declaring what the value misses: its file and its line and
/// column, each checked against the text of that file.
fn declared_in_another_file(files: &[(String, String)], id: &str, declared: (&str, (&str, &str))) {
    let handed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let refused = compile_with_tests(&handed, "main", &HEADER).map(|_| ()).expect_err("the value misses its type");
    support::assert_places(&refused, &handed, "main");
    let [only] = refused.refusals.as_slice() else { panic!("one refusal: {:#?}", refused.refusals) };
    assert_eq!((only.id, only.file.as_str()), (id, "main.test"), "{only:#?}");
    let (file, pattern) = declared;
    let text = &files.iter().find(|(path, _)| path.strip_suffix(".pr") == Some(file)).expect("the declaring file").1;
    let at = place_of(text, pattern).expect("the declaration");
    assert!(
        only.also.iter().any(|also| also.file == file && (also.at.start.line, also.at.start.column) == at && also.note.contains("is declared here")),
        "the declaration in `{file}` at {at:?}: {only:#?}"
    );
    assert!(only.also.iter().all(|also| also.file != "main.test" || !also.note.contains("is declared here")), "{only:#?}");
}

/// `expect state` in a test file reads a mutation of the root: a value of
/// another type names the mutation where `main.pr` declares it, not at
/// the same line and column of the test file.
#[test]
fn a_test_file_s_expected_state_names_the_root_s_declaration() {
    let files = connector_with(false, "expect state booked != none", "expect state booked == \"wrong\"");
    declared_in_another_file(&files, "type.mismatch", ("main", ("mutation booked", "booked")));
}

/// A `call` test in a test file answers a call the send's steps make with
/// a value of another type: the field is named where `crm.pr` declares
/// it, beside neither the test file nor `booking.pr`, where the steps'
/// names are found.
#[test]
fn a_call_test_s_answer_names_the_field_s_declaration() {
    let files = connector_with(true, "create_contact answers id=\"c_1\"\n  expect sent", "create_contact answers id=5\n  expect sent");
    declared_in_another_file(&files, "type.mismatch", ("crm", ("  id: string", "id")));
}
