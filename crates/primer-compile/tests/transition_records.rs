//! The engine's records of `transition=`, read back from the file the
//! compiler writes: one Nuxie `PropertyTransition` under each record a
//! covered key the machine writes lands in, naming that record's property,
//! its duration and delay in seconds, its curve as an interpolator record
//! of its own, and whether it lands under reduced motion.
//!
//! Oracle: CSS Transitions 1 (the first time is the duration and the
//! second the delay; a transition with no curve eases along `ease`, which
//! is `cubic-bezier(0.25, 0.1, 0.25, 1)`; `ease-out` is `cubic-bezier(0,
//! 0, 0.58, 1)`; the last transition naming a property wins; `all` covers
//! every property that eases), the engine's record (type 60005; seconds;
//! no curve eases linearly), and the compiler's Reduce Motion table
//! (`words::EASED`: what moves or resizes lands, opacity and color ease).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_compile::engine_keys::{property_symbol_for_key, type_symbol_for_key};
use primer_compile::{Header, compile_with_scene};
use primer_plan::{EngineValue, Plan};

const HEADER: Header<'static> = Header { app: "app", experience: "x", version: 1 };

/// A root that presents `Page` from `page.pr`.
const MAIN: &str = "use Page from \"page\"\n\nroutes nav\n  page \"/\"\n\nevent client opened()\n\ncomponent App\n  on opened\n    open\n\n  action open\n    nav = push(nav, path(\"page\"))\n\n  action close\n    exit\n\n  view\n    for e in stack(nav) key=e.id\n      Page(close=close)  presentation=\"cover\"\n";

/// `above`, then a page whose plan button, with `own` written on it, is
/// chosen with a tap.
fn page(above: &str, own: &str) -> String {
    format!(
        "{above}\ncomponent Page\n  props\n    close: action\n  state chosen = false\n\n  action choose\n    chosen = not chosen\n\n  view\n    column padding=24 gap=12\n      button press=choose {own}\n        text \"Yearly\"\n      button press=close\n        text \"Close\"\n"
    )
}

fn plan(page: &str) -> Plan {
    let files = [("main.pr", MAIN), ("page.pr", page)];
    compile_with_scene(&files, "main", &HEADER)
        .map(|(plan, _, _)| plan)
        .unwrap_or_else(|refused| panic!("{}\n{:?}\n{page}", refused.text(&files), refused.faults))
}

/// One component's command-route element records: each record's type, optional
/// element-local parent shifted to flat index, and properties by engine name.
struct Board {
    objects: Vec<(String, Option<usize>, Vec<(String, EngineValue)>)>,
}

/// A transition record as read back.
#[derive(Debug, PartialEq)]
struct Transition {
    /// The type of the record it eases.
    parent: String,
    /// The engine's name for the property it eases.
    property: String,
    duration: f64,
    delay: f64,
    /// Its curve record's type and numbers, by their names; none eases
    /// linearly.
    curve: Option<(String, Vec<(String, f64)>)>,
    reducible: bool,
}

impl Board {
    /// The element records of the component named `name` (or all components
    /// when `name` is `None`).
    fn of(plan: &Plan, name: &str) -> Board {
        let t = plan.tables();
        let comp_id = (0..t.components.len())
            .find(|&i| t.string(t.components[i].name) == Some(name))
            .map(|i| primer_plan::ComponentId(i as u32))
            .unwrap_or_else(|| panic!("no component {name}"));
        let mut objects = Vec::new();
        for (ei, el) in t.elements.iter().enumerate() {
            if el.component != comp_id {
                continue;
            }
            let base = objects.len();
            let objs = t.element_objects_of(primer_plan::ElementId(ei as u32)).expect("objects");
            for (pos, obj) in objs.iter().enumerate() {
                let row = el.objects.start + pos as u32;
                let props = t
                    .constants_of(row)
                    .expect("constants")
                    .iter()
                    .map(|c| {
                        let val = match c.value {
                            EngineValue::Object(local) => EngineValue::Object((base + local as usize) as u32),
                            ref other => other.clone(),
                        };
                        (property_symbol_for_key(c.property).unwrap_or_default().to_owned(), val)
                    })
                    .collect();
                let parent = obj.parent.map(|p| base + p as usize);
                objects.push((type_symbol_for_key(obj.kind).unwrap_or_default().to_owned(), parent, props));
            }
        }
        Board { objects }
    }

    fn get(&self, at: usize, name: &str) -> Option<&EngineValue> {
        let short = |symbol: &str| symbol.split("::").nth(1).and_then(|key| key.strip_suffix("PropertyKey")).map(str::to_owned);
        self.objects[at].2.iter().find(|(symbol, _)| short(symbol).as_deref() == Some(name)).map(|(_, value)| value)
    }

