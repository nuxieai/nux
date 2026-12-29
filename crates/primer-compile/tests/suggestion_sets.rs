//! The set each place suggests from is the set its checking code takes
//! there, found by the compiler and not described beside it.
//!
//! One program declares a name of every kind. Each place is written into
//! it with one word, for every declared name and every word of the
//! language a set may hold:
//!
//! - **A, nothing suggested that the place refuses.** The word is the name
//!   with one character added. Where the compiler gives an edit, the
//!   edited program has no refusal at the word that says the name is not
//!   one the place takes.
//! - **B, nothing taken that the place leaves out.** The word is the name
//!   itself. Where no refusal at the word says the place does not take it,
//!   the place takes it, and so the word between it and a second name the
//!   place takes, as near to each, gives no edit.
//!
//! What says the place does not take a name is the place's own list of
//! ids ([`Place::refuses`]), with every `syntax.` and `foreign.` refusal,
//! where the word never reaches the place as a name.

mod support;

use std::fmt;
use std::io::Write;

use primer_compile::refusals::{self, Edit, Refusal, Refused};
use primer_compile::syntax::Pos;
use primer_compile::{Header, compile_with_tests};

const HEADER: Header<'static> = Header { app: "app", experience: "sets", version: 1 };

fn compile(files: &[(&str, &str)]) -> Result<(primer_plan::Plan, Vec<primer_compile::CompiledTest>), Refused> {
    compile_with_tests(files, "main", &HEADER)
}

use support::{KITCHEN, KITCHEN_TESTS};

/// How to declare one more name of a kind: text for markers, `@` for the
/// name.
type Extra = &'static [(&'static str, &'static str)];

const SHAPE: Extra = &[("<TOP>", "shape @\n  y: number\n")];
const FIELD: Extra = &[("<FIELD>", "  @: option<number>\n")];
const FACT: Extra = &[("<TOP>", "derive @ = 1\n")];
const RESOURCE: Extra = &[("<TOP>", "resource client @: number\n")];
const FUNCTION: Extra = &[("<TOP>", "fn @(x: number): number = x\n")];
const FUNCTION_PARAMETER: Extra = &[("<FPARAM>", ", @: number")];
const ANSWERED: Extra = &[("<TOP>", "send client @(): Price\n")];
const ANSWERED_PARAMETER: Extra = &[("<EPARAM>", ", @: option<string>")];
const MUTATION: Extra = &[("<APP>", "  mutation @: Price\n")];
const SEND: Extra = &[("<TOP>", "send server @()\n")];
const SEND_PARAMETER: Extra = &[("<SPARAM>", ", @: option<string>")];
const COMPONENT: Extra = &[("<END>", "\ncomponent @\n")];
const STATE: Extra = &[("<APP>", "  state @ = 1\n")];
const DERIVE: Extra = &[("<APP>", "  derive @ = 1\n")];
const ROUTE: Extra = &[("<ROUTE>", "  @ \"/@\"\n"), ("<CASE>", "      if e.name == \"@\"\n        Done\n")];
const ACTION: Extra = &[("<ACTIONS>", "  action @\n    exit\n")];
const RECEIVES: Extra = &[("<RECV>", ", @: number")];
const PROP: Extra = &[("<PROPS>", "    @: number\n"), ("<GIVE>", ", @=1")];
const ACTION_PROP: Extra = &[("<PROPS>", "    @: action\n"), ("<GIVE>", ", @=finish")];
const CARD_STATE: Extra = &[("<CARD>", "  state @ = 1\n")];
const CARD_DERIVE: Extra = &[("<CARD>", "  derive @ = 1\n")];
const CARD_ACTION: Extra = &[("<CARD>", "  action @\n    close_it\n")];

/// Every name the program declares, and how to declare another of its
/// kind.
const DECLARED: &[(&str, Extra)] = &[
    ("Price", SHAPE),
    ("amount", FIELD),
    ("label", FIELD),
    ("launch_count", FACT),
    ("catalog_size", RESOURCE),
    ("prices", RESOURCE),
    ("half_of", FUNCTION),
    ("whole_number", FUNCTION_PARAMETER),
    ("purchase", ANSWERED),
    ("log_it", ANSWERED),
    ("product_id", ANSWERED_PARAMETER),
    ("bought", MUTATION),
    ("report", SEND),
    ("reason", SEND_PARAMETER),
    ("App", COMPONENT),
    ("Card", COMPONENT),
    ("Done", COMPONENT),
    ("count", STATE),
    ("plan", STATE),
    ("doubled", DERIVE),
    ("price_value", DERIVE),
    ("home", ROUTE),
    ("thanks", ROUTE),
    ("begin", ACTION),
    ("finish", ACTION),
    ("start", ACTION),
    ("amount", RECEIVES),
    ("title", PROP),
    ("size", PROP),
    ("close_it", ACTION_PROP),
    ("open_count", CARD_STATE),
    ("shown_size", CARD_DERIVE),
    ("close_card", CARD_ACTION),
];

/// Every word of the language a set may hold: the type words, the value
/// words, the tags and the ways to present.
const WORDS: &[&str] = &[
    "number", "boolean", "string", "duration", "moment", "action", "map", "enum", "exit",
    "column", "row", "box", "stack", "scroll", "spacer", "text", "image", "symbol", "video", "button", "input",
    "toggle", "slider", "select", "option", "progress", "push", "sheet", "cover", "fade", "none", "move",
];

/// The words the reader reads as a value written out, wherever a value
/// is: never a name a place takes, so B does not pair them. (`none` is also
/// a way to present, where no declared name is taken to pair it with.)
const LITERALS: &[&str] = &["none"];

/// The names of the program that are also the first word of a test step
/// (`scroll` is a view's tag and the step `scroll "<id>" by <x> <y>`): where
/// a place writes the name first on a step's line, the reader takes the
/// step, so B does not pair them there.
const STEP_WORDS: &[&str] = &["scroll", "select"];

