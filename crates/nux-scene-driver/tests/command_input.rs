//! Real-engine headless tests for Stage 4e (`SceneFileGate::Input` lifted):
//! command-created `input` elements inside created `if` arms and made
//! components, driven by both engine keyboard input (`PressKind::Change` /
//! `PressKind::Submit`) and host-drawn field island APIs (`Fields::islands`,
//! `field_at`, `field_heard`, `text_field_look`, `scene_text`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use primer_compile::{Header, Scene, compile_with_scene_in};
use nux_machine::{
    Counts, Effect, Environment, Event, EventKind, Held, Instance, Known, KnownFact, KnownItem,
    Moment, OnStack, Place, Record, RecordId, Side, Trigger, View, begin, step,
};
use primer_plan::{ArmRoute, ComponentId, Number, Plan, RowId, SceneNames, Value};
use nux_scene_driver::{
    Fields, Operation, PressReport, PressTarget, SceneTarget, Segment, surface_field_at,
    surface_field_heard, surface_operations, surface_press_heard,
};
use primer_plan::SceneAsset;
use nux::engine::{
    EngineDriver, EngineDriverRound, EngineFile, EngineFocusInput, EnginePlayer,
    EnginePointerEvent, EnginePressKind, EngineStepInput, EngineStepOutput, EngineWriter,
    ObjectRef,
};
use nux_render_api::{PersistentFactory, RecordingFactory};

const FRAME: f32 = 1.0 / 60.0;
const WIDTH: f32 = 390.0;
const HEIGHT: f32 = 844.0;
const HEADER: Header<'static> = Header { app: "app", experience: "cmd-input", version: 1 };
const FONT: &[u8] = include_bytes!("../../../fixtures/fonts/roboto-input.ttf");

fn stack(record: Option<&Record>) -> Vec<OnStack> {
    record.map(Record::stack).unwrap_or_default()
}

fn place() -> Place {
    Place {
        width: Number::new(WIDTH as f64).unwrap(),
        height: Number::new(HEIGHT as f64).unwrap(),
        on_top: true,
        ..Place::default()
    }
}

struct MachineState {
    plan: Plan,
    record: Option<Record>,
    view: View,
    fields: Fields,
    pending: Vec<Operation>,
    now: i64,
}

impl MachineState {
    fn start(plan: Plan, event: &str) -> Self {
        let entry = plan.tables().entries.first().map(|_| primer_plan::EntryId(0)).expect("entry");
        let trigger = Trigger::Event { name: event.to_owned(), fields: Vec::new() };
        let mut known = Known::start(plan.tables()).expect("known");
        for fact in [KnownFact::Here, KnownFact::Clear] {
            known.learn(KnownItem::Fact {
                fact,
                value: Value::Bool(true),
                changed: Moment(0),
                became_true: Some(Moment(0)),
            });
        }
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
        let mut this = Self {
            plan,
            record: Some(begun.record),
            view: View { environment: Environment::default(), ..View::default() },
            fields: Fields::new(),
            pending: Vec::new(),
            now: 0,
        };
        this.deliver(begun.event.kind);
        let stacked = stack(this.record.as_ref());
        if let Some(top) = stacked.last() {
            this.deliver(EventKind::Place { instance: top.instance, place: place() });
        }
        this
    }

    fn deliver(&mut self, kind: EventKind) {
        self.now += 10;
        let before = stack(self.record.as_ref());
        let record = self.record.take().expect("open record");
        let event = Event {
            now: Moment(self.now),
            side: Side::Client,
            plan: self.plan.name(),
            generation: record.generation(),
            kind,
        };
        let stepped = step(&self.plan, record, std::mem::take(&mut self.view), event);
        self.record = Some(stepped.record);
        self.view = stepped.view;
        self.apply_effects(&before, &stepped.effects);
    }

    fn apply_effects(&mut self, before: &[OnStack], effects: &[Effect]) {
        let presented = stack(self.record.as_ref());
        for effect in effects {
            if let Effect::Scene { instance, writes } = effect {
                let comp = self.component_of(&presented, before, *instance);
                self.fields.surface_written(&self.plan, &self.view, comp, *instance, writes);
                self.pending.extend(surface_operations(writes).expect("surface operations"));
            }
        }
    }