    fn number(&self, at: usize, name: &str) -> Option<f64> {
        match self.get(at, name)? {
            EngineValue::Unsigned(value) => Some(f64::from(*value)),
            EngineValue::Number(value) => Some(f64::from(*value)),
            EngineValue::Bool(value) => Some(f64::from(u8::from(*value))),
            EngineValue::Object(value) => Some(f64::from(*value)),
            other => panic!("{name} is {other:?}"),
        }
    }

    /// Each transition record, in the order the component's elements hold them.
    fn transitions(&self) -> Vec<Transition> {
        let rounded = |number: f64| (number * 10_000.0).round() / 10_000.0;
        (0..self.objects.len())
            .filter(|at| self.objects[*at].0 == "PropertyTransitionBase")
            .map(|at| {
                let parent = self.objects[at].1.expect("a parent");
                let key = self.number(at, "propertyKey").expect("a property") as u16;
                let property = property_symbol_for_key(key).unwrap_or_default();
                let curve = self.number(at, "interpolatorId").map(|id| {
                    let id = id as usize;
                    let numbers = self.objects[id].2.iter().map(|(symbol, value)| {
                        let name = symbol.split("::").nth(1).and_then(|key| key.strip_suffix("PropertyKey")).unwrap_or_default().to_owned();
                        let number = match value {
                            EngineValue::Number(value) => f64::from(*value),
                            other => panic!("a curve's {name} is {other:?}"),
                        };
                        (name, rounded(number))
                    });
                    (self.objects[id].0.clone(), numbers.collect())
                });
                Transition {
                    parent: self.objects[parent].0.clone(),
                    property: property.split("::").nth(1).and_then(|key| key.strip_suffix("PropertyKey")).unwrap_or_default().to_owned(),
                    duration: rounded(self.number(at, "duration").unwrap_or(0.0)),
                    delay: rounded(self.number(at, "delay").unwrap_or(0.0)),
                    curve,
                    reducible: self.number(at, "reducible").unwrap_or(0.0) != 0.0,
                }
            })
            .collect()
    }
}

fn transitions(above: &str, own: &str) -> Vec<Transition> {
    Board::of(&plan(&page(above, own)), "Page").transitions()
}

fn cubic(x1: f64, y1: f64, x2: f64, y2: f64) -> Option<(String, Vec<(String, f64)>)> {
    let numbers = [("x1", x1), ("y1", y1), ("x2", x2), ("y2", y2)].map(|(name, number)| (name.to_owned(), number));
    Some(("CubicEaseInterpolatorBase".to_owned(), numbers.to_vec()))
}

fn spring(numbers: &[(&str, f64)]) -> Option<(String, Vec<(String, f64)>)> {
    Some(("SpringInterpolatorBase".to_owned(), numbers.iter().map(|(name, number)| ((*name).to_owned(), *number)).collect()))
}

/// An opacity the machine writes eases as written: one record under the
/// box, its curve `ease-out`'s, and it eases under reduced motion too.
#[test]
fn an_opacity_the_view_changes_eases_along_its_curve() {
    let found = transitions("", "opacity=(chosen ? 1 : 0.6) transition=\"opacity 200ms ease-out\"");
    assert_eq!(
        found,
        vec![Transition { parent: "LayoutComponentBase".to_owned(), property: "opacity".to_owned(), duration: 0.2, delay: 0.0, curve: cubic(0.0, 0.0, 0.58, 1.0), reducible: false }]
    );
}

/// With no curve a transition eases along `ease`; its second time is its
/// delay; a width, which resizes, lands under reduced motion; and
/// `linear` names no curve record.
#[test]
fn a_width_waits_its_delay_and_lands_under_reduced_motion() {
    let found = transitions("", "width=(chosen ? 240 : 200) transition=\"width 300ms 50ms\"");
    assert!(!found.is_empty(), "a width the machine writes has a record");
    for one in &found {
        assert_eq!((one.duration, one.delay, one.reducible), (0.3, 0.05, true), "{one:?}");
        assert_eq!(one.curve, cubic(0.25, 0.1, 0.25, 1.0), "{one:?}");
        assert!(one.property.starts_with("width"), "{one:?}");
    }
    let linear = transitions("", "width=(chosen ? 240 : 200) transition=\"width 300ms linear\"");
    assert!(!linear.is_empty() && linear.iter().all(|one| one.curve.is_none()), "{linear:?}");
}