/// Whether `place` writes its name as the first word of a test step.
fn starts_a_step(place: &Place) -> bool {
    place.at == "<TEST>" && place.text.contains("\n  {} ")
}

/// One place a name is written: where in the program, with `{}` for the
/// word; the ids by which it refuses a word as no name it takes; and the
/// names written in the same call, which are given already.
struct Place {
    what: &'static str,
    at: &'static str,
    text: &'static str,
    refuses: &'static [&'static str],
    given: &'static [&'static str],
}

const UNKNOWN: &[&str] = &["name.unknown", "name.wrong_role"];
/// What the step that answers a send refuses: a name no send has, and a
/// word that begins a step of its own, which no send is named
/// (`name.reserved`), so `size answers …` is the `size` step, refused as
/// one.
const ANSWERS_A_SEND: &[&str] = &["name.unknown", "name.wrong_role", "test.size", "test.prefer", "test.text_size"];
const READ: &[&str] = &["name.unknown", "name.wrong_role"];
/// A source written as a line is asked by a resource, never run (`source.sent`).
/// A change of the router written as a line gives a router and stores it
/// nowhere (`router.line`).
const RUNS: &[&str] = &["name.unknown", "name.wrong_role", "flow.outside_root", "send.no_mutation", "source.sent", "router.line"];
const RUNS_PROPS: &[&str] = &["name.unknown", "name.wrong_role", "flow.outside_root", "send.no_mutation", "source.sent", "type.mismatch", "router.line"];
/// `enum` written alone lists none of the values it holds
/// (`enum.member_unquoted`).
const TYPE: &[&str] = &["type.unknown", "action.held", "enum.member_unquoted"];

const fn place(what: &'static str, at: &'static str, text: &'static str, refuses: &'static [&'static str]) -> Place {
    Place { what, at, text, refuses, given: &[] }
}

const PLACES: &[Place] = &[
    place("a value read in a component", "<APP>", "  derive probe = {}\n", READ),
    place("a value read in an action", "<START>", "    count = {}\n", READ),
    place("a value read in a function's body", "<FBODY>", "{}", READ),
    place("a field read", "<APP>", "  derive probe = price_value.{}\n", &["shape.unknown_field"]),
    // `pending`, `failed` and `failure` called are the built-ins, whatever
    // value shares their spelling.
    place("a call for a value", "<APP>", "  derive probe = {}(4)\n", &["name.unknown", "name.wrong_role", "pending.argument"]),
    place("what `pending` asks of", "<APP>", "  derive probe = pending({})\n", &["name.unknown", "name.wrong_role", "pending.argument"]),
    place("a mutation sent into", "<START>", "    send {} = log_it()\n", UNKNOWN),
    place("a field of a shape written out", "<APP>", "  derive probe = Price(amount=1, {}=2)\n", &["shape.unknown_field"]),
    place("a name given to a function", "<APP>", "  derive probe = half_of({}=4)\n", &["call.arguments"]),
    place("a name given to a send with an answer type", "<START>", "    send bought = purchase({}=\"x\")\n", &["call.arguments"]),
    place("a name given to a send", "<START>", "    report({}=\"x\")\n", &["call.arguments"]),
    place("a state written", "<START>", "    {} = 1\n", &["name.unknown", "name.wrong_role", "action.not_state"]),
    place("a line of the root", "<START>", "    {}\n", RUNS),
    place("a line of a screen", "<CARD>", "  action probe\n    {}\n", RUNS_PROPS),
    place("a route a page line names", "<CASE>", "      if e.name == \"{}\"\n        Done\n", &["path.unknown"]),
    place("a row's component", "<ROW>", "{}", &["name.unknown", "name.wrong_role", "stack.row", "view.unknown_tag"]),
    place("what a row hands an action prop", "<HAND>", "{}", RUNS),
    place("what a tap runs", "<VIEW>", "      button id=\"probe\" press={} label=\"Probe\"\n", RUNS_PROPS),
    // A word written bare that names nothing is one of the words quoted,
    // or none of them; one that names something in reach is that, and a
    // value is not taken, since the plan fixes how a row presents.
    place("how a row presents", "<HOW>", "  presentation={}", &["value.unquoted", "enum.not_member", "type.mismatch", "row.fixed"]),
    place("a prop a row gives", "<GIVE>", ", {}=1", &["props.unknown", "view.use_attribute"]),
    place("the send a test answers", "<TEST>", "\ntest \"probe\"\n  event opened\n  {} answers amount=1 label=\"x\"\n", ANSWERS_A_SEND),
    Place {
        what: "a field a test answers",
        at: "<TEST>",
        text: "\ntest \"probe\"\n  event opened\n  purchase answers amount=1 {}=\"x\"\n",
        refuses: &["test.answer_fields"],
        given: &["amount"],
    },
    place("the route a test expects", "<TEST>", "\ntest \"probe\"\n  event opened\n  expect route {}\n", &["path.unknown", "name.wrong_role"]),
    place("what a test expects is owed", "<TEST>", "\ntest \"probe\"\n  event opened\n  expect owed {}\n", UNKNOWN),
    // A tag a view is not drawn with is refused by its name, and not
    // suggested.
    place("a tag", "<VIEW>", "      {}\n", &["view.unknown_tag"]),
    place("a prop's type", "<PROPS>", "    probe_prop: {}\n", TYPE),
    place("what a prop's option holds", "<PROPS>", "    probe_prop: option<{}>\n", TYPE),
    place("what a prop's list holds", "<PROPS>", "    probe_prop: {}[]\n", TYPE),
    place("what a prop's action takes", "<PROPS>", "    probe_prop: action({})\n", TYPE),
    place("a state's type", "<APP>", "  state probe: {} = 1\n", TYPE),
    place("what a state's option holds", "<APP>", "  state probe: option<{}> = none\n", TYPE),
    place("what a state's list holds", "<APP>", "  state probe: {}[] = []\n", TYPE),
    place("a parameter's type, of a send with an answer type", "<EPARAM>", ", probe: {}", TYPE),
    place("a send's parameter's type", "<TOP>", "send probe_send(x: {})  needs server\n", TYPE),
    place("a function's parameter's type", "<TOP>", "fn probe_fn(x: {}): number = 1\n", TYPE),
    place("what a source answers", "<TOP>", "source probe_src(x: number): {}  needs client\n", TYPE),
    place("a map's key, in a parameter", "<TOP>", "fn probe_fn(x: map({}, number)): number = 1\n", TYPE),
    place("a map's key, a resource's whole type", "<TOP>", "resource probe_r: map({}, number)  needs client\n", TYPE),
    place("a map's key, inside a resource's type", "<TOP>", "resource probe_r: map(enum<\"annual\", \"monthly\">, map({}, number))  needs client\n", TYPE),
    place("a list in a map's key", "<TOP>", "resource probe_r: map({}[], number)  needs client\n", TYPE),
    place("a map's value", "<TOP>", "fn probe_fn(x: map(enum<\"annual\", \"monthly\">, {})): number = 1\n", TYPE),
    place("a shape's field's type", "<FIELD>", "  probe_f: {}\n", TYPE),
    place("what an action receives", "<APP>", "  action probe(x: {})\n    exit\n", TYPE),
    place("a resource's type", "<TOP>", "resource probe_r: {}  needs client\n", TYPE),
    place("what a resource's list holds", "<TOP>", "resource probe_r: {}[]  needs client\n", TYPE),
];

/// Where the word goes, before it is written.
const SPOT: char = '\u{1}';

/// The kitchen with a place written: its file, its test file, and which
/// of the two the word is in.
struct Kitchen {
    main: String,
    tests: String,
    /// The file the word is in, as a refusal names it.
    file: &'static str,
}

impl Kitchen {
    /// Its two files.
    fn files(&self) -> Vec<(&str, &str)> {
        self.with(&[])
    }

    /// Its two files, then `more`.
    fn with<'a>(&'a self, more: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
        let mut files = vec![("main.pr", self.main.as_str()), ("main.test.pr", self.tests.as_str())];
        files.extend_from_slice(more);
        files
    }

    /// The kitchen with `line` put in at the top of `main.pr`, and where
    /// `at`, the word's place, is then.
    fn with_use(&self, line: &str, at: Pos) -> (Self, Pos) {
        let moved = if self.file == "main" { Pos::new(at.line + line.matches('\n').count() as u32, at.column) } else { at };
        (Self { main: format!("{line}{}", self.main), tests: self.tests.clone(), file: self.file }, moved)
    }

    /// The kitchen with `edit` put in the file the word is in.
    fn edited(&self, edit: &Edit) -> Self {
        let (mut main, mut tests) = (self.main.clone(), self.tests.clone());
        if self.file == "main" {
            main = support::with_edit(&main, edit);
        } else {
            tests = support::with_edit(&tests, edit);
        }
        Self { main, tests, file: self.file }
    }
}

