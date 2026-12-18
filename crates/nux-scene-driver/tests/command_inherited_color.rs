//! Headless real-engine tests for inherited `color` and `color-scheme`
//! across component `use` boundaries (Stage 5 Cut 5, UNIV-6813 / UNIV-7604).
//!
//! Compiles Nux programs through `compile_with_scene_components_made` (placed
//! unartboarded components) and `compile_with_scene_in` (scene-file route),
//! executes them through `nux-machine` + `nux-scene-driver` + `nux-runtime`,
//! and verifies rendered paint colors from `RecordingFactory` for:
//! 1. Fixed `color` above a placed `use` coloring text, uncolored border, and
//!    SVG `currentColor`, with an explicit `color=` inside the child winning.
//! 2. Dynamic/state-bound and `class=`-chosen `color` above a placed `use`
//!    updating the child live on state flips.
//! 3. `color-scheme="dark"` / `"light"` above and on a placed `use` switching
//!    `light-dark(...)` across nested `A -> B -> C` uses, dynamic `if`-switched
//!    `color-scheme`, and live `Environment.dark` updates.
//! 4. Placed `use` inside a created `if` arm (creating, updating while shown,
//!    dropping, updating while hidden, and reopening).
//! 5. Standalone `nux_machine::component_view` on a component that carries
//!    synthesized inherited `color`/`color-scheme` props.
#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::unwrap_used)]

mod common;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use primer_compile::{Header, Scene, compile_with_scene_in};
use nux_machine::{
    Counts, Effect, Environment, Event, EventKind, Held, Instance, Known, KnownFact, KnownItem,
    Moment, Place, Record, RecordId, Side, Trigger, View, begin, component_view, step,
};
use primer_plan::{ArmRoute, ComponentId, On, Plan, RowId, SceneNames, Shows, Value};
use nux_scene_driver::{Operation, surface_operations};
use primer_plan::SceneAsset;
use nux::engine::{
    EngineDriver, EngineDriverRound, EngineFile, EnginePlayer, EngineStepInput, EngineWriter,
};
use nux_render_api::{PersistentFactory, RecordingFactory};

const HEADER: Header<'static> = Header { app: "app", experience: "command-inherited-color", version: 1 };
const FONT: &[u8] = include_bytes!("../../../fixtures/fonts/roboto-input.ttf");

const MAIN_NUX: &str = "\
use Page from \"page\"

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
      Page
";

struct MachineState {
    plan: Plan,
    names: SceneNames,
    record: Option<Record>,
    view: View,
    pending: Vec<Operation>,
}

impl MachineState {
    fn start(plan: Plan, names: SceneNames, environment: Environment) -> Self {
        let t = plan.tables();
        let entry = t
            .entries
            .iter()
            .position(|row| matches!(row.on, On::Event(name) if t.string(name) == Some("started")))
            .map(|at| primer_plan::EntryId(u32::try_from(at).unwrap()))
            .expect("started entry");
        let mut known = Known::start(t).expect("known");
        for fact in [KnownFact::Here, KnownFact::Clear] {
            known.learn(KnownItem::Fact {
                fact,
                value: Value::Bool(true),
                changed: Moment(0),
                became_true: Some(Moment(0)),
            });
        }
        let trigger = Trigger::Event { name: "started".to_owned(), fields: Vec::new() };
        let begun = begin(
            &plan,
            &Counts::new(&plan),
            &known,
            &Held::default(),
            entry,
            &trigger,
            Side::Client,
            Moment(0),
            RecordId(1),
            None,
        )
        .expect("begin");
        let view = View { environment, ..View::default() };
        let mut state = Self {
            plan,
            names,
            record: Some(begun.record),
            view,
            pending: Vec::new(),
        };
        state.deliver(begun.event.kind);
        state
    }

    fn deliver(&mut self, kind: EventKind) {
        let record = self.record.take().expect("record");
        let event = Event {
            now: Moment(0),
            side: Side::Client,
            plan: self.plan.name(),
            generation: record.generation(),
            kind,
        };
        let result = step(&self.plan, record, std::mem::take(&mut self.view), event);
        self.record = Some(result.record);
        self.view = result.view;
        for effect in &result.effects {
            if let Effect::Scene { writes, .. } = effect {
                self.pending.extend(surface_operations(writes).expect("surface operations"));
            }
        }
    }