/// `-primer-spring` of one number is a spring of that bounce over the
/// duration written; of three, a spring of that stiffness, damping and
/// mass, with no duration of its own.
#[test]
fn a_spring_is_its_own_curve_record() {
    let bounce = transitions("", "scale=(chosen ? 1.04 : 1) transition=\"scale 400ms -primer-spring(0.3)\"");
    assert!(!bounce.is_empty(), "a scale the machine writes has a record");
    for one in &bounce {
        assert_eq!((one.duration, one.reducible), (0.4, true), "{one:?}");
        assert_eq!(one.curve, spring(&[("bounce", 0.3)]), "{one:?}");
    }
    let physics = transitions("", "opacity=(chosen ? 1 : 0.6) transition=\"opacity -primer-spring(170, 26, 1)\"");
    assert_eq!(physics.len(), 1, "{physics:?}");
    assert_eq!(physics[0].duration, 0.0);
    assert_eq!(physics[0].curve, spring(&[("stiffness", 170.0), ("damping", 26.0), ("mass", 1.0)]));
}

/// A transition covers only what it names, and only what the machine
/// writes: a value written out never changes, so it has none. `all`
/// covers every key that eases; the last transition naming a property
/// wins, as CSS's does.
#[test]
fn a_transition_covers_what_it_names_and_the_last_wins() {
    let named = transitions("", "opacity=(chosen ? 1 : 0.6) background-color=(chosen ? #2f7d63 : #ffffff) transition=\"opacity 200ms\"");
    assert_eq!(named.iter().map(|one| one.property.as_str()).collect::<Vec<_>>(), ["opacity"]);
    let fixed = transitions("", "opacity=0.6 transition=\"opacity 200ms\"");
    assert!(fixed.is_empty(), "{fixed:?}");
    let all = transitions("", "opacity=(chosen ? 1 : 0.6) background-color=(chosen ? #2f7d63 : #ffffff) transition=\"all 250ms\"");
    let properties: Vec<&str> = all.iter().map(|one| one.property.as_str()).collect();
    assert!(properties.contains(&"opacity") && properties.contains(&"colorValue"), "{all:?}");
    assert!(all.iter().all(|one| one.duration == 0.25 && !one.reducible), "{all:?}");
    let last = transitions("", "opacity=(chosen ? 1 : 0.6) transition=\"opacity 100ms, opacity 300ms\"");
    assert_eq!(last.iter().map(|one| one.duration).collect::<Vec<_>>(), [0.3]);
}

/// A use's `transition` eases where it is placed: the keys it gives, which
/// land in its placed root's `PropertyTransitionBase` via `site_constants`.
#[test]
fn a_use_eases_where_it_is_placed() {
    let page = "component Card\n  view\n    column padding=12\n      text \"Pro\"\n\ncomponent Page\n  props\n    close: action\n  state chosen = false\n\n  action choose\n    chosen = not chosen\n\n  view\n    column padding=24 gap=12\n      Card  width=(chosen ? 240 : 200) transition=\"width 300ms ease-in-out\"\n      button press=choose\n        text \"Choose\"\n      button press=close\n        text \"Close\"\n";
    let compiled = plan(page);
    let mut board = Board::of(&compiled, "Card");
    let t = compiled.tables();
    let card_id = (0..t.components.len())
        .find(|&i| t.string(t.components[i].name) == Some("Card"))
        .map(|i| primer_plan::ComponentId(i as u32))
        .expect("Card");
    // Overlay per-placement site_constants onto Card's root element objects.
    for arm in &t.arms {
        if matches!(arm.shows, primer_plan::Shows::Component { component, .. } if component == card_id) {
            let start = arm.site.start as usize;
            let len = arm.site.len as usize;
            for sc in &t.site_constants[start..start + len] {
                let sym = property_symbol_for_key(sc.property).unwrap_or_default().to_owned();
                let props = &mut board.objects[sc.position as usize].2;
                if let Some(existing) = props.iter_mut().find(|(s, _)| s == &sym) {
                    existing.1 = sc.value.clone();
                } else {
                    props.push((sym, sc.value.clone()));
                }
            }
        }
    }
    let found = board.transitions();
    assert!(!found.is_empty(), "a width the machine writes has a record");
    for one in &found {
        assert_eq!(one.parent, "LayoutCssStyleBase", "{one:?}");
        assert!(one.property.starts_with("width"), "{one:?}");
        assert_eq!((one.duration, one.reducible), (0.3, true), "{one:?}");
        assert_eq!(one.curve, cubic(0.42, 0.0, 0.58, 1.0), "{one:?}");
    }
}

/// A style's `transition` eases what the element's chosen style changes,
/// a `:checked` part's border among it.
#[test]
fn a_style_transition_eases_its_chosen_look() {
    let styles = "style Plan\n  padding=16 border-width=1 border-color=#d1d5db background-color=#ffffff transition=\"border-color 200ms, background-color 200ms\"\n\nstyle Chosen from Plan\n  border-width=2 border-color=#2f7d63 background-color=#eef8f3\n";
    let found = transitions(styles, "class=(chosen ? Chosen : Plan)");
    let colors = found.iter().filter(|one| one.property == "colorValue").count();
    assert_eq!(colors, 2, "the border's color and the background's: {found:?}");
    assert!(found.iter().all(|one| one.duration == 0.2 && !one.reducible), "{found:?}");
}