/// Whether `missing` is the `use.missing` a word read at the kitchen's
/// place gives, bringing `brings` in from `path`: with the line as its edit
/// in the root's file, or, for a word in the test file, which takes no
/// `use`, with no edit and a fix that adds the line to `main.pr`.
fn lacking_with_line(text: &Kitchen, missing: Option<&Refusal>, brings: &str, path: &str) -> bool {
    missing.is_some_and(|refusal| {
        if text.file == "main" {
            refusal.write.is_some()
        } else {
            refusal.write.is_none() && refusal.fix.contains(&format!("`use {brings} from \"{path}\"`")) && refusal.fix.contains("`main.pr`")
        }
    })
}

impl fmt::Display for Kitchen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}\n// main.test.pr\n{}", self.main, self.tests)
    }
}

/// The program with `place` written, its word `word`, and `extra`
/// declared, and where the word starts, in the file it is in.
fn written(place: &Place, word: &str, extra: Option<(&[(&str, &str)], &str)>) -> (Kitchen, Pos) {
    let main = with_place(KITCHEN, place, extra);
    let tests = with_place(KITCHEN_TESTS, place, extra);
    let (file, text) = if main.contains(SPOT) { ("main", &main) } else { ("main.test", &tests) };
    let offset = text.find(SPOT).expect("the place is written");
    let before = &text[..offset];
    let line = before.matches('\n').count() as u32 + 1;
    let column = before.rsplit('\n').next().unwrap_or_default().chars().count() as u32 + 1;
    let kitchen = Kitchen { main: main.replacen(SPOT, word, 1), tests: tests.replacen(SPOT, word, 1), file };
    (kitchen, Pos::new(line, column))
}

/// `marked`, a file of the kitchen, with `place` written at its marker
/// and `extra` declared, the word left as [`SPOT`].
fn with_place(marked: &str, place: &Place, extra: Option<(&[(&str, &str)], &str)>) -> String {
    let mut text = marked.to_string();
    let mut from = 0;
    // Each marker, with what goes there.
    while let Some(open) = text[from..].find('<').map(|at| from + at) {
        // An `enum<…>` or an `option<…>` written in place.
        if text[..open].ends_with("enum") || text[..open].ends_with("option") {
            from = open + 1;
            continue;
        }
        assert!(is_marker(&text[open..]), "only markers, `enum<…>` and `option<…>` hold `<`");
        let close = open + text[open..].find('>').expect("a marker closes");
        let marker = &text[open..=close];
        let (name, default) = match marker.find('|') {
            Some(bar) => (format!("{}>", &marker[..bar]), &marker[bar + 1..marker.len() - 1]),
            None => (marker.to_string(), ""),
        };
        let mut fill = String::new();
        if place.at == name {
            fill.push_str(&place.text.replace("{}", &SPOT.to_string()));
        } else {
            fill.push_str(default);
        }
        if let Some((parts, extra_name)) = extra {
            for (at, part) in parts {
                if *at == name {
                    fill.push_str(&part.replace('@', extra_name));
                }
            }
        }
        text.replace_range(open..=close, &fill);
        from = open + fill.len();
    }
    text
}

