//! Headless real-engine tests for Stage 8 Part 1 (UNIV-7604):
//! 1. Command buffer wire encoding/decoding parity for `TAG_MOVE = 4`
//!    (`CommandRecord::Move`) and `TAG_SLEEP = 12` (`CommandRecord::Sleep`)
//!    between `nux-scene-driver` and `nux-engine`.
//! 2. Stack rows as subtrees in a single CSS-mode artboard surface: a covered
//!    row receives `Write::Sleep { asleep: true }` -> `CommandRecord::Sleep(true)`
//!    (leaving draw, pressable hit, focus, semantic, and active video lists
//!    while keeping its state) and wakes on reveal via `CommandRecord::Sleep(false)`.
//! 3. Carried `transferable` component uses (lifting `SceneFileGate::CarriedUse`):
//!    both ends compile to `ArmRoute::Created` (`Shows::Component`), and
//!    `EventKind::Carried` drops the replaced placeholder, moves the living
//!    component's command-built subtree by `CommandRecord::Move` (`Write::MoveId`)
//!    between two stack rows without duplicating objects or resetting state,
//!    applies the destination site's `site_constants`, and creates a fresh copy
//!    in the vacated slot.
#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::unwrap_used)]

mod common;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use primer_compile::{Asset, AssetKind, Header, Scene, compile_with_scene_in};
use nux_machine::{
    Counts, Effect, Environment, Event, EventKind, Heard, Held, Instance, Key, Known, KnownFact,
    KnownItem, Moment, ObjectRef, Record, RecordId, Side, Step, Trigger, View, Write, begin, step,
};
use primer_plan::{
    ArmRoute, ComponentId, ObjectId, On, Plan, RegionId, RegionKind, SceneNames, Shows, Value,
};
use nux_scene_driver::commands::{Command as DriverCommand, Reference, encode};
use nux_scene_driver::{Operation, SurfaceAssetKind, surface_assets, surface_operations};
use primer_plan::property::Written;
use nux::Aabb;
use nux::engine::{
    CommandRecord, CommandStream, DriverPropertyKind, EngineDriver, EngineDriverRound, EngineFile,
    EnginePlayer, EngineStepInput, EngineWriter, HbFont, NodeFlags, NodeIdx, NodeKind,
    ObjectRef as EngineObjectRef, OwnedPropertyValue, VideoAssetEntry,
};
use nux_render_api::{PersistentFactory, RecordingFactory};

const HEADER: Header<'static> = Header { app: "app", experience: "stage8-sleep-carried", version: 1 };
const FONT: &[u8] = include_bytes!("../../../fixtures/fonts/roboto-input.ttf");
const INTRO_VIDEO: Asset<'static> = Asset { path: "assets/intro.mp4", kind: AssetKind::Video { width: 320, height: 180 }, bytes: 4096 };
const FRAME: f32 = 1.0 / 60.0;
const SOLID_COLOR_TYPE_KEY: u16 = 18;
const SOLID_COLOR_VALUE_KEY: u16 = 37;
const TEXT_VALUE_RUN_TYPE_KEY: u16 = 135;
const TEXT_VALUE_RUN_TEXT_KEY: u16 = 268;

enum SurfaceOp {
    Size(f32, f32),
    Commands(Vec<u8>),
    SetCreated { id: u64, property: u16, value: Written },
}

struct BufferDriver {
    pending: Rc<RefCell<Vec<SurfaceOp>>>,
}

impl EngineDriver for BufferDriver {
    fn drive(&mut self, _round: EngineDriverRound<'_>, scene: &mut EngineWriter<'_>) -> Result<(), String> {
        let root = EngineObjectRef::Loaded(0);
        for op in self.pending.borrow_mut().drain(..) {
            match op {
                SurfaceOp::Size(w, h) => {
                    scene.set_number(root, 7, w);
                    scene.set_number(root, 8, h);
                }
                SurfaceOp::Commands(buffer) => {
                    scene
                        .apply_command_buffer(&buffer)
                        .map_err(|e| format!("apply_command_buffer: {e:?}"))?;
                }
                SurfaceOp::SetCreated { id, property, value } => {
                    common::write_operation(
                        scene,
                        &Operation::SetCreated { path: Vec::new(), id, property, value },
                    )?;
                }
            }
        }
        Ok(())
    }
}

/// Single-tree headless runner: drives `nux-machine` + `nux-scene-driver`
/// (`surface_operations`) against one CSS-mode `EnginePlayer` surface
/// through `EngineWriter::apply_command_buffer` in `nux-engine`.
struct SurfaceRunner {
    plan: Plan,
    names: SceneNames,
    record: Record,
    view: View,
    _file: EngineFile,
    player: EnginePlayer,
    pending: Rc<RefCell<Vec<SurfaceOp>>>,
    factory: PersistentFactory<RecordingFactory>,
    now: i64,
    /// Command-built root id(s) created for each presented instance, kept so a
    /// popped row can be dropped once any carry out of it has completed.
    row_roots: Vec<(Instance, Vec<u64>)>,
    /// Popped rows whose roots have not yet been dropped from the surface
    /// (retained until `drop_popped` so a `Carried` step can move out of them).
    pending_pop_drops: Vec<Instance>,
}

impl SurfaceRunner {
    fn open(files: &[(&str, &str)], assets: &[Asset<'_>], width: f32, height: f32) -> (Self, Vec<Effect>) {
        let (plan, names, Scene { file: bytes, assets: wanted_assets, .. }) =
            compile_with_scene_in(files, assets, &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(files)));
        assert!(bytes.is_empty(), "Stage 8b-1 emits zero .riv scene bytes for presentation=\"move\"");
        let factory = PersistentFactory::new(RecordingFactory::new());
        let mut file = EngineFile::new_empty(width, height).expect("empty surface");
        let default_font = HbFont::decode(FONT).expect("decode font");
        file.set_default_font(default_font.clone());
        for spec in surface_assets(&wanted_assets) {
            match spec.kind {
                SurfaceAssetKind::Font => {
                    file.register_font(spec.name, default_font.clone());
                }
                SurfaceAssetKind::Video => {
                    let w = if spec.width > 0 { spec.width as f32 } else { 1.0 };
                    let h = if spec.height > 0 { spec.height as f32 } else { 1.0 };
                    file.register_video(
                        spec.name,
                        VideoAssetEntry {
                            asset_id: u32::MAX,
                            source_key: spec.name.to_owned(),
                            content_type: "video/mp4".to_owned(),
                            duration: 0.0,
                            width: w,
                            height: h,
                            encoded_bytes: Some(b"ftypmp42".to_vec()),
                        },
                    );
                }
                SurfaceAssetKind::Image => {
                    let w = if spec.width > 0 { spec.width as f32 } else { 1.0 };
                    let h = if spec.height > 0 { spec.height as f32 } else { 1.0 };
                    file.register_image_placeholder(spec.name, w, h);
                }
                other => panic!("unexpected surface asset {other:?}"),
            }
        }

        // Start the machine on `started`.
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
            Moment(1_000),
            RecordId(1),
            None,
        )
        .expect("begin");
        let start_result = step(
            &plan,
            begun.record,
            View { environment: Environment::default(), shared_surface: true, ..View::default() },
            begun.event,
        );
        assert_eq!(start_result.record.ended(), None, "start ended: {:?}", start_result.record.ended());
        let record = start_result.record;
        let view = start_result.view;
        let effects = start_result.effects;

        // Open the empty surface's single CSS-mode artboard (artboard 0).
        let mut player = file.instantiate(0).expect("empty surface artboard 0");
        let pending = Rc::new(RefCell::new(vec![SurfaceOp::Size(width, height)]));
        player.set_driver(Some(Box::new(BufferDriver { pending: pending.clone() })));