/// The transitions of a page whose view is `view`, each line indented as
/// the view's first level.
fn viewed(view: &str) -> Vec<Transition> {
    let page = format!("component Page\n  props\n    close: action\n  state chosen = false\n\n  action choose\n    chosen = not chosen\n\n  view\n{view}");
    Board::of(&plan(&page), "Page").transitions()
}

/// The durations of the transitions of `property`, in order.
fn durations(found: &[Transition], property: &str) -> Vec<f64> {
    found.iter().filter(|one| one.property == property).map(|one| one.duration).collect()
}

/// A text with no size of its own shares the address of the view's first
/// such text, the person's text size, which the machine writes. Each text
/// eases its size by its own `transition`: the first one's does not reach
/// the texts after it, and a later one's eases its own size.
#[test]
fn each_text_eases_its_own_size_by_its_own_transition() {
    let first = "    column padding=24 gap=12\n      button press=choose\n        text \"Yearly\" opacity=(chosen ? 1 : 0.6) transition=\"all 300ms\"\n";
    let alone = viewed(&format!("{first}      button press=close\n        text \"Close\"\n"));
    let beside = viewed(&format!("{first}      button press=close\n        text \"Close\"\n      text \"Done\"\n"));
    assert!(!durations(&alone, "fontSize").is_empty(), "the first text eases its size: {alone:?}");
    assert_eq!(durations(&beside, "fontSize"), durations(&alone, "fontSize"), "a text with no transition gets none: {beside:?}");

    let later = viewed("    column padding=24 gap=12\n      button press=choose\n        text \"Yearly\" opacity=(chosen ? 1 : 0.6)\n      button press=close\n        text \"Close\" transition=\"font-size 300ms\"\n");
    assert!(!durations(&later, "fontSize").is_empty(), "a later text eases its own size: {later:?}");
    assert!(later.iter().all(|one| one.duration == 0.3), "{later:?}");
}

/// A text that takes its color from an element above eases by its own
/// `transition` when it names the color, and else as the color above
/// eases, as CSS's inherited color shows each value of the parent's
/// transition. CSS Transitions 1, 3: a transition is the element's own.
#[test]
fn a_followed_color_eases_by_the_text_s_own_transition() {
    let own = viewed("    column padding=24 gap=12 color=(chosen ? #2f7d63 : #1d1d1f)\n      button press=choose\n        text \"Yearly\" transition=\"color 200ms ease-out\"\n      button press=close\n        text \"Close\"\n");
    // One text's color records, each eased by the text's own transition.
    let one_text = durations(&own, "colorValue");
    assert!(!one_text.is_empty() && one_text.iter().all(|duration| *duration == 0.2), "only the text with a transition eases: {own:?}");
    let none = viewed("    column padding=24 gap=12 color=(chosen ? #2f7d63 : #1d1d1f)\n      button press=choose\n        text \"Yearly\"\n      button press=close\n        text \"Close\"\n");
    assert!(durations(&none, "colorValue").is_empty(), "no transition, no record: {none:?}");

    let both = viewed("    column padding=24 gap=12 color=(chosen ? #2f7d63 : #1d1d1f) transition=\"color 200ms\"\n      button press=choose\n        text \"Yearly\" transition=\"color 600ms\"\n      button press=close\n        text \"Close\"\n");
    let found = durations(&both, "colorValue");
    assert_eq!(found.iter().filter(|duration| **duration == 0.6).count(), one_text.len(), "the text's own wins over the color above: {both:?}");
    assert!(found.contains(&0.2), "a text with none follows the color above: {both:?}");
}

/// `flex` eases its grow, the one part of it with values between two,
/// under `all`, `flex` or `flex-grow`; its shrink and basis land at once.
#[test]
fn a_flex_eases_its_grow() {
    for written in ["all 300ms", "flex 300ms", "flex-grow 300ms"] {
        let found = transitions("", &format!("flex=(chosen ? 2 : 1) transition=\"{written}\""));
        assert_eq!(durations(&found, "flexGrow"), [0.3], "`{written}`: {found:?}");
        assert!(found.iter().all(|one| one.property == "flexGrow" && one.reducible), "`{written}`: {found:?}");
    }
}