    fn top(&self) -> (Instance, ComponentId) {
        let stacked = self.record.as_ref().expect("record").stack();
        let top = stacked.last().expect("presented component");
        let comp = match top.shown {
            nux_machine::Shown::Route(r) => self.plan.tables().routes[r.0 as usize].component,
            nux_machine::Shown::Entry(e) => self.plan.tables().stack_routes[e.0 as usize].component,
        };
        (top.instance, comp)
    }

    fn tap_button(&mut self, id: &str) {
        let (instance, comp) = self.top();
        let object = self.names.object(comp, id).unwrap_or_else(|| panic!("no button {id:?}"));
        let t = self.plan.tables();
        let handler_idx = t
            .handlers
            .iter()
            .position(|row| {
                row.component == comp && row.object == object && t.string(row.event) == Some("tap")
            })
            .unwrap_or_else(|| panic!("no tap handler for {id:?}"));
        let handler = primer_plan::HandlerId(u32::try_from(handler_idx).unwrap());
        self.deliver(EventKind::Scene {
            instance,
            path: vec![],
            heard: nux_machine::Heard::Handler(handler),
            values: vec![],
        });
    }

    fn set_dark(&mut self, dark: bool) {
        let environment = Environment { dark, ..self.view.environment.clone() };
        self.deliver(EventKind::Environment { environment });
    }
}

struct Driver {
    state: Rc<RefCell<MachineState>>,
}

impl EngineDriver for Driver {
    fn drive(
        &mut self,
        round: EngineDriverRound<'_>,
        scene: &mut EngineWriter<'_>,
    ) -> Result<(), String> {
        if round.index > 0 {
            return Ok(());
        }
        let ops = std::mem::take(&mut self.state.borrow_mut().pending);
        for op in ops {
            common::write_operation(scene, &op)?;
        }
        Ok(())
    }
}

struct Played {
    factory: PersistentFactory<RecordingFactory>,
    _file: EngineFile,
    player: EnginePlayer,
    state: Rc<RefCell<MachineState>>,
}

impl Played {
    fn open(plan: Plan, names: SceneNames, scene: Scene, environment: Environment) -> Self {
        assert!(scene.file.is_empty(), "empty surface compile emits zero .riv bytes");
        let mut factory = PersistentFactory::new(RecordingFactory::new());
        let file = common::open_empty_file(400.0, 800.0, &scene.assets, &mut factory, None, |asset| {
            match asset {
                SceneAsset::PlatformFont { .. } | SceneAsset::Font { .. } => {
                    common::AssetBytes::Bytes(FONT)
                }
                _ => common::AssetBytes::Skip,
            }
        });
        let mut player = file.instantiate(0).expect("empty surface artboard 0");
        let state = Rc::new(RefCell::new(MachineState::start(plan, names, environment)));
        player.set_driver(Some(Box::new(Driver { state: state.clone() })));
        player.step(&EngineStepInput::default()).expect("initial step");
        Self { factory, _file: file, player, state }
    }

    fn step_frame(&mut self) -> String {
        self.player.step(&EngineStepInput::default()).expect("step");
        self.draw_stream()
    }

    fn draw_stream(&mut self) -> String {
        common::draw_stream_with_factory(&mut self.player, &mut self.factory)
    }

    fn tap(&mut self, id: &str) -> String {
        self.state.borrow_mut().tap_button(id);
        self.step_frame()
    }

    fn set_dark(&mut self, dark: bool) -> String {
        self.state.borrow_mut().set_dark(dark);
        self.step_frame()
    }
}

fn compile_made(files: &[(&str, &str)]) -> (Plan, SceneNames, Scene) {
    compile_with_scene_in(files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|why| panic!("compile_with_scene_in failed: {why:#?}"))
}

fn component_by_name(plan: &Plan, name: &str) -> ComponentId {
    let t = plan.tables();
    (0..t.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| t.string(t.components[one.index()].name) == Some(name))
        .unwrap_or_else(|| panic!("component {name:?} not found"))
}

fn assert_placed_command_made(plan: &Plan, name: &str) {
    let id = component_by_name(plan, name);
    let t = plan.tables();
    assert!(
        t.elements.iter().any(|row| {
            row.component == id
                && matches!(
                    row.at,
                    primer_plan::ElementAt::Instance {
                        holder: primer_plan::ObjectId(0),
                        ..
                    }
                )
        }),
        "{name} should be instance-made on the command-made route"
    );
    assert!(
        t.arms.iter().any(|arm| {
            arm.route == ArmRoute::Created
                && matches!(arm.shows, Shows::Component { component, .. } if component == id)
        }),
        "{name} should be placed via ArmRoute::Created + Shows::Component"
    );
}