    fn component_of(&self, presented: &[OnStack], before: &[OnStack], instance: Instance) -> ComponentId {
        let shown = presented
            .iter()
            .chain(before.iter())
            .find(|one| one.instance == instance)
            .expect("presented instance")
            .shown;
        match shown {
            nux_machine::Shown::Route(r) => self.plan.tables().routes[r.0 as usize].component,
            nux_machine::Shown::Entry(e) => self.plan.tables().stack_routes[e.0 as usize].component,
        }
    }

    fn top_instance(&self) -> Instance {
        stack(self.record.as_ref()).last().expect("presented").instance
    }

    fn top_component(&self) -> ComponentId {
        let presented = stack(self.record.as_ref());
        let top = presented.last().expect("presented");
        match top.shown {
            nux_machine::Shown::Route(r) => self.plan.tables().routes[r.0 as usize].component,
            nux_machine::Shown::Entry(e) => self.plan.tables().stack_routes[e.0 as usize].component,
        }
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
        let top = self.state.borrow().top_instance();
        self.state.borrow_mut().fields.applied(top);
        Ok(())
    }
}

struct Played {
    _factory: PersistentFactory<RecordingFactory>,
    _file: EngineFile,
    player: EnginePlayer,
    state: Rc<RefCell<MachineState>>,
}

impl Played {
    fn open(plan: Plan, scene: Scene, event: &str) -> Self {
        assert!(scene.file.is_empty(), "empty surface compile emits zero .riv bytes");
        let mut factory = PersistentFactory::new(RecordingFactory::new());
        let file = common::open_empty_file(WIDTH, HEIGHT, &scene.assets, &mut factory, None, |asset| {
            match asset {
                SceneAsset::PlatformFont { .. } | SceneAsset::Font { .. } => {
                    common::AssetBytes::Bytes(FONT)
                }
                _ => common::AssetBytes::Skip,
            }
        });
        let mut player = file.instantiate(0).expect("empty surface artboard 0");
        let state = Rc::new(RefCell::new(MachineState::start(plan, event)));
        player.set_driver(Some(Box::new(Driver { state: state.clone() })));
        let mut played = Self { _factory: factory, _file: file, player, state };
        played.step_frames(3);
        played
    }

    fn step_frames(&mut self, n: usize) {
        for _ in 0..n {
            self.step_with(EngineStepInput { dt: FRAME, ..EngineStepInput::default() });
        }
    }

    fn step_with(&mut self, step_input: EngineStepInput) -> EngineStepOutput {
        let output = self.player.step(&step_input).expect("step");
        let mut delivered = false;
        let mut touched = Vec::new();
        for press in &output.presses {
            let Some(object) = press.object else { continue };
            let mut state = self.state.borrow_mut();
            let stacked = stack(state.record.as_ref());
            let Some(instance) = stacked.last().map(|one| one.instance) else { continue };
            let comp = state.component_of(&stacked, &[], instance);
            match press.kind {
                EnginePressKind::Tap => {
                    let target = match object {
                        ObjectRef::Loaded(local_id) => PressTarget::Loaded(local_id),
                        ObjectRef::Id(id) => PressTarget::Created(id),
                    };
                    if let Ok(kind) =
                        surface_press_heard(&state.plan, &state.view, comp, instance, &PressReport { target, path: &[] })
                    {
                        state.deliver(kind);
                        delivered = true;
                    }
                }
                EnginePressKind::Slide => {
                    let target = match object {
                        ObjectRef::Loaded(local_id) => PressTarget::Loaded(local_id),
                        ObjectRef::Id(id) => PressTarget::Created(id),
                    };
                    if let Ok(kind) = nux_scene_driver::surface_slide_heard(
                        &state.plan,
                        &state.view,
                        comp,
                        instance,
                        &PressReport { target, path: &[] },
                        f64::from(press.value),
                    ) {
                        state.deliver(kind);
                        delivered = true;
                    }
                }
                EnginePressKind::Change | EnginePressKind::Submit => {
                    let event = if press.kind == EnginePressKind::Change {
                        primer_plan::property::words::CHANGE
                    } else {
                        primer_plan::property::words::SUBMIT
                    };
                    let field = match object {
                        ObjectRef::Loaded(local_id) => SceneTarget::Loaded(local_id),
                        ObjectRef::Id(id) => SceneTarget::Created(id),
                    };
                    let text = press.text.as_deref();
                    if let Ok(kind) =
                        surface_field_heard(&state.plan, &state.view, comp, instance, field, event, &[], text)
                    {
                        let tables = state.plan.tables().clone();
                        if state.fields.heard(&tables, &kind, text) {
                            state.deliver(kind);
                        }
                        if !touched.contains(&instance) {
                            touched.push(instance);
                        }
                        delivered = true;
                    }
                }
            }
        }
        if delivered {
            {
                let mut state = self.state.borrow_mut();
                for instance in touched {
                    let back = state.fields.settled(instance);
                    if !back.is_empty() {
                        let ops = surface_operations(&back).expect("settled surface operations");
                        state.pending.extend(ops);
                    }
                }
            }
            self.player.step(&EngineStepInput::default()).expect("post-delivery step");
        }
        output
    }

