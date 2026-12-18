//! Who answers each name a plan's `externs` rows hold: the app (its code
//! on her phone for a `client` line, its own server for a `server` line),
//! the steps beneath a `server` line, or a library Nuxie ships, by the path
//! a `use` names it by.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_compile::{Header, compile, compile_with_server};
use primer_plan::{AnsweredBy, Place, Plan};

const YEAR_IN_REVIEW: [(&str, &str); 2] = [
    ("main.pr", include_str!("../fixtures/year-in-review/main.pr")),
    ("app.pr", include_str!("../fixtures/year-in-review/app.pr")),
];

const CONNECTOR: [(&str, &str); 2] =
    [("main.pr", include_str!("../fixtures/connector/main.pr")), ("crm.pr", include_str!("../fixtures/connector/crm.pr"))];

const HEADER: Header<'static> = Header { app: "app", experience: "answered-by", version: 1 };

/// Each row of `plan`: its name, its place, whether it is a source, and
/// who answers it, a library by its path.
fn rows(plan: &Plan) -> Vec<(String, Place, bool, String)> {
    let t = plan.tables();
    t.externs
        .iter()
        .map(|row| {
            let by = match row.by {
                AnsweredBy::App => "app".to_owned(),
                AnsweredBy::Steps => "steps".to_owned(),
                AnsweredBy::Library(path) => format!("library {}", t.string(path).unwrap_or("?")),
            };
            (t.string(row.name).unwrap_or("?").to_owned(), row.place, row.source, by)
        })
        .collect()
}

fn row(name: &str, place: Place, source: bool, by: &str) -> (String, Place, bool, String) {
    (name.to_owned(), place, source, by.to_owned())
}

/// Year in review reads `year_in_review`, a `source server` line of the
/// app's own with nothing beneath it: the app's own server answers it, and
/// the dump leaves that unwritten.
#[test]
fn year_in_review_is_a_source_the_app_s_own_server_answers() {
    let plan = compile(&YEAR_IN_REVIEW, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&YEAR_IN_REVIEW)));
    assert_eq!(rows(&plan), [row("year_in_review", Place::Server, true, "app")]);
    let dump = plan.dump();
    let line = dump.lines().find(|line| line.starts_with("extern ")).expect("its row");
    assert!(line.contains(" place=server ") && line.ends_with(" source=yes"), "{dump}");
}

/// In the connector, the Experience plan's `book_call` is answered by the
/// steps beneath it, and the server program's `create_contact` and
/// `post_message`, which those steps call, by the app's own server.
#[test]
fn the_connector_s_book_call_is_answered_by_steps_and_what_they_call_by_the_app() {
    let (plan, server, _) = compile_with_server(&CONNECTOR, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&CONNECTOR)));
    assert_eq!(rows(&plan), [row("book_call", Place::Server, false, "steps")]);
    let server = server.expect("a server program");
    assert_eq!(
        rows(&server),
        [row("create_contact", Place::Server, false, "app"), row("post_message", Place::Server, false, "app")]
    );
}

/// `track` of `nuxie/person`, a `send server` line, and `restore` of
/// `nux/store`, a `send client` one: each answered by its library.
const LIBRARIES: &str = "\
use track from \"nuxie/person\"
use restore, Purchase from \"nux/store\"

event client started()

component App
  mutation restored: Purchase

  on started
    start

  action start
    track(\"opened\")
    send restored = restore()
";

#[test]
fn a_library_s_names_are_answered_by_that_library() {
    let files = [("main.pr", LIBRARIES)];
    let plan = compile(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(
        rows(&plan),
        [row("track", Place::Server, false, "library nuxie/person"), row("restore", Place::Client, false, "library nux/store")]
    );
}