        let mut runner = Self {
            plan,
            names,
            record,
            view,
            _file: file,
            player,
            pending,
            factory,
            now: 2_000,
            row_roots: Vec::new(),
            pending_pop_drops: Vec::new(),
        };
        runner.apply_effects(&effects);
        runner.advance();
        (runner, effects)
    }

    fn command_slot(&self, id: u64) -> Option<u32> {
        self.player.scene.command_slot(id)
    }

    fn active_video_count(&self) -> usize {
        self.player.scene.visible_videos(Aabb::new(0.0, 0.0, 390.0, 844.0)).len()
    }

    fn deliver(&mut self, kind: EventKind) -> Vec<Effect> {
        let event = Event {
            now: Moment(self.now),
            side: Side::Client,
            plan: self.plan.name(),
            generation: self.record.generation(),
            kind,
        };
        self.now += 1_000;
        let result = step(&self.plan, self.record.clone(), self.view.clone(), event);
        assert_eq!(result.record.ended(), None, "unexpected ending: {:?}", result.record.ended());
        self.record = result.record;
        self.view = result.view;
        self.apply_effects(&result.effects);
        self.advance();
        result.effects
    }

    fn apply_effects(&mut self, effects: &[Effect]) {
        for effect in effects {
            match effect {
                Effect::Pop { instance } => {
                    self.pending_pop_drops.push(*instance);
                }
                Effect::Scene { instance, writes } => {
                    for write in writes {
                        if let Write::Create {
                            id,
                            parent: Some(ObjectRef::File(ObjectId(0))),
                            ..
                        } = write
                        {
                            match self.row_roots.iter_mut().find(|(inst, _)| inst == instance) {
                                Some((_, roots)) => roots.push(*id),
                                None => self.row_roots.push((*instance, vec![*id])),
                            }
                        }
                    }
                    let ops = surface_operations(writes).expect("surface operations");
                    for op in ops {
                        match op {
                            Operation::Commands { path, buffer } => {
                                assert!(path.is_empty(), "single-surface command buffer must target root artboard");
                                self.pending.borrow_mut().push(SurfaceOp::Commands(buffer));
                            }
                            Operation::SetCreated { path, id, property, value } => {
                                assert!(path.is_empty(), "single-surface set_created must target root artboard");
                                self.pending.borrow_mut().push(SurfaceOp::SetCreated { id, property, value });
                            }
                            other => panic!("unexpected non-command operation in single-tree surface: {other:?}"),
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Drop any popped rows' root elements from the surface artboard (called by
    /// the host once a leaving step and any `Carried` move out of it have run).
    fn drop_popped(&mut self) {
        let popped = core::mem::take(&mut self.pending_pop_drops);
        let mut cmds = Vec::new();
        for inst in popped {
            if let Some(pos) = self.row_roots.iter().position(|(held, _)| *held == inst) {
                let (_, roots) = self.row_roots.remove(pos);
                for id in roots {
                    if self.command_slot(id).is_some() {
                        cmds.push(DriverCommand::Drop { element: Reference::Id(id), exit: None });
                    }
                }
            }
        }
        if !cmds.is_empty() {
            let buffer = encode(&cmds).expect("encode popped drops");
            self.pending.borrow_mut().push(SurfaceOp::Commands(buffer));
            self.advance();
        }
    }

    fn advance(&mut self) {
        self.step_by(FRAME);
    }

    fn step_by(&mut self, dt: f32) {
        self.player
            .step(&EngineStepInput { dt, ..EngineStepInput::default() })
            .expect("surface player step");
    }

    fn component_id(&self, name: &str) -> ComponentId {
        common::component_by_name(&self.plan, name)
    }

    fn tap(&mut self, instance: Instance, path: Vec<Step>, component_name: &str, object_name: &str) -> Vec<Effect> {
        let comp = self.component_id(component_name);
        let object = self.names.object(comp, object_name).unwrap_or_else(|| panic!("missing object {object_name} in {component_name}"));
        let t = self.plan.tables();
        let handler = (0..t.handlers.len())
            .find(|&i| t.handlers[i].component == comp && t.handlers[i].object == object)
            .map(|i| primer_plan::HandlerId(u32::try_from(i).unwrap()))
            .unwrap_or_else(|| panic!("missing handler for {component_name}.{object_name}"));
        self.deliver(EventKind::Scene {
            instance,
            path,
            heard: Heard::Handler(handler),
            values: Vec::new(),
        })
    }

    fn tap_only(&mut self, instance: Instance, path: Vec<Step>, component_name: &str) -> Vec<Effect> {
        let comp = self.component_id(component_name);
        let t = self.plan.tables();
        let handlers: Vec<primer_plan::HandlerId> = (0..t.handlers.len())
            .filter(|&i| t.handlers[i].component == comp)
            .map(|i| primer_plan::HandlerId(u32::try_from(i).unwrap()))
            .collect();
        assert_eq!(handlers.len(), 1, "expected exactly one handler in {component_name}, found {handlers:?}");
        self.deliver(EventKind::Scene {
            instance,
            path,
            heard: Heard::Handler(handlers[0]),
            values: Vec::new(),
        })
    }

    fn use_region(&self, parent_name: &str, child_name: &str) -> RegionId {
        let t = self.plan.tables();
        let parent = self.component_id(parent_name);
        let child = self.component_id(child_name);
        (0..t.regions.len())
            .find(|&i| {
                let row = &t.regions[i];
                row.component == parent
                    && row.kind == RegionKind::Use
                    && t.arms_of(RegionId(u32::try_from(i).unwrap()))
                        .unwrap_or_default()
                        .iter()
                        .any(|arm| matches!(arm.shows, Shows::Component { component, .. } if component == child))
            })
            .map(|i| RegionId(u32::try_from(i).unwrap()))
            .unwrap_or_else(|| panic!("missing use of {child_name} in {parent_name}"))
    }

    fn draw_stream(&mut self) -> String {
        self.player.refresh_layout();
        common::draw_stream_with_factory(&mut self.player, &mut self.factory)
    }

    fn text_of(&self, id: u64) -> String {
        let slot = self.command_slot(id).unwrap_or_else(|| panic!("missing command object {id}"));
        match self.player.scene.read_property(slot, TEXT_VALUE_RUN_TEXT_KEY, DriverPropertyKind::Text) {
            Some(OwnedPropertyValue::Text(text)) => text,
            other => panic!("command object {id} is not a TextValueRun: {other:?}"),
        }
    }

    fn find_text_run_under(&self, root_id: u64) -> u64 {
        let root_slot = self.command_slot(root_id).expect("root slot");
        let mut queue = VecDeque::from([root_slot]);
        while let Some(slot) = queue.pop_front() {
            let node = NodeIdx(slot);
            if self.player.scene.tree.is_idx_alive(node)
                && self.player.scene.tree.kind(node) == NodeKind::TextRun
            {
                return self.player.scene.node_command_id(slot).expect("TextRun command id");
            }
            queue.extend(self.player.scene.node_children(slot));
        }
        panic!("no TextValueRun under command root {root_id}");
    }

    fn layout_width(&self, id: u64) -> f32 {
        let slot = self.command_slot(id).unwrap_or_else(|| panic!("missing box {id}"));
        common::world_bounds(&self.player.scene, slot).expect("world bounds")[2]
    }

    fn is_sleeping(&self, id: u64) -> bool {
        let slot = self.command_slot(id).unwrap_or_else(|| panic!("missing box {id}"));
        self.player.scene.tree.any_in_ancestry_has_flag(NodeIdx(slot), NodeFlags::ASLEEP)
    }

    fn parent_slot(&self, id: u64) -> Option<u32> {
        let slot = self.command_slot(id)?;
        self.player.scene.node_parent(slot)
    }
}

/// 1. Wire encoding parity for `TAG_MOVE = 4` (`CommandRecord::Move`) and
///    `TAG_SLEEP = 12` (`CommandRecord::Sleep`) between `nux-scene-driver::commands`
///    and `nux::engine::CommandStream::validate`.
#[test]
fn command_buffer_encodes_move_and_sleep_matching_runtime_decoder() {
    let batch = vec![
        DriverCommand::Move {
            id: Reference::Id(10),
            parent: Reference::Id(20),
            after: None,
        },
        DriverCommand::Move {
            id: Reference::Id(11),
            parent: Reference::Loaded(0),
            after: Some(Reference::Id(10)),
        },
        DriverCommand::Sleep {
            ids: vec![Reference::Id(1), Reference::Id(99)],
            asleep: true,
        },
        DriverCommand::Sleep {
            ids: vec![Reference::Id(1)],
            asleep: false,
        },
    ];
    let bytes = encode(&batch).expect("encode Move and Sleep");
    let stream = CommandStream::validate(&bytes).expect("engine decodes Move and Sleep");
    let decoded: Vec<CommandRecord<'_>> = stream.iter().map(|(_, rec)| rec).collect();
    assert_eq!(decoded.len(), 4);
    assert_eq!(
        decoded[0],
        CommandRecord::Move {
            id: EngineObjectRef::Id(10),
            parent: EngineObjectRef::Id(20),
            after: None,
        }
    );
    assert_eq!(
        decoded[1],
        CommandRecord::Move {
            id: EngineObjectRef::Id(11),
            parent: EngineObjectRef::Loaded(0),
            after: Some(EngineObjectRef::Id(10)),
        }
    );
    match decoded[2] {
        CommandRecord::Sleep { asleep: true, ids } => {
            assert_eq!(
                ids.iter().collect::<Vec<_>>(),
                vec![EngineObjectRef::Id(1), EngineObjectRef::Id(99)]
            );
        }
        other => panic!("expected Sleep(true), got {other:?}"),
    }
    match decoded[3] {
        CommandRecord::Sleep { asleep: false, ids } => {
            assert_eq!(ids.iter().collect::<Vec<_>>(), vec![EngineObjectRef::Id(1)]);
        }
        other => panic!("expected Sleep(false), got {other:?}"),
    }
}

/// 2. Covered stack row sleeps (`Command::Sleep(true)`) — leaving draw,
///    pressable/hit, focus, and active video lists while preserving its state —
///    and wakes (`Command::Sleep(false)`) when the covering row pops.
#[test]
fn covered_stack_row_sleeps_and_wakes_preserving_state_and_leaving_derived_lists() {
    let main = r##"routes nav
  plans "/"
  checkout "/checkout"

event client started()

component App
  on started
    begin

  action begin
    nav = push(nav, path("plans"))

  action next
    nav = push(nav, path("checkout"))

  action back_out
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "plans"
        Plans(next=next)  presentation="cover"
      if e.name == "checkout"
        Checkout(back=back_out)  presentation="custom"

component Plans
  props
    next: action

  state taps = 0

  action bump
    taps = taps + 1

  view
    column width=390 height=844 background-color="#112233"
      button id="bump" press=bump width=200 height=48 background-color="#2266aa"
        text `${taps} taps` id="count"
      video "assets/intro.mp4" width=160 height=90
      button id="next" press=next width=200 height=48
        text "Next"

component Checkout
  props
    back: action

  view
    column width=390 height=844 background-color="#445566"
      button press=back width=200 height=48 background-color="#aa4422"
        text "Back"
"##;

    let (mut runner, _) = SurfaceRunner::open(&[("main.pr", main)], &[INTRO_VIDEO], 390.0, 844.0);
    let plans_inst = runner.record.stack()[0].instance;
    let plans_root = runner.view.of(plans_inst).unwrap().state.as_ref().unwrap().made_with.expect("Plans is command-built");
    assert!(!runner.view.of(plans_inst).unwrap().asleep, "top row starts awake");
    assert!(!runner.is_sleeping(plans_root), "runtime root box starts awake");
    assert_eq!(runner.active_video_count(), 1, "Plans video is listed while awake");

    // Mutate state on Plans before covering it.
    let plans_text_id = runner.find_text_run_under(plans_root);
    assert_eq!(runner.text_of(plans_text_id), "0 taps");
    runner.tap(plans_inst, vec![], "Plans", "bump");
    assert_eq!(runner.text_of(plans_text_id), "1 taps");
    let awake_stream = runner.draw_stream();
    assert!(
        awake_stream.contains("ff112233") || awake_stream.contains("112233") || awake_stream.contains("4279312947"),
        "Plans background draws while awake:\n{awake_stream}"
    );

    // Push Checkout (in-scene move): Plans must receive `Write::Sleep { asleep: true }`.
    let push_effects = runner.tap(plans_inst, vec![], "Plans", "next");
    let checkout_inst = runner.record.stack()[1].instance;
    assert_ne!(plans_inst, checkout_inst);
    assert!(runner.view.of(plans_inst).unwrap().asleep, "covered Plans view marked asleep");
    assert!(!runner.view.of(checkout_inst).unwrap().asleep, "top Checkout view awake");
    let plans_sleep_writes: Vec<_> = push_effects
        .iter()
        .filter_map(|e| match e {
            Effect::Scene { instance, writes } if *instance == plans_inst => Some(writes),
            _ => None,
        })
        .flatten()
        .filter(|w| matches!(w, Write::Sleep { asleep: true, .. }))
        .collect();
    assert_eq!(plans_sleep_writes.len(), 1, "Plans emitted exactly one Sleep(true): {push_effects:?}");

    // Verify runtime derived lists updated: Plans is sleeping and its video left `artboard_videos`.
    let checkout_root = runner.view.of(checkout_inst).unwrap().state.as_ref().unwrap().made_with.expect("Checkout is command-built");
    assert!(checkout_root > plans_root, "in-scene Checkout allocates non-colliding CommandIds above Plans");
    assert!(runner.is_sleeping(plans_root), "runtime marked Plans root sleeping");
    assert!(!runner.is_sleeping(checkout_root), "runtime keeps Checkout root awake");
    assert_eq!(runner.active_video_count(), 0, "sleeping Plans video leaves active video listing");

    // Verify draw list only draws Checkout (not sleeping Plans).
    let covered_stream = runner.draw_stream();
    assert!(
        !covered_stream.contains("ff112233") && !covered_stream.contains("112233") && !covered_stream.contains("4279312947"),
        "sleeping Plans background is excluded from draw list:\n{covered_stream}"
    );
    assert!(
        covered_stream.contains("ff445566") || covered_stream.contains("445566") || covered_stream.contains("4282668390"),
        "awake Checkout background draws:\n{covered_stream}"
    );

    // Pop Checkout: Plans wakes (`Write::Sleep { asleep: false }`) and preserves its state.
    let pop_effects = runner.tap_only(checkout_inst, vec![], "Checkout");
    runner.drop_popped();
    assert!(!runner.view.of(plans_inst).unwrap().asleep, "revealed Plans view marked awake");
    let plans_wake_writes: Vec<_> = pop_effects
        .iter()
        .filter_map(|e| match e {
            Effect::Scene { instance, writes } if *instance == plans_inst => Some(writes),
            _ => None,
        })
        .flatten()
        .filter(|w| matches!(w, Write::Sleep { asleep: false, .. }))
        .collect();
    assert_eq!(plans_wake_writes.len(), 1, "Plans emitted exactly one Sleep(false): {pop_effects:?}");

    assert!(!runner.is_sleeping(plans_root), "runtime woke Plans root");
    assert_eq!(runner.active_video_count(), 1, "woken Plans video returns to active video listing");
    assert_eq!(runner.text_of(plans_text_id), "1 taps", "Plans state preserved across sleep and wake");
    let woken_stream = runner.draw_stream();
    assert!(
        woken_stream.contains("ff112233") || woken_stream.contains("112233") || woken_stream.contains("4279312947"),
        "woken Plans background draws again:\n{woken_stream}"
    );

    // Tapping Plans after wake continues from its preserved state.
    runner.tap(plans_inst, vec![], "Plans", "bump");
    assert_eq!(runner.text_of(plans_text_id), "2 taps");
}

/// 3. Carried `transferable` component use moves between two command-built
///    stack rows by `Command::Move` (`Write::MoveId`) without resetting its
///    state or duplicating objects, updates `site_constants` (`width=`), and
///    moves cleanly back on `back`.
#[test]
fn carried_component_moves_between_two_stack_rows_by_command_preserving_state_and_ids() {
    let main = r##"routes nav
  plans "/"
  checkout "/checkout"

event client started()

component App
  on started
    begin

  action begin
    nav = push(nav, path("plans"))

  action next
    nav = push(nav, path("checkout"))

  action back_out
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "plans"
        Plans(next=next)  presentation="cover"
      if e.name == "checkout"
        Checkout(back=back_out)  presentation="custom"

component Progress transferable
  state taps = 0

  action tap
    taps = taps + 1

  view
    button id="tap" press=tap height=40 background-color="#c05020"
      text `${taps} taps` id="count"

component Plans
  props
    next: action

  view
    column width=390 height=844
      Progress id="progress" shared-element="progress" width=120
      button id="next" press=next width=200 height=48
        text "Next"

component Checkout
  props
    back: action

  view
    column width=390 height=844
      Progress id="progress" shared-element="progress" width=240
      button press=back width=200 height=48
        text "Back"
"##;

    let (mut runner, _) = SurfaceRunner::open(&[("main.pr", main)], &[], 390.0, 844.0);

    // Verify `SceneFileGate::CarriedUse` is lifted: both uses of Progress take `ArmRoute::Created`.
    let progress_comp = runner.component_id("Progress");
    let plans_comp = runner.component_id("Plans");
    let checkout_comp = runner.component_id("Checkout");
    assert!(runner.plan.transition(plans_comp).is_none(), "Plans has no transition entry");
    assert!(runner.plan.transition(checkout_comp).is_some(), "Checkout has presentation transition");
    assert!(
        runner
            .plan
            .tables()
            .arms
            .iter()
            .filter(|arm| matches!(arm.shows, Shows::Component { component, .. } if component == progress_comp))
            .all(|arm| arm.route == ArmRoute::Created),
        "both carried uses of Progress take ArmRoute::Created"
    );

    let plans_use = vec![Step { region: runner.use_region("Plans", "Progress"), key: Key::Arm(0) }];
    let checkout_use = vec![Step { region: runner.use_region("Checkout", "Progress"), key: Key::Arm(0) }];

    let plans_inst = runner.record.stack()[0].instance;
    let plans_root = runner.view.of(plans_inst).unwrap().state.as_ref().unwrap().made_with.expect("Plans root");
    let orig_progress_id = runner
        .view
        .of(plans_inst)
        .unwrap()
        .nested
        .iter()
        .find(|n| n.step == plans_use[0])
        .and_then(|n| n.state.made_with)
        .expect("Progress made_with on Plans");
    let orig_text_id = runner.find_text_run_under(orig_progress_id);
    assert_eq!(runner.text_of(orig_text_id), "0 taps");
    assert!(
        (runner.layout_width(orig_progress_id) - 120.0).abs() < 0.5,
        "width on Plans is 120, got {}",
        runner.layout_width(orig_progress_id)
    );

    // Tap Progress twice on Plans.
    runner.tap(plans_inst, plans_use.clone(), "Progress", "tap");
    runner.tap(plans_inst, plans_use.clone(), "Progress", "tap");
    assert_eq!(runner.text_of(orig_text_id), "2 taps");

    // Push Checkout: Plans sleeps, Checkout creates its row + placeholder Progress.
    runner.tap(plans_inst, vec![], "Plans", "next");
    let checkout_inst = runner.record.stack()[1].instance;
    let checkout_root = runner.view.of(checkout_inst).unwrap().state.as_ref().unwrap().made_with.expect("Checkout root");
    let placeholder_id = runner
        .view
        .of(checkout_inst)
        .unwrap()
        .nested
        .iter()
        .find(|n| n.step == checkout_use[0])
        .and_then(|n| n.state.made_with)
        .expect("placeholder Progress on Checkout");
    assert_ne!(placeholder_id, orig_progress_id, "placeholder has a distinct CommandId");
    assert!(runner.command_slot(placeholder_id).is_some());

    // Carry living Progress from Plans into Checkout by command.
    let carry_effects = runner.deliver(EventKind::Carried {
        into: checkout_inst,
        into_path: checkout_use.clone(),
        from: plans_inst,
        from_path: plans_use.clone(),
    });
    let checkout_writes: Vec<&Write> = carry_effects
        .iter()
        .filter_map(|e| match e {
            Effect::Scene { instance, writes } if *instance == checkout_inst => Some(writes.iter()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(
        checkout_writes.iter().any(|w| matches!(w, Write::Drop { id, exit: None, .. } if *id == placeholder_id)),
        "Checkout drops replaced placeholder {placeholder_id}: {checkout_writes:?}"
    );
    assert!(
        checkout_writes
            .iter()
            .any(|w| matches!(w, Write::MoveId { id, parent: ObjectRef::Id(parent), .. } if *id == orig_progress_id && *parent == checkout_root)),
        "Checkout moves living Progress {orig_progress_id} into Checkout column {checkout_root}: {checkout_writes:?}"
    );
    assert!(
        checkout_writes.iter().all(|w| !matches!(w, Write::Create { .. })),
        "Checkout must not duplicate Progress objects with Create: {checkout_writes:?}"
    );

    // Verify in real nux-runtime:
    // - Placeholder is gone (no duplicates).
    // - Living Progress kept its exact CommandId, moved under Checkout, woke up,
    //   kept its "2 taps" state, and adopted Checkout's site_constants width=240.
    // - Vacated slot in sleeping Plans received a fresh replacement copy.
    assert!(runner.command_slot(placeholder_id).is_none(), "replaced placeholder was dropped from runtime");
    assert!(runner.command_slot(orig_progress_id).is_some(), "carried Progress kept its CommandId");
    let checkout_slot = runner.command_slot(checkout_root).unwrap();
    assert_eq!(runner.parent_slot(orig_progress_id), Some(checkout_slot), "carried Progress is now parented under Checkout");
    assert!(!runner.is_sleeping(orig_progress_id), "carried Progress woke when moved out of sleeping Plans into awake Checkout");
    assert_eq!(runner.text_of(orig_text_id), "2 taps", "carried Progress kept its live state");
    assert!(
        (runner.layout_width(orig_progress_id) - 240.0).abs() < 0.5,
        "carried Progress adopted Checkout's site_constants width=240, got {}",
        runner.layout_width(orig_progress_id)
    );
    let replacement_id = runner
        .view
        .of(plans_inst)
        .unwrap()
        .nested
        .iter()
        .find(|n| n.step == plans_use[0])
        .and_then(|n| n.state.made_with)
        .expect("fresh replacement Progress on Plans");
    assert!(replacement_id > placeholder_id, "vacated Plans slot created fresh Progress with new id");
    assert!(runner.command_slot(replacement_id).is_some());

    // Tap carried Progress again on Checkout -> 3 taps.
    runner.tap(checkout_inst, checkout_use.clone(), "Progress", "tap");
    assert_eq!(runner.text_of(orig_text_id), "3 taps");

    // Pop Checkout, carry Progress back to Plans, then drop leaving Checkout row.
    runner.tap_only(checkout_inst, vec![], "Checkout");
    let back_carry = runner.deliver(EventKind::Carried {
        into: plans_inst,
        into_path: plans_use.clone(),
        from: checkout_inst,
        from_path: checkout_use,
    });
    let plans_back_writes: Vec<&Write> = back_carry
        .iter()
        .filter_map(|e| match e {
            Effect::Scene { instance, writes } if *instance == plans_inst => Some(writes.iter()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(
        plans_back_writes.iter().any(|w| matches!(w, Write::Drop { id, exit: None, .. } if *id == replacement_id)),
        "Plans drops replacement {replacement_id}: {plans_back_writes:?}"
    );
    assert!(
        plans_back_writes
            .iter()
            .any(|w| matches!(w, Write::MoveId { id, parent: ObjectRef::Id(parent), .. } if *id == orig_progress_id && *parent == plans_root)),
        "Plans moves living Progress {orig_progress_id} back under Plans column {plans_root}: {plans_back_writes:?}"
    );
    runner.drop_popped();

    // Living Progress survived dropping Checkout, returned to Plans with width=120 and "3 taps".
    assert!(runner.command_slot(checkout_root).is_none(), "popped Checkout row dropped");
    assert!(runner.command_slot(replacement_id).is_none(), "Plans replacement dropped");
    let plans_slot = runner.command_slot(plans_root).unwrap();
    assert_eq!(runner.parent_slot(orig_progress_id), Some(plans_slot), "carried Progress returned under Plans");
    assert_eq!(runner.text_of(orig_text_id), "3 taps", "state preserved on return trip");
    assert!(
        (runner.layout_width(orig_progress_id) - 120.0).abs() < 0.5,
        "Plans site_constants width=120 restored on return, got {}",
        runner.layout_width(orig_progress_id)
    );

    // One more tap on Plans continues to "4 taps".
    runner.tap(plans_inst, plans_use, "Progress", "tap");
    assert_eq!(runner.text_of(orig_text_id), "4 taps");
}

/// 4a. Finding #5 (UNIV-8304): cached destination `site_targets` bindings
///     (`width=(w)`) re-write onto the carried element even when the
///     destination's binding value did not change from what was written to the
///     placeholder.
#[test]
fn carried_component_reapplies_cached_dynamic_site_targets() {
    let main = r##"routes nav
  plans "/"
  checkout "/checkout"

event client started()

component App
  on started
    begin

  action begin
    nav = push(nav, path("plans"))

  action next
    nav = push(nav, path("checkout"))

  view
    for e in stack(nav) key=e.id
      if e.name == "plans"
        Plans(next=next)  presentation="cover"
      if e.name == "checkout"
        Checkout  presentation="custom"

component Badge transferable
  state taps = 0

  action tap
    taps = taps + 1

  view
    button id="tap" press=tap height=40 background-color="#c05020"
      text `${taps} taps` id="count"

component Plans
  props
    next: action

  state w = 120

  view
    column width=390 height=844
      Badge id="badge" shared-element="badge" width=(w)
      button id="next" press=next width=200 height=48
        text "Next"

component Checkout
  state w = 240

  view
    column width=390 height=844
      Badge id="badge" shared-element="badge" width=(w)
"##;

    let (mut runner, _) = SurfaceRunner::open(&[("main.pr", main)], &[], 390.0, 844.0);
    let plans_use = vec![Step { region: runner.use_region("Plans", "Badge"), key: Key::Arm(0) }];
    let checkout_use = vec![Step { region: runner.use_region("Checkout", "Badge"), key: Key::Arm(0) }];

    let plans_inst = runner.record.stack()[0].instance;
    let orig_root = runner
        .view
        .of(plans_inst)
        .unwrap()
        .nested
        .iter()
        .find(|n| n.step == plans_use[0])
        .and_then(|n| n.state.made_with)
        .expect("Badge root");
    let orig_text_id = runner.find_text_run_under(orig_root);
    assert!((runner.layout_width(orig_root) - 120.0).abs() < 0.5);

    runner.tap(plans_inst, plans_use.clone(), "Badge", "tap");
    assert_eq!(runner.text_of(orig_text_id), "1 taps");

    // Push Checkout (creates placeholder Badge with dynamic width=(w)=240, caching 240).
    runner.tap(plans_inst, vec![], "Plans", "next");
    let checkout_inst = runner.record.stack()[1].instance;
    let checkout_root = runner.view.of(checkout_inst).unwrap().state.as_ref().unwrap().made_with.expect("Checkout root");

    // Carry Badge from Plans (width=120) into Checkout (cached width=240).
    runner.deliver(EventKind::Carried {
        into: checkout_inst,
        into_path: checkout_use,
        from: plans_inst,
        from_path: plans_use,
    });
    assert_eq!(runner.parent_slot(orig_root), runner.command_slot(checkout_root));
    assert_eq!(runner.text_of(orig_text_id), "1 taps", "live state preserved");
    assert!(
        (runner.layout_width(orig_root) - 240.0).abs() < 0.5,
        "cached destination site_targets width=(w)=240 re-applied on carry, got {}",
        runner.layout_width(orig_root)
    );
}

/// 4b. Finding #2 (UNIV-8304): a carried component whose view is
///     conditional-only (`if shown { ... }`, so `made_with == None`) still
///     drops the replaced destination placeholder and relocates its live arm
///     root by `Write::MoveId` instead of taking `make_own`.
#[test]
fn conditional_only_carried_component_drops_placeholder_and_relocates_arm_root() {
    let main = r##"routes nav
  plans "/"
  checkout "/checkout"

event client started()

component App
  on started
    begin

  action begin
    nav = push(nav, path("plans"))

  action next
    nav = push(nav, path("checkout"))

  view
    for e in stack(nav) key=e.id
      if e.name == "plans"
        Plans(next=next)  presentation="cover"
      if e.name == "checkout"
        Checkout  presentation="custom"

component Badge transferable
  state shown = true
  state taps = 0

  action tap
    taps = taps + 1

  view
    if shown
      button id="tap" press=tap width=140 height=40 background-color="#c05020"
        text `${taps} taps` id="count"

component Plans
  props
    next: action

  view
    column width=390 height=844
      Badge
      button id="next" press=next width=200 height=48
        text "Next"

component Checkout
  view
    column width=390 height=844
      Badge
"##;

    let (mut runner, _) = SurfaceRunner::open(&[("main.pr", main)], &[], 390.0, 844.0);
    let plans_use = vec![Step { region: runner.use_region("Plans", "Badge"), key: Key::Arm(0) }];
    let checkout_use = vec![Step { region: runner.use_region("Checkout", "Badge"), key: Key::Arm(0) }];

    let plans_inst = runner.record.stack()[0].instance;
    let plans_badge_state = &runner
        .view
        .of(plans_inst)
        .unwrap()
        .nested
        .iter()
        .find(|n| n.step == plans_use[0])
        .unwrap()
        .state;
    assert_eq!(plans_badge_state.made_with, None, "conditional-only Badge has made_with == None");
    let orig_arm_root = plans_badge_state.made[0].expect("conditional-only Badge arm root created");
    let orig_text_id = runner.find_text_run_under(orig_arm_root);

    runner.tap(plans_inst, plans_use.clone(), "Badge", "tap");
    assert_eq!(runner.text_of(orig_text_id), "1 taps");

    // Push Checkout (creates conditional-only placeholder Badge).
    runner.tap(plans_inst, vec![], "Plans", "next");
    let checkout_inst = runner.record.stack()[1].instance;
    let checkout_root = runner.view.of(checkout_inst).unwrap().state.as_ref().unwrap().made_with.expect("Checkout root");
    let placeholder_root = runner
        .view
        .of(checkout_inst)
        .unwrap()
        .nested
        .iter()
        .find(|n| n.step == checkout_use[0])
        .unwrap()
        .state
        .made[0]
        .expect("Checkout placeholder arm root");
    assert_ne!(placeholder_root, orig_arm_root);

    // Carry conditional-only Badge from Plans into Checkout.
    let carry_effects = runner.deliver(EventKind::Carried {
        into: checkout_inst,
        into_path: checkout_use,
        from: plans_inst,
        from_path: plans_use,
    });
    let checkout_writes: Vec<&Write> = carry_effects
        .iter()
        .filter_map(|e| match e {
            Effect::Scene { instance, writes } if *instance == checkout_inst => Some(writes.iter()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(
        checkout_writes.iter().any(|w| matches!(w, Write::Drop { id, exit: None, .. } if *id == placeholder_root)),
        "conditional-only carry drops destination placeholder {placeholder_root}: {checkout_writes:?}"
    );
    assert!(
        checkout_writes
            .iter()
            .any(|w| matches!(w, Write::MoveId { id, parent: ObjectRef::Id(parent), .. } if *id == orig_arm_root && *parent == checkout_root)),
        "conditional-only carry moves live arm root {orig_arm_root} under Checkout {checkout_root}: {checkout_writes:?}"
    );
    assert!(runner.command_slot(placeholder_root).is_none(), "placeholder dropped in runtime");
    assert_eq!(runner.parent_slot(orig_arm_root), runner.command_slot(checkout_root));
    assert_eq!(runner.text_of(orig_text_id), "1 taps", "live state preserved");
}

/// 5. Findings #6, #7, #8, #9 (UNIV-8304):
///    - A covered stack row whose view is conditional-only (`made_with == None`)
///      still sleeps when covered and wakes on reveal.
///    - Opening a new top-level arm on an already-covered row emits
///      `Write::Sleep(true)` for the newly created root so it never draws while
///      covered.
///    - Active `follow_motions` inside a `Children` slot fill are included in
///      the row's `Write::Sleep(true)` and `Write::Sleep(false)`.
///    - Carrying a component with active `follow_motions` out of a sleeping
///      row into an awake row emits `Write::Sleep(false)` for those motions.
#[test]
fn covered_conditional_row_late_root_slot_follows_and_carried_follows_sleep_and_wake() {
    let main = r##"routes nav
  plans "/"
  checkout "/checkout"

event client started()

keyframes tilt
  0% opacity=1
  100% opacity=0.4

component App
  on started
    begin

  action begin
    nav = push(nav, path("plans"))

  action next
    nav = push(nav, path("checkout"))

  action back_out
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "plans"
        Plans(next=next)  presentation="cover"
      if e.name == "checkout"
        Checkout(back=back_out)  presentation="custom"

component Wrapper
  slot

  view
    column width=300
      children

component Slider transferable
  state n = 0

  action noop
    n = n + 1

  view
    box width=120 height=40 swiperight=noop -primer-drag-timeline="--carry x" animation="tilt linear" animation-timeline="--carry"
      text "Slide"

component Plans
  props
    next: action

  state n = 0

  action noop
    n = n + 1

  view
    column width=390 height=844 background-color="#112233"
      Slider id="slider" shared-element="slider"
      Wrapper
        box width=100 height=40 swiperight=noop -primer-drag-timeline="--slot x" animation="tilt linear" animation-timeline="--slot"
          text "Slot"
      button id="next" press=next width=200 height=48
        text "Next"

component Checkout
  props
    back: action

  view
    column width=390 height=844 background-color="#445566"
      Slider id="slider" shared-element="slider"
      button press=back width=200 height=48
        text "Back"
"##;

    let (mut runner, _) = SurfaceRunner::open(&[("main.pr", main)], &[], 390.0, 844.0);
    let plans_inst = runner.record.stack()[0].instance;
    let plans_view = runner.view.of(plans_inst).unwrap();
    let plans_state = plans_view.state.as_ref().unwrap();
    let main_arm_root = plans_state.made_with.expect("Plans root created");

    // Find the follow motion IDs for the carried Slider AND the Children slot fill.
    let plans_slider_use = vec![Step { region: runner.use_region("Plans", "Slider"), key: Key::Arm(0) }];
    let checkout_slider_use = vec![Step { region: runner.use_region("Checkout", "Slider"), key: Key::Arm(0) }];
    let slider_motion = plans_view
        .nested
        .iter()
        .find(|n| n.step == plans_slider_use[0])
        .and_then(|n| n.state.follow_motions.iter().flatten().next())
        .map(|(id, _)| *id)
        .expect("Slider has an active follow motion");
    let slot_motion = plans_view
        .nested
        .iter()
        .find(|n| {
            runner
                .plan
                .tables()
                .regions
                .get(n.step.region.0 as usize)
                .is_some_and(|r| r.kind == RegionKind::Children)
        })
        .and_then(|n| n.state.follow_motions.iter().flatten().next())
        .map(|(id, _)| *id)
        .expect("Children slot fill has an active follow motion");
    assert_ne!(slider_motion, slot_motion);

    // Push Checkout: conditional-only Plans sleeps AND includes BOTH slider_motion and slot_motion!
    let push_effects = runner.tap(plans_inst, vec![], "Plans", "next");
    let checkout_inst = runner.record.stack()[1].instance;
    assert!(runner.view.of(plans_inst).unwrap().asleep, "conditional-only Plans marked asleep");
    assert!(runner.is_sleeping(main_arm_root), "conditional-only Plans arm root is sleeping in runtime");
    let slept_motions: Vec<u64> = push_effects
        .iter()
        .filter_map(|e| match e {
            Effect::Scene { instance, writes } if *instance == plans_inst => Some(writes.iter()),
            _ => None,
        })
        .flatten()
        .filter_map(|w| match w {
            Write::Sleep { asleep: true, motions, .. } => Some(motions.iter().copied()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(slept_motions.contains(&slider_motion), "Slider motion slept with Plans: {slept_motions:?}");
    assert!(slept_motions.contains(&slot_motion), "Children slot motion slept with Plans: {slept_motions:?}");

    // Finding #8: carry Slider out of sleeping Plans into awake Checkout -> Slider's follow motion wakes!
    let carry_effects = runner.deliver(EventKind::Carried {
        into: checkout_inst,
        into_path: checkout_slider_use,
        from: plans_inst,
        from_path: plans_slider_use,
    });
    let woke_slider = carry_effects
        .iter()
        .filter_map(|e| match e {
            Effect::Scene { instance, writes } if *instance == checkout_inst => Some(writes.iter()),
            _ => None,
        })
        .flatten()
        .any(|w| match w {
            Write::Sleep { asleep: false, root, motions, .. } => {
                *root == ObjectRef::Id(slider_motion) || motions.contains(&slider_motion)
            }
            _ => false,
        });
    assert!(woke_slider, "carried Slider follow motion {slider_motion} woken in Checkout: {carry_effects:?}");

    // Pop Checkout -> Plans wakes and wakes slot_motion too!
    let pop_effects = runner.tap_only(checkout_inst, vec![], "Checkout");
    runner.drop_popped();
    assert!(!runner.view.of(plans_inst).unwrap().asleep);
    assert!(!runner.is_sleeping(main_arm_root));
    let woke_slot = pop_effects
        .iter()
        .filter_map(|e| match e {
            Effect::Scene { instance, writes } if *instance == plans_inst => Some(writes.iter()),
            _ => None,
        })
        .flatten()
        .any(|w| matches!(w, Write::Sleep { asleep: false, motions, .. } if motions.contains(&slot_motion)));
    assert!(woke_slot, "Children slot motion {slot_motion} woken with Plans: {pop_effects:?}");
}

/// 6. Finding #7 dedicated test: opening a new top-level arm AND starting a new
///    follow motion on an ALREADY-COVERED row puts both to sleep immediately in
///    the same batch.
#[test]
fn late_created_root_and_follow_on_already_covered_row_sleep_immediately() {
    let main = r##"routes nav
  plans "/"
  checkout "/checkout"

event client started()

keyframes tilt
  0% opacity=1
  100% opacity=0.4

component App
  state late = false

  on started
    begin

  action begin
    nav = push(nav, path("plans"))

  action next
    nav = push(nav, path("checkout"))

  action reveal_on_covered
    late = true

  action back_out
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "plans"
        Plans(next=next, late=late)  presentation="cover"
      if e.name == "checkout"
        Checkout(trigger_late=reveal_on_covered, back=back_out)  presentation="custom"

component Plans
  props
    next: action
    late: boolean

  state show_main = true
  state n = 0

  action noop
    n = n + 1

  view
    if show_main
      column width=390 height=844 background-color="#112233"
        button id="next" press=next width=200 height=48
          text "Next"
    if late
      box width=160 height=60 background-color="#ee0099" swiperight=noop -primer-drag-timeline="--late x" animation="tilt linear" animation-timeline="--late"
        text "Late"

component Checkout
  props
    trigger_late: action
    back: action

  view
    column width=390 height=844 background-color="#445566"
      button id="fire" press=trigger_late width=200 height=48
        text "Trigger"
      button id="back" press=back width=200 height=48
        text "Back"
"##;

    let (mut runner, _) = SurfaceRunner::open(&[("main.pr", main)], &[], 390.0, 844.0);
    let plans_inst = runner.record.stack()[0].instance;
    runner.tap(plans_inst, vec![], "Plans", "next");
    let checkout_inst = runner.record.stack()[1].instance;
    assert!(runner.view.of(plans_inst).unwrap().asleep);

    // Mutate `late = true` from Checkout while Plans is ALREADY covered.
    let late_effects = runner.tap(checkout_inst, vec![], "Checkout", "fire");
    let late_root = runner.view.of(plans_inst).unwrap().state.as_ref().unwrap().made[1].expect("late arm root created");
    let late_motion = runner
        .view
        .of(plans_inst)
        .unwrap()
        .state
        .as_ref()
        .unwrap()
        .follow_motions
        .iter()
        .flatten()
        .next()
        .map(|(id, _)| *id)
        .expect("late follow motion started");
    let plans_sleeps: Vec<&Write> = late_effects
        .iter()
        .filter_map(|e| match e {
            Effect::Scene { instance, writes } if *instance == plans_inst => Some(writes.iter()),
            _ => None,
        })
        .flatten()
        .filter(|w| matches!(w, Write::Sleep { asleep: true, .. }))
        .collect();
    assert!(
        plans_sleeps.iter().any(|w| matches!(w, Write::Sleep { root, motions, asleep: true, .. } if *root == ObjectRef::Id(late_root) && motions.contains(&late_motion))),
        "newly created root {late_root} and follow motion {late_motion} on already-covered Plans sleep immediately: {plans_sleeps:?}"
    );
    assert!(runner.is_sleeping(late_root), "runtime marks newly created root on covered Plans sleeping");

    // Pop Checkout -> both main and late roots wake!
    runner.tap(checkout_inst, vec![], "Checkout", "back");
    runner.drop_popped();
    assert!(!runner.is_sleeping(late_root), "late root wakes when Plans is revealed");
}

/// 9. UNIV-8309 P1 #2 + P2 #3 & UNIV-8304 P1 #4:
///    - A rootless U4 page (`Plans -> Wrap -> Leaf`) sleeps its descendant
///      `Leaf` root when covered, preserves `asleep = true` across `settle`,
///      and wakes its descendant `Leaf` root on reveal.
///    - Carrying a rootless transferable U4 wrapper (`Wrap -> Leaf`) relocates
///      the descendant `Leaf` root by `Write::MoveId`, wakes it when moving out
///      of a sleeping rootless row into an awake row, drops the replaced
///      placeholder `Leaf`, and preserves live state and `CommandId`.
#[test]
fn rootless_u4_carry_moves_descendant_leaf_and_sleeps_wakes_rootless_row() {
    let main = r##"routes nav
  plans "/"
  checkout "/checkout"

event client started()

component App
  on started
    begin

  action begin
    nav = push(nav, path("plans"))

  action next
    nav = push(nav, path("checkout"))

  action back_out
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "plans"
        Plans(next=next)  presentation="cover"
      if e.name == "checkout"
        Checkout(back=back_out)  presentation="custom"

component Leaf
  props
    go: action

  state taps = 0

  action tap
    taps = taps + 1

  view
    column width=200 height=120
      button id="tap" press=tap width=160 height=48 background-color="#2050c0"
        text `${taps} taps` id="count"
      button id="next" press=go width=160 height=48
        text "Go"

component Wrap transferable
  props
    go: action

  view
    Leaf(go=go)

component Plans
  props
    next: action

  view
    Wrap(go=next)

component Checkout
  props
    back: action

  view
    column width=390 height=844
      Wrap(go=back)
      button id="back" press=back width=160 height=48
        text "Back"
"##;

    let (mut runner, _) = SurfaceRunner::open(&[("main.pr", main)], &[], 390.0, 844.0);
    let plans_use_wrap = Step { region: runner.use_region("Plans", "Wrap"), key: Key::Arm(0) };
    let wrap_use_leaf = Step { region: runner.use_region("Wrap", "Leaf"), key: Key::Arm(0) };
    let checkout_use_wrap = Step { region: runner.use_region("Checkout", "Wrap"), key: Key::Arm(0) };

    let plans_inst = runner.record.stack()[0].instance;
    let plans_view = runner.view.of(plans_inst).unwrap();
    assert!(plans_view.state.as_ref().unwrap().made_with.is_none(), "Plans is rootless U4");
    let orig_leaf_id = plans_view
        .nested
        .iter()
        .find(|n| n.step == wrap_use_leaf)
        .and_then(|n| n.state.made_with)
        .expect("Leaf root under rootless Plans -> Wrap");
    let orig_text_id = runner.find_text_run_under(orig_leaf_id);
    assert_eq!(runner.text_of(orig_text_id), "0 taps");

    // Tap Leaf twice on Plans -> "2 taps".
    let plans_leaf_path = vec![plans_use_wrap.clone(), wrap_use_leaf.clone()];
    runner.tap(plans_inst, plans_leaf_path.clone(), "Leaf", "tap");
    runner.tap(plans_inst, plans_leaf_path.clone(), "Leaf", "tap");
    assert_eq!(runner.text_of(orig_text_id), "2 taps");

    // Push Checkout (covers rootless Plans): Plans's descendant Leaf root must sleep!
    let push_effects = runner.tap(plans_inst, plans_leaf_path, "Leaf", "next");
    let checkout_inst = runner.record.stack()[1].instance;
    let checkout_root = runner.view.of(checkout_inst).unwrap().state.as_ref().unwrap().made_with.expect("Checkout column");
    let plans_sleeps: Vec<&Write> = push_effects
        .iter()
        .filter_map(|e| match e {
            Effect::Scene { instance, writes } if *instance == plans_inst => Some(writes.iter()),
            _ => None,
        })
        .flatten()
        .filter(|w| matches!(w, Write::Sleep { .. }))
        .collect();
    assert!(
        plans_sleeps.iter().any(|w| matches!(w, Write::Sleep { root: ObjectRef::Id(id), asleep: true, .. } if *id == orig_leaf_id)),
        "rootless U4 Plans sleeps its descendant Leaf root {orig_leaf_id}: {plans_sleeps:?}"
    );
    assert!(runner.view.of(plans_inst).unwrap().asleep, "rootless Plans marked asleep");
    assert!(runner.is_sleeping(orig_leaf_id), "Leaf root is sleeping in real runtime");
    assert_eq!(
        nux_machine::settle(&runner.plan, &runner.record, runner.view.clone()),
        runner.view,
        "settle preserves asleep=true on rootless U4 row"
    );

    let placeholder_leaf_id = runner
        .view
        .of(checkout_inst)
        .unwrap()
        .nested
        .iter()
        .find(|n| n.step == wrap_use_leaf)
        .and_then(|n| n.state.made_with)
        .expect("placeholder Leaf under Checkout -> Wrap");
    assert_ne!(placeholder_leaf_id, orig_leaf_id);

    // Carry rootless Wrap from sleeping Plans into awake Checkout:
    // - Placeholder Leaf is dropped
    // - Living orig_leaf_id is moved under Checkout's column AND woken
    let carry_effects = runner.deliver(EventKind::Carried {
        into: checkout_inst,
        into_path: vec![checkout_use_wrap.clone()],
        from: plans_inst,
        from_path: vec![plans_use_wrap.clone()],
    });
    let checkout_writes: Vec<&Write> = carry_effects
        .iter()
        .filter_map(|e| match e {
            Effect::Scene { instance, writes } if *instance == checkout_inst => Some(writes.iter()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(
        checkout_writes.iter().any(|w| matches!(w, Write::Drop { id, exit: None, .. } if *id == placeholder_leaf_id)),
        "Checkout drops placeholder Leaf {placeholder_leaf_id}: {checkout_writes:?}"
    );
    assert!(
        checkout_writes
            .iter()
            .any(|w| matches!(w, Write::MoveId { id, parent: ObjectRef::Id(parent), .. } if *id == orig_leaf_id && *parent == checkout_root)),
        "Checkout relocates descendant Leaf {orig_leaf_id} into Checkout column {checkout_root}: {checkout_writes:?}"
    );
    assert!(runner.command_slot(placeholder_leaf_id).is_none(), "placeholder Leaf dropped");
    assert_eq!(runner.parent_slot(orig_leaf_id), runner.command_slot(checkout_root), "Leaf reparented under Checkout");
    assert!(!runner.is_sleeping(orig_leaf_id), "Leaf woke when carried out of sleeping rootless Plans into awake Checkout");
    assert_eq!(runner.text_of(orig_text_id), "2 taps", "carried Leaf preserved state");

    // Tap carried Leaf on Checkout -> "3 taps".
    runner.tap(checkout_inst, vec![checkout_use_wrap, wrap_use_leaf.clone()], "Leaf", "tap");
    assert_eq!(runner.text_of(orig_text_id), "3 taps");

    // Replacement Leaf created on sleeping Plans must be asleep, then wake when Checkout pops!
    let replacement_leaf_id = runner
        .view
        .of(plans_inst)
        .unwrap()
        .nested
        .iter()
        .find(|n| n.step == wrap_use_leaf)
        .and_then(|n| n.state.made_with)
        .expect("replacement Leaf on Plans");
    assert!(runner.is_sleeping(replacement_leaf_id), "fresh replacement Leaf on sleeping Plans sleeps immediately");

    let pop_effects = runner.tap(checkout_inst, vec![], "Checkout", "back");
    runner.drop_popped();
    let plans_wakes: Vec<&Write> = pop_effects
        .iter()
        .filter_map(|e| match e {
            Effect::Scene { instance, writes } if *instance == plans_inst => Some(writes.iter()),
            _ => None,
        })
        .flatten()
        .filter(|w| matches!(w, Write::Sleep { .. }))
        .collect();
    assert!(
        plans_wakes.iter().any(|w| matches!(w, Write::Sleep { root: ObjectRef::Id(id), asleep: false, .. } if *id == replacement_leaf_id)),
        "revealed rootless Plans wakes replacement Leaf {replacement_leaf_id}: {plans_wakes:?}"
    );
    assert!(!runner.is_sleeping(replacement_leaf_id), "replacement Leaf is awake after reveal");
}

/// 10. UNIV-8304 P1 #4: a placed child created conditionally (`if late { Leaf }`)
///     at top level (`ObjectId(0)`) while its stack row is already covered sleeps
///     immediately and is woken by `made::sleep_roots` when the row is revealed.
#[test]
fn late_placed_child_at_root_sleeps_while_covered_and_wakes_on_reveal() {
    let main = r##"routes nav
  plans "/"
  checkout "/checkout"

event client started()

component App
  state late = false

  on started
    begin

  action begin
    nav = push(nav, path("plans"))

  action next
    nav = push(nav, path("checkout"))

  action show_late
    late = true

  action back_out
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "plans"
        Plans(late=late, next=next)  presentation="cover"
      if e.name == "checkout"
        Checkout(fire=show_late, back=back_out)  presentation="custom"

component Leaf
  view
    column width=120 height=40 background-color="#208040"
      text "Late Leaf"

component Plans
  props
    late: boolean
    next: action

  view
    column width=390 height=400
      button id="next" press=next width=160 height=48
        text "Next"
    if late
      Leaf

component Checkout
  props
    fire: action
    back: action

  view
    column width=390 height=844
      button id="fire" press=fire width=160 height=48
        text "Fire"
      button id="back" press=back width=160 height=48
        text "Back"
"##;

    let (mut runner, _) = SurfaceRunner::open(&[("main.pr", main)], &[], 390.0, 844.0);
    let plans_inst = runner.record.stack()[0].instance;
    let plans_root = runner.view.of(plans_inst).unwrap().state.as_ref().unwrap().made_with.expect("Plans column");

    // Push Checkout -> Plans sleeps.
    runner.tap(plans_inst, vec![], "Plans", "next");
    let checkout_inst = runner.record.stack()[1].instance;
    assert!(runner.is_sleeping(plans_root));

    // Toggle `late = true` while Plans is covered -> late Leaf is created at ObjectId(0) and sleeps immediately.
    runner.tap(checkout_inst, vec![], "Checkout", "fire");
    let late_leaf_id = runner
        .view
        .of(plans_inst)
        .unwrap()
        .nested
        .iter()
        .find_map(|n| n.state.made_with)
        .expect("late Leaf created under covered Plans");
    assert!(runner.is_sleeping(late_leaf_id), "late-created top-level placed child sleeps while covered");

    // Pop Checkout -> BOTH Plans's own root AND late Leaf wake!
    let pop_effects = runner.tap(checkout_inst, vec![], "Checkout", "back");
    runner.drop_popped();
    let plans_wakes: Vec<u64> = pop_effects
        .iter()
        .filter_map(|e| match e {
            Effect::Scene { instance, writes } if *instance == plans_inst => Some(writes.iter()),
            _ => None,
        })
        .flatten()
        .filter_map(|w| match w {
            Write::Sleep { root: ObjectRef::Id(id), asleep: false, .. } => Some(*id),
            _ => None,
        })
        .collect();
    assert!(plans_wakes.contains(&plans_root), "Plans own root wakes: {plans_wakes:?}");
    assert!(plans_wakes.contains(&late_leaf_id), "late top-level placed Leaf wakes: {plans_wakes:?}");
    assert!(!runner.is_sleeping(plans_root));
    assert!(!runner.is_sleeping(late_leaf_id), "late Leaf is awake after reveal");
}

/// 11. UNIV-8304 P1 #2: carrying a conditional-only component (`made_with == None`)
///     whose active arm wraps a placed child (`if shown { column { Leaf } }`)
///     drops only the outer inline arm root on the replaced placeholder — never
///     scheduling a second drop for `Leaf` inside it (`DropInsideDrop`).
#[test]
fn conditional_only_carried_arm_with_placed_leaf_avoids_drop_inside_drop() {
    let main = r##"routes nav
  plans "/"
  checkout "/checkout"

event client started()

component App
  on started
    begin

  action begin
    nav = push(nav, path("plans"))

  action next
    nav = push(nav, path("checkout"))

  view
    for e in stack(nav) key=e.id
      if e.name == "plans"
        Plans(next=next)  presentation="cover"
      if e.name == "checkout"
        Checkout  presentation="custom"

component Leaf
  state taps = 0

  action tap
    taps = taps + 1

  view
    button id="tap" press=tap width=140 height=44 background-color="#3060c0"
      text `${taps} taps` id="count"

component Badge transferable
  state shown = true

  view
    if shown
      column width=200 height=80
        Leaf

component Plans
  props
    next: action

  view
    column width=390 height=844
      Badge
      button id="next" press=next width=160 height=48
        text "Next"

component Checkout
  view
    column width=390 height=844
      Badge
"##;

    let (mut runner, _) = SurfaceRunner::open(&[("main.pr", main)], &[], 390.0, 844.0);
    let plans_use = Step { region: runner.use_region("Plans", "Badge"), key: Key::Arm(0) };
    let checkout_use = Step { region: runner.use_region("Checkout", "Badge"), key: Key::Arm(0) };
    // A component use inside an `if` arm's inline element lowers to a guarded `RegionKind::If`.
    let badge_use_leaf = {
        let t = runner.plan.tables();
        let parent = runner.component_id("Badge");
        let child = runner.component_id("Leaf");
        let reg = (0..t.regions.len())
            .find(|&i| {
                t.regions[i].component == parent
                    && t.arms_of(RegionId(i as u32))
                        .unwrap_or_default()
                        .iter()
                        .any(|arm| matches!(arm.shows, Shows::Component { component, .. } if component == child))
            })
            .map(|i| RegionId(i as u32))
            .expect("guarded use of Leaf in Badge");
        Step { region: reg, key: Key::Arm(0) }
    };

    let plans_inst = runner.record.stack()[0].instance;
    let plans_badge_arm_id = runner
        .view
        .of(plans_inst)
        .unwrap()
        .nested
        .iter()
        .find(|n| n.step == plans_use)
        .and_then(|n| {
            assert!(n.state.made_with.is_none(), "Badge is conditional-only");
            n.state.made.iter().copied().flatten().next()
        })
        .expect("Badge inline arm root");
    let orig_leaf_id = runner
        .view
        .of(plans_inst)
        .unwrap()
        .nested
        .iter()
        .find(|n| n.step == badge_use_leaf)
        .and_then(|n| n.state.made_with)
        .expect("Leaf inside Badge arm");
    let orig_text_id = runner.find_text_run_under(orig_leaf_id);

    // Tap Leaf on Plans -> "1 taps".
    runner.tap(plans_inst, vec![plans_use.clone(), badge_use_leaf.clone()], "Leaf", "tap");
    assert_eq!(runner.text_of(orig_text_id), "1 taps");

    // Push Checkout (creates placeholder Badge arm + placeholder Leaf inside it).
    runner.tap(plans_inst, vec![], "Plans", "next");
    let checkout_inst = runner.record.stack()[1].instance;
    let checkout_root = runner.view.of(checkout_inst).unwrap().state.as_ref().unwrap().made_with.expect("Checkout column");
    let placeholder_arm_id = runner
        .view
        .of(checkout_inst)
        .unwrap()
        .nested
        .iter()
        .find(|n| n.step == checkout_use)
        .and_then(|n| n.state.made.iter().copied().flatten().next())
        .expect("placeholder Badge arm root");
    let placeholder_leaf_id = runner
        .view
        .of(checkout_inst)
        .unwrap()
        .nested
        .iter()
        .find(|n| n.step == badge_use_leaf)
        .and_then(|n| n.state.made_with)
        .expect("placeholder Leaf inside Badge arm");

    // Carry Badge from Plans into Checkout: must drop ONLY placeholder_arm_id (never placeholder_leaf_id -> no DropInsideDrop).
    let carry_effects = runner.deliver(EventKind::Carried {
        into: checkout_inst,
        into_path: vec![checkout_use],
        from: plans_inst,
        from_path: vec![plans_use],
    });
    let checkout_drops: Vec<u64> = carry_effects
        .iter()
        .filter_map(|e| match e {
            Effect::Scene { instance, writes } if *instance == checkout_inst => Some(writes.iter()),
            _ => None,
        })
        .flatten()
        .filter_map(|w| match w {
            Write::Drop { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(checkout_drops, vec![placeholder_arm_id], "only outer arm root dropped (no DropInsideDrop on child Leaf)");
    assert!(runner.command_slot(placeholder_arm_id).is_none());
    assert!(runner.command_slot(placeholder_leaf_id).is_none());
    assert_eq!(runner.parent_slot(plans_badge_arm_id), runner.command_slot(checkout_root));
    assert_eq!(runner.text_of(orig_text_id), "1 taps");
}

/// 13. UNIV-8309 P1: carrying a rootless transferable U4 wrapper whose
///     top-level `for` reorders `[A, B] -> [B, A]` in the same step that moved
///     row `A` gains a new conditional root at `ObjectId(0)` must anchor `A`'s
///     `Write::Create` on `relocating_carried.stable_anchor` (a child of the
///     destination holder) rather than on stationary `B`'s not-yet-moved root
///     in the source holder (`AfterNotChild`).
#[test]
fn carried_rootless_for_wrapper_reordering_with_new_conditional_root_avoids_after_not_child() {
    use nux_machine::{Heard, Record, load_plan};
    use primer_plan::{Arm, ArmFill, Builder, Does, ElementAt, EngineValue, EntryId, MadeObject, ObjectId, Place, Presentation, Provides, Seat};
    use nux_scene_driver::surface_operations;

    const STYLE_ID: u16 = 494;
    let layout_box = |obj: ObjectId| -> [MadeObject<'static>; 2] {
        [
            MadeObject { kind: 409, parent: None, object: Some(obj), constants: &[(STYLE_ID, EngineValue::Object(1))] },
            MadeObject { kind: 420, parent: Some(0), object: None, constants: &[] },
        ]
    };

    let mut b = Builder::new("app", "carried_rootless_for_reorder", 1);
    let text = b.text();
    let boolean = b.boolean();
    let list_text = b.list(text);

    // Row(label: text, extra: bool): own box at ObjectId(0) (order 0) +
    // conditional `extra` box at ObjectId(0) (order 1) when `extra && label == "a"`.
    let row = b.component("Row");
    let p_label = b.value_prop(row, "label", text);
    let p_extra = b.value_prop(row, "extra", boolean);
    let row_box = b.object(row, "row");
    b.element(
        row,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &layout_box(row_box),
    );
    let extra_box = b.object(row, "extra");
    let r_extra = b.region(
        row,
        RegionKind::If,
        ObjectId(0),
        |e| {
            e.and(|e| { e.prop(p_extra); }, |e| { e.prop(p_label).text("a").equal(); });
        },
        &[Arm::Created(extra_box)],
    );
    b.seat(r_extra, Seat { after: None, order: 1 });
    let extra_arm = b.arm_of(r_extra, 0).unwrap();
    b.element(
        row,
        ElementAt::Arm(extra_arm),
        &layout_box(extra_box),
    );

    // Rootless U4 Wrap(items: list<text>, extra: bool): top-level `for` at ObjectId(0).
    let wrap = b.component("Wrap");
    let p_items = b.value_prop(wrap, "items", list_text);
    let p_wrap_extra = b.value_prop(wrap, "extra", boolean);
    let wrap_for = b.for_each(
        wrap,
        ObjectId(0),
        text,
        |e| {
            e.prop(p_items);
        },
        |e| {
            e.param(0);
        },
        Arm::Placed(
            row,
            &[
                ArmFill::Value(&|e| {
                    e.param(0);
                }),
                ArmFill::Value(&|e| {
                    e.prop(p_wrap_extra);
                }),
            ],
        ),
    );
    b.seat(wrap_for, Seat { after: None, order: 0 });

    // Plans: column holding Wrap(items=["a", "b"], extra=false).
    let plans = b.component("Plans");
    let p_next = b.action_prop(plans, "next", &[]);
    let plans_col = b.object(plans, "col");
    b.element(
        plans,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &layout_box(plans_col),
    );
    let plans_use_wrap = b.use_of(
        plans,
        plans_col,
        Arm::Placed(
            wrap,
            &[
                ArmFill::Value(&|e| {
                    e.text("a").text("b").list(2);
                }),
                ArmFill::Value(&|e| {
                    e.boolean(false);
                }),
            ],
        ),
    );
    b.seat(plans_use_wrap, Seat { after: None, order: 0 });
    let h_next = b.on(plans, plans_col, "tap", &[], Does::Prop(p_next), &[]);

    // Checkout: column with a leading static anchor box (order 0) followed by
    // Wrap(items=["b", "a"], extra=true) (order 1).
    let checkout = b.component("Checkout");
    let checkout_col = b.object(checkout, "col");
    let checkout_anchor = b.object(checkout, "anchor");
    b.element(
        checkout,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &[
            MadeObject { kind: 409, parent: None, object: Some(checkout_col), constants: &[(STYLE_ID, EngineValue::Object(1))] },
            MadeObject { kind: 420, parent: Some(0), object: None, constants: &[] },
            MadeObject { kind: 409, parent: Some(0), object: Some(checkout_anchor), constants: &[(STYLE_ID, EngineValue::Object(3))] },
            MadeObject { kind: 420, parent: Some(2), object: None, constants: &[] },
        ],
    );
    let checkout_use_wrap = b.use_of(
        checkout,
        checkout_col,
        Arm::Placed(
            wrap,
            &[
                ArmFill::Value(&|e| {
                    e.text("b").text("a").list(2);
                }),
                ArmFill::Value(&|e| {
                    e.boolean(true);
                }),
            ],
        ),
    );
    b.seat(checkout_use_wrap, Seat { after: Some(checkout_anchor), order: 0 });

    let route_plans = b.route("plans", plans, Presentation::Cover);
    let route_checkout = b.route("checkout", checkout, Presentation::Fade);
    let open = b.action("open", &[], &[], |e| {
        e.go(route_plans, false);
    });
    let push_checkout = b.action("push_checkout", &[], &[], |e| {
        e.go(route_checkout, false);
    });
    b.fill_action(route_plans, p_next, push_checkout, &[]);
    let entry = b.entry(open, &[]);
    b.entry_on_event(entry, Place::Client, "go");

    let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");
    let file = EngineFile::new_empty(390.0, 844.0).expect("empty surface");
    let mut player = file.instantiate(0).expect("empty surface artboard");
    let pending: Rc<RefCell<Vec<SurfaceOp>>> = Rc::new(RefCell::new(Vec::new()));
    player.set_driver(Some(Box::new(BufferDriver { pending: pending.clone() })));

    let mut record = Record::new(&plan, RecordId(1)).expect("record");
    let mut view = View { shared_surface: true, ..View::default() };
    let mut now = 1_000i64;
    let mut run_event = |player: &mut EnginePlayer,
                         record: &mut Record,
                         view: &mut View,
                         kind: EventKind| {
        now += 1_000;
        let res = step(
            &plan,
            record.clone(),
            view.clone(),
            Event {
                now: Moment(now),
                side: Side::Client,
                plan: plan.name(),
                generation: record.generation(),
                kind,
            },
        );
        assert_eq!(res.record.ended(), None, "unexpected end: {:?}", res.record.ended());
        *record = res.record;
        *view = res.view;
        for eff in &res.effects {
            if let Effect::Scene { writes, .. } = eff {
                for op in surface_operations(writes).expect("surface_operations") {
                    match op {
                        Operation::Commands { buffer, .. } => pending.borrow_mut().push(SurfaceOp::Commands(buffer)),
                        Operation::SetCreated { id, property, value, .. } => {
                            pending.borrow_mut().push(SurfaceOp::SetCreated { id, property, value });
                        }
                        other => panic!("unexpected op: {other:?}"),
                    }
                }
            }
        }
        player
            .step(&EngineStepInput { dt: FRAME, ..EngineStepInput::default() })
            .expect("empty-surface player step must succeed without AfterNotChild");
    };

    // 1. Start on Plans (Wrap has rows [a, b], extra=false).
    run_event(&mut player, &mut record, &mut view, EventKind::Start { entry: EntryId(0), fields: vec![] });
    let plans_inst = record.stack()[0].instance;
    let plans_view = view.of(plans_inst).unwrap();
    let orig_a_root = plans_view
        .nested
        .iter()
        .find(|n| n.step == Step { region: wrap_for, key: Key::Row(Value::Text("a".to_owned())) })
        .and_then(|n| n.state.made_with)
        .expect("Row a root on Plans");
    let orig_b_root = plans_view
        .nested
        .iter()
        .find(|n| n.step == Step { region: wrap_for, key: Key::Row(Value::Text("b".to_owned())) })
        .and_then(|n| n.state.made_with)
        .expect("Row b root on Plans");

    // 2. Push Checkout (in-scene Fade, placeholder Wrap has [b, a], extra=true).
    run_event(
        &mut player,
        &mut record,
        &mut view,
        EventKind::Scene { instance: plans_inst, path: vec![], heard: Heard::Handler(h_next), values: vec![] },
    );
    let checkout_inst = record.stack()[1].instance;
    let checkout_col_id = view.of(checkout_inst).unwrap().state.as_ref().unwrap().made_with.expect("Checkout column");
    let checkout_anchor_id = checkout_col_id + 2;

    // 3. Carry rootless Wrap from Plans ([a, b], extra=false) into Checkout ([b, a], extra=true).
    //    In this single step: Wrap relocates, `for` reorders `[a, b] -> [b, a]` (B stationary, A moved),
    //    AND moved Row A creates its new conditional `extra` box at ObjectId(0).
    //    Must apply cleanly in `nux-engine` with zero `AfterNotChild`!
    run_event(
        &mut player,
        &mut record,
        &mut view,
        EventKind::Carried {
            into: checkout_inst,
            into_path: vec![Step { region: checkout_use_wrap, key: Key::Arm(0) }],
            from: plans_inst,
            from_path: vec![Step { region: plans_use_wrap, key: Key::Arm(0) }],
        },
    );

    let new_extra_root = view
        .of(checkout_inst)
        .unwrap()
        .nested
        .iter()
        .find(|n| n.step == Step { region: wrap_for, key: Key::Row(Value::Text("a".to_owned())) })
        .and_then(|n| n.state.made[0])
        .expect("Row a new conditional extra root on Checkout");

    // Verify in `nux-engine` that Checkout's column holds [anchor, B, A, extra] in exact order!
    let col_slot = player.scene.command_slot(checkout_col_id).unwrap();
    let anchor_slot = player.scene.command_slot(checkout_anchor_id).unwrap();
    let b_slot = player.scene.command_slot(orig_b_root).unwrap();
    let a_slot = player.scene.command_slot(orig_a_root).unwrap();
    let extra_slot = player.scene.command_slot(new_extra_root).unwrap();
    let children: Vec<u32> = player
        .scene
        .node_children(col_slot)
        .into_iter()
        .filter(|&slot| player.scene.tree.kind(NodeIdx(slot)) == NodeKind::Box)
        .collect();
    assert_eq!(
        children,
        vec![anchor_slot, b_slot, a_slot, extra_slot],
        "Checkout column layout children must be [anchor, B, A, extra] in exact final order"
    );
}

/// 14. UNIV-8318: `nux-machine`'s carry easing duration and cubic-bezier curve
///     stay locked to `packages/models/src/schemas/journey-step-defaults.json`.
#[test]
fn carry_easing_constants_match_step_defaults() {
    const STEP_DEFAULTS_JSON: &str =
        include_str!("../../nuxie-scene-compiler/schemas/journey-step-defaults.json");
    let duration_str = STEP_DEFAULTS_JSON
        .split("\"durationMs\"")
        .nth(1)
        .and_then(|rest| rest.split(':').nth(1))
        .and_then(|rest| rest.split([',', '}']).next())
        .expect("durationMs in journey-step-defaults.json")
        .trim();
    let duration_ms: u32 = duration_str.parse().expect("durationMs integer");
    let curve_body = STEP_DEFAULTS_JSON
        .split("cubic-bezier(")
        .nth(1)
        .and_then(|rest| rest.split(')').next())
        .expect("cubic-bezier(...) in journey-step-defaults.json");
    let coords: Vec<f32> = curve_body
        .split(',')
        .map(|part| part.trim().parse::<f32>().expect("cubic-bezier coord"))
        .collect();
    let [x1, y1, x2, y2] = coords[..] else {
        panic!("expected 4 cubic-bezier coordinates, got {coords:?}");
    };
    let default_timing = primer_plan::TimingHalf::default_half();
    assert_eq!(default_timing.duration_ms, duration_ms);
    assert_eq!(default_timing.curve, primer_plan::TimingCurve::CubicBezier([x1, y1, x2, y2]));
}

/// 13. UNIV-8318: Command-placed `transferable` carry on empty-surface mode
///     (`shared_surface: true`, zero `.riv` scene files):
///     - Eases both numeric (`fill: 109 -> 218`) and color (`tint: #e0b45c -> #2060c0`)
///       bindings over 400ms along `cubic-bezier(0.4, 0, 0.2, 1)` while state
///       (`3 people`) transfers immediately and `settle()` remains idempotent.
///     - Back-carry eases smoothly `218 -> 109`.
///     - Mid-flight retargeting reverses from the exact mid-flight eased value
///       without snapping to `218`.
///     - Mid-flight non-carry state mutation ends the carry animation cleanly
///       and applies the new value without subsequent frames overwriting it.
#[test]
fn carried_numeric_and_color_props_ease_on_empty_surface_with_retarget_and_mutation() {
    use nux_machine::settle;

    const EMPTY_CARRY_NUX: &str = r##"routes nav
  plans "/"
  checkout "/checkout"

event client started()

component App
  on started
    begin

  action begin
    nav = push(nav, path("plans"))

  action next
    nav = push(nav, path("checkout"))

  action go_back
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "plans"
        Plans(next=next) presentation="cover"
      if e.name == "checkout"
        Checkout(back=go_back) presentation="custom"

component Progress transferable
  props
    fill: number
    tint: string

  state bonus = 0

  action boost
    bonus = 40

  view
    column width=327 height=48 background-color="#2f3a3e"
      box id="fill" width=(fill + bonus) height=6 background-color=tint
      button id="boost" press=boost height=32 background-color="#444444"
        text "Boost" color="#ffffff" font-size=12

component Family transferable
  state people = 2

  action add
    people = people + 1

  view
    column padding=8 background-color="#2f6f5e"
      text `${people} people` id="people" color="#d5e6df" font-size=16
      button id="add" press=add height=32 background-color="#eef3f1"
        text "Add" color="#0d1214" font-size=14

component Plans
  props
    next: action

  view
    column width=390 height=844 gap=12 background-color="#0d1214"
      Progress(fill=109, tint="#e0b45c") id="progress" shared-element="progress"
      Family id="family"
      button id="continue" press=next height=44 background-color="#eef3f1"
        text "Continue" color="#0d1214" font-size=16

component Checkout
  props
    back: action

  view
    column width=390 height=844 gap=12 background-color="#0d1214"
      Progress(fill=218, tint="#2060c0") id="progress" shared-element="progress"
      Family id="family"
      button id="back" press=back height=44 background-color="#232c30"
        text "Back" color="#eef3f1" font-size=16
"##;

    let files = [("main.pr", EMPTY_CARRY_NUX)];
    let (mut runner, _) = SurfaceRunner::open(&files, &[], 390.0, 844.0);
    let plans_inst = runner.record.stack()[0].instance;
    let plans_prog = vec![Step { region: runner.use_region("Plans", "Progress"), key: Key::Arm(0) }];
    let checkout_prog = vec![Step { region: runner.use_region("Checkout", "Progress"), key: Key::Arm(0) }];
    let plans_fam = vec![Step { region: runner.use_region("Plans", "Family"), key: Key::Arm(0) }];
    let checkout_fam = vec![Step { region: runner.use_region("Checkout", "Family"), key: Key::Arm(0) }];

    let prog_comp = runner.component_id("Progress");
    let fill_obj = runner.names.object(prog_comp, "fill").unwrap();
    let fill_el = runner
        .plan
        .instance_content(prog_comp)
        .iter()
        .copied()
        .find(|&el| runner.plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(fill_obj)))
        .unwrap();
    let fill_offset = runner.plan.instance_place(fill_el).unwrap();
    // SolidColor object inside `box#fill` (`Fill` -> `SolidColor` or style object).
    let fill_solid_offset = runner
        .plan
        .tables()
        .element_objects_of(fill_el)
        .unwrap()
        .iter()
        .enumerate()
        .find_map(|(pos, obj)| (obj.kind == SOLID_COLOR_TYPE_KEY).then_some(pos as u64))
        .expect("box#fill SolidColor");

    let fam_comp = runner.component_id("Family");
    let people_obj = runner.names.object(fam_comp, "people").unwrap();
    let people_el = runner
        .plan
        .instance_content(fam_comp)
        .iter()
        .copied()
        .find(|&el| runner.plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(people_obj)))
        .unwrap();
    let people_run_offset = runner
        .plan
        .tables()
        .element_objects_of(people_el)
        .unwrap()
        .iter()
        .enumerate()
        .find_map(|(pos, obj)| (obj.kind == TEXT_VALUE_RUN_TYPE_KEY).then_some(pos as u64))
        .expect("people TextValueRun");
    let people_text_id = runner.view.of(plans_inst).unwrap().nested.iter().find(|n| n.step == plans_fam[0]).unwrap().state.made_with.unwrap()
        + runner.plan.instance_place(people_el).unwrap()
        + people_run_offset;

    let fill_box_id = runner.view.of(plans_inst).unwrap().nested.iter().find(|n| n.step == plans_prog[0]).unwrap().state.made_with.unwrap()
        + fill_offset;
    let fill_color_id = fill_box_id + fill_solid_offset;
    let read_color = |runner: &SurfaceRunner| -> u32 {
        let slot = runner.command_slot(fill_color_id).expect("fill SolidColor");
        match runner.player.scene.read_property(slot, SOLID_COLOR_VALUE_KEY, DriverPropertyKind::Color) {
            Some(OwnedPropertyValue::Color(c)) => c,
            other => panic!("expected fill SolidColor color, got {other:?}"),
        }
    };

    // Helper: deliver event at an explicit `Moment` and step with `elapsed` (0.0 for exact t=0).
    let deliver_at = |runner: &mut SurfaceRunner, now_ms: i64, kind: EventKind, elapsed: f32| -> Vec<Effect> {
        runner.now = now_ms;
        let event = Event {
            now: Moment(now_ms),
            side: Side::Client,
            plan: runner.plan.name(),
            generation: runner.record.generation(),
            kind,
        };
        let res = step(&runner.plan, runner.record.clone(), runner.view.clone(), event);
        assert_eq!(res.record.ended(), None, "unexpected end: {:?}", res.record.ended());
        runner.record = res.record;
        runner.view = res.view;
        runner.apply_effects(&res.effects);
        runner.step_by(elapsed);
        res.effects
    };
    let step_frames = |runner: &mut SurfaceRunner, frames: usize| {
        for _ in 0..frames {
            runner.step_by(FRAME);
        }
    };

    // Tap "Add" on Plans -> "3 people"; verify initial width 109 and color #e0b45c.
    runner.tap(plans_inst, plans_fam.clone(), "Family", "add");
    assert_eq!(runner.text_of(people_text_id), "3 people");
    assert!((runner.layout_width(fill_box_id) - 109.0).abs() < 0.5);
    assert_eq!(read_color(&runner), 0xffe0_b45c);

    // 1. Forward carry: Plans(109, #e0b45c) -> Checkout(218, #2060c0).
    runner.tap(plans_inst, vec![], "Plans", "continue");
    let checkout_inst = runner.record.stack()[1].instance;
    deliver_at(&mut runner, 5_000, EventKind::Carried { into: checkout_inst, into_path: checkout_prog.clone(), from: plans_inst, from_path: plans_prog.clone() }, 0.0);
    deliver_at(&mut runner, 5_000, EventKind::Carried { into: checkout_inst, into_path: checkout_fam.clone(), from: plans_inst, from_path: plans_fam.clone() }, 0.0);

    // State transfers immediately; settle() stays idempotent with active carry_easing.
    assert_eq!(runner.text_of(people_text_id), "3 people");
    assert_eq!(settle(&runner.plan, &runner.record, runner.view.clone()), runner.view, "active carry_easing survives settle()");
    assert!((runner.layout_width(fill_box_id) - 109.0).abs() < 0.5, "at t=0 empty-surface fill starts at 109");

    step_frames(&mut runner, 3); // ~50ms
    let w50 = runner.layout_width(fill_box_id);
    let c50 = read_color(&runner);
    assert!(w50 > 111.0 && w50 < 216.0, "empty-surface ~50ms width strictly between 109 and 218: {w50}");
    assert!(c50 != 0xffe0_b45c && c50 != 0xff20_60c0, "empty-surface ~50ms color eases between endpoints: 0x{c50:08x}");

    step_frames(&mut runner, 9); // ~200ms
    let w200 = runner.layout_width(fill_box_id);
    assert!(w200 > w50 + 5.0 && w200 < 216.0, "empty-surface ~200ms width grows monotonically: w50={w50}, w200={w200}");

    step_frames(&mut runner, 15); // ~450ms (>= 400ms)
    assert!((runner.layout_width(fill_box_id) - 218.0).abs() < 0.5, "empty-surface reaches 218");
    assert_eq!(read_color(&runner), 0xff20_60c0, "empty-surface reaches #2060c0");

    // 2. Back-carry: Checkout(218) -> Plans(109).
    runner.tap(checkout_inst, vec![], "Checkout", "back");
    deliver_at(&mut runner, 6_000, EventKind::Carried { into: plans_inst, into_path: plans_prog.clone(), from: checkout_inst, from_path: checkout_prog.clone() }, 0.0);
    deliver_at(&mut runner, 6_000, EventKind::Carried { into: plans_inst, into_path: plans_fam.clone(), from: checkout_inst, from_path: checkout_fam.clone() }, 0.0);
    runner.drop_popped();
    assert!((runner.layout_width(fill_box_id) - 218.0).abs() < 0.5, "back-carry starts at 218");
    step_frames(&mut runner, 6); // ~100ms
    let b100 = runner.layout_width(fill_box_id);
    assert!(b100 > 111.0 && b100 < 216.0, "back-carry ~100ms strictly between 109 and 218: {b100}");
    step_frames(&mut runner, 21); // >= 400ms
    runner.now = 6_500;
    assert!((runner.layout_width(fill_box_id) - 109.0).abs() < 0.5, "back-carry lands at 109");
    assert_eq!(runner.text_of(people_text_id), "3 people");

    // 3. Mid-flight retargeting: start forward carry 109 -> 218 at t=7000,
    //    advance 100ms (width ~140..170), reverse back to Plans(109) at t=7100.
    //    Take-off must stay near the mid-flight value (NEVER jump to 218!).
    runner.tap(plans_inst, vec![], "Plans", "continue");
    let checkout2 = runner.record.stack()[1].instance;
    deliver_at(&mut runner, 7_000, EventKind::Carried { into: checkout2, into_path: checkout_prog.clone(), from: plans_inst, from_path: plans_prog.clone() }, 0.0);
    step_frames(&mut runner, 6); // ~100ms
    let mid_w = runner.layout_width(fill_box_id);
    assert!(mid_w > 115.0 && mid_w < 195.0, "mid-flight at 100ms: {mid_w}");
    runner.now = 7_100;
    runner.tap(checkout2, vec![], "Checkout", "back");
    deliver_at(&mut runner, 7_100, EventKind::Carried { into: plans_inst, into_path: plans_prog.clone(), from: checkout2, from_path: checkout_prog.clone() }, 0.0);
    runner.drop_popped();
    let retarget_start = runner.layout_width(fill_box_id);
    assert!(
        (retarget_start - mid_w).abs() < 12.0 && retarget_start < 200.0,
        "mid-flight retarget must start near mid-flight width {mid_w}, not snap to 218: got {retarget_start}"
    );
    step_frames(&mut runner, 26); // >= 400ms
    runner.now = 7_600;
    assert!((runner.layout_width(fill_box_id) - 109.0).abs() < 0.5, "retargeted back-carry lands at 109");

    // 4. Mid-flight non-carry mutation: start forward carry 109 -> 218,
    //    advance 100ms, tap Boost (+40 -> 258): carry motion ends cleanly and
    //    258 holds across subsequent frames.
    runner.tap(plans_inst, vec![], "Plans", "continue");
    let checkout3 = runner.record.stack()[1].instance;
    deliver_at(&mut runner, 8_000, EventKind::Carried { into: checkout3, into_path: checkout_prog.clone(), from: plans_inst, from_path: plans_prog.clone() }, 0.0);
    step_frames(&mut runner, 6); // ~100ms
    let boost_obj = runner.names.object(prog_comp, "boost").unwrap();
    let boost_h = (0..runner.plan.tables().handlers.len())
        .find(|&i| runner.plan.tables().handlers[i].component == prog_comp && runner.plan.tables().handlers[i].object == boost_obj)
        .map(|i| primer_plan::HandlerId(i as u32))
        .unwrap();
    let boost_fx = deliver_at(&mut runner, 8_100, EventKind::Scene { instance: checkout3, path: checkout_prog.clone(), heard: Heard::Handler(boost_h), values: vec![] }, FRAME);
    let ended_carry = boost_fx.iter().any(|e| matches!(e, Effect::Scene { instance, writes } if *instance == checkout3 && writes.iter().any(|w| matches!(w, Write::End { .. }))));
    assert!(ended_carry, "non-carry mutation must emit Write::End for active carry easing");
    assert!((runner.layout_width(fill_box_id) - 258.0).abs() < 0.5, "boosted width 218+40=258 applies immediately");
    step_frames(&mut runner, 20);
    assert!((runner.layout_width(fill_box_id) - 258.0).abs() < 0.5, "boosted width 258 holds across later frames");
    assert_eq!(read_color(&runner), 0xff20_60c0, "untouched eased color snapped cleanly to #2060c0 on early end");

    // 5. Under `reduce_motion = true`, carry snaps immediately to destination
    //    width (109 + bonus 40 = 149) with no carry easing `LinearAnimation`.
    runner.deliver(EventKind::Environment {
        environment: Environment { reduce_motion: true, ..Environment::default() },
    });
    runner.tap(checkout3, vec![], "Checkout", "back");
    let rm_now = runner.now + 100;
    deliver_at(
        &mut runner,
        rm_now,
        EventKind::Carried { into: plans_inst, into_path: plans_prog.clone(), from: checkout3, from_path: checkout_prog.clone() },
        0.0,
    );
    runner.drop_popped();
    // Plans has fill=109, carried bonus=40 -> 149 snapped immediately at t=0.
    assert!((runner.layout_width(fill_box_id) - 149.0).abs() < 0.5, "reduce_motion snaps immediately to 149 at t=0");
    let prog_node = runner.view.of(plans_inst).unwrap().nested.iter().find(|n| n.step == plans_prog[0]).unwrap();
    assert!(prog_node.state.carry_easing.is_none(), "reduce_motion starts no carry easing");
}

/// UNIV-8329 P2 #1: Carrying a live target whose property has an active
/// `PropertyTransition` cancels that CSS transition immediately at take-off so
/// `Transitions::tick` never pulls the property back after the 400ms carry
/// finishes, and restores the `PropertyTransition` once the carry ends so
/// subsequent non-carry mutations ease normally.
#[test]
fn carried_live_property_transition_is_cancelled_and_restores_after_flight() {
    const TRANSITION_CARRY_NUX: &str = r##"routes nav
  plans "/"
  checkout "/checkout"

event client started()

component App
  on started
    begin

  action begin
    nav = push(nav, path("plans"))

  action next
    nav = push(nav, path("checkout"))

  action go_back
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "plans"
        Plans(next=next) presentation="cover"
      if e.name == "checkout"
        Checkout(back=go_back) presentation="custom"

component Progress transferable
  props
    fill: number

  state extra = 0

  action shrink
    extra = -100

  view
    column width=327 height=48 background-color="#2f3a3e"
      box id="fill" width=(fill + extra) height=6 transition="width 2000ms linear" background-color="#e0b45c"
      button id="shrink" press=shrink height=32 background-color="#444444"
        text "Shrink" color="#ffffff" font-size=12

component Plans
  props
    next: action

  state wide = false

  action bump
    wide = true

  view
    column width=390 height=844 gap=12 background-color="#0d1214"
      Progress(fill=(wide ? 109 : 50)) id="progress" shared-element="progress"
      button id="bump" press=bump height=44 background-color="#334455"
        text "Bump" color="#ffffff" font-size=16
      button id="continue" press=next height=44 background-color="#eef3f1"
        text "Continue" color="#0d1214" font-size=16

component Checkout
  props
    back: action

  view
    column width=390 height=844 gap=12 background-color="#0d1214"
      Progress(fill=218) id="progress" shared-element="progress"
      button id="back" press=back height=44 background-color="#232c30"
        text "Back" color="#eef3f1" font-size=16
"##;

    let files = [("main.pr", TRANSITION_CARRY_NUX)];
    let (mut runner, _) = SurfaceRunner::open(&files, &[], 390.0, 844.0);
    let plans_inst = runner.record.stack()[0].instance;
    let plans_prog = vec![Step { region: runner.use_region("Plans", "Progress"), key: Key::Arm(0) }];
    let checkout_prog = vec![Step { region: runner.use_region("Checkout", "Progress"), key: Key::Arm(0) }];

    let prog_comp = runner.component_id("Progress");
    let fill_obj = runner.names.object(prog_comp, "fill").unwrap();
    let fill_el = runner
        .plan
        .instance_content(prog_comp)
        .iter()
        .copied()
        .find(|&el| runner.plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(fill_obj)))
        .unwrap();
    let fill_box_id = runner.view.of(plans_inst).unwrap().nested.iter().find(|n| n.step == plans_prog[0]).unwrap().state.made_with.unwrap()
        + runner.plan.instance_place(fill_el).unwrap();

    let deliver_at = |runner: &mut SurfaceRunner, now_ms: i64, kind: EventKind, elapsed: f32| -> Vec<Effect> {
        runner.now = now_ms;
        let event = Event {
            now: Moment(now_ms),
            side: Side::Client,
            plan: runner.plan.name(),
            generation: runner.record.generation(),
            kind,
        };
        let res = step(&runner.plan, runner.record.clone(), runner.view.clone(), event);
        assert_eq!(res.record.ended(), None, "unexpected end: {:?}", res.record.ended());
        runner.record = res.record;
        runner.view = res.view;
        runner.apply_effects(&res.effects);
        runner.step_by(elapsed);
        res.effects
    };
    let step_frames = |runner: &mut SurfaceRunner, frames: usize| {
        for _ in 0..frames {
            runner.step_by(FRAME);
        }
    };

    assert!((runner.layout_width(fill_box_id) - 50.0).abs() < 0.5, "starts at 50");

    // Start a 2000ms CSS width transition 50 -> 109 on Plans, then advance ~200ms so it is mid-flight.
    runner.tap(plans_inst, vec![], "Plans", "bump");
    step_frames(&mut runner, 12); // ~200ms of 2000ms transition
    let pre_carry = runner.layout_width(fill_box_id);
    assert!(
        pre_carry > 52.0 && pre_carry < 100.0,
        "2s PropertyTransition must be actively mid-flight before carry: got {pre_carry}"
    );

    // Carry Plans(109) -> Checkout(218) while the 2s PropertyTransition is running.
    runner.tap(plans_inst, vec![], "Plans", "continue");
    let checkout_inst = runner.record.stack()[1].instance;
    deliver_at(
        &mut runner,
        5_000,
        EventKind::Carried {
            into: checkout_inst,
            into_path: checkout_prog.clone(),
            from: plans_inst,
            from_path: plans_prog.clone(),
        },
        0.0,
    );
    assert_eq!(nux_machine::settle(&runner.plan, &runner.record, runner.view.clone()), runner.view, "silenced transitions survive settle()");

    // Carry eases 109 -> 218 over 400ms.
    step_frames(&mut runner, 6); // ~100ms
    let w100 = runner.layout_width(fill_box_id);
    assert!(w100 > 111.0 && w100 < 216.0, "carry eases mid-flight at ~100ms: {w100}");
    step_frames(&mut runner, 22); // >= 450ms total
    assert!((runner.layout_width(fill_box_id) - 218.0).abs() < 0.5, "carry lands at 218");

    // Advance 2000ms MORE (past the old 2s transition): width must NEVER pull back toward 109.
    step_frames(&mut runner, 120);
    assert!(
        (runner.layout_width(fill_box_id) - 218.0).abs() < 0.5,
        "cancelled 2s PropertyTransition must never resume pulling width back toward 109: got {}",
        runner.layout_width(fill_box_id)
    );

    // Trigger a non-carry mutation on Checkout (218 -> 118): the restored 2000ms
    // PropertyTransition must ease smoothly instead of snapping immediately to 118.
    let shrink_obj = runner.names.object(prog_comp, "shrink").unwrap();
    let shrink_h = (0..runner.plan.tables().handlers.len())
        .find(|&i| runner.plan.tables().handlers[i].component == prog_comp && runner.plan.tables().handlers[i].object == shrink_obj)
        .map(|i| primer_plan::HandlerId(i as u32))
        .unwrap();
    deliver_at(
        &mut runner,
        8_000,
        EventKind::Scene {
            instance: checkout_inst,
            path: checkout_prog.clone(),
            heard: Heard::Handler(shrink_h),
            values: vec![],
        },
        0.0,
    );
    step_frames(&mut runner, 12); // ~200ms into 2000ms linear transition 218 -> 118
    let post_w = runner.layout_width(fill_box_id);
    assert!(
        post_w > 130.0 && post_w < 214.0,
        "restored PropertyTransition must ease post-carry writes (218 -> 118): got {post_w}"
    );
    step_frames(&mut runner, 120); // >= 2000ms
    assert!((runner.layout_width(fill_box_id) - 118.0).abs() < 0.5, "post-carry transition lands at 118");
}

/// UNIV-8329 P2 #2: Repeated forward/back carries on a shared empty surface
/// reuse the pooled `CubicEaseInterpolator` and `LinearAnimation` definitions
/// in `ComponentView::carry_defs` / `PageDefs` instead of allocating permanent
/// parentless definition objects on every carry.
#[test]
fn repeated_carries_reuse_pooled_carry_easing_definitions() {
    const POOL_NUX: &str = r##"routes nav
  plans "/"
  checkout "/checkout"

event client started()

component App
  on started
    begin

  action begin
    nav = push(nav, path("plans"))

  action next
    nav = push(nav, path("checkout"))

  action go_back
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "plans"
        Plans(next=next) presentation="cover"
      if e.name == "checkout"
        Checkout(back=go_back) presentation="custom"

component Progress transferable
  props
    fill: number

  view
    column width=327 height=16 background-color="#2f3a3e"
      box id="fill" width=fill height=6 background-color="#e0b45c"

component Plans
  props
    next: action

  view
    column width=390 height=844 gap=12 background-color="#0d1214"
      Progress(fill=109) id="progress" shared-element="progress"
      button id="continue" press=next height=44 background-color="#eef3f1"
        text "Continue" color="#0d1214" font-size=16

component Checkout
  props
    back: action

  view
    column width=390 height=844 gap=12 background-color="#0d1214"
      Progress(fill=218) id="progress" shared-element="progress"
      button id="back" press=back height=44 background-color="#232c30"
        text "Back" color="#eef3f1" font-size=16
"##;

    let files = [("main.pr", POOL_NUX)];
    let (mut runner, _) = SurfaceRunner::open(&files, &[], 390.0, 844.0);
    let plans_inst = runner.record.stack()[0].instance;
    let plans_prog = vec![Step { region: runner.use_region("Plans", "Progress"), key: Key::Arm(0) }];
    let checkout_prog = vec![Step { region: runner.use_region("Checkout", "Progress"), key: Key::Arm(0) }];

    let prog_comp = runner.component_id("Progress");
    let fill_obj = runner.names.object(prog_comp, "fill").unwrap();
    let fill_el = runner
        .plan
        .instance_content(prog_comp)
        .iter()
        .copied()
        .find(|&el| runner.plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(fill_obj)))
        .unwrap();
    let fill_box_id = runner.view.of(plans_inst).unwrap().nested.iter().find(|n| n.step == plans_prog[0]).unwrap().state.made_with.unwrap()
        + runner.plan.instance_place(fill_el).unwrap();

    let deliver_at = |runner: &mut SurfaceRunner, now_ms: i64, kind: EventKind| -> Vec<Effect> {
        runner.now = now_ms;
        let event = Event {
            now: Moment(now_ms),
            side: Side::Client,
            plan: runner.plan.name(),
            generation: runner.record.generation(),
            kind,
        };
        let res = step(&runner.plan, runner.record.clone(), runner.view.clone(), event);
        assert_eq!(res.record.ended(), None, "unexpected end: {:?}", res.record.ended());
        runner.record = res.record;
        runner.view = res.view;
        runner.apply_effects(&res.effects);
        runner.step_by(0.0);
        res.effects
    };
    let step_frames = |runner: &mut SurfaceRunner, frames: usize| {
        for _ in 0..frames {
            runner.step_by(FRAME);
        }
    };

    let mut now = 5_000i64;
    let mut fwd_def_id: Option<u64> = None;
    let mut back_def_id: Option<u64> = None;
    for round in 0..8usize {
        runner.now = now;
        runner.tap(plans_inst, vec![], "Plans", "continue");
        let checkout_inst = runner.record.stack()[1].instance;
        let fwd_fx = deliver_at(
            &mut runner,
            now,
            EventKind::Carried {
                into: checkout_inst,
                into_path: checkout_prog.clone(),
                from: plans_inst,
                from_path: plans_prog.clone(),
            },
        );
        let fwd_creates: usize = fwd_fx
            .iter()
            .filter_map(|e| match e {
                Effect::Scene { instance, writes } if *instance == checkout_inst => {
                    Some(writes.iter().filter(|w| matches!(w, Write::Create { .. })).count())
                }
                _ => None,
            })
            .sum();
        let fwd_plays: Vec<u64> = fwd_fx
            .iter()
            .filter_map(|e| match e {
                Effect::Scene { instance, writes } if *instance == checkout_inst => Some(
                    writes
                        .iter()
                        .filter_map(|w| match w {
                            Write::Play { definition, .. } => Some(*definition),
                            _ => None,
                        })
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            })
            .flatten()
            .collect();
        assert_eq!(fwd_plays.len(), 1, "round {round} forward carry plays 1 carry animation");
        if let Some(expected) = fwd_def_id {
            assert_eq!(fwd_creates, 0, "round {round} forward carry must reuse pooled definition (0 Creates)");
            assert_eq!(fwd_plays[0], expected, "round {round} forward carry reuses exact pooled LinearAnimation id");
        } else {
            fwd_def_id = Some(fwd_plays[0]);
        }
        step_frames(&mut runner, 26);
        assert!((runner.layout_width(fill_box_id) - 218.0).abs() < 0.5, "round {round} forward reaches 218");

        now += 1_000;
        runner.now = now;
        runner.tap(checkout_inst, vec![], "Checkout", "back");
        let before_back_id = runner.view.of(plans_inst).unwrap().next_id;
        let back_fx = deliver_at(
            &mut runner,
            now,
            EventKind::Carried {
                into: plans_inst,
                into_path: plans_prog.clone(),
                from: checkout_inst,
                from_path: checkout_prog.clone(),
            },
        );
        runner.drop_popped();
        let after_back_id = runner.view.of(plans_inst).unwrap().next_id;
        let back_creates: usize = back_fx
            .iter()
            .filter_map(|e| match e {
                Effect::Scene { instance, writes } if *instance == plans_inst => {
                    Some(writes.iter().filter(|w| matches!(w, Write::Create { .. })).count())
                }
                _ => None,
            })
            .sum();
        let back_plays: Vec<u64> = back_fx
            .iter()
            .filter_map(|e| match e {
                Effect::Scene { instance, writes } if *instance == plans_inst => Some(
                    writes
                        .iter()
                        .filter_map(|w| match w {
                            Write::Play { definition, .. } => Some(*definition),
                            _ => None,
                        })
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            })
            .flatten()
            .collect();
        assert_eq!(back_plays.len(), 1, "round {round} back carry plays 1 carry animation");
        if let Some(expected) = back_def_id {
            assert_eq!(back_creates, 0, "round {round} back carry must reuse pooled definition (0 Creates)");
            assert_eq!(back_plays[0], expected, "round {round} back carry reuses exact pooled LinearAnimation id");
            assert_eq!(
                after_back_id - before_back_id,
                1,
                "round {round} back carry allocates only 1 Play motion id"
            );
        } else {
            back_def_id = Some(back_plays[0]);
        }
        step_frames(&mut runner, 26);
        assert!((runner.layout_width(fill_box_id) - 109.0).abs() < 0.5, "round {round} back reaches 109");
        now += 1_000;
    }

    let plans_defs = runner
        .view
        .of(plans_inst)
        .unwrap()
        .state
        .as_ref()
        .unwrap()
        .carry_defs
        .as_deref()
        .expect("Plans caches carry_defs");
    assert!(!plans_defs.interpolators.is_empty(), "shared interpolator cached once");
    assert_eq!(plans_defs.animations.len(), 2, "only 2 pooled LinearAnimations (forward + back) across 16 carries");
    assert_eq!(nux_machine::settle(&runner.plan, &runner.record, runner.view.clone()), runner.view, "pooled carry_defs survive settle()");
}

/// UNIV-8329 P2 #3: Covering a destination row mid-flight puts its carry easing
/// motion to sleep via `Command::Sleep`. Waiting longer than the 400ms flight
/// while asleep, revealing the row, and immediately carrying back must exclude
/// sleeping time from elapsed progress and start the reverse carry from the
/// paused intermediate width instead of snapping to the end value (218).
#[test]
fn carry_easing_sleep_pause_preserves_progress_on_retarget() {
    const SLEEP_RETARGET_NUX: &str = r##"routes nav
  plans "/"
  checkout "/checkout"
  cover "/cover"

event client started()

component App
  on started
    begin

  action begin
    nav = push(nav, path("plans"))

  action to_checkout
    nav = push(nav, path("checkout"))

  action to_cover
    nav = push(nav, path("cover"))

  action go_back
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "plans"
        Plans(next=to_checkout) presentation="cover"
      if e.name == "checkout"
        Checkout(cover=to_cover, back=go_back) presentation="custom"
      if e.name == "cover"
        Cover(back=go_back) presentation="custom"

component Progress transferable
  props
    fill: number

  view
    column width=327 height=16 background-color="#2f3a3e"
      box id="fill" width=fill height=6 background-color="#e0b45c"

component Plans
  props
    next: action

  view
    column width=390 height=844 gap=12 background-color="#0d1214"
      Progress(fill=109) id="progress" shared-element="progress"
      button id="continue" press=next height=44 background-color="#eef3f1"
        text "Continue" color="#0d1214" font-size=16

component Checkout
  props
    cover: action
    back: action

  view
    column width=390 height=844 gap=12 background-color="#0d1214"
      Progress(fill=218) id="progress" shared-element="progress"
      button id="cover" press=cover height=44 background-color="#334455"
        text "Cover" color="#ffffff" font-size=16
      button id="back" press=back height=44 background-color="#232c30"
        text "Back" color="#eef3f1" font-size=16

component Cover
  props
    back: action

  view
    column width=390 height=844 gap=12 background-color="#111111"
      button id="close" press=back height=44 background-color="#eef3f1"
        text "Close" color="#0d1214" font-size=16
"##;

    let files = [("main.pr", SLEEP_RETARGET_NUX)];
    let (mut runner, _) = SurfaceRunner::open(&files, &[], 390.0, 844.0);
    let plans_inst = runner.record.stack()[0].instance;
    let plans_prog = vec![Step { region: runner.use_region("Plans", "Progress"), key: Key::Arm(0) }];
    let checkout_prog = vec![Step { region: runner.use_region("Checkout", "Progress"), key: Key::Arm(0) }];

    let prog_comp = runner.component_id("Progress");
    let fill_obj = runner.names.object(prog_comp, "fill").unwrap();
    let fill_el = runner
        .plan
        .instance_content(prog_comp)
        .iter()
        .copied()
        .find(|&el| runner.plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(fill_obj)))
        .unwrap();
    let fill_box_id = runner.view.of(plans_inst).unwrap().nested.iter().find(|n| n.step == plans_prog[0]).unwrap().state.made_with.unwrap()
        + runner.plan.instance_place(fill_el).unwrap();

    let deliver_at = |runner: &mut SurfaceRunner, now_ms: i64, kind: EventKind, elapsed: f32| -> Vec<Effect> {
        runner.now = now_ms;
        let event = Event {
            now: Moment(now_ms),
            side: Side::Client,
            plan: runner.plan.name(),
            generation: runner.record.generation(),
            kind,
        };
        let res = step(&runner.plan, runner.record.clone(), runner.view.clone(), event);
        assert_eq!(res.record.ended(), None, "unexpected end: {:?}", res.record.ended());
        runner.record = res.record;
        runner.view = res.view;
        runner.apply_effects(&res.effects);
        runner.step_by(elapsed);
        res.effects
    };
    let tap_at = |runner: &mut SurfaceRunner, now_ms: i64, instance: Instance, comp_name: &str, obj_name: &str| {
        let comp = runner.component_id(comp_name);
        let obj = runner.names.object(comp, obj_name).unwrap();
        let h = (0..runner.plan.tables().handlers.len())
            .find(|&i| runner.plan.tables().handlers[i].component == comp && runner.plan.tables().handlers[i].object == obj)
            .map(|i| primer_plan::HandlerId(i as u32))
            .unwrap();
        deliver_at(runner, now_ms, EventKind::Scene { instance, path: vec![], heard: Heard::Handler(h), values: vec![] }, 0.0);
    };
    let step_frames = |runner: &mut SurfaceRunner, frames: usize| {
        for _ in 0..frames {
            runner.step_by(FRAME);
        }
    };

    // 1. Carry Plans(109) -> Checkout(218) at t=5000, advance ~100ms (6 frames).
    tap_at(&mut runner, 5_000, plans_inst, "Plans", "continue");
    let checkout_inst = runner.record.stack()[1].instance;
    deliver_at(
        &mut runner,
        5_000,
        EventKind::Carried {
            into: checkout_inst,
            into_path: checkout_prog.clone(),
            from: plans_inst,
            from_path: plans_prog.clone(),
        },
        0.0,
    );
    step_frames(&mut runner, 6); // ~100ms
    let mid_w = runner.layout_width(fill_box_id);
    assert!(mid_w > 115.0 && mid_w < 195.0, "mid-flight width at ~100ms: {mid_w}");

    // 2. Push Cover at t=5100 -> Checkout sleeps via Command::Sleep, pausing CarryEasing.
    tap_at(&mut runner, 5_100, checkout_inst, "Checkout", "cover");
    let cover_inst = runner.record.stack()[2].instance;
    let checkout_view = runner.view.of(checkout_inst).unwrap();
    assert!(checkout_view.asleep, "Checkout must be asleep under Cover");
    let ce_paused = checkout_view
        .nested
        .iter()
        .find(|n| n.step == checkout_prog[0])
        .unwrap()
        .state
        .carry_easing
        .as_deref()
        .expect("Checkout keeps CarryEasing while asleep");
    assert_eq!(ce_paused.paused_at, Some(Moment(5_100)));

    // 3. Wait 1000ms (wall clock 5100 -> 6100, > 400ms flight) while asleep.
    step_frames(&mut runner, 60);
    assert!(
        (runner.layout_width(fill_box_id) - mid_w).abs() < 1.0,
        "sleeping carry motion must remain frozen at {mid_w}: got {}",
        runner.layout_width(fill_box_id)
    );

    // 4. Pop Cover at t=6100 -> Checkout wakes with paused_ms = 1000.
    tap_at(&mut runner, 6_100, cover_inst, "Cover", "close");
    runner.drop_popped();
    let checkout_awake = runner.view.of(checkout_inst).unwrap();
    assert!(!checkout_awake.asleep, "Checkout must be awake after Cover pops");
    let ce_awake = checkout_awake
        .nested
        .iter()
        .find(|n| n.step == checkout_prog[0])
        .unwrap()
        .state
        .carry_easing
        .as_deref()
        .expect("Checkout retains CarryEasing after wake");
    assert_eq!(ce_awake.paused_at, None);
    assert_eq!(ce_awake.paused_ms, 1_000);
    assert_eq!(nux_machine::settle(&runner.plan, &runner.record, runner.view.clone()), runner.view, "resumed carry_easing survives settle()");

    // 5. Immediately carry back to Plans(109) at t=6100: wall-clock elapsed is
    //    1100ms >= 400ms, but active elapsed is 100ms < 400ms, so the reverse
    //    carry must start near mid_w (NEVER jump to 218!).
    tap_at(&mut runner, 6_100, checkout_inst, "Checkout", "back");
    deliver_at(
        &mut runner,
        6_100,
        EventKind::Carried {
            into: plans_inst,
            into_path: plans_prog.clone(),
            from: checkout_inst,
            from_path: checkout_prog.clone(),
        },
        0.0,
    );
    runner.drop_popped();
    let reverse_start = runner.layout_width(fill_box_id);
    assert!(
        (reverse_start - mid_w).abs() < 12.0 && reverse_start < 200.0,
        "reverse carry after Sleep/Wake must start from paused intermediate width ~{mid_w}, NOT snap to 218: got {reverse_start}"
    );
    step_frames(&mut runner, 26); // >= 400ms
    assert!((runner.layout_width(fill_box_id) - 109.0).abs() < 0.5, "reverse carry lands cleanly at 109");
}

/// UNIV-8329 r3 P2 #1: Carrying mid-flight from a site with an active root
/// `PropertyTransition` (silenced during flight) into a destination site that
/// explicitly disables that root transition (`propertyKey = 0` via use-site
/// `width=` override) must NOT restore `prev_st.property` over `0`.
#[test]
fn mid_flight_carry_into_site_overridden_width_keeps_transition_disabled() {
    const SITE_DISABLE_NUX: &str = r##"routes nav
  plans "/"
  checkout "/checkout"
  summary "/summary"

event client started()

component App
  on started
    begin

  action begin
    nav = push(nav, path("plans"))

  action to_checkout
    nav = push(nav, path("checkout"))

  action to_summary
    nav = push(nav, path("summary"))

  view
    for e in stack(nav) key=e.id
      if e.name == "plans"
        Plans(next=to_checkout) presentation="cover"
      if e.name == "checkout"
        Checkout(next=to_summary) presentation="custom"
      if e.name == "summary"
        Summary presentation="custom"

component Bar transferable
  props
    fill: number

  view
    box id="bar" width=fill height=24 transition="width 2000ms linear" background-color="#e0b45c"

component Plans
  props
    next: action

  view
    column width=390 height=844 gap=12 background-color="#0d1214"
      Bar(fill=109) id="bar" shared-element="bar"
      button id="continue" press=next height=44 background-color="#eef3f1"
        text "Continue" color="#0d1214" font-size=16

component Checkout
  props
    next: action

  view
    column width=390 height=844 gap=12 background-color="#0d1214"
      Bar(fill=218) id="bar" shared-element="bar"
      button id="summary" press=next height=44 background-color="#eef3f1"
        text "Summary" color="#0d1214" font-size=16

component Summary
  view
    column width=390 height=844 gap=12 background-color="#0d1214"
      Bar(fill=218) id="bar" shared-element="bar" width=300
"##;

    let files = [("main.pr", SITE_DISABLE_NUX)];
    let (mut runner, _) = SurfaceRunner::open(&files, &[], 390.0, 844.0);
    let plans_inst = runner.record.stack()[0].instance;
    let plans_bar = vec![Step { region: runner.use_region("Plans", "Bar"), key: Key::Arm(0) }];
    let checkout_bar = vec![Step { region: runner.use_region("Checkout", "Bar"), key: Key::Arm(0) }];
    let summary_bar = vec![Step { region: runner.use_region("Summary", "Bar"), key: Key::Arm(0) }];

    let bar_comp = runner.component_id("Bar");
    let root_el = runner.plan.instance_roots(bar_comp)[0];
    let pt_pos = runner
        .plan
        .tables()
        .element_objects_of(root_el)
        .unwrap()
        .iter()
        .enumerate()
        .find_map(|(pos, obj)| (obj.kind == 60005).then_some(pos as u64))
        .expect("Bar root PropertyTransition");
    let bar_base = runner
        .view
        .of(plans_inst)
        .unwrap()
        .nested
        .iter()
        .find(|n| n.step == plans_bar[0])
        .unwrap()
        .state
        .made_with
        .unwrap();
    let bar_box_id = bar_base + runner.plan.instance_place(root_el).unwrap();
    let pt_id = bar_box_id + pt_pos;

    let deliver_at = |runner: &mut SurfaceRunner, now_ms: i64, kind: EventKind, elapsed: f32| -> Vec<Effect> {
        runner.now = now_ms;
        let event = Event {
            now: Moment(now_ms),
            side: Side::Client,
            plan: runner.plan.name(),
            generation: runner.record.generation(),
            kind,
        };
        let res = step(&runner.plan, runner.record.clone(), runner.view.clone(), event);
        assert_eq!(res.record.ended(), None, "unexpected end: {:?}", res.record.ended());
        runner.record = res.record;
        runner.view = res.view;
        runner.apply_effects(&res.effects);
        runner.step_by(elapsed);
        res.effects
    };
    let step_frames = |runner: &mut SurfaceRunner, frames: usize| {
        for _ in 0..frames {
            runner.step_by(FRAME);
        }
    };

    let last_pt_key_write = |effects: &[Effect]| -> Option<u32> {
        effects
            .iter()
            .filter_map(|e| match e {
                Effect::Scene { writes, .. } => Some(writes.iter()),
                _ => None,
            })
            .flatten()
            .filter_map(|w| match w {
                Write::SetId {
                    id,
                    property: 60033,
                    value: nux_machine::CommandValue::Unsigned(pk),
                    ..
                } if *id == pt_id => Some(*pk),
                _ => None,
            })
            .next_back()
    };

    // Initially PropertyTransition is live on Plans.
    assert!(runner.command_slot(pt_id).is_some(), "Bar root PropertyTransition starts live on Plans");

    // 1. Carry Plans(109) -> Checkout(218) at t=5000 (silences pt_id during flight).
    runner.now = 5_000;
    runner.tap(plans_inst, vec![], "Plans", "continue");
    let checkout_inst = runner.record.stack()[1].instance;
    let checkout_fx = deliver_at(
        &mut runner,
        5_000,
        EventKind::Carried {
            into: checkout_inst,
            into_path: checkout_bar.clone(),
            from: plans_inst,
            from_path: plans_bar.clone(),
        },
        0.0,
    );
    step_frames(&mut runner, 6); // ~100ms (mid-flight)
    let checkout_ce = runner
        .view
        .of(checkout_inst)
        .unwrap()
        .nested
        .iter()
        .find(|n| n.step == checkout_bar[0])
        .unwrap()
        .state
        .carry_easing
        .as_deref()
        .expect("Checkout holds active carry_easing with silenced transition");
    assert_eq!(checkout_ce.silenced_transitions.len(), 1);
    assert_eq!(
        last_pt_key_write(&checkout_fx),
        Some(0),
        "Checkout carry silences PropertyTransition with propertyKey=0"
    );

    // 2. Carry mid-flight into Summary where `Bar(fill=218) width=300` overrides root width
    //    and explicitly disables its PropertyTransition (`propertyKey = 0`).
    runner.now = 5_100;
    runner.tap(checkout_inst, vec![], "Checkout", "summary");
    let summary_inst = runner.record.stack()[2].instance;
    let summary_fx = deliver_at(
        &mut runner,
        5_100,
        EventKind::Carried {
            into: summary_inst,
            into_path: summary_bar.clone(),
            from: checkout_inst,
            from_path: checkout_bar.clone(),
        },
        0.0,
    );
    assert_eq!(
        last_pt_key_write(&summary_fx),
        Some(0),
        "restoring prev silenced transition must NOT overwrite Summary's explicit propertyKey=0 disable"
    );
    assert!((runner.layout_width(bar_box_id) - 300.0).abs() < 0.5, "Summary site width=300 applies");
    // Verify in `nux-engine` that writing width directly on Summary snaps immediately
    // with zero active CSS property transitions (transition remains disabled).
    assert!(
        runner.player.scene.set_driver_number(EngineObjectRef::Id(bar_box_id), 646, 150.0)
            || runner.player.scene.set_driver_number(EngineObjectRef::Id(bar_box_id), 7, 150.0)
    );
    assert_eq!(
        runner.player.scene.motions.active_property_transition_count(),
        0,
        "Summary's disabled PropertyTransition must not intercept subsequent width writes"
    );
}

/// UNIV-8329 r3 P2 #2: `View::commit_presented_page_defs` and
/// `View::commit_page_defs` preserve `carry_defs` into the page's bottom row so
/// repeated forward-carry + pop cycles (without carrying back) never leak new
/// parentless carry animation definitions.
#[test]
fn commit_page_defs_preserves_carry_defs_across_forward_carry_and_pop_without_back_carry() {
    const COMMIT_POOL_NUX: &str = r##"routes nav
  plans "/"
  checkout "/checkout"

event client started()

component App
  on started
    begin

  action begin
    nav = push(nav, path("plans"))

  action next
    nav = push(nav, path("checkout"))

  action go_back
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "plans"
        Plans(next=next) presentation="cover"
      if e.name == "checkout"
        Checkout(back=go_back) presentation="custom"

component Progress transferable
  props
    fill: number

  view
    column width=327 height=16 background-color="#2f3a3e"
      box id="fill" width=fill height=6 background-color="#e0b45c"

component Plans
  props
    next: action

  view
    column width=390 height=844 gap=12 background-color="#0d1214"
      Progress(fill=109) id="progress" shared-element="progress"
      button id="continue" press=next height=44 background-color="#eef3f1"
        text "Continue" color="#0d1214" font-size=16

component Checkout
  props
    back: action

  view
    column width=390 height=844 gap=12 background-color="#0d1214"
      Progress(fill=218) id="progress" shared-element="progress"
      button id="back" press=back height=44 background-color="#232c30"
        text "Back" color="#eef3f1" font-size=16
"##;

    let files = [("main.pr", COMMIT_POOL_NUX)];
    let (mut runner, _) = SurfaceRunner::open(&files, &[], 390.0, 844.0);
    let plans_inst = runner.record.stack()[0].instance;
    let plans_prog = vec![Step { region: runner.use_region("Plans", "Progress"), key: Key::Arm(0) }];
    let checkout_prog = vec![Step { region: runner.use_region("Checkout", "Progress"), key: Key::Arm(0) }];

    let deliver_at = |runner: &mut SurfaceRunner, now_ms: i64, kind: EventKind| -> Vec<Effect> {
        runner.now = now_ms;
        let event = Event {
            now: Moment(now_ms),
            side: Side::Client,
            plan: runner.plan.name(),
            generation: runner.record.generation(),
            kind,
        };
        let res = step(&runner.plan, runner.record.clone(), runner.view.clone(), event);
        assert_eq!(res.record.ended(), None, "unexpected end: {:?}", res.record.ended());
        runner.record = res.record;
        runner.view = res.view;
        runner.apply_effects(&res.effects);
        runner.step_by(0.0);
        res.effects
    };

    // Directly verify `commit_page_defs` on a detached snapshot as well as
    // `commit_presented_page_defs` across repeated forward-carry + pop cycles.
    let mut cached_anim_id: Option<u64> = None;
    let mut now = 5_000i64;
    for round in 0..6usize {
        runner.now = now;
        runner.tap(plans_inst, vec![], "Plans", "continue");
        let checkout_inst = runner.record.stack()[1].instance;
        let fwd_fx = deliver_at(
            &mut runner,
            now,
            EventKind::Carried {
                into: checkout_inst,
                into_path: checkout_prog.clone(),
                from: plans_inst,
                from_path: plans_prog.clone(),
            },
        );
        let fwd_creates: usize = fwd_fx
            .iter()
            .filter_map(|e| match e {
                Effect::Scene { instance, writes } if *instance == checkout_inst => {
                    Some(writes.iter().filter(|w| matches!(w, Write::Create { .. })).count())
                }
                _ => None,
            })
            .sum();
        let fwd_plays: Vec<u64> = fwd_fx
            .iter()
            .filter_map(|e| match e {
                Effect::Scene { instance, writes } if *instance == checkout_inst => Some(
                    writes
                        .iter()
                        .filter_map(|w| match w {
                            Write::Play { definition, .. } => Some(*definition),
                            _ => None,
                        })
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            })
            .flatten()
            .collect();
        assert_eq!(fwd_plays.len(), 1, "round {round} plays 1 carry animation");
        if let Some(expected) = cached_anim_id {
            assert_eq!(fwd_creates, 0, "round {round} must reuse committed carry_defs (0 Creates)");
            assert_eq!(fwd_plays[0], expected, "round {round} must reuse exact pooled LinearAnimation id");
        } else {
            cached_anim_id = Some(fwd_plays[0]);
        }

        // Exercise both commit entry points (even rounds: commit_page_defs on
        // cloned InstanceView; odd rounds: commit_presented_page_defs).
        if round % 2 == 0 {
            let checkout_snapshot = runner.view.of(checkout_inst).unwrap().clone();
            runner.view.commit_page_defs(plans_inst, &checkout_snapshot);
        } else {
            runner.view.commit_presented_page_defs(plans_inst, checkout_inst);
        }

        // Pop Checkout WITHOUT carrying back!
        now += 1_000;
        runner.now = now;
        runner.tap(checkout_inst, vec![], "Checkout", "back");
        runner.drop_popped();
        now += 1_000;
    }

    let plans_defs = runner
        .view
        .of(plans_inst)
        .unwrap()
        .state
        .as_ref()
        .unwrap()
        .carry_defs
        .as_deref()
        .expect("Plans retains committed carry_defs after pops without back-carry");
    assert!(!plans_defs.interpolators.is_empty());
    assert_eq!(plans_defs.animations.len(), 1);
    assert_eq!(nux_machine::settle(&runner.plan, &runner.record, runner.view.clone()), runner.view);
}

/// UNIV-8329 r3 P2 #3: Once an artboard's carry definition cache reaches
/// `MAX_CARRY_DEFS` (64), brand-new uncached endpoint combinations emit ZERO
/// `Write::Create` motion definitions and gracefully snap to their destination
/// value, while already-cached endpoint combinations still hit the pool and
/// ease smoothly.
#[test]
fn carry_easing_hard_caps_runtime_definitions_at_max_carry_defs() {
    const CAP_NUX: &str = r##"routes nav
  plans "/"
  checkout "/checkout"

event client started()

component App
  state target = 200

  on started
    begin

  action begin
    nav = push(nav, path("plans"))

  action next_distinct
    target = target + 1
    nav = push(nav, path("checkout"))

  action next_first
    target = 201
    nav = push(nav, path("checkout"))

  action go_back
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "plans"
        Plans(next=next_distinct, retry_first=next_first) presentation="cover"
      if e.name == "checkout"
        Checkout(target=target, back=go_back) presentation="custom"

component Progress transferable
  props
    fill: number

  view
    column width=327 height=16 background-color="#2f3a3e"
      box id="fill" width=fill height=6 background-color="#e0b45c"

component Plans
  props
    next: action
    retry_first: action

  view
    column width=390 height=844 gap=12 background-color="#0d1214"
      Progress(fill=100) id="progress" shared-element="progress"
      button id="continue" press=next height=44 background-color="#eef3f1"
        text "Continue" color="#0d1214" font-size=16
      button id="retry" press=retry_first height=44 background-color="#334455"
        text "RetryFirst" color="#ffffff" font-size=16

component Checkout
  props
    target: number
    back: action

  view
    column width=390 height=844 gap=12 background-color="#0d1214"
      Progress(fill=target) id="progress" shared-element="progress"
      button id="back" press=back height=44 background-color="#232c30"
        text "Back" color="#eef3f1" font-size=16
"##;

    let files = [("main.pr", CAP_NUX)];
    let (mut runner, _) = SurfaceRunner::open(&files, &[], 390.0, 844.0);
    let plans_inst = runner.record.stack()[0].instance;
    let plans_prog = vec![Step { region: runner.use_region("Plans", "Progress"), key: Key::Arm(0) }];
    let checkout_prog = vec![Step { region: runner.use_region("Checkout", "Progress"), key: Key::Arm(0) }];

    let prog_comp = runner.component_id("Progress");
    let fill_obj = runner.names.object(prog_comp, "fill").unwrap();
    let fill_el = runner
        .plan
        .instance_content(prog_comp)
        .iter()
        .copied()
        .find(|&el| runner.plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(fill_obj)))
        .unwrap();
    let fill_offset = runner.plan.instance_place(fill_el).unwrap();

    let deliver_at = |runner: &mut SurfaceRunner, now_ms: i64, kind: EventKind| -> Vec<Effect> {
        runner.now = now_ms;
        let event = Event {
            now: Moment(now_ms),
            side: Side::Client,
            plan: runner.plan.name(),
            generation: runner.record.generation(),
            kind,
        };
        let res = step(&runner.plan, runner.record.clone(), runner.view.clone(), event);
        assert_eq!(res.record.ended(), None, "unexpected end: {:?}", res.record.ended());
        runner.record = res.record;
        runner.view = res.view;
        runner.apply_effects(&res.effects);
        runner.step_by(0.0);
        res.effects
    };
    let step_frames = |runner: &mut SurfaceRunner, frames: usize| {
        for _ in 0..frames {
            runner.step_by(FRAME);
        }
    };

    let mut now = 5_000i64;
    let mut first_anim_id: Option<u64> = None;
    for round in 0..70usize {
        runner.now = now;
        runner.tap(plans_inst, vec![], "Plans", "continue");
        let checkout_inst = runner.record.stack()[1].instance;
        let carried_fill_id = runner
            .view
            .of(plans_inst)
            .unwrap()
            .nested
            .iter()
            .find(|n| n.step == plans_prog[0])
            .unwrap()
            .state
            .made_with
            .unwrap()
            + fill_offset;
        let fwd_fx = deliver_at(
            &mut runner,
            now,
            EventKind::Carried {
                into: checkout_inst,
                into_path: checkout_prog.clone(),
                from: plans_inst,
                from_path: plans_prog.clone(),
            },
        );
        let fwd_creates: usize = fwd_fx
            .iter()
            .filter_map(|e| match e {
                Effect::Scene { instance, writes } if *instance == checkout_inst => {
                    Some(writes.iter().filter(|w| matches!(w, Write::Create { .. })).count())
                }
                _ => None,
            })
            .sum();
        let fwd_plays: Vec<u64> = fwd_fx
            .iter()
            .filter_map(|e| match e {
                Effect::Scene { instance, writes } if *instance == checkout_inst => Some(
                    writes
                        .iter()
                        .filter_map(|w| match w {
                            Write::Play { definition, .. } => Some(*definition),
                            _ => None,
                        })
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            })
            .flatten()
            .collect();

        let expected_target = (201 + round) as f32;
        if round < 64 {
            assert_eq!(fwd_plays.len(), 1, "round {round} (< 64) eases via carry animation");
            assert!(fwd_creates > 0, "round {round} (< 64) allocates new pooled definition");
            if round == 0 {
                first_anim_id = Some(fwd_plays[0]);
            }
        } else {
            assert_eq!(fwd_creates, 0, "round {round} (>= 64) must allocate ZERO runtime definitions");
            assert_eq!(fwd_plays.len(), 0, "round {round} (>= 64) uncached carry snaps without Play");
            assert!(
                (runner.layout_width(carried_fill_id) - expected_target).abs() < 0.5,
                "round {round} (>= 64) snaps cleanly to {expected_target}: got {}",
                runner.layout_width(carried_fill_id)
            );
        }

        runner.view.commit_presented_page_defs(plans_inst, checkout_inst);
        now += 1_000;
        runner.now = now;
        runner.tap(checkout_inst, vec![], "Checkout", "back");
        runner.drop_popped();
        now += 1_000;
    }

    let plans_defs = runner
        .view
        .of(plans_inst)
        .unwrap()
        .state
        .as_ref()
        .unwrap()
        .carry_defs
        .as_deref()
        .expect("Plans holds capped carry_defs");
    assert_eq!(plans_defs.animations.len(), 64, "carry_defs strictly capped at MAX_CARRY_DEFS = 64");
    assert_eq!(nux_machine::settle(&runner.plan, &runner.record, runner.view.clone()), runner.view);

    // Even when full at 64/64, an already-cached endpoint combination (`100 -> 201`)
    // still hits the pool with ZERO new Creates and eases smoothly!
    runner.now = now;
    runner.tap(plans_inst, vec![], "Plans", "retry");
    let checkout_hit = runner.record.stack()[1].instance;
    let hit_fill_id = runner
        .view
        .of(plans_inst)
        .unwrap()
        .nested
        .iter()
        .find(|n| n.step == plans_prog[0])
        .unwrap()
        .state
        .made_with
        .unwrap()
        + fill_offset;
    let hit_fx = deliver_at(
        &mut runner,
        now,
        EventKind::Carried {
            into: checkout_hit,
            into_path: checkout_prog.clone(),
            from: plans_inst,
            from_path: plans_prog.clone(),
        },
    );
    let hit_creates: usize = hit_fx
        .iter()
        .filter_map(|e| match e {
            Effect::Scene { instance, writes } if *instance == checkout_hit => {
                Some(writes.iter().filter(|w| matches!(w, Write::Create { .. })).count())
            }
            _ => None,
        })
        .sum();
    let hit_plays: Vec<u64> = hit_fx
        .iter()
        .filter_map(|e| match e {
            Effect::Scene { instance, writes } if *instance == checkout_hit => Some(
                writes
                    .iter()
                    .filter_map(|w| match w {
                        Write::Play { definition, .. } => Some(*definition),
                        _ => None,
                    })
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(hit_creates, 0, "cached hit at 64/64 emits ZERO Creates");
    assert_eq!(hit_plays, vec![first_anim_id.unwrap()], "cached hit at 64/64 reuses first pooled definition");
    step_frames(&mut runner, 6); // ~100ms
    let hit_mid = runner.layout_width(hit_fill_id);
    assert!(hit_mid > 105.0 && hit_mid < 195.0, "cached hit at 64/64 eases smoothly mid-flight: {hit_mid}");
    step_frames(&mut runner, 22);
    assert!((runner.layout_width(hit_fill_id) - 201.0).abs() < 0.5, "cached hit lands at 201");
}

/// UNIV-8329 r4 P2: On the 65th uncached carry (after `MAX_CARRY_DEFS = 64` is
/// reached), a carried component with `transition="width 2000ms linear"` and an
/// active CSS transition cancels that transition, snaps immediately to
/// `track.end` (without starting a 2000ms CSS transition), and restores its
/// `PropertyTransition` so subsequent non-carry mutations ease normally.
#[test]
fn carry_easing_cap_reached_snaps_transitioned_target_and_restores_transition() {
    const CAP_TRANSITION_NUX: &str = r##"routes nav
  plans "/"
  checkout "/checkout"

event client started()

component App
  state target = 200

  on started
    begin

  action begin
    nav = push(nav, path("plans"))

  action next_distinct
    target = target + 1
    nav = push(nav, path("checkout"))

  action go_back
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "plans"
        Plans(next=next_distinct) presentation="cover"
      if e.name == "checkout"
        Checkout(target=target, back=go_back) presentation="custom"

component Progress transferable
  props
    fill: number

  state extra = 0

  action shrink
    extra = -100

  view
    column width=327 height=48 background-color="#2f3a3e"
      box id="fill" width=(fill + extra) height=6 transition="width 2000ms linear" background-color="#e0b45c"
      button id="shrink" press=shrink height=32 background-color="#444444"
        text "Shrink" color="#ffffff" font-size=12

component Plans
  props
    next: action

  state wide = true

  action reset_narrow
    wide = false

  action bump_wide
    wide = true

  view
    column width=390 height=844 gap=12 background-color="#0d1214"
      Progress(fill=(wide ? 100 : 50)) id="progress" shared-element="progress"
      button id="narrow" press=reset_narrow height=44 background-color="#222222"
        text "Narrow" color="#ffffff" font-size=16
      button id="bump" press=bump_wide height=44 background-color="#334455"
        text "Bump" color="#ffffff" font-size=16
      button id="continue" press=next height=44 background-color="#eef3f1"
        text "Continue" color="#0d1214" font-size=16

component Checkout
  props
    target: number
    back: action

  view
    column width=390 height=844 gap=12 background-color="#0d1214"
      Progress(fill=target) id="progress" shared-element="progress"
      button id="back" press=back height=44 background-color="#232c30"
        text "Back" color="#eef3f1" font-size=16
"##;

    let files = [("main.pr", CAP_TRANSITION_NUX)];
    let (mut runner, _) = SurfaceRunner::open(&files, &[], 390.0, 844.0);
    let plans_inst = runner.record.stack()[0].instance;
    let plans_prog = vec![Step { region: runner.use_region("Plans", "Progress"), key: Key::Arm(0) }];
    let checkout_prog = vec![Step { region: runner.use_region("Checkout", "Progress"), key: Key::Arm(0) }];

    let prog_comp = runner.component_id("Progress");
    let fill_obj = runner.names.object(prog_comp, "fill").unwrap();
    let fill_el = runner
        .plan
        .instance_content(prog_comp)
        .iter()
        .copied()
        .find(|&el| runner.plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(fill_obj)))
        .unwrap();
    let fill_offset = runner.plan.instance_place(fill_el).unwrap();

    let deliver_at = |runner: &mut SurfaceRunner, now_ms: i64, kind: EventKind, elapsed: f32| -> Vec<Effect> {
        runner.now = now_ms;
        let event = Event {
            now: Moment(now_ms),
            side: Side::Client,
            plan: runner.plan.name(),
            generation: runner.record.generation(),
            kind,
        };
        let res = step(&runner.plan, runner.record.clone(), runner.view.clone(), event);
        assert_eq!(res.record.ended(), None, "unexpected end: {:?}", res.record.ended());
        runner.record = res.record;
        runner.view = res.view;
        runner.apply_effects(&res.effects);
        runner.step_by(elapsed);
        res.effects
    };
    let step_frames = |runner: &mut SurfaceRunner, frames: usize| {
        for _ in 0..frames {
            runner.step_by(FRAME);
        }
    };

    // 1. Fill the pooled cache to MAX_CARRY_DEFS = 64 distinct carries (`100 -> 201..264`).
    let mut now = 5_000i64;
    for _ in 0..64usize {
        runner.now = now;
        runner.tap(plans_inst, vec![], "Plans", "continue");
        let checkout_inst = runner.record.stack()[1].instance;
        deliver_at(
            &mut runner,
            now,
            EventKind::Carried {
                into: checkout_inst,
                into_path: checkout_prog.clone(),
                from: plans_inst,
                from_path: plans_prog.clone(),
            },
            0.0,
        );
        runner.view.commit_presented_page_defs(plans_inst, checkout_inst);
        now += 1_000;
        runner.now = now;
        runner.tap(checkout_inst, vec![], "Checkout", "back");
        runner.drop_popped();
        now += 1_000;
    }
    assert_eq!(
        runner.view.of(plans_inst).unwrap().state.as_ref().unwrap().carry_defs.as_deref().unwrap().animations.len(),
        64
    );

    // 2. On Plans, start an active 2000ms CSS width transition (`50 -> 100`) and advance ~200ms.
    let fill_box_id = runner
        .view
        .of(plans_inst)
        .unwrap()
        .nested
        .iter()
        .find(|n| n.step == plans_prog[0])
        .unwrap()
        .state
        .made_with
        .unwrap()
        + fill_offset;
    runner.now = now;
    runner.tap(plans_inst, vec![], "Plans", "narrow");
    step_frames(&mut runner, 130); // complete 100 -> 50 transition
    assert!((runner.layout_width(fill_box_id) - 50.0).abs() < 0.5, "Plans settled at 50");
    now += 3_000;
    runner.now = now;
    runner.tap(plans_inst, vec![], "Plans", "bump");
    step_frames(&mut runner, 12); // ~200ms into 2000ms transition 50 -> 100
    let pre_carry = runner.layout_width(fill_box_id);
    assert!(pre_carry > 52.0 && pre_carry < 92.0, "2s PropertyTransition active before 65th carry: {pre_carry}");

    // 3. 65th uncached carry (`100 -> 265`): must emit 0 Creates / 0 Plays,
    //    cancel the active 50 -> 100 transition, and snap IMMEDIATELY to 265 at t=0.
    now += 500;
    runner.now = now;
    runner.tap(plans_inst, vec![], "Plans", "continue");
    let checkout_65 = runner.record.stack()[1].instance;
    let fx_65 = deliver_at(
        &mut runner,
        now,
        EventKind::Carried {
            into: checkout_65,
            into_path: checkout_prog.clone(),
            from: plans_inst,
            from_path: plans_prog.clone(),
        },
        0.0,
    );
    let creates_65: usize = fx_65
        .iter()
        .filter_map(|e| match e {
            Effect::Scene { instance, writes } if *instance == checkout_65 => {
                Some(writes.iter().filter(|w| matches!(w, Write::Create { .. })).count())
            }
            _ => None,
        })
        .sum();
    let plays_65: usize = fx_65
        .iter()
        .filter_map(|e| match e {
            Effect::Scene { instance, writes } if *instance == checkout_65 => {
                Some(writes.iter().filter(|w| matches!(w, Write::Play { .. })).count())
            }
            _ => None,
        })
        .sum();
    assert_eq!(creates_65, 0, "65th uncached carry allocates 0 definitions");
    assert_eq!(plays_65, 0, "65th uncached carry starts 0 carry animations");
    assert!(
        (runner.layout_width(fill_box_id) - 265.0).abs() < 0.5,
        "65th uncached carry must snap immediately to 265 without starting a 2s CSS transition: got {}",
        runner.layout_width(fill_box_id)
    );
    assert_eq!(nux_machine::settle(&runner.plan, &runner.record, runner.view.clone()), runner.view, "snap-silenced CarryEasing survives settle()");

    // Advance 2000ms: width stays at 265 (canceled transition never resumes).
    step_frames(&mut runner, 120);
    assert!((runner.layout_width(fill_box_id) - 265.0).abs() < 0.5, "snapped 265 holds across 2000ms");

    // 4. Subsequent non-carry mutation (`shrink`: 265 -> 165) must restore
    //    `PropertyTransition` BEFORE `SetCreated` and ease smoothly over 2000ms!
    let shrink_obj = runner.names.object(prog_comp, "shrink").unwrap();
    let shrink_h = (0..runner.plan.tables().handlers.len())
        .find(|&i| runner.plan.tables().handlers[i].component == prog_comp && runner.plan.tables().handlers[i].object == shrink_obj)
        .map(|i| primer_plan::HandlerId(i as u32))
        .unwrap();
    now += 3_000;
    deliver_at(
        &mut runner,
        now,
        EventKind::Scene {
            instance: checkout_65,
            path: checkout_prog.clone(),
            heard: Heard::Handler(shrink_h),
            values: vec![],
        },
        0.0,
    );
    step_frames(&mut runner, 12); // ~200ms into 2000ms linear transition 265 -> 165
    let post_w = runner.layout_width(fill_box_id);
    assert!(
        post_w > 180.0 && post_w < 260.0,
        "restored PropertyTransition after 65th cap-snap must ease post-carry write (265 -> 165): got {post_w}"
    );
    step_frames(&mut runner, 120);
    assert!((runner.layout_width(fill_box_id) - 165.0).abs() < 0.5, "post-carry transition lands at 165");
}
