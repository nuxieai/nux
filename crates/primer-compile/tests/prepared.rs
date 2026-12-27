//! Which reads the server makes ahead of time, and `transient`: the
//! compiled plan's `prepared` rows, and the `transient` field of a read's
//! row. A read is listed when it is in the root, has no `when`, asks a
//! `server` source, and no argument of it reads something that can change
//! on the person's device. Nothing is refused for a read that is not.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_compile::{Header, compile};
use primer_plan::{Plan, RowId};

const YEAR_IN_REVIEW: [(&str, &str); 2] =
    [("main.pr", include_str!("../fixtures/year-in-review/main.pr")), ("app.pr", include_str!("../fixtures/year-in-review/app.pr"))];

const USERNAME: [(&str, &str); 2] =
    [("main.pr", include_str!("../fixtures/username/main.pr")), ("app.pr", include_str!("../fixtures/username/app.pr"))];

const HEADER: Header<'static> = Header { app: "app", experience: "prepared", version: 1 };

fn plan(files: &[(&str, &str)]) -> Plan {
    compile(files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(files)))
}

/// The names of the reads the plan lists to prepare, in the order of
/// their rows.
fn prepared(plan: &Plan) -> Vec<String> {
    let t = plan.tables();
    t.prepared.iter().map(|row| t.string(t.reads[row.read.index()].name).unwrap().to_owned()).collect()
}

/// Each read's name, and whether its row is transient.
fn transient(plan: &Plan) -> Vec<(String, bool)> {
    let t = plan.tables();
    t.reads.iter().map(|row| (t.string(row.name).unwrap().to_owned(), row.transient)).collect()
}

/// A root whose `reads` lines are the given ones, beside a state, a derive
/// of it, a value a `server` host hands in and one a `client` host does.
fn program(reads: &str) -> String {
    format!(
        "\
event client opened()

shape Answer
  ok: boolean

shape Region
  code: string

source check(code: string): Answer  needs server
source again(ok: boolean): Answer  needs server
source nearby(code: string): Answer  needs client

resource region: Region  needs server
resource locale: Region  needs client

component App
  state code = \"SPRING\"
  derive shouted = code
  derive area = region.code
{reads}
  on opened
    begin

  action begin
    exit
"
    )
}

fn compiled(reads: &str) -> Plan {
    let main = program(reads);
    plan(&[("main.pr", main.as_str())])
}

/// The ids the compiler refuses `reads` with.
fn refused(reads: &str) -> Vec<String> {
    let main = program(reads);
    match compile(&[("main.pr", main.as_str())], "main", &HEADER) {
        Ok(_) => panic!("compiled:\n{main}"),
        Err(refused) => refused.refusals.iter().map(|refusal| refusal.id.to_owned()).collect(),
    }
}

/// The scenario's proof: year in review's `year` has no `when` and asks
/// the server's `year_in_review` with nothing, so the server makes it
/// ahead of time.
#[test]
fn year_in_review_lists_year_to_prepare() {
    assert_eq!(prepared(&plan(&YEAR_IN_REVIEW)), ["year"]);
}

/// The username's read waits for a name (`when name != ""`), so it is
/// asked on demand.
#[test]
fn a_read_with_a_when_is_not_prepared() {
    let plan = plan(&USERNAME);
    assert_eq!(transient(&plan), [("check".to_owned(), false)]);
    assert!(prepared(&plan).is_empty());
    assert!(prepared(&compiled("  resource asked = check(code=\"SPRING\")  when code != \"\"\n")).is_empty());
}

#[test]
fn a_read_of_a_client_source_is_not_prepared() {
    assert!(prepared(&compiled("  resource near = nearby(code=\"SPRING\")\n")).is_empty());
}

/// A state, a derive of one, another read that asks a source, and a value
/// a `client` host hands in all change on the person's device.
#[test]
fn a_read_whose_argument_reads_the_device_is_not_prepared() {
    for reads in [
        "  resource asked = check(code=code)\n",
        "  resource asked = check(code=shouted)\n",
        "  resource asked = check(code=locale.code)\n",
    ] {
        assert!(prepared(&compiled(reads)).is_empty(), "{reads}");
    }
    let plan = compiled("  resource first = check(code=\"SPRING\")\n  resource second = again(ok=first.ok)\n");
    assert_eq!(prepared(&plan), ["first"]);
}

/// A literal, a value a `server` host hands in, and a derive of one read
/// nothing that changes on the person's device.
#[test]
fn a_read_of_literals_and_server_values_is_prepared() {
    for reads in [
        "  resource asked = check(code=\"SPRING\")\n",
        "  resource asked = check(code=region.code)\n",
        "  resource asked = check(code=area)\n",
    ] {
        assert_eq!(prepared(&compiled(reads)), ["asked"], "{reads}");
    }
}

#[test]
fn bare_resource_client_device_is_reserved_for_nux_app() {
    let main = "\
shape CustomDevice
  code: string

resource device: CustomDevice  needs client
event client opened()

component App
  on opened
    begin
  action begin
    exit
";
    let Err(refused) = compile(&[("main.pr", main)], "main", &HEADER) else {
        panic!("expected `resource client device` outside `nux/app` to be refused");
    };
    assert!(
        refused.refusals.iter().any(|r| r.id == "name.reserved"),
        "expected name.reserved refusal, got: {:?}",
        refused.refusals.iter().map(|r| r.id).collect::<Vec<_>>()
    );
}

#[test]
fn transient_sets_the_reads_row() {
    let plan = compiled(
        "  resource plain = check(code=\"SPRING\")\n  resource kept = check(code=\"SPRING\")  transient\n  resource waits = check(code=code)  when code != \"\"  transient\n",
    );
    assert_eq!(transient(&plan), [("plain".to_owned(), false), ("kept".to_owned(), true), ("waits".to_owned(), true)]);
    // `transient` changes nothing about which reads are prepared.
    assert_eq!(prepared(&plan), ["plain", "kept"]);
}

/// A value a host hands in is never asked, so it has no answer to keep.
#[test]
fn transient_on_a_handed_in_resource_is_refused() {
    let main = "\
event client opened()

shape Balance
  amount: number

resource balance: Balance  transient  needs server

component App
  on opened
    begin

  action begin
    exit
";
    match compile(&[("main.pr", main)], "main", &HEADER) {
        Ok(_) => panic!("compiled"),
        Err(refused) => {
            let ids: Vec<&str> = refused.refusals.iter().map(|refusal| refusal.id).collect();
            assert_eq!(ids, ["transient.handed_in"]);
        }
    }
}

/// `transient` is the last word of its line: before `when`, the reader
/// refuses it.
#[test]
fn transient_before_when_is_refused_by_the_reader() {
    assert_eq!(refused("  resource asked = check(code=code)  transient  when code != \"\"\n"), ["syntax.expected"]);
}
