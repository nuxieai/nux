//! Helpers shared across the split `tests/check_refusals_*.rs` suites.
#![allow(dead_code, unused_imports, clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_compile::checked::{FaceDecl, ImageFit, Picture, ViewNode};
use primer_compile::refusals::{self, Refusal};
use primer_compile::syntax::{Pos, Span};
use primer_compile::{Asset, AssetKind, Drawing, Header, check, check_in, emit};

use super::{assert_places, checked, in_every_order, placeholders, run_edit, show};
pub fn place(source: &str, needle: &str, nth: usize) -> (u32, u32) {
    let (offset, _) = source.match_indices(needle).nth(nth).unwrap_or_else(|| panic!("{needle:?} is not in the program"));
    let before = &source[..offset];
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    (u32::try_from(line).unwrap(), u32::try_from(column).unwrap())
}

/// The refusals of `files`, the same each time they are checked.
pub fn refusals_of(files: &[(&str, &str)]) -> Vec<Refusal> {
    super::refused(files, "main")
}

/// `files` is refused with `id`, only, and once at the `nth` `needle` of
/// `file`.
pub fn refused_at(files: &[(&str, &str)], id: &str, file: &str, needle: &str, nth: usize) {
    let refusals = refusals_of(files);
    let source = files.iter().find(|(path, _)| path.trim_end_matches(".pr") == file).map(|(_, text)| *text).expect("file");
    let (line, column) = place(source, needle, nth);
    assert!(
        refusals.iter().all(|refusal| refusal.id == id),
        "expected only {id}, found {refusals:#?}"
    );
    assert!(
        refusals.iter().any(|refusal| refusal.file == file && refusal.at.start.line == line && refusal.at.start.column == column),
        "expected {id} at {file}:{line}:{column}, found {refusals:#?}"
    );
    let kind = refusals::kind_of(id).expect("a kind in the table");
    // A kind raised at many places gives each its own remedy or an edit.
    let at_each = refusals::AT_EACH_PLACE.contains(&kind);
    assert!(refusals.iter().all(|refusal| !refusal.fix.is_empty() && !(at_each && refusal.general() && refusal.write.is_none())), "{refusals:#?}");
}

/// One file, `main`.
pub fn refused(source: &str, id: &str, needle: &str) {
    refused_at(&[("main.pr", source)], id, "main", needle, 0);
}

pub fn refused_nth(source: &str, id: &str, needle: &str, nth: usize) {
    refused_at(&[("main.pr", source)], id, "main", needle, nth);
}

/// `files` checks clean, the same each time, with nothing anywhere that
/// stands for what was refused.
pub fn clean(files: &[(&str, &str)]) {
    super::clean(files, "main");
}

/// A program and its tests: `main.pr`, and the test file beside it,
/// `main.test.pr`.
pub struct Tested {
    pub main: String,
    pub tests: String,
}

impl Tested {
    pub fn new(main: impl Into<String>, tests: impl Into<String>) -> Self {
        Self { main: main.into(), tests: tests.into() }
    }

    /// The two files, as the checker is handed them.
    pub fn files(&self) -> [(&str, &str); 2] {
        [("main.pr", self.main.as_str()), ("main.test.pr", self.tests.as_str())]
    }
}

/// `program` is refused with `id`, only, and once at the first `needle`
/// of its test file.
pub fn refused_test(program: &Tested, id: &str, needle: &str) {
    refused_at(&program.files(), id, "main.test", needle, 0);
}

pub fn refused_test_nth(program: &Tested, id: &str, needle: &str, nth: usize) {
    refused_at(&program.files(), id, "main.test", needle, nth);
}

/// The programs below are each a change of this one, which checks clean.
pub const BASE: &str = "\
routes nav
  home \"/\"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
";

/// The base with two ways in, each an `on` line of its own; its tests are
/// [`TWO_WAYS_IN_TESTS`].
pub const TWO_WAYS_IN: &str = "\
routes nav
  home \"/\"

