//! Every remedy a place writes ([`Written`]), and every general remedy or
//! message naming a form to write that this crate's remedies were
//! reworded to, has a row here: a wrong program, and the programs made by
//! doing what the rendered fix says, by hand, one for each way it offers.
//! The wrong program is refused there with the row's id and the place's
//! own remedy; the refusal says how many ways its fix offers, and the row
//! follows exactly that many, each a program with no refusal at that
//! place. So no way is offered that is not followed.
//!
//! A place whose ways depend on what was written (the operator, the
//! types, whether a value is given in order, whether a name is in reach)
//! has a row for each case, enumerated: for arithmetic, every operator
//! with every pair of operand types it refuses; for a value that may be
//! `none`, the value written as a name, a field, a call, an index, in
//! parentheses and as an `if`; for a `match`, a subject of every type a
//! `match` is written on, with a case written in each form its type does
//! not take.
//!
//! The rows are found by an exhaustive match on [`Written`], so a new
//! remedy does not compile until it has a row, and each tag is written at
//! one place of the compiler's source. A place no program can reach says
//! why instead.
//!
//! No test here reads a message's or a fix's words: the compiler is the
//! oracle.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use primer_compile::refusals::{self, File, Refusal, Refused, Written};
use primer_compile::{Drawing, Header, compile_with_tests_in};

const HEADER: Header<'static> = Header { app: "app", experience: "followed", version: 1 };

/// A program most rows change one line of: one of each declaration a
/// remedy names, all of them right.
const BASE: &str = r#"routes nav
  home "/home"

event client started()

fn twice(x: number): number = x * 2
fn sum(a: number, b: number): number = a + b
fn three(a: number, b: number, c: number): number = a + b + c
fn identity(value: number): number = value
fn opt(x: number): option<number> = some(x)
fn all(x: number): number[] = [x]
source many(first: number): number  needs client
resource price_of: map(enum<"small", "large">, number)  needs client
resource when: moment  needs client
shape Price
  amount: number
  label: string
shape Lamp
  lamp: number
send ask(): Lamp  needs client

component App
  mutation asked: Lamp  then got
  state n = 0
  state note = "x"
  state flag = false
  state delay = 2s
  state size: enum<"small", "large"> = "small"
  state maybe: option<number> = none
  state seen: option<boolean> = none
  state names: string[] = ["a"]
  state offer: option<Price> = none
  state lists: option<number[]> = none
  derive price = Price(amount=1, label="a")
  derive d = n
  on started
    begin
  action begin
    n = 1
  action open
    nav = push(nav, path("home"))
  action asking
    send asked = ask()
  action got
    match asked
      case some(answer)
        n = answer.lamp
      case none
  action picked(x: number)
    n = x
  action noted(t: string)
    note = t
  action finish
    exit
  view
    for e in stack(nav) key=e.id
      Card(title="Hi", close=begin, choose=picked)

component Card
  props
    title: string
    close: action
    choose: action(number)
  action pick
    choose(1)
  view
    column
      text title
      button id="close" press=close
        text "Close"
      button id="pick" press=pick
        text "Pick"
"#;

/// The base's `Card` view, for a row that writes another in its place.
const CARD_VIEW: &str = "  view\n    column\n      text title\n      button id=\"close\" press=close\n        text \"Close\"\n      button id=\"pick\" press=pick\n        text \"Pick\"\n";

/// The base's test file, for the rows of a test's steps.
const TEST: &str = r#"test "it opens"
  event started
  expect ended
"#;

/// A wrong program: `main.pr`, and its test file `main.test.pr` when it
/// has tests.
#[derive(Clone)]
struct Program {
    main: String,
    tests: Option<String>,
}

impl From<String> for Program {
    fn from(main: String) -> Self {
        Self { main, tests: None }
    }
}

impl From<&str> for Program {
    fn from(main: &str) -> Self {
        Self { main: main.to_string(), tests: None }
    }
}

impl Program {
    /// The program with each change made in the file that holds it, each
    /// found exactly once in the two.
    fn changed(&self, changes: &[(&str, &str)]) -> Self {
        let mut out = self.clone();
        for (from, to) in changes {
            let in_main = out.main.matches(from).count();
            let in_tests = out.tests.as_deref().map_or(0, |tests| tests.matches(from).count());
            assert_eq!(in_main + in_tests, 1, "`{from}` is not found exactly once in:\n{}\n{}", out.main, out.tests.as_deref().unwrap_or_default());
            match out.tests.as_mut() {
                Some(tests) if in_tests == 1 => *tests = tests.replacen(from, to, 1),
                _ => out.main = out.main.replacen(from, to, 1),
            }
        }
        out
    }

    /// The program with `main.pr` made by `make`.
    fn with_main(self, make: impl FnOnce(&str) -> String) -> Self {
        Self { main: make(&self.main), tests: self.tests }
    }
}

/// One change to a file: text found once in it, and what replaces it; a
/// change with nothing to find to a file not there adds the file.
#[derive(Clone)]
struct Change {
    file: String,
    from: String,
    to: String,
}

/// A wrong program and the programs that follow its fix, one for each way
/// the fix offers.
struct Row {
    /// What the wrong program is, beside its tag, when a tag has more
    /// than one.
    what: String,
    id: &'static str,
    files: Vec<(String, String)>,
    root: &'static str,
    followed: Vec<Vec<Change>>,
    /// Whether what the fix says to write is away from the place, as a
    /// `use` or a declaration elsewhere: the place is then unchanged.
    away: bool,
}

/// The rows of a place, or why no program reaches it.
enum Case {
    Rows(Vec<Row>),
    Unreached(&'static str),
}

impl From<Row> for Case {
    fn from(row: Row) -> Self {
        Self::Rows(vec![row])
    }
}

impl Row {
    fn new(id: &'static str, files: &[(&str, &str)]) -> Self {
        Self { what: String::new(), id, files: files.iter().map(|(path, text)| (path.to_string(), text.to_string())).collect(), root: "main", followed: Vec::new(), away: false }
    }

    fn main(id: &'static str, program: impl Into<Program>) -> Self {
        let Program { main, tests } = program.into();
        let mut files = vec![("main.pr".to_string(), main)];
        files.extend(tests.map(|tests| ("main.test.pr".to_string(), tests)));
        Self { what: String::new(), id, files, root: "main", followed: Vec::new(), away: false }
    }

    /// One way of following the fix: changes to the first file that holds
    /// each, `main.pr` when none does.
    fn or(self, changes: &[(&str, &str)]) -> Self {
        let changes: Vec<(String, &str, &str)> = changes
            .iter()
            .map(|(from, to)| {
                let file = self.files.iter().find(|(_, text)| text.contains(from)).map_or("main.pr", |(path, _)| path.as_str());
                (file.to_string(), *from, *to)
            })
            .collect();
        let changes: Vec<(&str, &str, &str)> = changes.iter().map(|(file, from, to)| (file.as_str(), *from, *to)).collect();
        self.or_in(&changes)
    }

    /// One way of following the fix: changes to any file.
    fn or_in(mut self, changes: &[(&str, &str, &str)]) -> Self {
        self.followed.push(changes.iter().map(|(file, from, to)| Change { file: file.to_string(), from: from.to_string(), to: to.to_string() }).collect());
        self
    }

    fn away(mut self) -> Self {
        self.away = true;
        self
    }

