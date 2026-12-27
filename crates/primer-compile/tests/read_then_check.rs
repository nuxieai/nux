//! The checker runs on what the reader could read, and one mistake gives
//! one refusal. The oracle is the reader's own answer for each file
//! ([`primer_compile::read`]) and the compiler's answer for the program
//! without the mistake:
//!
//! - **No refusal because of an unreadable line.** Every program in the
//!   crate that compiles, with any one of its lines made unreadable in one
//!   of a few fixed ways, is refused with what the reader refuses in its
//!   files and nothing else.
//! - **Nothing lost.** A line the reader refuses and a mistake the checker
//!   refuses, in declarations that do not depend on each other, are both
//!   refused in one run, each with the id, place and edit it has alone.
//! - **Stage.** `stage` is the furthest stage that ran, in the value and
//!   in the JSON form.

mod support;

use std::collections::BTreeMap;
use std::io::Write;

use primer_compile::refusals::{File, Kind, Refusal, Refused, Stage, kind_of, kinds};
use primer_compile::syntax::Span;
use primer_compile::{Asset, Drawing, check, check_in, read};

const STILLWATER: &[(&str, &str)] = &[
    ("main.pr", include_str!("../fixtures/stillwater/main.pr")),
    ("main.test.pr", include_str!("../fixtures/stillwater/main.test.pr")),
    ("paywall.pr", include_str!("../fixtures/stillwater/paywall.pr")),
    ("plan-card.pr", include_str!("../fixtures/stillwater/plan-card.pr")),
    ("screens.pr", include_str!("../fixtures/stillwater/screens.pr")),
    ("done.pr", include_str!("../fixtures/stillwater/done.pr")),
];

/// A program: its files, each a path and its text, its root, and the
/// folder's other files handed in beside them (a kind's example's
/// [`primer_compile::refusals::Example::assets`]).
struct Program {
    what: String,
    files: Vec<(String, String)>,
    root: String,
    assets: &'static [Asset<'static>],
    drawings: &'static [Drawing<'static>],
}