event client opened()
event client push_opened()

component App
  on opened
    once(open)
  on push_opened
    open
  action open
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
";

/// A test of each way in of [`TWO_WAYS_IN`].
pub const TWO_WAYS_IN_TESTS: &str = "\
test \"the first open shows home\"
  event opened
  expect route home

test \"the push shows home\"
  event push_opened
  expect route home
";

/// `BASE` with two numbers to compute with, and `derive d` written as
/// `value`.
pub fn with_derive(value: &str) -> String {
    BASE.replace("  action leave\n", &format!("  state a = 1\n  state b = 2\n  derive d = {value}\n  action leave\n"))
}

/// `source` with the text at `at` replaced by `text`.
pub fn applied(source: &str, at: &Span, text: &str) -> String {
    let offset = |pos: Pos| {
        let line_start: usize = source.split_inclusive('\n').take(pos.line as usize - 1).map(str::len).sum();
        let line = &source[line_start..];
        line_start + line.char_indices().nth(pos.column as usize - 1).map_or(line.len(), |(index, _)| index)
    };
    let (start, end) = (offset(at.start), offset(at.end));
    format!("{}{text}{}", &source[..start], &source[end..])
}

/// [`BASE`] with `view` as `Home`'s view, each line of it indented under
/// `view`.
pub fn with_view(view: &str) -> String {
    let lines: String = view.lines().map(|line| format!("    {line}\n")).collect();
    format!("{BASE}  state expanded = false\n  action expand\n    expanded = not expanded\n  view\n{lines}")
}

/// A Screen with a name typed into it: the programs of the field's tests
/// below are each this one with a view.
pub const FIELD_HOME: &str = "\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state name = \"\"
  state sent = false
  action rename(text: string)
    name = text
  action send
    sent = true
  view
";

/// [`FIELD_HOME`] with `view`, written beneath its `view`.
pub fn with_field(view: &str) -> String {
    let lines: String = view.lines().map(|line| format!("    {line}\n")).collect();
    format!("{FIELD_HOME}{lines}")
}

/// [`with_field`] is refused with `id`, only, at the `nth` `needle` of
/// `view` itself.
pub fn refused_field(view: &str, id: &str, needle: &str, nth: usize) {
    refused_nth(&with_field(view), id, needle, FIELD_HOME.matches(needle).count() + nth);
}

/// The one field every test below changes: its value, its edits and its
/// name.
pub const NAME: &str = "input id=\"name\" value=name change=rename label=\"Username\"";

/// [`FIELD_HOME`] with a field named `"name"`, `field` written, and a text
/// `"shown"` beside it; a test that types after `step`.
pub fn typed(field: &str, step: &str) -> Tested {
    Tested::new(with_field(&format!("column\n  {field}\n  text name id=\"shown\"")), format!("test \"the name is typed\"\n  event started\n  {step}\n"))
}

/// The folder the font tests are checked beside: a font's regular file,
/// its bold one, its italic one, the regular one as an OpenType file, and
/// a photograph.
pub const FONT_FOLDER: &[Asset<'static>] = &[
    Asset { path: "assets/brand-bold.ttf", kind: AssetKind::Font, bytes: 2048 },
    Asset { path: "assets/brand-italic.ttf", kind: AssetKind::Font, bytes: 2048 },
    Asset { path: "assets/brand.otf", kind: AssetKind::Font, bytes: 2048 },
    Asset { path: "assets/brand.ttf", kind: AssetKind::Font, bytes: 2048 },
    Asset { path: "assets/hero.jpg", kind: AssetKind::Picture { width: 1200, height: 800 }, bytes: 4096 },
];

/// A font of one file, which takes any weight.
pub const ONE_FACE: &str = "font \"Brand\" = \"assets/brand.ttf\"\n";

/// `tops`, the top lines of a file, then [`with_view`] of `view`.
pub fn with_tops(tops: &str, view: &str) -> String {
    format!("{tops}\n{}", with_view(view))
}