    fn what(mut self, what: impl Into<String>) -> Self {
        self.what = what.into();
        self
    }
}

/// `text` with each change made, each found exactly once.
fn changed(text: &str, changes: &[(&str, &str)]) -> String {
    let mut out = text.to_string();
    for (from, to) in changes {
        assert_eq!(out.matches(from).count(), 1, "`{from}` is not found exactly once in:\n{out}");
        out = out.replacen(from, to, 1);
    }
    out
}

/// A home whose "Welcome back" `nux/text`'s tags lower and fade from
/// its second word on, then changed.
fn text_motion(changes: &[(&str, &str)]) -> String {
    const TEXT: &str = "use text-motion, text-range from \"nux/text\"\n\nroutes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  action leave\n    exit\n  view\n    for e in stack(nav) key=e.id\n      Home(close=leave)\n\ncomponent Home\n  props\n    close: action\n  view\n    column\n      text \"Welcome back\" id=\"hello\"\n      text-motion target=\"hello\" y=12 opacity=0\n        text-range unit=\"word\" offset=0.5\n      button press=close\n        text \"Close\"\n";
    changed(TEXT, changes)
}

/// A root that reads `nuxie/person`'s count of `offer_shown` as `shown`
/// and ends while it is under 3, then changed.
fn person(changes: &[(&str, &str)]) -> String {
    const PERSON: &str = "use count from \"nuxie/person\"\n\nevent client started()\n\ncomponent App\n  resource shown = count(\"offer_shown\")\n  on started\n    leave\n  action leave\n    if shown < 3\n      exit\n";
    changed(PERSON, changes)
}

/// [`person`] with a test whose steps are `steps`, then `expect ended`.
fn person_tested(steps: &str) -> Program {
    Program { main: person(&[]), tests: Some(format!("test \"it ends\"\n{steps}  expect ended\n")) }
}

/// The base with changes.
fn base(changes: &[(&str, &str)]) -> String {
    changed(BASE, changes)
}

/// The base with `d` derived from `expr` (on lines of its own when it
/// starts with a line break).
fn derive(expr: &str) -> String {
    let derived = if expr.starts_with('\n') { format!("  derive d ={expr}\n") } else { format!("  derive d = {expr}\n") };
    base(&[("  derive d = n\n", &derived)])
}

/// The line that derives `d` from `expr`, for a change.
fn derived(expr: &str) -> String {
    format!("  derive d = {expr}\n")
}

/// A row whose wrong program derives `d` from `wrong`, followed by
/// deriving it from each of `ways` in turn.
fn derive_row(id: &'static str, wrong: &str, ways: &[String]) -> Row {
    let mut row = Row::main(id, derive(wrong)).what(format!("`{wrong}`"));
    for way in ways {
        row = row.or(&[(&derived(wrong), &derived(way))]);
    }
    row
}

/// The base with a source, `look`, and a resource of the root that asks
/// it, `glow`, then changed.
fn asking(changes: &[(&str, &str)]) -> String {
    let asked = base(&[
        ("send ask(): Lamp  needs client\n", "send ask(): Lamp  needs client\nsource look(name: string): Lamp  needs server\n"),
        ("  derive d = n\n", "  resource glow = look(name=note)\n  derive d = n\n"),
    ]);
    changed(&asked, changes)
}

/// The base with `line` in `Card`'s view, after its title.
fn beside_title(line: &str) -> String {
    base(&[("      text title\n", &format!("      text title\n{line}"))])
}

/// A drawing of a circle, at the indent of `Card`'s title.
const DRAWN: &str = "      svg viewBox=\"0 0 24 24\" width=24\n        circle cx=12 cy=12 r=10\n";

/// The base with [`DRAWN`] beside `Card`'s title, and `lines` beneath its
/// `svg` after the circle.
fn drawn(lines: &str) -> String {
    beside_title(&format!("{DRAWN}{lines}"))
}

/// The base with `begin`'s line written as `line`.
fn line(line: &str) -> String {
    base(&[("  action begin\n    n = 1\n", &format!("  action begin\n    {line}\n"))])
}

/// The base with `Card`'s first line of words showing `value`, a value of
/// each type in reach: `lit`, `size`, `price` and `count`.
fn shown(value: &str) -> String {
    base(&[
        ("  action pick\n    choose(1)\n", "  state lit = false\n  state size: enum<\"small\", \"large\"> = \"small\"\n  state price = Price(amount=1, label=\"a\")\n  state count = 2\n  action pick\n    choose(1)\n"),
        ("      text title\n", &format!("      text {value}\n")),
    ])
}

/// `text`, the base or a change of it, with `Badge`, a component with a
/// prop and an action prop, declared before `Card` and used in `Card`'s
/// view as `line`.
fn using_in(text: &str, line: &str) -> String {
    changed(text, &[
        ("      text title\n", &format!("      text title\n{line}\n")),
        ("\ncomponent Card\n", "\ncomponent Badge\n  props\n    label: string\n    tap: action(number)\n  view\n    text label\n\ncomponent Card\n"),
    ])
}

/// The base with `Badge` used in `Card`'s view as `line` ([`using_in`]).
fn using(line: &str) -> String {
    using_in(BASE, line)
}

/// The base with its test file, changed.
fn tested(changes: &[(&str, &str)]) -> Program {
    Program { main: BASE.to_string(), tests: Some(TEST.to_string()) }.changed(changes)
}

/// The row of each place of the compiler that writes a remedy of its own.
fn place(by: Written) -> Case {
    use Written as W;
    match by {
        // What a place expects, for a value that may be `none`.
        W::MaybeCondition => Row::main("optional.unguarded", derive("seen ? 1 : 2"))
            .or(&[("seen ?", "seen == some(true) ?")])
            .or(&[("seen ?", "(seen == none or seen == some(true)) ?")])
            .into(),
        W::MaybeSpelled => {
            let mut rows = vec![Row::main("optional.unguarded", line("n = twice(maybe)"))
                .what("on a line")
                .or(&[("n = twice(maybe)", "n = twice(match maybe { case some(m) => m, case none => 0 })")])
                .or(&[("    n = twice(maybe)\n", "    match maybe\n      case some(m)\n        n = twice(m)\n      case none\n")])];
            rows.extend(handed_maybe(true));
            Case::Rows(rows)
        }
        W::MaybeUnspelled => Case::Rows(handed_maybe(false)),
        // What a place expects, for a value of another type.
        W::ConditionCompare => Case::Rows(conditions()),
        W::NumberAsText => Case::Rows(vec![
            Row::main("type.mismatch", line("note = n")).what("a state").or(&[("note = n", "note = `${n}`")]),
            Row::main("type.mismatch", shown("count")).what("an element's content").or(&[("text count", "text `${count}`")]),
            Row::main("type.mismatch", shown("2")).what("an element's content written out").or(&[("text 2\n", "text `${2}`\n")]),
            Row::main("type.mismatch", shown("(count * 2 + 1)")).what("an element's content worked out").or(&[("text (count * 2 + 1)", "text `${count * 2 + 1}`")]),
            Row::main("type.mismatch", shown("(match opt(count) { case some(c) => c, case none => 5 })"))
                .what("an element's content taken apart with `match`")
                .or(&[("text (match opt(count) { case some(c) => c, case none => 5 })", "text `${match opt(count) { case some(c) => c, case none => 5 }}`")]),
        ]),
        W::ItemOf => Row::main("type.mismatch", base(&[(r#"names: string[] = ["a"]"#, "names: string[] = [true]")]))
            .or(&[("[true]", r#"["a"]"#)])
            .into(),
        W::SetState => Row::main("type.mismatch", line("note = true")).or(&[("note = true", r#"note = "y""#)]).into(),
        W::SetParameter => Row::main("type.mismatch", derive("twice(true)")).or(&[("twice(true)", "twice(1)")]).into(),
        W::UnsetCustomerList => Row::main(
            "type.mismatch",
            "use unset_customer from \"nuxie/person\"\n\nevent client started()\n\ncomponent App\n  on started\n    clear\n  action clear\n    unset_customer(\"goal\")\n",
        )
        .or(&[("unset_customer(\"goal\")", "unset_customer([\"goal\"])")])
        .into(),
        W::SetReceives => Row::main("type.mismatch", line("noted(true)")).or(&[("noted(true)", r#"noted("y")"#)]).into(),
        W::SetActionProp => Row::main("type.mismatch", base(&[("    choose(1)\n", "    choose(true)\n")])).or(&[("choose(true)", "choose(1)")]).into(),
        W::SetProp => Row::main("type.mismatch", base(&[(r#"Card(title="Hi""#, "Card(title=true")])).or(&[("title=true", r#"title="Hi""#)]).into(),
        W::SetField => Row::main("type.mismatch", derive(r#"Price(amount="x", label="a")"#)).or(&[(r#"amount="x""#, "amount=1")]).into(),
        W::SetReturns => Row::main("type.mismatch", base(&[("fn identity(value: number): number = value\n", "fn identity(value: number): number = true\n")]))
            .or(&[("number = true", "number = value")])
            .into(),
        W::SetResource => Row::main(
            "type.mismatch",
            tested(&[("  event started\n", "  given count_seen = true\n  event started\n")]).changed(&[
                ("fn twice(x: number): number = x * 2\n", "resource count_seen: number  needs client\nfn twice(x: number): number = x * 2\n"),
                ("  derive d = n\n", "  derive d = count_seen\n"),
            ]),
        )
        .or(&[("given count_seen = true", "given count_seen = 1")])
        .into(),
        W::PlainGiven => Row::main(
            "type.mismatch",
            tested(&[("  event started\n", "  given rated = true\n  event started\n")]).changed(&[
                ("fn twice(x: number): number = x * 2\n", "source rate(): number  needs client\nfn twice(x: number): number = x * 2\n"),
                ("  derive d = n\n", "  resource rated = rate()\n  derive d = rated\n"),
            ]),
        )
        .or(&[("given rated = true", "given rated = 1")])
        .into(),
        W::SetAnswer => Row::main(
            "type.mismatch",
            tested(&[("  event started\n  expect ended\n", "  event started\n  ask answers lamp=true\n  expect ended\n"), ("  on started\n    begin\n", "  on started\n    asking\n")]),
        )
        .or(&[("lamp=true", "lamp=1")])
        .into(),
        W::SetExpect => Row::main("type.mismatch", tested(&[("  expect ended\n", "  expect state n == true\n")])).or(&[("n == true", "n == 1")]).into(),
        W::PlainListIndex => Row::main("type.mismatch", derive(r#"names.at("a")"#)).or(&[(r#"names.at("a")"#, "names.at(0)")]).into(),
        W::PlainMapKey => Row::main("type.mismatch", base(&[("  derive d = n\n", "  derive costs = price_of\n  derive d = costs[1]\n")]))
            .or(&[("costs[1]", "costs[\"small\"]")])
            .into(),
        W::PlainLabel => Row::main("type.mismatch", base(&[("button id=\"pick\" press=pick", "button id=\"pick\" press=pick label=true")]))
            .or(&[("label=true", "label=\"Pick\"")])
            .into(),
        W::PlainRole => Row::main("type.mismatch", base(&[("    column\n      text title\n", "    column role=title\n      text title\n")]))
            .or(&[("role=title", "role=\"group\"")])
            .into(),
        W::PlainContent => Case::Rows(vec![
            Row::main("type.mismatch", shown("lit"))
                .what("a yes or no")
                .or(&[("text lit", "text \"On\"")])
                .or(&[("text lit", "text (lit ? \"On\" : \"Off\")")]),
            Row::main("type.mismatch", shown("price"))
                .what("a shape")
                .or(&[("text price", "text \"Price\"")])
                .or(&[("text price", "text `${price.amount}`")]),
        ]),
        W::PlainOperand => Case::Unreached(
            "an operand of `-` or a template part is held to a type only when it may be `none`, which is refused as `optional.unguarded` with the remedies for a value that may be `none`",
        ),
        W::PlainRefused => Case::Unreached("every parameter and rest a call's value is held to has a declaration written, which names the place it sets"),
        // Values.
        W::NoneNever => Row::main("type.mismatch", line("n = none")).or(&[("n = none", "n = 1")]).into(),
        W::NegativeType => derive_row("type.mismatch", "-flag", &["-n".into(), "-delay".into()]).into(),
        W::BranchesOneType => Row::main("type.mismatch", derive(r#"flag ? 1 : "x""#))
            .or(&[(r#": "x""#, ": 2")])
            .or(&[("? 1", r#"? "y""#)])
            .into(),
        W::TemplateShowsWhole => Case::Rows(vec![
            Row::main("type.mismatch", derive("`${price}`"))
                .what("a shape")
                .or(&[("`${price}`", "`${price.amount}`")])
                .or(&[("`${price}`", "`${describe(price)}`"), ("shape Price\n", "fn describe(p: Price): string = p.label\nshape Price\n")]),
            Row::main("type.mismatch", derive("`${names}`"))
                .what("a list")
                .or(&[("`${names}`", "`${describe(names)}`"), ("shape Price\n", "fn describe(xs: string[]): string = match first(xs) { case some(x) => x, case none => \"\" }\nshape Price\n")]),
        ]),
        W::ListOneType => Case::Unreached(
            "a list is handed a hint only where every item takes its type from its place (`none`, a value two enums share, an `open` field, or a list of them), so each item takes the hint and they agree",
        ),
        W::ListOneTypeHint => Row::main("type.mismatch", derive(r#"[1, "x"]"#)).or(&[(r#"[1, "x"]"#, "[1, 2]")]).into(),
        W::PendingAlone => Case::Rows(vec![
            Row::main("name.wrong_role", derive("pending")).what("`pending`").or(&[("derive d = pending", "derive d = pending(asked)")]),
            Row::main("name.wrong_role", derive("failed")).what("`failed`").or(&[("derive d = failed", "derive d = failed(asked)")]),
            Row::main("name.wrong_role", asking(&[("  derive d = n\n", "  derive d = current\n")])).what("`current`").or(&[("derive d = current", "derive d = current(glow)")]),
        ]),
        W::SinceAlone => Row::main("name.wrong_role", derive("since")).or(&[("derive d = since", "derive d = since(when)")]).into(),
        W::SinceForm => Case::Rows(vec![
            Row::main("since.argument", derive("since()")).what("no value").or(&[("since()", "since(when)")]),
            Row::main("since.argument", derive("since(of=when)")).what("a named value").or(&[("since(of=when)", "since(when)")]),
        ]),
        W::SinceNotFact => Row::main("since.argument", derive("since(flag)"))
            .what("`since(flag)`")
            .or(&[("routes nav\n", "use app from \"nux/app\"\n\nroutes nav\n"), ("derive d = since(flag)", "derive d = since(app.open)")])
            .or(&[("derive d = since(flag)", "derive d = since(when)")])
            .into(),
        W::SinceCaseName => Row::main(
            "since.argument",
            base(&[
                ("routes nav\n", "use app from \"nux/app\"\n\nroutes nav\n"),
                ("  derive d = n\n", "  derive d = match some(app.open) { case some(h) => since(h), case none => none }\n"),
            ]),
        )
        .what("`match some(app.open) { case some(h) => since(h), case none => none }`")
        .or(&[("since(h)", "since(app.open)")])
        .into(),
        W::SinceLength => derive_row("since.argument", "since(delay)", &["since(when) >= delay".into()]).into(),
        W::SinceType => derive_row("since.argument", "since(n)", &["since(when)".into()]).into(),
        W::WordNotValue => Row::main("name.wrong_role", derive("exit")).or(&[("derive d = exit", "derive d = n")]).into(),
        W::ActionRead => Row::main("name.wrong_role", derive("finish"))
            .or(&[("derive d = finish", "derive d = n"), ("  action begin\n    n = 1\n", "  action begin\n    finish\n")])
            .or(&[("derive d = finish", "derive d = n"), ("close=begin", "close=finish")])
            .into(),
        W::TaskRead => Row::main(
            "name.wrong_role",
            base(&[("  derive d = n\n", "  derive d = later\n"), ("  action finish\n", "  task later  when flag\n    after(next 18:00, finish)\n  action finish\n")]),
        )
        .or(&[("derive d = later", "derive d = n")])
        .into(),
        W::CallableRead => Case::Rows(vec![
            Row::main("name.wrong_role", derive("twice")).what("by its name").or(&[("derive d = twice", "derive d = twice(1)")]),
            Row::main("name.unknown", derive("twic")).what("spelled near its name").or(&[("derive d = twic", "derive d = twice(1)")]),
        ]),
        W::ExternRead => Row::main("name.wrong_role", derive("ask")).or(&[("derive d = ask", "derive d = asked")]).into(),
        // Sources and the resources that ask them.
        W::SourceRead => Case::Rows(vec![
            Row::main("name.wrong_role", asking(&[("  derive d = n\n", "  derive d = look\n")])).what("by its name").or(&[("derive d = look", "derive d = glow.lamp")]),
            Row::main("name.unknown", asking(&[("  derive d = n\n", "  derive d = looks\n")])).what("spelled near its name").or(&[("derive d = looks", "derive d = glow.lamp")]),
        ]),
        W::SourceReadShape => Row::main(
            "name.wrong_role",
            base(&[("send ask(): Lamp  needs client\n", "send ask(): Lamp  needs client\nsource profile()  needs server\n"), ("  derive d = n\n", "  derive d = n\n  derive p = profile.plan\n")]),
        )
        .or(&[
            ("source profile()  needs server\n", "source profile()  needs server\nshape Profile\n  plan: option<string>\n"),
            ("  derive p = profile.plan\n", "  resource profile_answer: Profile = profile()\n  derive p = profile_answer.plan\n"),
        ])
        .into(),
        W::SourceReadNamed => Row::main(
            "name.wrong_role",
            base(&[("send ask(): Lamp  needs client\n", "send ask(): Lamp  needs client\nsource toggle(name: string): boolean  needs server\n"), ("  derive d = n\n", "  derive d = n\n  derive b = toggle.beta\n")]),
        )
        .or(&[("  derive b = toggle.beta\n", "  resource beta = toggle(\"beta\")\n  derive b = beta\n")])
        .into(),
        W::SourceReadHeld => Row::main(
            "name.wrong_role",
            base(&[
                ("send ask(): Lamp  needs client\n", "send ask(): Lamp  needs client\nsource profile()  needs server\nshape Profile\n  plan: option<string>\n"),
                ("  derive d = n\n", "  resource held: Profile = profile()\n  derive d = n\n  derive p = profile.plan\n"),
            ]),
        )
        .or(&[("  derive p = profile.plan\n", "  derive p = held.plan\n")])
        .into(),
        W::SourceHandedMore => Row::main(
            "call.arguments",
            base(&[
                ("send ask(): Lamp  needs client\n", "send ask(): Lamp  needs client\nsource pick(name: string)  needs server\n"),
                ("  derive d = n\n", "  derive d = n\n  derive chosen = pick(\"chosen\", Lamp)\n"),
            ]),
        )
        .or(&[("  derive chosen = pick(\"chosen\", Lamp)\n", "  resource lamp: Lamp = pick(\"chosen\")\n")])
        .into(),
        W::SourceCalled => Case::Rows(vec![
            Row::main("name.wrong_role", asking(&[("  derive d = n\n", "  derive d = look(name=note)\n")]))
                .what("by its name")
                .or(&[("derive d = look(name=note)", "derive d = glow.lamp")]),
            Row::main("name.unknown", asking(&[("  derive d = n\n", "  derive d = looks(name=note)\n")]))
                .what("spelled near its name")
                .or(&[("derive d = looks(name=note)", "derive d = glow.lamp")]),
        ]),
        W::ReadNotSource => Row::main("name.wrong_role", asking(&[("resource glow = look(name=note)", "resource glow = twice(1)")]))
            .or(&[("resource glow = twice(1)", "resource glow = look(name=note)")])
            .into(),
        W::NotAsked => Row::main("name.wrong_role", asking(&[("  action begin\n    n = 1\n", "  action begin\n    refresh n\n")])).or(&[("refresh n", "refresh glow")]).into(),
        W::SendAnswerShape => Row::main("send.answer_type", base(&[("send ask(): Lamp  needs client\n", "send ask(): Lamp  needs client\nsend count(): number  needs server\n")]))
            .or(&[("send count(): number  needs server\n", "shape Count\n  value: number\nsend count(): Count  needs server\n")])
            .into(),
        W::SendRead => Row::main("name.wrong_role", changed(&derive("shown"), &[("fn twice(x: number): number = x * 2\n", "send shown(name: string)  needs server\nfn twice(x: number): number = x * 2\n")]))
            .or(&[("derive d = shown", "derive d = n"), ("  action begin\n    n = 1\n", "  action begin\n    shown(name=\"a\")\n")])
            .into(),
        W::ComponentRead => Row::main("name.wrong_role", derive("Card")).or(&[("derive d = Card", "derive d = n")]).into(),
        W::StyleRead => Row::main("name.wrong_role", changed(&derive("Look"), &[("shape Price\n", "style Look\n  padding=4\nshape Price\n")]))
            .or(&[("derive d = Look", "derive d = n")])
            .into(),
        W::EventRead => Row::main("name.wrong_role", changed(&derive("opened"), &[("fn twice(x: number): number = x * 2\n", "event client opened()\nfn twice(x: number): number = x * 2\n")]))
            .or(&[("derive d = opened", "derive d = n")])
            .into(),
        W::ThemeColorRead => Case::Rows(vec![
            Row::main(
                "name.unknown",
                base(&[
                    ("shape Price\n", "theme\n  rose = #e11d48\nshape Price\n"),
                    ("  action pick\n    choose(1)\n", "  state liked = false\n  state tint = \"#6b7280\"\n  action pick\n    choose(1)\n"),
                    ("      text title\n", "      text title color=(liked ? rose : tint)\n"),
                ]),
            )
            .what("a value a tag gives a color")
            .or(&[("color=(liked ? rose : tint)", "color=\"rose\"")]),
            Row::main("name.unknown", changed(&derive("rose"), &[("shape Price\n", "theme\n  rose = #e11d48\nshape Price\n")]))
                .what("a value read elsewhere")
                .or(&[("derive d = rose", "derive d = n"), ("      text title\n", "      text title color=\"rose\"\n")]),
        ]),
        // A view's look (`check::look`).
        W::LookUnquoted => Case::Rows(vec![
            Row::main("value.unquoted", base(&[("    column\n      text title\n", "    column align-items=center\n      text title\n")]))
                .what("a word")
                .or(&[("align-items=center", "align-items=\"center\"")]),
            Row::main("value.unquoted", base(&[("    column\n      text title\n", "    column width=100%\n      text title\n")]))
                .what("a percent")
                .or(&[("width=100%", "width=\"100%\"")]),
            Row::main("value.unquoted", base(&[("    column\n      text title\n", "    column padding-top=calc(env(safe-area-inset-top) + 8)\n      text title\n")]))
                .what("a function")
                .or(&[("padding-top=calc(env(safe-area-inset-top) + 8)", "padding-top=\"calc(env(safe-area-inset-top) + 8)\"")]),
            Row::main(
                "value.unquoted",
                base(&[("shape Price\n", "theme\n  rose = #e11d48\nshape Price\n"), ("    column\n      text title\n", "    column\n      text title color=rose\n")]),
            )
            .what("a token")
            .or(&[("color=rose", "color=\"rose\"")]),
        ]),
        W::LookNotMember => Case::Rows(vec![
            Row::main("enum.not_member", base(&[("    column\n      text title\n", "    column align-items=cener\n      text title\n")]))
                .what("a word near one of them")
                .or(&[("align-items=cener", "align-items=\"center\"")]),
            Row::main("enum.not_member", base(&[("    column\n      text title\n", "    column align-items=\"middle\"\n      text title\n")]))
                .what("a word near none of them")
                .or(&[("align-items=\"middle\"", "align-items=\"flex-start\"")]),
        ]),
        W::LookTakes => Case::Rows(vec![
            Row::main("style.value", base(&[("    column\n      text title\n", "    column width=auto\n      text title\n")]))
                .what("a word")
                .or(&[("width=auto", "width=24")]),
            Row::main("style.value", base(&[("    column\n      text title\n", "    column width=none\n      text title\n")]))
                .what("`none`")
                .or(&[("width=none", "width=24")]),
        ]),
        W::WeightWord => Row::main("style.value", base(&[("      text title\n", "      text title font-weight=bold\n")])).or(&[("font-weight=bold", "font-weight=700")]).into(),
        W::QuotedNumber => Row::main("style.value", base(&[("    column\n      text title\n", "    column gap=\"12\"\n      text title\n")])).or(&[("gap=\"12\"", "gap=12")]).into(),
        W::ThemeUnquoted => Row::main("value.unquoted", base(&[("shape Price\n", "theme\n  rose = light-dark(#e11d48, #fb7185)\nshape Price\n")]))
            .or(&[("rose = light-dark(#e11d48, #fb7185)", "rose = \"light-dark(#e11d48, #fb7185)\"")])
            .into(),
        // A value of an enum, and text where one is wanted.
        W::ValueUnquoted => Row::main("value.unquoted", line("size = large")).or(&[("size = large", "size = \"large\"")]).into(),
        W::ValueNotMember => Row::main("enum.not_member", line("size = tiny")).or(&[("size = tiny", "size = \"small\"")]).into(),
        W::TextNotMember => Row::main("enum.not_member", line("size = \"tiny\"")).or(&[("size = \"tiny\"", "size = \"small\"")]).into(),
        W::CompareNotMember => derive_row("enum.not_member", "size == \"tiny\" ? 1 : 2", &["size == \"small\" ? 1 : 2".into()]).into(),
        W::AttributeUnquoted => Case::Rows(vec![
            Row::main("value.unquoted", routed(&[(" presentation=\"sheet\" swipe", " presentation=sheet swipe")]))
                .what("a row's presentation")
                .or(&[(" presentation=sheet swipe", " presentation=\"sheet\" swipe")]),
            Row::main("value.unquoted", routed(&[(" swipe=\"close\"\n", " swipe=\"close\" detent=medium\n")]))
                .what("a sheet's height")
                .or(&[(" detent=medium\n", " detent=\"medium\"\n")]),
            Row::main("value.unquoted", base(&[("    column\n      text title\n", "    column role=group\n      text title\n")]))
                .what("a role")
                .or(&[("role=group", "role=\"group\"")]),
        ]),
        W::AttributeNoneUnquoted => Row::main("value.unquoted", routed(&[(DETAIL_ROW, "        Card(title=e.params.id, open=open, close=close)  presentation=none\n")]))
            .or(&[(" presentation=none\n", " presentation=\"none\"\n")])
            .into(),
        W::AttributeNotMember => Case::Rows(vec![
            Row::main("enum.not_member", routed(&[(" presentation=\"sheet\" swipe", " presentation=\"drawer\" swipe")]))
                .what("a word near none of them")
                .or(&[(" presentation=\"drawer\" swipe", " presentation=\"push\" swipe")]),
            Row::main("enum.not_member", routed(&[(" presentation=\"sheet\" swipe", " presentation=shet swipe")]))
                .what("a word near one of them")
                .or(&[(" presentation=shet swipe", " presentation=\"sheet\" swipe")]),
        ]),
        W::AttributeNamesValue => Case::Rows(vec![
            Row::main("type.mismatch", routed(&[(ROUTER_CLOSE, "  state sheet = false\n  action close\n    nav = back(nav)\n"), (" presentation=\"sheet\" swipe", " presentation=sheet swipe")]))
                .what("a row's presentation")
                .or(&[(" presentation=sheet swipe", " presentation=\"sheet\" swipe")]),
            Row::main("type.mismatch", base(&[("  action pick\n    choose(1)\n", "  state group = false\n  action pick\n    choose(1)\n"), ("    column\n      text title\n", "    column role=group\n      text title\n")]))
                .what("a role")
                .or(&[("role=group", "role=\"group\"")]),
        ]),
        W::FailsUnquoted => Row::main("value.unquoted", tested(&[("  on started\n    begin\n", "  on started\n    asking\n"), ("  event started\n", "  event started\n  ask fails offline\n")]))
            .or(&[("ask fails offline", "ask fails \"offline\"")])
            .into(),
        W::FailsNotMember => Row::main("enum.not_member", tested(&[("  on started\n    begin\n", "  on started\n    asking\n"), ("  event started\n", "  event started\n  ask fails \"slow\"\n")]))
            .or(&[("ask fails \"slow\"", "ask fails \"offline\"")])
            .into(),
        // The fix writes on the state's line, away from the read.
        W::MismatchAtDeclaration => Row::main("type.mismatch", changed(&line("size = picked"), &[("  state flag = false\n", "  state flag = false\n  state picked = \"small\"\n")]))
            .or(&[("  state picked = \"small\"\n", "  state picked: enum<\"small\", \"large\"> = \"small\"\n")])
            .away()
            .into(),
        W::OptionalField => Case::Rows(maybe_reads(MAYBE_PRICES, |of| format!("{of}.amount"), |of| vec![format!("match {of} {{ case some(p) => p.amount, case none => 0 }}")], None)),
        W::ProductTrialField => Row::main(
            "shape.unknown_field",
            "use product from \"nux/store\"\n\nevent client started()\n\ncomponent App\n  resource plan = product(ios=\"app.pro\", android=\"pro\")\n  state free = false\n  on started\n    begin\n  action begin\n    free = plan.trial_days != none\n",
        )
        .or(&[(
            "plan.trial_days != none",
            "plan.offer == some(\"free_trial\") and plan.offer_period == some(\"week\") and plan.offer_units == some(1) and plan.offer_periods == some(1) and plan.offer_eligible == some(true)",
        )])
        .into(),
        W::ListFieldSpelled => derive_row("type.mismatch", "names.length", &["first(names)".into()]).into(),
        W::ListFieldUnspelled => derive_row("type.mismatch", "all(1).length", &["all(1).at(0)".into()]).into(),
        W::NoFields => derive_row("type.mismatch", "n.amount", &["price.amount".into()]).into(),
        W::OptionalIndex => Case::Rows(maybe_reads(MAYBE_LISTS, |of| format!("{of}.at(0)"), |of| vec![format!("match {of} {{ case some(xs) => xs.at(0), case none => none }}")], None)),
        W::NotIndexable => derive_row("type.mismatch", "n[\"small\"]", &["price_of[\"small\"]".into()]).into(),
        W::SomeOfOption => derive_row("option.nested", "some(maybe)", &["maybe".into()]).into(),
        W::FirstNotList => derive_row("type.mismatch", "first(n)", &["first(names)".into()]).into(),
        W::MapNoAt => derive_row("map.no_at", "price_of.at(size)", &["price_of[size]".into()]).into(),
        W::FallbackNever => Case::Rows(vec![
            derive_row("optional.coalesce_subject", "n ?? 0", &["n".into()]).what("of a plain value"),
            derive_row("optional.coalesce_subject", "n ?? maybe", &["some(n)".into()]).what("of a plain value with an option right"),
            derive_row("optional.coalesce_subject", "n ?? seen", &["n".into()]).what("of a plain value with a mismatched option right"),
        ]),
        W::QuestionDotNever => derive_row("option.question_dot", "price?.amount", &["price.amount".into()]).into(),
        W::MatchUnknownCase => derive_row(
            "match.unknown_case",
            "match size { case \"smal\" => 1, case \"large\" => 2 }",
            &["match size { case \"small\" => 1, case \"large\" => 2 }".into()],
        )
        .into(),
        W::ValueNeeded => derive_row("option.value_needed", "true ? 2 : none", &["true ? some(2) : none".into()]).into(),
        W::ComparedNeedsSome => derive_row("option.value_needed", "maybe == 2", &["maybe == some(2)".into()]).into(),
        W::ListIndex => Case::Rows(vec![
            derive_row("list.index", "names[0]", &["first(names)".into()]).what("at 0"),
            derive_row("list.index", "names[n]", &["names.at(n)".into()]).what("at a place"),
            Row::main(
                "list.index",
                base(&[
                    ("fn all(x: number): number[] = [x]\n", "fn all(x: number): number[] = [x]\nfn first(xs: string[]): option<string> = none\n"),
                    ("  derive d = n\n", "  derive d = names[0]\n"),
                ]),
            )
            .or(&[("names[0]", "names.at(0)")])
            .what("at 0 when `first` is the author's"),
        ]),
        W::CaseForm => Case::Rows(case_forms()),
        W::QuestionMark => Row::main("option.question_mark", base(&[("  state maybe: option<number> = none\n", "  state maybe: number? = none\n")]))
            .or(&[("number?", "option<number>")])
            .into(),
        W::RequestAsValue => Row::main("name.wrong_role", derive("exit()"))
            .or(&[("derive d = exit()", "derive d = n"), ("  action begin\n    n = 1\n", "  action begin\n    exit\n")])
            .into(),
        W::RunsCalled => Row::main("name.wrong_role", derive("finish()"))
            .or(&[("derive d = finish()", "derive d = twice(1)"), ("  action begin\n    n = 1\n", "  action begin\n    finish\n")])
            .into(),
        W::NotCallable => derive_row("name.wrong_role", "n(1)", &["n".into(), "twice(1)".into()]).into(),
        // Shapes written out.
        W::ShapeUnnamedField => Row::main("call.arguments", derive(r#"Price(1, "a")"#)).or(&[(r#"Price(1, "a")"#, r#"Price(amount=1, label="a")"#)]).into(),
        W::ShapeFieldTwice => Row::main("call.arguments", derive(r#"Price(amount=1, amount=2, label="a")"#)).or(&[(", amount=2", "")]).into(),
        W::ShapeNeedsOne => Row::main("call.arguments", derive("Price(amount=1)")).or(&[("Price(amount=1)", r#"Price(amount=1, label="a")"#)]).into(),
        W::ShapeNeedsMany => Row::main("call.arguments", derive("Price()")).or(&[("Price()", r#"Price(amount=1, label="a")"#)]).into(),
        // Calls.
        W::OverflowFixed => Row::main("call.arguments", derive("identity(1, 2)")).or(&[("identity(1, 2)", "identity(1)")]).into(),
        W::UnsetCustomerMany => Row::main(
            "call.arguments",
            "use unset_customer from \"nuxie/person\"\n\nevent client started()\n\ncomponent App\n  on started\n    clear\n  action clear\n    unset_customer(\"plan\", \"goal\")\n",
        )
        .or(&[("unset_customer(\"plan\", \"goal\")", "unset_customer([\"plan\", \"goal\"])")])
        .into(),
        W::UnknownParameter => Row::main("call.arguments", derive("twice(x=1, zzzzzz=2)")).or(&[(", zzzzzz=2", "")]).into(),
        W::GivenTwiceInOrder => Row::main("call.arguments", derive("twice(x=1, 2)")).or(&[("twice(x=1, 2)", "twice(x=1)")]).into(),
        W::GivenTwice => Row::main("call.arguments", derive("twice(x=1, x=2)")).or(&[("twice(x=1, x=2)", "twice(x=1)")]).into(),
        W::NeedsOne => Case::Rows(vec![
            derive_row("call.arguments", "sum(a=1)", &["sum(a=1, b=2)".into()]),
            derive_row("call.arguments", "sum(1)", &["sum(1, b=2)".into(), "sum(1, 2)".into()]),
            derive_row("call.arguments", "sum(b=2)", &["sum(a=1, b=2)".into(), "sum(1, b=2)".into()]),
        ]),
        W::NeedsMany => Case::Rows(vec![
            derive_row("call.arguments", "sum()", &["sum(a=1, b=2)".into(), "sum(1, 2)".into()]),
            derive_row("call.arguments", "three(b=2)", &["three(a=1, b=2, c=3)".into()]),
            derive_row("call.arguments", "three(1)", &["three(1, b=2, c=3)".into(), "three(1, 2, 3)".into()]),
        ]),
        // Operators.
        W::CompareNever => Row::main("type.mismatch", derive("n == none")).or(&[("n == none", "n == 1")]).into(),
        W::CompareTypes => Row::main("type.mismatch", derive(r#"n == "x""#)).or(&[(r#"n == "x""#, "n == 1")]).or(&[(r#"n == "x""#, r#"note == "x""#)]).into(),
        W::CompareNamesMember => Row::main("type.mismatch", base(&[("  state flag = false\n", "  state flag = false\n  state small = false\n"), ("  derive d = n\n", "  derive d = size == small\n")]))
            .or(&[("size == small", "size == \"small\"")])
            .into(),
        W::OrderTypes => Case::Rows(orderings()),
        W::NumberAsLength => derive_row("type.mismatch", "delay > 3", &["delay > 3s".into()]).into(),
        W::TextPlus => Case::Rows(sums(Sum::TextPlus)),
        W::ArithmeticTypes => Case::Rows(sums(Sum::Arithmetic)),
        W::OptionalOperand => Case::Rows(maybe_reads(MAYBE_NUMBERS, |of| format!("{of} + 1"), |of| vec![format!("(match {of} {{ case some(v) => v, case none => 0 }}) + 1")], None)),
        // `match`.
        W::MatchSubject => Case::Rows(subject_rows()),
        W::CaseEmpty => Case::Rows(vec![
            // A `match` with a `case some(v)` may hold nothing in a case.
            Row::main("syntax.nothing_beneath", line("match maybe\n      case none"))
                .what("a case of lines")
                .or(&[("    match maybe\n      case none\n", "    match maybe\n      case none\n        n = 1\n")])
                .or(&[("    match maybe\n      case none\n", "    match maybe\n      case none => n = 1\n")])
                .or(&[("    match maybe\n      case none\n", "    if maybe == none\n      n = 1\n")]),
            Row::main(
                "syntax.nothing_beneath",
                base(&[
                    ("  action pick\n", "  state chosen: option<enum<\"small\", \"large\">> = none\n  action pick\n"),
                    ("      text title\n", "      match chosen\n        case none\n"),
                ]),
            )
            .what("a case of a view")
            .or(&[("        case none\n", "        case none\n          text \"None yet\"\n")])
            .or(&[("        case none\n", "        case none => text \"None yet\"\n")])
            .or(&[("      match chosen\n        case none\n", "      if chosen == none\n        text \"None yet\"\n")]),
        ]),
        W::CasesOneType => Row::main("type.mismatch", derive("match maybe { case none => \"none\", case some(m) => 2 }")).or(&[("case some(m) => 2", "case some(m) => \"some\"")]).into(),
        // Lines of an action.
        W::LineWord => Row::main("name.wrong_role", line("since")).or(&[("    since\n", "    finish\n")]).into(),
        W::SinceBrackets => Row::main("syntax.after_end", derive("since when")).or(&[("since when", "since(when)")]).into(),
        W::GivenQuoted => Row::main(
            "syntax.expected",
            tested(&[
                ("send ask(): Lamp  needs client\n", "send ask(): Lamp  needs client\nsource pick(name: string)  needs server\n"),
                ("  derive d = n\n", "  resource chosen: enum<\"small\", \"large\"> = pick(\"chosen\")\n  derive d = chosen == \"large\" ? 1 : n\n"),
                ("  event started\n", "  given pick \"chosen\" = \"large\"\n  event started\n"),
            ]),
        )
        .or(&[("given pick \"chosen\"", "given chosen")])
        .into(),
        W::FnNoBody => Row::main("fn.no_body", base(&[("fn all(x: number): number[] = [x]\n", "fn all(x: number): number[] = [x]\nfn fee(code: string): number\n")]))
            .or(&[("fn fee(code: string): number\n", "fn fee(code: string): number = 1\n")])
            .or(&[
                ("fn fee(code: string): number\n", "source fee(code: string): number  needs server\n"),
                ("  derive d = n\n", "  resource fee_now = fee(code=\"a\")\n  derive d = n\n"),
            ])
            .into(),
        W::EnumDeclaration => Row::main("enum.declaration", base(&[("  state n = 0\n", "  enum Plan annual monthly\n  state plan: Plan = \"annual\"\n  state n = 0\n")]))
            .or(&[("  enum Plan annual monthly\n  state plan: Plan = \"annual\"\n", "  state plan: enum<\"annual\", \"monthly\"> = \"annual\"\n")])
            .into(),
        W::EnumMemberUnquoted => Row::main("enum.member_unquoted", base(&[("  state size: enum<\"small\", \"large\">", "  state size: enum<small, \"large\">")]))
            .or(&[("enum<small, ", "enum<\"small\", ")])
            .into(),
        W::EnumMemberTwice => Row::main("enum.member_twice", base(&[("  state size: enum<\"small\", \"large\">", "  state size: enum<\"small\", \"large\", \"small\">")]))
            .or(&[(", \"large\", \"small\">", ", \"large\">")])
            .into(),
        W::IfThenLine => Row::main("line.if_then", line("if flag then finish else open")).or(&[("    if flag then finish else open\n", "    if flag\n      finish\n    else\n      open\n")]).into(),
        W::ChoiceColonSpaces => Row::main("choice.colon_spaces", derive("flag ? 10:20")).or(&[("flag ? 10:20", "flag ? 10 : 20")]).into(),
        W::IfThenValue => Row::main("value.if_then", derive("if flag then 1 else 2")).or(&[("if flag then 1 else 2", "flag ? 1 : 2")]).into(),
        W::HidesState => Row::main("name.hides_state", base(&[("  action picked(x: number)\n    n = x\n", "  action picked(n: number)\n    n = n\n")]))
            .or(&[("  action picked(n: number)\n    n = n\n", "  action picked(new_n: number)\n    n = new_n\n")])
            .into(),
        // Lines of a view.
        W::MatchInView => Case::Rows(vec![
            Row::main(
                "view.match",
                base(&[
                    ("  action pick\n", "  state chosen: option<enum<\"small\", \"large\">> = none\n  action pick\n"),
                    ("      text title\n", "      text id=\"sized\"\n        match chosen\n          case none => \"None yet\"\n          case some(c) => \"Chosen\"\n"),
                ]),
            )
            .what("beneath an element that shows nothing")
            .or(&[
                ("    choose(1)\n  view\n", "    choose(1)\n  derive sized = match chosen { case none => \"None yet\", case some(c) => \"Chosen\" }\n  view\n"),
                ("      text id=\"sized\"\n        match chosen\n          case none => \"None yet\"\n          case some(c) => \"Chosen\"\n", "      text sized id=\"sized\"\n"),
            ]),
            Row::main(
                "view.match",
                base(&[
                    ("  action pick\n", "  state chosen: option<enum<\"small\", \"large\">> = none\n  action pick\n"),
                    (CARD_VIEW, "  view\n    match chosen\n      case none => \"None yet\"\n      case some(c) => \"Chosen\"\n"),
                ]),
            )
            .what("at the top of a view")
            .or(&[("      case none => \"None yet\"\n      case some(c) => \"Chosen\"\n", "      case none => text \"None yet\"\n      case some(c) => text \"Chosen\"\n")])
            .or(&[
                ("    choose(1)\n  view\n", "    choose(1)\n  derive sized = match chosen { case none => \"None yet\", case some(c) => \"Chosen\" }\n  view\n"),
                ("  view\n    match chosen\n      case none => \"None yet\"\n      case some(c) => \"Chosen\"\n", "  view\n    text sized\n"),
            ]),
            Row::main(
                "view.match",
                base(&[
                    ("  action pick\n", "  state chosen: option<enum<\"small\", \"large\">> = none\n  action pick\n"),
                    (CARD_VIEW, "  view\n    match chosen\n      case none => none\n      case some(c) => text \"Chosen\"\n"),
                ]),
            )
            .what("a case that gives `none`")
            .or(&[("    match chosen\n      case none => none\n      case some(c) => text \"Chosen\"\n", "    if chosen != none\n      text \"Chosen\"\n")])
            .or(&[
                ("    choose(1)\n  view\n", "    choose(1)\n  derive sized = match chosen { case none => \"\", case some(c) => \"Chosen\" }\n  view\n"),
                ("    match chosen\n      case none => none\n      case some(c) => text \"Chosen\"\n", "    text sized\n"),
            ]),
            Row::main(
                "view.match",
                base(&[
                    ("  action pick\n", "  state chosen: option<enum<\"small\", \"large\">> = none\n  action pick\n"),
                    ("      text title\n", "      text id=\"label\"\n        match chosen\n          case none => none\n          case some(c) => \"Chosen\"\n"),
                ]),
            )
            .what("a case that gives `none` beneath an element that shows nothing")
            .or(&[("      text id=\"label\"\n        match chosen\n          case none => none\n          case some(c) => \"Chosen\"\n", "      if chosen != none\n        text \"Chosen\" id=\"label\"\n")])
            .or(&[
                ("    choose(1)\n  view\n", "    choose(1)\n  derive sized = match chosen { case none => \"\", case some(c) => \"Chosen\" }\n  view\n"),
                ("      text id=\"label\"\n        match chosen\n          case none => none\n          case some(c) => \"Chosen\"\n", "      text sized id=\"label\"\n"),
            ]),
        ]),
        W::LineNotAction => Case::Rows(vec![
            Row::main("name.wrong_role", line("note")).what("a state").or(&[("    note\n", "    finish\n")]).or(&[("    note\n", "    note = \"y\"\n")]),
            Row::main("name.wrong_role", line("d")).what("a derive").or(&[("    d\n", "    finish\n")]),
        ]),
        W::OptionalActionProp => Row::main("prop.optional_action", base(&[("    close: action\n", "    close: option<action>\n")])).or(&[("    close: option<action>\n", "    close: action\n")]).into(),
        W::PropNotAction => Row::main("name.wrong_role", base(&[("    choose(1)\n", "    title\n")])).or(&[("    title\n", "    close\n")]).into(),
        W::InOrderCount => Row::main("call.arguments", line(r#"noted("a", "b")"#)).or(&[(r#"noted("a", "b")"#, r#"noted("a")"#)]).into(),
        W::InOrderNamed => Row::main("call.arguments", line(r#"noted(t="a")"#)).or(&[(r#"noted(t="a")"#, r#"noted("a")"#)]).into(),
        W::Alone => Row::main("call.arguments", line("exit(1)")).or(&[("exit(1)", "exit")]).into(),
        W::ButtonUnnamed => Case::Rows(vec![
            Row::main("button.unnamed", base(&[("      button id=\"pick\" press=pick\n        text \"Pick\"\n", "      button id=\"pick\" press=pick\n")]))
                .what("with nothing beneath it")
                .or(&[("      button id=\"pick\" press=pick\n", "      button id=\"pick\" press=pick\n        text \"Pick\"\n")])
                .or(&[("button id=\"pick\" press=pick", "button id=\"pick\" press=pick label=\"Pick\"")]),
            Row::main("button.unnamed", base(&[("text \"Pick\"", "text \"\"")]))
                .what("with empty text beneath it")
                .or(&[("text \"\"", "text \"Pick\"")])
                .or(&[("button id=\"pick\" press=pick", "button id=\"pick\" press=pick label=\"Pick\"")]),
            Row::main("button.unnamed", base(&[("      button id=\"pick\" press=pick\n        text \"Pick\"\n", "      button id=\"pick\" press=pick label=\"\"\n")]))
                .what("with an empty label")
                .or(&[("label=\"\"", "label=\"Pick\"")])
                .or(&[("      button id=\"pick\" press=pick label=\"\"\n", "      button id=\"pick\" press=pick label=\"\"\n        text \"Pick\"\n")]),
            Row::main("button.unnamed", format!("{}\ncomponent Tag\n  view\n    text \"Pick\"\n", base(&[("        text \"Pick\"\n", "        Tag\n")])))
                .what("with only a component's words beneath it")
                .or(&[("button id=\"pick\" press=pick", "button id=\"pick\" press=pick label=\"Pick\"")]),
            Row::main("button.unnamed", base(&[("        text \"Pick\"\n", "        symbol \"close\"\n")]))
                .what("with only a symbol beneath it")
                .or(&[("button id=\"pick\" press=pick", "button id=\"pick\" press=pick label=\"Pick\"")])
                .or(&[("symbol \"close\"", "symbol \"close\" label=\"Pick\"")]),
        ]),
        W::ButtonUnnamedUse => {
            let btn = "\ncomponent Btn\n  props\n    tap: action\n  slot\n  view\n    button press=tap\n      children\n";
            let empty_use = format!("{}{btn}", beside_title("      Btn(tap=pick)\n"));
            let symbol_use = format!("{}{btn}", beside_title("      Btn(tap=pick)\n        symbol \"close\"\n"));
            Case::Rows(vec![
                Row::main("button.unnamed", empty_use)
                    .what("with nothing passed to slotted button")
                    .or(&[("      Btn(tap=pick)\n", "      Btn(tap=pick)\n        text \"Pick\"\n")])
                    .or(&[("    button press=tap\n", "    button press=tap label=\"Pick\"\n")])
                    .away(),
                Row::main("button.unnamed", symbol_use)
                    .what("with only a symbol passed to slotted button")
                    .or(&[("    button press=tap\n", "    button press=tap label=\"Pick\"\n")])
                    .or(&[("        symbol \"close\"\n", "        symbol \"close\" label=\"Pick\"\n")])
                    .away(),
            ])
        }
        W::VideoLoopBounds => Row::main("view.unknown_attribute", beside_title("      video \"assets/intro.mp4\" loop-start=2\n"))
            .or(&[(" loop-start=2", " loop=true")])
            .into(),
        W::VideoLoading => Row::main("view.unknown_attribute", beside_title("      video \"assets/intro.mp4\" while-loading=\"blank\"\n"))
            .or(&[(" while-loading=\"blank\"", " poster=\"assets/hero.jpg\"")])
            .into(),
        W::VideoReentry => Row::main("view.unknown_attribute", beside_title("      video \"assets/intro.mp4\" on-frame-return=\"restart\"\n"))
            .or(&[(" on-frame-return=\"restart\"", "")])
            .into(),
        W::VideoCaptions => Row::main("view.unknown_attribute", beside_title("      video \"assets/intro.mp4\" captions=\"assets/sub.vtt\"\n"))
            .or(&[(" captions=\"assets/sub.vtt\"", "")])
            .into(),
        W::VideoCrop => Row::main("view.unknown_attribute", beside_title("      video \"assets/intro.mp4\" crop=\"center\"\n"))
            .or(&[(" crop=\"center\"", " fit=\"cover\"")])
            .into(),
        W::CanvasUnknownInput => {
            let main = format!("use canvas from \"nux/graphics\"\n\n{}", beside_title("      canvas \"scripts/aurora.luau\" width=200 height=120 sped=0.5\n"));
            let script = "type Inputs = {\n  speed: Input<number>,\n}\nlocal function draw(self: Inputs, renderer: Renderer) end\nreturn function(): Node<Inputs>\n  return { speed = 1, draw = draw }\nend\n";
            Row::new("canvas.unknown_input", &[("main.pr", &main), ("scripts/aurora.luau", script)])
                .or(&[(" sped=0.5", " speed=0.5")])
                .or(&[(" sped=0.5", "")])
                .into()
        }
        W::CanvasNoInputs => {
            let main = format!("use canvas from \"nux/graphics\"\n\n{}", beside_title("      canvas \"scripts/aurora.luau\" width=200 height=120 speed=0.5\n"));
            let script = "type Inputs = {}\nlocal function draw(self: Inputs, renderer: Renderer) end\nreturn function(): Node<Inputs>\n  return { draw = draw }\nend\n";
            Row::new("canvas.unknown_input", &[("main.pr", &main), ("scripts/aurora.luau", script)])
                .or(&[(" speed=0.5", "")])
                .or_in(&[("scripts/aurora.luau", "type Inputs = {}", "type Inputs = { speed: Input<number> }")])
                .into()
        }
        W::CanvasInputValue => {
            let main = format!("use canvas from \"nux/graphics\"\n\n{}", beside_title("      canvas \"scripts/aurora.luau\" width=200 height=120 speed=\"fast\"\n"));
            let script = "type Inputs = {\n  speed: Input<number>,\n}\nlocal function draw(self: Inputs, renderer: Renderer) end\nreturn function(): Node<Inputs>\n  return { speed = 1, draw = draw }\nend\n";
            Row::new("canvas.input_value", &[("main.pr", &main), ("scripts/aurora.luau", script)])
                .or(&[("speed=\"fast\"", "speed=0.6")])
                .into()
        }
        W::CanvasInputPicture => {
            let main = format!(
                "use canvas from \"nux/graphics\"\nuse picture, Picture from \"nuxie/media\"\n\n{}",
                base(&[
                    ("  state n = 0\n", "  resource lake = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"a quiet lake\")\n  state n = 0\n"),
                    ("Card(title=\"Hi\", close=begin, choose=picked)", "Card(title=\"Hi\", close=begin, choose=picked, lake=lake)"),
                    ("    choose: action(number)\n", "    choose: action(number)\n    lake: Picture\n"),
                    ("      text title\n", "      text title\n      canvas \"scripts/art.luau\" width=200 height=120 art=lake\n"),
                ]),
            );
            let script = "type Inputs = {\n  art: Input<Image>,\n}\nlocal function draw(self: Inputs, renderer: Renderer) end\nreturn function(): Node<Inputs>\n  return { draw = draw }\nend\n";
            Row::new("canvas.input_value", &[("main.pr", &main), ("scripts/art.luau", script)])
                .or(&[("art=lake", "art=lake.address")])
                .or(&[("art=lake", "art=\"assets/hero.jpg\"")])
                .into()
        }
        W::CanvasInputMultiImage => {
            let main = format!(
                "use canvas from \"nux/graphics\"\nuse picture from \"nuxie/media\"\n\n{}",
                base(&[
                    (
                        "  state n = 0\n",
                        "  resource dawn = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"a calm lake at dawn\")\n  resource dusk = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"a quiet lake at dusk\")\n  state n = 0\n",
                    ),
                    ("Card(title=\"Hi\", close=begin, choose=picked)", "Card(title=\"Hi\", close=begin, choose=picked, day=dawn.address, night=dusk.address)"),
                    ("    choose: action(number)\n", "    choose: action(number)\n    day: string\n    night: string\n  state dark = false\n"),
                    ("      text title\n", "      text title\n      canvas \"scripts/art.luau\" width=200 height=120 art=(dark ? night : day)\n"),
                ]),
            );
            let script = "type Inputs = {\n  art: Input<Image>,\n}\nlocal function draw(self: Inputs, renderer: Renderer) end\nreturn function(): Node<Inputs>\n  return { draw = draw }\nend\n";
            Row::new("canvas.input_value", &[("main.pr", &main), ("scripts/art.luau", script)])
                .or(&[("art=(dark ? night : day)", "art=\"assets/hero.jpg\"")])
                .into()
        }
        W::CanvasInputImage => {
            let main = format!("use canvas from \"nux/graphics\"\n\n{}", beside_title("      canvas \"scripts/art.luau\" width=200 height=120 art=123\n"));
            let script = "type Inputs = {\n  art: Input<Image>,\n}\nlocal function draw(self: Inputs, renderer: Renderer) end\nreturn function(): Node<Inputs>\n  return { draw = draw }\nend\n";
            Row::new("canvas.input_value", &[("main.pr", &main), ("scripts/art.luau", script)])
                .or(&[("art=123", "art=\"assets/hero.jpg\"")])
                .into()
        }
        W::CanvasInputVideo => {
            let main = format!("use canvas from \"nux/graphics\"\n\n{}", beside_title("      canvas \"scripts/vid.luau\" width=200 height=120 clip=123\n"));
            let script = "type Inputs = {\n  clip: Input<Video>,\n}\nlocal function draw(self: Inputs, renderer: Renderer) end\nreturn function(): Node<Inputs>\n  return { draw = draw }\nend\n";
            Row::new("canvas.input_value", &[("main.pr", &main), ("scripts/vid.luau", script)])
                .or(&[("clip=123", "clip=\"assets/intro.mp4\"")])
                .into()
        }
        W::CanvasInputComponent => {
            let main = format!(
                "use canvas from \"nux/graphics\"\n\n{}\ncomponent Badge\n  view\n    box width=80 height=40\n      text \"Pro\"\n",
                beside_title("      canvas \"scripts/stage.luau\" width=200 height=120 badge=123\n"),
            );
            let script = "type Inputs = {\n  badge: Input<Component>,\n}\nlocal function draw(self: Inputs, renderer: Renderer) end\nreturn function(): Node<Inputs>\n  return { draw = draw }\nend\n";
            Row::new("canvas.input_value", &[("main.pr", &main), ("scripts/stage.luau", script)])
                .or(&[("badge=123", "badge=Badge")])
                .into()
        }
        W::CanvasInputComponentAnimated => {
            let main = format!(
                "use canvas from \"nux/graphics\"\n\n{}\nkeyframes fade-in\n  from\n    opacity=0\n  to\n    opacity=1\n\ncomponent StaticBadge\n  view\n    box width=80 height=40\n      text \"Pro\"\n\ncomponent Badge\n  view\n    box width=80 height=40 animation=\"fade-in 300ms ease-out\"\n      text \"Pro\"\n",
                beside_title("      canvas \"scripts/stage.luau\" width=200 height=120 badge=Badge\n"),
            );
            let script = "type Inputs = {\n  badge: Input<Component>,\n}\nlocal function draw(self: Inputs, renderer: Renderer) end\nreturn function(): Node<Inputs>\n  return { draw = draw }\nend\n";
            Row::new("canvas.input_value", &[("main.pr", &main), ("scripts/stage.luau", script)])
                .or(&[("badge=Badge", "badge=StaticBadge")])
                .or(&[(" animation=\"fade-in 300ms ease-out\"", "")])
                .into()
        }
        W::AppearanceNotControl => Row::main("view.unknown_attribute", beside_title("      box appearance=\"platform\"\n"))
            .or(&[(" appearance=\"platform\"", "")])
            .into(),
        W::ControlAppearanceUnquoted => Row::main("control.appearance", beside_title("      button appearance=platform press=pick\n        text \"Go\"\n"))
            .or(&[("appearance=platform", "appearance=\"platform\"")])
            .into(),
        W::ControlAppearanceNone => Row::main("control.appearance", beside_title("      button appearance=\"none\" press=pick\n        text \"Go\"\n"))
            .or(&[("appearance=\"none\"", "appearance=\"custom\"")])
            .or(&[("appearance=\"none\"", "appearance=\"platform\"")])
            .into(),
        W::ControlAppearanceAuto => Row::main("control.appearance", beside_title("      button appearance=\"auto\" press=pick\n        text \"Go\"\n"))
            .or(&[("appearance=\"auto\"", "appearance=\"platform\"")])
            .or(&[(" appearance=\"auto\"", "")])
            .into(),
        W::SymbolPadding => Row::main("symbol.size", beside_title("      symbol \"close\" width=32 padding-left=(title == \"\" ? 0 : 8)\n"))
            .or(&[("symbol \"close\" width=32 padding-left", "symbol \"close\" padding-left")])
            .or(&[("padding-left=(title == \"\" ? 0 : 8)", "padding-left=8")])
            .into(),
        // One way: the block writes its first and last frames itself.
        W::MissingFrame => kind_row("keyframes.missing_frame").or(&[("  50% opacity=0.4\n", "  0% opacity=1\n  50% opacity=0.4\n  100% opacity=1\n")]).away().into(),
        // Two ways: add a later frame in the block, or write its frames in percents.
        W::FollowedZeroDuration => Row::main(
            "animation.duration",
            "routes nav\n  home \"/\"\n\nevent client started()\n\nkeyframes pulse\n  0ms opacity=0.4\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  action leave\n    exit\n  view\n    for e in stack(nav) key=e.id\n      Home(close=leave)\n\ncomponent Home\n  props\n    close: action\n  view\n    column height=\"100%\"\n      box animation=\"pulse linear\" animation-timeline=\"--plans\"\n        text \"Header\"\n      scroll flex=1 scroll-timeline=\"--plans y\"\n        button press=close\n          text \"Close\"\n",
        )
        .or(&[("  0ms opacity=0.4\n", "  0ms opacity=0.4\n  300ms opacity=1\n")])
        .or(&[("  0ms opacity=0.4\n", "  0% opacity=0.4\n  100% opacity=1\n")])
        .away()
        .into(),
        // A heading of a block, refused at the element that plays it.
        // Two ways: the heading names the `id` an element has, or the
        // element meant takes the `id` the heading names.
        W::HeadingUnknown => kind_row("id.unknown").or(&[("  \"titel\"\n", "  \"title\"\n")]).or(&[("id=\"title\"", "id=\"titel\"")]).away().into(),
        // One way: the block plays inside the component that draws the
        // element.
        W::HeadingUse => kind_row("keyframes.heading_use").or(&[("    column animation=\"arrive\"\n", "    column\n"), ("id=\"price\"\n", "id=\"price\" animation=\"arrive\"\n")]).away().into(),
        // One way: `animation=` moves to the element that holds both.
        W::HeadingOutside => kind_row("keyframes.heading_outside")
            .or(&[("    column\n      text \"Welcome\" id=\"title\" animation=\"arrive\"\n", "    column animation=\"arrive\"\n      text \"Welcome\" id=\"title\"\n")])
            .away()
            .into(),
        // Two ways: animate the paragraph itself by its `id`, or make
        // the run a `text` of its own beside the paragraph.
        W::HeadingRun => Row::main(
            "run.property",
            "keyframes fade\n  \"price\"\n    0ms opacity=0\n    300ms opacity=1\n\n\
             routes nav\n  home \"/\"\n\nevent client started()\n\n\
             component App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Home\n\n\
             component Home\n  view\n    column animation=\"fade\"\n      text id=\"line\"\n        text \"Then \"\n        text \"$4.99\" id=\"price\"\n",
        )
        .or(&[("  \"price\"\n", "  \"line\"\n")])
        .or(&[(
            "      text id=\"line\"\n        text \"Then \"\n        text \"$4.99\" id=\"price\"\n",
            "      text \"Then \"\n      text \"$4.99\" id=\"price\"\n",
        )])
        .away()
        .into(),
        // One way: the badge's own block keys another property.
        W::HeadingOverlap => kind_row("keyframes.heading_overlap").or(&[("  0ms opacity=1\n  600ms opacity=0.6\n", "  0ms scale=1\n  600ms scale=1.1\n")]).away().into(),
        // One way: write the whole paragraph under each side of an `if`,
        // with that run's own `font-family` on each side.
        W::FontRunsRun => Row::main(
            "font.runs",
            "font \"Brand\" = \"assets/brand.ttf\"\nfont \"Display\" = \"assets/brand-bold.ttf\"\n\n\
             routes nav\n  home \"/\"\n\nevent client started()\n\n\
             component App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Home\n\n\
             component Home\n  state promo = false\n  view\n    column\n      text\n        text \"Then \"\n        text \"$4.99\" font-family=(promo ? \"Display\" : \"Brand\")\n",
        )
        .or(&[(
            "      text\n        text \"Then \"\n        text \"$4.99\" font-family=(promo ? \"Display\" : \"Brand\")\n",
            "      if promo\n        text\n          text \"Then \"\n          text \"$4.99\" font-family=\"Display\"\n      else\n        text\n          text \"Then \"\n          text \"$4.99\" font-family=\"Brand\"\n",
        )])
        .away()
        .into(),
        // One way: the icon is drawn whole with no `fit`, sized by a side.
        W::SymbolFit => Row::main("view.unknown_attribute", beside_title("      symbol \"close\" fit=\"contain\"\n"))
            .or(&[("      symbol \"close\" fit=\"contain\"\n", "      symbol \"close\" width=32\n")])
            .into(),
        // A drawing beside `Card`'s title: each tag it does not hold, by
        // the fix for that tag.
        // Words, a picture or a box go beside the drawing in a `stack`:
        // the fix writes the `stack` above the `svg`, and the line refused
        // keeps its place and indent beside it.
        W::SvgTagText => Row::main("svg.tag", drawn("        text \"Hi\"\n")).or(&[(&format!("{DRAWN}        text \"Hi\"\n"), &format!("      stack\n{}        text \"Hi\"\n", indented(DRAWN)))]).away().into(),
        W::SvgTagImage => Row::main("svg.tag", drawn("        image \"assets/hero.jpg\"\n"))
            .or(&[(&format!("{DRAWN}        image \"assets/hero.jpg\"\n"), &format!("      stack\n{}        image \"assets/hero.jpg\"\n", indented(DRAWN)))])
            .away()
            .into(),
        W::SvgTagReuse => Row::main("svg.tag", drawn("        symbol\n")).or(&[("        symbol\n", "        path d=\"M2 2 L6 6\" stroke=#000000\n")]).into(),
        W::SvgTagMotion => Row::main("svg.tag", drawn("        animate\n")).or(&[("        animate\n", "")]).into(),
        W::SvgTagPaint => Row::main("svg.tag", drawn("        defs\n")).or(&[(&format!("{DRAWN}        defs\n"), &DRAWN.replace("r=10\n", "r=10 fill=#f97316\n"))]).into(),
        W::SvgTagCut => Row::main("svg.tag", drawn("        clipPath\n")).or(&[("        clipPath\n", "        path d=\"M2 2 L6 2 L6 6 Z\"\n")]).into(),
        W::SvgTagMarker => Row::main("svg.tag", drawn("        marker\n")).or(&[("        marker\n", "        path d=\"M20 12 L22 12\" stroke=#000000\n")]).into(),
        W::SvgTagFilter => Row::main("svg.tag", drawn("        filter\n")).or(&[("        filter\n", "")]).into(),
        W::SvgTagStyle => Row::main("svg.tag", drawn("        style\n")).or(&[(&format!("{DRAWN}        style\n"), &DRAWN.replace("r=10\n", "r=10 fill=#f97316\n"))]).into(),
        W::SvgTagBeside => Row::main("svg.tag", drawn("        column\n")).or(&[(&format!("{DRAWN}        column\n"), &format!("      stack\n{}        column\n", indented(DRAWN)))]).away().into(),
        // An attribute a part, or the `svg`, does not take.
        W::SvgStyleAttribute => Row::main("svg.attribute", drawn("        rect width=4 height=4 style=\"fill:#f97316\"\n"))
            .or(&[("style=\"fill:#f97316\"", "fill=#f97316")])
            .into(),
        W::SvgPartClass => Row::main("svg.attribute", drawn("        rect width=4 height=4 class=Card\n")).or(&[(" class=Card", " fill=#f97316")]).into(),
        W::SvgPlaced => Row::main("svg.attribute", beside_title(&DRAWN.replace("width=24\n", "width=24 x=4\n"))).or(&[(" x=4", " margin-left=4")]).into(),
        W::SvgTransformOnSvg => Row::main("svg.attribute", beside_title(&DRAWN.replace("width=24\n", "width=24 transform=\"rotate(45)\"\n")))
            .or(&[(&DRAWN.replace("width=24\n", "width=24 transform=\"rotate(45)\"\n"), "      svg viewBox=\"0 0 24 24\" width=24\n        g transform=\"rotate(45)\"\n          circle cx=12 cy=12 r=10\n")])
            .into(),
        W::SvgPartPress => Row::main("svg.attribute", beside_title(&DRAWN.replace("r=10\n", "r=10 press=close\n")))
            .or(&[(" r=10 press=close", " r=10"), ("width=24\n", "width=24 press=close label=\"Close\"\n")])
            .into(),
        W::SvgPartLabel => Row::main("svg.attribute", beside_title(&DRAWN.replace("r=10\n", "r=10 label=\"Ring\"\n")))
            .or(&[(" r=10 label=\"Ring\"", " r=10"), ("width=24\n", "width=24 label=\"Ring\"\n")])
            .into(),
        W::DragTimelineOnInput => Row::main(
            "drag-timeline.not_draggable",
            base(&[
                ("  action pick\n", "  state name = \"\"\n  action rename(s: string)\n    name = s\n  action pick\n"),
                ("      text title\n", "      text title\n      input value=name change=rename label=\"Name\" -primer-drag-timeline=\"--swipe x\"\n"),
            ]),
        )
        .or(&[(
            "      input value=name change=rename label=\"Name\" -primer-drag-timeline=\"--swipe x\"\n",
            "      box swiperight=close -primer-drag-timeline=\"--swipe x\"\n        input value=name change=rename label=\"Name\"\n",
        )])
        .away()
        .into(),
        W::DragTimelineOnSvgPart => Row::main(
            "drag-timeline.not_draggable",
            beside_title(&DRAWN.replace("r=10\n", "r=10 -primer-drag-timeline=\"--swipe x\"\n")),
        )
        .or(&[(" r=10 -primer-drag-timeline=\"--swipe x\"", " r=10"), ("width=24\n", "width=24 swiperight=close -primer-drag-timeline=\"--swipe x\"\n")])
        .or(&[(
            &DRAWN.replace("r=10\n", "r=10 -primer-drag-timeline=\"--swipe x\"\n"),
            &format!("      box swiperight=close -primer-drag-timeline=\"--swipe x\"\n{}", indented(DRAWN)),
        )])
        .away()
        .into(),
        W::ScrollTimelineAxis => Case::Rows(vec![
            Row::main("scroll-timeline.axis", base(&[("      text title\n", "      scroll height=320 scroll-timeline=\"--row x\"\n        text title\n")]))
                .what("x axis on vertical scroll")
                .or(&[("scroll-timeline=\"--row x\"", "scroll-timeline=\"--row y\"")]),
            Row::main("scroll-timeline.axis", base(&[("      text title\n", "      scroll height=320 scroll-timeline=\"--row inline\"\n        text title\n")]))
                .what("inline axis on vertical scroll")
                .or(&[("scroll-timeline=\"--row inline\"", "scroll-timeline=\"--row y\"")]),
        ]),
        // A value of the drawing that is not written out.
        W::SvgTwoTones => Row::main(
            "svg.not_written_out",
            base(&[("shape Price\n", "theme\n  ink = \"light-dark(#111111, #eeeeee)\"\nshape Price\n"),("      text title\n", &format!("      text title\n{}", DRAWN.replace("r=10\n", "r=10 fill=\"ink\"\n")))]),
        )
        .or(&[("r=10 fill=\"ink\"", "r=10 fill=\"currentColor\""), ("width=24\n", "width=24 color=\"ink\"\n")])
        .into(),
        W::SvgIfInside => Row::main("svg.not_written_out", drawn("        if title == \"Hi\"\n          rect width=4 height=4\n"))
            .or(&[(&format!("{DRAWN}        if title == \"Hi\"\n          rect width=4 height=4\n"), &format!("      if title == \"Hi\"\n{}          rect width=4 height=4\n", indented(DRAWN)))])
            .into(),
        W::SvgTitleWords => Row::main("svg.not_written_out", drawn("        title title\n")).or(&[("        title title\n", "        title \"Ring\"\n")]).into(),
        // The drawing's box.
        W::SvgUnsized => Row::main("svg.size", beside_title(&DRAWN.replace(" width=24\n", "\n"))).or(&[("viewBox=\"0 0 24 24\"\n", "viewBox=\"0 0 24 24\" width=24\n")]).into(),
        W::SvgNoViewBox => Row::main("svg.size", beside_title(&DRAWN.replace("viewBox=\"0 0 24 24\" ", "")))
            .or(&[("      svg width=24\n", "      svg viewBox=\"0 0 24 24\" width=24\n")])
            .into(),
        // A part's own move.
        W::SvgStretchedStroke => Row::main("svg.value", beside_title(&DRAWN.replace("r=10\n", "r=10 stroke=#000000 scale=\"2 1\"\n")))
            .or(&[("scale=\"2 1\"", "scale=2")])
            .or(&[("circle cx=12 cy=12 r=10 stroke=#000000 scale=\"2 1\"", "ellipse cx=12 cy=12 rx=20 ry=10 stroke=#000000")])
            .into(),
        // A paint keyed on a part and on the group above it: keyed in one
        // place, or the part writes its own.
        W::SvgPaintKeyedTwice => Row::main(
            "svg.paint_keyed_twice",
            base(&[
                ("shape Price\n", "keyframes glow\n  0% fill=#16a34a\n  100% fill=#22c55e\n\nkeyframes flash\n  0% fill=#ffffff\n  100% fill=#16a34a\nshape Price\n"),
                (
                    "      text title\n",
                    "      text title\n      svg viewBox=\"0 0 24 24\" width=24\n        g fill=#16a34a animation=\"glow 1s infinite\"\n          circle cx=12 cy=12 r=10 animation=\"flash 0.4s\"\n",
                ),
            ]),
        )
        .or(&[("r=10 animation=\"flash 0.4s\"", "r=10 fill=#16a34a animation=\"flash 0.4s\"")])
        .into(),
        // A part's paint worked out by a function: written as the value.
        W::SvgPaintWorked => Row::main(
            "svg.paint_worked",
            base(&[
                ("shape Price\n", "fn leaf(): string = \"#16a34a\"\n\nkeyframes glow\n  0% fill=#ffffff\n  100% fill=leaf()\nshape Price\n"),
                ("      text title\n", "      text title\n      svg viewBox=\"0 0 24 24\" width=24\n        circle cx=12 cy=12 r=10 fill=#ffffff animation=\"glow 1s infinite\"\n"),
            ]),
        )
        .or(&[("fill=leaf()", "fill=#16a34a")])
        .into(),
        W::SvgDashesWork => Row::main(
            "limit.work",
            beside_title("      svg viewBox=\"0 0 24 24\" width=24\n        path d=\"M0 5 H100000\" stroke=#000000 stroke-dasharray=\"0.01 0.01\"\n"),
        )
        .or(&[("\"0.01 0.01\"", "\"2 4\"")])
        .or(&[(" stroke-dasharray=\"0.01 0.01\"", "")])
        .into(),
        W::PartGenerated => Row::main("view.part", beside_title("      text \"Hi\"\n        ::before\n          color=#000000\n"))
            .or(&[("        ::before\n          color=#000000\n", "      text \"·\"\n")])
            .into(),
        // State a task's action reads after it went back to its starting
        // value: the fix writes on the state's line, away from the read.
        W::PersistMissing => Row::main("persist.missing", ASKED_LATER.replace("{reads}", "    if liked\n      exit\n"))
            .or(&[("  state liked = false\n", "  state liked = false  persist\n")])
            .away()
            .into(),
        W::PersistMissingSetAbove => Row::main("persist.missing", ASKED_LATER.replace("{reads}", "    liked = true\n    if liked\n      exit\n"))
            .or(&[("    liked = true\n    if liked\n", "    let glad = true\n    liked = glad\n    if glad\n")])
            .or(&[("  state liked = false\n", "  state liked = false  persist\n")])
            .into(),
        W::PersistMissingEntry => Row::main(
            "persist.missing",
            routed(&[
                ("component App\n", "component App\n  state kept: option<Entry> = none\n  state due = false\n  task w  when due\n    after(1h, later)\n"),
                (OPENS_HOME, &format!("{OPENS_HOME}    kept = top(nav)\n    due = true\n")),
                (ROUTER_CLOSE, &format!("{ROUTER_CLOSE}  action later\n    due = false\n    if kept != none\n      exit\n")),
            ]),
        )
        .or(&[
            ("  state kept: option<Entry> = none\n", "  state kept: option<Entry> = none\n  state has_kept = false  persist\n"),
            ("    if kept != none\n", "    if has_kept\n"),
            ("    kept = top(nav)\n", "    kept = top(nav)\n    has_kept = true\n"),
        ])
        .into(),
        W::PersistMissingEntrySetAbove => Row::main(
            "persist.missing",
            routed(&[
                (ROUTER_TABLE, &format!("{ROUTER_TABLE}\nshape Row\n  e: option<Entry>\n  n: number\n")),
                ("component App\n", "component App\n  state box: Row = Row(n=0)\n  state due = false\n  task w  when due\n    after(1h, later)\n"),
                (OPENS_HOME, &format!("{OPENS_HOME}    due = true\n")),
                (ROUTER_CLOSE, &format!("{ROUTER_CLOSE}  action later\n    due = false\n    box = Row(n=1)\n    if box.n > 0\n      exit\n")),
            ]),
        )
        .or(&[("    box = Row(n=1)\n    if box.n > 0\n", "    let b = Row(n=1)\n    box = b\n    if b.n > 0\n")])
        .into(),
        // A derive that cannot be worked out at the start: `d16` doubles a
        // text sixteen times, one byte past the largest value.
        W::DeriveCannotStart => {
            let wrong = format!("event client started()\n\ncomponent App\n{}  on started\n    leave\n  action leave\n    exit\n", doubled("  "));
            Row::main("limit.plan", wrong)
                .or(&[(DOUBLED_LAST, "d16 = d15\n")])
                .or(&[(&format!("  derive {DOUBLED_LAST}"), "  state d16 = \"\"\n"), ("  action leave\n", "  action leave\n    d16 = d15\n")])
                .into()
        }
        W::FactCannotStart => {
            let wrong = format!("{}\nevent client started()\n\ncomponent App\n  derive shown = d16\n  on started\n    leave\n  action leave\n    exit\n", doubled(""));
            Row::main("limit.plan", wrong)
                .or(&[(DOUBLED_LAST, "d16 = d15\n")])
                .or(&[
                    (&format!("derive {DOUBLED_LAST}"), ""),
                    ("component App\n", "component App\n  state d16 = \"\"\n"),
                    ("  action leave\n", "  action leave\n    d16 = d15\n"),
                ])
                .into()
        }
        W::PartSelection => Row::main("view.part", beside_title("      text \"Hi\"\n        ::selection\n          color=#000000\n"))
            .or(&[("        ::selection\n          color=#000000\n", "")])
            .into(),
        W::LineClampAttribute => Case::Rows(vec![
            Row::main("view.unknown_attribute", beside_title("      text \"Welcome to Stillwater Pro.\" lines=2\n"))
                .what("lines")
                .or(&[("lines=2", "white-space=\"nowrap\" text-overflow=\"ellipsis\"")]),
            Row::main("view.unknown_attribute", beside_title("      text \"Welcome to Stillwater Pro.\" line-clamp=2\n"))
                .what("line-clamp")
                .or(&[("line-clamp=2", "white-space=\"nowrap\" text-overflow=\"ellipsis\"")]),
        ]),
        W::LineClampOnRun => Case::Rows(vec![
            Row::main(
                "view.unknown_attribute",
                beside_title("      text\n        text \"Then \"\n        text \"$4.99\" line-clamp=2\n"),
            )
            .what("line-clamp")
            .or(&[(
                "      text\n        text \"Then \"\n        text \"$4.99\" line-clamp=2\n",
                "      text white-space=\"nowrap\" text-overflow=\"ellipsis\"\n        text \"Then \"\n        text \"$4.99\"\n",
            )]),
            Row::main(
                "view.unknown_attribute",
                beside_title("      text\n        text \"Then \"\n        text \"$4.99\" lines=2\n"),
            )
            .what("lines")
            .or(&[(
                "      text\n        text \"Then \"\n        text \"$4.99\" lines=2\n",
                "      text white-space=\"nowrap\" text-overflow=\"ellipsis\"\n        text \"Then \"\n        text \"$4.99\"\n",
            )]),
        ]),
        W::LineClampStyle => Row::main(
            "style.unknown_property",
            base(&[("shape Price\n", "style Clamp\n  line-clamp=2\nshape Price\n"), ("text title\n", "text title class=Clamp\n")]),
        )
        .or(&[("line-clamp=2", "white-space=\"nowrap\" text-overflow=\"ellipsis\"")])
        .into(),
        W::ContentLook => Case::Rows(vec![
            Row::main("type.mismatch", shown("#ff0000")).what("a color").or(&[("text #ff0000", "text \"#ff0000\"")]),
            Row::main("type.mismatch", shown("50%")).what("a percent").or(&[("text 50%", "text \"50%\"")]),
        ]),
        // Sends, mutations and `let`.
        W::SendNotAnswered => Row::main("name.wrong_role", line("send asked = twice(1)")).or(&[("twice(1)", "ask()")]).into(),
        W::NotMutation => Row::main("name.wrong_role", line("send n = ask()")).or(&[("send n = ask()", "send asked = ask()")]).into(),
        W::SetMutation => Row::main("action.not_state", line("asked = 1")).or(&[("asked = 1", "send asked = ask()")]).or(&[("asked = 1", "asked = none")]).into(),
        W::LetTwice => Row::main("name.declared_twice", line("let n = 2")).or(&[("let n = 2", "let new_n = 2")]).into(),
        W::MutationThenRole => Row::main("name.wrong_role", base(&[("then got", "then n")])).or(&[("then n", "then got")]).into(),
        W::MutationElseRole => Row::main("name.wrong_role", base(&[("then got", "else n")])).or(&[("else n", "else got")]).into(),
        // Routes and what runs.
        W::RunnableFill => Row::main("name.wrong_role", base(&[("close=begin", "close=note")])).or(&[("close=note", "close=begin")]).or(&[("close=note", "close=exit")]).into(),
        W::RunnablePress => Case::Rows(vec![
            Row::main("name.wrong_role", base(&[("press=close", "press=when")])).what("with action props").or(&[("press=when", "press=pick")]).or(&[("press=when", "press=close")]),
            Row::main("name.wrong_role", PANEL).what("with no action prop").or(&[("press=taps", "press=tap")]),
        ]),
        W::RunnableTask => Row::main("name.wrong_role", base(&[("  action finish\n", "  task later  when flag\n    after(1d, note)\n  action finish\n")]))
            .or(&[("after(1d, note)", "after(1d, finish)")])
            .into(),
        W::DoTakesValues => Row::main("call.arguments", base(&[("  action finish\n", "  task later  when flag\n    after(1d, noted)\n  action finish\n")]))
            .or(&[("after(1d, noted)", "after(1d, noting)"), ("  action finish\n", "  action noting\n    noted(\"x\")\n  action finish\n")])
            .into(),
        W::RowUnnamedValue => Row::main("call.arguments", base(&[(r#"Card(title="Hi""#, r#"Card("Hi""#)])).or(&[(r#"Card("Hi""#, r#"Card(title="Hi""#)]).into(),
        W::RowNeedsOne => Row::main("route.prop_not_given", base(&[(r#"title="Hi", "#, "")])).or(&[("Card(close=", r#"Card(title="Hi", close="#)]).into(),
        W::RowNeedsMany => Row::main("route.prop_not_given", base(&[(r#"title="Hi", close=begin, "#, "")]))
            .or(&[("Card(choose=", r#"Card(title="Hi", close=begin, choose="#)])
            .into(),
        W::FillLeading => Row::main(
            "type.mismatch",
            base(&[("choose=picked", "choose=labelled"), ("  action finish\n", "  action labelled(t: string, x: number)\n    note = t\n  action finish\n")]),
        )
        .or(&[("choose=labelled", r#"choose=labelled("a")"#)])
        .or(&[("choose=labelled", "choose=chose"), ("  action finish\n", "  action chose(x: number)\n    labelled(\"a\", x)\n  action finish\n")])
        .into(),
        W::FillReceives => Row::main("type.mismatch", base(&[("choose=picked", "choose=noted")]))
            .or(&[("choose=noted", "choose=chose"), ("  action finish\n", "  action chose(x: number)\n    noted(\"x\")\n  action finish\n")])
            .into(),
        // A component used in a view.
        // A tag a library brings in.
        W::TagInsideBeneath => Row::main("tag.inside", text_motion(&[("        text-range", "      text-range")]))
            .or(&[("      text-range", "        text-range")])
            .into(),
        W::TagInsideHolds => Row::main("tag.inside", text_motion(&[("offset=0.5\n", "offset=0.5\n        text \"Hi\"\n")]))
            .or(&[("        text \"Hi\"\n      button", "      text \"Hi\"\n      button")])
            .into(),
        W::TagInsideSide => Row::main(
            "tag.inside",
            text_motion(&[
                ("    close: action\n", "    close: action\n  state shown = true\n"),
                ("      text-motion target=\"hello\" y=12 opacity=0\n        text-range", "      if shown\n        text-motion target=\"hello\" y=12 opacity=0\n          text-range"),
            ]),
        )
        .or(&[("      if shown\n        text-motion", "      if shown\n        text \"Hi\"\n      text-motion"), ("          text-range", "        text-range")])
        .into(),
        W::TagStep => Row::main(
            "test.not_built",
            Program {
                main: text_motion(&[("text-motion target=", "text-motion id=\"rise\" target=")]),
                tests: Some("test \"it welcomes\"\n  event started\n  expect text \"rise\" == \"Welcome back\"\n".to_string()),
            },
        )
        .or(&[("expect text \"rise\"", "expect text \"hello\"")])
        .into(),
        W::TagRead => Row::main("name.wrong_role", text_motion(&[("        text \"Close\"\n", "        text text-motion\n")])).or(&[("text text-motion", "text \"Close\"")]).into(),
        W::TagAttribute => Row::main("tag.attribute", text_motion(&[("text-range unit=", "text-range units=")])).or(&[("units=", "unit=")]).into(),
        W::TagMissing => Row::main("tag.missing", text_motion(&[("text-range unit=\"word\" ", "text-range ")]))
            .or(&[("text-range offset", "text-range unit=\"letter\" offset")])
            .into(),
        W::RunnableUse => Row::main("name.wrong_role", using(r#"      Badge(label="New", tap=1)"#))
            .or(&[("tap=1", "tap=chose"), ("  action pick\n", "  action chose(x: number)\n    choose(x)\n  action pick\n")])
            .or(&[("tap=1", "tap=choose")])
            .into(),
        W::UseNeedsOne => Row::main("props.missing", using("      Badge(tap=choose)")).or(&[("Badge(tap=", r#"Badge(label="New", tap="#)]).into(),
        W::UseNeedsMany => Row::main("props.missing", using("      Badge")).or(&[("      Badge\n", "      Badge(label=\"New\", tap=choose)\n")]).into(),
        W::UseAttribute => Row::main("view.use_attribute", using(r#"      Badge(label="New", tap=choose) font-size=20"#))
            .or(&[
                ("tap=choose) font-size=20", "tap=choose, size=20)"),
                ("    tap: action(number)\n  view\n    text label\n", "    tap: action(number)\n    size: number\n  view\n    text label font-size=size\n"),
            ])
            .into(),
        // A `for` in a view.
        W::PlainForList => Row::main("type.mismatch", using("      for name in title key=name\n        Badge(label=name, tap=choose)"))
            .or(&[("in title key", "in [title] key")])
            .into(),
        W::RowNameTwice => Row::main("name.declared_twice", using("      for title in [\"a\"] key=title\n        Badge(label=title, tap=choose)"))
            .or(&[("for title in [\"a\"] key=title\n        Badge(label=title,", "for new_title in [\"a\"] key=new_title\n        Badge(label=new_title,")])
            .into(),
        W::RowStep => Row::main(
            "test.not_built",
            tested(&[("  expect ended\n", "  tap \"badge\"\n  expect ended\n")])
                .with_main(|main| using_in(main, "      for name in [\"a\"] key=name\n        Badge(label=name, tap=choose) id=\"badge\"")),
        )
        .or(&[(r#"tap "badge""#, r#"tap "close""#)])
        .into(),
        // Declarations.
        W::TopTwice => Row::main("name.declared_twice", base(&[("fn all(", "fn twice(x: number): number = x\nfn all(")]))
            .or(&[("fn twice(x: number): number = x\n", "fn thrice(x: number): number = x\n")])
            .or(&[("fn twice(x: number): number = x\n", "")])
            .into(),
        W::TokenTwice => Row::main("name.declared_twice", base(&[("shape Price\n", "theme\n  ink = #111111\n  ink = #222222\nshape Price\n")]))
            .or(&[("  ink = #222222\n", "  paper = #222222\n")])
            .or(&[("  ink = #222222\n", "")])
            .into(),
        W::MemberTwice => Row::main("name.declared_twice", base(&[("  state n = 0\n", "  state n = 0\n  state n = 2\n")]))
            .or(&[("  state n = 2\n", "  state m = 2\n")])
            .or(&[("  state n = 2\n", "")])
            .into(),
        W::FieldTwice => Row::main("name.declared_twice", base(&[("  label: string\n", "  label: string\n  label: number\n")]))
            .or(&[("  label: number\n", "  cost: number\n")])
            .into(),
        W::ParameterTwice => Row::main("name.declared_twice", base(&[("fn sum(a: number, b: number)", "fn sum(a: number, a: number)")]))
            .or(&[("sum(a: number, a: number)", "sum(a: number, b: number)")])
            .into(),
        W::UseNothing => Case::Rows(vec![
            Row::new("name.unknown", &[("main.pr", "use Nope from \"card\"\n\ncomponent App\n"), ("card.pr", "component Card\n")])
                .what("a file handed in")
                .or(&[("use Nope", "use Card")])
                .or_in(&[("card.pr", "component Card\n", "shape Nope\n  a: number\ncomponent Card\n")]),
            Row::main("name.unknown", "use nope from \"nuxie/experiments\"\n\ncomponent App\n").what("a library").or(&[("use nope", "use assigned")]),
        ]),
        W::UseTwice => Row::new("name.declared_twice", &[("main.pr", "use Card from \"card\"\n\ncomponent App\n\ncomponent Card\n"), ("card.pr", "component Card\n")])
            .or(&[("use Card from \"card\"\n", "")])
            .into(),
        W::MapWritten => Row::main("type.unknown", base(&[("fn all(", "resource costs: map  needs client\nfn all(")]))
            .or(&[("costs: map\n", "costs: map(enum<\"small\", \"large\">, number)\n")])
            .into(),
        W::NotAType => Case::Rows(vec![
            Row::main("type.unknown", base(&[("fn all(", "resource costs: Zzzzzz  needs client\nfn all(")]))
                .what("a value's type")
                .or(&[("costs: Zzzzzz", "costs: number")])
                .or(&[("costs: Zzzzzz", "costs: enum<\"a\", \"b\">")])
                .or(&[("resource client costs", "shape Zzzzzz\n  a: number\nresource client costs")]),
            Row::main("type.unknown", base(&[("fn all(", "resource costs: map(Zzzzzz, number)  needs client\nfn all(")]))
                .what("a map's key")
                .or(&[("map(Zzzzzz, number)", "map(enum<\"a\", \"b\">, number)")]),
        ]),
        W::MapKey => Row::main("type.unknown", base(&[("fn all(", "resource costs: map(number, string)  needs client\nfn all(")]))
            .or(&[("map(number, string)", "map(enum<\"small\", \"large\">, string)")])
            .or(&[("map(number, string)", "Price[]")])
            .into(),
        W::NameNotType => Case::Rows(vec![
            Row::main("type.unknown", base(&[("  state n = 0\n", "  state n = 0\n  state z: option<finish> = none\n")]))
                .what("a value's type")
                .or(&[("z: option<finish>", "z: option<enum<\"small\", \"large\">>")])
                .or(&[("z: option<finish>", "z: option<Price>")])
                .or(&[("z: option<finish>", "z: option<number>")]),
            Row::main("type.unknown", base(&[("fn all(", "resource costs: map(twice, number)  needs client\nfn all(")]))
                .what("a map's key")
                .or(&[("map(twice, number)", "map(enum<\"small\", \"large\">, number)")]),
        ]),
        // Names.
        W::ByName => Row::main("call.arguments", derive("sum(zzzzzz=1)")).or(&[("sum(zzzzzz=1)", "sum(a=1, b=2)")]).into(),
        W::FoldIntoShape => Row::main(
            "call.arguments",
            base(&[
                ("send ask(): Lamp  needs client\n", "send ask(): Lamp  needs client\nsend log(name: string, props?)  needs server\nshape Left\n  plan: number\n"),
                ("  action begin\n    n = 1\n", "  action begin\n    log(\"left\", plan=1)\n"),
            ]),
        )
        .or(&[("log(\"left\", plan=1)", "log(\"left\", props=Left(plan=1))")])
        .into(),
        W::UnknownInFunction => Row::main("name.unknown", base(&[("fn all(", "fn grow(x: number): number = y\nfn all(")]))
            .or(&[("grow(x: number)", "grow(x: number, y: number)")])
            .into(),
        W::UnknownLater => Row::main("name.unknown", base(&[("press=pick", "press=choose(t)")]))
            .or(&[("choose(t)", "choose(count)"), ("  action pick\n", "  state count = 1\n  action pick\n")])
            .into(),
        W::UnknownRead => unknown(derive("zzzzzz"), "zzzzzz", Some("  state zzzzzz = 1\n"), Some("derive zzzzzz = 1\n"), ("derive d = zzzzzz", "derive d = n")).into(),
        W::UnknownCall => unknown(derive("zzzzzz(1)"), "zzzzzz", None, Some("fn zzzzzz(x: number): number = x\n"), ("zzzzzz(1)", "twice(1)")).into(),
        W::UnknownAction => unknown(line("zzzzzz"), "zzzzzz", Some("  action zzzzzz\n    n = 2\n"), None, ("    zzzzzz\n", "    finish\n")).into(),
        W::UnknownState => Case::Rows(vec![
            unknown(line("zzzzzz = 1"), "zzzzzz", Some("  state zzzzzz = 0\n"), None, ("zzzzzz = 1", "n = 1")),
            Row::main("name.unknown", "event client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    zzzzzz = 1\n")
                .what("with no state in reach")
                .or(&[("  action begin\n", "  state zzzzzz = 0\n  action begin\n")])
                .away(),
        ]),
        W::UnknownComponent => Case::Unreached("a stack's row whose tag nothing declares is refused as `view.unknown_tag`, with the row's own fix"),
        W::UnknownExtern => Row::main("name.unknown", line("send asked = zzzzzz()"))
            .or(&[("shape Price\n", "send zzzzzz(): Lamp  needs client\nshape Price\n")])
            .or_in(&[
                ("extra.pr", "", "shape Lamp\n  lamp: number\nsend zzzzzz(): Lamp  needs client\n"),
                ("main.pr", "fn twice(x: number): number = x * 2\n", "use zzzzzz, Lamp from \"extra\"\nfn twice(x: number): number = x * 2\n"),
                ("main.pr", "shape Lamp\n  lamp: number\n", ""),
            ])
            .or(&[("zzzzzz()", "ask()")])
            .into(),
        W::UnknownSource => Row::main("name.unknown", asking(&[("glow = look(name=note)", "glow = zzzzzz(name=note)")]))
            .or(&[("shape Price\n", "source zzzzzz(name: string): Lamp  needs server\nshape Price\n")])
            .or_in(&[
                ("extra.pr", "", "shape Lamp\n  lamp: number\nsource zzzzzz(name: string): Lamp  needs server\n"),
                ("main.pr", "fn twice(x: number): number = x * 2\n", "use zzzzzz, Lamp from \"extra\"\nfn twice(x: number): number = x * 2\n"),
                ("main.pr", "shape Lamp\n  lamp: number\n", ""),
            ])
            .or(&[("zzzzzz(", "look(")])
            .into(),
        W::UnknownAsked => Row::main("name.unknown", asking(&[("  action begin\n    n = 1\n", "  action begin\n    refresh zzzzzz\n")]))
            .or(&[("  derive d = n\n", "  resource zzzzzz = look(name=note)\n  derive d = n\n")])
            .or(&[("refresh zzzzzz", "refresh glow")])
            .into(),
        W::UnknownMutation => unknown(derive("pending(zzzzzz)"), "zzzzzz", Some("  mutation zzzzzz: Lamp\n"), None, ("pending(zzzzzz)", "pending(asked)")).into(),
        W::UnknownHeld => unknown(
            tested(&[("  expect ended\n", "  expect state zzzzzz == 1\n")]),
            "zzzzzz",
            Some("  state zzzzzz = 0\n"),
            None,
            ("expect state zzzzzz", "expect state n"),
        )
        .into(),
        // A name in reach of nothing, spelled near one another file or a
        // library declares at its top, which a `use` line brings in.
        W::NearNotBrought => Case::Rows(vec![
            Row::main("name.unknown", "component App\n  resource free = produc(ios=\"a\", android=\"b\")\n")
                .what("from a library, in a file with no `use` line")
                .or(&[("produc(", "product("), ("component App\n", "use product from \"nux/store\"\ncomponent App\n")]),
            Row::main("name.unknown", "use Purchase from \"nux/store\"\n\ncomponent App\n  resource free = produc(ios=\"a\", android=\"b\")\n")
                .what("from a library, after the file's `use` lines")
                .or(&[("produc(", "product("), ("use Purchase from \"nux/store\"\n", "use Purchase from \"nux/store\"\nuse product from \"nux/store\"\n")]),
            Row::new("name.unknown", &[("main.pr", "\ncomponent App\n  derive d = twic(1)\n"), ("numbers.pr", "fn twice(x: number): number = x * 2\n")])
                .what("from another file of the program")
                .or(&[("twic(1)", "twice(1)"), ("\ncomponent App", "use twice from \"numbers\"\ncomponent App")]),
            Row::new("name.unknown", &[
                ("main.pr", "use Card from \"card\"\n\nroutes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Card(title=\"Hi\")\n"),
                (
                    "card.pr",
                    "use notify from \"notes\"\n\ncomponent Card\n  props\n    title: string\n  action ping\n    notify(text=title)\n  view\n    column\n      text title\n      button id=\"ping\" press=ping\n        text \"Ping\"\n",
                ),
                ("notes.pr", "send notify(text: string)  needs server\n"),
                ("main.test.pr", "test \"opening sends nothing\"\n  event started\n  expect not sent notif\n"),
            ])
            .what("read in a test file, brought into the root's file")
            .or_in(&[
                ("main.test.pr", "sent notif\n", "sent notify\n"),
                ("main.pr", "use Card from \"card\"\n", "use Card from \"card\"\nuse notify from \"notes\"\n"),
            ]),
        ]),
        // Tests.
        W::TestTwice => Row::main("name.declared_twice", tested(&[("  expect ended\n", "  expect ended\ntest \"it opens\"\n  event started\n")]))
            .or(&[("  expect ended\ntest \"it opens\"", "  expect ended\ntest \"it opens again\"")])
            .into(),
        W::TakeTwice => Row::main(
            "name.declared_twice",
            base(&[("component App\n", "take departure\n  event started\n  expect ended\n\ntake departure\n  event started\n  expect ended\n\ncomponent App\n")]),
        )
        .or(&[("take departure\n  event started\n  expect ended\n\ncomponent App", "take second\n  event started\n  expect ended\n\ncomponent App")])
        .into(),
        W::TakeTestFile => Row::new(
            "take.test_file",
            &[
                ("main.pr", BASE),
                ("main.test.pr", "take departure\n  event started\n  expect ended\n"),
            ],
        )
        .or_in(&[
            ("main.pr", "component App\n", "take departure\n  event started\n  expect ended\n\ncomponent App\n"),
            ("main.test.pr", "take departure\n  event started\n  expect ended\n", "test \"it opens\"\n  event started\n  expect ended\n"),
        ])
        .into(),
        W::TakeQuotedName => Row::main(
            "syntax.expected",
            base(&[("component App\n", "take \"departure\"\n  event started\n  expect ended\n\ncomponent App\n")]),
        )
        .or(&[("take \"departure\"", "take departure")])
        .into(),
        W::TakeUnknown => Row::main(
            "take.unknown",
            "use recording-device from \"nux/recording\"\n\nevent client started()\n\ncomponent App\n  on started\n    finish\n  action finish\n    exit\n\ntake departure\n  event started\n  expect ended\n\nkeyframes launch\n  0s opacity=1\n  3s opacity=1\n\ncomponent Launch\n  view\n    column width=1920 height=1080 animation=\"launch\"\n      recording-device id=\"phone\" take=departre\n",
        )
        .or(&[("take=departre", "take=departure")])
        .into(),
        // One way: the root's block keys the recording tag, and the inner
        // element plays nothing.
        W::RecordingAnimationInner => Row::main(
            "recording.animation",
            "use recording-device from \"nux/recording\"\n\nevent client started()\n\ncomponent App\n  on started\n    finish\n  action finish\n    exit\n\ntake departure\n  event started\n  expect ended\n\nkeyframes launch\n  0s opacity=1\n  3s opacity=1\n\nkeyframes shrink\n  \"phone\"\n    0s scale=1\n    1s scale=0.8\n\ncomponent Launch\n  view\n    column width=360 height=640 animation=\"launch\"\n      column animation=\"shrink\"\n        recording-device id=\"phone\" take=departure\n",
        )
        .or(&[
            ("keyframes launch\n  0s opacity=1\n  3s opacity=1\n\nkeyframes shrink\n", "keyframes launch\n"),
            ("      column animation=\"shrink\"\n", "      column\n"),
        ])
        .into(),
        W::RecordingShipsRoute => Row::main(
            "recording.ships",
            "use recording-device from \"nux/recording\"\n\nroutes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  action leave\n    exit\n  view\n    for e in stack(nav) key=e.id\n      Home(close=leave)\n\ncomponent Home\n  props\n    close: action\n  view\n    column\n      recording-device id=\"phone\" take=departure\n      button id=\"close\" press=close\n        text \"Close\"\n\ntake departure\n  event started\n  tap \"close\"\n  expect ended\n",
        )
        .or(&[("      recording-device id=\"phone\" take=departure\n", "")])
        .into(),
        W::RecordingShipsStray => Row::main(
            "recording.ships",
            "use recording-camera from \"nux/recording\"\n\nevent client started()\n\ncomponent App\n  on started\n    finish\n  action finish\n    exit\n\ncomponent Stray\n  view\n    column\n      recording-camera yaw=10\n",
        )
        .or(&[("      recording-camera yaw=10\n", "      text \"ok\"\n")])
        .into(),
        W::KeyframesTagAttribute => Row::main(
            "keyframes.tag_attribute",
            "use recording-device from \"nux/recording\"\n\nevent client started()\n\ncomponent App\n  on started\n    finish\n  action finish\n    exit\n\ntake departure\n  event started\n  expect ended\n\nkeyframes launch\n  \"phone\"\n    0s look=\"flat\"\n    2s rotate-y=0\n\ncomponent Launch\n  view\n    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n",
        )
        .or(&[("0s look=\"flat\"", "0s rotate-y=-18")])
        .into(),
        W::KeyframesTagNoKeyable => Row::main(
            "keyframes.tag_attribute",
            "use recording-device, recording-export from \"nux/recording\"\n\nevent client started()\n\ncomponent App\n  on started\n    finish\n  action finish\n    exit\n\ntake departure\n  event started\n  expect ended\n\nkeyframes launch\n  \"phone\"\n    0s rotate-y=-18\n    2s rotate-y=0\n  \"exp\"\n    0s fps=30\n\ncomponent Launch\n  view\n    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-export id=\"exp\"\n",
        )
        .or(&[("  \"exp\"\n    0s fps=30\n", "")])
        .into(),
        W::CameraNeeds3dWritten => Row::main(
            "camera.needs_3d",
            "use recording-device, recording-camera from \"nux/recording\"\n\nevent client started()\n\ncomponent App\n  on started\n    finish\n  action finish\n    exit\n\ntake departure\n  event started\n  expect ended\n\nkeyframes launch\n  0s opacity=1\n  3s opacity=1\n\ncomponent Launch\n  view\n    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure look=\"flat\"\n      recording-camera id=\"camera\" yaw=15\n",
        )
        .or(&[("look=\"flat\"", "look=\"3d\"")])
        .or(&[(" yaw=15", "")])
        .away()
        .into(),
        W::CameraNeeds3dKeyed => Row::main(
            "camera.needs_3d",
            "use recording-device, recording-camera from \"nux/recording\"\n\nevent client started()\n\ncomponent App\n  on started\n    finish\n  action finish\n    exit\n\ntake departure\n  event started\n  expect ended\n\nkeyframes launch\n  \"camera\"\n    0s zoom=1.2 yaw=-10\n    2s zoom=1 yaw=0\n\ncomponent Launch\n  view\n    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure look=\"flat\"\n      recording-camera id=\"camera\"\n",
        )
        .or(&[("look=\"flat\"", "look=\"3d\"")])
        .or(&[(" yaw=-10", ""), (" yaw=0", "")])
        .away()
        .into(),
        W::CameraTargetDeviceNamed => Row::main(
            "camera.target_device",
            "use recording-device, recording-camera from \"nux/recording\"\n\nroutes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  action leave\n    exit\n  view\n    for e in stack(nav) key=e.id\n      Home(close=leave)\n\ncomponent Home\n  props\n    close: action\n  view\n    column\n      text \"Welcome\" id=\"title\"\n      button id=\"close\" press=close\n        text \"Close\"\n\ntake departure\n  event started\n  tap \"close\"\n  expect ended\n\nkeyframes launch\n  0s opacity=1\n  3s opacity=1\n\ncomponent Launch\n  view\n    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-device id=\"tablet\" take=departure\n      recording-camera id=\"camera\" target=\"title\"\n",
        )
        .or(&[("target=\"title\"", "target=\"title\" target-device=\"phone\"")])
        .away()
        .into(),
        W::CameraTargetDeviceUnnamed => Row::main(
            "camera.target_device",
            "use recording-device, recording-camera from \"nux/recording\"\n\nroutes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  action leave\n    exit\n  view\n    for e in stack(nav) key=e.id\n      Home(close=leave)\n\ncomponent Home\n  props\n    close: action\n  view\n    column\n      text \"Welcome\" id=\"title\"\n      button id=\"close\" press=close\n        text \"Close\"\n\ntake departure\n  event started\n  tap \"close\"\n  expect ended\n\nkeyframes launch\n  0s opacity=1\n  3s opacity=1\n\ncomponent Launch\n  view\n    column width=360 height=640 animation=\"launch\"\n      recording-device take=departure\n      recording-device take=departure\n      recording-camera id=\"camera\" target=\"title\"\n",
        )
        .or(&[("      recording-device take=departure\n      recording-device take=departure\n      recording-camera id=\"camera\" target=\"title\"\n", "      recording-device id=\"phone\" take=departure\n      recording-device take=departure\n      recording-camera id=\"camera\" target=\"title\" target-device=\"phone\"\n")])
        .away()
        .into(),
        W::DeviceKeyUnusedWritten => Row::main(
            "device.key_unused",
            "use recording-device from \"nux/recording\"\n\nevent client started()\n\ncomponent App\n  on started\n    finish\n  action finish\n    exit\n\ntake departure\n  event started\n  expect ended\n\nkeyframes launch\n  0s opacity=1\n  3s opacity=1\n\ncomponent Launch\n  view\n    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure look=\"flat\" rotate-y=-18\n",
        )
        .or(&[("look=\"flat\"", "look=\"3d\"")])
        .or(&[(" rotate-y=-18", "")])
        .away()
        .into(),
        W::DeviceKeyUnusedKeyed => Row::main(
            "device.key_unused",
            "use recording-device from \"nux/recording\"\n\nevent client started()\n\ncomponent App\n  on started\n    finish\n  action finish\n    exit\n\ntake departure\n  event started\n  expect ended\n\nkeyframes launch\n  \"phone\"\n    0s opacity=0.8 rotate-y=-18\n    2s opacity=1 rotate-y=0\n\ncomponent Launch\n  view\n    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure look=\"flat\"\n",
        )
        .or(&[("look=\"flat\"", "look=\"3d\"")])
        .or(&[(" rotate-y=-18", ""), (" rotate-y=0", "")])
        .away()
        .into(),
        W::RecordingValueFraction => Row::main(
            "recording.value",
            "use recording-device from \"nux/recording\"\n\nevent client started()\n\ncomponent App\n  on started\n    finish\n  action finish\n    exit\n\ntake departure\n  event started\n  expect ended\n\nkeyframes launch\n  0s opacity=1\n  3s opacity=1\n\ncomponent Launch\n  view\n    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure opacity=1.5\n",
        )
        .or(&[("opacity=1.5", "opacity=0.5")])
        .into(),
        W::RecordingValuePositive => Row::main(
            "recording.value",
            "use recording-device from \"nux/recording\"\n\nevent client started()\n\ncomponent App\n  on started\n    finish\n  action finish\n    exit\n\ntake departure\n  event started\n  expect ended\n\nkeyframes launch\n  0s opacity=1\n  3s opacity=1\n\ncomponent Launch\n  view\n    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure scale=0\n",
        )
        .or(&[("scale=0", "scale=1")])
        .into(),
        W::RecordingValueNonnegative => Row::main(
            "recording.value",
            "use recording-device, recording-camera from \"nux/recording\"\n\nevent client started()\n\ncomponent App\n  on started\n    finish\n  action finish\n    exit\n\ntake departure\n  event started\n  expect ended\n\nkeyframes launch\n  0s opacity=1\n  3s opacity=1\n\ncomponent Launch\n  view\n    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-camera id=\"camera\" aperture=-1\n",
        )
        .or(&[("aperture=-1", "aperture=0")])
        .into(),
        W::PreviewTwice => Row::main(
            "name.declared_twice",
            base(&[("component Card\n", "preview \"First\"\n  Card(title=\"Hi\")\n\npreview \"First\"\n  Card(title=\"Bye\")\n\ncomponent Card\n")]),
        )
        .or(&[("preview \"First\"\n  Card(title=\"Bye\")", "preview \"Second\"\n  Card(title=\"Bye\")")])
        .into(),
        W::PreviewTestFile => Row::new(
            "preview.test_file",
            &[
                ("main.pr", BASE),
                ("main.test.pr", "preview \"First\"\n  Card(title=\"Hi\")\n"),
            ],
        )
        .or_in(&[
            ("main.pr", "component Card\n", "preview \"First\"\n  Card(title=\"Hi\")\n\ncomponent Card\n"),
            ("main.test.pr", "preview \"First\"\n  Card(title=\"Hi\")\n", "test \"it opens\"\n  event started\n  expect ended\n"),
        ])
        .into(),
        W::PreviewNeedsOne => Row::main(
            "props.missing",
            base(&[("component Card\n", "preview \"Empty\"\n  Card\n\ncomponent Card\n")]),
        )
        .or(&[("  Card\n\ncomponent Card", "  Card(title=\"Hi\")\n\ncomponent Card")])
        .into(),
        W::PreviewNeedsMany => Row::main(
            "props.missing",
            base(&[
                ("      Card(title=\"Hi\", close=begin, choose=picked)\n", "      Card(title=\"Hi\", subtitle=\"Sub\", close=begin, choose=picked)\n"),
                ("    title: string\n", "    title: string\n    subtitle: string\n"),
                ("component Card\n", "preview \"Empty\"\n  Card\n\ncomponent Card\n"),
            ]),
        )
        .or(&[("  Card\n\ncomponent Card", "  Card(title=\"Hi\", subtitle=\"Sub\")\n\ncomponent Card")])
        .into(),
        W::PreviewState => Row::main(
            "props.unknown",
            base(&[
                ("  action pick\n", "  state open = false\n  action pick\n"),
                ("component Card\n", "preview \"Open\"\n  Card(title=\"Hi\", open=true)\n\ncomponent Card\n"),
            ]),
        )
        .or(&[("Card(title=\"Hi\", open=true)", "Card(title=\"Hi\")")])
        .or(&[
            ("      Card(title=\"Hi\", close=begin, choose=picked)\n", "      Card(title=\"Hi\", open=false, close=begin, choose=picked)\n"),
            ("    title: string\n", "    title: string\n    open: boolean\n"),
            ("  state open = false\n", ""),
        ])
        .into(),
        W::PreviewOtherFile => Row::new(
            "preview.other_file",
            &[
                (
                    "main.pr",
                    "use Tile from \"tile\"\n\nroutes nav\n  tile \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"tile\"))\n  view\n    for e in stack(nav) key=e.id\n      Tile(title=\"Hi\")\n\npreview \"First\"\n  Tile(title=\"Hi\")\n",
                ),
                ("tile.pr", "component Tile\n  props\n    title: string\n  view\n    text title\n"),
            ],
        )
        .or_in(&[
            ("main.pr", "\npreview \"First\"\n  Tile(title=\"Hi\")\n", "\n"),
            ("tile.pr", "    text title\n", "    text title\n\npreview \"First\"\n  Tile(title=\"Hi\")\n"),
        ])
        .into(),
        W::PreviewPart => Row::main(
            "preview.attribute",
            base(&[(
                "component Card\n",
                "preview \"First\"\n  Card(title=\"Hi\")\n    ::placeholder\n      color=#8e8e93\n\ncomponent Card\n",
            )]),
        )
        .or(&[("    ::placeholder\n      color=#8e8e93\n", "")])
        .into(),
        W::PersonTwice => Row::main(
            "name.declared_twice",
            base(&[("component Card\n", "person \"First\"\n\nperson \"First\"\n\ncomponent Card\n")]),
        )
        .or(&[("person \"First\"\n\ncomponent Card", "person \"Second\"\n\ncomponent Card")])
        .into(),
        W::PersonTestFile => Row::new(
            "person.test_file",
            &[
                ("main.pr", BASE),
                ("main.test.pr", "person \"First\"\n"),
            ],
        )
        .or_in(&[
            ("main.pr", "component Card\n", "person \"First\"\n\ncomponent Card\n"),
            ("main.test.pr", "person \"First\"\n", "test \"it opens\"\n  event started\n  expect ended\n"),
        ])
        .into(),
        W::PersonOtherFile => Row::new(
            "person.other_file",
            &[
                (
                    "main.pr",
                    "use Tile from \"tile\"\n\nroutes nav\n  tile \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"tile\"))\n  view\n    for e in stack(nav) key=e.id\n      Tile(title=\"Hi\")\n",
                ),
                ("tile.pr", "component Tile\n  props\n    title: string\n  view\n    text title\n\nperson \"First\"\n"),
            ],
        )
        .or_in(&[
            ("main.pr", "      Tile(title=\"Hi\")\n", "      Tile(title=\"Hi\")\n\nperson \"First\"\n"),
            ("tile.pr", "\nperson \"First\"\n", "\n"),
        ])
        .into(),
        W::StepNotExtern => Row::main("name.wrong_role", tested(&[("  on started\n    begin\n", "  on started\n    asking\n"), ("  event started\n", "  event started\n  note answers lamp=1\n")]))
            .or(&[("note answers", "ask answers")])
            .into(),
        W::ExpectOwedRole => Row::main("name.wrong_role", tested(&[("  expect ended\n", "  expect owed n\n")])).or(&[("expect owed n", "expect owed finish")]).into(),
        W::ExpectStateRole => Row::main("name.wrong_role", tested(&[("  expect ended\n", "  expect state finish == 1\n")]))
            .or(&[("expect state finish", "expect state n")])
            .into(),
        W::ExpectStateRoute => Row::main("name.wrong_role", tested(&[("  expect ended\n", "  expect state home == 1\n")]))
            .or(&[("expect state home == 1", "expect route home")])
            .into(),
        W::ExpectStateValue => Row::main("test.value_not_fixed", tested(&[("  expect ended\n", "  expect state n == d\n")])).or(&[("n == d", "n == 1")]).into(),
        W::ExpectStateKey => Row::main(
            "test.value_not_fixed",
            tested(&[("  expect ended\n", "  expect state costs[chosen] == 1\n")]).changed(&[(
                "  derive d = n\n",
                "  state chosen: enum<\"small\", \"large\"> = \"small\"\n  derive costs = price_of\n  derive d = n\n",
            )]),
        )
        .or(&[("costs[chosen]", "costs[\"small\"]")])
        .into(),
        W::ExpectStateItem => {
            Row::main("test.value_not_fixed", tested(&[("  expect ended\n", "  expect state names[n] == \"a\"\n")])).or(&[("names[n]", "names[0]")]).into()
        }
        W::ExpectStateNoField => Row::main("type.mismatch", tested(&[("  expect ended\n", "  expect state n.label == 1\n")])).or(&[("n.label == 1", "n == 1")]).into(),
        W::ExpectStateNotIndexable => Row::main("type.mismatch", tested(&[("  expect ended\n", "  expect state n[0] == 1\n")])).or(&[("n[0] == 1", "n == 1")]).into(),
        W::UnknownId => Row::main("test.unknown_id", tested(&[("  expect ended\n", "  tap \"clsoe\"\n  expect ended\n")]))
            .or(&[("tap \"clsoe\"", "tap \"close\"")])
            .or(&[("      text title\n", "      text title id=\"clsoe\"\n")])
            .into(),
        W::AmbiguousId => Row::main(
            "test.ambiguous_id",
            tested(&[("  expect ended\n", "  tap \"hit\"\n  expect ended\n")]).with_main(|main| {
                changed(
                    main,
                    &[
                        (
                            "      text title\n",
                            "      text title\n      Tile id=\"first\" press=close\n      Tile id=\"second\" press=close\n",
                        ),
                        (
                            "\ncomponent Card\n",
                            "\ncomponent Tile\n  props\n    press: action\n  view\n    button id=\"hit\" press=press\n      text \"Hit\"\n\ncomponent Card\n",
                        ),
                    ],
                )
            }),
        )
        .or(&[(r#"tap "hit""#, r#"tap "hit" in "first""#)])
        .into(),
        W::UnknownScope => Row::main(
            "test.unknown_scope",
            tested(&[("  expect ended\n", "  tap \"hit\" in \"missing\"\n  expect ended\n")]).with_main(|main| {
                changed(
                    main,
                    &[
                        ("      text title\n", "      text title\n      Tile id=\"first\" press=close\n"),
                        (
                            "\ncomponent Card\n",
                            "\ncomponent Tile\n  props\n    press: action\n  view\n    button id=\"hit\" press=press\n      text \"Hit\"\n\ncomponent Card\n",
                        ),
                    ],
                )
            }),
        )
        .or(&[(r#"in "missing""#, r#"in "first""#)])
        .into(),
        W::KeyOutsideFor => Row::main(
            "test.key_outside_for",
            tested(&[("  expect ended\n", "  tap \"close\" key=\"a\"\n  expect ended\n")]),
        )
        .or(&[(r#"tap "close" key="a""#, r#"tap "close""#)])
        .into(),
        W::KeyTypeMismatch => Row::main(
            "test.key_type_mismatch",
            tested(&[("  expect ended\n", "  tap \"badge\" key=1\n  expect ended\n")])
                .with_main(|main| using_in(main, "      for name in [\"a\"] key=name\n        Badge(label=name, tap=choose) id=\"badge\"")),
        )
        .or(&[(r#"key=1"#, r#"key="a""#)])
        .into(),
        W::QualifiedInTake => Row::main(
            "test.qualified_in_take",
            changed(
                BASE,
                &[(
                    "component Card\n",
                    "take t\n  tap \"close\" in \"first\"\n\ncomponent Card\n",
                )],
            ),
        )
        .or(&[(r#"tap "close" in "first""#, r#"tap "close""#)])
        .into(),
        W::ExpectTextForm => Case::Rows(vec![
            Row::main("syntax.expected", tested(&[("  expect ended\n", "  expect text \"close\" != \"Close\"\n")]))
                .what("another mark")
                .or(&[("\"close\" != \"Close\"", "\"close\" == \"Close\"")]),
            Row::main("syntax.expected", tested(&[("  expect ended\n", "  expect text \"close\"\n")]))
                .what("no mark")
                .or(&[("expect text \"close\"\n", "expect text \"close\" == \"Close\"\n")]),
            Row::main("syntax.expected", tested(&[("  expect ended\n", "  expect text \"close\" ==\n")]))
                .what("no value")
                .or(&[("expect text \"close\" ==\n", "expect text \"close\" == \"Close\"\n")]),
        ]),
        W::ExpectTextValue => Case::Rows(vec![
            Row::main("test.value_not_fixed", tested(&[("  expect ended\n", "  expect text \"close\" == note\n")]))
                .what("a name")
                .or(&[("== note", "== \"Close\"")]),
            Row::main("test.value_not_fixed", tested(&[("  expect ended\n", "  expect text \"close\" == `${note}`\n")]))
                .what("a template with a value")
                .or(&[("== `${note}`", "== \"Close\"")]),
        ]),
        W::NoText => Row::main(
            "test.no_text",
            tested(&[("  expect ended\n", "  expect text \"close\" == \"Close\"\n"), ("        text \"Close\"\n", "")]),
        )
        .or(&[("expect text \"close\" == \"Close\"", "expect text \"pick\" == \"Pick\"")])
        .or(&[("      button id=\"close\" press=close\n", "      button id=\"close\" press=close\n        text \"Close\"\n")])
        .or(&[("expect text \"close\" == \"Close\"", "expect has \"close\"")])
        .into(),
        W::StepTooLarge => {
            // One byte past the most a failure's texts come to, held as one
            // record of its code and its two texts and read inside a `some`.
            let long = format!("ask fails \"timeout\" reason=\"{}\"", "x".repeat(65_532));
            Row::main("limit.plan", tested(&[("  on started\n    begin\n", "  on started\n    asking\n"), ("  event started\n", &format!("  event started\n  {long}\n"))]))
                .or(&[(long.as_str(), "ask fails \"timeout\" reason=\"x\"")])
                .into()
        }
        W::HostAskedWritten => Row::main(
            "fact.history_args",
            "use count from \"nuxie/person\"\n\nevent client started()\n\ncomponent App\n  resource d = count(true ? \"a\" : \"b\")\n  on started\n    leave\n  action leave\n    if d < 1\n      exit\n",
        )
        .or(&[("count(true ? \"a\" : \"b\")", "count(\"a\")")])
        .into(),
        // A count of `nuxie/person`, a read of the root that is never asked.
        W::CountCalled => Row::main("name.wrong_role", person(&[("  resource shown = count(\"offer_shown\")\n", ""), ("if shown < 3", "if count(\"offer_shown\") < 3")]))
            .or(&[("component App\n", "component App\n  resource offer_shown = count(\"offer_shown\")\n"), ("count(\"offer_shown\") < 3", "offer_shown < 3")])
            .into(),
        W::CountArgument => Row::main("fact.history_args", person(&[("  resource shown = count(\"offer_shown\")\n", "  state event = \"offer_shown\"\n  resource shown = count(event)\n")]))
            .or(&[("count(event)", "count(\"offer_shown\")")])
            .into(),
        W::CountWhen => Row::main("count.not_asked", person(&[("count(\"offer_shown\")\n", "count(\"offer_shown\")  when ready\n"), ("component App\n", "component App\n  state ready = false\n")]))
            .or(&[("  when ready\n", "\n"), ("if shown < 3", "if ready and shown < 3")])
            .into(),
        W::CountTransient => Row::main("count.not_asked", person(&[("count(\"offer_shown\")\n", "count(\"offer_shown\")  transient\n")]))
            .or(&[("  transient\n", "\n")])
            .into(),
        W::CountAskedAgain => Row::main("count.not_asked", person(&[("  action leave\n", "  action leave\n    refresh shown\n")]))
            .or(&[("    refresh shown\n", "")])
            .into(),
        W::CountWaiting => Row::main("count.not_asked", person(&[("if shown < 3", "if pending(shown)")])).or(&[("pending(shown)", "shown < 3")]).into(),
        W::CountGiven => Row::main("name.wrong_role", person_tested("  given count(\"offer_shown\") = 1\n  event started\n"))
            .or(&[("given count(\"offer_shown\") = 1", "given shown = 1")])
            .into(),
        W::CountAnswered => Row::main("test.not_answered", person_tested("  event started\n  count answers 1\n"))
            .or(&[("  event started\n  count answers 1\n", "  given shown = 1\n  event started\n")])
            .into(),
        W::AnswerType => Case::Unreached(
            "a test gives a row the type the checker gave it, from the program's own reads or its declaration, which is the type the row was made with; a row read at two types is refused as `host.one_name` first",
        ),
        // `expect sent` and `expect not sent`.
        W::SetSent => Row::main("type.mismatch", sent("expect sent shown n=true")).or(&[("n=true", "n=1")]).into(),
        W::UnknownSent => {
            let wrong = sent("expect sent zzzzzz").changed(&[("    shown(name=\"a\", n=1)\n", "    shown(name=\"a\", n=1)\n    zzzzzz(name=\"b\")\n")]);
            unknown(wrong, "zzzzzz", None, Some("send zzzzzz(name: string)  needs server\n"), ("expect sent zzzzzz", "expect sent shown")).into()
        }
        W::ExpectSentForm => Case::Rows(vec![
            Row::main("syntax.expected", sent("expect sent")).what("`expect sent`").or(&[("  expect sent\n", "  expect sent shown\n")]),
            Row::main("syntax.expected", sent("expect not sent")).what("`expect not sent`").or(&[("  expect not sent\n", "  expect not sent shown\n")]),
        ]),
        W::ExpectSentQuoted => Row::main("syntax.expected", sent("expect sent \"shown\"")).or(&[("expect sent \"shown\"", "expect sent shown")]).into(),
        W::ExpectNotSentFields => Row::main("syntax.expected", sent("expect not sent shown name=\"a\""))
            .or(&[("expect not sent shown name=\"a\"", "expect not sent shown")])
            .or(&[("expect not sent shown name=\"a\"", "expect sent shown name=\"a\"")])
            .into(),
        W::ExpectSentRole => Row::main("name.wrong_role", sent("expect sent finish")).or(&[("expect sent finish", "expect sent shown")]).into(),
        W::ExpectSentCall => Row::main("name.wrong_role", sent("expect sent ask"))
            .or(&[("expect sent ask", "expect sent shown")])
            .or(&[("expect sent ask", "expect called ask")])
            .into(),
        W::ExpectSentAnswered => Row::main("name.wrong_role", asks_lookup("expect sent lookup"))
            .or(&[("  expect sent lookup\n", "  lookup answers id=\"c_1\"\n")])
            .or(&[("  expect sent lookup\n", "  lookup fails\n")])
            .into(),
        W::SentFieldUnknown => Row::main("test.sent", sent("expect sent shown zzzzzz=\"a\"")).or(&[("zzzzzz=\"a\"", "name=\"a\"")]).into(),
        W::SentWithinUnknown => Row::main("test.sent", sent("expect sent shown name.zzzzzz=\"a\"")).or(&[("name.zzzzzz=\"a\"", "name=\"a\"")]).into(),
        W::SentHandedUnknown => {
            let handed = |call: &str, step: &str| {
                tested(&[("  expect ended\n", step)]).changed(&[
                    ("send ask(): Lamp  needs client\n", "send ask(): Lamp  needs client\nsend log(name: string, props?)  needs server\nshape Left\n  plan: number\n"),
                    ("  action begin\n    n = 1\n", &format!("  action begin\n    n = 1\n    {call}\n")),
                ])
            };
            Case::Rows(vec![
                Row::main("test.sent", handed("log(\"left\", props=Left(plan=1))", "  expect sent log props.plna=1\n"))
                    .what("a field near one a shape the call is handed has")
                    .or(&[("props.plna=1", "props.plan=1")]),
                Row::main("test.sent", handed("log(\"left\", props=Left(plan=1))", "  expect sent log props.zzzzzz=1\n"))
                    .what("a field near none of them")
                    .or(&[("props.zzzzzz=1", "props.plan=1")]),
                Row::main("test.sent", handed("log(\"left\", props=Left(plan=1))", "  expect sent log props=Lamp(lamp=1)\n"))
                    .what("a whole parameter compared with a shape no call hands it")
                    .or(&[("props=Lamp(lamp=1)", "props=Left(plan=1)")]),
                Row::main("test.sent", handed("log(\"left\")", "  expect sent log props.plan=1\n"))
                    .what("a parameter no call hands a shape")
                    .or(&[("log(\"left\")", "log(\"left\", props=Left(plan=1))")])
                    .away(),
            ])
        }
        W::SentFieldTwice => Row::main("test.sent", sent("expect sent shown name=\"a\" name=\"b\"")).or(&[("name=\"a\" name=\"b\"", "name=\"a\"")]).into(),
        W::ExpectSentValue => Row::main("test.value_not_fixed", sent("expect sent shown name=note")).or(&[("name=note", "name=\"a\"")]).into(),
        W::SentNotMade => Row::main(
            "test.sent",
            sent("expect sent quiet").changed(&[("fn twice(x: number): number = x * 2\n", "send quiet(name: string)  needs server\nfn twice(x: number): number = x * 2\n")]),
        )
        .or(&[("    shown(name=\"a\", n=1)\n", "    shown(name=\"a\", n=1)\n    quiet(name=\"b\")\n")])
        .or(&[("expect sent quiet", "expect sent shown")])
        .into(),
        // `expect called` and `expect not called`.
        W::SetCalled => Row::main("type.mismatch", called("expect called remind n=true")).or(&[("n=true", "n=1")]).into(),
        W::ExpectCalledForm => Case::Rows(vec![
            Row::main("syntax.expected", called("expect called")).what("`expect called`").or(&[("  expect called\n", "  expect called remind\n")]),
            Row::main("syntax.expected", called("expect not called")).what("`expect not called`").or(&[("  expect not called\n", "  expect not called remind\n")]),
        ]),
        W::ExpectCalledQuoted => Row::main("syntax.expected", called("expect called \"remind\"")).or(&[("expect called \"remind\"", "expect called remind")]).into(),
        W::ExpectNotCalledFields => Row::main("syntax.expected", called("expect not called remind kind=\"a\""))
            .or(&[("expect not called remind kind=\"a\"", "expect not called remind")])
            .or(&[("expect not called remind kind=\"a\"", "expect called remind kind=\"a\"")])
            .into(),
        W::ExpectCalledRole => Row::main("name.wrong_role", called("expect called finish")).or(&[("expect called finish", "expect called remind")]).into(),
        W::ExpectCalledSend => Row::main("name.wrong_role", called("expect called shown")).or(&[("expect called shown", "expect sent shown")]).into(),
        W::CalledParamUnknown => Row::main("test.called", called("expect called remind zzzzzz=\"a\"")).or(&[("zzzzzz=\"a\"", "kind=\"a\"")]).into(),
        W::CalledParamTwice => Row::main("test.called", called("expect called remind kind=\"a\" kind=\"b\"")).or(&[("kind=\"a\" kind=\"b\"", "kind=\"a\"")]).into(),
        W::ExpectCalledValue => Row::main("test.value_not_fixed", called("expect called remind kind=note")).or(&[("kind=note", "kind=\"a\"")]).into(),
        // A test that calls a send: `call`.
        W::CallParamUnknown => Row::main("test.call", call_test("call book_call email=\"a\" zzzzzz=\"b\"")).or(&[("zzzzzz=\"b\"", "note=\"b\"")]).into(),
        W::CallParamTwice => Row::main("test.call", call_test("call book_call email=\"a\" email=\"b\"")).or(&[("email=\"a\" email=\"b\"", "email=\"a\"")]).into(),
        W::CallParamMissing => Row::main("test.call", call_test("call book_call note=\"a\"")).or(&[("note=\"a\"", "email=\"a\" note=\"a\"")]).into(),
        W::CallValue => Row::main("test.value_not_fixed", call_test("call book_call email=shout(\"a\")")).or(&[("shout(\"a\")", "\"a\"")]).into(),
        W::EventValueUnknown => Row::main("test.unknown_event", heard_test("event signed_up plan=\"a\" zzzzzz=\"b\"")).or(&[("zzzzzz=\"b\"", "seats=1")]).into(),
        W::EventValueTwice => Row::main("test.unknown_event", heard_test("event signed_up plan=\"a\" plan=\"b\"")).or(&[("plan=\"a\" plan=\"b\"", "plan=\"a\"")]).into(),
        W::EventValueMissing => Row::main("test.unknown_event", heard_test("event signed_up seats=1")).or(&[("seats=1", "plan=\"a\" seats=1")]).into(),
        W::EventValue => Row::main("test.value_not_fixed", heard_test("event signed_up plan=shout(\"a\")")).or(&[("shout(\"a\")", "\"a\"")]).into(),
        W::OnHeardEvent => Row::main("test.on_event", heard_test("on signed_up")).or(&[("  on signed_up\n  expect", "  event signed_up plan=\"a\"\n  expect")]).into(),
        // A test file's step that names a send a component of another file
        // makes, which the root's file does not bring in.
        W::UseWhereFound => Row::new("use.missing", &[
            ("main.pr", "use Card from \"card\"\n\nroutes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Card(title=\"Hi\")\n"),
            (
                "card.pr",
                "use notify from \"notes\"\n\ncomponent Card\n  props\n    title: string\n  action ping\n    notify(text=title)\n  view\n    column\n      text title\n      button id=\"ping\" press=ping\n        text \"Ping\"\n",
            ),
            ("notes.pr", "send notify(text: string)  needs server\n"),
            ("main.test.pr", "test \"opening sends nothing\"\n  event started\n  expect not sent notify\n"),
        ])
        .or_in(&[("main.pr", "use Card from \"card\"\n", "use Card from \"card\"\nuse notify from \"notes\"\n")])
        .away()
        .into(),
        // A test file: a `use` line in it.
        W::TestFileUse => Row::new("test_file.holds", &[
            ("main.pr", "event client started()\n\ncomponent App\n  on started\n    finish\n  action finish\n    exit\n"),
            ("main.test.pr", "use App from \"main\"\n\ntest \"going ends it\"\n  event started\n  expect ended\n"),
        ])
        .or_in(&[("main.test.pr", "use App from \"main\"\n\n", "")])
        .into(),
        // A line that sets what a test file's tests start with, at the top
        // of a file that is not a test file.
        W::SettingNotTestFile => Row::new("test.file", &[
            ("main.pr", "size 390x844\n\nevent client started()\n\ncomponent App\n  on started\n    finish\n  action finish\n    exit\n"),
            ("main.test.pr", "test \"starting ends it\"\n  event started\n  expect ended\n"),
        ])
        .or_in(&[("main.pr", "size 390x844\n\n", ""), ("main.test.pr", "test \"starting ends it\"\n", "size 390x844\n\ntest \"starting ends it\"\n")])
        .into(),
        W::CalledNotMade => Row::main(
            "test.called",
            called("expect called quiet").changed(&[("fn twice(x: number): number = x * 2\n", "send quiet(kind: string): Lamp  needs client\nfn twice(x: number): number = x * 2\n")]),
        )
        .or(&[("    shown(name=\"a\", n=1)\n", "    shown(name=\"a\", n=1)\n    send asked = quiet(kind=\"b\")\n")])
        .or(&[("expect called quiet", "expect called remind")])
        .into(),
        W::HostKeyDerive => Row::main(
            "test.not_answered",
            called("expect called remind n=cheaper[\"small\"]").changed(&[("  derive cost = ", "  derive cheaper = cost\n  derive cost = ")]),
        )
        .or(&[("n=cheaper[\"small\"]", "n=cost[\"small\"]")])
        .into(),
        W::HostKeyNoKey => Row::main("test.not_answered", called("expect ended").changed(&[("  event started\n", "  given cost = 1\n  event started\n")]))
            .or(&[("given cost = 1", "given cost[\"small\"] = 1")])
            .into(),
        W::HostKeyKey => Row::main(
            "test.value_not_fixed",
            called("expect called remind n=cost[chosen]").changed(&[("  derive cost = ", "  state chosen: enum<\"small\", \"large\"> = \"small\"\n  derive cost = ")]),
        )
        .or(&[("cost[chosen]", "cost[\"small\"]")])
        .into(),
        W::GivenDerive => Row::main(
            "test.not_answered",
            tested(&[
                ("  derive d = n\n", "  derive d = n\n  resource counted_now = many(first=1)\n  derive counted = counted_now\n"),
                ("  action begin\n    n = 1\n", "  action begin\n    n = counted\n"),
                ("  event started\n", "  given counted = 2\n  event started\n"),
            ]),
        )
        .or(&[("given counted = 2", "given counted_now = 2")])
        .into(),
        W::GivenHeldAfterStart => Row::main(
            "test.not_answered",
            tested(&[
                ("send ask(): Lamp  needs client\n", "send ask(): Lamp  needs client\nsource look(name: string): Lamp  needs server\n"),
                ("  derive d = n\n", "  resource glow = look(name=note)\n  derive d = n\n"),
                ("  event started\n", "  event started\n  given glow.lamp = 2\n"),
            ]),
        )
        .or(&[("  event started\n  given glow.lamp = 2\n", "  given glow.lamp = 2\n  event started\n")])
        .or(&[("  given glow.lamp = 2\n", "  look answers lamp=2\n")])
        .into(),
        W::GivenConnection => Row::main(
            "test.given_connection",
            tested(&[
                ("event client started()\n", "use device from \"nux/app\"\n\nevent client started()\n"),
                ("  derive d = n\n", "  derive d = n\n  derive connected = device.onLine\n"),
                ("  action begin\n    n = 1\n", "  action begin\n    n = connected ? 1 : 2\n"),
                ("  event started\n", "  given connected = false\n  event started\n"),
            ]),
        )
        .or(&[("  given connected = false\n", "  offline\n")])
        .into(),
        W::GivenPreference => Row::main(
            "test.given_preference",
            tested(&[
                ("event client started()\n", "use device from \"nux/app\"\n\nevent client started()\n"),
                ("  derive d = n\n", "  derive d = n\n  derive calm = device.prefersReducedMotion\n"),
                ("  action begin\n    n = 1\n", "  action begin\n    n = calm ? 1 : 2\n"),
                ("  event started\n", "  given calm = true\n  event started\n"),
            ]),
        )
        .or(&[("  given calm = true\n", "  prefer prefers-reduced-motion reduce\n")])
        .into(),
        // The router of a `routes` table and the root's view that lists
        // its stack.
        W::RouterLine => Case::Rows(vec![
            Row::main("router.line", routed(&[(OPENS_HOME, "    push(nav, path(\"home\"))\n")])).or(&[("    push(nav, path(\"home\"))\n", OPENS_HOME)]),
            Row::main("router.line", routed(&[(OPENS_HOME, "    push(empty(nav), path(\"home\"))\n")]))
                .or(&[("    push(empty(nav), path(\"home\"))\n", "    nav = push(empty(nav), path(\"home\"))\n")])
                .what("a change handed a change of the router"),
        ]),
        W::RouterLineBuilt => Case::Rows(vec![
            Row::main("router.line", routed(&[(OPENS_HOME, "    go(home)\n")]))
                .or(&[("    go(home)\n", "    nav = go(nav, path(\"home\"))\n")])
                .what("a change handed a route's name"),
            Row::main("router.line", routed(&[(OPENS_HOME, "    replace(\"/home\")\n")]))
                .or(&[("    replace(\"/home\")\n", "    nav = replace(nav, path(\"home\"))\n")])
                .what("a change handed a route's address"),
            Row::main("router.line", routed(&[(OPENS_HOME, "    back\n")])).or(&[("    back\n", "    nav = back(nav)\n")]).what("`back` alone"),
            Row::main("router.line", routed(&[(OPENS_HOME, "    empty()\n")])).or(&[("    empty()\n", "    nav = empty(nav)\n")]).what("`empty` handed nothing"),
        ]),
        W::RouterLineComponent => Row::main(
            "router.line",
            routed(&[
                ("    close: action\n", "    close: action\n    nav: Router\n    commit: action(Router)\n  action go_on\n    push(nav, path(\"detail\", \"b\"))\n"),
                ("Card(title=\"Hi\", open=open, close=close)", "Card(title=\"Hi\", open=open, close=close, nav=nav, commit=commit)"),
                ("Card(title=e.params.id, open=open, close=close)", "Card(title=e.params.id, open=open, close=close, nav=nav, commit=commit)"),
                (ROUTER_CLOSE, &format!("{ROUTER_CLOSE}  action commit(value: Router)\n    nav = value\n")),
            ]),
        )
        .or(&[("    push(nav, path(\"detail\", \"b\"))\n", "    commit(push(nav, path(\"detail\", \"b\")))\n")])
        .into(),
        W::RouterLocationText => Row::main("router.location", routed(&[(OPENS_HOME, "    nav = push(nav, \"/home\")\n")]))
            .or(&[("    nav = push(nav, \"/home\")\n", OPENS_HOME)])
            .into(),
        W::RouterLocationName => Row::main("router.location", routed(&[(OPENS_HOME, "    nav = push(nav, home)\n")]))
            .or(&[("    nav = push(nav, home)\n", OPENS_HOME)])
            .into(),
        W::RouterLocationOther => Row::main("router.location", routed(&[(OPENS_HOME, "    nav = push(nav, 3)\n")]))
            .or(&[("    nav = push(nav, 3)\n", OPENS_HOME)])
            .into(),
        W::PathUnknownNoTable => Row::main(
            "path.unknown",
            Program {
                main: "event client started()\n\ncomponent App\n  state n = 0\n  on started\n    begin\n  action begin\n    n = 1\n".to_string(),
                tests: Some("test \"it opens\"\n  event started\n  expect route home\n".to_string()),
            },
        )
        .or(&[("event client started()\n", "routes nav\n  home \"/home\"\n\nevent client started()\n")])
        .away()
        .into(),
        W::PathUnknown => Row::main("path.unknown", routed(&[(OPENS_HOME, "    nav = push(nav, path(\"hom\"))\n")]))
            .or(&[("    nav = push(nav, path(\"hom\"))\n", OPENS_HOME)])
            .into(),
        W::PathParamMissing => Row::main("path.parameters", renamed(&routed(&[(OPENS_DETAIL, "    nav = push(nav, path(\"detail\"))\n")])))
            .or(&[(&renamed("    nav = push(nav, path(\"detail\"))\n"), &renamed(OPENS_DETAIL))])
            .into(),
        W::PathParamExtra => Row::main("path.parameters", routed(&[(OPENS_HOME, "    nav = push(nav, path(\"home\", \"x\"))\n")]))
            .or(&[("    nav = push(nav, path(\"home\", \"x\"))\n", OPENS_HOME)])
            .into(),
        W::PathParamNumber => Row::main("path.parameters", routed(&[(OPENS_DETAIL, "    nav = push(nav, path(\"detail\", 7))\n")]))
            .or(&[("    nav = push(nav, path(\"detail\", 7))\n", "    nav = push(nav, path(\"detail\", `${7}`))\n")])
            .into(),
        W::StackKey => Row::main("stack.key", renamed(&routed(&[(" key=e.id\n", " key=e.name\n")]))).or(&[(" key=x.name\n", " key=x.id\n")]).into(),
        W::StackPlaceBehind => Row::main("stack.place", routed(&[(ROUTED_VIEW, &held(ROUTED_VIEW))])).or(&[(&held(ROUTED_VIEW), ROUTED_VIEW)]).into(),
        W::StackPlaceComponent => Row::main(
            "stack.place",
            routed(&[("      button id=\"open\" press=open\n", "      for e in stack(nav) key=e.id\n        text \"Row\"\n      button id=\"open\" press=open\n")]),
        )
        .or(&[("      for e in stack(nav) key=e.id\n        text \"Row\"\n", "")])
        .into(),
        W::StackRowElement => Row::main("stack.row", routed(&[(DETAIL_ROW, "        text \"Detail\"\n")]))
            .or(&[("        text \"Detail\"\n", DETAIL_ROW)])
            .into(),
        W::StackRowTwo => Row::main("stack.row", routed(&[(DETAIL_ROW, &format!("{DETAIL_ROW}{DETAIL_ROW}"))]))
            .or(&[(&format!("{DETAIL_ROW}{DETAIL_ROW}"), DETAIL_ROW)])
            .into(),
        W::StackTwice => {
            let twice = "    for f in stack(nav) key=f.id\n      Card(title=\"Hi\", open=open, close=close)\n";
            Row::main("stack.twice", routed(&[(ROUTED_VIEW, &format!("{ROUTED_VIEW}{twice}"))])).or(&[(twice, "")]).into()
        }
        W::StackNotListed => Row::main("stack.not_listed", renamed(&routed(&[(ROUTED_VIEW, "")])))
            .or(&[(&renamed(ROUTER_CLOSE), &renamed(&format!("{ROUTER_CLOSE}{ROUTED_VIEW}")))])
            .away()
            .into(),
        W::RouteNoRowCase => Row::main("route.no_row", renamed(&routed(&[(&format!("{DETAIL_LINE}{DETAIL_ROW}"), "")])))
            .or(&[(&renamed(HOME_ROW), &renamed(&format!("{HOME_ROW}{DETAIL_LINE}{DETAIL_ROW}")))])
            .away()
            .into(),
        W::RouteNoRowBare => Row::main(
            "route.no_row",
            routed(&[(&format!("{HOME_LINE}{HOME_ROW}{DETAIL_LINE}{DETAIL_ROW}"), "      Card(title=\"Hi\", open=open, close=close)\n")]),
        )
        .or(&[(
            "      Card(title=\"Hi\", open=open, close=close)\n",
            &format!("{HOME_LINE}        Card(title=\"Hi\", open=open, close=close)\n{DETAIL_LINE}        Card(title=\"Hi\", open=open, close=close)\n"),
        )])
        .away()
        .into(),
        W::StackMatch => Case::Rows(vec![
            Row::main("match.subject", routed(&[(&format!("{HOME_LINE}{HOME_ROW}{DETAIL_LINE}{DETAIL_ROW}"), &stack_match("e.name", ""))]))
                .what("on the entry's name")
                .or(&[(&stack_match("e.name", ""), &format!("{HOME_LINE}{HOME_ROW}{DETAIL_LINE}{DETAIL_ROW}"))]),
            Row::main("match.subject", routed(&[(&format!("{HOME_LINE}{HOME_ROW}{DETAIL_LINE}{DETAIL_ROW}"), &stack_match("e.name", "case "))]))
                .what("on the entry's name, each case after `case`")
                .or(&[(&stack_match("e.name", "case "), &format!("{HOME_LINE}{HOME_ROW}{DETAIL_LINE}{DETAIL_ROW}"))]),
            Row::main("match.subject", routed(&[(&format!("{HOME_LINE}{HOME_ROW}{DETAIL_LINE}{DETAIL_ROW}"), &stack_match("e.id", ""))]))
                .what("on the entry's id")
                .or(&[(&stack_match("e.id", ""), &format!("{HOME_LINE}{HOME_ROW}{DETAIL_LINE}{DETAIL_ROW}"))]),
        ]),
        W::StackElse => Row::main("stack.row", routed(&[(DETAIL_LINE, "      else\n")])).or(&[("      else\n", DETAIL_LINE)]).into(),
        W::PresentationPlace => Row::main("presentation.place", routed(&[("      button id=\"open\" press=open\n", "      button id=\"open\" press=open presentation=\"sheet\"\n")]))
            .or(&[("      button id=\"open\" press=open presentation=\"sheet\"\n", "      button id=\"open\" press=open\n")])
            .into(),
        W::SwipeMissing => Row::main("swipe.missing", routed(&[(" presentation=\"sheet\" swipe=\"close\"\n", " presentation=\"sheet\"\n"), ("button id=\"close\"", "button id=\"shut\"")]))
            .or(&[(" presentation=\"sheet\"\n", " presentation=\"sheet\" swipe=\"shut\"\n")])
            .into(),
        W::SwipeUnknownOwn => Row::main("swipe.unknown_control", routed(&[(" swipe=\"close\"\n", " swipe=\"shut\"\n")]))
            .or(&[(" swipe=\"shut\"\n", " swipe=\"close\"\n")])
            .into(),
        W::SwipeUnknownPress => Row::main("swipe.unknown_control", routed(&[("      button id=\"close\" press=close\n", "      button id=\"close\"\n")]))
            .or(&[("      button id=\"close\"\n", "      button id=\"close\" press=close\n")])
            .away()
            .into(),
        W::RouterValueAssigned => Row::main("router.value", routed(&[(ROUTER_CLOSE, "  action close\n    nav = 3\n")]))
            .or(&[("  action close\n    nav = 3\n", ROUTER_CLOSE)])
            .into(),
        W::RouterValueHeld => Row::main("router.value", routed(&[("component App\n", "component App\n  derive all = [nav]\n")]))
            .or(&[("  derive all = [nav]\n", "  derive all = nav\n")])
            .into(),
        W::RouterValueHost => Row::main("router.value", routed(&[(ROUTER_TABLE, &format!("{ROUTER_TABLE}\nsend tell(at: Router)  needs server\n"))]))
            .or(&[("send tell(at: Router)  needs server\n", "send tell(at: string)  needs server\n")])
            .into(),
        W::RouterCallArguments => Row::main("call.arguments", routed(&[(ROUTER_CLOSE, "  action close\n    nav = back(nav, 1)\n")]))
            .or(&[("    nav = back(nav, 1)\n", "    nav = back(nav)\n")])
            .into(),
        W::StackRowNotComponent => Row::main("view.unknown_tag", routed(&[(DETAIL_ROW, "        Crad(title=e.params.id, open=open, close=close)\n")]))
            .or(&[("        Crad(title=e.params.id, open=open, close=close)\n", DETAIL_ROW)])
            .into(),
        W::StackEmptyAsked => Row::main("stack.empty_asked", renamed(&routed(&[(ROUTER_CLOSE, "  action close\n    if empty(nav)\n      exit\n")])))
            .or(&[("    if empty(pages)\n", "    if depth(pages) == 0\n")])
            .into(),
        W::EntryValuePersist => Row::main("entry.value", routed(&[("component App\n", "component App\n  state shown: option<Entry> = none  persist\n")]))
            .or(&[("  state shown: option<Entry> = none  persist\n", "  state shown: option<Entry> = none\n")])
            .into(),
        W::EntryValueHost => Row::main("entry.value", routed(&[(ROUTER_TABLE, &format!("{ROUTER_TABLE}\nsend tell(at: Entry)  needs server\n"))]))
            .or(&[("send tell(at: Entry)  needs server\n", "send tell(at: string)  needs server\n")])
            .into(),
        W::EntryValueSaved => Row::main(
            "entry.value",
            routed(&[
                ("component App\n", "component App\n  state kept: option<Entry> = none\n  state has_kept = false\n  task w  when kept != none\n    after(1h, close)\n"),
                (OPENS_HOME, &format!("{OPENS_HOME}    kept = top(nav)\n")),
            ]),
        )
        .or(&[("  task w  when kept != none\n", "  task w  when has_kept\n"), ("    kept = top(nav)\n", "    kept = top(nav)\n    has_kept = true\n")])
        .into(),
        W::EntryValueSavedField => Row::main(
            "entry.value",
            routed(&[
                (ROUTER_TABLE, &format!("{ROUTER_TABLE}\nshape Row\n  e: option<Entry>\n  n: number\n")),
                ("component App\n", "component App\n  state box: Row = Row(n=0)\n  task w  when box.n > 0\n    after(1h, close)\n"),
                (OPENS_HOME, &format!("{OPENS_HOME}    box = Row(e=top(nav), n=1)\n")),
            ]),
        )
        .or(&[
            ("  state box: Row = Row(n=0)\n", "  state box: Row = Row(n=0)\n  state n = 0\n"),
            ("  task w  when box.n > 0\n", "  task w  when n > 0\n"),
            ("    box = Row(e=top(nav), n=1)\n", "    box = Row(e=top(nav), n=1)\n    n = 1\n"),
        ])
        .into(),
        W::RoutesPlaceComponent => Row::main("routes.place", renamed(&routed(&[(ROUTER_TABLE, ""), ("component App\n", &format!("component App\n{}", indented(ROUTER_TABLE)))])))
            .or(&[(&renamed(&format!("component App\n{}", indented(ROUTER_TABLE))), &renamed(&format!("{ROUTER_TABLE}\ncomponent App\n")))])
            .into(),
        W::RoutesPlaceFile => Row::new("routes.place", &[("main.pr", ROUTED), ("other.pr", "routes more\n  away \"/away\"\n")])
            .or_in(&[("other.pr", "routes more\n  away \"/away\"\n", "")])
            .into(),
        W::RoutesPlaceSecond => Row::main("routes.place", routed(&[(ROUTER_TABLE, &format!("{ROUTER_TABLE}\nroutes more\n  away \"/away\"\n"))]))
            .or(&[("\nroutes more\n  away \"/away\"\n", "")])
            .into(),
        W::GoalPlaceComponent => Row::main("goal.place", routed(&[("component App\n", "component App\n  goal \"$purchase_completed\" within 14d\n")]))
            .or(&[("component App\n  goal \"$purchase_completed\" within 14d\n", "goal \"$purchase_completed\" within 14d\n\ncomponent App\n")])
            .into(),
        W::GoalPlaceFile => Row::new("goal.place", &[("main.pr", ROUTED), ("other.pr", "goal \"$purchase_completed\" within 14d\n")])
            .or_in(&[("other.pr", "goal \"$purchase_completed\" within 14d\n", "")])
            .into(),
        W::GoalPlaceSecond => Row::main(
            "goal.place",
            routed(&[("component App\n", "goal \"$purchase_completed\" within 14d\ngoal \"trial_started\" within 7d\n\ncomponent App\n")]),
        )
        .or(&[("goal \"trial_started\" within 7d\n", "")])
        .into(),
        W::GoalPlaceTestFile => Row::new("goal.place", &[("main.pr", ROUTED), ("main.test.pr", "goal \"$purchase_completed\" within 14d\n\ntest \"runs\"\n  event started\n")])
            .or_in(&[("main.test.pr", "goal \"$purchase_completed\" within 14d\n\n", "")])
            .into(),
        W::RoutesParentParameter => Row::main("routes.parent_parameter", NESTED)
            .or(&[("    detail \"/detail\"\n", "    detail \"/detail/:id\"\n")])
            .or(&[("    detail \"/detail\"\n", "  detail \"/detail\"\n")])
            .into(),
        W::RoutesNestingUnused => {
            let pushed = changed(NESTED, &[("  home \"/home/:id\"\n", "  home \"/home\"\n"), (OPENS_NESTED, "    nav = push(nav, path(\"detail\"))\n")]);
            Row::main("routes.nesting_unused", pushed)
                .or(&[("    nav = push(nav, path(\"detail\"))\n", OPENS_NESTED)])
                .or(&[("    detail \"/detail\"\n", "  detail \"/detail\"\n")])
                .into()
        }
        W::RowFixedPresentation => Row::main("row.fixed", routed(&[(" presentation=\"sheet\" swipe", " presentation=(true ? \"sheet\" : \"cover\") swipe")]))
            .or(&[(" presentation=(true ? \"sheet\" : \"cover\") swipe", " presentation=\"sheet\" swipe")])
            .into(),
        W::RowFixedDetent => Row::main("row.fixed", routed(&[(" swipe=\"close\"\n", " swipe=\"close\" detent=(true ? \"medium\" : \"large\")\n")]))
            .or(&[(" detent=(true ? \"medium\" : \"large\")\n", " detent=\"medium large\"\n")])
            .into(),
        W::RowFixedSwipe => Row::main("row.fixed", routed(&[(" swipe=\"close\"\n", " swipe=close\n")])).or(&[(" swipe=close\n", " swipe=\"close\"\n")]).into(),
        W::SwipeAllNone => Row::main(
            "test.swipe_no_sheet",
            Program { main: routed(&[(" swipe=\"close\"\n", " swipe=none\n")]), tests: Some("test \"it swipes\"\n  event started\n  swipe\n".to_string()) },
        )
        .or(&[(" swipe=none\n", " swipe=\"close\"\n")])
        .away()
        .into(),
        W::StepPacingWord => Row::main(
            "step.pacing_word",
            format!("{ROUTED}\ntake closing\n  event started\n  tap \"close\" duration=300ms\n"),
        )
        .or(&[(" duration=300ms", "")])
        .into(),
        W::TakeAtPast => Row::main(
            "take.at_past",
            format!("{ROUTED}\ntake closing\n  event started\n  wait 2s\n  tap \"close\" at=1s\n"),
        )
        .or(&[("at=1s", "at=2s")])
        .or(&[(" at=1s", "")])
        .into(),
        W::StepSwipeTarget => Row::main(
            "step.swipe_target",
            format!("{ROUTED}\ntake swiping\n  event started\n  swipe \"close\" right\n"),
        )
        .or(&[("button id=\"close\" press=close", "button id=\"close\" press=close swiperight=close")])
        .or(&[("  swipe \"close\" right\n", "")])
        .into(),
    }
}

/// A question answered on a screen and a task an hour later whose action
/// ends with `{reads}`: `liked` has no `persist`, and no task's `when`
/// reads it.
const ASKED_LATER: &str = "event client answered()

component App
  state liked = false
  state asked = false
  on answered
    yes
  action yes
    liked = true
    asked = true
  task later  when asked
    after(1h, show)
  action show
    asked = false
{reads}";

/// A program with a router: a `routes` table at the top of its file, two
/// routes, and the root's view listing the stack, the first route a sheet
/// a swipe closes.
const ROUTED: &str = r#"routes nav
  home "/home"
  detail "/detail/:id"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  action open
    nav = push(nav, path("detail", "a1"))
  action close
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Card(title="Hi", open=open, close=close)  presentation="sheet" swipe="close"
      if e.name == "detail"
        Card(title=e.params.id, open=open, close=close)

component Card
  props
    title: string
    open: action
    close: action
  view
    column
      text title
      button id="close" press=close
        text "Close"
      button id="open" press=open
        text "Open"
"#;

/// [`ROUTED`]'s table.
const ROUTER_TABLE: &str = "routes nav\n  home \"/home\"\n  detail \"/detail/:id\"\n";
/// [`ROUTED`]'s line that pushes `home`.
const OPENS_HOME: &str = "    nav = push(nav, path(\"home\"))\n";
/// [`ROUTED`]'s line that pushes `detail`.
const OPENS_DETAIL: &str = "    nav = push(nav, path(\"detail\", \"a1\"))\n";
/// [`ROUTED`]'s action `close`.
const ROUTER_CLOSE: &str = "  action close\n    nav = back(nav)\n";
/// [`ROUTED`]'s root view.
const ROUTED_VIEW: &str = "  view\n    for e in stack(nav) key=e.id\n      if e.name == \"home\"\n        Card(title=\"Hi\", open=open, close=close)  presentation=\"sheet\" swipe=\"close\"\n      if e.name == \"detail\"\n        Card(title=e.params.id, open=open, close=close)\n";
/// [`ROUTED`]'s line of the page `home`.
const HOME_LINE: &str = "      if e.name == \"home\"\n";
/// [`ROUTED`]'s row of `home`.
const HOME_ROW: &str = "        Card(title=\"Hi\", open=open, close=close)  presentation=\"sheet\" swipe=\"close\"\n";
/// [`ROUTED`]'s line of the page `detail`.
const DETAIL_LINE: &str = "      if e.name == \"detail\"\n";
/// [`ROUTED`]'s row of `detail`.
const DETAIL_ROW: &str = "        Card(title=e.params.id, open=open, close=close)\n";

/// [`ROUTED`]'s pages written as a `match` on `subject` beneath the
/// stack's `for`, each case's pattern after `word`, with its row beneath
/// it.
fn stack_match(subject: &str, word: &str) -> String {
    format!("      match {subject}\n        {word}home\n  {HOME_ROW}        {word}detail\n  {DETAIL_ROW}")
}

/// A router whose `detail` row is nested under `home`, and opened: its
/// path lacks `home`'s parameter.
const NESTED: &str = r#"routes nav
  home "/home/:id"
    detail "/detail"

event client started()

component App
  on started
    begin
  action begin
    nav = open(nav, path("detail"))
  action close
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Card(close=close)
      if e.name == "detail"
        Card(close=close)

component Card
  props
    close: action
  view
    button id="close" press=close
      text "Close"
"#;

/// [`NESTED`]'s line that opens `detail`.
const OPENS_NESTED: &str = "    nav = open(nav, path(\"detail\"))\n";

/// [`ROUTED`] with changes.
fn routed(changes: &[(&str, &str)]) -> String {
    changed(ROUTED, changes)
}

/// A program of [`ROUTED`]'s with other names, for a row whose fix would
/// otherwise say its kind's general words: the router `pages`, the entry
/// `x`, `detail`'s parameter `item` and the root `Shop`.
fn renamed(text: &str) -> String {
    text.replace("nav", "pages")
        .replace("for e in", "for x in")
        .replace("=e.", "=x.")
        .replace("if e.", "if x.")
        .replace(":id\"", ":item\"")
        .replace("params.id", "params.item")
        .replace("component App", "component Shop")
}

/// A root view with its `for` held in a `row`.
fn held(view: &str) -> String {
    let mut out = String::new();
    for (at, line) in view.lines().enumerate() {
        if at == 1 {
            out.push_str("    row\n");
        }
        if at >= 1 {
            out.push_str("  ");
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Each line indented by two spaces.
fn indented(text: &str) -> String {
    text.lines().map(|line| format!("  {line}\n")).collect()
}

/// The base with its test file, a send `shown` declared and made by `begin`,
/// and the test's `expect ended` written as `step`.
/// [`sent`], with a send `remind` that `begin` sends into `asked`, handed one key of
/// `cost`, a derive that is exactly one read of a resource a host answers.
fn called(step: &str) -> Program {
    sent(step).changed(&[
        ("fn twice(x: number): number = x * 2\n", "send remind(kind: string, n: number): Lamp  needs client\nfn twice(x: number): number = x * 2\n"),
        ("    shown(name=\"a\", n=1)\n", "    shown(name=\"a\", n=1)\n    send asked = remind(kind=\"a\", n=cost[\"small\"])\n"),
        ("  derive d = n\n", "  derive d = n\n  derive cost = price_of\n"),
    ])
}

/// A send whose steps wait for the source `lookup`, and a test file
/// whose test calls it, then takes `step`.
fn asks_lookup(step: &str) -> Program {
    Program {
        main: "event client started()\n\nshape Contact\n  id: string\n\nsource lookup(email: string): Contact  needs server\nsend post_message(text: string)  needs server\n\nsend book_call(email: string)  needs server\n  let found = lookup(email=email)\n  post_message(text=found.id)\n\ncomponent App\n  on started\n    book\n  action book\n    book_call(email=\"a\")\n".to_string(),
        tests: Some(format!("test \"booking looks the contact up\"\n  call book_call email=\"a\"\n  {step}\n")),
    }
}

/// A send with steps, and a test file whose test's `call` is written as
/// `call`.
fn call_test(call: &str) -> Program {
    Program {
        main: "event client started()\n\nfn shout(text: string): string = text\nsend post_message(text: string)  needs server\n\nsend book_call(email: string, note: option<string>)  needs server\n  post_message(text=email)\n\ncomponent App\n  on started\n    book\n  action book\n    book_call(email=\"a\", note=none)\n".to_string(),
        tests: Some(format!("test \"booking tells sales\"\n  {call}\n")),
    }
}

/// An event the root hears, with one value its action takes and one it
/// does not, and a test file whose one step is `step`.
fn heard_test(step: &str) -> Program {
    Program {
        main: "fn shout(text: string): string = text\nevent client signed_up(plan: string, seats: option<number>)\n\ncomponent App\n  state chosen = \"\"\n  on signed_up\n    begin\n  action begin(plan: string)\n    chosen = plan\n    exit\n".to_string(),
        tests: Some(format!("test \"it starts\"\n  {step}\n  expect ended\n")),
    }
}

fn sent(step: &str) -> Program {
    tested(&[("  expect ended\n", &format!("  {step}\n"))]).changed(&[
        ("fn twice(x: number): number = x * 2\n", "send shown(name: string, n: number)  needs server\nfn twice(x: number): number = x * 2\n"),
        ("  action begin\n    n = 1\n", "  action begin\n    n = 1\n    shown(name=\"a\", n=1)\n"),
    ])
}

/// A row for a name nothing in reach declares, `name`, read in `wrong`:
/// followed by declaring it (as `member` of the root, or at the top of the
/// file as `top`), by declaring `top` in another file and bringing it in
/// with `use` (for what a file declares at its top), and by writing a name
/// in reach in its place, `reach`.
fn unknown(wrong: impl Into<Program>, name: &str, member: Option<&str>, top: Option<&str>, reach: (&str, &str)) -> Row {
    let used = format!("use {name} from \"extra\"\nfn twice(x: number): number = x * 2\n");
    let (anchor, declared) = match member {
        Some(member) => ("  on started\n", format!("{member}  on started\n")),
        None => ("shape Price\n", format!("{}shape Price\n", top.unwrap_or_default())),
    };
    let mut row = Row::main("name.unknown", wrong).or(&[(anchor, &declared)]);
    if let Some(top) = top {
        row = row.or_in(&[("extra.pr", "", top), ("main.pr", "fn twice(x: number): number = x * 2\n", &used)]);
    }
    row.or(&[reach])
}

/// A type an operator is written with, and a value of it in the base.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operand {
    Number,
    Duration,
    Moment,
    Boolean,
    Text,
}

const OPERANDS: [Operand; 5] = [Operand::Number, Operand::Duration, Operand::Moment, Operand::Boolean, Operand::Text];

impl Operand {
    fn value(self) -> &'static str {
        match self {
            Self::Number => "n",
            Self::Duration => "delay",
            Self::Moment => "when",
            Self::Boolean => "flag",
            Self::Text => "note",
        }
    }
}

/// What each operator of arithmetic takes: the pairs of
/// operand types, left first.
fn arithmetic_takes(operator: &str) -> &'static [(Operand, Operand)] {
    use Operand::{Duration as D, Moment as M, Number as N};
    match operator {
        "+" => &[(N, N), (D, D), (M, D)],
        "-" => &[(N, N), (D, D), (M, D), (M, M)],
        "*" | "/" => &[(N, N), (D, N)],
        "%" => &[(N, N)],
        _ => panic!("no operator `{operator}`"),
    }
}

/// What an ordering takes: two numbers, two durations or two moments.
const ORDERED: &[(Operand, Operand)] = &[(Operand::Number, Operand::Number), (Operand::Duration, Operand::Duration), (Operand::Moment, Operand::Moment)];

/// The pairs a refusal of `left` and `right` offers, of those an operator
/// `takes`: the ones that keep the left as written, then the ones that
/// keep the right; when none keeps either, every pair it takes.
fn kept(takes: &[(Operand, Operand)], left: Operand, right: Operand) -> Vec<(Operand, Operand)> {
    let mut out: Vec<(Operand, Operand)> = takes.iter().copied().filter(|(l, _)| *l == left).collect();
    out.extend(takes.iter().copied().filter(|(l, r)| *r == right && *l != left));
    if out.is_empty() {
        out = takes.to_vec();
    }
    out
}

/// Which remedy of arithmetic a row is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sum {
    /// Text joined with `+`.
    TextPlus,
    /// Any other pair an operator does not take.
    Arithmetic,
}

/// Every operator of arithmetic with every pair of operand types it does
/// not take, for the remedy `sum` says: text before `+` is joined with a
/// template; every other pair is worked out as the pairs offered.
fn sums(sum: Sum) -> Vec<Row> {
    let mut rows = Vec::new();
    for operator in ["+", "-", "*", "/", "%"] {
        let takes = arithmetic_takes(operator);
        for left in OPERANDS {
            for right in OPERANDS {
                if takes.contains(&(left, right)) {
                    continue;
                }
                let text_plus = operator == "+" && left == Operand::Text;
                if text_plus != (sum == Sum::TextPlus) {
                    continue;
                }
                let wrong = format!("{} {operator} {}", left.value(), right.value());
                if text_plus {
                    rows.push(joined_text(right));
                    continue;
                }
                let ways: Vec<String> = kept(planned(operator), left, right).iter().map(|(l, r)| format!("{} {operator} {}", l.value(), r.value())).collect();
                rows.push(derive_row("type.mismatch", &wrong, &ways));
            }
        }
    }
    rows
}

/// What an operator of arithmetic works out with a plan: what it takes,
/// but a duration multiplied or divided by a number, which the plan has
/// no instruction for (`plan.no_instruction`).
fn planned(operator: &str) -> &'static [(Operand, Operand)] {
    match operator {
        "*" | "/" | "%" => &[(Operand::Number, Operand::Number)],
        _ => arithmetic_takes(operator),
    }
}

/// Text joined with `+` to a value of `right`, followed by one template:
/// text and numbers shown as they are, a boolean as words with `if`, any
/// other value by a number held in a state of its own.
fn joined_text(right: Operand) -> Row {
    let wrong = format!("note + {}", right.value());
    match right {
        Operand::Text | Operand::Number => derive_row("type.mismatch", &wrong, &[format!("`${{note}}${{{}}}`", right.value())]),
        Operand::Boolean => derive_row("type.mismatch", &wrong, &["`${note}${flag ? \"yes\" : \"no\"}`".to_string()]),
        Operand::Duration | Operand::Moment => Row::main("type.mismatch", derive(&wrong))
            .what(format!("`{wrong}`"))
            .or(&[(&derived(&wrong), &derived("`${note}${shown}`")), ("  state n = 0\n", "  state n = 0\n  state shown = 2\n")]),
    }
}

/// Every ordering with every pair of operand types it does not take.
fn orderings() -> Vec<Row> {
    let mut rows = Vec::new();
    for operator in ["<", "<=", ">", ">="] {
        for left in OPERANDS {
            for right in OPERANDS {
                if ORDERED.contains(&(left, right)) {
                    continue;
                }
                let wrong = format!("{} {operator} {}", left.value(), right.value());
                // The ordered pairs that keep a side as written, and `==`
                // where the two are one type.
                let mut ways: Vec<String> = kept(ORDERED, left, right).iter().map(|(l, r)| format!("{} {operator} {}", l.value(), r.value())).collect();
                if left == right {
                    ways.push(format!("{} == {}", left.value(), right.value()));
                }
                rows.push(derive_row("type.mismatch", &wrong, &ways));
            }
        }
    }
    rows
}

/// A value of each type a condition may be written with, and another
/// value of its type to compare it with.
const CONDITIONS: &[(&str, &str)] = &[
    ("n", "0"),
    ("delay", "1s"),
    ("when", "when"),
    ("note", "\"\""),
    ("names", "names"),
    ("price", "price"),
    ("size", "\"small\""),
    ("price_of", "price_of"),
    ("maybe", "some(0)"),
];

/// A condition of each type but `boolean`, followed by comparing it.
fn conditions() -> Vec<Row> {
    CONDITIONS
        .iter()
        .map(|(value, other)| {
            // Any type is compared with `!=` and `==`; numbers, durations
            // and moments are ordered too.
            let ordered = ["n", "delay", "when"].contains(value);
            let marks: &[&str] = if ordered { &["!=", "==", ">"] } else { &["!=", "=="] };
            let ways: Vec<String> = marks.iter().map(|mark| format!("{value} {mark} {other} ? 1 : 2")).collect();
            derive_row("type.mismatch", &format!("{value} ? 1 : 2"), &ways)
        })
        .collect()
}

/// What the rows of a value that may be `none`, and of a `match`, read
/// beside the base, at the top of the file: a shape with fields that may
/// be `none`, and functions that give a value that may be `none`.
const MAYBE_TOP: &str = "shape Tip
  extra: option<number>
  offer: option<Price>
  lists: option<number[]>
fn maybe_price(): option<Price> = none
fn maybe_list(): option<number[]> = none
fn maybe_when(): option<moment> = none
fn maybe_costs(): option<map(enum<\"small\", \"large\">, number)> = none
";

/// What the same rows read beside the base, in the root.
const MAYBE_MEMBERS: &str = "  derive tip = Tip(extra=none, offer=none, lists=none)
  state nums: number[] = [1]
  state offers: Price[] = []
  state nested: number[][] = []
  state label: option<string> = none
  state pick: option<enum<\"small\", \"large\">> = none
  state pause: option<duration> = none
";

/// The base with what [`MAYBE_TOP`] and [`MAYBE_MEMBERS`] declare, and `d`
/// derived from `expr` (on lines of its own when it starts with a line
/// break).
fn maybes(expr: &str) -> String {
    let derived = if expr.starts_with('\n') { format!("  derive d ={expr}\n") } else { format!("  derive d = {expr}\n") };
    let shape = "shape Price\n  amount: number\n  label: string\n";
    base(&[(shape, &format!("{shape}{MAYBE_TOP}")), ("  derive d = n\n", &format!("{MAYBE_MEMBERS}{derived}"))])
}

/// A row whose wrong program derives `d` from `wrong` beside what
/// [`maybes`] declares, followed by deriving it from each of `ways`.
fn maybe_row(id: &'static str, what: &str, wrong: &str, ways: &[String]) -> Row {
    let program = maybes(wrong);
    let mut row = Row::main(id, program.clone()).what(what.to_string());
    for way in ways {
        row = row.or(&[(&program, &maybes(way))]);
    }
    row
}

/// A value that may be `none`, written each way a value is written: what
/// the way is, the text, and whether it is spelled, a name or a field of
/// one, so a `match` on lines of its own can take it apart and run lines
/// with what it holds. That last is what each row's count of ways is
/// held to.
type Maybe = (&'static str, &'static str, bool);

/// An `option<number>`, written each way.
const MAYBE_NUMBERS: &[Maybe] = &[
    ("a name", "maybe", true),
    ("a field of a shape", "tip.extra", true),
    ("a call", "opt(1)", false),
    ("the first item of a list", "first(nums)", false),
    ("in parentheses", "(maybe)", true),
    ("an `if`", "(flag ? maybe : opt(2))", false),
];

/// An `option<Price>`, written each way.
const MAYBE_PRICES: &[Maybe] = &[
    ("a name", "offer", true),
    ("a field of a shape", "tip.offer", true),
    ("a call", "maybe_price()", false),
    ("the first item of a list", "first(offers)", false),
    ("in parentheses", "(offer)", true),
    ("an `if`", "(flag ? offer : maybe_price())", false),
];

/// An `option<number[]>`, written each way.
const MAYBE_LISTS: &[Maybe] = &[
    ("a name", "lists", true),
    ("a field of a shape", "tip.lists", true),
    ("a call", "maybe_list()", false),
    ("the first item of a list", "first(nested)", false),
    ("in parentheses", "(lists)", true),
    ("an `if`", "(flag ? lists : maybe_list())", false),
];

/// For each way a value that may be `none` is written, a row that reads it
/// as `wrong` does, followed by each of `fallbacks`, and by `guarded`, when
/// there is one, where it is spelled.
fn maybe_reads(forms: &[Maybe], wrong: fn(&str) -> String, fallbacks: fn(&str) -> Vec<String>, guarded: Option<fn(&str) -> String>) -> Vec<Row> {
    forms
        .iter()
        .map(|(what, of, spelled)| {
            let mut ways = fallbacks(of);
            if let Some(guarded) = guarded.filter(|_| *spelled) {
                ways.push(guarded(of));
            }
            maybe_row("optional.unguarded", what, &wrong(of), &ways)
        })
        .collect()
}

/// An `option<number>` handed to a parameter that takes a `number`, written
/// each way: the spelled ways when `spelled`, the others when not. The
/// first are given a remedy that also takes it apart on lines of their
/// own, the others one that does not.
fn handed_maybe(spelled: bool) -> Vec<Row> {
    let forms: Vec<Maybe> = MAYBE_NUMBERS.iter().copied().filter(|(_, _, named)| *named == spelled).collect();
    maybe_reads(
        &forms,
        |of| format!("twice({of})"),
        |of| vec![format!("twice(match {of} {{ case some(v) => v, case none => 0 }})")],
        Some(|of| format!("\n    match {of}\n      case some(v) => twice(v)\n      case none => 0")),
    )
}

/// A subject that may be `none` of each type a `match` is written on,
/// and a value of the type it may be, written as a case, where its values
/// are written out.
const SUBJECTS: &[(&str, &str, Option<&str>)] = &[
    ("option<number>", "maybe", Some("1")),
    ("option<string>", "label", Some("\"a\"")),
    ("option<boolean>", "seen", Some("true")),
    ("option<enum>", "pick", Some("\"small\"")),
    ("option<duration>", "pause", None),
    ("option<moment>", "maybe_when()", None),
    ("option<list>", "lists", None),
    ("option<shape>", "offer", None),
    ("option<map>", "maybe_costs()", None),
];

/// Every way a case of a `match` on an option was once written, refused
/// for its form (`match.case_form`), the other case written as it is now:
/// `none` and `else` alone or after `->`, `case` with `:` or `->`, each
/// giving a value and running lines, on one line and with lines beneath
/// it. Followed by writing its head as the edit does, `case none` or
/// `case some(v)`, with `=>` where what it gives or runs is on its line.
/// And every subject's `match` with a case that names a value: followed
/// by `case some(v)` and comparing `v` with that value inside it.
fn case_forms() -> Vec<Row> {
    let mut rows = Vec::new();
    // A value: the old case, what it is now, and the other case.
    let values: &[(&str, &str, &str, &str)] = &[
        ("`none` after `->`", "none -> 1", "case none => 1", "case some(m) => 2"),
        ("`else` after `->`", "else -> 2", "case some(maybe) => 2", "case none => 1"),
        ("`case none` after `->`", "case none -> 1", "case none => 1", "case some(m) => 2"),
        ("`case none` after `:`", "case none: 1", "case none => 1", "case some(m) => 2"),
    ];
    for (what, old, now, other) in values {
        let matched = |case: &str| format!("\n    match maybe\n      {case}\n      {other}");
        rows.push(Row::main("match.case_form", derive(&matched(old))).what(format!("a case of a value, {what}")).or(&[(&format!("      {old}\n"), &format!("      {now}\n"))]));
    }
    // Lines: the old case, what it is now, and the other case.
    let lines: &[(&str, &str, &str, &str)] = &[
        ("`none` after `->`", "none -> n = 1", "case none => n = 1", "case some(m) => n = m"),
        ("`else` after `->`", "else -> n = 2", "case some(maybe) => n = 2", "case none => n = 1"),
        ("`none` with lines beneath", "none\n        n = 1", "case none\n        n = 1", "case some(m)\n        n = m"),
        ("`else` with lines beneath", "else\n        n = 2", "case some(maybe)\n        n = 2", "case none\n        n = 1"),
        ("`case none` after `:`", "case none: n = 1", "case none => n = 1", "case some(m) => n = m"),
        ("`case none` after `->`", "case none -> n = 1", "case none => n = 1", "case some(m) => n = m"),
        ("`case none:` with lines beneath", "case none:\n        n = 1", "case none\n        n = 1", "case some(m)\n        n = m"),
    ];
    for (what, old, now, other) in lines {
        let matched = |case: &str| format!("match maybe\n      {case}\n      {other}");
        rows.push(Row::main("match.case_form", line(&matched(old))).what(format!("a case of lines, {what}")).or(&[(&format!("      {old}\n"), &format!("      {now}\n"))]));
    }
    // A view.
    let chosen = ("  action pick\n", "  state chosen: option<enum<\"small\", \"large\">> = none\n  action pick\n");
    rows.push(
        Row::main("match.case_form", base(&[chosen, ("      text title\n", "      match chosen\n        none -> text \"None yet\"\n        case some(c) => text \"Chosen\"\n")]))
            .what("a case of a view, `none` after `->`")
            .or(&[("        none -> text \"None yet\"\n", "        case none => text \"None yet\"\n")]),
    );
    // A case that names a value, of each subject whose values are written out.
    for (ty, subject, own) in SUBJECTS {
        let Some(own) = own else { continue };
        let matched = |case: &str| format!("\n    match {subject}\n      case none => 2\n      {case}");
        rows.push(maybe_row(
            "match.case_form",
            &format!("a `{ty}` matched, a case that names `{own}`"),
            &matched(&format!("{own} -> 1")),
            &[matched(&format!("case some(v) => v == {own} ? 1 : 2"))],
        ));
    }
    rows.push(
        Row::main("match.case_form", line("match maybe\n      case none => n = 2\n      1 -> n = 1"))
            .what("a case of lines that names a value")
            .or(&[("      1 -> n = 1\n", "      case some(v)\n        if v == 1\n          n = 1\n")]),
    );
    rows
}

/// A `match` on a value that is never `none`, written each way the fix of
/// one is built from its cases: a value chosen by an enum, text, a number
/// and a boolean; lines chosen by them, by one case, two and three, with
/// the cases covering every value and not; a view's elements; and the
/// values a view's cases give, shown in an element. Each followed by the
/// choice by comparison its fix writes.
fn subject_rows() -> Vec<Row> {
    let mut rows = Vec::new();
    let values: &[(&str, &str, &str)] = &[
        ("text", "match note\n      \"a\" -> 1\n      else -> 2", "note == \"a\" ? 1 : 2"),
        ("a number", "match n\n      1 -> 1\n      else -> 2", "n == 1 ? 1 : 2"),
        ("a boolean", "match flag\n      true -> 1\n      false -> 2", "flag ? 1 : 2"),
        ("a boolean, `else` for `false`", "match flag\n      true -> 1\n      else -> 2", "flag ? 1 : 2"),
        ("text, an `else` first", "match note\n      else -> 1\n      \"a\" -> 2", "note == \"a\" ? 2 : 1"),
        ("a boolean, one case", "match flag\n      true -> 1", "flag ? 1 : 2"),
    ];
    for (what, wrong, way) in values {
        rows.push(
            Row::main("match.subject", derive(&format!("\n    {wrong}")))
                .what(format!("a value chosen by {what}"))
                .or(&[(&format!("  derive d =\n    {wrong}\n"), &derived(way))]),
        );
    }
    let lines: &[(&str, &str, &str)] = &[
        ("a boolean", "match flag\n      true -> n = 1\n      false -> n = 2", "if flag\n      n = 1\n    else\n      n = 2"),
        ("a boolean, `true` alone", "match flag\n      true -> n = 1", "if flag\n      n = 1"),
        ("a boolean, `false` alone", "match flag\n      false -> n = 2", "if not flag\n      n = 2"),
        ("text, one case", "match note\n      \"a\" -> n = 1", "if note == \"a\"\n      n = 1"),
        ("text, two cases and no `else`", "match note\n      \"a\" -> n = 1\n      \"b\" -> n = 2", "if note == \"a\"\n      n = 1\n    else if note == \"b\"\n      n = 2"),
        (
            "text, three cases and an `else`",
            "match note\n      \"a\" -> n = 1\n      \"b\" -> n = 2\n      else -> n = 3",
            "if note == \"a\"\n      n = 1\n    else if note == \"b\"\n      n = 2\n    else\n      n = 3",
        ),
        (
            "text, three cases and no `else`",
            "match note\n      \"a\" -> n = 1\n      \"b\" -> n = 2\n      \"c\" -> n = 3",
            "if note == \"a\"\n      n = 1\n    else if note == \"b\"\n      n = 2\n    else if note == \"c\"\n      n = 3",
        ),
    ];
    for (what, wrong, way) in lines {
        rows.push(
            Row::main("match.subject", line(wrong))
                .what(format!("lines chosen by {what}"))
                .or(&[(&format!("    {wrong}\n"), &format!("    {way}\n"))]),
        );
    }
    let noted = ("  action pick\n", "  state note = \"a\"\n  action pick\n");
    rows.push(
        Row::main("match.subject", base(&[noted, (CARD_VIEW, "  view\n    match note\n      \"a\" -> text \"A\"\n      else -> text \"Other\"\n")]))
            .what("elements chosen by text")
            .or(&[(
                "    match note\n      \"a\" -> text \"A\"\n      else -> text \"Other\"\n",
                "    if note == \"a\"\n      text \"A\"\n    else\n      text \"Other\"\n",
            )]),
    );
    rows.push(
        Row::main("match.subject", base(&[noted, ("      text title\n", "      text id=\"sized\"\n        match note\n          \"a\" -> \"A\"\n          else -> \"Other\"\n")]))
            .what("values a view's cases give, chosen by text")
            .or(&[(
                "      text id=\"sized\"\n        match note\n          \"a\" -> \"A\"\n          else -> \"Other\"\n",
                "      text (note == \"a\" ? \"A\" : \"Other\") id=\"sized\"\n",
            )]),
    );
    rows
}

/// A component with no action prop, pressed with what is not an action.
const PANEL: &str = "routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Panel

component Panel
  state taps = 0
  action tap
    taps = 1
  view
    column
      button id=\"tap\" press=taps
        text \"Tap\"
";

/// A root that reads a derive of each of two files.
const ONE_NAME: &str = "use first from \"a\"
use second from \"b\"

event client started()

component App
  derive one = first
  derive two = second
  on started
    leave
  action leave
    exit
";

/// A kind's own wrong program.
fn kind_row(id: &'static str) -> Row {
    let kind = refusals::kind_of(id).unwrap_or_else(|| panic!("no kind `{id}`"));
    let files: Vec<(&str, &str)> = kind.wrong.files.iter().map(|File { path, text }| (*path, *text)).collect();
    let mut row = Row::new(id, &files);
    row.root = kind.wrong.root;
    row
}

/// The kinds whose general remedy this crate's remedies reworded, and the
/// messages that name a form to write, each with a row: what it is.
fn general_rows() -> Vec<(&'static str, Row)> {
    vec![
        ("props.unknown", kind_row("props.unknown").or(&[("close=leave, open=leave", "close=leave")])),
        (
            "source.sent",
            kind_row("source.sent").or(&[(
                "  mutation free: Free\n  action ask\n    send free = check(name=\"ada\")\n",
                "  state name = \"ada\"\n  resource free = check(name=name)\n",
            )]),
        ),
        (
            "send.read",
            kind_row("send.read").or(&[("  resource free = check(name=name)\n", "  mutation free: Free\n  action ask\n    send free = check(name=name)\n")]),
        ),
        (
            "resource.not_root",
            kind_row("resource.not_root").or(&[
                ("component App\n", "component App\n  resource free = check(name=\"ada\")\n"),
                ("component Home\n  resource free = check(name=\"ada\")\n", "component Home\n"),
            ]),
        ),
        ("resource.cycle", kind_row("resource.cycle").or(&[("when not pending(free)", "when name != \"\"")])),
        ("view.use_content", kind_row("view.use_content").or(&[("      Badge(label=\"New\")\n        text \"Today\"\n", "      Badge(label=\"Today\")\n")])),
        ("view.uses_itself", kind_row("view.uses_itself").or(&[("      text label\n      Badge(label=label)\n", "      text label\n")])),
        ("for.no_key", kind_row("for.no_key").or(&[("\"Monthly\"]\n", "\"Monthly\"] key=name\n")])),
        ("for.key_kind", kind_row("for.key_kind").or(&[("key=plan\n", "key=plan.id\n")])),
        ("for.key_reads", kind_row("for.key_reads").or(&[("key=index", "key=name")])),
        (
            "for.outside_element",
            kind_row("for.outside_element").or(&[(
                "    for name in [\"Yearly\", \"Monthly\"] key=name\n      Badge(label=name)\n",
                "    column\n      for name in [\"Yearly\", \"Monthly\"] key=name\n        Badge(label=name)\n",
            )]),
        ),
        (
            "for.in_stack",
            kind_row("for.in_stack").or(&[(
                "    stack\n      for name in [\"Yearly\", \"Monthly\"] key=name\n        Badge(label=name)\n",
                "    stack\n      column\n        for name in [\"Yearly\", \"Monthly\"] key=name\n          Badge(label=name)\n",
            )]),
        ),
        ("for.attribute", kind_row("for.attribute").or(&[("key=name gap=12", "key=name"), ("    column\n", "    column gap=12\n")])),
        ("limit.rows", kind_row("limit.rows").or(&[(", 7]", "]")])),
        ("scroll.unbounded", kind_row("scroll.unbounded").or(&[("    scroll\n", "    scroll height=\"100%\"\n")])),
        (
            "scroll.look",
            kind_row("scroll.look").or(&[(
                "    scroll height=\"100%\" gap=12\n      text \"Terms of use\"\n      text \"Privacy\"\n",
                "    scroll height=\"100%\"\n      column gap=12\n        text \"Terms of use\"\n        text \"Privacy\"\n",
            )]),
        ),
        ("input.look", kind_row("input.look").or(&[(" height=44 justify-content=\"center\"\n", " height=44\n")])),
        ("test.on_alone", kind_row("test.on_alone").or(&[("  on ipad\n", "  on ipad\n  app opens\n")]).away()),
        ("test.devices", kind_row("test.devices").or(&[("  on watch\n", "  on ipad\n")])),
        ("view.event", kind_row("view.event").or(&[("change=close", "press=close")])),
        ("style.unknown_property", kind_row("style.unknown_property").or(&[("colour=#151c1f", "background-color=#151c1f")])),
        ("style.property", kind_row("style.property").or(&[("box-sizing=\"border-box\"", "border-width=4")])),
        ("color.dark_word", kind_row("color.dark_word").or(&[("#432D25 dark #F3E9E0", "\"light-dark(#432D25, #F3E9E0)\"")])),
        ("color.light_dark", kind_row("color.light_dark").or(&[("light-dark(#16211d)", "light-dark(#16211d, #eef3f1)")])),
        ("color_scheme.value", kind_row("color_scheme.value").or(&[("color-scheme=shade", "color-scheme=\"dark\"")])),
        ("calc.percent", kind_row("calc.percent").or(&[("+ 10%)", "+ 16)")])),
        ("env.name", kind_row("env.name").or(&[("env(safe-area-top)", "env(safe-area-inset-top)")])),
        ("env.in_logic", kind_row("env.in_logic").or(&[("padding-top=(env(safe-area-inset-top) + 16)", "padding-top=\"calc(env(safe-area-inset-top) + 16)\"")])),
        ("style.value", kind_row("style.value").or(&[("gap=-8", "gap=8")])),
        (
            "style.value, a length's unit",
            Row::main(
                "style.value",
                base(&[("shape Price\n", "style Look\n  padding=\"24vw 12\"\nshape Price\n"), ("    column\n      text title\n", "    column class=Look\n      text title\n")]),
            )
            .or(&[("\"24vw 12\"", "\"24 12\"")]),
        ),
        ("style.part", kind_row("style.part").or(&[(":pressed", ":disabled")])),
        ("style.unknown", kind_row("style.unknown").or(&[("class=Crad", "class=Card")])),
        ("style.from_itself", kind_row("style.from_itself").or(&[("style Card from Card", "style Card")])),
        ("class.not_style", kind_row("class.not_style").or(&[("class=12", "class=Card")])),
        (
            "style.text_only",
            kind_row("style.text_only").or(&[("    column font-size=14\n", "    column\n"), ("text \"Close\"\n", "text \"Close\" font-size=14\n")]),
        ),
        (
            "style.two_writers",
            kind_row("style.two_writers").or(&[("flex=(roomy ? 2 : 1) flex-grow=4", "flex-grow=(roomy ? 2 : 1)")]),
        ),
        (
            "view.unknown_attribute",
            kind_row("view.unknown_attribute")
                .or(&[("      text \"Welcome\" size=24\n", "      text \"Welcome\" font-size=24\n")]),
        ),
        ("disabled.not_control", kind_row("disabled.not_control").or(&[("column class=Card disabled=true", "column class=Card")])),
        (
            "disabled.not_control, on a run",
            Row::main(
                "disabled.not_control",
                base(&[("      text title\n", "      text\n        text \"Then \"\n        text \"$4.99\" disabled=true\n")]),
            )
            .or(&[("        text \"$4.99\" disabled=true\n", "        text \"$4.99\"\n")]),
        ),
        ("role.tag", kind_row("role.tag").or(&[("    column\n      text \"Plans\" role=\"group\"\n", "    column role=\"group\"\n      text \"Plans\"\n")])),
        ("role.press", kind_row("role.press").or(&[("padding=12\n", "padding=12 press=close\n")])),
        (
            "checked.not_radio",
            kind_row("checked.not_radio").or(&[(
                "      button checked=yearly press=pick\n        text \"Yearly\"\n",
                "      row role=\"radiogroup\" label=\"Plan\"\n        button role=\"radio\" checked=yearly press=pick\n          text \"Yearly\"\n",
            )]),
        ),
        (
            "checked.not_radio, on a run",
            Row::main(
                "checked.not_radio",
                base(&[
                    ("  action pick\n", "  state yearly = true\n  action pick\n"),
                    ("      text title\n", "      text\n        text \"Plan: \"\n        text \"Yearly\" checked=yearly\n"),
                ]),
            )
            .or(&[(
                "      text\n        text \"Plan: \"\n        text \"Yearly\" checked=yearly\n",
                "      row role=\"radiogroup\" label=\"Plan\"\n        button role=\"radio\" checked=yearly press=pick\n          text \"Yearly\"\n",
            )])
            .away(),
        ),
        (
            "number.into_word, a length's unit",
            Row::main("number.into_word", base(&[("    column\n      text title\n", "    column padding=24px\n      text title\n")])).or(&[("padding=24px", "padding=24")]),
        ),
        ("template.not_text", kind_row("template.not_text").or(&[("note = `finished ${done}`", r#"note = done ? "finished" : "not finished""#)])),
        (
            "template.not_text, a duration",
            Row::main("template.not_text", "event client started()\n\ncomponent App\n  state delay = 2s\n  state note = \"x\"\n  on started\n    leave\n  action leave\n    note = `after ${delay}`\n")
                .or(&[("  state delay = 2s\n", "  state delay = 2s\n  state minutes = 2\n"), ("${delay}", "${minutes} minutes")]),
        ),
        ("plan.no_instruction", kind_row("plan.no_instruction").or(&[("delay = delay * 2", "delay = 4s")])),
        ("route.leading_not_fixed", kind_row("route.leading_not_fixed").or(&[("leave(days)", "leave(3)")])),
        ("since.combined", kind_row("since.combined").or(&[("since(opened) > since(paid)", "since(opened) > 3d and since(paid) < 1d")])),
        ("since.stale", kind_row("since.stale").or(&[("[match since(app.open) { case some(ago) => ago, case none => 0s }]", "[1d]")])),
        (
            "since.shown",
            kind_row("since.shown").or(&[("component App\n", "component App\n  derive long_away = away >= 3d\n"), ("long=away >= 3d", "long=long_away")]),
        ),
        ("steps.place", kind_row("steps.place").or(&[("  Notice(shown=true)\n", "")])),
        ("steps.reach", kind_row("steps.reach").or(&[("  exit\n", "")])),
        ("steps.answer", kind_row("steps.answer").or(&[("  email\n", "  Contact(id=email)\n")])),
        ("steps.let", kind_row("steps.let").or(&[("let posted = post_message", "post_message")])),
        ("steps.unused", kind_row("steps.unused").or(&[("  create_contact(email=email)\n", "  let contact = create_contact(email=email)\n")])),
        ("steps.cycle", kind_row("steps.cycle").or(&[("  book_call(email=email)\n", "")])),
        ("test.place", kind_row("test.place").or(&[("  event started\n", "  expect sent post_message text=\"ana@example.com\"\n")])),
        ("limit.steps_depth", kind_row("limit.steps_depth").or(&[("  s2(n=n)\n", "  noted(n=n)\n")]).away()),
        ("limit.steps_lets", kind_row("limit.steps_lets").or(&[("  let a64 = marked(n=n)\n", "")]).away()),
        ("limit.steps_size", kind_row("limit.steps_size").or(&[("  if n > 12\n    let a12 = marked(n=n)\n", "")]).away()),
        (
            "animationcue.with_timeline",
            kind_row("animationcue.with_timeline")
                .or(&[("animation=\"shrink linear\" animation-timeline=\"--plans\" ", "animation=\"shrink 400ms linear\" ")]),
        ),
        (
            "assigned.split",
            kind_row("assigned.split").or(&[("split=\"80 20\"", "split=\"72 18\"")]),
        ),
        (
            "assigned.split, without holdout",
            Row::main(
                "assigned.split",
                "use assigned from \"nuxie/experiments\"\n\ncomponent App\n  resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\", split=\"60 30\")\n",
            )
            .or(&[("split=\"60 30\"", "split=\"80 20\"")]),
        ),
        (
            "assigned.split, omitting split",
            kind_row("assigned.split").or(&[(", split=\"80 20\", holdout=10", ", holdout=10")]),
        ),
        (
            "host.one_name",
            Row::new("host.one_name", &[("main.pr", ONE_NAME), ("a.pr", "resource check: number  needs client\nderive first = check\n"), ("b.pr", "resource check: number  needs client\nderive second = check\n")])
                .or_in(&[("b.pr", "resource client check", "resource client verify"), ("b.pr", "= check\n", "= verify\n")]),
        ),
        (
            "call.shape_needed, update_customer bare list",
            Row::main(
                "call.shape_needed",
                "use update_customer from \"nuxie/person\"\n\nevent client started()\n\ncomponent App\n  on started\n    save\n  action save\n    update_customer([\"calm\"])\n",
            )
            .or(&[
                ("event client started()\n", "event client started()\n\nshape UpdateCustomer\n  plan: string[]\n"),
                ("update_customer([\"calm\"])", "update_customer(UpdateCustomer(plan=[\"calm\"]))"),
            ]),
        ),
        (
            "call.shape_needed, update_customer bare duration",
            Row::main(
                "call.shape_needed",
                "use update_customer from \"nuxie/person\"\n\nevent client started()\n\ncomponent App\n  on started\n    save\n  action save\n    update_customer(10m)\n",
            )
            .or(&[
                ("event client started()\n", "event client started()\n\nshape UpdateCustomer\n  plan: duration\n"),
                ("update_customer(10m)", "update_customer(UpdateCustomer(plan=10m))"),
            ]),
        ),
    ]
}

/// The drawings handed in beside every program here: the one icon a row
/// names, `close`, whose drawing is Lucide's `x`.
/// The folder's one picture, which a row's `image` shows.
const ASSETS: &[primer_compile::Asset<'static>] = &[
    primer_compile::Asset { path: "assets/brand-bold.ttf", kind: primer_compile::AssetKind::Font, bytes: 2_048 },
    primer_compile::Asset { path: "assets/brand.ttf", kind: primer_compile::AssetKind::Font, bytes: 2_048 },
    primer_compile::Asset { path: "assets/hero.jpg", kind: primer_compile::AssetKind::Picture { width: 1200, height: 800 }, bytes: 4_096 },
    primer_compile::Asset { path: "assets/intro.mp4", kind: primer_compile::AssetKind::Video { width: 1280, height: 720 }, bytes: 65_536 },
];

const DRAWINGS: &[Drawing<'static>] = &[Drawing {
    set: "lucide",
    name: "x",
    width: 24.0,
    height: 24.0,
    body: "<path fill=\"none\" stroke=\"currentColor\" stroke-linecap=\"round\" stroke-linejoin=\"round\" stroke-width=\"2\" d=\"M18 6L6 18M6 6l12 12\"/>",
}];

fn compile(files: &[(String, String)], root: &str) -> Result<(), Refused> {
    let handed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    compile_with_tests_in(&handed, ASSETS, DRAWINGS, root, &HEADER).map(|_| ())
}

fn same_file(path: &str, file: &str) -> bool {
    path.strip_suffix(".pr").unwrap_or(path) == file
}

/// The lines of `followed` that stand where line `line` (from 1) of
/// `wrong` stood: the same line when the change is before or after it,
/// and the lines the change wrote when it is inside the change. Whether
/// it is inside the change.
fn mapped(wrong: &str, followed: &str, line: usize) -> (Vec<usize>, bool) {
    let w: Vec<&str> = wrong.lines().collect();
    let f: Vec<&str> = followed.lines().collect();
    let prefix = w.iter().zip(&f).take_while(|(a, b)| a == b).count();
    let most = w.len().min(f.len()) - prefix;
    let suffix = w.iter().rev().zip(f.iter().rev()).take(most).take_while(|(a, b)| a == b).count();
    let index = line - 1;
    if index < prefix {
        (vec![line], false)
    } else if index >= w.len() - suffix {
        (vec![index + f.len() - w.len() + 1], false)
    } else {
        let written: Vec<usize> = (prefix..f.len() - suffix).map(|index| index + 1).collect();
        (if written.is_empty() { vec![prefix + 1] } else { written }, true)
    }
}

/// Derives that double a text sixteen times, each line begun with
/// `indent`: `d0` is `"x"` and each next one the one before written twice,
/// so the last, `d16`, is 65,536 bytes, one past the largest value.
fn doubled(indent: &str) -> String {
    let mut chain = format!("{indent}derive d0 = \"x\"\n");
    for n in 1..=16 {
        chain.push_str(&format!("{indent}derive d{n} = `${{d{}}}${{d{}}}`\n", n - 1, n - 1));
    }
    chain
}

/// The last line of [`doubled`], after `derive `.
const DOUBLED_LAST: &str = "d16 = `${d15}${d15}`\n";

/// The lines (from 1) of `after` that a change of `before` wrote.
fn written_lines(before: &str, after: &str) -> Vec<usize> {
    let b: Vec<&str> = before.lines().collect();
    let a: Vec<&str> = after.lines().collect();
    if a == b {
        return Vec::new();
    }
    let prefix = b.iter().zip(&a).take_while(|(x, y)| x == y).count();
    let most = b.len().min(a.len()) - prefix;
    let suffix = b.iter().rev().zip(a.iter().rev()).take(most).take_while(|(x, y)| x == y).count();
    (prefix..a.len() - suffix).map(|index| index + 1).collect()
}

/// What a row found: the place, and each way of following its fix.
struct Judged {
    place: Option<(String, usize)>,
    problems: Vec<String>,
    /// Refusals left at the place by a program that follows the fix.
    still: Vec<String>,
}

fn show(refusal: &Refusal) -> String {
    format!("{} ({:?}) at {}:{}: {} / fix: {}", refusal.id, refusal.written, refusal.file, refusal.at.start.line, refusal.message, refusal.fix)
}

/// Judges `row`: refused at a place `at` picks with its id; each program
/// that follows the fix has no refusal at that place, nor on a line the
/// change wrote.
fn judge(row: &Row, at: &dyn Fn(&Refusal) -> bool, own: Option<Written>) -> Judged {
    let mut judged = Judged { place: None, problems: Vec::new(), still: Vec::new() };
    let refused = match compile(&row.files, row.root) {
        Ok(()) => {
            judged.problems.push("the wrong program compiles".to_string());
            return judged;
        }
        Err(refused) => refused,
    };
    if !refused.faults.is_empty() {
        judged.problems.push(format!("faults: {:?}", refused.faults));
    }
    let found: Vec<&Refusal> = refused.refusals.iter().filter(|refusal| at(refusal)).collect();
    let Some(first) = found.first() else {
        let all: Vec<String> = refused.refusals.iter().map(show).collect();
        judged.problems.push(format!("not refused there; refused: {all:#?}"));
        return judged;
    };
    for refusal in &found {
        if refusal.id != row.id {
            judged.problems.push(format!("refused as `{}`, not `{}`", refusal.id, row.id));
        }
        if own.is_some() && refusal.general() {
            judged.problems.push("the place gives the kind's general remedy".to_string());
        }
    }
    if row.followed.len() != first.ways {
        judged.problems.push(format!("the fix offers {} ways, and {} programs follow it", first.ways, row.followed.len()));
    }
    let line = first.at.start.line as usize;
    let file = first.file.clone();
    judged.place = Some((file.clone(), line));
    let mut at_place = false;
    for (index, changes) in row.followed.iter().enumerate() {
        let mut files = row.files.clone();
        for change in changes {
            if change.from.is_empty() && !files.iter().any(|(path, _)| *path == change.file) {
                files.push((change.file.clone(), change.to.clone()));
                continue;
            }
            let Some((_, text)) = files.iter_mut().find(|(path, _)| *path == change.file) else {
                judged.problems.push(format!("no file `{}`", change.file));
                continue;
            };
            if text.matches(change.from.as_str()).count() != 1 {
                judged.problems.push(format!("`{}` is not found once in `{}`", change.from, change.file));
                continue;
            }
            *text = text.replacen(change.from.as_str(), change.to.as_str(), 1);
        }
        let wrong_text = row.files.iter().find(|(path, _)| same_file(path, &file)).map(|(_, text)| text.as_str()).unwrap_or("");
        let followed_text = files.iter().find(|(path, _)| same_file(path, &file)).map(|(_, text)| text.as_str()).unwrap_or("");
        let (lines, inside) = mapped(wrong_text, followed_text, line);
        at_place |= inside;
        // The place, and every line the change wrote, in each file.
        let mut watched: Vec<(String, usize)> = lines.iter().map(|line| (file.clone(), *line)).collect();
        for (path, after) in &files {
            let before = row.files.iter().find(|(wrong, _)| wrong == path).map_or("", |(_, text)| text.as_str());
            let name = path.strip_suffix(".pr").unwrap_or(path).to_string();
            watched.extend(written_lines(before, after).into_iter().map(|line| (name.clone(), line)));
        }
        if let Err(again) = compile(&files, row.root) {
            for refusal in again.refusals.iter().filter(|refusal| watched.contains(&(refusal.file.clone(), refusal.at.start.line as usize))) {
                judged.still.push(format!("way {}: {}", index + 1, show(refusal)));
            }
            if !again.faults.is_empty() {
                judged.problems.push(format!("a followed program faults: {:?}", again.faults));
            }
        }
    }
    if row.followed.is_empty() {
        judged.problems.push("no program follows the fix".to_string());
    } else if !at_place && !row.away {
        judged.problems.push(format!("no program that follows the fix writes at the place, {file}:{line}"));
    }
    judged
}

/// Every place of the compiler that writes a remedy of its own, and every
/// general remedy or message reworded to name a form: refused where its
/// row says, and gone where the fix is followed.
#[test]
fn every_fix_followed_removes_its_refusal() {
    let mut failures = Vec::new();
    let mut table = Vec::new();
    let mut rows = 0usize;
    let mut unreached = 0usize;
    for &by in Written::ALL {
        let found = match place(by) {
            Case::Rows(found) => found,
            Case::Unreached(why) => {
                unreached += 1;
                table.push(format!("{by:?}: no program reaches it: {why}"));
                continue;
            }
        };
        for row in found {
            rows += 1;
            let judged = judge(&row, &|refusal: &Refusal| refusal.written == Some(by), Some(by));
            let what = if row.what.is_empty() { format!("{by:?}") } else { format!("{by:?} {}", row.what) };
            report(&what, &judged, &mut table, &mut failures);
        }
    }
    for (what, row) in general_rows() {
        rows += 1;
        let judged = judge(&row, &|refusal: &Refusal| refusal.id == row.id && refusal.written.is_none(), None);
        report(what, &judged, &mut table, &mut failures);
    }
    let _ = writeln!(std::io::stderr(), "{rows} rows, {unreached} places no program reaches\n{}", table.join("\n"));
    assert!(failures.is_empty(), "{} rows fail:\n{}", failures.len(), failures.join("\n\n"));
}

fn report(what: &str, judged: &Judged, table: &mut Vec<String>, failures: &mut Vec<String>) {
    let place = judged.place.as_ref().map_or("-".to_string(), |(file, line)| format!("{file}:{line}"));
    let status = if judged.problems.is_empty() && judged.still.is_empty() { "ok" } else { "FAILS" };
    table.push(format!("{what}: {place}: {status}"));
    if !judged.problems.is_empty() {
        failures.push(format!("{what} (row): {}", judged.problems.join("; ")));
    }
    if !judged.still.is_empty() {
        failures.push(format!("{what} (still refused when followed): {}", judged.still.join("; ")));
    }
}

/// The base program, which most rows change, compiles, and so does the
/// program with a router the router's rows change.
#[test]
fn the_base_compiles() {
    for base in [BASE, ROUTED] {
        let files = vec![("main.pr".to_string(), base.to_string())];
        if let Err(refused) = compile(&files, "main") {
            panic!("{:#?}", refused.refusals.iter().map(show).collect::<Vec<_>>());
        }
    }
}

fn crate_dir() -> PathBuf {
    PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")))
}

fn sources(dir: &Path, out: &mut Vec<String>) {
    for entry in fs::read_dir(dir).unwrap_or_else(|error| panic!("{}: {error}", dir.display())) {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            out.push(fs::read_to_string(&path).expect("a source file"));
        }
    }
}

/// Whether `text` holds `word` with no name character after it.
fn count_word(text: &str, word: &str) -> usize {
    text.match_indices(word).filter(|(at, _)| text[at + word.len()..].chars().next().is_none_or(|c| !(c.is_alphanumeric() || c == '_'))).count()
}

/// Each tag is written at exactly one place of the compiler's source, so
/// its row is the row of that one remedy.
#[test]
fn each_place_tag_is_written_once() {
    let mut texts = Vec::new();
    sources(&crate_dir().join("src"), &mut texts);
    let mut failures = Vec::new();
    for by in Written::ALL {
        let word = format!("Written::{by:?}");
        let count: usize = texts.iter().map(|text| count_word(text, &word)).sum();
        if count != 1 {
            failures.push(format!("{word} is written {count} times"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// UNIV-8117 Finding 2: every way offered by `animationcue.with_timeline`'s fix
/// compiles cleanly on case 840's form (`animation="shrink linear"` with no
/// duration, both without and with `animation-range=`).
#[test]
fn animationcue_with_timeline_every_fix_compiles() {
    let program = |line: &str| -> Vec<(String, String)> {
        let source = format!(
            "\
routes nav
  home \"/\"

event client started()

keyframes shrink
  0% opacity=1
  50% opacity=0.7 cue=\"halfway\"
  100% opacity=0.4

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column height=\"100%\"
      {line}
        text \"Choose a plan\"
      scroll flex=1 scroll-timeline=\"--plans y\"
        column
          text \"Annual\"
          button press=close
            text \"Close\"
"
        );
        vec![("main.pr".to_string(), source)]
    };

    for (wrong, fix_one, fix_two) in [
        (
            "box animation=\"shrink linear\" animation-timeline=\"--plans\" animationcue=close",
            "box animation=\"shrink 400ms linear\" animationcue=close",
            "box animation=\"shrink linear\" animation-timeline=\"--plans\"",
        ),
        (
            "box animation=\"shrink linear\" animation-timeline=\"--plans\" animation-range=\"0 120\" animationcue=close",
            "box animation=\"shrink 400ms linear\" animationcue=close",
            "box animation=\"shrink linear\" animation-timeline=\"--plans\" animation-range=\"0 120\"",
        ),
    ] {
        let err = compile(&program(wrong), "main").expect_err("wrong form is refused");
        assert!(err.faults.is_empty(), "wrong form must not fault: {:?}", err.faults);
        assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["animationcue.with_timeline"]);
        if let Err(err) = compile(&program(fix_one), "main") {
            panic!("first fix of `animationcue.with_timeline` failed to compile: {:#?}", err.refusals.iter().map(show).collect::<Vec<_>>());
        }
        if let Err(err) = compile(&program(fix_two), "main") {
            panic!("second fix of `animationcue.with_timeline` failed to compile: {:#?}", err.refusals.iter().map(show).collect::<Vec<_>>());
        }
    }
}
