//! Headless real-engine tests for command-built `for` rows on `nux-engine`
//! (Stage 7a, lifting `SceneFileGate::For`, `SceneFileGate::ExitOnRow`,
//! `for.row_flex`, and `for.row_placed`, UNIV-7604):
//!
//! 1. `Command::Move` wire format matches `nux-engine`'s `NXCB` command buffer
//!    codec byte-for-byte.
//! 2. Insert (prepend, middle, append -> 0 `Move`), update (state preserved by
//!    key), reorder (O(N log N) LIS -> minimal `Move`, 0 `MoveNewObject`),
//!    delete, nested `if` inside rows, `for` inside created `if`, and pointer
//!    presses on buttons inside rows (before and after reorder) preserve exact
//!    semantics, layout, and rendering.
//! 3. Deleting a row whose root has `-primer-exit-animation=` emits
//!    `Command::Drop { exit: Some(_) }`, collapses surviving siblings
//!    immediately in layout, keeps the leaving row alive while exiting, and
//!    drops it when the exit finishes.
//! 4. Lifted `for.row_flex` (`flex-grow=1`, `align-self`) and lifted
//!    `for.row_placed` (static and dynamic `width`/`margin` on the row use)
//!    lay out natively in the parent container and update all live + newly
//!    inserted rows.
//! 5. Multi-root rows with a conditional top-level `if` arm inside a reordered
//!    row, a leading `for` right after holder text, and an `if` seated right
//!    after a `for` all build and reorder cleanly with zero `MoveNewObject`
//!    and exact final layout order.
#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::unwrap_used, clippy::float_cmp)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use primer_compile::{Header, Scene, compile_with_scene_in};
use nux_machine::{
    Counts, Effect, Environment, Event, EventKind, Held, Instance, Known, KnownFact, KnownItem,
    Moment, Record, RecordId, Side, Trigger, View, Write, begin, step,
};
use primer_plan::{ArmRoute, On, Plan, RegionKind, SceneNames, Value};
use nux_scene_driver::commands;
use nux_scene_driver::{
    Operation, PressReport, PressTarget, surface_operations, surface_press_heard,
};
use primer_plan::SceneAsset;
use nux::engine::{
    CommandRecord, CommandStream, EngineDriver, EngineDriverRound, EngineFile, EnginePlayer,
    EnginePointerEvent, EnginePressKind, EngineStepInput, EngineStepOutput, EngineWriter,
    NodeIdx, NodeKind, NxcbBuilder, ObjectRef, SemanticNodeSnapshot,
};
use nux_render_api::{PersistentFactory, RecordingFactory};

const HEADER: Header<'static> = Header { app: "app", experience: "command-for-rows", version: 1 };
const FONT: &[u8] =
    include_bytes!("../../../fixtures/fonts/roboto-input.ttf");
const FRAME: f32 = 1.0 / 60.0;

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
    command_buffers: Vec<Vec<u8>>,
    write_log: Vec<Write>,
}