/// The refusals of [`with_tops`] of `tops` and `view`, checked beside
/// `assets`.
pub fn refusals_with(tops: &str, view: &str, assets: &[Asset<'_>]) -> Vec<Refusal> {
    check_in(&[("main.pr", &with_tops(tops, view))], assets, &[], "main").err().map(|refused| refused.refusals).unwrap_or_default()
}

/// The pins, which place only a child of a `stack`.
pub const PINS: &[&str] = &["top", "right", "bottom", "left"];

/// `property=value`, in a style a `column` takes with `class=`, or on the
/// `column` itself; a `column` in a `stack` for a pin.
pub fn looked(property: &str, value: &str, in_style: bool) -> String {
    let theme = "theme\n  ink = #111111\n\n";
    let stack = if PINS.contains(&property) { "    stack\n  " } else { "" };
    if in_style {
        format!("{theme}style S\n  {property}={value}\n\n{BASE}  view\n{stack}    column class=S\n")
    } else {
        format!("{theme}{BASE}  view\n{stack}    column {property}={value}\n")
    }
}

/// What a program gives `property` on its `column`, with no span: for a
/// `padding` or `margin`, what it gives each of its four sides, top first,
/// as it places each side on its own. Or what it is refused with.
pub fn look_outcome(property: &str, value: &str, in_style: bool) -> Result<String, Vec<(String, String)>> {
    use primer_compile::checked::{ExprKind, Shown, ViewNode};
    let source = looked(property, value, in_style);
    let checked = check(&[("main.pr", source.as_str())], "main")
        .map_err(|refused| refused.refusals.iter().map(|refusal| (refusal.id.to_string(), refusal.message.clone())).collect::<Vec<_>>())?;
    let home = checked.components.iter().find(|component| component.name.text == "Home").expect("Home");
    let Some(ViewNode::Element(outer)) = home.view.first() else { panic!("a column") };
    let column = match outer.children.first() {
        Some(ViewNode::Element(inner)) if PINS.contains(&property) => inner,
        _ => outer,
    };
    let said = |shown: &Shown| match shown {
        Shown::Fixed(expr) => match &expr.kind {
            ExprKind::Number(number) => format!("{number}"),
            other => format!("fixed {other:?}"),
        },
        Shown::Bound(_) => "bound".to_string(),
        Shown::Percent(percent) => format!("{percent}%"),
        Shown::Color(colors) => match &colors.dark {
            Some(dark) => format!("{} {dark}", colors.light),
            None => colors.light.clone(),
        },
        Shown::Keyword(word) => format!("word {word}"),
        Shown::Token(token) => format!("token {}", token.0),
        other => format!("{other:?}"),
    };
    let given = |name: &str| column.attributes.iter().find(|attribute| attribute.name.text == name).map(|attribute| said(&attribute.value));
    let longhands: Option<[String; 4]> = match property {
        "padding" | "margin" => Some(["top", "right", "bottom", "left"].map(|side| format!("{property}-{side}"))),
        "border-radius" if given(property).is_none() => Some(["top-left", "top-right", "bottom-right", "bottom-left"].map(|corner| format!("border-{corner}-radius"))),
        _ => None,
    };
    let Some(longhands) = longhands else {
        return Ok(given(property).expect("the property"));
    };
    assert!(given(property).is_none(), "`{property}` is placed as its longhands");
    Ok(longhands.map(|name| given(&name).expect("each longhand")).join(" "))
}

/// A root whose test reads the elements of two Screens by their `id`: text
/// written out, text that changes, written out with an `if` value, a
/// button with text inside, elements under one `if`, under nested `if`s,
/// on an `else` side, with an `if` inside, and with no text.
/// The programs below each add one step, `{step}`.
pub const ELEMENTS: &str = "\
routes nav
  home \"/\"
  other \"/other\"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(close=leave)
      if e.name == \"other\"
        Other

component Home
  props
    close: action
  state failed = false
  state waiting = false
  state note = \"x\"
  view
    column
      text \"Choose a plan\" id=\"title\"
      text note id=\"note\"
      text (failed ? \"Try again\" : \"Pick one\") id=\"label\"
      button id=\"close\" press=close
        text \"Close\"
      if failed
        text \"It failed\" id=\"error\"
      if waiting
        column
          if failed
            text \"Deep\" id=\"deep\"
      else
        text \"Ready\" id=\"ready\"
      button id=\"empty\" press=close label=\"Empty\"
      button id=\"partly\" press=close
        text \"Some\"
        if failed
          text \"more\"
      box id=\"mark\" height=4
      column id=\"card\"
        box height=4
        text \"Annual\"
      column id=\"framed\"
        if failed
          box height=4
        if waiting
          column
            box height=4
        text \"Annual\"

component Other
  view
    text \"Elsewhere\" id=\"far\"
";

pub fn with_element_step(step: &str) -> Tested {
    Tested::new(ELEMENTS, format!("test \"it shows\"\n  event started\n  {step}\n"))
}

/// A view that shows a row for each plan: the item and its index handed to
/// each row's props and to the action it runs.
pub const ROWS: &str = "\
routes nav
  home \"/\"

event client started()

shape Plan
  id: string
  title: string

component App
  on started
    open
  action open
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave, plans=[Plan(id=\"y\", title=\"Yearly\"), Plan(id=\"m\", title=\"Monthly\")])

component Home
  props
    close: action
    plans: Plan[]
  state chosen = 0
  action pick(n: number)
    chosen = n
  view
    column
      for plan, index in plans key=plan.id
        Row(title=plan.title, place=index, choose=pick(index))

component Row
  props
    title: string
    place: number
    choose: action
  view
    button press=choose
      text title
";

pub const FOR_LINES: &str = "      for plan, index in plans key=plan.id\n        Row(title=plan.title, place=index, choose=pick(index))\n";

/// `ROWS` with its `for` and the row beneath it written as `lines`.
pub fn rows(lines: &str) -> String {
    assert_eq!(ROWS.matches(FOR_LINES).count(), 1);
    ROWS.replace(FOR_LINES, lines)
}

/// A table program whose root holds `{members}` among its members and
/// `{lines}` at the end of an action, and whose row fills `label` with
/// `{label}`.
pub const ENTRY_READ: &str = r#"routes nav
  a "/a/:id"

event client started()

component App
  on started
    begin

  state seen = ""
{members}
  action begin
    nav = push(nav, path("a", "x"))
{lines}
  action close
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      Page(close=close, label={label})

component Page
  props
    close: action
    label: string

  view
    column
      text label id="label"
      button id="close" press=close
        text "Close"
"#;

pub fn entry_read(members: &str, lines: &str, label: &str) -> String {
    ENTRY_READ.replace("{members}", members).replace("{lines}", lines).replace("{label}", label)
}

/// The styles of the `::placeholder` tests above [`with_field`]'s program.
pub fn styled(styles: &str, view: &str) -> String {
    format!("{styles}\n{}", with_field(view))
}

/// `source` checks clean, and its plan is written and loads; for each
/// action of the root, the checker's home is `Client` exactly where the
/// plan marks it as presenting. Each action's name and whether it does.
pub fn agree(source: &str, header: &Header<'_>) -> Vec<(String, bool)> {
    let checked = check(&[("main.pr", source)], "main").unwrap_or_else(|refused| panic!("checks clean\n{source}\n{refused:#?}"));
    let plan = emit(&checked, header).unwrap_or_else(|refused| panic!("the plan is written and loads\n{source}\n{refused:#?}"));
    let root = &checked.components[checked.root.0];
    let tables = plan.tables();
    let mut said = Vec::new();
    for action in &root.actions {
        let name = action.name.text.as_str();
        let at = tables
            .actions
            .iter()
            .position(|row| tables.string(row.name) == Some(name))
            .unwrap_or_else(|| panic!("the plan has `{name}`\n{source}"));
        let presents = plan.presents(primer_plan::ActionId(u32::try_from(at).unwrap()));
        let client = action.home == primer_compile::checked::Home::Client;
        assert_eq!(client, presents, "the checker says `{name}` needs a client: {client}; the plan says it presents: {presents}\n{source}");
        said.push((name.to_string(), presents));
    }
    said
}

/// A root whose `show_offer` runs `body`, with `nuxie/person`'s `count`
/// and `track` in reach, two reads of the count of `offer_shown`, `shown`
/// and over a week `recent`, a state `offered` to write and a `log`
/// action that tracks `offer_shown`.
pub fn counted(body: &str) -> String {
    format!(
        "use app_opened from \"nux/app\"
use count, track from \"nuxie/person\"

component App
  resource shown = count(\"offer_shown\")
  resource recent = count(\"offer_shown\", within=7d)
  state offered = false
  on app_opened
    show_offer
  action log
    track(\"offer_shown\")
  action show_offer
{body}"
    )
}

/// A `send` and a `source` with no steps beneath them, each with a
/// parameter whose type the call states: `log` is called with no
/// properties, with a `Bought` and with a `Closed`, and `lookup` is read
/// with a `Key`. The programs below each change one line, `{line}`.
pub const STATED: &str = "\
routes nav
  home \"/\"

event client started()

shape Bought
  plan: string
shape Closed
  reason: string
shape Key
  id: string
shape Found
  title: string
send log(name: string, props?)  needs server
source lookup(key): Found  needs server

component App
  resource hit = lookup(key=Key(id=\"calm\"))
  on started
    open
  action open
    log(\"shown\")
    log(\"bought\", props=Bought(plan=\"annual\"))
    {line}
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
";

pub fn stated(line: &str) -> String {
    STATED.replace("{line}", line)
}

/// A root that reads `nuxie/person` and `nuxie/segments` as their lines
/// are written: `customer()` answering the shape its read states,
/// `access` and `in_segment` a boolean each, and `track` taking its
/// properties as one value of a shape. `{line}` is a line of `open`.
pub const PERSON: &str = "\
use customer, access, track from \"nuxie/person\"
use in_segment from \"nuxie/segments\"

event client started()

shape Customer
  plan: option<string>
shape Bought
  plan: string

component App
  resource who: Customer = customer()
  resource pro = access(\"pro\")
  resource beta = in_segment(\"beta\")
  state flag = false
  state label = \"a\"
  on started
    open
  action open
    if (who.plan == none or who.plan == some(\"free\")) and not pro
      flag = beta
    {line}
";

pub fn person(line: &str) -> String {
    PERSON.replace("{line}", line)
}

/// A root that reads `response` as `earlier`, its type written `ty` (none
/// for no type), beside a shape `Intake` with rules when `ruled`, and a
/// shape `Feedback` with none; `finish` submits `answers`, an `Intake`,
/// beneath its check when `submits`.
pub fn reading(ty: Option<&str>, ruled: bool, submits: bool) -> String {
    let rules = if ruled { "  required  format=\"email\"" } else { "" };
    let ty = ty.map_or_else(String::new, |ty| format!(": {ty}"));
    let finish = match (submits, ruled) {
        (false, _) => "    ready = false\n",
        (true, true) => "    if valid(answers)\n      submit(answers)\n",
        (true, false) => "    submit(answers)\n",
    };
    let checked = if ruled && !submits { "  derive done = valid(answers)\n" } else { "" };
    format!(
        "use app_opened from \"nux/app\"
use submit, response from \"nuxie/responses\"

shape Intake
  email: string{rules}

shape Feedback
  reason: string

component App
  state answers: Intake = Intake(email=\"maya@example.com\")
  state ready = true
  resource earlier{ty} = response()
{checked}
  on app_opened
    finish

  action finish
{finish}"
    )
}