/// Counts every `drawPath` solid paint color (`0xAARRGGBB`) rendered into `stream`.
fn drawn_color_counts(stream: &str) -> BTreeMap<u32, usize> {
    let mut counts = BTreeMap::new();
    for line in stream.lines() {
        let Some(drawn) = line.strip_prefix("drawPath path=") else { continue };
        let Some((_, paint)) = drawn.split_once(" paint=") else { continue };
        let Some(hex) = paint.split("color=0x").nth(1).and_then(|rest| rest.get(..8)) else {
            continue;
        };
        if let Ok(color) = u32::from_str_radix(hex, 16) {
            *counts.entry(color).or_insert(0) += 1;
        }
    }
    counts
}

#[test]
fn fixed_color_above_placed_use_colors_text_border_and_svg_and_child_override_wins() {
    let badge = "\
component Badge
  view
    column gap=4
      text \"Inherited\"
      box width=32 height=16 border-width=2
      svg viewBox=\"0 0 16 16\" width=16 height=16
        rect x=2 y=2 width=12 height=12 fill=\"currentColor\"
      text \"Override\" color=#0ea5e9
";
    let page = "\
use Badge from \"badge\"

component Page
  view
    column color=#e11d48
      Badge
";
    let files = [("main.pr", MAIN_NUX), ("page.pr", page), ("badge.pr", badge)];

    // Verify placed command-made route.
    let (plan, names, scene) = compile_made(&files);
    assert_placed_command_made(&plan, "Badge");
    let mut played = Played::open(plan, names, scene, Environment::default());
    let stream = played.draw_stream();
    let colors = drawn_color_counts(&stream);
    let inherited_count = colors.get(&0xffe1_1d48).copied().unwrap_or(0);
    assert!(
        inherited_count >= 3,
        "text, uncolored border, and SVG currentColor inside placed Badge must all draw in #e11d48, got counts: {colors:x?}"
    );
    assert!(
        colors.get(&0xff0e_a5e9).copied().unwrap_or(0) >= 1,
        "explicit child color=#0ea5e9 must override inherited color, got counts: {colors:x?}"
    );
    assert_eq!(
        colors.get(&0xff00_0000).copied().unwrap_or(0),
        0,
        "no element inside Badge should fall back to #000000, got counts: {colors:x?}"
    );
}

#[test]
fn dynamic_color_above_placed_use_updates_child_live_on_state_flip() {
    let badge = "\
component Badge
  view
    column gap=4
      text \"Live\"
      box width=32 height=16 border-width=2
      text \"Fixed\" color=#2563eb
";
    let page = "\
use Badge from \"badge\"

style Warm
  color=#dc2626

style Cool
  color=#0891b2

component Page
  state tint = \"#dc2626\"
  state warm = true

  action flip_bound
    tint = \"#16a34a\"

  action flip_class
    warm = false

  view
    column gap=8
      button \"Flip bound\" id=\"flip_bound\" press=flip_bound
      button \"Flip class\" id=\"flip_class\" press=flip_class
      column color=tint
        Badge
      column class=(warm ? Warm : Cool)
        Badge
";
    let files = [("main.pr", MAIN_NUX), ("page.pr", page), ("badge.pr", badge)];
    let (plan, names, scene) = compile_made(&files);
    assert_placed_command_made(&plan, "Badge");
    let mut played = Played::open(plan, names, scene, Environment::default());

    let start = drawn_color_counts(&played.draw_stream());
    assert!(start.get(&0xffdc_2626).copied().unwrap_or(0) >= 4, "both badges start red: {start:x?}");
    assert_eq!(start.get(&0xff16_a34a).copied().unwrap_or(0), 0, "green not yet drawn: {start:x?}");
    assert_eq!(start.get(&0xff08_91b2).copied().unwrap_or(0), 0, "cyan not yet drawn: {start:x?}");
    assert!(start.get(&0xff25_63eb).copied().unwrap_or(0) >= 2, "explicit overrides stay blue: {start:x?}");

    // Flip bound state `tint` -> first Badge updates live to green.
    let after_bound = drawn_color_counts(&played.tap("flip_bound"));
    assert!(after_bound.get(&0xff16_a34a).copied().unwrap_or(0) >= 2, "bound Badge switches to #16a34a: {after_bound:x?}");
    assert!(after_bound.get(&0xffdc_2626).copied().unwrap_or(0) >= 2, "class Badge stays #dc2626: {after_bound:x?}");

    // Flip class condition `warm` -> second Badge updates live to cyan, no red left.
    let after_class = drawn_color_counts(&played.tap("flip_class"));
    assert!(after_class.get(&0xff16_a34a).copied().unwrap_or(0) >= 2, "bound Badge stays #16a34a: {after_class:x?}");
    assert!(after_class.get(&0xff08_91b2).copied().unwrap_or(0) >= 2, "class Badge switches to #0891b2: {after_class:x?}");
    assert_eq!(after_class.get(&0xffdc_2626).copied().unwrap_or(0), 0, "no red remains after both flips: {after_class:x?}");
    assert!(after_class.get(&0xff25_63eb).copied().unwrap_or(0) >= 2, "explicit overrides stay blue: {after_class:x?}");
}

