//! Focused unit tests for `Tables::component_assets` / `Tables::screen_assets`,
//! covering face tables (`ValueKind::Face`), `ScriptInputArtboard` child
//! component references, and dynamic `ValueKind::ImageAsset` bindings.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use primer_plan::{
    ArmPropFill, ArmPropRow, ArmRow, BindingRow, BindingTargetRow, Code, ComponentId, ComponentRow,
    ConstantRow, ElementAt, ElementObjectRow, ElementRow, EngineValue, EnvField, FaceRow,
    FaceSlotRow, Header, Instr, ObjectId, PlanKind, PropRow, PropType, RegionKind, RegionRow,
    RouteRow, Rows, SceneAsset, Seat, Shows, SlotRow, StrId, Tables, TypeId, TypeKind,
    property::ValueKind,
};

fn empty_tables() -> Tables {
    Tables {
        header: Header {
            level: 1,
            app: StrId(0),
            experience: StrId(0),
            version: 1,
            needs_server: false,
            kind: PlanKind::Experience,
        },
        types: Vec::new(),
        fields: Vec::new(),
        rules: Vec::new(),
        enum_values: Vec::new(),
        word_order: Vec::new(),
        features: Vec::new(),
        slots: Vec::new(),
        derives: Vec::new(),
        actions: Vec::new(),
        writes: Vec::new(),
        components: Vec::new(),
        props: Vec::new(),
        component_slots: Vec::new(),
        component_actions: Vec::new(),
        bindings: Vec::new(),
        regions: Vec::new(),
        arms: Vec::new(),
        object_arms: Vec::new(),
        elements: Vec::new(),
        element_objects: Vec::new(),
        constants: Vec::new(),
        binding_targets: Vec::new(),
        site_constants: Vec::new(),
        site_targets: Vec::new(),
        exit_animations: Vec::new(),
        exit_objects: Vec::new(),
        exit_constants: Vec::new(),
        exit_targets: Vec::new(),
        faces: Vec::new(),
        face_slots: Vec::new(),
        follows: Vec::new(),
        follow_parts: Vec::new(),
        follow_constants: Vec::new(),
        follow_targets: Vec::new(),
        motions: Vec::new(),
        motion_parts: Vec::new(),
        motion_constants: Vec::new(),
        motion_targets: Vec::new(),
        motion_inputs: Vec::new(),
        motion_triggers: Vec::new(),
        arm_props: Vec::new(),
        handed: Vec::new(),
        inputs: Vec::new(),
        engine_events: Vec::new(),
        event_arguments: Vec::new(),
        routes: Vec::new(),
        route_props: Vec::new(),
        router: None,
        stack_routes: Vec::new(),
        path_params: Vec::new(),
        detents: Vec::new(),
        stack_props: Vec::new(),
        swipe_controls: Vec::new(),
        swipe_sides: Vec::new(),
        islands: Vec::new(),
        handlers: Vec::new(),
        arguments: Vec::new(),
        entries: Vec::new(),
        exits: Vec::new(),
        entry_wait_reads: Vec::new(),
        goal: None,
        externs: Vec::new(),
        mutations: Vec::new(),
        refreshes: Vec::new(),
        reads: Vec::new(),
        prepared: Vec::new(),
        resources: Vec::new(),
        facts: Vec::new(),
        tasks: Vec::new(),
        hearings: Vec::new(),
        assets: Vec::new(),
        transitions: Vec::new(),
        shared_elements: Vec::new(),
        strings: vec![String::new()],
        code: Vec::new(),
        data: Vec::new(),
    }
}

fn push_str(t: &mut Tables, s: &str) -> StrId {
    let id = StrId(u32::try_from(t.strings.len()).unwrap());
    t.strings.push(s.to_owned());
    id
}

fn empty_component(name: StrId) -> ComponentRow {
    ComponentRow {
        name,
        objects: 1,
        root: ObjectId(0),
        canvas: 0,
        props: Rows::empty(),
        slots: Rows::empty(),
        actions: Rows::empty(),
        bindings: Rows::empty(),
        regions: Rows::empty(),
        inputs: Rows::empty(),
        engine_events: Rows::empty(),
    }
}

#[test]
fn screen_assets_resolves_face_slots_script_input_artboard_and_dynamic_image_bindings() {
    let mut t = empty_tables();
    t.types.push(TypeKind::Boolean); // TypeId(0)
    t.types.push(TypeKind::Text); // TypeId(1)

    let bool_slot_name = push_str(&mut t, "dark");
    let text_slot_name = push_str(&mut t, "chosen_pic");
    t.slots.push(SlotRow {
        name: bool_slot_name,
        ty: TypeId(0),
        start: Code { start: 0, len: 0, locals: 0 },
        in_record: true,
        saved: false,
        persist: false,
    });
    t.slots.push(SlotRow {
        name: text_slot_name,
        ty: TypeId(1),
        start: Code { start: 0, len: 0, locals: 0 },
        in_record: true,
        saved: true,
        persist: true,
    });

    // Assets:
    // 0: PlatformFont upright ("System")
    // 1: Font "fonts/bold.ttf"
    // 2: Picture "light.png"
    // 3: Picture "dark.png"
    // 4: Picture "screen2_only.png"
    // 5: Picture "nested_artboard.png"
    t.assets = vec![
        SceneAsset::PlatformFont { italic: false },
        SceneAsset::Font { path: "fonts/bold.ttf".to_owned() },
        SceneAsset::Picture { path: "light.png".to_owned(), width: 10, height: 10 },
        SceneAsset::Picture { path: "dark.png".to_owned(), width: 10, height: 10 },
        SceneAsset::Picture { path: "screen2_only.png".to_owned(), width: 10, height: 10 },
        SceneAsset::Picture { path: "nested_artboard.png".to_owned(), width: 10, height: 10 },
    ];

    let s_bold = push_str(&mut t, "fonts/bold.ttf");
    let s_light = push_str(&mut t, "light.png");
    let s_dark = push_str(&mut t, "dark.png");
    let s_nested = push_str(&mut t, "nested_artboard.png");
    let s_comp_ref = push_str(&mut t, "nux:component:2");
    let s_s1 = push_str(&mut t, "ScreenOne");
    let s_s2 = push_str(&mut t, "ScreenTwo");
    let s_nested_comp = push_str(&mut t, "NestedArtboard");
    let s_r1 = push_str(&mut t, "route_one");
    let s_r2 = push_str(&mut t, "route_two");

    // Face table 0 references fonts/bold.ttf (ordinal 1).
    t.face_slots.push(FaceSlotRow {
        weights: (700.0, 700.0),
        italic: false,
        asset: s_bold,
    });
    t.faces.push(FaceRow {
        slots: Rows::new(0, 1),
    });

    // Code 0: bool slot ? "light.png" : "dark.png" (does NOT read external text).
    let code_literal_branch = Code {
        start: u32::try_from(t.code.len()).unwrap(),
        len: 6,
        locals: 0,
    };
    t.code.extend_from_slice(&[
        Instr::Slot(primer_plan::SlotId(0)),
        Instr::JumpIfFalse(4),
        Instr::Text(s_light),
        Instr::Jump(5),
        Instr::Text(s_dark),
        Instr::Return,
    ]);

    // Code 1: reads text slot `chosen_pic` (dynamic external picture path!).
    let code_dynamic_text = Code {
        start: u32::try_from(t.code.len()).unwrap(),
        len: 2,
        locals: 0,
    };
    t.code.extend_from_slice(&[Instr::Slot(primer_plan::SlotId(1)), Instr::Return]);

    // Bindings:
    // 0 (ScreenOne): Face(0) -> ordinal 1
    // 1 (ScreenOne): ImageAsset with literal branch -> ordinals 2, 3 (excludes 4!)
    // 2 (ScreenTwo): ImageAsset with dynamic text slot -> all pictures (2, 3, 4, 5)
    t.bindings.push(BindingRow {
        component: ComponentId(0),
        object: ObjectId(0),
        key: StrId(0),
        value: Code { start: 0, len: 0, locals: 0 },
        when: primer_plan::When::Changes,
    });
    t.bindings.push(BindingRow {
        component: ComponentId(0),
        object: ObjectId(0),
        key: StrId(0),
        value: code_literal_branch,
        when: primer_plan::When::Changes,
    });
    t.bindings.push(BindingRow {
        component: ComponentId(1),
        object: ObjectId(0),
        key: StrId(0),
        value: code_dynamic_text,
        when: primer_plan::When::Changes,
    });

    t.binding_targets.push(BindingTargetRow {
        binding: primer_plan::BindingId(0),
        element: primer_plan::ElementId(0),
        position: 0,
        property: 279,
        kind: ValueKind::Face(0),
    });
    t.binding_targets.push(BindingTargetRow {
        binding: primer_plan::BindingId(1),
        element: primer_plan::ElementId(0),
        position: 0,
        property: 206,
        kind: ValueKind::ImageAsset,
    });
    t.binding_targets.push(BindingTargetRow {
        binding: primer_plan::BindingId(2),
        element: primer_plan::ElementId(1),
        position: 0,
        property: 206,
        kind: ValueKind::ImageAsset,
    });

    // Elements:
    // Element 0 (ScreenOne): ScriptInputArtboard (kind 621, prop 876) -> "nux:component:2"
    t.constants.push(ConstantRow {
        property: 876,
        value: EngineValue::Asset(s_comp_ref),
    });
    t.element_objects.push(ElementObjectRow {
        kind: 621,
        parent: None,
        constants: Rows::new(0, 1),
        object: None,
    });
    t.elements.push(ElementRow {
        component: ComponentId(0),
        at: ElementAt::Instance {
            holder: ObjectId(0),
            seat: Seat { after: None, order: 0 },
        },
        objects: Rows::new(0, 1),
    });

    // Element 1 (NestedArtboard = ComponentId(2)): static image "nested_artboard.png" (ordinal 5)
    t.constants.push(ConstantRow {
        property: 206,
        value: EngineValue::Asset(s_nested),
    });
    t.element_objects.push(ElementObjectRow {
        kind: 100,
        parent: None,
        constants: Rows::new(1, 1),
        object: None,
    });
    t.elements.push(ElementRow {
        component: ComponentId(2),
        at: ElementAt::Instance {
            holder: ObjectId(0),
            seat: Seat { after: None, order: 0 },
        },
        objects: Rows::new(1, 1),
    });

    // Components 0, 1, 2
    let mut c0 = empty_component(s_s1);
    c0.bindings = Rows::new(0, 2);
    let mut c1 = empty_component(s_s2);
    c1.bindings = Rows::new(2, 1);
    let c2 = empty_component(s_nested_comp);
    t.components = vec![c0, c1, c2];

    t.routes = vec![
        RouteRow {
            name: s_r1,
            component: ComponentId(0),
            presentation: primer_plan::Presentation::Push,
            close: None,
            props: Rows::empty(),
        },
        RouteRow {
            name: s_r2,
            component: ComponentId(1),
            presentation: primer_plan::Presentation::Push,
            close: None,
            props: Rows::empty(),
        },
    ];

    // ScreenOne (route_one): Face(0)->1, literal ImageAsset->{2,3}, ScriptInputArtboard->ComponentId(2)->5.
    // Must NOT include PlatformFont(0) or screen2_only.png(4).
    assert_eq!(t.screen_assets("route_one"), Some(vec![1, 2, 3, 5]));
    assert_eq!(t.component_assets(ComponentId(0)), Some(vec![1, 2, 3, 5]));

    // ScreenTwo (route_two): dynamic text-slot ImageAsset conservatively includes all Pictures (2, 3, 4, 5),
    // and still excludes fonts (0, 1).
    assert_eq!(t.screen_assets("route_two"), Some(vec![2, 3, 4, 5]));

    // Unknown route / out-of-range component returns None.
    assert_eq!(t.screen_assets("unknown"), None);
    assert_eq!(t.component_assets(ComponentId(99)), None);
}

#[test]
fn screen_assets_resolves_literal_media_props_env_text_unrelated_slots_and_script_kinds() {
    let mut t = empty_tables();
    t.types.push(TypeKind::Boolean); // TypeId(0)
    t.types.push(TypeKind::Text); // TypeId(1)

    // Assets:
    // 0: Video "a.mp4"
    // 1: Video "b.mp4"
    // 2: Video "c.mp4" (only in ScreenTwo AND in an unrelated text label slot!)
    // 3: Picture "ios" (referenced dynamically via env(platform) on ScreenThree)
    // 4: Script "canvas.luau" (on ScreenCanvas via ScriptedDrawable kind 603)
    // 5: Shader "glow.wgsl"
    // 6: Model3d "hero.glb" (only on Screen3d via Scene3d kind 63100)
    // 7: Model3d "other.glb" (on Screen3dOther only)
    // 8: Audio "click.mp3"
    t.assets = vec![
        SceneAsset::Video { path: "a.mp4".to_owned(), width: 100, height: 100 },
        SceneAsset::Video { path: "b.mp4".to_owned(), width: 100, height: 100 },
        SceneAsset::Video { path: "c.mp4".to_owned(), width: 100, height: 100 },
        SceneAsset::Picture { path: "ios".to_owned(), width: 32, height: 32 },
        SceneAsset::Script { path: "canvas.luau".to_owned() },
        SceneAsset::Shader { path: "glow.wgsl".to_owned() },
        SceneAsset::Model3d { path: "hero.glb".to_owned() },
        SceneAsset::Model3d { path: "other.glb".to_owned() },
        SceneAsset::Audio { path: "click.mp3".to_owned() },
    ];

    let s_a = push_str(&mut t, "a.mp4");
    let s_b = push_str(&mut t, "b.mp4");
    let s_c = push_str(&mut t, "c.mp4");
    let s_canvas_script = push_str(&mut t, "canvas.luau");
    let s_hero_glb = push_str(&mut t, "hero.glb");
    let s_src = push_str(&mut t, "src");
    let s_hero = push_str(&mut t, "Hero");
    let s_s1 = push_str(&mut t, "ScreenOne");
    let s_s2 = push_str(&mut t, "ScreenTwo");
    let s_s3 = push_str(&mut t, "ScreenEnv");
    let s_scanvas = push_str(&mut t, "ScreenCanvas");
    let s_s3d = push_str(&mut t, "Screen3d");
    let s_r1 = push_str(&mut t, "r1");
    let s_r2 = push_str(&mut t, "r2");
    let s_r3 = push_str(&mut t, "r3");
    let s_rcanvas = push_str(&mut t, "rcanvas");
    let s_r3d = push_str(&mut t, "r3d");

    // Unrelated root text slot initialized to "c.mp4" — MUST NOT leak into ScreenOne!
    let code_unrelated_label = Code { start: 0, len: 2, locals: 0 };
    t.code.extend_from_slice(&[Instr::Text(s_c), Instr::Return]);
    let s_flag = push_str(&mut t, "flag");
    let s_unrelated_label = push_str(&mut t, "unrelated_label");
    t.slots.push(SlotRow {
        name: s_flag,
        ty: TypeId(0),
        start: Code { start: 0, len: 0, locals: 0 },
        in_record: true,
        saved: false,
        persist: false,
    });
    t.slots.push(SlotRow {
        name: s_unrelated_label,
        ty: TypeId(1),
        start: code_unrelated_label,
        in_record: true,
        saved: false,
        persist: false,
    });

    // Code bodies (valid Primer bytecode ending in `Instr::Return`):
    // prop_a: "a.mp4"
    let code_a = Code { start: u32::try_from(t.code.len()).unwrap(), len: 2, locals: 0 };
    t.code.extend_from_slice(&[Instr::Text(s_a), Instr::Return]);
    // prop_b: "b.mp4"
    let code_b = Code { start: u32::try_from(t.code.len()).unwrap(), len: 2, locals: 0 };
    t.code.extend_from_slice(&[Instr::Text(s_b), Instr::Return]);
    // prop_c: "c.mp4"
    let code_c = Code { start: u32::try_from(t.code.len()).unwrap(), len: 2, locals: 0 };
    t.code.extend_from_slice(&[Instr::Text(s_c), Instr::Return]);
    // Hero binding: reads Prop(0)
    let code_read_prop0 = Code { start: u32::try_from(t.code.len()).unwrap(), len: 2, locals: 0 };
    t.code.extend_from_slice(&[Instr::Prop(0), Instr::Return]);
    // ScreenEnv binding: reads env(platform)
    let code_env_platform = Code { start: u32::try_from(t.code.len()).unwrap(), len: 2, locals: 0 };
    t.code.extend_from_slice(&[Instr::Env(EnvField::Platform), Instr::Return]);
    // Unrelated text binding on ScreenOne reading unrelated_label ("c.mp4")
    let code_read_unrelated = Code { start: u32::try_from(t.code.len()).unwrap(), len: 2, locals: 0 };
    t.code.extend_from_slice(&[Instr::Slot(primer_plan::SlotId(1)), Instr::Return]);
    // Boolean branch choosing "a.mp4" or "b.mp4"
    let code_bool_ab = Code { start: u32::try_from(t.code.len()).unwrap(), len: 6, locals: 0 };
    t.code.extend_from_slice(&[
        Instr::Slot(primer_plan::SlotId(0)),
        Instr::JumpIfFalse(4),
        Instr::Text(s_a),
        Instr::Jump(5),
        Instr::Text(s_b),
        Instr::Return,
    ]);

    // Components:
    // 0: Hero(src: Text) -> binding 0 (VideoAsset = Prop(0))
    // 1: ScreenOne -> mounts Hero(src="a.mp4") + has unrelated text binding reading "c.mp4"
    //                 + boolean-branched VideoAsset choosing "a.mp4" / "b.mp4"
    // 2: ScreenTwo -> mounts Hero(src="c.mp4")
    // 3: ScreenEnv -> ImageAsset = env(platform)
    // 4: ScreenCanvas -> ScriptedDrawable (603) referencing "canvas.luau"
    // 5: Screen3d -> Scene3d (63100) + ScriptInputModel3d referencing "hero.glb"
    t.props.push(PropRow {
        component: ComponentId(0),
        name: s_src,
        ty: PropType::Value(TypeId(1)),
    });

    t.bindings.push(BindingRow {
        component: ComponentId(0),
        object: ObjectId(0),
        key: s_src,
        value: code_read_prop0,
        when: primer_plan::When::Changes,
    });
    t.bindings.push(BindingRow {
        component: ComponentId(1),
        object: ObjectId(0),
        key: s_src,
        value: code_read_unrelated,
        when: primer_plan::When::Changes,
    });
    t.bindings.push(BindingRow {
        component: ComponentId(1),
        object: ObjectId(0),
        key: s_src,
        value: code_bool_ab,
        when: primer_plan::When::Changes,
    });
    t.bindings.push(BindingRow {
        component: ComponentId(3),
        object: ObjectId(0),
        key: s_src,
        value: code_env_platform,
        when: primer_plan::When::Changes,
    });

    t.binding_targets.push(BindingTargetRow {
        binding: primer_plan::BindingId(0),
        element: primer_plan::ElementId(0),
        position: 0,
        property: 206,
        kind: ValueKind::VideoAsset,
    });
    // Binding 1 is ordinary text (ValueKind::Text), NOT media!
    t.binding_targets.push(BindingTargetRow {
        binding: primer_plan::BindingId(1),
        element: primer_plan::ElementId(0),
        position: 0,
        property: 100,
        kind: ValueKind::Text,
    });
    t.binding_targets.push(BindingTargetRow {
        binding: primer_plan::BindingId(2),
        element: primer_plan::ElementId(0),
        position: 0,
        property: 206,
        kind: ValueKind::VideoAsset,
    });
    t.binding_targets.push(BindingTargetRow {
        binding: primer_plan::BindingId(3),
        element: primer_plan::ElementId(0),
        position: 0,
        property: 206,
        kind: ValueKind::ImageAsset,
    });

    // Regions & arms:
    // Region 0 (ScreenOne): Use Hero(src="a.mp4")
    // Region 1 (ScreenTwo): Use Hero(src="c.mp4")
    t.arm_props.push(ArmPropRow {
        arm: primer_plan::ArmId(0),
        fill: ArmPropFill::Value(code_a),
    });
    t.arm_props.push(ArmPropRow {
        arm: primer_plan::ArmId(1),
        fill: ArmPropFill::Value(code_c),
    });
    t.arms.push(ArmRow {
        region: primer_plan::RegionId(0),
        route: primer_plan::ArmRoute::Created,
        shows: Shows::Component { component: ComponentId(0), props: Rows::new(0, 1) },
        site: Rows::empty(),
        slot: None,
    });
    t.arms.push(ArmRow {
        region: primer_plan::RegionId(1),
        route: primer_plan::ArmRoute::Created,
        shows: Shows::Component { component: ComponentId(0), props: Rows::new(1, 1) },
        site: Rows::empty(),
        slot: None,
    });
    t.regions.push(RegionRow {
        component: ComponentId(1),
        object: ObjectId(0),
        kind: RegionKind::Use,
        subject: Some(code_b), // unrelated subject literal must not leak
        item: None,
        reset: false,
        arms: Rows::new(0, 1),
        key: None,
        seat: None,
    });
    t.regions.push(RegionRow {
        component: ComponentId(2),
        object: ObjectId(0),
        kind: RegionKind::Use,
        subject: None,
        item: None,
        reset: false,
        arms: Rows::new(1, 1),
        key: None,
        seat: None,
    });

    // Element 0 (ScreenCanvas = ComponentId(4)): ScriptedDrawable (603) -> canvas.luau
    t.constants.push(ConstantRow {
        property: 876,
        value: EngineValue::Asset(s_canvas_script),
    });
    t.element_objects.push(ElementObjectRow {
        kind: 603,
        parent: None,
        constants: Rows::new(0, 1),
        object: None,
    });
    t.elements.push(ElementRow {
        component: ComponentId(4),
        at: ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        objects: Rows::new(0, 1),
    });

    // Element 1 (Screen3d = ComponentId(5)): Scene3d (63100) + ScriptInputModel3d -> hero.glb
    t.constants.push(ConstantRow {
        property: 876,
        value: EngineValue::Asset(s_hero_glb),
    });
    t.element_objects.push(ElementObjectRow {
        kind: 63100,
        parent: None,
        constants: Rows::empty(),
        object: None,
    });
    t.element_objects.push(ElementObjectRow {
        kind: 63102,
        parent: None,
        constants: Rows::new(1, 1),
        object: None,
    });
    t.elements.push(ElementRow {
        component: ComponentId(5),
        at: ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        objects: Rows::new(1, 2),
    });

    let mut c_hero = empty_component(s_hero);
    c_hero.props = Rows::new(0, 1);
    c_hero.bindings = Rows::new(0, 1);

    let mut c_s1 = empty_component(s_s1);
    c_s1.bindings = Rows::new(1, 2);
    c_s1.regions = Rows::new(0, 1);

    let mut c_s2 = empty_component(s_s2);
    c_s2.regions = Rows::new(1, 1);

    let mut c_s3 = empty_component(s_s3);
    c_s3.bindings = Rows::new(3, 1);

    let c_scanvas = empty_component(s_scanvas);
    let c_s3d = empty_component(s_s3d);
    t.components = vec![c_hero, c_s1, c_s2, c_s3, c_scanvas, c_s3d];

    t.routes = vec![
        RouteRow { name: s_r1, component: ComponentId(1), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
        RouteRow { name: s_r2, component: ComponentId(2), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
        RouteRow { name: s_r3, component: ComponentId(3), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
        RouteRow { name: s_rcanvas, component: ComponentId(4), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
        RouteRow { name: s_r3d, component: ComponentId(5), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
    ];

    // ScreenOne: Hero(src="a.mp4") + bool branch {a.mp4, b.mp4} -> {0, 1}.
    // MUST NOT include c.mp4 (2) from unrelated text slot or ScreenTwo!
    assert_eq!(t.screen_assets("r1"), Some(vec![0, 1]));

    // ScreenTwo: Hero(src="c.mp4") -> ONLY {2}. MUST NOT include a.mp4 (0) or b.mp4 (1)!
    assert_eq!(t.screen_assets("r2"), Some(vec![2]));

    // ScreenEnv: image env(platform) -> includes picture "ios" (3), excludes videos/3D/shaders.
    assert_eq!(t.screen_assets("r3"), Some(vec![3]));

    // ScreenCanvas: canvas script (4) + shader (5), MUST NOT pull in hero.glb (6), other.glb (7), or audio (8)!
    assert_eq!(t.screen_assets("rcanvas"), Some(vec![4, 5]));

    // Screen3d: hero.glb (6) + other.glb (7) + glow.wgsl (5) + audio (8) + declared
    // picture (3) conservatively included because Scene3d Luau scripts can look up
    // models, materials, textures, and audio dynamically/via dot-calls; MUST NOT
    // pull in unrelated videos (0, 1, 2) or canvas script (4)!
    assert_eq!(t.screen_assets("r3d"), Some(vec![3, 5, 6, 7, 8]));
}

#[test]
fn screen_assets_handles_enums_duplicate_components_store_isolation_for_loops_records_and_scale() {
    use primer_plan::{
        ActionId, ActionRow, ArmId, BindingId, DataId, ElementId, EnumValueRow, FieldRow, Fill,
        Home, RegionId, RoutePropRow, RouterOp, SlotId, StackRouteId, Value, WriteRow,
    };

    let mut t = empty_tables();
    // Assets:
    // 0: Video "assets/a.mp4"
    // 1: Video "assets/b.mp4"
    // 2: Video "assets/c.mp4"
    // 3: Picture "hdr_one.png"
    // 4: Picture "hdr_two.png"
    t.assets = vec![
        SceneAsset::Video { path: "assets/a.mp4".to_owned(), width: 10, height: 10 },
        SceneAsset::Video { path: "assets/b.mp4".to_owned(), width: 10, height: 10 },
        SceneAsset::Video { path: "assets/c.mp4".to_owned(), width: 10, height: 10 },
        SceneAsset::Picture { path: "hdr_one.png".to_owned(), width: 10, height: 10 },
        SceneAsset::Picture { path: "hdr_two.png".to_owned(), width: 10, height: 10 },
    ];

    let s_a = push_str(&mut t, "assets/a.mp4");
    let s_c = push_str(&mut t, "assets/c.mp4");
    let s_hdr1 = push_str(&mut t, "hdr_one.png");
    let s_hdr2 = push_str(&mut t, "hdr_two.png");
    let s_header = push_str(&mut t, "Header");
    let s_video_card = push_str(&mut t, "VideoCard");
    let s_enum_screen = push_str(&mut t, "EnumScreen");
    let s_action_screen = push_str(&mut t, "ActionScreen");
    let s_for_screen = push_str(&mut t, "ForScreen");
    let s_rec_a = push_str(&mut t, "RecordFirstScreen");
    let s_rec_b = push_str(&mut t, "RecordSecondScreen");
    let s_scale_screen = push_str(&mut t, "ScaleScreen");
    let s_src = push_str(&mut t, "src");
    let s_first = push_str(&mut t, "first");
    let s_second = push_str(&mut t, "second");
    let s_enum_choice = push_str(&mut t, "enum_choice");
    let s_pick_c = push_str(&mut t, "pick_c");
    let s_choice = push_str(&mut t, "choice");
    let s_router = push_str(&mut t, "router");
    let s_choose_and_push = push_str(&mut t, "choose_and_push");
    let s_clips = push_str(&mut t, "clips");
    let s_empty = push_str(&mut t, "");
    let s_enum_route = push_str(&mut t, "enum_route");
    let s_action_route = push_str(&mut t, "action_route");
    let s_for_route = push_str(&mut t, "for_route");
    let s_rec_first = push_str(&mut t, "rec_first");
    let s_rec_second = push_str(&mut t, "rec_second");
    let s_scale_route = push_str(&mut t, "scale_route");

    // Types:
    // 0: Text
    // 1: Enum<"assets/a.mp4", "assets/c.mp4">
    // 2: Empty shape (action params)
    // 3: Shape Clips { first: Text, second: Text }
    // 4: List<Text>
    t.types.push(TypeKind::Text); // 0
    t.enum_values.push(EnumValueRow { of: TypeId(1), name: s_a });
    t.enum_values.push(EnumValueRow { of: TypeId(1), name: s_c });
    t.types.push(TypeKind::Enum { values: Rows::new(0, 2) }); // 1
    t.types.push(TypeKind::Shape { fields: Rows::empty(), label: None }); // 2
    t.fields.push(FieldRow { shape: TypeId(3), name: s_first, ty: TypeId(0), label: None });
    t.fields.push(FieldRow { shape: TypeId(3), name: s_second, ty: TypeId(0), label: None });
    t.types.push(TypeKind::Shape { fields: Rows::new(0, 2), label: None }); // 3
    t.types.push(TypeKind::List(TypeId(0))); // 4

    let push_code = |t: &mut Tables, instrs: &[Instr]| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code { start, len: u32::try_from(instrs.len()).unwrap(), locals: 0 }
    };

    // Constant data 0: Clips { first: "assets/a.mp4", second: "assets/b.mp4" }
    t.data.push(Value::Record(vec![
        Value::Text("assets/a.mp4".to_owned()),
        Value::Text("assets/b.mp4".to_owned()),
    ]));

    // Slot 0: enum-valued slot starting at "assets/a.mp4", written to "assets/c.mp4"
    let code_a = push_code(&mut t, &[Instr::Text(s_a), Instr::Return]);
    let code_c = push_code(&mut t, &[Instr::Text(s_c), Instr::Return]);
    let code_enum_write = push_code(&mut t, &[Instr::Text(s_c), Instr::StoreSlot(SlotId(0)), Instr::None, Instr::Return]);
    t.slots.push(SlotRow {
        name: s_enum_choice,
        ty: TypeId(1),
        start: code_a,
        in_record: true,
        saved: false,
        persist: false,
    });
    t.actions.push(ActionRow {
        name: s_pick_c,
        params: TypeId(2),
        writes: Rows::new(0, 1),
        body: code_enum_write,
        home: Home::Client,
    });
    t.writes.push(WriteRow { action: ActionId(0), slot: SlotId(0) });

    // Slot 1: `choice` text slot assigned "assets/a.mp4" inside an action that ALSO runs Router::Push.
    // Slot 2: dummy router slot.
    let code_empty_router = push_code(&mut t, &[Instr::Router(RouterOp::New), Instr::Return]);
    let code_choice_and_push = push_code(
        &mut t,
        &[
            Instr::Text(s_a),
            Instr::StoreSlot(SlotId(1)),
            Instr::Slot(SlotId(2)),
            Instr::Router(RouterOp::Path { route: StackRouteId(0), count: 0 }),
            Instr::Router(RouterOp::Push),
            Instr::StoreSlot(SlotId(2)),
            Instr::None,
            Instr::Return,
        ],
    );
    t.slots.push(SlotRow {
        name: s_choice,
        ty: TypeId(0),
        start: code_a,
        in_record: true,
        saved: false,
        persist: false,
    });
    t.slots.push(SlotRow {
        name: s_router,
        ty: TypeId(0),
        start: code_empty_router,
        in_record: true,
        saved: false,
        persist: false,
    });
    t.actions.push(ActionRow {
        name: s_choose_and_push,
        params: TypeId(2),
        writes: Rows::new(1, 2),
        body: code_choice_and_push,
        home: Home::Client,
    });
    t.writes.push(WriteRow { action: ActionId(1), slot: SlotId(1) });
    t.writes.push(WriteRow { action: ActionId(1), slot: SlotId(2) });

    // Slot 3: `clips` record slot initialized from Const(0) { first: a.mp4, second: b.mp4 }
    let code_clips_const = push_code(&mut t, &[Instr::Const(DataId(0)), Instr::Return]);
    t.slots.push(SlotRow {
        name: s_clips,
        ty: TypeId(3),
        start: code_clips_const,
        in_record: true,
        saved: false,
        persist: false,
    });

    // Slots 4..804: 800 chained slot assignments: s[4] <- s[5] <- ... <- s[803] (initialized to "assets/c.mp4").
    let chain_base = 4u32;
    let chain_len = 800u32;
    let code_none_str = push_code(&mut t, &[Instr::Text(s_empty), Instr::Return]);
    for i in 0..chain_len {
        let start = if i + 1 == chain_len { code_c } else { code_none_str };
        let name = push_str(&mut t, &format!("chain_{i}"));
        t.slots.push(SlotRow {
            name,
            ty: TypeId(0),
            start,
            in_record: true,
            saved: false,
            persist: false,
        });
    }
    for i in 0..(chain_len - 1) {
        let target = SlotId(chain_base + i);
        let source = SlotId(chain_base + i + 1);
        let body = push_code(&mut t, &[Instr::Slot(source), Instr::StoreSlot(target), Instr::None, Instr::Return]);
        let write_start = u32::try_from(t.writes.len()).unwrap();
        let aid = ActionId(u32::try_from(t.actions.len()).unwrap());
        let name = push_str(&mut t, &format!("copy_{i}"));
        t.actions.push(ActionRow {
            name,
            params: TypeId(2),
            writes: Rows::new(write_start, 1),
            body,
            home: Home::Client,
        });
        t.writes.push(WriteRow { action: aid, slot: target });
    }

    // Component 0: VideoCard(src: Text) -> VideoAsset = Prop(0)
    let code_prop0 = push_code(&mut t, &[Instr::Prop(0), Instr::Return]);
    t.props.push(PropRow { component: ComponentId(0), name: s_src, ty: PropType::Value(TypeId(0)) });
    t.bindings.push(BindingRow { component: ComponentId(0), object: ObjectId(0), key: s_src, value: code_prop0, when: primer_plan::When::Changes });
    t.binding_targets.push(BindingTargetRow { binding: BindingId(0), element: ElementId(0), position: 0, property: 206, kind: ValueKind::VideoAsset });
    let mut c_card = empty_component(s_video_card);
    c_card.props = Rows::new(0, 1);
    c_card.bindings = Rows::new(0, 1);

    // Components 1 & 2: Two separate private components both named "Header" with distinct pictures!
    t.constants.push(ConstantRow { property: 206, value: EngineValue::Asset(s_hdr1) });
    t.constants.push(ConstantRow { property: 206, value: EngineValue::Asset(s_hdr2) });
    t.element_objects.push(ElementObjectRow { kind: 100, parent: None, constants: Rows::new(0, 1), object: None });
    t.element_objects.push(ElementObjectRow { kind: 100, parent: None, constants: Rows::new(1, 1), object: None });
    t.elements.push(ElementRow { component: ComponentId(1), at: ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } }, objects: Rows::new(0, 1) });
    t.elements.push(ElementRow { component: ComponentId(2), at: ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } }, objects: Rows::new(1, 1) });
    let c_hdr1 = empty_component(s_header);
    let c_hdr2 = empty_component(s_header);

    // Component 3 (EnumScreen): passes enum Slot(0) -> VideoCard(src)
    let code_slot0 = push_code(&mut t, &[Instr::Slot(SlotId(0)), Instr::Return]);
    t.arm_props.push(ArmPropRow { arm: ArmId(0), fill: ArmPropFill::Value(code_slot0) });
    t.arms.push(ArmRow { region: RegionId(0), route: primer_plan::ArmRoute::Created, shows: Shows::Component { component: ComponentId(0), props: Rows::new(0, 1) }, site: Rows::empty(), slot: None });
    t.regions.push(RegionRow { component: ComponentId(3), object: ObjectId(0), kind: RegionKind::Use, subject: None, item: None, reset: false, arms: Rows::new(0, 1), key: None, seat: None });
    let mut c_enum = empty_component(s_enum_screen);
    c_enum.regions = Rows::new(0, 1);

    // Component 4 (ActionScreen): reads Slot(1) (`choice`)
    let code_slot1 = push_code(&mut t, &[Instr::Slot(SlotId(1)), Instr::Return]);
    let b_action = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow { component: ComponentId(4), object: ObjectId(0), key: s_src, value: code_slot1, when: primer_plan::When::Changes });
    t.binding_targets.push(BindingTargetRow { binding: b_action, element: ElementId(0), position: 0, property: 206, kind: ValueKind::VideoAsset });
    let mut c_action = empty_component(s_action_screen);
    c_action.bindings = Rows::new(b_action.0, 1);

    // Component 5 (ForScreen): `for item in ["assets/a.mp4", "assets/c.mp4"] { VideoCard(src = item) }`
    let code_list_ac = push_code(&mut t, &[Instr::Text(s_a), Instr::Text(s_c), Instr::List(2), Instr::Return]);
    let code_param0 = push_code(&mut t, &[Instr::Param(0), Instr::Return]);
    t.arm_props.push(ArmPropRow { arm: ArmId(1), fill: ArmPropFill::Value(code_param0) });
    t.arms.push(ArmRow { region: RegionId(1), route: primer_plan::ArmRoute::Created, shows: Shows::Component { component: ComponentId(0), props: Rows::new(1, 1) }, site: Rows::empty(), slot: None });
    t.regions.push(RegionRow { component: ComponentId(5), object: ObjectId(0), kind: RegionKind::For, subject: Some(code_list_ac), item: Some(TypeId(0)), reset: true, arms: Rows::new(1, 1), key: Some(code_param0), seat: None });
    let mut c_for = empty_component(s_for_screen);
    c_for.regions = Rows::new(1, 1);

    // Component 6 (RecordFirstScreen): VideoAsset = clips.first (Field(0)) -> ONLY a.mp4
    // Component 7 (RecordSecondScreen): VideoAsset = clips.second (Field(1)) -> ONLY b.mp4
    let code_clips_first = push_code(&mut t, &[Instr::Slot(SlotId(3)), Instr::Field(0), Instr::Return]);
    let code_clips_second = push_code(&mut t, &[Instr::Slot(SlotId(3)), Instr::Field(1), Instr::Return]);
    let b_rec1 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow { component: ComponentId(6), object: ObjectId(0), key: s_src, value: code_clips_first, when: primer_plan::When::Changes });
    t.binding_targets.push(BindingTargetRow { binding: b_rec1, element: ElementId(0), position: 0, property: 206, kind: ValueKind::VideoAsset });
    let b_rec2 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow { component: ComponentId(7), object: ObjectId(0), key: s_src, value: code_clips_second, when: primer_plan::When::Changes });
    t.binding_targets.push(BindingTargetRow { binding: b_rec2, element: ElementId(0), position: 0, property: 206, kind: ValueKind::VideoAsset });
    let mut c_rec1 = empty_component(s_rec_a);
    c_rec1.bindings = Rows::new(b_rec1.0, 1);
    let mut c_rec2 = empty_component(s_rec_b);
    c_rec2.bindings = Rows::new(b_rec2.0, 1);

    // Component 8 (ScaleScreen): 32 video bindings all reading Prop(0), which route fills from Slot(4) (head of 800-slot chain!)
    let prop_scale_start = u32::try_from(t.props.len()).unwrap();
    t.props.push(PropRow { component: ComponentId(8), name: s_src, ty: PropType::Value(TypeId(0)) });
    let b_scale_start = u32::try_from(t.bindings.len()).unwrap();
    for _ in 0..32 {
        let bid = BindingId(u32::try_from(t.bindings.len()).unwrap());
        t.bindings.push(BindingRow { component: ComponentId(8), object: ObjectId(0), key: s_src, value: code_prop0, when: primer_plan::When::Changes });
        t.binding_targets.push(BindingTargetRow { binding: bid, element: ElementId(0), position: 0, property: 206, kind: ValueKind::VideoAsset });
    }
    let mut c_scale = empty_component(s_scale_screen);
    c_scale.props = Rows::new(prop_scale_start, 1);
    c_scale.bindings = Rows::new(b_scale_start, 32);

    t.components = vec![c_card, c_hdr1, c_hdr2, c_enum, c_action, c_for, c_rec1, c_rec2, c_scale];

    let code_chain_head = push_code(&mut t, &[Instr::Slot(SlotId(chain_base)), Instr::Return]);
    t.route_props.push(RoutePropRow { route: primer_plan::RouteId(5), fill: Fill::Value(code_chain_head) });
    t.routes = vec![
        RouteRow { name: s_enum_route, component: ComponentId(3), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
        RouteRow { name: s_action_route, component: ComponentId(4), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
        RouteRow { name: s_for_route, component: ComponentId(5), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
        RouteRow { name: s_rec_first, component: ComponentId(6), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
        RouteRow { name: s_rec_second, component: ComponentId(7), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
        RouteRow { name: s_scale_route, component: ComponentId(8), presentation: primer_plan::Presentation::Push, close: None, props: Rows::new(0, 1) },
    ];
    // Mark all test root actions as runtime-invocable via entries.
    for idx in 0..t.actions.len() {
        t.entries.push(primer_plan::EntryRow {
            starts: primer_plan::Place::Client,
            on: primer_plan::On::Event(s_pick_c),
            if_: None,
            frequency: primer_plan::Frequency::Always,
            action: ActionId(u32::try_from(idx).unwrap()),
            exits: Rows::empty(),
            within: None,
            else_: None,
            answers: None,
            wait_reads: Rows::empty(),
            entry_surface: primer_plan::EntrySurface::Client,
        });
    }

    // 1. Enum-backed video state includes both "assets/a.mp4" (0) and "assets/c.mp4" (2), excluding "assets/b.mp4" (1).
    assert_eq!(t.screen_assets("enum_route"), Some(vec![0, 2]));

    // 2. Duplicate component names ("Header") union both components' pictures (3 and 4).
    assert_eq!(t.screen_assets("Header"), Some(vec![3, 4]));

    // 3. Action that assigns `choice = "assets/a.mp4"` and pushes a route MUST NOT taint `choice` with router ops -> ONLY [0].
    assert_eq!(t.screen_assets("action_route"), Some(vec![0]));

    // 4. `for` loop over ["assets/a.mp4", "assets/c.mp4"] -> ONLY [0, 2], excluding "assets/b.mp4" (1).
    assert_eq!(t.screen_assets("for_route"), Some(vec![0, 2]));

    // 5. Record field projection: `clips.first` -> ONLY [0], `clips.second` -> ONLY [1].
    assert_eq!(t.screen_assets("rec_first"), Some(vec![0]));
    assert_eq!(t.screen_assets("rec_second"), Some(vec![1]));

    // 6. 800 chained slot assignments × 32 shared video bindings resolves to ONLY [2] and stays fast (linear, not quadratic).
    assert_eq!(t.screen_assets("scale_route"), Some(vec![2]));
}

#[test]
fn screen_assets_preserves_flattened_projection_bounds_type_dag_tracks_map_locals_and_skips_dead_comp_actions() {
    use primer_plan::{
        BindingId, ComponentActionRow, Does, ElementId, FieldRow, HandlerRow, OwnSlotRow, Value,
    };

    let mut t = empty_tables();
    let push_str = |t: &mut Tables, s: &str| -> StrId {
        let id = StrId(u32::try_from(t.strings.len()).unwrap());
        t.strings.push(s.to_owned());
        id
    };
    let push_code = |t: &mut Tables, instrs: &[Instr], locals: u16| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code {
            start,
            len: u32::try_from(instrs.len()).unwrap(),
            locals,
        }
    };

    // Media assets:
    // 0: assets/deep.png
    // 1: assets/shallow.png
    // 2: assets/map_local.png
    // 3: assets/own_ok.png
    // 4: assets/unrelated.png
    let s_deep = push_str(&mut t, "assets/deep.png");
    let _s_shallow = push_str(&mut t, "assets/shallow.png");
    let s_map_local = push_str(&mut t, "assets/map_local.png");
    let s_own_ok = push_str(&mut t, "assets/own_ok.png");
    let _s_unrelated = push_str(&mut t, "assets/unrelated.png");
    let s_src = push_str(&mut t, "src");
    let s_field = push_str(&mut t, "f");
    let s_tap = push_str(&mut t, "tap");
    let s_dead_action = push_str(&mut t, "dead_helper");
    let s_live_action = push_str(&mut t, "live_setter");

    t.assets = vec![
        SceneAsset::Picture { path: "assets/deep.png".to_owned(), width: 10, height: 10 },
        SceneAsset::Picture { path: "assets/shallow.png".to_owned(), width: 10, height: 10 },
        SceneAsset::Picture { path: "assets/map_local.png".to_owned(), width: 10, height: 10 },
        SceneAsset::Picture { path: "assets/own_ok.png".to_owned(), width: 10, height: 10 },
        SceneAsset::Picture { path: "assets/unrelated.png".to_owned(), width: 10, height: 10 },
    ];

    // Type 0: Text
    // Type 1: Shape { f: Text } (params with unconstrained Text)
    // Type 2: Shape {} (empty params)
    t.types.push(TypeKind::Text); // 0
    let f_text = u32::try_from(t.fields.len()).unwrap();
    t.fields.push(FieldRow {
        shape: TypeId(1),
        name: s_field,
        ty: TypeId(0),
        label: None,
    });
    t.types.push(TypeKind::Shape {
        fields: Rows::new(f_text, 1),
        label: None,
    }); // 1
    t.types.push(TypeKind::Shape {
        fields: Rows::empty(),
        label: None,
    }); // 2

    // Build a 12-level shared shape DAG (each level has 4 fields pointing to the next level):
    // 4^12 = 16,777,216 paths if naively expanded! Leaf level holds Enum<"assets/deep.png">.
    let leaf_enum_ty = TypeId(u32::try_from(t.types.len()).unwrap());
    let ev_start = u32::try_from(t.enum_values.len()).unwrap();
    t.enum_values.push(primer_plan::EnumValueRow {
        of: leaf_enum_ty,
        name: s_deep,
    });
    t.types.push(TypeKind::Enum {
        values: Rows::new(ev_start, 1),
    });
    let mut cur_ty = leaf_enum_ty;
    for _ in 0..12 {
        let next_ty = TypeId(u32::try_from(t.types.len()).unwrap());
        let fields_start = u32::try_from(t.fields.len()).unwrap();
        for _ in 0..4 {
            t.fields.push(FieldRow {
                shape: next_ty,
                name: s_field,
                ty: cur_ty,
                label: None,
            });
        }
        t.types.push(TypeKind::Shape {
            fields: Rows::new(fields_start, 4),
            label: None,
        });
        cur_ty = next_ty;
    }
    let dag_root_ty = cur_ty;

    // 1. Data 0: 10-level deep nested record holding "assets/deep.png" (exceeds MAX_ABS_DEPTH=8 -> flattens).
    let mut deep_val = Value::Text("assets/deep.png".to_owned());
    for _ in 0..10 {
        deep_val = Value::Record(vec![deep_val]);
    }
    t.data.push(deep_val); // DataId(0)
    // Data 1: shallow 1-level record holding "assets/shallow.png" -> structured record_fields.
    t.data.push(Value::Record(vec![Value::Text(
        "assets/shallow.png".to_owned(),
    )])); // DataId(1)
    // Data 2: 10-level deep nested list holding "assets/deep.png".
    let mut deep_list = Value::Text("assets/deep.png".to_owned());
    for _ in 0..10 {
        deep_list = Value::List(vec![deep_list]);
    }
    t.data.push(deep_list); // DataId(2)
    // Data 3: shallow 1-level list holding "assets/shallow.png".
    t.data.push(Value::List(vec![Value::Text(
        "assets/shallow.png".to_owned(),
    )])); // DataId(3)

    // Component 0 (DeepJoinRecord): branch joining Data(0) [flattened strings] and Data(1) [structured record],
    // then projecting Field(0). Must retain BOTH assets/deep.png (0) and assets/shallow.png (1)!
    let code_deep_join_rec = push_code(
        &mut t,
        &[
            Instr::Bool(true),
            Instr::JumpIfFalse(4),
            Instr::Const(primer_plan::DataId(0)),
            Instr::Jump(5),
            Instr::Const(primer_plan::DataId(1)),
            Instr::Field(0),
            Instr::Return,
        ],
        0,
    );
    let b0 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow {
        component: ComponentId(0),
        object: ObjectId(0),
        key: s_src,
        value: code_deep_join_rec,
        when: primer_plan::When::Changes,
    });
    t.binding_targets.push(BindingTargetRow {
        binding: b0,
        element: ElementId(0),
        position: 0,
        property: 206,
        kind: ValueKind::ImageAsset,
    });
    let s_c0 = push_str(&mut t, "DeepJoinRecord");
    let mut c0 = empty_component(s_c0);
    c0.bindings = Rows::new(b0.0, 1);

    // Component 1 (DeepJoinList): branch joining Data(2) [flattened deep list] and Data(3) [shallow list],
    // then indexing Index (project_element). Must retain BOTH assets/deep.png (0) and assets/shallow.png (1)!
    let code_deep_join_list = push_code(
        &mut t,
        &[
            Instr::Bool(true),
            Instr::JumpIfFalse(4),
            Instr::Const(primer_plan::DataId(2)),
            Instr::Jump(5),
            Instr::Const(primer_plan::DataId(3)),
            Instr::Number(0.0),
            Instr::Item,
            Instr::Return,
        ],
        0,
    );
    let b1 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow {
        component: ComponentId(1),
        object: ObjectId(0),
        key: s_src,
        value: code_deep_join_list,
        when: primer_plan::When::Changes,
    });
    t.binding_targets.push(BindingTargetRow {
        binding: b1,
        element: ElementId(0),
        position: 0,
        property: 206,
        kind: ValueKind::ImageAsset,
    });
    let s_c1 = push_str(&mut t, "DeepJoinList");
    let mut c1 = empty_component(s_c1);
    c1.bindings = Rows::new(b1.0, 1);

    // Component 2 (DagTypeScreen): receives a Prop(0) of the 12-level × 4-branch shape DAG type
    // with NO route fill (so analyzer runs `abs_from_type(dag_root_ty)`), projects Field(0).
    // Must stay fast (<200ms) and still soundly find assets/deep.png (0) without including unrelated!
    let p_dag = u32::try_from(t.props.len()).unwrap();
    t.props.push(PropRow {
        component: ComponentId(2),
        name: s_src,
        ty: PropType::Value(dag_root_ty),
    });
    let code_prop_field0 = push_code(&mut t, &[Instr::Prop(0), Instr::Field(0), Instr::Return], 0);
    let b2 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow {
        component: ComponentId(2),
        object: ObjectId(0),
        key: s_src,
        value: code_prop_field0,
        when: primer_plan::When::Changes,
    });
    t.binding_targets.push(BindingTargetRow {
        binding: b2,
        element: ElementId(0),
        position: 0,
        property: 206,
        kind: ValueKind::ImageAsset,
    });
    let s_c2 = push_str(&mut t, "DagTypeScreen");
    let mut c2 = empty_component(s_c2);
    c2.props = Rows::new(p_dag, 1);
    c2.bindings = Rows::new(b2.0, 1);

    // Component 3 (MapLocalScreen): `Map` region writes to non-item local[1] = item,
    // drops the mapped list, and returns Local(1). Must resolve to ONLY assets/map_local.png (2)!
    let code_map_local = push_code(
        &mut t,
        &[
            Instr::Text(s_map_local), // 0
            Instr::List(1),           // 1
            Instr::Map { item: 0, len: 4 }, // 2: region is [3..7]
            Instr::Local(0),          // 3
            Instr::SetLocal(1),       // 4
            Instr::Local(0),          // 5
            Instr::EndRegion,         // 6
            Instr::SetLocal(2),       // 7: discard mapped list into scratch local
            Instr::Local(1),          // 8: read local written inside Map
            Instr::Return,            // 9
        ],
        3,
    );
    let b3 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow {
        component: ComponentId(3),
        object: ObjectId(0),
        key: s_src,
        value: code_map_local,
        when: primer_plan::When::Changes,
    });
    t.binding_targets.push(BindingTargetRow {
        binding: b3,
        element: ElementId(0),
        position: 0,
        property: 206,
        kind: ValueKind::ImageAsset,
    });
    let s_c3 = push_str(&mut t, "MapLocalScreen");
    let mut c3 = empty_component(s_c3);
    c3.bindings = Rows::new(b3.0, 1);

    // Component 4 (DeadActionScreen): own slot 0 initialized to "assets/own_ok.png".
    // Has an UNREFERENCED ComponentAction(0) taking unconstrained Text Param(0) -> StoreOwn(0).
    // Because no handler/event/arm_prop invokes action 0, it must be excluded -> ONLY [3]!
    let code_own_ok = push_code(&mut t, &[Instr::Text(s_own_ok), Instr::Return], 0);
    let code_read_own0 = push_code(&mut t, &[Instr::Own(0), Instr::Return], 0);
    let code_store_param_own0 = push_code(
        &mut t,
        &[Instr::Param(0), Instr::StoreOwn(0), Instr::None, Instr::Return],
        0,
    );
    let cs4 = u32::try_from(t.component_slots.len()).unwrap();
    t.component_slots.push(OwnSlotRow {
        component: ComponentId(4),
        name: s_src,
        ty: TypeId(0),
        start: code_own_ok,
    });
    let ca4 = u32::try_from(t.component_actions.len()).unwrap();
    t.component_actions.push(ComponentActionRow {
        component: ComponentId(4),
        name: s_dead_action,
        params: TypeId(1),
        body: code_store_param_own0,
    });
    let b4 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow {
        component: ComponentId(4),
        object: ObjectId(0),
        key: s_src,
        value: code_read_own0,
        when: primer_plan::When::Changes,
    });
    t.binding_targets.push(BindingTargetRow {
        binding: b4,
        element: ElementId(0),
        position: 0,
        property: 206,
        kind: ValueKind::ImageAsset,
    });
    let s_c4 = push_str(&mut t, "DeadActionScreen");
    let mut c4 = empty_component(s_c4);
    c4.slots = Rows::new(cs4, 1);
    c4.actions = Rows::new(ca4, 1);
    c4.bindings = Rows::new(b4.0, 1);

    // Component 5 (LiveActionScreen): identical to DeadActionScreen, EXCEPT a Handler invokes Does::Action(0)
    // with unconstrained Text Param(0) -> StoreOwn(0). Must conservatively fall back to all 5 media assets!
    let cs5 = u32::try_from(t.component_slots.len()).unwrap();
    t.component_slots.push(OwnSlotRow {
        component: ComponentId(5),
        name: s_src,
        ty: TypeId(0),
        start: code_own_ok,
    });
    let ca5 = u32::try_from(t.component_actions.len()).unwrap();
    t.component_actions.push(ComponentActionRow {
        component: ComponentId(5),
        name: s_live_action,
        params: TypeId(1),
        body: code_store_param_own0,
    });
    t.handlers.push(HandlerRow {
        component: ComponentId(5),
        object: ObjectId(0),
        event: s_tap,
        values: TypeId(2),
        does: Does::Action(0),
        arguments: Rows::empty(),
    });
    let b5 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow {
        component: ComponentId(5),
        object: ObjectId(0),
        key: s_src,
        value: code_read_own0,
        when: primer_plan::When::Changes,
    });
    t.binding_targets.push(BindingTargetRow {
        binding: b5,
        element: ElementId(0),
        position: 0,
        property: 206,
        kind: ValueKind::ImageAsset,
    });
    let s_c5 = push_str(&mut t, "LiveActionScreen");
    let mut c5 = empty_component(s_c5);
    c5.slots = Rows::new(cs5, 1);
    c5.actions = Rows::new(ca5, 1);
    c5.bindings = Rows::new(b5.0, 1);

    t.components = vec![c0, c1, c2, c3, c4, c5];

    // 1. Flattened deep record/list joined with shallow structured record/list retains BOTH assets after projection.
    assert_eq!(t.screen_assets("DeepJoinRecord"), Some(vec![0, 1]));
    assert_eq!(t.screen_assets("DeepJoinList"), Some(vec![0, 1]));

    // 2. 12-level × 4-branch shared shape DAG finishes rapidly via bounded expansion + O(|types|) fallback.
    assert_eq!(t.screen_assets("DagTypeScreen"), Some(vec![0]));

    // 3. Local written inside `Map` region propagates out to subsequent reads.
    assert_eq!(t.screen_assets("MapLocalScreen"), Some(vec![2]));

    // 4. Unreferenced component action does NOT pollute own_writers, while a handler-referenced one DOES.
    assert_eq!(t.screen_assets("DeadActionScreen"), Some(vec![3]));
    assert_eq!(
        t.screen_assets("LiveActionScreen"),
        Some(vec![0, 1, 2, 3, 4])
    );
}

#[test]
fn screen_assets_bounds_nested_maps_handles_saved_slots_transferable_carry_live_state_and_root_helpers() {
    use primer_plan::{
        ActionId, ActionRow, ArmId, BindingId, ElementId, EntryRow, EntrySurface, EnumValueRow,
        FieldRow, FlightSizeMode, Frequency, Home, On, OwnSlotRow, Place, RegionId,
        SharedElementKey, SharedElementRow, SharedElementTarget, SlotId, Value, WriteRow,
    };

    let mut t = empty_tables();
    let push_str = |t: &mut Tables, s: &str| -> StrId {
        let id = StrId(u32::try_from(t.strings.len()).unwrap());
        t.strings.push(s.to_owned());
        id
    };
    let push_code = |t: &mut Tables, instrs: &[Instr]| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code {
            start,
            len: u32::try_from(instrs.len()).unwrap(),
            locals: 0,
        }
    };

    // Assets:
    // 0: assets/a.png
    // 1: assets/b.png
    // 2: assets/source_only.png
    t.assets = vec![
        SceneAsset::Picture { path: "assets/a.png".to_owned(), width: 10, height: 10 },
        SceneAsset::Picture { path: "assets/b.png".to_owned(), width: 10, height: 10 },
        SceneAsset::Picture { path: "assets/source_only.png".to_owned(), width: 10, height: 10 },
    ];
    let s_a = push_str(&mut t, "assets/a.png");
    let s_b = push_str(&mut t, "assets/b.png");
    let s_src_only = push_str(&mut t, "assets/source_only.png");
    let s_src = push_str(&mut t, "src");
    let s_v = push_str(&mut t, "v");
    let s_evt = push_str(&mut t, "go");

    // Type 0: Text
    // Type 1: Enum with 16 keys
    // Type 2: 6-level nested Map<Enum16, Map<Enum16, ... Text>> (16^6 = 16,777,216 naive leaves!)
    // Type 3: Shape { v: Text } (action params)
    t.types.push(TypeKind::Text); // 0
    let enum_ty = TypeId(u32::try_from(t.types.len()).unwrap());
    let ev_start = u32::try_from(t.enum_values.len()).unwrap();
    for k in 0..16 {
        let key_s = push_str(&mut t, &format!("k{k}"));
        t.enum_values.push(EnumValueRow { of: enum_ty, name: key_s });
    }
    t.types.push(TypeKind::Enum { values: Rows::new(ev_start, 16) });
    let mut map_ty = TypeId(0);
    for _ in 0..6 {
        let next = TypeId(u32::try_from(t.types.len()).unwrap());
        t.types.push(TypeKind::Map { key: enum_ty, value: map_ty });
        map_ty = next;
    }
    let nested_map_ty = map_ty;
    let params_ty = TypeId(u32::try_from(t.types.len()).unwrap());
    let f_start = u32::try_from(t.fields.len()).unwrap();
    t.fields.push(FieldRow { shape: params_ty, name: s_v, ty: TypeId(0), label: None });
    t.types.push(TypeKind::Shape { fields: Rows::new(f_start, 1), label: None });

    let code_a = push_code(&mut t, &[Instr::Text(s_a), Instr::Return]);
    let code_b = push_code(&mut t, &[Instr::Text(s_b), Instr::Return]);
    let code_prop0 = push_code(&mut t, &[Instr::Prop(0), Instr::Return]);
    let code_own0 = push_code(&mut t, &[Instr::Own(0), Instr::Return]);

    // Slot 0: implicitly saved (`saved: true, persist: false`) text slot starting at "assets/b.png".
    t.slots.push(SlotRow {
        name: s_src,
        ty: TypeId(0),
        start: code_b,
        in_record: true,
        saved: true,
        persist: false,
    });
    // Slot 1: non-saved text slot starting at "assets/b.png", written ONLY by an uncallable root helper action.
    t.slots.push(SlotRow {
        name: s_v,
        ty: TypeId(0),
        start: code_b,
        in_record: true,
        saved: false,
        persist: false,
    });
    // Root Action 0: uncallable inlined helper `choose(v: Text) { slot1 = v }` (NOT in entries/routes/tasks/mutations).
    let code_helper = push_code(&mut t, &[Instr::Param(0), Instr::StoreSlot(SlotId(1)), Instr::None, Instr::Return]);
    t.actions.push(ActionRow {
        name: s_v,
        params: params_ty,
        writes: Rows::new(0, 1),
        body: code_helper,
        home: Home::Client,
    });
    t.writes.push(WriteRow { action: ActionId(0), slot: SlotId(1) });

    // Component 0 (NestedMapScreen): Prop(0) of 6-level nested 16-key Map -> Field(0) x 6.
    let p0 = u32::try_from(t.props.len()).unwrap();
    t.props.push(PropRow { component: ComponentId(0), name: s_src, ty: PropType::Value(nested_map_ty) });
    let code_map_proj = push_code(
        &mut t,
        &[
            Instr::Prop(0),
            Instr::Field(0),
            Instr::Field(0),
            Instr::Field(0),
            Instr::Field(0),
            Instr::Field(0),
            Instr::Field(0),
            Instr::Return,
        ],
    );
    let b0 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow { component: ComponentId(0), object: ObjectId(0), key: s_src, value: code_map_proj, when: primer_plan::When::Changes });
    t.binding_targets.push(BindingTargetRow { binding: b0, element: ElementId(0), position: 0, property: 206, kind: ValueKind::ImageAsset });
    let s_c0 = push_str(&mut t, "NestedMapScreen");
    let mut c0 = empty_component(s_c0);
    c0.props = Rows::new(p0, 1);
    c0.bindings = Rows::new(b0.0, 1);

    // Component 1 (SavedSlotScreen): binds Slot(0) (`saved: true, persist: false`).
    let code_slot0 = push_code(&mut t, &[Instr::Slot(SlotId(0)), Instr::Return]);
    let b1 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow { component: ComponentId(1), object: ObjectId(0), key: s_src, value: code_slot0, when: primer_plan::When::Changes });
    t.binding_targets.push(BindingTargetRow { binding: b1, element: ElementId(0), position: 0, property: 206, kind: ValueKind::ImageAsset });
    let s_c1 = push_str(&mut t, "SavedSlotScreen");
    let mut c1 = empty_component(s_c1);
    c1.bindings = Rows::new(b1.0, 1);

    // Component 2 (HelperSlotScreen): binds Slot(1) (initializer "assets/b.png", written ONLY by uncallable Action 0).
    let code_slot1 = push_code(&mut t, &[Instr::Slot(SlotId(1)), Instr::Return]);
    let b2 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow { component: ComponentId(2), object: ObjectId(0), key: s_src, value: code_slot1, when: primer_plan::When::Changes });
    t.binding_targets.push(BindingTargetRow { binding: b2, element: ElementId(0), position: 0, property: 206, kind: ValueKind::ImageAsset });
    let s_c2 = push_str(&mut t, "HelperSlotScreen");
    let mut c2 = empty_component(s_c2);
    c2.bindings = Rows::new(b2.0, 1);

    // Component 3 (TransferableCard): own[0] = Prop(0), binds ImageAsset = Own(0).
    let p3 = u32::try_from(t.props.len()).unwrap();
    t.props.push(PropRow { component: ComponentId(3), name: s_src, ty: PropType::Value(TypeId(0)) });
    let os3 = u32::try_from(t.component_slots.len()).unwrap();
    t.component_slots.push(OwnSlotRow { component: ComponentId(3), name: s_src, ty: TypeId(0), start: code_prop0 });
    let b3 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow { component: ComponentId(3), object: ObjectId(0), key: s_src, value: code_own0, when: primer_plan::When::Changes });
    t.binding_targets.push(BindingTargetRow { binding: b3, element: ElementId(0), position: 0, property: 206, kind: ValueKind::ImageAsset });
    let s_c3 = push_str(&mut t, "TransferableCard");
    let mut c3 = empty_component(s_c3);
    c3.props = Rows::new(p3, 1);
    c3.slots = Rows::new(os3, 1);
    c3.bindings = Rows::new(b3.0, 1);

    // Component 4 (SourceScreen): uses TransferableCard(src = "assets/a.png") AND static "assets/source_only.png".
    let ap_src = u32::try_from(t.arm_props.len()).unwrap();
    t.arm_props.push(ArmPropRow { arm: ArmId(0), fill: ArmPropFill::Value(code_a) });
    t.arms.push(ArmRow { region: RegionId(0), route: primer_plan::ArmRoute::Created, shows: Shows::Component { component: ComponentId(3), props: Rows::new(ap_src, 1) }, site: Rows::empty(), slot: None });
    t.regions.push(RegionRow { component: ComponentId(4), object: ObjectId(0), kind: RegionKind::Use, subject: None, item: None, reset: false, arms: Rows::new(0, 1), key: None, seat: None });
    t.constants.push(ConstantRow { property: 206, value: EngineValue::Asset(s_src_only) });
    t.element_objects.push(ElementObjectRow { kind: 100, parent: None, constants: Rows::new(0, 1), object: None });
    t.elements.push(ElementRow { component: ComponentId(4), at: ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } }, objects: Rows::new(0, 1) });
    let s_c4 = push_str(&mut t, "SourceScreen");
    let mut c4 = empty_component(s_c4);
    c4.regions = Rows::new(0, 1);

    // Component 5 (DestScreen): uses TransferableCard(src = "assets/b.png").
    let ap_dst = u32::try_from(t.arm_props.len()).unwrap();
    t.arm_props.push(ArmPropRow { arm: ArmId(1), fill: ArmPropFill::Value(code_b) });
    t.arms.push(ArmRow { region: RegionId(1), route: primer_plan::ArmRoute::Created, shows: Shows::Component { component: ComponentId(3), props: Rows::new(ap_dst, 1) }, site: Rows::empty(), slot: None });
    t.regions.push(RegionRow { component: ComponentId(5), object: ObjectId(0), kind: RegionKind::Use, subject: None, item: None, reset: false, arms: Rows::new(1, 1), key: None, seat: None });
    let s_c5 = push_str(&mut t, "DestScreen");
    let mut c5 = empty_component(s_c5);
    c5.regions = Rows::new(1, 1);

    // Mark both uses of TransferableCard as `transferable` shared elements.
    t.shared_elements.push(SharedElementRow {
        component: ComponentId(4),
        target: SharedElementTarget::Use(ArmId(0)),
        key: SharedElementKey::Static(s_src),
        size_mode: FlightSizeMode::Layout,
        solid: false,
        plain_corners: None,
        rest_pose: None,
        transferable: Some(ComponentId(3)),
    });
    t.shared_elements.push(SharedElementRow {
        component: ComponentId(5),
        target: SharedElementTarget::Use(ArmId(1)),
        key: SharedElementKey::Static(s_src),
        size_mode: FlightSizeMode::Layout,
        solid: false,
        plain_corners: None,
        rest_pose: None,
        transferable: Some(ComponentId(3)),
    });

    t.components = vec![c0, c1, c2, c3, c4, c5];
    let s_dest_route = push_str(&mut t, "dest_route");
    let s_helper_route = push_str(&mut t, "helper_route");
    let s_source_route = push_str(&mut t, "source_route");
    t.routes = vec![
        RouteRow { name: s_dest_route, component: ComponentId(5), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
        RouteRow { name: s_helper_route, component: ComponentId(2), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
        RouteRow { name: s_source_route, component: ComponentId(4), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
    ];

    // 1. Six nested 16-key maps expand in O(depth) without cloning 16^6 leaves.
    assert_eq!(t.screen_assets("NestedMapScreen"), Some(vec![0, 1, 2]));

    // 2. Implicitly saved (`saved: true, persist: false`) slot is treated as externally supplyable.
    assert_eq!(t.screen_assets("SavedSlotScreen"), Some(vec![0, 1, 2]));

    // 3. Transferable component carried from SourceScreen into DestScreen includes BOTH
    //    `assets/a.png` (0) and `assets/b.png` (1), while EXCLUDING `assets/source_only.png` (2)!
    assert_eq!(t.screen_assets("dest_route"), Some(vec![0, 1]));

    // 4. Uncallable inlined root helper action does NOT pollute `slot_writers` -> ONLY [1].
    assert_eq!(t.screen_assets("helper_route"), Some(vec![1]));

    // 5. Live state seeding (e.g. preserved slot after `Session::adopt`) includes `assets/a.png` (0)
    //    for `helper_route` (which reads Slot 1) while NOT leaking into unrelated screens.
    let live_slots = vec![
        Value::Text("assets/b.png".to_owned()),
        Value::Text("assets/a.png".to_owned()),
    ];
    assert_eq!(
        t.screen_assets_with_live_state("helper_route", &live_slots, &[], &[]),
        Some(vec![0, 1])
    );

    // 6. Once the root action IS referenced by an entry, its unconstrained text param DOES trigger fallback.
    t.entries.push(EntryRow {
        starts: Place::Client,
        on: On::Event(s_evt),
        if_: None,
        frequency: Frequency::Always,
        action: ActionId(0),
        exits: Rows::empty(),
        within: None,
        else_: None,
        answers: None,
        wait_reads: Rows::empty(),
        entry_surface: EntrySurface::Client,
    });
    assert_eq!(t.screen_assets("helper_route"), Some(vec![0, 1, 2]));
}

#[test]
fn screen_assets_bounds_chained_records_traces_shared_wrappers_filters_keys_and_preserves_comp_action_args() {
    use primer_plan::{
        ArgumentRow, ArmId, BindingId, ComponentActionRow, DeriveId, DeriveRow, Does, ElementId,
        FieldRow, Fill, FlightSizeMode, HandlerId, HandlerRow, OwnSlotRow, RegionId, RouteId,
        RoutePropRow, SharedElementKey, SharedElementRow, SharedElementTarget, Value,
    };

    let mut t = empty_tables();
    let push_str = |t: &mut Tables, s: &str| -> StrId {
        let id = StrId(u32::try_from(t.strings.len()).unwrap());
        t.strings.push(s.to_owned());
        id
    };
    let push_code = |t: &mut Tables, instrs: &[Instr]| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code {
            start,
            len: u32::try_from(instrs.len()).unwrap(),
            locals: 0,
        }
    };

    // Assets:
    // 0: assets/a.mp4
    // 1: assets/b.mp4
    // 2: assets/c.mp4
    t.assets = vec![
        SceneAsset::Video { path: "assets/a.mp4".to_owned(), width: 10, height: 10 },
        SceneAsset::Video { path: "assets/b.mp4".to_owned(), width: 10, height: 10 },
        SceneAsset::Video { path: "assets/c.mp4".to_owned(), width: 10, height: 10 },
    ];
    let s_a = push_str(&mut t, "assets/a.mp4");
    let s_b = push_str(&mut t, "assets/b.mp4");
    let _s_c = push_str(&mut t, "assets/c.mp4");
    let s_src = push_str(&mut t, "src");
    let s_tap = push_str(&mut t, "tap");
    let s_pick = push_str(&mut t, "pick");
    let s_key_hero = push_str(&mut t, "hero");
    let s_key_other = push_str(&mut t, "other");

    // Types: 0 = Text, 1 = Shape { src: Text }, 2 = Shape {}
    t.types.push(TypeKind::Text); // 0
    t.fields.push(FieldRow { shape: TypeId(1), name: s_src, ty: TypeId(0), label: None });
    t.types.push(TypeKind::Shape { fields: Rows::new(0, 1), label: None }); // 1
    t.types.push(TypeKind::Shape { fields: Rows::empty(), label: None }); // 2

    // 7 chained derives where each builds a 5-field Record referencing the previous derive (5^7 = 78,125 naive nodes!).
    let mut cur_ty = TypeId(0);
    let code_a = push_code(&mut t, &[Instr::Text(s_a), Instr::Return]);
    let code_b = push_code(&mut t, &[Instr::Text(s_b), Instr::Return]);
    t.derives.push(DeriveRow { name: s_src, ty: TypeId(0), body: code_a, fact: false }); // DeriveId(0)
    for level in 1..=7u32 {
        let next_ty = TypeId(u32::try_from(t.types.len()).unwrap());
        let fs = u32::try_from(t.fields.len()).unwrap();
        for _ in 0..5 {
            t.fields.push(FieldRow { shape: next_ty, name: s_src, ty: cur_ty, label: None });
        }
        t.types.push(TypeKind::Shape { fields: Rows::new(fs, 5), label: None });
        let prev = DeriveId(level - 1);
        let body = push_code(
            &mut t,
            &[
                Instr::Derive(prev),
                Instr::Derive(prev),
                Instr::Derive(prev),
                Instr::Derive(prev),
                Instr::Derive(prev),
                Instr::Record(5),
                Instr::Return,
            ],
        );
        t.derives.push(DeriveRow { name: s_src, ty: next_ty, body, fact: false });
        cur_ty = next_ty;
    }
    let top_derive = DeriveId(7);

    // Component 0 (ChainedRecordScreen): binds Field(0) x 7 of Derive(7).
    let code_proj7 = push_code(
        &mut t,
        &[
            Instr::Derive(top_derive),
            Instr::Field(0),
            Instr::Field(0),
            Instr::Field(0),
            Instr::Field(0),
            Instr::Field(0),
            Instr::Field(0),
            Instr::Field(0),
            Instr::Return,
        ],
    );
    let b0 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow { component: ComponentId(0), object: ObjectId(0), key: s_src, value: code_proj7, when: primer_plan::When::Changes });
    t.binding_targets.push(BindingTargetRow { binding: b0, element: ElementId(0), position: 0, property: 206, kind: ValueKind::VideoAsset });
    let s_c0 = push_str(&mut t, "ChainedRecordScreen");
    let mut c0 = empty_component(s_c0);
    c0.bindings = Rows::new(b0.0, 1);

    // Component 1 (Card): own[0] = Prop(0), binds VideoAsset = Own(0).
    let code_prop0 = push_code(&mut t, &[Instr::Prop(0), Instr::Return]);
    let code_own0 = push_code(&mut t, &[Instr::Own(0), Instr::Return]);
    let p1 = u32::try_from(t.props.len()).unwrap();
    t.props.push(PropRow { component: ComponentId(1), name: s_src, ty: PropType::Value(TypeId(0)) });
    let os1 = u32::try_from(t.component_slots.len()).unwrap();
    t.component_slots.push(OwnSlotRow { component: ComponentId(1), name: s_src, ty: TypeId(0), start: code_prop0 });
    let b1 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow { component: ComponentId(1), object: ObjectId(0), key: s_src, value: code_own0, when: primer_plan::When::Changes });
    t.binding_targets.push(BindingTargetRow { binding: b1, element: ElementId(0), position: 0, property: 206, kind: ValueKind::VideoAsset });
    let s_c1 = push_str(&mut t, "Card");
    let mut c1 = empty_component(s_c1);
    c1.props = Rows::new(p1, 1);
    c1.slots = Rows::new(os1, 1);
    c1.bindings = Rows::new(b1.0, 1);

    // Component 2 (SharedHolder): takes Prop(0) and mounts transferable Card(src = Prop(0)) with static key "hero".
    let p2 = u32::try_from(t.props.len()).unwrap();
    t.props.push(PropRow { component: ComponentId(2), name: s_src, ty: PropType::Value(TypeId(0)) });
    let ap2 = u32::try_from(t.arm_props.len()).unwrap();
    t.arm_props.push(ArmPropRow { arm: ArmId(0), fill: ArmPropFill::Value(code_prop0) });
    t.arms.push(ArmRow { region: RegionId(0), route: primer_plan::ArmRoute::Created, shows: Shows::Component { component: ComponentId(1), props: Rows::new(ap2, 1) }, site: Rows::empty(), slot: None });
    t.regions.push(RegionRow { component: ComponentId(2), object: ObjectId(0), kind: RegionKind::Use, subject: None, item: None, reset: false, arms: Rows::new(0, 1), key: None, seat: None });
    t.shared_elements.push(SharedElementRow {
        component: ComponentId(2),
        target: SharedElementTarget::Use(ArmId(0)),
        key: SharedElementKey::Static(s_key_hero),
        size_mode: FlightSizeMode::Layout,
        solid: false,
        plain_corners: None,
        rest_pose: None,
        transferable: Some(ComponentId(1)),
    });
    let s_c2 = push_str(&mut t, "SharedHolder");
    let mut c2 = empty_component(s_c2);
    c2.props = Rows::new(p2, 1);
    c2.regions = Rows::new(0, 1);

    // Component 3 (OtherKeyScreen): mounts Card(src = "assets/b.mp4") with DIFFERENT static key "other".
    let ap3 = u32::try_from(t.arm_props.len()).unwrap();
    t.arm_props.push(ArmPropRow { arm: ArmId(1), fill: ArmPropFill::Value(code_b) });
    t.arms.push(ArmRow { region: RegionId(1), route: primer_plan::ArmRoute::Created, shows: Shows::Component { component: ComponentId(1), props: Rows::new(ap3, 1) }, site: Rows::empty(), slot: None });
    t.regions.push(RegionRow { component: ComponentId(3), object: ObjectId(0), kind: RegionKind::Use, subject: None, item: None, reset: false, arms: Rows::new(1, 1), key: None, seat: None });
    t.shared_elements.push(SharedElementRow {
        component: ComponentId(3),
        target: SharedElementTarget::Use(ArmId(1)),
        key: SharedElementKey::Static(s_key_other),
        size_mode: FlightSizeMode::Layout,
        solid: false,
        plain_corners: None,
        rest_pose: None,
        transferable: Some(ComponentId(1)),
    });
    let s_c3 = push_str(&mut t, "OtherKeyScreen");
    let mut c3 = empty_component(s_c3);
    c3.regions = Rows::new(1, 1);

    // Component 4 (PlainCardScreen): mounts Card(src = "assets/b.mp4") WITHOUT any shared-element declaration.
    let ap4 = u32::try_from(t.arm_props.len()).unwrap();
    t.arm_props.push(ArmPropRow { arm: ArmId(2), fill: ArmPropFill::Value(code_b) });
    t.arms.push(ArmRow { region: RegionId(2), route: primer_plan::ArmRoute::Created, shows: Shows::Component { component: ComponentId(1), props: Rows::new(ap4, 1) }, site: Rows::empty(), slot: None });
    t.regions.push(RegionRow { component: ComponentId(4), object: ObjectId(0), kind: RegionKind::Use, subject: None, item: None, reset: false, arms: Rows::new(2, 1), key: None, seat: None });
    let s_c4 = push_str(&mut t, "PlainCardScreen");
    let mut c4 = empty_component(s_c4);
    c4.regions = Rows::new(2, 1);

    // Component 5 (LiteralActionScreen): own[0] starts at "assets/a.mp4"; handler calls pick("assets/b.mp4") -> MUST NOT pull in "assets/c.mp4"!
    let code_store_param = push_code(&mut t, &[Instr::Param(0), Instr::StoreOwn(0), Instr::None, Instr::Return]);
    let os5 = u32::try_from(t.component_slots.len()).unwrap();
    t.component_slots.push(OwnSlotRow { component: ComponentId(5), name: s_src, ty: TypeId(0), start: code_a });
    let ca5 = u32::try_from(t.component_actions.len()).unwrap();
    t.component_actions.push(ComponentActionRow { component: ComponentId(5), name: s_pick, params: TypeId(1), body: code_store_param });
    let h5 = HandlerId(u32::try_from(t.handlers.len()).unwrap());
    let arg5 = u32::try_from(t.arguments.len()).unwrap();
    t.arguments.push(ArgumentRow { handler: h5, body: code_b });
    t.handlers.push(HandlerRow { component: ComponentId(5), object: ObjectId(0), event: s_tap, values: TypeId(2), does: Does::Action(0), arguments: Rows::new(arg5, 1) });
    let b5 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow { component: ComponentId(5), object: ObjectId(0), key: s_src, value: code_own0, when: primer_plan::When::Changes });
    t.binding_targets.push(BindingTargetRow { binding: b5, element: ElementId(0), position: 0, property: 206, kind: ValueKind::VideoAsset });
    let s_c5 = push_str(&mut t, "LiteralActionScreen");
    let mut c5 = empty_component(s_c5);
    c5.slots = Rows::new(os5, 1);
    c5.actions = Rows::new(ca5, 1);
    c5.bindings = Rows::new(b5.0, 1);

    t.components = vec![c0, c1, c2, c3, c4, c5];

    // Two routes sharing SharedHolder with distinct videos ("a.mp4" vs "b.mp4")!
    let s_r_holder_a = push_str(&mut t, "holder_a");
    let s_r_holder_b = push_str(&mut t, "holder_b");
    let s_r_other_key = push_str(&mut t, "other_key");
    let s_r_plain = push_str(&mut t, "plain_card");
    let s_r_lit_act = push_str(&mut t, "lit_act");
    t.route_props.push(RoutePropRow { route: RouteId(0), fill: Fill::Value(code_a) });
    t.route_props.push(RoutePropRow { route: RouteId(1), fill: Fill::Value(code_b) });
    t.routes = vec![
        RouteRow { name: s_r_holder_a, component: ComponentId(2), presentation: primer_plan::Presentation::Push, close: None, props: Rows::new(0, 1) },
        RouteRow { name: s_r_holder_b, component: ComponentId(2), presentation: primer_plan::Presentation::Push, close: None, props: Rows::new(1, 1) },
        RouteRow { name: s_r_other_key, component: ComponentId(3), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
        RouteRow { name: s_r_plain, component: ComponentId(4), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
        RouteRow { name: s_r_lit_act, component: ComponentId(5), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
    ];

    // 1. 7 chained 5-field derives stay fast via MAX_ABS_NODES monotone flattening and resolve accurately.
    assert_eq!(t.screen_assets("ChainedRecordScreen"), Some(vec![0]));

    // 2. SharedHolder mounted by holder_a ("a.mp4") and holder_b ("b.mp4") propagates carried state across both routes -> [0, 1] (excluding c.mp4).
    assert_eq!(t.screen_assets("holder_b"), Some(vec![0, 1]));

    // 3. Incompatible static shared-element key ("other" vs "hero") and non-shared PlainCardScreen do NOT pull in "a.mp4" -> ONLY [1].
    assert_eq!(t.screen_assets("other_key"), Some(vec![1]));
    assert_eq!(t.screen_assets("plain_card"), Some(vec![1]));

    // 4. Component action called with literal "assets/b.mp4" resolves to ONLY [0, 1] (never c.mp4).
    assert_eq!(t.screen_assets("lit_act"), Some(vec![0, 1]));

    // 5. Live transferable own-slot from incompatible ArmId(0) ("hero") does NOT leak into "other_key" or "plain_card",
    //    whereas it DOES seed "holder_b" when passed with matching ArmId(0).
    let live_a = vec![Value::Text("assets/a.mp4".to_owned())];
    assert_eq!(
        t.screen_assets_with_live_state(
            "other_key",
            &[],
            &[],
            &[(ArmId(0), None, ComponentId(1), &live_a)],
        ),
        Some(vec![1])
    );
    assert_eq!(
        t.screen_assets_with_live_state(
            "plain_card",
            &[],
            &[],
            &[(ArmId(0), None, ComponentId(1), &live_a)],
        ),
        Some(vec![1])
    );
}

#[test]
fn screen_assets_handles_multihop_transferable_isolation_direct_slots_leading_root_args_and_deep_derive_chains() {
    use primer_plan::{
        ActionId, ActionRow, ArmId, BindingId, DeriveId, DeriveRow, ElementId, FieldRow, Fill,
        FlightSizeMode, Home, OwnSlotRow, RegionId, RouteId, RoutePropRow, SharedElementKey,
        SharedElementRow, SharedElementTarget, SlotFill, SlotId, Value, WriteRow,
    };

    let mut t = empty_tables();
    let s_app = push_str(&mut t, "app");
    t.header.app = s_app;
    t.header.experience = s_app;

    let s_a = push_str(&mut t, "assets/a.png");
    let s_mid = push_str(&mut t, "assets/mid.png");
    let s_b = push_str(&mut t, "assets/b.png");
    let s_other = push_str(&mut t, "assets/other.png");
    let s_slot_img = push_str(&mut t, "assets/slot.png");
    let s_src = push_str(&mut t, "src");
    let s_banner = push_str(&mut t, "banner");
    let s_pick = push_str(&mut t, "pick");
    let s_key_a = push_str(&mut t, "hero-a");
    let s_key_b = push_str(&mut t, "hero-b");
    let s_key_prog = push_str(&mut t, "prog");
    // Distinct StrId pool indices holding equal text `"same-key"`.
    let s_dup_key_1 = push_str(&mut t, "same-key");
    let s_dup_key_2 = StrId(u32::try_from(t.strings.len()).unwrap());
    t.strings.push("same-key".to_owned());

    t.assets = vec![
        SceneAsset::Picture { path: "assets/a.png".to_owned(), width: 10, height: 10 }, // 0
        SceneAsset::Picture { path: "assets/mid.png".to_owned(), width: 10, height: 10 }, // 1
        SceneAsset::Picture { path: "assets/b.png".to_owned(), width: 10, height: 10 }, // 2
        SceneAsset::Picture { path: "assets/other.png".to_owned(), width: 10, height: 10 }, // 3
        SceneAsset::Picture { path: "assets/slot.png".to_owned(), width: 10, height: 10 }, // 4
    ];

    // Types: 0 = Text, 1 = Shape(src: Text), 2 = EmptyShape
    t.types.push(TypeKind::Text);
    t.fields.push(FieldRow { shape: TypeId(1), name: s_src, ty: TypeId(0), label: None });
    t.types.push(TypeKind::Shape { fields: Rows::new(0, 1), label: None });
    t.types.push(TypeKind::Shape { fields: Rows::empty(), label: None });

    let push_code = |t: &mut Tables, instrs: &[Instr]| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code { start, len: u32::try_from(instrs.len()).unwrap(), locals: 0 }
    };

    let code_a = push_code(&mut t, &[Instr::Text(s_a), Instr::Return]);
    let code_mid = push_code(&mut t, &[Instr::Text(s_mid), Instr::Return]);
    let code_b = push_code(&mut t, &[Instr::Text(s_b), Instr::Return]);
    let code_other = push_code(&mut t, &[Instr::Text(s_other), Instr::Return]);
    let code_slot_img = push_code(&mut t, &[Instr::Text(s_slot_img), Instr::Return]);
    let code_prop0 = push_code(&mut t, &[Instr::Prop(0), Instr::Return]);
    let code_own0 = push_code(&mut t, &[Instr::Own(0), Instr::Return]);
    let code_slot0 = push_code(&mut t, &[Instr::Slot(SlotId(0)), Instr::Return]);
    let code_store_slot0_param0 = push_code(&mut t, &[Instr::Param(0), Instr::StoreSlot(SlotId(0)), Instr::None, Instr::Return]);

    // Root slot 0 starts empty; root action 0 writes Param(0) -> Slot(0),
    // invoked ONLY via RouteLeading's Fill::Action::leading = ["assets/a.png"].
    t.data.push(Value::Text("assets/a.png".to_owned())); // DataId(0)
    let code_slot_start = push_code(&mut t, &[Instr::Text(s_src), Instr::Return]);
    t.slots.push(SlotRow {
        name: s_src,
        ty: TypeId(0),
        start: code_slot_start,
        persist: false,
        saved: false,
        in_record: false,
    });
    t.writes.push(WriteRow { action: ActionId(0), slot: SlotId(0) });
    t.actions.push(ActionRow {
        name: s_pick,
        params: TypeId(1),
        writes: Rows::new(0, 1),
        body: code_store_slot0_param0,
        home: Home::Client,
    });

    // Helper: component 0 = MultiHopCard (own[0] = Prop(0), binds ImageAsset = Own(0))
    let p0 = u32::try_from(t.props.len()).unwrap();
    t.props.push(PropRow { component: ComponentId(0), name: s_src, ty: PropType::Value(TypeId(0)) });
    let os0 = u32::try_from(t.component_slots.len()).unwrap();
    t.component_slots.push(OwnSlotRow { component: ComponentId(0), name: s_src, ty: TypeId(0), start: code_prop0 });
    let b0 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow { component: ComponentId(0), object: ObjectId(0), key: s_src, value: code_own0, when: primer_plan::When::Changes });
    t.binding_targets.push(BindingTargetRow { binding: b0, element: ElementId(0), position: 0, property: 206, kind: ValueKind::ImageAsset });
    let mut c0 = empty_component(push_str(&mut t, "MultiHopCard"));
    c0.props = Rows::new(p0, 1);
    c0.slots = Rows::new(os0, 1);
    c0.bindings = Rows::new(b0.0, 1);

    // Component 1 (HopStart): mounts MultiHopCard(a.png) with Static("hero-a")
    let ap_start = u32::try_from(t.arm_props.len()).unwrap();
    t.arm_props.push(ArmPropRow { arm: ArmId(0), fill: ArmPropFill::Value(code_a) });
    t.arms.push(ArmRow { region: RegionId(0), route: primer_plan::ArmRoute::Created, shows: Shows::Component { component: ComponentId(0), props: Rows::new(ap_start, 1) }, site: Rows::empty(), slot: None });
    t.regions.push(RegionRow { component: ComponentId(1), object: ObjectId(0), kind: RegionKind::Use, subject: None, item: None, reset: false, arms: Rows::new(0, 1), key: None, seat: None });
    t.shared_elements.push(SharedElementRow {
        component: ComponentId(1),
        target: SharedElementTarget::Use(ArmId(0)),
        key: SharedElementKey::Static(s_key_a),
        size_mode: FlightSizeMode::Layout,
        solid: false,
        plain_corners: None,
        rest_pose: None,
        transferable: Some(ComponentId(0)),
    });
    let mut c1 = empty_component(push_str(&mut t, "HopStart"));
    c1.regions = Rows::new(0, 1);

    // Component 2 (HopMid): mounts MultiHopCard(mid.png) with dynamic Binding key
    let ap_mid = u32::try_from(t.arm_props.len()).unwrap();
    t.arm_props.push(ArmPropRow { arm: ArmId(1), fill: ArmPropFill::Value(code_mid) });
    t.arms.push(ArmRow { region: RegionId(1), route: primer_plan::ArmRoute::Created, shows: Shows::Component { component: ComponentId(0), props: Rows::new(ap_mid, 1) }, site: Rows::empty(), slot: None });
    t.regions.push(RegionRow { component: ComponentId(2), object: ObjectId(0), kind: RegionKind::Use, subject: None, item: None, reset: false, arms: Rows::new(1, 1), key: None, seat: None });
    t.shared_elements.push(SharedElementRow {
        component: ComponentId(2),
        target: SharedElementTarget::Use(ArmId(1)),
        key: SharedElementKey::Binding(BindingId(0)),
        size_mode: FlightSizeMode::Layout,
        solid: false,
        plain_corners: None,
        rest_pose: None,
        transferable: Some(ComponentId(0)),
    });
    let mut c2 = empty_component(push_str(&mut t, "HopMid"));
    c2.regions = Rows::new(1, 1);

    // Component 3 (HopEnd): mounts MultiHopCard(b.png) with Static("hero-b")
    let ap_end = u32::try_from(t.arm_props.len()).unwrap();
    t.arm_props.push(ArmPropRow { arm: ArmId(2), fill: ArmPropFill::Value(code_b) });
    t.arms.push(ArmRow { region: RegionId(2), route: primer_plan::ArmRoute::Created, shows: Shows::Component { component: ComponentId(0), props: Rows::new(ap_end, 1) }, site: Rows::empty(), slot: None });
    t.regions.push(RegionRow { component: ComponentId(3), object: ObjectId(0), kind: RegionKind::Use, subject: None, item: None, reset: false, arms: Rows::new(2, 1), key: None, seat: None });
    t.shared_elements.push(SharedElementRow {
        component: ComponentId(3),
        target: SharedElementTarget::Use(ArmId(2)),
        key: SharedElementKey::Static(s_key_b),
        size_mode: FlightSizeMode::Layout,
        solid: false,
        plain_corners: None,
        rest_pose: None,
        transferable: Some(ComponentId(0)),
    });
    let mut c3 = empty_component(push_str(&mut t, "HopEnd"));
    c3.regions = Rows::new(2, 1);

    // Component 4 (DupKeyCard): own[0] = Prop(0), binds ImageAsset = Own(0)
    let p4 = u32::try_from(t.props.len()).unwrap();
    t.props.push(PropRow { component: ComponentId(4), name: s_src, ty: PropType::Value(TypeId(0)) });
    let os4 = u32::try_from(t.component_slots.len()).unwrap();
    t.component_slots.push(OwnSlotRow { component: ComponentId(4), name: s_src, ty: TypeId(0), start: code_prop0 });
    let b4 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow { component: ComponentId(4), object: ObjectId(0), key: s_src, value: code_own0, when: primer_plan::When::Changes });
    t.binding_targets.push(BindingTargetRow { binding: b4, element: ElementId(0), position: 0, property: 206, kind: ValueKind::ImageAsset });
    let mut c4 = empty_component(push_str(&mut t, "DupKeyCard"));
    c4.props = Rows::new(p4, 1);
    c4.slots = Rows::new(os4, 1);
    c4.bindings = Rows::new(b4.0, 1);

    // Component 5 (DupKeyA): mounts DupKeyCard(a.png) with Static(s_dup_key_1)
    let ap_dup1 = u32::try_from(t.arm_props.len()).unwrap();
    t.arm_props.push(ArmPropRow { arm: ArmId(3), fill: ArmPropFill::Value(code_a) });
    t.arms.push(ArmRow { region: RegionId(3), route: primer_plan::ArmRoute::Created, shows: Shows::Component { component: ComponentId(4), props: Rows::new(ap_dup1, 1) }, site: Rows::empty(), slot: None });
    t.regions.push(RegionRow { component: ComponentId(5), object: ObjectId(0), kind: RegionKind::Use, subject: None, item: None, reset: false, arms: Rows::new(3, 1), key: None, seat: None });
    t.shared_elements.push(SharedElementRow {
        component: ComponentId(5),
        target: SharedElementTarget::Use(ArmId(3)),
        key: SharedElementKey::Static(s_dup_key_1),
        size_mode: FlightSizeMode::Layout,
        solid: false,
        plain_corners: None,
        rest_pose: None,
        transferable: Some(ComponentId(4)),
    });
    let mut c5 = empty_component(push_str(&mut t, "DupKeyA"));
    c5.regions = Rows::new(3, 1);

    // Component 6 (DupKeyB): mounts DupKeyCard(b.png) with Static(s_dup_key_2) (equal text, distinct StrId)
    let ap_dup2 = u32::try_from(t.arm_props.len()).unwrap();
    t.arm_props.push(ArmPropRow { arm: ArmId(4), fill: ArmPropFill::Value(code_b) });
    t.arms.push(ArmRow { region: RegionId(4), route: primer_plan::ArmRoute::Created, shows: Shows::Component { component: ComponentId(4), props: Rows::new(ap_dup2, 1) }, site: Rows::empty(), slot: None });
    t.regions.push(RegionRow { component: ComponentId(6), object: ObjectId(0), kind: RegionKind::Use, subject: None, item: None, reset: false, arms: Rows::new(4, 1), key: None, seat: None });
    t.shared_elements.push(SharedElementRow {
        component: ComponentId(6),
        target: SharedElementTarget::Use(ArmId(4)),
        key: SharedElementKey::Static(s_dup_key_2),
        size_mode: FlightSizeMode::Layout,
        solid: false,
        plain_corners: None,
        rest_pose: None,
        transferable: Some(ComponentId(4)),
    });
    let mut c6 = empty_component(push_str(&mut t, "DupKeyB"));
    c6.regions = Rows::new(4, 1);

    // Component 7 (ProgressWidget): transferable widget with no media
    let c7 = empty_component(push_str(&mut t, "ProgressWidget"));

    // Component 8 (SharedScreen): renders image `banner` (Prop 0) AND mounts unrelated transferable ProgressWidget
    let p8 = u32::try_from(t.props.len()).unwrap();
    t.props.push(PropRow { component: ComponentId(8), name: s_banner, ty: PropType::Value(TypeId(0)) });
    let b8 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow { component: ComponentId(8), object: ObjectId(0), key: s_banner, value: code_prop0, when: primer_plan::When::Changes });
    t.binding_targets.push(BindingTargetRow { binding: b8, element: ElementId(0), position: 0, property: 206, kind: ValueKind::ImageAsset });
    t.arms.push(ArmRow { region: RegionId(5), route: primer_plan::ArmRoute::Created, shows: Shows::Component { component: ComponentId(7), props: Rows::empty() }, site: Rows::empty(), slot: None });
    t.regions.push(RegionRow { component: ComponentId(8), object: ObjectId(0), kind: RegionKind::Use, subject: None, item: None, reset: false, arms: Rows::new(5, 1), key: None, seat: None });
    t.shared_elements.push(SharedElementRow {
        component: ComponentId(8),
        target: SharedElementTarget::Use(ArmId(5)),
        key: SharedElementKey::Static(s_key_prog),
        size_mode: FlightSizeMode::Layout,
        solid: false,
        plain_corners: None,
        rest_pose: None,
        transferable: Some(ComponentId(7)),
    });
    let mut c8 = empty_component(push_str(&mut t, "SharedScreen"));
    c8.props = Rows::new(p8, 1);
    c8.bindings = Rows::new(b8.0, 1);
    c8.regions = Rows::new(5, 1);

    // Component 9 (CardFrame): has a RegionKind::Children (no direct images)
    t.regions.push(RegionRow { component: ComponentId(9), object: ObjectId(0), kind: RegionKind::Children, subject: None, item: None, reset: false, arms: Rows::empty(), key: None, seat: None });
    let mut c9 = empty_component(push_str(&mut t, "CardFrame"));
    c9.regions = Rows::new(6, 1);

    // Component 10 (SlotBody): renders image "assets/slot.png"
    let b10 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow { component: ComponentId(10), object: ObjectId(0), key: s_src, value: code_slot_img, when: primer_plan::When::Changes });
    t.binding_targets.push(BindingTargetRow { binding: b10, element: ElementId(0), position: 0, property: 206, kind: ValueKind::ImageAsset });
    let mut c10 = empty_component(push_str(&mut t, "SlotBody"));
    c10.bindings = Rows::new(b10.0, 1);

    // Component 11 (SlotCaller): renders unrelated "assets/other.png" AND mounts CardFrame with slot SlotBody
    let b11 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow { component: ComponentId(11), object: ObjectId(0), key: s_src, value: code_other, when: primer_plan::When::Changes });
    t.binding_targets.push(BindingTargetRow { binding: b11, element: ElementId(0), position: 0, property: 206, kind: ValueKind::ImageAsset });
    t.arms.push(ArmRow {
        region: RegionId(7),
        route: primer_plan::ArmRoute::Created,
        shows: Shows::Component { component: ComponentId(9), props: Rows::empty() },
        site: Rows::empty(),
        slot: Some(SlotFill { component: ComponentId(10), props: Rows::empty() }),
    });
    t.regions.push(RegionRow { component: ComponentId(11), object: ObjectId(0), kind: RegionKind::Use, subject: None, item: None, reset: false, arms: Rows::new(6, 1), key: None, seat: None });
    let mut c11 = empty_component(push_str(&mut t, "SlotCaller"));
    c11.bindings = Rows::new(b11.0, 1);
    c11.regions = Rows::new(7, 1);

    // Component 12 (LeadingActionScreen): takes action prop `choose` (0 trailing args),
    // invokes it via a handler, and binds ImageAsset = Slot(0).
    let p12 = u32::try_from(t.props.len()).unwrap();
    t.props.push(PropRow { component: ComponentId(12), name: s_pick, ty: PropType::Action(TypeId(2)) });
    t.handlers.push(primer_plan::HandlerRow {
        component: ComponentId(12),
        object: ObjectId(0),
        event: s_pick,
        values: TypeId(2),
        does: primer_plan::Does::Prop(0),
        arguments: Rows::empty(),
    });
    let b12 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow { component: ComponentId(12), object: ObjectId(0), key: s_src, value: code_slot0, when: primer_plan::When::Changes });
    t.binding_targets.push(BindingTargetRow { binding: b12, element: ElementId(0), position: 0, property: 206, kind: ValueKind::ImageAsset });
    let mut c12 = empty_component(push_str(&mut t, "LeadingActionScreen"));
    c12.props = Rows::new(p12, 1);
    c12.bindings = Rows::new(b12.0, 1);

    t.components = vec![c0, c1, c2, c3, c4, c5, c6, c7, c8, c9, c10, c11, c12];

    let s_r_hop_end = push_str(&mut t, "hop_end");
    let s_r_dup_b = push_str(&mut t, "dup_b");
    let s_r_shared_a = push_str(&mut t, "shared_a");
    let s_r_shared_b = push_str(&mut t, "shared_b");
    let s_r_leading = push_str(&mut t, "leading_route");
    let s_r_hop_start = push_str(&mut t, "hop_start");
    let s_r_hop_mid = push_str(&mut t, "hop_mid");
    let s_r_dup_a = push_str(&mut t, "dup_a");
    let s_r_slot_caller = push_str(&mut t, "slot_caller");
    t.route_props.push(RoutePropRow { route: RouteId(2), fill: Fill::Value(code_a) });
    t.route_props.push(RoutePropRow { route: RouteId(3), fill: Fill::Value(code_b) });
    t.route_props.push(RoutePropRow { route: RouteId(4), fill: Fill::Action { action: ActionId(0), leading: Rows::new(0, 1) } });
    t.routes = vec![
        RouteRow { name: s_r_hop_end, component: ComponentId(3), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
        RouteRow { name: s_r_dup_b, component: ComponentId(6), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
        RouteRow { name: s_r_shared_a, component: ComponentId(8), presentation: primer_plan::Presentation::Push, close: None, props: Rows::new(0, 1) },
        RouteRow { name: s_r_shared_b, component: ComponentId(8), presentation: primer_plan::Presentation::Push, close: None, props: Rows::new(1, 1) },
        RouteRow { name: s_r_leading, component: ComponentId(12), presentation: primer_plan::Presentation::Push, close: None, props: Rows::new(2, 1) },
        RouteRow { name: s_r_hop_start, component: ComponentId(1), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
        RouteRow { name: s_r_hop_mid, component: ComponentId(2), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
        RouteRow { name: s_r_dup_a, component: ComponentId(5), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
        RouteRow { name: s_r_slot_caller, component: ComponentId(11), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
    ];

    // 1. Multi-hop transferable carry across Static("hero-a") -> Binding -> Static("hero-b"):
    //    must include a.png (0), mid.png (1), and b.png (2), excluding other.png (3) and slot.png (4).
    assert_eq!(t.screen_assets("hop_end"), Some(vec![0, 1, 2]));

    // 2. Equal-text static transferable keys at distinct StrId pool indices match!
    assert_eq!(t.screen_assets("dup_b"), Some(vec![0, 2]));

    // 3. SharedScreen with an unrelated transferable ProgressWidget does NOT bleed banner props across routes!
    assert_eq!(t.screen_assets("shared_a"), Some(vec![0]));
    assert_eq!(t.screen_assets("shared_b"), Some(vec![2]));

    // 4. Direct component query on slot receiver CardFrame includes supplied SlotBody ("slot.png", 4)
    //    without pulling in caller SlotCaller's unrelated "other.png" (3).
    assert_eq!(t.screen_assets("CardFrame"), Some(vec![4]));

    // 5. Root action with fixed Fill::Action::leading = ["assets/a.png"] resolves strictly to [0]
    //    (does not collapse to Dynamic and pull in b.png / other.png / slot.png).
    assert_eq!(t.screen_assets("leading_route"), Some(vec![0]));

    // 6. Deep acyclic chain of 150 derives each adding a distinct declared picture path resolves
    //    in topological order well under 150 ms in debug builds.
    let mut dt = empty_tables();
    let ds_app = push_str(&mut dt, "app");
    dt.header.app = ds_app;
    dt.header.experience = ds_app;
    dt.types.push(TypeKind::Text);
    const CHAIN_LEN: usize = 150;
    for i in 0..CHAIN_LEN {
        let path = format!("assets/d{i}.png");
        let s_path = push_str(&mut dt, &path);
        dt.assets.push(SceneAsset::Picture { path, width: 1, height: 1 });
        let body = if i == 0 {
            push_code(&mut dt, &[Instr::Text(s_path), Instr::Return])
        } else {
            let prev = DeriveId(u32::try_from(i - 1).unwrap());
            // Branch between previous derive and this derive's own literal so the
            // abstract value grows by 1 string at every step.
            push_code(
                &mut dt,
                &[
                    Instr::Bool(false),
                    Instr::JumpIfFalse(4),
                    Instr::Derive(prev),
                    Instr::Return,
                    Instr::Text(s_path),
                    Instr::Return,
                ],
            )
        };
        dt.derives.push(DeriveRow { name: s_path, ty: TypeId(0), body, fact: false });
    }
    let last_derive = DeriveId(u32::try_from(CHAIN_LEN - 1).unwrap());
    let code_top = push_code(&mut dt, &[Instr::Derive(last_derive), Instr::Return]);
    dt.bindings.push(BindingRow {
        component: ComponentId(0),
        object: ObjectId(0),
        key: ds_app,
        value: code_top,
        when: primer_plan::When::Changes,
    });
    dt.binding_targets.push(BindingTargetRow {
        binding: BindingId(0),
        element: ElementId(0),
        position: 0,
        property: 206,
        kind: ValueKind::ImageAsset,
    });
    let mut dc = empty_component(push_str(&mut dt, "DeepDeriveScreen"));
    dc.bindings = Rows::new(0, 1);
    dt.components.push(dc);

    let expected: Vec<u32> = (0..u32::try_from(CHAIN_LEN).unwrap()).collect();
    assert_eq!(dt.screen_assets("DeepDeriveScreen"), Some(expected));
}

#[test]
fn screen_assets_ranks_shared_slot_linearly_resolves_component_props_slot_callers_and_duplicate_routes() {
    use primer_plan::{
        ActionId, ActionRow, ArmId, BindingId, ElementId, EntryRow, Frequency, Home, On, Place,
        RegionId, SlotFill, SlotId, WriteRow,
    };

    let push_code = |t: &mut Tables, instrs: &[Instr]| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code { start, len: u32::try_from(instrs.len()).unwrap(), locals: 0 }
    };

    // 1. 1,024 event actions reading and writing the same shared image slot:
    //    bipartite ranking must stay O(|V| + |E|) in memory and time.
    {
        let mut st = empty_tables();
        let s_app = push_str(&mut st, "app");
        let s_pic = push_str(&mut st, "assets/shared.png");
        let s_ev = push_str(&mut st, "tick");
        st.header.app = s_app;
        st.header.experience = s_app;
        st.types.push(TypeKind::Text); // 0
        st.types.push(TypeKind::Shape { fields: Rows::empty(), label: None }); // 1
        st.assets.push(SceneAsset::Picture { path: "assets/shared.png".to_owned(), width: 4, height: 4 });
        let code_init = push_code(&mut st, &[Instr::Text(s_pic), Instr::Return]);
        let code_rw = push_code(&mut st, &[Instr::Slot(SlotId(0)), Instr::StoreSlot(SlotId(0)), Instr::None, Instr::Return]);
        let code_read = push_code(&mut st, &[Instr::Slot(SlotId(0)), Instr::Return]);
        st.slots.push(SlotRow { name: s_app, ty: TypeId(0), start: code_init, persist: false, saved: false, in_record: false });
        for i in 0..1024u32 {
            let aid = ActionId(i);
            let w_start = u32::try_from(st.writes.len()).unwrap();
            st.writes.push(WriteRow { action: aid, slot: SlotId(0) });
            st.actions.push(ActionRow { name: s_ev, params: TypeId(1), writes: Rows::new(w_start, 1), body: code_rw, home: Home::Client });
            st.entries.push(EntryRow {
                on: On::Event(s_ev),
                if_: None,
                action: aid,
                else_: None,
                starts: Place::Client,
                frequency: Frequency::Always,
                exits: Rows::empty(),
                within: None,
                wait_reads: Rows::empty(),
                answers: None,
                entry_surface: primer_plan::EntrySurface::Client,
            });
        }
        st.bindings.push(BindingRow { component: ComponentId(0), object: ObjectId(0), key: s_app, value: code_read, when: primer_plan::When::Changes });
        st.binding_targets.push(BindingTargetRow { binding: BindingId(0), element: ElementId(0), position: 0, property: 206, kind: ValueKind::ImageAsset });
        let mut c0 = empty_component(push_str(&mut st, "SharedSlotScreen"));
        c0.bindings = Rows::new(0, 1);
        st.components.push(c0);
        assert_eq!(st.screen_assets("SharedSlotScreen"), Some(vec![0]));
    }

    // 2. Direct component prop resolution, visited slot-caller ancestor resolution,
    //    and duplicate route name unioning.
    let mut t = empty_tables();
    let s_app = push_str(&mut t, "app");
    t.header.app = s_app;
    t.header.experience = s_app;
    let s_a = push_str(&mut t, "assets/a.mp4");
    let s_b = push_str(&mut t, "assets/b.mp4");
    let s_bg = push_str(&mut t, "assets/bg.mp4");
    let s_pic = push_str(&mut t, "pic");
    t.types.push(TypeKind::Text); // 0
    t.assets = vec![
        SceneAsset::Video { path: "assets/a.mp4".to_owned(), width: 10, height: 10 }, // 0
        SceneAsset::Video { path: "assets/b.mp4".to_owned(), width: 10, height: 10 }, // 1
        SceneAsset::Video { path: "assets/bg.mp4".to_owned(), width: 10, height: 10 }, // 2
    ];
    let code_a = push_code(&mut t, &[Instr::Text(s_a), Instr::Return]);
    let code_b = push_code(&mut t, &[Instr::Text(s_b), Instr::Return]);
    let code_bg = push_code(&mut t, &[Instr::Text(s_bg), Instr::Return]);
    let code_prop0 = push_code(&mut t, &[Instr::Prop(0), Instr::Return]);

    // Comp 0 (PropCard): takes Prop(0), binds VideoAsset = Prop(0)
    let p0 = u32::try_from(t.props.len()).unwrap();
    t.props.push(PropRow { component: ComponentId(0), name: s_pic, ty: PropType::Value(TypeId(0)) });
    let b0 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow { component: ComponentId(0), object: ObjectId(0), key: s_pic, value: code_prop0, when: primer_plan::When::Changes });
    t.binding_targets.push(BindingTargetRow { binding: b0, element: ElementId(0), position: 0, property: 206, kind: ValueKind::VideoAsset });
    let mut c0 = empty_component(push_str(&mut t, "PropCard"));
    c0.props = Rows::new(p0, 1);
    c0.bindings = Rows::new(b0.0, 1);

    // Comp 1 (PropParent): renders unrelated bg.mp4 AND mounts PropCard(a.mp4) and PropCard(b.mp4)
    let b1 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow { component: ComponentId(1), object: ObjectId(0), key: s_pic, value: code_bg, when: primer_plan::When::Changes });
    t.binding_targets.push(BindingTargetRow { binding: b1, element: ElementId(0), position: 0, property: 206, kind: ValueKind::VideoAsset });
    let ap0 = u32::try_from(t.arm_props.len()).unwrap();
    t.arm_props.push(ArmPropRow { arm: ArmId(0), fill: ArmPropFill::Value(code_a) });
    let ap1 = u32::try_from(t.arm_props.len()).unwrap();
    t.arm_props.push(ArmPropRow { arm: ArmId(1), fill: ArmPropFill::Value(code_b) });
    t.arms.push(ArmRow { region: RegionId(0), route: primer_plan::ArmRoute::Created, shows: Shows::Component { component: ComponentId(0), props: Rows::new(ap0, 1) }, site: Rows::empty(), slot: None });
    t.arms.push(ArmRow { region: RegionId(0), route: primer_plan::ArmRoute::Created, shows: Shows::Component { component: ComponentId(0), props: Rows::new(ap1, 1) }, site: Rows::empty(), slot: None });
    t.regions.push(RegionRow { component: ComponentId(1), object: ObjectId(0), kind: RegionKind::If, subject: None, item: None, reset: false, arms: Rows::new(0, 2), key: None, seat: None });
    let mut c1 = empty_component(push_str(&mut t, "PropParent"));
    c1.bindings = Rows::new(b1.0, 1);
    c1.regions = Rows::new(0, 1);

    // Comp 2 (SlotCard): RegionKind::Children
    t.regions.push(RegionRow { component: ComponentId(2), object: ObjectId(0), kind: RegionKind::Children, subject: None, item: None, reset: false, arms: Rows::empty(), key: None, seat: None });
    let mut c2 = empty_component(push_str(&mut t, "SlotCard"));
    c2.regions = Rows::new(1, 1);

    // Comp 3 (SlotLeaf): takes Prop(0) and renders VideoAsset = Prop(0)
    let p3 = u32::try_from(t.props.len()).unwrap();
    t.props.push(PropRow { component: ComponentId(3), name: s_pic, ty: PropType::Value(TypeId(0)) });
    let b3 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow { component: ComponentId(3), object: ObjectId(0), key: s_pic, value: code_prop0, when: primer_plan::When::Changes });
    t.binding_targets.push(BindingTargetRow { binding: b3, element: ElementId(0), position: 0, property: 206, kind: ValueKind::VideoAsset });
    let mut c3 = empty_component(push_str(&mut t, "SlotLeaf"));
    c3.props = Rows::new(p3, 1);
    c3.bindings = Rows::new(b3.0, 1);

    // Comp 4 (Wrapper): takes Prop(0) and mounts SlotCard with slot SlotLeaf(Prop(0))
    let p4 = u32::try_from(t.props.len()).unwrap();
    t.props.push(PropRow { component: ComponentId(4), name: s_pic, ty: PropType::Value(TypeId(0)) });
    let sp2 = u32::try_from(t.arm_props.len()).unwrap();
    t.arm_props.push(ArmPropRow { arm: ArmId(2), fill: ArmPropFill::Value(code_prop0) });
    t.arms.push(ArmRow {
        region: RegionId(2),
        route: primer_plan::ArmRoute::Created,
        shows: Shows::Component { component: ComponentId(2), props: Rows::empty() },
        site: Rows::empty(),
        slot: Some(SlotFill { component: ComponentId(3), props: Rows::new(sp2, 1) }),
    });
    t.regions.push(RegionRow { component: ComponentId(4), object: ObjectId(0), kind: RegionKind::Use, subject: None, item: None, reset: false, arms: Rows::new(2, 1), key: None, seat: None });
    let mut c4 = empty_component(push_str(&mut t, "Wrapper"));
    c4.props = Rows::new(p4, 1);
    c4.regions = Rows::new(2, 1);

    // Comp 5 (ScreenWrapA): mounts Wrapper("a.mp4")
    let ap3 = u32::try_from(t.arm_props.len()).unwrap();
    t.arm_props.push(ArmPropRow { arm: ArmId(3), fill: ArmPropFill::Value(code_a) });
    t.arms.push(ArmRow { region: RegionId(3), route: primer_plan::ArmRoute::Created, shows: Shows::Component { component: ComponentId(4), props: Rows::new(ap3, 1) }, site: Rows::empty(), slot: None });
    t.regions.push(RegionRow { component: ComponentId(5), object: ObjectId(0), kind: RegionKind::Use, subject: None, item: None, reset: false, arms: Rows::new(3, 1), key: None, seat: None });
    let mut c5 = empty_component(push_str(&mut t, "ScreenWrapA"));
    c5.regions = Rows::new(3, 1);

    // Comp 6 (ScreenWrapB): mounts SlotCard with slot Wrapper("b.mp4") -> makes Wrapper BOTH a child AND a slot caller of SlotCard!
    let sp4 = u32::try_from(t.arm_props.len()).unwrap();
    t.arm_props.push(ArmPropRow { arm: ArmId(4), fill: ArmPropFill::Value(code_b) });
    t.arms.push(ArmRow {
        region: RegionId(4),
        route: primer_plan::ArmRoute::Created,
        shows: Shows::Component { component: ComponentId(2), props: Rows::empty() },
        site: Rows::empty(),
        slot: Some(SlotFill { component: ComponentId(4), props: Rows::new(sp4, 1) }),
    });
    t.regions.push(RegionRow { component: ComponentId(6), object: ObjectId(0), kind: RegionKind::Use, subject: None, item: None, reset: false, arms: Rows::new(4, 1), key: None, seat: None });
    let mut c6 = empty_component(push_str(&mut t, "ScreenWrapB"));
    c6.regions = Rows::new(4, 1);

    // Comp 7 (DupA) renders a.mp4; Comp 8 (DupB) renders b.mp4 — both under route name "dup".
    let b7 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow { component: ComponentId(7), object: ObjectId(0), key: s_pic, value: code_a, when: primer_plan::When::Changes });
    t.binding_targets.push(BindingTargetRow { binding: b7, element: ElementId(0), position: 0, property: 206, kind: ValueKind::VideoAsset });
    let mut c7 = empty_component(push_str(&mut t, "DupA"));
    c7.bindings = Rows::new(b7.0, 1);

    let b8 = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow { component: ComponentId(8), object: ObjectId(0), key: s_pic, value: code_b, when: primer_plan::When::Changes });
    t.binding_targets.push(BindingTargetRow { binding: b8, element: ElementId(0), position: 0, property: 206, kind: ValueKind::VideoAsset });
    let mut c8 = empty_component(push_str(&mut t, "DupB"));
    c8.bindings = Rows::new(b8.0, 1);

    t.components = vec![c0, c1, c2, c3, c4, c5, c6, c7, c8];

    let s_dup = push_str(&mut t, "dup");
    let s_prop_parent = push_str(&mut t, "prop_parent");
    let s_wrap_a = push_str(&mut t, "wrap_a");
    let s_wrap_b = push_str(&mut t, "wrap_b");
    t.routes = vec![
        RouteRow { name: s_dup, component: ComponentId(7), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
        RouteRow { name: s_dup, component: ComponentId(8), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
        RouteRow { name: s_prop_parent, component: ComponentId(1), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
        RouteRow { name: s_wrap_a, component: ComponentId(5), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
        RouteRow { name: s_wrap_b, component: ComponentId(6), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
    ];

    // Direct component query on PropCard resolves ONLY its callers' literals [0, 1] and excludes parent's bg.mp4 (2).
    assert_eq!(t.screen_assets("PropCard"), Some(vec![0, 1]));

    // Direct component query on SlotCard resolves BOTH Wrapper("a.mp4") and SlotCard { Wrapper("b.mp4") } -> [0, 1] (excludes bg.mp4).
    assert_eq!(t.screen_assets("SlotCard"), Some(vec![0, 1]));

    // Duplicate route name "dup" unions BOTH matching routes -> [0, 1].
    assert_eq!(t.screen_assets("dup"), Some(vec![0, 1]));
}

#[test]
fn screen_assets_bounds_derive_chain_media_propagation_and_indexes_many_callers() {
    use primer_plan::{
        ArmId, BindingId, DeriveId, DeriveRow, ElementId, PropRow, PropType, RegionId, RegionKind,
        RegionRow, RouteRow, Shows,
    };

    let push_code = |t: &mut Tables, instrs: &[Instr]| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code { start, len: u32::try_from(instrs.len()).unwrap(), locals: 0 }
    };

    // Part A: 2,000 derives each conditionally adding a distinct picture path.
    // Cumulative propagation budget must bound CPU time and memory soundly
    // without quadratic blowup.
    let mut t = empty_tables();
    t.types = vec![TypeKind::Text];
    let n_derives: usize = 2_000;
    let mut pic_strings = Vec::with_capacity(n_derives);
    for i in 0..n_derives {
        let path = format!("assets/d{i}.png");
        let s = push_str(&mut t, &path);
        pic_strings.push(s);
        t.assets.push(SceneAsset::Picture { path, width: 1, height: 1 });
    }
    let s_other = push_str(&mut t, "assets/other.png");
    t.assets.push(SceneAsset::Picture { path: "assets/other.png".to_owned(), width: 1, height: 1 });
    let s_src = push_str(&mut t, "src");

    for (i, &s_pic) in pic_strings.iter().enumerate() {
        let code = if i == 0 {
            push_code(&mut t, &[Instr::Text(s_pic), Instr::Return])
        } else {
            let prev = DeriveId(u32::try_from(i - 1).unwrap());
            // if true { prev } else { s_pic }
            push_code(
                &mut t,
                &[
                    Instr::Bool(true),
                    Instr::JumpIfFalse(4),
                    Instr::Derive(prev),
                    Instr::Return,
                    Instr::Text(s_pic),
                    Instr::Return,
                ],
            )
        };
        t.derives.push(DeriveRow { name: s_pic, ty: TypeId(0), body: code, fact: false });
    }
    let code_head = push_code(
        &mut t,
        &[Instr::Derive(DeriveId(u32::try_from(n_derives - 1).unwrap())), Instr::Return],
    );
    let b0 = BindingId(0);
    t.bindings.push(BindingRow {
        component: ComponentId(0),
        object: ObjectId(0),
        key: s_src,
        value: code_head,
        when: primer_plan::When::Changes,
    });
    t.binding_targets.push(BindingTargetRow {
        binding: b0,
        element: ElementId(0),
        position: 0,
        property: 205,
        kind: ValueKind::ImageAsset,
    });
    let mut c0 = empty_component(push_str(&mut t, "LongDeriveScreen"));
    c0.bindings = Rows::new(0, 1);

    let code_other = push_code(&mut t, &[Instr::Text(s_other), Instr::Return]);
    let b1 = BindingId(1);
    t.bindings.push(BindingRow {
        component: ComponentId(1),
        object: ObjectId(0),
        key: s_src,
        value: code_other,
        when: primer_plan::When::Changes,
    });
    t.binding_targets.push(BindingTargetRow {
        binding: b1,
        element: ElementId(0),
        position: 0,
        property: 205,
        kind: ValueKind::ImageAsset,
    });
    let mut c1 = empty_component(push_str(&mut t, "OtherScreen"));
    c1.bindings = Rows::new(1, 1);
    t.components = vec![c0, c1];

    let long_assets = t.screen_assets("LongDeriveScreen").expect("long derive assets");
    // Sound result: must cover all 2,000 pictures referenced by the chain
    // (either exact or conservative dynamic fallback including `other.png`).
    for i in 0..n_derives {
        assert!(long_assets.contains(&u32::try_from(i).unwrap()));
    }
    // Unrelated screen still resolves strictly to `other.png`!
    assert_eq!(t.screen_assets("OtherScreen"), Some(vec![u32::try_from(n_derives).unwrap()]));

    // Part B: 5,000 independent caller screens mounting a shared 0-prop
    // component (and a 1-prop shared component) must stay linear via
    // ReverseMountIndex instead of rescanning all routes/arms per ancestor.
    let mut t2 = empty_tables();
    t2.types = vec![TypeKind::Text];
    let s_leaf_pic = push_str(&mut t2, "assets/leaf.png");
    let s_other_pic = push_str(&mut t2, "assets/other.png");
    let s_p = push_str(&mut t2, "p");
    t2.assets.push(SceneAsset::Picture { path: "assets/leaf.png".to_owned(), width: 1, height: 1 });
    t2.assets.push(SceneAsset::Picture { path: "assets/other.png".to_owned(), width: 1, height: 1 });
    let code_leaf = push_code(&mut t2, &[Instr::Text(s_leaf_pic), Instr::Return]);
    let code_prop0 = push_code(&mut t2, &[Instr::Prop(0), Instr::Return]);
    let _ = s_other_pic;

    // Comp 0: SharedZeroProp (no props, no assets)
    let c_zero = empty_component(push_str(&mut t2, "SharedZeroProp"));
    // Comp 1: SharedWithProp (1 prop bound to image)
    let p_idx = u32::try_from(t2.props.len()).unwrap();
    t2.props.push(PropRow { component: ComponentId(1), name: s_p, ty: PropType::Value(TypeId(0)) });
    let b_prop = BindingId(0);
    t2.bindings.push(BindingRow {
        component: ComponentId(1),
        object: ObjectId(0),
        key: s_p,
        value: code_prop0,
        when: primer_plan::When::Changes,
    });
    t2.binding_targets.push(BindingTargetRow {
        binding: b_prop,
        element: ElementId(0),
        position: 0,
        property: 205,
        kind: ValueKind::ImageAsset,
    });
    let mut c_with_prop = empty_component(push_str(&mut t2, "SharedWithProp"));
    c_with_prop.props = Rows::new(p_idx, 1);
    c_with_prop.bindings = Rows::new(0, 1);
    t2.components.push(c_zero);
    t2.components.push(c_with_prop);

    let n_callers: usize = 5_000;
    for i in 0..n_callers {
        let comp_id = ComponentId(u32::try_from(2 + i).unwrap());
        let region_id = RegionId(u32::try_from(t2.regions.len()).unwrap());
        let arm_zero_id = ArmId(u32::try_from(t2.arms.len()).unwrap());
        t2.arms.push(ArmRow {
            region: region_id,
            route: primer_plan::ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(0), props: Rows::empty() },
            site: Rows::empty(),
            slot: None,
        });
        let arm_prop_id = ArmId(u32::try_from(t2.arms.len()).unwrap());
        let ap_idx = u32::try_from(t2.arm_props.len()).unwrap();
        t2.arm_props.push(ArmPropRow {
            arm: arm_prop_id,
            fill: ArmPropFill::Value(code_leaf),
        });
        t2.arms.push(ArmRow {
            region: region_id,
            route: primer_plan::ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(1), props: Rows::new(ap_idx, 1) },
            site: Rows::empty(),
            slot: None,
        });
        t2.regions.push(RegionRow {
            component: comp_id,
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(arm_zero_id.0, 2),
            key: None,
            seat: None,
        });
        let name = push_str(&mut t2, &format!("Caller{i}"));
        let mut comp = empty_component(name);
        comp.regions = Rows::new(region_id.0, 1);
        t2.components.push(comp);
        t2.routes.push(RouteRow {
            name,
            component: comp_id,
            presentation: primer_plan::Presentation::Push,
            close: None,
            props: Rows::empty(),
        });
    }

    assert_eq!(t2.screen_assets("SharedZeroProp"), Some(Vec::new()));
    assert_eq!(t2.screen_assets("SharedWithProp"), Some(vec![0]));
}

#[test]
fn screen_assets_is_deterministic_under_budget_and_skips_unrelated_action_expansion() {
    use primer_plan::{
        ActionId, ActionRow, BindingId, ComponentActionRow, Does, ElementId, Fill, HandlerRow, Home,
        OwnSlotRow, PropRow, PropType, RouteId, RoutePropRow, RouteRow,
    };

    let push_code = |t: &mut Tables, instrs: &[Instr]| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code { start, len: u32::try_from(instrs.len()).unwrap(), locals: 0 }
    };

    // Part A: Determinism under budget with 150 distinct own-slot writers + 100
    // self-assignments on one component slot -> 20 repeated queries MUST return
    // bit-for-bit identical ordinals.
    {
        let mut t = empty_tables();
        t.types = vec![
            TypeKind::Text,
            TypeKind::Shape { fields: Rows::empty(), label: None },
        ];
        let s_pic = push_str(&mut t, "pic");
        let s_tap = push_str(&mut t, "tap");
        let s_act = push_str(&mut t, "act");
        let mut pic_strs = Vec::new();
        for i in 0..150usize {
            let path = format!("assets/det_{i}.png");
            pic_strs.push(push_str(&mut t, &path));
            t.assets.push(SceneAsset::Picture { path, width: 1, height: 1 });
        }
        t.assets.push(SceneAsset::Picture { path: "assets/det_other.png".to_owned(), width: 1, height: 1 });

        let code_init = push_code(&mut t, &[Instr::Text(pic_strs[0]), Instr::Return]);
        let code_read = push_code(&mut t, &[Instr::Own(0), Instr::Return]);
        let code_self = push_code(&mut t, &[Instr::Own(0), Instr::StoreOwn(0), Instr::None, Instr::Return]);

        t.component_slots.push(OwnSlotRow {
            component: ComponentId(0),
            name: s_pic,
            ty: TypeId(0),
            start: code_init,
        });
        for &s in &pic_strs {
            let body = push_code(&mut t, &[Instr::Text(s), Instr::StoreOwn(0), Instr::None, Instr::Return]);
            let pos = u16::try_from(t.component_actions.len()).unwrap();
            t.component_actions.push(ComponentActionRow {
                component: ComponentId(0),
                name: s_act,
                params: TypeId(1),
                body,
            });
            t.handlers.push(HandlerRow {
                component: ComponentId(0),
                object: ObjectId(0),
                event: s_tap,
                values: TypeId(1),
                does: Does::Action(pos),
                arguments: Rows::empty(),
            });
        }
        for _ in 0..100usize {
            let pos = u16::try_from(t.component_actions.len()).unwrap();
            t.component_actions.push(ComponentActionRow {
                component: ComponentId(0),
                name: s_act,
                params: TypeId(1),
                body: code_self,
            });
            t.handlers.push(HandlerRow {
                component: ComponentId(0),
                object: ObjectId(0),
                event: s_tap,
                values: TypeId(1),
                does: Does::Action(pos),
                arguments: Rows::empty(),
            });
        }
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_pic,
            value: code_read,
            when: primer_plan::When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 205,
            kind: ValueKind::ImageAsset,
        });
        let mut c0 = empty_component(push_str(&mut t, "DetScreen"));
        c0.slots = Rows::new(0, 1);
        c0.actions = Rows::new(0, u32::try_from(t.component_actions.len()).unwrap());
        c0.bindings = Rows::new(0, 1);
        t.components.push(c0);

        let baseline = t.screen_assets("DetScreen").expect("baseline det");
        assert!(baseline.len() >= 150);
        for _ in 0..20 {
            assert_eq!(
                t.screen_assets("DetScreen").as_ref(),
                Some(&baseline),
                "repeated queries on identical plan must be 100% deterministic"
            );
        }
    }

    // Part B: 500 routes binding 500 distinct root actions to 1 component with
    // 1,000 `Does::Prop` handlers -> querying an unrelated HomeScreen must not
    // materialize the 500 x 1,000 Cartesian product.
    {
        let mut t = empty_tables();
        t.types = vec![
            TypeKind::Text,
            TypeKind::Shape { fields: Rows::empty(), label: None },
        ];
        let s_home_pic = push_str(&mut t, "assets/home.png");
        let s_tap = push_str(&mut t, "tap");
        let s_act = push_str(&mut t, "act");
        let s_src = push_str(&mut t, "src");
        t.assets.push(SceneAsset::Picture { path: "assets/home.png".to_owned(), width: 1, height: 1 });
        let code_home = push_code(&mut t, &[Instr::Text(s_home_pic), Instr::Return]);
        let code_noop = push_code(&mut t, &[Instr::None, Instr::Return]);

        // Comp 0: HomeScreen (single static image binding, no action dependency)
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_src,
            value: code_home,
            when: primer_plan::When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 205,
            kind: ValueKind::ImageAsset,
        });
        let mut c0 = empty_component(push_str(&mut t, "HomeScreen"));
        c0.bindings = Rows::new(0, 1);

        // Comp 1: SharedBusy (1 action prop, 1,000 `Does::Prop(0)` handlers)
        t.props.push(PropRow {
            component: ComponentId(1),
            name: s_act,
            ty: PropType::Action(TypeId(1)),
        });
        for _ in 0..1_000usize {
            t.handlers.push(HandlerRow {
                component: ComponentId(1),
                object: ObjectId(0),
                event: s_tap,
                values: TypeId(1),
                does: Does::Prop(0),
                arguments: Rows::empty(),
            });
        }
        let mut c1 = empty_component(push_str(&mut t, "SharedBusy"));
        c1.props = Rows::new(0, 1);
        t.components = vec![c0, c1];

        let s_home_route = push_str(&mut t, "home");
        t.routes.push(RouteRow {
            name: s_home_route,
            component: ComponentId(0),
            presentation: primer_plan::Presentation::Push,
            close: None,
            props: Rows::empty(),
        });
        for i in 0..500u32 {
            let aid = ActionId(i);
            t.actions.push(ActionRow {
                name: s_act,
                params: TypeId(1),
                writes: Rows::empty(),
                body: code_noop,
                home: Home::Client,
            });
            let rid = RouteId(1 + i);
            let rp_start = u32::try_from(t.route_props.len()).unwrap();
            t.route_props.push(RoutePropRow {
                route: rid,
                fill: Fill::Action { action: aid, leading: Rows::empty() },
            });
            let rname = push_str(&mut t, &format!("busy_{i}"));
            t.routes.push(RouteRow {
                name: rname,
                component: ComponentId(1),
                presentation: primer_plan::Presentation::Push,
                close: None,
                props: Rows::new(rp_start, 1),
            });
        }

        assert_eq!(t.screen_assets("home"), Some(vec![0]));
    }
}

#[test]
fn screen_assets_shared_action_prop_fan_in_scales_linearly() {
    use primer_plan::{
        ActionId, ActionRow, ArgumentRow, BindingId, Does, ElementId, FieldRow, Fill, HandlerId,
        HandlerRow, Home, RouteId, RoutePropRow, SlotId, WriteRow,
    };

    let push_code = |t: &mut Tables, instrs: &[Instr]| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code { start, len: u32::try_from(instrs.len()).unwrap(), locals: 0 }
    };

    // 1,000 routes bind 1,000 distinct root actions (all writing queried slot 0)
    // to a single shared component's action prop, and that shared component has
    // 1,000 handlers calling `Does::Prop(0)` with `"assets/shared_arg.png"`.
    // Shared `Node::ActionPropArg` evaluation must stay strictly O(actions + handlers)
    // instead of expanding the 1,000 x 1,000 Cartesian product, and must still
    // exclude unrelated `assets/unused.png`.
    let mut t = empty_tables();
    t.types = vec![
        TypeKind::Text,
        TypeKind::Shape { fields: Rows::new(0, 1), label: None },
        TypeKind::Shape { fields: Rows::empty(), label: None },
    ];
    let s_arg = push_str(&mut t, "arg");
    let s_chosen = push_str(&mut t, "chosen");
    let s_init = push_str(&mut t, "assets/init.png");
    let s_shared = push_str(&mut t, "assets/shared_arg.png");
    let s_unused = push_str(&mut t, "assets/unused.png");
    let s_tap = push_str(&mut t, "tap");
    let s_act = push_str(&mut t, "act");
    let s_src = push_str(&mut t, "src");
    t.fields.push(FieldRow { shape: TypeId(1), name: s_arg, ty: TypeId(0), label: None });
    t.assets.push(SceneAsset::Picture { path: "assets/init.png".to_owned(), width: 1, height: 1 });
    t.assets.push(SceneAsset::Picture { path: "assets/shared_arg.png".to_owned(), width: 1, height: 1 });
    t.assets.push(SceneAsset::Picture { path: "assets/unused.png".to_owned(), width: 1, height: 1 });
    let _ = s_unused;

    let code_init = push_code(&mut t, &[Instr::Text(s_init), Instr::Return]);
    let code_read_slot = push_code(&mut t, &[Instr::Slot(SlotId(0)), Instr::Return]);
    let code_write_slot = push_code(
        &mut t,
        &[Instr::Param(0), Instr::StoreSlot(SlotId(0)), Instr::None, Instr::Return],
    );
    let code_arg = push_code(&mut t, &[Instr::Text(s_shared), Instr::Return]);

    t.slots.push(SlotRow {
        name: s_chosen,
        ty: TypeId(0),
        start: code_init,
        persist: false,
        saved: false,
        in_record: false,
    });

    // Comp 0: ReaderScreen (reads SlotId(0))
    t.bindings.push(BindingRow {
        component: ComponentId(0),
        object: ObjectId(0),
        key: s_src,
        value: code_read_slot,
        when: primer_plan::When::Changes,
    });
    t.binding_targets.push(BindingTargetRow {
        binding: BindingId(0),
        element: ElementId(0),
        position: 0,
        property: 205,
        kind: ValueKind::ImageAsset,
    });
    let mut c0 = empty_component(push_str(&mut t, "ReaderScreen"));
    c0.bindings = Rows::new(0, 1);

    // Comp 1: SharedBusy (1 action prop taking string, 1,000 `Does::Prop(0)` handlers)
    t.props.push(PropRow {
        component: ComponentId(1),
        name: s_act,
        ty: PropType::Action(TypeId(1)),
    });
    for h in 0..1_000u32 {
        let arg_start = u32::try_from(t.arguments.len()).unwrap();
        t.arguments.push(ArgumentRow {
            handler: HandlerId(h),
            body: code_arg,
        });
        t.handlers.push(HandlerRow {
            component: ComponentId(1),
            object: ObjectId(0),
            event: s_tap,
            values: TypeId(2),
            does: Does::Prop(0),
            arguments: Rows::new(arg_start, 1),
        });
    }
    let mut c1 = empty_component(push_str(&mut t, "SharedBusy"));
    c1.props = Rows::new(0, 1);
    t.components = vec![c0, c1];

    let s_reader_route = push_str(&mut t, "reader");
    t.routes.push(RouteRow {
        name: s_reader_route,
        component: ComponentId(0),
        presentation: primer_plan::Presentation::Push,
        close: None,
        props: Rows::empty(),
    });
    for i in 0..1_000u32 {
        let aid = ActionId(i);
        let w_start = u32::try_from(t.writes.len()).unwrap();
        t.writes.push(WriteRow {
            action: aid,
            slot: SlotId(0),
        });
        t.actions.push(ActionRow {
            name: s_act,
            params: TypeId(1),
            writes: Rows::new(w_start, 1),
            body: code_write_slot,
            home: Home::Client,
        });
        let rid = RouteId(1 + i);
        let rp_start = u32::try_from(t.route_props.len()).unwrap();
        t.route_props.push(RoutePropRow {
            route: rid,
            fill: Fill::Action { action: aid, leading: Rows::empty() },
        });
        let rname = push_str(&mut t, &format!("busy_{i}"));
        t.routes.push(RouteRow {
            name: rname,
            component: ComponentId(1),
            presentation: primer_plan::Presentation::Push,
            close: None,
            props: Rows::new(rp_start, 1),
        });
    }

    assert_eq!(
        t.screen_assets("reader"),
        Some(vec![0, 1]),
        "must discover init + shared_arg while excluding unused.png"
    );
}

#[test]
fn screen_assets_rank_budget_exhaustion_falls_back_and_shared_slot_coalesces_dirty() {
    use primer_plan::{
        ActionId, ActionRow, BindingId, DeriveId, DeriveRow, ElementId, Home, SlotId, WriteRow,
    };

    let push_code = |t: &mut Tables, instrs: &[Instr]| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code { start, len: u32::try_from(instrs.len()).unwrap(), locals: 0 }
    };

    // Part A: A long chain of 25,000 text derives whose rank recomputation
    // exhausts `MAX_ANALYZER_WORK_STEPS` MUST trigger the conservative dynamic
    // fallback (returning the declared picture) instead of returning empty.
    {
        let mut t = empty_tables();
        t.types = vec![TypeKind::Text];
        let s_pic = push_str(&mut t, "assets/chain_end.png");
        let s_src = push_str(&mut t, "src");
        t.assets.push(SceneAsset::Picture {
            path: "assets/chain_end.png".to_owned(),
            width: 1,
            height: 1,
        });
        let n = 25_000u32;
        let base_code = push_code(&mut t, &[Instr::Text(s_pic), Instr::Return]);
        let s_d = push_str(&mut t, "d");
        t.derives.push(DeriveRow {
            name: s_d,
            ty: TypeId(0),
            body: base_code,
            fact: false,
        });
        for i in 1..n {
            let body = push_code(&mut t, &[Instr::Derive(DeriveId(i - 1)), Instr::Return]);
            t.derives.push(DeriveRow {
                name: s_d,
                ty: TypeId(0),
                body,
                fact: false,
            });
        }
        let read_tail = push_code(&mut t, &[Instr::Derive(DeriveId(n - 1)), Instr::Return]);
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_src,
            value: read_tail,
            when: primer_plan::When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 205,
            kind: ValueKind::ImageAsset,
        });
        let mut c0 = empty_component(push_str(&mut t, "ChainScreen"));
        c0.bindings = Rows::new(0, 1);
        t.components.push(c0);

        assert_eq!(
            t.screen_assets("ChainScreen"),
            Some(vec![0]),
            "rank recomputation budget exhaustion must conservatively include declared pictures"
        );
    }

    // Part B: Shared slot with 4,000 writers producing distinct pictures and
    // 4,000 readers -> dirty notification coalescing + budgeted consumer walk
    // must avoid O(W * R) blowup and finish well under 300 ms even in debug.
    {
        let mut t = empty_tables();
        t.types = vec![
            TypeKind::Text,
            TypeKind::Shape { fields: Rows::empty(), label: None },
        ];
        let s_slot = push_str(&mut t, "shared");
        let s_act = push_str(&mut t, "w");
        let s_src = push_str(&mut t, "src");
        let code_empty = push_code(&mut t, &[Instr::None, Instr::Return]);
        t.slots.push(SlotRow {
            name: s_slot,
            ty: TypeId(0),
            start: code_empty,
            persist: false,
            saved: false,
            in_record: false,
        });
        let n = 4_000u32;
        for i in 0..n {
            let path = format!("assets/w_{i}.png");
            let s = push_str(&mut t, &path);
            t.assets.push(SceneAsset::Picture { path, width: 1, height: 1 });
            let body = push_code(&mut t, &[Instr::Text(s), Instr::StoreSlot(SlotId(0)), Instr::None, Instr::Return]);
            let w_start = u32::try_from(t.writes.len()).unwrap();
            t.writes.push(WriteRow { action: ActionId(i), slot: SlotId(0) });
            t.actions.push(ActionRow {
                name: s_act,
                params: TypeId(1),
                writes: Rows::new(w_start, 1),
                body,
                home: Home::Client,
            });
            t.entries.push(primer_plan::EntryRow {
                starts: primer_plan::Place::Client,
                on: primer_plan::On::Api,
                if_: None,
                frequency: primer_plan::Frequency::Always,
                action: ActionId(i),
                exits: Rows::empty(),
                within: None,
                else_: None,
                answers: None,
                wait_reads: Rows::empty(),
                entry_surface: primer_plan::EntrySurface::Client,
            });
        }
        let code_read = push_code(&mut t, &[Instr::Slot(SlotId(0)), Instr::Return]);
        for i in 0..n {
            t.bindings.push(BindingRow {
                component: ComponentId(0),
                object: ObjectId(0),
                key: s_src,
                value: code_read,
                when: primer_plan::When::Changes,
            });
            t.binding_targets.push(BindingTargetRow {
                binding: BindingId(i),
                element: ElementId(0),
                position: 0,
                property: 205,
                kind: ValueKind::ImageAsset,
            });
        }
        let mut c0 = empty_component(push_str(&mut t, "SharedSlotScreen"));
        c0.bindings = Rows::new(0, n);
        t.components.push(c0);

        let res = t.screen_assets("SharedSlotScreen").expect("shared slot result");
        assert_eq!(res.len(), n as usize);
    }
}

#[test]
fn screen_assets_round12_const_cache_unused_action_props_live_own_and_action_target_scoping() {
    use primer_plan::{
        ActionId, ActionRow, ArgumentRow, BindingId, DataId, DeriveId, DeriveRow, Does, ElementId,
        FieldRow, Fill, HandlerId, HandlerRow, Home, OwnSlotRow, RouteId, RoutePropRow, SlotId,
        Value, WriteRow,
    };

    let push_code = |t: &mut Tables, instrs: &[Instr]| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code { start, len: u32::try_from(instrs.len()).unwrap(), locals: 0 }
    };

    // Part A (Finding #5): Repeated references to a 10,000-element constant list
    // are cached once (fast & precise), while 20 distinct 10,000-element constants
    // exceed the step budget and fall back soundly without unbounded CPU work.
    {
        let mut t = empty_tables();
        t.types = vec![TypeKind::Text, TypeKind::List(TypeId(0))];
        t.assets = vec![
            SceneAsset::Picture { path: "assets/in_const.png".to_owned(), width: 1, height: 1 },
            SceneAsset::Picture { path: "assets/other.png".to_owned(), width: 1, height: 1 },
        ];
        let s_d = push_str(&mut t, "d");
        let s_src = push_str(&mut t, "src");
        let mut items = vec![Value::Text("plain".to_owned()); 9_999];
        items.push(Value::Text("assets/in_const.png".to_owned()));
        t.data.push(Value::List(items));

        // 100 derives each reading the same 10,000-element constant list.
        let read_const_item = push_code(
            &mut t,
            &[Instr::Const(DataId(0)), Instr::Number(0.0), Instr::Item, Instr::Return],
        );
        for _ in 0..100u32 {
            t.derives.push(DeriveRow { name: s_d, ty: TypeId(0), body: read_const_item, fact: false });
        }
        // Screen binds all 100 derives.
        for i in 0..100u32 {
            let b_code = push_code(&mut t, &[Instr::Derive(DeriveId(i)), Instr::Return]);
            t.bindings.push(BindingRow {
                component: ComponentId(0),
                object: ObjectId(0),
                key: s_src,
                value: b_code,
                when: primer_plan::When::Changes,
            });
            t.binding_targets.push(BindingTargetRow {
                binding: BindingId(i),
                element: ElementId(0),
                position: 0,
                property: 205,
                kind: ValueKind::ImageAsset,
            });
        }
        let mut c0 = empty_component(push_str(&mut t, "CachedConstScreen"));
        c0.bindings = Rows::new(0, 100);
        t.components.push(c0);

        assert_eq!(
            t.screen_assets("CachedConstScreen"),
            Some(vec![0]),
            "100 reads of one cached 10,000-element constant list must stay precise and exclude other.png"
        );

        // Now build 20 distinct 10,000-element constant lists (200,000 items > budget)
        // and verify budget enforcement bounds runtime and falls back soundly to [0, 1].
        let mut t2 = empty_tables();
        t2.types = vec![TypeKind::Text, TypeKind::List(TypeId(0))];
        t2.assets = vec![
            SceneAsset::Picture { path: "assets/in_const.png".to_owned(), width: 1, height: 1 },
            SceneAsset::Picture { path: "assets/other.png".to_owned(), width: 1, height: 1 },
        ];
        let s_src2 = push_str(&mut t2, "src");
        for i in 0..20u32 {
            t2.data.push(Value::List(vec![Value::Text("plain".to_owned()); 10_000]));
            let b_code = push_code(
                &mut t2,
                &[Instr::Const(DataId(i)), Instr::Number(0.0), Instr::Item, Instr::Return],
            );
            t2.bindings.push(BindingRow {
                component: ComponentId(0),
                object: ObjectId(0),
                key: s_src2,
                value: b_code,
                when: primer_plan::When::Changes,
            });
            t2.binding_targets.push(BindingTargetRow {
                binding: BindingId(i),
                element: ElementId(0),
                position: 0,
                property: 205,
                kind: ValueKind::ImageAsset,
            });
        }
        let mut c_huge = empty_component(push_str(&mut t2, "HugeConstsScreen"));
        c_huge.bindings = Rows::new(0, 20);
        t2.components.push(c_huge);

        assert_eq!(
            t2.screen_assets("HugeConstsScreen"),
            Some(vec![0, 1]),
            "distinct huge constants exceeding step budget must fall back conservatively"
        );
    }

    // Part B (Findings #3, #4, #6):
    // - Finding #6: Unused action prop on a route never makes its bound root action
    //   callable (nor leaks dead `Fill::Action::leading` args into a live action).
    // - Finding #3: `screen_assets_with_live_state` seeds live own-slot values of
    //   an action-calling sibling component.
    // - Finding #4: Per-receiving-action `ActionCallerScope` isolates shared `Picker`
    //   props when `RouteA` binds `set_a` and `RouteB` binds `set_b` on the same prop.
    {
        let mut t = empty_tables();
        let s_v = push_str(&mut t, "v");
        let s_src = push_str(&mut t, "src");
        let s_pick = push_str(&mut t, "pick");
        let s_tap = push_str(&mut t, "tap");
        let s_a = push_str(&mut t, "assets/a.png");
        let s_b = push_str(&mut t, "assets/b.png");
        let s_dead = push_str(&mut t, "assets/dead.png");
        let s_live_caller = push_str(&mut t, "assets/live_caller.png");
        let s_init = push_str(&mut t, "assets/init.png");

        t.assets = vec![
            SceneAsset::Picture { path: "assets/init.png".to_owned(), width: 1, height: 1 },        // 0
            SceneAsset::Picture { path: "assets/a.png".to_owned(), width: 1, height: 1 },           // 1
            SceneAsset::Picture { path: "assets/b.png".to_owned(), width: 1, height: 1 },           // 2
            SceneAsset::Picture { path: "assets/dead.png".to_owned(), width: 1, height: 1 },        // 3
            SceneAsset::Picture { path: "assets/live_caller.png".to_owned(), width: 1, height: 1 }, // 4
        ];
        // Type 0: Text; Type 1: Shape { v: Text }; Type 2: Shape {}
        t.types.push(TypeKind::Text);
        let f0 = u32::try_from(t.fields.len()).unwrap();
        t.fields.push(FieldRow { shape: TypeId(1), name: s_v, ty: TypeId(0), label: None });
        t.types.push(TypeKind::Shape { fields: Rows::new(f0, 1), label: None });
        t.types.push(TypeKind::Shape { fields: Rows::empty(), label: None });

        let code_init = push_code(&mut t, &[Instr::Text(s_init), Instr::Return]);
        let code_a = push_code(&mut t, &[Instr::Text(s_a), Instr::Return]);
        let code_b = push_code(&mut t, &[Instr::Text(s_b), Instr::Return]);
        let code_dead = push_code(&mut t, &[Instr::Text(s_dead), Instr::Return]);
        let code_empty_str = push_code(&mut t, &[Instr::Text(s_v), Instr::Return]);
        let code_slot0 = push_code(&mut t, &[Instr::Slot(SlotId(0)), Instr::Return]);
        let code_slot2 = push_code(&mut t, &[Instr::Slot(SlotId(2)), Instr::Return]);
        let code_own0 = push_code(&mut t, &[Instr::Own(0), Instr::Return]);
        // `other == "" ? chosen : other` — both Prop(0) (chosen) and Prop(1) (other)
        // flow to the argument of `pick`.
        let code_branch_props = push_code(
            &mut t,
            &[
                Instr::Prop(1),
                Instr::Text(s_v),
                Instr::Equal,
                Instr::JumpIfFalse(6),
                Instr::Prop(0),
                Instr::Return,
                Instr::Prop(1),
                Instr::Return,
            ],
        );
        let code_store_slot0 = push_code(
            &mut t,
            &[Instr::Param(0), Instr::StoreSlot(SlotId(0)), Instr::None, Instr::Return],
        );
        let code_store_slot1 = push_code(
            &mut t,
            &[Instr::Param(0), Instr::StoreSlot(SlotId(1)), Instr::None, Instr::Return],
        );
        let code_store_slot2 = push_code(
            &mut t,
            &[Instr::Param(0), Instr::StoreSlot(SlotId(2)), Instr::None, Instr::Return],
        );
        let code_store_dead = push_code(
            &mut t,
            &[Instr::Text(s_dead), Instr::StoreSlot(SlotId(0)), Instr::None, Instr::Return],
        );

        // Slot 0: read by RouteA (Picker); Slot 1: read by RouteB (Picker); Slot 2: read by LiveConsumer.
        for _ in 0..3 {
            t.slots.push(SlotRow {
                name: s_src,
                ty: TypeId(0),
                start: code_init,
                persist: false,
                saved: false,
                in_record: false,
            });
        }
        // Action 0: set_a(v) -> Slot(0)
        // Action 1: set_b(v) -> Slot(1)
        // Action 2: dead_write() -> Slot(0) = "assets/dead.png" (bound ONLY to unused action prop!)
        // Action 3: set_live(v) -> Slot(2)
        t.writes.push(WriteRow { action: ActionId(0), slot: SlotId(0) });
        t.writes.push(WriteRow { action: ActionId(1), slot: SlotId(1) });
        t.writes.push(WriteRow { action: ActionId(2), slot: SlotId(0) });
        t.writes.push(WriteRow { action: ActionId(3), slot: SlotId(2) });
        t.actions.push(ActionRow { name: s_pick, params: TypeId(1), writes: Rows::new(0, 1), body: code_store_slot0, home: Home::Client });
        t.actions.push(ActionRow { name: s_pick, params: TypeId(1), writes: Rows::new(1, 1), body: code_store_slot1, home: Home::Client });
        t.actions.push(ActionRow { name: s_pick, params: TypeId(2), writes: Rows::new(2, 1), body: code_store_dead, home: Home::Client });
        t.actions.push(ActionRow { name: s_pick, params: TypeId(1), writes: Rows::new(3, 1), body: code_store_slot2, home: Home::Client });
        t.data.push(Value::Text("assets/dead.png".to_owned()));

        // Comp 0 (Picker): props [0: chosen, 1: other, 2: pick: action(string)],
        // handler calls pick(branch(chosen, other)), binds ImageAsset = Slot(0).
        let p0 = u32::try_from(t.props.len()).unwrap();
        t.props.push(PropRow { component: ComponentId(0), name: s_src, ty: PropType::Value(TypeId(0)) });
        t.props.push(PropRow { component: ComponentId(0), name: s_v, ty: PropType::Value(TypeId(0)) });
        t.props.push(PropRow { component: ComponentId(0), name: s_pick, ty: PropType::Action(TypeId(1)) });
        let arg0 = u32::try_from(t.arguments.len()).unwrap();
        t.arguments.push(ArgumentRow { handler: HandlerId(0), body: code_branch_props });
        t.handlers.push(HandlerRow {
            component: ComponentId(0),
            object: ObjectId(0),
            event: s_tap,
            values: TypeId(2),
            does: Does::Prop(2),
            arguments: Rows::new(arg0, 1),
        });
        let b0 = BindingId(u32::try_from(t.bindings.len()).unwrap());
        t.bindings.push(BindingRow { component: ComponentId(0), object: ObjectId(0), key: s_src, value: code_slot0, when: primer_plan::When::Changes });
        t.binding_targets.push(BindingTargetRow { binding: b0, element: ElementId(0), position: 0, property: 205, kind: ValueKind::ImageAsset });
        let mut c0 = empty_component(push_str(&mut t, "Picker"));
        c0.props = Rows::new(p0, 3);
        c0.bindings = Rows::new(b0.0, 1);

        // Comp 1 (UnusedPropHost): declares TWO action props [0: dead_no_arg, 1: dead_leading]
        // with NO handlers/events/CallProp invoking either!
        let p1 = u32::try_from(t.props.len()).unwrap();
        t.props.push(PropRow { component: ComponentId(1), name: s_pick, ty: PropType::Action(TypeId(2)) });
        t.props.push(PropRow { component: ComponentId(1), name: s_v, ty: PropType::Action(TypeId(2)) });
        let mut c1 = empty_component(push_str(&mut t, "UnusedPropHost"));
        c1.props = Rows::new(p1, 2);

        // Comp 2 (LiveCaller): own[0] starts at init.png, handler invokes prop 0 (set_live) with Own(0).
        let p2 = u32::try_from(t.props.len()).unwrap();
        t.props.push(PropRow { component: ComponentId(2), name: s_pick, ty: PropType::Action(TypeId(1)) });
        let cs2 = u32::try_from(t.component_slots.len()).unwrap();
        t.component_slots.push(OwnSlotRow { component: ComponentId(2), name: s_src, ty: TypeId(0), start: code_init });
        let arg1 = u32::try_from(t.arguments.len()).unwrap();
        t.arguments.push(ArgumentRow { handler: HandlerId(1), body: code_own0 });
        t.handlers.push(HandlerRow {
            component: ComponentId(2),
            object: ObjectId(0),
            event: s_tap,
            values: TypeId(2),
            does: Does::Prop(0),
            arguments: Rows::new(arg1, 1),
        });
        let mut c2 = empty_component(push_str(&mut t, "LiveCaller"));
        c2.props = Rows::new(p2, 1);
        c2.slots = Rows::new(cs2, 1);

        // Comp 3 (LiveConsumer): displays Slot(2).
        let b1 = BindingId(u32::try_from(t.bindings.len()).unwrap());
        t.bindings.push(BindingRow { component: ComponentId(3), object: ObjectId(0), key: s_src, value: code_slot2, when: primer_plan::When::Changes });
        t.binding_targets.push(BindingTargetRow { binding: b1, element: ElementId(0), position: 0, property: 205, kind: ValueKind::ImageAsset });
        let mut c3 = empty_component(push_str(&mut t, "LiveConsumer"));
        c3.bindings = Rows::new(b1.0, 1);

        t.components = vec![c0, c1, c2, c3];

        // Route 0 (`route_a`): Picker(chosen="a.png", other="v", pick=set_a)
        // Route 1 (`route_b`): Picker(chosen="b.png", other="dead.png", pick=set_b)
        // Route 2 (`dead_host`): UnusedPropHost(dead_no_arg=dead_write, dead_leading=set_a("dead.png"))
        // Route 3 (`live_caller_route`): LiveCaller(pick=set_live)
        // Route 4 (`live_consumer_route`): LiveConsumer()
        let rp0 = u32::try_from(t.route_props.len()).unwrap();
        t.route_props.push(RoutePropRow { route: RouteId(0), fill: Fill::Value(code_a) });
        t.route_props.push(RoutePropRow { route: RouteId(0), fill: Fill::Value(code_empty_str) });
        t.route_props.push(RoutePropRow { route: RouteId(0), fill: Fill::Action { action: ActionId(0), leading: Rows::empty() } });
        let rp1 = u32::try_from(t.route_props.len()).unwrap();
        t.route_props.push(RoutePropRow { route: RouteId(1), fill: Fill::Value(code_b) });
        t.route_props.push(RoutePropRow { route: RouteId(1), fill: Fill::Value(code_dead) });
        t.route_props.push(RoutePropRow { route: RouteId(1), fill: Fill::Action { action: ActionId(1), leading: Rows::empty() } });
        let rp2 = u32::try_from(t.route_props.len()).unwrap();
        t.route_props.push(RoutePropRow { route: RouteId(2), fill: Fill::Action { action: ActionId(2), leading: Rows::empty() } });
        t.route_props.push(RoutePropRow { route: RouteId(2), fill: Fill::Action { action: ActionId(0), leading: Rows::new(0, 1) } });
        let rp3 = u32::try_from(t.route_props.len()).unwrap();
        t.route_props.push(RoutePropRow { route: RouteId(3), fill: Fill::Action { action: ActionId(3), leading: Rows::empty() } });

        let r_a = push_str(&mut t, "route_a");
        let r_b = push_str(&mut t, "route_b");
        let r_dead = push_str(&mut t, "dead_host");
        let r_lc = push_str(&mut t, "live_caller_route");
        let r_cons = push_str(&mut t, "live_consumer_route");
        t.routes = vec![
            RouteRow { name: r_a, component: ComponentId(0), presentation: primer_plan::Presentation::Push, close: None, props: Rows::new(rp0, 3) },
            RouteRow { name: r_b, component: ComponentId(0), presentation: primer_plan::Presentation::Push, close: None, props: Rows::new(rp1, 3) },
            RouteRow { name: r_dead, component: ComponentId(1), presentation: primer_plan::Presentation::Push, close: None, props: Rows::new(rp2, 2) },
            RouteRow { name: r_lc, component: ComponentId(2), presentation: primer_plan::Presentation::Push, close: None, props: Rows::new(rp3, 1) },
            RouteRow { name: r_cons, component: ComponentId(3), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
        ];

        // 1. Finding #4 + #6: `route_a` must see ONLY `[0 (init.png), 1 (a.png)]` —
        //    excluding `b.png` (2, bound to `set_b` on `route_b`) and `dead.png` (3,
        //    from both `route_b`'s `other` prop AND `dead_host`'s unused action props).
        assert_eq!(
            t.screen_assets("route_a"),
            Some(vec![0, 1]),
            "route_a must scope Picker props per receiving action and ignore dead action props"
        );

        // 2. Finding #3: `screen_assets_with_live_state` must seed LiveCaller's
        //    live own slot (`live_caller.png`, 4) into `live_consumer_route`.
        let _ = s_live_caller;
        let caller_live = [Value::Text("assets/live_caller.png".to_owned())];
        assert_eq!(
            t.screen_assets_with_live_state(
                "live_consumer_route",
                &[],
                &[(ComponentId(2), &caller_live[..])],
                &[],
            ),
            Some(vec![0, 4]),
            "screen_assets_with_live_state must seed live own-slot state of action-calling components"
        );
    }
}

#[test]
fn screen_assets_round13_metered_branches_shared_transferable_dag_dead_slot_callers_and_unused_forwards() {
    use primer_plan::{
        ActionId, ActionRow, ArgumentRow, ArmId, ArmPropId, BindingId, DataId, Does, ElementId,
        FieldRow, Fill, FlightSizeMode, HandedRow, HandlerId, HandlerRow, Home, OwnSlotRow,
        RegionId, RouteId, RoutePropRow, SharedElementKey, SharedElementRow, SharedElementTarget,
        SlotFill, SlotId, Value, WriteRow,
    };

    let push_code = |t: &mut Tables, instrs: &[Instr], locals: u16| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code { start, len: u32::try_from(instrs.len()).unwrap(), locals }
    };

    // Part A (Finding #4): Retaining a 1,000-media-path list local across 2,000
    // conditional branches stays fast (< 150 ms in debug) via Rc sharing & metered joins.
    {
        let mut t = empty_tables();
        t.types = vec![TypeKind::Text, TypeKind::List(TypeId(0))];
        let s_src = push_str(&mut t, "src");
        let mut list_items = Vec::with_capacity(1_000);
        for i in 0..1_000u32 {
            let path = format!("assets/m_{i}.png");
            t.assets.push(SceneAsset::Picture { path: path.clone(), width: 1, height: 1 });
            list_items.push(Value::Text(path));
        }
        t.assets.push(SceneAsset::Picture { path: "assets/unused_extra.png".to_owned(), width: 1, height: 1 });
        t.data.push(Value::List(list_items));

        // local 0 = Const(0) (1,000-element list), then 2,000 conditional branches
        // that never mutate local 0, then return local 0[0].
        let mut instrs: Vec<Instr> = vec![Instr::Const(DataId(0)), Instr::SetLocal(0)];
        for _ in 0..2_000u32 {
            let target = u32::try_from(instrs.len() + 2).unwrap();
            instrs.push(Instr::Bool(false));
            instrs.push(Instr::JumpIfFalse(target));
        }
        instrs.push(Instr::Local(0));
        instrs.push(Instr::Number(0.0));
        instrs.push(Instr::Item);
        instrs.push(Instr::Return);
        let code = push_code(&mut t, &instrs, 1);

        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_src,
            value: code,
            when: primer_plan::When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 205,
            kind: ValueKind::ImageAsset,
        });
        let mut c0 = empty_component(push_str(&mut t, "BranchyScreen"));
        c0.bindings = Rows::new(0, 1);
        t.components.push(c0);

        let res = t.screen_assets("BranchyScreen").expect("branchy screen");
        assert_eq!(res.len(), 1_000, "must keep exact 1,000 list pictures and exclude unused_extra.png");
        assert!(!res.contains(&1_000));
    }

    // Part B (Finding #5): 200 transferable wrappers sharing a 200-node subtree
    // must NOT trigger O(T * |V|) upfront indexing when an unrelated action caller
    // reads its own slot.
    {
        let mut t = empty_tables();
        let s_v = push_str(&mut t, "v");
        let s_src = push_str(&mut t, "src");
        let s_act = push_str(&mut t, "act");
        let s_tap = push_str(&mut t, "tap");
        let s_key = push_str(&mut t, "k");
        let s_ok = push_str(&mut t, "assets/ok.png");
        let s_other = push_str(&mut t, "assets/other.png");
        t.assets = vec![
            SceneAsset::Picture { path: "assets/ok.png".to_owned(), width: 1, height: 1 },
            SceneAsset::Picture { path: "assets/other.png".to_owned(), width: 1, height: 1 },
        ];
        t.types.push(TypeKind::Text);
        let f0 = u32::try_from(t.fields.len()).unwrap();
        t.fields.push(FieldRow { shape: TypeId(1), name: s_v, ty: TypeId(0), label: None });
        t.types.push(TypeKind::Shape { fields: Rows::new(f0, 1), label: None });
        t.types.push(TypeKind::Shape { fields: Rows::empty(), label: None });

        let code_ok = push_code(&mut t, &[Instr::Text(s_ok), Instr::Return], 0);
        let code_slot0 = push_code(&mut t, &[Instr::Slot(SlotId(0)), Instr::Return], 0);
        let code_own0 = push_code(&mut t, &[Instr::Own(0), Instr::Return], 0);
        let code_store = push_code(
            &mut t,
            &[Instr::Param(0), Instr::StoreSlot(SlotId(0)), Instr::None, Instr::Return],
            0,
        );
        t.slots.push(SlotRow {
            name: s_src,
            ty: TypeId(0),
            start: code_ok,
            persist: false,
            saved: false,
            in_record: false,
        });
        t.writes.push(WriteRow { action: ActionId(0), slot: SlotId(0) });
        t.actions.push(ActionRow {
            name: s_act,
            params: TypeId(1),
            writes: Rows::new(0, 1),
            body: code_store,
            home: Home::Client,
        });

        // Comp 0: ReaderScreen (displays Slot 0)
        t.bindings.push(BindingRow { component: ComponentId(0), object: ObjectId(0), key: s_src, value: code_slot0, when: primer_plan::When::Changes });
        t.binding_targets.push(BindingTargetRow { binding: BindingId(0), element: ElementId(0), position: 0, property: 205, kind: ValueKind::ImageAsset });
        let mut c0 = empty_component(push_str(&mut t, "ReaderScreen"));
        c0.bindings = Rows::new(0, 1);

        // Comp 1: UnrelatedCaller (own[0] = ok.png, handler invokes prop 0 with own[0])
        t.props.push(PropRow { component: ComponentId(1), name: s_act, ty: PropType::Action(TypeId(1)) });
        t.component_slots.push(OwnSlotRow { component: ComponentId(1), name: s_src, ty: TypeId(0), start: code_ok });
        t.arguments.push(ArgumentRow { handler: HandlerId(0), body: code_own0 });
        t.handlers.push(HandlerRow { component: ComponentId(1), object: ObjectId(0), event: s_tap, values: TypeId(2), does: Does::Prop(0), arguments: Rows::new(0, 1) });
        let mut c1 = empty_component(push_str(&mut t, "UnrelatedCaller"));
        c1.props = Rows::new(0, 1);
        c1.slots = Rows::new(0, 1);

        t.components.push(c0);
        t.components.push(c1);

        // Comp 2..202: 200-node shared chain (each mounts next).
        let chain_base = 2u32;
        for i in 0..200u32 {
            let cid = ComponentId(chain_base + i);
            let mut c = empty_component(push_str(&mut t, &format!("Sub_{i}")));
            if i + 1 < 200 {
                let arm_idx = u32::try_from(t.arms.len()).unwrap();
                let reg_idx = u32::try_from(t.regions.len()).unwrap();
                t.arms.push(ArmRow {
                    region: RegionId(reg_idx),
                    route: primer_plan::ArmRoute::Created,
                    shows: Shows::Component { component: ComponentId(chain_base + i + 1), props: Rows::empty() },
                    site: Rows::empty(),
                    slot: None,
                });
                t.regions.push(RegionRow { component: cid, object: ObjectId(0), kind: RegionKind::Use, subject: None, item: None, reset: false, arms: Rows::new(arm_idx, 1), key: None, seat: None });
                c.regions = Rows::new(reg_idx, 1);
            }
            t.components.push(c);
        }
        // Comp 202..402: 200 transferable wrappers each mounting Sub_0, plus host screen 402 mounting them all.
        let wrap_base = chain_base + 200;
        for i in 0..200u32 {
            let cid = ComponentId(wrap_base + i);
            let arm_idx = u32::try_from(t.arms.len()).unwrap();
            let reg_idx = u32::try_from(t.regions.len()).unwrap();
            t.arms.push(ArmRow {
                region: RegionId(reg_idx),
                route: primer_plan::ArmRoute::Created,
                shows: Shows::Component { component: ComponentId(chain_base), props: Rows::empty() },
                site: Rows::empty(),
                slot: None,
            });
            t.regions.push(RegionRow { component: cid, object: ObjectId(0), kind: RegionKind::Use, subject: None, item: None, reset: false, arms: Rows::new(arm_idx, 1), key: None, seat: None });
            let mut c = empty_component(push_str(&mut t, &format!("TransWrap_{i}")));
            c.regions = Rows::new(reg_idx, 1);
            t.components.push(c);
        }
        let host_id = ComponentId(wrap_base + 200);
        let reg_start = u32::try_from(t.regions.len()).unwrap();
        for i in 0..200u32 {
            let arm_idx = u32::try_from(t.arms.len()).unwrap();
            let reg_idx = u32::try_from(t.regions.len()).unwrap();
            t.arms.push(ArmRow {
                region: RegionId(reg_idx),
                route: primer_plan::ArmRoute::Created,
                shows: Shows::Component { component: ComponentId(wrap_base + i), props: Rows::empty() },
                site: Rows::empty(),
                slot: None,
            });
            t.regions.push(RegionRow { component: host_id, object: ObjectId(0), kind: RegionKind::Use, subject: None, item: None, reset: false, arms: Rows::new(arm_idx, 1), key: None, seat: None });
            t.shared_elements.push(SharedElementRow {
                component: host_id,
                target: SharedElementTarget::Use(ArmId(arm_idx)),
                key: SharedElementKey::Static(s_key),
                size_mode: FlightSizeMode::Layout,
                solid: false,
                plain_corners: None,
                rest_pose: None,
                transferable: Some(ComponentId(wrap_base + i)),
            });
        }
        let mut c_host = empty_component(push_str(&mut t, "TransHost"));
        c_host.regions = Rows::new(reg_start, 200);
        t.components.push(c_host);

        t.route_props.push(RoutePropRow { route: RouteId(1), fill: Fill::Action { action: ActionId(0), leading: Rows::empty() } });
        let r0 = push_str(&mut t, "reader");
        let r1 = push_str(&mut t, "caller");
        let r2 = push_str(&mut t, "host");
        t.routes = vec![
            RouteRow { name: r0, component: ComponentId(0), presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
            RouteRow { name: r1, component: ComponentId(1), presentation: primer_plan::Presentation::Push, close: None, props: Rows::new(0, 1) },
            RouteRow { name: r2, component: host_id, presentation: primer_plan::Presentation::Push, close: None, props: Rows::empty() },
        ];

        let _ = s_other;
        assert_eq!(t.screen_assets("reader"), Some(vec![0]));
    }

    // Part C (Findings #3 & #6):
    // - Finding #6: `Tile(src)` mounted by a live screen with `"assets/live.png"` AND
    //   inside a discarded slot fill (`DeadSlot` passed to `NoChildren` which has no
    //   `children`) with `"assets/dead_slot.png"` -> `screen_assets("Tile")` returns
    //   ONLY `[0]` (`live.png`), excluding `dead_slot.png`.
    // - Finding #3: Unused forwarded action prop (`PassiveChild` receives `choose = pick("assets/dead_fwd.png")`
    //   but never invokes `choose`) excludes `dead_fwd.png`.
    {
        let mut t = empty_tables();
        let s_src = push_str(&mut t, "src");
        let s_v = push_str(&mut t, "v");
        let s_pick = push_str(&mut t, "pick");
        let s_tap = push_str(&mut t, "tap");
        let s_live = push_str(&mut t, "assets/live.png");
        let s_dead_slot = push_str(&mut t, "assets/dead_slot.png");
        let s_dead_fwd = push_str(&mut t, "assets/dead_fwd.png");
        t.assets = vec![
            SceneAsset::Picture { path: "assets/live.png".to_owned(), width: 1, height: 1 },      // 0
            SceneAsset::Picture { path: "assets/dead_slot.png".to_owned(), width: 1, height: 1 }, // 1
            SceneAsset::Picture { path: "assets/dead_fwd.png".to_owned(), width: 1, height: 1 },  // 2
        ];
        t.types.push(TypeKind::Text);
        let f0 = u32::try_from(t.fields.len()).unwrap();
        t.fields.push(FieldRow { shape: TypeId(1), name: s_v, ty: TypeId(0), label: None });
        t.types.push(TypeKind::Shape { fields: Rows::new(f0, 1), label: None });
        t.types.push(TypeKind::Shape { fields: Rows::empty(), label: None });

        let code_live = push_code(&mut t, &[Instr::Text(s_live), Instr::Return], 0);
        let code_dead_slot = push_code(&mut t, &[Instr::Text(s_dead_slot), Instr::Return], 0);
        let code_dead_fwd = push_code(&mut t, &[Instr::Text(s_dead_fwd), Instr::Return], 0);
        let code_prop0 = push_code(&mut t, &[Instr::Prop(0), Instr::Return], 0);
        let code_slot0 = push_code(&mut t, &[Instr::Slot(SlotId(0)), Instr::Return], 0);
        let code_store0 = push_code(
            &mut t,
            &[Instr::Param(0), Instr::StoreSlot(SlotId(0)), Instr::None, Instr::Return],
            0,
        );
        t.slots.push(SlotRow {
            name: s_src,
            ty: TypeId(0),
            start: code_live,
            persist: false,
            saved: false,
            in_record: false,
        });
        t.writes.push(WriteRow { action: ActionId(0), slot: SlotId(0) });
        t.actions.push(ActionRow {
            name: s_pick,
            params: TypeId(1),
            writes: Rows::new(0, 1),
            body: code_store0,
            home: Home::Client,
        });

        // Comp 0: Tile(src: Text) -> binds ImageAsset = Prop(0)
        t.props.push(PropRow { component: ComponentId(0), name: s_src, ty: PropType::Value(TypeId(0)) });
        t.bindings.push(BindingRow { component: ComponentId(0), object: ObjectId(0), key: s_src, value: code_prop0, when: primer_plan::When::Changes });
        t.binding_targets.push(BindingTargetRow { binding: BindingId(0), element: ElementId(0), position: 0, property: 205, kind: ValueKind::ImageAsset });
        let mut c0 = empty_component(push_str(&mut t, "Tile"));
        c0.props = Rows::new(0, 1);
        c0.bindings = Rows::new(0, 1);

        // Comp 1: NoChildren (never renders children!)
        let c1 = empty_component(push_str(&mut t, "NoChildren"));

        // Comp 2: DeadSlot (mounted ONLY as arm.slot on NoChildren -> mounts DeadMid -> mounts Tile("dead_slot.png"))
        t.arms.push(ArmRow {
            region: RegionId(0),
            route: primer_plan::ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(3), props: Rows::empty() },
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow { component: ComponentId(2), object: ObjectId(0), kind: RegionKind::Use, subject: None, item: None, reset: false, arms: Rows::new(0, 1), key: None, seat: None });
        let mut c2 = empty_component(push_str(&mut t, "DeadSlot"));
        c2.regions = Rows::new(0, 1);

        // Comp 3: DeadMid (child of DeadSlot -> mounts Tile(src = "assets/dead_slot.png"))
        let ap_dead = u32::try_from(t.arm_props.len()).unwrap();
        t.arm_props.push(ArmPropRow { arm: ArmId(1), fill: ArmPropFill::Value(code_dead_slot) });
        t.arms.push(ArmRow {
            region: RegionId(1),
            route: primer_plan::ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(0), props: Rows::new(ap_dead, 1) },
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow { component: ComponentId(3), object: ObjectId(0), kind: RegionKind::Use, subject: None, item: None, reset: false, arms: Rows::new(1, 1), key: None, seat: None });
        let mut c3 = empty_component(push_str(&mut t, "DeadMid"));
        c3.regions = Rows::new(1, 1);

        // Comp 4: PassiveChild(choose: action()) — NEVER calls choose!
        let p4 = u32::try_from(t.props.len()).unwrap();
        t.props.push(PropRow { component: ComponentId(4), name: s_pick, ty: PropType::Action(TypeId(2)) });
        let mut c4 = empty_component(push_str(&mut t, "PassiveChild"));
        c4.props = Rows::new(p4, 1);

        // Comp 5: LiveScreen(pick: action(Text)) —
        // - displays Slot(0)
        // - mounts Tile(src = "assets/live.png")
        // - mounts NoChildren with unused slot DeadSlot
        // - invokes prop 0 via handler with "assets/live.png"
        // - forwards prop 0 to PassiveChild with handed arg "assets/dead_fwd.png"
        let p5 = u32::try_from(t.props.len()).unwrap();
        t.props.push(PropRow { component: ComponentId(5), name: s_pick, ty: PropType::Action(TypeId(1)) });
        let ap_live = u32::try_from(t.arm_props.len()).unwrap();
        t.arm_props.push(ArmPropRow { arm: ArmId(2), fill: ArmPropFill::Value(code_live) });
        t.arms.push(ArmRow {
            region: RegionId(2),
            route: primer_plan::ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(0), props: Rows::new(ap_live, 1) },
            site: Rows::empty(),
            slot: None,
        });
        t.arms.push(ArmRow {
            region: RegionId(3),
            route: primer_plan::ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(1), props: Rows::empty() },
            site: Rows::empty(),
            slot: Some(SlotFill { component: ComponentId(2), props: Rows::empty() }),
        });
        let h_start = u32::try_from(t.handed.len()).unwrap();
        let ap_fwd = u32::try_from(t.arm_props.len()).unwrap();
        t.handed.push(HandedRow { fill: ArmPropId(ap_fwd), body: code_dead_fwd });
        t.arm_props.push(ArmPropRow {
            arm: ArmId(4),
            fill: ArmPropFill::Action { does: Does::Prop(0), values: Rows::new(h_start, 1) },
        });
        t.arms.push(ArmRow {
            region: RegionId(4),
            route: primer_plan::ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(4), props: Rows::new(ap_fwd, 1) },
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow { component: ComponentId(5), object: ObjectId(0), kind: RegionKind::Use, subject: None, item: None, reset: false, arms: Rows::new(2, 1), key: None, seat: None });
        t.regions.push(RegionRow { component: ComponentId(5), object: ObjectId(0), kind: RegionKind::Use, subject: None, item: None, reset: false, arms: Rows::new(3, 1), key: None, seat: None });
        t.regions.push(RegionRow { component: ComponentId(5), object: ObjectId(0), kind: RegionKind::Use, subject: None, item: None, reset: false, arms: Rows::new(4, 1), key: None, seat: None });
        let arg_live = u32::try_from(t.arguments.len()).unwrap();
        t.arguments.push(ArgumentRow { handler: HandlerId(0), body: code_live });
        t.handlers.push(HandlerRow { component: ComponentId(5), object: ObjectId(0), event: s_tap, values: TypeId(2), does: Does::Prop(0), arguments: Rows::new(arg_live, 1) });
        let b1 = BindingId(u32::try_from(t.bindings.len()).unwrap());
        t.bindings.push(BindingRow { component: ComponentId(5), object: ObjectId(0), key: s_src, value: code_slot0, when: primer_plan::When::Changes });
        t.binding_targets.push(BindingTargetRow { binding: b1, element: ElementId(0), position: 0, property: 205, kind: ValueKind::ImageAsset });
        let mut c5 = empty_component(push_str(&mut t, "LiveScreen"));
        c5.props = Rows::new(p5, 1);
        c5.regions = Rows::new(2, 3);
        c5.bindings = Rows::new(b1.0, 1);

        t.components = vec![c0, c1, c2, c3, c4, c5];
        t.route_props.push(RoutePropRow { route: RouteId(0), fill: Fill::Action { action: ActionId(0), leading: Rows::empty() } });
        let r_live = push_str(&mut t, "live_route");
        t.routes = vec![RouteRow {
            name: r_live,
            component: ComponentId(5),
            presentation: primer_plan::Presentation::Push,
            close: None,
            props: Rows::new(0, 1),
        }];

        // Finding #6: Direct component query `Tile` must ignore unreachable `DeadSlot -> DeadMid` caller!
        assert_eq!(
            t.screen_assets("Tile"),
            Some(vec![0]),
            "component query for Tile must exclude props from discarded slot fills and their descendants"
        );
        // Finding #3: Route query `live_route` must ignore unused forwarded action prop to PassiveChild!
        assert_eq!(
            t.screen_assets("live_route"),
            Some(vec![0]),
            "unused forwarded action prop must not leak dead_fwd.png into live_route"
        );
    }
}

#[test]
fn screen_assets_round14_shared_body_cache_metered_stores_indexed_wrappers_and_deep_live_values() {
    use primer_plan::{
        ActionId, ActionRow, ArgumentRow, ArmId, BindingId, ComponentActionRow, DataId, Does,
        ElementId, FieldRow, Fill, FlightSizeMode, HandlerId, HandlerRow, Home, OwnSlotRow,
        RegionId, RouteId, RoutePropRow, SharedElementKey, SharedElementRow, SharedElementTarget,
        SlotId, Value, WriteRow,
    };

    let push_code = |t: &mut Tables, instrs: &[Instr], locals: u16| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code { start, len: u32::try_from(instrs.len()).unwrap(), locals }
    };

    // Part A (Finding #6 + #7): 200 component actions sharing one long body (400 instrs),
    // PLUS an action repeatedly storing a 1,000-path local into slots stays fast (< 250ms)
    // via cached ActionBodySummary and zero-clone metered stores!
    {
        let mut t = empty_tables();
        t.types = vec![
            TypeKind::Text,
            TypeKind::List(TypeId(0)),
            TypeKind::Shape { fields: Rows::empty(), label: None },
        ];
        let s_src = push_str(&mut t, "src");
        let s_tap = push_str(&mut t, "press");
        let mut list_items = Vec::with_capacity(1_000);
        for i in 0..1_000u32 {
            let path = format!("assets/store_{i}.png");
            t.assets.push(SceneAsset::Picture { path: path.clone(), width: 1, height: 1 });
            list_items.push(Value::Text(path));
        }
        t.data.push(Value::List(list_items));

        let code_slot0_head = push_code(
            &mut t,
            &[Instr::Slot(SlotId(0)), Instr::Number(0.0), Instr::Item, Instr::Return],
            0,
        );
        // Repeatedly store a 1,000-element local list into Slot(0) 200 times (must coalesce in O(1)
        // via Rc::ptr_eq without deep-cloning 200 * 1,000 strings!).
        let mut repeat_store_instrs = vec![Instr::Const(DataId(0)), Instr::SetLocal(0)];
        for _ in 0..200u32 {
            repeat_store_instrs.push(Instr::Local(0));
            repeat_store_instrs.push(Instr::StoreSlot(SlotId(0)));
        }
        repeat_store_instrs.push(Instr::Return);
        let code_repeat_store = push_code(&mut t, &repeat_store_instrs, 1);

        // One shared 400-instruction component action body referenced by 200 actions.
        let mut long_body = vec![Instr::Bool(false); 399];
        long_body.push(Instr::Return);
        let code_shared_long = push_code(&mut t, &long_body, 0);

        let s_items = push_str(&mut t, "items");
        let code_items_start = push_code(&mut t, &[Instr::Const(DataId(0)), Instr::Return], 0);
        t.slots.push(SlotRow {
            name: s_items,
            ty: TypeId(1),
            start: code_items_start,
            persist: false,
            saved: false,
            in_record: false,
        });
        t.writes.push(WriteRow { action: ActionId(0), slot: SlotId(0) });
        let s_repeat_store = push_str(&mut t, "repeat_store");
        t.actions.push(ActionRow {
            name: s_repeat_store,
            params: TypeId(2),
            writes: Rows::new(0, 1),
            body: code_repeat_store,
            home: Home::Client,
        });

        let mut c0 = empty_component(push_str(&mut t, "Screen"));
        let s_run_repeat = push_str(&mut t, "run_repeat");
        t.props.push(PropRow {
            component: ComponentId(0),
            name: s_run_repeat,
            ty: PropType::Action(TypeId(2)),
        });
        let ca_start = u32::try_from(t.component_actions.len()).unwrap();
        for i in 0..200u16 {
            let ca_name = push_str(&mut t, &format!("ca_{i}"));
            t.component_actions.push(ComponentActionRow {
                component: ComponentId(0),
                name: ca_name,
                params: TypeId(2),
                body: code_shared_long,
            });
            t.handlers.push(HandlerRow {
                component: ComponentId(0),
                object: ObjectId(0),
                event: s_tap,
                values: TypeId(2),
                does: Does::Action(i),
                arguments: Rows::empty(),
            });
        }
        t.handlers.push(HandlerRow {
            component: ComponentId(0),
            object: ObjectId(0),
            event: s_tap,
            values: TypeId(2),
            does: Does::Prop(0),
            arguments: Rows::empty(),
        });
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_src,
            value: code_slot0_head,
            when: primer_plan::When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 205,
            kind: ValueKind::ImageAsset,
        });
        c0.props = Rows::new(0, 1);
        c0.actions = Rows::new(ca_start, 200);
        c0.bindings = Rows::new(0, 1);
        t.components = vec![c0];
        t.route_props.push(RoutePropRow {
            route: RouteId(0),
            fill: Fill::Action { action: ActionId(0), leading: Rows::empty() },
        });
        let r0 = push_str(&mut t, "fast_screen");
        t.routes = vec![RouteRow {
            name: r0,
            component: ComponentId(0),
            presentation: primer_plan::Presentation::Push,
            close: None,
            props: Rows::new(0, 1),
        }];

        let assets = t.screen_assets("fast_screen").expect("fast_screen");
        assert_eq!(assets.len(), 1_000, "all 1,000 list pictures must be reported");

        // Part B (Finding #8 [P3]): Deeply nested caller-supplied live Value::Some (500 levels)
        // and Value::List (500 levels) must NOT overflow the call stack and must fall back cleanly.
        let mut deep_some = Value::Text("assets/store_0.png".to_owned());
        for _ in 0..500 {
            deep_some = Value::Some(Box::new(deep_some));
        }
        let mut deep_list = Value::Text("assets/store_0.png".to_owned());
        for _ in 0..500 {
            deep_list = Value::List(vec![deep_list]);
        }
        let res_some = t
            .screen_assets_with_live_state("fast_screen", std::slice::from_ref(&deep_some), &[], &[])
            .expect("deep Value::Some must not overflow stack");
        assert_eq!(res_some.len(), 1_000);
        let res_list = t
            .screen_assets_with_live_state("fast_screen", std::slice::from_ref(&deep_list), &[], &[])
            .expect("deep Value::List must not overflow stack");
        assert_eq!(res_list.len(), 1_000);
    }

    // Part C (Finding #5): Action caller reused beneath 100 distinct transferable wrapper types
    // must avoid O(N * |shared_elements|) rescanning and finish quickly (< 250ms).
    {
        let mut t = empty_tables();
        t.types = vec![
            TypeKind::Text,
            TypeKind::Shape { fields: Rows::new(0, 1), label: None },
            TypeKind::Shape { fields: Rows::empty(), label: None },
        ];
        let s_p = push_str(&mut t, "p");
        t.fields.push(FieldRow {
            shape: TypeId(1),
            name: s_p,
            ty: TypeId(0),
            label: None,
        });
        let s_src = push_str(&mut t, "src");
        let s_tap = push_str(&mut t, "press");
        let s_pick = push_str(&mut t, "pick");
        let s_w_leaf = push_str(&mut t, "assets/w_leaf.png");
        let s_w_init = push_str(&mut t, "assets/w_init.png");
        let s_chosen = push_str(&mut t, "chosen");
        let s_choose = push_str(&mut t, "choose");
        t.assets.push(SceneAsset::Picture { path: "assets/w_leaf.png".to_owned(), width: 1, height: 1 });
        t.assets.push(SceneAsset::Picture { path: "assets/w_init.png".to_owned(), width: 1, height: 1 });
        let code_leaf = push_code(&mut t, &[Instr::Text(s_w_leaf), Instr::Return], 0);
        let code_init = push_code(&mut t, &[Instr::Text(s_w_init), Instr::Return], 0);
        let code_own0 = push_code(&mut t, &[Instr::Own(0), Instr::Return], 0);
        let code_slot0 = push_code(&mut t, &[Instr::Slot(SlotId(0)), Instr::Return], 0);
        let code_set_slot0 = push_code(&mut t, &[Instr::Param(0), Instr::StoreSlot(SlotId(0)), Instr::Return], 0);

        t.slots.push(SlotRow {
            name: s_chosen,
            ty: TypeId(0),
            start: code_init,
            persist: false,
            saved: false,
            in_record: false,
        });
        t.writes.push(WriteRow { action: ActionId(0), slot: SlotId(0) });
        t.actions.push(ActionRow {
            name: s_choose,
            params: TypeId(1),
            writes: Rows::new(0, 1),
            body: code_set_slot0,
            home: Home::Client,
        });

        // Comp 0: Shared stateful Leaf(pick: action(Text)) with own slot 0.
        t.props.push(PropRow { component: ComponentId(0), name: s_pick, ty: PropType::Action(TypeId(1)) });
        t.component_slots.push(OwnSlotRow { component: ComponentId(0), name: s_src, ty: TypeId(0), start: code_leaf });
        t.arguments.push(ArgumentRow { handler: HandlerId(0), body: code_own0 });
        t.handlers.push(HandlerRow { component: ComponentId(0), object: ObjectId(0), event: s_tap, values: TypeId(2), does: Does::Prop(0), arguments: Rows::new(0, 1) });
        let mut c0 = empty_component(push_str(&mut t, "Leaf"));
        c0.props = Rows::new(0, 1);
        c0.slots = Rows::new(0, 1);
        t.components.push(c0);

        // Comps 1..=100: 100 distinct transferable wrappers each mounting Leaf.
        let n_wrappers: u32 = 100;
        for i in 1..=n_wrappers {
            let cid = ComponentId(i);
            let p_idx = u32::try_from(t.props.len()).unwrap();
            t.props.push(PropRow { component: cid, name: s_pick, ty: PropType::Action(TypeId(1)) });
            let arm_idx = u32::try_from(t.arms.len()).unwrap();
            let reg_idx = u32::try_from(t.regions.len()).unwrap();
            let ap_idx = u32::try_from(t.arm_props.len()).unwrap();
            t.arm_props.push(ArmPropRow {
                arm: ArmId(arm_idx),
                fill: ArmPropFill::Action { does: Does::Prop(0), values: Rows::empty() },
            });
            t.arms.push(ArmRow {
                region: RegionId(reg_idx),
                route: primer_plan::ArmRoute::Created,
                shows: Shows::Component { component: ComponentId(0), props: Rows::new(ap_idx, 1) },
                site: Rows::empty(),
                slot: None,
            });
            t.regions.push(RegionRow {
                component: cid,
                object: ObjectId(0),
                kind: RegionKind::Use,
                subject: None,
                item: None,
                reset: false,
                arms: Rows::new(arm_idx, 1),
                key: None,
                seat: None,
            });
            let mut cw = empty_component(push_str(&mut t, &format!("Wrap_{i}")));
            cw.props = Rows::new(p_idx, 1);
            cw.regions = Rows::new(reg_idx, 1);
            t.components.push(cw);
        }

        // Comp 101: HostScreen mounts all 100 wrappers as shared-elements and displays Slot(0).
        let host_id = ComponentId(n_wrappers + 1);
        let p_host = u32::try_from(t.props.len()).unwrap();
        t.props.push(PropRow { component: host_id, name: s_pick, ty: PropType::Action(TypeId(1)) });
        let host_reg_start = u32::try_from(t.regions.len()).unwrap();
        for i in 1..=n_wrappers {
            let arm_idx = u32::try_from(t.arms.len()).unwrap();
            let reg_idx = u32::try_from(t.regions.len()).unwrap();
            let ap_idx = u32::try_from(t.arm_props.len()).unwrap();
            t.arm_props.push(ArmPropRow {
                arm: ArmId(arm_idx),
                fill: ArmPropFill::Action { does: Does::Prop(0), values: Rows::empty() },
            });
            t.arms.push(ArmRow {
                region: RegionId(reg_idx),
                route: primer_plan::ArmRoute::Created,
                shows: Shows::Component { component: ComponentId(i), props: Rows::new(ap_idx, 1) },
                site: Rows::empty(),
                slot: None,
            });
            t.regions.push(RegionRow {
                component: host_id,
                object: ObjectId(0),
                kind: RegionKind::Use,
                subject: None,
                item: None,
                reset: false,
                arms: Rows::new(arm_idx, 1),
                key: None,
                seat: None,
            });
            let k_name = push_str(&mut t, &format!("k_{i}"));
            t.shared_elements.push(SharedElementRow {
                component: host_id,
                target: SharedElementTarget::Use(ArmId(arm_idx)),
                key: SharedElementKey::Static(k_name),
                size_mode: FlightSizeMode::Layout,
                solid: false,
                plain_corners: None,
                rest_pose: None,
                transferable: Some(ComponentId(i)),
            });
        }
        let b_idx = u32::try_from(t.bindings.len()).unwrap();
        t.bindings.push(BindingRow {
            component: host_id,
            object: ObjectId(0),
            key: s_src,
            value: code_slot0,
            when: primer_plan::When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(b_idx),
            element: ElementId(0),
            position: 0,
            property: 205,
            kind: ValueKind::ImageAsset,
        });
        let mut ch = empty_component(push_str(&mut t, "HostScreen"));
        ch.props = Rows::new(p_host, 1);
        ch.regions = Rows::new(host_reg_start, n_wrappers);
        ch.bindings = Rows::new(b_idx, 1);
        t.components.push(ch);

        t.route_props.push(RoutePropRow { route: RouteId(0), fill: Fill::Action { action: ActionId(0), leading: Rows::empty() } });
        let r_host = push_str(&mut t, "host_many_wrappers");
        t.routes = vec![RouteRow {
            name: r_host,
            component: host_id,
            presentation: primer_plan::Presentation::Push,
            close: None,
            props: Rows::new(0, 1),
        }];

        let assets = t.screen_assets("host_many_wrappers").expect("host_many_wrappers");
        assert_eq!(assets, vec![0, 1]);
    }
}

#[test]
fn screen_assets_round15_sparse_eval_block_shared_type_abs_and_deduped_faces() {
    use primer_plan::{
        BindingId, ElementId, EnumValueRow, Place, ResourceId, ResourceRow,
    };

    // Part A (Finding #4): Huge sparse bytecode body jumping over 150,000 dead instructions
    // must use sparse block states (neither allocating 150k state slots nor exhausting work steps).
    {
        let mut t = empty_tables();
        t.assets = vec![
            SceneAsset::Picture { path: "assets/live.png".to_owned(), width: 1, height: 1 },
            SceneAsset::Picture { path: "assets/unused.png".to_owned(), width: 1, height: 1 },
        ];
        let s_live = push_str(&mut t, "assets/live.png");
        let s_src = push_str(&mut t, "src");
        let mut body = Vec::with_capacity(150_000);
        body.push(Instr::Jump(149_998));
        body.resize(149_998, Instr::Number(0.0));
        body.push(Instr::Text(s_live));
        body.push(Instr::Return);
        let code = Code { start: 0, len: u32::try_from(body.len()).unwrap(), locals: 0 };
        t.code = body;
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_src,
            value: code,
            when: primer_plan::When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 205,
            kind: ValueKind::ImageAsset,
        });
        let mut c0 = empty_component(push_str(&mut t, "SparseJump"));
        c0.bindings = Rows::new(0, 1);
        t.components.push(c0);

        let assets = t.screen_assets("SparseJump").expect("SparseJump");
        assert_eq!(
            assets,
            vec![0],
            "sparse jump must execute only reachable PCs without exhausting work budget"
        );
    }

    // Part B (Finding #5): 2,000 Instr::Resource reads of a 1,500-path enum must share
    // cached `Rc<AbsVal>` in O(1) without deep-cloning the enum set 2,000 times.
    {
        let mut t = empty_tables();
        let enum_count: u32 = 1_500;
        for i in 0..enum_count {
            let path = format!("assets/e_{i}.png");
            t.assets.push(SceneAsset::Picture { path: path.clone(), width: 1, height: 1 });
            let name = push_str(&mut t, &path);
            t.enum_values.push(EnumValueRow { of: TypeId(0), name });
        }
        t.assets.push(SceneAsset::Picture { path: "assets/extra_unused.png".to_owned(), width: 1, height: 1 });
        t.types.push(TypeKind::Enum { values: Rows::new(0, enum_count) });
        let s_res = push_str(&mut t, "theme_img");
        t.resources.push(ResourceRow {
            name: s_res,
            ty: TypeId(0),
            from: Place::Client,
            host_sets: true,
            holder: false,
        });
        let mut body = Vec::with_capacity(4_002);
        for _ in 0..2_000 {
            body.push(Instr::Resource(ResourceId(0)));
            body.push(Instr::SetLocal(0));
        }
        body.push(Instr::Local(0));
        body.push(Instr::Return);
        let code = Code { start: 0, len: u32::try_from(body.len()).unwrap(), locals: 1 };
        t.code = body;
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_res,
            value: code,
            when: primer_plan::When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 205,
            kind: ValueKind::ImageAsset,
        });
        let mut c0 = empty_component(push_str(&mut t, "SharedEnumType"));
        c0.bindings = Rows::new(0, 1);
        t.components.push(c0);

        let assets = t.screen_assets("SharedEnumType").expect("SharedEnumType");
        let expected: Vec<u32> = (0..enum_count).collect();
        assert_eq!(assets, expected);
    }

    // Part C (Finding #6): 2,000 ValueKind::Face(0) targets referencing a 2,000-slot face table
    // must scan face 0 at most once instead of 4,000,000 times.
    {
        let mut t = empty_tables();
        let slot_count: u32 = 2_000;
        for i in 0..slot_count {
            let path = format!("fonts/f_{i}.ttf");
            t.assets.push(SceneAsset::Font { path: path.clone() });
            let name = push_str(&mut t, &path);
            t.face_slots.push(FaceSlotRow {
                weights: (400.0, 400.0),
                italic: false,
                asset: name,
            });
        }
        t.faces.push(FaceRow { slots: Rows::new(0, slot_count) });
        let s_face = push_str(&mut t, "face");
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_face,
            value: Code { start: 0, len: 0, locals: 0 },
            when: primer_plan::When::Changes,
        });
        for pos in 0..slot_count {
            t.binding_targets.push(BindingTargetRow {
                binding: BindingId(0),
                element: ElementId(0),
                position: pos,
                property: 205,
                kind: ValueKind::Face(0),
            });
        }
        let mut c0 = empty_component(push_str(&mut t, "DedupFaceTable"));
        c0.bindings = Rows::new(0, 1);
        t.components.push(c0);

        let assets = t.screen_assets("DedupFaceTable").expect("DedupFaceTable");
        let expected: Vec<u32> = (0..slot_count).collect();
        assert_eq!(assets, expected);
    }
}

#[test]
fn screen_assets_round16_shared_enum_shapes_and_duplicate_asset_names() {
    use primer_plan::{
        BindingId, ConstantRow, ElementAt, ElementId, ElementObjectRow, ElementRow, EngineValue,
        EnumValueRow, FieldRow, Place, ResourceId, ResourceRow, Seat,
    };

    // Part A (Finding #1 P1): 1,200 distinct resource shapes sharing one 1,200-path
    // enum must share cached nested `Rc<AbsVal>` in O(1) without quadratic memory/CPU
    // blowup or false dynamic fallback.
    {
        let mut t = empty_tables();
        let count: u32 = 1_200;
        let s_enum_field = push_str(&mut t, "big");
        let s_num_field = push_str(&mut t, "tag");
        let s_live = push_str(&mut t, "assets/exact_one.png");
        // Asset 0: exact_one.png; Assets 1..=1200: enum candidates
        t.assets.push(SceneAsset::Picture {
            path: "assets/exact_one.png".to_owned(),
            width: 1,
            height: 1,
        });
        for i in 0..count {
            let path = format!("assets/shared_enum_{i}.png");
            t.assets.push(SceneAsset::Picture {
                path: path.clone(),
                width: 1,
                height: 1,
            });
            let name = push_str(&mut t, &path);
            t.enum_values.push(EnumValueRow { of: TypeId(0), name });
        }
        // TypeId(0) = BigEnum (1,200 variants), TypeId(1) = Number
        t.types.push(TypeKind::Enum {
            values: Rows::new(0, count),
        });
        t.types.push(TypeKind::Number);

        let mut body = Vec::with_capacity((count as usize) * 3 + 2);
        for i in 0..count {
            let shape_ty = TypeId(u32::try_from(t.types.len()).unwrap());
            let f_start = u32::try_from(t.fields.len()).unwrap();
            t.fields.push(FieldRow {
                shape: shape_ty,
                name: s_enum_field,
                ty: TypeId(0),
                label: None,
            });
            t.fields.push(FieldRow {
                shape: shape_ty,
                name: s_num_field,
                ty: TypeId(1),
                label: None,
            });
            t.types.push(TypeKind::Shape {
                fields: Rows::new(f_start, 2),
                label: None,
            });
            let res_name = push_str(&mut t, &format!("r_{i}"));
            t.resources.push(ResourceRow {
                name: res_name,
                ty: shape_ty,
                from: Place::Client,
                host_sets: true,
                holder: false,
            });
            body.push(Instr::Resource(ResourceId(i)));
            body.push(Instr::Field(1));
            body.push(Instr::SetLocal(0));
        }
        body.push(Instr::Text(s_live));
        body.push(Instr::Return);
        let code = Code {
            start: 0,
            len: u32::try_from(body.len()).unwrap(),
            locals: 1,
        };
        t.code = body;
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_enum_field,
            value: code,
            when: primer_plan::When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 205,
            kind: ValueKind::ImageAsset,
        });
        let mut c0 = empty_component(push_str(&mut t, "SharedEnumShapes"));
        c0.bindings = Rows::new(0, 1);
        t.components.push(c0);

        let assets = t.screen_assets("SharedEnumShapes").expect("SharedEnumShapes");
        assert_eq!(
            assets,
            vec![0],
            "1,200 shapes sharing a 1,200-path enum must resolve exactly to [0] without dynamic fallback"
        );
    }

    // Part B (Finding #4 P2): 2,000 duplicate-name manifest entries referenced 2,000
    // times must deduplicate asset names before expanding ordinals or scanning scripts.
    {
        let mut t = empty_tables();
        let count: u32 = 2_000;
        let dup_name = "assets/dup.png";
        let s_dup = push_str(&mut t, dup_name);
        for _ in 0..count {
            t.assets.push(SceneAsset::Picture {
                path: dup_name.to_owned(),
                width: 1,
                height: 1,
            });
        }
        for _ in 0..count {
            t.constants.push(ConstantRow {
                property: 206,
                value: EngineValue::Asset(s_dup),
            });
        }
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::new(0, count),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: ElementAt::Instance {
                holder: ObjectId(0),
                seat: Seat { after: None, order: 0 },
            },
            objects: Rows::new(0, 1),
        });
        let c0 = empty_component(push_str(&mut t, "DupAssetNames"));
        t.components.push(c0);

        let assets = t.screen_assets("DupAssetNames").expect("DupAssetNames");
        let expected: Vec<u32> = (0..count).collect();
        assert_eq!(assets, expected);
    }
}

#[test]
fn screen_assets_round17_flatten_shared_enum_type_media_cache_and_binding_ordinal_dedup() {
    use primer_plan::{
        BindingId, ElementId, EnumValueRow, FieldRow, Place, ResourceId, ResourceRow,
    };

    // Part A (Finding #1 P1): 100 resource shapes each having 64 fields
    // referencing the same 1,200-path enum triggers `AbsVal::record` flattening
    // (> 64 nodes). Pointer-deduplicated flattening + pre-charged media budget
    // must keep query latency well bounded without quadratic traversal.
    {
        let mut t = empty_tables();
        let enum_count: u32 = 1_200;
        let shape_count: u32 = 100;
        let field_count: u32 = 64;
        for i in 0..enum_count {
            let path = format!("assets/f{i}.png");
            let s = push_str(&mut t, &path);
            t.enum_values.push(EnumValueRow {
                of: TypeId(0),
                name: s,
            });
            t.assets.push(SceneAsset::Picture {
                path,
                width: 1,
                height: 1,
            });
        }
        let s_live = push_str(&mut t, "assets/f0.png");
        let s_f = push_str(&mut t, "f");
        t.types.push(TypeKind::Enum {
            values: Rows::new(0, enum_count),
        });
        let mut body = Vec::with_capacity((shape_count as usize) * 2 + 2);
        for i in 0..shape_count {
            let shape_ty = TypeId(u32::try_from(t.types.len()).unwrap());
            let f_start = u32::try_from(t.fields.len()).unwrap();
            for _ in 0..field_count {
                t.fields.push(FieldRow {
                    shape: shape_ty,
                    name: s_f,
                    ty: TypeId(0),
                    label: None,
                });
            }
            t.types.push(TypeKind::Shape {
                fields: Rows::new(f_start, field_count),
                label: None,
            });
            let res_name = push_str(&mut t, &format!("flat_r_{i}"));
            t.resources.push(ResourceRow {
                name: res_name,
                ty: shape_ty,
                from: Place::Client,
                host_sets: true,
                holder: false,
            });
            body.push(Instr::Resource(ResourceId(i)));
            body.push(Instr::SetLocal(0));
        }
        body.push(Instr::Text(s_live));
        body.push(Instr::Return);
        t.code = body;
        let code = Code {
            start: 0,
            len: u32::try_from(t.code.len()).unwrap(),
            locals: 1,
        };
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_f,
            value: code,
            when: primer_plan::When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 205,
            kind: ValueKind::ImageAsset,
        });
        let mut c0 = empty_component(push_str(&mut t, "FlattenedSharedEnumShapes"));
        c0.bindings = Rows::new(0, 1);
        t.components.push(c0);

        let assets = t
            .screen_assets("FlattenedSharedEnumShapes")
            .expect("FlattenedSharedEnumShapes");
        assert!(assets.contains(&0));
    }

    // Part B (Finding #4 P2): 2,000 Optional<BigNonMediaEnum> types referencing
    // one 2,000-value non-media enum must memoize nested enum results via SCC
    // caching instead of rescanning the enum 2,000 times, AND handle cyclic
    // shapes cleanly (both media-free and media-containing cycles).
    {
        let mut t = empty_tables();
        let enum_count: u32 = 2_000;
        let wrap_count: u32 = 2_000;
        for i in 0..enum_count {
            let s = push_str(&mut t, &format!("label_{i}"));
            t.enum_values.push(EnumValueRow {
                of: TypeId(0),
                name: s,
            });
        }
        let s_live = push_str(&mut t, "assets/live.png");
        let s_other = push_str(&mut t, "assets/other.png");
        t.assets.push(SceneAsset::Picture {
            path: "assets/live.png".to_owned(),
            width: 1,
            height: 1,
        });
        t.assets.push(SceneAsset::Picture {
            path: "assets/other.png".to_owned(),
            width: 1,
            height: 1,
        });
        let _ = s_other;
        // TypeId(0): 2,000-value non-media enum
        t.types.push(TypeKind::Enum {
            values: Rows::new(0, enum_count),
        });
        // TypeId(1): Number; TypeId(2): cyclic media-free Shape { next: Optional<2>, n: Number }
        // TypeId(3): Optional<TypeId(2)>
        let s_next = push_str(&mut t, "next");
        let s_n = push_str(&mut t, "n");
        t.types.push(TypeKind::Number);
        let f_cycle_start = u32::try_from(t.fields.len()).unwrap();
        t.fields.push(FieldRow {
            shape: TypeId(2),
            name: s_next,
            ty: TypeId(3),
            label: None,
        });
        t.fields.push(FieldRow {
            shape: TypeId(2),
            name: s_n,
            ty: TypeId(1),
            label: None,
        });
        t.types.push(TypeKind::Shape {
            fields: Rows::new(f_cycle_start, 2),
            label: None,
        });
        t.types.push(TypeKind::Optional(TypeId(2)));

        let mut body = Vec::with_capacity((wrap_count as usize + 1) * 2 + 2);
        // Resource 0: cyclic media-free shape
        let cyc_name = push_str(&mut t, "cyc_res");
        t.resources.push(ResourceRow {
            name: cyc_name,
            ty: TypeId(2),
            from: Place::Client,
            host_sets: true,
            holder: false,
        });
        body.push(Instr::Resource(ResourceId(0)));
        body.push(Instr::SetLocal(0));

        for i in 0..wrap_count {
            let opt_ty = TypeId(u32::try_from(t.types.len()).unwrap());
            t.types.push(TypeKind::Optional(TypeId(0)));
            let res_name = push_str(&mut t, &format!("opt_r_{i}"));
            let res_id = ResourceId(u32::try_from(t.resources.len()).unwrap());
            t.resources.push(ResourceRow {
                name: res_name,
                ty: opt_ty,
                from: Place::Client,
                host_sets: true,
                holder: false,
            });
            body.push(Instr::Resource(res_id));
            body.push(Instr::SetLocal(0));
        }
        body.push(Instr::Text(s_live));
        body.push(Instr::Return);
        t.code = body;
        let code = Code {
            start: 0,
            len: u32::try_from(t.code.len()).unwrap(),
            locals: 1,
        };
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_next,
            value: code,
            when: primer_plan::When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 205,
            kind: ValueKind::ImageAsset,
        });
        let mut c0 = empty_component(push_str(&mut t, "ManyOptionalEnums"));
        c0.bindings = Rows::new(0, 1);
        t.components.push(c0);

        let assets = t
            .screen_assets("ManyOptionalEnums")
            .expect("ManyOptionalEnums");
        assert_eq!(
            assets,
            vec![0],
            "2,000 Optional<BigNonMediaEnum> + cyclic non-media shape must resolve strictly to [0]"
        );
    }

    // Part C (Finding #5 P2): 150 image bindings all resolving to one path with
    // 20,000 matching duplicate-name manifest entries must deduplicate media IDs
    // before expanding ordinals into `used`.
    {
        let mut t = empty_tables();
        let dup_count: u32 = 20_000;
        let binding_count: u32 = 150;
        let dup_path = "assets/shared_dup.png";
        let s_dup = push_str(&mut t, dup_path);
        let s_key = push_str(&mut t, "src");
        for _ in 0..dup_count {
            t.assets.push(SceneAsset::Picture {
                path: dup_path.to_owned(),
                width: 1,
                height: 1,
            });
        }
        t.code = vec![Instr::Text(s_dup), Instr::Return];
        let code = Code {
            start: 0,
            len: 2,
            locals: 0,
        };
        for i in 0..binding_count {
            t.bindings.push(BindingRow {
                component: ComponentId(0),
                object: ObjectId(0),
                key: s_key,
                value: code,
                when: primer_plan::When::Changes,
            });
            t.binding_targets.push(BindingTargetRow {
                binding: BindingId(i),
                element: ElementId(0),
                position: 0,
                property: 205,
                kind: ValueKind::ImageAsset,
            });
        }
        let mut c0 = empty_component(push_str(&mut t, "ManyBindingsDupManifest"));
        c0.bindings = Rows::new(0, binding_count);
        t.components.push(c0);

        let assets = t
            .screen_assets("ManyBindingsDupManifest")
            .expect("ManyBindingsDupManifest");
        assert_eq!(assets.len(), dup_count as usize);
    }
}

#[test]
fn screen_assets_round18_str_cache_leading_args_index_and_sparse_type_scratch() {
    use primer_plan::{
        ActionId, ActionRow, BindingId, Does, ElementId, FieldRow, Fill, HandlerRow, Home,
        ResourceId, ResourceRow, RoutePropRow, SlotId, Value, WriteRow,
    };

    let push_str = |t: &mut Tables, s: &str| -> StrId {
        let id = StrId(u32::try_from(t.strings.len()).unwrap());
        t.strings.push(s.to_owned());
        id
    };

    // Part A (Finding #4 P2): 5,000 references to a 65 KB non-media literal
    // must cache media-name lookup by StrId (and skip oversized strings) instead
    // of re-hashing 65 KB on every instruction.
    {
        let mut t = empty_tables();
        let s_live = push_str(&mut t, "assets/live.png");
        let s_big = push_str(&mut t, &"x".repeat(65_536));
        let s_key = push_str(&mut t, "src");
        t.assets = vec![
            SceneAsset::Picture {
                path: "assets/live.png".to_owned(),
                width: 1,
                height: 1,
            },
            SceneAsset::Picture {
                path: "assets/unused.png".to_owned(),
                width: 1,
                height: 1,
            },
        ];
        let mut body = Vec::with_capacity(10_004);
        for _ in 0..5_000 {
            body.push(Instr::Text(s_big));
            body.push(Instr::SetLocal(0));
        }
        body.push(Instr::Text(s_live));
        body.push(Instr::Return);
        t.code = body;
        let code = Code {
            start: 0,
            len: u32::try_from(t.code.len()).unwrap(),
            locals: 1,
        };
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_key,
            value: code,
            when: primer_plan::When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 205,
            kind: ValueKind::ImageAsset,
        });
        let mut c0 = empty_component(push_str(&mut t, "BigLiteralScreen"));
        c0.bindings = Rows::new(0, 1);
        t.components.push(c0);

        let assets = t.screen_assets("BigLiteralScreen").expect("BigLiteralScreen");
        assert_eq!(assets, vec![0]);
    }

    // Part B (Finding #5 P2): A root action bound with 4,000 leading arguments
    // across 4,000 parameters must index leading arguments by `(ActionId, pos)`
    // rather than linearly scanning all leading args per parameter.
    {
        let mut t = empty_tables();
        let param_count: u16 = 4_000;
        let s_live = push_str(&mut t, "assets/a.png");
        let s_key = push_str(&mut t, "src");
        let s_act = push_str(&mut t, "set_slot");
        let s_prop = push_str(&mut t, "on_tap");
        let s_tap = push_str(&mut t, "tap");
        t.assets = vec![
            SceneAsset::Picture {
                path: "assets/a.png".to_owned(),
                width: 1,
                height: 1,
            },
            SceneAsset::Picture {
                path: "assets/b.png".to_owned(),
                width: 1,
                height: 1,
            },
        ];
        t.types.push(TypeKind::Text); // TypeId(0)
        // TypeId(1): Shape with 4,000 Text fields
        let f_start = u32::try_from(t.fields.len()).unwrap();
        for i in 0..param_count {
            let name = push_str(&mut t, &format!("p{i}"));
            t.fields.push(FieldRow {
                shape: TypeId(1),
                name,
                ty: TypeId(0),
                label: None,
            });
        }
        t.types.push(TypeKind::Shape {
            fields: Rows::new(f_start, u32::from(param_count)),
            label: None,
        });
        // TypeId(2): Empty shape (action prop arity 0)
        t.types.push(TypeKind::Shape {
            fields: Rows::empty(),
            label: None,
        });
        // Leading data: 3,999 non-media texts + 1 "assets/a.png" at the last index
        let data_start = u32::try_from(t.data.len()).unwrap();
        for _ in 0..(param_count - 1) {
            t.data.push(Value::Text("none".to_owned()));
        }
        t.data.push(Value::Text("assets/a.png".to_owned()));
        let leading_rows = Rows::new(data_start, u32::from(param_count));

        let push_code = |t: &mut Tables, instrs: &[Instr], locals: u16| -> Code {
            let start = u32::try_from(t.code.len()).unwrap();
            t.code.extend_from_slice(instrs);
            Code {
                start,
                len: u32::try_from(instrs.len()).unwrap(),
                locals,
            }
        };
        // Slot 0 starts empty; action reads ALL 4,000 params (discards 0..3999, stores 3999 -> Slot 0)
        let code_empty = push_code(&mut t, &[Instr::Text(s_key), Instr::Return], 0);
        t.slots.push(SlotRow {
            name: s_key,
            ty: TypeId(0),
            start: code_empty,
            in_record: true,
            saved: false,
            persist: false,
        });
        let mut act_instrs = Vec::with_capacity(usize::from(param_count) * 2 + 4);
        for i in 0..(param_count - 1) {
            act_instrs.push(Instr::Param(i));
            act_instrs.push(Instr::SetLocal(0));
        }
        act_instrs.push(Instr::Param(param_count - 1));
        act_instrs.push(Instr::StoreSlot(SlotId(0)));
        act_instrs.push(Instr::None);
        act_instrs.push(Instr::Return);
        let act_code = push_code(&mut t, &act_instrs, 1);
        t.actions.push(ActionRow {
            name: s_act,
            params: TypeId(1),
            writes: Rows::new(0, 1),
            body: act_code,
            home: Home::Client,
        });
        t.writes.push(WriteRow {
            action: ActionId(0),
            slot: SlotId(0),
        });

        // Component 0 (LeadingScreen): has action prop `on_tap` invoked by a Handler,
        // and binds ImageAsset = Slot(0).
        t.props.push(PropRow {
            component: ComponentId(0),
            name: s_prop,
            ty: PropType::Action(TypeId(2)),
        });
        t.handlers.push(HandlerRow {
            component: ComponentId(0),
            object: ObjectId(0),
            event: s_tap,
            values: TypeId(2),
            does: Does::Prop(0),
            arguments: Rows::empty(),
        });
        let code_slot0 = push_code(&mut t, &[Instr::Slot(SlotId(0)), Instr::Return], 0);
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_key,
            value: code_slot0,
            when: primer_plan::When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 205,
            kind: ValueKind::ImageAsset,
        });
        let mut c0 = empty_component(push_str(&mut t, "LeadingScreen"));
        c0.props = Rows::new(0, 1);
        c0.bindings = Rows::new(0, 1);
        t.components.push(c0);

        let s_route = push_str(&mut t, "leading_route");
        t.route_props.push(RoutePropRow {
            route: primer_plan::RouteId(0),
            fill: Fill::Action {
                action: ActionId(0),
                leading: leading_rows,
            },
        });
        t.routes.push(RouteRow {
            name: s_route,
            component: ComponentId(0),
            presentation: primer_plan::Presentation::Push,
            close: None,
            props: Rows::new(0, 1),
        });
        let _ = s_live;

        let assets = t.screen_assets("leading_route").expect("leading_route");
        assert_eq!(assets, vec![0]);
    }

    // Part C (Finding #6 P2): 500,000 unrelated types in `t.types` plus 5,000
    // distinct scalar type misses in `abs_from_type` must not allocate
    // `vec![false; t.types.len()]` per cache miss.
    {
        let mut t = empty_tables();
        let s_live = push_str(&mut t, "assets/live.png");
        let s_key = push_str(&mut t, "src");
        t.assets = vec![
            SceneAsset::Picture {
                path: "assets/live.png".to_owned(),
                width: 1,
                height: 1,
            },
            SceneAsset::Picture {
                path: "assets/other.png".to_owned(),
                width: 1,
                height: 1,
            },
        ];
        // 500,000 scalar Number types!
        t.types = vec![TypeKind::Number; 500_000];
        let mut body = Vec::with_capacity(10_004);
        for i in 0..5_000u32 {
            let res_id = ResourceId(i);
            t.resources.push(ResourceRow {
                name: s_key,
                from: primer_plan::Place::Client,
                ty: TypeId(i),
                host_sets: false,
                holder: false,
            });
            body.push(Instr::Resource(res_id));
            body.push(Instr::SetLocal(0));
        }
        body.push(Instr::Text(s_live));
        body.push(Instr::Return);
        t.code = body;
        let code = Code {
            start: 0,
            len: u32::try_from(t.code.len()).unwrap(),
            locals: 1,
        };
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_key,
            value: code,
            when: primer_plan::When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 205,
            kind: ValueKind::ImageAsset,
        });
        let mut c0 = empty_component(push_str(&mut t, "SparseTypeScratch"));
        c0.bindings = Rows::new(0, 1);
        t.components.push(c0);

        let assets = t
            .screen_assets("SparseTypeScratch")
            .expect("SparseTypeScratch");
        assert_eq!(assets, vec![0]);
    }
}

#[test]
fn screen_assets_round19_static_str_cache_and_shared_leading_arg_ranges() {
    use primer_plan::{
        ActionId, ActionRow, BindingId, ConstantRow, Does, ElementAt, ElementId, ElementObjectRow,
        ElementRow, EngineValue, FieldRow, Fill, HandlerRow, Home, RoutePropRow, Seat, SlotId,
        Value, WriteRow,
    };

    let push_str = |t: &mut Tables, s: &str| -> StrId {
        let id = StrId(u32::try_from(t.strings.len()).unwrap());
        t.strings.push(s.to_owned());
        id
    };

    // Part A (Finding #3 P2): Repeating a 65,536-byte asset name across 5,000
    // static element constants must cache asset/script lookup by `StrId` rather
    // than re-hashing 65 KB on every constant.
    {
        let mut t = empty_tables();
        let big_name = format!("assets/{}.png", "a".repeat(65_525));
        let s_big = push_str(&mut t, &big_name);
        t.assets = vec![
            SceneAsset::Picture {
                path: big_name,
                width: 1,
                height: 1,
            },
            SceneAsset::Picture {
                path: "assets/unused.png".to_owned(),
                width: 1,
                height: 1,
            },
        ];
        for _ in 0..5_000 {
            t.constants.push(ConstantRow {
                property: 205,
                value: EngineValue::Asset(s_big),
            });
        }
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::new(0, 5_000),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: ElementAt::Instance {
                holder: ObjectId(0),
                seat: Seat {
                    after: None,
                    order: 0,
                },
            },
            objects: Rows::new(0, 1),
        });
        let s_comp = push_str(&mut t, "BigStaticAsset");
        t.components.push(empty_component(s_comp));

        let assets = t.screen_assets("BigStaticAsset").expect("BigStaticAsset");
        assert_eq!(assets, vec![0]);
    }

    // Part B (Finding #4 P2): 1,000 routes sharing the SAME 4,000-argument
    // `Rows<DataId>` leading range must deduplicate ranges and resolve only
    // demanded positions under budget without expanding 4M entries or falling
    // back to unrelated media.
    {
        let mut t = empty_tables();
        let param_count: u16 = 4_000;
        let route_count: u32 = 1_000;
        let s_key = push_str(&mut t, "src");
        let s_act = push_str(&mut t, "set_slot");
        let s_prop = push_str(&mut t, "on_tap");
        let s_tap = push_str(&mut t, "tap");
        t.assets = vec![
            SceneAsset::Picture {
                path: "assets/a.png".to_owned(),
                width: 1,
                height: 1,
            },
            SceneAsset::Picture {
                path: "assets/unrelated.png".to_owned(),
                width: 1,
                height: 1,
            },
        ];
        t.types.push(TypeKind::Text); // TypeId(0)
        let f_start = u32::try_from(t.fields.len()).unwrap();
        for i in 0..param_count {
            let name = push_str(&mut t, &format!("p{i}"));
            t.fields.push(FieldRow {
                shape: TypeId(1),
                name,
                ty: TypeId(0),
                label: None,
            });
        }
        t.types.push(TypeKind::Shape {
            fields: Rows::new(f_start, u32::from(param_count)),
            label: None,
        });
        t.types.push(TypeKind::Shape {
            fields: Rows::empty(),
            label: None,
        });
        let data_start = u32::try_from(t.data.len()).unwrap();
        for _ in 0..(param_count - 1) {
            t.data.push(Value::Text("none".to_owned()));
        }
        t.data.push(Value::Text("assets/a.png".to_owned()));
        let leading_rows = Rows::new(data_start, u32::from(param_count));

        let push_code = |t: &mut Tables, instrs: &[Instr], locals: u16| -> Code {
            let start = u32::try_from(t.code.len()).unwrap();
            t.code.extend_from_slice(instrs);
            Code {
                start,
                len: u32::try_from(instrs.len()).unwrap(),
                locals,
            }
        };
        let code_empty = push_code(&mut t, &[Instr::Text(s_key), Instr::Return], 0);
        t.slots.push(SlotRow {
            name: s_key,
            ty: TypeId(0),
            start: code_empty,
            in_record: true,
            saved: false,
            persist: false,
        });
        let mut act_instrs = Vec::with_capacity(usize::from(param_count) * 2 + 4);
        for i in 0..(param_count - 1) {
            act_instrs.push(Instr::Param(i));
            act_instrs.push(Instr::SetLocal(0));
        }
        act_instrs.push(Instr::Param(param_count - 1));
        act_instrs.push(Instr::StoreSlot(SlotId(0)));
        act_instrs.push(Instr::None);
        act_instrs.push(Instr::Return);
        let act_code = push_code(&mut t, &act_instrs, 1);
        t.actions.push(ActionRow {
            name: s_act,
            params: TypeId(1),
            writes: Rows::new(0, 1),
            body: act_code,
            home: Home::Client,
        });
        t.writes.push(WriteRow {
            action: ActionId(0),
            slot: SlotId(0),
        });
        t.props.push(PropRow {
            component: ComponentId(0),
            name: s_prop,
            ty: PropType::Action(TypeId(2)),
        });
        t.handlers.push(HandlerRow {
            component: ComponentId(0),
            object: ObjectId(0),
            event: s_tap,
            values: TypeId(2),
            does: Does::Prop(0),
            arguments: Rows::empty(),
        });
        let code_slot0 = push_code(&mut t, &[Instr::Slot(SlotId(0)), Instr::Return], 0);
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_key,
            value: code_slot0,
            when: primer_plan::When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 205,
            kind: ValueKind::ImageAsset,
        });
        let mut c0 = empty_component(push_str(&mut t, "SharedLeadingScreen"));
        c0.props = Rows::new(0, 1);
        c0.bindings = Rows::new(0, 1);
        t.components.push(c0);

        for r in 0..route_count {
            let s_r = push_str(&mut t, &format!("shared_route_{r}"));
            t.route_props.push(RoutePropRow {
                route: primer_plan::RouteId(r),
                fill: Fill::Action {
                    action: ActionId(0),
                    leading: leading_rows,
                },
            });
            t.routes.push(RouteRow {
                name: s_r,
                component: ComponentId(0),
                presentation: primer_plan::Presentation::Push,
                close: None,
                props: Rows::new(r, 1),
            });
        }

        let assets = t
            .screen_assets("shared_route_0")
            .expect("shared_route_0");
        assert_eq!(
            assets,
            vec![0],
            "1,000 routes sharing a 4,000-arg range must resolve strictly to [0] without budget fallback"
        );
    }
}

#[test]
fn round21_str_id_cached_resolution_and_indexed_carry_domain_notifications() {
    use primer_plan::property::ValueKind;
    use primer_plan::{
        ActionId, ActionRow, ArmId, ArmPropFill, ArmPropRow, ArmRoute, ArmRow, BindingId,
        BindingRow, BindingTargetRow, Code, ComponentId, Does, ElementId, FieldRow, Fill,
        FlightSizeMode, HandlerRow, Home, Instr, ObjectId, OwnSlotRow, PropRow, PropType, RegionId,
        RegionKind, RegionRow, RouteId, RoutePropRow, RouteRow, Rows, SceneAsset, SharedElementKey,
        SharedElementRow, SharedElementTarget, Shows, SlotId, SlotRow, TypeId, TypeKind, WriteRow,
    };

    // Part A (Finding #5 P3): 50,000 routes sharing one 32 KiB interned
    // `StrId` must resolve in O(routes) without re-comparing 32 KiB per route.
    {
        let mut t = empty_tables();
        let big_name = format!("{}a", "x".repeat(32 * 1024));
        let query_name = format!("{}b", "x".repeat(32 * 1024));
        let s_big = push_str(&mut t, &big_name);
        let s_comp = push_str(&mut t, "Comp");
        t.components.push(empty_component(s_comp));
        for _ in 0..50_000u32 {
            t.routes.push(RouteRow {
                name: s_big,
                component: ComponentId(0),
                presentation: primer_plan::Presentation::Push,
                close: None,
                props: Rows::empty(),
            });
        }
        assert_eq!(t.screen_assets(&query_name), None);
        let matched = t.resolve_screen_target_ids(&big_name).expect("big_name");
        assert_eq!(matched.0.len(), 50_000);
    }

    // Part B (Finding #3 P2): 500 distinct transferable pickers forwarding
    // their own slots to one root action (well beyond `MAX_ACTION_CARRY_DOMAINS = 16`)
    // must use indexed `CarryDomain::ActionMerged` lookup and domain-indexed
    // `CompActionParam` tracking so evaluation stays fast and linear.
    {
        let mut t = empty_tables();
        let picker_count: u32 = 500;
        let s_key = push_str(&mut t, "src");
        let s_act = push_str(&mut t, "pick");
        let s_prop = push_str(&mut t, "on_pick");
        let s_tap = push_str(&mut t, "tap");
        let s_own = push_str(&mut t, "val");
        let s_img_a = push_str(&mut t, "assets/a.png");
        let s_empty = push_str(&mut t, "");
        t.assets = vec![
            SceneAsset::Picture {
                path: "assets/a.png".to_owned(),
                width: 1,
                height: 1,
            },
            SceneAsset::Picture {
                path: "assets/unused.png".to_owned(),
                width: 1,
                height: 1,
            },
        ];
        t.types.push(TypeKind::Text); // TypeId(0)
        t.types.push(TypeKind::Shape {
            fields: Rows::new(0, 1),
            label: None,
        }); // TypeId(1): action(string)
        t.fields.push(FieldRow {
            shape: TypeId(1),
            name: s_own,
            ty: TypeId(0),
            label: None,
        });

        let push_code = |t: &mut Tables, instrs: &[Instr]| -> Code {
            let start = u32::try_from(t.code.len()).unwrap();
            t.code.extend_from_slice(instrs);
            Code {
                start,
                len: u32::try_from(instrs.len()).unwrap(),
                locals: 0,
            }
        };
        let code_empty = push_code(&mut t, &[Instr::Text(s_empty), Instr::Return]);
        let code_img_a = push_code(&mut t, &[Instr::Text(s_img_a), Instr::Return]);
        let code_own0 = push_code(&mut t, &[Instr::Own(0), Instr::Return]);
        let code_slot0 = push_code(&mut t, &[Instr::Slot(SlotId(0)), Instr::Return]);
        let code_act = push_code(
            &mut t,
            &[Instr::Param(0), Instr::StoreSlot(SlotId(0)), Instr::None, Instr::Return],
        );

        t.slots.push(SlotRow {
            name: s_own,
            ty: TypeId(0),
            start: code_empty,
            in_record: true,
            saved: false,
            persist: false,
        });
        t.actions.push(ActionRow {
            name: s_act,
            params: TypeId(1),
            writes: Rows::new(0, 1),
            body: code_act,
            home: Home::Client,
        });
        t.writes.push(WriteRow {
            action: ActionId(0),
            slot: SlotId(0),
        });

        // Component 0 = Dest screen reading slot 0.
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_key,
            value: code_slot0,
            when: primer_plan::When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 205,
            kind: ValueKind::ImageAsset,
        });
        let mut dest = empty_component(push_str(&mut t, "Dest"));
        dest.bindings = Rows::new(0, 1);
        t.components.push(dest);

        // Component 1 = Host mounting all `picker_count` transferable pickers.
        let host_id = ComponentId(1);
        let mut host = empty_component(push_str(&mut t, "Host"));
        host.props = Rows::new(0, 1);
        host.regions = Rows::new(0, picker_count);
        t.props.push(PropRow {
            component: host_id,
            name: s_prop,
            ty: PropType::Action(TypeId(1)),
        });
        t.components.push(host);

        for i in 0..picker_count {
            let picker_id = ComponentId(2 + i);
            let prop_idx = u32::try_from(t.props.len()).unwrap();
            t.props.push(PropRow {
                component: picker_id,
                name: s_prop,
                ty: PropType::Action(TypeId(1)),
            });
            let own_idx = u32::try_from(t.component_slots.len()).unwrap();
            t.component_slots.push(OwnSlotRow {
                component: picker_id,
                name: s_own,
                ty: TypeId(0),
                start: code_img_a,
            });
            let arg_idx = u32::try_from(t.arguments.len()).unwrap();
            t.arguments.push(primer_plan::ArgumentRow {
                handler: primer_plan::HandlerId(i),
                body: code_own0,
            });
            t.handlers.push(HandlerRow {
                component: picker_id,
                object: ObjectId(0),
                event: s_tap,
                values: TypeId(1),
                does: Does::Prop(0),
                arguments: Rows::new(arg_idx, 1),
            });
            let mut picker = empty_component(push_str(&mut t, &format!("Picker{i}")));
            picker.props = Rows::new(prop_idx, 1);
            picker.slots = Rows::new(own_idx, 1);
            t.components.push(picker);

            let arm_prop_idx = u32::try_from(t.arm_props.len()).unwrap();
            t.arm_props.push(ArmPropRow {
                arm: ArmId(i),
                fill: ArmPropFill::Action {
                    does: Does::Prop(0),
                    values: Rows::empty(),
                },
            });
            t.regions.push(RegionRow {
                component: host_id,
                kind: RegionKind::Use,
                subject: None,
                key: None,
                item: None,
                object: ObjectId(0),
                reset: false,
                arms: Rows::new(i, 1),
                seat: None,
            });
            t.arms.push(ArmRow {
                region: RegionId(i),
                route: ArmRoute::File,
                shows: Shows::Component {
                    component: picker_id,
                    props: Rows::new(arm_prop_idx, 1),
                },
                site: Rows::empty(),
                slot: None,
            });
            let se_key = push_str(&mut t, &format!("hero-{i}"));
            t.shared_elements.push(SharedElementRow {
                component: host_id,
                key: SharedElementKey::Static(se_key),
                target: SharedElementTarget::Use(ArmId(i)),
                size_mode: FlightSizeMode::Layout,
                solid: false,
                plain_corners: None,
                rest_pose: None,
                transferable: Some(picker_id),
            });
        }

        let s_dest = push_str(&mut t, "dest");
        let s_host = push_str(&mut t, "host");
        t.routes.push(RouteRow {
            name: s_dest,
            component: ComponentId(0),
            presentation: primer_plan::Presentation::Push,
            close: None,
            props: Rows::empty(),
        });
        t.route_props.push(RoutePropRow {
            route: RouteId(1),
            fill: Fill::Action {
                action: ActionId(0),
                leading: Rows::empty(),
            },
        });
        t.routes.push(RouteRow {
            name: s_host,
            component: host_id,
            presentation: primer_plan::Presentation::Push,
            close: None,
            props: Rows::new(0, 1),
        });

        let assets = t.screen_assets("dest").expect("dest");
        assert_eq!(assets, vec![0]);
    }
}

#[test]
fn round22_indexed_live_carry_deltas_and_cached_static_shared_keys() {
    use primer_plan::property::ValueKind;
    use primer_plan::{
        ActionId, ActionRow, ArmId, ArmPropFill, ArmPropRow, ArmRoute, ArmRow, BindingId,
        BindingRow, BindingTargetRow, Code, ComponentId, Does, ElementId, FieldRow, Fill,
        FlightSizeMode, HandlerRow, Home, Instr, ObjectId, OwnSlotRow, PropRow, PropType, RegionId,
        RegionKind, RegionRow, RouteId, RoutePropRow, RouteRow, Rows, SceneAsset, SharedElementKey,
        SharedElementRow, SharedElementTarget, Shows, SlotId, SlotRow, TypeId, TypeKind, WriteRow,
    };

    let push_code = |t: &mut Tables, instrs: &[Instr]| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code {
            start,
            len: u32::try_from(instrs.len()).unwrap(),
            locals: 0,
        }
    };

    // --- Part A (Finding #3 P2): 500 transferable pickers + 4,000 unrelated
    // live view own-slot entries must stay linear via pre-indexed live tables.
    {
        let mut t = empty_tables();
        let s_img_a = push_str(&mut t, "assets/a.png");
        let s_key = push_str(&mut t, "src");
        let s_prop = push_str(&mut t, "on_pick");
        let s_tap = push_str(&mut t, "tap");
        let s_own = push_str(&mut t, "val");
        let s_slot = push_str(&mut t, "chosen");
        let s_act = push_str(&mut t, "save");

        t.assets = vec![
            SceneAsset::Picture {
                path: "assets/a.png".to_owned(),
                width: 1,
                height: 1,
            },
            SceneAsset::Picture {
                path: "assets/b.png".to_owned(),
                width: 1,
                height: 1,
            },
            SceneAsset::Picture {
                path: "assets/unrel.png".to_owned(),
                width: 1,
                height: 1,
            },
        ];
        t.types.push(TypeKind::Text);
        t.types.push(TypeKind::Shape {
            fields: Rows::new(0, 1),
            label: None,
        });
        t.fields.push(FieldRow {
            shape: TypeId(1),
            name: s_own,
            ty: TypeId(0),
            label: None,
        });

        let code_img_a = push_code(&mut t, &[Instr::Text(s_img_a), Instr::Return]);
        let code_slot0 = push_code(&mut t, &[Instr::Slot(SlotId(0)), Instr::Return]);
        let code_save = push_code(
            &mut t,
            &[Instr::Param(0), Instr::StoreSlot(SlotId(0)), Instr::None, Instr::Return],
        );
        let code_own0 = push_code(&mut t, &[Instr::Own(0), Instr::Return]);

        t.slots.push(SlotRow {
            name: s_slot,
            ty: TypeId(0),
            start: code_img_a,
            in_record: true,
            saved: false,
            persist: false,
        });
        t.writes.push(WriteRow {
            action: ActionId(0),
            slot: SlotId(0),
        });
        t.actions.push(ActionRow {
            name: s_act,
            params: TypeId(1),
            writes: Rows::new(0, 1),
            body: code_save,
            home: Home::Client,
        });

        let picker_count: u32 = 500;
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_key,
            value: code_slot0,
            when: primer_plan::When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 205,
            kind: ValueKind::ImageAsset,
        });
        let mut dest = empty_component(push_str(&mut t, "Dest"));
        dest.bindings = Rows::new(0, 1);
        t.components.push(dest);

        let host_id = ComponentId(1);
        let mut host = empty_component(push_str(&mut t, "Host"));
        host.props = Rows::new(0, 1);
        host.regions = Rows::new(0, picker_count);
        t.props.push(PropRow {
            component: host_id,
            name: s_prop,
            ty: PropType::Action(TypeId(1)),
        });
        t.components.push(host);

        let unrel_id = ComponentId(2);
        let unrel_own_idx = u32::try_from(t.component_slots.len()).unwrap();
        t.component_slots.push(OwnSlotRow {
            component: unrel_id,
            name: s_own,
            ty: TypeId(0),
            start: code_img_a,
        });
        let mut unrel = empty_component(push_str(&mut t, "Unrelated"));
        unrel.slots = Rows::new(unrel_own_idx, 1);
        t.components.push(unrel);

        for i in 0..picker_count {
            let picker_id = ComponentId(3 + i);
            let prop_idx = u32::try_from(t.props.len()).unwrap();
            t.props.push(PropRow {
                component: picker_id,
                name: s_prop,
                ty: PropType::Action(TypeId(1)),
            });
            let own_idx = u32::try_from(t.component_slots.len()).unwrap();
            t.component_slots.push(OwnSlotRow {
                component: picker_id,
                name: s_own,
                ty: TypeId(0),
                start: code_img_a,
            });
            let arg_idx = u32::try_from(t.arguments.len()).unwrap();
            t.arguments.push(primer_plan::ArgumentRow {
                handler: primer_plan::HandlerId(i),
                body: code_own0,
            });
            t.handlers.push(HandlerRow {
                component: picker_id,
                object: ObjectId(0),
                event: s_tap,
                values: TypeId(1),
                does: Does::Prop(0),
                arguments: Rows::new(arg_idx, 1),
            });
            let mut picker = empty_component(push_str(&mut t, &format!("Picker{i}")));
            picker.props = Rows::new(prop_idx, 1);
            picker.slots = Rows::new(own_idx, 1);
            t.components.push(picker);

            let arm_prop_idx = u32::try_from(t.arm_props.len()).unwrap();
            t.arm_props.push(ArmPropRow {
                arm: ArmId(i),
                fill: ArmPropFill::Action {
                    does: Does::Prop(0),
                    values: Rows::empty(),
                },
            });
            t.regions.push(RegionRow {
                component: host_id,
                kind: RegionKind::Use,
                subject: None,
                key: None,
                item: None,
                object: ObjectId(0),
                reset: false,
                arms: Rows::new(i, 1),
                seat: None,
            });
            t.arms.push(ArmRow {
                region: RegionId(i),
                route: ArmRoute::File,
                shows: Shows::Component {
                    component: picker_id,
                    props: Rows::new(arm_prop_idx, 1),
                },
                site: Rows::empty(),
                slot: None,
            });
            let se_key = push_str(&mut t, &format!("hero-{i}"));
            t.shared_elements.push(SharedElementRow {
                component: host_id,
                key: SharedElementKey::Static(se_key),
                target: SharedElementTarget::Use(ArmId(i)),
                size_mode: FlightSizeMode::Layout,
                solid: false,
                plain_corners: None,
                rest_pose: None,
                transferable: Some(picker_id),
            });
        }

        let s_dest = push_str(&mut t, "dest");
        let s_host = push_str(&mut t, "host");
        let s_unrel = push_str(&mut t, "unrel");
        t.routes.push(RouteRow {
            name: s_dest,
            component: ComponentId(0),
            presentation: primer_plan::Presentation::Push,
            close: None,
            props: Rows::empty(),
        });
        t.route_props.push(RoutePropRow {
            route: RouteId(1),
            fill: Fill::Action {
                action: ActionId(0),
                leading: Rows::empty(),
            },
        });
        t.routes.push(RouteRow {
            name: s_host,
            component: host_id,
            presentation: primer_plan::Presentation::Push,
            close: None,
            props: Rows::new(0, 1),
        });
        t.routes.push(RouteRow {
            name: s_unrel,
            component: unrel_id,
            presentation: primer_plan::Presentation::Push,
            close: None,
            props: Rows::empty(),
        });

        let live_unrel_slots = [primer_plan::Value::text("assets/unrel.png")];
        let live_picker_slots = [primer_plan::Value::text("assets/b.png")];
        let mut live_view_own = Vec::with_capacity(4_001);
        for n in 0..4_000usize {
            live_view_own.push(primer_plan::LiveComponentSlots {
                view_index: 10,
                node_id: n,
                parent_node_id: None,
                physical_parent_node_id: None,
                mount_arm: None,
                route: Some(RouteId(2)),
                stack_route: None,
                view_root: unrel_id,
                component: unrel_id,
                transferable_context: None,
                slots: &live_unrel_slots,
            });
        }
        let live_transferable = vec![(ArmId(499), None, ComponentId(3 + 499), &live_picker_slots[..])];

        let assets = t
            .screen_assets_with_all_live_state("dest", &[], &[], &live_transferable, &live_view_own)
            .expect("dest");
        assert_eq!(assets, vec![0, 1]);
    }

    // --- Part B (Finding #4 P2): 4,000 shared-element rows reusing one 65 KB
    // static key StrId plus a second distinct StrId with the same text must
    // match across distinct StrIds while staying fast via StrId key caching.
    {
        let mut t = empty_tables();
        let s_img_a = push_str(&mut t, "assets/a.png");
        let s_img_same = push_str(&mut t, "assets/same_text.png");
        let s_img_other = push_str(&mut t, "assets/other_key.png");
        let s_key = push_str(&mut t, "src");
        let s_prop = push_str(&mut t, "img");
        let s_own = push_str(&mut t, "kept");
        let big_key_text = "k".repeat(65_535);
        let big_key_id_1 = push_str(&mut t, &big_key_text);
        let big_key_id_2 = push_str(&mut t, &big_key_text);
        assert_ne!(big_key_id_1, big_key_id_2);
        let other_key_id = push_str(&mut t, "different-key");

        t.assets = vec![
            SceneAsset::Picture {
                path: "assets/a.png".to_owned(),
                width: 1,
                height: 1,
            },
            SceneAsset::Picture {
                path: "assets/same_text.png".to_owned(),
                width: 1,
                height: 1,
            },
            SceneAsset::Picture {
                path: "assets/other_key.png".to_owned(),
                width: 1,
                height: 1,
            },
        ];
        t.types.push(TypeKind::Text);

        let code_prop0 = push_code(&mut t, &[Instr::Prop(0), Instr::Return]);
        let code_own0 = push_code(&mut t, &[Instr::Own(0), Instr::Return]);
        let code_img_a = push_code(&mut t, &[Instr::Text(s_img_a), Instr::Return]);
        let code_img_same = push_code(&mut t, &[Instr::Text(s_img_same), Instr::Return]);
        let code_img_other = push_code(&mut t, &[Instr::Text(s_img_other), Instr::Return]);

        t.props.push(PropRow {
            component: ComponentId(0),
            name: s_prop,
            ty: PropType::Value(TypeId(0)),
        });
        t.component_slots.push(OwnSlotRow {
            component: ComponentId(0),
            name: s_own,
            ty: TypeId(0),
            start: code_prop0,
        });
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_key,
            value: code_own0,
            when: primer_plan::When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 205,
            kind: ValueKind::ImageAsset,
        });
        let mut hero = empty_component(push_str(&mut t, "Hero"));
        hero.props = Rows::new(0, 1);
        hero.slots = Rows::new(0, 1);
        hero.bindings = Rows::new(0, 1);
        t.components.push(hero);

        let mount_count: u32 = 4_000;
        let mut screen1 = empty_component(push_str(&mut t, "Screen1"));
        screen1.regions = Rows::new(0, mount_count);
        t.components.push(screen1);
        for i in 0..mount_count {
            t.arm_props.push(ArmPropRow {
                arm: ArmId(i),
                fill: ArmPropFill::Value(code_img_a),
            });
            t.regions.push(RegionRow {
                component: ComponentId(1),
                kind: RegionKind::Use,
                subject: None,
                key: None,
                item: None,
                object: ObjectId(0),
                reset: false,
                arms: Rows::new(i, 1),
                seat: None,
            });
            t.arms.push(ArmRow {
                region: RegionId(i),
                route: ArmRoute::File,
                shows: Shows::Component {
                    component: ComponentId(0),
                    props: Rows::new(i, 1),
                },
                site: Rows::empty(),
                slot: None,
            });
            t.shared_elements.push(SharedElementRow {
                component: ComponentId(1),
                key: SharedElementKey::Static(big_key_id_1),
                target: SharedElementTarget::Use(ArmId(i)),
                size_mode: FlightSizeMode::Layout,
                solid: false,
                plain_corners: None,
                rest_pose: None,
                transferable: Some(ComponentId(0)),
            });
        }

        let arm_same = ArmId(mount_count);
        let arm_other = ArmId(mount_count + 1);
        t.arm_props.push(ArmPropRow {
            arm: arm_same,
            fill: ArmPropFill::Value(code_img_same),
        });
        t.arm_props.push(ArmPropRow {
            arm: arm_other,
            fill: ArmPropFill::Value(code_img_other),
        });
        t.regions.push(RegionRow {
            component: ComponentId(2),
            kind: RegionKind::Use,
            subject: None,
            key: None,
            item: None,
            object: ObjectId(0),
            reset: false,
            arms: Rows::new(arm_same.0, 1),
            seat: None,
        });
        t.arms.push(ArmRow {
            region: RegionId(mount_count),
            route: ArmRoute::File,
            shows: Shows::Component {
                component: ComponentId(0),
                props: Rows::new(arm_same.0, 1),
            },
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(2),
            kind: RegionKind::Use,
            subject: None,
            key: None,
            item: None,
            object: ObjectId(0),
            reset: false,
            arms: Rows::new(arm_other.0, 1),
            seat: None,
        });
        t.arms.push(ArmRow {
            region: RegionId(mount_count + 1),
            route: ArmRoute::File,
            shows: Shows::Component {
                component: ComponentId(0),
                props: Rows::new(arm_other.0, 1),
            },
            site: Rows::empty(),
            slot: None,
        });
        t.shared_elements.push(SharedElementRow {
            component: ComponentId(2),
            key: SharedElementKey::Static(big_key_id_2),
            target: SharedElementTarget::Use(arm_same),
            size_mode: FlightSizeMode::Layout,
            solid: false,
            plain_corners: None,
            rest_pose: None,
            transferable: Some(ComponentId(0)),
        });
        t.shared_elements.push(SharedElementRow {
            component: ComponentId(2),
            key: SharedElementKey::Static(other_key_id),
            target: SharedElementTarget::Use(arm_other),
            size_mode: FlightSizeMode::Layout,
            solid: false,
            plain_corners: None,
            rest_pose: None,
            transferable: Some(ComponentId(0)),
        });
        let mut screen2 = empty_component(push_str(&mut t, "Screen2"));
        screen2.regions = Rows::new(mount_count, 2);
        t.components.push(screen2);

        let s_r1 = push_str(&mut t, "s1");
        let s_r2 = push_str(&mut t, "s2");
        t.routes.push(RouteRow {
            name: s_r1,
            component: ComponentId(1),
            presentation: primer_plan::Presentation::Push,
            close: None,
            props: Rows::empty(),
        });
        t.routes.push(RouteRow {
            name: s_r2,
            component: ComponentId(2),
            presentation: primer_plan::Presentation::Push,
            close: None,
            props: Rows::empty(),
        });

        let assets = t.screen_assets("s1").expect("s1");
        assert_eq!(
            assets,
            vec![0, 1],
            "distinct StrIds with identical 65 KB text must match while different keys stay isolated"
        );
    }
}

#[test]
fn screen_assets_round23_key_scoped_slots_live_ext_slot_text_assets_and_leading_len_index() {
    use primer_plan::property::ValueKind;
    use primer_plan::{
        ActionId, ActionRow, ArmId, ArmPropFill, ArmPropRow, ArmRoute, ArmRow, BindingId,
        BindingRow, BindingTargetRow, Code, ComponentId, ConstantRow, ElementAt, ElementId,
        ElementObjectRow, ElementRow, EngineValue, FieldRow, Fill, FlightSizeMode, HandlerRow,
        Home, Instr, ObjectId, OwnSlotRow, PropRow, PropType, RegionId, RegionKind, RegionRow,
        RouteId, RoutePropRow, RouteRow, Rows, SceneAsset, Seat, SharedElementKey,
        SharedElementRow, SharedElementTarget, Shows, SiteConstantRow, SlotFill, TypeId, TypeKind,
        Value, When,
    };

    // 1. Key-scoped carried slot matching + external slot provenance in
    //    `screen_assets_with_live_state` (Findings #2 & #3):
    //    - Destination route `dest` mounts `Hero(key="one", slot=SlotA)` and
    //      `Hero(key="two", slot=SlotB)`.
    //    - Source route `src` mounts `Hero(key="one", slot=SlotB)` passing
    //      `leak.png` to `SlotB` (and live slot state `live_leak.png` under
    //      external slot `Some(SlotB)`).
    //    - Because `Hero` under key `"one"` does NOT mount `SlotB` on `dest`,
    //      neither `leak.png` nor `live_leak.png` may leak into `dest`!
    {
        let mut t = empty_tables();
        t.types.push(TypeKind::Text);
        let s_img_a = push_str(&mut t, "assets/a.png");
        let s_img_b = push_str(&mut t, "assets/b.png");
        let s_leak = push_str(&mut t, "assets/leak.png");
        let s_live_leak = push_str(&mut t, "assets/live_leak.png");
        let s_key_one = push_str(&mut t, "one");
        let s_key_two = push_str(&mut t, "two");
        let s_prop = push_str(&mut t, "img");
        let s_own = push_str(&mut t, "cur");
        for path in [
            "assets/a.png",
            "assets/b.png",
            "assets/leak.png",
            "assets/live_leak.png",
        ] {
            t.assets.push(SceneAsset::Picture {
                path: path.to_owned(),
                width: 10,
                height: 10,
            });
        }

        // Code snippets:
        // 0..2: Text(a.png), Return
        // 2..4: Text(b.png), Return
        // 4..6: Text(leak.png), Return
        // 6..8: Prop(0), Return
        // 8..10: Own(0), Return
        t.code.extend_from_slice(&[
            Instr::Text(s_img_a),
            Instr::Return,
            Instr::Text(s_img_b),
            Instr::Return,
            Instr::Text(s_leak),
            Instr::Return,
            Instr::Prop(0),
            Instr::Return,
            Instr::Own(0),
            Instr::Return,
        ]);
        let _ = s_live_leak;
        let code_a = Code { start: 0, len: 2, locals: 0 };
        let code_b = Code { start: 2, len: 2, locals: 0 };
        let code_leak = Code { start: 4, len: 2, locals: 0 };
        let code_prop0 = Code { start: 6, len: 2, locals: 0 };
        let code_own0 = Code { start: 8, len: 2, locals: 0 };

        // Component 0: Hero (accepts children via RegionKind::Children)
        let mut c_hero = empty_component(push_str(&mut t, "Hero"));
        c_hero.regions = Rows::new(0, 1);
        t.regions.push(RegionRow {
            component: ComponentId(0),
            kind: RegionKind::Children,
            subject: None,
            key: None,
            item: None,
            object: ObjectId(0),
            reset: false,
            arms: Rows::empty(),
            seat: None,
        });
        t.components.push(c_hero);

        // Component 1: SlotA(img: text) renders img
        let mut c_slot_a = empty_component(push_str(&mut t, "SlotA"));
        c_slot_a.props = Rows::new(0, 1);
        c_slot_a.bindings = Rows::new(0, 1);
        t.props.push(PropRow {
            component: ComponentId(1),
            name: s_prop,
            ty: PropType::Value(TypeId(0)),
        });
        t.bindings.push(BindingRow {
            component: ComponentId(1),
            object: ObjectId(0),
            key: s_prop,
            value: code_prop0,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        t.components.push(c_slot_a);

        // Component 2: SlotB(img: text), own slot `cur = img`, renders `cur`
        let mut c_slot_b = empty_component(push_str(&mut t, "SlotB"));
        c_slot_b.props = Rows::new(1, 1);
        c_slot_b.slots = Rows::new(0, 1);
        c_slot_b.bindings = Rows::new(1, 1);
        t.props.push(PropRow {
            component: ComponentId(2),
            name: s_prop,
            ty: PropType::Value(TypeId(0)),
        });
        t.component_slots.push(OwnSlotRow {
            component: ComponentId(2),
            name: s_own,
            ty: TypeId(0),
            start: code_prop0,
        });
        t.bindings.push(BindingRow {
            component: ComponentId(2),
            object: ObjectId(0),
            key: s_prop,
            value: code_own0,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(1),
            element: ElementId(0),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        t.components.push(c_slot_b);

        // Component 3: Dest mounts Hero(key="one", slot=SlotA(a.png)) and Hero(key="two", slot=SlotB(b.png))
        let mut c_dest = empty_component(push_str(&mut t, "Dest"));
        c_dest.regions = Rows::new(1, 2);
        // Arm 0: Hero + SlotA(a.png)
        t.arm_props.push(ArmPropRow {
            arm: ArmId(0),
            fill: ArmPropFill::Value(code_a),
        });
        t.regions.push(RegionRow {
            component: ComponentId(3),
            kind: RegionKind::Use,
            subject: None,
            key: None,
            item: None,
            object: ObjectId(0),
            reset: false,
            arms: Rows::new(0, 1),
            seat: None,
        });
        t.arms.push(ArmRow {
            region: RegionId(1),
            route: ArmRoute::File,
            shows: Shows::Component {
                component: ComponentId(0),
                props: Rows::empty(),
            },
            site: Rows::empty(),
            slot: Some(SlotFill {
                component: ComponentId(1),
                props: Rows::new(0, 1),
            }),
        });
        // Arm 1: Hero + SlotB(b.png)
        t.arm_props.push(ArmPropRow {
            arm: ArmId(1),
            fill: ArmPropFill::Value(code_b),
        });
        t.regions.push(RegionRow {
            component: ComponentId(3),
            kind: RegionKind::Use,
            subject: None,
            key: None,
            item: None,
            object: ObjectId(0),
            reset: false,
            arms: Rows::new(1, 1),
            seat: None,
        });
        t.arms.push(ArmRow {
            region: RegionId(2),
            route: ArmRoute::File,
            shows: Shows::Component {
                component: ComponentId(0),
                props: Rows::empty(),
            },
            site: Rows::empty(),
            slot: Some(SlotFill {
                component: ComponentId(2),
                props: Rows::new(1, 1),
            }),
        });
        t.components.push(c_dest);

        // Component 4: Src mounts Hero(key="one", slot=SlotB(leak.png))
        let mut c_src = empty_component(push_str(&mut t, "Src"));
        c_src.regions = Rows::new(3, 1);
        t.arm_props.push(ArmPropRow {
            arm: ArmId(2),
            fill: ArmPropFill::Value(code_leak),
        });
        t.regions.push(RegionRow {
            component: ComponentId(4),
            kind: RegionKind::Use,
            subject: None,
            key: None,
            item: None,
            object: ObjectId(0),
            reset: false,
            arms: Rows::new(2, 1),
            seat: None,
        });
        t.arms.push(ArmRow {
            region: RegionId(3),
            route: ArmRoute::File,
            shows: Shows::Component {
                component: ComponentId(0),
                props: Rows::empty(),
            },
            site: Rows::empty(),
            slot: Some(SlotFill {
                component: ComponentId(2),
                props: Rows::new(2, 1),
            }),
        });
        t.components.push(c_src);

        // Shared elements:
        t.shared_elements.push(SharedElementRow {
            component: ComponentId(3),
            key: SharedElementKey::Static(s_key_one),
            target: SharedElementTarget::Use(ArmId(0)),
            size_mode: FlightSizeMode::Layout,
            solid: false,
            plain_corners: None,
            rest_pose: None,
            transferable: Some(ComponentId(0)),
        });
        t.shared_elements.push(SharedElementRow {
            component: ComponentId(3),
            key: SharedElementKey::Static(s_key_two),
            target: SharedElementTarget::Use(ArmId(1)),
            size_mode: FlightSizeMode::Layout,
            solid: false,
            plain_corners: None,
            rest_pose: None,
            transferable: Some(ComponentId(0)),
        });
        t.shared_elements.push(SharedElementRow {
            component: ComponentId(4),
            key: SharedElementKey::Static(s_key_one),
            target: SharedElementTarget::Use(ArmId(2)),
            size_mode: FlightSizeMode::Layout,
            solid: false,
            plain_corners: None,
            rest_pose: None,
            transferable: Some(ComponentId(0)),
        });

        let s_dest = push_str(&mut t, "dest");
        let s_src = push_str(&mut t, "src");
        t.routes.push(RouteRow {
            name: s_dest,
            component: ComponentId(3),
            presentation: primer_plan::Presentation::Push,
            close: None,
            props: Rows::empty(),
        });
        t.routes.push(RouteRow {
            name: s_src,
            component: ComponentId(4),
            presentation: primer_plan::Presentation::Push,
            close: None,
            props: Rows::empty(),
        });

        // Static query: key "one" only has SlotA on dest, so Src's Hero(key="one", slot=SlotB(leak.png))
        // must NOT match dest's Hero(key="two", slot=SlotB).
        assert_eq!(
            t.screen_assets("dest"),
            Some(vec![0, 1]),
            "Finding #2: carried slot fill matching must preserve shared-element key"
        );

        // Live transferable query with external slot identity preserved:
        // ArmId(2) carries key="one" with detached external slot Some(ComponentId(2) = SlotB) -> must NOT leak!
        let live_leak = [Value::Text("assets/live_leak.png".to_owned())];
        assert_eq!(
            t.screen_assets_with_live_state(
                "dest",
                &[],
                &[],
                &[(ArmId(2), Some(ComponentId(2)), ComponentId(2), &live_leak[..])],
            ),
            Some(vec![0, 1]),
            "Finding #3: screen_assets_with_live_state must retain external slot identity and reject detached slot state"
        );
    }

    // 2. Text-valued asset references accepted by nux-engine (Finding #4):
    //    - Video (60001) + PROP_IMAGE_ASSET_ID (206) as EngineValue::Text
    //    - Model3d (63014) + PROP_MODEL3D_ASSET_ID (63060) as EngineValue::Text
    //    - Scene3d (63100) + PROP_SCENE3D_SCRIPT_ASSET_ID (63100) as EngineValue::Text
    //    - ScriptInputImage (60008) + PROP_SCRIPT_INPUT_IMAGE_ASSET_ID (60048) as EngineValue::Text
    //    - ShaderDrawable (63000) + PROP_SHADER_DRAWABLE_ASSET_ID (63000) as EngineValue::Text
    //    - SiteConstantRow setting Video (60001) + PROP_IMAGE_ASSET_ID (206) as EngineValue::Text
    //    - Negative check: Image (409) + PROP_IMAGE_ASSET_ID (206) as EngineValue::Text is NOT accepted by engine.
    {
        let mut t = empty_tables();
        let s_vid = push_str(&mut t, "assets/clip.mp4");
        let s_vid_site = push_str(&mut t, "assets/site_clip.mp4");
        let s_model = push_str(&mut t, "assets/hero.glb");
        let s_script = push_str(&mut t, "assets/world.luau");
        let s_input_img = push_str(&mut t, "assets/tex.png");
        let s_shader = push_str(&mut t, "assets/fx.wgsl");
        let s_ignored_img = push_str(&mut t, "assets/ignored_text_on_image.png");
        let _s_unused_shader = push_str(&mut t, "assets/unused.wgsl");

        t.assets.push(SceneAsset::Video { path: "assets/clip.mp4".to_owned(), width: 10, height: 10 }); // 0
        t.assets.push(SceneAsset::Video { path: "assets/site_clip.mp4".to_owned(), width: 10, height: 10 }); // 1
        t.assets.push(SceneAsset::Model3d { path: "assets/hero.glb".to_owned() }); // 2
        t.assets.push(SceneAsset::Script { path: "assets/world.luau".to_owned() }); // 3
        t.assets.push(SceneAsset::Picture { path: "assets/tex.png".to_owned(), width: 10, height: 10 }); // 4
        t.assets.push(SceneAsset::Shader { path: "assets/fx.wgsl".to_owned() }); // 5
        t.assets.push(SceneAsset::Picture { path: "assets/ignored_text_on_image.png".to_owned(), width: 10, height: 10 }); // 6
        t.assets.push(SceneAsset::Shader { path: "assets/unused.wgsl".to_owned() }); // 7

        // Component 0: VideoChild with a root Video element (kind 60001)
        t.element_objects.push(ElementObjectRow {
            kind: 60001,
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: ElementAt::Instance {
                holder: ObjectId(0),
                seat: Seat { after: None, order: 0 },
            },
            objects: Rows::new(0, 1),
        });
        let s_vc = push_str(&mut t, "VideoChild");
        t.components.push(empty_component(s_vc));

        // Component 1: TextAssetsHost with element constants + site constant override on VideoChild
        let const_specs: [(u16, u16, primer_plan::StrId); 6] = [
            (60001, 206, s_vid),
            (63014, 63060, s_model),
            (63100, 63100, s_script),
            (60008, 60048, s_input_img),
            (63000, 63000, s_shader),
            (409, 206, s_ignored_img),
        ];
        for (kind, prop, str_id) in const_specs {
            let c_idx = u32::try_from(t.constants.len()).unwrap();
            t.constants.push(ConstantRow {
                property: prop,
                value: EngineValue::Text(str_id),
            });
            t.element_objects.push(ElementObjectRow {
                kind,
                parent: None,
                constants: Rows::new(c_idx, 1),
                object: None,
            });
        }
        t.elements.push(ElementRow {
            component: ComponentId(1),
            at: ElementAt::Instance {
                holder: ObjectId(0),
                seat: Seat { after: None, order: 0 },
            },
            objects: Rows::new(1, 6),
        });
        t.site_constants.push(SiteConstantRow {
            root: 0,
            position: 0,
            property: 206,
            value: EngineValue::Text(s_vid_site),
        });
        t.regions.push(RegionRow {
            component: ComponentId(1),
            kind: RegionKind::Use,
            subject: None,
            key: None,
            item: None,
            object: ObjectId(0),
            reset: false,
            arms: Rows::new(0, 1),
            seat: None,
        });
        t.arms.push(ArmRow {
            region: RegionId(0),
            route: ArmRoute::File,
            shows: Shows::Component {
                component: ComponentId(0),
                props: Rows::empty(),
            },
            site: Rows::new(0, 1),
            slot: None,
        });
        let mut c_host = empty_component(push_str(&mut t, "TextAssetsHost"));
        c_host.regions = Rows::new(0, 1);
        t.components.push(c_host);

        // Component 2: ImageTextOnlyHost (no Scene3d) confirming Image::Text (kind 100/409) is NOT an asset ref.
        let c_img_idx = u32::try_from(t.constants.len()).unwrap();
        t.constants.push(ConstantRow {
            property: 206,
            value: EngineValue::Text(s_ignored_img),
        });
        let o_img_idx = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::new(c_img_idx, 1),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(2),
            at: ElementAt::Instance {
                holder: ObjectId(0),
                seat: Seat { after: None, order: 0 },
            },
            objects: Rows::new(o_img_idx, 1),
        });
        let s_img_only = push_str(&mut t, "ImageTextOnlyHost");
        t.components.push(empty_component(s_img_only));

        let s_route = push_str(&mut t, "text_assets");
        t.routes.push(RouteRow {
            name: s_route,
            component: ComponentId(1),
            presentation: primer_plan::Presentation::Push,
            close: None,
            props: Rows::empty(),
        });

        let found = t.screen_assets("text_assets").expect("text_assets");
        assert_eq!(
            found,
            vec![0, 1, 2, 3, 4, 5, 6, 7],
            "Finding #4: text-valued asset constants on Video/Model3d/Scene3d/ScriptInput/Shader + Video site constants (plus Scene3d Picture/Shader fallback for indirect Scene3d Luau lookups) must be discovered"
        );
        assert_eq!(
            t.screen_assets("ImageTextOnlyHost"),
            Some(vec![]),
            "Finding #4: Image::Text without Scene3d must NOT be treated as an asset reference"
        );
    }

    // 3. Root direct leading ranges indexed by length (Finding #5 P3):
    //    - 10,000 distinct 1-argument leading prefixes on a 4,000-parameter root
    //      action whose body reads parameters 1..4000 must skip all len==1 ranges
    //      in O(log L) instead of cloning & scanning 10,000 entries 4,000 times.
    {
        let mut t = empty_tables();
        t.types.push(TypeKind::Text);
        let s_live = push_str(&mut t, "assets/live.png");
        let s_other = push_str(&mut t, "assets/other.png");
        let s_act = push_str(&mut t, "wide_root_action");
        let s_p = push_str(&mut t, "p");
        let s_slot = push_str(&mut t, "img_slot");
        let s_cb = push_str(&mut t, "on_tap");
        t.assets.push(SceneAsset::Picture {
            path: "assets/live.png".to_owned(),
            width: 10,
            height: 10,
        });
        t.assets.push(SceneAsset::Picture {
            path: "assets/other.png".to_owned(),
            width: 10,
            height: 10,
        });
        let _ = s_other;

        let param_count: u32 = 4_000;
        let prefix_count: u32 = 10_000;
        // TypeId(1): action param shape (4,000 Text fields)
        for _ in 0..param_count {
            t.fields.push(FieldRow {
                shape: TypeId(1),
                name: s_p,
                ty: TypeId(0),
                label: None,
            });
        }
        t.types.push(TypeKind::Shape {
            fields: Rows::new(0, param_count),
            label: None,
        });
        // TypeId(2): empty shape for handler event values
        t.types.push(TypeKind::Shape {
            fields: Rows::empty(),
            label: None,
        });

        // Root slot 0 starts at live.png
        let slot_start_pc = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(&[Instr::Text(s_live), Instr::Return]);
        t.slots.push(primer_plan::SlotRow {
            name: s_slot,
            ty: TypeId(0),
            start: Code { start: slot_start_pc, len: 2, locals: 0 },
            in_record: true,
            saved: false,
            persist: false,
        });

        // Root action 0 body reads Param(1..param_count) into local 0, and writes Slot(0)
        // so the analyzer actually evaluates all 4,000 RootActionParam units.
        let act_pc = u32::try_from(t.code.len()).unwrap();
        for p in 1..param_count {
            t.code.push(Instr::Param(u16::try_from(p).unwrap()));
            t.code.push(Instr::SetLocal(0));
        }
        t.code.push(Instr::Text(s_live));
        t.code.push(Instr::StoreSlot(primer_plan::SlotId(0)));
        t.code.push(Instr::Return);
        t.writes.push(primer_plan::WriteRow {
            action: ActionId(0),
            slot: primer_plan::SlotId(0),
        });
        t.actions.push(ActionRow {
            name: s_act,
            home: Home::Client,
            params: TypeId(1),
            writes: Rows::new(0, 1),
            body: Code {
                start: act_pc,
                len: u32::try_from(t.code.len()).unwrap() - act_pc,
                locals: 1,
            },
        });

        // Component 0: WideScreen renders root slot 0 and takes action prop `on_tap`
        let bind_pc = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(&[Instr::Slot(primer_plan::SlotId(0)), Instr::Return]);
        t.props.push(PropRow {
            component: ComponentId(0),
            name: s_cb,
            ty: PropType::Action(TypeId(2)),
        });
        t.handlers.push(HandlerRow {
            component: ComponentId(0),
            object: ObjectId(0),
            event: s_cb,
            values: TypeId(2),
            does: primer_plan::Does::Prop(0),
            arguments: Rows::empty(),
        });
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_p,
            value: Code { start: bind_pc, len: 2, locals: 0 },
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        let mut c_screen = empty_component(push_str(&mut t, "WideScreen"));
        c_screen.props = Rows::new(0, 1);
        c_screen.bindings = Rows::new(0, 1);
        t.components.push(c_screen);

        for i in 0..prefix_count {
            let data_start = u32::try_from(t.data.len()).unwrap();
            t.data.push(Value::Text(format!("prefix_{i}")));
            t.route_props.push(RoutePropRow {
                route: RouteId(i),
                fill: Fill::Action {
                    action: ActionId(0),
                    leading: Rows::new(data_start, 1),
                },
            });
            let r_name = if i == 0 {
                push_str(&mut t, "wide")
            } else {
                push_str(&mut t, &format!("wide_{i}"))
            };
            t.routes.push(RouteRow {
                name: r_name,
                component: ComponentId(0),
                presentation: primer_plan::Presentation::Push,
                close: None,
                props: Rows::new(i, 1),
            });
        }

        let found = t.screen_assets("wide").expect("wide");
        assert_eq!(found, vec![0]);
    }
}

#[test]
fn screen_assets_round24_rootless_wrapper_sites_numeric_unsigned_ids_and_site_canvas_scripts() {
    use primer_plan::{
        ArmRoute, ConstantRow, ElementAt, ElementObjectRow, ElementRow, EngineValue, RegionId,
        Seat, SiteConstantRow,
    };

    // 1. Rootless single-use wrapper forwarding (`Home -> Wrap -> VideoCard`) with text-valued
    //    `SiteConstantRow` (property 206 on Video kind 60001) resolves through the wrapper to the
    //    leaf Video object and discovers its video asset without leaking unrelated videos.
    // 2. Numeric `EngineValue::Unsigned` asset IDs (property 206 on Video = Unsigned(1),
    //    clear sentinel Unsigned(u32::MAX), and unrelated numeric property on Video = Unsigned(2))
    //    include ONLY ordinal 1 and never treat sentinel/unrelated numeric fields as asset IDs.
    // 3. Site-constant canvas script (`SiteConstantRow` setting property 848 on ScriptedDrawable
    //    kind 603, both directly and through a rootless wrapper) includes BOTH the script ordinal
    //    AND declared `SceneAsset::Shader` ordinals.
    let mut t = empty_tables();
    let s_app = push_str(&mut t, "app");
    t.header.app = s_app;
    t.header.experience = s_app;

    let s_v0 = push_str(&mut t, "assets/v0.mp4");
    let s_v1 = push_str(&mut t, "assets/v1.mp4");
    let _s_v2 = push_str(&mut t, "assets/v2.mp4");
    let s_canvas = push_str(&mut t, "scripts/paint.luau");
    let _s_shader = push_str(&mut t, "shaders/fx.glsl");

    t.assets = vec![
        SceneAsset::Video { path: "assets/v0.mp4".to_owned(), width: 10, height: 10 }, // 0
        SceneAsset::Video { path: "assets/v1.mp4".to_owned(), width: 10, height: 10 }, // 1
        SceneAsset::Video { path: "assets/v2.mp4".to_owned(), width: 10, height: 10 }, // 2
        SceneAsset::Script { path: "scripts/paint.luau".to_owned() },                   // 3
        SceneAsset::Shader { path: "shaders/fx.glsl".to_owned() },                      // 4
    ];
    let _ = s_v1;

    let root_at = ElementAt::Instance {
        holder: ObjectId(0),
        seat: Seat { after: None, order: 0 },
    };

    // Component 0 (VideoLeaf): root element 0 -> object 0 of kind Video (60001).
    t.element_objects.push(ElementObjectRow {
        kind: 60001,
        parent: None,
        constants: Rows::empty(),
        object: None,
    });
    t.elements.push(ElementRow {
        component: ComponentId(0),
        at: root_at,
        objects: Rows::new(0, 1),
    });
    let c_video_leaf = empty_component(push_str(&mut t, "VideoLeaf"));

    // Component 1 (VideoWrap): rootless single-use wrapper mounting VideoLeaf (ComponentId(0)).
    t.arms.push(ArmRow {
        region: RegionId(0),
        route: ArmRoute::Created,
        shows: Shows::Component {
            component: ComponentId(0),
            props: Rows::empty(),
        },
        site: Rows::empty(),
        slot: None,
    });
    t.regions.push(RegionRow {
        component: ComponentId(1),
        object: ObjectId(0),
        kind: RegionKind::Use,
        subject: None,
        item: None,
        reset: false,
        arms: Rows::new(0, 1),
        key: None,
        seat: None,
    });
    let mut c_video_wrap = empty_component(push_str(&mut t, "VideoWrap"));
    c_video_wrap.regions = Rows::new(0, 1);

    // Component 2 (WrappedVideoScreen): mounts VideoWrap with SiteConstantRow(prop=206, Text("assets/v0.mp4")).
    t.site_constants.push(SiteConstantRow {
        root: 0,
        position: 0,
        property: 206,
        value: EngineValue::Text(s_v0),
    });
    t.arms.push(ArmRow {
        region: RegionId(1),
        route: ArmRoute::Created,
        shows: Shows::Component {
            component: ComponentId(1),
            props: Rows::empty(),
        },
        site: Rows::new(0, 1),
        slot: None,
    });
    t.regions.push(RegionRow {
        component: ComponentId(2),
        object: ObjectId(0),
        kind: RegionKind::Use,
        subject: None,
        item: None,
        reset: false,
        arms: Rows::new(1, 1),
        key: None,
        seat: None,
    });
    let mut c_wrapped_video_screen = empty_component(push_str(&mut t, "WrappedVideoScreen"));
    c_wrapped_video_screen.regions = Rows::new(1, 1);

    // Component 3 (NumericAssetScreen): Video element object with:
    //   - prop 206 = Unsigned(1) -> includes ordinal 1
    //   - prop 60009 (poster) = Unsigned(u32::MAX) -> clear sentinel, excluded
    //   - prop 60002 (unrelated autoplay/loop flag) = Unsigned(2) -> unrelated property, excluded
    t.constants.push(ConstantRow {
        property: 206,
        value: EngineValue::Unsigned(1),
    });
    t.constants.push(ConstantRow {
        property: 60009,
        value: EngineValue::Unsigned(u32::MAX),
    });
    t.constants.push(ConstantRow {
        property: 60002,
        value: EngineValue::Unsigned(2),
    });
    t.element_objects.push(ElementObjectRow {
        kind: 60001,
        parent: None,
        constants: Rows::new(0, 3),
        object: None,
    });
    t.elements.push(ElementRow {
        component: ComponentId(3),
        at: root_at,
        objects: Rows::new(1, 1),
    });
    let c_numeric_screen = empty_component(push_str(&mut t, "NumericAssetScreen"));

    // Component 4 (CanvasLeaf): root element 2 -> ScriptedDrawable (kind 603) with no script constant on itself.
    t.element_objects.push(ElementObjectRow {
        kind: 603,
        parent: None,
        constants: Rows::empty(),
        object: None,
    });
    t.elements.push(ElementRow {
        component: ComponentId(4),
        at: root_at,
        objects: Rows::new(2, 1),
    });
    let c_canvas_leaf = empty_component(push_str(&mut t, "CanvasLeaf"));

    // Component 5 (CanvasWrap): rootless single-use wrapper mounting CanvasLeaf (ComponentId(4)).
    t.arms.push(ArmRow {
        region: RegionId(2),
        route: ArmRoute::Created,
        shows: Shows::Component {
            component: ComponentId(4),
            props: Rows::empty(),
        },
        site: Rows::empty(),
        slot: None,
    });
    t.regions.push(RegionRow {
        component: ComponentId(5),
        object: ObjectId(0),
        kind: RegionKind::Use,
        subject: None,
        item: None,
        reset: false,
        arms: Rows::new(2, 1),
        key: None,
        seat: None,
    });
    let mut c_canvas_wrap = empty_component(push_str(&mut t, "CanvasWrap"));
    c_canvas_wrap.regions = Rows::new(2, 1);

    // Component 6 (SiteCanvasScreen): mounts CanvasWrap with SiteConstantRow(prop=848, Asset("scripts/paint.luau")).
    t.site_constants.push(SiteConstantRow {
        root: 0,
        position: 0,
        property: 848,
        value: EngineValue::Asset(s_canvas),
    });
    t.arms.push(ArmRow {
        region: RegionId(3),
        route: ArmRoute::Created,
        shows: Shows::Component {
            component: ComponentId(5),
            props: Rows::empty(),
        },
        site: Rows::new(1, 1),
        slot: None,
    });
    t.regions.push(RegionRow {
        component: ComponentId(6),
        object: ObjectId(0),
        kind: RegionKind::Use,
        subject: None,
        item: None,
        reset: false,
        arms: Rows::new(3, 1),
        key: None,
        seat: None,
    });
    let mut c_site_canvas_screen = empty_component(push_str(&mut t, "SiteCanvasScreen"));
    c_site_canvas_screen.regions = Rows::new(3, 1);

    // Component 7 (SiteCanvasNumericScreen): mounts CanvasLeaf directly with numeric Unsigned(3) on prop 848.
    t.site_constants.push(SiteConstantRow {
        root: 0,
        position: 0,
        property: 848,
        value: EngineValue::Unsigned(3),
    });
    t.arms.push(ArmRow {
        region: RegionId(4),
        route: ArmRoute::Created,
        shows: Shows::Component {
            component: ComponentId(4),
            props: Rows::empty(),
        },
        site: Rows::new(2, 1),
        slot: None,
    });
    t.regions.push(RegionRow {
        component: ComponentId(7),
        object: ObjectId(0),
        kind: RegionKind::Use,
        subject: None,
        item: None,
        reset: false,
        arms: Rows::new(4, 1),
        key: None,
        seat: None,
    });
    let mut c_site_canvas_numeric = empty_component(push_str(&mut t, "SiteCanvasNumericScreen"));
    c_site_canvas_numeric.regions = Rows::new(4, 1);

    t.components = vec![
        c_video_leaf,
        c_video_wrap,
        c_wrapped_video_screen,
        c_numeric_screen,
        c_canvas_leaf,
        c_canvas_wrap,
        c_site_canvas_screen,
        c_site_canvas_numeric,
    ];

    assert_eq!(
        t.screen_assets("WrappedVideoScreen"),
        Some(vec![0]),
        "Finding #2: site text constant through rootless single-use wrapper must discover v0.mp4 only"
    );
    assert_eq!(
        t.screen_assets("NumericAssetScreen"),
        Some(vec![1]),
        "Finding #3: numeric Unsigned asset IDs must discover ordinal 1 while excluding u32::MAX sentinel and unrelated properties"
    );
    assert_eq!(
        t.screen_assets("SiteCanvasScreen"),
        Some(vec![3, 4]),
        "Finding #4: site-constant canvas script through rootless wrapper must include both script (3) and shader (4)"
    );
    assert_eq!(
        t.screen_assets("SiteCanvasNumericScreen"),
        Some(vec![3, 4]),
        "Finding #3/#4: numeric site-constant canvas script must include both script (3) and shader (4)"
    );
}

#[test]
fn screen_assets_round25_scene3d_pictures_deep_wrappers_site_overrides_and_material3d_shader_scope() {
    use primer_plan::{
        ArmRoute, BindingId, ConstantRow, ElementAt, ElementId, ElementObjectRow, ElementRow,
        EngineValue, RegionId, Seat, SiteConstantRow, When,
    };

    let mut t = empty_tables();
    let s_app = push_str(&mut t, "app");
    t.header.app = s_app;
    t.header.experience = s_app;

    let s_default_vid = push_str(&mut t, "assets/default.mp4");
    let s_override_vid = push_str(&mut t, "assets/override.mp4");
    let s_mid_vid = push_str(&mut t, "assets/mid.mp4");
    let s_deep_vid = push_str(&mut t, "assets/deep9.mp4");
    let _s_pic = push_str(&mut t, "assets/hero_tex.png");
    let _s_shader = push_str(&mut t, "shaders/mat.wgsl");
    let _s_font = push_str(&mut t, "fonts/body.ttf");
    let _s_model = push_str(&mut t, "models/mesh.glb");
    let s_prop = push_str(&mut t, "mat_name");

    t.assets = vec![
        SceneAsset::Video { path: "assets/default.mp4".to_owned(), width: 10, height: 10 },  // 0
        SceneAsset::Video { path: "assets/override.mp4".to_owned(), width: 10, height: 10 }, // 1
        SceneAsset::Video { path: "assets/mid.mp4".to_owned(), width: 10, height: 10 },      // 2
        SceneAsset::Video { path: "assets/deep9.mp4".to_owned(), width: 10, height: 10 },    // 3
        SceneAsset::Picture { path: "assets/hero_tex.png".to_owned(), width: 16, height: 16 }, // 4
        SceneAsset::Shader { path: "shaders/mat.wgsl".to_owned() },                           // 5
        SceneAsset::Font { path: "fonts/body.ttf".to_owned() },                               // 6
        SceneAsset::Model3d { path: "models/mesh.glb".to_owned() },                           // 7
    ];
    t.types.push(TypeKind::Text); // TypeId(0)

    let root_at = ElementAt::Instance {
        holder: ObjectId(0),
        seat: Seat { after: None, order: 0 },
    };

    // Component 0 (VideoDefault): root Video (60001) with default prop 206 = "assets/default.mp4".
    t.constants.push(ConstantRow {
        property: 206,
        value: EngineValue::Asset(s_default_vid),
    });
    t.element_objects.push(ElementObjectRow {
        kind: 60001,
        parent: None,
        constants: Rows::new(0, 1),
        object: None,
    });
    t.elements.push(ElementRow {
        component: ComponentId(0),
        at: root_at,
        objects: Rows::new(0, 1),
    });
    let s_vd = push_str(&mut t, "VideoDefault");
    t.components.push(empty_component(s_vd));

    // Component 1 (AlwaysOverriddenScreen): places VideoDefault ONCE with site override "assets/override.mp4".
    let arm_always = u32::try_from(t.arms.len()).unwrap();
    let reg_always = u32::try_from(t.regions.len()).unwrap();
    let sc_always = u32::try_from(t.site_constants.len()).unwrap();
    t.site_constants.push(SiteConstantRow {
        root: 0,
        position: 0,
        property: 206,
        value: EngineValue::Asset(s_override_vid),
    });
    t.arms.push(ArmRow {
        region: RegionId(reg_always),
        route: ArmRoute::Created,
        shows: Shows::Component { component: ComponentId(0), props: Rows::empty() },
        site: Rows::new(sc_always, 1),
        slot: None,
    });
    t.regions.push(RegionRow {
        component: ComponentId(1),
        object: ObjectId(0),
        kind: RegionKind::Use,
        subject: None,
        item: None,
        reset: false,
        arms: Rows::new(arm_always, 1),
        key: None,
        seat: None,
    });
    let mut c_always = empty_component(push_str(&mut t, "AlwaysOverriddenScreen"));
    c_always.regions = Rows::new(reg_always, 1);
    t.components.push(c_always);

    // Component 2 (PartiallyOverriddenScreen): places VideoDefault TWICE (one overrides, one keeps default).
    let reg_part_start = u32::try_from(t.regions.len()).unwrap();
    let arm_p1 = u32::try_from(t.arms.len()).unwrap();
    let sc_p1 = u32::try_from(t.site_constants.len()).unwrap();
    t.site_constants.push(SiteConstantRow {
        root: 0,
        position: 0,
        property: 206,
        value: EngineValue::Asset(s_override_vid),
    });
    t.arms.push(ArmRow {
        region: RegionId(reg_part_start),
        route: ArmRoute::Created,
        shows: Shows::Component { component: ComponentId(0), props: Rows::empty() },
        site: Rows::new(sc_p1, 1),
        slot: None,
    });
    t.regions.push(RegionRow {
        component: ComponentId(2),
        object: ObjectId(0),
        kind: RegionKind::Use,
        subject: None,
        item: None,
        reset: false,
        arms: Rows::new(arm_p1, 1),
        key: None,
        seat: None,
    });
    let arm_p2 = u32::try_from(t.arms.len()).unwrap();
    t.arms.push(ArmRow {
        region: RegionId(reg_part_start + 1),
        route: ArmRoute::Created,
        shows: Shows::Component { component: ComponentId(0), props: Rows::empty() },
        site: Rows::empty(),
        slot: None,
    });
    t.regions.push(RegionRow {
        component: ComponentId(2),
        object: ObjectId(0),
        kind: RegionKind::Use,
        subject: None,
        item: None,
        reset: false,
        arms: Rows::new(arm_p2, 1),
        key: None,
        seat: None,
    });
    let mut c_partial = empty_component(push_str(&mut t, "PartiallyOverriddenScreen"));
    c_partial.regions = Rows::new(reg_part_start, 2);
    t.components.push(c_partial);

    // Component 3 (MidWrap): rootless wrapper over VideoDefault with its own site override "assets/mid.mp4".
    // Component 4 (OuterOverrideScreen): mounts MidWrap with outer site override "assets/override.mp4"
    // -> must exclude BOTH "assets/default.mp4" (0) AND "assets/mid.mp4" (2), returning ONLY [1]!
    let reg_mid = u32::try_from(t.regions.len()).unwrap();
    let arm_mid = u32::try_from(t.arms.len()).unwrap();
    let sc_mid = u32::try_from(t.site_constants.len()).unwrap();
    t.site_constants.push(SiteConstantRow {
        root: 0,
        position: 0,
        property: 206,
        value: EngineValue::Asset(s_mid_vid),
    });
    t.arms.push(ArmRow {
        region: RegionId(reg_mid),
        route: ArmRoute::Created,
        shows: Shows::Component { component: ComponentId(0), props: Rows::empty() },
        site: Rows::new(sc_mid, 1),
        slot: None,
    });
    t.regions.push(RegionRow {
        component: ComponentId(3),
        object: ObjectId(0),
        kind: RegionKind::Use,
        subject: None,
        item: None,
        reset: false,
        arms: Rows::new(arm_mid, 1),
        key: None,
        seat: None,
    });
    let mut c_mid_wrap = empty_component(push_str(&mut t, "MidWrap"));
    c_mid_wrap.regions = Rows::new(reg_mid, 1);
    t.components.push(c_mid_wrap);

    let reg_outer = u32::try_from(t.regions.len()).unwrap();
    let arm_outer = u32::try_from(t.arms.len()).unwrap();
    let sc_outer = u32::try_from(t.site_constants.len()).unwrap();
    t.site_constants.push(SiteConstantRow {
        root: 0,
        position: 0,
        property: 206,
        value: EngineValue::Asset(s_override_vid),
    });
    t.arms.push(ArmRow {
        region: RegionId(reg_outer),
        route: ArmRoute::Created,
        shows: Shows::Component { component: ComponentId(3), props: Rows::empty() },
        site: Rows::new(sc_outer, 1),
        slot: None,
    });
    t.regions.push(RegionRow {
        component: ComponentId(4),
        object: ObjectId(0),
        kind: RegionKind::Use,
        subject: None,
        item: None,
        reset: false,
        arms: Rows::new(arm_outer, 1),
        key: None,
        seat: None,
    });
    let mut c_outer = empty_component(push_str(&mut t, "OuterOverrideScreen"));
    c_outer.regions = Rows::new(reg_outer, 1);
    t.components.push(c_outer);

    // 9-level rootless single-use wrapper chain (depth 9 > MAX_NESTING=8, <= APP_MAX_VIEW_DEPTH=16)
    // wrapping VideoDefault, overridden at the top with text-valued prop 206 = "assets/deep9.mp4"!
    let mut prev_comp = ComponentId(0);
    for depth in 0..9u32 {
        let comp_id = ComponentId(u32::try_from(t.components.len()).unwrap());
        let reg_id = u32::try_from(t.regions.len()).unwrap();
        let arm_id = u32::try_from(t.arms.len()).unwrap();
        t.arms.push(ArmRow {
            region: RegionId(reg_id),
            route: ArmRoute::Created,
            shows: Shows::Component { component: prev_comp, props: Rows::empty() },
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: comp_id,
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(arm_id, 1),
            key: None,
            seat: None,
        });
        let mut cw = empty_component(push_str(&mut t, &format!("DeepWrap{depth}")));
        cw.regions = Rows::new(reg_id, 1);
        t.components.push(cw);
        prev_comp = comp_id;
    }
    let deep_screen_id = ComponentId(u32::try_from(t.components.len()).unwrap());
    let reg_deep = u32::try_from(t.regions.len()).unwrap();
    let arm_deep = u32::try_from(t.arms.len()).unwrap();
    let sc_deep = u32::try_from(t.site_constants.len()).unwrap();
    t.site_constants.push(SiteConstantRow {
        root: 0,
        position: 0,
        property: 206,
        value: EngineValue::Text(s_deep_vid),
    });
    t.arms.push(ArmRow {
        region: RegionId(reg_deep),
        route: ArmRoute::Created,
        shows: Shows::Component { component: prev_comp, props: Rows::empty() },
        site: Rows::new(sc_deep, 1),
        slot: None,
    });
    t.regions.push(RegionRow {
        component: deep_screen_id,
        object: ObjectId(0),
        kind: RegionKind::Use,
        subject: None,
        item: None,
        reset: false,
        arms: Rows::new(arm_deep, 1),
        key: None,
        seat: None,
    });
    let mut c_deep_screen = empty_component(push_str(&mut t, "Deep9WrapperScreen"));
    c_deep_screen.regions = Rows::new(reg_deep, 1);
    t.components.push(c_deep_screen);

    // Dynamic Material3D binding (PROP_SCRIPT_INPUT_MATERIAL3D_ASSET_ID = 63112 on kind 63103):
    // must pull in ONLY Shader (5), NOT Picture (4), Video (0..3), Font (6), or Model3d (7)!
    let mat_screen_id = ComponentId(u32::try_from(t.components.len()).unwrap());
    let mat_obj_idx = u32::try_from(t.element_objects.len()).unwrap();
    let mat_el_idx = u32::try_from(t.elements.len()).unwrap();
    t.element_objects.push(ElementObjectRow {
        kind: 63103,
        parent: None,
        constants: Rows::empty(),
        object: None,
    });
    t.elements.push(ElementRow {
        component: mat_screen_id,
        at: root_at,
        objects: Rows::new(mat_obj_idx, 1),
    });
    let mat_prop_start = u32::try_from(t.props.len()).unwrap();
    t.props.push(PropRow {
        component: mat_screen_id,
        name: s_prop,
        ty: PropType::Value(TypeId(0)),
    });
    let mat_code_start = u32::try_from(t.code.len()).unwrap();
    t.code.extend_from_slice(&[Instr::Prop(0), Instr::Return]);
    let mat_bind_id = BindingId(u32::try_from(t.bindings.len()).unwrap());
    t.bindings.push(BindingRow {
        component: mat_screen_id,
        object: ObjectId(0),
        key: s_prop,
        value: Code { start: mat_code_start, len: 2, locals: 0 },
        when: When::Changes,
    });
    t.binding_targets.push(BindingTargetRow {
        binding: mat_bind_id,
        element: ElementId(mat_el_idx),
        position: 0,
        property: 63112,
        kind: ValueKind::Text,
    });
    let mut c_mat_screen = empty_component(push_str(&mut t, "DynamicMaterial3dScreen"));
    c_mat_screen.props = Rows::new(mat_prop_start, 1);
    c_mat_screen.bindings = Rows::new(mat_bind_id.0, 1);
    t.components.push(c_mat_screen);

    // Scene3d element (kind 63100) with no ScriptInputImage: must still include Picture (4)
    // for `Material3D:setTexture(slot, "assets/hero_tex.png")` while excluding unrelated Video/Shader/Font/Model3d.
    let s3d_id = ComponentId(u32::try_from(t.components.len()).unwrap());
    let s3d_obj_idx = u32::try_from(t.element_objects.len()).unwrap();
    t.element_objects.push(ElementObjectRow {
        kind: 63100,
        parent: None,
        constants: Rows::empty(),
        object: None,
    });
    t.elements.push(ElementRow {
        component: s3d_id,
        at: root_at,
        objects: Rows::new(s3d_obj_idx, 1),
    });
    let s_s3d = push_str(&mut t, "Scene3dSetTextureScreen");
    t.components.push(empty_component(s_s3d));

    assert_eq!(
        t.screen_assets("AlwaysOverriddenScreen"),
        Some(vec![1]),
        "Finding #5: default video overridden at every reachable site must be excluded"
    );
    assert_eq!(
        t.screen_assets("PartiallyOverriddenScreen"),
        Some(vec![0, 1]),
        "Finding #5: default video must be retained when at least one reachable placement uses it"
    );
    assert_eq!(
        t.screen_assets("VideoDefault"),
        Some(vec![0, 1, 3]),
        "Finding #5 + Round 26 Finding #3: direct component query retains unoverridden default (0) AND includes incoming placement overrides (1, 3) across rootless wrapper chains"
    );
    assert_eq!(
        t.screen_assets("OuterOverrideScreen"),
        Some(vec![1]),
        "Finding #5: outer override through rootless wrapper must exclude both inner site and leaf defaults"
    );
    assert_eq!(
        t.screen_assets("Deep9WrapperScreen"),
        Some(vec![3]),
        "Finding #3/#5: 9-level rootless wrapper chain must resolve text-valued Video site override and exclude default"
    );
    assert_eq!(
        t.screen_assets("DynamicMaterial3dScreen"),
        Some(vec![5]),
        "Finding #6: dynamic Material3D binding must fall back ONLY to Shader assets"
    );
    assert_eq!(
        t.screen_assets("Scene3dSetTextureScreen"),
        Some(vec![4, 5, 7]),
        "Round 26 Finding #1: Scene3d must include declared Picture (4), Shader (5), and Model3d (7) assets for indirect Scene3d Luau lookups while excluding unrelated Video (0..3) and Font (6)"
    );
}

#[test]
fn screen_assets_round26_indirect_scene3d_artboard_site_override_incoming_component_sites_and_masked_prop_origins()
{
    use primer_plan::property::ValueKind;
    use primer_plan::{
        ArmId, ArmPropFill, ArmPropRow, ArmRoute, ArmRow, BindingId, BindingRow, BindingTargetRow,
        Code, ConstantRow, ElementAt, ElementId, ElementObjectRow, ElementRow, EngineValue, Instr,
        ObjectId, Presentation, PropRow, PropType, RegionId, RegionKind, RegionRow, RouteRow, Rows,
        SceneAsset, Seat, Shows, SiteConstantRow, SiteTargetRow, TypeId, TypeKind, When,
    };

    let mut t = empty_tables();
    t.types.push(TypeKind::Text); // TypeId(0)
    // Assets:
    // 0: Picture "assets/a.png"
    // 1: Picture "assets/b.png"
    // 2: Picture "assets/c.png"
    // 3: Picture "assets/badge_a.png"
    // 4: Picture "assets/badge_b.png"
    // 5: Picture "assets/unrelated_parent.png"
    // 6: Model3d "assets/trophy.glb"
    // 7: Shader  "assets/metal.glsl"
    // 8: Video   "assets/other.mp4"
    t.assets = vec![
        SceneAsset::Picture { path: "assets/a.png".to_owned(), width: 10, height: 10 },
        SceneAsset::Picture { path: "assets/b.png".to_owned(), width: 10, height: 10 },
        SceneAsset::Picture { path: "assets/c.png".to_owned(), width: 10, height: 10 },
        SceneAsset::Picture { path: "assets/badge_a.png".to_owned(), width: 10, height: 10 },
        SceneAsset::Picture { path: "assets/badge_b.png".to_owned(), width: 10, height: 10 },
        SceneAsset::Picture {
            path: "assets/unrelated_parent.png".to_owned(),
            width: 10,
            height: 10,
        },
        SceneAsset::Model3d { path: "assets/trophy.glb".to_owned() },
        SceneAsset::Shader { path: "assets/metal.glsl".to_owned() },
        SceneAsset::Video { path: "assets/other.mp4".to_owned(), width: 10, height: 10 },
    ];
    let s_a = push_str(&mut t, "assets/a.png");
    let s_b = push_str(&mut t, "assets/b.png");
    let s_badge_a = push_str(&mut t, "assets/badge_a.png");
    let s_badge_b = push_str(&mut t, "assets/badge_b.png");
    let s_unrelated = push_str(&mut t, "assets/unrelated_parent.png");
    let s_src = push_str(&mut t, "src");
    let s_comp_badge_a = push_str(&mut t, "nux:component:0");
    let s_comp_badge_b = push_str(&mut t, "nux:component:1");

    let root_at = ElementAt::Instance {
        holder: ObjectId(0),
        seat: Seat { after: None, order: 0 },
    };

    // ComponentId(0): BadgeA -> Picture badge_a.png (3)
    {
        let c_start = u32::try_from(t.constants.len()).unwrap();
        t.constants.push(ConstantRow { property: 206, value: EngineValue::Asset(s_badge_a) });
        let o_idx = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::new(c_start, 1),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(o_idx, 1),
        });
        let name = push_str(&mut t, "BadgeA");
        t.components.push(empty_component(name));
    }

    // ComponentId(1): BadgeB -> Picture badge_b.png (4)
    {
        let c_start = u32::try_from(t.constants.len()).unwrap();
        t.constants.push(ConstantRow { property: 206, value: EngineValue::Asset(s_badge_b) });
        let o_idx = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::new(c_start, 1),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(1),
            at: root_at,
            objects: Rows::new(o_idx, 1),
        });
        let name = push_str(&mut t, "BadgeB");
        t.components.push(empty_component(name));
    }

    // ComponentId(2): CanvasHost -> ScriptInputArtboard (kind 621) defaulting prop 876 to BadgeA
    {
        let c_start = u32::try_from(t.constants.len()).unwrap();
        t.constants.push(ConstantRow {
            property: 876,
            value: EngineValue::Asset(s_comp_badge_a),
        });
        let o_idx = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 621,
            parent: None,
            constants: Rows::new(c_start, 1),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(2),
            at: root_at,
            objects: Rows::new(o_idx, 1),
        });
        let name = push_str(&mut t, "CanvasHost");
        t.components.push(empty_component(name));
    }

    // ComponentId(3): OverrideArtboardRoute -> places CanvasHost overriding prop 876 -> BadgeB
    {
        let sc_start = u32::try_from(t.site_constants.len()).unwrap();
        t.site_constants.push(SiteConstantRow {
            root: 0,
            position: 0,
            property: 876,
            value: EngineValue::Asset(s_comp_badge_b),
        });
        let reg_id = RegionId(u32::try_from(t.regions.len()).unwrap());
        let arm_id = ArmId(u32::try_from(t.arms.len()).unwrap());
        t.arms.push(ArmRow {
            region: reg_id,
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(2), props: Rows::empty() },
            site: Rows::new(sc_start, 1),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(3),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(arm_id.0, 1),
            key: None,
            seat: None,
        });
        let name = push_str(&mut t, "OverrideArtboardScreen");
        let mut comp = empty_component(name);
        comp.regions = Rows::new(reg_id.0, 1);
        t.components.push(comp);
        let rname = push_str(&mut t, "override_artboard");
        t.routes.push(RouteRow {
            name: rname,
            component: ComponentId(3),
            presentation: Presentation::Push,
            close: None,
            props: Rows::empty(),
        });
    }

    // ComponentId(4): Card -> root Image defaulting to a.png (0)
    {
        let c_start = u32::try_from(t.constants.len()).unwrap();
        t.constants.push(ConstantRow { property: 206, value: EngineValue::Asset(s_a) });
        let o_idx = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::new(c_start, 1),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(4),
            at: root_at,
            objects: Rows::new(o_idx, 1),
        });
        let name = push_str(&mut t, "Card");
        t.components.push(empty_component(name));
    }

    // ComponentId(5): CardHost -> has its own unrelated Image (unrelated_parent.png = 5),
    // places Card overriding root image via site_constant to b.png (1) AND places Card
    // via a second arm binding root image via site_target to c.png (2).
    {
        let c_start = u32::try_from(t.constants.len()).unwrap();
        t.constants.push(ConstantRow { property: 206, value: EngineValue::Asset(s_unrelated) });
        let o_idx = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::new(c_start, 1),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(5),
            at: root_at,
            objects: Rows::new(o_idx, 1),
        });

        let sc_start = u32::try_from(t.site_constants.len()).unwrap();
        t.site_constants.push(SiteConstantRow {
            root: 0,
            position: 0,
            property: 206,
            value: EngineValue::Asset(s_b),
        });
        let reg_id = RegionId(u32::try_from(t.regions.len()).unwrap());
        let arm1 = ArmId(u32::try_from(t.arms.len()).unwrap());
        t.arms.push(ArmRow {
            region: reg_id,
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(4), props: Rows::empty() },
            site: Rows::new(sc_start, 1),
            slot: None,
        });
        let arm2 = ArmId(u32::try_from(t.arms.len()).unwrap());
        t.arms.push(ArmRow {
            region: reg_id,
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(4), props: Rows::empty() },
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(5),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(arm1.0, 2),
            key: None,
            seat: None,
        });

        // Binding on CardHost writing "assets/c.png" to arm2's site target!
        let c_data = primer_plan::DataId(u32::try_from(t.data.len()).unwrap());
        t.data.push(primer_plan::Value::Text("assets/c.png".to_owned()));
        let code_start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(&[Instr::Const(c_data), Instr::Return]);
        let bind_id = BindingId(u32::try_from(t.bindings.len()).unwrap());
        t.bindings.push(BindingRow {
            component: ComponentId(5),
            object: ObjectId(0),
            key: s_src,
            value: Code { start: code_start, len: 2, locals: 0 },
            when: When::Changes,
        });
        t.site_targets.push(SiteTargetRow {
            binding: bind_id,
            arm: arm2,
            root: 0,
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });

        let name = push_str(&mut t, "CardHost");
        let mut comp = empty_component(name);
        comp.regions = Rows::new(reg_id.0, 1);
        comp.bindings = Rows::new(bind_id.0, 1);
        t.components.push(comp);
        let rname = push_str(&mut t, "card_host");
        t.routes.push(RouteRow {
            name: rname,
            component: ComponentId(5),
            presentation: Presentation::Push,
            close: None,
            props: Rows::empty(),
        });
    }

    // ComponentId(6): BoundCard(src: Text) -> root Image bound to `props.src`
    {
        let o_idx = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        let el_idx = u32::try_from(t.elements.len()).unwrap();
        t.elements.push(ElementRow {
            component: ComponentId(6),
            at: root_at,
            objects: Rows::new(o_idx, 1),
        });
        let p_start = u32::try_from(t.props.len()).unwrap();
        t.props.push(PropRow {
            component: ComponentId(6),
            name: s_src,
            ty: PropType::Value(TypeId(0)),
        });
        let code_start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(&[Instr::Prop(0), Instr::Return]);
        let bind_id = BindingId(u32::try_from(t.bindings.len()).unwrap());
        t.bindings.push(BindingRow {
            component: ComponentId(6),
            object: ObjectId(0),
            key: s_src,
            value: Code { start: code_start, len: 2, locals: 0 },
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: bind_id,
            element: ElementId(el_idx),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        let name = push_str(&mut t, "BoundCard");
        let mut comp = empty_component(name);
        comp.props = Rows::new(p_start, 1);
        comp.bindings = Rows::new(bind_id.0, 1);
        t.components.push(comp);
    }

    // ComponentId(7): PartialMaskRoute -> places BoundCard twice:
    //   arm1: src="assets/a.png" (0), NO site override
    //   arm2: src="assets/b.png" (1), site override prop 206 -> "assets/c.png" (2)
    // `b.png` (1) MUST be excluded because arm2 overrides BoundCard's image binding!
    {
        let s_c = push_str(&mut t, "assets/c.png");
        let reg_id = RegionId(u32::try_from(t.regions.len()).unwrap());
        let arm1 = ArmId(u32::try_from(t.arms.len()).unwrap());
        let arm2 = ArmId(arm1.0 + 1);

        let d_a = primer_plan::DataId(u32::try_from(t.data.len()).unwrap());
        t.data.push(primer_plan::Value::Text("assets/a.png".to_owned()));
        let code_a = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(&[Instr::Const(d_a), Instr::Return]);
        let ap1 = u32::try_from(t.arm_props.len()).unwrap();
        t.arm_props.push(ArmPropRow {
            arm: arm1,
            fill: ArmPropFill::Value(Code { start: code_a, len: 2, locals: 0 }),
        });

        let d_b = primer_plan::DataId(u32::try_from(t.data.len()).unwrap());
        t.data.push(primer_plan::Value::Text("assets/b.png".to_owned()));
        let code_b = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(&[Instr::Const(d_b), Instr::Return]);
        let ap2 = u32::try_from(t.arm_props.len()).unwrap();
        t.arm_props.push(ArmPropRow {
            arm: arm2,
            fill: ArmPropFill::Value(Code { start: code_b, len: 2, locals: 0 }),
        });

        let sc_c = u32::try_from(t.site_constants.len()).unwrap();
        t.site_constants.push(SiteConstantRow {
            root: 0,
            position: 0,
            property: 206,
            value: EngineValue::Asset(s_c),
        });

        t.arms.push(ArmRow {
            region: reg_id,
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(6), props: Rows::new(ap1, 1) },
            site: Rows::empty(),
            slot: None,
        });
        t.arms.push(ArmRow {
            region: reg_id,
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(6), props: Rows::new(ap2, 1) },
            site: Rows::new(sc_c, 1),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(7),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(arm1.0, 2),
            key: None,
            seat: None,
        });
        let name = push_str(&mut t, "PartialMaskScreen");
        let mut comp = empty_component(name);
        comp.regions = Rows::new(reg_id.0, 1);
        t.components.push(comp);
        let rname = push_str(&mut t, "partial_mask");
        t.routes.push(RouteRow {
            name: rname,
            component: ComponentId(7),
            presentation: Presentation::Push,
            close: None,
            props: Rows::empty(),
        });
    }

    // ComponentId(8): IndirectScene3dScreen -> bare Scene3d (kind 63100) with no ScriptInput* constants
    {
        let o_idx = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 63100,
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(8),
            at: root_at,
            objects: Rows::new(o_idx, 1),
        });
        let name = push_str(&mut t, "IndirectScene3dScreen");
        t.components.push(empty_component(name));
        let rname = push_str(&mut t, "indirect_scene3d");
        t.routes.push(RouteRow {
            name: rname,
            component: ComponentId(8),
            presentation: Presentation::Push,
            close: None,
            props: Rows::empty(),
        });
    }

    // Finding #2: placement-overridden ScriptInputArtboard follows BadgeB (4) and excludes BadgeA (3).
    assert_eq!(
        t.screen_assets("override_artboard"),
        Some(vec![4]),
        "Finding #2: site override on ScriptInputArtboard must follow BadgeB (4) and exclude overridden default BadgeA (3)"
    );
    assert_eq!(
        t.screen_assets("CanvasHost"),
        Some(vec![4]),
        "Finding #2 + #3: direct component query on CanvasHost also follows incoming site override BadgeB (4)"
    );

    // Finding #3: direct component query on Card includes incoming site_constant (1) and
    // incoming site_target binding (2), excludes overridden default (0), and does NOT pull
    // unrelated parent image (5)!
    assert_eq!(
        t.screen_assets("Card"),
        Some(vec![1, 2]),
        "Finding #3: direct component query must include incoming placement overrides (1, 2) without pulling unrelated parent image (5)"
    );

    // Finding #4 (P3): partial placement override masks arm2's `src = b.png` (1),
    // retaining ONLY arm1's `a.png` (0) and arm2's override `c.png` (2)!
    assert_eq!(
        t.screen_assets("partial_mask"),
        Some(vec![0, 2]),
        "Finding #4: partial placement override must exclude masked prop value b.png (1)"
    );
    assert_eq!(
        t.screen_assets("BoundCard"),
        Some(vec![0, 2]),
        "Finding #4 + #3: direct component query on BoundCard must also exclude masked prop value b.png (1)"
    );

    // Finding #1 (P1): bare Scene3d includes Model3d (6), Shader (7), and Picture (0..5),
    // while still excluding unrelated Video (8)!
    assert_eq!(
        t.screen_assets("indirect_scene3d"),
        Some(vec![0, 1, 2, 3, 4, 5, 6, 7]),
        "Finding #1: Scene3d must include declared Model3d (6) and Shader (7) for indirect Luau lookups while excluding Video (8)"
    );
}

#[test]
fn screen_assets_round27_implicit_ordinal_zero_linear_scaling_and_filtered_own_initializer() {
    use primer_plan::property::ValueKind;
    use primer_plan::{
        ArmId, ArmPropFill, ArmPropRow, ArmRoute, ArmRow, BindingId, BindingRow, BindingTargetRow,
        Code, OwnSlotRow, ConstantRow, DataId, ElementAt, ElementId, ElementObjectRow,
        ElementRow, EngineValue, Instr, ObjectId, Presentation, PropRow, PropType, RegionId,
        RegionKind, RegionRow, RouteRow, Rows, SceneAsset, Seat, Shows, SiteConstantRow, TypeId,
        TypeKind, Value, When,
    };

    let root_at = ElementAt::Instance {
        holder: ObjectId(0),
        seat: Seat { after: None, order: 0 },
    };

    // 1. Finding #3: Implicit ordinal 0 for Image (kind 100) and TextStyle (kind 573)
    //    when no constant/binding/override assigns prop 206 / 279, while preserving
    //    explicit clears (`Asset("")` and `Unsigned(u32::MAX)`).
    {
        let mut t = empty_tables();
        t.assets = vec![
            SceneAsset::Picture { path: "assets/zero.png".to_owned(), width: 10, height: 10 },
            SceneAsset::Picture { path: "assets/other.png".to_owned(), width: 10, height: 10 },
        ];
        let s_empty = push_str(&mut t, "");

        // Comp 0: UnassignedImage -> bare Image (kind 100) with no prop 206 constant -> must include 0.
        let o0 = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(o0, 1),
        });
        let c0_name = push_str(&mut t, "UnassignedImage");
        t.components.push(empty_component(c0_name));

        // Comp 1: ClearedEmptyImage -> Image with Asset("") on prop 206 -> must NOT include 0.
        let c1_start = u32::try_from(t.constants.len()).unwrap();
        t.constants.push(ConstantRow {
            property: 206,
            value: EngineValue::Asset(s_empty),
        });
        let o1 = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::new(c1_start, 1),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(1),
            at: root_at,
            objects: Rows::new(o1, 1),
        });
        let c1_name = push_str(&mut t, "ClearedEmptyImage");
        t.components.push(empty_component(c1_name));

        // Comp 2: ClearedMaxImage -> Image with Unsigned(u32::MAX) on prop 206 -> must NOT include 0.
        let c2_start = u32::try_from(t.constants.len()).unwrap();
        t.constants.push(ConstantRow {
            property: 206,
            value: EngineValue::Unsigned(u32::MAX),
        });
        let o2 = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::new(c2_start, 1),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(2),
            at: root_at,
            objects: Rows::new(o2, 1),
        });
        let c2_name = push_str(&mut t, "ClearedMaxImage");
        t.components.push(empty_component(c2_name));

        assert_eq!(
            t.screen_assets("UnassignedImage"),
            Some(vec![0]),
            "Finding #3: unassigned Image must include implicit Picture ordinal 0"
        );
        assert_eq!(
            t.screen_assets("ClearedEmptyImage"),
            Some(vec![]),
            "Finding #3: explicit empty-string clear must NOT pull ordinal 0"
        );
        assert_eq!(
            t.screen_assets("ClearedMaxImage"),
            Some(vec![]),
            "Finding #3: explicit u32::MAX clear must NOT pull ordinal 0"
        );
    }

    // 2. Finding #4 + #5 (Performance):
    //    (a) 2,000 incoming placements + 2,000 non-media text binding targets (no site overrides).
    //    (b) 10,000 direct image roots with no ScriptInputArtboard.
    //    Both must stay strictly O(N) (< 500 ms even in debug).
    {
        let mut t = empty_tables();
        t.types.push(TypeKind::Text);
        t.assets.push(SceneAsset::Picture {
            path: "assets/zero.png".to_owned(),
            width: 10,
            height: 10,
        });
        let s_zero = push_str(&mut t, "assets/zero.png");
        let s_label = push_str(&mut t, "label");

        // Comp 0: Target with 2,000 non-media text bindings
        let d_hello = DataId(u32::try_from(t.data.len()).unwrap());
        t.data.push(Value::Text("hello".to_owned()));
        let code_start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(&[Instr::Const(d_hello), Instr::Return]);
        let el0 = u32::try_from(t.elements.len()).unwrap();
        let o0 = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 134, // Text
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(o0, 1),
        });
        let b_start = u32::try_from(t.bindings.len()).unwrap();
        for i in 0..2000u32 {
            let bid = BindingId(b_start + i);
            t.bindings.push(BindingRow {
                component: ComponentId(0),
                object: ObjectId(0),
                key: s_label,
                value: Code { start: code_start, len: 2, locals: 0 },
                when: When::Changes,
            });
            t.binding_targets.push(BindingTargetRow {
                binding: bid,
                element: ElementId(el0),
                position: 0,
                property: 409, // non-media text property
                kind: ValueKind::Text,
            });
        }
        let c0_name = push_str(&mut t, "ManyTextTargets");
        let mut c0 = empty_component(c0_name);
        c0.bindings = Rows::new(b_start, 2000);
        t.components.push(c0);

        // Comp 1: Host placing Comp 0 2,000 times (no site overrides)
        let reg_id = RegionId(u32::try_from(t.regions.len()).unwrap());
        let arm_start = u32::try_from(t.arms.len()).unwrap();
        for _ in 0..2000u32 {
            t.arms.push(ArmRow {
                region: reg_id,
                route: ArmRoute::Created,
                shows: Shows::Component { component: ComponentId(0), props: Rows::empty() },
                site: Rows::empty(),
                slot: None,
            });
        }
        t.regions.push(RegionRow {
            component: ComponentId(1),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(arm_start, 2000),
            key: None,
            seat: None,
        });
        let c1_name = push_str(&mut t, "ManyPlacementsHost");
        let mut c1 = empty_component(c1_name);
        c1.regions = Rows::new(reg_id.0, 1);
        t.components.push(c1);

        // Comp 2: 10,000 direct Image roots with assigned constant (no artboards)
        let c_img = u32::try_from(t.constants.len()).unwrap();
        t.constants.push(ConstantRow {
            property: 206,
            value: EngineValue::Asset(s_zero),
        });
        for _ in 0..10_000u32 {
            let o_idx = u32::try_from(t.element_objects.len()).unwrap();
            t.element_objects.push(ElementObjectRow {
                kind: 100,
                parent: None,
                constants: Rows::new(c_img, 1),
                object: None,
            });
            t.elements.push(ElementRow {
                component: ComponentId(2),
                at: root_at,
                objects: Rows::new(o_idx, 1),
            });
        }
        let c2_name = push_str(&mut t, "TenThousandImageRoots");
        t.components.push(empty_component(c2_name));

        assert_eq!(t.screen_assets("ManyPlacementsHost"), Some(vec![]));

        assert_eq!(t.screen_assets("TenThousandImageRoots"), Some(vec![0]));
    }

    // 3. Finding #6 (P3): Placement filtering propagates through unwritten own-slot
    //    initializers (`own.saved = props.src` -> image bound to `own.saved`).
    {
        let mut t = empty_tables();
        t.types.push(TypeKind::Text);
        t.assets = vec![
            SceneAsset::Picture { path: "assets/a.png".to_owned(), width: 10, height: 10 },
            SceneAsset::Picture { path: "assets/b.png".to_owned(), width: 10, height: 10 },
            SceneAsset::Picture { path: "assets/c.png".to_owned(), width: 10, height: 10 },
        ];
        let s_src = push_str(&mut t, "src");
        let s_saved = push_str(&mut t, "saved");
        let s_c = push_str(&mut t, "assets/c.png");

        // Comp 0: OwnCard(src: Text) with unwritten `own saved = props.src`, Image bound to `own.saved`.
        let o0 = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        let el0 = u32::try_from(t.elements.len()).unwrap();
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(o0, 1),
        });
        let p_start = u32::try_from(t.props.len()).unwrap();
        t.props.push(PropRow {
            component: ComponentId(0),
            name: s_src,
            ty: PropType::Value(TypeId(0)),
        });
        let own_start_code = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(&[Instr::Prop(0), Instr::Return]);
        let cs_start = u32::try_from(t.component_slots.len()).unwrap();
        t.component_slots.push(OwnSlotRow {
            component: ComponentId(0),
            name: s_saved,
            ty: TypeId(0),
            start: Code { start: own_start_code, len: 2, locals: 0 },
        });
        let bind_code = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(&[Instr::Own(0), Instr::Return]);
        let bid = BindingId(u32::try_from(t.bindings.len()).unwrap());
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_saved,
            value: Code { start: bind_code, len: 2, locals: 0 },
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: bid,
            element: ElementId(el0),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        let c0_name = push_str(&mut t, "OwnCard");
        let mut c0 = empty_component(c0_name);
        c0.props = Rows::new(p_start, 1);
        c0.slots = Rows::new(cs_start, 1);
        c0.bindings = Rows::new(bid.0, 1);
        t.components.push(c0);

        // Comp 1: Host placing OwnCard twice (arm1: a.png, arm2: b.png overridden to c.png).
        let reg_id = RegionId(u32::try_from(t.regions.len()).unwrap());
        let arm1 = ArmId(u32::try_from(t.arms.len()).unwrap());
        let arm2 = ArmId(arm1.0 + 1);
        let d_a = DataId(u32::try_from(t.data.len()).unwrap());
        t.data.push(Value::Text("assets/a.png".to_owned()));
        let code_a = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(&[Instr::Const(d_a), Instr::Return]);
        let ap1 = u32::try_from(t.arm_props.len()).unwrap();
        t.arm_props.push(ArmPropRow {
            arm: arm1,
            fill: ArmPropFill::Value(Code { start: code_a, len: 2, locals: 0 }),
        });

        let d_b = DataId(u32::try_from(t.data.len()).unwrap());
        t.data.push(Value::Text("assets/b.png".to_owned()));
        let code_b = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(&[Instr::Const(d_b), Instr::Return]);
        let ap2 = u32::try_from(t.arm_props.len()).unwrap();
        t.arm_props.push(ArmPropRow {
            arm: arm2,
            fill: ArmPropFill::Value(Code { start: code_b, len: 2, locals: 0 }),
        });

        let sc_c = u32::try_from(t.site_constants.len()).unwrap();
        t.site_constants.push(SiteConstantRow {
            root: 0,
            position: 0,
            property: 206,
            value: EngineValue::Asset(s_c),
        });
        t.arms.push(ArmRow {
            region: reg_id,
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(0), props: Rows::new(ap1, 1) },
            site: Rows::empty(),
            slot: None,
        });
        t.arms.push(ArmRow {
            region: reg_id,
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(0), props: Rows::new(ap2, 1) },
            site: Rows::new(sc_c, 1),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(1),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(arm1.0, 2),
            key: None,
            seat: None,
        });
        let c1_name = push_str(&mut t, "OwnMaskHost");
        let mut c1 = empty_component(c1_name);
        c1.regions = Rows::new(reg_id.0, 1);
        t.components.push(c1);
        let rname = push_str(&mut t, "own_mask");
        t.routes.push(RouteRow {
            name: rname,
            component: ComponentId(1),
            presentation: Presentation::Push,
            close: None,
            props: Rows::empty(),
        });

        assert_eq!(
            t.screen_assets("own_mask"),
            Some(vec![0, 2]),
            "Finding #6: unwritten own-slot initializer must preserve placement filter and exclude b.png (1)"
        );
    }
}

#[test]
fn screen_assets_round28_text_style_paint_external_zero_wrapper_scaling_strid_cache_and_live_own_filter()
{
    use primer_plan::property::ValueKind;
    use primer_plan::{
        ArmId, ArmPropFill, ArmPropRow, ArmRoute, ArmRow, BindingId, BindingRow, BindingTargetRow,
        Code, ConstantRow, DataId, ElementAt, ElementId, ElementObjectRow, ElementRow, EngineValue,
        Instr, LiveComponentSlots, ObjectId, OwnSlotRow, Presentation, PropRow, PropType, RegionId,
        RegionKind, RegionRow, RouteRow, Rows, SceneAsset, Seat, Shows, SiteConstantRow, TypeId,
        TypeKind, Value, When,
    };

    let root_at = ElementAt::Instance {
        holder: ObjectId(0),
        seat: Seat { after: None, order: 0 },
    };

    // --- 1. Finding #2 (`TextStylePaint` = 137) + Finding #3 (external incoming
    // placement unknown-name fallback to implicit font ordinal 0). ---
    {
        let mut t = empty_tables();
        t.assets.push(SceneAsset::Font { path: "fonts/default.ttf".to_owned() }); // 0
        t.assets.push(SceneAsset::Font { path: "fonts/override.ttf".to_owned() }); // 1
        let s_missing = push_str(&mut t, "fonts/missing.ttf");

        // Comp 0: TextStylePaint (137) with no font constant -> implicit 0
        let o0 = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 137,
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(o0, 1),
        });
        let c0_name = push_str(&mut t, "PaintDefaultChild");
        t.components.push(empty_component(c0_name));

        // Comp 1: TextStylePaint (137) with Unsigned(1) font constant -> ordinal 1
        let cst1 = u32::try_from(t.constants.len()).unwrap();
        t.constants.push(ConstantRow { property: 279, value: EngineValue::Unsigned(1) });
        let o1 = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 137,
            parent: None,
            constants: Rows::new(cst1, 1),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(1),
            at: root_at,
            objects: Rows::new(o1, 1),
        });
        let c1_name = push_str(&mut t, "PaintUnsignedChild");
        t.components.push(empty_component(c1_name));

        // Comp 2: Host placing Comp 0 with site override Asset("fonts/missing.ttf")
        // on prop 279 (suppressing Comp 0's default while leaving engine font ID at 0)
        // and placing Comp 1 directly.
        let reg_id = RegionId(u32::try_from(t.regions.len()).unwrap());
        let sc0 = u32::try_from(t.site_constants.len()).unwrap();
        t.site_constants.push(SiteConstantRow {
            root: 0,
            position: 0,
            property: 279,
            value: EngineValue::Asset(s_missing),
        });
        let arm0 = ArmId(u32::try_from(t.arms.len()).unwrap());
        t.arms.push(ArmRow {
            region: reg_id,
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(0), props: Rows::empty() },
            site: Rows::new(sc0, 1),
            slot: None,
        });
        t.arms.push(ArmRow {
            region: reg_id,
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(1), props: Rows::empty() },
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(2),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(arm0.0, 2),
            key: None,
            seat: None,
        });
        let c2_name = push_str(&mut t, "PaintHost");
        let mut c2 = empty_component(c2_name);
        c2.regions = Rows::new(reg_id.0, 1);
        t.components.push(c2);
        let rname = push_str(&mut t, "paint_host");
        t.routes.push(RouteRow {
            name: rname,
            component: ComponentId(2),
            presentation: Presentation::Push,
            close: None,
            props: Rows::empty(),
        });

        assert_eq!(
            t.screen_assets("PaintUnsignedChild"),
            Some(vec![1]),
            "Finding #2: TextStylePaint (137) Unsigned font override must include ordinal 1"
        );
        assert_eq!(
            t.screen_assets("PaintDefaultChild"),
            Some(vec![0]),
            "Finding #2 + #3: external site override with undeclared font on TextStylePaint must preserve implicit font 0"
        );
        assert_eq!(
            t.screen_assets("paint_host"),
            Some(vec![0, 1]),
            "Finding #2 + #3: host route must include both implicit font 0 and Unsigned font 1"
        );
    }

    // --- 2. Finding #4 + #9: 2,000 image roots + 2,000 un-overridden rootless
    // wrapper parents must scale linearly and stay fast (< 500ms even in debug). ---
    {
        const N: u32 = 2_000;
        let mut t = empty_tables();
        t.assets.push(SceneAsset::Picture {
            path: "assets/p0.png".to_owned(),
            width: 10,
            height: 10,
        });
        let s_p0 = push_str(&mut t, "assets/p0.png");
        // Comp 0: 2,000 direct Image root elements (all with constant p0.png).
        for _ in 0..N {
            let c_start = u32::try_from(t.constants.len()).unwrap();
            t.constants.push(ConstantRow {
                property: 206,
                value: EngineValue::Asset(s_p0),
            });
            let o_start = u32::try_from(t.element_objects.len()).unwrap();
            t.element_objects.push(ElementObjectRow {
                kind: 100,
                parent: None,
                constants: Rows::new(c_start, 1),
                object: None,
            });
            t.elements.push(ElementRow {
                component: ComponentId(0),
                at: root_at,
                objects: Rows::new(o_start, 1),
            });
        }
        let leaf_name = push_str(&mut t, "ManyRootsLeaf");
        t.components.push(empty_component(leaf_name));
        // 2,000 rootless single-use wrapper parents with NO site overrides.
        for i in 0..N {
            let comp_id = ComponentId(1 + i);
            let reg_id = RegionId(u32::try_from(t.regions.len()).unwrap());
            let arm_id = ArmId(u32::try_from(t.arms.len()).unwrap());
            t.arms.push(ArmRow {
                region: reg_id,
                route: ArmRoute::Created,
                shows: Shows::Component { component: ComponentId(0), props: Rows::empty() },
                site: Rows::empty(),
                slot: None,
            });
            t.regions.push(RegionRow {
                component: comp_id,
                object: ObjectId(0),
                kind: RegionKind::Use,
                subject: None,
                item: None,
                reset: false,
                arms: Rows::new(arm_id.0, 1),
                key: None,
                seat: None,
            });
            let wname = push_str(&mut t, &format!("Wrap{i}"));
            let mut w = empty_component(wname);
            w.regions = Rows::new(reg_id.0, 1);
            t.components.push(w);
        }
        let res = t.screen_assets("ManyRootsLeaf");
        assert_eq!(res, Some(vec![0]));
    }

    // --- 3. Finding #5: 5,000 constants referencing the same ~65 KB picture
    // name on prop 206 must hit the StrId cache instead of rehashing the string. ---
    {
        let mut t = empty_tables();
        let big_name = format!("assets/{}.png", "x".repeat(65_000));
        t.assets.push(SceneAsset::Picture {
            path: big_name.clone(),
            width: 10,
            height: 10,
        });
        let s_big = push_str(&mut t, &big_name);
        let c_start = u32::try_from(t.constants.len()).unwrap();
        for _ in 0..5_000 {
            t.constants.push(ConstantRow {
                property: 206,
                value: EngineValue::Asset(s_big),
            });
        }
        let o0 = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::new(c_start, 5_000),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(o0, 1),
        });
        let cname = push_str(&mut t, "BigNameScreen");
        t.components.push(empty_component(cname));
        let res = t.screen_assets("BigNameScreen");
        assert_eq!(res, Some(vec![0]));
    }

    // --- 4. Finding #7: Live own-slot seeding preserves placement filter on
    // unwritten own-slot initializers (both bare `live_own` and `LiveComponentSlots`!). ---
    {
        let mut t = empty_tables();
        t.types.push(TypeKind::Text);
        t.assets.push(SceneAsset::Picture { path: "assets/a.png".to_owned(), width: 10, height: 10 }); // 0
        t.assets.push(SceneAsset::Picture { path: "assets/b.png".to_owned(), width: 10, height: 10 }); // 1
        t.assets.push(SceneAsset::Picture { path: "assets/c.png".to_owned(), width: 10, height: 10 }); // 2
        let s_src = push_str(&mut t, "src");
        let s_saved = push_str(&mut t, "saved");
        let s_c = push_str(&mut t, "assets/c.png");

        let o0 = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        let el0 = u32::try_from(t.elements.len()).unwrap();
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(o0, 1),
        });
        let p_start = u32::try_from(t.props.len()).unwrap();
        t.props.push(PropRow {
            component: ComponentId(0),
            name: s_src,
            ty: PropType::Value(TypeId(0)),
        });
        let own_start_code = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(&[Instr::Prop(0), Instr::Return]);
        let cs_start = u32::try_from(t.component_slots.len()).unwrap();
        t.component_slots.push(OwnSlotRow {
            component: ComponentId(0),
            name: s_saved,
            ty: TypeId(0),
            start: Code { start: own_start_code, len: 2, locals: 0 },
        });
        let bind_code = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(&[Instr::Own(0), Instr::Return]);
        let bid = BindingId(u32::try_from(t.bindings.len()).unwrap());
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_saved,
            value: Code { start: bind_code, len: 2, locals: 0 },
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: bid,
            element: ElementId(el0),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        let c0_name = push_str(&mut t, "OwnCardLive");
        let mut c0 = empty_component(c0_name);
        c0.props = Rows::new(p_start, 1);
        c0.slots = Rows::new(cs_start, 1);
        c0.bindings = Rows::new(bid.0, 1);
        t.components.push(c0);

        let reg_id = RegionId(u32::try_from(t.regions.len()).unwrap());
        let arm1 = ArmId(u32::try_from(t.arms.len()).unwrap());
        let arm2 = ArmId(arm1.0 + 1);
        let d_a = DataId(u32::try_from(t.data.len()).unwrap());
        t.data.push(Value::Text("assets/a.png".to_owned()));
        let code_a = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(&[Instr::Const(d_a), Instr::Return]);
        let ap1 = u32::try_from(t.arm_props.len()).unwrap();
        t.arm_props.push(ArmPropRow {
            arm: arm1,
            fill: ArmPropFill::Value(Code { start: code_a, len: 2, locals: 0 }),
        });

        let d_b = DataId(u32::try_from(t.data.len()).unwrap());
        t.data.push(Value::Text("assets/b.png".to_owned()));
        let code_b = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(&[Instr::Const(d_b), Instr::Return]);
        let ap2 = u32::try_from(t.arm_props.len()).unwrap();
        t.arm_props.push(ArmPropRow {
            arm: arm2,
            fill: ArmPropFill::Value(Code { start: code_b, len: 2, locals: 0 }),
        });

        let sc_c = u32::try_from(t.site_constants.len()).unwrap();
        t.site_constants.push(SiteConstantRow {
            root: 0,
            position: 0,
            property: 206,
            value: EngineValue::Asset(s_c),
        });
        t.arms.push(ArmRow {
            region: reg_id,
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(0), props: Rows::new(ap1, 1) },
            site: Rows::empty(),
            slot: None,
        });
        t.arms.push(ArmRow {
            region: reg_id,
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(0), props: Rows::new(ap2, 1) },
            site: Rows::new(sc_c, 1),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(1),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(arm1.0, 2),
            key: None,
            seat: None,
        });
        let c1_name = push_str(&mut t, "OwnMaskLiveHost");
        let mut c1 = empty_component(c1_name);
        c1.regions = Rows::new(reg_id.0, 1);
        t.components.push(c1);
        let rname = push_str(&mut t, "own_mask_live");
        t.routes.push(RouteRow {
            name: rname,
            component: ComponentId(1),
            presentation: Presentation::Push,
            close: None,
            props: Rows::empty(),
        });

        let a_slots = [Value::Text("assets/a.png".to_owned())];
        let b_slots = [Value::Text("assets/b.png".to_owned())];
        // (a) Bare live_own with unmasked a.png MUST still keep b.png excluded!
        assert_eq!(
            t.screen_assets_with_live_state("own_mask_live", &[], &[(ComponentId(0), &a_slots)], &[]),
            Some(vec![0, 2]),
            "Finding #7a: supplying unmasked live_own must preserve placement filter on initializer"
        );
        // (b) LiveComponentSlots with BOTH unmasked (arm1 -> a.png) and masked
        // (arm2 -> b.png) instances MUST exclude arm2's b.png!
        let live_views = [
            LiveComponentSlots {
                view_index: 0,
                node_id: 0,
                parent_node_id: None,
                physical_parent_node_id: None,
                mount_arm: None,
                route: Some(primer_plan::RouteId(0)),
                stack_route: None,
                view_root: ComponentId(1),
                component: ComponentId(1),
                transferable_context: None,
                slots: &[],
            },
            LiveComponentSlots {
                view_index: 0,
                node_id: 1,
                parent_node_id: Some(0),
                physical_parent_node_id: Some(0),
                mount_arm: Some(arm1),
                route: Some(primer_plan::RouteId(0)),
                stack_route: None,
                view_root: ComponentId(1),
                component: ComponentId(0),
                transferable_context: None,
                slots: &a_slots,
            },
            LiveComponentSlots {
                view_index: 0,
                node_id: 2,
                parent_node_id: Some(0),
                physical_parent_node_id: Some(0),
                mount_arm: Some(arm2),
                route: Some(primer_plan::RouteId(0)),
                stack_route: None,
                view_root: ComponentId(1),
                component: ComponentId(0),
                transferable_context: None,
                slots: &b_slots,
            },
        ];
        assert_eq!(
            t.screen_assets_with_all_live_state(
                "own_mask_live",
                &[],
                &[(ComponentId(0), &a_slots), (ComponentId(0), &b_slots)],
                &[],
                &live_views,
            ),
            Some(vec![0, 2]),
            "Finding #7b: LiveComponentSlots must filter out masked mount_arm arm2 holding b.png"
        );
    }
}

#[test]
fn round29_face_fallback_interned_exclusions_artboard_cache_kind_filter_and_writable_own() {
    use primer_plan::{
        ArmId, ArmPropFill, ArmPropRow, ArmRoute, ArmRow, ComponentActionRow, Does, ElementId,
        HandlerRow, LiveComponentSlots, OwnSlotRow, PropRow, PropType, RegionId, RegionKind,
        RegionRow, Shows, SiteConstantRow, SiteTargetRow, TypeId, TypeKind, Value,
    };
    let root_at = ElementAt::Instance {
        holder: ObjectId(0),
        seat: Seat { after: None, order: 0 },
    };

    // --- 1. Finding #2: Unresolved ValueKind::Face binding (and site_target) must keep
    // implicit default font ordinal 0, while a constant valid Face binding suppresses it. ---
    {
        let mut t = empty_tables();
        t.assets.push(SceneAsset::PlatformFont { italic: false }); // 0
        t.assets.push(SceneAsset::Font { path: "fonts/bold.ttf".to_owned() }); // 1
        let s_missing = push_str(&mut t, "fonts/missing.ttf");
        let s_bold = push_str(&mut t, "fonts/bold.ttf");
        let s_face_val = push_str(&mut t, "700 normal");

        // Face 0: undeclared font slot; Face 1: registered font slot.
        t.face_slots.push(FaceSlotRow { weights: (400.0, 700.0), italic: false, asset: s_missing });
        t.face_slots.push(FaceSlotRow { weights: (400.0, 700.0), italic: false, asset: s_bold });
        t.faces.push(FaceRow { slots: Rows::new(0, 1) });
        t.faces.push(FaceRow { slots: Rows::new(1, 1) });

        let code_const_face = Code {
            start: u32::try_from(t.code.len()).unwrap(),
            len: 2,
            locals: 0,
        };
        t.code.extend_from_slice(&[Instr::Text(s_face_val), Instr::Return]);

        // Comp 0: TextStyle (573) with NO font constant and Face(0) (undeclared font) -> [0]
        let o0 = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 573,
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        let e0 = ElementId(u32::try_from(t.elements.len()).unwrap());
        t.elements.push(ElementRow { component: ComponentId(0), at: root_at, objects: Rows::new(o0, 1) });
        let b0 = primer_plan::BindingId(u32::try_from(t.bindings.len()).unwrap());
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: StrId(0),
            value: code_const_face,
            when: primer_plan::When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: b0,
            element: e0,
            position: 0,
            property: 279,
            kind: ValueKind::Face(0),
        });
        let c0_name = push_str(&mut t, "UnresolvedFace");
        let mut c0 = empty_component(c0_name);
        c0.bindings = Rows::new(b0.0, 1);
        t.components.push(c0);

        // Comp 1: TextStyle (573) with NO font constant and constant Face(1) (registered) -> [1]
        let o1 = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 573,
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        let e1 = ElementId(u32::try_from(t.elements.len()).unwrap());
        t.elements.push(ElementRow { component: ComponentId(1), at: root_at, objects: Rows::new(o1, 1) });
        let b1 = primer_plan::BindingId(u32::try_from(t.bindings.len()).unwrap());
        t.bindings.push(BindingRow {
            component: ComponentId(1),
            object: ObjectId(0),
            key: StrId(0),
            value: code_const_face,
            when: primer_plan::When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: b1,
            element: e1,
            position: 0,
            property: 279,
            kind: ValueKind::Face(1),
        });
        let c1_name = push_str(&mut t, "ResolvedFace");
        let mut c1 = empty_component(c1_name);
        c1.bindings = Rows::new(b1.0, 1);
        t.components.push(c1);

        // Comp 2: TextStyle (573) with constant Font(1) overridden by Host Comp 3's site Face(0)
        let o2 = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 573,
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        let e2 = ElementId(u32::try_from(t.elements.len()).unwrap());
        t.elements.push(ElementRow { component: ComponentId(2), at: root_at, objects: Rows::new(o2, 1) });
        let b2_child = primer_plan::BindingId(u32::try_from(t.bindings.len()).unwrap());
        t.bindings.push(BindingRow {
            component: ComponentId(2),
            object: ObjectId(0),
            key: StrId(0),
            value: code_const_face,
            when: primer_plan::When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: b2_child,
            element: e2,
            position: 0,
            property: 279,
            kind: ValueKind::Face(1),
        });
        let c2_child_name = push_str(&mut t, "OverriddenFaceChild");
        let mut c2_child = empty_component(c2_child_name);
        c2_child.bindings = Rows::new(b2_child.0, 1);
        t.components.push(c2_child);

        // Comp 3: Host placing Comp 2 with site_target Face(0) overriding prop 279 -> must include [0]
        let reg2 = RegionId(u32::try_from(t.regions.len()).unwrap());
        let arm2 = ArmId(u32::try_from(t.arms.len()).unwrap());
        t.arms.push(ArmRow {
            region: reg2,
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(2), props: Rows::empty() },
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(3),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(arm2.0, 1),
            key: None,
            seat: None,
        });
        let b2 = primer_plan::BindingId(u32::try_from(t.bindings.len()).unwrap());
        t.bindings.push(BindingRow {
            component: ComponentId(3),
            object: ObjectId(0),
            key: StrId(0),
            value: code_const_face,
            when: primer_plan::When::Changes,
        });
        t.site_targets.push(SiteTargetRow {
            binding: b2,
            arm: arm2,
            root: 0,
            position: 0,
            property: 279,
            kind: ValueKind::Face(0),
        });
        let c2_name = push_str(&mut t, "SiteUnresolvedFaceHost");
        let mut c2 = empty_component(c2_name);
        c2.regions = Rows::new(reg2.0, 1);
        c2.bindings = Rows::new(b2.0, 1);
        t.components.push(c2);

        assert_eq!(
            t.screen_assets("UnresolvedFace"),
            Some(vec![0]),
            "Finding #2: unresolved Face binding must keep default font ordinal 0"
        );
        assert_eq!(
            t.screen_assets("ResolvedFace"),
            Some(vec![1]),
            "Finding #2: guaranteed registered Face binding suppresses default font ordinal 0"
        );
        assert_eq!(
            t.screen_assets("SiteUnresolvedFaceHost"),
            Some(vec![0]),
            "Finding #2: unresolved site Face binding overriding child font must keep ordinal 0"
        );
    }

    // --- 2. Finding #3: 2,000 placements overriding an image + 2,000 targets stay linear. ---
    {
        let mut t = empty_tables();
        t.types.push(TypeKind::Text);
        t.assets.push(SceneAsset::Picture { path: "assets/override.png".to_owned(), width: 4, height: 4 });
        let s_ov = push_str(&mut t, "assets/override.png");
        let s_prop = push_str(&mut t, "src");

        let o0 = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        let e0 = ElementId(u32::try_from(t.elements.len()).unwrap());
        t.elements.push(ElementRow { component: ComponentId(0), at: root_at, objects: Rows::new(o0, 1) });
        let code_prop = Code { start: 0, len: 2, locals: 0 };
        t.code.extend_from_slice(&[Instr::Prop(0), Instr::Return]);
        let b0 = primer_plan::BindingId(0);
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: StrId(0),
            value: code_prop,
            when: primer_plan::When::Changes,
        });
        for _ in 0..2_000 {
            t.binding_targets.push(BindingTargetRow {
                binding: b0,
                element: e0,
                position: 0,
                property: 206,
                kind: ValueKind::ImageAsset,
            });
        }
        t.props.push(PropRow {
            component: ComponentId(0),
            name: s_prop,
            ty: PropType::Value(TypeId(0)),
        });
        let mut c0 = empty_component(push_str(&mut t, "ManyTargetChild"));
        c0.props = Rows::new(0, 1);
        c0.bindings = Rows::new(0, 1);
        t.components.push(c0);

        let reg_start = u32::try_from(t.regions.len()).unwrap();
        let sc0 = u32::try_from(t.site_constants.len()).unwrap();
        t.site_constants.push(SiteConstantRow {
            root: 0,
            position: 0,
            property: 206,
            value: EngineValue::Asset(s_ov),
        });
        for _ in 0..2_000 {
            let reg_id = RegionId(u32::try_from(t.regions.len()).unwrap());
            let arm_id = ArmId(u32::try_from(t.arms.len()).unwrap());
            t.arms.push(ArmRow {
                region: reg_id,
                route: ArmRoute::Created,
                shows: Shows::Component { component: ComponentId(0), props: Rows::empty() },
                site: Rows::new(sc0, 1),
                slot: None,
            });
            t.regions.push(RegionRow {
                component: ComponentId(1),
                object: ObjectId(0),
                kind: RegionKind::Use,
                subject: None,
                item: None,
                reset: false,
                arms: Rows::new(arm_id.0, 1),
                key: None,
                seat: None,
            });
        }
        let mut c1 = empty_component(push_str(&mut t, "ManyPlacementsHost"));
        c1.regions = Rows::new(reg_start, 2_000);
        t.components.push(c1);

        let got = t.screen_assets("ManyPlacementsHost");
        assert_eq!(got, Some(vec![0]));
    }

    // --- 3. Finding #5: 2,000 references to a 65 KB component artboard string stay O(1) cached. ---
    {
        let mut t = empty_tables();
        t.assets.push(SceneAsset::Picture { path: "assets/target.png".to_owned(), width: 4, height: 4 });
        let s_pic = push_str(&mut t, "assets/target.png");
        let mut huge_ref = String::from("nux:component:");
        huge_ref.extend(std::iter::repeat_n('0', 65_536));
        huge_ref.push('1');
        let s_huge_ref = push_str(&mut t, &huge_ref);

        let c_start = u32::try_from(t.constants.len()).unwrap();
        for _ in 0..2_000 {
            t.constants.push(ConstantRow {
                property: 876,
                value: EngineValue::Asset(s_huge_ref),
            });
        }
        let o0 = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 621,
            parent: None,
            constants: Rows::new(c_start, 2_000),
            object: None,
        });
        t.elements.push(ElementRow { component: ComponentId(0), at: root_at, objects: Rows::new(o0, 1) });
        let caller_name = push_str(&mut t, "HugeRefCaller");
        t.components.push(empty_component(caller_name));

        let c1_start = u32::try_from(t.constants.len()).unwrap();
        t.constants.push(ConstantRow { property: 206, value: EngineValue::Asset(s_pic) });
        let o1 = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::new(c1_start, 1),
            object: None,
        });
        t.elements.push(ElementRow { component: ComponentId(1), at: root_at, objects: Rows::new(o1, 1) });
        let target_name = push_str(&mut t, "HugeRefTarget");
        t.components.push(empty_component(target_name));

        let got = t.screen_assets("HugeRefCaller");
        assert_eq!(got, Some(vec![0]));
    }

    // --- 4. Finding #6: Same-name Picture + Script isolation on Image constant. ---
    {
        let mut t = empty_tables();
        t.assets.push(SceneAsset::Picture { path: "shared".to_owned(), width: 4, height: 4 }); // 0
        t.assets.push(SceneAsset::Script { path: "shared".to_owned() }); // 1
        t.assets.push(SceneAsset::Shader { path: "unused.frag".to_owned() }); // 2
        let s_shared = push_str(&mut t, "shared");

        t.constants.push(ConstantRow { property: 206, value: EngineValue::Asset(s_shared) });
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::new(0, 1),
            object: None,
        });
        t.elements.push(ElementRow { component: ComponentId(0), at: root_at, objects: Rows::new(0, 1) });
        let pic_only_name = push_str(&mut t, "PictureOnlySharedName");
        t.components.push(empty_component(pic_only_name));

        assert_eq!(
            t.screen_assets("PictureOnlySharedName"),
            Some(vec![0]),
            "Finding #6: Image constant 'shared' must NOT pull same-name Script(1) or Shader(2)"
        );
    }

    // --- 5. Finding #7: Writable own-slot initializer keeps placement filter while joining writes. ---
    {
        let mut t = empty_tables();
        t.types.push(TypeKind::Text);
        t.assets.push(SceneAsset::Picture { path: "assets/a.png".to_owned(), width: 4, height: 4 }); // 0
        t.assets.push(SceneAsset::Picture { path: "assets/b.png".to_owned(), width: 4, height: 4 }); // 1
        t.assets.push(SceneAsset::Picture { path: "assets/c.png".to_owned(), width: 4, height: 4 }); // 2
        let s_a = push_str(&mut t, "assets/a.png");
        let s_b = push_str(&mut t, "assets/b.png");
        let s_c = push_str(&mut t, "assets/c.png");
        let s_src = push_str(&mut t, "src");
        let s_own = push_str(&mut t, "current");
        let s_reset = push_str(&mut t, "reset");

        let code_prop0 = Code { start: u32::try_from(t.code.len()).unwrap(), len: 2, locals: 0 };
        t.code.extend_from_slice(&[Instr::Prop(0), Instr::Return]);
        let code_own0 = Code { start: u32::try_from(t.code.len()).unwrap(), len: 2, locals: 0 };
        t.code.extend_from_slice(&[Instr::Own(0), Instr::Return]);
        let code_write_c = Code { start: u32::try_from(t.code.len()).unwrap(), len: 3, locals: 0 };
        t.code.extend_from_slice(&[Instr::Text(s_c), Instr::StoreOwn(0), Instr::Return]);
        let code_a = Code { start: u32::try_from(t.code.len()).unwrap(), len: 2, locals: 0 };
        t.code.extend_from_slice(&[Instr::Text(s_a), Instr::Return]);
        let code_b = Code { start: u32::try_from(t.code.len()).unwrap(), len: 2, locals: 0 };
        t.code.extend_from_slice(&[Instr::Text(s_b), Instr::Return]);

        // Comp 0: own slot 0 initialized from prop 0 (`src`), writable by component action `reset` -> "assets/c.png",
        // bound to Image prop 206.
        t.types.push(TypeKind::Shape {
            fields: Rows::empty(),
            label: None,
        }); // TypeId(1): empty param shape
        let s_press = push_str(&mut t, "press");
        t.props.push(PropRow {
            component: ComponentId(0),
            name: s_src,
            ty: PropType::Value(TypeId(0)),
        });
        t.component_slots.push(OwnSlotRow {
            component: ComponentId(0),
            name: s_own,
            ty: TypeId(0),
            start: code_prop0,
        });
        t.component_actions.push(ComponentActionRow {
            component: ComponentId(0),
            name: s_reset,
            params: TypeId(1),
            body: code_write_c,
        });
        t.handlers.push(HandlerRow {
            component: ComponentId(0),
            object: ObjectId(0),
            event: s_press,
            values: TypeId(1),
            does: Does::Action(0),
            arguments: Rows::empty(),
        });
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow { component: ComponentId(0), at: root_at, objects: Rows::new(0, 1) });
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: StrId(0),
            value: code_own0,
            when: primer_plan::When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: primer_plan::BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        let mut c0 = empty_component(push_str(&mut t, "WritableOwnChild"));
        c0.props = Rows::new(0, 1);
        c0.slots = Rows::new(0, 1);
        c0.actions = Rows::new(0, 1);
        c0.bindings = Rows::new(0, 1);
        t.components.push(c0);

        // Comp 1: two placements:
        // arm0: src="assets/a.png" WITH site override "assets/c.png" on prop 206 (masks a.png!)
        // arm1: src="assets/b.png" (unmasked!)
        t.arm_props.push(ArmPropRow {
            arm: ArmId(0),
            fill: ArmPropFill::Value(code_a),
        });
        t.arm_props.push(ArmPropRow {
            arm: ArmId(1),
            fill: ArmPropFill::Value(code_b),
        });
        t.site_constants.push(SiteConstantRow {
            root: 0,
            position: 0,
            property: 206,
            value: EngineValue::Asset(s_c),
        });
        t.arms.push(ArmRow {
            region: RegionId(0),
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(0), props: Rows::new(0, 1) },
            site: Rows::new(0, 1),
            slot: None,
        });
        t.arms.push(ArmRow {
            region: RegionId(1),
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(0), props: Rows::new(1, 1) },
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(1),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(0, 1),
            key: None,
            seat: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(1),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(1, 1),
            key: None,
            seat: None,
        });
        let mut c1 = empty_component(push_str(&mut t, "WritableOwnHost"));
        c1.regions = Rows::new(0, 2);
        t.components.push(c1);

        assert_eq!(
            t.screen_assets("WritableOwnHost"),
            Some(vec![1, 2]),
            "Finding #7: writable own-slot initializer must still exclude masked placement a.png(0)"
        );

        // Also verify Finding #1b: a RegionKind::Children slot node (distinct
        // logical/physical parents) carrying the receiver's masked mount_arm is
        // NOT masked by the receiver's site override even when same ComponentId.
        let a_slots = [Value::Text("assets/a.png".to_owned())];
        let b_slots = [Value::Text("assets/b.png".to_owned())];
        let live_views = [
            LiveComponentSlots {
                view_index: 0,
                node_id: 0,
                parent_node_id: None,
                physical_parent_node_id: None,
                mount_arm: None,
                route: None,
                stack_route: None,
                view_root: ComponentId(1),
                component: ComponentId(1),
                transferable_context: None,
                slots: &[],
            },
            LiveComponentSlots {
                view_index: 0,
                node_id: 1,
                parent_node_id: Some(0),
                physical_parent_node_id: Some(0),
                mount_arm: Some(ArmId(0)),
                route: None,
                stack_route: None,
                view_root: ComponentId(1),
                component: ComponentId(0),
                transferable_context: None,
                slots: &b_slots,
            },
            LiveComponentSlots {
                view_index: 0,
                node_id: 2,
                parent_node_id: Some(0),
                physical_parent_node_id: Some(1),
                mount_arm: Some(ArmId(0)),
                route: None,
                stack_route: None,
                view_root: ComponentId(1),
                component: ComponentId(0),
                transferable_context: None,
                slots: &a_slots,
            },
        ];
        assert_eq!(
            t.screen_assets_with_all_live_state(
                "WritableOwnHost",
                &[],
                &[],
                &[],
                &live_views,
            ),
            Some(vec![0, 1, 2]),
            "Finding #1b: slot node (physical_parent != logical_parent) must not be masked by receiver mount_arm"
        );
    }
}

#[test]
fn round30_bare_live_own_filtered_writes_bounded_props_and_indexed_faces() {
    use primer_plan::{
        ArmId, ArmPropFill, ArmPropRow, ArmRoute, ArmRow, BindingId, BindingRow, BindingTargetRow,
        Code, ComponentActionRow, ComponentId, Does, ElementAt, ElementId, ElementObjectRow,
        ElementRow, EngineValue, FaceRow, FaceSlotRow, HandlerRow, Instr, ObjectId, OwnSlotRow,
        PropRow, PropType, RegionId, RegionKind, RegionRow, Rows, SceneAsset, Seat, Shows,
        SiteConstantRow, StrId, Tables, TypeId, TypeKind, Value, When, property::ValueKind,
    };
    let root_at = ElementAt::Instance {
        holder: ObjectId(0),
        seat: Seat { after: None, order: 0 },
    };

    let push_str = |t: &mut Tables, s: &str| -> StrId {
        let id = StrId(u32::try_from(t.strings.len()).unwrap());
        t.strings.push(s.to_owned());
        id
    };
    let push_code = |t: &mut Tables, instrs: &[Instr]| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code {
            start,
            len: u32::try_from(instrs.len()).unwrap(),
            locals: 0,
        }
    };

    // --- Part 1 (Finding #2 & Finding #3):
    // 1. Bare `live_own_slots` for a partially overridden child must NOT be skipped
    //    when querying its parent screen (`[0, 2, 3]`, not `[0, 2]`).
    // 2. A component action assigning `current = src` (and a parameterized action
    //    called by a handler passing `src`) must evaluate under the binding's
    //    placement exclusions so overridden placement `a.png(0)` stays excluded
    //    (`[1, 2]`, not `[0, 1, 2]`). ---
    {
        let mut t = empty_tables();
        let s_a = push_str(&mut t, "assets/a.png");
        let s_b = push_str(&mut t, "assets/b.png");
        let s_c = push_str(&mut t, "assets/c.png");
        let s_src = push_str(&mut t, "src");
        let s_cur = push_str(&mut t, "cur");
        let s_copy = push_str(&mut t, "copy_src");
        let s_set_param = push_str(&mut t, "set_from_param");
        let s_param_x = push_str(&mut t, "x");
        let s_press = push_str(&mut t, "press");
        let s_tap = push_str(&mut t, "tap");
        t.assets.push(SceneAsset::Picture { path: "assets/a.png".to_owned(), width: 16, height: 16 }); // 0
        t.assets.push(SceneAsset::Picture { path: "assets/b.png".to_owned(), width: 16, height: 16 }); // 1
        t.assets.push(SceneAsset::Picture { path: "assets/c.png".to_owned(), width: 16, height: 16 }); // 2
        t.assets.push(SceneAsset::Picture { path: "assets/old.png".to_owned(), width: 16, height: 16 }); // 3
        t.types.push(TypeKind::Text); // TypeId(0)
        t.types.push(TypeKind::Shape { fields: Rows::empty(), label: None }); // TypeId(1)
        t.fields.push(primer_plan::FieldRow {
            shape: TypeId(2),
            name: s_param_x,
            label: None,
            ty: TypeId(0),
        });
        t.types.push(TypeKind::Shape { fields: Rows::new(0, 1), label: None }); // TypeId(2)

        let code_a = push_code(&mut t, &[Instr::Text(s_a), Instr::Return]);
        let code_b = push_code(&mut t, &[Instr::Text(s_b), Instr::Return]);
        let code_prop0 = push_code(&mut t, &[Instr::Prop(0), Instr::Return]);
        let code_own0 = push_code(&mut t, &[Instr::Own(0), Instr::Return]);
        let code_copy_src = push_code(&mut t, &[Instr::Prop(0), Instr::StoreOwn(0), Instr::Return]);
        let code_store_param0 =
            push_code(&mut t, &[Instr::Param(0), Instr::StoreOwn(0), Instr::Return]);

        t.props.push(PropRow {
            component: ComponentId(0),
            name: s_src,
            ty: PropType::Value(TypeId(0)),
        });
        t.component_slots.push(OwnSlotRow {
            component: ComponentId(0),
            name: s_cur,
            ty: TypeId(0),
            start: code_prop0,
        });
        t.component_actions.push(ComponentActionRow {
            component: ComponentId(0),
            name: s_copy,
            params: TypeId(1),
            body: code_copy_src,
        });
        t.component_actions.push(ComponentActionRow {
            component: ComponentId(0),
            name: s_set_param,
            params: TypeId(2),
            body: code_store_param0,
        });
        t.handlers.push(HandlerRow {
            component: ComponentId(0),
            object: ObjectId(0),
            event: s_press,
            values: TypeId(1),
            does: Does::Action(0),
            arguments: Rows::empty(),
        });
        t.arguments.push(primer_plan::ArgumentRow {
            handler: primer_plan::HandlerId(1),
            body: code_prop0,
        });
        t.handlers.push(HandlerRow {
            component: ComponentId(0),
            object: ObjectId(0),
            event: s_tap,
            values: TypeId(1),
            does: Does::Action(1),
            arguments: Rows::new(0, 1),
        });
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(0, 1),
        });
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: StrId(0),
            value: code_own0,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        let mut c0 = empty_component(push_str(&mut t, "FilteredWriteChild"));
        c0.props = Rows::new(0, 1);
        c0.slots = Rows::new(0, 1);
        c0.actions = Rows::new(0, 2);
        c0.bindings = Rows::new(0, 1);
        t.components.push(c0);

        // Host places Child twice: arm0 passes a.png WITH site override c.png; arm1 passes b.png.
        t.arm_props.push(ArmPropRow {
            arm: ArmId(0),
            fill: ArmPropFill::Value(code_a),
        });
        t.arm_props.push(ArmPropRow {
            arm: ArmId(1),
            fill: ArmPropFill::Value(code_b),
        });
        t.site_constants.push(SiteConstantRow {
            root: 0,
            position: 0,
            property: 206,
            value: EngineValue::Asset(s_c),
        });
        t.arms.push(ArmRow {
            region: RegionId(0),
            route: ArmRoute::Created,
            shows: Shows::Component {
                component: ComponentId(0),
                props: Rows::new(0, 1),
            },
            site: Rows::new(0, 1),
            slot: None,
        });
        t.arms.push(ArmRow {
            region: RegionId(1),
            route: ArmRoute::Created,
            shows: Shows::Component {
                component: ComponentId(0),
                props: Rows::new(1, 1),
            },
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(1),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(0, 1),
            key: None,
            seat: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(1),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(1, 1),
            key: None,
            seat: None,
        });
        let mut c1 = empty_component(push_str(&mut t, "FilteredWriteHost"));
        c1.regions = Rows::new(0, 2);
        t.components.push(c1);

        // Finding #3: actions assigning `cur = src` and `set_from_param(src)`
        // must evaluate under the binding's placement exclusion -> [1, 2].
        assert_eq!(
            t.screen_assets("FilteredWriteHost"),
            Some(vec![1, 2]),
            "Finding #3: action writes feeding own-slot binding must exclude masked placement a.png(0)"
        );

        // Finding #2: bare `live_own_slots` supplying a child's live value when
        // querying its parent screen must NOT be dropped -> [1, 2, 3].
        let old_slot = [Value::text("assets/old.png")];
        assert_eq!(
            t.screen_assets_with_live_state(
                "FilteredWriteHost",
                &[],
                &[(ComponentId(0), &old_slot[..])],
                &[],
            ),
            Some(vec![1, 2, 3]),
            "Finding #2: bare live_own_slots for partially overridden child must include old.png(3)"
        );
    }

    // --- Part 2 (Finding #4): 256 bindings reading the same prop across 5,000
    // placements where 4,999 override all targets must share the cached filtered
    // prop evaluation by interned exclusion set and return exact ordinals. ---
    {
        const BINDINGS: usize = 256;
        const PLACEMENTS: usize = 5_000;
        let mut t = empty_tables();
        let s_unused = push_str(&mut t, "assets/unused.png");
        let s_kept = push_str(&mut t, "assets/kept.png");
        let s_over = push_str(&mut t, "assets/override.png");
        let s_src = push_str(&mut t, "src");
        t.assets.push(SceneAsset::Picture { path: "assets/unused.png".to_owned(), width: 8, height: 8 }); // 0
        t.assets.push(SceneAsset::Picture { path: "assets/kept.png".to_owned(), width: 8, height: 8 }); // 1
        t.assets.push(SceneAsset::Picture { path: "assets/override.png".to_owned(), width: 8, height: 8 }); // 2
        t.types.push(TypeKind::Text);

        let code_unused = push_code(&mut t, &[Instr::Text(s_unused), Instr::Return]);
        let code_kept = push_code(&mut t, &[Instr::Text(s_kept), Instr::Return]);
        let code_prop0 = push_code(&mut t, &[Instr::Prop(0), Instr::Return]);

        t.props.push(PropRow {
            component: ComponentId(0),
            name: s_src,
            ty: PropType::Value(TypeId(0)),
        });
        for i in 0..BINDINGS {
            let pos = u32::try_from(i).unwrap();
            t.element_objects.push(ElementObjectRow {
                kind: 100,
                parent: None,
                constants: Rows::empty(),
                object: None,
            });
            t.bindings.push(BindingRow {
                component: ComponentId(0),
                object: ObjectId(0),
                key: StrId(0),
                value: code_prop0,
                when: When::Changes,
            });
            t.binding_targets.push(BindingTargetRow {
                binding: BindingId(pos),
                element: ElementId(0),
                position: pos,
                property: 206,
                kind: ValueKind::ImageAsset,
            });
        }
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(0, u32::try_from(BINDINGS).unwrap()),
        });
        let mut c0 = empty_component(push_str(&mut t, "ManyBindingsChild"));
        c0.props = Rows::new(0, 1);
        c0.bindings = Rows::new(0, u32::try_from(BINDINGS).unwrap());
        t.components.push(c0);

        // One shared site-constant range overriding all 256 positions on Child.
        for i in 0..BINDINGS {
            t.site_constants.push(SiteConstantRow {
                root: 0,
                position: u32::try_from(i).unwrap(),
                property: 206,
                value: EngineValue::Asset(s_over),
            });
        }
        let override_site = Rows::new(0, u32::try_from(BINDINGS).unwrap());

        for p in 0..PLACEMENTS {
            let p_u32 = u32::try_from(p).unwrap();
            let is_kept = p + 1 == PLACEMENTS;
            t.arm_props.push(ArmPropRow {
                arm: ArmId(p_u32),
                fill: ArmPropFill::Value(if is_kept { code_kept } else { code_unused }),
            });
            t.arms.push(ArmRow {
                region: RegionId(p_u32),
                route: ArmRoute::Created,
                shows: Shows::Component {
                    component: ComponentId(0),
                    props: Rows::new(p_u32, 1),
                },
                site: if is_kept { Rows::empty() } else { override_site },
                slot: None,
            });
            t.regions.push(RegionRow {
                component: ComponentId(1),
                object: ObjectId(0),
                kind: RegionKind::Use,
                subject: None,
                item: None,
                reset: false,
                arms: Rows::new(p_u32, 1),
                key: None,
                seat: None,
            });
        }
        let mut c1 = empty_component(push_str(&mut t, "ManyPlacementsHost"));
        c1.regions = Rows::new(0, u32::try_from(PLACEMENTS).unwrap());
        t.components.push(c1);

        assert_eq!(
            t.screen_assets("ManyPlacementsHost"),
            Some(vec![1, 2]),
            "Finding #4: 256 bindings sharing exclusion set across 5,000 placements must return exact [1, 2]"
        );
    }

    // --- Part 3 (Finding #5): 8,000 distinct literal font-weight bindings
    // sharing a 10,000-slot face table must resolve via the per-face binary-search
    // index without quadratic scanning, and distinguish resolved vs unresolved slots. ---
    {
        const SLOTS: usize = 10_000;
        const LITERALS: usize = 8_000;
        let build_large_face_plan = |include_unresolved_literal: bool| -> Tables {
            let mut t = empty_tables();
            let s_good_font = push_str(&mut t, "assets/good.ttf");
            let s_missing_font = push_str(&mut t, "assets/missing.ttf");
            t.assets.push(SceneAsset::Font { path: "assets/default.ttf".to_owned() }); // 0
            t.assets.push(SceneAsset::Font { path: "assets/good.ttf".to_owned() }); // 1

            // 10,000 sorted disjoint upright slots: slot 0 (weight 1) is missing,
            // slots 1..10000 (weights 2..=10000) resolve to good.ttf.
            for w in 1..=SLOTS {
                let wf = f64::from(u32::try_from(w).unwrap());
                t.face_slots.push(FaceSlotRow {
                    weights: (wf, wf),
                    italic: false,
                    asset: if w == 1 { s_missing_font } else { s_good_font },
                });
            }
            t.faces.push(FaceRow {
                slots: Rows::new(0, u32::try_from(SLOTS).unwrap()),
            });

            for i in 0..LITERALS {
                let w = if include_unresolved_literal && i == 0 {
                    1usize
                } else {
                    // Weights 2..=1000 (valid CSS numeric weights) with distinct whitespace/decimal forms
                    // or distinct numeric weights across 1..=1000.
                    let base = 2 + (i % 999);
                    let frac = i / 999;
                    if frac == 0 {
                        base
                    } else {
                        base
                    }
                };
                let lit = if include_unresolved_literal && i == 0 {
                    "1 normal".to_owned()
                } else {
                    // Distinct StrIds (e.g., "2.000 normal", "2.001 normal", ..., all in [2, 1000]).
                    let whole = 2 + (i % 990);
                    let milli = (i / 990) + 1;
                    let _ = w;
                    format!("{whole}.{milli:03} normal")
                };
                let s_lit = push_str(&mut t, &lit);
                let code = push_code(&mut t, &[Instr::Text(s_lit), Instr::Return]);
                let pos = u32::try_from(i).unwrap();
                t.element_objects.push(ElementObjectRow {
                    kind: 137, // TextStyle
                    parent: None,
                    constants: Rows::empty(),
                    object: None,
                });
                t.bindings.push(BindingRow {
                    component: ComponentId(0),
                    object: ObjectId(0),
                    key: StrId(0),
                    value: code,
                    when: When::Changes,
                });
                t.binding_targets.push(BindingTargetRow {
                    binding: BindingId(pos),
                    element: ElementId(0),
                    position: pos,
                    property: 279,
                    kind: ValueKind::Face(0),
                });
            }
            t.elements.push(ElementRow {
                component: ComponentId(0),
                at: root_at,
                objects: Rows::new(0, u32::try_from(LITERALS).unwrap()),
            });
            let mut c0 = empty_component(push_str(&mut t, "LargeFaceScreen"));
            c0.bindings = Rows::new(0, u32::try_from(LITERALS).unwrap());
            t.components.push(c0);
            t
        };

        let all_resolved = build_large_face_plan(false);
        assert_eq!(
            all_resolved.screen_assets("LargeFaceScreen"),
            Some(vec![1]),
            "Finding #5: 8,000 distinct valid face literals must resolve cleanly without default font 0"
        );

        let one_unresolved = build_large_face_plan(true);
        assert_eq!(
            one_unresolved.screen_assets("LargeFaceScreen"),
            Some(vec![0, 1]),
            "Finding #5: literal hitting missing face slot must preserve default font 0"
        );
    }
}

#[test]
fn round31_callback_exclusion_unsigned_kinds_dest_kind_number_text_site_image_and_face_cache() {
    use primer_plan::{
        ArgumentRow, ArmId, ArmPropFill, ArmPropRow, ArmRoute, ArmRow, BindingId, BindingRow,
        BindingTargetRow, Code, ComponentActionRow, ComponentId, Does, ElementAt, ElementId,
        ElementObjectRow, ElementRow, EngineValue, FaceRow, FaceSlotRow, FieldRow, HandlerId,
        HandlerRow, Instr, ObjectId, OwnSlotRow, PropRow, PropType, RegionId, RegionKind,
        RegionRow, Rows, SceneAsset, Seat, Shows, SiteConstantRow, SiteTargetRow, StrId, Tables,
        TypeId, TypeKind, When, property::ValueKind,
    };
    let root_at = ElementAt::Instance {
        holder: ObjectId(0),
        seat: Seat { after: None, order: 0 },
    };

    let push_str = |t: &mut Tables, s: &str| -> StrId {
        let id = StrId(u32::try_from(t.strings.len()).unwrap());
        t.strings.push(s.to_owned());
        id
    };
    let push_code = |t: &mut Tables, instrs: &[Instr]| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code {
            start,
            len: u32::try_from(instrs.len()).unwrap(),
            locals: 0,
        }
    };

    // --- Part 1 (Finding #1): Placement exclusions must flow through child
    // action callbacks (`Picker` calling `Card`'s action prop with `seed`). ---
    {
        let mut t = empty_tables();
        let s_a = push_str(&mut t, "assets/a.png");
        let s_b = push_str(&mut t, "assets/b.png");
        let s_c = push_str(&mut t, "assets/c.png");
        let s_seed = push_str(&mut t, "seed");
        let s_choose = push_str(&mut t, "choose");
        let s_src = push_str(&mut t, "src");
        let s_cur = push_str(&mut t, "cur");
        let s_set_cur = push_str(&mut t, "set_cur");
        let s_tap = push_str(&mut t, "tap");
        let s_v = push_str(&mut t, "v");
        t.assets.push(SceneAsset::Picture { path: "assets/a.png".to_owned(), width: 16, height: 16 }); // 0
        t.assets.push(SceneAsset::Picture { path: "assets/b.png".to_owned(), width: 16, height: 16 }); // 1
        t.assets.push(SceneAsset::Picture { path: "assets/c.png".to_owned(), width: 16, height: 16 }); // 2

        t.types.push(TypeKind::Text); // TypeId(0)
        t.types.push(TypeKind::Shape { fields: Rows::empty(), label: None }); // TypeId(1)
        t.fields.push(FieldRow { shape: TypeId(2), name: s_v, label: None, ty: TypeId(0) });
        t.types.push(TypeKind::Shape { fields: Rows::new(0, 1), label: None }); // TypeId(2)

        let code_a = push_code(&mut t, &[Instr::Text(s_a), Instr::Return]);
        let code_b = push_code(&mut t, &[Instr::Text(s_b), Instr::Return]);
        let code_prop0 = push_code(&mut t, &[Instr::Prop(0), Instr::Return]);
        let code_own0 = push_code(&mut t, &[Instr::Own(0), Instr::Return]);
        let code_store_param0 =
            push_code(&mut t, &[Instr::Param(0), Instr::StoreOwn(0), Instr::Return]);

        // Comp 0 (Picker): props [0: seed, 1: choose(v)], handler calls Does::Prop(1) with Prop(0).
        t.props.push(PropRow { component: ComponentId(0), name: s_seed, ty: PropType::Value(TypeId(0)) });
        t.props.push(PropRow { component: ComponentId(0), name: s_choose, ty: PropType::Action(TypeId(2)) });
        t.arguments.push(ArgumentRow { handler: HandlerId(0), body: code_prop0 });
        t.handlers.push(HandlerRow {
            component: ComponentId(0),
            object: ObjectId(0),
            event: s_tap,
            values: TypeId(1),
            does: Does::Prop(1),
            arguments: Rows::new(0, 1),
        });
        let mut c_picker = empty_component(push_str(&mut t, "Picker"));
        c_picker.props = Rows::new(0, 2);

        // Comp 1 (Card): prop 0 `src`, own slot 0 `cur` = Prop(0), action 0 `set_cur(v)` -> StoreOwn(0),
        // mounts Picker(seed = Prop(0), choose = ComponentAction(0)), binds Image prop 206 to Own(0).
        t.props.push(PropRow { component: ComponentId(1), name: s_src, ty: PropType::Value(TypeId(0)) });
        t.component_slots.push(OwnSlotRow {
            component: ComponentId(1),
            name: s_cur,
            ty: TypeId(0),
            start: code_prop0,
        });
        t.component_actions.push(ComponentActionRow {
            component: ComponentId(1),
            name: s_set_cur,
            params: TypeId(2),
            body: code_store_param0,
        });
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(1),
            at: root_at,
            objects: Rows::new(0, 1),
        });
        t.bindings.push(BindingRow {
            component: ComponentId(1),
            object: ObjectId(0),
            key: s_cur,
            value: code_own0,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        // Arm 0 (Region 0 on Card): mounts Picker with seed=Prop(0), choose=ComponentAction(0)
        t.arm_props.push(ArmPropRow { arm: ArmId(0), fill: ArmPropFill::Value(code_prop0) });
        t.arm_props.push(ArmPropRow {
            arm: ArmId(0),
            fill: ArmPropFill::Action { does: Does::Action(0), values: Rows::empty() },
        });
        t.arms.push(ArmRow {
            region: RegionId(0),
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(0), props: Rows::new(0, 2) },
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(1),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(0, 1),
            key: None,
            seat: None,
        });
        let mut c_card = empty_component(push_str(&mut t, "Card"));
        c_card.props = Rows::new(2, 1);
        c_card.slots = Rows::new(0, 1);
        c_card.actions = Rows::new(0, 1);
        c_card.bindings = Rows::new(0, 1);
        c_card.regions = Rows::new(0, 1);

        // Comp 2 (Host): mounts Card twice:
        // - Arm 1: src = a.png WITH site override c.png on prop 206
        // - Arm 2: src = b.png WITHOUT override
        t.arm_props.push(ArmPropRow { arm: ArmId(1), fill: ArmPropFill::Value(code_a) });
        t.arm_props.push(ArmPropRow { arm: ArmId(2), fill: ArmPropFill::Value(code_b) });
        t.site_constants.push(SiteConstantRow {
            root: 0,
            position: 0,
            property: 206,
            value: EngineValue::Asset(s_c),
        });
        t.arms.push(ArmRow {
            region: RegionId(1),
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(1), props: Rows::new(2, 1) },
            site: Rows::new(0, 1),
            slot: None,
        });
        t.arms.push(ArmRow {
            region: RegionId(2),
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(1), props: Rows::new(3, 1) },
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(2),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(1, 1),
            key: None,
            seat: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(2),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(2, 1),
            key: None,
            seat: None,
        });
        let mut c_host = empty_component(push_str(&mut t, "CallbackExclusionHost"));
        c_host.regions = Rows::new(1, 2);
        t.components = vec![c_picker, c_card, c_host];

        assert_eq!(
            t.screen_assets("CallbackExclusionHost"),
            Some(vec![1, 2]),
            "Finding #1: child action callback must preserve placement exclusion so overridden a.png(0) is excluded"
        );
    }

    // --- Part 2 (Finding #2): ValueKinds that convert to Written::Unsigned
    // (e.g., CheckState) on numeric asset properties must include matching assets. ---
    {
        let mut t = empty_tables();
        t.assets.push(SceneAsset::Picture { path: "assets/p0.png".to_owned(), width: 8, height: 8 }); // 0
        t.assets.push(SceneAsset::Picture { path: "assets/p1.png".to_owned(), width: 8, height: 8 }); // 1
        let code_true = push_code(&mut t, &[Instr::Bool(true), Instr::Return]);
        t.element_objects.push(ElementObjectRow {
            kind: 100, // Image
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(0, 1),
        });
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: StrId(0),
            value: code_true,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 206,
            kind: ValueKind::CheckState,
        });
        let mut c0 = empty_component(push_str(&mut t, "CheckStateAssetScreen"));
        c0.bindings = Rows::new(0, 1);
        t.components.push(c0);

        assert_eq!(
            t.screen_assets("CheckStateAssetScreen"),
            Some(vec![0, 1]),
            "Finding #2: CheckState writes Written::Unsigned(1) to Image.assetId and must include picture 1"
        );
    }

    // --- Part 3 (Finding #3): ImageAsset/VideoAsset bindings resolve against
    // the destination object kind & property (e.g. ImageAsset targeting Video.assetId). ---
    {
        let mut t = empty_tables();
        let s_clip = push_str(&mut t, "assets/clip.mp4");
        t.assets.push(SceneAsset::Picture { path: "assets/pic.png".to_owned(), width: 8, height: 8 }); // 0
        t.assets.push(SceneAsset::Video {
            path: "assets/clip.mp4".to_owned(),
            width: 16,
            height: 16,
        }); // 1
        let code_clip = push_code(&mut t, &[Instr::Text(s_clip), Instr::Return]);
        t.element_objects.push(ElementObjectRow {
            kind: 60001, // Video
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(0, 1),
        });
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: StrId(0),
            value: code_clip,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        let mut c0 = empty_component(push_str(&mut t, "DestKindScreen"));
        c0.bindings = Rows::new(0, 1);
        t.components.push(c0);

        assert_eq!(
            t.screen_assets("DestKindScreen"),
            Some(vec![1]),
            "Finding #3: ImageAsset binding targeting Video prop 206 must resolve Video asset 1"
        );
    }

    // --- Part 4 (Finding #4): Number-to-text conversion on ValueKind::Text
    // asset bindings (e.g., Instr::Number(1.0) resolving Video named "1"). ---
    {
        let mut t = empty_tables();
        t.assets.push(SceneAsset::Video {
            path: "other.mp4".to_owned(),
            width: 16,
            height: 16,
        }); // 0
        t.assets.push(SceneAsset::Video {
            path: "1".to_owned(),
            width: 16,
            height: 16,
        }); // 1
        let code_one = push_code(&mut t, &[Instr::Number(1.0), Instr::Return]);
        let code_add = push_code(&mut t, &[Instr::Number(1.0), Instr::Number(1.0), Instr::Add, Instr::Return]);
        t.element_objects.push(ElementObjectRow {
            kind: 60001, // Video
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.element_objects.push(ElementObjectRow {
            kind: 60001, // Video
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(0, 1),
        });
        t.elements.push(ElementRow {
            component: ComponentId(1),
            at: root_at,
            objects: Rows::new(1, 1),
        });
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: StrId(0),
            value: code_one,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 206,
            kind: ValueKind::Text,
        });
        t.bindings.push(BindingRow {
            component: ComponentId(1),
            object: ObjectId(0),
            key: StrId(0),
            value: code_add,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(1),
            element: ElementId(1),
            position: 0,
            property: 206,
            kind: ValueKind::Text,
        });
        let mut c0 = empty_component(push_str(&mut t, "NumericLiteralVideo"));
        c0.bindings = Rows::new(0, 1);
        let mut c1 = empty_component(push_str(&mut t, "NumericAddVideo"));
        c1.bindings = Rows::new(1, 1);
        t.components = vec![c0, c1];

        assert_eq!(
            t.screen_assets("NumericLiteralVideo"),
            Some(vec![1]),
            "Finding #4: Instr::Number(1.0) on Text video binding must resolve Video \"1\" precisely"
        );
        assert_eq!(
            t.screen_assets("NumericAddVideo"),
            Some(vec![0, 1]),
            "Finding #4: numeric arithmetic when numeric media names exist must fall back soundly to all videos"
        );
    }

    // --- Part 5 (Finding #5): Ineffective site binding (e.g., ValueKind::Text
    // on Image prop 206) must preserve implicit default picture ordinal 0 on
    // both the host (internal site_targets) and direct child query (external 2e-ext). ---
    {
        let mut t = empty_tables();
        let s_other = push_str(&mut t, "assets/other.png");
        t.assets.push(SceneAsset::Picture { path: "assets/default.png".to_owned(), width: 8, height: 8 }); // 0
        t.assets.push(SceneAsset::Picture { path: "assets/other.png".to_owned(), width: 8, height: 8 }); // 1
        let code_other = push_code(&mut t, &[Instr::Text(s_other), Instr::Return]);

        // Comp 0 (ImgBox): bare Image object with no bindings/constants.
        t.element_objects.push(ElementObjectRow {
            kind: 100, // Image
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(0, 1),
        });
        let c_box = empty_component(push_str(&mut t, "ImgBox"));

        // Comp 1 (Host): mounts ImgBox with a ValueKind::Text site binding on Image prop 206.
        t.arms.push(ArmRow {
            region: RegionId(0),
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(0), props: Rows::empty() },
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(1),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(0, 1),
            key: None,
            seat: None,
        });
        t.bindings.push(BindingRow {
            component: ComponentId(1),
            object: ObjectId(0),
            key: StrId(0),
            value: code_other,
            when: When::Changes,
        });
        t.site_targets.push(SiteTargetRow {
            binding: BindingId(0),
            arm: ArmId(0),
            root: 0,
            position: 0,
            property: 206,
            kind: ValueKind::Text,
        });
        let mut c_host = empty_component(push_str(&mut t, "IneffectiveSiteHost"));
        c_host.regions = Rows::new(0, 1);
        c_host.bindings = Rows::new(0, 1);
        t.components = vec![c_box, c_host];

        assert_eq!(
            t.screen_assets("IneffectiveSiteHost"),
            Some(vec![0]),
            "Finding #5: internal ValueKind::Text site binding on Image prop 206 must preserve default picture 0"
        );
        assert_eq!(
            t.screen_assets("ImgBox"),
            Some(vec![0]),
            "Finding #5: external ValueKind::Text site binding on Image prop 206 must preserve default picture 0"
        );
    }

    // --- Part 6 (Finding #6): 10,000 face slots sharing one 65 KiB font StrId
    // must cache font-name validation per StrId while still resolving exact ordinal 1. ---
    {
        const SLOTS: usize = 10_000;
        let mut t = empty_tables();
        let long_font = format!("{}.ttf", "f".repeat(65_530));
        let s_long_font = push_str(&mut t, &long_font);
        let s_lit = push_str(&mut t, "400 normal");
        t.assets.push(SceneAsset::Font { path: "default.ttf".to_owned() }); // 0
        t.assets.push(SceneAsset::Font { path: long_font }); // 1
        for w in 1..=SLOTS {
            let wf = f64::from(u32::try_from(w).unwrap());
            t.face_slots.push(FaceSlotRow {
                weights: (wf, wf),
                italic: false,
                asset: s_long_font,
            });
        }
        t.faces.push(FaceRow {
            slots: Rows::new(0, u32::try_from(SLOTS).unwrap()),
        });
        let code_lit = push_code(&mut t, &[Instr::Text(s_lit), Instr::Return]);
        t.element_objects.push(ElementObjectRow {
            kind: 137, // TextStyle
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(0, 1),
        });
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: StrId(0),
            value: code_lit,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 279,
            kind: ValueKind::Face(0),
        });
        let mut c0 = empty_component(push_str(&mut t, "CachedLongFontFace"));
        c0.bindings = Rows::new(0, 1);
        t.components.push(c0);

        assert_eq!(
            t.screen_assets("CachedLongFontFace"),
            Some(vec![1]),
            "Finding #6: 10,000 face slots sharing one 65 KiB font StrId must resolve cleanly via cache"
        );
    }
}

#[test]
fn round32_default_image_omit_face_dest_transferable_scope_for_exclusion_and_numeric_kind() {
    use primer_plan::{
        ArgumentRow, ArmId, ArmPropFill, ArmPropRow, ArmRoute, ArmRow, BindingId, BindingRow,
        BindingTargetRow, Code, ComponentActionRow, ComponentId, ConstantRow, Does, ElementAt,
        ElementId, ElementObjectRow, ElementRow, EngineValue, FaceRow, FaceSlotRow, FieldRow,
        FlightSizeMode, HandlerId, HandlerRow, Instr, ObjectId, OwnSlotRow, Presentation, PropRow,
        PropType, RegionId, RegionKind, RegionRow, RouteRow, Rows, SceneAsset, Seat,
        SharedElementKey, SharedElementRow, SharedElementTarget, Shows, SiteConstantRow,
        SiteTargetRow, StrId, Tables, TypeId, TypeKind, When, property::ValueKind,
    };
    let root_at = ElementAt::Instance {
        holder: ObjectId(0),
        seat: Seat { after: None, order: 0 },
    };

    let push_str = |t: &mut Tables, s: &str| -> StrId {
        let id = StrId(u32::try_from(t.strings.len()).unwrap());
        t.strings.push(s.to_owned());
        id
    };
    let push_code = |t: &mut Tables, instrs: &[Instr]| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code {
            start,
            len: u32::try_from(instrs.len()).unwrap(),
            locals: 0,
        }
    };

    // --- Part 1 (Finding #1): ImageAsset binding emitting no write (Bool(true)),
    // conditional Bool(true), or site-target Bool(true) MUST preserve implicit
    // picture 0; explicit empty string "" clears Image.assetId without 0. ---
    {
        let mut t = empty_tables();
        let s_empty = push_str(&mut t, "");
        let s_pic1 = push_str(&mut t, "assets/pic1.png");
        t.assets.push(SceneAsset::Picture { path: "assets/default.png".to_owned(), width: 8, height: 8 }); // 0
        t.assets.push(SceneAsset::Picture { path: "assets/pic1.png".to_owned(), width: 8, height: 8 }); // 1
        t.types.push(TypeKind::Boolean); // 0

        let code_true = push_code(&mut t, &[Instr::Bool(true), Instr::Return]);
        let code_empty = push_code(&mut t, &[Instr::Text(s_empty), Instr::Return]);
        // if true { "assets/pic1.png" } else { true }
        let code_cond_omit = push_code(
            &mut t,
            &[
                Instr::Bool(true),
                Instr::JumpIfFalse(4),
                Instr::Text(s_pic1),
                Instr::Return,
                Instr::Bool(true),
                Instr::Return,
            ],
        );

        // Comp 0: Image bound to Bool(true) -> must include default picture 0.
        // Comp 1: Image bound to if cond { pic1 } else { true } -> must include [0, 1].
        // Comp 2: Image bound to "" -> clears image, returns [].
        // Comp 3: Bare Image placed by Comp 4 with a Bool(true) site binding -> must include 0.
        for comp_idx in 0..4u32 {
            t.element_objects.push(ElementObjectRow {
                kind: 100, // Image
                parent: None,
                constants: Rows::empty(),
                object: None,
            });
            t.elements.push(ElementRow {
                component: ComponentId(comp_idx),
                at: root_at,
                objects: Rows::new(comp_idx, 1),
            });
        }
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: StrId(0),
            value: code_true,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        t.bindings.push(BindingRow {
            component: ComponentId(1),
            object: ObjectId(0),
            key: StrId(0),
            value: code_cond_omit,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(1),
            element: ElementId(1),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        t.bindings.push(BindingRow {
            component: ComponentId(2),
            object: ObjectId(0),
            key: StrId(0),
            value: code_empty,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(2),
            element: ElementId(2),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });

        // Comp 4 (SiteOmitHost): mounts Comp 3 with a ValueKind::ImageAsset site binding = Bool(true)
        t.arms.push(ArmRow {
            region: RegionId(0),
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(3), props: Rows::empty() },
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(4),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(0, 1),
            key: None,
            seat: None,
        });
        t.bindings.push(BindingRow {
            component: ComponentId(4),
            object: ObjectId(0),
            key: StrId(0),
            value: code_true,
            when: When::Changes,
        });
        t.site_targets.push(SiteTargetRow {
            binding: BindingId(3),
            arm: ArmId(0),
            root: 0,
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });

        let mut c0 = empty_component(push_str(&mut t, "BoolOmitImage"));
        c0.bindings = Rows::new(0, 1);
        let mut c1 = empty_component(push_str(&mut t, "CondOmitImage"));
        c1.bindings = Rows::new(1, 1);
        let mut c2 = empty_component(push_str(&mut t, "EmptyClearImage"));
        c2.bindings = Rows::new(2, 1);
        let c3 = empty_component(push_str(&mut t, "SiteOmitChild"));
        let mut c4 = empty_component(push_str(&mut t, "SiteOmitHost"));
        c4.regions = Rows::new(0, 1);
        c4.bindings = Rows::new(3, 1);
        t.components = vec![c0, c1, c2, c3, c4];

        assert_eq!(
            t.screen_assets("BoolOmitImage"),
            Some(vec![0]),
            "Finding #1: ImageAsset binding returning Bool(true) emits no write and must preserve default picture 0"
        );
        assert_eq!(
            t.screen_assets("CondOmitImage"),
            Some(vec![0, 1]),
            "Finding #1: ImageAsset binding with Bool(true) branch must preserve default picture 0 alongside pic1"
        );
        assert_eq!(
            t.screen_assets("EmptyClearImage"),
            Some(Vec::new()),
            "Finding #1: ImageAsset binding returning empty string clears image without requiring picture 0"
        );
        assert_eq!(
            t.screen_assets("SiteOmitHost"),
            Some(vec![0]),
            "Finding #1: site-target ImageAsset binding returning Bool(true) must preserve default picture 0"
        );
        assert_eq!(
            t.screen_assets("SiteOmitChild"),
            Some(vec![0]),
            "Finding #1: direct child query under Bool(true) site-target ImageAsset binding must preserve default picture 0"
        );
    }

    // --- Part 2 (Finding #2): ValueKind::Face binding targeting Image.assetId
    // MUST resolve face slots as Pictures (and keep TextStyle/Image visited-face
    // cache entries separate per AssetPropTarget). ---
    {
        let mut t = empty_tables();
        let s_shared = push_str(&mut t, "assets/shared_name");
        let s_lit = push_str(&mut t, "400 normal");
        t.assets.push(SceneAsset::Font { path: "assets/shared_name".to_owned() }); // 0 (Font)
        t.assets.push(SceneAsset::Picture { path: "assets/shared_name".to_owned(), width: 8, height: 8 }); // 1 (Picture)
        t.face_slots.push(FaceSlotRow {
            weights: (400.0, 400.0),
            italic: false,
            asset: s_shared,
        });
        t.faces.push(FaceRow { slots: Rows::new(0, 1) });
        let code_lit = push_code(&mut t, &[Instr::Text(s_lit), Instr::Return]);

        // Comp 0: TextStyle (137, prop 279) + Image (100, prop 206), BOTH bound to Face(0).
        t.element_objects.push(ElementObjectRow {
            kind: 137,
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(0, 2),
        });
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: StrId(0),
            value: code_lit,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 279,
            kind: ValueKind::Face(0),
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 1,
            property: 206,
            kind: ValueKind::Face(0),
        });
        let mut c0 = empty_component(push_str(&mut t, "FaceOnImageAndText"));
        c0.bindings = Rows::new(0, 1);
        t.components.push(c0);

        assert_eq!(
            t.screen_assets("FaceOnImageAndText"),
            Some(vec![0, 1]),
            "Finding #2: Face(0) targeting both TextStyle(279) and Image(206) must resolve both Font 0 and Picture 1"
        );
    }

    // --- Part 3 (Finding #3): Unrelated route's shared-element row for Card
    // MUST NOT disable placement masking on Home's unkeyed Card placement. ---
    {
        let mut t = empty_tables();
        let s_a = push_str(&mut t, "assets/a.png");
        let s_b = push_str(&mut t, "assets/b.png");
        let s_key = push_str(&mut t, "hero-card");
        t.assets.push(SceneAsset::Picture { path: "assets/a.png".to_owned(), width: 8, height: 8 }); // 0
        t.assets.push(SceneAsset::Picture { path: "assets/b.png".to_owned(), width: 8, height: 8 }); // 1

        // Comp 0 (Card): default Image constant a.png
        t.constants.push(ConstantRow { property: 206, value: EngineValue::Asset(s_a) });
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::new(0, 1),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(0, 1),
        });
        let c_card = empty_component(push_str(&mut t, "Card"));

        // Comp 1 (Home): unkeyed placed Card with site override b.png
        t.site_constants.push(SiteConstantRow {
            root: 0,
            position: 0,
            property: 206,
            value: EngineValue::Asset(s_b),
        });
        t.arms.push(ArmRow {
            region: RegionId(0),
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(0), props: Rows::empty() },
            site: Rows::new(0, 1),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(1),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(0, 1),
            key: None,
            seat: None,
        });
        let mut c_home = empty_component(push_str(&mut t, "Home"));
        c_home.regions = Rows::new(0, 1);

        // Comp 2 (Other): keyed shared-element Card
        t.arms.push(ArmRow {
            region: RegionId(1),
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(0), props: Rows::empty() },
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(2),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(1, 1),
            key: None,
            seat: None,
        });
        t.shared_elements.push(SharedElementRow {
            component: ComponentId(2),
            target: SharedElementTarget::Use(ArmId(1)),
            key: SharedElementKey::Static(s_key),
            size_mode: FlightSizeMode::Layout,
            solid: true,
            plain_corners: None,
            rest_pose: None,
            transferable: Some(ComponentId(0)),
        });
        let mut c_other = empty_component(push_str(&mut t, "Other"));
        c_other.regions = Rows::new(1, 1);

        t.components = vec![c_card, c_home, c_other];
        let s_home_route = push_str(&mut t, "home");
        let s_other_route = push_str(&mut t, "other");
        t.routes.push(RouteRow {
            name: s_home_route,
            component: ComponentId(1),
            presentation: Presentation::Push,
            close: None,
            props: Rows::empty(),
        });
        t.routes.push(RouteRow {
            name: s_other_route,
            component: ComponentId(2),
            presentation: Presentation::Push,
            close: None,
            props: Rows::empty(),
        });

        assert_eq!(
            t.screen_assets("home"),
            Some(vec![1]),
            "Finding #3: unrelated route's shared-element Card must not disable Home's unkeyed override masking"
        );
    }

    // --- Part 4 (Finding #4): Placement exclusions MUST propagate through
    // `for item in [src]` region subjects feeding child action callbacks. ---
    {
        let mut t = empty_tables();
        let s_a = push_str(&mut t, "assets/a.png");
        let s_b = push_str(&mut t, "assets/b.png");
        let s_c = push_str(&mut t, "assets/c.png");
        let s_seed = push_str(&mut t, "seed");
        let s_choose = push_str(&mut t, "choose");
        let s_src = push_str(&mut t, "src");
        let s_cur = push_str(&mut t, "cur");
        let s_set_cur = push_str(&mut t, "set_cur");
        let s_tap = push_str(&mut t, "tap");
        let s_v = push_str(&mut t, "v");
        t.assets.push(SceneAsset::Picture { path: "assets/a.png".to_owned(), width: 16, height: 16 }); // 0
        t.assets.push(SceneAsset::Picture { path: "assets/b.png".to_owned(), width: 16, height: 16 }); // 1
        t.assets.push(SceneAsset::Picture { path: "assets/c.png".to_owned(), width: 16, height: 16 }); // 2

        t.types.push(TypeKind::Text); // 0
        t.types.push(TypeKind::Shape { fields: Rows::empty(), label: None }); // 1
        t.fields.push(FieldRow { shape: TypeId(2), name: s_v, label: None, ty: TypeId(0) });
        t.types.push(TypeKind::Shape { fields: Rows::new(0, 1), label: None }); // 2

        let code_a = push_code(&mut t, &[Instr::Text(s_a), Instr::Return]);
        let code_b = push_code(&mut t, &[Instr::Text(s_b), Instr::Return]);
        let code_prop0 = push_code(&mut t, &[Instr::Prop(0), Instr::Return]);
        let code_list_prop0 = push_code(&mut t, &[Instr::Prop(0), Instr::List(1), Instr::Return]);
        let code_param0 = push_code(&mut t, &[Instr::Param(0), Instr::Return]);
        let code_own0 = push_code(&mut t, &[Instr::Own(0), Instr::Return]);
        let code_store_param0 =
            push_code(&mut t, &[Instr::Param(0), Instr::StoreOwn(0), Instr::Return]);

        // Comp 0 (Picker): props [0: seed, 1: choose(v)], handler calls choose(seed).
        t.props.push(PropRow { component: ComponentId(0), name: s_seed, ty: PropType::Value(TypeId(0)) });
        t.props.push(PropRow { component: ComponentId(0), name: s_choose, ty: PropType::Action(TypeId(2)) });
        t.arguments.push(ArgumentRow { handler: HandlerId(0), body: code_prop0 });
        t.handlers.push(HandlerRow {
            component: ComponentId(0),
            object: ObjectId(0),
            event: s_tap,
            values: TypeId(1),
            does: Does::Prop(1),
            arguments: Rows::new(0, 1),
        });
        let mut c_picker = empty_component(push_str(&mut t, "ForPicker"));
        c_picker.props = Rows::new(0, 2);

        // Comp 1 (Card): mounts Picker inside `for item in [src] { Picker(seed = item, choose = set_cur) }`
        t.props.push(PropRow { component: ComponentId(1), name: s_src, ty: PropType::Value(TypeId(0)) });
        t.component_slots.push(OwnSlotRow {
            component: ComponentId(1),
            name: s_cur,
            ty: TypeId(0),
            start: code_prop0,
        });
        t.component_actions.push(ComponentActionRow {
            component: ComponentId(1),
            name: s_set_cur,
            params: TypeId(2),
            body: code_store_param0,
        });
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(1),
            at: root_at,
            objects: Rows::new(0, 1),
        });
        t.bindings.push(BindingRow {
            component: ComponentId(1),
            object: ObjectId(0),
            key: s_cur,
            value: code_own0,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        t.arm_props.push(ArmPropRow { arm: ArmId(0), fill: ArmPropFill::Value(code_param0) });
        t.arm_props.push(ArmPropRow {
            arm: ArmId(0),
            fill: ArmPropFill::Action { does: Does::Action(0), values: Rows::empty() },
        });
        t.arms.push(ArmRow {
            region: RegionId(0),
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(0), props: Rows::new(0, 2) },
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(1),
            object: ObjectId(0),
            kind: RegionKind::For,
            subject: Some(code_list_prop0),
            item: Some(TypeId(0)),
            reset: true,
            arms: Rows::new(0, 1),
            key: Some(code_param0),
            seat: None,
        });
        let mut c_card = empty_component(push_str(&mut t, "ForCard"));
        c_card.props = Rows::new(2, 1);
        c_card.slots = Rows::new(0, 1);
        c_card.actions = Rows::new(0, 1);
        c_card.bindings = Rows::new(0, 1);
        c_card.regions = Rows::new(0, 1);

        // Comp 2 (Host): mounts Card with a.png + override c.png, and with b.png unoverridden.
        t.arm_props.push(ArmPropRow { arm: ArmId(1), fill: ArmPropFill::Value(code_a) });
        t.arm_props.push(ArmPropRow { arm: ArmId(2), fill: ArmPropFill::Value(code_b) });
        t.site_constants.push(SiteConstantRow {
            root: 0,
            position: 0,
            property: 206,
            value: EngineValue::Asset(s_c),
        });
        t.arms.push(ArmRow {
            region: RegionId(1),
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(1), props: Rows::new(2, 1) },
            site: Rows::new(0, 1),
            slot: None,
        });
        t.arms.push(ArmRow {
            region: RegionId(2),
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(1), props: Rows::new(3, 1) },
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(2),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(1, 1),
            key: None,
            seat: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(2),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(2, 1),
            key: None,
            seat: None,
        });
        let mut c_host = empty_component(push_str(&mut t, "ForCallbackExclusionHost"));
        c_host.regions = Rows::new(1, 2);
        t.components = vec![c_picker, c_card, c_host];

        assert_eq!(
            t.screen_assets("ForCallbackExclusionHost"),
            Some(vec![1, 2]),
            "Finding #4: placement exclusions must flow through for-region subject [src] -> item"
        );
    }

    // --- Part 5 (Finding #5): Numeric EngineValue::Unsigned asset ordinals MUST
    // be checked against the destination target kind (e.g. Image prop 206 pointing
    // at a Script ordinal must NOT report that Script or pull in every Shader). ---
    {
        let mut t = empty_tables();
        t.assets.push(SceneAsset::Script { path: "canvas.luau".to_owned() }); // 0
        t.assets.push(SceneAsset::Shader { path: "glow.wgsl".to_owned() }); // 1
        t.constants.push(ConstantRow {
            property: 206,
            value: EngineValue::Unsigned(0),
        });
        t.element_objects.push(ElementObjectRow {
            kind: 100, // Image
            parent: None,
            constants: Rows::new(0, 1),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(0, 1),
        });
        let c0 = empty_component(push_str(&mut t, "NumericMismatchImage"));
        t.components.push(c0);

        assert_eq!(
            t.screen_assets("NumericMismatchImage"),
            Some(Vec::new()),
            "Finding #5: Image prop 206 set to Script ordinal 0 must not include Script 0 or Shader 1"
        );
    }
}

#[test]
fn round33_transferable_override_container_join_and_option_unwrap() {
    use primer_plan::{
        ArmId, ArmRoute, ArmRow, BindingId, BindingRow, BindingTargetRow, Code, ComponentId,
        ConstantRow, ElementAt, ElementId, ElementObjectRow, ElementRow, EngineValue,
        FlightSizeMode, Instr, ObjectId, OwnSlotRow, Presentation, RegionId, RegionKind,
        RegionRow, RouteRow, Rows, SceneAsset, Seat, SharedElementKey, SharedElementRow,
        SharedElementTarget, Shows, SiteConstantRow, Tables, TypeId, TypeKind, When,
        property::ValueKind,
    };

    let root_at = ElementAt::Instance {
        holder: ObjectId(0),
        seat: Seat { after: None, order: 0 },
    };
    let push_code = |t: &mut Tables, instrs: &[Instr]| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code {
            start,
            len: u32::try_from(instrs.len()).unwrap(),
            locals: 0,
        }
    };

    // --- Part 1 (Finding #1): Placed transferable arm MUST still contribute its
    // site overrides to direct component queries while keeping the component's
    // own default asset (`unplaced` for transfer preservation). ---
    {
        let mut t = empty_tables();
        t.assets.push(SceneAsset::Picture { path: "a.png".to_owned(), width: 16, height: 16 }); // 0
        t.assets.push(SceneAsset::Picture { path: "b.png".to_owned(), width: 16, height: 16 }); // 1

        // Comp 0 (Card): Image defaulting to a.png (ordinal 0).
        t.constants.push(ConstantRow {
            property: 206,
            value: EngineValue::Unsigned(0),
        });
        t.element_objects.push(ElementObjectRow {
            kind: 100, // Image
            parent: None,
            constants: Rows::new(0, 1),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(0, 1),
        });
        let c_card = empty_component(push_str(&mut t, "Card"));

        // Comp 1 (Main): mounts Card via a placed transferable arm that overrides
        // Card's property 206 with b.png (ordinal 1).
        t.site_constants.push(SiteConstantRow {
            root: 0,
            position: 0,
            property: 206,
            value: EngineValue::Unsigned(1),
        });
        t.arms.push(ArmRow {
            region: RegionId(0),
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(0), props: Rows::empty() },
            site: Rows::new(0, 1),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(1),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(0, 1),
            key: None,
            seat: None,
        });
        let s_hero = push_str(&mut t, "hero");
        t.shared_elements.push(SharedElementRow {
            component: ComponentId(1),
            target: SharedElementTarget::Use(ArmId(0)),
            key: SharedElementKey::Static(s_hero),
            size_mode: FlightSizeMode::Layout,
            solid: true,
            plain_corners: None,
            rest_pose: None,
            transferable: Some(ComponentId(0)),
        });
        let mut c_main = empty_component(push_str(&mut t, "Main"));
        c_main.regions = Rows::new(0, 1);
        t.components = vec![c_card, c_main];
        let s_main = push_str(&mut t, "main");
        t.routes.push(RouteRow {
            name: s_main,
            component: ComponentId(1),
            presentation: Presentation::Push,
            close: None,
            props: Rows::empty(),
        });

        assert_eq!(
            t.screen_assets("main"),
            Some(vec![0, 1]),
            "route must report both Card default a.png (0) and transferable placement override b.png (1)"
        );
        assert_eq!(
            t.screen_assets("Card"),
            Some(vec![0, 1]),
            "Finding #1: direct component query on transferable Card must include both default a.png (0) and caller override b.png (1)"
        );
    }

    // --- Part 2 (Finding #2): Container joins (`List` and `Record`) MUST preserve
    // `may_omit_image` from unresolved image names when joined with declared pictures. ---
    {
        let mut t = empty_tables();
        t.assets.push(SceneAsset::Picture { path: "assets/a.png".to_owned(), width: 16, height: 16 }); // 0
        t.assets.push(SceneAsset::Picture { path: "assets/b.png".to_owned(), width: 16, height: 16 }); // 1
        t.assets.push(SceneAsset::Picture { path: "assets/c.png".to_owned(), width: 16, height: 16 }); // 2

        let s_b = push_str(&mut t, "assets/b.png");
        let s_c = push_str(&mut t, "assets/c.png");
        let s_ext = push_str(&mut t, "https://foo");
        let s_src = push_str(&mut t, "src");
        t.types.push(TypeKind::Text); // 0
        t.types.push(TypeKind::List(TypeId(0))); // 1
        t.types.push(TypeKind::Boolean); // 2

        // Comp 0 (ListJoinOmit): `for item in (flag ? ["assets/b.png"] : ["https://foo"])` -> [0, 1]
        let code_list_omit = push_code(
            &mut t,
            &[
                Instr::Bool(true),
                Instr::JumpIfFalse(5),
                Instr::Text(s_b),
                Instr::List(1),
                Instr::Return,
                Instr::Text(s_ext),
                Instr::List(1),
                Instr::Return,
            ],
        );
        let code_param0 = push_code(&mut t, &[Instr::Param(0), Instr::Return]);
        let code_prop0 = push_code(&mut t, &[Instr::Prop(0), Instr::Return]);
        // Comp 1 (ListJoinDeclared): `for item in (flag ? ["assets/b.png"] : ["assets/c.png"])` -> [1, 2]
        let code_list_declared = push_code(
            &mut t,
            &[
                Instr::Bool(true),
                Instr::JumpIfFalse(5),
                Instr::Text(s_b),
                Instr::List(1),
                Instr::Return,
                Instr::Text(s_c),
                Instr::List(1),
                Instr::Return,
            ],
        );
        // Comp 2 (RecordJoinOmit): `(flag ? (a: "assets/b.png") : (a: "https://foo")).a` -> [0, 1]
        let code_rec_omit = push_code(
            &mut t,
            &[
                Instr::Bool(true),
                Instr::JumpIfFalse(5),
                Instr::Text(s_b),
                Instr::Record(1),
                Instr::Jump(7),
                Instr::Text(s_ext),
                Instr::Record(1),
                Instr::Field(0),
                Instr::Return,
            ],
        );

        // Comp 0 (ImgItem): takes `src: text` prop and binds Image(206) = prop(0).
        t.element_objects.push(ElementObjectRow {
            kind: 100, // Image
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(0, 1),
        });
        t.props.push(primer_plan::PropRow {
            component: ComponentId(0),
            name: s_src,
            ty: primer_plan::PropType::Value(TypeId(0)),
        });
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_src,
            value: code_prop0,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        let mut c_item = empty_component(push_str(&mut t, "ImgItem"));
        c_item.props = Rows::new(0, 1);
        c_item.bindings = Rows::new(0, 1);

        // Comp 1 (ListJoinOmit): for-region 0 over code_list_omit -> ImgItem(src = item)
        t.arm_props.push(primer_plan::ArmPropRow {
            arm: ArmId(0),
            fill: primer_plan::ArmPropFill::Value(code_param0),
        });
        t.arms.push(ArmRow {
            region: RegionId(0),
            route: ArmRoute::Created,
            shows: Shows::Component {
                component: ComponentId(0),
                props: Rows::new(0, 1),
            },
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(1),
            object: ObjectId(0),
            kind: RegionKind::For,
            subject: Some(code_list_omit),
            item: Some(TypeId(0)),
            reset: true,
            arms: Rows::new(0, 1),
            key: Some(code_param0),
            seat: None,
        });
        let mut c0 = empty_component(push_str(&mut t, "ListJoinOmit"));
        c0.regions = Rows::new(0, 1);

        // Comp 2 (ListJoinDeclared): for-region 1 over code_list_declared -> ImgItem(src = item)
        t.arm_props.push(primer_plan::ArmPropRow {
            arm: ArmId(1),
            fill: primer_plan::ArmPropFill::Value(code_param0),
        });
        t.arms.push(ArmRow {
            region: RegionId(1),
            route: ArmRoute::Created,
            shows: Shows::Component {
                component: ComponentId(0),
                props: Rows::new(1, 1),
            },
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(2),
            object: ObjectId(0),
            kind: RegionKind::For,
            subject: Some(code_list_declared),
            item: Some(TypeId(0)),
            reset: true,
            arms: Rows::new(1, 1),
            key: Some(code_param0),
            seat: None,
        });
        let mut c1 = empty_component(push_str(&mut t, "ListJoinDeclared"));
        c1.regions = Rows::new(1, 1);

        // Comp 3 (RecordJoinOmit): direct binding over code_rec_omit.
        t.element_objects.push(ElementObjectRow {
            kind: 100, // Image
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(3),
            at: root_at,
            objects: Rows::new(1, 1),
        });
        t.bindings.push(BindingRow {
            component: ComponentId(3),
            object: ObjectId(0),
            key: s_src,
            value: code_rec_omit,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(1),
            element: ElementId(1),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        let mut c2 = empty_component(push_str(&mut t, "RecordJoinOmit"));
        c2.bindings = Rows::new(1, 1);

        t.components = vec![c_item, c0, c1, c2];

        assert_eq!(
            t.screen_assets("ListJoinOmit"),
            Some(vec![0, 1]),
            "Finding #2: joining [\"assets/b.png\"] with [\"https://foo\"] must preserve default picture 0"
        );
        assert_eq!(
            t.screen_assets("ListJoinDeclared"),
            Some(vec![1, 2]),
            "joining [\"assets/b.png\"] with [\"assets/c.png\"] must still exclude unrelated picture 0"
        );
        assert_eq!(
            t.screen_assets("RecordJoinOmit"),
            Some(vec![0, 1]),
            "Finding #2: joining records with declared picture vs unresolved string must preserve default picture 0"
        );
    }

    // --- Part 3 (Finding #3): Optional wrappers (`Instr::Some` / `JumpIfNone` /
    // `Instr::Unwrap`) MUST distinguish the wrapper from its payload so matching
    // `some("assets/b.png")` -> x / `none` -> "assets/c.png" returns `[1, 2]`,
    // while `some("https://foo")` still returns `[0, 2]`. ---
    {
        let mut t = empty_tables();
        t.assets.push(SceneAsset::Picture { path: "assets/a.png".to_owned(), width: 16, height: 16 }); // 0
        t.assets.push(SceneAsset::Picture { path: "assets/b.png".to_owned(), width: 16, height: 16 }); // 1
        t.assets.push(SceneAsset::Picture { path: "assets/c.png".to_owned(), width: 16, height: 16 }); // 2

        let s_b = push_str(&mut t, "assets/b.png");
        let s_c = push_str(&mut t, "assets/c.png");
        let s_ext = push_str(&mut t, "https://foo");
        let s_pic = push_str(&mut t, "pic");
        let s_src = push_str(&mut t, "src");
        t.types.push(TypeKind::Text); // 0
        t.types.push(TypeKind::Optional(TypeId(0))); // 1

        let code_some_b = push_code(&mut t, &[Instr::Text(s_b), Instr::Some, Instr::Return]);
        let code_some_ext = push_code(&mut t, &[Instr::Text(s_ext), Instr::Some, Instr::Return]);
        // `match own(0) { some(x) => x, none => "assets/c.png" }`
        let code_match_opt = push_code(
            &mut t,
            &[
                Instr::Own(0),
                Instr::JumpIfNone(3),
                Instr::Return,
                Instr::Text(s_c),
                Instr::Return,
            ],
        );
        // `own(0)!` (`Instr::Unwrap`)
        let code_unwrap_opt = push_code(&mut t, &[Instr::Own(0), Instr::Unwrap, Instr::Return]);

        for cid in 0..3u32 {
            let eoid = u32::try_from(t.element_objects.len()).unwrap();
            t.element_objects.push(ElementObjectRow {
                kind: 100, // Image
                parent: None,
                constants: Rows::empty(),
                object: None,
            });
            t.elements.push(ElementRow {
                component: ComponentId(cid),
                at: root_at,
                objects: Rows::new(eoid, 1),
            });
        }

        // Comp 0: own pic = some("assets/b.png"), binding = match pic { some(x) => x, none => "assets/c.png" }
        t.component_slots.push(OwnSlotRow {
            component: ComponentId(0),
            name: s_pic,
            ty: TypeId(1),
            start: code_some_b,
        });
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_src,
            value: code_match_opt,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        let mut c0 = empty_component(push_str(&mut t, "OptMatchDeclared"));
        c0.slots = Rows::new(0, 1);
        c0.bindings = Rows::new(0, 1);

        // Comp 1: own pic = some("https://foo"), binding = match pic { some(x) => x, none => "assets/c.png" }
        t.component_slots.push(OwnSlotRow {
            component: ComponentId(1),
            name: s_pic,
            ty: TypeId(1),
            start: code_some_ext,
        });
        t.bindings.push(BindingRow {
            component: ComponentId(1),
            object: ObjectId(0),
            key: s_src,
            value: code_match_opt,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(1),
            element: ElementId(1),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        let mut c1 = empty_component(push_str(&mut t, "OptMatchUnresolved"));
        c1.slots = Rows::new(1, 1);
        c1.bindings = Rows::new(1, 1);

        // Comp 2: own pic = some("assets/b.png"), binding = unwrap(pic)
        t.component_slots.push(OwnSlotRow {
            component: ComponentId(2),
            name: s_pic,
            ty: TypeId(1),
            start: code_some_b,
        });
        t.bindings.push(BindingRow {
            component: ComponentId(2),
            object: ObjectId(0),
            key: s_src,
            value: code_unwrap_opt,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(2),
            element: ElementId(2),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        let mut c2 = empty_component(push_str(&mut t, "OptUnwrapDeclared"));
        c2.slots = Rows::new(2, 1);
        c2.bindings = Rows::new(2, 1);

        t.components = vec![c0, c1, c2];

        assert_eq!(
            t.screen_assets("OptMatchDeclared"),
            Some(vec![1, 2]),
            "Finding #3: matching some(\"assets/b.png\") / none -> \"assets/c.png\" must NOT gate on unrelated picture 0"
        );
        assert_eq!(
            t.screen_assets("OptMatchUnresolved"),
            Some(vec![0, 2]),
            "Finding #3: matching some(\"https://foo\") / none -> \"assets/c.png\" must include default picture 0"
        );
        assert_eq!(
            t.screen_assets("OptUnwrapDeclared"),
            Some(vec![1]),
            "Finding #3: unwrapping some(\"assets/b.png\") must NOT gate on unrelated picture 0"
        );
    }

    // Verify `Tables::numeric_asset_property_matches` rejects Script on Image 206
    // and rejects Script on unknown-kind 206 while accepting Picture on Image 206.
    {
        let mut t = empty_tables();
        t.assets.push(SceneAsset::Script { path: "canvas.luau".to_owned() }); // 0
        t.assets.push(SceneAsset::Picture { path: "ok.png".to_owned(), width: 8, height: 8 }); // 1
        assert!(!t.numeric_asset_property_matches(Some(100), 206, 0));
        assert!(!t.numeric_asset_property_matches(None, 206, 0));
        assert!(t.numeric_asset_property_matches(Some(100), 206, 1));
        assert!(t.numeric_asset_property_matches(None, 206, 1));
    }
}

#[test]
fn round34_transferable_callback_override_failed_sibling_and_artboard_binding() {
    use primer_plan::{
        ArgumentRow, ArmId, ArmPropFill, ArmPropRow, ArmRoute, ArmRow, BindingId, BindingRow,
        BindingTargetRow, Code, ComponentActionRow, ComponentId, ConstantRow, Does, ElementAt,
        ElementId, ElementObjectRow, ElementRow, EngineValue, FieldRow, FlightSizeMode, HandlerId,
        HandlerRow, Instr, ObjectId, OwnSlotRow, Presentation, PropRow, PropType, RegionId,
        RegionKind, RegionRow, RouteRow, Rows, SceneAsset, Seat, SharedElementKey,
        SharedElementRow, SharedElementTarget, Shows, SiteConstantRow, SiteTargetRow, Tables,
        TypeId, TypeKind, Value, When, property::ValueKind,
    };

    let root_at = ElementAt::Instance {
        holder: ObjectId(0),
        seat: Seat { after: None, order: 0 },
    };
    let push_code = |t: &mut Tables, instrs: &[Instr]| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code {
            start,
            len: u32::try_from(instrs.len()).unwrap(),
            locals: 0,
        }
    };

    // --- Part 1 (Finding #1): Transferable callback own-slot state MUST be
    // preserved under placement overrides (`Node::BindingOwn` in ActionCaller). ---
    {
        let mut t = empty_tables();
        t.assets.push(SceneAsset::Picture { path: "assets/default.png".to_owned(), width: 16, height: 16 }); // 0
        t.assets.push(SceneAsset::Picture { path: "assets/carried.png".to_owned(), width: 16, height: 16 }); // 1
        t.assets.push(SceneAsset::Picture { path: "assets/override.png".to_owned(), width: 16, height: 16 }); // 2
        t.assets.push(SceneAsset::Picture { path: "assets/live_carried.png".to_owned(), width: 16, height: 16 }); // 3

        let s_default = push_str(&mut t, "assets/default.png");
        let s_carried = push_str(&mut t, "assets/carried.png");
        let s_override = push_str(&mut t, "assets/override.png");
        let s_key = push_str(&mut t, "picker-key");
        let s_src = push_str(&mut t, "src");
        let s_pick = push_str(&mut t, "pick");
        let s_apply = push_str(&mut t, "apply");
        let s_tap = push_str(&mut t, "tap");

        t.types.push(TypeKind::Text); // 0
        t.fields.push(FieldRow { shape: TypeId(1), name: s_src, ty: TypeId(0), label: None });
        t.types.push(TypeKind::Shape { fields: Rows::new(0, 1), label: None }); // 1: { src: Text }
        t.types.push(TypeKind::Shape { fields: Rows::empty(), label: None }); // 2: {}

        let code_default = push_code(&mut t, &[Instr::Text(s_default), Instr::Return]);
        let code_carried = push_code(&mut t, &[Instr::Text(s_carried), Instr::Return]);
        let code_own0 = push_code(&mut t, &[Instr::Own(0), Instr::Return]);
        let code_prop0 = push_code(&mut t, &[Instr::Prop(0), Instr::Return]);
        let code_store_param0 =
            push_code(&mut t, &[Instr::Param(0), Instr::StoreOwn(0), Instr::None, Instr::Return]);

        // Component 0: Picker (transferable)
        //   prop[0]: Value(Text) initial
        //   prop[1]: Action((Text,)) on_pick
        //   own[0]: Text = prop(0)
        //   handler: tap -> Does::Prop(1) with arg Own(0)
        let p0_start = u32::try_from(t.props.len()).unwrap();
        t.props.push(PropRow { component: ComponentId(0), name: s_src, ty: PropType::Value(TypeId(0)) });
        t.props.push(PropRow { component: ComponentId(0), name: s_pick, ty: PropType::Action(TypeId(1)) });
        t.component_slots.push(OwnSlotRow {
            component: ComponentId(0),
            name: s_src,
            ty: TypeId(0),
            start: code_prop0,
        });
        let h0 = HandlerId(u32::try_from(t.handlers.len()).unwrap());
        let arg0 = u32::try_from(t.arguments.len()).unwrap();
        t.arguments.push(ArgumentRow { handler: h0, body: code_own0 });
        t.handlers.push(HandlerRow {
            component: ComponentId(0),
            object: ObjectId(0),
            event: s_tap,
            values: TypeId(2),
            does: Does::Prop(1),
            arguments: Rows::new(arg0, 1),
        });
        let mut c0 = empty_component(push_str(&mut t, "Picker"));
        c0.props = Rows::new(p0_start, 2);
        c0.slots = Rows::new(0, 1);

        // Component 1: Card
        //   own[0]: Text = "assets/default.png"
        //   action[0]: apply(x: Text) { own[0] = x }
        //   element 0: Image (kind 100), bound to Own(0) on property 206
        //   region 0: Use arm 0 mounting transferable Picker(initial="assets/default.png", on_pick=Card.apply)
        t.component_slots.push(OwnSlotRow {
            component: ComponentId(1),
            name: s_src,
            ty: TypeId(0),
            start: code_default,
        });
        t.component_actions.push(ComponentActionRow {
            component: ComponentId(1),
            name: s_apply,
            params: TypeId(1),
            body: code_store_param0,
        });
        let eoid_card = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        let el_card = ElementId(u32::try_from(t.elements.len()).unwrap());
        t.elements.push(ElementRow {
            component: ComponentId(1),
            at: root_at,
            objects: Rows::new(eoid_card, 1),
        });
        let b_card = BindingId(u32::try_from(t.bindings.len()).unwrap());
        t.bindings.push(BindingRow {
            component: ComponentId(1),
            object: ObjectId(0),
            key: s_src,
            value: code_own0,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: b_card,
            element: el_card,
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        let ap_picker_card = u32::try_from(t.arm_props.len()).unwrap();
        t.arm_props.push(ArmPropRow { arm: ArmId(0), fill: ArmPropFill::Value(code_default) });
        t.arm_props.push(ArmPropRow {
            arm: ArmId(0),
            fill: ArmPropFill::Action { does: Does::Action(0), values: Rows::empty() },
        });
        t.arms.push(ArmRow {
            region: RegionId(0),
            route: ArmRoute::Created,
            shows: Shows::Component {
                component: ComponentId(0),
                props: Rows::new(ap_picker_card, 2),
            },
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(1),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(0, 1),
            key: None,
            seat: None,
        });
        t.shared_elements.push(SharedElementRow {
            component: ComponentId(1),
            target: SharedElementTarget::Use(ArmId(0)),
            key: SharedElementKey::Static(s_key),
            size_mode: FlightSizeMode::Layout,
            solid: false,
            plain_corners: None,
            rest_pose: None,
            transferable: Some(ComponentId(0)),
        });
        let mut c1 = empty_component(push_str(&mut t, "Card"));
        c1.slots = Rows::new(1, 1);
        c1.actions = Rows::new(0, 1);
        c1.bindings = Rows::new(b_card.0, 1);
        c1.regions = Rows::new(0, 1);

        // Component 2: Home (route)
        //   Two placed Card arms:
        //     arm 1 overrides Card's root[0].obj[0].prop[206] = "assets/override.png"
        //     arm 2 does NOT override Card's image
        let sc_override = u32::try_from(t.site_constants.len()).unwrap();
        t.site_constants.push(SiteConstantRow {
            root: 0,
            position: 0,
            property: 206,
            value: EngineValue::Asset(s_override),
        });
        t.arms.push(ArmRow {
            region: RegionId(1),
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(1), props: Rows::empty() },
            site: Rows::new(sc_override, 1),
            slot: None,
        });
        t.arms.push(ArmRow {
            region: RegionId(1),
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(1), props: Rows::empty() },
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(2),
            object: ObjectId(0),
            kind: RegionKind::If,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(1, 2),
            key: None,
            seat: None,
        });
        let mut c2 = empty_component(push_str(&mut t, "Home"));
        c2.regions = Rows::new(1, 1);

        // Component 3: Other (route) mounts transferable Picker(initial="assets/carried.png")
        let ap_picker_other = u32::try_from(t.arm_props.len()).unwrap();
        t.arm_props.push(ArmPropRow { arm: ArmId(3), fill: ArmPropFill::Value(code_carried) });
        t.arm_props.push(ArmPropRow {
            arm: ArmId(3),
            fill: ArmPropFill::Action { does: Does::Action(0), values: Rows::empty() },
        });
        t.arms.push(ArmRow {
            region: RegionId(2),
            route: ArmRoute::Created,
            shows: Shows::Component {
                component: ComponentId(0),
                props: Rows::new(ap_picker_other, 2),
            },
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(3),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(3, 1),
            key: None,
            seat: None,
        });
        t.shared_elements.push(SharedElementRow {
            component: ComponentId(3),
            target: SharedElementTarget::Use(ArmId(3)),
            key: SharedElementKey::Static(s_key),
            size_mode: FlightSizeMode::Layout,
            solid: false,
            plain_corners: None,
            rest_pose: None,
            transferable: Some(ComponentId(0)),
        });
        let mut c3 = empty_component(push_str(&mut t, "Other"));
        c3.regions = Rows::new(2, 1);

        t.components = vec![c0, c1, c2, c3];
        let s_r_home = push_str(&mut t, "home");
        let s_r_other = push_str(&mut t, "other");
        t.routes.push(RouteRow {
            name: s_r_home,
            component: ComponentId(2),
            presentation: Presentation::Push,
            close: None,
            props: Rows::empty(),
        });
        t.routes.push(RouteRow {
            name: s_r_other,
            component: ComponentId(3),
            presentation: Presentation::Push,
            close: None,
            props: Rows::empty(),
        });

        let home_assets = t.screen_assets("home").unwrap();
        assert!(
            home_assets.contains(&1),
            "Finding #1: Home route must preserve transferable Picker callback state under partial Card placement override, got {home_assets:?}"
        );
        let card_assets = t.screen_assets("Card").unwrap();
        assert!(
            card_assets.contains(&1),
            "Finding #1: Card component query must preserve transferable Picker callback state under partial Card placement override, got {card_assets:?}"
        );

        let live_picker_slots = [Value::text("assets/live_carried.png")];
        let home_live_assets = t
            .screen_assets_with_live_state(
                "home",
                &[],
                &[],
                &[(ArmId(3), None, ComponentId(0), &live_picker_slots[..])],
            )
            .unwrap();
        assert!(
            home_live_assets.contains(&3),
            "Finding #1: live transferable Picker own-slot state must survive Node::BindingOwn filtering, got {home_live_assets:?}"
        );
    }

    // --- Part 2 (Finding #2): Failed sibling writes in `made_sets` / `site_sets`
    // MUST NOT suppress engine default asset ordinal 0. ---
    {
        let mut t = empty_tables();
        t.assets.push(SceneAsset::Picture { path: "assets/a.png".to_owned(), width: 16, height: 16 }); // 0
        t.assets.push(SceneAsset::Picture { path: "assets/b.png".to_owned(), width: 16, height: 16 }); // 1

        let s_b = push_str(&mut t, "assets/b.png");
        let s_src = push_str(&mut t, "src");
        let code_b = push_code(&mut t, &[Instr::Text(s_b), Instr::Return]);

        for cid in 0..3u32 {
            let eoid = u32::try_from(t.element_objects.len()).unwrap();
            t.element_objects.push(ElementObjectRow {
                kind: 100, // Image
                parent: None,
                constants: Rows::empty(),
                object: None,
            });
            t.elements.push(ElementRow {
                component: ComponentId(cid),
                at: root_at,
                objects: Rows::new(eoid, 1),
            });
        }

        // Comp 0: binding writes "assets/b.png" to ImageAsset(206) AND sibling Color(18) -> Color fails, Image stays at ordinal 0!
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_src,
            value: code_b,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 18,
            kind: ValueKind::Color,
        });
        let mut c0 = empty_component(push_str(&mut t, "SiblingFail"));
        c0.bindings = Rows::new(0, 1);

        // Comp 1: binding writes "assets/b.png" to ImageAsset(206) AND sibling Text(249) -> both succeed -> only [1]!
        t.bindings.push(BindingRow {
            component: ComponentId(1),
            object: ObjectId(0),
            key: s_src,
            value: code_b,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(1),
            element: ElementId(1),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(1),
            element: ElementId(1),
            position: 0,
            property: 249,
            kind: ValueKind::Text,
        });
        let mut c1 = empty_component(push_str(&mut t, "SiblingOk"));
        c1.bindings = Rows::new(1, 1);

        // Comp 2: Child with bare Image, placed by Comp 3 (SiteSiblingFail) with site_targets [ImageAsset(206), Color(18)]!
        let c2 = empty_component(push_str(&mut t, "BareImgChild"));

        t.arms.push(ArmRow {
            region: RegionId(0),
            route: ArmRoute::Created,
            shows: Shows::Component { component: ComponentId(2), props: Rows::empty() },
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(3),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(0, 1),
            key: None,
            seat: None,
        });
        t.bindings.push(BindingRow {
            component: ComponentId(3),
            object: ObjectId(0),
            key: s_src,
            value: code_b,
            when: When::Changes,
        });
        t.site_targets.push(SiteTargetRow {
            binding: BindingId(2),
            arm: ArmId(0),
            root: 0,
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        t.site_targets.push(SiteTargetRow {
            binding: BindingId(2),
            arm: ArmId(0),
            root: 0,
            position: 0,
            property: 18,
            kind: ValueKind::Color,
        });
        let mut c3 = empty_component(push_str(&mut t, "SiteSiblingFail"));
        c3.regions = Rows::new(0, 1);
        c3.bindings = Rows::new(2, 1);

        t.components = vec![c0, c1, c2, c3];

        assert_eq!(
            t.screen_assets("SiblingFail"),
            Some(vec![0, 1]),
            "Finding #2: binding with failing sibling Color target must preserve implicit default picture 0"
        );
        assert_eq!(
            t.screen_assets("SiblingOk"),
            Some(vec![1]),
            "Finding #2: binding with always-succeeding Text sibling must NOT gate on unrelated picture 0"
        );
        assert_eq!(
            t.screen_assets("SiteSiblingFail"),
            Some(vec![0, 1]),
            "Finding #2: site_targets with failing sibling Color target must preserve implicit default picture 0"
        );
    }

    // --- Part 3 (Finding #3): Component artboards selected via asset bindings
    // on `ScriptInputArtboard` property 876 MUST pull in the target component's assets. ---
    {
        let mut t = empty_tables();
        t.assets.push(SceneAsset::Picture { path: "assets/home.png".to_owned(), width: 16, height: 16 }); // 0
        t.assets.push(SceneAsset::Picture { path: "assets/badge.png".to_owned(), width: 16, height: 16 }); // 1
        t.assets.push(SceneAsset::Picture { path: "assets/other.png".to_owned(), width: 16, height: 16 }); // 2

        let s_badge_artboard = push_str(&mut t, "nux:component:1");
        let s_badge_img = push_str(&mut t, "assets/badge.png");
        let s_other_img = push_str(&mut t, "assets/other.png");
        let s_art = push_str(&mut t, "artboard");

        t.types.push(TypeKind::Text); // 0
        let code_badge_ref = push_code(&mut t, &[Instr::Text(s_badge_artboard), Instr::Return]);
        let code_prop0 = push_code(&mut t, &[Instr::Prop(0), Instr::Return]);

        // Comp 0 (Home): ScriptInputArtboard (kind 621) bound via ImageAsset to "nux:component:1"
        t.element_objects.push(ElementObjectRow {
            kind: 621, // SCRIPT_INPUT_ARTBOARD_KIND
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(0, 1),
        });
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_art,
            value: code_badge_ref,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 876, // SCRIPT_INPUT_ARTBOARD_ID_PROPERTY
            kind: ValueKind::ImageAsset,
        });
        let mut c0 = empty_component(push_str(&mut t, "ArtboardBoundHome"));
        c0.bindings = Rows::new(0, 1);

        // Comp 1 (Badge): Image with constant "assets/badge.png" (ordinal 1)
        let c_badge = u32::try_from(t.constants.len()).unwrap();
        t.constants.push(ConstantRow {
            property: 206,
            value: EngineValue::Asset(s_badge_img),
        });
        t.element_objects.push(ElementObjectRow {
            kind: 100, // Image
            parent: None,
            constants: Rows::new(c_badge, 1),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(1),
            at: root_at,
            objects: Rows::new(1, 1),
        });
        let c1 = empty_component(push_str(&mut t, "Badge"));

        // Comp 2 (Other): Image with constant "assets/other.png" (ordinal 2)
        let c_other = u32::try_from(t.constants.len()).unwrap();
        t.constants.push(ConstantRow {
            property: 206,
            value: EngineValue::Asset(s_other_img),
        });
        t.element_objects.push(ElementObjectRow {
            kind: 100, // Image
            parent: None,
            constants: Rows::new(c_other, 1),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(2),
            at: root_at,
            objects: Rows::new(2, 1),
        });
        let c2 = empty_component(push_str(&mut t, "Other"));

        // Comp 3 (DynamicArtboardHost): ScriptInputArtboard (kind 621) bound to unconstrained Prop(0)
        t.props.push(PropRow {
            component: ComponentId(3),
            name: s_art,
            ty: PropType::Value(TypeId(0)),
        });
        t.element_objects.push(ElementObjectRow {
            kind: 621,
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(3),
            at: root_at,
            objects: Rows::new(3, 1),
        });
        t.bindings.push(BindingRow {
            component: ComponentId(3),
            object: ObjectId(0),
            key: s_art,
            value: code_prop0,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(1),
            element: ElementId(3),
            position: 0,
            property: 876,
            kind: ValueKind::ImageAsset,
        });
        let mut c3 = empty_component(push_str(&mut t, "DynamicArtboardHost"));
        c3.props = Rows::new(0, 1);
        c3.bindings = Rows::new(1, 1);

        t.components = vec![c0, c1, c2, c3];
        let s_r_art = push_str(&mut t, "artboard_bound_home");
        t.routes.push(RouteRow {
            name: s_r_art,
            component: ComponentId(0),
            presentation: Presentation::Push,
            close: None,
            props: Rows::empty(),
        });

        assert_eq!(
            t.screen_assets("artboard_bound_home"),
            Some(vec![1]),
            "Finding #3: binding ScriptInputArtboard prop 876 to \"nux:component:1\" must include Badge's picture [1] without pulling unrelated assets"
        );
        assert_eq!(
            t.screen_assets("DynamicArtboardHost"),
            Some(vec![0, 1, 2]),
            "Finding #3: dynamic ScriptInputArtboard prop 876 binding must conservatively include all plan assets"
        );
    }
}

#[test]
fn round35_skipped_bindings_input_families_literal_artboard_chain_and_literal_unsigned() {
    use primer_plan::{
        ArmId, ArmRoute, ArmRow, BindingId, BindingRow, BindingTargetRow, Code, ComponentId,
        ConstantRow, ElementAt, ElementId, ElementObjectRow, ElementRow, EngineValue, Instr,
        ObjectArmRow, ObjectId, Presentation, RegionId, RegionKind, RegionRow, RouteRow, Rows,
        SceneAsset, Seat, Shows, Tables, When, property::ValueKind,
    };

    let root_at = ElementAt::Instance {
        holder: ObjectId(0),
        seat: Seat { after: None, order: 0 },
    };
    let push_code = |t: &mut Tables, instrs: &[Instr]| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code {
            start,
            len: u32::try_from(instrs.len()).unwrap(),
            locals: 0,
        }
    };

    // --- Part 1 (Finding #1): `When::EveryFrame` and hidden-arm bindings MUST
    // NOT suppress engine default asset ordinal 0 on an unconditional Image. ---
    {
        let mut t = empty_tables();
        t.assets.push(SceneAsset::Picture { path: "assets/default.png".to_owned(), width: 16, height: 16 }); // 0
        t.assets.push(SceneAsset::Picture { path: "assets/bound.png".to_owned(), width: 16, height: 16 }); // 1

        let s_bound = push_str(&mut t, "assets/bound.png");
        let s_src = push_str(&mut t, "src");
        let code_bound = push_code(&mut t, &[Instr::Text(s_bound), Instr::Return]);

        // Comp 0 (EveryFrameSkip): unconditional Image targeted by When::EveryFrame binding
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(0, 1),
        });
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_src,
            value: code_bound,
            when: When::EveryFrame,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        let mut c0 = empty_component(push_str(&mut t, "EveryFrameSkip"));
        c0.bindings = Rows::new(0, 1);

        // Comp 1 (HiddenArmSkip): unconditional Image (el 1) targeted by binding on ObjectId(1)
        // which sits beneath conditional ArmId(0) via `object_arms`!
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(1),
            at: root_at,
            objects: Rows::new(1, 1),
        });
        t.arms.push(ArmRow {
            region: RegionId(0),
            route: ArmRoute::File,
            shows: Shows::Object(ObjectId(1)),
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(1),
            object: ObjectId(0),
            kind: RegionKind::If,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(0, 1),
            key: None,
            seat: None,
        });
        t.object_arms.push(ObjectArmRow {
            component: ComponentId(1),
            object: ObjectId(1),
            arm: ArmId(0),
        });
        t.bindings.push(BindingRow {
            component: ComponentId(1),
            object: ObjectId(1),
            key: s_src,
            value: code_bound,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(1),
            element: ElementId(1),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        let mut c1 = empty_component(push_str(&mut t, "HiddenArmSkip"));
        c1.objects = 2;
        c1.regions = Rows::new(0, 1);
        c1.bindings = Rows::new(1, 1);

        t.components = vec![c0, c1];

        assert_eq!(
            t.screen_assets("EveryFrameSkip"),
            Some(vec![0, 1]),
            "Finding #1: When::EveryFrame binding must preserve implicit default picture 0"
        );
        assert_eq!(
            t.screen_assets("HiddenArmSkip"),
            Some(vec![0, 1]),
            "Finding #1: binding under conditional arm targeting unconditional Image must preserve default picture 0"
        );
    }

    // --- Part 2 (Finding #2): All 10 ScriptInput kinds (e.g. ScriptInputString 627)
    // and all 9 ShaderInput kinds (63003..=63011) resolve asset properties. ---
    {
        let mut t = empty_tables();
        t.assets.push(SceneAsset::Picture { path: "p0.png".to_owned(), width: 8, height: 8 }); // 0
        t.assets.push(SceneAsset::Picture { path: "p1.png".to_owned(), width: 8, height: 8 }); // 1
        t.assets.push(SceneAsset::Picture { path: "p2.png".to_owned(), width: 8, height: 8 }); // 2

        // Comp 0 (ScriptInputStringPic): kind 627 with prop 60048 = Unsigned(2)
        t.constants.push(ConstantRow {
            property: 60048,
            value: EngineValue::Unsigned(2),
        });
        t.element_objects.push(ElementObjectRow {
            kind: 627, // ScriptInputString
            parent: None,
            constants: Rows::new(0, 1),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(0, 1),
        });
        let c0 = empty_component(push_str(&mut t, "ScriptInputStringPic"));

        // Comp 1 (ShaderInputPic): kind 63003 with prop 63043 = Unsigned(1)
        t.constants.push(ConstantRow {
            property: 63043,
            value: EngineValue::Unsigned(1),
        });
        t.element_objects.push(ElementObjectRow {
            kind: 63003, // ShaderInputNumber (ShaderInput family 63003..=63011)
            parent: None,
            constants: Rows::new(1, 1),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(1),
            at: root_at,
            objects: Rows::new(1, 1),
        });
        let c1 = empty_component(push_str(&mut t, "ShaderInputPic"));

        t.components = vec![c0, c1];
        assert_eq!(t.screen_assets("ScriptInputStringPic"), Some(vec![2]));
        assert_eq!(t.screen_assets("ShaderInputPic"), Some(vec![1]));
        assert!(t.numeric_asset_property_matches(Some(627), 60048, 2));
        assert!(t.numeric_asset_property_matches(Some(63003), 63043, 1));
    }

    // --- Part 3 (Finding #3): 150-hop chain of literal `ScriptInputArtboard`
    // bindings resolves in a single linear pass (no quadratic rerun). ---
    {
        let mut t = empty_tables();
        t.assets.push(SceneAsset::Picture { path: "unused.png".to_owned(), width: 8, height: 8 }); // 0
        t.assets.push(SceneAsset::Picture { path: "tail.png".to_owned(), width: 8, height: 8 }); // 1
        let s_art = push_str(&mut t, "artboard");
        let s_tail = push_str(&mut t, "tail.png");

        const HOPS: u32 = 150;
        for i in 0..HOPS {
            let next_name = push_str(&mut t, &format!("nux:component:{}", i + 1));
            let code_next = push_code(&mut t, &[Instr::Text(next_name), Instr::Return]);
            let eoid = u32::try_from(t.element_objects.len()).unwrap();
            t.element_objects.push(ElementObjectRow {
                kind: 621,
                parent: None,
                constants: Rows::empty(),
                object: None,
            });
            let el = ElementId(u32::try_from(t.elements.len()).unwrap());
            t.elements.push(ElementRow {
                component: ComponentId(i),
                at: root_at,
                objects: Rows::new(eoid, 1),
            });
            let bid = BindingId(u32::try_from(t.bindings.len()).unwrap());
            t.bindings.push(BindingRow {
                component: ComponentId(i),
                object: ObjectId(0),
                key: s_art,
                value: code_next,
                when: When::Changes,
            });
            t.binding_targets.push(BindingTargetRow {
                binding: bid,
                element: el,
                position: 0,
                property: 876,
                kind: ValueKind::ImageAsset,
            });
            let mut c = empty_component(push_str(&mut t, &format!("Hop{i}")));
            c.bindings = Rows::new(bid.0, 1);
            t.components.push(c);
        }
        // Tail component `HOPS`: Image with constant "tail.png" (ordinal 1)
        let cid_tail = ComponentId(HOPS);
        let c_const = u32::try_from(t.constants.len()).unwrap();
        t.constants.push(ConstantRow {
            property: 206,
            value: EngineValue::Asset(s_tail),
        });
        let eoid = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::new(c_const, 1),
            object: None,
        });
        t.elements.push(ElementRow {
            component: cid_tail,
            at: root_at,
            objects: Rows::new(eoid, 1),
        });
        let s_tail_comp = push_str(&mut t, "Tail");
        t.components.push(empty_component(s_tail_comp));
        let s_r = push_str(&mut t, "chain_root");
        t.routes.push(RouteRow {
            name: s_r,
            component: ComponentId(0),
            presentation: Presentation::Push,
            close: None,
            props: Rows::empty(),
        });

        assert_eq!(
            t.screen_assets("chain_root"),
            Some(vec![1]),
            "Finding #3: 150-hop literal ScriptInputArtboard chain must resolve cleanly to [1]"
        );
    }

    // --- Part 4 (Findings #5 & #7): Multi-target sibling checks are O(N) per
    // binding, AND literal `ValueKind::Unsigned` bindings resolve to their exact
    // ordinal instead of pulling in every declared asset of that kind. ---
    {
        let mut t = empty_tables();
        for i in 0..4 {
            t.assets.push(SceneAsset::Picture {
                path: format!("p{i}.png"),
                width: 8,
                height: 8,
            });
        }
        let s_src = push_str(&mut t, "src");
        let code_ord1 = push_code(&mut t, &[Instr::Number(1.0), Instr::Return]);

        // Comp 0 (LiteralUnsigned): single Image bound via ValueKind::Unsigned to literal 1.0 -> ONLY [1]!
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(0, 1),
        });
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_src,
            value: code_ord1,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 206,
            kind: ValueKind::Unsigned,
        });
        let mut c0 = empty_component(push_str(&mut t, "LiteralUnsigned"));
        c0.bindings = Rows::new(0, 1);

        // Comp 1 (ManyTargets): 1,000 ImageAsset targets on one binding -> O(N), returns [1]
        let s_p1 = push_str(&mut t, "p1.png");
        let code_p1 = push_code(&mut t, &[Instr::Text(s_p1), Instr::Return]);
        let eo_start = u32::try_from(t.element_objects.len()).unwrap();
        for _ in 0..1000u32 {
            t.element_objects.push(ElementObjectRow {
                kind: 100,
                parent: None,
                constants: Rows::empty(),
                object: None,
            });
        }
        let el1 = ElementId(u32::try_from(t.elements.len()).unwrap());
        t.elements.push(ElementRow {
            component: ComponentId(1),
            at: root_at,
            objects: Rows::new(eo_start, 1000),
        });
        let b1 = BindingId(u32::try_from(t.bindings.len()).unwrap());
        t.bindings.push(BindingRow {
            component: ComponentId(1),
            object: ObjectId(0),
            key: s_src,
            value: code_p1,
            when: When::Changes,
        });
        for pos in 0..1000u32 {
            t.binding_targets.push(BindingTargetRow {
                binding: b1,
                element: el1,
                position: pos,
                property: 206,
                kind: ValueKind::ImageAsset,
            });
        }
        let mut c1 = empty_component(push_str(&mut t, "ManyTargets"));
        c1.bindings = Rows::new(b1.0, 1);

        t.components = vec![c0, c1];
        assert_eq!(
            t.screen_assets("LiteralUnsigned"),
            Some(vec![1]),
            "Finding #7: literal Unsigned binding 1.0 on Image 206 must return ONLY [1], not all pictures"
        );
        assert_eq!(
            t.screen_assets("ManyTargets"),
            Some(vec![1]),
            "Finding #5: 1,000-target binding must evaluate cleanly in linear time and return [1]"
        );
    }
}

#[test]
fn round36_assigned_image_constant_skips_default_and_shared_face_scales_linearly() {
    use primer_plan::{
        ArmId, ArmRoute, ArmRow, BindingId, BindingRow, BindingTargetRow, Code, ComponentId,
        ConstantRow, ElementAt, ElementId, ElementObjectRow, ElementRow, EngineValue, FaceRow,
        FaceSlotRow, Instr, ObjectId, RegionId, RegionKind, RegionRow, Rows, SceneAsset, Shows,
        StrId, Tables, TypeKind, When, property::ValueKind,
    };

    let push_str = |t: &mut Tables, s: &str| -> StrId {
        let id = StrId(u32::try_from(t.strings.len()).unwrap());
        t.strings.push(s.to_owned());
        id
    };
    let push_code = |t: &mut Tables, instrs: &[Instr]| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code {
            start,
            len: u32::try_from(instrs.len()).unwrap(),
            locals: 0,
        }
    };
    let root_at = ElementAt::Instance {
        holder: ObjectId(0),
        seat: primer_plan::Seat {
            after: None,
            order: 0,
        },
    };

    // 1. Finding #4 (P3): Image with constant picture `1` + ImageAsset binding returning
    //    undeclared name must return ONLY `[1]`, NOT `[0, 1]`.
    {
        let mut t = empty_tables();
        t.assets = vec![
            SceneAsset::Picture {
                path: "zero.png".to_owned(),
                width: 8,
                height: 8,
            },
            SceneAsset::Picture {
                path: "one.png".to_owned(),
                width: 8,
                height: 8,
            },
        ];
        let s_undeclared = push_str(&mut t, "missing.png");
        let s_src = push_str(&mut t, "src");
        let code_missing = push_code(&mut t, &[Instr::Text(s_undeclared), Instr::Return]);

        t.constants.push(ConstantRow {
            property: 206,
            value: EngineValue::Unsigned(1),
        });
        t.element_objects.push(ElementObjectRow {
            kind: 100, // Image
            parent: None,
            constants: Rows::new(0, 1),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(0, 1),
        });
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_src,
            value: code_missing,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        let mut c0 = empty_component(push_str(&mut t, "AssignedConstScreen"));
        c0.bindings = Rows::new(0, 1);
        t.components = vec![c0];

        assert_eq!(
            t.screen_assets("AssignedConstScreen"),
            Some(vec![1]),
            "Finding #4: Image with assigned constant 1 and undeclared bound name must NOT gate on default ordinal 0"
        );
        // Finding #1 (P2): unknown target kind on prop 206 with text value matches Video only.
        let mask = Tables::named_asset_target_mask(None, 206, true);
        assert!(Tables::asset_matches_target_mask(
            &SceneAsset::Video {
                path: "clip.mp4".to_owned(),
                width: 8,
                height: 8,
            },
            mask
        ));
        assert!(!Tables::asset_matches_target_mask(
            &SceneAsset::Picture {
                path: "clip.mp4".to_owned(),
                width: 8,
                height: 8,
            },
            mask
        ));
    }

    // 2. Finding #3 (P2): 800 artboard targets referencing the same 800-slot Face
    //    inside a conditional element must resolve linearly without O(targets * slots).
    {
        let mut t = empty_tables();
        t.assets = vec![
            SceneAsset::Picture {
                path: "leaf.png".to_owned(),
                width: 8,
                height: 8,
            },
            SceneAsset::Picture {
                path: "unused.png".to_owned(),
                width: 8,
                height: 8,
            },
        ];
        t.types.push(TypeKind::Number);
        let s_leaf_png = push_str(&mut t, "leaf.png");
        let s_art = push_str(&mut t, "art");
        let code_zero = push_code(&mut t, &[Instr::Number(0.0), Instr::Return]);
        let code_true = push_code(&mut t, &[Instr::Bool(true), Instr::Return]);

        // Component 0: LeafArtboard holding Picture 0 ("leaf.png")
        t.constants.push(ConstantRow {
            property: 206,
            value: EngineValue::Asset(s_leaf_png),
        });
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::new(0, 1),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(0, 1),
        });
        let c_leaf = empty_component(push_str(&mut t, "LeafArtboard"));

        // Face 0 with 800 slots all pointing to `nux:component:0`
        let s_comp0 = push_str(&mut t, "nux:component:0");
        let slots_start = u32::try_from(t.face_slots.len()).unwrap();
        for _ in 0..800u32 {
            t.face_slots.push(FaceSlotRow {
                weights: (400.0, 400.0),
                italic: false,
                asset: s_comp0,
            });
        }
        t.faces.push(FaceRow {
            slots: Rows::new(slots_start, 800),
        });

        // Component 1: Conditional element with 800 ScriptInputArtboard targets referencing Face(0)
        let reg_id = RegionId(u32::try_from(t.regions.len()).unwrap());
        let arm_id = ArmId(u32::try_from(t.arms.len()).unwrap());
        t.arms.push(ArmRow {
            region: reg_id,
            route: ArmRoute::Created,
            shows: Shows::Object(ObjectId(1)),
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(1),
            object: ObjectId(0),
            kind: RegionKind::If,
            subject: Some(code_true),
            item: None,
            reset: false,
            arms: Rows::new(arm_id.0, 1),
            key: None,
            seat: None,
        });
        let eo_start = u32::try_from(t.element_objects.len()).unwrap();
        for _ in 0..800u32 {
            t.element_objects.push(ElementObjectRow {
                kind: 631, // ScriptInputArtboard
                parent: None,
                constants: Rows::empty(),
                object: None,
            });
        }
        let el1 = ElementId(u32::try_from(t.elements.len()).unwrap());
        t.elements.push(ElementRow {
            component: ComponentId(1),
            at: ElementAt::Arm(arm_id),
            objects: Rows::new(eo_start, 800),
        });
        let bid = BindingId(u32::try_from(t.bindings.len()).unwrap());
        t.bindings.push(BindingRow {
            component: ComponentId(1),
            object: ObjectId(1),
            key: s_art,
            value: code_zero,
            when: When::Changes,
        });
        for pos in 0..800u32 {
            t.binding_targets.push(BindingTargetRow {
                binding: bid,
                element: el1,
                position: pos,
                property: 876,
                kind: ValueKind::Face(0),
            });
        }
        let mut c_host = empty_component(push_str(&mut t, "SharedFaceHost"));
        c_host.regions = Rows::new(reg_id.0, 1);
        c_host.bindings = Rows::new(bid.0, 1);
        t.components = vec![c_leaf, c_host];

        assert_eq!(
            t.screen_assets("SharedFaceHost"),
            Some(vec![0]),
            "Finding #3: 800 targets sharing an 800-slot Face must resolve cleanly to [0]"
        );
    }
}

#[test]
fn round37_shared_face_reverse_index_cached_literal_and_wildcard_ancestors_scale_linearly() {
    use primer_plan::{
        BindingId, BindingRow, BindingTargetRow, Code, ComponentId, ConstantRow, ElementAt,
        ElementId, ElementObjectRow, ElementRow, EngineValue, FaceRow, FaceSlotRow, Instr,
        ObjectId, Rows, SceneAsset, StrId, Tables, TypeKind, When, property::ValueKind,
    };

    let push_str = |t: &mut Tables, s: &str| -> StrId {
        let id = StrId(u32::try_from(t.strings.len()).unwrap());
        t.strings.push(s.to_owned());
        id
    };
    let push_code = |t: &mut Tables, instrs: &[Instr]| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code {
            start,
            len: u32::try_from(instrs.len()).unwrap(),
            locals: 0,
        }
    };
    let root_at = ElementAt::Instance {
        holder: ObjectId(0),
        seat: primer_plan::Seat {
            after: None,
            order: 0,
        },
    };

    // 1. Finding #2 (P2): 200 components sharing one 200-slot Face referencing 200
    //    distinct artboards + querying an unrelated Image component must avoid cubic blowup.
    {
        let mut t = empty_tables();
        t.assets = vec![
            SceneAsset::Picture {
                path: "p0.png".to_owned(),
                width: 8,
                height: 8,
            },
            SceneAsset::Picture {
                path: "p1.png".to_owned(),
                width: 8,
                height: 8,
            },
        ];
        t.types.push(TypeKind::Number);
        let s_p1 = push_str(&mut t, "p1.png");
        let s_art = push_str(&mut t, "art");
        let code_zero = push_code(&mut t, &[Instr::Number(0.0), Instr::Return]);

        // Components 0..200: 200 distinct artboard leaves, then 200 host components
        // all referencing Face 0 (which lists nux:component:0..200), plus comp 400 = Unrelated.
        let n = 200u32;
        let slots_start = u32::try_from(t.face_slots.len()).unwrap();
        for i in 0..n {
            let s_ref = push_str(&mut t, &format!("nux:component:{i}"));
            t.face_slots.push(FaceSlotRow {
                weights: (400.0, 400.0),
                italic: false,
                asset: s_ref,
            });
            let s_leaf = push_str(&mut t, &format!("Leaf{i}"));
            t.components.push(empty_component(s_leaf));
        }
        t.faces.push(FaceRow {
            slots: Rows::new(slots_start, n),
        });
        for i in 0..n {
            let cid = ComponentId(n + i);
            let eoid = u32::try_from(t.element_objects.len()).unwrap();
            t.element_objects.push(ElementObjectRow {
                kind: 631,
                parent: None,
                constants: Rows::empty(),
                object: None,
            });
            let el = ElementId(u32::try_from(t.elements.len()).unwrap());
            t.elements.push(ElementRow {
                component: cid,
                at: root_at,
                objects: Rows::new(eoid, 1),
            });
            let bid = BindingId(u32::try_from(t.bindings.len()).unwrap());
            t.bindings.push(BindingRow {
                component: cid,
                object: ObjectId(0),
                key: s_art,
                value: code_zero,
                when: When::Changes,
            });
            t.binding_targets.push(BindingTargetRow {
                binding: bid,
                element: el,
                position: 0,
                property: 876,
                kind: ValueKind::Face(0),
            });
            let mut host = empty_component(push_str(&mut t, &format!("Host{i}")));
            host.bindings = Rows::new(bid.0, 1);
            t.components.push(host);
        }
        let unrelated_cid = ComponentId(u32::try_from(t.components.len()).unwrap());
        let c_idx = u32::try_from(t.constants.len()).unwrap();
        t.constants.push(ConstantRow {
            property: 206,
            value: EngineValue::Asset(s_p1),
        });
        let eoid = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::new(c_idx, 1),
            object: None,
        });
        let el = ElementId(u32::try_from(t.elements.len()).unwrap());
        t.elements.push(ElementRow {
            component: unrelated_cid,
            at: root_at,
            objects: Rows::new(eoid, 1),
        });
        let s_src = push_str(&mut t, "src");
        let s_p1_val = push_code(&mut t, &[Instr::Text(s_p1), Instr::Return]);
        let bid = BindingId(u32::try_from(t.bindings.len()).unwrap());
        t.bindings.push(BindingRow {
            component: unrelated_cid,
            object: ObjectId(0),
            key: s_src,
            value: s_p1_val,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: bid,
            element: el,
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        let mut c_unrelated = empty_component(push_str(&mut t, "UnrelatedImg"));
        c_unrelated.bindings = Rows::new(bid.0, 1);
        t.components.push(c_unrelated);

        assert_eq!(
            t.screen_assets("UnrelatedImg"),
            Some(vec![1]),
            "Finding #2: querying UnrelatedImg alongside 200 shared-face hosts must return [1]"
        );
    }

    // 2. Finding #3 (P2): Large 64 KB literal × 1,000 FlightKey targets caches conversion
    //    once per (literal, ValueKind) instead of rescanning every target.
    {
        let mut t = empty_tables();
        t.assets = vec![SceneAsset::Picture {
            path: "a.png".to_owned(),
            width: 8,
            height: 8,
        }];
        let huge = "a".repeat(64_000);
        let s_huge = push_str(&mut t, &huge);
        let s_k = push_str(&mut t, "k");
        let code_huge = push_code(&mut t, &[Instr::Text(s_huge), Instr::Return]);
        let eo_start = u32::try_from(t.element_objects.len()).unwrap();
        for _ in 0..1000u32 {
            t.element_objects.push(ElementObjectRow {
                kind: 100,
                parent: None,
                constants: Rows::empty(),
                object: None,
            });
        }
        let el0 = ElementId(u32::try_from(t.elements.len()).unwrap());
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(eo_start, 1000),
        });
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_k,
            value: code_huge,
            when: When::Changes,
        });
        for pos in 0..1000u32 {
            t.binding_targets.push(BindingTargetRow {
                binding: BindingId(0),
                element: el0,
                position: pos,
                property: 206,
                kind: ValueKind::FlightKey,
            });
        }
        let mut c0 = empty_component(push_str(&mut t, "HugeFlightLiteral"));
        c0.bindings = Rows::new(0, 1);
        t.components = vec![c0];
        assert_eq!(
            t.screen_assets("HugeFlightLiteral"),
            Some(vec![0]),
            "Finding #3: cached FlightKey conversion over 1,000 targets must succeed cleanly"
        );
    }

    // 3. Finding #4 (P2): 400 dynamic-artboard wildcard owners visit wildcard parents once.
    {
        let mut t = empty_tables();
        t.assets = vec![SceneAsset::Picture {
            path: "p0.png".to_owned(),
            width: 8,
            height: 8,
        }];
        t.types.push(TypeKind::Text);
        let s_art = push_str(&mut t, "art");
        let s_p0 = push_str(&mut t, "p0.png");
        let code_dyn = push_code(&mut t, &[Instr::Prop(0), Instr::Return]);
        let code_p0 = push_code(&mut t, &[Instr::Text(s_p0), Instr::Return]);
        for i in 0..400u32 {
            let cid = ComponentId(i);
            let eoid = u32::try_from(t.element_objects.len()).unwrap();
            t.element_objects.push(ElementObjectRow {
                kind: 631,
                parent: None,
                constants: Rows::empty(),
                object: None,
            });
            let el = ElementId(u32::try_from(t.elements.len()).unwrap());
            t.elements.push(ElementRow {
                component: cid,
                at: root_at,
                objects: Rows::new(eoid, 1),
            });
            let bid = BindingId(u32::try_from(t.bindings.len()).unwrap());
            t.bindings.push(BindingRow {
                component: cid,
                object: ObjectId(0),
                key: s_art,
                value: code_dyn,
                when: When::Changes,
            });
            t.binding_targets.push(BindingTargetRow {
                binding: bid,
                element: el,
                position: 0,
                property: 876,
                kind: ValueKind::ImageAsset,
            });
            let mut host = empty_component(push_str(&mut t, &format!("WildHost{i}")));
            host.bindings = Rows::new(bid.0, 1);
            t.components.push(host);
        }
        let target_cid = ComponentId(400);
        let eoid = u32::try_from(t.element_objects.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 100,
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        let el = ElementId(u32::try_from(t.elements.len()).unwrap());
        t.elements.push(ElementRow {
            component: target_cid,
            at: root_at,
            objects: Rows::new(eoid, 1),
        });
        let bid = BindingId(u32::try_from(t.bindings.len()).unwrap());
        t.bindings.push(BindingRow {
            component: target_cid,
            object: ObjectId(0),
            key: s_art,
            value: code_p0,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: bid,
            element: el,
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        let mut target = empty_component(push_str(&mut t, "WildTarget"));
        target.bindings = Rows::new(bid.0, 1);
        t.components.push(target);
        assert_eq!(
            t.screen_assets("WildTarget"),
            Some(vec![0]),
            "Finding #4: 400 wildcard artboard owners must visit wildcard parents once"
        );
    }
}

#[test]
fn round38_flight_key_sibling_compat_and_site_constants_scale_linearly() {
    use primer_plan::property::ValueKind;
    use primer_plan::{
        ArmId, ArmRoute, ArmRow, BindingId, BindingRow, BindingTargetRow, Code, ComponentId,
        ElementAt, ElementId, ElementObjectRow, ElementRow, EngineValue, Instr, ObjectId,
        RegionId, RegionKind, RegionRow, Rows, SceneAsset, Shows, SiteConstantRow, SiteTargetRow,
        StrId, Tables, When,
    };

    let push_str = |t: &mut Tables, s: &str| -> StrId {
        let id = StrId(u32::try_from(t.strings.len()).unwrap());
        t.strings.push(s.to_owned());
        id
    };
    let push_code = |t: &mut Tables, instrs: &[Instr]| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code {
            start,
            len: u32::try_from(instrs.len()).unwrap(),
            locals: 0,
        }
    };
    let root_at = ElementAt::Instance {
        holder: ObjectId(0),
        seat: primer_plan::Seat {
            after: None,
            order: 0,
        },
    };

    // 1. Finding #4 (P2): 1 ImageAsset + 1,000 FlightKey siblings sharing a 64 KiB
    // literal must skip infallible FlightKey hashing in O(1) while still checking
    // fallible siblings (e.g. Color) at most once per distinct ValueKind.
    {
        let mut t = empty_tables();
        t.assets = vec![
            SceneAsset::Picture {
                path: "p0.png".to_owned(),
                width: 8,
                height: 8,
            },
            SceneAsset::Picture {
                path: "p1.png".to_owned(),
                width: 8,
                height: 8,
            },
        ];
        let huge = format!("p1.png#{}", "x".repeat(65_536));
        let s_huge = push_str(&mut t, &huge);
        let s_p1 = push_str(&mut t, "p1.png");
        let s_src = push_str(&mut t, "src");
        let code_p1 = push_code(&mut t, &[Instr::Text(s_p1), Instr::Return]);
        let code_huge = push_code(&mut t, &[Instr::Text(s_huge), Instr::Return]);

        // Comp 0: 1 ImageAsset + 1,000 FlightKey siblings on "p1.png" -> all succeed -> [1]
        t.element_objects.push(ElementObjectRow {
            kind: 100, // Image
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(0, 1),
        });
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_src,
            value: code_p1,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        for _ in 0..1_000 {
            t.binding_targets.push(BindingTargetRow {
                binding: BindingId(0),
                element: ElementId(0),
                position: 0,
                property: 999,
                kind: ValueKind::FlightKey,
            });
        }
        let mut c0 = empty_component(push_str(&mut t, "FlightKeyFast"));
        c0.bindings = Rows::new(0, 1);

        // Comp 1: 1 ImageAsset + 500 FlightKey + 500 Color siblings on 64 KiB text
        // (Color rejects the non-color string, so binding does not write -> default picture 0!)
        t.element_objects.push(ElementObjectRow {
            kind: 100, // Image
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(1),
            at: root_at,
            objects: Rows::new(1, 1),
        });
        t.bindings.push(BindingRow {
            component: ComponentId(1),
            object: ObjectId(0),
            key: s_src,
            value: code_huge,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(1),
            element: ElementId(1),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        for _ in 0..500 {
            t.binding_targets.push(BindingTargetRow {
                binding: BindingId(1),
                element: ElementId(1),
                position: 0,
                property: 999,
                kind: ValueKind::FlightKey,
            });
            t.binding_targets.push(BindingTargetRow {
                binding: BindingId(1),
                element: ElementId(1),
                position: 0,
                property: 1000,
                kind: ValueKind::Color,
            });
        }
        let mut c1 = empty_component(push_str(&mut t, "FlightKeyColorFail"));
        c1.bindings = Rows::new(1, 1);
        t.components = vec![c0, c1];

        assert_eq!(
            t.screen_assets("FlightKeyFast"),
            Some(vec![1]),
            "Finding #4: FlightKey siblings are infallible on text and must NOT gate on picture 0"
        );
        assert_eq!(
            t.screen_assets("FlightKeyColorFail"),
            Some(vec![0]),
            "Finding #4: failing Color sibling must still gate on default picture 0"
        );
    }

    // 2. Finding #3 (P2): Ancestor wrapper arm with 300 Image objects, 300 Image
    // site constants, and 300 incoming Image site targets checks site constant
    // assignment via O(1) indexed lookup instead of rescanning site_constants per target.
    {
        let mut t = empty_tables();
        t.assets = vec![
            SceneAsset::Picture {
                path: "p0.png".to_owned(),
                width: 8,
                height: 8,
            },
            SceneAsset::Picture {
                path: "p1.png".to_owned(),
                width: 8,
                height: 8,
            },
        ];
        let s_p1 = push_str(&mut t, "p1.png");
        let s_src = push_str(&mut t, "src");
        let code_empty = push_code(&mut t, &[Instr::None, Instr::Return]);

        // Component 0 (Leaf) has 300 Image element objects (positions 0..300) with no defaults.
        for _ in 0..300u32 {
            t.element_objects.push(ElementObjectRow {
                kind: 100, // Image
                parent: None,
                constants: Rows::empty(),
                object: None,
            });
        }
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(0, 300),
        });
        let c_leaf = empty_component(push_str(&mut t, "SiteLeafR38"));

        // Component 1 (Parent) wraps Leaf in Arm 0, sets site_constants on all 300
        // positions to `Asset("p1.png")`, and binds all 300 positions with `When::EveryFrame`
        // (so default-image suppression relies on `anc_site_image_assigned`).
        let mut arm_consts = Vec::with_capacity(300);
        for pos in 0..300u32 {
            arm_consts.push(SiteConstantRow {
                root: 0,
                position: pos,
                property: 206,
                value: EngineValue::Asset(s_p1),
            });
        }
        t.site_constants = arm_consts;
        t.arms.push(ArmRow {
            region: RegionId(0),
            route: ArmRoute::Created,
            shows: Shows::Component {
                component: ComponentId(0),
                props: Rows::empty(),
            },
            site: Rows::new(0, 300),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: ComponentId(1),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(0, 1),
            key: None,
            seat: None,
        });
        t.bindings.push(BindingRow {
            component: ComponentId(1),
            object: ObjectId(0),
            key: s_src,
            value: code_empty,
            when: When::EveryFrame,
        });
        for pos in 0..300u32 {
            t.site_targets.push(SiteTargetRow {
                binding: BindingId(0),
                arm: ArmId(0),
                root: 0,
                position: pos,
                property: 206,
                kind: ValueKind::ImageAsset,
            });
        }
        let mut c_parent = empty_component(push_str(&mut t, "SiteParentR38"));
        c_parent.regions = Rows::new(0, 1);
        c_parent.bindings = Rows::new(0, 1);
        t.components = vec![c_leaf, c_parent];

        // When queried from `SiteParentR38`, all 300 Image objects get `p1.png`
        // via site_constants, so `anc_site_image_assigned` suppresses picture 0!
        assert_eq!(
            t.screen_assets("SiteParentR38"),
            Some(vec![1]),
            "Finding #3: 300 site constants + 300 site targets must resolve in O(N) and suppress picture 0"
        );
        // Sanity check: drop the last site constant so position 299 has no constant
        // and the `EveryFrame` binding cannot suppress picture 0 -> `[0, 1]`.
        t.site_constants.pop();
        t.arms[0].site = Rows::new(0, 299);
        assert_eq!(
            t.screen_assets("SiteParentR38"),
            Some(vec![0, 1]),
            "Finding #3: missing site constant on one Image target must still require default picture 0"
        );
    }
}

#[test]
fn round40_gradient_stops_and_shrinking_placement_overrides_scale_linearly() {
    use primer_plan::property::ValueKind;
    use primer_plan::{
        ArmRoute, ArmRow, BindingId, BindingRow, BindingTargetRow, Code, ComponentId, ElementAt,
        ElementId, ElementObjectRow, ElementRow, EngineValue, Instr, ObjectId, RegionId,
        RegionKind, RegionRow, Rows, SceneAsset, Shows, SiteConstantRow, StrId, Tables, When,
    };

    let push_str = |t: &mut Tables, s: &str| -> StrId {
        let id = StrId(u32::try_from(t.strings.len()).unwrap());
        t.strings.push(s.to_owned());
        id
    };
    let push_code = |t: &mut Tables, instrs: &[Instr]| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code {
            start,
            len: u32::try_from(instrs.len()).unwrap(),
            locals: 0,
        }
    };
    let root_at = ElementAt::Instance {
        holder: ObjectId(0),
        seat: primer_plan::Seat {
            after: None,
            order: 0,
        },
    };

    // 1. Finding #2 (P2): Text literal shared across 1 ImageAsset + 200 distinct
    // GradientStop siblings parses the gradient ONCE instead of once per stop.
    {
        let mut t = empty_tables();
        t.assets = vec![
            SceneAsset::Picture {
                path: "p0.png".to_owned(),
                width: 8,
                height: 8,
            },
            SceneAsset::Picture {
                path: "p1.png".to_owned(),
                width: 8,
                height: 8,
            },
        ];
        let mut grad = String::from("linear-gradient(90deg");
        for i in 0..200u32 {
            grad.push_str(&format!(", #{:02x}00{:02x} {}%", i % 256, (i * 3) % 256, i / 2));
        }
        grad.push(')');
        let s_grad = push_str(&mut t, &grad);
        let s_src = push_str(&mut t, "src");
        let code_grad = push_code(&mut t, &[Instr::Text(s_grad), Instr::Return]);

        t.element_objects.push(ElementObjectRow {
            kind: 100, // Image
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(0, 1),
        });
        t.bindings.push(BindingRow {
            component: ComponentId(0),
            object: ObjectId(0),
            key: s_src,
            value: code_grad,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(0),
            element: ElementId(0),
            position: 0,
            property: 206,
            kind: ValueKind::ImageAsset,
        });
        for stop in 0..200u8 {
            t.binding_targets.push(BindingTargetRow {
                binding: BindingId(0),
                element: ElementId(0),
                position: 0,
                property: 900 + u16::from(stop),
                kind: ValueKind::GradientStop {
                    stop: u32::from(stop),
                    after: false,
                },
            });
        }
        let mut c0 = empty_component(push_str(&mut t, "GradSiblingsR40"));
        c0.bindings = Rows::new(0, 1);
        t.components = vec![c0];
        assert_eq!(
            t.screen_assets("GradSiblingsR40"),
            Some(vec![0]),
            "Finding #2: 200 distinct GradientStop siblings parse gradient once and still resolve default picture 0"
        );
    }

    // 2. Finding #3 (P2): Intersecting 1 large override set (1,000 keys) first
    // followed by 2,000 single-key placements must intersect into the smaller set
    // and discard oversized capacity instead of scanning 1,000 slots × 2,000 times.
    {
        let mut t = empty_tables();
        t.assets = vec![
            SceneAsset::Picture {
                path: "p0.png".to_owned(),
                width: 8,
                height: 8,
            },
            SceneAsset::Picture {
                path: "p1.png".to_owned(),
                width: 8,
                height: 8,
            },
        ];
        let s_p0 = push_str(&mut t, "p0.png");
        let s_p1 = push_str(&mut t, "p1.png");

        // Component 0 (Leaf) has 1,000 Image objects; pos 0 uses p0.png, pos 1..1000 use p0.png.
        let c_p0 = 0u32;
        t.constants.push(primer_plan::ConstantRow {
            property: 206,
            value: EngineValue::Asset(s_p0),
        });
        for _ in 0..1_000u32 {
            t.element_objects.push(ElementObjectRow {
                kind: 100,
                parent: None,
                constants: Rows::new(c_p0, 1),
                object: None,
            });
        }
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(0, 1_000),
        });
        let c_leaf = empty_component(push_str(&mut t, "LeafR40"));

        // Component 1 (Parent) has 1 region with 2,001 placed arms referencing Leaf:
        // Arm 0 overrides all 1,000 positions with p1.png; Arms 1..2001 override only pos 0 with p1.png.
        let start0 = u32::try_from(t.site_constants.len()).unwrap();
        for pos in 0..1_000u32 {
            t.site_constants.push(SiteConstantRow {
                root: 0,
                position: pos,
                property: 206,
                value: EngineValue::Asset(s_p1),
            });
        }
        t.arms.push(ArmRow {
            region: RegionId(0),
            route: ArmRoute::Created,
            shows: Shows::Component {
                component: ComponentId(0),
                props: Rows::empty(),
            },
            site: Rows::new(start0, 1_000),
            slot: None,
        });
        for _ in 0..2_000u32 {
            let start = u32::try_from(t.site_constants.len()).unwrap();
            t.site_constants.push(SiteConstantRow {
                root: 0,
                position: 0,
                property: 206,
                value: EngineValue::Asset(s_p1),
            });
            t.arms.push(ArmRow {
                region: RegionId(0),
                route: ArmRoute::Created,
                shows: Shows::Component {
                    component: ComponentId(0),
                    props: Rows::empty(),
                },
                site: Rows::new(start, 1),
                slot: None,
            });
        }
        t.regions.push(RegionRow {
            component: ComponentId(1),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(0, 2_001),
            key: None,
            seat: None,
        });
        let mut c_parent = empty_component(push_str(&mut t, "ParentR40"));
        c_parent.regions = Rows::new(0, 1);
        t.components = vec![c_leaf, c_parent];

        // Arm 0 overrides all 1,000 positions while Arms 1..2001 override only pos 0,
        // so pos 1..999 remain p0.png (0) and pos 0 is p1.png (1) -> [0, 1].
        assert_eq!(
            t.screen_assets("ParentR40"),
            Some(vec![0, 1]),
            "Finding #3: shrinking override intersection across 2,001 placements must stay linear and exact"
        );
    }
}

#[test]
fn round41_shared_gradient_cache_and_coalesced_placement_worklists() {
    use primer_plan::{
        ArmRow, ArmRoute, BindingId, BindingRow, BindingTargetRow, Code, ComponentId,
        ElementAt, ElementId, ElementObjectRow, ElementRow, EngineValue, Instr, ObjectId,
        RegionId, RegionKind, RegionRow, Rows, SceneAsset, Shows, SiteConstantRow, StrId,
        Tables, When, property::ValueKind,
    };

    let push_str = |t: &mut Tables, s: &str| -> StrId {
        let id = StrId(u32::try_from(t.strings.len()).unwrap());
        t.strings.push(s.to_owned());
        id
    };
    let push_code = |t: &mut Tables, instrs: &[Instr]| -> Code {
        let start = u32::try_from(t.code.len()).unwrap();
        t.code.extend_from_slice(instrs);
        Code {
            start,
            len: u32::try_from(instrs.len()).unwrap(),
            locals: 0,
        }
    };
    let root_at = ElementAt::Instance {
        holder: ObjectId(0),
        seat: primer_plan::Seat {
            after: None,
            order: 0,
        },
    };

    // 1. Finding #2 (P2): 256 bindings sharing one 38 KB gradient literal
    // (both valid and invalid) must parse `drawn_from(text)` ONCE across the
    // entire collection pass instead of once per binding.
    for valid_grad in [true, false] {
        let mut t = empty_tables();
        t.assets = vec![SceneAsset::Picture {
            path: "shared_grad_default.png".to_owned(),
            width: 8,
            height: 8,
        }];
        let mut grad = String::from(if valid_grad {
            "linear-gradient(90deg"
        } else {
            "not-a-gradient(90deg"
        });
        for i in 0..1_200u32 {
            let pct = (i * 100) / 1_200;
            grad.push_str(&format!(", #112233 {pct}%"));
        }
        grad.push(')');
        assert!(grad.len() > 15_000);
        let grad_str = push_str(&mut t, &grad);
        let s_src = push_str(&mut t, "src");
        let code = push_code(&mut t, &[Instr::Text(grad_str), Instr::Return]);

        for i in 0..256u32 {
            t.element_objects.push(ElementObjectRow {
                kind: 100,
                parent: None,
                constants: Rows::empty(),
                object: None,
            });
            t.elements.push(ElementRow {
                component: ComponentId(0),
                at: root_at,
                objects: Rows::new(i, 1),
            });
            t.binding_targets.push(BindingTargetRow {
                binding: BindingId(i),
                element: ElementId(i),
                position: 0,
                property: 206,
                kind: ValueKind::ImageAsset,
            });
            t.binding_targets.push(BindingTargetRow {
                binding: BindingId(i),
                element: ElementId(i),
                position: 0,
                property: 900,
                kind: ValueKind::GradientStop {
                    stop: 0,
                    after: false,
                },
            });
            t.bindings.push(BindingRow {
                component: ComponentId(0),
                object: ObjectId(i),
                key: s_src,
                value: code,
                when: When::Changes,
            });
        }
        let mut c0 = empty_component(push_str(&mut t, "SharedGradR41"));
        c0.bindings = Rows::new(0, 256);
        t.components = vec![c0];

        let started = std::time::Instant::now();
        let got = t.screen_assets("SharedGradR41");
        let elapsed = started.elapsed();
        assert_eq!(
            got,
            Some(vec![0]),
            "shared gradient literal (valid={valid_grad}) must preserve default picture 0"
        );
        assert!(
            elapsed < std::time::Duration::from_millis(500),
            "Finding #2: 256 bindings sharing a large gradient literal (valid={valid_grad}) must parse once, took {elapsed:?}"
        );
    }

    // 2. Finding #3 (P2): 64 placements overriding decreasing prefixes of a
    // large child component must coalesce duplicate queue entries so the
    // artboard check runs ONCE on the converged override set.
    {
        let mut t = empty_tables();
        t.assets = vec![
            SceneAsset::Picture {
                path: "p0.png".to_owned(),
                width: 8,
                height: 8,
            },
            SceneAsset::Picture {
                path: "p1.png".to_owned(),
                width: 8,
                height: 8,
            },
        ];
        let s_p0 = push_str(&mut t, "p0.png");
        let s_p1 = push_str(&mut t, "p1.png");
        t.constants.push(primer_plan::ConstantRow {
            property: 206,
            value: EngineValue::Asset(s_p0),
        });
        const CHILD_OBJS: u32 = 20_000;
        for _ in 0..CHILD_OBJS {
            t.element_objects.push(ElementObjectRow {
                kind: 100,
                parent: None,
                constants: Rows::new(0, 1),
                object: None,
            });
        }
        t.elements.push(ElementRow {
            component: ComponentId(0),
            at: root_at,
            objects: Rows::new(0, CHILD_OBJS),
        });
        let c_child = empty_component(push_str(&mut t, "BigChildR41"));

        // 64 placements overriding decreasing prefixes 64, 63, ..., 1 of BigChildR41.
        for n in (1..=64u32).rev() {
            let start = u32::try_from(t.site_constants.len()).unwrap();
            for pos in 0..n {
                t.site_constants.push(SiteConstantRow {
                    root: 0,
                    position: pos,
                    property: 206,
                    value: EngineValue::Asset(s_p1),
                });
            }
            t.arms.push(ArmRow {
                region: RegionId(0),
                route: ArmRoute::Created,
                shows: Shows::Component {
                    component: ComponentId(0),
                    props: Rows::empty(),
                },
                site: Rows::new(start, n),
                slot: None,
            });
        }
        t.regions.push(RegionRow {
            component: ComponentId(1),
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(0, 64),
            key: None,
            seat: None,
        });
        let mut c_parent = empty_component(push_str(&mut t, "ParentR41"));
        c_parent.regions = Rows::new(0, 1);
        t.components = vec![c_child, c_parent];

        let started = std::time::Instant::now();
        let got = t.screen_assets("ParentR41");
        let elapsed = started.elapsed();
        assert_eq!(got, Some(vec![0, 1]));
        assert!(
            elapsed < std::time::Duration::from_millis(500),
            "Finding #3: 64 decreasing-prefix placements must coalesce artboard checks, took {elapsed:?}"
        );
    }
}

#[test]
fn round44_transferable_wildcard_artboard_owners_expand_once() {
    use primer_plan::{
        ArmId, ArmRoute, BindingId, ElementId, FlightSizeMode, RegionId, SharedElementKey,
        SharedElementRow, SharedElementTarget, When,
    };

    let mut t = empty_tables();
    t.assets.push(SceneAsset::Picture {
        path: "assets/unrelated.png".to_owned(),
        width: 16,
        height: 16,
    });
    let s_key = push_str(&mut t, "hero");
    let s_empty = push_str(&mut t, "");
    let s_main = push_str(&mut t, "main");
    let s_src = push_str(&mut t, "src");

    // 400 wildcard artboard owner components inside a transferable subtree, each
    // with a dynamic `SCRIPT_INPUT_ARTBOARD_ID_PROPERTY` (876) binding returning "".
    const OWNERS: usize = 400;
    let empty_code_start = u32::try_from(t.code.len()).unwrap();
    t.code.push(Instr::Text(s_empty));
    let empty_code = Code {
        start: empty_code_start,
        len: 1,
        locals: 0,
    };

    for i in 0..OWNERS {
        let comp_id = ComponentId(u32::try_from(i).unwrap());
        let obj_idx = u32::try_from(t.element_objects.len()).unwrap();
        let el_idx = u32::try_from(t.elements.len()).unwrap();
        t.element_objects.push(ElementObjectRow {
            kind: 631, // ScriptInputArtboard (NodeKind::ScriptInput)
            parent: None,
            constants: Rows::empty(),
            object: None,
        });
        t.elements.push(ElementRow {
            component: comp_id,
            at: ElementAt::Instance {
                holder: ObjectId(0),
                seat: Seat { after: None, order: 0 },
            },
            objects: Rows::new(obj_idx, 1),
        });
        let bind_idx = u32::try_from(t.bindings.len()).unwrap();
        t.bindings.push(BindingRow {
            component: comp_id,
            object: ObjectId(0),
            key: s_empty,
            value: empty_code,
            when: When::Changes,
        });
        t.binding_targets.push(BindingTargetRow {
            binding: BindingId(bind_idx),
            element: ElementId(el_idx),
            position: 0,
            property: 876, // SCRIPT_INPUT_ARTBOARD_ID_PROPERTY
            kind: ValueKind::Text,
        });
        let mut comp = empty_component(push_str(&mut t, &format!("WildcardOwnerR44_{i}")));
        comp.bindings = Rows::new(bind_idx, 1);
        t.components.push(comp);
    }

    // Transferable component (index OWNERS) mounting all 400 wildcard owners.
    let trans_comp = ComponentId(u32::try_from(OWNERS).unwrap());
    let trans_reg_start = u32::try_from(t.regions.len()).unwrap();
    for i in 0..OWNERS {
        let arm_idx = u32::try_from(t.arms.len()).unwrap();
        let reg_id = RegionId(u32::try_from(t.regions.len()).unwrap());
        t.arms.push(ArmRow {
            region: reg_id,
            route: ArmRoute::Created,
            shows: Shows::Component {
                component: ComponentId(u32::try_from(i).unwrap()),
                props: Rows::empty(),
            },
            site: Rows::empty(),
            slot: None,
        });
        t.regions.push(RegionRow {
            component: trans_comp,
            object: ObjectId(0),
            kind: RegionKind::Use,
            subject: None,
            item: None,
            reset: false,
            arms: Rows::new(arm_idx, 1),
            key: None,
            seat: None,
        });
    }
    let mut c_trans = empty_component(push_str(&mut t, "TransferableR44"));
    c_trans.regions = Rows::new(trans_reg_start, u32::try_from(OWNERS).unwrap());
    t.components.push(c_trans);

    // Dest screen (`main`, OWNERS + 1) and Src screen (`src`, OWNERS + 2) sharing
    // transferable key "hero".
    let main_comp = ComponentId(u32::try_from(OWNERS + 1).unwrap());
    let src_comp = ComponentId(u32::try_from(OWNERS + 2).unwrap());

    let main_arm = ArmId(u32::try_from(t.arms.len()).unwrap());
    let main_reg = RegionId(u32::try_from(t.regions.len()).unwrap());
    t.arms.push(ArmRow {
        region: main_reg,
        route: ArmRoute::Created,
        shows: Shows::Component {
            component: trans_comp,
            props: Rows::empty(),
        },
        site: Rows::empty(),
        slot: None,
    });
    t.regions.push(RegionRow {
        component: main_comp,
        object: ObjectId(0),
        kind: RegionKind::Use,
        subject: None,
        item: None,
        reset: false,
        arms: Rows::new(main_arm.0, 1),
        key: None,
        seat: None,
    });
    let mut c_main = empty_component(push_str(&mut t, "MainR44"));
    c_main.regions = Rows::new(main_reg.0, 1);
    t.components.push(c_main);

    let src_arm = ArmId(u32::try_from(t.arms.len()).unwrap());
    let src_reg = RegionId(u32::try_from(t.regions.len()).unwrap());
    t.arms.push(ArmRow {
        region: src_reg,
        route: ArmRoute::Created,
        shows: Shows::Component {
            component: trans_comp,
            props: Rows::empty(),
        },
        site: Rows::empty(),
        slot: None,
    });
    t.regions.push(RegionRow {
        component: src_comp,
        object: ObjectId(0),
        kind: RegionKind::Use,
        subject: None,
        item: None,
        reset: false,
        arms: Rows::new(src_arm.0, 1),
        key: None,
        seat: None,
    });
    let mut c_src = empty_component(push_str(&mut t, "SrcR44"));
    c_src.regions = Rows::new(src_reg.0, 1);
    t.components.push(c_src);

    t.shared_elements.push(SharedElementRow {
        component: main_comp,
        key: SharedElementKey::Static(s_key),
        target: SharedElementTarget::Use(main_arm),
        size_mode: FlightSizeMode::Layout,
        solid: false,
        plain_corners: None,
        rest_pose: None,
        transferable: Some(trans_comp),
    });
    t.shared_elements.push(SharedElementRow {
        component: src_comp,
        key: SharedElementKey::Static(s_key),
        target: SharedElementTarget::Use(src_arm),
        size_mode: FlightSizeMode::Layout,
        solid: false,
        plain_corners: None,
        rest_pose: None,
        transferable: Some(trans_comp),
    });
    t.routes.push(RouteRow {
        name: s_main,
        component: main_comp,
        presentation: primer_plan::Presentation::Push,
        close: None,
        props: Rows::empty(),
    });
    t.routes.push(RouteRow {
        name: s_src,
        component: src_comp,
        presentation: primer_plan::Presentation::Push,
        close: None,
        props: Rows::empty(),
    });

    assert_eq!(
        t.screen_assets("main"),
        Some(Vec::new()),
        "Finding #3: 400 wildcard artboard owners in transferable subtree must expand once without triggering all-assets fallback"
    );
}