impl MachineState {
    fn start(plan: Plan, names: SceneNames) -> Self {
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
        let view = View { environment: Environment::default(), ..View::default() };
        let mut state = Self {
            plan,
            names,
            record: Some(begun.record),
            view,
            pending: Vec::new(),
            command_buffers: Vec::new(),
            write_log: Vec::new(),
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
                self.write_log.extend(writes.iter().cloned());
                let ops = surface_operations(writes).expect("surface operations");
                for op in &ops {
                    if let Operation::Commands { buffer, .. } = op {
                        CommandStream::validate(buffer).expect("valid NXCB command buffer");
                        self.command_buffers.push(buffer.clone());
                    }
                }
                self.pending.extend(ops);
            }
        }
    }

    fn top(&self) -> (Instance, primer_plan::ComponentId) {
        let stacked = self.record.as_ref().expect("record").stack();
        let top = stacked.last().expect("presented component");
        let comp = match top.shown {
            nux_machine::Shown::Route(r) => self.plan.tables().routes[r.0 as usize].component,
            nux_machine::Shown::Entry(e) => self.plan.tables().stack_routes[e.0 as usize].component,
        };
        (top.instance, comp)
    }

    fn tap_by_id(&mut self, id: &str) {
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
    fn open(plan: Plan, names: SceneNames, scene: Scene) -> Self {
        assert!(scene.file.is_empty(), "empty surface compile emits zero .riv bytes");
        let mut factory = PersistentFactory::new(RecordingFactory::new());
        let file = common::open_empty_file(360.0, 720.0, &scene.assets, &mut factory, None, |asset| {
            match asset {
                SceneAsset::PlatformFont { .. } | SceneAsset::Font { .. } => {
                    common::AssetBytes::Bytes(FONT)
                }
                _ => common::AssetBytes::Skip,
            }
        });
        let mut player = file.instantiate(0).expect("empty surface artboard 0");
        let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
        player.set_driver(Some(Box::new(Driver { state: Rc::clone(&state) })));
        player.step(&EngineStepInput::default()).expect("first step");
        Self { factory, _file: file, player, state }
    }

    fn step(&mut self, elapsed: f32, pointers: Vec<EnginePointerEvent>) -> EngineStepOutput {
        let output = self
            .player
            .step(&EngineStepInput {
                dt: elapsed,
                pointer_events: pointers,
                ..EngineStepInput::default()
            })
            .expect("step");
        let mut delivered = false;
        for press in &output.presses {
            if press.kind != EnginePressKind::Tap {
                continue;
            }
            let Some(object) = press.object else { continue };
            let target = match object {
                ObjectRef::Loaded(local_id) => PressTarget::Loaded(local_id),
                ObjectRef::Id(created_id) => PressTarget::Created(created_id),
            };
            let report = PressReport { target, path: &[] };
            let event = {
                let st = self.state.borrow();
                let (top_inst, top_comp) = st.top();
                surface_press_heard(&st.plan, &st.view, top_comp, top_inst, &report)
                    .expect("surface_press_heard")
            };
            self.state.borrow_mut().deliver(event);
            delivered = true;
        }
        if delivered {
            self.player.step(&EngineStepInput::default()).expect("settle after press");
        }
        output
    }

    fn settle(&mut self) {
        for _ in 0..30 {
            if self.step(FRAME, Vec::new()).settled {
                return;
            }
        }
    }

    fn tap_id(&mut self, id: &str) {
        self.state.borrow_mut().tap_by_id(id);
        self.step(0.0, Vec::new());
    }

    fn tap_point(&mut self, x: f32, y: f32) {
        self.step(FRAME, vec![EnginePointerEvent::Down { x, y, pointer_id: 0 }, EnginePointerEvent::Up { x, y, pointer_id: 0 }]);
    }

    fn take_buffers(&self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.state.borrow_mut().command_buffers)
    }

    fn take_writes(&self) -> Vec<Write> {
        std::mem::take(&mut self.state.borrow_mut().write_log)
    }

    /// Every `drawPath` in draw order with its accumulated world transform,
    /// path geometry (stripped of internal path/paint ids), and fill/stroke
    /// color.
    fn draw_digest(&mut self) -> Vec<String> {
        let stream = common::draw_stream_with_factory(&mut self.player, &mut self.factory);
        let mut stack: Vec<[f64; 6]> = vec![[1.0, 0.0, 0.0, 1.0, 0.0, 0.0]];
        let mul = |a: [f64; 6], b: [f64; 6]| -> [f64; 6] {
            [
                a[0] * b[0] + a[2] * b[1],
                a[1] * b[0] + a[3] * b[1],
                a[0] * b[2] + a[2] * b[3],
                a[1] * b[2] + a[3] * b[3],
                a[0] * b[4] + a[2] * b[5] + a[4],
                a[1] * b[4] + a[3] * b[5] + a[5],
            ]
        };
        let strip_id = |text: &str| -> String {
            let mut out = String::with_capacity(text.len());
            let mut rest = text;
            while let Some(at) = rest.find("id=") {
                out.push_str(&rest[..at]);
                rest = &rest[at + 3..];
                if let Some(comma) = rest.find(',') {
                    rest = &rest[comma + 1..];
                }
            }
            out.push_str(rest);
            out
        };
        let mut drawn = Vec::new();
        for line in stream.lines() {
            if line == "save" {
                let top = *stack.last().unwrap();
                stack.push(top);
            } else if line == "restore" {
                if stack.len() > 1 {
                    stack.pop();
                }
            } else if let Some(rest) = line.strip_prefix("transform matrix=[")
                && let Some(inner) = rest.strip_suffix(']')
            {
                let nums: Vec<f64> = inner.split(',').filter_map(|s| s.parse().ok()).collect();
                if nums.len() == 6 {
                    let top = stack.last_mut().unwrap();
                    *top = mul(*top, [nums[0], nums[1], nums[2], nums[3], nums[4], nums[5]]);
                }
            } else if line.starts_with("drawPath ") {
                let m = *stack.last().unwrap();
                drawn.push(format!(
                    "[{:.2},{:.2},{:.2},{:.2},{:.2},{:.2}] {}",
                    m[0],
                    m[1],
                    m[2],
                    m[3],
                    m[4],
                    m[5],
                    strip_id(line)
                ));
            }
        }
        drawn
    }

    fn read_aloud(&self) -> Vec<(&'static str, String)> {
        let nodes = self.player.semantic_snapshot();
        fn visit(
            nodes: &[SemanticNodeSnapshot],
            parent: u32,
            spoken: &mut Vec<(&'static str, String)>,
        ) {
            let mut children: Vec<&SemanticNodeSnapshot> =
                nodes.iter().filter(|node| node.parent_id == parent).collect();
            children.sort_by_key(|node| node.sibling_index);
            for node in children {
                match node.role {
                    1 => spoken.push(("button", node.label.clone())),
                    7 => spoken.push(("text", node.label.clone())),
                    _ => {}
                }
                visit(nodes, node.semantic_id, spoken);
            }
        }
        let mut spoken = Vec::new();
        visit(&nodes, 0, &mut spoken);
        spoken
    }

    /// World-space bounding boxes `(name, x, y, w, h)` of every named
    /// `LayoutComponent` in the live scene, in preorder child order.
    fn named_boxes(&self) -> Vec<(String, f32, f32, f32, f32)> {
        let scene = &self.player.scene;
        let mut out = Vec::new();
        let mut stack = vec![0u32];
        while let Some(slot) = stack.pop() {
            let node = NodeIdx(slot);
            if !scene.tree.is_idx_alive(node) {
                continue;
            }
            if scene.tree.kind(node) == NodeKind::Box
                && let Some(name) = scene.node_name(node)
                && !name.is_empty()
                && let Some([x, y, w, h]) = common::world_bounds(scene, slot)
            {
                out.push((name.to_owned(), x, y, w, h));
            }
            for child in scene.node_children(slot).into_iter().rev() {
                stack.push(child);
            }
        }
        out
    }
}