/// Whether `text` starts with a marker: `<`, capitals, and `>` or `|`.
fn is_marker(text: &str) -> bool {
    let name: String = text.chars().skip(1).take_while(|c| c.is_ascii_uppercase()).collect();
    !name.is_empty() && matches!(text.chars().nth(name.len() + 1), Some('>' | '|'))
}

/// Whether `id` says the place does not take the word.
fn refuses(place: &Place, id: &str) -> bool {
    place.refuses.contains(&id) || id.starts_with("syntax.") || id.starts_with("foreign.")
}

/// The refusals of `text` at `at`, in the file the word is in.
fn at_word(text: &Kitchen, at: Pos, compiles: &mut usize) -> Option<Vec<Refusal>> {
    *compiles += 1;
    match compile(&text.files()) {
        Ok(_) => None,
        Err(refused) => Some(refused.refusals.into_iter().filter(|refusal| refusal.file == text.file && refusal.at.start == at).collect()),
    }
}

/// The refusals of a line that sets what a test starts with (`size`,
/// `prefer`, `text-size`): each is at what is written after its word, not
/// at the word, which the line takes as its own.
const SETTING_STEPS: &[&str] = &["test.size", "test.prefer", "test.text_size"];

/// Whether the place takes `word`: written there, nothing at it says it
/// does not, no `action.held` is at the whole type it is written in
/// (`option<action>`), and its line is not read as a line that sets what a
/// test starts with, which the place refuses ([`SETTING_STEPS`]).
fn takes(place: &Place, word: &str, compiles: &mut usize) -> bool {
    let (text, at) = written(place, word, None);
    *compiles += 1;
    match compile(&text.files()) {
        Ok(_) => true,
        Err(refused) => !refused.refusals.iter().filter(|refusal| refusal.file == text.file && (refuses(place, refusal.id) || refusal.id == "use.missing")).any(|refusal| {
            refusal.at.start == at
                || (refusal.id == "action.held" && refusal.at.start <= at && at < refusal.at.end)
                || (refusal.at.start.line == at.line && SETTING_STEPS.contains(&refusal.id))
        }),
    }
}

#[test]
fn the_kitchen_compiles() {
    let files = support::kitchen_files();
    let handed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    if let Err(refused) = compile(&handed) {
        panic!("{files:#?}\n{refused:#?}");
    }
}

/// A and B, for every place and every name.
#[test]
fn each_place_suggests_from_exactly_what_it_takes() {
    let names: Vec<&str> = DECLARED.iter().map(|(name, _)| *name).chain(WORDS.iter().copied()).collect();
    let mut compiles = 0usize;
    let mut failures: Vec<String> = Vec::new();
    let (mut pairs, mut skipped_given, mut skipped_no_second, mut skipped_literal) = (0usize, 0usize, 0usize, 0usize);
    for place in PLACES {
        // A: nothing suggested that the place refuses.
        for name in &names {
            if place.given.contains(name) {
                skipped_given += 1;
                continue;
            }
            let word = format!("{name}q");
            let (text, at) = written(place, &word, None);
            let Some(refusals) = at_word(&text, at, &mut compiles) else { continue };
            let Some(edit) = refusals.iter().find_map(|refusal| refusal.write.as_ref()) else { continue };
            // A name given already in the same call is given twice.
            if place.given.contains(&edit.text.as_str()) {
                skipped_given += 1;
                continue;
            }
            let edited = text.edited(edit);
            compiles += 1;
            if let Err(again) = compile(&edited.files()) {
                let left: Vec<&str> = again
                    .refusals
                    .iter()
                    .filter(|other| other.file == text.file && other.at.start == at && refuses(place, other.id))
                    .map(|other| other.id)
                    .collect();
                if !left.is_empty() {
                    failures.push(format!("A {}: `{word}` edited to `{}` is refused there: {left:?}\n{edited}", place.what, edit.text));
                }
            }
        }
        // B: nothing taken that the place leaves out.
        let taken: Vec<&str> = names.iter().copied().filter(|name| takes(place, name, &mut compiles)).collect();
        // The kind of the second name: the first kind taken here whose
        // further name is taken here too.
        let second_kind = DECLARED.iter().filter(|(name, _)| taken.contains(name)).map(|(_, extra)| *extra).find(|extra| {
            let (text, at) = written(place, "zz_second", Some((*extra, "zz_second")));
            at_word(&text, at, &mut compiles).is_none_or(|refusals| !refusals.iter().any(|refusal| refuses(place, refusal.id)))
        });
        for name in &taken {
            if LITERALS.contains(name) || (STEP_WORDS.contains(name) && starts_a_step(place)) {
                skipped_literal += 1;
                continue;
            }
            if place.given.contains(name) {
                skipped_given += 1;
                continue;
            }
            let Some(extra) = second_kind else {
                skipped_no_second += 1;
                continue;
            };
            pairs += 1;
            let (word, second) = (format!("{name}x"), format!("{name}y"));
            let (text, at) = written(place, &word, Some((extra, &second)));
            match at_word(&text, at, &mut compiles) {
                Some(refusals) if refusals.iter().any(|refusal| refuses(place, refusal.id)) => {
                    if let Some(refusal) = refusals.iter().find(|refusal| refusal.write.is_some()) {
                        let meant = refusal.write.as_ref().map_or("", |edit| edit.text.as_str());
                        failures.push(format!("B {}: `{name}` is taken, and `{word}` beside `{second}` is edited to `{meant}`\n{text}", place.what));
                    }
                }
                _ => failures.push(format!("B {}: `{word}` beside `{second}` is not refused there\n{text}", place.what)),
            }
        }
    }
    // Past the test's capture, so the run shows how much it covered.
    let _ = writeln!(
        std::io::stderr(),
        "places: {}, names: {}, compiles: {compiles}, pairs: {pairs}, skipped as given: {skipped_given}, skipped with no second name: {skipped_no_second}, skipped as a value written out: {skipped_literal}",
        PLACES.len(),
        names.len()
    );
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n---\n"));
}