/// A transition naming `flex` covers each of its longhands an element
/// writes, as a shorthand stands for its longhands in CSS Transitions 1
/// (2.1), and the last transition covering one wins.
#[test]
fn a_flex_transition_covers_its_longhands() {
    let grow = transitions("", "flex-grow=(chosen ? 2 : 1) transition=\"flex 300ms\"");
    assert_eq!(durations(&grow, "flexGrow"), [0.3], "{grow:?}");
    let shrink = transitions("", "flex-shrink=(chosen ? 2 : 1) transition=\"flex 300ms\"");
    assert_eq!(durations(&shrink, "flexShrink"), [0.3], "{shrink:?}");
    let basis = transitions("", "flex-basis=(chosen ? 200 : 100) transition=\"flex 300ms\"");
    assert!(!basis.is_empty() && basis.iter().all(|one| one.property.starts_with("flexBasis") && one.duration == 0.3), "{basis:?}");
    let last = transitions("", "flex-grow=(chosen ? 2 : 1) transition=\"flex-grow 200ms, flex 500ms\"");
    assert_eq!(durations(&last, "flexGrow"), [0.5], "the later `flex` wins: {last:?}");
}

/// A long list of transitions eases as its last covering one says, and
/// costs no more than one transition for each property it names: the
/// checker keeps only the last of each name. Here 10,000 transitions of
/// `opacity`, then one of `all` and one more of `opacity`, ease an opacity
/// by the last and a width by `all`, for each of many elements.
#[test]
fn a_long_list_keeps_the_last_of_each_property() {
    let list = format!("{}all 500ms, opacity 200ms", "opacity 1ms, ".repeat(10_000));
    let found = transitions("", &format!("opacity=(chosen ? 1 : 0.6) width=(chosen ? 240 : 200) transition=\"{list}\""));
    assert_eq!(durations(&found, "opacity"), [0.2], "{found:?}");
    assert!(found.iter().filter(|one| one.property.starts_with("width")).all(|one| one.duration == 0.5), "{found:?}");
    assert!(found.iter().any(|one| one.property.starts_with("width")), "{found:?}");

    // A shorthand and a longhand in one list, each written twice, in
    // either order: the last entry covering the longhand wins.
    let rows = [
        ("opacity", "opacity 100ms, all 300ms, opacity 200ms, all 500ms", "opacity", 0.5),
        ("opacity", "all 300ms, opacity 100ms, all 500ms, opacity 200ms", "opacity", 0.2),
        ("flex-grow", "flex-grow 100ms, flex 300ms, flex-grow 200ms, flex 500ms", "flexGrow", 0.5),
        ("flex-grow", "flex 300ms, flex-grow 100ms, flex 500ms, flex-grow 200ms", "flexGrow", 0.2),
        ("flex", "flex-grow 100ms, flex 300ms, flex-grow 200ms", "flexGrow", 0.2),
        ("flex", "flex 300ms, flex-grow 100ms, flex 500ms", "flexGrow", 0.5),
    ];
    for (bound, list, property, last) in rows {
        let value = if bound == "opacity" { "(chosen ? 1 : 0.6)" } else { "(chosen ? 2 : 1)" };
        let found = transitions("", &format!("{bound}={value} transition=\"{list}\""));
        assert_eq!(durations(&found, property), [last], "`{bound}` under `{list}`: {found:?}");
    }
}

/// A time too long for a number holds at the longest there is, and a
/// spring's stiffness too small for the record holds at the least above 0
/// it holds: neither is infinite nor 0, which the engine reads as no
/// spring.
#[test]
fn a_time_or_a_spring_past_what_a_number_holds_is_held() {
    let long = format!("1{}s", "0".repeat(306));
    let found = transitions("", &format!("opacity=(chosen ? 1 : 0.6) transition=\"opacity {long}\""));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].duration.is_finite() && found[0].duration >= f64::from(f32::MAX) * 0.99, "{found:?}");

    let small = format!("0.{}1", "0".repeat(45));
    let page = page("", &format!("opacity=(chosen ? 1 : 0.6) transition=\"opacity -primer-spring({small}, 26, 1)\""));
    let board = Board::of(&plan(&page), "Page");
    let at = (0..board.objects.len()).find(|at| board.objects[*at].0 == "SpringInterpolatorBase").expect("a spring record");
    assert_eq!(board.number(at, "stiffness"), Some(f64::from(f32::MIN_POSITIVE)));
}

