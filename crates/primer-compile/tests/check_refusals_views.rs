//! Refusal checks for the `views` family.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

mod support;

#[allow(unused_imports)]
use primer_compile::checked::{FaceDecl, ImageFit, Picture, ViewNode};
#[allow(unused_imports)]
use primer_compile::refusals::{self, Refusal};
#[allow(unused_imports)]
use primer_compile::syntax::{Pos, Span};
#[allow(unused_imports)]
use primer_compile::{Asset, AssetKind, Drawing, Header, check, check_in, emit};
#[allow(unused_imports)]
use support::refusals::*;
#[test]
fn a_view_checks_clean() {
    clean(&[("main.pr", &with_view("\
column
  text \"Hello\" id=\"title\" color=#1d1d1f width=\"50%\"
  text `${expanded ? \"open\" : \"shut\"}`
  button id=\"close\" press=close
    text \"Close\"
  button press=expand disabled=(not expanded) label=\"Expand\"
  if expanded
    text \"Open\"
  else
    box
      text \"Shut\""))]);
}

/// A tag takes `id`, `class`, `press`, `text`, `label`, `role`, the look's
/// properties, `disabled` on a control and `checked` on a radio: any other
/// attribute is refused where its name is written, and what it is given is
/// not read.
#[test]
fn an_attribute_a_tag_does_not_take() {
    for (view, needle) in [
        ("text \"a\" visible=expanded", "visible"),
        ("text \"a\" hidden=true", "hidden"),
        ("button press=expand busy=expanded\n  text \"Go\"", "busy"),
        ("box selected=expanded", "selected"),
        ("text \"a\" price=\"$1\"", "price"),
        ("text \"a\" lines=2", "lines"),
        ("text \"a\" visible=nothing", "visible"),
    ] {
        refused(&with_view(view), "view.unknown_attribute", needle);
    }
    // A name near one the tag takes is offered as an edit.
    let found = refusals_of(&[("main.pr", &with_view("text \"a\" colr=#1d1d1f"))]);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].id, "view.unknown_attribute");
    assert_eq!(found[0].write.as_ref().map(|edit| edit.text.as_str()), Some("color"), "{found:#?}");
    // A style property the look is not written with is refused by name,
    // on a tag as in a style.
    refused(&with_view("box box-sizing=\"border-box\""), "style.property", "box-sizing");
    // `label` on a `text` and a `button`, `disabled` on a control.
    clean(&[("main.pr", &with_view("column\n  text \"a\" label=\"A\"\n  button press=expand disabled=expanded label=\"Go\""))]);
    // `label` on any other tag too: with no role it changes nothing read.
    clean(&[("main.pr", &with_view("column label=\"Plans\"\n  box label=\"Plans\"\n  row label=\"A lake\""))]);
}

/// `progress` requires `value=` and `label=`, rejects `max <= 0`, and rejects
/// children or words after its tag.
#[test]
fn progress_tag_checks_value_max_label_and_children() {
    clean(&[("main.pr", &with_view("column\n  progress value=40 max=100 label=\"Loading\""))]);
    clean(&[("main.pr", &with_view("column\n  progress value=40 label=\"Loading\""))]);
    refused(&with_view("column\n  progress value=40"), "control.no_label", "progress");
    refused(&with_view("column\n  progress label=\"Loading\""), "control.value", "progress");
    refused(&with_view("column\n  progress value=40 max=0 label=\"Loading\""), "control.value", "0");
    refused(&with_view("column\n  progress value=40 label=\"Loading\"\n    text \"Inside\""), "control.children", "text");
}

/// `role=` says what a container is to a screen reader, and `"radio"` what
/// a `button` is: written out in quotes, or worked out as the view runs as
/// one of the roles. A role written bare, a word that is no role and a
/// value of another type are refused where they are written; a role on a
/// tag that does not take it, or that may be one that it does not, is
/// refused; a container with `role="button"` needs a press and a name, and
/// takes `disabled=`. `checked=` goes on a `button role="radio"` alone. A
/// role refused is refused once: its `checked=` and `disabled=` are not
/// refused again.
#[test]
fn a_role_and_checked() {
    clean(&[(
        "main.pr",
        &with_view(
            "\
column
  box role=\"image\" label=\"A lake\"
    text \"Lake\"
  stack role=\"image\" label=\"A lake\"
    box height=80 background-color=#2f4f3f
  box role=\"image\"
    text \"Decoration\"
  column role=\"group\" label=\"Plans\"
    text \"Yearly\"
  column role=\"group\"
    text \"Monthly\"
  row role=\"radiogroup\" label=\"Plan\"
    button role=\"radio\" checked=expanded press=expand
      text \"Yearly\"
    button role=\"radio\" checked=(not expanded) press=expand disabled=expanded
      text \"Monthly\"
  button role=\"radio\" checked=true press=expand
    text \"Alone\"
  box role=\"button\" press=expand label=\"Open\" disabled=expanded
  box role=\"button\" press=expand
    text \"Open\"
  box role=(expanded ? \"image\" : \"group\") label=\"Swap\"",
        ),
    )]);
    // A role written bare is quoted by the edit; a word that is no role
    // is none of them, with the one role spelled near it as the edit.
    let edit_of = |view: &str| {
        let found = refusals_of(&[("main.pr", &with_view(view))]);
        assert_eq!(found.len(), 1, "{found:#?}");
        (found[0].id, found[0].write.as_ref().map(|edit| edit.text.clone()))
    };
    assert_eq!(edit_of("column role=group"), ("value.unquoted", Some("\"group\"".to_string())));
    assert_eq!(edit_of("column role=grop"), ("enum.not_member", Some("\"group\"".to_string())));
    assert_eq!(edit_of("column role=\"grop\""), ("enum.not_member", Some("\"group\"".to_string())));
    assert_eq!(edit_of("column role=section"), ("enum.not_member", None));
    clean(&[("main.pr", &with_view("column role=\"group\""))]);
    refused_nth(&with_view("column role=expanded"), "type.mismatch", "expanded", 3);
    refused(&with_view("text \"a\" role=\"group\""), "role.tag", "\"group\"");
    refused(&with_view("spacer role=\"group\""), "role.tag", "\"group\"");
    refused(&with_view("text \"a\" role=\"image\""), "role.tag", "\"image\"");
    refused(&with_view("box role=\"radio\""), "role.tag", "\"radio\"");
    refused(&with_view("button role=\"group\" press=expand checked=expanded\n  text \"Go\""), "role.tag", "\"group\"");
    refused(&with_view("box role=(expanded ? \"image\" : \"radio\")"), "role.tag", "expanded ?");
    // A role worked out is told what to write: a role written out, or one
    // chosen between the roles the tag takes.
    let found = refusals_of(&[("main.pr", &with_view("box role=(expanded ? \"image\" : \"radio\")"))]);
    let says = "write a role out, such as `role=\"image\"`, or choose it with `if` between the roles `box` takes, `\"image\"`, `\"group\"`, `\"radiogroup\"` or `\"button\"`";
    assert!(found.first().is_some_and(|refusal| refusal.message.ends_with(says)), "{found:#?}");
    refused(&with_view("box role=\"button\" label=\"Open\""), "role.press", "\"button\" label");
    refused(&with_view("box role=\"button\" press=expand"), "button.unnamed", "box");
    refused(&with_view("button checked=expanded press=expand\n  text \"Go\""), "checked.not_radio", "checked");
    refused(&with_view("box checked=expanded"), "checked.not_radio", "checked");
    refused(&with_view("row role=\"radiogroup\" label=\"Plan\" checked=expanded"), "checked.not_radio", "checked");
    refused(&with_view("button role=\"radio\" checked=1 press=expand\n  text \"Go\""), "type.mismatch", "1");
    refused(&with_view("column role=\"group\" disabled=expanded"), "disabled.not_control", "disabled");
}

/// A role is quoted text wherever it is written: the value of a `role=`, a
/// branch of an `if` it is, what an action is handed beneath it and what
/// a call inside it is handed. An enum written in place with the same
/// values, in the same order, is the same type as the roles. A role
/// written bare that names a value in reach is that value, and the fix
/// says to quote it.
#[test]
fn a_role_is_quoted_wherever_it_is_written() {
    let roles = "enum<\"image\", \"group\", \"radiogroup\", \"button\", \"radio\">";
    let program = |view: &str| {
        with_view(view)
            .replacen("  action expand\n", &format!("  action choose(r: {roles})\n    expanded = r == \"group\"\n  action expand\n"), 1)
            .replace("event client started()\n", &format!("event client started()\n\nfn pick(r: {roles}): {roles} = r\n"))
    };
    let pressed = "button press=choose(group)\n  text \"Go\"";
    refused(&program(pressed), "value.unquoted", "group)");
    let beneath = format!("column role=\"group\"\n  {}", pressed.replace('\n', "\n  "));
    refused(&program(&beneath), "value.unquoted", "group)");
    refused(&program("box role=(expanded ? image : \"group\")"), "value.unquoted", "image :");
    refused(&program("box role=(pick(group) == \"image\" ? \"image\" : \"group\")"), "value.unquoted", "group)");
    clean(&[("main.pr", &program(&beneath.replace("choose(group)", "choose(\"group\")")))]);
    clean(&[("main.pr", &program("box role=(pick(\"group\") == \"image\" ? \"image\" : \"group\")"))]);
    // A role written bare that names a state is the state.
    let named = with_view("column role=group").replacen("  action expand\n", "  state group = true\n  action expand\n", 1);
    let found = refusals_of(&[("main.pr", &named)]);
    assert_eq!(found.iter().map(|refusal| (refusal.id, refusal.write.is_some())).collect::<Vec<_>>(), [("type.mismatch", false)], "{found:#?}");
    assert!(found[0].fix.ends_with("To give the word, quote it: `role=\"group\"`."), "{found:#?}");
}

/// A misspelled `press` is refused once, as an attribute the tag does not
/// take, where its name is written, with `press` offered as the edit; what
/// it is given is not read, so the action it names is not refused too.
#[test]
fn a_misspelled_press_is_offered_press() {
    let source = with_view("button pres=close\n  text \"Close\"");
    refused(&source, "view.unknown_attribute", "pres=");
    let found = refusals_of(&[("main.pr", &source)]);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].write.as_ref().map(|edit| edit.text.as_str()), Some("press"), "{found:#?}");
}

#[test]
fn id_twice() {
    // Across the two sides of an `if` too: each side is an object of its
    // own, and a scene name denotes one object. PROVISIONAL UNIV-6445: the
    // card allows one `id` on both sides of an `if` / `else`.
    refused_nth(&with_view("if expanded\n  text \"a\" id=\"same\"\nelse\n  text \"b\" id=\"same\""), "id.twice", "\"same\"", 1);
}

/// An `id` takes no name an object has without an author writing it:
/// `root`, the root object of every component, and empty text, the name
/// of an object with no `id`.
#[test]
fn an_id_is_no_name_an_object_takes_on_its_own() {
    refused(&with_view("button id=\"root\" press=expand label=\"Expand\""), "name.reserved", "\"root\"");
    refused(&with_view("column\n  text \"a\" id=\"\""), "name.reserved", "\"\"");
    // A name only like one is any other name.
    clean(&[("main.pr", &with_view("column\n  text \"a\" id=\"Root\"\n  text \"b\" id=\"root2\""))]);
}

#[test]
fn view_if_one_element() {
    refused(&with_view("if expanded\n  text \"a\"\nelse\n  text \"b\"\n  text \"c\""), "view.if_one_element", "else");
}

/// Each side of an `if` in a view shows one element: a side of an
/// `else if` holding two is refused there, as an `else` side is.
#[test]
fn view_else_if_one_element() {
    refused(&with_view("if expanded\n  text \"a\"\nelse if not expanded\n  text \"b\"\n  text \"c\"\nelse\n  text \"d\""), "view.if_one_element", "else if not expanded");
}

/// An `if` in a view with its `else if` lines shows one side of at most
/// [`primer_plan::limits::MAX_ARMS`]: one side more is refused at the `if`,
/// and as many as that checks clean.
#[test]
fn a_view_chain_of_more_sides_than_a_view_shows_is_refused() {
    let chain = |sides: usize| {
        let mut view = String::from("if expanded\n  text \"0\"\n");
        for side in 1..sides - 1 {
            view.push_str(&format!("else if expanded\n  text \"{side}\"\n"));
        }
        view.push_str("else\n  text \"last\"");
        with_view(&view)
    };
    let most = primer_plan::limits::MAX_ARMS as usize;
    clean(&[("main.pr", &chain(most))]);
    refused(&chain(most + 1), "limit.plan", "if expanded");
}

#[test]
fn attribute_twice() {
    // Content is the `text` attribute given straight after the tag, so
    // `text=` beside content is a second value for the object's `text`.
    refused(&with_view("column\n  text \"a\" text=\"b\""), "attribute.twice", "text=");
    refused(&with_view("column\n  text \"a\"\n    text=\"b\""), "attribute.twice", "text=");
}

/// `press=` names an action of the component or an action prop, with
/// every value it takes; a request is the root's alone; and a view reads
/// what its component reads, its `if` a boolean.
#[test]
fn press_and_reads_in_a_view() {
    refused(&with_view("button press=exit label=\"Home\""), "flow.outside_root", "exit label");
    refused_nth(&with_view("button press=expanded label=\"Open\""), "name.wrong_role", "expanded", 3);
    refused(&with_view("button press=nothing label=\"Open\""), "name.unknown", "nothing");
    refused(&with_view("button press=expand(1) label=\"Open\""), "call.arguments", "expand(1)");
    refused(&with_view("if 1\n  text \"a\""), "type.mismatch", "1");
    refused(&with_view("text missing"), "name.unknown", "missing");
    refused(&with_view("text \"a\" id=3"), "id.not_text", "3");
}