/// A second file of the program, declaring at its top one name of every
/// kind a file declares there, none of which the kitchen declares.
const OTHER: &str = "\
shape Spot
  y: number
resource level_count: number  needs client
send ping(): Spot  needs client
send notify()  needs server
fn third_of(x: number): number = x / 3
derive start_count = 1
component Panel
";

/// Each name of [`OTHER`], which a `use` of it brings in, and a second
/// declaration of the same name, which the same read may mean, for a third
/// file.
const ELSEWHERE: &[(&str, &str)] = &[
    ("Spot", "shape Spot\n  z: number\n"),
    ("level_count", "resource level_count: number  needs client\n"),
    ("ping", "shape Mark\n  m: number\nsend ping(): Mark  needs server\n"),
    ("notify", "send notify()  needs server\n"),
    ("third_of", "fn third_of(x: number): number = x\n"),
    ("start_count", "derive start_count = 2\n"),
    ("Panel", "component Panel\n"),
];

/// The refusals of `files` at `at` in `file`, or `None` when they
/// compile: the same whatever order the files are handed in
/// ([`support::in_every_order`]), each order a compile.
fn at_in(files: &[(&str, &str)], file: &str, at: Pos, compiles: &mut usize) -> Option<Vec<Refusal>> {
    *compiles += support::orders(files).len();
    match support::in_every_order(files, compile) {
        Ok(_) => None,
        Err(refused) => Some(refused.refusals.into_iter().filter(|refusal| refusal.file == file && refusal.at.start == at).collect()),
    }
}

/// `use.missing` against the place list: for every place and every name
/// another file declares at its top, written there without its `use`:
///
/// - **C, an edit is right alone.** Where the compiler gives `use.missing`
///   with an edit, the edit puts in one line, a `use` of that one name,
///   and once it is in place nothing at the word says the place does not
///   take the name, and no `use.missing` is there.
/// - **D, nothing brought in that the place leaves out.** Where the
///   program with the `use` written is refused at the word as no name the
///   place takes, there is no `use.missing` at the word.
/// - **E, nothing taken left as unknown.** Where the program with the
///   `use` written has no refusal at the word, the compiler gives
///   `use.missing` there, with an edit; in the test file, with no edit and
///   a fix that adds the line to `main.pr` ([`lacking_with_line`]).
/// - **F, two candidates give no edit.** Where there is one candidate, a
///   third file declaring a second thing the read may mean leaves
///   `use.missing` with no edit, naming both, the same in either order.
#[test]
fn each_place_brings_in_exactly_what_it_takes() {
    let mut compiles = 0usize;
    let mut failures: Vec<String> = Vec::new();
    let (mut edits, mut left_out, mut taken, mut neither) = (0usize, 0usize, 0usize, 0usize);
    let mut neither_ids: Vec<&str> = Vec::new();
    for place in PLACES {
        for &(name, second) in ELSEWHERE {
            let (text, at) = written(place, name, None);
            let (with_use, used_at) = text.with_use(&format!("use {name} from \"other\"\n"), at);
            let Some(refusals) = at_in(&text.with(&[("other.pr", OTHER)]), text.file, at, &mut compiles) else {
                failures.push(format!("{} `{name}`: compiles with no `use`\n{text}", place.what));
                continue;
            };
            let missing = refusals.iter().find(|refusal| refusal.id == "use.missing");
            let used = at_in(&with_use.with(&[("other.pr", OTHER)]), text.file, used_at, &mut compiles);
            let used_refusals = used.clone().unwrap_or_default();
            let refused_as_not_taken = used_refusals.iter().any(|refusal| refuses(place, refusal.id));
            // C: the edit, which puts in the line written by hand above.
            if let Some(edit) = missing.and_then(|refusal| refusal.write.as_ref()) {
                edits += 1;
                let line = format!("use {name} from \"other\"\n");
                if edit.text != line || edit.at.start != Pos::new(1, 1) || edit.at.end != edit.at.start {
                    failures.push(format!("C {} `{name}`: the edit is {edit:?}, not `{line}` at the top", place.what));
                } else if refused_as_not_taken || used_refusals.iter().any(|refusal| refusal.id == "use.missing") {
                    failures.push(format!("C {} `{name}`: once brought in, refused there: {used_refusals:#?}\n{with_use}", place.what));
                }
            }
            if refused_as_not_taken {
                // D: the place does not take the name.
                left_out += 1;
                if missing.is_some() {
                    failures.push(format!("D {} `{name}`: not taken there, and refused as lacking: {missing:#?}\n{text}", place.what));
                }
            } else if used_refusals.is_empty() {
                // E: the place takes the name.
                taken += 1;
                if !lacking_with_line(&text, missing, name, "other") {
                    failures.push(format!("E {} `{name}`: taken there, and not refused as lacking with its line: {refusals:#?}\n{text}", place.what));
                }
            } else {
                neither += 1;
                neither_ids.extend(used_refusals.iter().map(|refusal| refusal.id));
            }
            // F: a second candidate in a third file.
            if missing.is_some_and(|refusal| refusal.write.is_some()) {
                let orders = [
                    text.with(&[("other.pr", OTHER), ("more.pr", second)]),
                    vec![("more.pr", second), ("other.pr", OTHER), ("main.test.pr", text.tests.as_str()), ("main.pr", text.main.as_str())],
                ];
                let answers: Vec<Option<Refusal>> = orders
                    .iter()
                    .map(|files| at_in(files, text.file, at, &mut compiles).unwrap_or_default().into_iter().find(|refusal| refusal.id == "use.missing"))
                    .collect();
                match &answers[0] {
                    Some(refusal) if refusal.write.is_none() && Some(refusal) == answers[1].as_ref() => {
                        let named: Vec<&str> = refusal.also.iter().map(|place| place.file.as_str()).collect();
                        if named != ["more", "other"] {
                            failures.push(format!("F {} `{name}`: names {named:?}: {refusal:#?}", place.what));
                        }
                    }
                    _ => failures.push(format!("F {} `{name}`: with a second candidate: {answers:#?}\n{text}", place.what)),
                }
            }
        }
    }
    neither_ids.sort_unstable();
    neither_ids.dedup();
    let _ = writeln!(
        std::io::stderr(),
        "places: {}, names: {}, compiles: {compiles}, edits checked: {edits}, not taken: {left_out}, taken: {taken}, skipped as neither (refused there with the `use` for another reason: {neither_ids:?}): {neither}",
        PLACES.len(),
        ELSEWHERE.len()
    );
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n---\n"));
}