/// A layout length whose values can take two units (points and percent) or
/// `auto` writes no transition record, so it lands at once without dipping
/// to 0; one whose values all share one unit still eases, and
/// `border-radius` eases across units because the engine sums its points
/// and percent parts like `calc()`.
#[test]
fn a_length_that_changes_unit_or_auto_lands_at_once() {
    let mixed_styles = "style Fixed\n  width=100 transition=\"width 300ms\"\n\nstyle Half from Fixed\n  width=\"50%\"\n";
    assert!(transitions(mixed_styles, "class=(chosen ? Half : Fixed)").is_empty(), "points to percent lands at once");

    let auto_styles = "style Auto\n  transition=\"width 300ms\"\n\nstyle Wide from Auto\n  width=200\n";
    assert!(transitions(auto_styles, "class=(chosen ? Wide : Auto)").is_empty(), "auto to points lands at once");

    assert!(transitions("", "width=(chosen ? 100 : \"50%\") transition=\"width 300ms\"").is_empty(), "inline points to percent lands at once");

    let pad_mixed = "style Base\n  padding-top=16 transition=\"padding-top 300ms\"\n\nstyle Pct from Base\n  padding-top=\"10%\"\n";
    assert!(transitions(pad_mixed, "class=(chosen ? Pct : Base)").is_empty(), "padding points to percent lands at once");

    let disabled_mixed = "style Plan\n  width=100 transition=\"width 300ms\"\n  :disabled\n    width=\"50%\"\n";
    assert!(transitions(disabled_mixed, "disabled=chosen class=Plan").is_empty(), "disabled unit flip lands at once");

    let same_pct = "style Quarter\n  width=\"25%\" transition=\"width 300ms\"\n\nstyle Half from Quarter\n  width=\"50%\"\n";
    let pct_found = transitions(same_pct, "class=(chosen ? Half : Quarter)");
    assert!(!pct_found.is_empty() && pct_found.iter().all(|one| one.property.starts_with("width")), "percent to percent eases: {pct_found:?}");

    let radius_mixed = transitions("", "border-radius=(chosen ? 12 : \"50%\") transition=\"border-radius 300ms\"");
    assert!(!radius_mixed.is_empty(), "border-radius sums points and percent, so it eases: {radius_mixed:?}");
}

/// `line-height` between `normal` (unset) and a number writes no transition
/// record, so it changes at once instead of passing through the
/// `LINE_HEIGHT_NORMAL` sentinel; two numbers still ease.
#[test]
fn line_height_between_normal_and_a_number_lands_at_once() {
    let mixed = "style Plain\n  transition=\"line-height 300ms\"\n\nstyle Tall from Plain\n  line-height=24\n\ncomponent Page\n  props\n    close: action\n  state chosen = false\n\n  action choose\n    chosen = not chosen\n\n  view\n    column padding=24 gap=12\n      text \"Yearly\" class=(chosen ? Tall : Plain)\n      button press=choose\n        text \"Toggle\"\n      button press=close\n        text \"Close\"\n";
    assert!(durations(&Board::of(&plan(mixed), "Page").transitions(), "lineHeight").is_empty(), "normal to number lands at once");

    let mixed_all = mixed.replace("transition=\"line-height 300ms\"", "transition=\"all 300ms\"");
    assert!(durations(&Board::of(&plan(&mixed_all), "Page").transitions(), "lineHeight").is_empty(), "all skips normal to number line-height");

    let both_numbers = "style Tight\n  line-height=20 transition=\"line-height 300ms\"\n\nstyle Tall from Tight\n  line-height=28\n\ncomponent Page\n  props\n    close: action\n  state chosen = false\n\n  action choose\n    chosen = not chosen\n\n  view\n    column padding=24 gap=12\n      text \"Yearly\" class=(chosen ? Tall : Tight)\n      button press=choose\n        text \"Toggle\"\n      button press=close\n        text \"Close\"\n";
    assert_eq!(durations(&Board::of(&plan(both_numbers), "Page").transitions(), "lineHeight"), [0.3], "number to number eases");
}

/// A `color` transition on an element between a `color` source and a text
/// beneath it is followed by the text, overriding any transition on the
/// source; a new `color` source without a transition stops the chain.
#[test]
fn a_color_transition_between_the_source_and_a_text_is_followed() {
    let between = viewed(
        "    column padding=24 gap=12 color=(chosen ? #2f7d63 : #1d1d1f)\n      button press=choose transition=\"color 600ms\"\n        text \"Yearly\"\n      button press=close\n        text \"Close\"\n",
    );
    let found = durations(&between, "colorValue");
    assert!(!found.is_empty() && found.iter().all(|duration| *duration == 0.6), "text follows the button's color transition: {between:?}");

    let overrides = viewed(
        "    column padding=24 gap=12 color=(chosen ? #2f7d63 : #1d1d1f) transition=\"color 200ms\"\n      button press=choose transition=\"color 600ms\"\n        text \"Yearly\"\n      button press=close\n        text \"Close\"\n",
    );
    let found = durations(&overrides, "colorValue");
    assert!(found.contains(&0.6) && found.contains(&0.2), "button's 600ms overrides column's 200ms while sibling keeps 200ms: {overrides:?}");

    let reset = viewed(
        "    column padding=24 gap=12 color=(chosen ? #2f7d63 : #1d1d1f) transition=\"color 200ms\"\n      column color=(chosen ? #ff0000 : #0000ff)\n        text \"Own\"\n      button press=choose\n        text \"Toggle\"\n      button press=close\n        text \"Close\"\n",
    );
    let inner_count = durations(&reset, "colorValue").len();
    let without_inner = viewed(
        "    column padding=24 gap=12 color=(chosen ? #2f7d63 : #1d1d1f) transition=\"color 200ms\"\n      button press=choose\n        text \"Toggle\"\n      button press=close\n        text \"Close\"\n",
    );
    assert_eq!(inner_count, durations(&without_inner, "colorValue").len(), "a new color source without a transition does not inherit the outer transition: {reset:?}");
}