/// A program that brings the same names in more than once, and gives
/// props from route rows.
const REPEATED: &[(&str, &str)] = &[
    (
        "main.pr",
        "\
use Level from \"levels\"
use Level from \"levels\"
use Tier, Level from \"levels\"

routes nav
  home \"/\"
  away \"/away\"

event client opened()

component App
  state level: option<Level> = none
  state tier: option<Tier> = none
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(label=\"Hi\", count=1)
      if e.name == \"away\"
        Away(close=leave)

component Home
  props
    label: string
    count: number
  view
    column
      text label

component Away
  props
    close: action
  view
    column
      button id=\"close\" press=close label=\"Close\"
",
    ),
    ("levels.pr", "shape Level\n  low: boolean\n\nshape Tier\n  gold: boolean\n"),
];

/// A program whose first line is a `use` followed by its root component,
/// with an action that writes one state on both sides of an `if`, an
/// exhaustive `match`, and a send into a mutation after another line.
const BLOCKS: &[(&str, &str)] = &[
    (
        "main.pr",
        "\
use twice, ping, Pong from \"other\"

event client opened()

component App
  mutation pong: Pong  then done
  state lit = false
  state label = \"a\"
  state plan: enum<\"annual\", \"monthly\"> = \"annual\"
  derive word = plan == \"annual\" ? \"yearly\" : \"monthly\"
  on opened
    flip
  action flip
    if lit
      lit = false
    else
      lit = true
  action call
    label = \"b\"
    send pong = ping()
  action done
    exit
",
    ),
    ("other.pr", "derive twice = 2\nshape Pong\n  ok: boolean\nsend ping(): Pong  needs client\n"),
];

/// A program where a name at the top of a file is shadowed, with another
/// type, by a component's state, by what an action receives, by a prop,
/// and by a state where the name is brought in by a `use`.
const SHADOWS: &[(&str, &str)] = &[
    (
        "main.pr",
        "\
use level from \"other\"

routes nav
  card \"/\"

event client opened()

derive count = \"text\"
derive step = \"text\"
derive size = \"text\"

component App
  state count = 1
  state level = 2
  derive next = count + 1
  derive higher = level + 1
  on opened
    begin
  action begin
    nav = push(nav, path(\"card\"))
  view
    for e in stack(nav) key=e.id
      Card(size=3)

component Card
  props
    size: number
  state total = 0
  derive bigger = size + 1
  action bump(step: number)
    total = step + 1
  view
    column
      button \"add\" press=bump(1)
",
    ),
    ("other.pr", "derive level = \"text\"\n"),
];

/// Every program in the crate that compiles: each kind's right program
/// (the table of forms from other languages among them), Stillwater, the
/// program of every kind of name, one that repeats its `use` lines and
/// gives props from route rows, [`BLOCKS`] and [`SHADOWS`].
fn programs() -> Vec<Program> {
    let mut programs: Vec<Program> = kinds()
        .map(|Kind { id, wrong, right, .. }| Program {
            what: id.to_string(),
            files: right.iter().map(|File { path, text }| (path.to_string(), text.to_string())).collect(),
            root: wrong.root.to_string(),
            assets: wrong.assets,
            drawings: wrong.drawings,
        })
        .collect();
    programs.push(Program {
        what: "stillwater".to_string(),
        files: STILLWATER.iter().map(|(path, text)| (path.to_string(), text.to_string())).collect(),
        root: "main".to_string(),
        assets: &[],
        drawings: &[],
    });
    programs.push(Program { what: "kitchen".to_string(), files: support::kitchen_files(), root: "main".to_string(), assets: &[], drawings: &[] });
    programs.push(Program {
        what: "repeated".to_string(),
        files: REPEATED.iter().map(|(path, text)| (path.to_string(), text.to_string())).collect(),
        root: "main".to_string(),
        assets: &[],
        drawings: &[],
    });
    for (what, files) in [("blocks", BLOCKS), ("shadows", SHADOWS)] {
        programs.push(Program {
            what: what.to_string(),
            files: files.iter().map(|(path, text)| (path.to_string(), text.to_string())).collect(),
            root: "main".to_string(),
            assets: &[],
            drawings: &[],
        });
    }
    programs
}

fn handed(files: &[(String, String)]) -> Vec<(&str, &str)> {
    files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect()
}

/// The ways one line is made unreadable: a mark from another language at
/// its end, a quote left open at its end, a character that starts no
/// token where its text starts, and a declaration from another language
/// in place of its first word. And the ways that keep its words as they
/// are: a `;`, a comment or a `#` comment after its code, a brace or a
/// bracket left open at its end, two dashes at its start, which make it a
/// comment written the wrong way, and its indentation a space deeper, a
/// space shallower, made of tabs, a whole level deeper, or each whole
/// level shallower than it is (a line already shallower is left as it is,
/// and passed over).
const BREAKERS: &[(&str, fn(&str, &str) -> String)] = &[
    ("a foreign mark at its end", |indent, text| format!("{indent}{text} ===")),
    ("an unclosed quote at its end", |indent, text| format!("{indent}{text} \"")),
    ("a character that starts no token", |indent, text| format!("{indent}§{text}")),
    ("a foreign header in its place", |indent, text| {
        let rest = text.find(' ').map_or("", |space| &text[space..]);
        format!("{indent}def{rest}")
    }),
    ("a semicolon at its end", |indent, text| format!("{indent}{text};")),
    ("two dashes at its start", |indent, text| format!("{indent}--{text}")),
    ("a comment after its code", |indent, text| format!("{indent}{text} // note")),
    ("a hash comment after its code", |indent, text| format!("{indent}{text} # note")),
    ("an open brace at its end", |indent, text| format!("{indent}{text} {{")),
    ("one space deeper", |indent, text| format!("{indent} {text}")),
    ("one space shallower", |indent, text| format!("{}{text}", indent.get(1..).unwrap_or_default())),
    ("tabs for its indentation", |indent, text| {
        let tabs = if indent.is_empty() { "\t".to_string() } else { indent.replace("  ", "\t") };
        format!("{tabs}{text}")
    }),
    ("an open bracket at its end", |indent, text| format!("{indent}{text}(")),
    ("a whole level deeper", |indent, text| format!("{indent}  {text}")),
    ("at the top level", |indent, text| dedent(indent, text, 0)),
    ("at the first level", |indent, text| dedent(indent, text, 1)),
    ("at the second level", |indent, text| dedent(indent, text, 2)),
    ("at the third level", |indent, text| dedent(indent, text, 3)),
    ("at the fourth level", |indent, text| dedent(indent, text, 4)),
    ("at the fifth level", |indent, text| dedent(indent, text, 5)),
];

/// The line at `level` when that is shallower than it is, and as it is
/// otherwise.
fn dedent(indent: &str, text: &str, level: usize) -> String {
    let to = level * 2;
    if to < indent.len() { format!("{}{text}", " ".repeat(to)) } else { format!("{indent}{text}") }
}

/// What the reader alone refuses in `files`: each refusal's file, as a
/// refusal names it, its id and its place.
fn read_refusals(files: &[(String, String)]) -> Vec<(String, &'static str, Span)> {
    files
        .iter()
        .filter(|(path, _)| path.ends_with(".pr"))
        .flat_map(|(path, text)| {
            let file = path.strip_suffix(".pr").unwrap_or(path).to_string();
            read(text).refusals.into_iter().map(move |refused| (file.clone(), refused.id, refused.at))
        })
        .collect()
}

/// The refusals of `refused` that are not the reader's.
fn not_read<'r>(refused: &'r Refused, read: &[(String, &'static str, Span)]) -> Vec<&'r Refusal> {
    refused
        .refusals
        .iter()
        .filter(|refusal| !read.iter().any(|(file, id, at)| *file == refusal.file && *id == refusal.id && *at == refusal.at))
        .collect()
}

/// Every line of every program that compiles, made unreadable in each
/// way: what the compiler refuses is what the reader refuses, and nothing
/// more. A change that gives the reader nothing to refuse (a word a view
/// reads as a tag) is not a broken line, and is passed over.
#[test]
fn a_broken_line_is_refused_by_the_reader_alone() {
    let mut compiles = 0usize;
    let mut passed_over = 0usize;
    // By the id the checker added: how many, and the first few.
    let mut added: BTreeMap<&str, (usize, Vec<String>)> = BTreeMap::new();
    for program in programs() {
        if let Err(refused) = check_in(&handed(&program.files), program.assets, program.drawings, &program.root) {
            panic!("{} compiles: {refused:#?}", program.what);
        }
        for (index, (path, text)) in program.files.iter().enumerate() {
            if !path.ends_with(".pr") {
                continue;
            }
            for (number, line) in text.split('\n').enumerate() {
                let body = line.trim_start_matches(' ');
                if body.trim().is_empty() || body.starts_with("//") {
                    continue;
                }
                let indent = &line[..line.len() - body.len()];
                for (how, breaker) in BREAKERS {
                    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
                    lines[number] = breaker(indent, body);
                    let mut files = program.files.clone();
                    files[index].1 = lines.join("\n");
                    let read = read_refusals(&files);
                    if read.is_empty() {
                        passed_over += 1;
                        continue;
                    }
                    compiles += 1;
                    let refused = match check_in(&handed(&files), program.assets, program.drawings, &program.root) {
                        Ok(_) => {
                            added.entry("(compiles)").or_default().0 += 1;
                            continue;
                        }
                        Err(refused) => refused,
                    };
                    for refusal in not_read(&refused, &read) {
                        let (count, examples) = added.entry(refusal.id).or_default();
                        *count += 1;
                        if examples.len() < 3 {
                            examples.push(format!(
                                "{} {}:{} ({how}): `{}` gives {} at {}:{}: {}",
                                program.what,
                                files[index].0,
                                number + 1,
                                lines[number].trim(),
                                refusal.id,
                                refusal.at.start.line,
                                refusal.at.start.column,
                                refusal.message
                            ));
                        }
                    }
                }
            }
        }
    }
    let total: usize = added.values().map(|(count, _)| count).sum();
    let mut report = format!("compiles: {compiles}, passed over: {passed_over}, refusals the reader did not give: {total}\n");
    for (id, (count, examples)) in &added {
        report.push_str(&format!("{id}: {count}\n  {}\n", examples.join("\n  ")));
    }
    // Past the test's capture, so the run shows how much it covered.
    let _ = writeln!(std::io::stderr(), "{report}");
    assert!(added.is_empty(), "{report}");
}

/// A mistake of the checker's, by the phase that refuses it: its kind's
/// wrong program.
const CHECKED: &[(&str, &[&str])] = &[
    ("names", &["name.unknown", "name.declared_twice", "use.missing"]),
    ("types", &["type.mismatch", "type.unknown", "optional.unguarded", "match.not_exhaustive"]),
    ("flow", &["action.not_state", "event.away", "task.here", "send.no_mutation"]),
    ("routes", &["path.unknown", "route.prop_not_given", "props.unknown"]),
    ("view", &["view.unknown_tag", "view.if_one_element", "id.twice"]),
    ("tests", &["test.unknown_event", "test.unknown_id", "test.answer_fields"]),
];

/// A line the reader refuses, in a declaration of its own that nothing
/// else reads: a member, a line of an action, a line of a view, a field,
/// and a declaration at the top of a file. A line from another language at
/// the top of a file is not among them: what it declares is not known, so
/// the checker holds back every name it cannot find, which is the silence
/// the plan prefers to a refusal the line may have caused. A refused line
/// at the top of a file may be a line of the declaration above it, written
/// too shallow, so one that nothing reads stands between.
const UNREAD: &[&str] = &[
    "component Spare\n  state count = 1 ===\n",
    "component Spare\n  derive label = \"open\n",
    "component Spare\n  action leave\n    §exit\n",
    "component Spare\n  view\n    column\n      text \"a\";\n",
    "shape Spare\n  amount: number ===\n",
    "derive spare = 1\nfn helper(): number = 1 ===\n",
];

/// Each refusal as a comparable row: its file, id, place and edit.
fn rows(refusals: &[Refusal]) -> Vec<String> {
    let mut rows: Vec<String> = refusals.iter().map(|refusal| format!("{} {} {:?} {:?}", refusal.file, refusal.id, refusal.at, refusal.write)).collect();
    rows.sort();
    rows
}

/// A mistake the reader refuses and one the checker refuses, in
/// declarations that do not depend on each other, are each refused as
/// they are alone: the checker's kind's wrong program, with a declaration
/// holding a line the reader refuses put after its root file's text.
#[test]
fn a_mistake_beside_a_broken_line_is_still_refused() {
    let mut failures = Vec::new();
    let mut pairs = 0usize;
    for (phase, ids) in CHECKED {
        for id in *ids {
            let kind = kind_of(id).unwrap_or_else(|| panic!("no kind `{id}`"));
            let files: Vec<(String, String)> = kind.wrong.files.iter().map(|File { path, text }| (path.to_string(), text.to_string())).collect();
            let alone = check_in(&handed(&files), kind.wrong.assets, kind.wrong.drawings, kind.wrong.root).expect_err("a kind's wrong program is refused");
            assert_eq!(alone.stage, Stage::Checking, "{id}");
            let root = files.iter().position(|(path, _)| path.strip_suffix(".pr").unwrap_or(path) == kind.wrong.root).expect("the root is handed in");
            for unread in UNREAD {
                pairs += 1;
                let mut both = files.clone();
                let text = &mut both[root].1;
                if !text.ends_with('\n') {
                    text.push('\n');
                }
                text.push('\n');
                text.push_str(unread);
                let reader: Vec<Refusal> = read_refusals(&both)
                    .into_iter()
                    .map(|(file, id, at)| {
                        let path = format!("{file}.pr");
                        let text = &both.iter().find(|(handed, _)| *handed == path).expect("a file handed in").1;
                        // The reader's edit, listed where the text it writes
                        // reads.
                        let write = read(text).refusals.into_iter().find(|refused| refused.id == id && refused.at == at).and_then(|refused| refused.write);
                        let write = write.filter(|edit| support::edit_reads(text, edit).is_ok());
                        Refusal { id, file, at, message: String::new(), write, fix: String::new(), also: Vec::new(), repeats: 0, written: None, path: Vec::new(), ways: 1 }
                    })
                    .collect();
                assert!(!reader.is_empty(), "the reader refuses {unread:?}");
                let mut expected: Vec<String> = rows(&alone.refusals).into_iter().chain(rows(&reader)).collect();
                expected.sort();
                let given = match check_in(&handed(&both), kind.wrong.assets, kind.wrong.drawings, kind.wrong.root) {
                    Ok(_) => Vec::new(),
                    Err(refused) => {
                        if refused.stage != Stage::Checking {
                            failures.push(format!("{phase} {id} beside {unread:?}: stage {:?}", refused.stage));
                        }
                        rows(&refused.refusals)
                    }
                };
                if given != expected {
                    failures.push(format!("{phase} {id} beside {unread:?}:\n  expected {expected:#?}\n  given {given:#?}"));
                }
            }
        }
    }
    let _ = writeln!(std::io::stderr(), "pairs: {pairs}");
    assert!(failures.is_empty(), "{} of {pairs} pairs:\n{}", failures.len(), failures.join("\n"));
}

/// The stage is the furthest that ran: checking whenever the root file
/// was read and its program's component is known, whatever the reader
/// refused; reading when the root file was refused as a whole, or a line
/// above its first component was refused. The JSON form carries it.
#[test]
fn the_stage_is_the_furthest_that_ran() {
    let checking = |files: &[(&str, &str)]| {
        let refused = check(files, "main").expect_err("refused");
        assert_eq!(refused.stage, Stage::Checking, "{files:?}: {refused:#?}");
        assert!(refused.json().starts_with("{\"stage\":\"checking\""), "{}", refused.json());
        refused
    };
    // The reader alone refuses.
    let only_read = checking(&[("main.pr", "component App\n  state count = 1 ===\n")]);
    assert!(only_read.refusals.iter().all(|refusal| primer_compile::refusals::reader_gives(refusal.id)), "{only_read:#?}");
    // The reader and the checker each refuse.
    let both = checking(&[("main.pr", "component App\n  state count = 1 ===\n  derive next = cuont + 1\n")]);
    let ids: Vec<&str> = both.refusals.iter().map(|refusal| refusal.id).collect();
    assert_eq!(ids, ["foreign.strict_equals", "name.unknown"], "{both:#?}");
    // The checker alone refuses.
    let only_checked = checking(&[("main.pr", "component App\n  derive next = cuont + 1\n")]);
    assert_eq!(only_checked.refusals.len(), 1, "{only_checked:#?}");
    // Nothing is checked: the root file past the longest the reader reads,
    // or with its program's component refused.
    let long = format!("component App\n  derive next = cuont + 1\n{}", " ".repeat(primer_compile::limits::MAX_SOURCE_BYTES));
    for files in [vec![("main.pr", long.as_str())], vec![("main.pr", "component App ===\n  derive next = cuont + 1\n")]] {
        let refused = check(&files, "main").expect_err("refused");
        assert_eq!(refused.stage, Stage::Reading, "{refused:#?}");
        assert!(refused.json().starts_with("{\"stage\":\"reading\""), "{}", refused.json());
        assert!(refused.refusals.iter().all(|refusal| primer_compile::refusals::reader_gives(refusal.id)), "{refused:#?}");
    }
}

/// Whether a host answers a field is decided by the program's reads of
/// it, in any declaration, any of which a refused line may have been: a
/// `given` of a field is not refused beside a line the reader refused that
/// may have read it. A `given` of what its own declaration says no host
/// answers (a state) is refused beside one all the same.
#[test]
fn a_given_of_a_field_beside_a_refused_line_is_held() {
    let kind = kind_of("test.not_answered").expect("the kind");
    let broken = |files: &[File], from: &str, to: &str| -> Vec<(String, String)> {
        files.iter().map(|File { path, text }| (path.to_string(), text.replacen(from, to, 1))).collect()
    };
    let read_line = "    if who.plan == none or who.plan == some(\"free\")\n";
    let files = broken(kind.right, read_line, "    if who.plan == none or who.plan == some(\"free\") ===\n");
    let read = read_refusals(&files);
    assert!(!read.is_empty());
    let refused = check_in(&handed(&files), kind.wrong.assets, kind.wrong.drawings, kind.wrong.root).expect_err("refused");
    assert!(not_read(&refused, &read).is_empty(), "{refused:#?}");

    let files = broken(kind.wrong.files, "component App\n", "component App\n  state bad = 1 ===\n");
    let refused = check_in(&handed(&files), kind.wrong.assets, kind.wrong.drawings, kind.wrong.root).expect_err("refused");
    let ids: Vec<&str> = refused.refusals.iter().map(|refusal| refusal.id).collect();
    assert_eq!(ids, ["foreign.strict_equals", "test.not_answered"], "{refused:#?}");
}

/// A line the reader refuses in one member of a component and a mistake
/// the checker refuses in another member of the same component are both
/// refused, each as it is alone: what one member's refused line leaves
/// holds back nothing in the others.
#[test]
fn mistakes_in_two_members_of_one_component_are_both_refused() {
    // Each mistake: the member it is in, the line, and the line written
    // wrong.
    const READER: &[(&str, &str, &str)] = &[
        ("flip", "      lit = false\n", "      lit = false ===\n"),
        ("done", "    exit\n", "    §exit\n"),
        ("call", "    label = \"b\"\n", "    label = \"b\";\n"),
        ("word", "? \"yearly\" : \"monthly\"\n", "? \"yearly\" : \"monthly\" ===\n"),
        ("on", "  on opened\n    flip\n", "  on opened\n    flip ===\n"),
    ];
    const CHECKER: &[(&str, &str, &str)] = &[
        ("call", "    label = \"b\"\n", "    labl = \"b\"\n"),
        ("flip", "    if lit\n", "    if lti\n"),
        ("word", "  derive word = plan", "  derive word = plna"),
        ("on", "  on opened\n    flip\n", "  on opened\n    flp\n"),
        ("done", "    exit\n", "    exiit\n"),
    ];
    let base: Vec<(String, String)> = BLOCKS.iter().map(|(path, text)| (path.to_string(), text.to_string())).collect();
    let with = |files: &[(String, String)], (_, from, to): (&str, &str, &str)| -> Vec<(String, String)> {
        let mut files = files.to_vec();
        assert_eq!(files[0].1.matches(from).count(), 1, "{from:?}");
        files[0].1 = files[0].1.replacen(from, to, 1);
        files
    };
    let mut failures = Vec::new();
    let mut pairs = 0usize;
    for checker in CHECKER {
        let wrong = with(&base, *checker);
        let alone = check(&handed(&wrong), "main").expect_err("the checker's mistake is refused");
        assert!(read_refusals(&wrong).is_empty());
        for reader in READER {
            if reader.0 == checker.0 {
                continue;
            }
            pairs += 1;
            let both = with(&wrong, *reader);
            let read_rows: Vec<Refusal> = read_refusals(&both)
                .into_iter()
                .map(|(file, id, at)| {
                    let write = read(&both[0].1).refusals.into_iter().find(|refused| refused.id == id && refused.at == at).and_then(|refused| refused.write);
                    let write = write.filter(|edit| support::edit_reads(&both[0].1, edit).is_ok());
                    Refusal { id, file, at, message: String::new(), write, fix: String::new(), also: Vec::new(), repeats: 0, written: None, path: Vec::new(), ways: 1 }
                })
                .collect();
            assert!(!read_rows.is_empty(), "{reader:?}");
            let mut expected: Vec<String> = rows(&alone.refusals).into_iter().chain(rows(&read_rows)).collect();
            expected.sort();
            let given = check(&handed(&both), "main").map_or_else(|refused| rows(&refused.refusals), |_| Vec::new());
            if given != expected {
                failures.push(format!("{checker:?} beside {reader:?}:\n  expected {expected:#?}\n  given {given:#?}"));
            }
        }
    }
    let _ = writeln!(std::io::stderr(), "pairs in one component: {pairs}");
    assert!(failures.is_empty(), "{} of {pairs} pairs:\n{}", failures.len(), failures.join("\n"));
}

/// Whatever the checker would refuse inside a member the reader refused a
/// line of is held, a send into a mutation among it: the refused line may
/// have been one the send needs.
#[test]
fn a_send_below_a_refused_line_of_its_action_is_held() {
    let main = "use ping from \"other\"\n\nevent client opened()\n\ncomponent App\n  state count = 0\n  on opened\n    call\n  action call\n    count = 1\n    send missing = ping()\n";
    let other = ("other.pr", "shape Pong\n  ok: boolean\nsend ping(): Pong  needs client\n");
    // Alone, the mutation's name is refused.
    let alone = check(&[("main.pr", main), other], "main").expect_err("refused");
    let ids: Vec<&str> = alone.refusals.iter().map(|refusal| refusal.id).collect();
    assert_eq!(ids, ["name.unknown"], "{alone:#?}");
    let broken = main.replacen("    count = 1\n", "    §count = 1\n", 1);
    let refused = check(&[("main.pr", broken.as_str()), other], "main").expect_err("refused");
    let ids: Vec<&str> = refused.refusals.iter().map(|refusal| refusal.id).collect();
    assert_eq!(ids.len(), 1, "{refused:#?}");
    assert!(primer_compile::refusals::reader_gives(ids[0]), "{refused:#?}");
}

/// A handed-in resource the reader refused still declares the name after
/// its side, so a mistake elsewhere in the file is refused beside it.
#[test]
fn a_refused_resource_with_its_side_first_declares_its_name() {
    let text = "resource seen: number = 0  needs client\n\ncomponent App\n  derive next = missing\n";
    let refused = check(&[("main.pr", text)], "main").expect_err("refused");
    let ids: Vec<&str> = refused.refusals.iter().map(|refusal| refusal.id).collect();
    assert!(ids.contains(&"name.unknown"), "{refused:#?}");
    let send = "send ping() = 0  needs client\n\ncomponent App\n  derive next = missing\n";
    let refused = check(&[("main.pr", send)], "main").expect_err("refused");
    let ids: Vec<&str> = refused.refusals.iter().map(|refusal| refusal.id).collect();
    assert!(ids.contains(&"name.unknown"), "{refused:#?}");
}

/// A declaration of the top of a file written a level too deep, among a
/// shape's fields, the fields of `props` or after a component's last
/// member, is refused by the reader alone, and declares what it would at
/// the top: the lines after it at its level are its own, so a theme's
/// tokens and a style's name are not refused where they are used
/// elsewhere in the file. A mistake in another file is refused as it is
/// alone, so the file is not taken as one that may declare anything. A
/// malformed field or prop named with a word that starts a declaration of
/// the top (`source: string ===`), and a malformed member that starts with
/// one a component also takes (`enum`), are no such declaration: the
/// mistake in the other file is still refused beside them.
#[test]
fn a_declaration_of_the_top_among_fields_declares_its_names() {
    // The words that start a declaration of the top of a file, or a test.
    const TOP_WORDS: [&str; 12] = ["use", "component", "enum", "shape", "resource", "send", "source", "fn", "derive", "style", "theme", "test"];
    // Malformed members that start with a word a component also takes.
    const MEMBER_LINES: [&str; 6] = ["enum Mood sad ===", "derive twice = 2 ===", "resource seen: number = 0 ===", "send ping() ===  needs client", "source pong() ===  needs client", "test \"opens\" ==="];
    let main = "use Home from \"home\"\n\nroutes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    open\n  action open\n    nav = push(nav, path(\"home\"))\n  action leave\n    exiit\n  view\n    for e in stack(nav) key=e.id\n      Home(close=leave)\n";
    let home = |top: &str, props: &str| {
        format!("{top}component Home\n  props\n    close: action\n{props}  view\n    column background-color=\"edge\" class=Card\n      text \"Hi\" color=\"ink\"\n")
    };
    let theme = "theme\n  ink = #111111\n  edge = #222222\n\n";
    let style = "style Card\n  border-color=\"ink\"\n\n";
    let shape = "shape Choice\n  plan: string\n";
    let program = |home: String| vec![("main.pr".to_string(), main.to_string()), ("home.pr".to_string(), home)];
    let as_rows = |refusals: &[&Refusal]| -> Vec<String> {
        let mut rows: Vec<String> = refusals.iter().map(|refusal| format!("{} {} {:?} {:?}", refusal.file, refusal.id, refusal.at, refusal.write)).collect();
        rows.sort();
        rows
    };
    let right = program(home(&format!("{shape}\n{theme}{style}"), ""));
    assert!(read_refusals(&right).is_empty());
    let alone = check(&handed(&right), "main").expect_err("the misspelled `exit` is refused");
    let alone: Vec<&Refusal> = alone.refusals.iter().collect();
    assert_eq!(alone.len(), 1, "{alone:#?}");
    let deeper = |text: &str| text.lines().map(|line| format!("  {line}\n")).collect::<String>();
    let mut wrong: Vec<(String, String)> = [
        ("a theme, its tokens after it", home(&format!("{shape}  theme\n  ink = #111111\n  edge = #222222\n\n{style}"), "")),
        ("a theme, its tokens beneath it", home(&format!("{shape}{}\n{style}", deeper(theme.trim_end())), "")),
        ("a style, its line after it", home(&format!("{shape}  style Card\n  border-color=\"ink\"\n\n{theme}"), "")),
        ("a theme under props", home(&format!("{shape}\n{style}"), "    theme\n    ink = #111111\n    edge = #222222\n")),
        ("a theme after a component's last member", format!("{}  theme\n  ink = #111111\n  edge = #222222\n", home(&format!("{shape}\n{style}"), ""))),
        ("a style after a component's last member", format!("{}  style Card\n  border-color=\"ink\"\n", home(&format!("{shape}\n{theme}"), ""))),
        ("a theme under a shape, then a malformed field", home(&format!("{shape}  theme\n  ink = #111111\n  edge = #222222\n  source: string ===\n\n{style}"), "")),
        (
            "a theme after a component's last member, then a malformed member",
            format!("{}  theme\n  ink = #111111\n  edge = #222222\n  enum Mood sad ===\n", home(&format!("{shape}\n{style}"), "")),
        ),
    ]
    .into_iter()
    .map(|(what, text)| (what.to_string(), text))
    .collect();
    for word in TOP_WORDS {
        wrong.push((format!("a malformed prop named `{word}`"), home(&format!("{shape}\n{theme}{style}"), &format!("    {word}: string ===\n"))));
        wrong.push((format!("a malformed field named `{word}` in a shape"), home(&format!("{shape}  {word}: string ===\n\n{theme}{style}"), "")));
    }
    for member in MEMBER_LINES {
        wrong.push((format!("a malformed member `{member}`"), format!("{}  {member}\n", home(&format!("{shape}\n{theme}{style}"), ""))));
    }
    for (what, text) in wrong {
        let files = program(text);
        let read = read_refusals(&files);
        assert!(!read.is_empty(), "{what}");
        let refused = check(&handed(&files), "main").expect_err("refused");
        assert_eq!(as_rows(&not_read(&refused, &read)), as_rows(&alone), "{what}: {refused:#?}");
    }
}

/// A component that may hold a name the reader did not read hides every
/// name outside it: a read in it of a name it does not hold says nothing,
/// whatever the file holds under that name.
#[test]
fn a_component_that_may_hold_more_names_hides_the_names_outside_it() {
    let text = "derive count = \"text\"\n\ncomponent App\n  state count = 1\n  derive next = count + 1\n";
    if let Err(refused) = check(&[("main.pr", text)], "main") {
        panic!("compiles: {refused:#?}");
    }
    let broken = text.replacen("  state count = 1\n", "  §state count = 1\n", 1);
    let files = [("main.pr".to_string(), broken)];
    let refused = check(&handed(&files), "main").expect_err("refused");
    assert!(not_read(&refused, &read_refusals(&files)).is_empty(), "{refused:#?}");
}

/// A line beneath a declaration whose place the reader refused is never
/// read as part of it, and leaves what it may be: a component, which
/// leaves the program unchecked.
#[test]
fn a_displaced_line_beneath_a_declaration_is_never_read() {
    let refused = check(&[("main.pr", "derive e = 1\n   component App\ncomponent Other\n  derive next = missing\n")], "main").expect_err("refused");
    assert_eq!(refused.stage, Stage::Reading, "{refused:#?}");
    assert!(refused.refusals.iter().all(|refusal| primer_compile::refusals::reader_gives(refusal.id)), "{refused:#?}");
}

/// One line of each kind the reader gives, and of each row of the table of
/// forms from other languages that the reader looks up: the lines of the
/// kind's wrong program its mark is on, without their indentation. A kind
/// about a whole file has no such line, and is counted apart.
fn refused_lines() -> (Vec<(&'static str, Vec<String>)>, Vec<&'static str>) {
    let mut lines = Vec::new();
    let mut whole = Vec::new();
    for kind in kinds() {
        if !primer_compile::refusals::reader_gives(kind.id) {
            continue;
        }
        let mark = kind.wrong.at;
        if mark.text.is_empty() {
            whole.push(kind.id);
            continue;
        }
        let text = kind
            .wrong
            .files
            .iter()
            .find(|File { path, .. }| path.strip_suffix(".pr").unwrap_or(path) == mark.file)
            .unwrap_or_else(|| panic!("{}: the marked file", kind.id))
            .text;
        let offset = text.match_indices(mark.text).nth(mark.nth).unwrap_or_else(|| panic!("{}: the mark", kind.id)).0;
        let first = text[..offset].matches('\n').count();
        let last = first + mark.text.trim_end_matches('\n').matches('\n').count();
        let raw: Vec<&str> = text.split('\n').collect();
        let indent = raw[first].len() - raw[first].trim_start_matches(' ').len();
        let own: Vec<String> = raw[first..=last].iter().map(|line| line.get(indent..).unwrap_or(line.trim_start()).to_string()).collect();
        lines.push((kind.id, own));
    }
    (lines, whole)
}

/// Whether the root file of `files`, as read, leaves its program's
/// component unsure: a line the reader refused at or above its first
/// component's line may have been a component
/// ([`primer_compile::syntax::Broken::component`]), as may any refused line in
/// a root with none; or the reader refused it as a whole.
fn root_unsure(files: &[(String, String)], root: &str) -> bool {
    let Some((_, text)) = files.iter().rev().find(|(path, _)| path.strip_suffix(".pr").unwrap_or(path) == root) else { return true };
    let parsed = read(text);
    let first = parsed.file.declarations.iter().find_map(|declaration| match declaration {
        primer_compile::syntax::Declaration::Component(component) => Some(component.span.start.line),
        _ => None,
    });
    parsed.file.unread || parsed.file.broken.iter().any(|broken| first.is_none_or(|first| broken.component && broken.span.start.line <= first))
}

/// How many kinds are sampled at each line ([`every_refused_line_leaves_its_mark`]):
/// a kind's line goes at a line of a program when the line's number, the
/// program's, the file's and the kind's add up to a multiple of this.
const SAMPLE: usize = 16;

/// The refused line of every kind the reader gives, and of every row of the
/// table of forms from other languages it looks up, put before each line
/// of every program that compiles and in its place, at that line's
/// indentation, a sample of kinds at each line and every kind at many.
/// Before a line, every refusal is the reader's. In a line's place, every
/// refusal is the reader's or one the program gives with that line left
/// blank, or with it and the block beneath it left blank: what the line
/// declared is gone, and the refused line says nothing more (a refusal
/// the blank program counts and does not list is one it gives). Nothing is checked exactly when the root's component is
/// unsure. Every refusal of each file read is accounted for
/// ([`primer_compile::unaccounted`]). And every way the loader refuses a whole
/// file, applied to each file of each program of more than one: every
/// refusal is the reader's or the loader's, and nothing is checked exactly
/// when that file is the root.
#[test]
fn every_refused_line_leaves_its_mark() {
    let (lines, whole) = refused_lines();
    let mut compiles = 0usize;
    let mut passed_over = 0usize;
    let mut applied: BTreeMap<&str, usize> = lines.iter().map(|(id, _)| (*id, 0)).collect();
    // By the kind whose line was put in, then what went wrong: how many,
    // and the first few.
    let mut failures: BTreeMap<String, (usize, Vec<String>)> = BTreeMap::new();
    let mut fail = |key: String, example: String| {
        let (count, examples) = failures.entry(key).or_default();
        *count += 1;
        if examples.len() < 2 {
            examples.push(example);
        }
    };
    for (p, program) in programs().iter().enumerate() {
        for (f, (path, text)) in program.files.iter().enumerate() {
            if !path.ends_with(".pr") {
                continue;
            }
            let raw: Vec<&str> = text.split('\n').collect();
            for (n, line) in raw.iter().enumerate() {
                let body = line.trim_start_matches(' ');
                if body.trim().is_empty() || body.starts_with("//") {
                    continue;
                }
                let indent = &line[..line.len() - body.len()];
                // What the program gives with the line left blank, as many
                // lines as each refused line holds.
                let mut blank: BTreeMap<usize, Blanked> = BTreeMap::new();
                // What it gives with the line and the block beneath it left
                // blank, for a refused line that takes that block as its own.
                let mut block_blank: Option<Blanked> = None;
                for (k, (id, own)) in lines.iter().enumerate() {
                    if (p + f + n + k) % SAMPLE != 0 {
                        continue;
                    }
                    *applied.entry(id).or_default() += 1;
                    let put: Vec<String> = own.iter().map(|part| format!("{indent}{part}")).collect();
                    for (how, keep) in [("in place of", false), ("before", true)] {
                        let mut edited: Vec<String> = raw[..n].iter().map(|line| line.to_string()).collect();
                        edited.extend(put.iter().cloned());
                        edited.extend(raw[n + usize::from(!keep)..].iter().map(|line| line.to_string()));
                        let mut files = program.files.clone();
                        files[f].1 = edited.join("\n");
                        let inserted_start = u32::try_from(n + 1).unwrap_or(u32::MAX);
                        let inserted_end = u32::try_from(n + own.len()).unwrap_or(u32::MAX);
                        let read_here = read_refusals(&files);
                        // A place-dependent line (such as `take departure`) put
                        // at top level above an indented block is accepted as a
                        // valid header while only the stolen child lines fail:
                        // pass it over since the inserted line itself was not
                        // refused by the reader.
                        if !read_here.iter().any(|(_, _, at)| at.start.line >= inserted_start && at.start.line <= inserted_end) {
                            passed_over += 1;
                            continue;
                        }
                        compiles += 1;
                        let example = format!("{} {}:{} ({how}): `{}`", program.what, files[f].0, n + 1, put.join(" / ").trim());
                        let unaccounted = primer_compile::unaccounted(&read(&files[f].1));
                        if !unaccounted.is_empty() {
                            fail(format!("{id}: unaccounted"), format!("{example}: {unaccounted:?}"));
                        }
                        let unsure = root_unsure(&files, &program.root);
                        let refused = match check_in(&handed(&files), program.assets, program.drawings, &program.root) {
                            Ok(_) => {
                                fail(format!("{id} {how}: compiles"), example);
                                continue;
                            }
                            Err(refused) => refused,
                        };
                        if (refused.stage == Stage::Reading) != unsure {
                            fail(format!("{id} {how}: stage {:?}, unsure {unsure}", refused.stage), example.clone());
                        }
                        let blanked = blank.entry(own.len()).or_insert_with(|| {
                            let mut edited: Vec<&str> = raw[..n].to_vec();
                            edited.extend(std::iter::repeat_n("", own.len()));
                            edited.extend(raw[n + 1..].iter().copied());
                            let mut files = program.files.clone();
                            files[f].1 = edited.join("\n");
                            blanked_of(check_in(&handed(&files), program.assets, program.drawings, &program.root))
                        });
                        let block = block_blank.get_or_insert_with(|| {
                            let deeper = |line: &str| line.trim().is_empty() || line.len() - line.trim_start_matches(' ').len() > indent.len();
                            let end = n + 1 + raw[n + 1..].iter().take_while(|line| deeper(line)).count();
                            let mut edited: Vec<&str> = raw[..n].to_vec();
                            edited.extend(std::iter::repeat_n("", end - n));
                            edited.extend(raw[end..].iter().copied());
                            let mut files = program.files.clone();
                            files[f].1 = edited.join("\n");
                            blanked_of(check_in(&handed(&files), program.assets, program.drawings, &program.root))
                        });
                        for refusal in not_read(&refused, &read_here) {
                            if !keep && (blanked.gives(refusal) || block.gives(refusal)) {
                                continue;
                            }
                            fail(
                                format!("{id} {how}: {}", refusal.id),
                                format!("{example} gives {} at {}:{}: {}", refusal.id, refusal.at.start.line, refusal.at.start.column, refusal.message),
                            );
                        }
                    }
                }
            }
        }
    }
    let missed: Vec<&&str> = applied.iter().filter(|(_, count)| **count == 0).map(|(id, _)| id).collect();
    assert!(missed.is_empty(), "kinds never applied: {missed:?}");

    // The loader's refusals of a whole file, each applied to each file of
    // each program of more than one, and the reader's.
    const LOADER: &[&str] = &["limit.path_bytes", "file.twice", "file.library_path", "limit.source_bytes", "limit.levels"];
    let mut loads = 0usize;
    for program in programs().iter().filter(|program| program.files.len() > 1) {
        for (f, (path, _)) in program.files.iter().enumerate() {
            if !path.ends_with(".pr") {
                continue;
            }
            let old = path.strip_suffix(".pr").unwrap_or(path).to_string();
            let is_root = old == program.root;
            for loader in LOADER {
                let mut files = program.files.clone();
                let mut root = program.root.clone();
                // A new path for the file, the `use`s of it and the root
                // following it.
                let mut rename = |files: &mut Vec<(String, String)>, new: &str| {
                    files[f].0 = format!("{new}.pr");
                    for (_, text) in files.iter_mut() {
                        *text = text.replace(&format!("from \"{old}\""), &format!("from \"{new}\""));
                    }
                    if is_root {
                        root = new.to_string();
                    }
                };
                match *loader {
                    "limit.path_bytes" => rename(&mut files, &"l".repeat(primer_compile::limits::MAX_PATH_BYTES)),
                    "file.library_path" => rename(&mut files, "nuxie/person"),
                    "file.twice" => files.push(files[f].clone()),
                    "limit.source_bytes" => files[f].1.push_str(&" ".repeat(primer_compile::limits::MAX_SOURCE_BYTES)),
                    _ => files[f].1.push_str(&format!("\n{}x\n", "  ".repeat(primer_compile::limits::MAX_LEVELS))),
                }
                loads += 1;
                let example = format!("{} {} ({})", program.what, path, if is_root { "root" } else { "not the root" });
                let read_here = read_refusals(&files);
                let refused = match check_in(&handed(&files), program.assets, program.drawings, &root) {
                    Ok(_) => {
                        fail(format!("{loader}: compiles"), example);
                        continue;
                    }
                    Err(refused) => refused,
                };
                if (refused.stage == Stage::Reading) != is_root {
                    fail(format!("{loader}: stage {:?}, root {is_root}", refused.stage), example.clone());
                }
                for refusal in not_read(&refused, &read_here) {
                    if LOADER.contains(&refusal.id) && refusal.at.start == refusal.at.end {
                        continue;
                    }
                    fail(format!("{loader}: {}", refusal.id), format!("{example} gives {} at {}:{}: {}", refusal.id, refusal.at.start.line, refusal.at.start.column, refusal.message));
                }
            }
        }
    }

    let total: usize = failures.values().map(|(count, _)| count).sum();
    let mut report = format!(
        "kinds: {}, about a whole file: {} {whole:?}, compiles: {compiles}, passed over: {passed_over}, loads: {loads}, failures: {total}\n",
        lines.len(),
        whole.len()
    );
    for (key, (count, examples)) in &failures {
        report.push_str(&format!("{key}: {count}\n  {}\n", examples.join("\n  ")));
    }
    let _ = writeln!(std::io::stderr(), "{report}");
    assert!(failures.is_empty(), "{report}");
}

/// What a program gives with a line, or a line and its block, left blank:
/// each refusal listed, and whether the list stops short of them all.
#[derive(Default)]
struct Blanked {
    listed: Vec<Refusal>,
    cut: bool,
}

/// What `checked` refuses, as [`Blanked`] keeps it.
fn blanked_of<T>(checked: Result<T, Refused>) -> Blanked {
    checked.map_or_else(|refused| Blanked { cut: refused.more > 0, listed: refused.refusals }, |_| Blanked::default())
}

impl Blanked {
    /// Whether the program left blank gives `refusal`: lists it, or lists
    /// the same mistake in its file and counts more of it than it shows,
    /// or lists too many to show them all.
    fn gives(&self, refusal: &Refusal) -> bool {
        self.cut
            || self.listed.iter().any(|listed| {
                listed.file == refusal.file && listed.id == refusal.id && (listed.at == refusal.at || (listed.repeats > 0 && listed.message == refusal.message))
            })
    }
}

/// `text` with each written line's indentation of two spaces a level as
/// one tab a level (an odd space left as a space), and the line at
/// `deeper`, when one is named, a tab deeper still.
fn tabbed(text: &str, only: Option<usize>, deeper: Option<usize>) -> String {
    text.split('\n')
        .enumerate()
        .map(|(index, line)| {
            let spaces = line.len() - line.trim_start_matches(' ').len();
            let written = !line.trim().is_empty();
            let mut out = if written && only.is_none_or(|only| only == index) {
                format!("{}{}{}", "\t".repeat(spaces / 2), " ".repeat(spaces % 2), &line[spaces..])
            } else {
                line.to_string()
            };
            if written && deeper == Some(index) {
                out.insert(0, '\t');
            }
            out
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// What one variant of a file gave: its indentation refused with the
/// edit, which put in place leaves no refusal of indentation; refused
/// with no edit because tabs and spaces mix; or refused with no edit
/// because the file written with spaces is still refused for its
/// indentation by the reader.
#[derive(Debug, Default)]
struct Offers {
    edit: usize,
    mixed: usize,
    judged: usize,
}

impl Offers {
    /// Reads `text`, as the compile reads each file, and holds what it
    /// gives to the rule for any edit: put in place alone, its refusal
    /// is gone. `what` names the variant for a failure.
    fn hold(&mut self, text: &str, what: &str) {
        let parsed = read(text);
        let Some(indent) = parsed.refusals.iter().find(|refused| refused.id == "syntax.bad_indent") else { return };
        match &indent.write {
            Some(edit) => {
                self.edit += 1;
                let edited = support::with_edit(text, edit);
                let again: Vec<_> = read(&edited).refusals.into_iter().filter(|refused| refused.id == "syntax.bad_indent").collect();
                assert!(again.is_empty(), "{what}: the edit leaves the indentation refused: {again:#?}\n{edited}");
            }
            None => {
                let margins = text.split('\n').filter(|line| !line.trim().is_empty()).map(|line| &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]);
                if margins.clone().any(|margin| margin.contains(' ')) && margins.clone().any(|margin| margin.contains('\t')) {
                    self.mixed += 1;
                } else {
                    // Spot-check why: the file written with spaces is
                    // refused for its indentation by the reader too.
                    self.judged += 1;
                    let spaced: String = text.split('\n').map(|line| {
                        let tabs = line.len() - line.trim_start_matches('\t').len();
                        if line.trim().is_empty() { line.to_string() } else { format!("{}{}", "  ".repeat(tabs), &line[tabs..]) }
                    }).collect::<Vec<_>>().join("\n");
                    assert!(read(&spaced).refusals.iter().any(|refused| refused.id == "syntax.bad_indent"), "{what}: no edit, yet written with spaces it reads:\n{spaced}");
                }
            }
        }
    }
}

/// The edit that indents a file written with tabs, held to its rule with
/// the compiler as oracle, for every program here that compiles
/// ([`programs`]) and each of its files: indented wholly with tabs, the
/// edit is offered and gives back the file, which compiles as before; with
/// only one line indented with tabs, and with every line so and one line a
/// tab deeper, whenever the edit is offered, putting it in place leaves no
/// refusal of indentation. And a file whose lines beneath an inline value
/// are a level too deep, which the line splitter alone accepts.
#[test]
fn the_edit_of_a_file_indented_with_tabs_takes_its_refusal_away() {
    let (mut whole, mut one_line, mut one_deeper) = (Offers::default(), Offers::default(), Offers::default());
    for program in programs() {
        let files = handed(&program.files);
        assert!(check_in(&files, program.assets, program.drawings, &program.root).is_ok(), "{} compiles", program.what);
        for (at, (path, text)) in files.iter().enumerate() {
            if !path.ends_with(".pr") {
                continue;
            }
            let whole_tabs = tabbed(text, None, None);
            if whole_tabs != *text {
                let parsed = read(&whole_tabs);
                let indent = parsed.refusals.iter().find(|refused| refused.id == "syntax.bad_indent").unwrap_or_else(|| panic!("{} {path}: indented with tabs, refused", program.what));
                let odd = text.split('\n').any(|line| (line.len() - line.trim_start_matches(' ').len()) % 2 == 1 && !line.trim().is_empty());
                match &indent.write {
                    Some(edit) => {
                        whole.edit += 1;
                        let back = support::with_edit(&whole_tabs, edit);
                        assert_eq!(back, *text, "{} {path}", program.what);
                        let mut edited = files.clone();
                        edited[at].1 = back.as_str();
                        assert!(check_in(&edited, program.assets, program.drawings, &program.root).is_ok(), "{} {path}", program.what);
                    }
                    None => {
                        assert!(odd, "{} {path}: indented with tabs at whole levels, and no edit", program.what);
                        whole.mixed += 1;
                    }
                }
            }
            for index in 0..text.split('\n').count() {
                let what = format!("{} {path} line {}", program.what, index + 1);
                let only = tabbed(text, Some(index), None);
                if only != *text {
                    one_line.hold(&only, &what);
                }
                one_deeper.hold(&tabbed(text, None, Some(index)), &what);
            }
        }
    }
    let _ = writeln!(std::io::stderr(), "indented wholly with tabs: {whole:?}; one line with tabs: {one_line:?}; all with tabs and one line deeper: {one_deeper:?}");
    assert!(whole.edit > 0 && one_deeper.judged > 0);
    // Lines beneath an inline value, a level too deep: the edit is not
    // offered, since the file written with spaces is still refused.
    let mut deep = Offers::default();
    deep.hold("component App\n\tstate count = 1\n\t\tstate next = 2\n", "lines beneath an inline value");
    assert_eq!((deep.edit, deep.judged), (0, 1), "{deep:?}");
}