/// Each name a library the compiler ships declares at its top, which a
/// `use` of it brings in: the library's path, and the name. A name the
/// kitchen declares is left out, as the kitchen has it; how many were is
/// counted.
fn shipped_names() -> (Vec<(&'static str, String)>, usize) {
    use primer_compile::syntax::Declaration;
    let mut names = Vec::new();
    let mut skipped = 0usize;
    for &(path, text) in primer_compile::library::LIBRARIES {
        for declaration in &primer_compile::read(text).file.declarations {
            let name = match declaration {
                Declaration::Component(declared) => &declared.name,
                Declaration::Shape(declared) => &declared.name,
                Declaration::Enum(declared) => &declared.name,
                Declaration::TypeAlias(declared) => &declared.name,
                Declaration::Resource(declared) => &declared.name,
                Declaration::Send(declared) => &declared.name,
                Declaration::Function(declared) => &declared.name,
                Declaration::Derive(declared) => &declared.name,
                Declaration::Operation(_) | Declaration::Style(_) | Declaration::Theme(_) | Declaration::Font(_) | Declaration::Keyframes(_) | Declaration::Haptic(_) | Declaration::Event(_) | Declaration::Tag(_) => continue,
            };
            if kitchen_declares(&name.text) {
                skipped += 1;
            } else {
                names.push((path, name.text.clone()));
            }
        }
    }
    (names, skipped)
}

/// Whether the kitchen declares `name` anywhere: a line of it that starts
/// with a word that declares, then the name.
fn kitchen_declares(name: &str) -> bool {
    const DECLARING: &[&str] = &["shape", "derive", "resource", "fn", "send", "mutation", "component", "state", "action"];
    KITCHEN.lines().any(|line| {
        let mut words = line.trim_start().split(|c: char| !(c.is_alphanumeric() || c == '_'));
        let first = words.next().unwrap_or_default();
        let mut next = words.next();
        // A send's place comes before its name.
        if first == "send" && matches!(next, Some("client" | "server")) {
            next = words.next();
        }
        DECLARING.contains(&first) && next == Some(name)
    })
}

/// `use.missing` for the libraries the compiler ships, which no `use` of
/// the kitchen reaches: for every place and every name a library declares
/// at its top, written there in the kitchen, a program of one file:
///
/// - **C, the edit is the line, and removes the refusal.** Where the
///   compiler gives `use.missing` with an edit, the edit is the `use` of
///   that one name from that library at the top, and once it is in place
///   nothing at the word says the place does not take the name, and no
///   `use.missing` is there.
/// - **D, nothing brought in that the place leaves out.** Where the
///   program with the `use` is refused at the word as no name the place
///   takes, there is no `use.missing` at the word.
/// - **E, everything taken is brought in.** Anywhere else the compiler
///   gives `use.missing` at the word, with its edit (in the test file, a
///   fix that adds the line to `main.pr`), unless nothing is
///   refused at the word with the `use` or without it, where the word is
///   not read as a name (a test's `event` step); and every name is taken
///   at one place at least.
#[test]
fn each_shipped_name_is_brought_in_where_taken() {
    let (names, skipped) = shipped_names();
    let mut compiles = 0usize;
    let mut failures: Vec<String> = Vec::new();
    let (mut edits, mut left_out, mut taken, mut unread) = (0usize, 0usize, 0usize, 0usize);
    let mut taken_at: std::collections::HashMap<&str, usize> = names.iter().map(|(_, name)| (name.as_str(), 0)).collect();
    for place in PLACES {
        for (path, name) in &names {
            let (text, at) = written(place, name, None);
            let line = format!("use {name} from \"{path}\"\n");
            let (with_use, used_at) = text.with_use(&line, at);
            let Some(refusals) = at_in(&text.files(), text.file, at, &mut compiles) else {
                failures.push(format!("{} `{name}`: compiles with no `use`\n{text}", place.what));
                continue;
            };
            let missing = refusals.iter().find(|refusal| refusal.id == "use.missing");
            let used = at_in(&with_use.files(), text.file, used_at, &mut compiles).unwrap_or_default();
            // A source handed more than it takes is told to be asked from a
            // resource of the root: the place does not take it.
            let handed_more = |refusal: &Refusal| refusal.written == Some(primer_compile::refusals::Written::SourceHandedMore);
            let not_taken = used.iter().any(|refusal| refuses(place, refusal.id) || handed_more(refusal));
            if let Some(edit) = missing.and_then(|refusal| refusal.write.as_ref()) {
                edits += 1;
                if edit.text != line || edit.at.start != Pos::new(1, 1) || edit.at.end != edit.at.start {
                    failures.push(format!("C {} `{name}`: the edit is {edit:?}, not `{line}` at the top", place.what));
                } else if not_taken || used.iter().any(|refusal| refusal.id == "use.missing") {
                    failures.push(format!("C {} `{name}`: once brought in, refused there: {used:#?}\n{with_use}", place.what));
                }
            }
            if not_taken {
                left_out += 1;
                if missing.is_some() {
                    failures.push(format!("D {} `{name}`: not taken there, and refused as lacking: {missing:#?}\n{text}", place.what));
                }
            } else if refusals.is_empty() && used.is_empty() {
                unread += 1;
            } else {
                taken += 1;
                *taken_at.entry(name.as_str()).or_default() += 1;
                // `pending`, `failed` and `failure` read alone are the
                // built-ins called without their mutation, which the
                // refusal says, though a library has a value so named.
                // `video` in a tag's place is the built-in `video` tag
                // (`video.source`), though `nuxie/media` exports `video(...)`.
                // `push` is also the built-in router function (`RouterCallArguments`,
                // `RouterLineBuilt`) and presentation mode (`AttributeUnquoted`),
                // though `nuxie/messages` exports `push(template, data?)`.
                let called_alone = refusals.iter().any(|refusal| refusal.written == Some(primer_compile::refusals::Written::PendingAlone));
                let builtin_tag = refusals.iter().any(|refusal| refusal.id == "video.source");
                let builtin_router_or_word = name == "push"
                    && refusals.iter().any(|refusal| {
                        matches!(
                            refusal.written,
                            Some(
                                primer_compile::refusals::Written::RouterCallArguments
                                    | primer_compile::refusals::Written::RouterLineBuilt
                                    | primer_compile::refusals::Written::AttributeUnquoted
                            )
                        )
                    });
                if !called_alone && !builtin_tag && !builtin_router_or_word && !lacking_with_line(&text, missing, name, path) {
                    failures.push(format!("E {} `{name}`: taken there, and not refused as lacking with its line: {refusals:#?}\n{text}", place.what));
                }
            }
        }
    }
    for (name, count) in &taken_at {
        if *count == 0 {
            failures.push(format!("E `{name}`: taken at no place"));
        }
    }
    let _ = writeln!(
        std::io::stderr(),
        "places: {}, shipped names: {} (left out as the kitchen's own: {skipped}), compiles: {compiles}, edits checked: {edits}, not taken: {left_out}, taken: {taken}, not read as a name: {unread}",
        PLACES.len(),
        names.len()
    );
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n---\n"));
}

/// Every kind of name, once each: the ways [`DECLARED`] declares another.
fn kinds_of_name() -> Vec<Extra> {
    let mut kinds: Vec<Extra> = Vec::new();
    for (_, extra) in DECLARED {
        if !kinds.iter().any(|kind| std::ptr::eq(*kind, *extra)) {
            kinds.push(extra);
        }
    }
    kinds
}

/// The ways the line that declares a name is made one the reader refuses:
/// a mark from another language at its end, and its indentation a space
/// deeper, which moves nothing of its words. The second only where the
/// declaration is a line of its own (not a parameter added to a line), as
/// the third field says ([`own_line`]).
const REFUSED: &[(&str, fn(&str) -> String, bool)] = &[("a foreign mark", |line| format!("{line} ==="), false), ("its indentation", |line| format!(" {line}"), true)];

/// Whether the name `extra` declares is on a line of its own: its part
/// ends a line, or the name is on a line after the part's first.
fn own_line(extra: Extra) -> bool {
    extra.first().is_some_and(|(_, part)| part.ends_with('\n') || part.split('\n').position(|line| line.contains('@')).is_some_and(|line| line > 0))
}

/// `extra` with the line that declares its name made one the reader
/// refuses by `form`: the first line that holds `@`, in its first part.
fn refused_line(extra: Extra, form: fn(&str) -> String) -> Vec<(&'static str, String)> {
    extra
        .iter()
        .enumerate()
        .map(|(index, (at, part))| {
            if index > 0 {
                return (*at, part.to_string());
            }
            let mut lines: Vec<String> = part.split('\n').map(str::to_string).collect();
            if let Some(line) = lines.iter_mut().find(|line| line.contains('@')) {
                *line = form(line);
            }
            (*at, lines.join("\n"))
        })
        .collect()
}

/// The refusals of `files` other than the reader's, each its file, id and
/// place: what the checker refused.
fn checker_refusals(files: &[(&str, &str)], compiles: &mut usize) -> Vec<(String, &'static str, primer_compile::syntax::Span)> {
    *compiles += 1;
    let Err(refused) = compile(files) else { return Vec::new() };
    let read: Vec<(String, &'static str, primer_compile::syntax::Span)> = files
        .iter()
        .flat_map(|(path, text)| {
            let file = path.strip_suffix(".pr").unwrap_or(path).to_string();
            primer_compile::read(text).refusals.into_iter().map(move |refused| (file.clone(), refused.id, refused.at))
        })
        .collect();
    refused.refusals.iter().map(|refusal| (refusal.file.clone(), refusal.id, refusal.at)).filter(|refusal| !read.contains(refusal)).collect()
}

/// What a declaration the reader refused leaves behind, against the place
/// list: for every place and every kind of name, a name of that kind whose
/// declaring line is refused, `zz_broken`, written at the place. The line
/// is refused in each way of [`REFUSED`].
///
/// - **G, a broken name is not refused again.** The checker refuses
///   nothing the same program with the line read gives no refusal for:
///   neither the read at the place nor anything else.
/// - **H, a broken name is never suggested or listed.** With `zz_brokenq`
///   written at the place, no edit puts in `zz_broken`, and no message
///   names it.
/// - **I, a broken name is never declared twice.** A second declaration of
///   it, read, beside the refused one, gives no kind of refusal more often
///   than the read one alone does. It may give fewer, where the refused
///   line leaves what holds it incomplete. The refused lines move what
///   follows them down, so places are not compared.
/// - **J, a broken name is never a candidate of `use.missing`.** A
///   declaration at the top of another file, refused, read at the place
///   with no `use`: nothing is refused at the word that is not refused
///   there with no other file at all, and nothing as `use.missing`.
#[test]
fn a_refused_declaration_is_broken_at_every_place() {
    let mut compiles = 0usize;
    let mut failures: Vec<String> = Vec::new();
    let (mut twice, mut elsewhere) = (0usize, 0usize);
    let kinds = kinds_of_name();
    for (how, form, alone) in REFUSED {
        for place in PLACES {
            for extra in &kinds {
                if *alone && !own_line(extra) {
                    continue;
                }
                let refused = refused_line(extra, *form);
                let refused: Vec<(&str, &str)> = refused.iter().map(|(at, part)| (*at, part.as_str())).collect();
                let (read, _) = written(place, "zz_broken", Some((extra, "zz_broken")));
                let (broken, _) = written(place, "zz_broken", Some((&refused, "zz_broken")));
                assert!(!primer_compile::read(&broken.main).refusals.is_empty(), "the line is refused:\n{broken}");
                let alone = checker_refusals(&read.files(), &mut compiles);
                // G.
                let added: Vec<_> = checker_refusals(&broken.files(), &mut compiles).into_iter().filter(|refusal| !alone.contains(refusal)).collect();
                if !added.is_empty() {
                    failures.push(format!("G {how}, {}: {added:?}\n{broken}", place.what));
                }
                // H.
                let (misspelled, _) = written(place, "zz_brokenq", Some((&refused, "zz_broken")));
                compiles += 1;
                if let Err(again) = compile(&misspelled.files()) {
                    for refusal in &again.refusals {
                        let edited = refusal.write.as_ref().is_some_and(|edit| edit.text == "zz_broken");
                        if edited || refusal.message.contains("`zz_broken`") {
                            failures.push(format!("H {how}, {}: {refusal:#?}\n{misspelled}", place.what));
                        }
                    }
                }
                // I, for a declaration on a line of its own.
                if extra.first().is_some_and(|(_, part)| part.ends_with('\n')) {
                    twice += 1;
                    // The declaring part twice, and the rest of the name's parts,
                    // which read it, once.
                    let both: Vec<(&str, &str)> = extra.iter().take(1).chain(refused.iter().take(1)).chain(extra.iter().skip(1)).copied().collect();
                    let (doubled, _) = written(place, "zz_broken", Some((&both, "zz_broken")));
                    let kinds = |refusals: &[(String, &'static str, primer_compile::syntax::Span)]| {
                        let mut ids: Vec<&'static str> = refusals.iter().map(|(_, id, _)| *id).collect();
                        ids.sort_unstable();
                        ids
                    };
                    let given = checker_refusals(&doubled.files(), &mut compiles);
                    let mut left = kinds(&alone);
                    let more = kinds(&given).into_iter().any(|id| match left.iter().position(|kept| *kept == id) {
                        Some(at) => {
                            left.remove(at);
                            false
                        }
                        None => true,
                    });
                    if more {
                        failures.push(format!("I {how}, {}: {given:?}, and alone {alone:?}\n{doubled}", place.what));
                    }
                }
                // J, for a declaration at the top of a file.
                if let [(marker @ ("<TOP>" | "<END>"), part)] = refused.as_slice() {
                    elsewhere += 1;
                    let other = part.replace('@', "zz_broken");
                    let (text, at) = written(place, "zz_broken", None);
                    compiles += 2;
                    let at_word = |files: &[(&str, &str)]| -> Vec<Refusal> {
                        compile(files).err().map(|refused| refused.refusals.into_iter().filter(|refusal| refusal.file == text.file && refusal.at.start == at).collect()).unwrap_or_default()
                    };
                    let bare: Vec<&str> = at_word(&text.files()).iter().map(|refusal| refusal.id).collect();
                    let added: Vec<Refusal> = at_word(&text.with(&[("other.pr", &other)]))
                        .into_iter()
                        .filter(|refusal| refusal.id == "use.missing" || !bare.contains(&refusal.id))
                        .collect();
                    if !added.is_empty() {
                        failures.push(format!("J {how}, {} {marker}: {added:#?}\n{text}\n{other}", place.what));
                    }
                }
            }
        }
    }
    // Past the test's capture, so the run shows how much it covered.
    let _ = writeln!(
        std::io::stderr(),
        "ways refused: {}, places: {}, kinds of name: {}, compiles: {compiles}, declared twice: {twice}, declared in another file: {elsewhere}",
        REFUSED.len(),
        PLACES.len(),
        kinds.len()
    );
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n---\n"));
}

/// The inventory of `remedies.rs` over every place here, with every name
/// and every name with one character added: no refusal of a kind raised
/// at many places ([`refusals::AT_EACH_PLACE`]) gives the kind's general
/// remedy with no edit.
#[test]
fn each_place_gives_a_remedy_of_its_own() {
    let names: Vec<&str> = DECLARED.iter().map(|(name, _)| *name).chain(WORDS.iter().copied()).collect();
    let mut failures: Vec<String> = Vec::new();
    let mut compiles = 0usize;
    for place in PLACES {
        for name in &names {
            for word in [name.to_string(), format!("{name}q")] {
                let (text, _) = written(place, &word, None);
                compiles += 1;
                let Err(refused) = compile(&text.files()) else { continue };
                for refusal in &refused.refusals {
                    let at_each = refusals::kind_of(refusal.id).is_some_and(|kind| refusals::AT_EACH_PLACE.contains(&kind));
                    if at_each && refusal.general() && refusal.write.is_none() {
                        failures.push(format!("{} with `{word}`: {refusal:#?}", place.what));
                    }
                }
            }
        }
    }
    let _ = writeln!(std::io::stderr(), "compiles: {compiles}");
    assert!(failures.is_empty(), "{} refusals give the general remedy alone:\n{}", failures.len(), failures.join("\n"));
}