/// A physics spring given a time is refused with a message and fix that
/// name both duration and delay; a bounce past -1..=1 is held, not refused.
#[test]
fn a_physics_spring_refusal_names_duration_and_delay() {
    let source = page("", "scale=(chosen ? 1.04 : 1) transition=\"scale 100ms -primer-spring(170, 26, 1)\"");
    let files = [("main.pr", MAIN), ("page.pr", source.as_str())];
    let err = compile_with_scene(&files, "main", &HEADER).expect_err("a physics spring with a time is refused");
    let text = err.text(&files);
    assert!(err.refusals.iter().any(|r| r.id == "transition.spring"), "{text}");
    assert!(text.contains("no duration or delay"), "refusal message and fix name delay too:\n{text}");

    let clamped = page("", "scale=(chosen ? 1.04 : 1) transition=\"scale 400ms -primer-spring(5)\"");
    let board = Board::of(&plan(&clamped), "Page");
    let at = (0..board.objects.len()).find(|at| board.objects[*at].0 == "SpringInterpolatorBase").expect("a spring record");
    assert_eq!(board.number(at, "bounce"), Some(1.0), "bounce past 1 is held at 1");
}

/// A transition naming one corner of `border-radius`, or one side of
/// `border-width` or `border-color`, keeps that shorthand expanded so the
/// named corner or side eases on its own schedule while the other three
/// follow the shorthand's transition (or jump when none covers them).
#[test]
fn single_corner_and_side_transitions_work_on_shorthand_values() {
    // One corner overrides the shorthand transition on `border-radius`.
    let corner_override = transitions("", "border-radius=(chosen ? 24 : 0) transition=\"border-radius 200ms, border-top-left-radius 1s\"");
    assert_eq!(durations(&corner_override, "cornerRadiusTL"), [1.0], "TL eases over 1s: {corner_override:?}");
    assert_eq!(durations(&corner_override, "cornerRadiusTR"), [0.2], "TR eases over 200ms: {corner_override:?}");
    assert_eq!(durations(&corner_override, "cornerRadiusBR"), [0.2], "BR eases over 200ms: {corner_override:?}");
    assert_eq!(durations(&corner_override, "cornerRadiusBL"), [0.2], "BL eases over 200ms: {corner_override:?}");

    // Only one corner named: only TL eases, other corners jump.
    let single_corner = transitions("", "border-radius=(chosen ? 24 : 0) transition=\"border-top-left-radius 300ms linear\"");
    assert_eq!(durations(&single_corner, "cornerRadiusTL"), [0.3], "TL eases: {single_corner:?}");
    assert!(durations(&single_corner, "cornerRadiusTR").is_empty(), "TR jumps");
    assert!(durations(&single_corner, "cornerRadiusBR").is_empty(), "BR jumps");
    assert!(durations(&single_corner, "cornerRadiusBL").is_empty(), "BL jumps");

    // One side of `border-width` written with the shorthand eases while the other three jump.
    let single_width = transitions("", "border-width=(chosen ? 8 : 2) border-color=#112233 transition=\"border-top-width 200ms linear\"");
    assert_eq!(durations(&single_width, "borderTop"), [0.2], "top border width eases: {single_width:?}");
    assert!(durations(&single_width, "borderRight").is_empty(), "right border width jumps");
    assert!(durations(&single_width, "borderBottom").is_empty(), "bottom border width jumps");
    assert!(durations(&single_width, "borderLeft").is_empty(), "left border width jumps");

    // One side of `border-color` written with the shorthand eases while the other three jump.
    let single_color = transitions("", "border-width=2 border-color=(chosen ? #ff0000 : #0000ff) transition=\"border-top-color 250ms linear\"");
    assert_eq!(durations(&single_color, "colorValue"), [0.25], "only top border color eases: {single_color:?}");
}