#[test]
fn color_scheme_above_and_on_placed_use_switches_light_dark_across_nested_uses() {
    let leaf = "\
component Leaf
  view
    box width=60 height=24 background-color=\"light-dark(#f8fafc, #0f172a)\"
      text \"Leaf\" color=\"light-dark(#111111, #eeeeee)\"
";
    let tinted = "\
component Tinted
  view
    text \"Tinted\"
";
    let mid = "\
use Leaf from \"leaf\"
use Tinted from \"tinted\"

component Mid
  view
    column gap=4
      Leaf
      column color=\"light-dark(#7c3aed, #f59e0b)\"
        Tinted
";
    let page = "\
use Mid from \"mid\"
use Leaf from \"leaf\"
use Tinted from \"tinted\"

component Page
  state force_dark = true

  action toggle_scheme
    force_dark = not force_dark

  view
    column gap=6
      button \"Toggle\" id=\"toggle\" press=toggle_scheme
      if force_dark
        column color-scheme=\"dark\"
          Mid
      else
        column color-scheme=\"light\"
          Mid
      Leaf color-scheme=\"dark\"
      column
        Leaf
      column color=\"light-dark(#0284c7, #fbbf24)\"
        Tinted
";
    let files = [
        ("main.pr", MAIN_NUX),
        ("page.pr", page),
        ("mid.pr", mid),
        ("leaf.pr", leaf),
        ("tinted.pr", tinted),
    ];
    let (plan, names, scene) = compile_made(&files);
    assert_placed_command_made(&plan, "Mid");
    assert_placed_command_made(&plan, "Leaf");
    assert_placed_command_made(&plan, "Tinted");

    // Start in light device environment (`dark: false`):
    // - `Mid -> Leaf` under `color-scheme="dark"` draws dark (#0f172a, #eeeeee).
    // - `Mid -> Tinted` resolves `light-dark(#7c3aed, #f59e0b)` under dark -> #f59e0b.
    // - `Leaf color-scheme="dark"` draws dark (#0f172a, #eeeeee).
    // - Unschemed `Leaf` follows device light (#f8fafc, #111111).
    let mut played = Played::open(plan, names, scene, Environment { dark: false, ..Environment::default() });
    let light_env = drawn_color_counts(&played.draw_stream());
    assert_eq!(light_env.get(&0xff0f_172a).copied().unwrap_or(0), 2, "two dark Leaf boxes in light env: {light_env:x?}");
    assert_eq!(light_env.get(&0xfff8_fafc).copied().unwrap_or(0), 1, "one light Leaf box in light env: {light_env:x?}");
    assert!(light_env.get(&0xffee_eeee).copied().unwrap_or(0) >= 2, "two dark Leaf texts in light env: {light_env:x?}");
    assert!(light_env.get(&0xff11_1111).copied().unwrap_or(0) >= 1, "one light Leaf text in light env: {light_env:x?}");
    assert!(light_env.get(&0xfff5_9e0b).copied().unwrap_or(0) >= 1, "Mid->Tinted resolves dark inherited color #f59e0b: {light_env:x?}");
    assert_eq!(light_env.get(&0xff7c_3aed).copied().unwrap_or(0), 0, "Mid->Tinted does not draw light #7c3aed under dark: {light_env:x?}");
    assert!(light_env.get(&0xff02_84c7).copied().unwrap_or(0) >= 1, "unschemed light-dark color above Tinted draws light #0284c7 in light env: {light_env:x?}");
    assert_eq!(light_env.get(&0xfffb_bf24).copied().unwrap_or(0), 0, "unschemed light-dark color does not draw dark #fbbf24 in light env: {light_env:x?}");

    // Switch the `if` branch so `Mid -> Leaf` and `Mid -> Tinted` move from
    // `color-scheme="dark"` to `color-scheme="light"`.
    let flipped = drawn_color_counts(&played.tap("toggle"));
    assert_eq!(flipped.get(&0xff0f_172a).copied().unwrap_or(0), 1, "only `Leaf color-scheme=\"dark\"` stays dark: {flipped:x?}");
    assert_eq!(flipped.get(&0xfff8_fafc).copied().unwrap_or(0), 2, "Mid -> Leaf switches to light: {flipped:x?}");
    assert!(flipped.get(&0xff7c_3aed).copied().unwrap_or(0) >= 1, "Mid->Tinted switches to light #7c3aed: {flipped:x?}");
    assert_eq!(flipped.get(&0xfff5_9e0b).copied().unwrap_or(0), 0, "no dark #f59e0b left: {flipped:x?}");
    assert!(flipped.get(&0xff02_84c7).copied().unwrap_or(0) >= 1, "unschemed Tinted still light #0284c7: {flipped:x?}");

    // Now switch device environment to dark (`dark: true`):
    // - `Mid -> Leaf` and `Mid -> Tinted` under `color-scheme="light"` MUST stay light!
    // - `Leaf color-scheme="dark"` stays dark (#0f172a).
    // - Unschemed `Leaf` switches to dark (#0f172a)!
    // - Unschemed `column color="light-dark(#0284c7, #fbbf24)" { Tinted }` switches live to #fbbf24!
    let dark_env = drawn_color_counts(&played.set_dark(true));
    assert_eq!(dark_env.get(&0xff0f_172a).copied().unwrap_or(0), 2, "unschemed Leaf follows dark env while light-forced Mid stays light: {dark_env:x?}");
    assert_eq!(dark_env.get(&0xfff8_fafc).copied().unwrap_or(0), 1, "Mid -> Leaf under color-scheme=\"light\" resists dark env: {dark_env:x?}");
    assert!(dark_env.get(&0xff7c_3aed).copied().unwrap_or(0) >= 1, "Mid -> Tinted under color-scheme=\"light\" resists dark env: {dark_env:x?}");
    assert_eq!(dark_env.get(&0xfff5_9e0b).copied().unwrap_or(0), 0, "no dark #f59e0b under light-forced Mid: {dark_env:x?}");
    assert!(dark_env.get(&0xfffb_bf24).copied().unwrap_or(0) >= 1, "unschemed light-dark color above Tinted switches live to #fbbf24 in dark env: {dark_env:x?}");
    assert_eq!(dark_env.get(&0xff02_84c7).copied().unwrap_or(0), 0, "no light #0284c7 left in dark env: {dark_env:x?}");
}