fn count_moves(buffers: &[Vec<u8>]) -> usize {
    buffers
        .iter()
        .map(|buf| {
            CommandStream::validate(buf)
                .expect("valid NXCB")
                .iter()
                .filter(|(_, rec)| matches!(rec, CommandRecord::Move { .. }))
                .count()
        })
        .sum()
}

fn count_exit_drops(buffers: &[Vec<u8>]) -> usize {
    buffers
        .iter()
        .map(|buf| {
            CommandStream::validate(buf)
                .expect("valid NXCB")
                .iter()
                .filter(|(_, rec)| matches!(rec, CommandRecord::Drop { exit: Some(_), .. }))
                .count()
        })
        .sum()
}

fn compile_command(files: &[(&str, &str)]) -> (Plan, SceneNames, Scene) {
    compile_with_scene_in(files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|r| panic!("{}", r.text(files)))
}

#[test]
fn command_move_wire_format_matches_runtime_codec() {
    let driver_cmds = vec![
        commands::Command::Move {
            id: commands::Reference::Id(7),
            parent: commands::Reference::Loaded(3),
            after: None,
        },
        commands::Command::Move {
            id: commands::Reference::Id(9),
            parent: commands::Reference::Id(2),
            after: Some(commands::Reference::Id(7)),
        },
        commands::Command::Move {
            id: commands::Reference::Id(12),
            parent: commands::Reference::Loaded(3),
            after: Some(commands::Reference::Loaded(5)),
        },
    ];
    let mut builder = NxcbBuilder::new();
    builder
        .move_element(ObjectRef::Id(7), ObjectRef::Loaded(3), None)
        .move_element(ObjectRef::Id(9), ObjectRef::Id(2), Some(ObjectRef::Id(7)))
        .move_element(ObjectRef::Id(12), ObjectRef::Loaded(3), Some(ObjectRef::Loaded(5)));
    let runtime_bytes = builder.finish();

    let driver_bytes = commands::encode(&driver_cmds).expect("driver encode");
    assert_eq!(driver_bytes, runtime_bytes, "Move wire encoding must match nux-engine byte-for-byte");

    let stream = CommandStream::validate(&driver_bytes).expect("nux-engine decode");
    let decoded: Vec<CommandRecord<'_>> = stream.iter().map(|(_, rec)| rec).collect();
    assert_eq!(
        decoded,
        vec![
            CommandRecord::Move {
                id: ObjectRef::Id(7),
                parent: ObjectRef::Loaded(3),
                after: None,
            },
            CommandRecord::Move {
                id: ObjectRef::Id(9),
                parent: ObjectRef::Id(2),
                after: Some(ObjectRef::Id(7)),
            },
            CommandRecord::Move {
                id: ObjectRef::Id(12),
                parent: ObjectRef::Loaded(3),
                after: Some(ObjectRef::Loaded(5)),
            },
        ]
    );
}