/// Elements with `transition=` and arms inheriting a `color` transition take
/// the command route (`ArmRoute::Created`), emitting parentless interpolator
/// objects (`parent: None` at `position > 0`) and child `PropertyTransition`
/// rows with `EngineValue::Object` interpolator links.
#[test]
fn command_route_emits_property_transitions_and_parentless_interpolators() {
    use primer_compile::compile_with_scene_in;
    use primer_plan::{ArmRoute, EngineValue, RowId};

    let source = "\
component Page
  props
    close: action
  state open = true
  state chosen = false

  action choose
    chosen = not chosen

  view
    column padding=24 gap=12 color=(chosen ? #2f7d63 : #1d1d1f) transition=\"color 400ms ease-in-out\"
      if open
        column gap=8
          box width=(chosen ? 200 : 100) opacity=(chosen ? 1 : 0.2) transition=\"width 300ms ease-in-out 50ms, opacity 200ms linear\"
          box scale=(chosen ? 1.2 : 1) transition=\"scale -primer-spring(170, 26, 1)\"
          text \"Inherited\"
      button press=choose
        text \"Toggle\"
      button press=close
        text \"Close\"
";
    let files = [("main.pr", MAIN), ("page.pr", source)];
    for (label, (plan, _, _)) in [
        ("wholly-made Page", compile_with_scene_in(&files, &[], &[], "main", &HEADER).expect("compile made")),
    ] {
        let t = plan.tables();
        let page_id = (0..t.components.len())
            .find(|&i| t.string(t.components[i].name) == Some("Page"))
            .map(|i| primer_plan::ComponentId(i as u32))
            .expect("Page");
        let page_arms: Vec<_> = t
            .regions
            .iter()
            .filter(|r| r.component == page_id)
            .flat_map(|r| r.arms.iter().map(|id| &t.arms[id.index()]))
            .collect();
        assert!(!page_arms.is_empty(), "{label}: expected if arm");
        assert!(
            page_arms.iter().all(|a| a.route == ArmRoute::Created),
            "{label}: arms with transitions and inherited color transitions must take ArmRoute::Created: {page_arms:?}"
        );

        let mut parentless_cubics = 0usize;
        let mut parentless_springs = 0usize;
        let mut spring_linked_transitions = 0usize;
        let mut transition_count = 0usize;
        let mut linked_transitions = 0usize;
        let mut delayed_transitions = 0usize;
        for (ei, el) in t.elements.iter().enumerate() {
            if el.component != page_id {
                continue;
            }
            let objects = t.element_objects_of(primer_plan::ElementId(ei as u32)).expect("objects");
            for (pos, obj) in objects.iter().enumerate() {
                let sym = type_symbol_for_key(obj.kind);
                if pos > 0 && obj.parent.is_none() {
                    if sym == Some("CubicEaseInterpolatorBase") {
                        parentless_cubics += 1;
                    } else if sym == Some("SpringInterpolatorBase") {
                        parentless_springs += 1;
                    }
                }
                if sym == Some("PropertyTransitionBase") {
                    transition_count += 1;
                    assert!(obj.parent.is_some(), "{label}: PropertyTransition must sit under its target object");
                    let row = el.objects.start + pos as u32;
                    for c in t.constants_of(row).expect("constants") {
                        let pname = property_symbol_for_key(c.property);
                        if pname == Some("PropertyTransitionBase::interpolatorIdPropertyKey") {
                            if let EngineValue::Object(interp_pos) = c.value {
                                assert!((interp_pos as usize) < pos, "{label}: interpolator must precede PropertyTransition");
                                assert_eq!(objects[interp_pos as usize].parent, None, "{label}: interpolator must be parentless");
                                if type_symbol_for_key(objects[interp_pos as usize].kind) == Some("SpringInterpolatorBase") {
                                    spring_linked_transitions += 1;
                                }
                                linked_transitions += 1;
                            } else {
                                panic!("{label}: interpolatorId must be EngineValue::Object, got {:?}", c.value);
                            }
                        } else if pname == Some("PropertyTransitionBase::delayPropertyKey") {
                            delayed_transitions += 1;
                        }
                    }
                }
            }
        }
        assert!(parentless_cubics >= 2, "{label}: expected cubic interpolators for width + inherited color, got {parentless_cubics}");
        assert!(parentless_springs >= 1, "{label}: expected deduplicated spring interpolator for scaleX + scaleY, got {parentless_springs}");
        assert_eq!(spring_linked_transitions, 2, "{label}: expected both scaleX and scaleY transitions to link to SpringInterpolatorBase");
        assert!(transition_count >= 5, "{label}: expected PropertyTransition records, got {transition_count}");
        assert!(linked_transitions >= 4, "{label}: expected linked interpolators, got {linked_transitions}");
        assert_eq!(delayed_transitions, 2, "{label}: expected two 50ms delayed width targets (width + widthPercent)");
    }
}