    fn tap_id(&mut self, id: &str) {
        let [left, top, w, h] = common::bounds_by_name(&self.player.scene, id)
            .unwrap_or_else(|| panic!("no live box `{id}`"));
        let cx = left + w * 0.5;
        let cy = top + h * 0.5;
        self.step_with(EngineStepInput {
            pointer_events: vec![
                EnginePointerEvent::Down { x: cx, y: cy, pointer_id: 0 },
                EnginePointerEvent::Up { x: cx, y: cy, pointer_id: 0 },
            ],
            dt: FRAME,
            ..EngineStepInput::default()
        });
        self.step_frames(2);
    }

    fn focus_step(&mut self, focus_inputs: Vec<EngineFocusInput>) -> EngineStepOutput {
        let out = self.step_with(EngineStepInput {
            focus_inputs,
            dt: FRAME,
            ..EngineStepInput::default()
        });
        self.step_frames(2);
        out
    }

    fn text_of(&self, id: &str) -> String {
        let slot = common::find_slot_by_name(&self.player.scene, id)
            .unwrap_or_else(|| panic!("no live element `{id}`"));
        self.player.scene.collect_subtree_text(slot).concat()
    }

    fn field_text(&self, id: &str) -> String {
        let slot = common::find_slot_by_name(&self.player.scene, id)
            .unwrap_or_else(|| panic!("no live input `{id}`"));
        let mut stack = vec![slot];
        while let Some(cur) = stack.pop() {
            let obj_ref = self
                .player
                .scene
                .node_command_id(cur)
                .map(ObjectRef::Id)
                .unwrap_or(ObjectRef::Loaded(cur));
            if let Some(text) = self.player.scene.text_input_value(obj_ref) {
                return text.to_owned();
            }
            for child in self.player.scene.node_children(cur).into_iter().rev() {
                stack.push(child);
            }
        }
        panic!("no TextInput inside `{id}`");
    }

    fn islands(&self) -> Vec<nux_scene_driver::Island> {
        let state = self.state.borrow();
        state
            .fields
            .surface_islands(&state.plan, &state.view, state.top_component(), state.top_instance())
            .expect("surface islands")
    }

    fn control(&mut self, path: &[Segment], field: SceneTarget, event: &str, text: Option<&str>) {
        let touched;
        {
            let mut state = self.state.borrow_mut();
            let top = state.top_instance();
            let comp = state.top_component();
            let at_obj =
                surface_field_at(&state.plan, &state.view, comp, top, path, field).expect("surface_field_at");
            let kind = surface_field_heard(&state.plan, &state.view, comp, top, field, event, path, text)
                .expect("surface_field_heard");
            assert!(state.fields.holds(top, &at_obj.0, at_obj.1), "field must be held by Fields");
            let tables = state.plan.tables().clone();
            if state.fields.heard(&tables, &kind, text) {
                state.deliver(kind);
            }
            touched = top;
        }
        {
            let mut state = self.state.borrow_mut();
            let back = state.fields.settled(touched);
            if !back.is_empty() {
                let ops = surface_operations(&back).expect("settled surface");
                state.pending.extend(ops);
            }
        }
        self.step_frames(2);
    }
}