#[test]
fn placed_use_inside_created_if_arm_creates_updates_drops_and_reopens() {
    let badge = "\
component Badge
  view
    box width=80 height=30 border-width=2 background-color=\"light-dark(#fafafa, #18181b)\"
      text \"Inside\"
";
    let page = "\
use Badge from \"badge\"

component Page
  state show = false
  state accent = \"#9333ea\"

  action toggle
    show = not show

  action to_green
    accent = \"#059669\"

  action to_orange
    accent = \"#ea580c\"

  view
    column gap=4
      button \"Toggle\" id=\"toggle\" press=toggle
      button \"Green\" id=\"green\" press=to_green
      button \"Orange\" id=\"orange\" press=to_orange
      column color=accent color-scheme=\"dark\"
        if show
          Badge
";
    let files = [("main.pr", MAIN_NUX), ("page.pr", page), ("badge.pr", badge)];
    let (plan, names, scene) = compile_made(&files);
    assert_placed_command_made(&plan, "Badge");
    let mut played = Played::open(plan, names, scene, Environment { dark: false, ..Environment::default() });

    // 1. Hidden at start.
    let hidden = drawn_color_counts(&played.draw_stream());
    assert_eq!(hidden.get(&0xff93_33ea).copied().unwrap_or(0), 0, "hidden Badge draws no purple");
    assert_eq!(hidden.get(&0xff18_181b).copied().unwrap_or(0), 0, "hidden Badge draws no dark bg");

    // 2. Open arm: creates with inherited purple and dark background.
    let opened = drawn_color_counts(&played.tap("toggle"));
    assert!(opened.get(&0xff93_33ea).copied().unwrap_or(0) >= 2, "Badge text + border inherit #9333ea: {opened:x?}");
    assert_eq!(opened.get(&0xff18_181b).copied().unwrap_or(0), 1, "Badge background inherits dark scheme: {opened:x?}");

    // 3. Update inherited color while shown.
    let updated = drawn_color_counts(&played.tap("green"));
    assert!(updated.get(&0xff05_9669).copied().unwrap_or(0) >= 2, "Badge text + border update live to #059669: {updated:x?}");
    assert_eq!(updated.get(&0xff93_33ea).copied().unwrap_or(0), 0, "no old purple left: {updated:x?}");
    assert_eq!(updated.get(&0xff18_181b).copied().unwrap_or(0), 1, "dark bg preserved: {updated:x?}");

    // 4. Drop arm.
    let dropped = drawn_color_counts(&played.tap("toggle"));
    assert_eq!(dropped.get(&0xff05_9669).copied().unwrap_or(0), 0, "dropped Badge draws no green: {dropped:x?}");
    assert_eq!(dropped.get(&0xff18_181b).copied().unwrap_or(0), 0, "dropped Badge draws no dark bg: {dropped:x?}");

    // 5. Mutate color while hidden, then reopen -> directly gets new color.
    let _ = played.tap("orange");
    let reopened = drawn_color_counts(&played.tap("toggle"));
    assert!(reopened.get(&0xffea_580c).copied().unwrap_or(0) >= 2, "reopened Badge immediately inherits #ea580c: {reopened:x?}");
    assert_eq!(reopened.get(&0xff05_9669).copied().unwrap_or(0), 0, "no stale green on reopen: {reopened:x?}");
    assert_eq!(reopened.get(&0xff18_181b).copied().unwrap_or(0), 1, "dark bg still inherited on reopen: {reopened:x?}");
}