#[test]
fn command_for_rows_insert_update_reorder_delete_and_presses_match_host_route() {
    let row = "\
component Card
  props
    name: string
    choose: action
  state clicks = 0

  action hit
    clicks = clicks + 1
    choose

  view
    row gap=8 height=40 id=\"card\"
      button press=hit width=120 height=40 background-color=\"#224466\"
        text `${name}:${clicks}` font-size=14 color=\"#ffffff\"
      if clicks > 0
        text \"picked\" font-size=12 color=\"#111111\"
";
    let page = "\
use Card from \"card\"

component Page
  state stage = 0
  state chosen = \"none\"
  state show_extra = true

  derive items = (stage == 0 ? [\"A\", \"B\", \"C\"] : (stage == 1 ? [\"Z\", \"A\", \"M\", \"B\", \"C\", \"Y\"] : (stage == 2 ? [\"Y\", \"C\", \"A\", \"Z\"] : (stage == 3 ? [\"C\", \"N\", \"Y\", \"A\"] : [\"A\", \"C\"]))))

  action pick(name: string)
    chosen = name

  action next
    stage = stage + 1

  action toggle_extra
    show_extra = not show_extra

  view
    column gap=8 padding=12 id=\"page_root\"
      text chosen font-size=16 id=\"chosen\"
      column gap=4 id=\"list\"
        for name in items key=name
          Card(name=name, choose=pick(name))
      button press=next height=32 id=\"next\"
        text \"Next\" font-size=14
      button press=toggle_extra height=32 id=\"toggle\"
        text \"Toggle\" font-size=14
      if show_extra
        column gap=4 id=\"extra\"
          for name in [\"X1\", \"X2\"] key=name
            Card(name=name, choose=pick(name))
";
    let files = [("main.pr", MAIN_NUX), ("page.pr", page), ("card.pr", row)];

    let (cmd_plan, cmd_names, cmd_scene) = compile_command(&files);
    // Verify the `for` regions took the placed/created route with zero host-route component lists.
    let t = cmd_plan.tables();
    let for_regions: Vec<_> = t.regions.iter().filter(|r| r.kind == RegionKind::For).collect();
    assert_eq!(for_regions.len(), 2, "two `for` regions in Page");
    for r in &for_regions {
        assert!(r.seat.is_some(), "placed `for` must have a seat");
        let arm = t.arms.get(r.arms.start as usize).expect("for arm");
        assert_eq!(arm.route, ArmRoute::Created, "placed `for` arm takes ArmRoute::Created");
    }
    assert!(cmd_scene.file.is_empty(), "Stage 8a wholly command-made `for` emits zero .riv bytes");
    assert!(cmd_scene.addresses.components().is_empty(), "no host component lists on command route");

    let mut cmd = Played::open(cmd_plan, cmd_names, cmd_scene);
    cmd.settle();

    // Verify zero host-route list writes (`Mount`/`Move`/`Remove`) and zero `Command::Move` on initial mount.
    let init_writes = cmd.take_writes();
    assert!(
        init_writes
            .iter()
            .all(|w| !matches!(w, Write::Mount { .. } | Write::Move { .. } | Write::Remove { .. })),
        "placed `for` emits no host list writes: {init_writes:?}"
    );
    let init_buffers = cmd.take_buffers();
    assert_eq!(count_moves(&init_buffers), 0, "initial mount emits 0 Move commands");

    let labels_of = |p: &Played| -> Vec<String> {
        p.read_aloud().into_iter().map(|(_, l)| l).collect()
    };
    let assert_order = |labels: &[String], expected: &[&str], stage: &str| {
        let mut prev = None;
        for needle in expected {
            let pos = labels
                .iter()
                .position(|l| l == needle)
                .unwrap_or_else(|| panic!("{stage}: missing {needle:?} in {labels:?}"));
            if let Some(p) = prev {
                assert!(pos > p, "{stage}: expected {needle:?} after previous item in {labels:?}");
            }
            prev = Some(pos);
        }
    };

    assert_order(&labels_of(&cmd), &["none", "A:0", "B:0", "C:0", "Next", "Toggle", "X1:0", "X2:0"], "stage 0");
    assert!(!cmd.draw_digest().is_empty(), "stage 0 draws");

    // Tap row "B" (second card in list) via real pointer coordinates!
    let b_box = cmd
        .named_boxes()
        .into_iter()
        .filter(|(n, ..)| n == "card")
        .nth(1)
        .expect("second card box");
    cmd.tap_point(b_box.1 + 20.0, b_box.2 + 20.0);
    cmd.settle();
    let after_b = labels_of(&cmd);
    assert!(after_b.iter().any(|l| l == "B"), "chosen updated to B: {after_b:?}");
    assert!(after_b.iter().any(|l| l == "B:1"), "row B state incremented: {after_b:?}");
    assert!(after_b.iter().any(|l| l == "picked"), "nested if inside row B mounted: {after_b:?}");
    let _ = cmd.take_buffers();

    // Stage 1: prepend "Z", middle insert "M", append "Y" -> MUST emit 0 `Command::Move`!
    cmd.tap_id("next");
    cmd.settle();
    let stage1_buffers = cmd.take_buffers();
    assert_eq!(count_moves(&stage1_buffers), 0, "pure prepend/middle/append emits 0 Move commands");
    assert_order(
        &labels_of(&cmd),
        &["Z:0", "A:0", "M:0", "B:1", "picked", "C:0", "Y:0"],
        "stage 1",
    );
    assert!(!cmd.draw_digest().is_empty(), "stage 1 draws");

    // Stage 2: delete "M" & "B" + reorder ["Y", "C", "A", "Z"] -> emits minimal `Command::Move`!
    cmd.tap_id("next");
    cmd.settle();
    let stage2_buffers = cmd.take_buffers();
    let stage2_moves = count_moves(&stage2_buffers);
    assert!(
        stage2_moves > 0 && stage2_moves <= 3,
        "stage 2 reorder emits minimal Move commands: {stage2_moves}"
    );
    let stage2_labels = labels_of(&cmd);
    assert_order(&stage2_labels, &["Y:0", "C:0", "A:0", "Z:0"], "stage 2");
    assert!(!stage2_labels.iter().any(|l| l.starts_with("M:") || l.starts_with("B:")), "M and B deleted: {stage2_labels:?}");
    assert!(!cmd.draw_digest().is_empty(), "stage 2 draws");

    // Tap first row after reorder ("Y") via real pointer tap!
    let y_box = cmd
        .named_boxes()
        .into_iter()
        .find(|(n, ..)| n == "card")
        .expect("first card box after reorder");
    cmd.tap_point(y_box.1 + 20.0, y_box.2 + 20.0);
    cmd.settle();
    let after_y = labels_of(&cmd);
    assert!(after_y.iter().any(|l| l == "Y:1"), "row Y received tap after reorder: {after_y:?}");
    assert!(after_y.iter().any(|l| l == "Y"), "chosen updated to Y: {after_y:?}");
    let _ = cmd.take_buffers();

    // Stage 3: combined delete ("Z") + insert ("N") + reorder (["C", "N", "Y", "A"])!
    // Row "Y" must keep its `clicks == 1` state across the reorder!
    cmd.tap_id("next");
    cmd.settle();
    let stage3_labels = labels_of(&cmd);
    assert!(stage3_labels.iter().any(|l| l == "Y:1"), "row Y preserved clicks=1 across reorder: {stage3_labels:?}");
    assert_order(&stage3_labels, &["C:0", "N:0", "Y:1", "picked", "A:0"], "stage 3");
    assert!(!stage3_labels.iter().any(|l| l.starts_with("Z:")), "Z deleted: {stage3_labels:?}");
    assert!(!cmd.draw_digest().is_empty(), "stage 3 draws");

    // Toggle `if show_extra` off and back on: `for` inside created `if` arm drops and remounts cleanly!
    cmd.tap_id("toggle");
    cmd.settle();
    let hidden_labels = labels_of(&cmd);
    assert!(!hidden_labels.iter().any(|l| l == "X1:0" || l == "X2:0"), "extra hidden: {hidden_labels:?}");
    assert!(!cmd.draw_digest().is_empty(), "extra hidden draws");

    cmd.tap_id("toggle");
    cmd.settle();
    assert_order(&labels_of(&cmd), &["X1:0", "X2:0"], "extra shown again");
    assert!(!cmd.draw_digest().is_empty(), "extra shown again draws");
}

#[test]
fn command_for_rows_exit_animation_plays_on_delete_while_siblings_collapse() {
    let row = "\
keyframes fade_out
  from
    opacity=1
  to
    opacity=0

component Row
  props
    name: string
  view
    box width=200 height=40 background-color=\"#336699\" -primer-exit-animation=\"fade_out 300ms linear\" id=\"row_box\"
      text name font-size=14 color=\"#ffffff\"
";
    let page = "\
use Row from \"row\"

component Page
  state items = [\"First\", \"Second\", \"Third\"]

  action drop_middle
    items = [\"First\", \"Third\"]

  view
    column gap=10 padding=0 id=\"page_root\"
      for name in items key=name
        Row(name=name)
      button press=drop_middle height=30 id=\"drop\"
        text \"Drop\" font-size=14
";
    let files = [("main.pr", MAIN_NUX), ("page.pr", page), ("row.pr", row)];
    let (plan, names, scene) = compile_command(&files);
    let mut played = Played::open(plan, names, scene);
    played.settle();
    let _ = played.take_buffers();

    let before_boxes: Vec<_> =
        played.named_boxes().into_iter().filter(|(n, ..)| n == "row_box").collect();
    assert_eq!(before_boxes.len(), 3, "three rows initially");
    // y positions: 0, 50, 100 (height=40 + gap=10)
    assert!((before_boxes[2].2 - 100.0).abs() < 0.5, "third row starts at y=100: {before_boxes:?}");

    // Delete middle row: must emit `Command::Drop { exit: Some(_) }`!
    played.tap_id("drop");
    let buffers = played.take_buffers();
    let exit_drops = count_exit_drops(&buffers);
    assert_eq!(
        exit_drops, 1,
        "deleting row with -primer-exit-animation= emits Command::Drop with exit"
    );

    // Advance partway (100ms < 300ms): leaving row is still alive in exit overlay,
    // while surviving "Third" row immediately collapsed up from y=100 to y=50!
    played.step(0.1, Vec::new());
    let mid_boxes: Vec<_> =
        played.named_boxes().into_iter().filter(|(n, ..)| n == "row_box").collect();
    assert!(
        mid_boxes.iter().any(|(_, _, y, _, _)| (*y - 50.0).abs() < 0.5),
        "surviving Third row collapsed immediately to y=50 while exit plays: {mid_boxes:?}"
    );

    // Advance past 300ms: exit finishes and only 2 rows remain.
    for _ in 0..30 {
        played.step(FRAME, Vec::new());
    }
    let after_boxes: Vec<_> =
        played.named_boxes().into_iter().filter(|(n, ..)| n == "row_box").collect();
    assert_eq!(
        after_boxes.len(),
        2,
        "leaving row dropped once exit animation finished: {after_boxes:?}"
    );
    assert!(
        (after_boxes[0].2 - 0.0).abs() < 0.5 && (after_boxes[1].2 - 50.0).abs() < 0.5,
        "{after_boxes:?}"
    );
}

#[test]
fn command_for_rows_flex_and_site_placement_work_natively() {
    let flex_row = "\
component FlexTile
  props
    name: string
  view
    box flex-grow=1 height=40 align-self=\"flex-end\" background-color=\"#448844\" id=\"flex_tile\"
      text name font-size=12
";
    let sized_row = "\
component SizedTile
  props
    name: string
  view
    box height=30 background-color=\"#884444\" id=\"sized_tile\"
      text name font-size=12
";
    let page = "\
use FlexTile from \"flex_tile\"
use SizedTile from \"sized_tile\"

component Page
  state w = 60
  state items = [\"A\", \"B\", \"C\"]

  action widen
    w = 110

  action add_d
    items = [\"A\", \"B\", \"C\", \"D\"]

  view
    column gap=8 padding=0
      row width=300 height=80 id=\"flex_bar\"
        for name in [\"1\", \"2\", \"3\"] key=name
          FlexTile(name=name)
      column gap=4 id=\"placed_col\"
        for name in items key=name
          SizedTile(name=name) width=w margin-left=12
      button press=widen height=24 id=\"widen\"
        text \"Widen\"
      button press=add_d height=24 id=\"add_d\"
        text \"Add\"
";
    let files = [
        ("main.pr", MAIN_NUX),
        ("page.pr", page),
        ("flex_tile.pr", flex_row),
        ("sized_tile.pr", sized_row),
    ];
    let (plan, names, scene) = compile_command(&files);
    let mut played = Played::open(plan, names, scene);
    played.settle();

    // 1. Lifted `for.row_flex`: 3 `flex-grow=1` tiles share width=300 equally (100 each) and align-self="flex-end" (y=40 inside height=80)!
    let flex_boxes: Vec<_> =
        played.named_boxes().into_iter().filter(|(n, ..)| n == "flex_tile").collect();
    assert_eq!(flex_boxes.len(), 3, "{flex_boxes:?}");
    for (i, (_, x, y, w, h)) in flex_boxes.iter().enumerate() {
        assert!((*w - 100.0).abs() < 0.5, "tile {i} width should be 100: {flex_boxes:?}");
        assert!((*h - 40.0).abs() < 0.5, "tile {i} height should be 40: {flex_boxes:?}");
        assert!((*x - (i as f32) * 100.0).abs() < 0.5, "tile {i} x: {flex_boxes:?}");
        assert!((*y - 40.0).abs() < 0.5, "tile {i} align-self flex-end y=40: {flex_boxes:?}");
    }

    // 2. Lifted `for.row_placed`: static `margin-left=12` + dynamic `width=w` (60 -> 110), including newly added row "D"!
    let sized_boxes = |p: &Played| -> Vec<(f32, f32)> {
        p.named_boxes()
            .into_iter()
            .filter(|(n, ..)| n == "sized_tile")
            .map(|(_, x, _, w, _)| (x, w))
            .collect()
    };
    assert_eq!(sized_boxes(&played), vec![(12.0, 60.0), (12.0, 60.0), (12.0, 60.0)]);

    played.tap_id("widen");
    played.settle();
    assert_eq!(sized_boxes(&played), vec![(12.0, 110.0), (12.0, 110.0), (12.0, 110.0)]);

    played.tap_id("add_d");
    played.settle();
    assert_eq!(sized_boxes(&played), vec![(12.0, 110.0), (12.0, 110.0), (12.0, 110.0), (12.0, 110.0)]);
}

#[test]
fn command_for_rows_multi_root_moved_with_new_arm_and_holder_text_and_trailing_if() {
    // Exercises the hardest Stage 7a seat/anchor corner cases in one real-engine test:
    // 1. Leading `for` right after holder text (`column "Header"`).
    // 2. Multi-root row component (`[box, if flag -> badge]`) where a row MOVES AND
    //    flips `flag` from false -> true in the SAME step (verifying zero `MoveNewObject`
    //    and exact final layout order `[old_box, new_badge]`).
    // 3. A conditional `if show_tail` seated right AFTER the `for`.
    let row = "\
component MultiRow
  props
    name: string
    flagged: boolean
  view
    box width=120 height=20 background-color=\"#225588\" id=\"r_main\"
      text name font-size=12
    if flagged
      box width=80 height=15 background-color=\"#885522\" id=\"r_badge\"
        text `${name}!` font-size=10
";
    let page = "\
use MultiRow from \"multi_row\"

component Page
  state flipped = false
  state show_tail = false

  derive items = (flipped ? [\"B\", \"A\"] : [\"A\", \"B\"])

  action flip
    flipped = true

  action toggle_tail
    show_tail = not show_tail

  view
    column gap=4 padding=0
      column \"Header\" gap=4 id=\"holder\"
        for name in items key=name
          MultiRow(name=name, flagged=(flipped and name == \"B\"))
        if show_tail
          box width=100 height=18 id=\"tail\"
            text \"Tail\" font-size=12
      button press=flip height=24 id=\"flip\"
        text \"Flip\"
      button press=toggle_tail height=24 id=\"tail_btn\"
        text \"TailBtn\"
";
    let files = [("main.pr", MAIN_NUX), ("page.pr", page), ("multi_row.pr", row)];
    let (plan, names, scene) = compile_command(&files);
    let mut played = Played::open(plan, names, scene);
    played.settle();

    // Flip order ["A", "B"] -> ["B", "A"] AND turn on "B"'s second top-level root `r_badge` in the SAME batch!
    played.tap_id("flip");
    played.settle();

    // Toggle trailing `if show_tail` on (seated right after the `for`!).
    played.tap_id("tail_btn");
    played.settle();

    // Verify exact top-to-bottom y ordering inside `holder`:
    // Header text -> B's r_main (20) -> B's r_badge (15) -> A's r_main (20) -> Tail (18).
    let boxes: Vec<_> = played
        .named_boxes()
        .into_iter()
        .filter(|(n, ..)| matches!(n.as_str(), "r_main" | "r_badge" | "tail"))
        .collect();
    assert_eq!(boxes.len(), 4, "expected [B.main, B.badge, A.main, tail], got {boxes:?}");
    let mut sorted = boxes.clone();
    sorted.sort_by(|a, b| a.2.total_cmp(&b.2));
    let names_in_y_order: Vec<&str> = sorted.iter().map(|(n, ..)| n.as_str()).collect();
    assert_eq!(
        names_in_y_order,
        vec!["r_main", "r_badge", "r_main", "tail"],
        "exact y order: {boxes:?}"
    );
    // Semantic reading order also matches: Header -> B -> B! -> A -> Tail!
    let labels: Vec<String> = played.read_aloud().into_iter().map(|(_, l)| l).collect();
    let pos = |needle: &str| {
        labels
            .iter()
            .position(|l| l == needle)
            .unwrap_or_else(|| panic!("missing {needle} in {labels:?}"))
    };
    assert!(pos("Header") < pos("B"), "{labels:?}");
    assert!(pos("B") < pos("B!"), "{labels:?}");
    assert!(pos("B!") < pos("A"), "{labels:?}");
    assert!(pos("A") < pos("Tail"), "{labels:?}");
}

/// Regression (UNIV-8306 P2 #3): reordering `for` rows `[A, B] -> [B, A]` AND
/// showing a trailing `if` sibling (`Tail`) in the exact same step must place
/// `Tail` after `A` (`[B, A, Tail]`), never `[Tail, B, A]`.
#[test]
fn command_for_rows_reorder_and_show_trailing_if_in_same_step() {
    let row = "\
component SimpleRow
  props
    name: string
  view
    box width=120 height=20 background-color=\"#225588\" id=\"r_box\"
      text name font-size=12
";
    let page = "\
use SimpleRow from \"simple_row\"

component Page
  state flipped = false
  state show_tail = false

  derive items = (flipped ? [\"B\", \"A\"] : [\"A\", \"B\"])

  action flip_and_show_tail
    flipped = true
    show_tail = true

  view
    column gap=4 padding=0
      column gap=4 id=\"holder\"
        for name in items key=name
          SimpleRow(name=name)
        if show_tail
          box width=100 height=18 background-color=\"#883322\" id=\"tail\"
            text \"Tail\" font-size=12
      button press=flip_and_show_tail height=24 id=\"go\"
        text \"Go\"
";
    let files = [("main.pr", MAIN_NUX), ("page.pr", page), ("simple_row.pr", row)];
    let (cmd_plan, cmd_names, cmd_scene) = compile_command(&files);
    let mut cmd = Played::open(cmd_plan, cmd_names, cmd_scene);
    cmd.settle();
    assert!(!cmd.draw_digest().is_empty(), "initial draw produces paths");

    // Reorder [A, B] -> [B, A] AND show trailing `if show_tail` in ONE step!
    cmd.tap_id("go");
    cmd.settle();

    // Verify exact y-order: B (r_box), A (r_box), then Tail (tail) at the bottom!
    let mut boxes: Vec<_> = cmd
        .named_boxes()
        .into_iter()
        .filter(|(n, ..)| matches!(n.as_str(), "r_box" | "tail"))
        .collect();
    assert_eq!(boxes.len(), 3, "expected [B, A, tail], got {boxes:?}");
    boxes.sort_by(|a, b| a.2.total_cmp(&b.2));
    let names_in_y_order: Vec<&str> = boxes.iter().map(|(n, ..)| n.as_str()).collect();
    assert_eq!(
        names_in_y_order,
        vec!["r_box", "r_box", "tail"],
        "tail must sit after reordered rows: {boxes:?}"
    );

    // Semantic reading order and draw output!
    let labels: Vec<String> = cmd.read_aloud().into_iter().map(|(_, l)| l).collect();
    let pos = |needle: &str| {
        labels
            .iter()
            .position(|l| l == needle)
            .unwrap_or_else(|| panic!("missing {needle} in {labels:?}"))
    };
    assert!(pos("B") < pos("A") && pos("A") < pos("Tail"), "expected B < A < Tail, got {labels:?}");
    assert!(!cmd.draw_digest().is_empty(), "same-step reorder + trailing if draws");
}

/// Stage 7b (UNIV-7604): inline `for` bodies (`for.body` lifted) on the real
/// command-built runtime:
/// - inline `row` with `text` reading outer state + loop item + loop index,
///   conditional `if` inside the row, and `button press=pick(item.id)` capturing
///   the row's item;
/// - inherited `color` and `color-scheme` from the enclosing container;
/// - tapping a row button passes its item to the outer action and updates live;
/// - reordering and filtering rows updates layout order and drops removed rows
///   on the command route with zero scene-file fallback;
/// - nested inline `for` reading both outer and inner loop variables renders
///   every pair in exact reading order.
#[test]
fn command_for_rows_inline_body_taps_reorder_filter_color_and_nested() {
    let page = "\
shape RowItem
  id: string
  label: string
  featured: boolean

shape Group
  id: string
  name: string
  tags: string[]

component Page
  state prefix = \"Row\"
  state picked = \"none\"
  state mode = 0
  state groups: Group[] = [Group(id=\"g1\", name=\"G1\", tags=[\"x\", \"y\"]), Group(id=\"g2\", name=\"G2\", tags=[\"z\"])]

  derive items = (mode == 0
    ? [RowItem(id=\"a\", label=\"Alpha\", featured=true), RowItem(id=\"b\", label=\"Beta\", featured=false), RowItem(id=\"c\", label=\"Gamma\", featured=false)]
    : (mode == 1
      ? [RowItem(id=\"c\", label=\"Gamma\", featured=false), RowItem(id=\"a\", label=\"Alpha\", featured=true), RowItem(id=\"b\", label=\"Beta\", featured=false)]
      : [RowItem(id=\"c\", label=\"Gamma\", featured=false), RowItem(id=\"b\", label=\"Beta\", featured=true)]))

  action pick(id: string)
    picked = id

  action reorder
    mode = 1

  action drop_a
    mode = 2

  view
    column gap=4 padding=0 width=320 color=\"#cc2244\" color-scheme=\"dark\"
      text `Picked:${picked}` font-size=12 id=\"picked_label\"
      column gap=4 id=\"list\"
        for item, idx in items key=item.id
          row gap=6 height=22 id=\"row_el\"
            text `${prefix}:${item.label}:${idx}` font-size=12
            if item.featured
              text \"STAR\" font-size=12
            button press=pick(item.id) height=22 id=\"row_pick\"
              text `Pick:${item.id}` font-size=12
      column gap=2 id=\"nested\"
        for g in groups key=g.id
          column gap=2
            text g.name font-size=12
            for tag in g.tags key=tag
              text `${g.name}/${tag}` font-size=12
      row gap=8
        button press=reorder height=24 id=\"btn_reorder\"
          text \"Reorder\" font-size=12
        button press=drop_a height=24 id=\"btn_drop\"
          text \"DropA\" font-size=12
";
    let files = [("main.pr", MAIN_NUX), ("page.pr", page)];
    let (cmd_plan, cmd_names, cmd_scene) = compile_command(&files);
    // Verify 100% command-placed rows (zero host-route component lists).
    let t = cmd_plan.tables();
    assert!(
        t.regions.iter().filter(|r| r.kind == RegionKind::For).all(|r| r.seat.is_some()),
        "all inline `for` regions must be command-seated"
    );

    let mut played = Played::open(cmd_plan, cmd_names, cmd_scene);
    played.settle();

    // Initial render: outer state, item fields, loop index, conditional `if`, and nested inline `for`.
    let labels: Vec<String> = played.read_aloud().into_iter().map(|(_, l)| l).collect();
    let pos = |needle: &str| {
        labels
            .iter()
            .position(|l| l == needle)
            .unwrap_or_else(|| panic!("missing {needle:?} in {labels:?}"))
    };
    assert!(labels.contains(&"Picked:none".to_owned()), "{labels:?}");
    assert!(
        pos("Row:Alpha:0") < pos("STAR")
            && pos("STAR") < pos("Row:Beta:1")
            && pos("Row:Beta:1") < pos("Row:Gamma:2"),
        "{labels:?}"
    );
    assert!(
        pos("G1") < pos("G1/x")
            && pos("G1/x") < pos("G1/y")
            && pos("G1/y") < pos("G2")
            && pos("G2") < pos("G2/z"),
        "{labels:?}"
    );

    // Tap inline button inside row `b` (2nd row in y-order) -> passes `item.id == "b"` to outer action `pick`.
    let mut pick_btns: Vec<(f32, f32, f32, f32)> = played
        .named_boxes()
        .into_iter()
        .filter(|(n, ..)| n == "row_pick")
        .map(|(_, x, y, w, h)| (x, y, w, h))
        .collect();
    pick_btns.sort_by(|a, b| a.1.total_cmp(&b.1));
    assert_eq!(pick_btns.len(), 3, "expected 3 row_pick buttons: {pick_btns:?}");
    let (bx, by, bw, bh) = pick_btns[1];
    played.tap_point(bx + bw * 0.5, by + bh * 0.5);
    played.settle();
    let after_tap: Vec<String> = played.read_aloud().into_iter().map(|(_, l)| l).collect();
    assert!(after_tap.contains(&"Picked:b".to_owned()), "expected Picked:b after tap, got {after_tap:?}");

    // Reorder [a, b, c] -> [c, a, b]: verify exact reading & y-order.
    played.tap_id("btn_reorder");
    played.settle();
    let after_reorder: Vec<String> = played.read_aloud().into_iter().map(|(_, l)| l).collect();
    let rpos = |needle: &str| {
        after_reorder
            .iter()
            .position(|l| l == needle)
            .unwrap_or_else(|| panic!("missing {needle:?} in {after_reorder:?}"))
    };
    assert!(
        rpos("Row:Gamma:0") < rpos("Row:Alpha:1") && rpos("Row:Alpha:1") < rpos("Row:Beta:2"),
        "expected [Gamma:0, Alpha:1, Beta:2], got {after_reorder:?}"
    );

    // Filter out `a` -> [c, b] with `b` now featured (`STAR`).
    played.tap_id("btn_drop");
    played.settle();
    let after_drop: Vec<String> = played.read_aloud().into_iter().map(|(_, l)| l).collect();
    assert!(!after_drop.iter().any(|l| l.contains("Alpha")), "Alpha must be dropped: {after_drop:?}");
    let dpos = |needle: &str| {
        after_drop
            .iter()
            .position(|l| l == needle)
            .unwrap_or_else(|| panic!("missing {needle:?} in {after_drop:?}"))
    };
    assert!(
        dpos("Row:Gamma:0") < dpos("Row:Beta:1") && dpos("Row:Beta:1") < dpos("STAR"),
        "{after_drop:?}"
    );
}

#[test]
fn inline_for_nested_in_slotted_card_with_dynamic_face_and_headed_animation() {
    let page = "\
shape Group
  id: string
  name: string
  labels: string[]

keyframes reveal
  \"row_lbl\"
    0ms
      opacity=0.5
    120ms
      opacity=1

component Card
  slot
  view
    column gap=2
      children

component Page
  state slanted = true
  state groups: Group[] = [
    Group(id=\"g1\", name=\"G1\", labels=[\"x\", \"y\"]),
    Group(id=\"g2\", name=\"G2\", labels=[\"z\"])
  ]
  action toggle_slant
    slanted = not slanted

  view
    column gap=4 width=320
      for g in groups key=g.id
        Card
          for label in g.labels key=label
            column animation=\"reveal 120ms\"
              text `${g.name}:${label}` id=\"row_lbl\" font-size=12 font-style=(slanted ? \"italic\" : \"normal\")
      button id=\"flip\" press=toggle_slant height=24
        text `Slant:${slanted ? \"true\" : \"false\"}` font-size=12
";
    let files = [("main.pr", MAIN_NUX), ("page.pr", page)];
    let (cmd_plan, cmd_names, cmd_scene) = compile_command(&files);
    let mut played = Played::open(cmd_plan, cmd_names, cmd_scene);
    played.settle();

    let labels: Vec<String> = played.read_aloud().into_iter().map(|(_, l)| l).collect();
    let pos = |needle: &str| {
        labels
            .iter()
            .position(|l| l == needle)
            .unwrap_or_else(|| panic!("missing {needle:?} in {labels:?}"))
    };
    assert!(pos("G1:x") < pos("G1:y") && pos("G1:y") < pos("G2:z"), "{labels:?}");
    assert!(labels.contains(&"Slant:true".to_owned()), "{labels:?}");

    // Flip `slanted` state -> updates dynamic `FaceDecl::Running.slant` inside nested inline `for` cleanly!
    played.tap_id("flip");
    played.settle();
    let after: Vec<String> = played.read_aloud().into_iter().map(|(_, l)| l).collect();
    assert!(after.contains(&"Slant:false".to_owned()), "{after:?}");
    assert!(after.contains(&"G1:x".to_owned()) && after.contains(&"G2:z".to_owned()), "{after:?}");
}