fn compile_source(source: &str) -> (Plan, SceneNames, Scene) {
    let files = [("main.pr", source)];
    compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|r| panic!("compile refused:\n{}", r.text(&files)))
}

fn find_component(plan: &Plan, name: &str) -> ComponentId {
    let t = plan.tables();
    (0..t.components.len())
        .map(|i| ComponentId(u32::try_from(i).unwrap()))
        .find(|&id| t.string(t.components[id.index()].name) == Some(name))
        .unwrap_or_else(|| panic!("no component `{name}`"))
}

#[test]
fn command_created_input_in_if_arm_types_submits_writes_back_and_drops_cleanly() {

    let source = "\
routes nav
  home \"/\"

event client started()

component App
  on started
    go
  action go
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state open = true
  state name = \"\"
  state submitted = \"\"
  state hint = \"Your name\"

  action rename(text: string)
    name = (text == \"A\" ? \"a\" : text)

  action done
    submitted = name

  action toggle
    open = not open

  action change_hint
    hint = \"Updated hint\"

  view
    column gap=12 padding=24
      if open
        input id=\"field\" value=name change=rename submit=done placeholder=hint maxlength=6 label=\"Name\" height=44
      text name id=\"shown\"
      text submitted id=\"submitted\"
      button id=\"toggle\" press=toggle label=\"Toggle\" height=40
      button id=\"rehint\" press=change_hint label=\"Hint\" height=40
";
    let (plan, _names, scene) = compile_source(source);
    let home = find_component(&plan, "Home");
    assert!(scene.file.is_empty(), "empty surface compile emits zero .riv bytes");
    let regions = plan.tables().regions_of(home).expect("Home regions");
    assert_eq!(regions.len(), 1);
    let arm_id = regions[0].arms.nth(0).expect("if arm");
    assert_eq!(plan.tables().arms[arm_id.index()].route, ArmRoute::Created, "if arm holding input must take ArmRoute::Created");

    let mut played = Played::open(plan, scene, "started");

    // Initial island exists with command-created box, field, and placeholder ids.
    let initial_islands = played.islands();
    assert_eq!(initial_islands.len(), 1, "one created island while open");
    let first_island = initial_islands[0].clone();
    let (SceneTarget::Created(box_id), SceneTarget::Created(field_id), Some(SceneTarget::Created(hint_id))) =
        (first_island.r#box, first_island.field, first_island.placeholder)
    else {
        panic!("expected command-created island ids, got {first_island:?}");
    };
    assert!(box_id > 0 && field_id > box_id && hint_id > box_id);

    // Read field look and placeholder text directly from the runtime by created object id!
    let look = played
        .player
        .scene
        .text_field_look(ObjectRef::Id(field_id), Some(ObjectRef::Id(hint_id)))
        .expect("text_field_look resolves command-created field and placeholder");
    assert_eq!(look.max_characters, 6);
    assert!(!look.obscured);
    assert!(!look.disabled);
    assert_eq!(
        played.player.scene.scene_text(ObjectRef::Id(hint_id)).expect("placeholder text"),
        "Your name"
    );

    // Update placeholder dynamically while value is empty.
    played.tap_id("rehint");
    assert_eq!(
        played.player.scene.scene_text(ObjectRef::Id(hint_id)).expect("updated placeholder"),
        "Updated hint"
    );

    // Tap the created input to focus, type "A" -> action rewrites to "a" via write-back, then type "bc" -> "abc" (caret stayed at end!).
    played.tap_id("field");
    played.focus_step(vec![EngineFocusInput::InsertText("A".to_owned())]);
    assert_eq!(played.text_of("shown"), "a");
    assert_eq!(played.field_text("field"), "a");

    played.focus_step(vec![EngineFocusInput::InsertText("bc".to_owned())]);
    assert_eq!(played.text_of("shown"), "abc");
    assert_eq!(played.field_text("field"), "abc");

    // Submit via Enter key -> EnginePressKind::Submit fires `done` action!
    played.focus_step(vec![EngineFocusInput::Submit]);
    assert_eq!(played.text_of("submitted"), "abc");

    // Close the `if` arm -> drops created objects and clears `Fields::islands`.
    played.tap_id("toggle");
    assert!(played.islands().is_empty(), "closing if arm must remove its island");
    {
        let state = played.state.borrow();
        assert_eq!(
            surface_field_at(
                &state.plan,
                &state.view,
                state.top_component(),
                state.top_instance(),
                &first_island.path,
                SceneTarget::Created(field_id)
            ),
            Err(nux_scene_driver::Uncarried::NoCreatedField(field_id)),
            "stale created field id must be rejected after arm drops"
        );
    }

    // Reopen the `if` arm -> fresh created ids, populated with state `"abc"`, and accepts host control edits!
    played.tap_id("toggle");
    let reopened = played.islands();
    assert_eq!(reopened.len(), 1, "reopened arm has one island");
    let SceneTarget::Created(reopened_field_id) = reopened[0].field else {
        panic!("expected Created field id on reopen");
    };
    assert_ne!(reopened_field_id, field_id, "reopened arm gets fresh created ids");
    assert_eq!(played.field_text("field"), "abc");

    // Drive host-drawn platform field control edit (with maxlength=6 truncation) and submit on the reopened created field.
    played.control(&reopened[0].path, reopened[0].field, primer_plan::property::words::CHANGE, Some("123456789"));
    assert_eq!(played.text_of("shown"), "123456");
    assert_eq!(played.field_text("field"), "123456");
    played.control(&reopened[0].path, reopened[0].field, primer_plan::property::words::SUBMIT, None);
    assert_eq!(played.text_of("submitted"), "123456");
}

#[test]
fn command_created_input_in_made_component_exposes_island_and_password_disabled_look() {
    let source = "\
routes nav
  home \"/\"

event client started()

component App
  on started
    go
  action go
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component SecretField
  props
    secret: string
    locked: boolean
    on_edit: action(string)
  view
    input id=\"secret\" value=secret change=on_edit type=\"password\" placeholder=\"PIN\" maxlength=4 disabled=locked label=\"PIN\" height=44

component Home
  state pin = \"\"
  state locked = false

  action set_pin(v: string)
    pin = v

  action lock
    locked = true

  view
    column gap=12 padding=24
      SecretField(secret=pin, locked=locked, on_edit=set_pin)
      text pin id=\"echo\"
      button id=\"lock\" press=lock label=\"Lock\" height=40
";
    let (plan, _names, scene) = compile_source(source);
    let _home_comp = find_component(&plan, "Home");
    let secret_comp = find_component(&plan, "SecretField");
    assert!(scene.file.is_empty(), "Stage 8a made SecretField emits zero .riv bytes");
    assert!(scene.addresses.components().is_empty(), "no scene-file hosts or artboards emitted");
    assert!(
        plan.tables()
            .elements
            .iter()
            .any(|row| row.component == secret_comp && matches!(row.at, primer_plan::ElementAt::Instance { holder: primer_plan::ObjectId(0), .. })),
        "SecretField elements must be made by command"
    );

    let mut played = Played::open(plan, scene, "started");
    let islands = played.islands();
    assert_eq!(islands.len(), 1, "placed made component input exposes one island");
    let island = &islands[0];
    assert_eq!(island.kind, 2, "password island kind is 2");
    let (SceneTarget::Created(field_id), Some(SceneTarget::Created(hint_id))) = (island.field, island.placeholder) else {
        panic!("expected created field and placeholder ids: {island:?}");
    };

    let look = played
        .player
        .scene
        .text_field_look(ObjectRef::Id(field_id), Some(ObjectRef::Id(hint_id)))
        .expect("text_field_look on made component input");
    assert!(look.obscured);
    assert_eq!(look.max_characters, 4);
    assert!(!look.disabled);

    // Edit through host control API with Created field id.
    played.control(&island.path, island.field, primer_plan::property::words::CHANGE, Some("98765"));
    assert_eq!(played.text_of("echo"), "9876");
    assert_eq!(
        played.player.scene.scene_text(ObjectRef::Id(field_id)).expect("field text"),
        "9876"
    );

    // Toggle disabled=true and verify `text_field_look` sees `disabled: true`.
    played.tap_id("lock");
    let locked_look = played
        .player
        .scene
        .text_field_look(ObjectRef::Id(field_id), Some(ObjectRef::Id(hint_id)))
        .expect("locked text_field_look");
    assert!(locked_look.disabled);
}

#[test]
fn command_created_input_inside_children_slot_mounts_types_submits_and_drops() {
    let source = "\
routes nav
  home \"/\"

event client started()

component App
  on started
    go
  action go
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Card
  slot
  props
    open: boolean
  view
    column width=300 gap=8
      box height=24
        text \"CardTop\"
      if open
        children
      box height=24
        text \"CardBottom\"

component Outer
  slot
  props
    open: boolean
  view
    column
      Card(open=open)
        children

component Home
  state open = true
  state text_val = \"\"
  state submitted = \"\"

  action rename(v: string)
    text_val = (v == \"A\" ? \"a\" : v)

  action done
    submitted = text_val

  action toggle
    open = not open

  view
    column gap=12 padding=24
      Outer(open=open)
        input id=\"slotted\" value=text_val change=rename submit=done placeholder=\"In slot\" maxlength=6 label=\"Slotted\" height=44
      text text_val id=\"shown\"
      text submitted id=\"submitted\"
      button id=\"toggle\" press=toggle label=\"Toggle\" height=40
";
    let (plan, _names, scene) = compile_source(source);
    let mut played = Played::open(plan, scene, "started");

    // 1. Slotted `<input>` exposes a command-created island through `Outer -> Card -> children`.
    let islands = played.islands();
    assert_eq!(islands.len(), 1, "slotted input must expose one island");
    let first = islands[0].clone();
    let (SceneTarget::Created(first_box), SceneTarget::Created(first_field), Some(SceneTarget::Created(first_hint))) =
        (first.r#box, first.field, first.placeholder)
    else {
        panic!("expected command-created slotted island ids, got {first:?}");
    };
    assert_ne!(first_box, first_field);

    let look = played
        .player
        .scene
        .text_field_look(ObjectRef::Id(first_field), Some(ObjectRef::Id(first_hint)))
        .expect("text_field_look on slotted command-created input");
    assert_eq!(look.max_characters, 6);

    // 2. Host control edit with action transform ("A" -> "a") writes back to created `TextInput`.
    played.control(&first.path, first.field, primer_plan::property::words::CHANGE, Some("A"));
    assert_eq!(played.text_of("shown"), "a");
    assert_eq!(
        played.player.scene.scene_text(ObjectRef::Id(first_field)).expect("scene text"),
        "a"
    );

    // 3. Engine keyboard typing + Enter submit deliver cleanly through `field_heard`.
    played.tap_id("slotted");
    played.focus_step(vec![EngineFocusInput::InsertText("bc".to_owned())]);
    assert_eq!(played.text_of("shown"), "abc");
    played.focus_step(vec![EngineFocusInput::Submit]);
    assert_eq!(played.text_of("submitted"), "abc");

    // 4. Close the conditional slot -> island clears; reopen -> fresh created id works.
    played.tap_id("toggle");
    assert!(played.islands().is_empty(), "closing conditional slot must clear slotted input island");
    played.tap_id("toggle");
    let reopened = played.islands();
    assert_eq!(reopened.len(), 1, "reopening conditional slot restores slotted input island");
    let SceneTarget::Created(reopened_field) = reopened[0].field else {
        panic!("expected Created field on reopen: {:?}", reopened[0]);
    };
    assert_ne!(reopened_field, first_field, "reopened slotted input must have fresh created id");
    played.control(&reopened[0].path, reopened[0].field, primer_plan::property::words::CHANGE, Some("slotok"));
    assert_eq!(played.text_of("shown"), "slotok");
}

/// Live end-to-end engine test for Workstream D1 + R1:
/// - `toggle` tap flips `checked` via `surface_press_heard`
/// - `slider` pointer drag emits `EnginePressKind::Slide` and updates state via `surface_slide_heard` (clamped & snapped)
/// - `input appearance="custom"` is excluded from platform islands, appears in `surface_drawn_fields`, and enforces `maxlength` on engine edits.
#[test]
fn engine_drawn_toggle_slider_drag_and_custom_input_end_to_end() {
    let source = "\
routes nav
  home \"/\"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state alerts = false
  state volume = 20
  state note = \"\"

  action set_alerts(on: boolean)
    alerts = on

  action set_volume(v: number)
    volume = v

  action set_note(t: string)
    note = t

  view
    column gap=16 padding=24
      toggle id=\"tog\" checked=alerts change=set_alerts label=\"Alerts\"
      slider id=\"sld\" value=volume min=0 max=100 step=5 change=set_volume label=\"Volume\" width=200 height=32
      input id=\"custom_in\" value=note change=set_note label=\"Note\" maxlength=5 appearance=\"custom\" height=44
      text `${alerts ? \"true\" : \"false\"}|${volume}|${note}` id=\"summary\"
";
    let (plan, names, scene) = compile_source(source);
    let mut played = Played::open(plan, scene, "started");

    // 1. None of these custom controls are platform islands; custom `input` is a drawn field.
    assert!(played.islands().is_empty(), "custom controls must not emit platform islands");
    let drawn_count = {
        let state = played.state.borrow();
        let stacked = stack(state.record.as_ref());
        let top = stacked.last().expect("top");
        let comp = state.component_of(&stacked, &[], top.instance);
        state
            .fields
            .surface_drawn_fields(&state.plan, &state.view, comp, top.instance)
            .expect("drawn fields")
            .len()
    };
    assert_eq!(drawn_count, 1, "expected 1 drawn field for `input appearance=\"custom\"`");
    assert_eq!(played.text_of("summary"), "false|20|");

    // 2. Tap engine-drawn `toggle` -> flips `alerts` to true.
    played.tap_id("tog");
    assert_eq!(played.text_of("summary"), "true|20|");

    // 3. Drag engine-drawn `slider` across its track -> `EnginePressKind::Slide` -> snaps to step=5.
    let [left, top, w, h] = common::bounds_by_name(&played.player.scene, "sld").expect("live slider box");
    let cy = top + h * 0.5;
    played.step_with(EngineStepInput {
        pointer_events: vec![
            EnginePointerEvent::Down { x: left + w * 0.50, y: cy, pointer_id: 0 },
            EnginePointerEvent::Move { x: left + w * 0.73, y: cy, dt: FRAME, pointer_id: 0 },
            EnginePointerEvent::Up { x: left + w * 0.73, y: cy, pointer_id: 0 },
        ],
        dt: FRAME,
        ..EngineStepInput::default()
    });
    played.step_frames(2);
    assert_eq!(played.text_of("summary"), "true|75|");

    // 4. Engine typing into `input appearance="custom"` enforces `maxlength=5`.
    played.tap_id("custom_in");
    played.focus_step(vec![EngineFocusInput::InsertText("abcdefg".to_owned())]);
    assert_eq!(played.text_of("summary"), "true|75|abcde");

    // 5. P2-2: `surface_slide_heard` rejects non-finite normalized values without sliding to 0.
    {
        let state = played.state.borrow();
        let stacked = stack(state.record.as_ref());
        let top = stacked.last().expect("top");
        let comp = state.component_of(&stacked, &[], top.instance);
        let iv = state.view.instances.iter().find(|one| one.instance == top.instance).expect("iv");
        let st = iv.state.as_ref().expect("state");
        let sld_obj = names.object(comp, "sld").expect("sld obj");
        let (sld_el, _) = state.plan.made_object(comp, sld_obj).expect("sld made_object");
        let sld_created_id = st.made_with.expect("made_with") + state.plan.instance_place(sld_el).expect("place");
        let report = nux_scene_driver::PressReport {
            target: nux_scene_driver::PressTarget::Created(sld_created_id),
            path: &[],
        };
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(
                nux_scene_driver::surface_slide_heard(&state.plan, &state.view, comp, top.instance, &report, bad).is_err(),
                "non-finite slide {bad} must be refused"
            );
        }
    }
}

#[test]
fn engine_drawn_select_trigger_displays_if_else_if_and_match_option_labels() {
    let source = "\
routes nav
  home \"/\"

event client started()

component App
  state tier = 2
  state mode: option<string> = some(\"fast\")
  state chosen_tier = \"growth\"
  state chosen_mode = \"some_opt\"

  on started
    open

  action open
    nav = push(nav, path(\"home\"))

  action set_tier(v: string)
    chosen_tier = v

  action set_mode(v: string)
    chosen_mode = v

  action switch_to_one
    tier = 1
    chosen_tier = \"starter\"
    mode = none
    chosen_mode = \"none_opt\"

  view
    for e in stack(nav) key=e.id
      Home(tier=tier, mode=mode, chosen_tier=chosen_tier, chosen_mode=chosen_mode, set_tier=set_tier, set_mode=set_mode, switch_to_one=switch_to_one)

component Home
  props
    tier: number
    mode: option<string>
    chosen_tier: string
    chosen_mode: string
    set_tier: action(string)
    set_mode: action(string)
    switch_to_one: action

  view
    column gap=12 padding=16
      select id=\"tier_sel\" value=chosen_tier change=set_tier placeholder=\"None\" label=\"Tier\"
        if tier == 1
          option \"Starter Tier\" value=\"starter\"
        else if tier == 2
          option \"Growth Tier\" value=\"growth\"
        else
          option \"Scale Tier\" value=\"scale\"
      select id=\"mode_sel\" value=chosen_mode change=set_mode placeholder=\"None\" label=\"Mode\"
        match mode
          case some(m)
            option \"Fast Engine\" value=\"some_opt\"
          case none
            option \"Default Engine\" value=\"none_opt\"
      button id=\"swap\" press=switch_to_one
        text \"Swap\"
";
    let (plan, names, scene) = compile_source(source);
    let mut played = Played::open(plan, scene, "started");

    // Verify `CONTROL_SELECT_DISPLAY` evaluated both `if / else if` and `match` labels!
    let read_display = |played: &Played, name: &str| -> String {
        let state = played.state.borrow();
        let stacked = stack(state.record.as_ref());
        let top = stacked.last().expect("top");
        let comp = state.component_of(&stacked, &[], top.instance);
        let t = state.plan.tables();
        let iv = state.view.instances.iter().find(|one| one.instance == top.instance).expect("iv");
        let st = iv.state.as_ref().expect("state");
        let obj = names.object(comp, name).expect("select obj");
        let bindings = t.bindings_of(comp).expect("bindings");
        let offset = bindings
            .iter()
            .position(|b| b.object == obj && t.string(b.key) == Some(primer_plan::property::words::CONTROL_SELECT_DISPLAY))
            .expect("display binding");
        match st.written.get(offset).and_then(Option::as_ref) {
            Some(primer_plan::Value::Text(s)) => s.clone(),
            other => panic!("expected text display for {name}, got {other:?}"),
        }
    };

    assert_eq!(read_display(&played, "tier_sel"), "Growth Tier");
    assert_eq!(read_display(&played, "mode_sel"), "Fast Engine");

    played.tap_id("swap");
    assert_eq!(read_display(&played, "tier_sel"), "Starter Tier");
    assert_eq!(read_display(&played, "mode_sel"), "Default Engine");
}
