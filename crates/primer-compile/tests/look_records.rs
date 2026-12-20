//! The engine's records for each property of a view's look, read back
//! from the file the compiler writes: every property the checker takes,
//! in every form it takes it, lands in its records; every property the
//! machine writes has an address with every record it sets; a style
//! chosen as the view runs, and a look while disabled, are one value the
//! machine writes; each text and each `button` has the engine's semantic
//! record a screen reader is told of it by.
//!
//! Oracle: CSS's meaning of each property (`third_party/nux/
//! docs/CSS_LAYOUT.md` gives the engine's record for each), and the
//! values the programs below write.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use primer_compile::{
    Asset, AssetKind, Drawing, Header, Scene, compile_with_scene, compile_with_scene_components_in_file,
    compile_with_scene_in,
};
use primer_plan::{BindingId, EnvField, ObjectId, Plan, Presentation, Read, SceneNames};
use primer_plan::property::{Keywords, ValueKind, Written};
use primer_plan::{SceneAsset};
use rive_compiler_core::{DecodedRuntimePropertyValue as D, decode_riv_file, property_symbol_for_key, type_symbol_for_key};

const HEADER: Header<'static> = Header { app: "app", experience: "x", version: 1 };

/// The system's allocator, counting the bytes each thread asks of it, so
/// a test reads what its own work allocated while others run beside it.
struct Counting;

thread_local! {
    static ALLOCATED: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: every call is passed to the system's allocator unchanged; the
// count is a thread's own cell, which allocates nothing.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCATED.try_with(|count| count.set(count.get().saturating_add(layout.size())));
        // SAFETY: as the caller's contract for `alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: as the caller's contract for `dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _ = ALLOCATED.try_with(|count| count.set(count.get().saturating_add(new_size)));
        // SAFETY: as the caller's contract for `realloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// The bytes this thread allocates while `work` runs.
fn allocated(work: impl FnOnce()) -> usize {
    let before = ALLOCATED.with(Cell::get);
    work();
    ALLOCATED.with(Cell::get).saturating_sub(before)
}

/// A root that presents `Page` from `page.pr`.
const MAIN: &str = "use Page from \"page\"\n\nroutes nav\n  page \"/\"\n\nevent client opened()\n\ncomponent App\n  on opened\n    open\n\n  action open\n    nav = push(nav, path(\"page\"))\n\n  action close\n    exit\n\n  view\n    for e in stack(nav) key=e.id\n      Page(close=close)  presentation=\"cover\"\n";

fn compiled(page: &str) -> (Plan, SceneNames, Scene) {
    let files = [("main.pr", MAIN), ("page.pr", page)];
    compile_with_scene_components_in_file(&files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)))
}

/// One artboard's records as read back: each record's type and its
/// properties, by the names the engine gives them. A record's position is
/// its local id.
struct Records {
    objects: Vec<(String, Vec<(String, D)>)>,
}

impl Records {
    /// The records of the file's first artboard, the one component's that
    /// has a view, up to the page's.
    fn of(scene: &Scene) -> Records {
        artboards(scene).into_iter().next().expect("an artboard")
    }

    /// Every record of the file, in order: its type and its properties.
    fn all(scene: &Scene) -> Vec<(String, Vec<(String, D)>)> {
        let decoded = decode_riv_file(&scene.file, &Default::default()).expect("the records read back");
        decoded
            .objects
            .iter()
            .map(|object| {
                let properties = object
                    .properties
                    .iter()
                    .map(|property| (property_symbol_for_key(property.key).unwrap_or_default(), property.value.clone()))
                    .collect();
                (type_symbol_for_key(object.type_key).unwrap_or_default(), properties)
            })
            .collect()
    }

    /// The value of the property named `name` of the record at `at`.
    fn get(&self, at: usize, name: &str) -> Option<&D> {
        let short = |symbol: &str| symbol.split("::").nth(1).and_then(|key| key.strip_suffix("PropertyKey")).map(str::to_owned);
        self.objects[at].1.iter().find(|(symbol, _)| short(symbol).as_deref() == Some(name)).map(|(_, value)| value)
    }

    fn number(&self, at: usize, name: &str) -> Option<f32> {
        match self.get(at, name)? {
            D::Double(value) => Some(*value),
            other => panic!("{name} is {other:?}"),
        }
    }

    fn unsigned(&self, at: usize, name: &str) -> Option<u32> {
        match self.get(at, name)? {
            D::Uint(value) => Some(*value),
            other => panic!("{name} is {other:?}"),
        }
    }

    fn color(&self, at: usize) -> Option<u32> {
        match self.get(at, "colorValue")? {
            D::Color(value) => Some(*value),
            other => panic!("a color is {other:?}"),
        }
    }

    /// The box named `name`: its `id`.
    fn named(&self, name: &str) -> usize {
        self.objects
            .iter()
            .position(|(ty, _)| ty == "LayoutComponentBase")
            .and_then(|first| {
                (first..self.objects.len()).find(|at| self.objects[*at].0 == "LayoutComponentBase" && self.get(*at, "name") == Some(&D::String(name.to_owned())))
            })
            .unwrap_or_else(|| panic!("no box {name}"))
    }

    /// The records of type `ty` whose parent is `of`, in order.
    fn children(&self, of: usize, ty: &str) -> Vec<usize> {
        let parent = u32::try_from(of).unwrap();
        (0..self.objects.len()).filter(|at| self.objects[*at].0 == ty && self.get(*at, "parentId") == Some(&D::Uint(parent))).collect()
    }

    fn child(&self, of: usize, ty: &str) -> usize {
        let children = self.children(of, ty);
        assert_eq!(children.len(), 1, "one {ty} under {of}: {children:?}");
        children[0]
    }
}

/// Every property the checker takes, written out in each form it takes
/// (a number, a percent, the sides of a box, a word, a token of the theme
/// and a color), lands in its records as CSS means it.
#[test]
fn every_property_written_out_lands_in_its_records() {
    let page = "\
theme
  edge = #232c30
  ink = #eef3f1

component Page
  props
    close: action

  view
    column id=\"page\" width=\"100%\" height=\"50%\" padding=\"64 24 34\" margin=\"1 -2 3 4%\" gap=12 flex=1 flex-direction=\"row\" justify-content=\"space-between\" align-items=\"center\" background-color=#0d1214 border-radius=18 border-width=1.5 border-color=\"edge\"
      text \"Hi\" id=\"hi\" color=\"ink\" font-size=32 font-weight=700 line-height=38 letter-spacing=-0.4 text-align=\"center\" padding-top=1 padding-right=2 padding-bottom=3 padding-left=4 margin-top=5 margin-right=6 margin-bottom=7 margin-left=8
      text \"Bold\" id=\"bold\" font-weight=700 width=120 height=\"10%\" gap=\"5%\" border-radius=\"50%\"
      box id=\"plain\" padding=\"50%\"
";
    let (_, _, scene) = compiled(page);
    let r = Records::of(&scene);

    let page = r.named("page");
    let css = r.child(page, "LayoutCssStyleBase");
    assert_eq!((r.unsigned(css, "widthKind"), r.number(css, "widthPercent")), (Some(7), Some(100.0)), "width=100%");
    assert_eq!((r.unsigned(css, "heightKind"), r.number(css, "heightPercent")), (Some(7), Some(50.0)), "height=50%");
    let sides = |prefix: &str, unit: &str| ["Top", "Right", "Bottom", "Left"].map(|side| r.number(css, &format!("{prefix}{side}{unit}")));
    assert_eq!(sides("padding", ""), [Some(64.0), Some(24.0), Some(34.0), Some(24.0)], "padding=\"64 24 34\"");
    assert_eq!(sides("margin", ""), [Some(1.0), Some(-2.0), Some(3.0), Some(0.0)], "margin=\"1 -2 3 4%\"");
    assert_eq!(sides("margin", "Percent"), [Some(0.0), Some(0.0), Some(0.0), Some(4.0)]);
    assert_eq!((r.number(css, "rowGap"), r.number(css, "columnGap")), (Some(12.0), Some(12.0)), "gap=12");
    assert_eq!((r.number(css, "flexGrow"), r.unsigned(css, "flexBasisKind")), (Some(1.0), Some(7)), "flex=1 is 1 1 0%");
    assert_eq!(r.unsigned(css, "flexDirection"), Some(0), "row");
    assert_eq!(r.unsigned(css, "justifyContent"), Some(7), "space-between");
    assert_eq!(r.unsigned(css, "alignItems"), Some(8), "center");
    let borders = ["Top", "Right", "Bottom", "Left"].map(|side| r.number(css, &format!("border{side}")));
    assert_eq!(borders, [Some(1.5); 4], "border-width=1.5");
    let style = r.child(page, "LayoutComponentStyleBase");
    let corners = ["TL", "TR", "BR", "BL"].map(|corner| r.number(style, &format!("cornerRadius{corner}")));
    assert_eq!(corners, [Some(18.0); 4], "border-radius=18");
    let fill = r.child(page, "FillBase");
    assert_eq!(r.color(r.child(fill, "SolidColorBase")), Some(0xff0d_1214), "background-color");
    let stroke = r.child(page, "StrokeBase");
    assert_eq!(r.color(r.child(stroke, "SolidColorBase")), Some(0xff23_2c30), "border-color=edge, its light color");
    r.child(stroke, "BoxBorderBase");

    let hi = r.named("hi");
    let css = r.child(hi, "LayoutCssStyleBase");
    assert_eq!(sides_of(&r, css, "padding"), [Some(1.0), Some(2.0), Some(3.0), Some(4.0)]);
    assert_eq!(sides_of(&r, css, "margin"), [Some(5.0), Some(6.0), Some(7.0), Some(8.0)]);
    let text = r.child(hi, "TextBase");
    assert_eq!(r.unsigned(text, "alignValue"), Some(2), "text-align=center");
    let paint = r.child(text, "TextStylePaintBase");
    assert_eq!(r.number(paint, "fontSize"), Some(32.0));
    assert_eq!(r.number(paint, "lineHeight"), Some(38.0));
    assert_eq!(r.number(paint, "letterSpacing"), Some(-0.4));
    assert_eq!(r.color(r.child(r.child(paint, "FillBase"), "SolidColorBase")), Some(0xffee_f3f1), "color=ink");
    assert_eq!(axes(&r, paint), [(u32::from_be_bytes(*b"wght"), 700.0), (u32::from_be_bytes(*b"opsz"), 32.0)]);

    let bold = r.named("bold");
    let css = r.child(bold, "LayoutCssStyleBase");
    assert_eq!((r.unsigned(css, "widthKind"), r.number(css, "width")), (Some(1), Some(120.0)), "width=120");
    assert_eq!((r.unsigned(css, "heightKind"), r.number(css, "heightPercent")), (Some(7), Some(10.0)), "height=10%");
    assert_eq!((r.number(css, "rowGapPercent"), r.number(css, "columnGapPercent")), (Some(5.0), Some(5.0)), "gap=5%");
    let corners = ["TopLeft", "TopRight", "BottomRight", "BottomLeft"].map(|corner| r.number(css, &format!("radius{corner}Percent")));
    assert_eq!(corners, [Some(50.0); 4], "border-radius=50%");
    let paint = r.child(r.child(bold, "TextBase"), "TextStylePaintBase");
    assert_eq!(axes(&r, paint), [(u32::from_be_bytes(*b"wght"), 700.0), (u32::from_be_bytes(*b"opsz"), 16.0)], "font-weight=700");
    assert_eq!(r.number(paint, "fontSize"), Some(16.0), "a text's size when none is given");

    let plain = r.child(r.named("plain"), "LayoutCssStyleBase");
    assert_eq!(sides_of_percent(&r, plain, "padding"), [Some(50.0); 4], "padding=50%");
    assert!(r.children(r.named("plain"), "StrokeBase").is_empty() && r.children(r.named("plain"), "FillBase").is_empty(), "no paint");
}

fn sides_of(r: &Records, css: usize, prefix: &str) -> [Option<f32>; 4] {
    ["Top", "Right", "Bottom", "Left"].map(|side| r.number(css, &format!("{prefix}{side}")))
}

fn sides_of_percent(r: &Records, css: usize, prefix: &str) -> [Option<f32>; 4] {
    ["Top", "Right", "Bottom", "Left"].map(|side| r.number(css, &format!("{prefix}{side}Percent")))
}

/// Each text axis of a text's style: its tag, and its value.
fn axes(r: &Records, paint: usize) -> Vec<(u32, f32)> {
    r.children(paint, "TextStyleAxisBase").iter().map(|at| (r.unsigned(*at, "tag").unwrap(), r.number(*at, "axisValue").unwrap())).collect()
}

/// The addresses of `id`'s properties the machine writes: each key, and
/// each target's kind, in the order of the keys' names.
fn written_by_machine(plan: &Plan, names: &SceneNames, scene: &Scene, id: &str) -> Vec<(String, Vec<ValueKind>)> {
    let t = plan.tables();
    let component = scene.addresses.components()[0].component;
    let object = names.object(component, id).unwrap_or_else(|| panic!("no element {id}"));
    scene.addresses.components()[0]
        .properties()
        .iter()
        .filter(|one| one.object == object)
        .map(|one| (t.string(one.key).unwrap().to_owned(), one.targets.iter().map(|target| target.kind).collect::<Vec<_>>()))
        .collect::<std::collections::BTreeMap<_, _>>()
        .into_iter()
        .collect()
}

/// Every property the machine writes has an address with every record it
/// sets: a padding each of its four sides, each in points and as a
/// percent, at an address of its own, a border's
/// width all four sides, a text's size its style and its `opsz` axis,
/// `flex` its grow, shrink and each part of its basis.
#[test]
fn every_property_the_machine_writes_has_every_target() {
    let page = "\
component Page
  props
    close: action

  state p = 4
  state c = \"#ff0000\"
  state a = \"center\"
  state w = 600

  view
    column id=\"holder\" padding=p margin-top=p width=p border-width=p border-radius=p border-color=c background-color=c gap=p flex=p justify-content=a
      text \"x\" id=\"words\" font-size=p font-weight=w color=c line-height=p letter-spacing=p text-align=a
";
    let (plan, names, scene) = compiled(page);
    let kinds = |id: &str| written_by_machine(&plan, &names, &scene, id);
    let shape = |found: Vec<(String, Vec<ValueKind>)>| found.into_iter().map(|(key, kinds)| (key, kinds.len())).collect::<Vec<_>>();
    let pairs = |list: &[(&str, usize)]| list.iter().map(|(key, count)| ((*key).to_owned(), *count)).collect::<Vec<_>>();
    assert_eq!(
        shape(kinds("holder")),
        pairs(&[
            ("background-color", 1),
            ("border-color", 1),
            ("border-radius", 8),
            ("border-width", 4),
            ("flex", 5),
            ("gap", 4),
            ("justify-content", 1),
            ("margin-top", 2),
            ("padding-bottom", 2),
            ("padding-left", 2),
            ("padding-right", 2),
            ("padding-top", 2),
            ("width", 3),
        ])
    );
    assert_eq!(
        shape(kinds("words")),
        pairs(&[("color", 1), ("font-size", 2), ("font-weight", 1), ("letter-spacing", 1), ("line-height", 1), ("text-align", 1)])
    );
    let border = kinds("holder").into_iter().find(|(key, _)| key == "border-width").unwrap().1;
    assert!(border.iter().all(|kind| *kind == ValueKind::Size), "a border's width is at least 0: {border:?}");
}

/// An opacity the machine works out is held from 0 to 1, as one written
/// out is: a parent's opacity above 1 would raise what its children draw.
#[test]
fn a_worked_out_opacity_is_held_from_0_to_1() {
    let page = "\
component Page
  props
    close: action

  state alpha = 2

  view
    column id=\"holder\" opacity=alpha
      text \"x\" opacity=0.5
";
    let (plan, names, scene) = compiled(page);
    let opacity = written_by_machine(&plan, &names, &scene, "holder").into_iter().find(|(key, _)| key == "opacity").unwrap().1;
    assert_eq!(opacity, [ValueKind::Fraction]);
}

/// A style chosen as the view runs is one value the machine writes for
/// each property the styles do not agree on, and the records hold the
/// properties they agree on. A look while disabled, with `disabled=` read
/// as the view runs, is the machine's too; with `disabled=` written out,
/// it is chosen once.
#[test]
fn a_chosen_style_and_a_look_while_disabled_are_the_machine_s() {
    let page = "\
style Card
  padding=\"0 20\" border-width=1 border-color=#232c30
style On from Card
  border-width=2 border-color=#9fcdb9 width=\"50%\"
style Buy
  background-color=#9fcdb9
  :disabled
    background-color=#4f665e

component Page
  props
    close: action

  state on = true
  state busy = false

  view
    column
      button class=(on ? On : Card) press=close id=\"card\"
        text \"Card\"
      button class=Buy disabled=busy press=close id=\"buy\"
        text \"Buy\"
      button class=Buy disabled=true press=close id=\"off\"
        text \"Off\"
";
    let (plan, names, scene) = compiled(page);
    let keys = |id: &str| written_by_machine(&plan, &names, &scene, id).into_iter().map(|(key, _)| key).collect::<Vec<_>>();
    assert_eq!(keys("card"), ["border-color", "border-width", "width"], "padding is the records'");
    assert_eq!(keys("buy"), ["background-color", "disabled"], "and its disabled state, which a screen reader is told");
    assert!(keys("off").is_empty(), "written out, chosen once");
    let r = Records::of(&scene);
    let card = r.child(r.named("card"), "LayoutCssStyleBase");
    assert_eq!(sides_of(&r, card, "padding"), [Some(0.0), Some(20.0), Some(0.0), Some(20.0)]);
    let off = r.child(r.named("off"), "FillBase");
    assert_eq!(r.color(r.child(off, "SolidColorBase")), Some(0xff4f_665e), "disabled, its look while disabled");
}

/// A hex color written in quotes is the hex written bare, on a theme line
/// and on a tag, and `"12px"` is `12`, among values of every other form
/// written in quotes: the two pages give the same plan and the same
/// records.
///
/// Oracle: the same page written with the bare hex colors and the bare
/// number.
#[test]
fn a_hex_in_quotes_and_a_length_in_px_are_their_bare_forms() {
    let page = |edge: &str, text_color: &str, margin: &str| {
        format!(
            "\
theme
  edge = {edge}
  ink = \"light-dark(#16211d, #eef3f1)\"

style Bar
  color=\"light-dark(#16211d, #eef3f1)\" justify-content=\"space-between\"

component Page
  props
    close: action

  view
    column id=\"page\" class=Bar width=\"100%\" height=\"calc(2rem + 12)\" background-color=\"light-dark(#f6f8f7, #0d1214)\" border-width=1 border-color=\"edge\" padding-top=\"env(safe-area-inset-top)\"
      text \"Hi\" id=\"hi\" font-size=\"1.5rem\" margin-top={margin} font-weight=700
      text \"Inked\" id=\"inked\" color={text_color}
"
        )
    };
    let bare = page("#232c30", "#16211d", "12");
    let quoted = page("\"#232c30\"", "\"#16211d\"", "\"12px\"");
    let (bare_plan, bare_names, bare_scene) = compiled(&bare);
    let (quoted_plan, quoted_names, quoted_scene) = compiled(&quoted);
    assert_eq!(bare_plan.dump(), quoted_plan.dump(), "the same plan");
    assert_eq!(Records::all(&bare_scene), Records::all(&quoted_scene), "the same records");
    for id in ["page", "hi", "inked"] {
        assert_eq!(
            written_by_machine(&bare_plan, &bare_names, &bare_scene, id),
            written_by_machine(&quoted_plan, &quoted_names, &quoted_scene, id),
            "the same addresses: {id}"
        );
    }
}

/// A look chosen between values written out, `color=(on ? "ink" :
/// "mist")`, is one value the machine writes, as a style chosen between
/// the same values is: the same plan as each side written as a color
/// where a token of the theme is written, and the same records and
/// addresses as a choice between two styles that write the sides. A
/// color written bare on one side, `(on ? #0000ff : "ink")`, is taken.
///
/// Oracle: the same choices written as colors and as a choice of styles.
#[test]
fn a_choice_between_written_values_is_the_machine_s() {
    let page = |tops: &str, view: &str| {
        format!(
            "\
theme
  ink = #ff0000
  mist = #00ff00
{tops}
component Page
  props
    close: action

  state on = true

  view
    column
{view}"
        )
    };
    let tokens = page("", "      text \"x\" id=\"words\" color=(on ? \"ink\" : \"mist\")\n");
    let colors = page("", "      text \"x\" id=\"words\" color=(on ? \"#ff0000\" : \"#00ff00\")\n");
    let (token_plan, token_names, token_scene) = compiled(&tokens);
    let (color_plan, color_names, color_scene) = compiled(&colors);
    assert_eq!(token_plan.dump(), color_plan.dump(), "a token is its color");
    assert_eq!(Records::all(&token_scene), Records::all(&color_scene));
    assert_eq!(written_by_machine(&token_plan, &token_names, &token_scene, "words"), written_by_machine(&color_plan, &color_names, &color_scene, "words"));

    let written = page(
        "",
        "      box id=\"holder\" justify-content=(on ? \"center\" : \"flex-end\") width=(on ? \"50%\" : 120) border-width=1 border-color=(on ? #0000ff : \"ink\")\n",
    );
    let styled = page(
        "\nstyle On\n  justify-content=\"center\" width=\"50%\" border-color=#0000ff\nstyle Off\n  justify-content=\"flex-end\" width=120 border-color=\"ink\"\n",
        "      box id=\"holder\" class=(on ? On : Off) border-width=1\n",
    );
    let (written_plan, written_names, written_scene) = compiled(&written);
    let (styled_plan, styled_names, styled_scene) = compiled(&styled);
    let keys = written_by_machine(&written_plan, &written_names, &written_scene, "holder");
    assert_eq!(keys.iter().map(|(key, _)| key.as_str()).collect::<Vec<_>>(), ["border-color", "justify-content", "width"]);
    assert_eq!(keys, written_by_machine(&styled_plan, &styled_names, &styled_scene, "holder"), "the addresses of the choice of styles");
    assert_eq!(Records::all(&written_scene), Records::all(&styled_scene), "the records of the choice of styles");
}

/// Each element that shows text has a semantic record under its text, and
/// each `button` one under its box. A text's record holds no role and no
/// label, so the engine reads it as the words the text draws; given
/// `label=`, it is a text named by the label. A button's is a button that
/// may be disabled. A text whose label the machine writes is read as the
/// label while it is not empty and else its words, written as its label
/// and role in one write. A button is named by its `label=` when the
/// label has words, and then each text in it keeps its record, hidden
/// while the label has words; or else by the words beneath it, which the
/// engine reads as part of it. A label or `disabled=` written out is in the record; one read as
/// the view runs is the machine's to write there, with the hidden state
/// of each text it hides, and nowhere else. A `label=` on an element with
/// no record is not read: nothing in the records takes it.
///
/// Oracle: the engine's own record (`semantic_data.json`: role 1 is a
/// button and 7 a text; trait bit 5 Enablable; state bit 6 Disabled, bit 8
/// Hidden) and the program below.
#[test]
fn each_text_and_button_has_its_semantic_record() {
    let page = "\
component Page
  props
    close: action

  state busy = false
  state name = \"Ann\"

  view
    column
      text \"Hello\" id=\"hello\"
      text `Hi ${name}` id=\"hi\"
      text \"A lake\" label=\"A lake at dawn\" id=\"captioned\"
      text \"A lake\" label=`${name}'s lake` id=\"owned\"
      button press=close id=\"plain\"
        text \"Close\" id=\"plain_words\"
      button press=close label=\"Close the page\" id=\"named\"
        box
          text \"X\" id=\"named_words\"
      button press=close label=`Close, ${name}` disabled=busy id=\"bound\"
        text \"X\" id=\"bound_words\"
      button \"Off\" press=close disabled=true id=\"off\"
      button \"Go\" press=close label=\"\" id=\"blank\"
";
    let (plan, names, scene) = compiled(page);
    let r = Records::of(&scene);
    let text_record = |id: &str| r.children(r.child(r.named(id), "TextBase"), "SemanticDataBase");
    let text = |value: &str| Some(D::String(value.to_owned()));

    for id in ["hello", "hi", "plain_words"] {
        let [record] = text_record(id)[..] else { panic!("one record under {id}'s text") };
        assert_eq!((r.get(record, "role"), r.get(record, "label")), (None, None), "{id}: read as the words it draws");
    }
    let [captioned] = text_record("captioned")[..] else { panic!("one record") };
    assert_eq!((r.unsigned(captioned, "role"), r.get(captioned, "label").cloned()), (Some(7), text("A lake at dawn")));
    let [owned] = text_record("owned")[..] else { panic!("one record") };
    assert_eq!((r.get(owned, "role"), r.get(owned, "label")), (None, None), "its label and role are the machine's; until it writes them, the engine reads its words");
    // Under a button named by its label, a text keeps its record, hidden
    // from the reader while the label has words: written out, the record
    // is hidden; written by the machine, so is its hidden state.
    let [named_words] = text_record("named_words")[..] else { panic!("one record") };
    assert_eq!((r.get(named_words, "label"), r.unsigned(named_words, "stateFlags")), (None, Some(256)), "hidden by the label written out");
    let [bound_words] = text_record("bound_words")[..] else { panic!("one record") };
    assert_eq!((r.get(bound_words, "label"), r.get(bound_words, "stateFlags")), (None, None), "hidden as the machine writes the label");

    let button = |id: &str| r.child(r.named(id), "SemanticDataBase");
    for id in ["plain", "named", "bound", "off"] {
        assert_eq!((r.unsigned(button(id), "role"), r.unsigned(button(id), "traitFlags")), (Some(1), Some(32)), "{id}: a button that may be disabled");
    }
    assert_eq!(r.get(button("plain"), "label"), None, "named by the words beneath it");
    assert_eq!(r.get(button("named"), "label").cloned(), text("Close the page"));
    assert_eq!((r.get(button("bound"), "label"), r.get(button("bound"), "stateFlags")), (None, None), "the machine's");
    assert_eq!(r.unsigned(button("off"), "stateFlags"), Some(64), "disabled, written out");
    assert_eq!(r.get(button("plain"), "stateFlags"), None);
    let [off_words] = text_record("off")[..] else { panic!("its own words have a record") };
    assert_eq!(r.get(off_words, "label"), None);
    // An empty label names nothing: the button is named by its own words,
    // which are not hidden.
    assert_eq!(r.get(button("blank"), "label"), None, "no label, so the engine names it by its words");
    let [blank_words] = text_record("blank")[..] else { panic!("its own words have a record") };
    assert_eq!((r.get(blank_words, "label"), r.get(blank_words, "stateFlags")), (None, None));

    // Where the machine writes each label and disabled state.
    let t = plan.tables();
    let addresses = &scene.addresses.components()[0];
    let targets = |id: &str, key: &str| -> Vec<(u32, ValueKind)> {
        let object = names.object(addresses.component, id).unwrap_or_else(|| panic!("no element {id}"));
        addresses
            .properties()
            .iter()
            .filter(|one| one.object == object && t.string(one.key) == Some(key))
            .flat_map(|one| one.targets.iter().map(|target| (target.local_id, target.kind)))
            .collect()
    };
    let at = |record: usize| u32::try_from(record).unwrap();
    assert_eq!(targets("owned", "label"), [(at(owned), ValueKind::Text), (at(owned), ValueKind::TextRole)], "the label else the words, as its label and its role, in one write");
    assert_eq!(targets("bound", "label"), [(at(button("bound")), ValueKind::Text)], "the label");
    assert_eq!(targets("bound_words", "text hidden"), [(at(bound_words), ValueKind::Bool)], "the words it hides: their own hidden state, which reads the label");
    assert_eq!(targets("bound", "disabled"), [(at(button("bound")), ValueKind::Bool)]);
    let keys = |id: &str| written_by_machine(&plan, &names, &scene, id).into_iter().map(|(key, _)| key).collect::<Vec<_>>();
    assert_eq!(keys("hi"), ["text"], "the words drawn, which the record reads");
    assert!(keys("captioned").is_empty() && keys("off").is_empty() && keys("named").is_empty(), "written out");
}

/// What a screen reader is told of an element with a `role=`: the
/// engine's record under its box. `role="image"` is an image named by its
/// label, and each record nearest beneath it is hidden, so nothing it
/// holds is read; with no label, it is hidden too. An image whose label
/// the machine writes has its own hidden state, decoration while the label
/// is empty. `role="group"` and `role="radiogroup"` are a group and a radio
/// group, named by their label when they have one. A role worked out as
/// the view runs is the machine's to write, and each record nearest
/// beneath it has its own hidden state, true while the role is image.
/// A container with `role="button"` has
/// a button's record; one with `press=` and no role has none, and its own
/// words keep their text record. A `label=` on a container with no role
/// writes nothing. A radio is a radio button that may be checked and
/// disabled, checked as `checked=` is written out, or as the machine
/// writes it. A role worked out whose every case is the same is that
/// role, written out: a radio so is checkable as any radio is.
///
/// Oracle: the engine's own record (`semantic_data.json`: role 1 a
/// button, 7 a text, 8 an image, 9 a group, 16 a radio group, 17 a radio
/// button; trait bit 2 Checkable and bit 5 Enablable; state bits 2 and 3
/// the checked state, 1 checked; bit 8 Hidden), and the program below.
#[test]
fn each_role_has_its_semantic_record() {
    let page = "\
component Page
  props
    close: action

  state pictured = true
  state name = \"Ann\"
  state chosen = true
  state busy = false

  view
    column
      box role=\"image\" label=\"A lake at dawn\" id=\"named_image\"
        text \"Lake\" id=\"lake_words\"
        column id=\"lake_column\"
          button press=close id=\"lake_button\"
            text \"Close\" id=\"lake_button_words\"
      box role=\"image\" id=\"decoration\"
        text \"Hidden\" id=\"decoration_words\"
      box role=\"image\" label=name id=\"bound_image\"
        text \"Hidden\" id=\"bound_image_words\"
      column role=\"group\" label=\"Plans\" id=\"group\"
        text \"Yearly\" id=\"group_words\"
      column role=\"group\" id=\"bare_group\"
        text \"Monthly\"
      box role=(pictured ? \"image\" : \"group\") label=\"Swap\" id=\"swap\"
        text \"Inside\" id=\"swap_words\"
        box id=\"swap_inner\"
          text \"Deeper\" id=\"swap_deeper\"
      box role=\"button\" press=close label=\"Open\" disabled=busy id=\"pressable\"
        text \"Go\" id=\"pressable_words\"
      box press=close id=\"bare\"
        box
      box \"Words\" press=close id=\"worded\"
      box label=\"Ignored\" id=\"labelled_box\"
        text \"Plain\" id=\"labelled_box_words\"
      row role=\"radiogroup\" label=\"Plan\" id=\"plans\"
        button role=\"radio\" checked=chosen press=close id=\"annual\"
          text \"Yearly\"
        button role=\"radio\" checked=false press=close id=\"monthly\"
          text \"Monthly\"
        button role=\"radio\" checked=true press=close id=\"lifetime\"
          text \"Lifetime\"
        button role=(pictured ? \"radio\" : \"radio\") checked=true press=close id=\"worked_radio\"
          text \"Weekly\"
";
    let (plan, names, scene) = compiled(page);
    let r = Records::of(&scene);
    let own = |id: &str| r.children(r.named(id), "SemanticDataBase");
    let record = |id: &str| {
        let [record] = own(id)[..] else { panic!("one record under {id}'s box") };
        record
    };
    let text_record = |id: &str| {
        let [record] = r.children(r.child(r.named(id), "TextBase"), "SemanticDataBase")[..] else { panic!("one record under {id}'s text") };
        record
    };
    let text = |value: &str| Some(D::String(value.to_owned()));
    let read = |at: usize| (r.unsigned(at, "role"), r.get(at, "label").cloned(), r.unsigned(at, "traitFlags"), r.unsigned(at, "stateFlags"));
    const HIDDEN: Option<u32> = Some(256);

    assert_eq!(read(record("named_image")), (Some(8), text("A lake at dawn"), None, None), "an image named by its label");
    assert_eq!(r.unsigned(text_record("lake_words"), "stateFlags"), HIDDEN, "nearest beneath: hidden");
    assert_eq!(r.unsigned(record("lake_button"), "stateFlags"), HIDDEN, "nearest beneath on its path: hidden");
    assert!(own("lake_column").is_empty(), "a column with no role has no record");
    assert_eq!(r.get(text_record("lake_button_words"), "stateFlags"), None, "beneath a hidden record: left out by the engine");
    assert_eq!(read(record("decoration")), (Some(8), None, None, HIDDEN), "named by nothing: decoration, hidden");
    assert_eq!(r.unsigned(text_record("decoration_words"), "stateFlags"), HIDDEN);
    assert_eq!(read(record("bound_image")), (Some(8), None, None, None), "its label is the machine's");
    assert_eq!(r.unsigned(text_record("bound_image_words"), "stateFlags"), HIDDEN);
    assert_eq!(read(record("group")), (Some(9), text("Plans"), None, None));
    assert_eq!(r.get(text_record("group_words"), "stateFlags"), None, "a group's children are read");
    assert_eq!(read(record("bare_group")), (Some(9), None, None, None));
    assert_eq!(read(record("swap")), (None, text("Swap"), None, None), "its role is the machine's");
    assert_eq!(read(record("pressable")), (Some(1), text("Open"), Some(32), None), "a container read as a button");
    assert_eq!(r.unsigned(text_record("pressable_words"), "stateFlags"), HIDDEN, "named by its label: its words are hidden");
    assert!(own("bare").is_empty() && own("worded").is_empty() && own("labelled_box").is_empty(), "no role, no record");
    assert_eq!((r.get(text_record("worded"), "role"), r.get(text_record("worded"), "label")), (None, None), "its words, as plain text");
    assert_eq!(r.get(text_record("labelled_box_words"), "label"), None, "a container's label is not read");
    assert_eq!(read(record("plans")), (Some(16), text("Plan"), None, None));
    assert_eq!(read(record("annual")), (Some(17), None, Some(36), None), "a radio that may be checked and disabled, checked by the machine");
    assert_eq!(read(record("monthly")), (Some(17), None, Some(36), None), "written out unchecked");
    assert_eq!(read(record("lifetime")), (Some(17), None, Some(36), Some(4)), "written out checked");
    assert_eq!(read(record("worked_radio")), (Some(17), None, Some(36), Some(4)), "worked out, every case `radio`: a radio, written out");

    let t = plan.tables();
    let addresses = &scene.addresses.components()[0];
    let targets = |id: &str, key: &str| -> Vec<(usize, ValueKind)> {
        let object = names.object(addresses.component, id).unwrap_or_else(|| panic!("no element {id}"));
        addresses
            .properties()
            .iter()
            .filter(|one| one.object == object && t.string(one.key) == Some(key))
            .flat_map(|one| one.targets.iter().map(|target| (target.local_id as usize, target.kind)))
            .collect()
    };
    assert_eq!(targets("bound_image", "label"), [(record("bound_image"), ValueKind::Text)], "the label");
    assert_eq!(targets("bound_image", "hidden"), [(record("bound_image"), ValueKind::Bool)], "whether it is decoration, which reads the label");
    assert_eq!(targets("swap", "role"), [(record("swap"), ValueKind::Role)], "the role");
    for id in ["swap_words", "swap_deeper"] {
        assert_eq!(targets(id, "text hidden"), [(text_record(id), ValueKind::Bool)], "{id}: nearest beneath it, hidden while it is an image");
    }
    assert_eq!(targets("pressable", "disabled"), [(record("pressable"), ValueKind::Bool)]);
    assert_eq!(targets("annual", "checked"), [(record("annual"), ValueKind::CheckState)], "its check state, a number the engine holds");
    let keys = |id: &str| written_by_machine(&plan, &names, &scene, id).into_iter().map(|(key, _)| key).collect::<Vec<_>>();
    for id in ["named_image", "group", "monthly", "lifetime"] {
        assert!(keys(id).is_empty(), "{id}: written out");
    }
}

/// A style's `:checked` part is a radio's look while its `checked=` is
/// true: written out, the records hold it; worked out, it is one value the
/// machine writes for each property, with a `:disabled` part and a choice
/// of style in that one value, so each property still has one address.
/// While both parts hold, `:disabled` gives the look, as a later rule of
/// the same weight wins in CSS; a property only `:checked` gives keeps it.
/// The part's look wins over the radio's own value while it holds, as the
/// `:disabled` part's does.
///
/// Oracle: the colors and widths the program writes.
#[test]
fn a_checked_part_is_one_value_with_the_rest() {
    let page = "\
style Card
  border-width=1 border-color=#232c30
  :checked
    border-width=2 border-color=#9fcdb9
  :disabled
    border-color=#4f665e
style Wide from Card
  padding=8

component Page
  props
    close: action

  state on = true
  state busy = false
  state wide = false

  view
    row role=\"radiogroup\" label=\"Plan\"
      button role=\"radio\" checked=on disabled=busy press=close class=Card id=\"worked\"
        text \"A\"
      button role=\"radio\" checked=on disabled=busy press=close class=(wide ? Wide : Card) id=\"chosen\"
        text \"B\"
      button role=\"radio\" checked=on press=close class=Card border-width=3 id=\"own\"
        text \"C\"
      button role=\"radio\" checked=true press=close class=Card id=\"on\"
        text \"D\"
      button role=\"radio\" checked=false press=close class=Card id=\"off\"
        text \"E\"
      button role=\"radio\" checked=true disabled=true press=close class=Card id=\"both\"
        text \"F\"
";
    let (plan, names, scene) = compiled(page);
    let keys = |id: &str| written_by_machine(&plan, &names, &scene, id).into_iter().map(|(key, _)| key).collect::<Vec<_>>();
    assert_eq!(keys("worked"), ["border-color", "border-width", "checked", "disabled"], "one address for each");
    assert_eq!(keys("chosen"), ["border-color", "border-width", "checked", "disabled", "padding-bottom", "padding-left", "padding-right", "padding-top"]);
    assert_eq!(keys("own"), ["border-color", "border-width", "checked"], "its own width, and the part's look while checked");
    assert!(keys("on").is_empty() && keys("off").is_empty() && keys("both").is_empty(), "written out, chosen once");
    let r = Records::of(&scene);
    let border = |id: &str| r.color(r.child(r.child(r.named(id), "StrokeBase"), "SolidColorBase"));
    let width = |id: &str| sides_of(&r, r.child(r.named(id), "LayoutCssStyleBase"), "border");
    assert_eq!((border("on"), width("on")), (Some(0xff9f_cdb9), [Some(2.0); 4]), "checked: the part's look");
    assert_eq!((border("off"), width("off")), (Some(0xff23_2c30), [Some(1.0); 4]), "not checked: the style's");
    assert_eq!((border("both"), width("both")), (Some(0xff4f_665e), [Some(2.0); 4]), "both: `:disabled` gives the color, `:checked` the width only it gives");
}

/// `color` on any tag reaches each text and each border with no
/// `border-color` beneath it, until a tag sets its own, as CSS inherits
/// `color` and draws a border in `currentcolor`. Written out, the records
/// hold it in each; worked out, each is one more target of the one
/// address of the `color` it follows, and a text or border with a color of
/// its own is none of them. A `:disabled` part that gives a `button` a
/// `color` reaches the words beneath it. A choice of style that leaves
/// `border-color` out on one side is the machine's, and the color it
/// follows is not written there by a second address. A `color` nothing
/// draws in has no meaning, and no binding.
///
/// Oracle: CSS's `color` (inherited) and `border-color` (initial value
/// `currentcolor`), and the colors the program writes.
#[test]
fn a_color_reaches_each_text_and_border_beneath_it() {
    let page = "\
style Edge
  border-width=1 border-color=#232c30
style Bare
  border-width=1
style Buy
  background-color=#9fcdb9
  :disabled
    color=#4f665e

component Page
  props
    close: action

  state on = true
  state busy = false
  state c = \"#ff0000\"

  view
    column id=\"page\" color=#eef3f1
      text \"Hi\" id=\"hi\"
      box id=\"ring\" border-width=1
      text \"Own\" id=\"own\" color=#111111
      column id=\"inner\" color=#222222
        text \"In\" id=\"in\"
        box id=\"inner_ring\" border-width=2
      column id=\"bound\" color=c
        text \"B\" id=\"b_text\"
        box id=\"b_ring\" border-width=1
        text \"Own\" id=\"b_own\" color=#333333
        box id=\"b_edged\" border-width=1 border-color=#444444
      box id=\"chosen\" class=(on ? Edge : Bare)
      button class=Buy disabled=busy press=close id=\"buy\"
        text \"Buy\" id=\"buy_words\"
      column id=\"lonely\" color=c
        box
";
    let (plan, names, scene) = compiled(page);
    let r = Records::of(&scene);
    let fill = |id: &str| r.child(r.child(r.child(r.child(r.named(id), "TextBase"), "TextStylePaintBase"), "FillBase"), "SolidColorBase");
    let border = |id: &str| r.child(r.child(r.named(id), "StrokeBase"), "SolidColorBase");

    assert_eq!(r.color(fill("hi")), Some(0xffee_f3f1), "a text takes the column's color");
    assert_eq!(r.color(border("ring")), Some(0xffee_f3f1), "a border with no color takes it");
    assert_eq!(r.color(fill("own")), Some(0xff11_1111), "its own color wins");
    assert_eq!((r.color(fill("in")), r.color(border("inner_ring"))), (Some(0xff22_2222), Some(0xff22_2222)), "the nearest color above");
    assert_eq!(r.color(fill("b_own")), Some(0xff33_3333));
    assert_eq!(r.color(border("b_edged")), Some(0xff44_4444));

    let t = plan.tables();
    let addresses = &scene.addresses.components()[0];
    let targets = |id: &str, key: &str| -> Vec<(usize, ValueKind)> {
        let object = names.object(addresses.component, id).unwrap_or_else(|| panic!("no element {id}"));
        addresses
            .properties()
            .iter()
            .filter(|one| one.object == object && t.string(one.key) == Some(key))
            .flat_map(|one| one.targets.iter().map(|target| (target.local_id as usize, target.kind)))
            .collect()
    };
    assert_eq!(
        targets("bound", "color"),
        [(fill("b_text"), ValueKind::Color), (border("b_ring"), ValueKind::Color)],
        "worked out: the text and the border that follow it, one write"
    );
    assert_eq!(targets("chosen", "border-color"), [(border("chosen"), ValueKind::Color)], "the choice is the border's one writer");
    assert_eq!(targets("buy", "color"), [(fill("buy_words"), ValueKind::Color)], "the part's color reaches the words beneath");
    let keys = |id: &str| written_by_machine(&plan, &names, &scene, id).into_iter().map(|(key, _)| key).collect::<Vec<_>>();
    assert_eq!(keys("buy"), ["color", "disabled"]);
    assert!(keys("page").is_empty() && keys("inner").is_empty(), "written out");
    assert!(keys("lonely").is_empty(), "a color nothing draws in has no binding");
}

/// A `color` written out once is held once, however many elements
/// beneath it inherit it: an element names where its color comes from,
/// and holds no copy of it. Here nothing draws the color, so a long value
/// costs its length a few times over (read, checked, held), never once
/// for each element beneath it.
///
/// Oracle: the bytes the compile allocates, counted by the allocator,
/// with a 32 KiB value and with a one-character value, each above the
/// same 500 empty boxes.
#[test]
fn a_color_above_many_elements_is_held_once() {
    const LONG: usize = 32 * 1024;
    let page = |length: usize| {
        let boxes = "      box\n".repeat(500);
        format!("component Page\n  props\n    close: action\n\n  view\n    column color=`{}`\n{boxes}", "a".repeat(length))
    };
    let (long, short) = (page(LONG), page(1));
    let long = allocated(|| drop(compiled(&long)));
    let short = allocated(|| drop(compiled(&short)));
    let extra = long.saturating_sub(short);
    assert!(extra < 64 * LONG, "a {LONG} byte color above 500 boxes allocates {extra} bytes more than a short one");
}

/// A long name tracked in one action that a thousand others run, and read
/// by `count` after its track in one of them: the walk for
/// `count.after_track` holds each name by a number, so what it keeps for
/// each action that runs the tracking one copies none of the text, and the
/// long name costs its length a few times over, never once for each
/// caller. The read after the track is still refused, inside the budget.
/// (Here, beside the color, because this file counts what the allocator is
/// asked for: the crate's tests share one binary, which has one allocator.)
///
/// Oracle: the bytes the check allocates, counted by the allocator, with a
/// 32 KiB name and with a one-character one, each tracked in one action
/// that 1000 actions run.
#[test]
fn a_long_tracked_name_run_by_many_actions_is_held_once() {
    const LONG: usize = 32 * 1024;
    let source = |length: usize| {
        let name = "a".repeat(length);
        let callers: String = (0..1000).map(|at| format!("  action run{at}\n    log\n")).collect();
        format!(
            "use app_opened from \"nux/app\"\nuse count, track from \"nuxie/person\"\n\ncomponent App\n  resource counted = count(\"{name}\")\n  state shown = false\n  on app_opened\n    look\n  action log\n    track(\"{name}\")\n  action look\n    log\n    shown = counted < 3\n{callers}"
        )
    };
    let check = |source: &str| primer_compile::check_with_work(&[("main.pr", source)], "main");
    let (long, short) = (source(LONG), source(1));
    let mut checked = None;
    let long = allocated(|| checked = Some(check(&long)));
    let short = allocated(|| drop(check(&short)));
    let (result, work) = checked.expect("checked");
    assert!(!work.exhausted(), "{work:?}");
    let refusals = result.expect_err("the read after the track is refused").refusals;
    assert!(refusals.len() == 1 && refusals[0].id == "count.after_track", "{refusals:#?}");
    let extra = long.saturating_sub(short);
    assert!(extra < 64 * LONG, "a {LONG} byte name tracked for 1000 callers allocates {extra} bytes more than a short one");
}

/// `Page` using `Tag` three times: with an `id`, a width and a margin;
/// with a height worked out; and with nothing, on a side of an `if`.
const USES_PAGE: &str = "\
component Page
  props
    close: action
  state n = 0
  action bump
    n = n + 1
  view
    column id=\"page\"
      Tag(label=\"One\", pick=bump) id=\"one\" width=120 margin-top=8
      Tag(label=\"Two\", pick=bump) id=\"two\" height=(n > 0 ? 40 : 20)
      if n > 0
        Tag(label=\"Three\", pick=bump)
      text \"end\"

component Tag
  props
    label: string
    pick: action
  view
    button press=pick id=\"tag\"
      text label
";

/// Each artboard's records, in the order the file holds them: each from
/// its `Artboard` record to the next.
fn artboards(scene: &Scene) -> Vec<Records> {
    let all = Records::all(scene);
    let starts: Vec<usize> = (0..all.len()).filter(|at| all[*at].0 == "ArtboardBase").collect();
    starts
        .iter()
        .enumerate()
        .map(|(n, start)| Records { objects: all[*start..starts.get(n + 1).copied().unwrap_or(all.len())].to_vec() })
        .collect()
}

/// A use writes a nested artboard host where it stands, its item record
/// beneath it with what the use places (and no display of its own), and
/// the record that runs the component's machine; the parent gets a state
/// machine though its own view has no `press`; the address table holds
/// which host each use is, by its region and arm; and each artboard has
/// one writer for each property it holds.
#[test]
fn a_use_writes_its_host_its_item_record_and_its_machine() {
    let (plan, names, scene) = compiled(USES_PAGE);
    let boards = artboards(&scene);
    let page_id = plan.tables().stack_routes[0].component;
    let page = scene.addresses.component(page_id).expect("the page's table");
    let tag = scene.addresses.components().iter().find(|one| one.component != page_id).expect("the tag's table");
    let r = &boards[page.artboard as usize];
    assert!(r.objects.iter().any(|(ty, _)| ty == "StateMachineBase"), "a parent with a use has a machine");
    let column = r.named("page");
    let hosts = r.children(column, "NestedArtboardLayoutBase");
    assert_eq!(hosts.len(), 3, "{:?}", r.objects);
    let name = |at: usize| match r.get(at, "name") {
        Some(D::String(name)) => name.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(hosts.iter().map(|at| name(*at)).collect::<Vec<_>>(), ["one", "two", "Tag"]);
    for host in &hosts {
        assert_eq!(r.unsigned(*host, "artboardId"), Some(tag.artboard), "the tag's artboard");
        assert!(r.children(*host, "NestedStateMachineBase").is_empty(), "tag has no state machine (press uses pressable)");
        let item = r.child(*host, "LayoutCssStyleBase");
        assert_eq!(r.get(item, "display"), None, "a use's display is its artboard's own");
    }
    let one = r.child(hosts[0], "LayoutCssStyleBase");
    assert_eq!((r.number(one, "width"), r.number(one, "marginTop")), (Some(120.0), Some(8.0)));
    let three = r.child(hosts[2], "LayoutCssStyleBase");
    assert_eq!(r.number(three, "width"), None, "none written: sized as its root element is");
    // The height worked out lands on the item record.
    let two = r.child(hosts[1], "LayoutCssStyleBase");
    let object = names.object(page_id, "two").expect("a use whose placement is worked out is an object");
    let height = page.properties().iter().find(|one| one.object == object).expect("its height is the machine's");
    assert!(height.targets.iter().all(|target| target.local_id as usize == two), "{height:?}");
    // The address table: which host each use is.
    let mut found: Vec<(u32, u32)> = page.hosts().iter().map(|one| (one.host, one.arm)).collect();
    found.sort_unstable();
    assert_eq!(found.iter().map(|(host, _)| *host as usize).collect::<Vec<_>>(), hosts);
    assert!(page.hosts().iter().all(|one| one.component == tag.component));
    for host in page.hosts() {
        assert_eq!(page.host(host.region, host.arm), Some(host));
        assert_eq!(page.hosted(host.host), Some(host));
    }
    // The tag's own artboard writes no state machine (its button uses pressable = 1).
    let t = &boards[tag.artboard as usize];
    assert!(!t.objects.iter().any(|(ty, _)| ty == "StateMachineBase"), "tag has no state machine");
    let button = t.named("tag");
    let button_css = t.child(button, "LayoutCssStyleBase");
    assert_eq!(t.unsigned(button_css, "pressable"), Some(1), "button sets pressable = 1");
    // One writer for each property in each artboard.
    for addresses in scene.addresses.components() {
        let mut targets: Vec<(u32, u16)> = addresses.properties().iter().flat_map(|one| one.targets.iter().map(|target| (target.local_id, target.property))).collect();
        let all = targets.len();
        targets.sort_unstable();
        targets.dedup();
        assert_eq!(targets.len(), all, "one writer in artboard {}", addresses.artboard);
    }
    // An artboard's id in a path is its record's place among the file's.
    let all = Records::all(&scene);
    for addresses in scene.addresses.components() {
        assert_eq!(all[addresses.global as usize].0, "ArtboardBase");
    }
}

/// A page whose `for` shows a component for each item of a list.
const ROWS_PAGE: &str = "\
component Page
  props
    close: action
  view
    column gap=8 id=\"page\"
      text \"Plans\"
      for name in [\"A\", \"B\"] key=name
        Tag(label=name)
      button press=close id=\"done\"
        text \"Done\"

component Tag
  props
    label: string
  view
    text label
";

/// A `for` writes one keyed list where it stands, among its siblings,
/// naming the artboard its rows are made from, and nothing for each row:
/// no host, no item record. The address table holds the list as the
/// host of the `for`'s one arm, marked as a keyed list; the page has a
/// state machine, so a touch reaches each row's.
#[test]
fn a_for_writes_one_keyed_list_naming_its_rows_artboard() {
    let (plan, _, scene) = compiled(ROWS_PAGE);
    let boards = artboards(&scene);
    let page_id = plan.tables().stack_routes[0].component;
    let page = scene.addresses.component(page_id).expect("the page's table");
    let tag = scene.addresses.components().iter().find(|one| one.component != page_id).expect("the tag's table");
    let r = &boards[page.artboard as usize];
    assert!(r.objects.iter().any(|(ty, _)| ty == "StateMachineBase"), "a page with rows has a machine");
    let column = r.named("page");
    let [list] = r.children(column, "ArtboardComponentListBase")[..] else { panic!("one list under the column: {:?}", r.objects) };
    assert_eq!(r.unsigned(list, "rowArtboardId"), Some(tag.artboard), "the tag's artboard");
    assert_eq!(r.get(list, "name"), Some(&D::String("Tag".to_owned())));
    assert!(r.children(list, "LayoutCssStyleBase").is_empty(), "no item record");
    assert!(!r.objects.iter().any(|(ty, _)| ty == "NestedArtboardLayoutBase"), "no host for a row");
    let done = r.named("done");
    assert!(column < list && list < done, "at the `for`'s place: {column}, {list}, {done}");
    let [host] = page.hosts() else { panic!("one host: {:?}", page.hosts()) };
    assert_eq!((host.host as usize, host.arm, host.component, host.rows), (list, 0, tag.component, true));
    assert_eq!(page.hosted(host.host), Some(host));
}

/// A root whose routes present `First` twice and `Second` once; `Second`
/// uses `Inner`, which no route presents.
const PRESENTED: &str = "\
routes nav
  first \"/\"
  again \"/again\"
  second \"/second\"

event client opened()

component App
  on opened
    open

  action open
    nav = push(nav, path(\"first\"))

  action close
    exit

  view
    for e in stack(nav) key=e.id
      if e.name == \"first\"
        First(close=close)  presentation=\"cover\"
      if e.name == \"again\"
        First(close=close)  presentation=\"sheet\" swipe=none
      if e.name == \"second\"
        Second  presentation=\"sheet\" swipe=none

component First
  props
    close: action
  view
    button press=close id=\"done\"
      text \"Done\"

component Second
  view
    column
      Inner

component Inner
  view
    text \"inside\"
";

/// The page a program's records end with, and the artboards each
/// component's view is, by the component's name.
fn page_of(plan: &Plan, scene: &Scene) -> (Records, Vec<(String, u32)>) {
    let t = plan.tables();
    let mut boards = artboards(scene);
    let drawn: Vec<(String, u32)> = scene
        .addresses
        .components()
        .iter()
        .map(|one| (t.string(t.components[one.component.0 as usize].name).unwrap().to_owned(), one.artboard))
        .collect();
    assert_eq!(boards.len(), drawn.len() + 1, "one artboard for each component with a view, then the page");
    (boards.pop().unwrap(), drawn)
}

/// The page's records, in order, from its artboard: a layout record and a
/// plain node under the artboard, the keyed list under the node, each
/// further artboard it declares under the list, the artboard's layout
/// style, then a machine with one empty layer.
fn page_shape(r: &Records) -> Vec<&str> {
    r.objects.iter().map(|(ty, _)| ty.as_str()).collect()
}

/// After every component's artboard the file holds one more: the page
/// every presentation is drawn in. A plain node under it holds a keyed
/// list flagged as the page's rows, which declares the artboard of each
/// component a route presents, once, in the order of the routes: the
/// first as the list's own row artboard, each further one as a child
/// record naming it. A component only used inside another is not
/// declared. The page always has a machine, with one layer and no
/// listener, so a row's events reach the host.
///
/// Oracle: the runtime's driver page (`docs/page-player.md`, "Driver
/// pages"; its fixture `driver_page_fixture`), and the program's routes.
#[test]
fn the_page_is_the_last_artboard_and_declares_each_presented_component() {
    let files = [("main.pr", PRESENTED)];
    let (plan, _, scene) = compile_with_scene_components_in_file(&files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let (r, drawn) = page_of(&plan, &scene);
    let artboard = |name: &str| drawn.iter().find(|(one, _)| one == name).unwrap_or_else(|| panic!("no artboard for {name}")).1;
    assert_eq!(
        page_shape(&r),
        [
            "ArtboardBase",
            "LayoutCssStyleBase",
            "NodeBase",
            "ArtboardComponentListBase",
            "KeyedRowArtboardBase",
            "LayoutComponentStyleBase",
            "StateMachineBase",
            "StateMachineLayerBase",
            "EntryStateBase",
            "AnyStateBase",
            "ExitStateBase",
        ]
    );
    assert_eq!(r.unsigned(1, "parentId"), Some(0));
    assert_eq!(r.unsigned(2, "parentId"), Some(0), "the plain node is the artboard's");
    assert_eq!(r.unsigned(3, "parentId"), Some(2), "the list is the node's");
    assert_eq!(r.unsigned(3, "rowArtboardId"), Some(artboard("First")));
    assert_eq!(r.get(3, "isPageRows"), Some(&D::Bool(true)));
    assert_eq!(r.unsigned(4, "parentId"), Some(3));
    assert_eq!(r.unsigned(4, "artboardId"), Some(artboard("Second")), "`Inner` is not declared");
    assert_eq!(r.unsigned(0, "styleId"), Some(5));
    assert_eq!(r.unsigned(5, "parentId"), Some(0));

    // A plan with a router declares the one component its rows show.
    let files = [("main.pr", ROUTED)];
    let (plan, _, scene) = compile_with_scene_components_in_file(&files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let (r, drawn) = page_of(&plan, &scene);
    assert_eq!(drawn.len(), 1);
    assert_eq!(r.unsigned(3, "rowArtboardId"), Some(drawn[0].1));
    assert!(!page_shape(&r).contains(&"KeyedRowArtboardBase"), "one component, declared once");
}

/// A program whose routes present no component with a view has no page:
/// its records are its components' artboards alone.
#[test]
fn no_page_when_nothing_a_route_presents_is_drawn() {
    let source = "\
event client opened()

component App
  state n = 0

  on opened
    bump

  action bump
    n = n + 1

component Lone
  view
    text \"alone\"
";
    let files = [("main.pr", source)];
    let (_, _, scene) = compile_with_scene_components_in_file(&files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(artboards(&scene).len(), scene.addresses.components().len(), "no page");
}

/// A plan with a router whose two rows show `Card`.
const ROUTED: &str = "routes nav
  plans \"/plans\"
  detail \"/detail/:id\"

event client opened()

component App
  on opened
    open

  action open
    nav = push(nav, path(\"plans\"))

  action close
    nav = empty(nav)
    exit

  view
    for e in stack(nav) key=e.id
      if e.name == \"plans\"
        Card(title=\"Plans\", close=close)  presentation=\"sheet\" swipe=\"close\"
      if e.name == \"detail\"
        Card(title=e.params.id, close=close)  presentation=\"cover\"

component Card
  props
    title: string
    close: action

  view
    column
      text title id=\"title\"
      button press=close id=\"close\"
        text \"Close\"
";

/// Stillwater's paywall shows its cards with one `for`: one keyed list,
/// under the box a screen reader hears as the radio group "Plan", whose
/// rows are made from `PlanCard`'s artboard, and no use of the card is
/// left. Its region is the paywall's one `for`, whose one arm shows
/// `PlanCard` and whose key reads the item's first field, its plan, a
/// value of an enum.
///
/// Oracle: `paywall.pr` (`for choice in plans key=choice.plan` inside the
/// `column role="radiogroup" label="Plan"`, the shape `Choice` with `plan:
/// Plan` first), and the engine's radio group role, 16.
#[test]
fn stillwater_s_cards_are_one_keyed_list_of_plan_cards_in_the_plan_group() {
    let files = [
        ("main.pr", include_str!("../fixtures/stillwater/main.pr")),
        ("main.test.pr", include_str!("../fixtures/stillwater/main.test.pr")),
        ("paywall.pr", include_str!("../fixtures/stillwater/paywall.pr")),
        ("plan-card.pr", include_str!("../fixtures/stillwater/plan-card.pr")),
        ("screens.pr", include_str!("../fixtures/stillwater/screens.pr")),
        ("done.pr", include_str!("../fixtures/stillwater/done.pr")),
    ];
    let (plan, _, scene) = compile_with_scene_components_in_file(&files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let t = plan.tables();
    let named = |name: &str| {
        let at = t.components.iter().position(|row| t.string(row.name) == Some(name)).expect(name);
        primer_plan::ComponentId(u32::try_from(at).unwrap())
    };
    let (paywall, card) = (named("Paywall"), named("PlanCard"));
    let paywall_table = scene.addresses.component(paywall).expect("the paywall's table");
    let card_table = scene.addresses.component(card).expect("the card's table");
    let r = &artboards(&scene)[paywall_table.artboard as usize];
    let lists: Vec<usize> = (0..r.objects.len()).filter(|at| r.objects[*at].0 == "ArtboardComponentListBase").collect();
    let [list] = lists[..] else { panic!("one list: {:?}", r.objects) };
    assert_eq!(r.unsigned(list, "rowArtboardId"), Some(card_table.artboard), "the card's artboard");
    assert!(!r.objects.iter().any(|(ty, _)| ty == "NestedArtboardLayoutBase"), "no use of the card is left");
    let parent = r.unsigned(list, "parentId").expect("a parent") as usize;
    let [group] = r.children(parent, "SemanticDataBase")[..] else { panic!("one record under the list's box") };
    assert_eq!((r.unsigned(group, "role"), r.get(group, "label")), (Some(16), Some(&D::String("Plan".to_owned()))), "the radio group");

    let regions = t.regions_of(paywall).expect("its regions");
    let start = t.components[paywall.0 as usize].regions.start;
    let fors: Vec<(usize, &primer_plan::RegionRow)> = regions.iter().enumerate().filter(|(_, region)| region.kind == primer_plan::RegionKind::For).collect();
    let [(at, region)] = fors[..] else { panic!("one `for`: {regions:?}") };
    let arms = t.arms_of(primer_plan::RegionId(start + u32::try_from(at).unwrap())).expect("its arms");
    let [arm] = arms else { panic!("one arm: {arms:?}") };
    assert!(matches!(arm.shows, primer_plan::Shows::Component { component, .. } if component == card), "{arm:?}");
    let fields = t.fields_of(region.item.expect("the item's type")).expect("a shape");
    assert!(matches!(t.type_kind(fields[0].ty), Some(primer_plan::TypeKind::Enum { .. })), "its plan, a value of an enum");
    let key = t.body(region.key.expect("a key")).expect("the key's code");
    assert!(key.starts_with(&[primer_plan::Instr::Param(0), primer_plan::Instr::Field(0)]), "the item's plan: {key:?}");
}

/// A `none` row writes nothing of its own: [`ROUTED`] with its second row
/// shown as `none` compiles to the records, addresses and scene names it
/// compiles to with that row a push, and its plan differs only in the
/// row's presentation.
///
/// Oracle: the transitions spec, "A cut with no overrides writes no
/// timelines" (`specs/experience-screen-transitions-spec.md`, Step
/// timelines and flights).
#[test]
fn a_none_row_writes_what_a_push_row_writes() {
    let shown = |presentation: &str| {
        let source = ROUTED.replace("presentation=\"cover\"", &format!("presentation=\"{presentation}\""));
        assert_ne!(source, ROUTED, "the second row's word");
        let files = [("main.pr", source.as_str())];
        compile_with_scene(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{presentation}:\n{}", refused.text(&files)))
    };
    let (none, none_names, none_scene) = shown("none");
    let (push, push_names, push_scene) = shown("push");
    assert!(none_scene == push_scene, "the same records, assets and addresses");
    assert_eq!(none_names, push_names);
    let mut tables = none.tables().clone();
    assert_eq!(tables.stack_routes[1].presentation, Presentation::None);
    tables.stack_routes[1].presentation = Presentation::Push;
    assert!(&tables == push.tables(), "the plan differs from the push's in more than the presentation");
}

/// [`ROUTED`] with its second row showing `Detail`, a component of its
/// own, by the presentation `shown`.
fn detail_shown(shown: &str) -> (Plan, SceneNames, Scene) {
    let row = "Card(title=e.params.id, close=close)  presentation=\"cover\"";
    assert!(ROUTED.contains(row), "the second row");
    let source = ROUTED.replace(row, &format!("Detail(close=close)  presentation=\"{shown}\""))
        + "
component Detail
  props
    close: action

  view
    column id=\"detail\" padding=16
      button press=close id=\"close\"
        text \"Close\"
";
    let files = [("main.pr", source.as_str())];
    compile_with_scene_components_in_file(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("{shown}:\n{}", refused.text(&files)))
}

/// The names of the records of type `ty`, in order.
fn names_of<'r>(r: &'r Records, ty: &str) -> Vec<&'r str> {
    (0..r.objects.len())
        .filter(|at| r.objects[*at].0 == ty)
        .map(|at| match r.get(at, "name") {
            Some(D::String(name)) => name.as_str(),
            other => panic!("a {ty} named {other:?}"),
        })
        .collect()
}

/// A component a `fade` row presents carries its fade, and nothing else
/// changes: every other artboard's records and addresses are byte for
/// byte the ones the row compiles to as a push. The faded component's
/// view is drawn in a fade box under its artboard, a block as large as
/// the artboard, whose first child is a backdrop that is not shown and
/// paints beneath the view; its machine has the step contract's two
/// number inputs, a layer for each half, a timeline for each, named by
/// the event each half reports when it ends, one of the pose at rest and
/// one that keys nothing, which a state at rest plays;
/// and its address table holds the length of each half, a
/// step's default length.
///
/// Oracle: the step contract (`primer_plan::step_inputs`), the step
/// defaults file (`packages/models/src/schemas/journey-step-defaults.json`)
/// and the transitions spec's fade, which fades the arriving screen in
/// over a backdrop (`specs/experience-screen-transitions-spec.md`,
/// Presentation).
#[test]
fn a_fade_row_s_component_carries_its_fade_and_nothing_else_changes() {
    use primer_plan::step_inputs::{ENTER_DONE_EVENT, EXIT_DONE_EVENT, PHASE_INPUT, STEP_INPUT};
    let (plan, names, faded) = detail_shown("fade");
    let (_, _, pushed) = detail_shown("push");
    let t = plan.tables();
    let detail = t.stack_routes[1].component;
    let at = faded.addresses.component(detail).expect("Detail's table").artboard as usize;
    let (faded_boards, pushed_boards) = (artboards(&faded), artboards(&pushed));
    assert_eq!(faded_boards.len(), pushed_boards.len());
    for (n, (one, other)) in faded_boards.iter().zip(&pushed_boards).enumerate() {
        if n != at {
            assert!(one.objects == other.objects, "artboard {n} changed with Detail's fade");
        }
    }
    for (one, other) in faded.addresses.components().iter().zip(pushed.addresses.components()) {
        if one.component == detail {
            let defaults = rive_compiler_core::step_defaults::step_defaults();
            let timing = one.timing().expect("Detail's timing");
            assert_eq!((timing.enter.duration_ms, timing.exit.duration_ms), (defaults.duration_ms, defaults.duration_ms));
            assert_eq!(other.timing(), None, "a push carries no presentation timing");
        } else {
            assert!(one == other, "the table of component {} changed with Detail's fade", one.component.0);
        }
    }

    let r = &faded_boards[at];
    let root = faded.addresses.component(detail).and_then(|one| one.object(names.object(detail, "detail").expect("Detail's root"))).expect("its box") as usize;
    let fade_box = r.unsigned(root, "parentId").expect("the root's parent") as usize;
    assert_eq!(r.objects[fade_box].0, "LayoutComponentBase");
    assert_eq!(r.unsigned(fade_box, "parentId"), Some(0), "the fade box is the artboard's");
    let css = r.child(fade_box, "LayoutCssStyleBase");
    assert_eq!(r.unsigned(css, "display"), Some(4), "a flow-root");
    assert_eq!((r.number(css, "widthPercent"), r.number(css, "heightPercent")), (Some(100.0), Some(100.0)));
    let boxes = r.children(fade_box, "LayoutComponentBase");
    let [backdrop, view] = boxes[..] else { panic!("the backdrop and the view under the fade box: {boxes:?}") };
    assert_eq!(view, root);
    let backdrop_css = r.child(backdrop, "LayoutCssStyleBase");
    assert_eq!(r.unsigned(backdrop_css, "display"), Some(3), "the backdrop is not shown at rest: `display: none`");
    assert_eq!(r.unsigned(backdrop_css, "position"), Some(2), "absolute");
    assert_eq!((r.unsigned(backdrop_css, "zIndexKind"), r.number(backdrop_css, "zIndex")), (Some(1), Some(-1.0)), "beneath the view: `z-index: -1`");

    assert_eq!(names_of(r, "StateMachineNumberBase"), [PHASE_INPUT, STEP_INPUT]);
    assert_eq!(names_of(r, "LinearAnimationBase"), [ENTER_DONE_EVENT, EXIT_DONE_EVENT, "rest", "still"]);
    let layers: Vec<Option<&str>> = (0..r.objects.len())
        .filter(|at| r.objects[*at].0 == "StateMachineLayerBase")
        .map(|at| match r.get(at, "name") {
            Some(D::String(name)) => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(layers.iter().filter(|name| matches!(name, Some("entering" | "exiting"))).count(), 2, "{layers:?}");
    let events = names_of(r, "EventBase");
    assert!(events.contains(&ENTER_DONE_EVENT) && events.contains(&EXIT_DONE_EVENT), "{events:?}");
}

/// A `calc()` that reads no inset is worked out when compiling: the file
/// and the plan are byte for byte the ones the numbers it gives write, in
/// a length, a quoted list of sides and a margin, on a tag and in a style.
///
/// Oracle: CSS's `calc()` of numbers alone is the number it gives:
/// `calc(8 * 2 + 4)` is 20, `calc(12 / 2)` is 6, `calc(-(2) + 6)` is 4 and
/// `calc(10 / 4)` is 2.5.
#[test]
fn a_calc_of_numbers_writes_what_its_number_writes() {
    let page = |height: &str, padding: &str, margin: &str| {
        format!(
            "style Card\n  margin-top={margin}\n\ncomponent Page\n  props\n    close: action\n\n  view\n    column id=\"page\" height={height} padding={padding}\n      box class=Card id=\"card\"\n"
        )
    };
    let worked = compiled(&page("\"calc(8 * 2 + 4)\"", "\"calc(12 / 2) calc(-(2) + 6)\"", "\"calc(10 / 4)\""));
    let plain = compiled(&page("20", "\"6 4\"", "2.5"));
    assert_eq!(worked.0.dump(), plain.0.dump(), "the plans");
    assert!(worked.2.file == plain.2.file, "the files, byte for byte");
    assert!(written_by_machine(&worked.0, &worked.1, &worked.2, "page").is_empty());
}

/// A length that reads an inset is the machine's: one binding for each
/// longhand that reads one, each a number in every record it sets, and
/// the records hold what reads none. A side of a quoted list stands on
/// its own longhand: Stillwater's page reads an inset on every side, and
/// the counter's column on its top alone; a style chosen as the view runs
/// is still one binding; a use's margin that reads one is the host's, as
/// any placement the machine works out is.
#[test]
fn a_length_that_reads_an_inset_is_the_machine_s() {
    let page = "\
style Roomy
  padding-left=\"calc(env(safe-area-inset-left) + 32)\"
style Tight
  padding-left=8

component Tile
  view
    column id=\"face\"

component Page
  props
    close: action

  state on = true

  view
    column id=\"page\" padding=\"calc(env(safe-area-inset-top) + 64) calc(env(safe-area-inset-right) + 24) calc(env(safe-area-inset-bottom) + 34) calc(env(safe-area-inset-left) + 24)\"
      column id=\"counter\" padding=\"calc(env(safe-area-inset-top) + 24) 24 24\"
      box class=(on ? Roomy : Tight) id=\"chosen\"
      Tile margin=\"calc(env(safe-area-inset-top) * 2) 0\" id=\"tile\"
";
    let (plan, names, scene) = compiled(page);
    let t = plan.tables();
    let page_id = t.stack_routes[0].component;
    let addresses = scene.addresses.component(page_id).expect("the page's table");
    // Each key the machine writes of `id`, by name, and how many records
    // it sets.
    let keys = |id: &str| {
        let object = names.object(page_id, id).unwrap_or_else(|| panic!("no element {id}"));
        let mut keys: Vec<(String, usize)> =
            addresses.properties().iter().filter(|one| one.object == object).map(|one| (t.string(one.key).unwrap().to_owned(), one.targets.len())).collect();
        keys.sort();
        keys
    };
    let written = |list: &[&str]| list.iter().map(|key| ((*key).to_owned(), 2)).collect::<Vec<_>>();
    assert_eq!(
        keys("page"),
        written(&["padding-bottom", "padding-left", "padding-right", "padding-top"]),
        "the four sides that read an inset, each its points and its percent"
    );
    assert_eq!(keys("counter"), written(&["padding-top"]), "the one side that reads an inset");
    assert_eq!(keys("chosen"), written(&["padding-left"]), "one binding for the chosen style");
    assert_eq!(keys("tile"), written(&["margin-bottom", "margin-top"]), "the use's margin, top and bottom");
    let boards = artboards(&scene);
    let r = &boards[addresses.artboard as usize];
    let css = r.child(r.named("counter"), "LayoutCssStyleBase");
    let [_, right, bottom, left] = sides_of(r, css, "padding");
    assert_eq!((right, bottom, left), (Some(24.0), Some(24.0), Some(24.0)), "the sides that read no inset are the records'");
}

/// A length in `rem` is the machine's, read from the person's text size:
/// each binding that writes one reads the text size and nothing else, a
/// `calc()` that adds an inset reads both, and what is written in plain
/// numbers beside them is the records'.
#[test]
fn a_length_in_rem_reads_the_text_size() {
    let page = "\
style Title
  font-size=\"1.88rem\" line-height=\"2.24rem\" letter-spacing=-0.4

component Page
  props
    close: action

  view
    column id=\"page\" padding-top=\"calc(env(safe-area-inset-top) + 1.41rem)\" gap=12
      text \"Choose a plan\" class=Title id=\"title\"
      box id=\"pad\" padding=\"0 1.18rem\" height=\"calc(2.36rem + 12)\" border-radius=8
";
    let (plan, names, scene) = compiled(page);
    let t = plan.tables();
    let page_id = t.stack_routes[0].component;
    let reads = |id: &str, key: &str| {
        let object = names.object(page_id, id).unwrap_or_else(|| panic!("no element {id}"));
        let at = t
            .bindings
            .iter()
            .position(|binding| binding.component == page_id && binding.object == object && t.string(binding.key) == Some(key))
            .unwrap_or_else(|| panic!("no binding of `{key}` on {id}"));
        let mut reads = plan.binding_reads(BindingId(u32::try_from(at).expect("a binding's place"))).to_vec();
        reads.sort();
        reads
    };
    let text_size = vec![Read::Env(EnvField::TextSize)];
    assert_eq!(reads("title", "font-size"), text_size, "a size in `rem`");
    assert_eq!(reads("title", "line-height"), text_size, "a line's height in `rem`");
    assert_eq!(reads("pad", "padding-right"), text_size, "a quoted side in `rem`");
    assert_eq!(reads("pad", "padding-left"), text_size, "a quoted side in `rem`");
    assert_eq!(reads("pad", "height"), text_size, "`rem` and points");
    let mut both = vec![Read::Env(EnvField::TextSize), Read::Env(EnvField::InsetTop)];
    both.sort();
    assert_eq!(reads("page", "padding-top"), both, "an inset and the text size");
    let keys = |id: &str| written_by_machine(&plan, &names, &scene, id).into_iter().map(|(key, _)| key).collect::<Vec<_>>();
    assert_eq!(keys("title"), ["font-size", "line-height"], "the plain letter spacing is the records'");
    assert_eq!(keys("pad"), ["height", "padding-left", "padding-right"], "the plain sides and radius are the records'");
    assert_eq!(keys("page"), ["padding-top"], "the plain gap is the records'");
}

/// A side written after `padding` or `margin` replaces that one side, and
/// a side a style's part, a style it starts from or an element's own
/// attribute gives changes that one side and no other: a `:disabled` or
/// `:checked` part written out false gives nothing, a style's own side
/// wins over its base's `padding` written after it, and a side written
/// before `padding` is replaced by it. Where two chosen styles agree on a
/// side it is written out; where they do not, the machine writes it.
///
/// Oracle: CSS Cascade 4: a shorthand sets each of its longhands; over one
/// longhand of equal weight the later declaration wins, and a rule that
/// does not match (`:disabled` on an enabled control, `:checked` on one
/// not checked) sets nothing. CSS Box Model 3: two values are the top and
/// bottom's then the sides'.
#[test]
fn a_side_written_later_wins_and_a_part_that_does_not_hold_sets_none() {
    let page = "\
style Pad
  padding=\"12 24\"
  :disabled
    padding-top=0
  :checked
    padding-left=4
style Base
  padding-top=1
  padding=\"10 20\"
style Own from Base
  padding-top=2
style Narrow
  padding=\"4 8\"
style Wide
  padding=\"4 9\"

component Page
  props
    close: action

  state on = true

  view
    column
      button press=close class=Pad disabled=false id=\"enabled\"
        text \"A\"
      button press=close class=Pad disabled=true id=\"disabled\"
        text \"B\"
      row role=\"radiogroup\" label=\"Plan\"
        button role=\"radio\" checked=false press=close class=Pad id=\"unchecked\"
          text \"C\"
        button role=\"radio\" checked=true press=close class=Pad id=\"checked\"
          text \"D\"
      box class=Own id=\"own\"
      box padding=24 padding-top=0 id=\"later\"
      box padding-top=0 padding=24 id=\"earlier\"
      box margin=\"8 16\" margin-left=2 id=\"margin\"
      box class=(on ? Narrow : Wide) id=\"agreed\"
";
    let (plan, names, scene) = compiled(page);
    let r = Records::of(&scene);
    let padding = |id: &str| sides_of(&r, r.child(r.named(id), "LayoutCssStyleBase"), "padding");
    assert_eq!(padding("enabled"), [Some(12.0), Some(24.0), Some(12.0), Some(24.0)], "`:disabled` written out false gives nothing");
    assert_eq!(padding("disabled"), [Some(0.0), Some(24.0), Some(12.0), Some(24.0)], "`:disabled` written out true gives the top");
    assert_eq!(padding("unchecked"), [Some(12.0), Some(24.0), Some(12.0), Some(24.0)], "`:checked` written out false gives nothing");
    assert_eq!(padding("checked"), [Some(12.0), Some(24.0), Some(12.0), Some(4.0)], "`:checked` written out true gives the left");
    assert_eq!(padding("own"), [Some(2.0), Some(20.0), Some(10.0), Some(20.0)], "the style's own side over its base's `padding`");
    assert_eq!(padding("later"), [Some(0.0), Some(24.0), Some(24.0), Some(24.0)], "the side written after");
    assert_eq!(padding("earlier"), [Some(24.0); 4], "the side written before");
    let margin = sides_of(&r, r.child(r.named("margin"), "LayoutCssStyleBase"), "margin");
    assert_eq!(margin, [Some(8.0), Some(16.0), Some(8.0), Some(2.0)], "a margin's side written after");
    let agreed = padding("agreed");
    assert_eq!((agreed[0], agreed[2]), (Some(4.0), Some(4.0)), "the sides the styles agree on");
    let keys = |id: &str| written_by_machine(&plan, &names, &scene, id).into_iter().map(|(key, _)| key).collect::<Vec<_>>();
    assert_eq!(keys("agreed"), ["padding-left", "padding-right"], "the sides they do not agree on");
    for id in ["enabled", "disabled", "unchecked", "checked", "own", "later", "earlier", "margin"] {
        assert!(keys(id).iter().all(|key| !key.starts_with("padding") && !key.starts_with("margin")), "{id}: written out");
    }
}

/// A text with no `font-size` is `1rem`, as one written `font-size="1rem"`
/// is: the same records, a style of 16 points and its face drawn for 16
/// until the machine writes the person's size, and a binding that reads
/// the text size alone. The view's first text with no size holds that
/// binding; every other text with none, a button's words among them, is
/// one more target of its address, so the view has one binding for them
/// all and each record still has one writer.
///
/// Oracle: CSS Values 4, a `rem` is the root's font size, here the
/// person's text size; the records a written `1rem` gives, which the
/// machine writes over in the first step.
#[test]
fn a_text_with_no_size_is_the_records_and_binding_of_one_rem() {
    let page = "\
component Page
  props
    close: action

  view
    column id=\"page\"
      text \"Aa\" id=\"plain\"
      text \"Aa\" id=\"one\" font-size=\"1rem\"
      button press=close id=\"close\"
        text \"Close\" id=\"label\"
";
    let (plan, names, scene) = compiled(page);
    let r = Records::of(&scene);
    let paint = |id: &str| r.child(r.child(r.named(id), "TextBase"), "TextStylePaintBase");
    let looks = |id: &str| (r.number(paint(id), "fontSize"), axes(&r, paint(id)), r.get(paint(id), "lineHeight").cloned());
    assert_eq!(looks("plain"), looks("one"), "the same records");
    assert_eq!(looks("label"), looks("one"), "a button's words too");
    assert_eq!(r.number(paint("plain"), "fontSize"), Some(16.0), "until the machine writes it");

    let t = plan.tables();
    let page_id = t.stack_routes[0].component;
    let object = |id: &str| names.object(page_id, id).unwrap_or_else(|| panic!("no element {id}"));
    let sized: Vec<usize> = (0..t.bindings.len()).filter(|at| t.bindings[*at].component == page_id && t.string(t.bindings[*at].key) == Some("font-size")).collect();
    assert_eq!(
        sized.iter().map(|at| t.bindings[*at].object).collect::<Vec<_>>(),
        [ObjectId(0), object("one")],
        "one unconditional sizer on the root object, and the one written: no per-text binding for plain or the button's words"
    );
    for at in sized {
        let reads = plan.binding_reads(BindingId(u32::try_from(at).expect("a binding's place"))).to_vec();
        assert_eq!(reads, vec![Read::Env(EnvField::TextSize)], "the text size alone");
    }
    let targets = |target_object: ObjectId| -> Vec<(usize, ValueKind)> {
        let addresses = scene.addresses.component(page_id).expect("the page's table");
        let found: Vec<_> = addresses.properties().iter().filter(|one| one.object == target_object && t.string(one.key) == Some("font-size")).collect();
        let [one] = found[..] else { panic!("`font-size` of {target_object:?} has one address: {}", found.len()) };
        one.targets.iter().map(|target| (target.local_id as usize, target.kind)).collect()
    };
    // A text's style, then its face's axes: its weight, then its optical
    // size, which follows its size.
    let style_and_face = |id: &str| [(paint(id), ValueKind::Size), (r.children(paint(id), "TextStyleAxisBase")[1], ValueKind::Size)];
    assert_eq!(targets(object("one")), style_and_face("one"), "its size, and its face drawn for it");
    assert_eq!(targets(ObjectId(0)), [style_and_face("plain"), style_and_face("label")].concat(), "plain, and the button's words");
}

/// A `spacer` is a `box` whose look starts with `flex-grow` 1: its layout
/// record is the one a `box flex-grow=1` in the same place has. Its own
/// grow, `flex` or a size on its parent's main axis wins, and a size
/// across that axis does not. A grow it writes is accepted and written
/// as it is.
///
/// Oracle: the records of the `box flex-grow=1` beside each spacer, and
/// the grows the program writes.
#[test]
fn a_spacer_s_records_are_a_box_that_grows() {
    let page = "\
component Page
  props
    close: action

  view
    column
      row id=\"bar\"
        text \"A\"
        spacer id=\"gap\"
        box id=\"grown\" flex-grow=1
        spacer id=\"double\" flex-grow=2
        spacer id=\"shared\" flex=3
        spacer id=\"wide\" width=20
        spacer id=\"tall\" height=4
      column id=\"down\" height=200
        spacer id=\"spacer_down\" width=4
        box id=\"grown_down\" flex-grow=1 width=4
        spacer id=\"high\" height=20
";
    let (plan, names, scene) = compiled(page);
    let r = Records::of(&scene);
    let css = |id: &str| r.child(r.named(id), "LayoutCssStyleBase");
    // Its layout record, less the parent each names.
    let layout = |id: &str| {
        let mut layout: Vec<(String, D)> = r.objects[css(id)].1.iter().filter(|(symbol, _)| !symbol.contains("parentId")).cloned().collect();
        layout.sort_by(|(one, _), (two, _)| one.cmp(two));
        layout
    };
    assert_eq!(layout("gap"), layout("grown"), "in a row");
    assert_eq!(layout("spacer_down"), layout("grown_down"), "in a column, with a width across it");
    assert_eq!(r.number(css("gap"), "flexGrow"), Some(1.0));
    assert_eq!(r.number(css("double"), "flexGrow"), Some(2.0), "its own grow");
    assert_eq!(r.number(css("shared"), "flexGrow"), Some(3.0), "its own `flex`");
    assert_eq!(r.number(css("wide"), "flexGrow"), None, "a width along a row: no grow");
    assert_eq!(r.number(css("tall"), "flexGrow"), Some(1.0), "a height across a row: it still grows");
    assert_eq!(r.number(css("high"), "flexGrow"), None, "a height down a column: no grow");
    for id in ["gap", "double", "shared", "wide", "spacer_down", "high"] {
        assert!(written_by_machine(&plan, &names, &scene, id).is_empty(), "{id}: written out");
    }
}

/// A `scroll` is its viewport: its box keeps its name and its look, and
/// its layout record gains `overflowY` 3, scroll, and no `position`. What
/// it holds is in one content box under it, the compiler's own: no name,
/// a layout record that makes it a `flow-root`, border-box, 100% wide and
/// 100% tall and says nothing else, a layout style, and a scroll
/// constraint, vertical, that takes a press moving 10 points as a
/// drag and names the file's first scroll physics. The file holds one
/// elastic scroll physics, at the engine's defaults, right after the
/// backboard. A page with no `press` and no use has a machine when it
/// holds a `scroll`; a file with no `scroll` holds no physics.
#[test]
fn a_scroll_is_a_viewport_over_a_content_box() {
    let page = "\
component Page
  props
    close: action

  view
    scroll id=\"page\" width=\"100%\" height=\"100%\" padding=24 background-color=#0d1214
      column id=\"content\" min-height=\"100%\"
        text \"Terms of use\" id=\"terms\"
";
    let (_, _, scene) = compiled(page);
    let all = Records::all(&scene);
    assert_eq!(all[0].0, "BackboardBase");
    assert_eq!((all[1].0.as_str(), all[1].1.len()), ("ElasticScrollPhysicsBase", 0), "the physics after the backboard, at its defaults");
    assert_eq!(all.iter().filter(|(ty, _)| ty.ends_with("ScrollPhysicsBase")).count(), 1, "one physics in the file");

    let r = Records::of(&scene);
    assert!(r.objects.iter().any(|(ty, _)| ty == "StateMachineBase"), "a page that scrolls has a machine");
    let viewport = r.named("page");
    let css = r.child(viewport, "LayoutCssStyleBase");
    assert_eq!(r.unsigned(css, "overflowY"), Some(3), "overflow-y: scroll");
    assert_eq!(r.unsigned(css, "display").unwrap_or(0), 0, "a block");
    assert_eq!(r.get(css, "position"), None, "no position on the viewport");
    assert_eq!((r.unsigned(css, "heightKind"), r.number(css, "heightPercent")), (Some(7), Some(100.0)), "its own height");
    assert_eq!(r.number(css, "paddingTop"), Some(24.0), "its own padding");
    r.child(viewport, "FillBase");

    let content = r.child(viewport, "LayoutComponentBase");
    assert_eq!(r.get(content, "name"), None, "the content box is the compiler's own");
    let content_css = r.child(content, "LayoutCssStyleBase");
    assert_eq!(r.unsigned(content_css, "display"), Some(4), "a flow-root");
    assert_eq!(r.unsigned(content_css, "boxSizing"), Some(1), "border-box");
    assert_eq!((r.unsigned(content_css, "widthKind"), r.number(content_css, "widthPercent")), (Some(7), Some(100.0)), "as wide as the viewport's content box");
    assert_eq!((r.unsigned(content_css, "heightKind"), r.number(content_css, "heightPercent")), (Some(7), Some(100.0)), "as tall as the viewport's content box");
    assert_eq!(r.objects[content_css].1.len(), 7, "nothing but its parent, display, box sizing, width and height: {:?}", r.objects[content_css]);
    let style = r.child(content, "LayoutComponentStyleBase");
    assert_eq!(r.unsigned(content, "styleId"), Some(u32::try_from(style).unwrap()));
    let constraint = r.child(content, "ScrollConstraintBase");
    assert_eq!(r.unsigned(constraint, "directionValue"), Some(1), "vertical");
    assert_eq!(r.number(constraint, "threshold"), Some(10.0));
    assert_eq!(r.unsigned(constraint, "physicsId"), Some(0), "the file's first physics");

    let column = r.named("content");
    assert_eq!(r.unsigned(column, "parentId"), Some(u32::try_from(content).unwrap()), "what the scroll holds is in its content box");
    assert!(r.children(viewport, "LayoutComponentBase") == [content], "and nothing else is under the viewport");

    let (_, _, plain) = compiled("component Page\n  props\n    close: action\n\n  view\n    column\n      text \"Hi\"\n");
    assert!(!Records::all(&plain).iter().any(|(ty, _)| ty.ends_with("ScrollPhysicsBase")), "no `scroll`, no physics");
}

/// A program whose route shows `Home` as `presented`, whose view is
/// `view`, beside a component holding a `scroll` (`Long`), one that uses
/// it (`Wrapper`), and a row component holding one (`Line`).
fn shown_as(presented: &str, view: &str) -> String {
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
      Home(close=leave)  {presented}

component Home
  props
    close: action
  view
{view}
component Long
  view
    scroll height=320
      text \"Terms of use\"

component Wrapper
  view
    column
      Long

component Line
  props
    n: number
  view
    scroll height=40
      text `${{n}}`
"
    )
}

/// A component shown with `sheet` compiles with a `scroll` straight in its
/// view, in a component it uses, in a component that one uses, and in the
/// component a `for` in it shows. Its records and the names of what the
/// plan writes are the ones it compiles to shown with `cover`, and so is
/// its plan once the route's presentation is set to `cover`.
#[test]
fn a_scroll_on_a_sheet_compiles_as_it_does_on_a_cover() {
    let views = [
        "    scroll height=\"100%\"\n      text \"Terms of use\"\n",
        "    column\n      Long\n",
        "    column\n      Wrapper\n",
        "    column\n      for n in [1, 2] key=n\n        Line(n=n)\n",
    ];
    for view in views {
        let shown = |presented: &str| {
            let source = shown_as(presented, view);
            let files = [("main.pr", source.as_str())];
            compile_with_scene(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{presented}:\n{view}{}", refused.text(&files)))
        };
        let (sheet, sheet_names, sheet_scene) = shown("presentation=\"sheet\" swipe=none");
        let (cover, cover_names, cover_scene) = shown("presentation=\"cover\"");
        assert!(sheet_scene.file == cover_scene.file, "{view}: the same records");
        assert_eq!(sheet_names, cover_names, "{view}");
        let mut tables = sheet.tables().clone();
        assert!(tables.stack_routes.iter().all(|route| route.presentation == Presentation::Sheet), "{view}: {:?}", tables.stack_routes);
        for (route, covered) in tables.stack_routes.iter_mut().zip(&cover.tables().stack_routes) {
            route.presentation = Presentation::Cover;
            route.swipe = covered.swipe;
        }
        assert!(&tables == cover.tables(), "{view}: the plan differs from the cover's in more than the presentation");
    }
}

/// An `image` writes an image record under its box, which clips it on
/// both axes (`overflow: clip`, 1), its `fit` the engine's number for it
/// (contain 1, cover 2, fill 7), with a layout participant and a layout
/// record that fills the box's content box (percent 7, 100 on each side)
/// beneath it, naming a picture
/// asset of the file by its position among the file's assets. Each asset
/// holds no bytes: it is named by its path and carries the picture's size
/// in pixels from the folder's row, once however many images show it. The
/// scene lists the assets in the same order: the platform font first, for
/// the page's text, then each picture as the page first shows it.
///
/// Oracle: the engine's fit numbers (`ImageFit` in the runtime's
/// `shapes/image.rs`), the record a box's filling picture is found by
/// (`LayoutComponent::css_picture_host`), and the rows handed in.
#[test]
fn an_image_names_its_picture_s_asset_with_its_size() {
    let page = "\
component Page
  props
    close: action

  view
    column
      text \"Hello\"
      image \"assets/hero.jpg\" id=\"plain\" width=320
      image \"assets/hero.jpg\" id=\"covered\" width=320 height=120 fit=\"cover\"
      image \"assets/wide.png\" id=\"contained\" height=40 fit=\"contain\"
";
    let folder = [
        Asset { path: "assets/hero.jpg", kind: AssetKind::Picture { width: 1200, height: 800 }, bytes: 4096 },
        Asset { path: "assets/wide.png", kind: AssetKind::Picture { width: 300, height: 100 }, bytes: 512 },
        Asset { path: "assets/unshown.png", kind: AssetKind::Picture { width: 10, height: 10 }, bytes: 64 },
    ];
    let files = [("main.pr", MAIN), ("page.pr", page)];
    let (_, _, scene) = compile_with_scene_components_in_file(&files, &folder, &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(
        scene.assets,
        [
            SceneAsset::PlatformFont { italic: false },
            SceneAsset::Picture { path: "assets/hero.jpg".to_string(), width: 1200, height: 800 },
            SceneAsset::Picture { path: "assets/wide.png".to_string(), width: 300, height: 100 },
        ]
    );
    let all = Records { objects: Records::all(&scene) };
    let pictures: Vec<usize> = (0..all.objects.len()).filter(|at| all.objects[*at].0 == "ImageAssetBase").collect();
    let read: Vec<(Option<&D>, Option<u32>, Option<f32>, Option<f32>)> =
        pictures.iter().map(|at| (all.get(*at, "name"), all.unsigned(*at, "assetId"), all.number(*at, "width"), all.number(*at, "height"))).collect();
    assert_eq!(
        read,
        [
            (Some(&D::String("assets/hero.jpg".to_owned())), Some(1), Some(1200.0), Some(800.0)),
            (Some(&D::String("assets/wide.png".to_owned())), Some(2), Some(300.0), Some(100.0)),
        ]
    );
    // Each is named by the asset's own key, which the host reads.
    for at in &pictures {
        assert!(all.objects[*at].1.iter().any(|(symbol, _)| symbol == "AssetBase::namePropertyKey"), "{:?}", all.objects[*at]);
    }
    // No asset carries its bytes in the file.
    assert!(all.objects.iter().all(|(ty, _)| ty != "FileAssetContentsBase"), "an asset's bytes are in the file");
    let r = Records::of(&scene);
    let image = |id: &str| {
        let at = r.child(r.named(id), "ImageBase");
        (r.unsigned(at, "assetId"), r.unsigned(at, "fit"))
    };
    assert_eq!(image("plain"), (Some(1), Some(7)), "no `fit` is `fill`");
    assert_eq!(image("covered"), (Some(1), Some(2)));
    assert_eq!(image("contained"), (Some(2), Some(1)));
    for id in ["plain", "covered", "contained"] {
        let css = r.child(r.named(id), "LayoutCssStyleBase");
        assert_eq!((r.unsigned(css, "overflowX"), r.unsigned(css, "overflowY")), (Some(1), Some(1)), "{id}");
        // The image takes part in its box's layout, filling its content
        // box, 100% by 100%, which makes the box a replaced element.
        let image = r.child(r.named(id), "ImageBase");
        r.child(image, "LayoutParticipantBase");
        let fill = r.child(image, "LayoutCssStyleBase");
        let size = (r.unsigned(fill, "widthKind"), r.number(fill, "widthPercent"), r.unsigned(fill, "heightKind"), r.number(fill, "heightPercent"));
        assert_eq!(size, (Some(7), Some(100.0), Some(7), Some(100.0)), "{id}");
    }
}

/// A `video` writes a `VideoAssetBase` record once per clip (with `sourceKey`
/// and `contentType`, and no embedded bytes), lists its poster as an
/// `ImageAssetBase` (deduplicated with `image`), and writes a `VideoBase`
/// record under its box with `assetId`, `fit`, `autoplay`, `loop`, `muted`,
/// optional `posterAssetId`, layout participant filling its box, and a
/// `SemanticDataBase` record only when `label=` is written.
#[test]
fn a_video_writes_its_asset_poster_and_playback_records() {
    let page = "\
component Page
  props
    close: action

  view
    column
      image \"assets/intro.jpg\" id=\"thumb\" width=80
      video \"assets/intro.mp4\" id=\"waiting\" width=320 height=180
      video \"assets/intro.mp4\" id=\"hero\" poster=\"assets/intro.jpg\" autoplay=true muted=true loop=true fit=\"cover\" width=320 height=180 label=\"Evening sky\"
      video \"assets/alt.mov\" id=\"mov\" fit=\"contain\" width=160 height=90
      video \"assets/alt.webm\" id=\"webm\" width=160 height=90
";
    let folder = [
        Asset { path: "assets/alt.mov", kind: AssetKind::Video { width: 640, height: 360 }, bytes: 1024 },
        Asset { path: "assets/alt.webm", kind: AssetKind::Video { width: 800, height: 450 }, bytes: 1024 },
        Asset { path: "assets/intro.jpg", kind: AssetKind::Picture { width: 1280, height: 720 }, bytes: 4096 },
        Asset { path: "assets/intro.mp4", kind: AssetKind::Video { width: 1280, height: 720 }, bytes: 65_536 },
        Asset { path: "assets/unused.mp4", kind: AssetKind::Video { width: 320, height: 180 }, bytes: 512 },
    ];
    let files = [("main.pr", MAIN), ("page.pr", page)];
    let (_, _, scene) = compile_with_scene_components_in_file(&files, &folder, &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(
        scene.assets,
        [
            SceneAsset::Picture { path: "assets/intro.jpg".to_string(), width: 1280, height: 720 },
            SceneAsset::Video { path: "assets/intro.mp4".to_string(), width: 1280, height: 720 },
            SceneAsset::Video { path: "assets/alt.mov".to_string(), width: 640, height: 360 },
            SceneAsset::Video { path: "assets/alt.webm".to_string(), width: 800, height: 450 },
        ]
    );
    let all = Records { objects: Records::all(&scene) };
    let video_assets: Vec<usize> = (0..all.objects.len()).filter(|at| all.objects[*at].0 == "VideoAssetBase").collect();
    let read_assets: Vec<(Option<&D>, Option<u32>, Option<f32>, Option<f32>, Option<&D>, Option<&D>)> = video_assets
        .iter()
        .map(|at| {
            (
                all.get(*at, "name"),
                all.unsigned(*at, "assetId"),
                all.number(*at, "width"),
                all.number(*at, "height"),
                all.get(*at, "sourceKey"),
                all.get(*at, "contentType"),
            )
        })
        .collect();
    assert_eq!(
        read_assets,
        [
            (Some(&D::String("assets/intro.mp4".to_owned())), Some(1), Some(1280.0), Some(720.0), Some(&D::String("assets/intro.mp4".to_owned())), Some(&D::String("video/mp4".to_owned()))),
            (Some(&D::String("assets/alt.mov".to_owned())), Some(2), Some(640.0), Some(360.0), Some(&D::String("assets/alt.mov".to_owned())), Some(&D::String("video/quicktime".to_owned()))),
            (Some(&D::String("assets/alt.webm".to_owned())), Some(3), Some(800.0), Some(450.0), Some(&D::String("assets/alt.webm".to_owned())), Some(&D::String("video/webm".to_owned()))),
        ]
    );
    // No video or poster carries its bytes in the file.
    assert!(all.objects.iter().all(|(ty, _)| ty != "FileAssetContentsBase"), "an asset's bytes are in the file");

    let r = Records::of(&scene);
    let read_video = |id: &str| {
        let at = r.child(r.named(id), "VideoBase");
        (
            r.unsigned(at, "assetId"),
            r.unsigned(at, "fit"),
            r.unsigned(at, "autoplay"),
            r.get(at, "loop").cloned(),
            r.get(at, "muted").cloned(),
            r.unsigned(at, "posterAssetId"),
        )
    };
    assert_eq!(read_video("waiting"), (Some(1), Some(7), Some(0), Some(D::Bool(false)), Some(D::Bool(false)), None));
    assert_eq!(read_video("hero"), (Some(1), Some(2), Some(1), Some(D::Bool(true)), Some(D::Bool(true)), Some(0)));
    assert_eq!(read_video("mov"), (Some(2), Some(1), Some(0), Some(D::Bool(false)), Some(D::Bool(false)), None));
    assert_eq!(read_video("webm"), (Some(3), Some(7), Some(0), Some(D::Bool(false)), Some(D::Bool(false)), None));

    // Layout clipping and 100% x 100% participant match `image`.
    for id in ["waiting", "hero", "mov", "webm"] {
        let css = r.child(r.named(id), "LayoutCssStyleBase");
        assert_eq!((r.unsigned(css, "overflowX"), r.unsigned(css, "overflowY")), (Some(1), Some(1)), "{id}");
        let node = r.child(r.named(id), "VideoBase");
        r.child(node, "LayoutParticipantBase");
        let fill = r.child(node, "LayoutCssStyleBase");
        let size = (r.unsigned(fill, "widthKind"), r.number(fill, "widthPercent"), r.unsigned(fill, "heightKind"), r.number(fill, "heightPercent"));
        assert_eq!(size, (Some(7), Some(100.0), Some(7), Some(100.0)), "{id}");
    }

    // Semantics: no record without `label=`; role 0 with label when labeled.
    assert!(r.children(r.named("waiting"), "SemanticDataBase").is_empty());
    let sem = r.child(r.named("hero"), "SemanticDataBase");
    assert_eq!(r.unsigned(sem, "role"), Some(0));
    assert_eq!(r.get(sem, "label"), Some(&D::String("Evening sky".to_owned())));
}

/// A `symbol "close"` is its box and, under it, Lucide's `x` in thirteen
/// records: the drawing's box, a block 24 by 24 in points with its layout
/// record and its layout style, which the engine places in the box's
/// content box; under it a node that places the drawing's 24 by 24 view
/// box there at a scale of 1, one shape with the drawing's two lines,
/// each a path of two straight vertices, and its stroke, 2 wide, round at
/// its caps and joins, scaling with the drawing, whose color is the
/// `color` around it. The box, with no side written, is `max-content`
/// each way, the drawing's box and its padding and border, clips what
/// it holds, does not shrink and is never smaller than 24 by 24, its
/// least size; it is a flex box that centers the drawing's box both
/// ways, and the drawing's box does not shrink in it.
///
/// Oracle: the drawing's own SVG, `M18 6L6 18M6 6l12 12` stroked 2 wide
/// with round caps and joins in the current color; the engine's stroke
/// cap and join (1 is round), its size kinds (1 points, 3
/// `max-content`) and limit kinds (1 points), its `display` (1 flex) and its `justifyContent` and
/// `alignItems` for `center` (5 and 8); the brief's 24 by 24 with no side
/// written; and the approved size rule, the drawing whole and centered.
#[test]
fn a_symbol_is_its_drawing_s_records_under_its_box() {
    let page = "\
component Page
  props
    close: action

  view
    column color=#ff0000
      symbol \"close\" id=\"mark\"
";
    let x = Drawing {
        set: "lucide",
        name: "x",
        width: 24.0,
        height: 24.0,
        body: "<path fill=\"none\" stroke=\"currentColor\" stroke-linecap=\"round\" stroke-linejoin=\"round\" stroke-width=\"2\" d=\"M18 6L6 18M6 6l12 12\"/>",
    };
    let files = [("main.pr", MAIN), ("page.pr", page)];
    let (_, _, scene) = compile_with_scene_components_in_file(&files, &[], &[x], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let r = Records::of(&scene);
    let mark = r.named("mark");
    let css = r.child(mark, "LayoutCssStyleBase");
    assert_eq!((r.unsigned(css, "widthKind"), r.unsigned(css, "heightKind")), (Some(3), Some(3)), "max-content with no side written");
    assert_eq!((r.unsigned(css, "overflowX"), r.unsigned(css, "overflowY")), (Some(1), Some(1)), "its box clips it");
    assert_eq!(r.number(css, "flexShrink"), Some(0.0), "a tight row never shrinks it");
    let least = (r.unsigned(css, "minWidthKind"), r.number(css, "minWidth"), r.unsigned(css, "minHeightKind"), r.number(css, "minHeight"));
    assert_eq!(least, (Some(1), Some(24.0), Some(1), Some(24.0)), "never smaller than its drawing");
    assert_eq!(r.unsigned(css, "display"), Some(1), "a flex box");
    assert_eq!((r.unsigned(css, "justifyContent"), r.unsigned(css, "alignItems")), (Some(5), Some(8)), "the drawing's box centered both ways");
    let held = r.child(mark, "LayoutComponentBase");
    let inner = r.child(held, "LayoutCssStyleBase");
    assert_eq!((r.unsigned(inner, "widthKind"), r.unsigned(inner, "heightKind")), (Some(1), Some(1)), "the drawing's box in points");
    assert_eq!((r.number(inner, "width"), r.number(inner, "height")), (Some(24.0), Some(24.0)), "24 by 24 with no side written");
    assert_eq!(r.number(inner, "flexShrink"), Some(0.0), "the drawing's box never shrinks in it");
    assert!(r.children(mark, "NodeBase").is_empty(), "the node is under the drawing's box");
    let node = r.child(held, "NodeBase");
    assert_eq!((r.number(node, "x"), r.number(node, "y"), r.number(node, "scaleX"), r.number(node, "scaleY")), (Some(0.0), Some(0.0), Some(1.0), Some(1.0)));
    let shape = r.child(node, "ShapeBase");
    let paths = r.children(shape, "PointsPathBase");
    let lines: Vec<Vec<(Option<f32>, Option<f32>)>> =
        paths.iter().map(|path| r.children(*path, "StraightVertexBase").iter().map(|at| (r.number(*at, "x"), r.number(*at, "y"))).collect()).collect();
    assert_eq!(
        lines,
        [vec![(Some(18.0), Some(6.0)), (Some(6.0), Some(18.0))], vec![(Some(6.0), Some(6.0)), (Some(18.0), Some(18.0))]],
        "the drawing's two lines, in its own numbers"
    );
    assert!(r.children(shape, "FillBase").is_empty(), "`fill=\"none\"` is no fill");
    let stroke = r.child(shape, "StrokeBase");
    assert_eq!((r.number(stroke, "thickness"), r.unsigned(stroke, "cap"), r.unsigned(stroke, "join")), (Some(2.0), Some(1), Some(1)));
    assert!(matches!(r.get(stroke, "transformAffectsStroke"), Some(D::Bool(true) | D::Uint(1))), "it scales with the drawing");
    let color = r.child(stroke, "SolidColorBase");
    assert_eq!(r.color(color), Some(0xffff_0000), "the color around it");
    // The drawing's box and every record beneath it: the thirteen.
    let parent = |at: usize| match r.get(at, "parentId") {
        Some(D::Uint(parent)) => Some(*parent as usize),
        _ => None,
    };
    let beneath = |mut at: usize| loop {
        match parent(at) {
            Some(above) if above == held => break true,
            Some(above) if above != at => at = above,
            _ => break false,
        }
    };
    let drawn = 1 + (0..r.objects.len()).filter(|at| beneath(*at)).count();
    assert_eq!(drawn, 13, "the drawing's box, its layout record and style, a node, a shape, two paths, four vertices, a stroke and its color");
}

/// The points of each path of the shape under `node`, in order, a vertex
/// straight or curved, rounded to thousandths.
fn drawn_points(r: &Records, node: usize) -> Vec<Vec<(f32, f32)>> {
    let shape = r.child(node, "ShapeBase");
    let round = |value: Option<f32>| (value.expect("a coordinate") * 1000.0).round() / 1000.0;
    r.children(shape, "PointsPathBase")
        .iter()
        .map(|path| {
            let parent = Some(D::Uint(u32::try_from(*path).unwrap()));
            (0..r.objects.len())
                .filter(|at| matches!(r.objects[*at].0.as_str(), "StraightVertexBase" | "CubicDetachedVertexBase") && r.get(*at, "parentId") == parent.as_ref())
                .map(|at| (round(r.number(at, "x")), round(r.number(at, "y"))))
                .collect()
        })
        .collect()
}

/// The names of the nodes under `of`, in the order written.
fn node_names(r: &Records, of: usize) -> Vec<String> {
    r.children(of, "NodeBase")
        .iter()
        .map(|at| match r.get(*at, "name") {
            Some(D::String(name)) => name.clone(),
            other => panic!("a part's node is named: {other:?}"),
        })
        .collect()
}

/// An `svg` is its box, the drawing's box under it, a node that fits its
/// `viewBox` there, and under that a node for each part, named by its
/// `id` or by its tag, its shapes under it in the `viewBox`'s numbers.
/// The engine draws the first written on top, so the last part is
/// written first, and a `g`'s parts last first beneath it. Paint written
/// on a `g` passes to its parts; `currentColor` follows the `svg`'s
/// `color`. The box clips what it draws, keeps its written width, and is
/// `max-content` down, the drawing's shape.
///
/// Oracle: SVG's painting order (later siblings over earlier ones) and
/// its inheritance of `fill`; the brief's rule that each part is a node
/// named by its `id`; a `rect`'s four corners and a `path`'s points as
/// written; `viewBox="0 0 24 24"` fitted to 48 points, a scale of 2; the
/// engine's size kinds (1 points, 3 `max-content`).
#[test]
fn an_svg_is_a_node_for_each_part_under_its_box() {
    let page = "\
component Page
  props
    close: action

  view
    column color=#ff0000
      svg id=\"flame\" viewBox=\"0 0 24 24\" width=48
        title \"Streak\"
        g id=\"body\" fill=#00ff00
          rect id=\"back\" x=2 y=2 width=10 height=10
          circle cx=12 cy=12 r=4 fill=\"currentColor\"
        path id=\"tick\" d=\"M2 2 L4 4\" stroke=#0000ff fill=\"none\"
";
    let (_, _, scene) = compiled(page);
    let r = Records::of(&scene);
    let flame = r.named("flame");
    let css = r.child(flame, "LayoutCssStyleBase");
    assert_eq!((r.unsigned(css, "overflowX"), r.unsigned(css, "overflowY")), (Some(1), Some(1)), "its box clips it");
    assert_eq!((r.unsigned(css, "widthKind"), r.number(css, "width"), r.unsigned(css, "heightKind")), (Some(1), Some(48.0), Some(3)), "its width, and max-content down");
    let held = r.child(flame, "LayoutComponentBase");
    let inner = r.child(held, "LayoutCssStyleBase");
    assert_eq!((r.number(inner, "width"), r.number(inner, "height")), (Some(48.0), Some(48.0)), "the drawing's box, the viewBox's shape");
    let node = r.child(held, "NodeBase");
    assert_eq!((r.number(node, "x"), r.number(node, "y"), r.number(node, "scaleX"), r.number(node, "scaleY")), (Some(0.0), Some(0.0), Some(2.0), Some(2.0)));
    assert_eq!(node_names(&r, node), ["tick", "body"], "the last part written first");
    for part in ["tick", "back", "circle"] {
        let at = (node..r.objects.len()).find(|at| r.objects[*at].0 == "NodeBase" && r.get(*at, "name") == Some(&D::String(part.to_owned()))).expect("named");
        assert_eq!(r.children(at, "ShapeBase").len(), 1, "{part} draws one shape");
    }
    let parts = r.children(node, "NodeBase");
    let (tick, body) = (parts[0], parts[1]);
    assert_eq!(node_names(&r, body), ["circle", "back"], "a part with no id named by its tag");
    let inside = r.children(body, "NodeBase");
    let (circle, back) = (inside[0], inside[1]);
    assert_eq!(drawn_points(&r, back), [vec![(2.0, 2.0), (12.0, 2.0), (12.0, 12.0), (2.0, 12.0)]], "the rect's corners");
    let fill = r.child(r.child(back, "ShapeBase"), "FillBase");
    assert_eq!(r.color(r.child(fill, "SolidColorBase")), Some(0xff00_ff00), "the g's fill");
    let fill = r.child(r.child(circle, "ShapeBase"), "FillBase");
    assert_eq!(r.color(r.child(fill, "SolidColorBase")), Some(0xffff_0000), "currentColor, the svg's color");
    let shape = r.child(tick, "ShapeBase");
    assert!(r.children(shape, "FillBase").is_empty(), "`fill=\"none\"` is no fill");
    assert_eq!(drawn_points(&r, tick), [vec![(2.0, 2.0), (4.0, 4.0)]], "the path's points");
    let stroke = r.child(shape, "StrokeBase");
    assert_eq!(r.color(r.child(stroke, "SolidColorBase")), Some(0xff00_00ff));
}

/// A word in quotes on a part that names a token of the theme is that
/// token, and wins over the CSS color of the same name: `fill="red"`,
/// with a token `red` that is green, fills green; `fill="blue"`, which
/// names no token, is CSS's blue.
///
/// Oracle: the svg map's color rule (BUILD-SVG-1-file-map.md 3.1, "A
/// theme token wins over a CSS color name"); CSS Color 4's `blue`,
/// `#0000ff`.
#[test]
fn a_token_in_quotes_on_a_part_is_the_token() {
    let page = "\
theme
  red = #00ff00

component Page
  props
    close: action

  view
    column
      svg viewBox=\"0 0 24 24\" width=24
        rect id=\"token\" x=0 y=0 width=10 height=10 fill=\"red\"
        rect id=\"named\" x=12 y=0 width=10 height=10 fill=\"blue\"
";
    let (_, _, scene) = compiled(page);
    let r = Records::of(&scene);
    for (part, color) in [("token", 0xff00_ff00), ("named", 0xff00_00ff)] {
        let at = (0..r.objects.len()).find(|at| r.objects[*at].0 == "NodeBase" && r.get(*at, "name") == Some(&D::String(part.to_owned()))).expect("named");
        let fill = r.child(r.child(at, "ShapeBase"), "FillBase");
        assert_eq!(r.color(r.child(fill, "SolidColorBase")), Some(color), "{part}");
    }
}

/// A part's moves are worked into its points, about its origin: `rotate`
/// about the center of the box its shape fills, and `translate` then
/// `scale` about the drawing's top left, which no origin written is.
///
/// Oracle: CSS Transforms, the individual transforms applied as
/// `translate`, `rotate`, `scale` about `transform-origin`, whose initial
/// value on an SVG part is `0 0`; `transform-box: fill-box`'s reference
/// box, the part's own bounding box. A 10 by 10 square turned 90 degrees
/// about its center lands on itself, each corner a place round; a circle
/// of radius 1 at 0, 0 scaled by 2 and moved by 5, 3 meets its four sides
/// at 7, 3 and 5, 5 and 3, 3 and 5, 1. A group's fill box holds its parts
/// as they are moved: a filled square scaled by 2 across fills 0, 0 to
/// 20, 10, and turned 90 degrees about that box's center, 10, 5, its
/// corners land at 15, -5 and 15, 15 and 5, 15 and 5, -5. The square has
/// no stroke, so nothing about a stroke bears on where its box is.
#[test]
fn a_part_s_moves_are_in_its_points() {
    let page = "\
component Page
  props
    close: action

  view
    column
      svg viewBox=\"0 0 24 24\" width=24
        rect id=\"turned\" x=0 y=0 width=10 height=10 rotate=90 transform-origin=\"center\" transform-box=\"fill-box\"
        circle id=\"moved\" cx=0 cy=0 r=1 translate=\"5 3\" scale=2
        g rotate=90 transform-origin=\"center\" transform-box=\"fill-box\"
          rect id=\"wide\" width=10 height=10 scale=\"2 1\"
";
    let (_, _, scene) = compiled(page);
    let r = Records::of(&scene);
    let all = (0..r.objects.len()).filter(|at| r.objects[*at].0 == "NodeBase").collect::<Vec<_>>();
    let named = |name: &str| *all.iter().find(|at| r.get(**at, "name") == Some(&D::String(name.to_owned()))).unwrap_or_else(|| panic!("no node {name}"));
    assert_eq!(drawn_points(&r, named("turned")), [vec![(10.0, 0.0), (10.0, 10.0), (0.0, 10.0), (0.0, 0.0)]], "each corner a place round");
    // The walk draws a circle as four curves, the last ending on the
    // first point, so that point is there twice, as it is for an icon's
    // circle today (`lowers_circle_to_cubic_vertices` in
    // rive-compiler-svg, five vertices).
    let mut moved = drawn_points(&r, named("moved")).concat();
    moved.sort_by(|a, b| a.partial_cmp(b).unwrap());
    moved.dedup();
    assert_eq!(moved, [(3.0, 3.0), (5.0, 1.0), (5.0, 5.0), (7.0, 3.0)], "scaled by 2, then moved by 5, 3");
    assert_eq!(drawn_points(&r, named("wide")), [vec![(15.0, -5.0), (15.0, 15.0), (5.0, 15.0), (5.0, -5.0)]], "turned about its group's fill box");
}

/// A part's `opacity` is its node's, so the engine fades each shape
/// beneath it on its own, and no shape beneath carries it: a `g` at a
/// half and its two squares, each drawn whole.
///
/// Oracle: the S1 ruling (Q2) that a part's fade is per shape, on its
/// node; the engine's opacity property on a node, which multiplies into
/// each drawable beneath it.
#[test]
fn a_part_s_opacity_is_its_node_s() {
    let page = "\
component Page
  props
    close: action

  view
    column
      svg viewBox=\"0 0 24 24\" width=24
        g id=\"pair\" opacity=0.5
          rect id=\"one\" width=10 height=10
          rect id=\"two\" x=5 y=5 width=10 height=10
";
    let (_, _, scene) = compiled(page);
    let r = Records::of(&scene);
    let all = (0..r.objects.len()).filter(|at| r.objects[*at].0 == "NodeBase").collect::<Vec<_>>();
    let named = |name: &str| *all.iter().find(|at| r.get(**at, "name") == Some(&D::String(name.to_owned()))).unwrap_or_else(|| panic!("no node {name}"));
    assert_eq!(r.number(named("pair"), "opacity"), Some(0.5));
    for part in ["one", "two"] {
        assert_eq!(r.number(named(part), "opacity"), None, "{part}'s node");
        assert_eq!(r.number(r.child(named(part), "ShapeBase"), "opacity"), None, "{part}'s shape");
    }
}

/// An `svg`'s `viewBox` from 10, 10 fitted by `xMinYMax meet`: one scale,
/// the smaller of the two, and the drawing at the box's left and its
/// bottom, the `viewBox`'s left and top at the box's.
///
/// Oracle: SVG's `preserveAspectRatio`: a 20 by 10 `viewBox` in a 40 by
/// 40 box is scaled by 2, 40 by 20, left with no room across and 20
/// below; `xMinYMax` puts it at 0, 20, and its left and top, 10 and 10,
/// there: a move of -20 across and 0 down. The parts keep the drawing's
/// own numbers, so that move is made once: the `rect` from 10, 10 to 30,
/// 20 fills the `viewBox` and is drawn at 0, 20 to 40, 40.
#[test]
fn an_svg_fits_its_view_box_as_its_aspect_says() {
    let page = "\
component Page
  props
    close: action

  view
    column
      svg id=\"fit\" viewBox=\"10 10 20 10\" width=40 height=40 preserveAspectRatio=\"xMinYMax meet\"
        rect x=10 y=10 width=20 height=10
";
    let (_, _, scene) = compiled(page);
    let r = Records::of(&scene);
    let node = r.child(r.child(r.named("fit"), "LayoutComponentBase"), "NodeBase");
    assert_eq!((r.number(node, "x"), r.number(node, "y"), r.number(node, "scaleX"), r.number(node, "scaleY")), (Some(-20.0), Some(0.0), Some(2.0), Some(2.0)));
    let shape = r.child(r.child(node, "NodeBase"), "ShapeBase");
    let corners: Vec<(f32, f32)> = r
        .children(shape, "PointsPathBase")
        .iter()
        .flat_map(|path| r.children(*path, "StraightVertexBase"))
        .map(|at| (r.number(at, "x").unwrap_or(0.0), r.number(at, "y").unwrap_or(0.0)))
        .collect();
    let extent = corners.iter().fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |(l, t, r, b), (x, y)| (l.min(*x), t.min(*y), r.max(*x), b.max(*y)));
    assert_eq!(extent, (10.0, 10.0, 30.0, 20.0), "the rect in the drawing's own numbers, its origin placed once by the node");
}

/// A number of a drawing past what the scene stores is held to the
/// largest it stores, never refused and never dropped: a circle whose
/// radius, `1e39%` of the viewport, is past it is drawn that large (it
/// was once dropped as empty), a path to `1e39` reaches the largest, a
/// stroke scaled past it is that wide, and a `viewBox` whose fit scales
/// or moves past it is placed by the largest scale or move. Each compiles.
///
/// Oracle: the rule that a value past a kept limit is held, never refused
/// (11-29); the largest 32-bit float, `f32::MAX`; SVG's `xMidYMid meet`
/// fit, a `viewBox` of 1e-40 in a box of 24 scaled by 2.4e41 and one
/// starting at 1e39 moved left by 1e39, both past it.
#[test]
fn numbers_past_what_the_scene_holds_are_held() {
    let page = "\
component Page
  props
    close: action

  view
    column
      svg viewBox=\"0 0 100 100\" width=100
        circle id=\"ring\" cx=50 cy=50 r=\"1e39%\"
        path id=\"far\" d=\"M0 0 L1e39 0\" stroke=#000000
        line id=\"thick\" x2=1 stroke=#000000 stroke-width=\"1e38\" scale=10
      svg id=\"tiny\" viewBox=\"0 0 1e-40 1e-40\" width=24
        circle cx=12 cy=12 r=10
      svg id=\"off\" viewBox=\"1e39 0 24 24\" width=24
        circle cx=12 cy=12 r=10
";
    let (_, _, scene) = compiled(page);
    let r = Records::of(&scene);
    // The node of the part `id`, and each of its vertices, unrounded:
    // rounding the largest number to thousandths would leave it.
    let part = |id: &str| {
        (0..r.objects.len())
            .find(|at| r.objects[*at].0 == "NodeBase" && r.get(*at, "name") == Some(&D::String(id.to_owned())))
            .unwrap_or_else(|| panic!("no part {id}"))
    };
    let points = |id: &str| -> Vec<(f32, f32)> {
        let shape = r.child(part(id), "ShapeBase");
        let paths: Vec<Option<D>> = r.children(shape, "PointsPathBase").iter().map(|path| Some(D::Uint(u32::try_from(*path).unwrap()))).collect();
        (0..r.objects.len())
            .filter(|at| matches!(r.objects[*at].0.as_str(), "StraightVertexBase" | "CubicDetachedVertexBase") && paths.iter().any(|path| r.get(*at, "parentId") == path.as_ref()))
            .map(|at| (r.number(at, "x").expect("an x"), r.number(at, "y").expect("a y")))
            .collect()
    };
    let reach = points("ring").iter().fold(0.0_f32, |far, (x, y)| far.max(x.abs()).max(y.abs()));
    assert_eq!(reach, f32::MAX, "the circle drawn as large as the scene holds, not dropped");
    assert_eq!(points("far"), [(0.0, 0.0), (f32::MAX, 0.0)], "the path to the largest");
    let stroke = r.child(r.child(part("thick"), "ShapeBase"), "StrokeBase");
    assert_eq!(r.number(stroke, "thickness"), Some(f32::MAX), "the stroke as wide as the scene holds");
    let node = |id: &str| r.child(r.child(r.named(id), "LayoutComponentBase"), "NodeBase");
    assert_eq!((r.number(node("tiny"), "scaleX"), r.number(node("tiny"), "scaleY")), (Some(f32::MAX), Some(f32::MAX)));
    assert_eq!((r.number(node("off"), "x"), r.number(node("off"), "scaleX")), (Some(-f32::MAX), Some(1.0)));
}

/// A number past even a 64-bit float, `1e400`, is held to the largest the
/// scene stores in each value read as a list (`points`, path data, a
/// `transform`), whether written apart from the numbers beside it or run
/// together with them, where its sign ends the number before; and
/// `1e-400` is 0. Each compiles.
///
/// Oracle: SVG's number grammar, where `0-1e400` is two numbers, 0 and
/// -1e400, and `L1e400-1` a line to 1e400, -1; the rule that a value past
/// a kept limit is held, never refused (11-29), at `f32::MAX`; and
/// Chrome, which reads `1e-400` as 0.
#[test]
fn numbers_past_a_64_bit_float_are_held_however_they_are_written() {
    let page = "\
component Page
  props
    close: action

  view
    column
      svg viewBox=\"0 0 100 100\" width=100
        polygon id=\"spaced\" points=\"0 -1e400 5 0 0 10\"
        polygon id=\"joined\" points=\"0-1e400 5 0 0 10\"
        path id=\"far\" d=\"M0 0 L1e400 0\" stroke=#000000
        path id=\"far-joined\" d=\"M0 0L1e400-1\" stroke=#000000
        line id=\"down\" x2=1 transform=\"translate(0 1e400)\" stroke=#000000
        line id=\"up\" x2=1 transform=\"translate(0-1e400)\" stroke=#000000
        path id=\"near\" d=\"M0 0 L5 1e-400\" stroke=#000000
        path id=\"near-joined\" d=\"M0 0L5-1e-400\" stroke=#000000
";
    let (_, _, scene) = compiled(page);
    let r = Records::of(&scene);
    // Unrounded: rounding the largest number to thousandths would leave it.
    let points = |id: &str| -> Vec<(f32, f32)> {
        let part = (0..r.objects.len())
            .find(|at| r.objects[*at].0 == "NodeBase" && r.get(*at, "name") == Some(&D::String(id.to_owned())))
            .unwrap_or_else(|| panic!("no part {id}"));
        let shape = r.child(part, "ShapeBase");
        let paths: Vec<Option<D>> = r.children(shape, "PointsPathBase").iter().map(|path| Some(D::Uint(u32::try_from(*path).unwrap()))).collect();
        (0..r.objects.len())
            .filter(|at| matches!(r.objects[*at].0.as_str(), "StraightVertexBase" | "CubicDetachedVertexBase") && paths.iter().any(|path| r.get(*at, "parentId") == path.as_ref()))
            .map(|at| (r.number(at, "x").expect("an x"), r.number(at, "y").expect("a y")))
            .collect()
    };
    let max = f32::MAX;
    for id in ["spaced", "joined"] {
        assert_eq!(points(id), [(0.0, -max), (5.0, 0.0), (0.0, 10.0)], "{id}");
    }
    assert_eq!(points("far"), [(0.0, 0.0), (max, 0.0)]);
    assert_eq!(points("far-joined"), [(0.0, 0.0), (max, -1.0)]);
    assert_eq!(points("down"), [(0.0, max), (1.0, max)]);
    assert_eq!(points("up"), [(0.0, -max), (1.0, -max)]);
    for id in ["near", "near-joined"] {
        assert_eq!(points(id), [(0.0, 0.0), (5.0, 0.0)], "{id}");
    }
}

/// A `viewBox` far larger than its box is fitted by a scale near 0, which
/// draws next to nothing but is a number the scene holds: it compiles,
/// with no refusal.
///
/// Oracle: SVG's `xMidYMid meet`, a 1e30 by 1e30 `viewBox` in a 24 by 24
/// box scaled by 24 / 1e30, 2.4e-29, above the least normal 32-bit float
/// (about 1.2e-38).
#[test]
fn a_huge_view_box_is_scaled_near_zero_and_compiles() {
    let page = "\
component Page
  props
    close: action

  view
    column
      svg id=\"far\" viewBox=\"0 0 1e30 1e30\" width=24
        circle cx=12 cy=12 r=10
";
    let (_, _, scene) = compiled(page);
    let r = Records::of(&scene);
    let node = r.child(r.child(r.named("far"), "LayoutComponentBase"), "NodeBase");
    let scale = r.number(node, "scaleX").expect("a scale");
    assert!(scale.is_finite() && scale > 0.0 && (scale - 2.4e-29).abs() < 1e-33, "{scale}");
    assert_eq!(r.number(node, "scaleY"), Some(scale));
}

/// A component whose view is only a `symbol` is placed by its host as
/// the symbol is in place: the host's item record is `max-content` each
/// way, at least 24 by 24, and does not shrink. A use that writes a
/// `width` keeps it, and the other side stays `max-content`.
///
/// Oracle: the approved size rule, a symbol with no side written 24 by
/// 24 and never stretched across what holds it; CSS's use of a
/// component, whose root's outer box is where it is used; the engine's
/// size kinds (1 points, 3 `max-content`) and limit kinds (1 points); and
/// Lucide's `x`, 24 by 24.
#[test]
fn a_component_that_is_a_symbol_is_placed_by_its_host_as_the_symbol_is() {
    let page = "\
component Page
  props
    close: action

  view
    column id=\"page\"
      Icon id=\"icon\"
      Icon id=\"wide\" width=48

component Icon
  view
    symbol \"close\" id=\"mark\"
";
    let x = Drawing {
        set: "lucide",
        name: "x",
        width: 24.0,
        height: 24.0,
        body: "<path fill=\"none\" stroke=\"currentColor\" stroke-linecap=\"round\" stroke-linejoin=\"round\" stroke-width=\"2\" d=\"M18 6L6 18M6 6l12 12\"/>",
    };
    let files = [("main.pr", MAIN), ("page.pr", page)];
    let (plan, _, scene) = compile_with_scene_components_in_file(&files, &[], &[x], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let boards = artboards(&scene);
    let page_id = plan.tables().stack_routes[0].component;
    let r = &boards[scene.addresses.component(page_id).expect("the page's table").artboard as usize];
    let hosts = r.children(r.named("page"), "NestedArtboardLayoutBase");
    let [icon, wide] = hosts[..] else { panic!("two hosts: {hosts:?}") };
    let item = r.child(icon, "LayoutCssStyleBase");
    assert_eq!((r.unsigned(item, "widthKind"), r.unsigned(item, "heightKind")), (Some(3), Some(3)), "max-content each way");
    let least = (r.unsigned(item, "minWidthKind"), r.number(item, "minWidth"), r.unsigned(item, "minHeightKind"), r.number(item, "minHeight"));
    assert_eq!(least, (Some(1), Some(24.0), Some(1), Some(24.0)), "at least the drawing");
    assert_eq!(r.number(item, "flexShrink"), Some(0.0), "it does not shrink");
    let item = r.child(wide, "LayoutCssStyleBase");
    assert_eq!((r.unsigned(item, "widthKind"), r.number(item, "width")), (Some(1), Some(48.0)), "the use's width");
    assert_eq!(r.unsigned(item, "heightKind"), Some(3), "its other side max-content");
}

/// A `symbol`'s least size holds a `min-width` written, and the padding
/// known: `min-width=48 padding-left=4` is at least 48 across, its
/// drawing 44 of it, and at least 44 down, the drawing's square; its
/// `min-width` is written once, the least size, not the author's over it.
///
/// Oracle: CSS's border-box limit, 48 across with the 4 of padding in it,
/// so the drawing has 44; Lucide's square `x`, as tall as it is wide; and
/// no padding down.
#[test]
fn a_symbol_s_least_size_holds_its_min_width_and_padding() {
    let page = "\
component Page
  props
    close: action

  view
    column
      symbol \"close\" id=\"least\" min-width=48 padding-left=4
";
    let x = Drawing {
        set: "lucide",
        name: "x",
        width: 24.0,
        height: 24.0,
        body: "<path fill=\"none\" stroke=\"currentColor\" stroke-linecap=\"round\" stroke-linejoin=\"round\" stroke-width=\"2\" d=\"M18 6L6 18M6 6l12 12\"/>",
    };
    let files = [("main.pr", MAIN), ("page.pr", page)];
    let (_, _, scene) = compile_with_scene_components_in_file(&files, &[], &[x], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let r = Records::of(&scene);
    let least = r.named("least");
    let css = r.child(least, "LayoutCssStyleBase");
    assert_eq!((r.number(css, "minWidth"), r.number(css, "minHeight")), (Some(48.0), Some(44.0)));
    let written = r.objects[css].1.iter().filter(|(name, _)| name.ends_with("::minWidthPropertyKey")).count();
    assert_eq!(written, 1, "its min-width written once");
    let inner = r.child(r.child(least, "LayoutComponentBase"), "LayoutCssStyleBase");
    assert_eq!((r.number(inner, "width"), r.number(inner, "height")), (Some(44.0), Some(44.0)), "the drawing's box");
}

/// A symbol's least size made of numbers held at the largest `f32`, a
/// padding written 10^40 on each side, is itself held: its `min-width`
/// and `min-height` are the largest `f32`, never infinity, which the
/// engine refuses in a layout record.
///
/// Oracle: the language's rule that a number past a kept limit is held,
/// never refused (UNIV-7902); IEEE 754's largest finite `f32`, where the
/// drawing plus two paddings of it is past what an `f32` holds.
#[test]
fn a_symbol_s_least_size_past_an_f32_is_held() {
    let e40 = format!("1{}", "0".repeat(40));
    let page = format!("component Page\n  props\n    close: action\n\n  view\n    column\n      symbol \"close\" id=\"padded\" padding={e40}\n");
    let x = Drawing {
        set: "lucide",
        name: "x",
        width: 24.0,
        height: 24.0,
        body: "<path fill=\"none\" stroke=\"currentColor\" stroke-linecap=\"round\" stroke-linejoin=\"round\" stroke-width=\"2\" d=\"M18 6L6 18M6 6l12 12\"/>",
    };
    let files = [("main.pr", MAIN), ("page.pr", page.as_str())];
    let (_, _, scene) = compile_with_scene_components_in_file(&files, &[], &[x], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let r = Records::of(&scene);
    let css = r.child(r.named("padded"), "LayoutCssStyleBase");
    assert_eq!((r.number(css, "minWidth"), r.number(css, "minHeight")), (Some(f32::MAX), Some(f32::MAX)), "held, never infinity");
}

/// A drawing whose paints all keep their own colors follows no `color`:
/// under a `column` whose `color` is worked out as the view runs, and that
/// nothing else draws in, it compiles, and its fill keeps its own green.
///
/// Oracle: the drawing handed in, a square filled `#00ff00` with no
/// `currentColor`; SVG's rule that only `currentColor` takes the color
/// around it.
#[test]
fn a_drawing_of_its_own_colors_follows_no_color() {
    let page = "\
component Page
  props
    close: action

  state on = true

  view
    column color=(on ? \"#ff0000\" : \"#0000ff\")
      symbol \"close\" id=\"mark\"
";
    let green = Drawing { set: "lucide", name: "x", width: 24.0, height: 24.0, body: "<path fill=\"#00ff00\" d=\"M4 4h16v16H4z\"/>" };
    let files = [("main.pr", MAIN), ("page.pr", page)];
    let (_, _, scene) = compile_with_scene_components_in_file(&files, &[], &[green], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let r = Records::of(&scene);
    let node = r.child(r.child(r.named("mark"), "LayoutComponentBase"), "NodeBase");
    let fill = r.child(r.child(node, "ShapeBase"), "FillBase");
    assert_eq!(r.color(r.child(fill, "SolidColorBase")), Some(0xff00_ff00), "its own green");
}

/// Each `input` is an island of the plan, by its box, with the keyboard
/// it asks for (0 `text`, also with none written; 2 `password`) and its
/// most characters (16383 with no `maxlength`); a password's field is
/// obscured, and so is its semantic record. The machine writes a
/// field's `value` to its text and to its record's value, which a screen
/// reader reads; never to a password's record.
///
/// Oracle: the engine's own records (`text_input.json`: `obscured` 1095;
/// `semantic_data.json`: `value` 984, `isObscured` state bit 12), and the
/// program's `type=` words.
#[test]
fn each_field_is_an_island_of_its_keyboard_and_a_password_hides_its_text() {
    let page = "\
component Page
  props
    close: action

  state name = \"\"
  state secret = \"\"

  action rename(text: string)
    name = text

  action hide(text: string)
    secret = text

  view
    column
      input id=\"name\" value=name change=rename label=\"Username\"
      input id=\"secret\" value=secret change=hide label=\"Password\" type=\"password\"
      input id=\"plain\" value=name change=rename label=\"Plain\"
";
    let (plan, names, scene) = compiled(page);
    let r = Records::of(&scene);
    let fields: Vec<usize> = (0..r.objects.len()).filter(|at| r.objects[*at].0 == "TextInputBase").collect();
    let component = scene.addresses.components()[0].component;
    let islands: Vec<(ObjectId, u8, u32)> = plan.tables().islands.iter().map(|island| (island.object, island.input_kind, island.maxlength)).collect();
    let object = |id: &str| names.object(component, id).unwrap();
    assert_eq!(islands, [(object("name"), 0, 16383), (object("secret"), 2, 16383), (object("plain"), 0, 16383)]);
    let obscured: Vec<Option<&D>> = fields.iter().map(|at| r.get(*at, "obscured")).collect();
    assert!(matches!(obscured[..], [None, Some(D::Bool(true) | D::Uint(1)), None]), "{obscured:?}");

    let record = |id: &str| r.child(r.named(id), "SemanticDataBase");
    const OBSCURED: u32 = 1 << 12;
    assert_eq!(r.unsigned(record("secret"), "stateFlags").unwrap_or(0) & OBSCURED, OBSCURED, "a password's record is obscured");
    assert_eq!(r.unsigned(record("name"), "stateFlags").unwrap_or(0) & OBSCURED, 0);

    let t = plan.tables();
    let value = |id: &str| -> Vec<(String, u32)> {
        let object = names.object(component, id).unwrap();
        let address = scene.addresses.components()[0].properties().iter().find(|one| one.object == object && t.string(one.key) == Some("value")).expect("a value");
        address.targets.iter().map(|target| (property_symbol_for_key(target.property).unwrap(), target.local_id)).collect()
    };
    let field = |at: usize| ("TextInputBase::textPropertyKey".to_owned(), u32::try_from(fields[at]).unwrap());
    let read = |id: &str| ("SemanticDataBase::valuePropertyKey".to_owned(), u32::try_from(record(id)).unwrap());
    assert_eq!(value("name"), [field(0), read("name")]);
    assert_eq!(value("secret"), [field(1)], "a password's text never reaches its record");
    assert_eq!(value("plain"), [field(2), read("plain")]);
}

/// Each `input`'s field carries its limit to the engine: `maxCharacters`
/// is the `maxlength` written, or 16383 with none, as the plan's island
/// row says.
///
/// Oracle: the program's `maxlength=` words, and the most `maxlength` may
/// give when none is written (`maxlength.value`, 1 to 16383).
#[test]
fn each_field_writes_its_maxlength_to_the_engine_field() {
    let page = "\
component Page
  props
    close: action

  state name = \"\"

  action rename(text: string)
    name = text

  view
    column
      input id=\"short\" value=name change=rename label=\"Short\" maxlength=24
      input id=\"long\" value=name change=rename label=\"Long\"
";
    let (plan, _, scene) = compiled(page);
    let r = Records::of(&scene);
    let most: Vec<Option<u32>> = (0..r.objects.len()).filter(|at| r.objects[*at].0 == "TextInputBase").map(|at| r.unsigned(at, "maxCharacters")).collect();
    assert_eq!(most, [Some(24), Some(16383)]);
    let islands: Vec<u32> = plan.tables().islands.iter().map(|island| island.maxlength).collect();
    assert_eq!(islands, [24, 16383]);
}

/// A text with `font-family` names the font asset of its face, chosen for
/// its `font-weight` as CSS matches a face to a weight: 600 draws in the
/// 700 file, the lightest heavier above 500, and 300 in the 400 file,
/// the lightest heavier when no face is lighter. Each face is one asset,
/// named by its path with the asset's own key, once however many texts
/// draw in it, after the platform font, which the text with no
/// `font-family` names. No asset carries its bytes in the file.
///
/// Oracle: CSS Fonts 4, font matching for `font-weight`, and the rows
/// handed in.
#[test]
fn a_text_in_a_font_names_its_face_s_asset() {
    let page = "\
font \"Brand\"
  400 = \"assets/brand.ttf\"
  700 = \"assets/brand-bold.ttf\"

component Page
  props
    close: action

  view
    column
      text \"Hello\" id=\"plain\"
      text \"Welcome\" id=\"regular\" font-family=\"Brand\"
      text \"Plans\" id=\"heavier\" font-family=\"Brand\" font-weight=600
      text \"Terms\" id=\"lighter\" font-family=\"Brand\" font-weight=300
      text \"Restore\" id=\"bold\" font-family=\"Brand\" font-weight=700
";
    let folder = [
        Asset { path: "assets/brand-bold.ttf", kind: AssetKind::Font, bytes: 2048 },
        Asset { path: "assets/brand.ttf", kind: AssetKind::Font, bytes: 2048 },
    ];
    let files = [("main.pr", MAIN), ("page.pr", page)];
    let (_, _, scene) = compile_with_scene_components_in_file(&files, &folder, &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(
        scene.assets,
        [SceneAsset::PlatformFont { italic: false }, SceneAsset::Font { path: "assets/brand.ttf".to_string() }, SceneAsset::Font { path: "assets/brand-bold.ttf".to_string() }]
    );
    let all = Records { objects: Records::all(&scene) };
    let fonts: Vec<usize> = (0..all.objects.len()).filter(|at| all.objects[*at].0 == "FontAssetBase").collect();
    // An id the file leaves out is the engine's default, 0.
    let read: Vec<(Option<&D>, u32)> = fonts.iter().map(|at| (all.get(*at, "name"), all.unsigned(*at, "assetId").unwrap_or(0))).collect();
    assert_eq!(
        read,
        [
            (Some(&D::String("System".to_owned())), 0),
            (Some(&D::String("assets/brand.ttf".to_owned())), 1),
            (Some(&D::String("assets/brand-bold.ttf".to_owned())), 2),
        ]
    );
    // Each is named by the asset's own key, which the host reads.
    for at in &fonts {
        assert!(all.objects[*at].1.iter().any(|(symbol, _)| symbol == "AssetBase::namePropertyKey"), "{:?}", all.objects[*at]);
    }
    assert!(all.objects.iter().all(|(ty, _)| ty != "FileAssetContentsBase"), "an asset's bytes are in the file");
    let r = Records::of(&scene);
    let face = |id: &str| r.unsigned(r.child(r.child(r.named(id), "TextBase"), "TextStylePaintBase"), "fontAssetId").unwrap_or(0);
    assert_eq!(["plain", "regular", "heavier", "lighter", "bold"].map(face), [0, 1, 2, 1, 2], "the platform font is position 0");
}

/// An `input` with `font-family` draws its value and its placeholder in
/// its face, as a text does: both paints name the asset of the face its
/// `font-style` and `font-weight` match, each face listed once. A page
/// whose only texts are such inputs lists no platform font; an input with
/// no `font-family` draws both in the platform font, upright or italic,
/// which is listed first.
///
/// Oracle: CSS Fonts 4, font matching for `font-style` and `font-weight`,
/// as for a text (`a_text_in_a_font_names_its_face_s_asset`,
/// `an_italic_text_names_the_italic_face_of_its_font`), and the rows
/// handed in.
#[test]
fn an_input_in_a_font_names_its_face_s_asset_for_its_value_and_its_placeholder() {
    let page = |fields: [&str; 3]| {
        let [first, second, third] = fields;
        format!(
            "\
font \"Brand\"
  400 = \"assets/brand.ttf\"
  400 italic = \"assets/brand-italic.ttf\"
  700 = \"assets/brand-bold.ttf\"

component Page
  props
    close: action

  state name = \"\"

  action rename(text: string)
    name = text

  view
    column
      input id=\"first\" value=name change=rename label=\"First\" placeholder=\"Ada\" {first}
      input id=\"second\" value=name change=rename label=\"Second\" placeholder=\"Grace\" {second}
      input id=\"third\" value=name change=rename label=\"Third\" placeholder=\"Edsger\" {third}
"
        )
    };
    let folder = [
        Asset { path: "assets/brand-bold.ttf", kind: AssetKind::Font, bytes: 2048 },
        Asset { path: "assets/brand-italic.ttf", kind: AssetKind::Font, bytes: 2048 },
        Asset { path: "assets/brand.ttf", kind: AssetKind::Font, bytes: 2048 },
    ];
    let (regular, bold) = (SceneAsset::Font { path: "assets/brand.ttf".to_string() }, SceneAsset::Font { path: "assets/brand-bold.ttf".to_string() });
    // The asset each value's paint names, and each placeholder's. An id the
    // file leaves out is the engine's default, 0.
    let drawn = |fields: [&str; 3]| {
        let page = page(fields);
        let files = [("main.pr", MAIN), ("page.pr", page.as_str())];
        let (_, _, scene) = compile_with_scene_components_in_file(&files, &folder, &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let r = Records::of(&scene);
        let paints = |ty: &str| -> Vec<u32> {
            (0..r.objects.len()).filter(|at| r.objects[*at].0 == ty).map(|at| r.unsigned(r.child(at, "TextStylePaintBase"), "fontAssetId").unwrap_or(0)).collect()
        };
        (scene.assets.clone(), paints("TextInputBase"), paints("TextBase"))
    };
    let faced = drawn(["font-family=\"Brand\" font-weight=700", "font-family=\"Brand\" font-weight=400", "font-family=\"Brand\" font-weight=600"]);
    assert_eq!(faced, (vec![bold.clone(), regular], vec![0, 1, 0], vec![0, 1, 0]), "no platform font, each face once");
    let mixed = drawn(["", "font-family=\"Brand\" font-weight=700", "font-weight=700"]);
    assert_eq!(mixed, (vec![SceneAsset::PlatformFont { italic: false }, bold], vec![0, 1, 0], vec![0, 1, 0]), "the platform font at 0 for an input with no face");
    // 700 italic draws in the 400 italic file, the only italic one.
    let slanted = drawn(["font-family=\"Brand\" font-style=\"italic\"", "font-style=\"italic\"", "font-family=\"Brand\" font-weight=700 font-style=\"italic\""]);
    let italic = SceneAsset::Font { path: "assets/brand-italic.ttf".to_string() };
    assert_eq!(slanted, (vec![SceneAsset::PlatformFont { italic: true }, italic], vec![1, 0, 1], vec![1, 0, 1]), "the platform's italic at 0 with no upright text");
}

/// A text with `font-style=italic` draws in an italic face: in a font
/// with an italic file, that file, chosen by weight among the italic
/// files alone, so `700` italic draws in the `400 italic` file and not in
/// the upright `700`; with no `font-family`, the phone's own italic,
/// which is listed after its upright face and before any face of a font;
/// `font-style=normal` draws upright. Each face is one asset, listed once
/// in the order the artboards first draw it.
///
/// Oracle: CSS Fonts 4, font matching (`font-style` first, then
/// `font-weight` among the faces of that style), and the rows handed in.
#[test]
fn an_italic_text_names_the_italic_face_of_its_font() {
    let page = "\
font \"Brand\"
  400 = \"assets/brand.ttf\"
  400 italic = \"assets/brand-italic.ttf\"
  700 = \"assets/brand-bold.ttf\"

component Page
  props
    close: action

  view
    column
      text \"Hello\" id=\"plain\"
      text \"Aside\" id=\"aside\" font-style=\"italic\"
      text \"Welcome\" id=\"regular\" font-family=\"Brand\"
      text \"Terms\" id=\"slanted\" font-family=\"Brand\" font-style=\"italic\"
      text \"Plans\" id=\"bold_slanted\" font-family=\"Brand\" font-weight=700 font-style=\"italic\"
      text \"Restore\" id=\"bold\" font-family=\"Brand\" font-weight=700
      text \"Cancel\" id=\"upright\" font-family=\"Brand\" font-style=\"normal\"
";
    let folder = [
        Asset { path: "assets/brand-bold.ttf", kind: AssetKind::Font, bytes: 2048 },
        Asset { path: "assets/brand-italic.ttf", kind: AssetKind::Font, bytes: 2048 },
        Asset { path: "assets/brand.ttf", kind: AssetKind::Font, bytes: 2048 },
    ];
    let files = [("main.pr", MAIN), ("page.pr", page)];
    let (_, _, scene) = compile_with_scene_components_in_file(&files, &folder, &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(
        scene.assets,
        [
            SceneAsset::PlatformFont { italic: false },
            SceneAsset::PlatformFont { italic: true },
            SceneAsset::Font { path: "assets/brand.ttf".to_string() },
            SceneAsset::Font { path: "assets/brand-italic.ttf".to_string() },
            SceneAsset::Font { path: "assets/brand-bold.ttf".to_string() },
        ]
    );
    let all = Records { objects: Records::all(&scene) };
    let fonts: Vec<usize> = (0..all.objects.len()).filter(|at| all.objects[*at].0 == "FontAssetBase").collect();
    // An id the file leaves out is the engine's default, 0.
    let read: Vec<(Option<&D>, u32)> = fonts.iter().map(|at| (all.get(*at, "name"), all.unsigned(*at, "assetId").unwrap_or(0))).collect();
    assert_eq!(
        read,
        [
            (Some(&D::String("System".to_owned())), 0),
            (Some(&D::String("System Italic".to_owned())), 1),
            (Some(&D::String("assets/brand.ttf".to_owned())), 2),
            (Some(&D::String("assets/brand-italic.ttf".to_owned())), 3),
            (Some(&D::String("assets/brand-bold.ttf".to_owned())), 4),
        ]
    );
    let r = Records::of(&scene);
    let face = |id: &str| r.unsigned(r.child(r.child(r.named(id), "TextBase"), "TextStylePaintBase"), "fontAssetId").unwrap_or(0);
    assert_eq!(["plain", "aside", "regular", "slanted", "bold_slanted", "bold", "upright"].map(face), [0, 1, 2, 3, 3, 4, 2]);
}

/// A text whose face switches as the view runs lists every face it may
/// switch to, each once however many texts may draw in it: a weight
/// chosen between weights written out the upright files they match, a
/// text whose weights all match one file that file alone, a slant chosen
/// the upright and the italic file its weight matches, and on the
/// phone's own font its upright face and its italic one, listed first.
/// Each paint starts in the face no weight and no slant draw in, and the
/// address the machine writes the face by (`face`) reads `700 normal` and
/// `400 italic` as the face a weight and slant written out would name.
///
/// Oracle: CSS Fonts 4, font matching (`font-style` first, then
/// `font-weight` among the faces of that style), and the rows handed in:
/// 400 upright is `brand.ttf`, 700 upright `brand-bold.ttf`, 400 italic
/// `brand-italic.ttf`.
#[test]
fn every_face_a_text_may_switch_to_is_listed_once() {
    let page = "\
font \"Brand\"
  400 = \"assets/brand.ttf\"
  400 italic = \"assets/brand-italic.ttf\"
  700 = \"assets/brand-bold.ttf\"

component Page
  props
    close: action

  state heavy = false
  state slanted = false

  view
    column
      text \"Hello\" id=\"plain\"
      text \"Plans\" id=\"weighted\" font-family=\"Brand\" font-weight=(heavy ? 700 : 400)
      text \"Terms\" id=\"heavier\" font-family=\"Brand\" font-weight=(heavy ? 900 : 700)
      text \"Aside\" id=\"slanted\" font-family=\"Brand\" font-style=(slanted ? \"italic\" : \"normal\")
      text \"Note\" id=\"own\" font-style=(slanted ? \"italic\" : \"normal\")
";
    let folder = [
        Asset { path: "assets/brand-bold.ttf", kind: AssetKind::Font, bytes: 2048 },
        Asset { path: "assets/brand-italic.ttf", kind: AssetKind::Font, bytes: 2048 },
        Asset { path: "assets/brand.ttf", kind: AssetKind::Font, bytes: 2048 },
    ];
    let files = [("main.pr", MAIN), ("page.pr", page)];
    let (plan, names, scene) = compile_with_scene_components_in_file(&files, &folder, &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(
        scene.assets,
        [
            SceneAsset::PlatformFont { italic: false },
            SceneAsset::PlatformFont { italic: true },
            SceneAsset::Font { path: "assets/brand.ttf".to_string() },
            SceneAsset::Font { path: "assets/brand-bold.ttf".to_string() },
            SceneAsset::Font { path: "assets/brand-italic.ttf".to_string() },
        ]
    );
    let r = Records::of(&scene);
    // An id the file leaves out is the engine's default, 0.
    let face = |id: &str| r.unsigned(r.child(r.child(r.named(id), "TextBase"), "TextStylePaintBase"), "fontAssetId").unwrap_or(0);
    // `heavier`'s weights, 900 and 700, both draw in the 700 file, so it
    // draws in that file and never switches.
    assert_eq!(["plain", "weighted", "heavier", "slanted", "own"].map(face), [0, 2, 3, 2, 0], "each that switches starts in the face 400 upright draws in");
    // The face each write names, through the address of `face`.
    let t = plan.tables();
    let addresses = &scene.addresses.components()[0];
    let written = |id: &str, value: &str| -> Vec<Option<Written>> {
        let object = names.object(addresses.component, id).unwrap_or_else(|| panic!("no element {id}"));
        let address = addresses.properties().iter().find(|one| one.object == object && t.string(one.key) == Some("face")).unwrap_or_else(|| panic!("no face address on {id}"));
        address.targets.iter().map(|target| addresses.written(target.kind, &primer_plan::Value::text(value))).collect()
    };
    let named = |at: u32| vec![Some(Written::Unsigned(at))];
    assert_eq!(written("weighted", "700 normal"), named(3));
    assert_eq!(written("weighted", "400 normal"), named(2));
    assert_eq!(written("weighted", "900 normal"), named(3), "900 in the heaviest upright file");
    assert_eq!(written("slanted", "400 italic"), named(4));
    assert_eq!(written("slanted", "400 normal"), named(2));
    assert_eq!(written("own", "400 italic"), named(1));
    assert_eq!(written("own", "700 normal"), named(0));
    for fixed in ["plain", "heavier"] {
        assert!(names.object(addresses.component, fixed).is_some_and(|object| addresses.properties().iter().all(|one| one.object != object || t.string(one.key) != Some("face"))), "a face fixed where the view is written has no address: {fixed}");
    }
}

/// Italic asked of a font with no italic file draws in its upright file
/// of the nearest weight: the text names that file's asset, and the
/// phone's italic face is not listed.
///
/// Oracle: CSS Fonts 4, font matching (`font-style` falls back to the
/// faces of the other style, then `font-weight` among them), and the rows
/// handed in.
#[test]
fn italic_in_a_font_with_no_italic_file_names_its_upright_face() {
    let page = "\
font \"Brand\"
  400 = \"assets/brand.ttf\"
  700 = \"assets/brand-bold.ttf\"

component Page
  props
    close: action

  view
    column
      text \"Terms\" id=\"slanted\" font-family=\"Brand\" font-style=\"italic\"
      text \"Plans\" id=\"bold_slanted\" font-family=\"Brand\" font-weight=700 font-style=\"italic\"
";
    let folder = [
        Asset { path: "assets/brand-bold.ttf", kind: AssetKind::Font, bytes: 2048 },
        Asset { path: "assets/brand.ttf", kind: AssetKind::Font, bytes: 2048 },
    ];
    let files = [("main.pr", MAIN), ("page.pr", page)];
    let (_, _, scene) = compile_with_scene_components_in_file(&files, &folder, &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(scene.assets, [SceneAsset::Font { path: "assets/brand.ttf".to_string() }, SceneAsset::Font { path: "assets/brand-bold.ttf".to_string() }]);
    let r = Records::of(&scene);
    // An id the file leaves out is the engine's default, 0.
    let face = |id: &str| r.unsigned(r.child(r.child(r.named(id), "TextBase"), "TextStylePaintBase"), "fontAssetId").unwrap_or(0);
    assert_eq!(["slanted", "bold_slanted"].map(face), [0, 1]);
}

/// The phone's italic face is listed only when a text draws in it, and
/// its upright face only when one draws in that: a page whose only text
/// with no `font-family` is italic lists the italic first, at position 0,
/// and each face of a font after it. A font written on one line has one
/// face, which an italic text draws in.
///
/// Oracle: CSS Fonts 4, font matching (a family's one face matches every
/// style), and the rows handed in.
#[test]
fn the_platform_s_italic_face_is_listed_only_where_a_text_draws_in_it() {
    let page = "\
font \"Mark\" = \"assets/mark.ttf\"

component Page
  props
    close: action

  view
    column
      text \"Aside\" id=\"aside\" font-style=\"italic\"
      text \"Welcome\" id=\"marked\" font-family=\"Mark\" font-style=\"italic\"
      text \"Terms\" id=\"upright\" font-family=\"Mark\"
";
    let folder = [Asset { path: "assets/mark.ttf", kind: AssetKind::Font, bytes: 2048 }];
    let files = [("main.pr", MAIN), ("page.pr", page)];
    let (_, _, scene) = compile_with_scene_components_in_file(&files, &folder, &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(scene.assets, [SceneAsset::PlatformFont { italic: true }, SceneAsset::Font { path: "assets/mark.ttf".to_string() }]);
    let all = Records { objects: Records::all(&scene) };
    let fonts: Vec<usize> = (0..all.objects.len()).filter(|at| all.objects[*at].0 == "FontAssetBase").collect();
    let read: Vec<(Option<&D>, u32)> = fonts.iter().map(|at| (all.get(*at, "name"), all.unsigned(*at, "assetId").unwrap_or(0))).collect();
    assert_eq!(read, [(Some(&D::String("System Italic".to_owned())), 0), (Some(&D::String("assets/mark.ttf".to_owned())), 1)]);
    let r = Records::of(&scene);
    let face = |id: &str| r.unsigned(r.child(r.child(r.named(id), "TextBase"), "TextStylePaintBase"), "fontAssetId").unwrap_or(0);
    assert_eq!(["aside", "marked", "upright"].map(face), [0, 1, 1]);
}

/// An `input`'s placeholder with no `::placeholder` draws in its text's
/// color at a third: the color it inherits, or its own. Where the machine
/// writes the text's color, as the view runs or while `disabled` holds,
/// the placeholder is one more target of that write, faded as it is
/// written. A `::placeholder`'s color is the placeholder's own, written
/// out in its record, or by the machine when it reads the scheme; an
/// `input`'s own block wins over its style's.
///
/// Oracle: CSS `::placeholder`, and each color written in the page at
/// alpha 0x55 of 0xff, worked by hand.
#[test]
fn a_placeholder_is_its_text_color_at_a_third_or_its_own() {
    let page = "\
style Field
  ::placeholder
    color=#00ff00
style Dim
  color=#202020
  :disabled
    color=#808080

component Page
  props
    close: action

  state name = \"\"
  state busy = false

  action rename(text: string)
    name = text

  view
    column color=#1d1d1f
      input id=\"inherits\" value=name change=rename label=\"A\" placeholder=\"a\"
      input id=\"own\" value=name change=rename label=\"B\" placeholder=\"b\" color=#336699
      input id=\"given\" value=name change=rename label=\"C\" placeholder=\"c\"
        ::placeholder
          color=#ff0000
      input id=\"styled\" value=name change=rename label=\"D\" placeholder=\"d\" class=Field
      input id=\"wins\" value=name change=rename label=\"E\" placeholder=\"e\" class=Field
        ::placeholder
          color=#0000ff
      input id=\"bound\" value=name change=rename label=\"F\" placeholder=\"f\" color=(busy ? \"#aa0000\" : \"#0000aa\")
      input id=\"dimmed\" value=name change=rename label=\"G\" placeholder=\"g\" class=Dim disabled=busy
      input id=\"schemed\" value=name change=rename label=\"H\" placeholder=\"h\"
        ::placeholder
          color=\"light-dark(#111111, #eeeeee)\"
";
    let (plan, names, scene) = compiled(page);
    let r = Records::of(&scene);
    let hint = |id: &str| {
        let holder = r.children(r.named(id), "LayoutComponentBase").into_iter().find(|at| r.get(*at, "name") == Some(&D::String("placeholder".to_owned()))).expect("a placeholder");
        r.child(r.child(r.child(r.child(holder, "TextBase"), "TextStylePaintBase"), "FillBase"), "SolidColorBase")
    };
    assert_eq!(r.color(hint("inherits")), Some(0x551d_1d1f), "the color it inherits at a third");
    assert_eq!(r.color(hint("own")), Some(0x5533_6699), "its own at a third");
    assert_eq!(r.color(hint("given")), Some(0xffff_0000), "its block's");
    assert_eq!(r.color(hint("styled")), Some(0xff00_ff00), "its style's block's");
    assert_eq!(r.color(hint("wins")), Some(0xff00_00ff), "its own block over its style's");

    let t = plan.tables();
    let addresses = &scene.addresses.components()[0];
    let targets = |id: &str, key: &str| -> Vec<(usize, ValueKind)> {
        let object = names.object(addresses.component, id).unwrap_or_else(|| panic!("no element {id}"));
        addresses
            .properties()
            .iter()
            .filter(|one| one.object == object && t.string(one.key) == Some(key))
            .flat_map(|one| one.targets.iter().map(|target| (target.local_id as usize, target.kind)))
            .collect()
    };
    for id in ["bound", "dimmed"] {
        assert!(targets(id, "color").contains(&(hint(id), ValueKind::Faded)), "{id}: the placeholder follows the text's color, faded");
    }
    assert_eq!(targets("schemed", "placeholder-color"), [(hint("schemed"), ValueKind::Color)], "the machine writes a block's color that reads the scheme");
    assert!(targets("schemed", "color").is_empty() && targets("given", "placeholder-color").is_empty(), "written out");
}

/// Three fields: one with a placeholder, one with none, and one whose
/// `disabled=` is worked out.
const PLACED: &str = "\
component Page
  props
    close: action

  state name = \"\"
  state motto = \"Stay\"
  state tried = \"\"
  state locked = true

  action rename(text: string)
    name = text

  action keep(text: string)
    tried = text

  view
    column gap=12 padding=24
      input id=\"name\" value=name change=rename label=\"Username\" placeholder=\"A name\" color=\"#336699\" background-color=\"#f2f2f7\" height=40
      input id=\"motto\" value=motto change=keep label=\"Motto\" color=\"#336699\" background-color=\"#f2f2f7\" height=40
      text tried id=\"tried\"
      input id=\"locked\" value=motto change=keep label=\"Locked\" disabled=locked color=\"#336699\" height=40
";

/// Where the machine writes `key` of `id`: each target's local id and
/// kind; none when it writes none.
fn targets_of(plan: &Plan, names: &SceneNames, scene: &Scene, id: &str, key: &str) -> Vec<(u32, ValueKind)> {
    let t = plan.tables();
    let addresses = &scene.addresses.components()[0];
    let object = names.object(addresses.component, id).unwrap_or_else(|| panic!("no element {id}"));
    addresses
        .properties()
        .iter()
        .filter(|one| one.object == object && t.string(one.key) == Some(key))
        .flat_map(|one| one.targets.iter().map(|target| (target.local_id, target.kind)))
        .collect()
}

/// The kinds of `targets`, as a set.
fn kinds(targets: &[(u32, ValueKind)]) -> Vec<String> {
    let mut kinds: Vec<String> = targets.iter().map(|(_, kind)| format!("{kind:?}")).collect();
    kinds.sort();
    kinds.dedup();
    kinds
}

/// Each `input`'s engine copy is hidden by one binding, `platform
/// controls`: its words box's opacity, its placeholder's display when it
/// has one, and its focus where nothing else decides it; the record under
/// its box is not among them. A field whose `disabled=` is worked out has
/// its focus in a binding of its own, `field focus`, and `disabled` writes
/// only its record's state.
///
/// Oracle: the program's three fields (one placeholder, one `disabled=`
/// worked out), and the engine's tree: the box the field sits in is the
/// field's parent.
#[test]
fn an_inputs_engine_copy_is_hidden_by_one_binding() {
    let (plan, names, scene) = compiled(PLACED);
    let targets = |id: &str, key: &str| targets_of(&plan, &names, &scene, id, key);
    let set = |kinds: &[&str]| kinds.iter().map(|kind| (*kind).to_owned()).collect::<Vec<_>>();
    assert_eq!(kinds(&targets("name", "platform controls")), set(&["FocusFlags", "PlatformDisplay", "PlatformOpacity"]));
    assert_eq!(kinds(&targets("motto", "platform controls")), set(&["FocusFlags", "PlatformOpacity"]));
    assert_eq!(kinds(&targets("locked", "platform controls")), set(&["PlatformOpacity"]));
    assert_eq!(kinds(&targets("locked", "field focus")), set(&["FocusFlags"]));
    assert_eq!(targets("locked", "field focus").len(), 1);
    assert_eq!(kinds(&targets("locked", "disabled")), set(&["Bool"]), "the record's disabled state alone");
    assert!(targets("name", "field focus").is_empty() && targets("motto", "field focus").is_empty());
    let r = Records::of(&scene);
    for id in ["name", "motto", "locked"] {
        let [(field, _)] = targets(id, "value").into_iter().filter(|(at, _)| r.objects[*at as usize].0 == "TextInputBase").collect::<Vec<_>>()[..] else { panic!("one field") };
        let opacity: Vec<u32> = targets(id, "platform controls").into_iter().filter(|(_, kind)| *kind == ValueKind::PlatformOpacity).map(|(at, _)| at).collect();
        assert_eq!(opacity, [r.unsigned(field as usize, "parentId").unwrap()], "{id}: the box its field sits in");
    }
}

/// A field written out as disabled is refused focus in its record, so
/// the host's placing it hides its words alone.
///
/// Oracle: the program's `disabled=true`.
#[test]
fn a_field_written_disabled_reads_no_focus_of_the_host() {
    let page = "\
component Page
  props
    close: action

  state name = \"\"

  action rename(text: string)
    name = text

  view
    column
      input id=\"off\" value=name change=rename label=\"Off\" disabled=true
";
    let (plan, names, scene) = compiled(page);
    let targets = |key: &str| targets_of(&plan, &names, &scene, "off", key);
    assert_eq!(kinds(&targets("platform controls")), ["PlatformOpacity"]);
    assert!(targets("field focus").is_empty());
}

/// An `input` inside a box whose role is worked out, and may be an image
/// that hides it: its record's hidden state is one binding, which reads
/// only what may hide it, never whether the host places the platform's
/// controls.
///
/// Oracle: an image hides the records nearest beneath it (the semantics
/// module's rule); spec section 11, a field the host places keeps its
/// place in the one reading order.
#[test]
fn a_field_whose_hiding_is_worked_out_reads_no_host_in_it() {
    let page = "\
component Page
  props
    close: action

  state name = \"\"
  state pictured = true

  action rename(text: string)
    name = text

  view
    column
      box role=(pictured ? \"image\" : \"group\") label=\"A lake\" padding=4 id=\"picture\"
        input id=\"name\" value=name change=rename label=\"Username\"
";
    let (plan, names, scene) = compiled(page);
    let t = plan.tables();
    let page_id = t.stack_routes[0].component;
    let object = names.object(page_id, "name").unwrap();
    let at = t.bindings.iter().position(|binding| binding.component == page_id && binding.object == object && t.string(binding.key) == Some("hidden")).expect("its hidden state is worked out");
    let reads = plan.binding_reads(BindingId(u32::try_from(at).unwrap()));
    assert!(!reads.contains(&Read::Env(EnvField::PlatformControls)), "{reads:?}");
    assert_eq!(kinds(&targets_of(&plan, &names, &scene, "name", "platform controls")), ["FocusFlags", "PlatformOpacity"], "its record is not the host's to hide");
}

/// A root whose stack shows `Plans` as a cover, `Checkout` with `move`
/// and with `fade`, and `Home` as a push. `Plans` and `Checkout` both name
/// `swatch`, a solid box, `plan`, a box holding `name`, and `title`, a
/// written text; each names `price`, a text whose words are a value. `Home` names only
/// `welcome`, and draws `Checkout` inside it; `Plans` draws `Badge`, which
/// no route presents.
const MOVED: &str = "\
routes nav
  plans \"/\"
  checkout \"/checkout\"
  home \"/home\"
  quick \"/quick\"

event client opened()

component App
  on opened
    open

  action open
    nav = push(nav, path(\"plans\"))

  action show
    nav = push(nav, path(\"checkout\"))

  action back_out
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == \"plans\"
        Plans(choose=show)  presentation=\"cover\"
      if e.name == \"checkout\"
        Checkout(close=back_out)  presentation=\"custom\"
      if e.name == \"home\"
        Home(close=back_out)
      if e.name == \"quick\"
        Checkout(close=back_out)  presentation=\"fade\"

component Plans
  props
    choose: action
  state price = \"$39\"
  view
    column
      box id=\"swatch\" shared-element=\"swatch\" width=40 height=40 background-color=#1d3a5c
      button id=\"plan\" shared-element=\"plan\" press=choose background-color=#1d3a5c
        text \"Yearly\" id=\"name\" shared-element=\"name\"
      text price id=\"price\" shared-element=\"price\"
      text \"Choose a plan\" id=\"title\" shared-element=\"title\"
      Badge

component Checkout
  props
    close: action
  state price = \"$39\"
  view
    column
      box id=\"swatch\" shared-element=\"swatch\" width=64 height=64 background-color=#1d3a5c
      column id=\"plan\" shared-element=\"plan\" background-color=#1d3a5c
        text \"Yearly\" id=\"name\" shared-element=\"name\"
      text price id=\"price\" shared-element=\"price\"
      text \"Checkout\" id=\"title\" shared-element=\"title\"
      button press=close
        text \"Back\"

component Home
  props
    close: action
  view
    column
      text \"Welcome\" id=\"welcome\" shared-element=\"welcome\"
      Checkout(close=close)

component Badge
  view
    text \"Best value\"
";

/// [`MOVED`] with each `move` and `fade` row written as `with`.
fn moved_as(with: &str) -> (Plan, SceneNames, Scene) {
    let source = MOVED.replace("presentation=\"custom\"", &format!("presentation=\"{with}\"")).replace("presentation=\"fade\"", &format!("presentation=\"{with}\""));
    let files = [("main.pr", source.as_str())];
    compile_with_scene_components_in_file(&files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{with}:\n{}", refused.text(&files)))
}

fn moved() -> (Plan, SceneNames, Scene) {
    let files = [("main.pr", MOVED)];
    compile_with_scene_components_in_file(&files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)))
}

/// The plan's component named `name`.
fn component_named(plan: &Plan, name: &str) -> primer_plan::ComponentId {
    let t = plan.tables();
    let at = t.components.iter().position(|row| t.string(row.name) == Some(name)).expect(name);
    primer_plan::ComponentId(u32::try_from(at).unwrap())
}

/// The flight key on the layout record of the element of `component`
/// named `id`.
fn flight_key(r: &Records, names: &SceneNames, scene: &Scene, component: primer_plan::ComponentId, id: &str) -> Option<u32> {
    let object = names.object(component, id).unwrap_or_else(|| panic!("no object {id}"));
    let at = scene.addresses.component(component).and_then(|one| one.object(object)).unwrap_or_else(|| panic!("no box for {id}")) as usize;
    r.unsigned(r.child(at, "LayoutCssStyleBase"), "flightKey")
}

/// What the timeline named `name` keys: each keyed object's local id,
/// the property it keys, and its keys' values in order.
fn keyed_by(r: &Records, name: &str) -> Vec<(u32, u32, Vec<f32>)> {
    let mut keyed: Vec<(u32, u32, Vec<f32>)> = Vec::new();
    let (mut inside, mut object) = (false, 0);
    for at in 0..r.objects.len() {
        match r.objects[at].0.as_str() {
            "LinearAnimationBase" => inside = r.get(at, "name") == Some(&D::String(name.to_owned())),
            "KeyedObjectBase" if inside => object = r.unsigned(at, "objectId").unwrap_or(0),
            "KeyedPropertyBase" if inside => keyed.push((object, r.unsigned(at, "propertyKey").unwrap_or(0), Vec::new())),
            "KeyFrameDoubleBase" if inside => keyed.last_mut().expect("a key under a property").2.push(r.number(at, "value").unwrap_or(0.0)),
            _ => {}
        }
    }
    keyed
}

/// A component a `move` row presents flies each pair over each component
/// that can be beneath it, itself included. On its own artboard, which
/// clips nothing, as every row of the page: no fade box, though a `fade`
/// row presents it too; a backdrop first under the artboard, not shown at
/// rest; a flight key on each element that flies, by its place among
/// them; and, for each step that flies, a flight record for each copy of
/// each pair forward and then back, the copy beneath first, each laid out
/// or scaled as its element is. Its timelines are the plain fade's, then
/// each flying step's two halves, then the rest pose and the still one,
/// and a layer for each half. A flying step's halves fly each record from
/// 0 to 1 and fade its own copy in arriving and out leaving; the copy
/// beneath holds at 1 when both copies are solid boxes, childless and
/// opaque, and else fades the other way. The page names every step both ways, the flying ones
/// with their flight timeline's place and a unit for each pair, and its
/// addresses give each step's number, names and length, and the halves of
/// its plain fade, with a `fade` row or without one. A text whose
/// words are a value, and an element inside one that flies, have no
/// flight key; a step over `Home`, which shares no `id`, plays the plain
/// fade.
///
/// Oracle: the transitions spec, lines 144 to 189 (what matches, and a
/// matched element inside another rides it) and 183 (hold or crossfade);
/// the engine's live moves (`third_party/nux/docs/live-moves.md`:
/// a step's records on its upper Screen, its own version written later,
/// `flightAnimationId` an index among that Screen's animations); the step
/// contract (`primer_plan::step_inputs`) and the step defaults.
#[test]
fn a_move_row_s_component_flies_its_pairs_over_each_page_beneath_it() {
    use primer_plan::step_inputs::{ENTER_DONE_EVENT, EXIT_DONE_EVENT, FADE_STEP, move_step};
    let (plan, names, scene) = moved();
    let boards = artboards(&scene);
    let (plans, checkout, home, badge) = (component_named(&plan, "Plans"), component_named(&plan, "Checkout"), component_named(&plan, "Home"), component_named(&plan, "Badge"));
    let board = |component| &boards[scene.addresses.component(component).expect("its table").artboard as usize];
    for row in [plans, checkout, home] {
        assert_eq!(board(row).get(0, "clip"), Some(&D::Bool(false)), "a row of the page clips nothing");
    }
    assert_eq!(board(badge).get(0, "clip"), None, "no row of the page");

    let r = board(checkout);
    let table = scene.addresses.component(checkout).unwrap();
    let root = table.object(names.object(checkout, "plan").unwrap()).unwrap() as usize;
    let column = r.unsigned(root, "parentId").unwrap() as usize;
    assert_eq!(r.unsigned(column, "parentId"), Some(0), "the view is the artboard's: no fade box");
    let [backdrop, ..] = r.children(0, "LayoutComponentBase")[..] else { panic!("the backdrop first under the artboard") };
    assert!(backdrop < column);
    let backdrop_css = r.child(backdrop, "LayoutCssStyleBase");
    assert_eq!(r.unsigned(backdrop_css, "display"), Some(3), "not shown at rest");
    assert_eq!((r.unsigned(backdrop_css, "zIndexKind"), r.number(backdrop_css, "zIndex")), (Some(1), Some(-1.0)), "beneath the view");

    for (component, at) in [(checkout, r), (plans, board(plans))] {
        assert_eq!(flight_key(at, &names, &scene, component, "swatch"), Some(1));
        assert_eq!(flight_key(at, &names, &scene, component, "plan"), Some(2));
        assert_eq!(flight_key(at, &names, &scene, component, "title"), Some(3));
        assert_eq!(flight_key(at, &names, &scene, component, "name"), None, "it rides `plan`");
        assert_eq!(flight_key(at, &names, &scene, component, "price"), None, "its words are a value");
    }
    assert_eq!(flight_key(board(home), &names, &scene, home, "welcome"), None, "no pair");

    // Three pairs in each of two steps that fly, each way: the boxes laid
    // out, the title scaled, each copy beneath first.
    let flights: Vec<usize> = (0..r.objects.len()).filter(|at| r.objects[*at].0 == "LiveFlightBase").collect();
    assert_eq!(flights.len(), 24);
    let keys: Vec<(u32, u32)> = flights.iter().map(|at| (r.unsigned(*at, "key").unwrap(), r.unsigned(*at, "sizeMode").unwrap_or(0))).collect();
    let step: [(u32, u32); 12] = [(1, 1), (2, 1), (3, 1), (4, 1), (5, 0), (6, 0), (7, 1), (8, 1), (9, 1), (10, 1), (11, 0), (12, 0)];
    assert_eq!(keys[..12], step);
    assert_eq!(keys[12..].iter().map(|(key, mode)| (key - 12, *mode)).collect::<Vec<_>>(), step);
    assert!(flights.iter().all(|at| r.unsigned(*at, "parentId").unwrap_or(0) == 0));

    let forward = "Plans>Checkout";
    let back = "Plans>Checkout.reverse";
    assert_eq!(
        names_of(r, "LinearAnimationBase"),
        [ENTER_DONE_EVENT, EXIT_DONE_EVENT, forward, back, "Checkout>Checkout", "Checkout>Checkout.reverse", "rest", "still"]
    );
    // The machine's own layers are not named; the halves' layers are.
    let layers: Vec<&str> = (0..r.objects.len())
        .filter(|at| r.objects[*at].0 == "StateMachineLayerBase")
        .filter_map(|at| match r.get(at, "name") {
            Some(D::String(name)) => Some(name.as_str()),
            _ => None,
        })
        .collect();
    for layer in ["entering", "exiting", "entering Plans>Checkout", "exiting Plans>Checkout", "entering Checkout>Checkout", "exiting Checkout>Checkout"] {
        assert!(layers.contains(&layer), "{layer}: {layers:?}");
    }
    let events = names_of(r, "EventBase");
    assert!(events.contains(&ENTER_DONE_EVENT) && events.contains(&EXIT_DONE_EVENT), "{events:?}");
    // Each flight record's fade along each half, by its local id.
    let (progress, fade) = (62033, 62036);
    let faded = |name: &str| -> Vec<(u32, Vec<f32>)> {
        let keyed = keyed_by(r, name);
        for (object, key, values) in &keyed {
            if *key == progress {
                assert!(flights.contains(&(*object as usize)) && *values == [0.0, 1.0], "{name}: {keyed:?}");
            }
        }
        keyed.into_iter().filter(|(_, key, _)| *key == fade).map(|(object, _, values)| (object, values)).collect()
    };
    let at = |n: usize, from: f32, to: f32| (u32::try_from(flights[n]).unwrap(), vec![from, to]);
    assert_eq!(
        faded(forward),
        [at(0, 1.0, 1.0), at(1, 0.0, 1.0), at(2, 1.0, 0.0), at(3, 0.0, 1.0), at(4, 1.0, 0.0), at(5, 0.0, 1.0)],
        "the swatch's copy beneath holds; the plan's and the title's crossfade"
    );
    assert_eq!(faded(back), [at(6, 1.0, 1.0), at(7, 1.0, 0.0), at(8, 0.0, 1.0), at(9, 1.0, 0.0), at(10, 0.0, 1.0), at(11, 1.0, 0.0)]);
    assert!(faded(ENTER_DONE_EVENT).is_empty(), "the plain fade flies nothing");

    // The page's steps, both ways.
    let page = artboards(&scene).pop().unwrap();
    let steps: Vec<usize> = (0..page.objects.len()).filter(|at| page.objects[*at].0 == "LiveStepBase").collect();
    let text = |at: usize, name: &str| match page.get(at, name) {
        Some(D::String(text)) => text.clone(),
        other => panic!("{name}: {other:?}"),
    };
    let said: Vec<(String, String, String, Option<u32>)> = steps.iter().map(|at| (text(*at, "name"), text(*at, "fromArtboard"), text(*at, "toArtboard"), page.unsigned(*at, "flightAnimationId"))).collect();
    let own = |name: &str, from: &str, to: &str, animation: Option<u32>| (name.to_owned(), from.to_owned(), to.to_owned(), animation);
    assert_eq!(
        said,
        [
            own(forward, "Plans", "Checkout", Some(2)),
            own(back, "Checkout", "Plans", Some(3)),
            own("Checkout>Checkout", "Checkout", "Checkout", Some(4)),
            own("Checkout>Checkout.reverse", "Checkout", "Checkout", Some(5)),
            own("Home>Checkout", "Home", "Checkout", None),
            own("Home>Checkout.reverse", "Checkout", "Home", None),
        ]
    );
    let units = |step: usize| -> Vec<[u32; 4]> {
        page.children(step, "LiveStepUnitBase")
            .iter()
            .map(|at| ["outgoingUnitKey", "incomingUnitKey", "outgoingFlightKey", "incomingFlightKey"].map(|name| page.unsigned(*at, name).unwrap_or(0)))
            .collect()
    };
    assert_eq!(units(steps[0]), [[1, 1, 1, 2], [2, 2, 3, 4], [3, 3, 5, 6]]);
    assert_eq!(units(steps[1]), [[1, 1, 8, 7], [2, 2, 10, 9], [3, 3, 12, 11]], "back, its own copy outgoing");
    assert_eq!(units(steps[2]), [[1, 1, 13, 14], [2, 2, 15, 16], [3, 3, 17, 18]]);
    assert!(units(steps[4]).is_empty() && units(steps[5]).is_empty());

    // Its addresses.
    let length = rive_compiler_core::step_defaults::step_defaults().duration_ms;
    let timing = table.timing().expect("its presentation timing");
    assert_eq!((timing.enter.duration_ms, timing.exit.duration_ms), (length, length));
    for other in [plans, home, badge] {
        let one = scene.addresses.component(other).unwrap();
        assert!(one.timing().is_none());
    }
    // A component only `custom` rows present still carries its presentation timing.
    let (plan, _, scene) = moved_as("custom");
    let only = scene.addresses.component(component_named(&plan, "Checkout")).unwrap();
    let timing = only.timing().expect("its timing, with no `fade` row");
    assert_eq!((timing.enter.duration_ms, timing.exit.duration_ms), (length, length));
}

/// `move` changes nothing but what it writes: [`MOVED`] with each `move`
/// and `fade` row a push gives the same artboards, less the rows' clip
/// and the flight keys, for every component but the one `move`
/// presents; so `Badge`, which no route presents, is byte for byte the
/// same, and `Home` draws `Checkout` inside it as before, with the same
/// fit. With no `move` row the file has no clip, flight key, flight or
/// step written.
///
/// Oracle: the engine's live moves (`flightKey` is read by no layout;
/// `third_party/nux/defs/nuxie/layout_css_style.json`), and
/// [`a_move_row_s_component_flies_its_pairs_over_each_page_beneath_it`].
#[test]
fn a_move_row_changes_no_other_component_and_no_page_without_one() {
    let (plan, _, scene) = moved();
    let (pushed_plan, _, pushed) = moved_as("push");
    let checkout = component_named(&plan, "Checkout");
    let strip = |r: &Records| -> Vec<(String, Vec<(String, D)>)> {
        r.objects
            .iter()
            .enumerate()
            .map(|(at, (ty, properties))| {
                let kept = properties.iter().filter(|(symbol, _)| !(symbol.ends_with("::flightKeyPropertyKey") || (at == 0 && symbol.ends_with("::clipPropertyKey")))).cloned().collect();
                (ty.clone(), kept)
            })
            .collect()
    };
    // `Checkout` writes a state machine under `move` (for its transitions) and
    // none under `push` (presses write no machine), so `Home`'s use of
    // `Checkout` carries one extra `NestedStateMachineBase` under `move` (which
    // shifts `styleIdPropertyKey` of `column` and the host by 1).
    let strip_nested_machine = |r: &Records| -> Vec<(String, Vec<(String, D)>)> {
        strip(r)
            .into_iter()
            .filter(|(ty, _)| ty != "NestedStateMachineBase")
            .map(|(ty, properties)| {
                let kept = properties.into_iter().filter(|(symbol, _)| !symbol.ends_with("::styleIdPropertyKey")).collect();
                (ty, kept)
            })
            .collect()
    };
    let (boards, pushed_boards) = (artboards(&scene), artboards(&pushed));
    assert_eq!(boards.len(), pushed_boards.len());
    let moving = scene.addresses.component(checkout).unwrap().artboard as usize;
    let home = scene.addresses.component(component_named(&plan, "Home")).unwrap().artboard as usize;
    for (n, (one, other)) in boards.iter().zip(&pushed_boards).enumerate().take(boards.len() - 1) {
        if n == moving {
            continue;
        }
        if n == home {
            assert!(strip_nested_machine(one) == strip_nested_machine(other), "artboard {n} (Home) changed beyond Checkout's NestedStateMachineBase");
        } else {
            assert!(strip(one) == other.objects, "artboard {n} changed with `move`");
        }
    }
    let badge = scene.addresses.component(component_named(&plan, "Badge")).unwrap().artboard as usize;
    assert!(boards[badge].objects == pushed_boards[badge].objects, "a component no route presents is byte for byte the same");
    // The backdrop's records come before the view, so the view's local
    // ids, and the parent ids that name them, move; each fit still writes
    // the same value on the same record.
    let fits = |scene: &Scene, board: &Records| -> Vec<String> {
        let fits = scene.addresses.component(checkout).unwrap().fits().to_vec();
        fits.iter()
            .map(|fit| {
                let (ty, properties) = &strip(board)[fit.target.local_id as usize];
                let kept: Vec<_> = properties.iter().filter(|(symbol, _)| !symbol.ends_with("::parentIdPropertyKey")).collect();
                format!("{ty} {kept:?} {} {:?} {:?}", fit.target.property, fit.target.kind, fit.value)
            })
            .collect()
    };
    assert_eq!(fits(&scene, &boards[moving]), fits(&pushed, &pushed_boards[moving]), "`Checkout` fits `Home`'s host as before");
    assert_eq!(component_named(&pushed_plan, "Checkout"), checkout);

    let (_, _, faded) = detail_shown("fade");
    for scene in [&pushed, &faded] {
        let all = Records::all(scene);
        assert!(!all.iter().any(|(ty, _)| ty.starts_with("LiveFlight") || ty.starts_with("LiveStep")), "no flight or step");
        assert!(!all.iter().any(|(_, properties)| properties.iter().any(|(symbol, _)| symbol.ends_with("::flightKeyPropertyKey") || symbol.ends_with("::clipPropertyKey"))), "no flight key or clip");
    }
}

/// A root whose stack shows `Plans` as a cover and `Checkout` with `move`.
/// Both draw `Progress`, a `transferable` component, as `progress`, and a
/// solid box `swatch`.
const CARRIED: &str = "\
routes nav
  plans \"/\"
  checkout \"/checkout\"

event client opened()

component App
  on opened
    open

  action open
    nav = push(nav, path(\"plans\"))

  action show
    nav = push(nav, path(\"checkout\"))

  action back_out
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == \"plans\"
        Plans(choose=show)  presentation=\"cover\"
      if e.name == \"checkout\"
        Checkout(close=back_out)  presentation=\"custom\"

component Progress transferable
  state taps = 0

  action tap
    taps = taps + 1

  view
    button press=tap
      text `${taps} taps`

component Plans
  props
    choose: action
  view
    column
      box id=\"swatch\" shared-element=\"swatch\" width=40 height=40 background-color=#1d3a5c
      Progress shared-element=\"progress\"
      button press=choose
        text \"Next\"

component Checkout
  props
    close: action
  view
    column
      box id=\"swatch\" shared-element=\"swatch\" width=64 height=64 background-color=#1d3a5c
      Progress shared-element=\"progress\"
      button press=close
        text \"Back\"
";

/// A pair of uses of one `transferable` component flies one living
/// instance: each way its step writes one flight record for it, which its
/// unit names as both its outgoing and its incoming one and marks as
/// transferring, and its half keys how far that record has flown and no
/// fade, so the instance flies at full strength. The other pair flies two
/// copies as before. The step's addresses name the two uses it carries
/// between by their regions, the use of `Progress` in `Plans` and the one
/// in `Checkout`. Without the mark the same pair flies two copies, with no
/// unit transferring and nothing carried.
///
/// Oracle: the engine's live moves (`third_party/nux/docs/live-moves.md`:
/// a transferring unit names one flight record twice, and the fade's
/// default is 1), the motion plan's section 7 (one living instance flies a
/// pair of uses of a `transferable` component), and the plan's own region
/// table for which region is each use.
#[test]
fn a_pair_of_transferable_uses_flies_one_living_instance() {
    let compiled = |source: &str| {
        let files = [("main.pr", source)];
        compile_with_scene_components_in_file(&files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)))
    };
    let (plan, _, scene) = compiled(CARRIED);
    let (plans, checkout, progress) = (component_named(&plan, "Plans"), component_named(&plan, "Checkout"), component_named(&plan, "Progress"));
    let boards = artboards(&scene);
    let r = &boards[scene.addresses.component(checkout).unwrap().artboard as usize];
    let flights: Vec<usize> = (0..r.objects.len()).filter(|at| r.objects[*at].0 == "LiveFlightBase").collect();
    assert_eq!(flights.len(), 12, "two copies of the swatch and one instance, each way, over Plans and over Checkout itself");

    let page = artboards(&scene).pop().unwrap();
    let steps: Vec<usize> = (0..page.objects.len()).filter(|at| page.objects[*at].0 == "LiveStepBase").collect();
    let named = |at: usize| match page.get(at, "name") {
        Some(D::String(name)) => name.clone(),
        other => panic!("{other:?}"),
    };
    let units = |step: usize| -> Vec<([u32; 4], bool)> {
        page.children(step, "LiveStepUnitBase")
            .iter()
            .map(|at| {
                let keys = ["outgoingUnitKey", "incomingUnitKey", "outgoingFlightKey", "incomingFlightKey"].map(|name| page.unsigned(*at, name).unwrap_or(0));
                (keys, page.get(*at, "transfers") == Some(&D::Bool(true)))
            })
            .collect()
    };
    let flight_keys: Vec<u32> = flights.iter().map(|at| r.unsigned(*at, "key").unwrap()).collect();
    for (step, way) in [(steps[0], "Plans>Checkout"), (steps[1], "Plans>Checkout.reverse")] {
        assert_eq!(named(step), way);
        let units = units(step);
        assert_eq!(units.len(), 2, "{way}: {units:?}");
        let carried: Vec<_> = units.iter().filter(|(_, transfers)| *transfers).collect();
        let [([outgoing, incoming, outgoing_flight, incoming_flight], _)] = carried[..] else { panic!("{way}: one unit transfers: {units:?}") };
        assert_eq!(outgoing, incoming, "{way}: one `id` both ends");
        assert_eq!(outgoing_flight, incoming_flight, "{way}: one record, named twice");
        assert!(flight_keys.contains(outgoing_flight));
        let ([.., two_out, two_in], _) = units.iter().find(|(_, transfers)| !*transfers).unwrap();
        assert_ne!(two_out, two_in, "{way}: the swatch flies two copies");
    }
    let carrier = |step: usize| {
        let ([.., flight], _) = units(step).into_iter().find(|(_, transfers)| *transfers).unwrap();
        flights[flight_keys.iter().position(|key| *key == flight).unwrap()]
    };
    let (onward, backward) = (carrier(steps[0]), carrier(steps[1]));
    assert_ne!(onward, backward, "a record each way");
    let (progress_key, fade_key) = (62033, 62036);
    for (way, record) in [("Plans>Checkout", onward), ("Plans>Checkout.reverse", backward)] {
        let keyed = keyed_by(r, way);
        let own: Vec<(u32, Vec<f32>)> = keyed.iter().filter(|(object, ..)| *object as usize == record).map(|(_, key, values)| (*key, values.clone())).collect();
        assert_eq!(own, [(progress_key, vec![0.0, 1.0])], "{way}: flown, at full strength");
        assert_eq!(keyed.iter().filter(|(_, key, _)| *key == fade_key).count(), 2, "{way}: the swatch's two copies fade");
    }

    // The uses it carries between, by the plan's regions.
    let t = plan.tables();
    let use_of = |component: primer_plan::ComponentId| -> primer_plan::RegionId {
        let found: Vec<usize> = (0..t.regions.len())
            .filter(|at| {
                let row = &t.regions[*at];
                row.component == component
                    && row.kind == primer_plan::RegionKind::Use
                    && t.arms_of(primer_plan::RegionId(u32::try_from(*at).unwrap())).unwrap_or_default().iter().any(|arm| matches!(arm.shows, primer_plan::Shows::Component { component, .. } if component == progress))
            })
            .collect();
        let [at] = found[..] else { panic!("one use of Progress: {found:?}") };
        primer_plan::RegionId(u32::try_from(at).unwrap())
    };
    let table = scene.addresses.component(checkout).unwrap();
    assert!(table.timing().is_some(), "Checkout has presentation timing");
    let _ = use_of;

    // Without the mark, two copies fly.
    let (plan, _, scene) = compiled(&CARRIED.replace("component Progress transferable", "component Progress"));
    let checkout = component_named(&plan, "Checkout");
    let boards = artboards(&scene);
    let r = &boards[scene.addresses.component(checkout).unwrap().artboard as usize];
    assert_eq!((0..r.objects.len()).filter(|at| r.objects[*at].0 == "LiveFlightBase").count(), 16);
    let page = artboards(&scene).pop().unwrap();
    assert!(!page.objects.iter().any(|(_, properties)| properties.iter().any(|(symbol, _)| symbol.ends_with("::transfersPropertyKey"))), "no unit transfers");
    assert!(plan.tables().shared_elements_of(checkout).iter().all(|row| row.transferable.is_none()));
}

/// [`MOVED`] with Plans' card rounded by `card`, both swatches rounded by
/// 8, and Checkout's header square.
/// The four corner controls of a flight record.
const CORNERS: [u32; 4] = [62037, 62038, 62039, 62040];

/// Each corner key Checkout's step timelines hold: the timeline, the
/// flight record's key, the corner and its values.
fn cornered(scene: &Scene, plan: &Plan) -> Vec<(String, u32, u32, Vec<f32>)> {
    let checkout = component_named(plan, "Checkout");
    let r = &artboards(scene)[scene.addresses.component(checkout).unwrap().artboard as usize];
    let timelines: Vec<String> = (0..r.objects.len())
        .filter(|at| r.objects[*at].0 == "LinearAnimationBase")
        .filter_map(|at| match r.get(at, "name") {
            Some(D::String(name)) => Some(name.clone()),
            _ => None,
        })
        .collect();
    let key_of = |object: u32| r.unsigned(object as usize, "key").unwrap_or(0);
    timelines
        .iter()
        .flat_map(|name| keyed_by(r, name).into_iter().filter(|(_, key, _)| CORNERS.contains(key)).map(|(object, key, values)| (name.clone(), key_of(object), key, values)))
        .collect()
}

/// The corners the card's records key when it is rounded by `radius`
/// beneath and square above: flight keys 3 and 4 forward, from `radius` to
/// 0, and 9 and 10 back, from 0 to `radius`.
fn card_corners(radius: f32) -> Vec<(String, u32, u32, Vec<f32>)> {
    let mut expected = Vec::new();
    for (name, flights, from, to) in [("Plans>Checkout", [3, 4], radius, 0.0), ("Plans>Checkout.reverse", [9, 10], 0.0, radius)] {
        for flight in flights {
            for key in CORNERS {
                expected.push((name.to_owned(), flight, key, vec![from, to]));
            }
        }
    }
    expected
}

fn rounded(card: &str) -> (Plan, SceneNames, Scene) {
    let source = MOVED
        .replace("button id=\"plan\" shared-element=\"plan\" press=choose background-color=#1d3a5c", &format!("button id=\"plan\" shared-element=\"plan\" press=choose background-color=#1d3a5c border-radius={card}"))
        .replace("height=40 background-color=#1d3a5c", "height=40 background-color=#1d3a5c border-radius=8")
        .replace("height=64 background-color=#1d3a5c", "height=64 background-color=#1d3a5c border-radius=8");
    let files = [("main.pr", source.as_str())];
    compile_with_scene_components_in_file(&files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{card}:\n{}", refused.text(&files)))
}

/// A pair whose copies have different corners, written in points, shares
/// one outline: both its flight records key their four corners from the
/// copy they leave to the copy they land on, along the flight's own curve.
/// Plans' rounded card flies into Checkout's square header from 16 to 0
/// arriving, and from 0 to 16 leaving. The swatches, rounded alike, and
/// the texts, which scale, key no corners, and neither does any other
/// step. A card rounded by a percent keys none: it is not plain points.
///
/// Oracle: the shared outline rule (`flight_rules::shared_outline`,
/// moved from the older path's `units/outline.rs`), and how the older
/// path keys it (`units/flights.rs`, `key_corners`): the same corners on
/// both copies, `from + (to - from)` times the flight's progress; a flight
/// that shares none keys none and keeps the record's own -1
/// (`defs/nuxie/live_flight.json`).
#[test]
fn a_rounded_card_and_a_square_header_share_one_outline_in_flight() {
    let (plan, _, scene) = rounded("16");
    assert_eq!(cornered(&scene, &plan), card_corners(16.0), "the card's two copies key their four corners each way, and nothing else keys a corner");

    let (plan, _, scene) = rounded("\"50%\"");
    assert_eq!(cornered(&scene, &plan), Vec::new(), "a percent radius shares no outline");
    let (plan, _, scene) = moved();
    assert_eq!(cornered(&scene, &plan), Vec::new(), "square copies share none");
}

/// A card whose style rounds it 16, and 4 under `:disabled`, flies the
/// corners it is drawn with, as the emitter resolves its `disabled=`: 4
/// when `disabled=true`, 16 when `disabled=false`, and none at all when
/// `disabled=` reads a state, where it shows either as the view runs, as a
/// radius read from a value keys none.
///
/// Oracle: what the emitter draws for a `:disabled` part
/// (`AttributeDecl::held`), and the shared outline rule's "plain" corners
/// (`flight_rules::shared_outline`).
#[test]
fn a_disabled_card_flies_the_corners_it_is_drawn_with() {
    let disabled = |value: &str| {
        let source = MOVED
            .replace("button id=\"plan\" shared-element=\"plan\" press=choose background-color=#1d3a5c", &format!("button id=\"plan\" shared-element=\"plan\" press=choose background-color=#1d3a5c class=Card disabled={value}"))
            .replace("event client opened()\n\n", "event client opened()\n\nstyle Card\n  border-radius=16\n  :disabled\n    border-radius=4\n\n")
            .replacen("  state price = \"$39\"\n", "  state price = \"$39\"\n  state locked = false\n", 1);
        let files = [("main.pr", source.as_str())];
        let (plan, _, scene) = compile_with_scene_components_in_file(&files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{value}:\n{}", refused.text(&files)));
        cornered(&scene, &plan)
    };
    assert_eq!(disabled("true"), card_corners(4.0), "disabled, the part's 4");
    assert_eq!(disabled("false"), card_corners(16.0), "enabled, the style's 16");
    assert_eq!(disabled("locked"), Vec::new(), "either as the view runs: no corners keyed");
}

/// A swatch whose style gives a gradient only under `:disabled` holds
/// beneath its upper copy, as a solid opaque swatch does, where its
/// `disabled=` is written `false`, since no gradient is drawn; written
/// `true`, the gradient is drawn and the two crossfade.
///
/// Oracle: the transitions spec's hold or crossfade (line 183: the copy
/// beneath holds when both copies are solid boxes, childless and opaque),
/// and what the emitter draws for a `:disabled` part
/// (`AttributeDecl::held`).
#[test]
fn a_swatch_holds_where_its_disabled_gradient_is_not_drawn() {
    let beneath = |value: &str| {
        let source = MOVED
            .replace(
                "      box id=\"swatch\" shared-element=\"swatch\" width=40 height=40 background-color=#1d3a5c\n",
                &format!("      button id=\"swatch\" shared-element=\"swatch\" width=40 height=40 background-color=#1d3a5c class=Lit disabled={value} press=choose label=\"Swatch\"\n"),
            )
            .replace("event client opened()\n\n", "event client opened()\n\nstyle Lit\n  :disabled\n    background-image=\"linear-gradient(#000000, #ffffff)\"\n\n");
        let files = [("main.pr", source.as_str())];
        let (plan, _, scene) = compile_with_scene_components_in_file(&files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{value}:\n{}", refused.text(&files)));
        let boards = artboards(&scene);
        let r = &boards[scene.addresses.component(component_named(&plan, "Checkout")).expect("its table").artboard as usize];
        let flights: Vec<usize> = (0..r.objects.len()).filter(|at| r.objects[*at].0 == "LiveFlightBase").collect();
        let first = u32::try_from(flights[0]).unwrap();
        keyed_by(r, "Plans>Checkout").into_iter().find(|(object, key, _)| *object == first && *key == 62036).map(|(_, _, values)| values)
    };
    assert_eq!(beneath("false"), Some(vec![1.0, 1.0]), "no gradient drawn: the swatch beneath holds");
    assert_eq!(beneath("true"), Some(vec![1.0, 0.0]), "its gradient drawn: the two crossfade");
}

/// A zero size a style from another file gives is refused at the
/// `class=` that takes it, even where the style's row falls at the same
/// line and columns as the element in the component's file: where the
/// value is written is carried with it, not read from its place.
///
/// Oracle: the refusal's own rule, "at the `class=` that gives it when
/// its style's" (`move.zero_box`), and where `class=Gone` is written.
#[test]
fn a_zero_size_from_a_style_in_another_file_is_refused_at_its_class() {
    let title = "      text \"Checkout\" id=\"title\" shared-element=\"title\"\n";
    let main = format!("use Gone from \"looks\"\n\n{}", MOVED.replace(title, "      text \"Checkout\" id=\"title\" shared-element=\"title\" class=Gone\n"));
    let line = main.lines().position(|one| one.contains("class=Gone")).expect("the title") + 1;
    // The style's `height=0` on the title's own line, in its columns.
    let looks = format!("{}style Gone\n  width=100 height=0\n", "\n".repeat(line - 2));
    let row = looks.lines().nth(line - 1).expect("the row");
    let title_line = main.lines().nth(line - 1).expect("the title");
    let zero = row.find("height=0").expect("the zero") + 1;
    assert!(zero > title_line.find("text").expect("the tag") && zero < title_line.len(), "the style's row falls inside the title's span");
    let files = [("main.pr", main.as_str()), ("looks.pr", looks.as_str())];
    let refused = compile_with_scene(&files, "main", &HEADER).err().expect("refused");
    let found: Vec<(&str, &str, u32, String)> = refused
        .refusals
        .iter()
        .map(|refusal| {
            let text = if refusal.file == "looks" { &looks } else { &main };
            let at = text.lines().nth(refusal.at.start.line as usize - 1).unwrap_or_default();
            let covered = at.chars().skip(refusal.at.start.column as usize - 1).take((refusal.at.end.column - refusal.at.start.column) as usize).collect();
            (refusal.id, refusal.file.as_str(), refusal.at.start.line, covered)
        })
        .collect();
    assert!(
        matches!(&found[..], [("move.zero_box", "main", at, covered)] if *at as usize == line && covered.contains("Gone")),
        "at the title's `class=`: {found:?}"
    );
}

/// A text or an icon that a `move` row flies scales its own box, so one
/// with a zero size, a `font-size` of 0 and a share of 0% among them, is
/// refused (`move.zero_box`): at its 0 when the size
/// is its own, and at the `class=` that gives it when its style's, on
/// either copy of the pair. A zero size on a text that flies nothing
/// (it has no `id`, or its words are a value), or on a box, which lays
/// out, compiles.
///
/// Oracle: the engine refuses a scaled flight whose box is zero at take
/// off ("scale mode needs a nonzero box",
/// `third_party/nux/crates/nux-runtime/src/live_move/in_place.rs`).
#[test]
fn a_text_that_flies_scaled_with_no_size_is_refused() {
    let at = |source: &str| -> Result<Vec<(&'static str, String)>, ()> {
        let files = [("main.pr", source)];
        match compile_with_scene(&files, "main", &HEADER) {
            Ok(_) => Err(()),
            Err(refused) => Ok(refused
                .refusals
                .iter()
                .map(|refusal| {
                    let line = source.lines().nth(refusal.at.start.line as usize - 1).unwrap_or_default();
                    let covered = line.chars().skip(refusal.at.start.column as usize - 1).take((refusal.at.end.column - refusal.at.start.column) as usize).collect();
                    (refusal.id, covered)
                })
                .collect()),
        }
    };
    let title = "      text \"Checkout\" id=\"title\" shared-element=\"title\"\n";
    let own = MOVED.replace(title, "      text \"Checkout\" id=\"title\" shared-element=\"title\" height=0\n");
    assert_eq!(at(&own), Ok(vec![("move.zero_box", "0".to_owned())]), "its own zero, at the 0");
    let no_text_size = MOVED.replace(title, "      text \"Checkout\" id=\"title\" shared-element=\"title\" font-size=0\n");
    assert_eq!(at(&no_text_size), Ok(vec![("move.zero_box", "0".to_owned())]), "a text size of 0, at the 0");
    let para_zero = MOVED.replace(title, "      text id=\"title\" shared-element=\"title\" font-size=0\n        text \"Check\"\n        text \"out\" font-weight=700\n");
    assert_eq!(at(&para_zero), Ok(vec![("move.zero_box", "0".to_owned())]), "a paragraph with font-size=0, at the 0");
    let para_styled_zero = MOVED
        .replace(title, "      text id=\"title\" shared-element=\"title\" class=ZeroSize\n        text \"Check\"\n        text \"out\" font-weight=700\n")
        .replace("event client opened()\n\n", "event client opened()\n\nstyle ZeroSize\n  font-size=0\n\n");
    let found = at(&para_styled_zero).expect("refused");
    assert!(found.len() == 1 && found[0].0 == "move.zero_box" && found[0].1.contains("ZeroSize"), "a paragraph style's font-size=0, at the `class=`: {found:?}");
    let share = MOVED.replace(title, "      text \"Checkout\" id=\"title\" shared-element=\"title\" width=\"0%\"\n");
    assert_eq!(at(&share), Ok(vec![("move.zero_box", "\"0%\"".to_owned())]), "a share of 0, at the value written");
    let styled_share = MOVED.replace(title, "      text \"Checkout\" id=\"title\" shared-element=\"title\" class=Gone\n").replace("event client opened()\n\n", "event client opened()\n\nstyle Gone\n  max-height=\"0%\"\n\n");
    let found = at(&styled_share).expect("refused");
    assert!(found.len() == 1 && found[0].0 == "move.zero_box" && found[0].1.contains("Gone"), "a style's share of 0, at the `class=`: {found:?}");
    let styled = MOVED.replace(title, "      text \"Checkout\" id=\"title\" shared-element=\"title\" class=Gone\n").replace("event client opened()\n\n", "event client opened()\n\nstyle Gone\n  max-width=0\n\n");
    let found = at(&styled).expect("refused");
    assert!(found.len() == 1 && found[0].0 == "move.zero_box" && found[0].1.contains("Gone"), "its style's, at the `class=`: {found:?}");
    let beneath = MOVED.replace("      text \"Choose a plan\" id=\"title\" shared-element=\"title\"\n", "      text \"Choose a plan\" id=\"title\" shared-element=\"title\" width=0\n");
    assert_eq!(at(&beneath), Ok(vec![("move.zero_box", "0".to_owned())]), "the copy beneath too");
    // An icon's box is not its text size. A text's look on an icon is
    // refused as such (`style.text_only`), and that is the refusal the
    // author reads: the zero-box rule does not count a `font-size` on an
    // element that shows no text.
    let icon = MOVED
        .replace(title, "      text \"Checkout\" id=\"title\" shared-element=\"title\"\n      symbol \"close\" id=\"mark\" shared-element=\"mark\" class=Small\n")
        .replace("      text \"Choose a plan\" id=\"title\" shared-element=\"title\"\n", "      text \"Choose a plan\" id=\"title\" shared-element=\"title\"\n      symbol \"close\" id=\"mark\" shared-element=\"mark\"\n")
        .replace("event client opened()\n\n", "event client opened()\n\nstyle Small\n  font-size=0\n\n");
    let x = Drawing {
        set: "lucide",
        name: "x",
        width: 24.0,
        height: 24.0,
        body: "<path fill=\"none\" stroke=\"currentColor\" stroke-linecap=\"round\" stroke-linejoin=\"round\" stroke-width=\"2\" d=\"M18 6L6 18M6 6l12 12\"/>",
    };
    let files = [("main.pr", icon.as_str())];
    let refused = compile_with_scene_in(&files, &[], &[x], "main", &HEADER).err().expect("a text's look on an icon is refused");
    let ids: Vec<_> = refused.refusals.iter().map(|refusal| refusal.id).collect();
    assert_eq!(ids, ["style.text_only"], "the icon's own refusal, and no zero box");
    for (written, with) in [
        (title, "      text \"Checkout\" height=0\n"),
        ("      text price id=\"price\" shared-element=\"price\"\n      text \"Checkout\"", "      text price id=\"price\" shared-element=\"price\" height=0\n      text \"Checkout\""),
        ("      box id=\"swatch\" shared-element=\"swatch\" width=64 height=64", "      box id=\"swatch\" shared-element=\"swatch\" width=64 height=0"),
        ("      box id=\"swatch\" shared-element=\"swatch\" width=64 height=64", "      box id=\"swatch\" shared-element=\"swatch\" width=64 height=\"0%\""),
    ] {
        let source = MOVED.replace(written, with);
        assert_ne!(source, MOVED, "{with}");
        assert_eq!(at(&source), Err(()), "{with}: compiles");
    }
}

/// `translate`, `rotate` and `scale` land on the element's own box, where
/// it is drawn: `translate`'s two lengths on its `x` and `y`, one alone
/// across with 0 down; `rotate` in radians, from degrees, `turn`s or
/// `rad`s; `scale`'s two sizes on its scales, one alone, or a percent, on
/// both. A box that turns or scales has an origin record at its center,
/// and one that only moves has none. A number past a 32-bit float, here
/// 10^40 written out, is the largest one of its sign.
///
/// Oracle: CSS Transforms 2's individual transform properties (`translate`
/// with one value moves along x; `scale` with one value scales both axes;
/// `1turn` is 360deg; the default `transform-origin` is `50% 50%`), and the
/// engine's records (`TransformComponent` holds its turn in radians; a
/// `ComponentOrigin` under a CSS box is its pivot, as a share of its size,
/// and with none it turns about its top left: runtime
/// `layout_component.rs`, `build_own_transform_sized`).
#[test]
fn translate_rotate_and_scale_land_on_the_box_where_it_is_drawn() {
    let page = "\
component Page
  props
    close: action

  view
    column
      box id=\"moved\" translate=\"10 -20\"
      box id=\"across\" translate=10
      box id=\"turned\" rotate=90
      box id=\"half\" rotate=\"0.5turn\"
      box id=\"radians\" rotate=\"1rad\"
      box id=\"sized\" scale=\"2 0.5\"
      box id=\"both\" scale=\"150%\"
      box id=\"huge\" translate=\"10000000000000000000000000000000000000000 -10000000000000000000000000000000000000000\"
      button press=close
        text \"Close\"
";
    let (_, _, scene) = compiled(page);
    let r = Records::of(&scene);
    let near = |value: Option<f32>, expected: f32| value.is_some_and(|value| (value - expected).abs() < 1e-5);
    let origin = |name: &str| {
        let origins = r.children(r.named(name), "ComponentOriginBase");
        origins.first().map(|at| (r.number(*at, "originX"), r.number(*at, "originY"), origins.len()))
    };

    let moved = r.named("moved");
    assert_eq!((r.number(moved, "x"), r.number(moved, "y")), (Some(10.0), Some(-20.0)), "translate=\"10 -20\"");
    assert_eq!(origin("moved"), None, "a box that only moves turns about nothing");
    let across = r.named("across");
    assert_eq!((r.number(across, "x"), r.number(across, "y").unwrap_or(0.0)), (Some(10.0), 0.0), "one length moves across");
    assert!(near(r.number(r.named("turned"), "rotation"), std::f32::consts::FRAC_PI_2), "90 degrees");
    assert!(near(r.number(r.named("half"), "rotation"), std::f32::consts::PI), "half a turn");
    assert!(near(r.number(r.named("radians"), "rotation"), 1.0), "a radian");
    for name in ["turned", "half", "radians", "sized", "both"] {
        assert_eq!(origin(name), Some((Some(0.5), Some(0.5), 1)), "{name} turns and scales about its center");
    }
    let sized = r.named("sized");
    assert_eq!((r.number(sized, "scaleX"), r.number(sized, "scaleY")), (Some(2.0), Some(0.5)), "scale=\"2 0.5\"");
    let both = r.named("both");
    assert_eq!((r.number(both, "scaleX"), r.number(both, "scaleY")), (Some(1.5), Some(1.5)), "scale=\"150%\"");
    let huge = r.named("huge");
    assert_eq!((r.number(huge, "x"), r.number(huge, "y")), (Some(f32::MAX), Some(f32::MIN)), "held to a 32-bit float");
}

/// A `rotate` worked out as the view runs is a number of degrees, as a
/// bare written one is: `rotate=(turn)` is one binding of the box's
/// `rotation`, which reads the state and turns it into radians, the state
/// times π/180.
///
/// Oracle: CSS Values 4, `1deg` is π/180 radians; the engine's
/// `rotation` is in radians.
#[test]
fn a_worked_turn_is_its_degrees_in_radians() {
    let page = "\
component Page
  props
    close: action

  state turn = 45

  view
    column
      box id=\"turned\" rotate=(turn)
      button press=close
        text \"Close\"
";
    let (plan, names, scene) = compiled(page);
    let t = plan.tables();
    let page_id = t.stack_routes[0].component;
    let object = names.object(page_id, "turned").expect("the box");
    let rows: Vec<_> = t.bindings.iter().filter(|binding| binding.component == page_id && binding.object == object).collect();
    assert_eq!(rows.iter().map(|binding| t.string(binding.key)).collect::<Vec<_>>(), [Some("rotate")], "one binding of its turn");
    let value = rows[0].value;
    let code = &t.code[value.start as usize..(value.start + value.len) as usize];
    assert_eq!(
        code,
        [primer_plan::Instr::Own(0), primer_plan::Instr::Number(std::f64::consts::PI / 180.0), primer_plan::Instr::Multiply, primer_plan::Instr::Return],
        "the state times π/180"
    );
    assert_eq!(written_by_machine(&plan, &names, &scene, "turned"), [("rotate".to_owned(), vec![ValueKind::Number])], "its turn is a number the machine writes");
}

/// A number written out past what a 32-bit float holds compiles and is
/// held at the largest of its sign, for every property, as a `translate`
/// is: a width, a margin below 0, a text's size, a share, a length in
/// `rem`, a `calc()` worked out when the file compiles, a length written
/// with `px`, and an opacity as a percent, which is held from 0 to 1 and
/// so is 1. A length in `rem` reads the text size, so the machine writes
/// it.
///
/// Oracle: the language's rule that a number past a kept limit is held,
/// never refused (12-04 ruling, UNIV-7902); IEEE 754's largest finite
/// `f32`; CSS's `opacity`, clamped to 0 to 1; and the test above, where a
/// `translate` of 10^40 is held.
#[test]
fn a_number_written_past_an_f32_is_held_at_the_largest_of_its_sign() {
    // 10^n written out, as the language writes a number: digits alone.
    let power = |n: usize| format!("1{}", "0".repeat(n));
    let (e38, e39, e40) = (power(38), power(39), power(40));
    let page = format!(
        "\
component Page
  props
    close: action

  view
    row
      box id=\"wide\" width={e40}
      box id=\"pulled\" margin-top=-{e40}
      text \"Hi\" id=\"big\" font-size={e40}
      box id=\"grown\" flex-grow={e40}
      box id=\"rems\" height=\"{e39}rem\"
      box id=\"worked\" width=\"calc({e38} * 10)\"
      box id=\"back\" width=\"calc({e38} * 10 / {e38})\"
      box id=\"faded\" opacity=\"{e40}%\"
      box id=\"whole\" opacity=1
      box id=\"pixels\" width=\"{e40}px\"
      button press=close
        text \"Close\"
"
    );
    let (plan, names, scene) = compiled(&page);
    let r = Records::of(&scene);
    let css = |id: &str| r.child(r.named(id), "LayoutCssStyleBase");
    assert_eq!((r.unsigned(css("wide"), "widthKind"), r.number(css("wide"), "width")), (Some(1), Some(f32::MAX)), "width=1e40");
    assert_eq!(r.number(css("pulled"), "marginTop"), Some(-f32::MAX), "margin-top=-1e40");
    let paint = r.child(r.child(r.named("big"), "TextBase"), "TextStylePaintBase");
    assert_eq!(r.number(paint, "fontSize"), Some(f32::MAX), "font-size=1e40");
    assert_eq!(r.number(css("grown"), "flexGrow"), Some(f32::MAX), "flex-grow=1e40");
    let keys = written_by_machine(&plan, &names, &scene, "rems").into_iter().map(|(key, _)| key).collect::<Vec<_>>();
    assert_eq!(keys, ["height"], "height=\"1e39rem\" reads the text size");
    assert_eq!(r.number(css("worked"), "width"), Some(f32::MAX), "width=\"calc(1e38 * 10)\"");
    assert_eq!(r.number(css("back"), "width"), Some(10.0), "a step past an f32 inside `calc()` is held only once whole");
    let opacity = |id: &str| r.number(r.named(id), "opacity");
    assert_eq!(opacity("faded"), opacity("whole"), "opacity=\"1e40%\" is opacity=1");
    assert_eq!(opacity("faded").unwrap_or(1.0), 1.0, "opacity=\"1e40%\"");
    assert_eq!(r.number(css("pixels"), "width"), Some(f32::MAX), "width=\"1e40px\"");
}

/// A step of a `calc()` the machine works out, one that reads the text
/// size or an inset, that overflows even an `f64` is held at the largest
/// `f64` of its sign, so the plan holds a number and the machine's write
/// holds the length, never a fault: `10^308 * 10` beside `1rem`, as a
/// scale of `1rem`, and taken from itself, where each held step leaves
/// no infinity less infinity.
///
/// Oracle: the language's rule that a number past a kept limit is held,
/// never refused (UNIV-7902); IEEE 754, where `10^308 * 10` is infinity;
/// the plan's rule that every number it holds is finite
/// (`Problem::NotFinite`); CSS Values 4, where a calculation that is no
/// number is taken as 0.
#[test]
fn a_step_of_a_worked_calc_past_an_f64_is_held() {
    let e308 = format!("1{}", "0".repeat(308));
    let page = |width: &str| format!("component Page\n  props\n    close: action\n\n  view\n    column\n      box id=\"box\" width=\"{width}\"\n      button press=close\n        text \"Close\"\n");
    for width in [format!("calc(1rem + {e308} * 10)"), format!("calc(1rem * ({e308} * 10))"), format!("calc(1rem + ({e308} * 10 - {e308} * 10))")] {
        let page = page(&width);
        let files = [("main.pr", MAIN), ("page.pr", page.as_str())];
        let (plan, names, scene) = compile_with_scene_components_in_file(&files, &[], &[], "main", &HEADER)
            .unwrap_or_else(|refused| panic!("{width}: {}", refused.text(&files)));
        let keys = written_by_machine(&plan, &names, &scene, "box").into_iter().map(|(key, _)| key).collect::<Vec<_>>();
        assert_eq!(keys, ["width"], "{width}: the machine works it out");
    }
}

/// A `translate`, `rotate` or `scale` is written whole: a percent of a
/// `translate`, a `translate` or `scale` worked out as the view runs on a
/// tag, a unit no angle has, three lengths and the markup's `translate-y`
/// are each refused with what to write; a choice of values written out, a
/// `rotate` worked out as the view runs, and a style chosen as the view
/// runs, still give one.
///
/// Oracle: the language's rules for the three (the Skill's look page),
/// and CSS's grammar for each: `translate` takes at most two lengths here,
/// `rotate` one angle.
#[test]
fn a_move_is_written_whole() {
    let refused = |view: &str| {
        let page = format!("component Page\n  props\n    close: action\n  state open = true\n  state turn = 45\n\n  view\n    column\n      {view}\n      button press=close\n        text \"Close\"\n");
        let files = [("main.pr", MAIN), ("page.pr", page.as_str())];
        compile_with_scene(&files, "main", &HEADER).err().map(|refused| refused.refusals.iter().map(|refusal| refusal.id).collect::<Vec<_>>())
    };
    assert_eq!(refused("box rotate=(open ? 45 : 0) translate=(open ? \"0 8\" : 0)"), None, "a choice of values written out");
    assert_eq!(refused("box rotate=turn"), None, "a turn worked out as the view runs, in degrees");
    for (view, id) in [
        ("box translate=\"0 50%\"", "style.value"),
        ("box translate=turn", "style.value"),
        ("box scale=turn", "style.value"),
        ("box rotate=\"30degs\"", "style.value"),
        ("box rotate=\"30 40\"", "style.value"),
        ("box translate=\"1 2 3\"", "style.value"),
        ("box translate=\"10px 0\"", "style.value"),
        ("box translate-y=24", "view.unknown_attribute"),
    ] {
        assert_eq!(refused(view), Some(vec![id]), "{view}");
    }
    let chosen = "style Up\n  translate=\"0 -8\"\n\nstyle Rest\n  scale=1\n\ncomponent Page\n  props\n    close: action\n  state open = true\n\n  view\n    column\n      box id=\"card\" class=(open ? Up : Rest)\n      button press=close\n        text \"Close\"\n";
    let (_, _, scene) = compiled(chosen);
    let r = Records::of(&scene);
    assert_eq!(r.children(r.named("card"), "ComponentOriginBase").len(), 1, "a style that may scale it gives it its center");
}

/// Two ends pair only where they rest in the same `translate`, `rotate`
/// and `scale`, and no animation of either keys one: Plans' swatch turned
/// and Checkout's not do not fly, turned alike they do, and Checkout's
/// swatch turning in an animation flies over no component.
///
/// Oracle: the transitions spec, line 163 (an element matches only when
/// its own slide, turn, scale and origin rest the same on both Screens,
/// and no timeline keys them unless both play it alike).
#[test]
fn a_pair_flies_only_when_both_ends_rest_in_one_pose() {
    let plans_swatch = "box id=\"swatch\" shared-element=\"swatch\" width=40 height=40 background-color=#1d3a5c";
    let checkout_swatch = "box id=\"swatch\" shared-element=\"swatch\" width=64 height=64 background-color=#1d3a5c";
    let keys = |source: &str| {
        let files = [("main.pr", source)];
        let (plan, names, scene) = compile_with_scene_components_in_file(&files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let boards = artboards(&scene);
        let key = |name: &str| {
            let component = component_named(&plan, name);
            let board = &boards[scene.addresses.component(component).expect("its table").artboard as usize];
            flight_key(board, &names, &scene, component, "swatch")
        };
        (key("Plans"), key("Checkout"))
    };
    assert_eq!(keys(MOVED), (Some(1), Some(1)), "square swatches fly");
    let turned = MOVED.replace(plans_swatch, &format!("{plans_swatch} rotate=4"));
    assert_eq!(keys(&turned), (None, Some(1)), "Plans' swatch is turned and Checkout's is not; Checkout's still flies over itself");
    let both = turned.replace(checkout_swatch, &format!("{checkout_swatch} rotate=\"4deg\""));
    assert_eq!(keys(&both), (Some(1), Some(1)), "turned alike");
    // 0.3 is no 32-bit float: a quoted angle is narrowed as a bare one is,
    // once, in radians, so the two rest alike.
    let fine = MOVED
        .replace(plans_swatch, &format!("{plans_swatch} rotate=0.3"))
        .replace(checkout_swatch, &format!("{checkout_swatch} rotate=\"0.3deg\""));
    assert_eq!(keys(&fine), (Some(1), Some(1)), "turned alike, bare and quoted");
    let spinning = MOVED
        .replace(checkout_swatch, &format!("{checkout_swatch} animation=\"spin 1s infinite\""))
        .replace("event client opened()\n\n", "event client opened()\n\nkeyframes spin\n  100% rotate=90\n\n");
    assert_eq!(keys(&spinning), (None, None), "a turn keyed on one end");
}

/// The stops under the gradient `at`, each its place and its color.
fn stops_of(r: &Records, at: usize) -> Vec<(f32, u32)> {
    r.children(at, "GradientStopBase").iter().map(|stop| (r.number(*stop, "position").expect("a place"), r.color(*stop).expect("a color"))).collect()
}

/// A gradient behind a box lands in records of its own, over the box's
/// background color and under its border: its linear or radial gradient,
/// a stop record for each stop at its place from 0 to 1, and the
/// `BoxGradient` that places it, as CSS means each form.
///
/// Oracle: CSS's gradients (CSS Images 3): an unplaced stop placed as CSS
/// places it, a stop before 0% or past 100% cut at the color CSS paints
/// there, colors mixed with their alpha multiplied in, so a fade to a clear
/// color keeps the hue beside it; and the engine's records for a box's
/// gradient (`third_party/nux/docs/CSS_LAYOUT.md`, 4.2): its
/// angle in CSS's degrees, `toCorner` 1 to 4 from the top right
/// clockwise, `shape` 1 a circle, `size` 4 its own lengths, and a length
/// in points with a percent of 0.
#[test]
fn a_gradient_lands_over_the_background_in_its_own_records() {
    let page = "\
theme
  dawn = \"light-dark(#2f7d63, #9fcdb9)\"

style Washed
  background-image=\"linear-gradient(to top left, #000000, #ffffff)\"

component Page
  props
    close: action

  view
    column id=\"page\" background-color=#0d1214 border-radius=18 border-width=1 border-color=#232c30 background-image=\"linear-gradient(to right, #ff8a00, #e52e71 40%, #00000000)\"
      box id=\"corner\" class=Washed
      box id=\"ring\" background-image=\"radial-gradient(circle 40px at 25% 10px, #ffffff 20%, #000000)\"
      box id=\"oval\" background-image=\"radial-gradient(ellipse closest-side at right, #000000, #ffffff 50%)\"
      box id=\"cut\" background-image=\"radial-gradient(#ffffff -50%, #000000 150%)\"
      box id=\"clear\" background-image=\"linear-gradient(0.25turn, #ff0000, #00000000, #0000ff)\"
      box id=\"theme\" background-image=\"linear-gradient(dawn, #000000)\"
";
    let (plan, names, scene) = compiled(page);
    let r = Records::of(&scene);

    let page = r.named("page");
    let fills = r.children(page, "FillBase");
    assert_eq!(fills.len(), 2, "the color's fill and the gradient's");
    assert_eq!(r.color(r.child(fills[0], "SolidColorBase")), Some(0xff0d_1214), "the color first, drawn beneath");
    let linear = r.child(fills[1], "LinearGradientBase");
    assert!(r.child(page, "StrokeBase") > fills[1], "the border is drawn over the gradient");
    let placed = r.child(linear, "BoxGradientBase");
    assert_eq!(r.number(placed, "angle"), Some(90.0), "to right");
    assert_eq!(stops_of(&r, linear), [(0.0, 0xffff_8a00), (0.4, 0xffe5_2e71), (1.0, 0x00e5_2e71)], "the clear stop with the hue before it");

    let corner = r.child(r.child(r.child(r.named("corner"), "FillBase"), "LinearGradientBase"), "BoxGradientBase");
    assert_eq!(r.unsigned(corner, "toCorner"), Some(4), "to top left, from a style");

    let ring = r.child(r.child(r.named("ring"), "FillBase"), "RadialGradientBase");
    let placed = r.child(ring, "BoxGradientBase");
    assert_eq!((r.unsigned(placed, "shape"), r.unsigned(placed, "size")), (Some(1), Some(4)), "a circle of its own radius");
    assert_eq!((r.number(placed, "radiusX"), r.number(placed, "radiusXPercent")), (Some(40.0), Some(0.0)), "40 points");
    assert_eq!(r.number(placed, "centerXPercent"), Some(25.0), "25% across");
    assert_eq!((r.number(placed, "centerY"), r.number(placed, "centerYPercent")), (Some(10.0), Some(0.0)), "10 points down");
    assert_eq!(stops_of(&r, ring), [(0.2, 0xffff_ffff), (1.0, 0xff00_0000)]);

    let oval = r.child(r.child(r.child(r.named("oval"), "FillBase"), "RadialGradientBase"), "BoxGradientBase");
    assert_eq!((r.unsigned(oval, "shape"), r.unsigned(oval, "size")), (Some(0), Some(3)), "an ellipse to its closest sides");
    assert_eq!((r.number(oval, "centerXPercent"), r.number(oval, "centerYPercent")), (Some(100.0), Some(50.0)), "at right");

    // White at -50% and black at 150%: a quarter of the way at 0 and
    // three quarters at 1.
    let cut = r.child(r.child(r.named("cut"), "FillBase"), "RadialGradientBase");
    assert_eq!(stops_of(&r, cut), [(0.0, 0xffbf_bfbf), (1.0, 0xff40_4040)]);
    let cut = r.child(cut, "BoxGradientBase");
    assert_eq!((r.unsigned(cut, "shape"), r.unsigned(cut, "size")), (Some(0), Some(0)), "an ellipse to its farthest corner, by default");

    // A clear stop between red and blue: red fading out before it, blue
    // fading in after it, two stops at one place.
    let clear = r.child(r.child(r.named("clear"), "FillBase"), "LinearGradientBase");
    assert_eq!(stops_of(&r, clear), [(0.0, 0xffff_0000), (0.5, 0x00ff_0000), (0.5, 0x0000_00ff), (1.0, 0xff00_00ff)]);
    assert_eq!(r.number(r.child(clear, "BoxGradientBase"), "angle"), Some(90.0), "a quarter turn");

    // The theme's colors differ in light and dark: the records hold the
    // light ones and the machine writes each stop's color.
    let theme = r.child(r.child(r.named("theme"), "FillBase"), "LinearGradientBase");
    assert_eq!(stops_of(&r, theme), [(0.0, 0xff2f_7d63), (1.0, 0xff00_0000)]);
    assert_eq!(r.number(r.child(theme, "BoxGradientBase"), "angle"), Some(180.0), "down, with no angle written");
    let written = written_by_machine(&plan, &names, &scene, "theme");
    let stops = [0, 1].map(|stop| ValueKind::GradientStop { stop, after: true }).to_vec();
    assert_eq!(written, [("background-image".to_owned(), stops)]);
    let page = written_by_machine(&plan, &names, &scene, "page");
    assert!(!page.iter().any(|(key, _)| key == "background-image"), "a gradient written out is the records': {page:?}");
}

/// A gradient only a style's `:disabled` or `:checked` part gives is drawn
/// where `disabled=` or `checked=` is written `true`, in the part's own
/// shape and colors, and not at all where it is written `false`; and
/// `class=` may choose between styles whose bases differ when only the
/// part they share is drawn.
///
/// Oracle: CSS, where `:disabled` and `:checked` rules apply while the
/// element is disabled or checked and the base rules otherwise, and
/// `background-image`'s initial value is `none`, no image.
#[test]
fn a_gradient_a_style_part_gives_is_drawn_where_its_state_is_written_true() {
    let page = "\
theme
  dawn = \"light-dark(#2f7d63, #9fcdb9)\"

style Lit
  :disabled
    background-image=\"linear-gradient(90deg, #000000, #ffffff)\"
style Themed
  :disabled
    background-image=\"linear-gradient(90deg, dawn, #000000)\"
style Dimmed
  background-image=\"radial-gradient(#ff0000, #00ff00)\"
  :disabled
    background-image=\"linear-gradient(90deg, dawn, #000000)\"
style Other from Dimmed
  background-image=\"radial-gradient(#0000ff, #00ff00)\"
style Picked
  :checked
    background-image=\"linear-gradient(#000000, #ffffff)\"

component Page
  props
    close: action

  state on = true

  view
    column
      button class=Lit disabled=false press=close id=\"lit\"
        text \"Lit\"
      button class=Themed disabled=true press=close id=\"themed\"
        text \"Themed\"
      button class=Dimmed disabled=true press=close id=\"dimmed\"
        text \"Dimmed\"
      button class=(on ? Dimmed : Other) disabled=true press=close id=\"either\"
        text \"Either\"
      row role=\"radiogroup\" label=\"Plan\"
        button role=\"radio\" class=Picked checked=false press=close id=\"plain\"
          text \"Plain\"
        button role=\"radio\" class=Picked checked=true press=close id=\"picked\"
          text \"Picked\"
";
    let (plan, names, scene) = compiled(page);
    let r = Records::of(&scene);
    let gradients = |id: &str| {
        let fills = r.children(r.named(id), "FillBase");
        let of = |ty: &str| fills.iter().flat_map(|fill| r.children(*fill, ty)).collect::<Vec<_>>();
        (of("LinearGradientBase"), of("RadialGradientBase"))
    };
    assert_eq!(gradients("lit"), (vec![], vec![]), "not disabled: no gradient");
    assert_eq!(gradients("plain"), (vec![], vec![]), "not checked: no gradient");
    assert_eq!(gradients("picked").0.len(), 1, "checked: the part's gradient");

    let (linear, radial) = gradients("themed");
    assert_eq!((linear.len(), radial.len()), (1, 0), "disabled: the part's gradient");
    assert_eq!(stops_of(&r, linear[0]), [(0.0, 0xff2f_7d63), (1.0, 0xff00_0000)], "in light");
    let stops = [0, 1].map(|stop| ValueKind::GradientStop { stop, after: true }).to_vec();
    assert_eq!(written_by_machine(&plan, &names, &scene, "themed"), [("background-image".to_owned(), stops.clone())], "and dark by the machine");

    for id in ["dimmed", "either"] {
        let (linear, radial) = gradients(id);
        assert_eq!((linear.len(), radial.len()), (1, 0), "{id}: the part's line, never the base's circle");
        assert_eq!(r.number(r.child(linear[0], "BoxGradientBase"), "angle"), Some(90.0), "{id}");
        assert_eq!(stops_of(&r, linear[0]), [(0.0, 0xff2f_7d63), (1.0, 0xff00_0000)], "{id}");
        let written = written_by_machine(&plan, &names, &scene, id);
        assert!(written.contains(&("background-image".to_owned(), stops.clone())), "{id}: {written:?}");
    }
}

/// A gradient from an opaque color to one nearly clear takes hundreds of
/// stops to follow CSS's mix, and a small view holding a few of them
/// compiles within its work: the gradient's text is read once, not once
/// for each stop it draws.
///
/// Oracle: CSS's premultiplied mix, which the added stops follow (the
/// reader's `stops_added_between_two_alphas_follow_css_s_mix`), and the
/// emitter's work, which grows with what it writes
/// (`emit/mod.rs`, `WORK_FLOOR`).
#[test]
fn a_gradient_with_many_added_stops_compiles_in_its_work() {
    let page = "\
component Page
  props
    close: action

  view
    column
      box id=\"faint\" width=100 height=40 background-image=\"linear-gradient(to right, #000000, #ffffff01)\"
      box id=\"fainter\" width=100 height=40 background-image=\"linear-gradient(to right, #ffffff, #00000005)\"
      box id=\"blue\" width=100 height=40 background-image=\"linear-gradient(to right, #ff0000, #0000ff19)\"
      box id=\"blue_again\" width=100 height=40 background-image=\"linear-gradient(to right, #ff0000, #0000ff19)\"
";
    let (_, _, scene) = compiled(page);
    let r = Records::of(&scene);
    let faint = r.child(r.child(r.named("faint"), "FillBase"), "LinearGradientBase");
    let stops = stops_of(&r, faint);
    assert!(stops.len() > 300, "{} stops", stops.len());
    assert_eq!((stops[0], stops[stops.len() - 1]), ((0.0, 0xff00_0000), (1.0, 0x01ff_ffff)), "from one end to the other");
}

/// `class=` choosing as the view runs between styles whose `:disabled`
/// parts give different gradients is refused where `disabled=` is written
/// `true` as where it is worked out, since that part is what is drawn.
///
/// Oracle: the language's rule for a gradient (the Skill's look page): a
/// gradient is drawn as it is written, never chosen as the view runs.
#[test]
fn a_class_choice_between_two_disabled_gradients_is_refused() {
    let refused = |disabled: &str| {
        let page = format!(
            "style A\n  :disabled\n    background-image=\"linear-gradient(#000000, #ffffff)\"\nstyle B\n  :disabled\n    background-image=\"linear-gradient(#ff0000, #0000ff)\"\n\ncomponent Page\n  props\n    close: action\n  state on = true\n\n  view\n    column\n      button class=(on ? A : B) disabled={disabled} press=close\n        text \"Go\"\n"
        );
        let files = [("main.pr", MAIN), ("page.pr", page.as_str())];
        compile_with_scene(&files, "main", &HEADER).err().map(|refused| refused.refusals.iter().map(|refusal| refusal.id).collect::<Vec<_>>())
    };
    assert_eq!(refused("true"), Some(vec!["style.gradient"]), "the part drawn is chosen");
    assert_eq!(refused("on"), Some(vec!["style.gradient"]), "as when it is worked out");
    assert_eq!(refused("false"), None, "no part drawn, and no base to choose");
}

/// `nux/text`'s tags: each `unit=` is the engine's unit, a letter
/// counting the spaces and `letter-no-spaces` skipping them; a unit none of
/// them is refused with all four; and a `text-motion` is refused, never a
/// fault of the compiler's, where it names a `text` with no words or stands
/// on a side of an `if`.
///
/// Oracle: the engine's `TextRangeUnits` (`third_party/nux`'s
/// `text_modifier_range.rs`: 0 characters, 1 characters excluding spaces,
/// 2 words, 3 lines), and the units decided 2026-12-05.
#[test]
fn text_motion_counts_by_the_engines_units_and_stands_outside_an_if() {
    let page = |view: &str| format!("use text-motion, text-range from \"nux/text\"\n\ncomponent Page\n  props\n    close: action\n  state shown = true\n\n  view\n    column\n{view}      button press=close\n        text \"Close\"\n");
    for (unit, value) in [("word", 2), ("letter", 0), ("letter-no-spaces", 1), ("line", 3)] {
        let (_, _, scene) = compiled(&page(&format!("      text \"Welcome back\" id=\"hello\"\n      text-motion target=\"hello\" y=12\n        text-range unit=\"{unit}\"\n")));
        let r = Records { objects: Records::all(&scene) };
        let range = (0..r.objects.len()).find(|at| r.objects[*at].0 == "TextModifierRangeBase").expect("a range");
        assert_eq!(r.unsigned(range, "unitsValue").unwrap_or(0), value, "{unit}");
    }
    let refused = |view: &str| {
        let source = page(view);
        let files = [("main.pr", MAIN), ("page.pr", source.as_str())];
        compile_with_scene(&files, "main", &HEADER).err().map(|refused| refused.refusals.iter().map(|refusal| (refusal.id, refusal.message.clone())).collect::<Vec<_>>())
    };
    let ids = |view: &str| refused(view).map(|refusals| refusals.into_iter().map(|(id, _)| id).collect::<Vec<_>>());
    let unknown = refused("      text \"Welcome back\" id=\"hello\"\n      text-motion target=\"hello\" y=12\n        text-range unit=\"glyph\"\n").expect("refused");
    assert_eq!(unknown.len(), 1, "{unknown:?}");
    assert_eq!(unknown[0].0, "text-range.unit");
    for unit in ["\"word\"", "\"letter\"", "\"letter-no-spaces\"", "\"line\""] {
        assert!(unknown[0].1.contains(unit), "{unit} in {}", unknown[0].1);
    }
    assert_eq!(ids("      text id=\"hello\"\n      text-motion target=\"hello\" y=12\n        text-range unit=\"word\"\n"), Some(vec!["text-motion.target"]), "a text with no words");
    assert_eq!(
        ids("      text \"Welcome back\" id=\"hello\"\n      if shown\n        text-motion target=\"hello\" y=12\n          text-range unit=\"word\"\n      else\n        text \"Fallback\"\n"),
        Some(vec!["tag.inside"]),
        "a tag on a side of an `if`"
    );
    assert_eq!(
        ids("      text \"Welcome back\" id=\"hello\"\n      if shown\n        column\n          text-motion target=\"hello\" y=12\n            text-range unit=\"word\"\n"),
        Some(vec!["tag.inside"]),
        "a tag beneath an element on a side of an `if`"
    );
    assert_eq!(
        ids("      if shown\n        text \"Welcome back\" id=\"hello\"\n      else\n        text \"Fallback\"\n      text-motion target=\"hello\" y=12\n        text-range unit=\"word\"\n"),
        None,
        "a tag beside an `if` names a text on its side"
    );
}

/// Where `nux/text`'s tags meet the rest of the checker: a tag read as a
/// value is refused for what it is, never a fault of the compiler's, and
/// a name spelled near one is not changed to it; a `use` line is offered
/// only where what it brings in may stand (a tag beneath a `for` or a
/// component beneath a `text-motion` gets none); and a name spelled near
/// another is said only as every lookup judges one, never for a word too
/// short to judge or two equally near.
///
/// Oracle: the language's rules, that a view's line beneath a `for` is a
/// component's use and a `text-motion` holds only `text-range`s, and
/// `near.rs`'s lookup (`pick`), whose words of under three letters find
/// nothing.
#[test]
fn text_motion_is_offered_and_read_only_where_it_may_be() {
    let page = |uses: &str, view: &str| format!("{uses}\ncomponent Page\n  props\n    close: action\n  state shown = true\n\n  view\n    column\n      text \"Welcome back\" id=\"hello\"\n{view}      button press=close\n        text \"Close\"\n");
    let brought = "use text-motion, text-range from \"nux/text\"\n";
    let refused = |page: String, more: &[(&str, &str)]| {
        let mut files = vec![("main.pr", MAIN), ("page.pr", page.as_str())];
        files.extend_from_slice(more);
        compile_with_scene(&files, "main", &HEADER).err().map(|refused| refused.refusals).unwrap_or_default()
    };
    // Read as a value.
    for view in ["      text text-motion\n", "      text text_motion\n"] {
        let refusals = refused(page(brought, view), &[]);
        assert!(!refusals.is_empty(), "{view}: refused");
        assert!(refusals.iter().all(|refusal| refusal.id != "compiler.fault"), "{view}: {refusals:?}");
        assert!(refusals.iter().all(|refusal| refusal.write.as_ref().is_none_or(|edit| edit.text != "text-motion")), "{view}: no edit to the tag: {refusals:?}");
    }
    assert_eq!(refused(page(brought, "      text text-motion\n"), &[]).iter().map(|refusal| refusal.id).collect::<Vec<_>>(), vec!["name.wrong_role"]);
    // A `use` line only where what it brings in may stand. With inline `for`
    // bodies supported, `text-motion` beneath `for` asks for `use.missing` when
    // not brought in, while a component beneath `text-motion` is refused as
    // `tag.inside`.
    let in_for = refused(page("", "      for n in [1, 2] key=n\n        text-motion target=\"hello\" y=12\n"), &[]);
    assert_eq!(in_for.iter().map(|refusal| refusal.id).collect::<Vec<_>>(), vec!["use.missing"], "beneath a `for`: {in_for:?}");
    let badge = ("badge.pr", "component Badge\n  view\n    text \"New\"\n");
    let beneath = refused(page(brought, "      text-motion target=\"hello\" y=12\n        Badge\n"), &[badge]);
    assert_eq!(beneath.iter().map(|refusal| refusal.id).collect::<Vec<_>>(), vec!["tag.inside"], "a component beneath a `text-motion`");
    let lacked = refused(page("use text-motion from \"nux/text\"\n", "      text-motion target=\"hello\" y=12\n        text-range unit=\"word\"\n"), &[]);
    assert_eq!(lacked.iter().map(|refusal| refusal.id).collect::<Vec<_>>(), vec!["use.missing"], "a `text-range` it holds, not brought in");
    // Names spelled near: only as a lookup judges one.
    let ids = "      text \"A\" id=\"a\"\n      text \"C\" id=\"c\"\n";
    for target in ["", "b"] {
        let refusals = refused(page(brought, &format!("{ids}      text-motion target=\"{target}\" y=12\n")), &[]);
        assert!(refusals.iter().all(|refusal| !refusal.message.contains("spelled near")), "target=\"{target}\": {refusals:?}");
    }
    let refusals = refused(page(brought, "      text-motion target=\"hello\" z=12\n"), &[]);
    assert_eq!(refusals.iter().map(|refusal| refusal.id).collect::<Vec<_>>(), vec!["tag.attribute"]);
    assert!(!refusals[0].message.contains("spelled near"), "{}", refusals[0].message);
    let refusals = refused(page(brought, "      text-motion target=\"helo\" y=12\n"), &[]);
    assert!(refusals.iter().any(|refusal| refusal.message.contains("`hello` is spelled near it")), "{refusals:?}");
}

/// Per-side border widths, colors and styles land in `LayoutCssStyle` and
/// `BoxBorder`: one side emits one `Stroke`/`BoxBorder` with its side bit,
/// four-side shorthands expand in CSS top-right-bottom-left order, later
/// declarations win, `border-style="none"` zeros that side's width and
/// drops its paint, and sides without their own color follow `color`.
///
/// Oracle: CSS Backgrounds 3 (`border-width`, `border-color`,
/// `border-style` and their per-side longhands) and `BoxBorder` (sides bit
/// mask 1 top, 2 right, 4 bottom, 8 left; style 0 solid, 1 dashed, 2
/// dotted).
#[test]
fn per_side_border_widths_colors_and_styles_land_in_their_records() {
    let page = "\
theme
  accent = #2f7d63

component Page
  props
    close: action

  state on = true
  state ink = \"#112233\"

  view
    column color=ink
      box id=\"left_only\" border-left-width=4 border-left-color=\"accent\"
      box id=\"four_sides\" border-width=\"1 2 3 4\" border-color=\"#ff0000 #00ff00 #0000ff #ffff00\" border-style=\"solid dashed dotted solid\"
      box id=\"cascade_side\" border-width=2 border-bottom-width=5 border-color=#111111
      box id=\"cascade_all\" border-bottom-width=5 border-width=2 border-color=#111111
      box id=\"uniform_dashed\" border-width=2 border-color=#223344 border-style=\"dashed\"
      box id=\"all_none\" border-width=3 border-color=#ff0000 border-style=\"none\"
      box id=\"bottom_none\" border-width=2 border-color=#334455 border-bottom-style=\"none\"
      box id=\"partial_color\" border-width=2 border-top-color=#ff0000
      box id=\"toggle_none\" border-width=3 border-color=#ff0000 border-style=(on ? \"dashed\" : \"none\")
";
    let (plan, names, scene) = compiled(page);
    let r = Records::of(&scene);
    let widths = |id: &str| sides_of(&r, r.child(r.named(id), "LayoutCssStyleBase"), "border");
    let strokes = |id: &str| {
        r.children(r.named(id), "StrokeBase")
            .into_iter()
            .map(|stroke| {
                let color = r.color(r.child(stroke, "SolidColorBase"));
                let bb = r.child(stroke, "BoxBorderBase");
                (r.unsigned(bb, "sides"), r.unsigned(bb, "style"), color)
            })
            .collect::<Vec<_>>()
    };

    // Single side: only borderLeft and one BoxBorder with sides=8 (left).
    assert_eq!(widths("left_only"), [None, None, None, Some(4.0)]);
    assert_eq!(strokes("left_only"), [(Some(8), None, Some(0xff2f_7d63))]);

    // Four sides from CSS 1..4 shorthands: top=1, right=2, bottom=4, left=8.
    assert_eq!(widths("four_sides"), [Some(1.0), Some(2.0), Some(3.0), Some(4.0)]);
    assert_eq!(
        strokes("four_sides"),
        [
            (Some(1), Some(0), Some(0xffff_0000)),
            (Some(2), Some(1), Some(0xff00_ff00)),
            (Some(4), Some(2), Some(0xff00_00ff)),
            (Some(8), Some(0), Some(0xffff_ff00)),
        ]
    );

    // Cascade order: later wins, and uniform sides stay one Stroke.
    assert_eq!(widths("cascade_side"), [Some(2.0), Some(2.0), Some(5.0), Some(2.0)]);
    assert_eq!(strokes("cascade_side"), [(None, None, Some(0xff11_1111))]);
    assert_eq!(widths("cascade_all"), [Some(2.0); 4]);
    assert_eq!(strokes("cascade_all"), [(None, None, Some(0xff11_1111))]);

    // Uniform dashed border: one Stroke with default sides and style=1.
    assert_eq!(widths("uniform_dashed"), [Some(2.0); 4]);
    assert_eq!(strokes("uniform_dashed"), [(None, Some(1), Some(0xff22_3344))]);

    // `border-style="none"`: zero widths and no Stroke emitted.
    assert_eq!(widths("all_none"), [Some(0.0); 4]);
    assert!(strokes("all_none").is_empty(), "none draws no stroke");

    // `border-bottom-style="none"`: bottom width 0, other three sides drawn.
    assert_eq!(widths("bottom_none"), [Some(2.0), Some(2.0), Some(0.0), Some(2.0)]);
    assert_eq!(
        strokes("bottom_none"),
        [
            (Some(1), None, Some(0xff33_4455)),
            (Some(2), None, Some(0xff33_4455)),
            (Some(8), None, Some(0xff33_4455)),
        ]
    );

    // Partial per-side color: top keeps `#ff0000`, other three follow `color=ink`.
    assert_eq!(strokes("partial_color").len(), 4);
    assert_eq!(strokes("partial_color")[0], (Some(1), None, Some(0xffff_0000)));
    let color_targets = written_by_machine(&plan, &names, &scene, "partial_color");
    assert!(color_targets.is_empty(), "partial_color has no own bindings: {color_targets:?}");

    // Dynamic `border-style` toggling to `"none"` binds both `border-style`
    // and `border-width` (so width drops to 0 when style becomes `"none"`).
    let toggle = written_by_machine(&plan, &names, &scene, "toggle_none");
    assert_eq!(
        toggle,
        [
            ("border-style".to_owned(), vec![ValueKind::Keyword(Keywords::BorderStyle)]),
            ("border-width".to_owned(), vec![ValueKind::Size; 4]),
        ]
    );
}

/// Per-side border widths and colors are keyable in `keyframes`; keying a
/// single side's color emits per-side `BoxBorder` records so only that side
/// animates, while `border-style` and multi-side shorthands in a frame are
/// refused.
#[test]
fn per_side_border_widths_and_colors_are_keyable_in_keyframes() {
    let page = "\
keyframes edge
  0% border-top-width=2 border-bottom-color=#ff0000
  100% border-top-width=8 border-bottom-color=#00ff00

component Page
  props
    close: action

  view
    column
      box id=\"card\" width=100 height=60 border-width=2 border-color=#112233 animation=\"edge 400ms linear\"
";
    let (_, _, scene) = compiled(page);
    let r = Records::of(&scene);
    let strokes = r.children(r.named("card"), "StrokeBase");
    assert_eq!(strokes.len(), 4, "keying border-bottom-color splits into per-side BoxBorders");
    for (i, stroke) in strokes.iter().enumerate() {
        assert_eq!(r.unsigned(r.child(*stroke, "BoxBorderBase"), "sides"), Some(1u32 << i));
        assert_eq!(r.color(r.child(*stroke, "SolidColorBase")), Some(0xff11_2233), "resting color from border-color");
    }

    let refused = |frame: &str| {
        let page = format!(
            "keyframes bad\n  0% {frame}\n  100% opacity=1\n\ncomponent Page\n  props\n    close: action\n  view\n    column\n      box width=40 height=40 animation=\"bad 200ms\"\n"
        );
        let files = [("main.pr", MAIN), ("page.pr", page.as_str())];
        compile_with_scene(&files, "main", &HEADER).err().map(|r| r.refusals.iter().map(|one| one.id).collect::<Vec<_>>())
    };
    assert_eq!(refused("border-style=\"dashed\""), Some(vec!["keyframes.property"]));
    assert_eq!(refused("border-top-style=\"dotted\""), Some(vec!["keyframes.property"]));
    assert_eq!(refused("border-width=\"1 2\""), Some(vec!["style.value"]));
    assert_eq!(refused("border-color=\"#ff0000 #00ff00\""), Some(vec!["style.value"]));
}

/// An outer `box-shadow` writes a `FillBase` before the box's background
/// fill, holding a `SolidColorBase`, a local `FeatherBase` (`spaceValue` 1,
/// `strength`, `offsetX`, `offsetY`) and a `BoxShadowBase` (`spread`).
/// `box-shadow="none"` emits no shadow fill; a scheme-varying token or
/// dynamic choice binds all five `ValueKind::Shadow` parts.
#[test]
fn a_box_shadow_lands_under_the_background_in_its_own_records() {
    let page = "\
theme
  shade = \"light-dark(#00000026, #00000080)\"

style Raised
  box-shadow=\"0px 8px 24px #00000026\"

style Flat from Raised
  box-shadow=\"none\"

component Page
  props
    close: action
  state lifted = false

  view
    column
      box id=\"card\" background-color=#ffffff background-image=\"linear-gradient(180deg, #ffffff, #f0f0f0)\" border-width=1 border-color=#cccccc box-shadow=\"0px 4px 12px #6366f159\"
      box id=\"spread\" box-shadow=\"0 25px 50px -12px #00000026\"
      box id=\"before\" box-shadow=\"#112233 2 -3\"
      box id=\"flat\" class=Flat
      box id=\"themed\" box-shadow=\"0 4 12 shade\"
      box id=\"dark\" color-scheme=\"dark\" box-shadow=\"0 4 12 shade\"
      box id=\"toggle\" box-shadow=(lifted ? \"0 8 24 #00000026\" : \"none\")
";
    let (plan, names, scene) = compiled(page);
    let r = Records::of(&scene);

    // Paint order: outer shadow fill first, then background color fill,
    // then gradient fill, then border stroke.
    let card = r.named("card");
    let fills = r.children(card, "FillBase");
    assert_eq!(fills.len(), 3, "shadow fill, background color fill, gradient fill");
    let shadow_fill = fills[0];
    assert_eq!(r.color(r.child(shadow_fill, "SolidColorBase")), Some(0x5963_66f1));
    let feather = r.child(shadow_fill, "FeatherBase");
    assert_eq!(r.unsigned(feather, "spaceValue"), Some(1), "local space");
    assert_eq!(r.number(feather, "offsetX"), Some(0.0));
    assert_eq!(r.number(feather, "offsetY"), Some(4.0));
    assert_eq!(r.number(feather, "strength"), Some(12.0));
    let box_shadow = r.child(feather, "BoxShadowBase");
    assert_eq!(r.number(box_shadow, "spread"), Some(0.0));
    assert_eq!(r.color(r.child(fills[1], "SolidColorBase")), Some(0xffff_ffff), "background after shadow");
    assert!(r.child(card, "StrokeBase") > fills[2], "border over gradient");

    // Four lengths with negative spread.
    let spread_fill = r.child(r.named("spread"), "FillBase");
    let spread_feather = r.child(spread_fill, "FeatherBase");
    assert_eq!(r.color(r.child(spread_fill, "SolidColorBase")), Some(0x2600_0000));
    assert_eq!(r.number(spread_feather, "offsetX"), Some(0.0));
    assert_eq!(r.number(spread_feather, "offsetY"), Some(25.0));
    assert_eq!(r.number(spread_feather, "strength"), Some(50.0));
    assert_eq!(r.number(r.child(spread_feather, "BoxShadowBase"), "spread"), Some(-12.0));

    // Color before two lengths (blur and spread default to 0).
    let before_fill = r.child(r.named("before"), "FillBase");
    let before_feather = r.child(before_fill, "FeatherBase");
    assert_eq!(r.color(r.child(before_fill, "SolidColorBase")), Some(0xff11_2233));
    assert_eq!(r.number(before_feather, "offsetX"), Some(2.0));
    assert_eq!(r.number(before_feather, "offsetY"), Some(-3.0));
    assert_eq!(r.number(before_feather, "strength"), Some(0.0));
    assert_eq!(r.number(r.child(before_feather, "BoxShadowBase"), "spread"), Some(0.0));

    // `box-shadow="none"` overriding inherited style emits no shadow fill.
    assert!(r.children(r.named("flat"), "FillBase").is_empty(), "none emits no fill");

    // Fixed `color-scheme="dark"` resolves statically with no binding.
    let dark_fill = r.child(r.named("dark"), "FillBase");
    assert_eq!(r.color(r.child(dark_fill, "SolidColorBase")), Some(0x8000_0000));
    assert!(!written_by_machine(&plan, &names, &scene, "dark").iter().any(|(key, _)| key == "box-shadow"));

    // Theme token and conditional choice bind all five ShadowPart targets.
    let five = vec![
        ValueKind::Shadow(primer_plan::property::ShadowPart::Color),
        ValueKind::Shadow(primer_plan::property::ShadowPart::OffsetX),
        ValueKind::Shadow(primer_plan::property::ShadowPart::OffsetY),
        ValueKind::Shadow(primer_plan::property::ShadowPart::Blur),
        ValueKind::Shadow(primer_plan::property::ShadowPart::Spread),
    ];
    assert_eq!(written_by_machine(&plan, &names, &scene, "themed"), [("box-shadow".to_owned(), five.clone())]);
    assert_eq!(written_by_machine(&plan, &names, &scene, "toggle"), [("box-shadow".to_owned(), five)]);
}

/// `box-shadow` is keyable in `keyframes`: an element keyed by a block
/// gets its shadow records initialized to `"none"` when it has no resting
/// `box-shadow`, and the animation keys all five shadow properties.
#[test]
fn a_box_shadow_is_keyable_by_keyframes() {
    let page = "\
keyframes lift
  0ms box-shadow=\"none\"
  300ms box-shadow=\"2 8 24 4 #00000040\"

component Page
  props
    close: action

  view
    column
      box id=\"card\" width=100 height=60 background-color=#ffffff animation=\"lift 300ms linear\"
";
    let (_, _, scene) = compiled(page);
    let r = Records::of(&scene);
    let card = r.named("card");
    let fills = r.children(card, "FillBase");
    assert_eq!(fills.len(), 2, "shadow fill before background fill");
    let shadow_color = r.child(fills[0], "SolidColorBase");
    let feather = r.child(fills[0], "FeatherBase");
    let box_shadow = r.child(feather, "BoxShadowBase");
    // Resting values initialized to `"none"` (transparent, 0s).
    assert_eq!(r.color(shadow_color), Some(0x0000_0000));
    assert_eq!(r.number(feather, "strength"), Some(0.0));
    assert_eq!(r.number(feather, "offsetX"), Some(0.0));
    assert_eq!(r.number(feather, "offsetY"), Some(0.0));
    assert_eq!(r.number(box_shadow, "spread"), Some(0.0));

    // All four numeric properties are keyed on the `lift` timeline (`motion0`).
    let keyed = keyed_by(&r, "motion0");
    let double_keys: Vec<Vec<f32>> = keyed.iter().filter(|(_, _, values)| !values.is_empty()).map(|(_, _, values)| values.clone()).collect();
    assert!(double_keys.contains(&vec![0.0, 2.0]), "offsetX keyed: {keyed:?}");
    assert!(double_keys.contains(&vec![0.0, 8.0]), "offsetY keyed: {keyed:?}");
    assert!(double_keys.contains(&vec![0.0, 24.0]), "blur/strength keyed: {keyed:?}");
    assert!(double_keys.contains(&vec![0.0, 4.0]), "spread keyed: {keyed:?}");
    // Color track is present too (KeyedProperty for colorValue on shadow_color).
    assert_eq!(keyed.len(), 5, "color + offsetX + offsetY + strength + spread: {keyed:?}");
}

/// Per-corner radii, written with the one-to-four `border-radius` shorthand,
/// with the four corner longhands, or mixed with overrides and percents, land
/// on the four `LayoutComponentStyleBase::cornerRadius*` and
/// `LayoutCssStyleBase::radius*Percent` keys, with `linkCornerRadius = false`
/// so the engine reads each corner on its own.
///
/// Oracle: CSS Backgrounds and Borders 3 (1-to-4 corner shorthand order:
/// top-left, top-right, bottom-right, bottom-left) and
/// `third_party/nux` `LayoutComponent::css_geometry_of` (which reads
/// all four corner keys only when `linkCornerRadius` is false).
#[test]
fn per_corner_radii_land_in_their_records_with_unlinked_corners() {
    let page = "\
style Card
  border-radius=16
  :disabled
    border-top-left-radius=4

component Page
  props
    close: action

  state locked = false

  view
    column id=\"page\"
      box id=\"uniform\" width=200 height=100 border-radius=16 background-color=#111111
      box id=\"four\" width=200 height=100 border-radius=\"100px 100px 24px 24px\" background-color=#111111
      box id=\"two\" width=200 height=100 border-radius=\"20 6\" background-color=#111111
      box id=\"three\" width=200 height=100 border-radius=\"24 12 4\" background-color=#111111
      box id=\"override\" width=200 height=100 border-radius=\"16 16 0 0\" border-top-left-radius=32 background-color=#111111
      box id=\"mixed\" width=200 height=100 border-top-left-radius=18 border-top-right-radius=\"50%\" border-bottom-right-radius=0 border-bottom-left-radius=\"25%\" background-color=#111111
      button id=\"part\" class=Card disabled=locked press=close
        text \"Go\"
";
    let (plan, names, scene) = compiled(page);
    let r = Records::of(&scene);

    let corner_points = |id: &str| {
        let style = r.child(r.named(id), "LayoutComponentStyleBase");
        assert_eq!(r.get(style, "linkCornerRadius"), Some(&D::Bool(false)), "{id} unlinks corners");
        ["TL", "TR", "BR", "BL"].map(|c| r.number(style, &format!("cornerRadius{c}")))
    };
    let corner_percents = |id: &str| {
        let css = r.child(r.named(id), "LayoutCssStyleBase");
        ["TopLeft", "TopRight", "BottomRight", "BottomLeft"].map(|c| r.number(css, &format!("radius{c}Percent")))
    };

    let uniform_style = r.child(r.named("uniform"), "LayoutComponentStyleBase");
    assert_eq!(r.get(uniform_style, "linkCornerRadius"), None, "uniform border-radius leaves corners linked");
    assert_eq!(r.number(uniform_style, "cornerRadiusTL"), Some(16.0));
    assert_eq!(corner_points("four"), [Some(100.0), Some(100.0), Some(24.0), Some(24.0)], "4-value shorthand");
    assert_eq!(corner_points("two"), [Some(20.0), Some(6.0), Some(20.0), Some(6.0)], "2-value shorthand");
    assert_eq!(corner_points("three"), [Some(24.0), Some(12.0), Some(4.0), Some(12.0)], "3-value shorthand");
    assert_eq!(corner_points("override"), [Some(32.0), Some(16.0), Some(0.0), Some(0.0)], "longhand overrides shorthand");
    assert_eq!(corner_points("mixed"), [Some(18.0), Some(0.0), Some(0.0), Some(0.0)], "mixed points and percents (points)");
    assert_eq!(corner_percents("mixed"), [Some(0.0), Some(50.0), Some(0.0), Some(25.0)], "mixed points and percents (percents)");

    // Only the disabled corner is bound by the machine; the other three stay static at 16.
    let part_style = r.child(r.named("part"), "LayoutComponentStyleBase");
    assert_eq!(r.get(part_style, "linkCornerRadius"), Some(&D::Bool(false)), "part unlinks corners");
    assert_eq!(r.number(part_style, "cornerRadiusTR"), Some(16.0));
    assert_eq!(r.number(part_style, "cornerRadiusBR"), Some(16.0));
    assert_eq!(r.number(part_style, "cornerRadiusBL"), Some(16.0));
    let bound = written_by_machine(&plan, &names, &scene, "part");
    assert_eq!(bound.iter().filter(|(k, _)| k.contains("radius")).map(|(k, v)| (k.as_str(), v.len())).collect::<Vec<_>>(), vec![("border-top-left-radius", 2)]);
}

/// Magic Move flights pick up per-corner radii written in points on either end
/// of a pair (`border-radius="16 16 0 0"` or individual corner longhands),
/// keying each of the four flight corner properties from its own start radius.
#[test]
fn a_magic_move_flight_picks_up_per_corner_radii() {
    let (plan, _, scene) = rounded("\"24 16 8 0\"");
    let found = cornered(&scene, &plan);
    let mut expected = Vec::new();
    let per_corner = [24.0, 16.0, 8.0, 0.0];
    for (name, flights, forward) in [("Plans>Checkout", [3, 4], true), ("Plans>Checkout.reverse", [9, 10], false)] {
        for flight in flights {
            for (&key, &radius) in CORNERS.iter().zip(&per_corner) {
                let (from, to) = if forward { (radius, 0.0) } else { (0.0, radius) };
                expected.push((name.to_owned(), flight, key, vec![from, to]));
            }
        }
    }
    assert_eq!(found, expected, "each corner of a flight keys from its own authored radius");
}

/// `overflow` lands on both `overflowX` and `overflowY` of the box's
/// `LayoutCssStyle`: omitted leaves the engine's initial `visible` (0),
/// `"hidden"` writes 2 on both axes, `"visible"` overrides an inherited
/// `"hidden"` style or an `svg`'s default clip (`1`) back to 0, and a
/// conditional `overflow` binds both axes with `Keywords::Overflow`.
///
/// Oracle: CSS Overflow 3 (`overflow: visible | hidden`) and
/// `LayoutCssStyle` (`overflowX`/`overflowY`: 0 visible, 1 clip, 2 hidden).
#[test]
fn overflow_lands_in_layout_css_style_records_and_bindings() {
    let page = "\
style Clipped
  overflow=\"hidden\"

style Open from Clipped
  overflow=\"visible\"

component Page
  props
    close: action

  state clip = true

  view
    column
      box id=\"plain\" width=100 height=60
      box id=\"hidden\" width=100 height=60 overflow=\"hidden\"
      box id=\"from_style\" width=100 height=60 class=Clipped
      box id=\"reopened\" width=100 height=60 class=Open
      box id=\"override\" width=100 height=60 class=Clipped overflow=\"visible\"
      box id=\"toggle\" width=100 height=60 overflow=(clip ? \"hidden\" : \"visible\")
      box id=\"chosen_style\" width=100 height=60 class=(clip ? Clipped : Open)
      svg id=\"open_svg\" viewBox=\"0 0 24 24\" width=24 height=24 overflow=\"visible\"
        rect x=0 y=0 width=24 height=24 fill=#000000
";
    let (plan, names, scene) = compiled(page);
    let r = Records::of(&scene);
    let axes = |id: &str| {
        let css = r.child(r.named(id), "LayoutCssStyleBase");
        (r.unsigned(css, "overflowX"), r.unsigned(css, "overflowY"))
    };

    assert_eq!(axes("plain"), (None, None), "default visible needs no write");
    assert_eq!(axes("hidden"), (Some(2), Some(2)), "hidden writes 2 on both axes");
    assert_eq!(axes("from_style"), (Some(2), Some(2)), "style overflow lands in LayoutCssStyle");
    assert_eq!(axes("reopened"), (Some(0), Some(0)), "inherited visible writes 0");
    assert_eq!(axes("override"), (Some(0), Some(0)), "tag overflow overrides style");
    assert_eq!(axes("open_svg"), (Some(0), Some(0)), "explicit visible replaces svg clip");

    let both = vec![ValueKind::Keyword(Keywords::Overflow), ValueKind::Keyword(Keywords::Overflow)];
    assert_eq!(written_by_machine(&plan, &names, &scene, "toggle"), [("overflow".to_owned(), both.clone())]);
    assert_eq!(written_by_machine(&plan, &names, &scene, "chosen_style"), [("overflow".to_owned(), both)]);
}

/// `text-decoration` writes a `TextStyleDecorationBase` child under a
/// text's `TextStylePaintBase` with `line` 1 for `"underline"` and 2 for
/// `"line-through"`. Plain text and static `"none"` emit no decoration
/// record. Dynamic choices and `class=` style choices bind
/// `TextStyleDecorationBase::linePropertyKey` (60022) with
/// `ValueKind::Keyword(Keywords::TextDecoration)`.
#[test]
fn text_decoration_lands_under_text_style_paint() {
    let page = "\
style Crossed
  text-decoration=\"line-through\"

style Plain from Crossed
  text-decoration=\"none\"

style Link
  text-decoration=\"underline\"

component Page
  props
    close: action
  state crossed = false
  state linked = false

  view
    column
      text \"$99.99\" id=\"old\" text-decoration=\"line-through\"
      text \"Terms\" id=\"terms\" text-decoration=\"underline\"
      text \"$49.99\" id=\"plain\"
      text \"None\" id=\"none\" class=Plain
      text \"Toggle\" id=\"toggle\" text-decoration=(crossed ? \"line-through\" : \"none\")
      text \"Switch\" id=\"link\" class=(linked ? Link : Plain)
";
    let (plan, names, scene) = compiled(page);
    let r = Records::of(&scene);
    let paint = |id: &str| r.child(r.child(r.named(id), "TextBase"), "TextStylePaintBase");

    let old_deco = r.child(paint("old"), "TextStyleDecorationBase");
    assert_eq!(r.unsigned(old_deco, "line"), Some(2), "line-through is bit 2");

    let terms_deco = r.child(paint("terms"), "TextStyleDecorationBase");
    assert_eq!(r.unsigned(terms_deco, "line"), Some(1), "underline is bit 1");

    assert!(r.children(paint("plain"), "TextStyleDecorationBase").is_empty(), "plain text emits no decoration");
    assert!(r.children(paint("none"), "TextStyleDecorationBase").is_empty(), "static none emits no decoration");

    // Dynamic choice and `class=` choice emit a decoration record starting at 0
    // and bind `text-decoration` as `Keywords::TextDecoration`.
    let toggle_deco = r.child(paint("toggle"), "TextStyleDecorationBase");
    assert_eq!(r.unsigned(toggle_deco, "line").unwrap_or(0), 0, "dynamic starts at initial 0");
    assert_eq!(
        written_by_machine(&plan, &names, &scene, "toggle"),
        [("text-decoration".to_owned(), vec![ValueKind::Keyword(primer_plan::property::Keywords::TextDecoration)])]
    );
    let link_deco = r.child(paint("link"), "TextStyleDecorationBase");
    assert_eq!(r.unsigned(link_deco, "line").unwrap_or(0), 0, "class-chosen starts at initial 0");
    assert_eq!(
        written_by_machine(&plan, &names, &scene, "link"),
        [("text-decoration".to_owned(), vec![ValueKind::Keyword(primer_plan::property::Keywords::TextDecoration)])]
    );
}

/// `text-decoration` is keyable in `keyframes`: it emits a
/// `TextStyleDecorationBase` on a text with no resting decoration and keys
/// `TextStyleDecorationBase::linePropertyKey` (60022) with discrete
/// `KeyFrameUintBase` keys, restoring the resting value when a one-shot
/// animation ends.
#[test]
fn text_decoration_is_keyable_by_keyframes() {
    let page = "\
keyframes cross
  0ms text-decoration=\"none\"
  200ms text-decoration=\"line-through\"
  400ms text-decoration=\"underline\"

component Page
  props
    close: action

  view
    column
      text \"$99.99\" id=\"price\" animation=\"cross 400ms linear\"
";
    let (_, _, scene) = compiled(page);
    let r = Records::of(&scene);
    let paint = r.child(r.child(r.named("price"), "TextBase"), "TextStylePaintBase");
    let deco = r.child(paint, "TextStyleDecorationBase") as u32;
    let mut uint_keys: Vec<(u32, u32, Vec<u32>)> = Vec::new();
    let mut rest_keys: Vec<(u32, u32, Vec<u32>)> = Vec::new();
    let (mut active, mut object) = ("", 0u32);
    for at in 0..r.objects.len() {
        match r.objects[at].0.as_str() {
            "LinearAnimationBase" => {
                active = match r.get(at, "name") {
                    Some(D::String(name)) if name == "motion0" => "play",
                    Some(D::String(name)) if name == "motion0.rest" => "rest",
                    _ => "",
                };
            }
            "KeyedObjectBase" if !active.is_empty() => object = r.unsigned(at, "objectId").unwrap_or(0),
            "KeyedPropertyBase" if !active.is_empty() => {
                let entry = (object, r.unsigned(at, "propertyKey").unwrap_or(0), Vec::new());
                if active == "play" {
                    uint_keys.push(entry);
                } else {
                    rest_keys.push(entry);
                }
            }
            "KeyFrameUintBase" if !active.is_empty() => {
                let target = if active == "play" { uint_keys.last_mut() } else { rest_keys.last_mut() };
                target.expect("a key under a property").2.push(r.unsigned(at, "value").unwrap_or(0));
            }
            _ => {}
        }
    }
    assert_eq!(uint_keys, vec![(deco, 60022, vec![0, 2, 1])], "keyed decoration bits: none, line-through, underline");
    assert_eq!(rest_keys, vec![(deco, 60022, vec![0])], "one-shot restores resting none (0)");
}

/// Invalid `text-decoration` placements, values, longhands and transitions
/// are refused with actionable ids and fixes.
#[test]
fn text_decoration_refusals_cover_place_values_longhands_and_transitions() {
    let check = |page: &str| {
        let files = [("main.pr", MAIN), ("page.pr", page)];
        let err = compile_with_scene(&files, "main", &HEADER).expect_err("expected refusal");
        (err.refusals.iter().map(|one| one.id.to_owned()).collect::<Vec<_>>(), err.refusals[0].message.clone())
    };
    let page = |body: &str| format!("component Page\n  props\n    close: action\n  state s = \"\"\n  action keep(v: string)\n    s = v\n  view\n    column\n{body}");

    // Non-text container.
    let (ids, _) = check(&page("      column text-decoration=\"underline\"\n        text \"Hi\"\n"));
    assert_eq!(ids, vec!["style.text_only"]);

    // `input` directly and via style and via `keyframes`.
    let (ids, _) = check(&page("      input id=\"a\" value=s change=keep label=\"A\" height=44 text-decoration=\"underline\"\n"));
    assert_eq!(ids, vec!["input.decoration"]);
    let (ids, _) = check(&format!("style Under\n  text-decoration=\"underline\"\n{}", page("      input id=\"a\" value=s change=keep label=\"A\" height=44 class=Under\n")));
    assert_eq!(ids, vec!["input.decoration"]);
    let (ids, _) = check(&format!(
        "keyframes k\n  0ms text-decoration=\"none\"\n  200ms text-decoration=\"underline\"\n{}",
        page("      input id=\"a\" value=s change=keep label=\"A\" height=44 animation=\"k 200ms linear\"\n")
    ));
    assert_eq!(ids, vec!["input.decoration"]);

    // Bare value, wrong keyword, and multi-token CSS shorthand.
    let (ids, _) = check(&page("      text \"Hi\" text-decoration=line-through\n"));
    assert_eq!(ids, vec!["value.unquoted"]);
    let (ids, _) = check(&page("      text \"Hi\" text-decoration=\"strikethrough\"\n"));
    assert_eq!(ids, vec!["enum.not_member"]);
    let (ids, _) = check(&page("      text \"Hi\" text-decoration=\"overline\"\n"));
    assert_eq!(ids, vec!["enum.not_member"]);
    let (ids, _) = check(&page("      text \"Hi\" text-decoration=\"underline line-through\"\n"));
    assert_eq!(ids, vec!["style.value"]);

    // Longhands guide the author to `text-decoration`.
    for (longhand, value, expected) in [
        ("text-decoration-line", "\"underline\"", "write `text-decoration`"),
        ("text-decoration-color", "#ff0000", "draws in the text's `color`"),
        ("text-decoration-thickness", "2", "font's own thickness"),
        ("text-decoration-style", "\"dashed\"", "write `text-decoration` alone"),
    ] {
        let (ids, message) = check(&page(&format!("      text \"Hi\" {longhand}={value}\n")));
        assert_eq!(ids, vec!["style.property"], "{longhand}");
        assert!(message.contains(expected), "{longhand}: {message}");
    }

    // Discrete `text-decoration` cannot be eased by `transition=`.
    let (ids, _) = check(&page("      text \"Hi\" text-decoration=\"underline\" transition=\"text-decoration 200ms\"\n"));
    assert_eq!(ids, vec!["transition.property"]);
}

/// `text-overflow="ellipsis"` writes only `overflowValue = 3` (Ellipsis) on
/// `TextBase` (`white-space` owns `wrapValue`); `text-overflow="clip"` writes
/// `0`; omitting `text-overflow` writes no `overflowValue`; combining
/// `white-space="nowrap"` with `text-overflow="ellipsis"` writes both without
/// colliding.
#[test]
fn text_overflow_writes_overflow_and_composes_with_white_space() {
    let page = "\
style Cut
  letter-spacing=0 text-overflow=\"ellipsis\"

style Plain
  letter-spacing=0

component Page
  props
    close: action

  state cut = false

  view
    column
      text \"Long line\" id=\"cut\" width=100 text-overflow=\"ellipsis\"
      text \"Clipped\" id=\"clipped\" width=100 text-overflow=\"clip\"
      text \"Default\" id=\"plain\" width=100
      text \"Styled\" id=\"styled\" width=100 class=Cut
      text \"Combined\" id=\"combined\" width=100 white-space=\"nowrap\" text-overflow=\"ellipsis\"
      text \"Chosen\" id=\"chosen\" width=100 text-overflow=(cut ? \"ellipsis\" : \"clip\")
      text \"Switched\" id=\"switched\" width=100 class=(cut ? Cut : Plain)
      text \"Both chosen\" id=\"both_chosen\" width=100 white-space=(cut ? \"nowrap\" : \"normal\") text-overflow=(cut ? \"ellipsis\" : \"clip\")
";
    let (plan, names, scene) = compiled(page);
    let r = Records::of(&scene);

    let text_of = |id: &str| r.child(r.named(id), "TextBase");
    let paint_of = |id: &str| r.child(text_of(id), "TextStylePaintBase");

    assert_eq!(r.unsigned(text_of("cut"), "wrapValue"), None, "text-overflow leaves wrapValue to white-space");
    assert_eq!(r.unsigned(text_of("cut"), "overflowValue"), Some(3), "ellipsis sets Ellipsis");

    assert_eq!(r.unsigned(text_of("clipped"), "wrapValue"), None, "clip leaves wrapValue unset");
    assert_eq!(r.unsigned(text_of("clipped"), "overflowValue"), Some(0), "clip sets Visible");

    assert_eq!(r.unsigned(text_of("plain"), "wrapValue"), None, "omitted text-overflow emits no wrapValue");
    assert_eq!(r.unsigned(text_of("plain"), "overflowValue"), None, "omitted text-overflow emits no overflowValue");

    assert_eq!(r.unsigned(text_of("styled"), "wrapValue"), None, "style leaves wrapValue unset");
    assert_eq!(r.unsigned(text_of("styled"), "overflowValue"), Some(3), "style sets Ellipsis");

    assert_eq!(r.unsigned(text_of("combined"), "wrapValue"), Some(1), "white-space sets NoWrap");
    assert_eq!(r.unsigned(text_of("combined"), "overflowValue"), Some(3), "text-overflow sets Ellipsis");
    assert_eq!(r.unsigned(r.child(paint_of("combined"), "TextStyleCssTextBase"), "whiteSpace"), Some(4), "white-space sets nowrap");

    let expected = vec![ValueKind::Keyword(Keywords::TextOverflow)];
    assert_eq!(written_by_machine(&plan, &names, &scene, "chosen"), [("text-overflow".to_owned(), expected.clone())]);
    assert_eq!(
        written_by_machine(&plan, &names, &scene, "switched"),
        [("letter-spacing".to_owned(), vec![ValueKind::Number]), ("text-overflow".to_owned(), expected.clone())]
    );
    assert_eq!(
        written_by_machine(&plan, &names, &scene, "both_chosen"),
        [
            ("text-overflow".to_owned(), expected),
            ("white-space".to_owned(), vec![ValueKind::Keyword(Keywords::WhiteSpaceWrap), ValueKind::Keyword(Keywords::WhiteSpace)]),
        ]
    );
}

/// `text-overflow` is refused on non-text boxes, on `input` (directly or via a
/// style), in `keyframes`, in `transition`, on a component use, and with bad
/// or unquoted values.
#[test]
fn text_overflow_refusals() {
    let refusal = |page: &str| -> String {
        let files = [("main.pr", MAIN), ("page.pr", page)];
        let err = compile_with_scene_in(&files, &[], &[], "main", &Header { app: "app", experience: "test", version: 1 }).unwrap_err();
        err.refusals[0].id.to_owned()
    };
    let on_box = "component Page\n  props\n    close: action\n  view\n    box text-overflow=\"ellipsis\"\n      text \"Hi\"\n";
    assert_eq!(refusal(on_box), "style.text_only");

    let on_input = "component Page\n  props\n    close: action\n  state v = \"\"\n  action keep(s: string)\n    v = s\n  view\n    column\n      input id=\"a\" value=v change=keep label=\"Name\" text-overflow=\"ellipsis\"\n";
    assert_eq!(refusal(on_input), "input.text_overflow");

    let on_input_style = "style Cut\n  text-overflow=\"ellipsis\"\n\ncomponent Page\n  props\n    close: action\n  state v = \"\"\n  action keep(s: string)\n    v = s\n  view\n    column\n      input id=\"a\" value=v change=keep label=\"Name\" class=Cut\n";
    assert_eq!(refusal(on_input_style), "input.text_overflow");

    let in_keyframes = "keyframes cut\n  0ms text-overflow=\"clip\"\n  200ms text-overflow=\"ellipsis\"\n\ncomponent Page\n  props\n    close: action\n  view\n    column\n      text \"Hi\" animation=\"cut 200ms linear\"\n";
    assert_eq!(refusal(in_keyframes), "keyframes.property");

    let in_transition = "component Page\n  props\n    close: action\n  view\n    column\n      text \"Hi\" transition=\"text-overflow 200ms ease\"\n";
    assert_eq!(refusal(in_transition), "transition.property");

    let bad_word = "component Page\n  props\n    close: action\n  view\n    column\n      text \"Hi\" text-overflow=\"fade\"\n";
    assert_eq!(refusal(bad_word), "enum.not_member");

    let bare = "component Page\n  props\n    close: action\n  view\n    column\n      text \"Hi\" text-overflow=ellipsis\n";
    assert_eq!(refusal(bare), "value.unquoted");
}

/// `white-space` writes `TextBase::wrapValuePropertyKey` (`0` normal, `1`
/// nowrap) and a `TextStyleCssTextBase` child under `TextStylePaintBase`
/// (`0` normal, `4` nowrap). Texts that omit `white-space` emit neither.
/// Dynamic choices bind `wrapValue` before `whiteSpace` so changing the
/// value marks the text's shape and layout dirty.
#[test]
fn white_space_writes_wrap_and_css_text_records() {
    let page = "\
style NoWrap
  white-space=\"nowrap\"

style Wrapped from NoWrap
  white-space=\"normal\"

style Plain
  color=#222222

component Page
  props
    close: action

  state compact = true

  view
    column
      text \"Default wrapping text\" id=\"omitted\"
      text \"Single line badge\" id=\"nowrap\" white-space=\"nowrap\"
      text \"Normal wrapping text\" id=\"normal\" white-space=\"normal\"
      text \"From style\" id=\"styled\" class=NoWrap
      text \"Inherited override\" id=\"overridden\" class=Wrapped
      text \"Tag wins\" id=\"tag_wins\" class=NoWrap white-space=\"normal\"
      text \"Dynamic choice\" id=\"dynamic\" white-space=(compact ? \"nowrap\" : \"normal\")
      text \"Dynamic class\" id=\"dynamic_class\" class=(compact ? NoWrap : Plain)
";
    let (plan, names, scene) = compiled(page);
    let r = Records::of(&scene);
    let text_of = |id: &str| r.child(r.named(id), "TextBase");
    let paint_of = |id: &str| r.child(text_of(id), "TextStylePaintBase");

    // Omitting `white-space` writes neither `wrapValue` nor `TextStyleCssTextBase`.
    assert_eq!(r.unsigned(text_of("omitted"), "wrapValue"), None);
    assert!(r.children(paint_of("omitted"), "TextStyleCssTextBase").is_empty());

    // Static `"nowrap"` sets `wrapValue = 1` and `TextStyleCssText.whiteSpace = 4`.
    for id in ["nowrap", "styled"] {
        assert_eq!(r.unsigned(text_of(id), "wrapValue"), Some(1), "{id} wrapValue");
        let css = r.child(paint_of(id), "TextStyleCssTextBase");
        assert_eq!(r.unsigned(css, "whiteSpace"), Some(4), "{id} whiteSpace");
    }

    // Static `"normal"` sets `wrapValue = 0` and `TextStyleCssText.whiteSpace = 0`.
    for id in ["normal", "overridden", "tag_wins"] {
        assert_eq!(r.unsigned(text_of(id), "wrapValue"), Some(0), "{id} wrapValue");
        let css = r.child(paint_of(id), "TextStyleCssTextBase");
        assert_eq!(r.unsigned(css, "whiteSpace"), Some(0), "{id} whiteSpace");
    }

    // Dynamic `white-space` and `class=` choices emit `TextStyleCssTextBase`
    // and bind `WhiteSpaceWrap` before `WhiteSpace`.
    let pair = vec![ValueKind::Keyword(Keywords::WhiteSpaceWrap), ValueKind::Keyword(Keywords::WhiteSpace)];
    assert_eq!(r.children(paint_of("dynamic"), "TextStyleCssTextBase").len(), 1, "dynamic has TextStyleCssTextBase");
    assert_eq!(written_by_machine(&plan, &names, &scene, "dynamic"), [("white-space".to_owned(), pair.clone())], "dynamic binding targets");
    assert_eq!(r.children(paint_of("dynamic_class"), "TextStyleCssTextBase").len(), 1, "dynamic_class has TextStyleCssTextBase");
    assert_eq!(
        written_by_machine(&plan, &names, &scene, "dynamic_class"),
        [("color".to_owned(), vec![ValueKind::Color]), ("white-space".to_owned(), pair)],
        "dynamic_class binding targets"
    );
}

/// `white-space` is text-only (refused on containers with `style.text_only`
/// and on `input` with `input.white_space`), not keyable or eased
/// (`keyframes.property`, `transition.property`), refuses unquoted values
/// (`value.unquoted`) and unsupported keywords (`enum.not_member`), and
/// `text-wrap` is refused with `style.property` and a hint to `white-space`.
#[test]
fn white_space_refusals_and_not_keyable() {
    let refused = |page: &str| -> Vec<(String, String)> {
        let files = [("main.pr", MAIN), ("page.pr", page)];
        let err = compile_with_scene(&files, "main", &HEADER).expect_err("expected refusal");
        err.refusals.into_iter().map(|r| (r.id.to_owned(), r.message)).collect()
    };

    let ids_of = |page: &str| -> Vec<String> { refused(page).into_iter().map(|(id, _)| id).collect() };

    // Container refuses `white-space`.
    assert_eq!(
        ids_of("component Page\n  props\n    close: action\n  view\n    column white-space=\"nowrap\"\n      text \"Hi\"\n"),
        vec!["style.text_only"]
    );

    // `input` refuses `white-space` directly and via `class=`.
    let input_page = |extra: &str, attr: &str| {
        format!(
            "{extra}component Page\n  props\n    close: action\n  state v = \"\"\n  action set(s: string)\n    v = s\n  view\n    column\n      input id=\"field\" value=v change=set label=\"Name\" {attr}\n"
        )
    };
    assert_eq!(ids_of(&input_page("", "white-space=\"nowrap\"")), vec!["input.white_space"]);
    assert_eq!(ids_of(&input_page("style Field\n  white-space=\"nowrap\"\n\n", "class=Field")), vec!["input.white_space"]);

    // Not keyable in `keyframes` and not eased by `transition=`.
    assert_eq!(
        ids_of("keyframes k\n  0% white-space=\"normal\"\n  100% white-space=\"nowrap\"\n\ncomponent Page\n  props\n    close: action\n  view\n    column\n      text \"Hi\" animation=\"k 200ms linear\"\n"),
        vec!["keyframes.property", "keyframes.property"]
    );
    assert_eq!(
        ids_of("component Page\n  props\n    close: action\n  view\n    column\n      text \"Hi\" transition=\"white-space 200ms ease-out\"\n"),
        vec!["transition.property"]
    );

    // Unquoted keyword and unsupported keywords.
    assert_eq!(ids_of("component Page\n  props\n    close: action\n  view\n    column\n      text \"Hi\" white-space=nowrap\n"), vec!["value.unquoted"]);
    assert_eq!(ids_of("component Page\n  props\n    close: action\n  view\n    column\n      text \"Hi\" white-space=\"pre-line\"\n"), vec!["enum.not_member"]);

    // `text-wrap` stays refused with a hint naming `white-space="nowrap"`.
    let tw = refused("component Page\n  props\n    close: action\n  view\n    column\n      text \"Hi\" text-wrap=\"balance\"\n");
    assert_eq!(tw.len(), 1);
    assert_eq!(tw[0].0, "style.property");
    assert!(tw[0].1.contains("white-space=\"nowrap\""), "hint mentions white-space: {}", tw[0].1);
}

/// `text-transform` writes a `TextStyleCssTextBase` child under a text's
/// `TextStylePaintBase` with `textTransform` (`0` none, `1` uppercase,
/// `2` lowercase, `3` capitalize) for static and bound text, omits the
/// record when left out or statically `"none"`, and binds `textTransform`
/// with `ValueKind::Keyword(Keywords::TextTransform)` when worked out as
/// the view runs.
#[test]
fn text_transform_records_and_bindings() {
    let page = "\
style Eyebrow
  text-transform=\"uppercase\"

style Plain from Eyebrow
  text-transform=\"none\"

style Loud
  font-size=14 text-transform=\"uppercase\"

style Quiet
  font-size=14

component Page
  props
    close: action

  state label = \"annual plan\"
  state loud = false

  view
    column
      text \"step one\" id=\"upper\" text-transform=\"uppercase\"
      text \"MiXed\" id=\"lower\" text-transform=\"lowercase\"
      text \"annual plan\" id=\"cap\" text-transform=\"capitalize\"
      text \"Unchanged\" id=\"none\" text-transform=\"none\"
      text \"Default\" id=\"omitted\"
      text \"From style\" id=\"styled\" class=Eyebrow
      text \"Overridden\" id=\"plain\" class=Plain
      text label id=\"bound_text\" text-transform=\"uppercase\"
      text \"Switch\" id=\"chosen\" text-transform=(loud ? \"uppercase\" : \"capitalize\")
      text \"Styled choice\" id=\"styled_choice\" class=(loud ? Loud : Quiet)
";
    let (plan, names, scene) = compiled(page);
    let r = Records::of(&scene);

    let css_texts = |id: &str| {
        let text = r.child(r.named(id), "TextBase");
        let style = r.child(text, "TextStylePaintBase");
        r.children(style, "TextStyleCssTextBase")
    };
    let transform = |id: &str| {
        let children = css_texts(id);
        assert_eq!(children.len(), 1, "one TextStyleCssText under {id}: {children:?}");
        r.unsigned(children[0], "textTransform")
    };

    assert_eq!(transform("upper"), Some(1));
    assert_eq!(transform("lower"), Some(2));
    assert_eq!(transform("cap"), Some(3));
    assert_eq!(transform("styled"), Some(1));
    assert_eq!(transform("bound_text"), Some(1));

    // Omitted and statically `"none"` emit no `TextStyleCssText` record.
    assert!(css_texts("none").is_empty(), "static none emits no TextStyleCssText");
    assert!(css_texts("omitted").is_empty(), "omitted emits no TextStyleCssText");
    assert!(css_texts("plain").is_empty(), "inherited style overridden to none emits no TextStyleCssText");

    // Bound text binds content while keeping static `textTransform = 1`.
    let bound_text_writes = written_by_machine(&plan, &names, &scene, "bound_text");
    assert_eq!(bound_text_writes, [("text".to_owned(), vec![ValueKind::Text])]);

    // Dynamic `text-transform` and conditional `class=` emit `TextStyleCssText`
    // and bind `textTransform` with `Keywords::TextTransform`.
    assert_eq!(css_texts("chosen").len(), 1);
    assert_eq!(css_texts("styled_choice").len(), 1);
    assert_eq!(
        written_by_machine(&plan, &names, &scene, "chosen"),
        [("text-transform".to_owned(), vec![ValueKind::Keyword(Keywords::TextTransform)])]
    );
    assert!(
        written_by_machine(&plan, &names, &scene, "styled_choice")
            .contains(&("text-transform".to_owned(), vec![ValueKind::Keyword(Keywords::TextTransform)])),
        "styled_choice binds text-transform"
    );
}

/// A paragraph of runs accepts `font-size` and `letter-spacing` animations
/// (directly and via a `keyframes` heading targeting the paragraph's `id`),
/// keying every run's style and optical-size records, and checks resting
/// values from its runs (refusing a missing frame on a paragraph with no
/// `font-size` as `keyframes.missing_frame`, never `style.text_only`).
#[test]
fn a_paragraph_animates_font_size_and_letter_spacing_across_every_run() {
    let page = "\
keyframes grow
  0% font-size=16
  100% font-size=24

keyframes spread
  \"line\"
    0% letter-spacing=0
    100% letter-spacing=2

component Page
  props
    close: action

  view
    column animation=\"spread 300ms infinite\"
      text id=\"sized\" font-size=16 animation=\"grow 300ms infinite\"
        text \"Start \"
        text \"$4.99\" font-weight=700
      text id=\"line\" font-size=16
        text \"Cancel \"
        text \"anytime.\" font-weight=700
";
    let (_, _, scene) = compiled(page);
    let r = Records::of(&scene);
    // Both paragraphs hold two runs, each with its own `TextStylePaintBase`.
    let sized_text = r.child(r.named("sized"), "TextBase");
    assert_eq!(r.children(sized_text, "TextStylePaintBase").len(), 2, "two run styles on sized paragraph");
    let line_text = r.child(r.named("line"), "TextBase");
    assert_eq!(r.children(line_text, "TextStylePaintBase").len(), 2, "two run styles on heading-animated paragraph");

    // A paragraph with no `font-size` inherits `1rem` (worked out as the
    // view runs), so an animation leaving `0%` out is refused as
    // `keyframes.missing_frame`, never `style.text_only`.
    let missing_frame = "\
keyframes grow
  50% font-size=24

component Page
  props
    close: action

  view
    column
      text animation=\"grow 300ms infinite\"
        text \"Start \"
        text \"$4.99\" font-weight=700
";
    let files = [("main.pr", MAIN), ("page.pr", missing_frame)];
    let ids: Vec<_> = compile_with_scene(&files, "main", &HEADER).expect_err("missing frame refused").refusals.iter().map(|r| r.id).collect();
    assert_eq!(ids, ["keyframes.missing_frame"], "missing frame on paragraph font-size: {ids:?}");
}

/// UNIV-8127 (and UNIV-8107 finding 2, UNIV-8108 findings 1 & 2): every keyword
/// look checked and emitted with a template literal never faults the compiler:
/// valid constant templates compile and emit cleanly, invalid constant templates
/// refuse with the keyword refusal, and interpolated templates refuse cleanly
/// with `style.value`.
#[test]
fn every_keyword_look_checks_templates_without_faulting() {
    let cases: &[(&str, &str, &str, &str, &str)] = &[
        // (property, element_prefix, valid_word, invalid_word, expected_invalid_id)
        ("flex-direction", "column", "row", "diagonal", "enum.not_member"),
        ("justify-content", "column", "center", "middle", "enum.not_member"),
        ("align-items", "column", "center", "middle", "enum.not_member"),
        ("align-self", "box", "center", "middle", "enum.not_member"),
        ("border-style", "box border-width=1", "solid", "wavy", "enum.not_member"),
        ("border-top-style", "box border-width=1", "solid", "wavy", "enum.not_member"),
        ("border-right-style", "box border-width=1", "solid", "wavy", "enum.not_member"),
        ("border-bottom-style", "box border-width=1", "solid", "wavy", "enum.not_member"),
        ("border-left-style", "box border-width=1", "solid", "wavy", "enum.not_member"),
        ("font-style", "text \"Hi\"", "italic", "oblique", "enum.not_member"),
        ("text-align", "text \"Hi\"", "center", "justify", "enum.not_member"),
        ("text-decoration", "text \"Hi\"", "underline", "overline", "enum.not_member"),
        ("text-overflow", "text \"Hi\"", "ellipsis", "fade", "enum.not_member"),
        ("white-space", "text \"Hi\"", "nowrap", "pre", "enum.not_member"),
        ("text-transform", "text \"Hi\"", "uppercase", "small-caps", "enum.not_member"),
        ("visibility", "box", "hidden", "collapse", "visibility.collapse"),
        ("overflow", "box", "hidden", "scroll", "overflow.scroll"),
    ];

    let build = |line: &str| -> Result<(), primer_compile::refusals::Refused> {
        let page = format!(
            "\
component Page
  props
    close: action
  state mode = \"x\"

  view
    column
      {line}
      button press=close
        text \"Close\"
"
        );
        compile_with_scene(&[("main.pr", MAIN), ("page.pr", &page)], "main", &HEADER).map(|_| ())
    };

    for &(property, element, valid, invalid, expected_id) in cases {
        // 1. Valid constant template compiles and emits cleanly (zero faults).
        let ok_line = format!("{element} {property}=`{valid}`");
        if let Err(err) = build(&ok_line) {
            panic!("{property} with valid constant template `{valid}` failed: {err:?}");
        }

        // 2. Invalid constant template is refused cleanly (zero faults).
        let bad_line = format!("{element} {property}=`{invalid}`");
        let err = build(&bad_line).expect_err(&format!("{property} with invalid constant template `{invalid}` must refuse"));
        assert!(err.faults.is_empty(), "{property} invalid template faulted: {:?}", err.faults);
        assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), [expected_id], "{property} invalid template: {:?}", err.refusals);

        // 3. Interpolated template is refused cleanly with `style.value` (zero faults).
        let interp_line = format!("{element} {property}=`${{mode}}`");
        let err = build(&interp_line).expect_err(&format!("{property} with interpolated template must refuse"));
        assert!(err.faults.is_empty(), "{property} interpolated template faulted: {:?}", err.faults);
        assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["style.value"], "{property} interpolated template: {:?}", err.refusals);
    }

    // Multi-side `border-style` constant template places onto all four sides and emits cleanly.
    if let Err(err) = build("box border-width=1 border-style=`solid dashed`") {
        panic!("border-style multi-side template failed: {err:?}");
    }

    // Keyed `text-decoration` in `keyframes`: valid template compiles, invalid template
    // and non-text expression refuse cleanly instead of faulting.
    let keyframes_page = |val: &str| {
        format!(
            "\
keyframes deco
  0% text-decoration={val}
  100% text-decoration=\"none\"

component Page
  props
    close: action

  view
    column
      text \"Hi\" animation=\"deco 400ms linear\"
      button press=close
        text \"Close\"
"
        )
    };
    compile_with_scene(&[("main.pr", MAIN), ("page.pr", &keyframes_page("`underline`"))], "main", &HEADER).expect("valid keyframes text-decoration template compiles");
    let bad_kf = compile_with_scene(&[("main.pr", MAIN), ("page.pr", &keyframes_page("`overline`"))], "main", &HEADER).expect_err("invalid keyframes text-decoration template refuses");
    assert!(bad_kf.faults.is_empty(), "{:?}", bad_kf.faults);
    assert_eq!(bad_kf.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["enum.not_member"]);
    let num_kf = compile_with_scene(&[("main.pr", MAIN), ("page.pr", &keyframes_page("(1 + 0)"))], "main", &HEADER).expect_err("numeric keyframes text-decoration refuses");
    assert!(num_kf.faults.is_empty(), "{:?}", num_kf.faults);
    assert_eq!(num_kf.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["style.value"]);
}

/// UNIV-8127 + #9811: keyword templates on a run (and on a paragraph holding
/// runs) check and emit without faulting: `font-style` accepts valid constant
/// templates and refuses invalid or interpolated templates as on a plain text,
/// while `text-transform`, `white-space`, and `text-overflow` stay refused on
/// a run (`run.property`) and work via valid constant templates on the
/// paragraph.
#[test]
fn keyword_templates_on_a_run_and_its_paragraph_check_and_emit_without_faulting() {
    let build = |para_attrs: &str, run_attrs: &str| -> Result<(), primer_compile::refusals::Refused> {
        let page = format!(
            "\
component Page
  props
    close: action
  state mode = \"x\"

  view
    column
      text{para_attrs}
        text \"Start \"
        text \"Bold\"{run_attrs}
      button press=close
        text \"Close\"
"
        );
        compile_with_scene(&[("main.pr", MAIN), ("page.pr", &page)], "main", &HEADER).map(|_| ())
    };

    // Valid constant template on a run's `font-style` compiles and emits cleanly.
    build("", " font-style=`italic`").expect("valid font-style template on run compiles");

    // Invalid constant template and interpolated template on a run's `font-style`
    // refuse cleanly with zero faults, matching a standalone `text`.
    let bad_run = build("", " font-style=`oblique`").expect_err("invalid font-style template on run refuses");
    assert!(bad_run.faults.is_empty(), "{:?}", bad_run.faults);
    assert_eq!(bad_run.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["enum.not_member"]);

    let interp_run = build("", " font-style=`${mode}`").expect_err("interpolated font-style template on run refuses");
    assert!(interp_run.faults.is_empty(), "{:?}", interp_run.faults);
    assert_eq!(interp_run.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["style.value"]);

    // Paragraph-owned keywords stay refused on a run with `run.property`, whether
    // written as constant or interpolated templates (zero faults).
    for attr in [
        " text-transform=`uppercase`",
        " text-transform=`${mode}`",
        " white-space=`nowrap`",
        " white-space=`${mode}`",
        " text-overflow=`ellipsis`",
        " text-overflow=`${mode}`",
    ] {
        let err = build("", attr).expect_err(&format!("{attr} on run must refuse"));
        assert!(err.faults.is_empty(), "{attr} faulted: {:?}", err.faults);
        assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["run.property"], "{attr}: {:?}", err.refusals);
    }

    // Valid constant templates on the paragraph holding runs compile and emit cleanly,
    // and invalid/interpolated templates refuse cleanly with zero faults.
    build(" white-space=`nowrap` text-overflow=`ellipsis` text-transform=`uppercase` text-decoration=`underline`", "")
        .expect("valid keyword templates on paragraph holding runs compile");
    let bad_para = build(" text-overflow=`fade`", "").expect_err("invalid template on paragraph refuses");
    assert!(bad_para.faults.is_empty(), "{:?}", bad_para.faults);
    assert_eq!(bad_para.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["enum.not_member"]);
    let interp_para = build(" text-overflow=`${mode}`", "").expect_err("interpolated template on paragraph refuses");
    assert!(interp_para.faults.is_empty(), "{:?}", interp_para.faults);
    assert_eq!(interp_para.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["style.value"]);
}

/// UNIV-8128 + #9811: `lines=` and `line-clamp=` on a run (and on its
/// paragraph) refuse with `white-space="nowrap" text-overflow="ellipsis"` in
/// both message and fix, and applying that pair on the paragraph compiles and
/// emits cleanly.
#[test]
fn ellipsis_refusal_on_a_run_uses_nowrap_and_ellipsis_wording() {
    let build = |para_attrs: &str, run_attrs: &str| -> Result<(), primer_compile::refusals::Refused> {
        let page = format!(
            "\
component Page
  props
    close: action

  view
    column
      text{para_attrs}
        text \"Welcome to \"
        text \"Stillwater Pro.\"{run_attrs}
      button press=close
        text \"Close\"
"
        );
        compile_with_scene(&[("main.pr", MAIN), ("page.pr", &page)], "main", &HEADER).map(|_| ())
    };

    for (para_attrs, run_attrs) in [("", " lines=2"), ("", " line-clamp=2"), (" lines=2", ""), (" line-clamp=2", "")] {
        let err = build(para_attrs, run_attrs).expect_err("lines/line-clamp must refuse");
        assert!(err.faults.is_empty(), "{:?}", err.faults);
        assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["view.unknown_attribute"]);
        let one = &err.refusals[0];
        assert!(one.message.contains("white-space=\"nowrap\" text-overflow=\"ellipsis\""), "{}", one.message);
        assert!(one.fix.contains("white-space=\"nowrap\" text-overflow=\"ellipsis\""), "{}", one.fix);
    }

    build(" white-space=\"nowrap\" text-overflow=\"ellipsis\"", "")
        .expect("paragraph with white-space=nowrap and text-overflow=ellipsis compiles and emits");
}

/// `:active` writes `pressBackgroundColor` (61111), `pressOpacity` (61112),
/// `pressScale` (61113) and `pressable` (61110) onto `LayoutCssStyle` (leaving
/// omitted keys unset), and compiles across every placement: `box`, `button`,
/// used component, `for` row, command-created `if`/`match` arms, state-chosen
/// styles, and `light-dark()` colors.
#[test]
fn active_pressed_look_lands_in_layout_css_style_records_across_all_placements() {
    let page = "\
theme
  press_tint = \"light-dark(#ddeeff, #112233)\"

shape Plan
  id: string
  name: string

style Full
  background-color=#204080
  :active
    background-color=#102040
    opacity=0.85
    -primer-press-scale=0.97

style OnlyOpacity
  :active
    opacity=0.6

style ClampedScale
  :active
    -primer-press-scale=-0.5

style Plain
  background-color=#335577

style Schemed
  :active
    background-color=\"press_tint\"

component PlanRow
  props
    title: string
    pick: action

  view
    box id=\"row_card\" class=Full press=pick
      text title

component UsedCard
  props
    pick: action

  view
    box id=\"used_card\" class=Full press=pick
      text \"Used\"

component Page
  props
    close: action

  state active = true
  derive plans = [Plan(id=\"a\", name=\"Annual\"), Plan(id=\"m\", name=\"Monthly\")]

  view
    column
      box id=\"box_full\" class=Full press=close
        text \"Box\"
      button id=\"btn_full\" class=Full press=close
        text \"Button\"
      button id=\"btn_bare\" class=OnlyOpacity
        text \"Bare\"
      box id=\"clamped\" class=ClampedScale press=close
        text \"Clamped\"
      box id=\"plain\" class=Plain press=close
        text \"Plain\"
      box id=\"chosen\" class=(active ? Full : Plain) press=close
        text \"Chosen\"
      box id=\"schemed\" class=Schemed press=close
        text \"Schemed\"
      UsedCard(pick=close)
      column
        for plan in plans key=plan.id
          PlanRow(title=plan.name, pick=close)
";
    let (plan, names, scene) = compiled(page);
    let boards = artboards(&scene);
    // Find artboard by one of its named boxes.
    let board_with = |id: &str| {
        boards
            .iter()
            .find(|r| r.objects.iter().any(|(ty, _)| ty == "LayoutComponentBase") && r.objects.iter().enumerate().any(|(at, (ty, _))| ty == "LayoutComponentBase" && r.get(at, "name") == Some(&D::String(id.to_owned()))))
            .unwrap_or_else(|| panic!("no artboard containing {id}"))
    };
    let color_of = |r: &Records, at: usize, name: &str| match r.get(at, name)? {
        D::Color(value) => Some(*value),
        other => panic!("{name} is {other:?}"),
    };

    // 1. Box, button, bare button, clamped scale, plain box on Page.
    let r = board_with("box_full");
    for id in ["box_full", "btn_full"] {
        let css = r.child(r.named(id), "LayoutCssStyleBase");
        assert_eq!(r.unsigned(css, "pressable"), Some(1), "{id} pressable");
        assert_eq!(color_of(r, css, "pressBackgroundColor"), Some(0xff10_2040), "{id} pressBackgroundColor");
        assert_eq!(r.number(css, "pressOpacity"), Some(0.85), "{id} pressOpacity");
        assert_eq!(r.number(css, "pressScale"), Some(0.97), "{id} pressScale");
    }

    // OnlyOpacity sets pressOpacity and pressable, leaving pressBackgroundColor and pressScale unset.
    let bare_css = r.child(r.named("btn_bare"), "LayoutCssStyleBase");
    assert_eq!(r.unsigned(bare_css, "pressable"), Some(1));
    assert_eq!(color_of(r, bare_css, "pressBackgroundColor"), None, "omitted pressBackgroundColor stays unset");
    assert_eq!(r.number(bare_css, "pressOpacity"), Some(0.6));
    assert_eq!(r.number(bare_css, "pressScale"), None, "omitted pressScale stays unset");

    // Clamped `-primer-press-scale=-0.5` is held at 0.01 (strictly > 0).
    let clamped_css = r.child(r.named("clamped"), "LayoutCssStyleBase");
    assert_eq!(r.unsigned(clamped_css, "pressable"), Some(1));
    assert_eq!(r.number(clamped_css, "pressScale"), Some(0.01));
    assert_eq!(r.number(clamped_css, "pressOpacity"), None);

    // Plain box without `:active` writes none of the pressed-look keys; its
    // `press=` alone makes it `pressable`, so the engine reports its taps.
    let plain_css = r.child(r.named("plain"), "LayoutCssStyleBase");
    assert_eq!(r.unsigned(plain_css, "pressable"), Some(1));
    assert_eq!(color_of(r, plain_css, "pressBackgroundColor"), None);
    assert_eq!(r.number(plain_css, "pressOpacity"), None);
    assert_eq!(r.number(plain_css, "pressScale"), None);

    // 2. Used component and `for` row artboards carry the three keys.
    for id in ["used_card", "row_card"] {
        let sub = board_with(id);
        let css = sub.child(sub.named(id), "LayoutCssStyleBase");
        assert_eq!(sub.unsigned(css, "pressable"), Some(1), "{id} pressable");
        assert_eq!(color_of(sub, css, "pressBackgroundColor"), Some(0xff10_2040), "{id} pressBackgroundColor");
        assert_eq!(sub.number(css, "pressOpacity"), Some(0.85), "{id} pressOpacity");
        assert_eq!(sub.number(css, "pressScale"), Some(0.97), "{id} pressScale");
    }

    // 3. State-chosen style and `light-dark()` emit bindings targeting `LayoutCssStyle`'s keys.
    let page_comp = scene
        .addresses
        .components()
        .iter()
        .find(|c| names.object(c.component, "chosen").is_some())
        .expect("Page component addresses");
    let chosen_css = u32::try_from(r.child(r.named("chosen"), "LayoutCssStyleBase")).unwrap();
    let schemed_css = u32::try_from(r.child(r.named("schemed"), "LayoutCssStyleBase")).unwrap();
    let binding_targets = |id: &str, key: &str| -> Vec<(u32, u16, ValueKind)> {
        let obj = names.object(page_comp.component, id).expect(id);
        let key_id = plan.tables().strings.iter().position(|s| s == key).map(|i| primer_plan::StrId(u32::try_from(i).unwrap())).expect(key);
        page_comp
            .properties()
            .iter()
            .filter(|p| p.object == obj && p.key == key_id)
            .flat_map(|p| p.targets.iter().map(|t| (t.local_id, t.property, t.kind)))
            .collect()
    };
    assert_eq!(binding_targets("chosen", "active-background-color"), [(chosen_css, 61111, ValueKind::Color)]);
    assert_eq!(binding_targets("chosen", "active-opacity"), [(chosen_css, 61112, ValueKind::Number)]);
    assert_eq!(binding_targets("chosen", "active-press-scale"), [(chosen_css, 61113, ValueKind::Number)]);
    assert_eq!(binding_targets("schemed", "active-background-color"), [(schemed_css, 61111, ValueKind::Color)]);

    // 4. Command-created `if` and `match` arms (inside a display component with
    // no bound state machine) carry `:active` keys in `EngineValue` constants.
    let created_page = "\
style ActiveBtn
  background-color=#204080
  :active
    background-color=#102040
    opacity=0.8
    -primer-press-scale=0.95

component Page
  props
    close: action

  view
    column
      Tile

component Tile
  state show = true
  state note: option<string> = some(\"a\")

  view
    column
      box id=\"holder\"
        text \"Fixed\" id=\"fixed\"
        if show
          button id=\"if_btn\" class=ActiveBtn
            text \"If\"
        match note
          case some(v)
            button id=\"match_btn\" class=ActiveBtn
              text v
          case none
            button id=\"match_none\" class=ActiveBtn
              text \"B\"
";
    let (created_plan, _, _) = compiled(created_page);
    let t = created_plan.tables();
    let tile_id = t.components.iter().enumerate().find(|(_, c)| t.string(c.name) == Some("Tile")).map(|(i, _)| primer_plan::ComponentId(u32::try_from(i).unwrap())).expect("Tile");
    let regions = t.regions_of(tile_id).expect("regions");
    assert_eq!(regions.len(), 2, "if and match regions");
    let start = t.components[tile_id.0 as usize].regions.start;
    let mut created_arms = 0usize;
    for offset in 0..regions.len() {
        let region_id = primer_plan::RegionId(start + u32::try_from(offset).unwrap());
        for arm in t.arms_of(region_id).expect("arms") {
            assert_eq!(arm.route, primer_plan::ArmRoute::Created, "arm {offset} takes command route");
            created_arms += 1;
        }
    }
    assert_eq!(created_arms, 3, "1 if arm + 2 match arms on command route");
    // Each created arm's LayoutCssStyle object carries pressable=1 and all three pressed-look keys.
    let mut matched_css = 0usize;
    for (index, element) in t.elements.iter().enumerate() {
        if element.component != tile_id || !matches!(element.at, primer_plan::ElementAt::Arm(_)) {
            continue;
        }
        let eid = primer_plan::ElementId(u32::try_from(index).unwrap());
        for (oi, obj) in t.element_objects_of(eid).expect("objects").iter().enumerate() {
            if obj.kind == 61000 {
                let oid = element.objects.start + u32::try_from(oi).unwrap();
                let constants = t.constants_of(oid).expect("constants");
                let has_const = |key: u16, want: primer_plan::EngineValue| constants.iter().any(|c| c.property == key && c.value == want);
                assert!(has_const(61110, primer_plan::EngineValue::Unsigned(1)), "created arm pressable=1: {constants:?}");
                assert!(has_const(61111, primer_plan::EngineValue::Color(0xff10_2040)), "created arm pressBackgroundColor: {constants:?}");
                assert!(has_const(61112, primer_plan::EngineValue::Number(0.8)), "created arm pressOpacity: {constants:?}");
                assert!(has_const(61113, primer_plan::EngineValue::Number(0.95)), "created arm pressScale: {constants:?}");
                matched_css += 1;
            }
        }
    }
    assert_eq!(matched_css, 3, "every created arm button carries its pressed-look keys");
}

/// When `class=` chooses between styles and only some set `:active`
/// `background-color`, an unset branch presses to the background it rests
/// with, including its `:checked` and `:disabled` parts (UNIV-8194 P2).
#[test]
fn active_chosen_class_without_active_preserves_resting_state_parts() {
    let page = "\
style Active
  background-color=#204080
  :active
    background-color=#cc2211

style Plain
  background-color=#0000ff
  :checked
    background-color=#00ff00

style PlainDisabled
  background-color=#0000ff
  :checked
    background-color=#00ff00
  :disabled
    background-color=#888888

component RadioProbe
  props
    armed: boolean
    selected: boolean
    locked: boolean
    pick: action

  view
    row role=\"radiogroup\" label=\"Plan\"
      button id=\"radio_dyn\" role=\"radio\" checked=selected press=pick class=(armed ? Active : Plain)
        text \"Dynamic\"
      button id=\"radio_checked\" role=\"radio\" checked=true press=pick class=(armed ? Active : Plain)
        text \"Checked\"
      button id=\"radio_disabled\" role=\"radio\" checked=selected disabled=locked press=pick class=(armed ? Active : PlainDisabled)
        text \"Disabled\"
      button id=\"radio_static_disabled\" role=\"radio\" checked=true disabled=true press=pick class=(armed ? Active : PlainDisabled)
        text \"StaticDisabled\"

component Page
  props
    close: action

  state armed = false
  state selected = true
  state locked = false

  view
    column
      RadioProbe(armed=armed, selected=selected, locked=locked, pick=close)
";
    let (plan, names, scene) = compiled(page);
    let t = plan.tables();
    let probe_id = t
        .components
        .iter()
        .enumerate()
        .find(|(_, c)| t.string(c.name) == Some("RadioProbe"))
        .map(|(i, _)| primer_plan::ComponentId(u32::try_from(i).unwrap()))
        .expect("RadioProbe");

    // Every radio's `active-background-color` binding targets its LayoutCssStyle pressBackgroundColor key.
    let probe_addr = scene
        .addresses
        .components()
        .iter()
        .find(|c| c.component == probe_id)
        .expect("RadioProbe addresses");
    let boards = artboards(&scene);
    let r = boards
        .iter()
        .find(|r| r.objects.iter().enumerate().any(|(at, (ty, _))| ty == "LayoutComponentBase" && r.get(at, "name") == Some(&D::String("radio_dyn".to_owned()))))
        .expect("RadioProbe artboard");
    let active_bg_key = t
        .strings
        .iter()
        .position(|s| s == "active-background-color")
        .map(|i| primer_plan::StrId(u32::try_from(i).unwrap()))
        .expect("active-background-color key");
    for id in ["radio_dyn", "radio_checked", "radio_disabled", "radio_static_disabled"] {
        let obj = names.object(probe_id, id).expect(id);
        let css = u32::try_from(r.child(r.named(id), "LayoutCssStyleBase")).unwrap();
        let targets: Vec<_> = probe_addr
            .properties()
            .iter()
            .filter(|p| p.object == obj && p.key == active_bg_key)
            .flat_map(|p| p.targets.iter().map(|t| (t.local_id, t.property, t.kind)))
            .collect();
        assert_eq!(targets, [(css, 61111, ValueKind::Color)], "{id} active-background-color target");
    }

    let pressed_bg = |armed: bool, selected: bool, locked: bool, id: &str| -> String {
        let props = [
            (0, primer_plan::Value::Bool(armed)),
            (1, primer_plan::Value::Bool(selected)),
            (2, primer_plan::Value::Bool(locked)),
        ];
        let (_, _, writes) = nux_machine::component_view(&plan, probe_id, &props, &[], nux_machine::Environment::default(), nux_machine::Place::default()).expect("component_view");
        let obj = names.object(probe_id, id).expect(id);
        writes
            .into_iter()
            .find_map(|write| match write {
                nux_machine::Write::Set { object, key, value, .. } if object == obj && key == active_bg_key => match &value {
                    primer_plan::Value::Text(color) => Some(color.clone()),
                    other => panic!("expected color text for {id}, got {other:?}"),
                },
                _ => None,
            })
            .unwrap_or_else(|| panic!("no active-background-color write for {id} with armed={armed} selected={selected} locked={locked}"))
    };

    // Plain branch follows `:checked` dynamically (green while checked, blue while not).
    assert_eq!(pressed_bg(false, true, false, "radio_dyn"), "#00ff00");
    assert_eq!(pressed_bg(false, false, false, "radio_dyn"), "#0000ff");
    assert_eq!(pressed_bg(true, true, false, "radio_dyn"), "#cc2211");
    assert_eq!(pressed_bg(true, false, false, "radio_dyn"), "#cc2211");

    // Static `checked=true` on Plain rests green and presses green.
    assert_eq!(pressed_bg(false, false, false, "radio_checked"), "#00ff00");
    assert_eq!(pressed_bg(true, false, false, "radio_checked"), "#cc2211");

    // `:disabled` wins over `:checked` on the PlainDisabled branch, while Active keeps `:active`.
    assert_eq!(pressed_bg(false, true, true, "radio_disabled"), "#888888");
    assert_eq!(pressed_bg(false, false, true, "radio_disabled"), "#888888");
    assert_eq!(pressed_bg(false, true, false, "radio_disabled"), "#00ff00");
    assert_eq!(pressed_bg(false, false, false, "radio_disabled"), "#0000ff");
    assert_eq!(pressed_bg(true, true, true, "radio_disabled"), "#cc2211");
    assert_eq!(pressed_bg(true, false, false, "radio_disabled"), "#cc2211");

    // Static `checked=true disabled=true` presses to the `:disabled` color on PlainDisabled.
    assert_eq!(pressed_bg(false, false, false, "radio_static_disabled"), "#888888");
    assert_eq!(pressed_bg(true, false, false, "radio_static_disabled"), "#cc2211");
}

#[test]
fn css_filter_and_backdrop_filter_emit_box_filter_records_transitions_and_refusals() {
    let page = "\
component Page
  props
    close: action

  state frosted = true

  view
    column id=\"page\"
      box id=\"fx\" width=200 height=120 filter=\"blur(8px) brightness(110%) contrast(1.05) saturate(1.2) grayscale(25%) hue-rotate(30deg) sepia(10%) invert(5%) drop-shadow(0 6px 12px #00000040)\" backdrop-filter=\"blur(20px) saturate(180%) brightness(1.05) contrast(95%)\"
      box id=\"dyn\" width=200 height=120 backdrop-filter=(frosted ? \"blur(16px) saturate(160%)\" : \"none\") transition=\"backdrop-filter 250ms ease\"
      box id=\"plain\" width=200 height=120 filter=\"none\" backdrop-filter=\"none\"
";
    let (plan, names, scene) = compiled(page);
    let r = Records::of(&scene);

    let fx = r.child(r.named("fx"), "BoxFilterBase");
    assert_eq!(r.number(fx, "filterBlur"), Some(8.0));
    assert_eq!(r.number(fx, "filterBrightness"), Some(1.1));
    assert_eq!(r.number(fx, "filterContrast"), Some(1.05));
    assert_eq!(r.number(fx, "filterSaturate"), Some(1.2));
    assert_eq!(r.number(fx, "filterGrayscale"), Some(0.25));
    assert_eq!(r.number(fx, "filterHueRotate"), Some(30.0));
    assert_eq!(r.number(fx, "filterSepia"), Some(0.1));
    assert_eq!(r.number(fx, "filterInvert"), Some(0.05));
    assert_eq!(r.number(fx, "filterDropShadowOffsetX"), Some(0.0));
    assert_eq!(r.number(fx, "filterDropShadowOffsetY"), Some(6.0));
    assert_eq!(r.number(fx, "filterDropShadowBlur"), Some(12.0));
    assert_eq!(r.get(fx, "filterDropShadowColor"), Some(&D::Color(0x4000_0000)));
    assert_eq!(r.number(fx, "backdropBlur"), Some(20.0));
    assert_eq!(r.number(fx, "backdropBrightness"), Some(1.05));
    assert_eq!(r.number(fx, "backdropContrast"), Some(0.95));
    assert_eq!(r.number(fx, "backdropSaturate"), Some(1.8));

    // Identity `"none"` filters emit zero BoxFilterBase records.
    let plain = r.named("plain");
    assert!(
        r.children(plain, "BoxFilterBase").is_empty(),
        "identity filter=\"none\" backdrop-filter=\"none\" must emit zero BoxFilterBase records"
    );

    // Dynamic backdrop-filter binds all four backdrop FilterPart properties and creates transitions.
    let bound = written_by_machine(&plan, &names, &scene, "dyn");
    let bf_bound = bound.iter().find(|(k, _)| k == "backdrop-filter").expect("reactive backdrop-filter binding");
    assert_eq!(bf_bound.1.len(), 4);
}

#[test]
fn input_keyboard_attributes_and_keyboard_env_insets_compile_into_plan() {
    let page = "\
component Page
  props
    close: action

  state code = \"\"

  action edit(text: string)
    code = text

  view
    column width=\"100%\" height=\"100%\" padding-bottom=\"calc(env(bottom-inset) + 16)\" margin-bottom=\"env(keyboard-inset-height)\"
      input id=\"otp\" value=code change=edit label=\"Code\" type=\"tel\" autofocus=true autocomplete=\"one-time-code\" return-key=\"done\" maxlength=6
";
    let (plan, names, scene) = compiled(page);
    let component = scene.addresses.components()[0].component;
    let otp = names.object(component, "otp").unwrap();
    let island = plan.tables().islands.iter().find(|r| r.object == otp).expect("otp island");
    assert_eq!(island.input_kind, primer_plan::field::InputKind::Tel.number());
    assert_eq!(island.maxlength, 6);
    assert!(island.autofocus);
    assert_eq!(island.autocomplete, primer_plan::field::InputAutocomplete::OneTimeCode.number());
    assert_eq!(island.return_key, primer_plan::field::InputReturnKey::Done.number());
    assert!(
        plan.tables().code.contains(&primer_plan::Instr::Env(primer_plan::EnvField::BottomInset)),
        "expected EnvField::BottomInset in compiled bytecode"
    );
    assert!(
        plan.tables().code.contains(&primer_plan::Instr::Env(primer_plan::EnvField::KeyboardInsetHeight)),
        "expected EnvField::KeyboardInsetHeight in compiled bytecode"
    );
}