#[test]
fn standalone_component_view_defaults_synthesized_inherited_props() {
    let badge = "\
component Badge
  view
    box background-color=\"light-dark(#f1f5f9, #1e293b)\"
      text \"Preview\"
";
    let page = "\
use Badge from \"badge\"

component Page
  view
    column color=#e11d48 color-scheme=\"dark\"
      Badge
";
    let files = [("main.pr", MAIN_NUX), ("page.pr", page), ("badge.pr", badge)];
    let (plan, _, _) = compile_made(&files);
    let badge_id = component_by_name(&plan, "Badge");

    // Standalone component_view passes no props: synthesized optional props
    // default to `none`, so inherited color falls back to #000000 and
    // inherited color-scheme follows `Environment.dark`.
    let (_, _, light_writes) = component_view(
        &plan,
        badge_id,
        &[],
        &[],
        Environment { dark: false, ..Environment::default() },
        Place::default(),
    )
    .expect("light standalone component_view succeeds");
    let (_, _, dark_writes) = component_view(
        &plan,
        badge_id,
        &[],
        &[],
        Environment { dark: true, ..Environment::default() },
        Place::default(),
    )
    .expect("dark standalone component_view succeeds");

    let has_color = |writes: &[nux_machine::Write], expected_argb: u32, expected_hex: &str| {
        writes.iter().any(|w| match w {
            nux_machine::Write::Set { value: Value::Text(text), .. } => text == expected_hex,
            nux_machine::Write::SetId { value: nux_machine::CommandValue::Color(argb), .. } => *argb == expected_argb,
            _ => false,
        })
    };
    assert!(has_color(&light_writes, 0xff00_0000, "#000000"), "light preview falls back to initial #000000: {light_writes:?}");
    assert!(has_color(&light_writes, 0xfff1_f5f9, "#f1f5f9"), "light preview uses light env color: {light_writes:?}");
    assert!(has_color(&dark_writes, 0xff00_0000, "#000000"), "dark preview falls back to initial #000000: {dark_writes:?}");
    assert!(has_color(&dark_writes, 0xff1e_293b, "#1e293b"), "dark preview follows dark env: {dark_writes:?}");
}