/// A `button` is named only by what can hold words. Words written out
/// that are empty or only spaces name nothing, on every side of an `if`;
/// a value read as the view runs, or a template with a value in it, may
/// hold words, so it names the button. A `label` is text. A `button`
/// inside another is named on its own, and its words do not name the one
/// around it; the words of any element shown inside name it. An image
/// inside names it by its own label alone, as the engine takes an image's
/// label when no words are read, and nothing the image holds is read; one
/// that may be a group names it by what it holds too.
#[test]
fn a_button_is_named_only_by_words() {
    let unnamed = |view: &str| refused(&with_view(view), "button.unnamed", "button");
    unnamed("button press=expand\n  text \"\"");
    unnamed("button press=expand\n  text \"  \"");
    unnamed("button press=expand\n  text ``");
    unnamed("button press=expand\n  text");
    unnamed("button press=expand\n  text id=\"words\"");
    unnamed("button press=expand\n  text (expanded ? \"\" : \" \")");
    unnamed("button press=expand\n  if expanded\n    text \"\"\n  else\n    box\n      text \" \"");
    unnamed("button press=expand label=\"\"");
    unnamed("button press=expand label=\" \"");
    unnamed("button press=expand text=\"\"");
    unnamed("button \"\" press=expand");
    unnamed("button press=expand\n  button press=expand label=\"Info\"");
    unnamed("button press=expand\n  button press=expand\n    text \"Info\"");
    // An image is read by its label alone: nothing it holds names a button.
    unnamed("button press=expand\n  box role=\"image\"\n    text \"Lake\"");
    unnamed("button press=expand\n  box role=\"image\" label=\"\"\n    text \"Lake\"");
    refused(&with_view("box role=\"button\" press=expand\n  box role=\"image\"\n    text \"Lake\""), "button.unnamed", "box");
    // A label names a record only on a `text` or on an element with a
    // role: on a box with no role it is not read, and names nothing.
    unnamed("button press=expand\n  box \"\" label=\"Ignored\"");
    refused(&with_view("button press=expand label=true"), "type.mismatch", "true");
    let named = with_view(
        "\
column
  button press=expand
    text name
  button press=expand
    text `${name}`
  button press=expand
    text (expanded ? \"Open\" : \"\")
  button press=expand
    if expanded
      text \"Open\"
  button press=expand label=name
  button press=expand text=name
  button press=expand
    box \"Open\"
  button press=expand label=\"Plans\"
    button press=expand
      text \"Yearly\"
  button press=expand
    text \"Save\"
    button press=expand label=\"Info\"
  button press=expand
    box role=\"image\" label=\"A lake\"
      text \"Lake\"
  button press=expand
    box role=(expanded ? \"image\" : \"group\")
      text \"Lake\"
  button press=expand
    box role=(expanded ? \"button\" : \"group\") press=expand
      text \"Lake\"",
    )
    .replace("  state expanded = false\n", "  state expanded = false\n  state name = \"\"\n");
    clean(&[("main.pr", &named)]);
}

/// What a button named only by one value gets.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Naming {
    /// It compiles: the value may show words.
    Named,
    /// `button.unnamed`, alone: the value shows no words.
    Unnamed,
    /// Refused for the value itself, and not again as `button.unnamed`.
    Refused,
}

/// A program whose one `button` is named only by `beneath` (the lines
/// under it) or `on` (written on its line), with a value of each kind in
/// reach.
fn named_by(on: &str, beneath: &str) -> String {
    let beneath: String = beneath.lines().map(|line| format!("        {line}\n")).collect();
    format!(
        "\
shape Price
  amount: number
fn shout(x: string): string = x
fn yes(): boolean = true
fn twice(x: number): number = x * 2

theme
  ink = #111111

{BASE}  state flag = false
  state name = \"Ann\"
  state count = 0
  state maybe: option<string> = none
  state guess: option<number> = none
  state names: string[] = [\"a\"]
  state plan: enum<\"annual\", \"monthly\"> = \"annual\"
  state price: Price = Price(amount=1)
  derive mixed = plan == \"annual\" ? \"\" : \"Monthly\"
  derive blank = plan == \"annual\" ? \"\" : \" \"
  derive score = plan == \"annual\" ? 1 : 2
  view
    column
      button press=close{on}
{beneath}"
    )
}

fn naming_of(source: &str) -> Naming {
    match check(&[("main.pr", source)], "main") {
        Ok(_) => Naming::Named,
        Err(refused) => {
            let ids: Vec<&str> = refused.refusals.iter().map(|refusal| refusal.id).collect();
            if ids == ["button.unnamed"] {
                Naming::Unnamed
            } else if ids.contains(&"button.unnamed") {
                panic!("refused twice for one mistake: {ids:?}\n{source}")
            } else {
                Naming::Refused
            }
        }
    }
}

/// Whether a value names a button is decided from the value as checked,
/// its kind and its type: one answer for every kind, as a `text`'s
/// content beneath the button and as its `label`. Both take a `string`
/// alone, so any other value is refused where it is written and names
/// nothing more. A `string` shows words, unless written out empty; a
/// template does when it has words or a value; a read, a call or a
/// worked-out value may. An `if` or a `match` names it when a side may.
#[test]
fn a_button_is_named_by_the_value_as_checked() {
    use Naming::{Named, Refused, Unnamed};
    let rows: &[(&str, Naming, Naming)] = &[
        // (value, as a `text` beneath, as `label=`)
        ("\"Buy\"", Named, Named),
        ("\"\"", Unnamed, Unnamed),
        ("\"   \"", Unnamed, Unnamed),
        ("`${name}`", Named, Named),
        ("`Hi ${count}`", Named, Named),
        ("``", Unnamed, Unnamed),
        ("5", Refused, Refused),
        ("true", Refused, Refused),
        ("#ff0000", Refused, Refused),
        ("50%", Refused, Refused),
        ("ink", Refused, Refused),
        ("[\"a\"]", Refused, Refused),
        ("Price(amount=1)", Refused, Refused),
        ("name", Named, Named),
        ("count", Refused, Refused),
        ("flag", Refused, Refused),
        ("maybe", Refused, Refused),
        ("names", Refused, Refused),
        ("plan", Named, Named),
        ("price", Refused, Refused),
        ("(match maybe { case some(maybe) => maybe, case none => \"\" })", Named, Named),
        ("(flag ? \"On\" : \"\")", Named, Named),
        ("(flag ? \"\" : \" \")", Unnamed, Unnamed),
        ("(flag ? 1 : 2)", Refused, Refused),
        ("(flag ? true : false)", Refused, Refused),
        ("mixed", Named, Named),
        ("blank", Named, Named),
        ("shout(name)", Named, Named),
        ("shout(\"\")", Named, Named),
        ("yes()", Refused, Refused),
    ];
    let mut wrong = Vec::new();
    for &(value, as_text, as_label) in rows {
        let text = naming_of(&named_by("", &format!("text {value}")));
        if text != as_text {
            wrong.push(format!("text {value}: wanted {as_text:?}, got {text:?}"));
        }
        let label = naming_of(&named_by(&format!(" label={value}"), ""));
        if label != as_label {
            wrong.push(format!("label={value}: wanted {as_label:?}, got {label:?}"));
        }
    }
    // A view `if` beneath names it when a side may; a `text` with no
    // content shows no words.
    for (beneath, wanted) in [
        ("if flag\n  text \"\"\nelse\n  text \"Off\"", Named),
        ("if flag\n  text true\nelse\n  text #ff0000", Refused),
        ("if flag\n  text 50%\nelse\n  text \"\"", Refused),
        ("if flag\n  text \"\"\nelse\n  text \" \"", Unnamed),
        ("text", Unnamed),
        ("text text=\"Buy\"", Named),
        ("text text=\"\"", Unnamed),
    ] {
        let got = naming_of(&named_by("", beneath));
        if got != wanted {
            wrong.push(format!("{beneath:?}: wanted {wanted:?}, got {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{} values name the button wrongly:\n{}", wrong.len(), wrong.join("\n"));
}

/// What a value given as an element's content gets.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Taken {
    /// It compiles.
    Shows,
    /// Refused where it is written, with this id: once for each value
    /// written that is not a `string`.
    Refused(&'static str),
    /// A number: one `type.mismatch`, at the whole value, whose fix names
    /// the template that shows the whole value as written, brackets left
    /// out, and whose edit writes that template in place of the value.
    /// Where the value cannot be written inside a template as it is, the
    /// fix names `${…}` and there is no edit.
    Number(&'static str),
}

/// Each content of [`an_element_s_content_is_a_string`] and
/// [`each_edit_of_a_content_compiles`], beneath a button its `label` names,
/// and what it gets.
const CONTENT_ROWS: &[(&str, Taken)] = &[
    ("text \"Buy\"", Taken::Shows),
    ("text \"\"", Taken::Shows),
    ("text `${name}`", Taken::Shows),
    ("text `${count} left`", Taken::Shows),
    ("text `${price.amount}`", Taken::Shows),
    ("text name", Taken::Shows),
    ("text (match maybe { case some(maybe) => maybe, case none => \"\" })", Taken::Shows),
    ("text (flag ? \"On\" : \"Off\")", Taken::Shows),
    ("text (flag ? name : \"Off\")", Taken::Shows),
    ("text mixed", Taken::Shows),
    ("text shout(name)", Taken::Shows),
    ("text text=name", Taken::Shows),
    ("text 5", Taken::Number("`${5}`")),
    ("text 2.5", Taken::Number("`${2.5}`")),
    ("text count", Taken::Number("`${count}`")),
    ("text (count)", Taken::Number("`${count}`")),
    ("text ((count))", Taken::Number("`${count}`")),
    ("text price.amount", Taken::Number("`${price.amount}`")),
    ("text (count + 1)", Taken::Number("`${count + 1}`")),
    ("text (count * 2 - 1)", Taken::Number("`${count * 2 - 1}`")),
    ("text -5", Taken::Number("`${-5}`")),
    ("text twice(count)", Taken::Number("`${twice(count)}`")),
    ("text (match guess { case some(g) => g, case none => 5 })", Taken::Number("`${match guess { case some(g) => g, case none => 5 }}`")),
    ("text (flag ? 1 : 2)", Taken::Number("`${flag ? 1 : 2}`")),
    ("text (flag ? count : 2)", Taken::Number("`${flag ? count : 2}`")),
    ("text score", Taken::Number("`${score}`")),
    ("text text=count", Taken::Number("`${count}`")),
    ("text text=(count + 1)", Taken::Number("`${count + 1}`")),
    ("text (flag ? 1 : \"Off\")", Taken::Refused("type.mismatch")),
    ("text (flag ? \"On\" : count)", Taken::Refused("type.mismatch")),
    ("text (match maybe { case some(maybe) => maybe, case none => 5 })", Taken::Refused("type.mismatch")),
    ("text (match guess { case some(guess) => guess, case none => \"none\" })", Taken::Refused("type.mismatch")),
    ("text true", Taken::Refused("type.mismatch")),
    ("text flag", Taken::Refused("type.mismatch")),
    ("text yes()", Taken::Refused("type.mismatch")),
    ("text (flag ? true : false)", Taken::Refused("type.mismatch")),
    // An enum's value shows as its text.
    ("text plan", Taken::Shows),
    ("text \"annual\"", Taken::Shows),
    ("text #ff0000", Taken::Refused("type.mismatch")),
    ("text 50%", Taken::Refused("type.mismatch")),
    ("text text=#ff0000", Taken::Refused("type.mismatch")),
    ("text [\"a\"]", Taken::Refused("type.mismatch")),
    ("text names", Taken::Refused("type.mismatch")),
    ("text Price(amount=1)", Taken::Refused("type.mismatch")),
    ("text price", Taken::Refused("type.mismatch")),
    ("text 2s", Taken::Refused("type.mismatch")),
    ("text guess", Taken::Refused("type.mismatch")),
    ("text maybe", Taken::Refused("optional.unguarded")),
    ("text text=maybe", Taken::Refused("optional.unguarded")),
];

/// An element's content is a `string`, or an enum's value shown as its
/// text, given after its tag or as `text=`, on a `text` and on every
/// other tag. Any other value is refused where it
/// is written, once, as a whole: a number with the template that shows
/// the whole value as the author wrote it.
#[test]
fn an_element_s_content_is_a_string() {
    use Taken::{Number, Refused, Shows};
    let mut wrong = Vec::new();
    for &(line, wanted) in CONTENT_ROWS {
        // The button is named by its `label`, so only the content can be
        // refused.
        let source = named_by(" label=\"Buy\"", line);
        let got = match check(&[("main.pr", source.as_str())], "main") {
            Ok(_) => Ok(()),
            Err(refused) => Err(refused.refusals),
        };
        let fault = match (wanted, &got) {
            (Shows, Ok(())) => None,
            (Refused(id), Err(refusals)) if refusals.iter().all(|refusal| refusal.id == id) => None,
            (Number(template), Err(refusals)) => match refusals.as_slice() {
                [refusal] if refusal.id == "type.mismatch" && refusal.fix.contains(template) => {
                    let edit = refusal.write.as_ref().map(|edit| edit.text.as_str());
                    let wanted_edit = (template != "`${…}`").then_some(template);
                    (edit != wanted_edit).then(|| format!("its edit writes {edit:?}, not {wanted_edit:?}"))
                }
                _ => Some(String::new()),
            },
            _ => Some(String::new()),
        };
        if let Some(fault) = fault {
            let answered = match &got {
                Ok(()) => "it compiles".to_string(),
                Err(refusals) => refusals.iter().map(|refusal| format!("{}: {} Fix: {}", refusal.id, refusal.message, refusal.fix)).collect::<Vec<_>>().join("; "),
            };
            wrong.push(format!("{line}: wanted {wanted:?}, got {answered} {fault}"));
        }
    }
    assert!(wrong.is_empty(), "{} contents are taken wrongly:\n{}", wrong.len(), wrong.join("\n"));
}

/// What each edit a refusal of [`CONTENT_ROWS`] offers makes of the
/// program: every edit applied, the program compiles. So no fix for a
/// content, or for a `label`, which takes the same `string`, leads to
/// another refusal: none is written at a part of the value that the
/// whole would refuse again. Each content is tried as written and, when
/// it is a value after `text`, as the button's `label`.
#[test]
fn each_edit_of_a_content_compiles() {
    let mut wrong = Vec::new();
    let mut edited = 0;
    for &(line, _) in CONTENT_ROWS {
        let mut sources = vec![named_by(" label=\"Buy\"", line)];
        if let Some(value) = line.strip_prefix("text ").filter(|value| !value.starts_with("text=")) {
            sources.push(named_by(&format!(" label={value}"), ""));
        }
        for source in sources {
            let Err(refused) = check(&[("main.pr", source.as_str())], "main") else { continue };
            let mut edits: Vec<_> = refused.refusals.iter().filter_map(|refusal| refusal.write.as_ref()).collect();
            if edits.is_empty() {
                continue;
            }
            edited += 1;
            // Last first, so each place is still where it was written.
            edits.sort_by_key(|edit| std::cmp::Reverse((edit.at.start, edit.at.end)));
            let fixed = edits.iter().fold(source.clone(), |fixed, edit| applied(&fixed, &edit.at, &edit.text));
            if let Err(again) = check(&[("main.pr", fixed.as_str())], "main") {
                let said: Vec<String> = again.refusals.iter().map(|refusal| format!("{}: {} Fix: {}", refusal.id, refusal.message, refusal.fix)).collect();
                wrong.push(format!("{line}: the edits give a program refused with {}", said.join("; ")));
            }
        }
    }
    assert!(edited > 0, "no content is refused with an edit");
    assert!(wrong.is_empty(), "{} edits do not compile:\n{}", wrong.len(), wrong.join("\n"));
}

/// The same `id` on two elements of one Screen is refused where it is
/// written the second time, as it was before a test could read it.
#[test]
fn an_id_twice_on_one_screen() {
    let mut twice = with_element_step("expect has \"title\"");
    twice.main = twice.main.replace("      text note id=\"note\"\n", "      text note id=\"title\"\n");
    let found = refusals_of(&twice.files());
    assert!(found.iter().all(|refusal| refusal.id == "id.twice"), "{found:#?}");
    assert_eq!(found.len(), 1, "{found:#?}");
}

/// A Screen, `Home`, that uses `Card` in its view, handing it a prop of
/// its own, a state, a derive, its own action with a value and its own
/// action prop.
const USES: &str = "\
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
      Home(close=leave, label=\"Hello\")

component Home
  props
    close: action
    label: string
  state chosen = 0
  derive doubled = chosen * 2
  action pick(n: number)
    chosen = n
  view
    column
      Card(title=label, count=chosen, total=doubled, choose=pick(1), done=close) id=\"first\"

component Card
  props
    title: string
    count: number
    total: number
    choose: action
    done: action
  view
    column
      text title
      button id=\"go\" press=choose
        text \"Go\"
      button id=\"end\" press=done
        text \"End\"
";

/// The use as `USES` writes it.
const USE_LINE: &str = "      Card(title=label, count=chosen, total=doubled, choose=pick(1), done=close) id=\"first\"\n";

/// `USES` with its use written as `line`.
fn using(line: &str) -> String {
    assert_eq!(USES.matches(USE_LINE).count(), 1);
    USES.replace(USE_LINE, line)
}

#[test]
fn a_use_checks_clean_in_every_spelling() {
    clean(&[("main.pr", USES)]);
    // Attributes after the name.
    clean(&[("main.pr", &using("      Card title=label count=chosen total=doubled choose=pick(1) done=close id=\"first\"\n"))]);
    // Props on lines beneath it.
    clean(&[("main.pr", &using("      Card id=\"first\"\n        title=label count=chosen\n        total=doubled\n        choose=pick(1) done=close\n"))]);
    // Brackets and attributes together, in any order.
    clean(&[("main.pr", &using("      Card(done=close, title=label) id=\"first\" count=chosen\n        choose=pick(1) total=doubled\n"))]);
    // Where it is placed.
    clean(&[("main.pr", &using("      Card(title=label, count=chosen, total=doubled, choose=pick(1), done=close) width=120 height=(chosen > 0 ? 80 : 40) margin-top=8 flex=1\n"))]);
    // Under an `if`, on either side.
    clean(&[("main.pr", &using("      if chosen > 0\n        Card(title=label, count=chosen, total=doubled, choose=pick(1), done=close)\n      else\n        text \"None\"\n"))]);
    // Twice, each its own instance.
    clean(&[(
        "main.pr",
        &using("      Card(title=label, count=chosen, total=doubled, choose=pick(1), done=close) id=\"first\"\n      Card(title=\"Two\", count=2, total=4, choose=pick(2), done=close) id=\"second\"\n"),
    )]);
}

#[test]
fn a_use_hands_each_prop_in_the_order_declared() {
    let program = support::clean(&[("main.pr", &using("      Card(done=close, choose=pick(1), total=doubled, count=chosen, title=label) id=\"first\" width=120\n"))], "main");
    let home = program.components.iter().find(|component| component.name.text == "Home").expect("Home");
    let Some(ViewNode::Element(column)) = home.view.first() else { panic!("a column") };
    let [ViewNode::Use(used)] = column.children.as_slice() else { panic!("one use: {:#?}", column.children) };
    assert_eq!(program.components[used.component.0].name.text, "Card");
    assert_eq!(used.id.as_ref().map(|id| id.text.as_str()), Some("first"));
    let shown: Vec<String> = used.fills.iter().map(|fill| support::show_fill(&program, home, fill)).collect();
    assert_eq!(shown, ["prop:label", "state:chosen", "derive:doubled", "action:pick(1)", "prop:close"]);
    let placed: Vec<&str> = used.attributes.iter().map(|attribute| attribute.name.text.as_str()).collect();
    assert_eq!(placed, ["width"]);
    assert!(!used.server);
}

#[test]
fn a_use_under_an_if_is_its_side() {
    let program = support::clean(&[("main.pr", &using("      if chosen > 0\n        Card(title=label, count=chosen, total=doubled, choose=pick(1), done=close)\n"))], "main");
    let home = program.components.iter().find(|component| component.name.text == "Home").expect("Home");
    let Some(ViewNode::Element(column)) = home.view.first() else { panic!("a column") };
    let [ViewNode::If { then, otherwise: None, .. }] = column.children.as_slice() else { panic!("one `if`: {:#?}", column.children) };
    assert!(matches!(**then, ViewNode::Use(_)), "{then:#?}");
}

#[test]
fn a_use_handing_down_what_the_server_works_out_needs_it() {
    let source = format!(
        "resource tier: string  needs server\n\n{}",
        using("      Card(title=named, count=chosen, total=doubled, choose=pick(1), done=close)\n").replace("  derive doubled = chosen * 2\n", "  derive doubled = chosen * 2\n  derive named = tier\n")
    );
    let program = support::clean(&[("main.pr", &source)], "main");
    let home = program.components.iter().find(|component| component.name.text == "Home").expect("Home");
    let named = home.derives.iter().find(|derive| derive.name.text == "named").expect("named");
    assert!(named.server, "the derive needs the server");
    let Some(ViewNode::Element(column)) = home.view.first() else { panic!("a column") };
    let [ViewNode::Use(used)] = column.children.as_slice() else { panic!("one use") };
    assert!(used.server, "the need reaches the use");
}

/// A button whose only words are inside a component it holds has no words
/// of its own: the component's words are its own instance's, read where it
/// is drawn, and never name the button. It is refused with one way, a
/// `label`; a `text` beneath it names it as it names any button.
#[test]
fn a_button_holding_only_a_use_is_named_by_a_label() {
    let card = "Card(title=label, count=chosen, total=doubled, choose=pick(1), done=close)";
    let source = using(&format!("      button press=pick(2)\n        {card}\n"));
    refused(&source, "button.unnamed", "button");
    let refusals = refusals_of(&[("main.pr", &source)]);
    let [refusal] = refusals.as_slice() else { panic!("{refusals:#?}") };
    assert_eq!(refusal.ways, 1, "{refusal:#?}");
    assert!(refusal.fix.contains("label="), "{refusal:#?}");
    assert!(refusal.message.contains("`Card`"), "{refusal:#?}");
    clean(&[("main.pr", &using(&format!("      button press=pick(2) label=\"Pick\"\n        {card}\n")))]);
    clean(&[("main.pr", &using(&format!("      button press=pick(2)\n        text \"Pick\"\n        {card}\n")))]);
}

#[test]
fn a_use_leaving_out_a_prop() {
    refused(&using("      Card(title=label, count=chosen, total=doubled, choose=pick(1))\n"), "props.missing", "Card(");
    refused(&using("      Card\n"), "props.missing", "Card\n");
    assert_eq!(refusals_of(&[("main.pr", &using("      Card\n"))]).len(), 1);
}

#[test]
fn a_use_naming_a_prop_twice_or_one_it_lacks() {
    refused(&using("      Card(title=label, title=label, count=chosen, total=doubled, choose=pick(1), done=close)\n"), "props.twice", "title=label, count");
    refused(&using("      Card(titel=label, count=chosen, total=doubled, choose=pick(1), done=close)\n"), "props.unknown", "titel");
    refused(&using("      Card(title=label, count=chosen, total=doubled, choose=pick(1), done=close, shade=1)\n"), "props.unknown", "shade");
    refused(&using("      Card(label, title=label, count=chosen, total=doubled, choose=pick(1), done=close)\n"), "call.arguments", "label, title");
}

#[test]
fn a_use_given_a_value_of_the_wrong_type() {
    refused(&using("      Card(title=chosen, count=chosen, total=doubled, choose=pick(1), done=close)\n"), "type.mismatch", "chosen, count");
    // The parent's action, with fewer values than it takes.
    refused(&using("      Card(title=label, count=chosen, total=doubled, choose=pick, done=close)\n"), "type.mismatch", "pick,");
}

#[test]
fn an_action_prop_of_a_use_takes_an_action_of_the_component_or_its_action_prop() {
    // A value prop of the parent.
    refused(&using("      Card(title=label, count=chosen, total=doubled, choose=pick(1), done=label)\n"), "name.wrong_role", "label)");
    // A state.
    refused(&using("      Card(title=label, count=chosen, total=doubled, choose=pick(1), done=chosen)\n"), "name.wrong_role", "chosen)");
    // A request is the root's.
    refused_nth(&using("      Card(title=label, count=chosen, total=doubled, choose=pick(1), done=exit)\n"), "flow.outside_root", "exit", 1);
}

#[test]
fn a_use_takes_its_props_id_and_where_it_is_placed() {
    let line = |extra: &str| using(&format!("      Card(title=label, count=chosen, total=doubled, choose=pick(1), done=close){extra}\n"));
    refused(&line(" label=\"Card\""), "view.use_attribute", "label=\"Card\"");
    refused(&line(" class=Card"), "view.use_attribute", "class");
    // Root look overrides and non-colliding root `press=` on a single-root component.
    clean(&[("main.pr", &line(" background-color=#16A34A border-radius=12 opacity=0.9 press=pick(2)"))]);
    // Each place the look is written with, and a pin only in a `stack`.
    clean(&[("main.pr", &line(" min-width=40 max-width=200 min-height=10 max-height=90 flex-grow=1 flex-shrink=0 flex-basis=10 align-self=\"center\" aspect-ratio=2"))]);
    refused(&line(" top=8"), "pin.outside_stack", "top");
    let stacked = |extra: &str| line(extra).replace("  view\n    column\n      Card(", "  view\n    stack\n      Card(");
    clean(&[("main.pr", &stacked(" top=8 right=0 bottom=\"10%\" left=-4"))]);
    refused(&line(" id=\"a\" id=\"b\""), "attribute.twice", "id=\"b\"");
    refused(&line(" width=10 width=20"), "attribute.twice", "width=20");
    // Its `id` is one of the view's.
    refused_nth(&using("      text \"Hi\" id=\"first\"\n      Card(title=label, count=chosen, total=doubled, choose=pick(1), done=close) id=\"first\"\n"), "id.twice", "\"first\"", 1);
    // A prop of that name is the prop: given as an attribute, and left
    // out.
    let with_width = |source: String| source.replace("    done: action\n  view", "    done: action\n    width: number\n  view");
    clean(&[("main.pr", &with_width(line(" width=120")))]);
    refused(&with_width(line("")), "props.missing", "Card(");
}

/// A pin places a child of a `stack`: on an element anywhere else,
/// written on it or given by the style it chooses, it is refused
/// (`pin.outside_stack`), once for the style, at its `class=`; on a child
/// of a `stack`, under an `if` there too, it is not.
#[test]
fn a_pin_places_only_a_child_of_a_stack() {
    let view = |lines: &str| format!("{BASE}  state shown = true\n  view\n{lines}");
    let corner = |lines: &str| format!("style Corner\n  top=8 right=8\n\n{}", view(lines));
    refused(&view("    column\n      text \"New\" top=8\n"), "pin.outside_stack", "top");
    refused(&view("    stack\n      column\n        text \"New\" left=8\n"), "pin.outside_stack", "left");
    refused(&view("    text \"New\" bottom=0\n"), "pin.outside_stack", "bottom");
    let styled = corner("    column\n      text \"New\" class=Corner\n");
    refused(&styled, "pin.outside_stack", "class");
    assert_eq!(refusals_of(&[("main.pr", &styled)]).len(), 1, "once for the style");
    clean(&[("main.pr", &view("    stack\n      text \"Under\"\n      text \"New\" top=8 right=8\n"))]);
    clean(&[("main.pr", &view("    stack\n      text \"Under\"\n      if shown\n        text \"New\" bottom=0\n"))]);
    clean(&[("main.pr", &corner("    stack\n      text \"Under\"\n      text \"New\" class=Corner\n"))]);
}

#[test]
fn a_use_takes_no_content() {
    let line = "      Card(title=label, count=chosen, total=doubled, choose=pick(1), done=close)";
    refused(&using(&format!("{line}\n        text \"Inside\"\n")), "view.use_content", "text \"Inside\"");
    refused(&using(&format!("{line} \"Inside\"\n")), "view.use_content", "\"Inside\"");
}

/// A use names a component in reach, as a route's row does: one of another
/// file is brought in by a `use` line, and a misspelled name is offered the
/// component's.
#[test]
fn a_use_names_a_component_in_reach() {
    let (main, card) = USES.split_once("\ncomponent Card\n").expect("Card");
    let card = format!("component Card\n{card}");
    let files = [("main.pr", main), ("parts.pr", card.as_str())];
    refused_at(&files, "use.missing", "main", "Card(", 0);
    let refusals = refusals_of(&files);
    let lines: Vec<&str> = refusals.iter().filter_map(|refusal| refusal.write.as_ref()).flat_map(|edit| edit.text.lines()).collect();
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    assert!(lines.contains(&"use Card from \"parts\""), "{refusals:#?}");
    let brought = format!("use Card from \"parts\"\n\n{main}");
    clean(&[("main.pr", &brought), ("parts.pr", &card)]);
    // Misspelled, it is offered the component's name.
    let misspelled = using(&USE_LINE.replace("Card(", "Cardd("));
    refused(&misspelled, "view.unknown_tag", "Cardd");
    let refusals = refusals_of(&[("main.pr", &misspelled)]);
    assert_eq!(refusals[0].write.as_ref().map(|edit| edit.text.as_str()), Some("Card"), "{refusals:#?}");
}

/// `files` checked on a thread of its own: the refusals, or a failure when
/// the checker has not returned in a generous time, so a checker that
/// loops fails this test rather than hanging the suite.
fn refusals_in_time(files: &[(&str, &str)]) -> Vec<Refusal> {
    let owned: Vec<(String, String)> = files.iter().map(|(path, text)| ((*path).to_owned(), (*text).to_owned())).collect();
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let files: Vec<(&str, &str)> = owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        let _ = send.send(refusals_of(&files));
    });
    match receive.recv_timeout(std::time::Duration::from_secs(60)) {
        Ok(refusals) => refusals,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("the checker did not return"),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => panic!("the checker's thread panicked: see above"),
    }
}

/// A root whose test names, by its `id`, a use of `Again`, whose view
/// starts with `top`; `more` is any component besides.
fn naming_a_use_of_again(top: &str, more: &str) -> Tested {
    let main = format!(
        "routes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    show\n\n  action show\n    nav = push(nav, path(\"home\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n  view\n    column\n      Again id=\"loop\"\n\ncomponent Again\n  view\n    {top}\n{more}"
    );
    Tested::new(main, "test \"a step names a use\"\n  event started\n  expect has \"loop\"\n")
}

/// A test step that names a use of a component used inside itself, at the
/// top of its view, straight or through another component: the checker
/// returns at once with the cycle refused where it closes, and says
/// nothing of the step, which follows the use into each view on the way
/// and stops where the way comes back to a component it passed.
#[test]
fn a_step_naming_a_use_of_a_component_used_inside_itself_returns() {
    let straight = naming_a_use_of_again("Again", "");
    let refusals = refusals_in_time(&straight.files());
    assert!(refusals.iter().all(|refusal| refusal.id == "view.uses_itself") && !refusals.is_empty(), "{refusals:#?}");
    let through = naming_a_use_of_again("Other", "\ncomponent Other\n  view\n    Again\n");
    let refusals = refusals_in_time(&through.files());
    assert!(refusals.iter().all(|refusal| refusal.id == "view.uses_itself") && !refusals.is_empty(), "{refusals:#?}");
    // Without the cycle, the step acts on the element at the top.
    let clean_through = naming_a_use_of_again("Other", "\ncomponent Other\n  view\n    column\n      text \"Here\"\n");
    clean(&clean_through.files());
}

/// A root whose test names, by its `id`, a use of `Card` in `Home`'s view:
/// `home` is `Home`'s view, and `card` declares `Card`.
fn naming_a_use_of_card(home: &str, card: &str) -> Tested {
    let main = format!(
        "routes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    show\n\n  action show\n    nav = push(nav, path(\"home\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n  view\n{home}{card}"
    );
    Tested::new(main, "test \"a step names a use\"\n  event started\n  expect has \"card\"\n  expect text \"card\" == \"Here\"\n")
}

const HOME_USES_CARD: &str = "    column\n      Card id=\"card\"\n";

const CARD: &str = "\ncomponent Card\n  view\n    column\n      text \"Here\"\n";

/// A step that names a use whose line is refused, or a use of a component
/// a line of which the reader refused, says nothing of its own: the
/// mistake is refused where it is. A use whose component is misspelled,
/// or not brought in from its file, is refused there alone; a line of the
/// used component's view written too shallow, with tabs, or at the top
/// level is refused by the reader alone, wherever the top of that view
/// then is.
#[test]
fn a_step_naming_a_refused_use_says_nothing_of_its_own() {
    clean(&naming_a_use_of_card(HOME_USES_CARD, CARD).files());
    let misspelled = naming_a_use_of_card(&HOME_USES_CARD.replace("Card id", "Cardd id"), CARD);
    refused_at(&misspelled.files(), "view.unknown_tag", "main", "Cardd", 0);
    assert_eq!(refusals_of(&misspelled.files()).len(), 1);
    let elsewhere = naming_a_use_of_card(HOME_USES_CARD, "");
    let files = [("main.pr", elsewhere.main.as_str()), ("main.test.pr", elsewhere.tests.as_str()), ("card.pr", CARD.trim_start())];
    refused_at(&files, "use.missing", "main", "Card id", 0);
    assert_eq!(refusals_of(&files).len(), 1);
    for damaged in [
        CARD.replace("      text", "     text"),
        CARD.replace("      text", "\t\ttext"),
        CARD.replace("    column\n      text", "column\n      text"),
        CARD.replace("    column\n      text", "   column\n      text"),
    ] {
        let refusals = refusals_of(&naming_a_use_of_card(HOME_USES_CARD, &damaged).files());
        assert!(!refusals.is_empty() && refusals.iter().all(|refusal| !refusal.id.starts_with("test.")), "{damaged:?}: {refusals:#?}");
    }
}

#[test]
fn a_component_used_inside_itself() {
    // Straight.
    let straight = USES.replace("      text title\n      button id=\"go\"", "      text title\n      Card(title=title, count=count, total=total, choose=choose, done=done)\n      button id=\"go\"");
    refused_nth(&straight, "view.uses_itself", "Card(", 1);
    assert_eq!(refusals_of(&[("main.pr", &straight)]).len(), 1);
    // Through another, refused at the use that closes the loop.
    let through = format!(
        "{}\ncomponent Row\n  props\n    title: string\n    choose: action\n    done: action\n  view\n    Card(title=title, count=1, total=2, choose=choose, done=done)\n",
        USES.replace("      text title\n      button id=\"go\"", "      text title\n      Row(title=title, choose=choose, done=done)\n      button id=\"go\"")
    );
    refused_nth(&through, "view.uses_itself", "Card(", 1);
    assert_eq!(refusals_of(&[("main.pr", &through)]).len(), 1);
    // The root, which draws the stack.
    let root = using(&format!("{USE_LINE}      App\n"));
    refused_nth(&root, "view.uses_itself", "App\n", 1);
    let refusals = refusals_of(&[("main.pr", &root)]);
    assert_eq!(refusals.len(), 1);
    assert!(refusals[0].message.contains("`App` is the root, which draws the stack"), "{refusals:#?}");
}

#[test]
fn a_for_checks_clean_in_every_spelling() {
    clean(&[("main.pr", ROWS)]);
    // No index, and a list written out.
    clean(&[("main.pr", &rows("      for name in [\"Yearly\", \"Monthly\"] key=name\n        Row(title=name, place=0, choose=close)\n"))]);
    // The key on a line beneath, with the row's `id`.
    clean(&[("main.pr", &rows("      for plan in plans\n        key=plan.id\n        Row(title=plan.title, place=chosen, choose=pick(1)) id=\"row\"\n"))]);
    // Keys of the kinds compared exactly, worked out from the item and values written out.
    for key in ["plan.title", "`${plan.id}-${plan.title}`"] {
        clean(&[("main.pr", &rows(&format!("      for plan in plans key={key}\n        Row(title=plan.title, place=0, choose=close)\n")))]);
    }
    for (list, key) in [("[1, 2]", "(n * 2)"), ("[true, false]", "n"), ("[1s, 2s]", "n"), ("[\"a\"]", "(n == \"a\")")] {
        clean(&[("main.pr", &rows(&format!("      for n in {list} key={key}\n        Row(title=\"x\", place=0, choose=close)\n")))]);
    }
    // Beside an element and beneath an `if` inside one.
    clean(&[("main.pr", &rows(&format!("      text \"Plans\"\n{FOR_LINES}      row\n        if chosen > 0\n          text \"Chosen\"\n")))]);
}

#[test]
fn a_for_hands_its_item_and_index_as_the_first_two_values() {
    let program = support::clean(&[("main.pr", ROWS)], "main");
    let home = program.components.iter().find(|component| component.name.text == "Home").expect("Home");
    let Some(ViewNode::Element(column)) = home.view.first() else { panic!("a column") };
    let [ViewNode::For(row)] = column.children.as_slice() else { panic!("one `for`: {:#?}", column.children) };
    assert_eq!((row.name.text.as_str(), row.index.as_ref().map(|index| index.text.as_str())), ("plan", Some("index")));
    assert!(matches!(row.item, primer_compile::checked::Ty::Shape(_)), "{:?}", row.item);
    assert_eq!(support::show(&program, home, &row.list), "prop:plans");
    assert_eq!(support::show(&program, home, &row.key), "parameter:0.id");
    assert_eq!(program.components[row.row.component.0].name.text, "Row");
    let shown: Vec<String> = row.row.fills.iter().map(|fill| support::show_fill(&program, home, fill)).collect();
    assert_eq!(shown, ["parameter:0.title", "parameter:1", "action:pick(parameter:1)"]);
}

#[test]
fn a_for_has_one_key_and_nothing_else_on_its_line() {
    refused(&rows("      for plan in plans\n        Row(title=plan.title, place=0, choose=close)\n"), "for.no_key", "for plan");
    refused(&rows("      for plan in plans key=plan.id key=plan.title\n        Row(title=plan.title, place=0, choose=close)\n"), "attribute.twice", "key=plan.title");
    refused(&rows("      for plan in plans key=plan.id gap=4\n        Row(title=plan.title, place=0, choose=close)\n"), "for.attribute", "gap");
    refused(&rows("      for plan in plans key=plan.id\n        gap=4\n        Row(title=plan.title, place=0, choose=close)\n"), "for.attribute", "gap");
}

#[test]
fn a_for_key_is_exact_and_reads_only_the_item() {
    // The item itself, a shape.
    refused(&rows("      for plan in plans key=plan\n        Row(title=plan.title, place=0, choose=close)\n"), "for.key_kind", "plan\n");
    // A value that may be `none`.
    let maybe = format!("fn maybe(x: string): option<string> = some(x)\n{}", rows("      for plan in plans key=maybe(plan.id)\n        Row(title=plan.title, place=0, choose=close)\n"));
    refused(&maybe, "for.key_kind", "maybe(plan.id)");
    // The index, the component's state, a prop.
    refused(&rows("      for plan, index in plans key=index\n        Row(title=plan.title, place=index, choose=close)\n"), "for.key_reads", "index\n");
    refused(&rows("      for plan in plans key=`${plan.id}${chosen}`\n        Row(title=plan.title, place=0, choose=close)\n"), "for.key_reads", "chosen}");
    refused(&rows("      for plan in plans key=(match first(plans) { case some(p) => p.id, case none => \"\" })\n        Row(title=plan.title, place=0, choose=close)\n"), "for.key_reads", "plans) {");
}

#[test]
fn a_for_accepts_inline_elements_fragments_choices_and_nested_for() {
    for (label, body) in [
        ("inline_text", "      for plan in plans key=plan.id\n        text plan.title\n"),
        ("empty", "      for plan in plans key=plan.id\n"),
        ("use_and_element", "      for plan in plans key=plan.id\n        Row(title=plan.title, place=0, choose=close)\n        text \"x\"\n"),
        ("inline_if", "      for plan in plans key=plan.id\n        if chosen > 0\n          Row(title=plan.title, place=0, choose=close)\n"),
        ("nested_for", "      for plan in plans key=plan.id\n        for name in [\"a\"] key=name\n          Row(title=name, place=0, choose=close)\n"),
    ] {
        let src = rows(body);
        if let Err(err) = check(&[("main.pr", &src)], "main") {
            panic!("[{label}] expected inline `for` body to check cleanly, got:\n{}", err.text(&[("main.pr", &src)]));
        }
    }
}

#[test]
fn a_for_stands_inside_an_element() {
    let top = ROWS.replace(&format!("    column\n{FOR_LINES}"), "    for plan, index in plans key=plan.id\n      Row(title=plan.title, place=index, choose=pick(index))\n");
    refused(&top, "for.outside_element", "for plan");
    // As a side of an `if`, refused for that alone.
    refused(&rows("      if chosen > 0\n        for plan in plans key=plan.id\n          Row(title=plan.title, place=0, choose=close)\n"), "for.outside_element", "for plan");
    // Beneath a use, as anything beneath a use is.
    refused(&rows("      Row(title=\"x\", place=0, choose=close)\n        for plan in plans key=plan.id\n          Row(title=plan.title, place=0, choose=close)\n"), "view.use_content", "for plan");
}

#[test]
fn a_for_is_not_held_by_a_stack() {
    let stacked = ROWS.replace(&format!("    column\n{FOR_LINES}"), &format!("    stack\n{FOR_LINES}"));
    refused(&stacked, "for.in_stack", "for plan");
    // A side of an `if` in a `stack` is refused for standing outside an element alone.
    let side = ROWS.replace(&format!("    column\n{FOR_LINES}"), "    stack\n      if chosen > 0\n        for plan in plans key=plan.id\n          Row(title=plan.title, place=0, choose=close)\n");
    refused(&side, "for.outside_element", "for plan");
    // In a `column` inside the `stack`, its rows follow one another there.
    let inside = FOR_LINES.lines().map(|line| format!("  {line}\n")).collect::<String>();
    clean(&[("main.pr", &ROWS.replace(&format!("    column\n{FOR_LINES}"), &format!("    stack\n      column\n{inside}")))]);
}

#[test]
fn a_row_can_be_placed_at_the_for_site_and_still_rejects_pins_outside_stack() {
    for placed in ["width=120", "margin-top=8", "flex=1"] {
        let source = rows(&format!("      for plan in plans key=plan.id\n        Row(title=plan.title, place=0, choose=close) {placed}\n"));
        clean(&[("main.pr", &source)]);
    }
    let pinned = rows("      for plan in plans key=plan.id\n        Row(title=plan.title, place=0, choose=close) top=4\n");
    refused(&pinned, "pin.outside_stack", "top");
}

#[test]
fn a_for_reads_a_list_and_names_its_values_anew() {
    refused(&rows("      for plan in chosen key=plan\n        Row(title=\"x\", place=0, choose=close)\n"), "type.mismatch", "chosen key");
    let maybe = rows("      for plan in plans key=plan.id\n        Row(title=plan.title, place=0, choose=close)\n")
        .replace("    plans: Plan[]\n", "    plans: option<Plan[]>\n")
        .replace("plans=[Plan(id=\"y\", title=\"Yearly\"), Plan(id=\"m\", title=\"Monthly\")]", "plans=none");
    refused(&maybe, "optional.unguarded", "plans key");
    refused(&rows("      for close in plans key=close.id\n        Row(title=close.title, place=0, choose=pick(1))\n"), "name.declared_twice", "close in");
    refused(&rows("      for plan, plan in plans key=plan.id\n        Row(title=plan.title, place=0, choose=close)\n"), "name.declared_twice", "plan in");
    refused(&rows("      for chosen in plans key=chosen.id\n        Row(title=chosen.title, place=0, choose=close)\n"), "name.declared_twice", "chosen in");
}

#[test]
fn a_list_written_out_holds_at_most_the_rows_a_for_shows() {
    let most = primer_compile::limits::MAX_ROWS;
    let list = |count: usize| format!("[{}]", vec!["1"; count].join(", "));
    clean(&[("main.pr", &rows(&format!("      for n in {} key=n\n        Row(title=\"x\", place=n, choose=close)\n", list(most))))]);
    let past = rows(&format!("      for n in {}, 2] key=n\n        Row(title=\"x\", place=n, choose=close)\n", list(most).trim_end_matches(']')));
    refused(&past, "limit.rows", "2]");
}

/// A `match` in a view checks clean when each case shows one element or
/// one use, written after `=>` or beneath the case, and its cases cover
/// `none` and a value; whether they do is the value `match`'s own rule.
#[test]
fn a_match_in_a_view_shows_one_element_for_each_case() {
    let picked = |lines: &str| rows(lines).replace("  state chosen = 0\n", "  state chosen = 0\n  state picked: option<number> = none\n");
    clean(&[("main.pr", &picked("      match picked\n        case none => text \"None yet\" id=\"none\"\n        case some(p) => Row(title=\"Many\", place=chosen, choose=close)\n"))]);
    clean(&[("main.pr", &picked("      match picked\n        case none\n          row\n            text \"One\"\n        case some(p) => text \"Many\"\n"))]);
    refused(&picked("      match picked\n        case none => text \"None yet\"\n"), "match.not_exhaustive", "match picked");
    // A case of two elements, refused at the case.
    refused(
        &picked("      match picked\n        case none\n          text \"a\"\n          text \"b\"\n        case some(p) => text \"c\"\n"),
        "view.if_one_element",
        "case none\n          text \"a\"",
    );
    // A `for` as a case stands outside an element.
    refused(
        &picked(
            "      match picked\n        case none => text \"None yet\"\n        case some(p)\n          for plan in plans key=plan.id\n            Row(title=plan.title, place=0, choose=close)\n",
        ),
        "for.outside_element",
        "for plan",
    );
}

/// The value a view's `match` matched stays an option in its cases, as
/// it does on a side of a view `if`: an `option<string>` read as text in
/// `case some(n)` is refused as it is on the side of `if name != none`.
#[test]
fn a_case_in_a_view_leaves_the_value_matched_an_option() {
    let named = |lines: &str| rows(lines).replace("  state chosen = 0\n", "  state chosen = 0\n  state name: option<string> = none\n");
    let ids = |source: &str| refusals_of(&[("main.pr", source)]).iter().map(|refusal| refusal.id).collect::<Vec<_>>();
    let by_if = ids(&named("      if name != none\n        text name\n"));
    let by_match = ids(&named("      match name\n        case none => text \"Hi\"\n        case some(n) => text name\n"));
    assert!(!by_if.is_empty());
    assert_eq!(by_match, by_if);
}

/// A `text` with no words of its own and `text` lines beneath it is a
/// paragraph of styled runs: runs take `color`, `font-weight`,
/// `font-style`, `font-family`, `press`, `id` and `class`; empty runs
/// are allowed; the paragraph's text looks reach its runs; a paragraph
/// names a `button` that holds it.
#[test]
fn styled_runs_in_a_paragraph_compile_and_refuse_misuse() {
    let valid = "\
theme
  ink = \"light-dark(#111111, #eeeeee)\"
  accent = \"light-dark(#2563eb, #60a5fa)\"

style Body
  font=\"body\"
  color=\"ink\"
  line-height=24

style BoldAccent
  color=\"accent\"
  font-weight=700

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
  state price = \"$4.99\"
  state custom_label = \"\"
  state tapped = false

  action open_terms
    tapped = true

  view
    column
      text class=Body text-align=\"center\" id=\"offer\" label=custom_label
        text \"Start your free week. Then \"
        text price class=BoldAccent id=\"price\"
        text \" a month. \"
        text \"Terms\" color=\"accent\" font-style=\"italic\" press=open_terms id=\"terms\"
        text
      button press=open_terms
        text text-decoration=\"underline\" text-overflow=\"ellipsis\" white-space=\"nowrap\" text-transform=\"uppercase\"
          text \"Try \"
          text \"Pro\" font-weight=700
";
    clean(&[("main.pr", valid)]);

    // A paragraph holds only runs.
    refused(&with_view("text\n  text \"Then \"\n  box"), "paragraph.holds", "box");
    refused(&with_view("text\n  if expanded\n    text \"Then \""), "paragraph.holds", "if expanded");
    refused(
        &with_view("text\n  match picked\n    case some(v)\n      text v\n    case none\n      text \"none\"")
            .replace("  state expanded = false\n", "  state expanded = false\n  state picked: option<string> = none\n"),
        "paragraph.holds",
        "match picked",
    );
    refused(
        &with_view("text\n  text \"Hello\"\n  match picked\n    case some(v)\n    case none")
            .replace("  state expanded = false\n", "  state expanded = false\n  state picked: option<string> = none\n"),
        "paragraph.holds",
        "match picked",
    );
    refused(
        &rows("      text\n        for plan in plans key=plan.id\n          Row(title=plan.title, place=0, choose=close)\n"),
        "paragraph.holds",
        "for plan",
    );
    refused(
        &rows("      text\n        Row(title=\"Annual\", place=0, choose=close)\n"),
        "paragraph.holds",
        "Row",
    );
    // Foreign and unknown tags in a paragraph keep their own single refusal.
    refused(&with_view("text\n  span \"bold\""), "foreign.span_tag", "span");
    refused(&with_view("text\n  strong \"bold\""), "view.unknown_tag", "strong");

    // Nested runs are refused.
    refused(&with_view("text\n  text \"Outer\"\n    text \"Inner\""), "run.holds", "text \"Inner\"");

    // A `text` with both its own words and lines beneath it is refused.
    refused(&with_view("text \"Then \"\n  text \"$4.99\" font-weight=700"), "text.words_and_runs", "text \"Then \"");
    refused(&with_view("text text=\"Then \"\n  text \"$4.99\" font-weight=700"), "text.words_and_runs", "text text=");

    // Box and paragraph properties are refused on a run, directly or via `class=`.
    for bad in [
        "font-size=20",
        "line-height=24",
        "letter-spacing=1",
        "font=\"body\"",
        "text-align=\"center\"",
        "text-decoration=\"underline\"",
        "text-overflow=\"ellipsis\"",
        "white-space=\"nowrap\"",
        "text-transform=\"uppercase\"",
        "padding=8",
        "background-color=#ff0000",
        "label=\"Price\"",
        "role=\"button\"",
        "color-scheme=\"dark\"",
    ] {
        let name = bad.split('=').next().unwrap();
        refused(&with_view(&format!("text\n  text \"$4.99\" {bad}")), "run.property", name);
    }
    let class_bad = format!(
        "style Card\n  padding=8\n  color=#ff0000\n\n{}",
        with_view("text\n  text \"$4.99\" class=Card")
    );
    refused(&class_bad, "run.property", "class=Card");

    // Foreign, unwritten CSS and unknown attributes on a run keep their own refusals.
    refused(&with_view("text\n  text \"Terms\" onClick=expand"), "foreign.on_click", "onClick");
    refused(&with_view("text\n  text \"Old\" text-wrap=\"balance\""), "style.property", "text-wrap");
    refused(&with_view("text\n  text \"Price\" colorr=#ff0000"), "view.unknown_attribute", "colorr");
    // `disabled` and `checked` on a run use the control/radio refusals whose fixes compile.
    refused(&with_view("text\n  text \"Price\" disabled=true"), "disabled.not_control", "disabled");
    refused(&with_view("text\n  text \"Price\" checked=expanded"), "checked.not_radio", "checked");
    // A changing `font-family` on a run gets `font.runs` with a fix naming the paragraph.
    let run_font = format!(
        "font \"Brand\" = \"assets/brand.ttf\"\nfont \"Display\" = \"assets/brand-bold.ttf\"\n\n{}",
        with_view("text\n  text \"Then \"\n  text \"$4.99\" font-family=(expanded ? \"Brand\" : \"Display\")")
    );
    let run_font_refusals = check_in(&[("main.pr", run_font.as_str())], FONT_FOLDER, &[], "main").expect_err("refused").refusals;
    assert_eq!(run_font_refusals.len(), 1, "{run_font_refusals:?}");
    assert_eq!(run_font_refusals[0].id, "font.runs");
    assert!(run_font_refusals[0].fix.contains("paragraph"), "fix names the paragraph: {}", run_font_refusals[0].fix);

    // `lines=` and `line-clamp=` on a run keep `view.unknown_attribute` and tell the author
    // to write `white-space="nowrap" text-overflow="ellipsis"` on the paragraph instead.
    for attr in ["line-clamp", "lines"] {
        let view = format!("text\n  text \"Then \"\n  text \"$4.99\" {attr}=2");
        let found = refusals_of(&[("main.pr", &with_view(&view))]);
        assert_eq!(found.len(), 1, "{attr}: {found:?}");
        assert_eq!(found[0].id, "view.unknown_attribute", "{attr}: {found:?}");
        assert_eq!(found[0].written, Some(refusals::Written::LineClampOnRun), "{attr}: {found:?}");
        assert!(found[0].message.contains("paragraph"), "{attr} message: {}", found[0].message);
        assert!(found[0].message.contains("white-space=\"nowrap\" text-overflow=\"ellipsis\""), "{attr} message: {}", found[0].message);
        assert!(found[0].fix.contains("paragraph"), "{attr} fix: {}", found[0].fix);
        assert!(found[0].fix.contains(&format!("{attr}=")), "{attr} fix: {}", found[0].fix);
        assert!(found[0].fix.contains("white-space=\"nowrap\" text-overflow=\"ellipsis\""), "{attr} fix: {}", found[0].fix);
    }

    // A `keyframes` heading naming a run is refused.
    let heading_run = format!(
        "keyframes fade\n  \"price\"\n    0% opacity=0\n    100% opacity=1\n\n{}",
        with_view("column animation=\"fade 300ms\"\n  text\n    text \"Then \"\n    text \"$4.99\" id=\"price\"")
    );
    refused(&heading_run, "run.property", "\"fade 300ms\"");
}

#[test]
fn use_placement_id_and_transition_require_one_root_element() {
    let app = |use_line: &str, child_view: &str| {
        format!(
            "\
routes nav
  home \"/\"

event client started()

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
  state open = true
  view
    stack
      column
        {use_line}

component Pair
  props
    open: boolean
  view
{child_view}

component Leaf
  view
    text \"Leaf\"
"
        )
    };

    let two_roots = "    text \"First\"\n    text \"Second\"";
    let if_root = "    if open\n      text \"Shown\"";
    let use_two_roots = "    Two()";
    let use_one_root = "    Leaf()";
    let one_root = "    column\n      text \"First\"\n      text \"Second\"";

    // Placement, `id=`, and `transition=` are refused when the component's view is not one root element.
    refused(&app("Pair(open=open) width=120", two_roots), "view.use_one_root", "width");
    refused(&app("Pair(open=open) margin=8", two_roots), "view.use_one_root", "margin");
    refused(&app("Pair(open=open) flex=1", two_roots), "view.use_one_root", "flex");
    refused_nth(&app("Pair(open=open) id=\"pair\"", two_roots), "view.use_one_root", "id", 1);
    refused(&app("Pair(open=open) transition=\"width 200ms linear\"", two_roots), "view.use_one_root", "transition");
    refused(&app("Pair(open=open) width=120", if_root), "view.use_one_root", "width");
    refused_nth(&app("Pair(open=open) id=\"pair\"", if_root), "view.use_one_root", "id", 1);
    let wrapper_two = format!("{}\ncomponent Two\n  view\n    text \"A\"\n    text \"B\"\n", app("Pair(open=open) width=120", use_two_roots));
    refused(&wrapper_two, "view.use_one_root", "width");

    // Pin in a `stack` is also refused on a several-root component.
    let pinned_in_stack = "\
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
      Home()

component Home
  view
    stack
      text \"Bg\"
      Pair() top=8

component Pair
  view
    text \"A\"
    text \"B\"
";
    refused(pinned_in_stack, "view.use_one_root", "top");

    // Plain use with no placement, `id=`, or `transition=` compiles for multi-root, `if`-root, and use-root components.
    assert!(check(&[("main.pr", app("Pair(open=open)", two_roots).as_str())], "main").is_ok());
    assert!(check(&[("main.pr", app("Pair(open=open)", if_root).as_str())], "main").is_ok());
    assert!(check(&[("main.pr", app("Pair(open=open) width=120", use_one_root).as_str())], "main").is_ok());

    // Wrapping in one root makes placement, `id=`, and `transition=` valid.
    assert!(
        check(
            &[("main.pr", app("Pair(open=open) width=120 margin=8 id=\"pair\" transition=\"width 200ms linear\"", one_root).as_str())],
            "main",
        )
        .is_ok()
    );
}

/// `-primer-exit-animation=` takes the one-shot `animation` shorthand on an
/// element that can leave (`if`, `match`, or the root of a used component):
/// refuses `infinite` / `alternate` (`exit-animation.loops`), a value worked
/// out as the view runs (`exit-animation.bound`), and placement on an element
/// that can never leave (`exit-animation.place`).
#[test]
fn exit_animation_refusals_raised_and_accepted() {
    let program = |home_view: &str, extra: &str| {
        format!(
            "\
routes nav
  home \"/\"

event client started()

keyframes fade_out
  0% opacity=1
  100% opacity=0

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
  state shown = true
  state choice: option<string> = some(\"a\")
  state items = [\"a\", \"b\"]
  view
{home_view}
{extra}"
        )
    };

    // Raised: `infinite` and `alternate` (`exit-animation.loops`).
    refused(
        &program(
            "    column\n      if shown\n        text \"Bye\" -primer-exit-animation=\"fade_out 300ms infinite\"\n      button press=close\n        text \"Close\"",
            "",
        ),
        "exit-animation.loops",
        "infinite",
    );
    refused(
        &program(
            "    column\n      if shown\n        text \"Bye\" -primer-exit-animation=\"fade_out 300ms alternate\"\n      button press=close\n        text \"Close\"",
            "",
        ),
        "exit-animation.loops",
        "alternate",
    );

    // Raised: bound value worked out as the view runs (`exit-animation.bound`).
    refused(
        &program(
            "    column\n      if shown\n        text \"Bye\" -primer-exit-animation=(shown ? \"fade_out 300ms\" : \"fade_out 100ms\")\n      button press=close\n        text \"Close\"",
            "",
        ),
        "exit-animation.bound",
        "shown ? \"fade_out 300ms\" : \"fade_out 100ms\"",
    );

    // Raised: element that can never leave (`exit-animation.place`) — on a route screen
    // outside any `if`/`match`, and on a non-root element of a used component.
    refused(
        &program(
            "    column\n      text \"Always here\" -primer-exit-animation=\"fade_out 300ms\"\n      button press=close\n        text \"Close\"",
            "",
        ),
        "exit-animation.place",
        "\"fade_out 300ms\"",
    );
    refused(
        &program(
            "    column\n      if shown\n        Card()\n      button press=close\n        text \"Close\"",
            "\ncomponent Card\n  view\n    column\n      text \"Inner\" -primer-exit-animation=\"fade_out 300ms\"\n",
        ),
        "exit-animation.place",
        "\"fade_out 300ms\"",
    );

    // Accepted: inside `if`, inside `match`, on the root of a used component,
    // and on the root of a `for` row component; with duration, easing, and delay.
    clean(&[(
        "main.pr",
        &program(
            "    column\n      if shown\n        text \"Bye\" -primer-exit-animation=\"fade_out 300ms ease-in 50ms\"\n      match choice\n        case some(label)\n          text label -primer-exit-animation=\"fade_out 200ms\"\n        case none\n          text \"None\"\n      if shown\n        Badge()\n      for item in items key=item\n        Row(label=item)\n      button press=close\n        text \"Close\"",
            "\ncomponent Badge\n  view\n    box -primer-exit-animation=\"fade_out 250ms ease-out\"\n      text \"Badge\"\n\ncomponent Row\n  props\n    label: string\n  view\n    box -primer-exit-animation=\"fade_out 250ms\"\n      text label\n",
        ),
    )]);
}

#[test]
fn anchored_overlays_and_control_focus_refusals_and_precedence() {
    // 1. `overlay.anchor_value`: non-dashed or malformed anchor names refused on both `anchor=` and `overlay anchor=`.
    refused(
        &with_view("button anchor=\"info\" press=expand\n  text \"Info\""),
        "overlay.anchor_value",
        "\"info\"",
    );
    refused(
        &with_view("overlay anchor=\"info\"\n  text \"Tip\""),
        "overlay.anchor_value",
        "\"info\"",
    );
    refused(
        &with_view("overlay anchor=\"--bad name\"\n  text \"Tip\""),
        "overlay.anchor_value",
        "\"--bad name\"",
    );

    // 2. `overlay.anchor_duplicate`: two anchors with the same name in the same component scope.
    refused_nth(
        &with_view(
            "column\n  button anchor=\"--info\" press=expand\n    text \"A\"\n  button anchor=\"--info\" press=expand\n    text \"B\"",
        ),
        "overlay.anchor_duplicate",
        "\"--info\"",
        1,
    );

    // 3. `overlay.unknown_anchor`: missing anchor or anchor in another component.
    refused(
        &with_view("overlay anchor=\"--missing\"\n  text \"Tip\""),
        "overlay.unknown_anchor",
        "\"--missing\"",
    );

    // 4. `control.not_focusable`: `focus=` and `blur=` refused on built-in non-focusable view tags.
    refused(
        &with_view("box focus=expanded\n  text \"Hi\""),
        "control.not_focusable",
        "focus",
    );
    refused(
        &with_view("text \"Hi\" blur=expand"),
        "control.not_focusable",
        "blur",
    );
    refused(
        &with_view(
            "column\n  button anchor=\"--a\" press=expand\n    text \"Open\"\n  overlay anchor=\"--a\" focus=expanded\n    text \"Tip\"",
        ),
        "control.not_focusable",
        "focus",
    );

    // 5. Valid overlay + focus/blur on focusable controls compiles cleanly.
    clean(&[(
        "main.pr",
        &with_view(
            "column\n  button id=\"a\" anchor=\"--a\" press=expand focus=expanded blur=expand\n    text \"Open\"\n  if expanded\n    overlay anchor=\"--a\" placement=\"bottom-start\" offset=8 flip=true trap-focus=false dismiss=expand\n      box\n        text \"Tip\"",
        ),
    )]);
}

#[test]
fn scene3d_custom_focus_input_takes_precedence_over_control_focus() {
    // Regression for `examples/showcases/wayfarer/earth.pr:32` (`scene3d ... focus=focus` where `focus` is `Input<number>`).
    let luau = r#"
type Inputs = {
    focus: Input<number>,
}
type Events = {
    blur: Event,
}
return function(scene: Scene3D<Inputs, Events>)
    scene:emit("blur")
    return {}
end
"#;
    let main = r#"use scene3d from "nux/graphics"

routes nav
  earth "/"

event client opened()

component App
  on opened
    start

  action start
    nav = push(nav, path("earth"))

  view
    for e in stack(nav) key=e.id
      Earth

component Earth
  state focus: number = 0.5
  state blurred = false

  action on_blur
    blurred = true

  view
    scene3d "scripts/globe.luau" focus=focus blur=on_blur width=320 height=320
"#;
    clean(&[("main.pr", main), ("scripts/globe.luau", luau)]);
}

#[test]
fn named_slots_refusals_cover_all_diagnostics() {
    let shell = |body: &str| {
        format!(
            r#"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

{body}
"#
        )
    };

    // 1. `slot.twice` (named and unnamed)
    let dup_named = shell("component Card\n  slot leading\n  slot leading\n  view\n    children leading\ncomponent Home\n  view\n    Card");
    refused_nth(&dup_named, "slot.twice", "slot leading", 1);

    let dup_unnamed = shell("component Card\n  slot\n  slot\n  view\n    children\ncomponent Home\n  view\n    Card");
    refused_nth(&dup_unnamed, "slot.twice", "slot", 1);

    // 2. `slot.name_conflict` (either order)
    let conflict_prop_first = shell("component Card\n  props\n    badge: string = \"\"\n  slot badge\n  view\n    text badge\ncomponent Home\n  view\n    Card");
    refused_nth(&conflict_prop_first, "slot.name_conflict", "badge", 1);

    let conflict_slot_first = shell("component Card\n  slot badge\n  props\n    badge: string = \"\"\n  view\n    text badge\ncomponent Home\n  view\n    Card");
    refused(&conflict_slot_first, "slot.name_conflict", "badge");

    // 3. `view.children_no_slot` & `view.children_twice`
    let missing_named = shell("component Card\n  slot\n  view\n    children leading\ncomponent Home\n  view\n    Card");
    refused(&missing_named, "view.children_no_slot", "children");

    let twice_same_branch = shell("component Card\n  slot leading\n  view\n    row\n      children leading\n      children leading\ncomponent Home\n  view\n    Card");
    refused_nth(&twice_same_branch, "view.children_twice", "children leading", 1);

    let exclusive_branches = shell("component Card\n  props\n    compact: boolean = false\n  slot leading\n  view\n    if compact\n      children leading\n    else\n      row\n        children leading\ncomponent Home\n  view\n    Card\n      slot leading\n        text \"Icon\"");
    clean(&[("main.pr", &exclusive_branches)]);

    // 4. `view.slot_unknown`, `view.slot_twice`, `view.slot_outside_use`
    let unknown_use_slot = shell("component Card\n  slot leading\n  view\n    children leading\ncomponent Home\n  view\n    Card\n      slot badge\n        text \"New\"");
    refused(&unknown_use_slot, "view.slot_unknown", "badge");

    let slot_twice_use = shell("component Card\n  slot leading\n  view\n    children leading\ncomponent Home\n  view\n    Card\n      slot leading\n        text \"A\"\n      slot leading\n        text \"B\"");
    refused_nth(&slot_twice_use, "view.slot_twice", "slot leading", 2);

    let slot_outside = shell("component Home\n  view\n    column\n      slot leading\n        text \"Nope\"");
    refused(&slot_outside, "view.slot_outside_use", "slot");

    // 5. Top-down per-slot `button.unnamed` (sibling slot, fallback, override,
    //    nested fallback slots, bare & nested empty forwarding, partial sibling fill,
    //    and button inside an overridden fallback).
    let unnamed_wrong_slot = shell("component ActionCard\n  props\n    go: action\n  slot caption\n  slot hint\n  view\n    column\n      button press=go\n        children caption\n      children hint\ncomponent Home\n  state n = 0\n  action noop\n    n = n + 1\n  view\n    ActionCard(go=noop)\n      slot hint\n        text \"Helper\"");
    refused(&unnamed_wrong_slot, "button.unnamed", "ActionCard(go=noop)");

    let named_via_fallback = shell("component ActionCard\n  props\n    go: action\n  slot caption\n  view\n    button press=go\n      children caption\n        text \"Buy\"\ncomponent Home\n  state n = 0\n  action noop\n    n = n + 1\n  view\n    ActionCard(go=noop)");
    clean(&[("main.pr", &named_via_fallback)]);

    let fallback_overridden_empty = shell("component ActionCard\n  props\n    go: action\n  slot caption\n  view\n    button press=go\n      children caption\n        text \"Buy\"\ncomponent Home\n  state n = 0\n  action noop\n    n = n + 1\n  view\n    ActionCard(go=noop)\n      slot caption\n        box");
    refused(&fallback_overridden_empty, "button.unnamed", "ActionCard(go=noop)");

    let nested_fb_both_omitted = shell("component ActionCard\n  props\n    go: action\n  slot caption\n  slot alt\n  view\n    button press=go\n      children caption\n        children alt\ncomponent Home\n  state n = 0\n  action noop\n    n = n + 1\n  view\n    ActionCard(go=noop)");
    refused(&nested_fb_both_omitted, "button.unnamed", "ActionCard(go=noop)");

    let nested_fb_alt_ok = shell("component ActionCard\n  props\n    go: action\n  slot caption\n  slot alt\n  view\n    button press=go\n      children caption\n        children alt\ncomponent Home\n  state n = 0\n  action noop\n    n = n + 1\n  view\n    ActionCard(go=noop)\n      slot alt\n        text \"FallbackAlt\"");
    clean(&[("main.pr", &nested_fb_alt_ok)]);

    let nested_fwd_preserves_fb = shell("component Inner\n  props\n    go: action\n  slot caption\n  view\n    button press=go\n      children caption\n        text \"Buy\"\ncomponent Wrap\n  props\n    go: action\n  slot a\n  slot b\n  view\n    Inner(go=go)\n      slot caption\n        children a\n          children b\ncomponent Home\n  state n = 0\n  action noop\n    n = n + 1\n  view\n    Wrap(go=noop)");
    clean(&[("main.pr", &nested_fwd_preserves_fb)]);

    let sibling_partial_empty_refused = shell("component Inner\n  props\n    go: action\n  slot caption\n  view\n    button press=go\n      children caption\n        text \"Buy\"\ncomponent Wrap\n  props\n    go: action\n  slot a\n  slot b\n  view\n    Inner(go=go)\n      slot caption\n        children a\n        children b\ncomponent Home\n  state n = 0\n  action noop\n    n = n + 1\n  view\n    Wrap(go=noop)\n      slot a\n        box");
    refused(&sibling_partial_empty_refused, "button.unnamed", "Wrap(go=noop)");

    let button_in_overridden_fb_ok = shell("component Card\n  props\n    go: action\n  slot alt\n  slot caption\n  slot backup\n  view\n    children alt\n      button press=go\n        children caption\n          children backup\ncomponent Home\n  state n = 0\n  action noop\n    n = n + 1\n  view\n    Card(go=noop)\n      slot alt\n        text \"Replaced\"");
    clean(&[("main.pr", &button_in_overridden_fb_ok)]);

    // Nested slotted component calling another slotted button directly (without
    // forwarding its own slot) must blame the inner use site, not the outer one.
    let inner_non_forwarded_blame = shell("component IconBtn\n  props\n    go: action\n  slot\n  view\n    button press=go\n      children\ncomponent Card\n  props\n    go: action\n  slot header\n  view\n    column\n      children header\n      IconBtn(go=go)\n        box\ncomponent Home\n  state n = 0\n  action noop\n    n = n + 1\n  view\n    Card(go=noop)\n      slot header\n        text \"Title\"");
    refused(&inner_non_forwarded_blame, "button.unnamed", "IconBtn(go=go)");

    // 6. Per-slot `for.in_stack` (including through forwarded fallback)
    let stack_named_column_default_ok = shell("component SplitLayout\n  slot\n  slot overlay\n  view\n    column\n      stack\n        children overlay\n      column\n        children\ncomponent Home\n  state items: string[] = [\"a\", \"b\"]\n  view\n    SplitLayout\n      for item in items key=item\n        text item");
    clean(&[("main.pr", &stack_named_column_default_ok)]);

    let stack_named_for_refused = shell("component SplitLayout\n  slot\n  slot overlay\n  view\n    column\n      stack\n        children overlay\n      column\n        children\ncomponent Home\n  state items: string[] = [\"a\", \"b\"]\n  view\n    SplitLayout\n      slot overlay\n        for item in items key=item\n          text item");
    refused(&stack_named_for_refused, "for.in_stack", "for item");

    let fwd_fallback_for_in_stack = shell("component InnerStack\n  slot overlay\n  view\n    stack\n      children overlay\ncomponent OuterWrap\n  slot content\n  state items: string[] = [\"a\", \"b\"]\n  view\n    InnerStack\n      slot overlay\n        children content\n          for item in items key=item\n            text item\ncomponent Home\n  view\n    OuterWrap");
    refused(&fwd_fallback_for_in_stack, "for.in_stack", "for item");

    // 7. `transferable.slot`
    let xfer_named = shell("component Card transferable\n  slot badge\n  view\n    column\n      children badge\ncomponent Home\n  view\n    Card");
    refused(&xfer_named, "transferable.slot", "slot badge");

    let xfer_fallback = shell("component Card transferable\n  slot\n  view\n    column\n      children\n        text \"Fallback\"\ncomponent Home\n  view\n    Card");
    refused(&xfer_fallback, "transferable.slot", "children");

    let xfer_forward_enhanced = shell("component Inner\n  slot\n  view\n    column\n      children\n        text \"FB\"\ncomponent Outer transferable\n  slot\n  view\n    Inner\n      children\ncomponent Home\n  view\n    Outer");
    refused_nth(&xfer_forward_enhanced, "transferable.slot", "Inner", 1);

    // 8. Codex R1 regressions:
    //    (a) Scroll timeline inside a removable fallback cannot be referenced outside it.
    let fb_scroll_orphan = shell("keyframes fade\n  0% opacity=0\n  100% opacity=1\ncomponent Card\n  slot lead\n  view\n    column\n      children lead\n        scroll scroll-timeline=\"--info y\"\n          text \"DefaultScroll\"\n      box animation=\"fade 1s linear\" animation-timeline=\"--info\"\ncomponent Home\n  view\n    Card\n      slot lead\n        text \"Override\"");
    refused(&fb_scroll_orphan, "animation-timeline.unknown", "\"--info\"");

    //    (b) Conditional forwarding `if show { children label }` with `label` omitted
    //        leaves the inner fallback text intact for `button.unnamed`.
    let cond_fwd_btn_ok = shell("component Inner\n  props\n    go: action\n  slot caption\n  view\n    button press=go\n      children caption\n        text \"FallbackBtn\"\ncomponent Wrap\n  props\n    go: action\n    show: boolean = true\n  slot label\n  view\n    Inner(go=go)\n      slot caption\n        if show\n          children label\ncomponent Home\n  state n = 0\n  action noop\n    n = n + 1\n  view\n    Wrap(go=noop)");
    clean(&[("main.pr", &cond_fwd_btn_ok)]);

    //    (c) Overridden nested fallback slot cannot supply a button's accessible name.
    let overridden_nested_slot_unnamed = shell("component Card\n  slot lead\n  slot backup\n  view\n    children lead\n      children backup\ncomponent ActionBtn\n  props\n    go: action\n  slot\n  view\n    button press=go\n      children\ncomponent Home\n  state n = 0\n  action noop\n    n = n + 1\n  view\n    ActionBtn(go=noop)\n      Card\n        slot lead\n          box\n        slot backup\n          text \"NeverMounted\"");
    refused(&overridden_nested_slot_unnamed, "button.unnamed", "ActionBtn(go=noop)");

    //    (d) `Card` inside caller's `stack` allows a `for` inside `slot leading`
    //        when `Card` renders `children leading` inside a `column`.
    let card_in_stack_col_slot_ok = shell("component Card\n  slot leading\n  view\n    column\n      children leading\ncomponent Home\n  state items: string[] = [\"a\", \"b\"]\n  view\n    stack\n      Card\n        slot leading\n          for item in items key=item\n            text item");
    clean(&[("main.pr", &card_in_stack_col_slot_ok)]);

    //    (e) Exit animation eligibility is tracked per-slot, not per-component.
    let exit_anim_sibling_slot_refused = shell("keyframes out\n  0% opacity=1\n  100% opacity=0\ncomponent Card\n  props\n    show: boolean = true\n  slot lead\n  slot badge\n  view\n    column\n      children lead\n      if show\n        children badge\ncomponent Home\n  view\n    Card\n      slot lead\n        box -primer-exit-animation=\"out 200ms ease\"");
    refused(&exit_anim_sibling_slot_refused, "exit-animation.place", "\"out 200ms ease\"");

    // 9. Codex R2 regressions:
    //    (a) Root-level slot forwarding through `stack -> Wrapper -> Card -> children lead`
    //        (with no intervening layout element) refuses top-level `for` with `for.in_stack`.
    let root_fwd_stack_for = shell("component Card\n  slot lead\n  view\n    children lead\ncomponent Wrapper\n  slot lead\n  view\n    Card\n      slot lead\n        children lead\ncomponent Home\n  state items: string[] = [\"a\", \"b\"]\n  view\n    stack\n      Wrapper\n        slot lead\n          for item in items key=item\n            text item");
    refused(&root_fwd_stack_for, "for.in_stack", "for item");

    //    (b) Duplicate `scroll-timeline` names across sibling fallbacks sharing a board
    //        refuse with `scroll-timeline.value`.
    let dup_sibling_fb_timeline = shell("component Card\n  slot a\n  slot b\n  view\n    column\n      children a\n        scroll scroll-timeline=\"--info y\"\n          text \"A\"\n      children b\n        scroll scroll-timeline=\"--info y\"\n          text \"B\"\ncomponent Home\n  view\n    Card");
    refused_nth(&dup_sibling_fb_timeline, "scroll-timeline.value", "\"--info y\"", 1);

    // 10. Codex R3 regressions (top-down unified `for.in_stack`):
    //    (a) Overridden fallback slot (`backup` under filled `content`) does NOT inherit stack context.
    let overridden_fb_stack_ok = shell("component Card\n  slot content\n  slot backup\n  view\n    children content\n      children backup\ncomponent Wrapper\n  slot backup\n  view\n    Card\n      slot content\n        box\n      slot backup\n        children backup\ncomponent Home\n  state items: string[] = [\"a\", \"b\"]\n  view\n    stack\n      Wrapper\n        slot backup\n          for item in items key=item\n            text item");
    clean(&[("main.pr", &overridden_fb_stack_ok)]);

    //    (b) Receiver-owned stack (`StackBox` -> `stack` -> `children body`) propagates into
    //        nested slotted `Card` rendering `children lead` at its root.
    let receiver_stack_into_nested_card = shell("component Card\n  slot lead\n  view\n    children lead\ncomponent StackBox\n  slot body\n  view\n    stack\n      children body\ncomponent Home\n  state items: string[] = [\"a\", \"b\"]\n  view\n    StackBox\n      slot body\n        Card\n          slot lead\n            for item in items key=item\n              text item");
    refused(&receiver_stack_into_nested_card, "for.in_stack", "for item");

    //    (c) Nested root uses (`Wrapper` -> `Card` -> `Card` -> `children lead`) propagate stack context.
    let nested_root_uses_stack = shell("component Card\n  slot lead\n  view\n    children lead\ncomponent Wrapper\n  slot lead\n  view\n    Card\n      slot lead\n        Card\n          slot lead\n            children lead\ncomponent Home\n  state items: string[] = [\"a\", \"b\"]\n  view\n    stack\n      Wrapper\n        slot lead\n          for item in items key=item\n            text item");
    refused(&nested_root_uses_stack, "for.in_stack", "for item");

    // 11. Codex R4 regressions:
    //    (a) Slotted route component `Home` still has inner `button.unnamed` and `for.in_stack` checked.
    let slotted_route_home_btn = shell("component IconBtn\n  props\n    go: action\n  slot\n  view\n    button press=go\n      children\ncomponent Home\n  slot unused_title\n  state n = 0\n  action noop\n    n = n + 1\n  view\n    IconBtn(go=noop)\n      box");
    refused(&slotted_route_home_btn, "button.unnamed", "IconBtn(go=noop)");

    //    (b) Guarded + fallback root-forwarding chain does not exhaust component depth before reaching `for`.
    let guarded_deep_fwd_stack = shell("component L3\n  slot a\n  slot b\n  view\n    if true\n      children a\n        children b\ncomponent L2\n  slot b\n  view\n    if true\n      L3\n        slot b\n          children b\ncomponent L1\n  slot b\n  view\n    if true\n      L2\n        slot b\n          children b\ncomponent Home\n  state items: string[] = [\"a\", \"b\"]\n  view\n    stack\n      L1\n        slot b\n          for item in items key=item\n            text item");
    refused(&guarded_deep_fwd_stack, "for.in_stack", "for item");
}

#[test]
fn has_slot_refusals_and_concrete_checks() {
    let shell = |body: &str| {
        format!(
            "routes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Home\n\n{body}\n"
        )
    };

    // 1. `has_slot()` on component without unnamed default `slot` -> view.slot_unknown
    let unknown_default = shell("component Card\n  slot lead\n  view\n    if has_slot()\n      text \"Bad\"\n    else\n      children lead\ncomponent Home\n  view\n    Card");
    refused(&unknown_default, "view.slot_unknown", "has_slot()");

    // 2. `has_slot(missing)` on component without `slot missing` -> view.slot_unknown
    let unknown_named = shell("component Card\n  slot lead\n  view\n    if has_slot(missing)\n      text \"Bad\"\n    else\n      children lead\ncomponent Home\n  view\n    Card");
    refused(&unknown_named, "view.slot_unknown", "missing");

    // 3. `has_slot` outside a component -> syntax.expected
    let outside_comp = shell("fn bad(): boolean = has_slot()\ncomponent Home\n  view\n    text \"Hi\"");
    refused(&outside_comp, "syntax.expected", "has_slot()");

    // 4. `has_slot("lead")` string literal instead of identifier -> syntax.expected
    let bad_arg = shell("component Card\n  slot lead\n  view\n    if has_slot(\"lead\")\n      children lead\n    else\n      text \"None\"\ncomponent Home\n  view\n    Card");
    refused(&bad_arg, "syntax.expected", "has_slot(\"lead\")");

    // 5. `has_slot` on a `transferable` component -> transferable.slot
    let transferable_has_slot = shell("component Card transferable\n  slot\n  view\n    column\n      if has_slot()\n        children\ncomponent Home\n  view\n    Card\n      text \"Hi\"");
    refused(&transferable_has_slot, "transferable.slot", "has_slot()");

    // 6. `transferable` wrapper forwarding `children` into a receiver using `has_slot()` -> transferable.slot
    let transferable_fwd_has_slot = shell("component Outer transferable\n  slot\n  view\n    Inner\n      children\ncomponent Inner\n  slot\n  view\n    column\n      if has_slot()\n        children\ncomponent Home\n  view\n    Outer\n      text \"Hi\"");
    refused(&transferable_fwd_has_slot, "transferable.slot", "Inner");

    // 7. `button.unnamed`: `if has_slot(icon)` pruning fallback text branch catches unnamed icon-only button,
    //    while omitting `slot icon` keeps fallback text and passes.
    let btn_pruned_unnamed = shell("component ActionBtn\n  props\n    go: action\n  slot icon\n  view\n    button press=go\n      if has_slot(icon)\n        children icon\n      else\n        text \"Fallback\"\ncomponent Home\n  state n = 0\n  action noop\n    n = n + 1\n  view\n    ActionBtn(go=noop)\n      slot icon\n        box");
    refused(&btn_pruned_unnamed, "button.unnamed", "ActionBtn(go=noop)");

    let btn_pruned_no_children_placeholder = shell("component ActionBtn\n  props\n    go: action\n  slot icon\n  view\n    button press=go\n      if has_slot(icon)\n        box\n      else\n        text \"Fallback\"\ncomponent Home\n  state n = 0\n  action noop\n    n = n + 1\n  view\n    ActionBtn(go=noop)\n      slot icon\n        text \"Not rendered in button\"");
    refused(&btn_pruned_no_children_placeholder, "button.unnamed", "ActionBtn(go=noop)");

    let btn_fallback_named_ok = shell("component ActionBtn\n  props\n    go: action\n  slot icon\n  view\n    button press=go\n      if has_slot(icon)\n        children icon\n      else\n        text \"Fallback\"\ncomponent Home\n  state n = 0\n  action noop\n    n = n + 1\n  view\n    ActionBtn(go=noop)");
    let ok_files = [("main.pr", btn_fallback_named_ok.as_str())];
    assert!(
        primer_compile::check(&ok_files, "main").is_ok(),
        "button named by surviving else branch of `if has_slot(icon)` must pass"
    );

    // 8. `for.in_stack`: dead `if has_slot(a)` branch containing `children body` with `for` is allowed;
    //    live `if has_slot(a)` branch is refused with `for.in_stack`.
    let stack_dead_has_slot_ok = shell("component Wrapper\n  slot a\n  slot body\n  view\n    if has_slot(a)\n      children body\n    else\n      text \"Static\"\ncomponent Home\n  state items: string[] = [\"x\"]\n  view\n    stack\n      Wrapper\n        slot body\n          for item in items key=item\n            text item");
    let ok_stack = [("main.pr", stack_dead_has_slot_ok.as_str())];
    if let Err(err) = primer_compile::check(&ok_stack, "main") {
        panic!("dead `if has_slot(a)` branch containing `for` inside stack must pass:\n{}", err.text(&ok_stack));
    }

    let stack_live_has_slot_bad = shell("component Wrapper\n  slot a\n  slot body\n  view\n    if has_slot(a)\n      children body\n    else\n      text \"Static\"\ncomponent Home\n  state items: string[] = [\"x\"]\n  view\n    stack\n      Wrapper\n        slot a\n          text \"Trigger\"\n        slot body\n          for item in items key=item\n            text item");
    refused(&stack_live_has_slot_bad, "for.in_stack", "for item");

    // 9. `exit-animation.place`: compile-time-only `if has_slot(badge)` inside a container cannot exit at runtime.
    let exit_in_has_slot = shell("keyframes fade_out\n  0% opacity=1\n  100% opacity=0\ncomponent Card\n  slot badge\n  view\n    column\n      if has_slot(badge)\n        box -primer-exit-animation=\"fade_out 300ms ease-out\"\n          children badge\ncomponent Home\n  view\n    Card\n      slot badge\n        text \"Pro\"");
    refused(&exit_in_has_slot, "exit-animation.place", "\"fade_out 300ms ease-out\"");

    // 10. Codex R1 regressions:
    //    (a) Value `match has_slot(a) ? "show" : "hide"` prunes dead cases for `for.in_stack` and `button.unnamed`.
    let match_dead_for_ok = shell("component Wrapper\n  slot a\n  slot body\n  view\n    match has_slot(a) ? \"show\" : \"hide\"\n      case \"show\"\n        children body\n      case \"hide\"\n        text \"Static\"\n      case _\n        text \"Other\"\ncomponent Home\n  state items: string[] = [\"x\"]\n  view\n    stack\n      Wrapper\n        slot body\n          for item in items key=item\n            text item");
    let ok_match_for = [("main.pr", match_dead_for_ok.as_str())];
    if let Err(err) = primer_compile::check(&ok_match_for, "main") {
        panic!("dead match arm containing `for` inside stack must pass:\n{}", err.text(&ok_match_for));
    }

    let match_live_btn_unnamed = shell("component ActionBtn\n  props\n    go: action\n  slot icon\n  view\n    button press=go\n      match has_slot(icon) ? \"icon\" : \"text\"\n        case \"icon\"\n          box\n        case \"text\"\n          text \"Fallback\"\n        case _\n          text \"Other\"\ncomponent Home\n  state n = 0\n  action noop\n    n = n + 1\n  view\n    ActionBtn(go=noop)\n      slot icon\n        text \"Unused\"");
    refused(&match_live_btn_unnamed, "button.unnamed", "ActionBtn(go=noop)");

    //    (b) Slot-dependent text/label folding to empty string triggers `button.unnamed`.
    let blank_folded_text_btn = shell("component ActionBtn\n  props\n    go: action\n  slot badge\n  view\n    button press=go\n      text (has_slot(badge) ? \"\" : \"Fallback\")\ncomponent Home\n  state n = 0\n  action noop\n    n = n + 1\n  view\n    ActionBtn(go=noop)\n      slot badge\n        text \"Unused\"");
    refused(&blank_folded_text_btn, "button.unnamed", "ActionBtn(go=noop)");

    let blank_folded_label_btn = shell("component ActionBtn\n  props\n    go: action\n  slot badge\n  view\n    button label=(has_slot(badge) ? \"\" : \"Fallback\") press=go\n      box\ncomponent Home\n  state n = 0\n  action noop\n    n = n + 1\n  view\n    ActionBtn(go=noop)\n      slot badge\n        text \"Unused\"");
    refused(&blank_folded_label_btn, "button.unnamed", "ActionBtn(go=noop)");

    let non_blank_folded_text_ok = shell("component ActionBtn\n  props\n    go: action\n  slot badge\n  view\n    button press=go\n      text (has_slot(badge) ? \"\" : \"Fallback\")\ncomponent Home\n  state n = 0\n  action noop\n    n = n + 1\n  view\n    ActionBtn(go=noop)");
    let ok_non_blank = [("main.pr", non_blank_folded_text_ok.as_str())];
    assert!(
        primer_compile::check(&ok_non_blank, "main").is_ok(),
        "button whose folded text stays non-empty must pass"
    );

    //    (c) Routed slotted page (`Home` declaring `slot badge`) is validated with concrete empty slots.
    let routed_slotted_btn_unnamed = shell("component Home\n  slot badge\n  state n = 0\n  action noop\n    n = n + 1\n  view\n    button press=noop\n      if not has_slot(badge)\n        box\n      else\n        text \"Fallback\"");
    refused(&routed_slotted_btn_unnamed, "button.unnamed", "button");
}

#[test]
fn instance_overrides_refuse_invalid_targets_properties_animations_and_dynamic_content() {
    let shell = |body: &str| {
        format!(
            "routes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Home\n\n{body}\n"
        )
    };

    // 1. override.target_missing (top-level id, dotted path, non-use intermediate, multi-root "root")
    refused(
        &shell("component Card\n  view\n    box id=\"title\"\n      text \"Hi\"\ncomponent Home\n  view\n    Card\n      override \"missing\"\n        opacity=0.5"),
        "override.target_missing",
        "\"missing\"",
    );
    refused(
        &shell("component Card\n  view\n    box id=\"wrap\"\n      text \"Hi\" id=\"t\"\ncomponent Home\n  view\n    Card\n      override \"wrap.t\"\n        color=#FFFFFF"),
        "override.target_missing",
        "\"wrap.t\"",
    );
    refused(
        &shell("component Multi\n  view\n    text \"A\"\n    text \"B\"\ncomponent Home\n  view\n    Multi\n      override \"root\"\n        opacity=0.5"),
        "override.target_missing",
        "\"root\"",
    );

    // 2. override.target_ambiguous (inside `for` loop)
    refused(
        &shell("component Row\n  props\n    label: string\n  view\n    text label id=\"item\"\ncomponent List\n  view\n    column\n      for label in [\"One\", \"Two\"] key=label\n        Row(label=label) id=\"row\"\ncomponent Home\n  view\n    List\n      override \"row.item\"\n        color=#16A34A"),
        "override.target_ambiguous",
        "\"row.item\"",
    );

    // 3. override.outside_use (inside tag and on router stack row)
    refused(
        &shell("component Home\n  view\n    column\n      override \"x\"\n        opacity=0.5"),
        "override.outside_use",
        "override",
    );

    // 4. override.twice (duplicate target block, and inline root + override "root")
    refused_nth(
        &shell("component Card\n  view\n    box id=\"badge\"\n      text \"Pro\"\ncomponent Home\n  view\n    Card\n      override \"badge\"\n        opacity=0.5\n      override \"badge\"\n        background-color=#16A34A"),
        "override.twice",
        "override \"badge\"",
        1,
    );
    refused(
        &shell("component Card\n  view\n    box\n      text \"Pro\"\ncomponent Home\n  view\n    Card background-color=#111111\n      override \"root\"\n        opacity=0.5"),
        "override.twice",
        "override \"root\"",
    );

    // 5. override.property_invalid (structural attrs, transition, font on non-text, press collision, wrong content tag)
    refused(
        &shell("component Card\n  view\n    box id=\"badge\"\n      text \"Pro\"\ncomponent Home\n  view\n    Card\n      override \"badge\"\n        role=\"button\""),
        "override.property_invalid",
        "role",
    );
    refused(
        &shell("component Card\n  view\n    box id=\"badge\"\n      text \"Pro\"\ncomponent Home\n  view\n    Card\n      override \"badge\"\n        font-style=\"italic\""),
        "override.property_invalid",
        "font-style",
    );
    refused_nth(
        &shell("component Card\n  props\n    on_tap: action\n  view\n    button press=on_tap\n      text \"Go\"\ncomponent Home\n  state n = 0\n  action a\n    n = n + 1\n  action pick_alt\n    n = n + 2\n  view\n    Card(on_tap=a) press=pick_alt"),
        "override.property_invalid",
        "pick_alt",
        1,
    );
    refused(
        &shell("component Card\n  view\n    box id=\"badge\"\n      text \"Pro\"\ncomponent Home\n  view\n    Card\n      override \"badge\"\n        text \"Wrong\""),
        "override.property_invalid",
        "text \"Wrong\"",
    );

    // 6. override.animated (keyframes animation & heading/animator writer on target property)
    refused(
        &shell("keyframes pulse\n  from\n    opacity=0.4\n  to\n    opacity=1\ncomponent Card\n  view\n    box id=\"badge\" animation=\"pulse 1s infinite\"\n      text \"Pro\"\ncomponent Home\n  view\n    Card\n      override \"badge\"\n        opacity=0.5"),
        "override.animated",
        "opacity=0.5",
    );
    refused(
        &shell("keyframes fade\n  \"badge\"\n    from\n      background-color=#111111\n    to\n      background-color=#222222\ncomponent Card\n  view\n    column animation=\"fade 1s infinite\"\n      box id=\"badge\"\n        text \"Pro\"\ncomponent Home\n  view\n    Card\n      override \"badge\"\n        background-color=#16A34A"),
        "override.animated",
        "background-color=#16A34A",
    );

    // 7. override.dynamic_content (prop-driven text, dynamic expr in override child)
    refused(
        &shell("component Card\n  props\n    title: string\n  view\n    text title id=\"title\"\ncomponent Home\n  view\n    Card(title=\"Annual\")\n      override \"title\"\n        text \"Best value\""),
        "override.dynamic_content",
        "text \"Best value\"",
    );
    refused(
        &shell("component Card\n  view\n    text \"Static\" id=\"title\"\ncomponent Home\n  state label = \"Dyn\"\n  view\n    Card\n      override \"title\"\n        text label"),
        "override.dynamic_content",
        "text label",
    );

    // 8. transferable component refuses overrides (`transferable.slot`)
    refused_nth(
        &shell("component Card transferable\n  view\n    box id=\"badge\"\n      text \"Pro\"\ncomponent Home\n  view\n    Card\n      override \"badge\"\n        background-color=#16A34A"),
        "transferable.slot",
        "\"badge\"",
        1,
    );

    // 9. view.use_one_root on inline root look override for multi-root component
    refused(
        &shell("component Multi\n  view\n    text \"A\"\n    text \"B\"\ncomponent Home\n  view\n    Multi opacity=0.5"),
        "view.use_one_root",
        "opacity",
    );

    // 10. Declared prop takes precedence over root look / press attribute on use line
    let prop_wins = shell("component Chip\n  props\n    opacity: number\n    press: action\n  view\n    button press=press opacity=opacity\n      text \"Chip\"\ncomponent Home\n  state n = 0\n  action hit\n    n = n + 1\n  view\n    Chip(opacity=0.8, press=hit)");
    clean(&[("main.pr", &prop_wins)]);

    // 11. Round 1 regressions:
    // (a) Wrapper press collision (`Wrap` root `Card press=inside` + caller `Wrap press=outside`)
    refused_nth(
        &shell("component Card\n  view\n    box\n      text \"Hi\"\ncomponent Wrap\n  state a = 0\n  action inside\n    a = a + 1\n  view\n    Card press=inside\ncomponent Home\n  state b = 0\n  action outside\n    b = b + 1\n  view\n    Wrap press=outside"),
        "override.property_invalid",
        "outside",
        1,
    );
    // (b) Root alias collision (`Card` root has `id="card_root"`, caller writes both inline root and `override "card_root"`)
    refused_nth(
        &shell("component Card\n  view\n    box id=\"card_root\"\n      text \"Hi\"\ncomponent Home\n  state n = 0\n  action hit_a\n    n = n + 1\n  action hit_b\n    n = n + 2\n  view\n    Card press=hit_a\n      override \"card_root\"\n        press=hit_b"),
        "override.twice",
        "\"card_root\"",
        1,
    );
    // (c) Nested input inside pressed override target -> `input.in_button` (both direct and via slot)
    refused_nth(
        &shell("component Card\n  state v = \"\"\n  action set_v(s: string)\n    v = s\n  view\n    box\n      input value=v change=set_v label=\"Name\" placeholder=\"Name\"\ncomponent Home\n  state n = 0\n  action submit_card\n    n = n + 1\n  view\n    Card press=submit_card"),
        "input.in_button",
        "submit_card",
        1,
    );
    refused_nth(
        &shell("component Card\n  slot\n  view\n    box\n      children\ncomponent Home\n  state v = \"\"\n  state n = 0\n  action set_v(s: string)\n    v = s\n  action submit_slot\n    n = n + 1\n  view\n    Card press=submit_slot\n      input value=v change=set_v label=\"Name\" placeholder=\"Name\""),
        "input.in_button",
        "submit_slot",
        1,
    );
    // (d) All text-only look properties rejected at check time (`font-size` on non-text `box`)
    refused(
        &shell("component Card\n  view\n    box id=\"badge\"\n      text \"Pro\"\ncomponent Home\n  view\n    Card\n      override \"badge\"\n        font-size=20"),
        "override.property_invalid",
        "font-size",
    );
    // (e) Independent animated border property does NOT falsely reject unrelated border override
    clean(&[(
        "main.pr",
        &shell("keyframes pulse\n  from\n    border-top-width=1\n  to\n    border-top-width=4\ncomponent Card\n  view\n    box id=\"badge\" border-top-width=2 border-top-style=\"solid\" border-top-color=#111111 animation=\"pulse 1s infinite\"\n      text \"Pro\"\ncomponent Home\n  view\n    Card\n      override \"badge\"\n        border-left-color=#16A34A"),
    )]);
    // (f) Root ID inside a `stack` preserves `parent_is_stack` consistently with `override "root"`
    clean(&[(
        "main.pr",
        &shell("component Card\n  view\n    box id=\"target\"\n      text \"Hi\"\ncomponent Home\n  view\n    stack\n      Card\n        override \"target\"\n          top=10"),
    )]);
    // (g) Dynamic symbol size override fails check with `symbol.size`
    {
        let src = shell("component IconCard\n  view\n    symbol \"lucide:star\" id=\"icon\" width=24 height=24\ncomponent Home\n  state big = false\n  view\n    IconCard\n      override \"icon\"\n        width=(big ? 48 : 24)");
        let drawings = [primer_compile::Drawing {
            set: "lucide",
            name: "star",
            width: 24.0,
            height: 24.0,
            body: r#"<path fill="none" stroke="currentColor" stroke-width="2" d="M12 2l3 7h7l-5.5 4.5L18 21l-6-4-6 4 1.5-7.5L2 9h7z"/>"#,
        }];
        let refusals = primer_compile::check_in(&[("main.pr", &src)], &[], &drawings, "main")
            .err()
            .map(|r| r.refusals)
            .unwrap_or_default();
        assert_eq!(refusals.len(), 1, "expected 1 symbol.size refusal, got: {refusals:#?}");
        assert_eq!(refusals[0].id, "symbol.size");
    }

    // 12. Round 2 regressions:
    // (a) Separate instances (`Item id="left"` and `Item id="right"`) do NOT collide with `override.twice`
    clean(&[(
        "main.pr",
        &shell("component Item\n  view\n    text \"Hi\" id=\"title\"\ncomponent Pair\n  view\n    row\n      Item id=\"left\"\n      Item id=\"right\"\ncomponent Home\n  view\n    Pair\n      override \"left.title\"\n        text \"Left\"\n      override \"right.title\"\n        text \"Right\""),
    )]);
    // (b) Press alias through component-use root (`Wrap` root `Card id="inner"`, `Mid` overrides `"inner"` press, `Home` adds inline root press)
    refused_nth(
        &shell("component Card\n  view\n    box\n      text \"Hi\"\ncomponent Wrap\n  view\n    Card id=\"inner\"\ncomponent Mid\n  state a = 0\n  action mid_hit\n    a = a + 1\n  view\n    Wrap\n      override \"inner\"\n        press=mid_hit\ncomponent Home\n  state b = 0\n  action outer_hit\n    b = b + 1\n  view\n    Mid press=outer_hit"),
        "override.property_invalid",
        "outer_hit",
        1,
    );
    // (c) Wrapper whose root is a slotted `Card` holding an `input` refuses `Wrap press=hit` with `input.in_button`
    refused_nth(
        &shell("component Card\n  slot\n  view\n    box\n      children\ncomponent Wrap\n  state v = \"\"\n  action set_v(s: string)\n    v = s\n  view\n    Card\n      input value=v change=set_v label=\"Name\"\ncomponent Home\n  state n = 0\n  action hit\n    n = n + 1\n  view\n    Wrap press=hit"),
        "input.in_button",
        "hit",
        1,
    );
    // (d) Folded-away `has_slot(extra)` branch holding an `input` is excluded when `extra` is unfilled
    clean(&[(
        "main.pr",
        &shell("component Card\n  slot extra\n  state v = \"\"\n  action set_v(s: string)\n    v = s\n  view\n    box\n      if has_slot(extra)\n        input value=v change=set_v label=\"Extra\"\n      else\n        text \"Plain\"\ncomponent Home\n  state n = 0\n  action hit\n    n = n + 1\n  view\n    Card press=hit"),
    )]);
    // (e) Setting `border-top-style="none"` when `border-top-width` is animated refuses with `override.animated`;
    //     setting unrelated `border-left-style="none"` is allowed.
    refused_nth(
        &shell("keyframes pulse\n  from\n    border-top-width=1\n  to\n    border-top-width=4\ncomponent Card\n  view\n    box id=\"badge\" border-top-width=2 border-top-style=\"solid\" border-top-color=#111111 animation=\"pulse 1s infinite\"\n      text \"Pro\"\ncomponent Home\n  view\n    Card\n      override \"badge\"\n        border-top-style=\"none\""),
        "override.animated",
        "border-top-style",
        1,
    );
    clean(&[(
        "main.pr",
        &shell("keyframes pulse\n  from\n    border-top-width=1\n  to\n    border-top-width=4\ncomponent Card\n  view\n    box id=\"badge\" border-top-width=2 border-top-style=\"solid\" border-top-color=#111111 animation=\"pulse 1s infinite\"\n      text \"Pro\"\ncomponent Home\n  view\n    Card\n      override \"badge\"\n        border-left-style=\"none\""),
    )]);

    // 13. Round 3 regressions:
    // (a) Wrapper passing `if has_slot(extra) { text "X" }` into `Card press=hit` where `Card`'s
    //     `else` arm holds an `input`: unknown slot condition MUST NOT hide `input.in_button`.
    refused_nth(
        &shell("component Card\n  slot\n  state v = \"\"\n  action set_v(s: string)\n    v = s\n  view\n    box\n      if has_slot()\n        children\n      else\n        input value=v change=set_v label=\"Name\"\ncomponent Wrap\n  slot extra\n  state n = 0\n  action hit\n    n = n + 1\n  view\n    Card press=hit\n      if has_slot(extra)\n        text \"Filled\"\ncomponent Home\n  view\n    Wrap"),
        "input.in_button",
        "hit",
        1,
    );
    // (b) Combined `Para font-family="Brand"` + `override "label" { font-weight=700 }` enforces `asset.too_large`
    //     on the combined 33.5 MB Brand bold face.
    {
        let src = shell("font \"Brand\"\n  400 = \"assets/brand-regular.ttf\"\n  700 = \"assets/brand-bold.ttf\"\ncomponent Para\n  view\n    text font-size=16\n      text \"Lead \"\n      text \"Label\" id=\"label\"\ncomponent Home\n  view\n    Para font-family=\"Brand\"\n      override \"label\"\n        font-weight=700");
        let assets = [
            primer_compile::Asset { path: "assets/brand-regular.ttf", kind: primer_compile::AssetKind::Font, bytes: 1024 },
            primer_compile::Asset { path: "assets/brand-bold.ttf", kind: primer_compile::AssetKind::Font, bytes: 33_554_433 },
        ];
        let refusals = primer_compile::check_in(&[("main.pr", &src)], &assets, &[], "main")
            .err()
            .map(|r| r.refusals)
            .unwrap_or_default();
        assert_eq!(refusals.len(), 1, "expected 1 asset.too_large refusal, got: {refusals:#?}");
        assert_eq!(refusals[0].id, "asset.too_large");
    }
    // (c) Enter animation keying `border-top-width` refuses `border-top-style="none"` override.
    refused_nth(
        &shell("keyframes pulse\n  from\n    border-top-width=1\n  to\n    border-top-width=4\ncomponent Card\n  view\n    box id=\"badge\" border-top-width=2 border-top-style=\"solid\" border-top-color=#111111 -primer-enter-animation=\"pulse 1s\"\n      text \"Pro\"\ncomponent Home\n  view\n    Card\n      override \"badge\"\n        border-top-style=\"none\""),
        "override.animated",
        "border-top-style",
        1,
    );
    // (d) Nested same-component slot fill (`Wrap` renders `Card { Card { input } }`) detects `input.in_button`
    //     instead of misclassifying the inner `Card` as a recursive use.
    refused_nth(
        &shell("component Card\n  slot\n  view\n    box\n      children\ncomponent Wrap\n  state v = \"\"\n  action set_v(s: string)\n    v = s\n  view\n    Card\n      Card\n        input value=v change=set_v label=\"Nested\"\ncomponent Home\n  state n = 0\n  action hit\n    n = n + 1\n  view\n    Wrap press=hit"),
        "input.in_button",
        "hit",
        1,
    );

    // 14. Round 4 regressions:
    // (a) Wrapper `Wrap` sets `override "label" { font-weight=700 }` on `Para`, outer sets `Wrap font-family="Brand"`:
    //     oversized Brand 700 face MUST be caught (`asset.too_large`).
    {
        let src = shell("font \"Brand\"\n  400 = \"assets/brand-regular.ttf\"\n  700 = \"assets/brand-bold.ttf\"\ncomponent Para\n  view\n    text font-size=16\n      text \"Lead \"\n      text \"Label\" id=\"label\"\ncomponent Wrap\n  view\n    Para\n      override \"label\"\n        font-weight=700\ncomponent Home\n  view\n    Wrap font-family=\"Brand\"");
        let assets = [
            primer_compile::Asset { path: "assets/brand-regular.ttf", kind: primer_compile::AssetKind::Font, bytes: 1024 },
            primer_compile::Asset { path: "assets/brand-bold.ttf", kind: primer_compile::AssetKind::Font, bytes: 33_554_433 },
        ];
        let refusals = primer_compile::check_in(&[("main.pr", &src)], &assets, &[], "main")
            .err()
            .map(|r| r.refusals)
            .unwrap_or_default();
        assert_eq!(refusals.len(), 1, "expected 1 asset.too_large refusal for wrapper+outer combo, got: {refusals:#?}");
        assert_eq!(refusals[0].id, "asset.too_large");
    }
    // (b) Partial run class `class=(bold ? Bold : Dim)` (Bold=700, Dim=color-only) under `Para font-family="Brand" font-weight=400`:
    //     Bold branch still reaches oversized Brand 700 face (`asset.too_large`).
    {
        let src = shell("font \"Brand\"\n  400 = \"assets/brand-regular.ttf\"\n  700 = \"assets/brand-bold.ttf\"\nstyle Bold\n  font-weight=700\nstyle Dim\n  color=#666666\ncomponent Para\n  props\n    bold: boolean\n  view\n    text font-size=16\n      text \"Run\" class=(bold ? Bold : Dim)\ncomponent Home\n  state b = true\n  view\n    Para(bold=b) font-family=\"Brand\" font-weight=400");
        let assets = [
            primer_compile::Asset { path: "assets/brand-regular.ttf", kind: primer_compile::AssetKind::Font, bytes: 1024 },
            primer_compile::Asset { path: "assets/brand-bold.ttf", kind: primer_compile::AssetKind::Font, bytes: 33_554_433 },
        ];
        let refusals = primer_compile::check_in(&[("main.pr", &src)], &assets, &[], "main")
            .err()
            .map(|r| r.refusals)
            .unwrap_or_default();
        assert_eq!(refusals.len(), 1, "expected 1 asset.too_large refusal for partial Bold branch, got: {refusals:#?}");
        assert_eq!(refusals[0].id, "asset.too_large");
    }
    // (c) Runtime-guarded slot fill (`if n == 0 { text "Filled" }`) inside `Card press=hit` keeps the slot filled
    //     so `Card`'s absent-slot `else { input }` is folded away -> CLEAN (no false `input.in_button`).
    clean(&[(
        "main.pr",
        &shell("component Card\n  slot\n  state v = \"\"\n  action set_v(s: string)\n    v = s\n  view\n    box\n      if has_slot()\n        children\n      else\n        input value=v change=set_v label=\"Fallback\"\ncomponent Home\n  state n = 0\n  action hit\n    n = n + 1\n  view\n    Card press=hit\n      if n == 0\n        text \"Filled\""),
    )]);
    // (d) Overriding paragraph `font-family="Alt"` when a conditional run class sets `font-family="Brand"` on one
    //     branch and inherits on the other refuses with `font.runs` instead of silently falling back to System.
    {
        let src = shell("font \"Brand\"\n  400 = \"assets/brand.ttf\"\nfont \"Alt\"\n  400 = \"assets/alt.ttf\"\nstyle BrandRun\n  font-family=\"Brand\"\nstyle PlainRun\n  color=#666666\ncomponent Para\n  props\n    b: boolean\n  view\n    text font-family=\"Brand\" font-size=16\n      text \"Mix\" class=(b ? BrandRun : PlainRun)\ncomponent Home\n  state flag = false\n  view\n    Para(b=flag) font-family=\"Alt\"");
        let assets = [
            primer_compile::Asset { path: "assets/brand.ttf", kind: primer_compile::AssetKind::Font, bytes: 1024 },
            primer_compile::Asset { path: "assets/alt.ttf", kind: primer_compile::AssetKind::Font, bytes: 1024 },
        ];
        let refusals = primer_compile::check_in(&[("main.pr", &src)], &assets, &[], "main")
            .err()
            .map(|r| r.refusals)
            .unwrap_or_default();
        assert_eq!(refusals.len(), 1, "expected 1 font.runs refusal for mixed partial family, got: {refusals:#?}");
        assert_eq!(refusals[0].id, "font.runs");
    }
}



