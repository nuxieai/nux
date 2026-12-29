//! A plan's bytes: tables encode, decode to the same tables, and encode
//! again to the same bytes; a plan built here and loaded, sent through its
//! bytes and loaded again, is the same plan with the same name. The
//! checked-in vectors in `tests/vectors/` decode with nothing but this
//! crate, to the plans built here, and load.
//!
//! With `NUXIE_PLAN_WRITE_VECTORS=1` the vector test prints every vector,
//! made again from the plans here, as a line `vector <name> <hex>`, and
//! writes it into the folder it runs beside before checking as usual.
//! `src/bytes/README.md` has the commands that turn the printed lines into
//! the files when the build pool ran the test on another machine.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::path::PathBuf;

use primer_plan::bytes::{PLAN_MAGIC, PREFIX_LEN};
use primer_plan::{
    ActionId, ActionRow, AnsweredBy, Answers, ArgumentRow, ArmPropFill, ArmPropRow, ArmRow, BindingRow, Builder, BytesError,
    Code, ComponentActionRow, ComponentId, ComponentRow, DataId, DeriveId, DeriveRow, Detent, DetentRow, Does,
    EngineEventRow, EntryRow, EntrySurface, EnumValueRow, EnvField, EventArgumentRow, ExitRow, ExternRow, FactCall, FactId, FactRef, FactRow,
    FeatureRow, FieldId, FieldRow, Fill, Format, RuleKind, RuleRow, Frequency, HandedRow, HandlerRow, Header, Home, InputRow, Instr, Mode, MutationId,
    MutationRow, Number, ObjectArmRow, ObjectId, On, OwnSlotRow, PLAN_FORMAT_VERSION, PathParamRow, Place, Plan, PlanGoal, PlanKind, PreparedRow,
    Presentation, PropRow, PropType, Provides, ReadId, ReadRetry, ReadRow, RefreshRow, RegionKind, RegionRow, ResourceId, ResourceRow,
    RouteId, RoutePropRow, RouteRow, RouteSurface, Router, RouterOp, Rows, Schedule, Shows, SlotFill, SlotId, SlotRow, StackPropRow, StackRouteId,
    StackRouteRow, StrId, Swipe, SwipeControlRow, SwipeDisabled, SwipeSideRow, IslandRow, Tables, TaskRow, TaskSchedule, TypeId,
    TypeKind, Value, VariantFieldRow, VariantId, VariantRow, When, WriteRow, decode_plan, encode_plan,
};
use primer_plan::{Detent as D, EntryId, ExternId, HandlerId, RegionId, TaskId};
use primer_plan::property::{Keywords, Measure, ValueKind};
use primer_plan::{
    ArmRoute, BindingId, BindingTargetRow, ConstantRow, ElementAt, ElementId, ElementObjectRow, ElementRow, EngineValue, MadeObject,
    MadeTarget, Seat,
};

fn code(start: u32, len: u32, locals: u16) -> Code {
    Code { start, len, locals }
}

fn number(value: f64) -> Value {
    Value::Number(Number::new(value).expect("finite"))
}

/// Every instruction, every case of every enum an instruction carries.
fn every_instruction() -> Vec<Instr> {
    let mut code = vec![
        Instr::Number(-0.0),
        Instr::Number(f64::MAX),
        Instr::Bool(true),
        Instr::Text(StrId(1)),
        Instr::None,
        Instr::Duration(-1_500),
        Instr::Moment(1_767_225_600_000),
        Instr::Const(DataId(2)),
        Instr::Some,
        Instr::Record(5),
        Instr::List(6),
        Instr::Slot(SlotId(7)),
        Instr::Derive(DeriveId(8)),
        Instr::Mutation(MutationId(9)),
        Instr::MutationPending(MutationId(10)),
        Instr::MutationFailed(MutationId(11)),
        Instr::MutationFailure { mutation: MutationId(12), ty: TypeId(13) },
        Instr::ReadValue(ReadId(14)),
        Instr::ReadPending(ReadId(15)),
        Instr::ReadFailed(ReadId(16)),
        Instr::ReadFailure { read: ReadId(17), ty: TypeId(18) },
        Instr::ReadCurrent(ReadId(19)),
        Instr::Param(20),
        Instr::Own(21),
        Instr::Prop(22),
        Instr::Local(23),
        Instr::SetLocal(24),
        Instr::Field(25),
        Instr::Item,
        Instr::Valid(TypeId(54)),
        Instr::Problem(FieldId(55)),
        Instr::Add,
        Instr::Subtract,
        Instr::Multiply,
        Instr::Divide,
        Instr::Remainder,
        Instr::Negate,
        Instr::Equal,
        Instr::NotEqual,
        Instr::Less,
        Instr::LessOrEqual,
        Instr::Greater,
        Instr::GreaterOrEqual,
        Instr::Not,
        Instr::Concat,
        Instr::Jump(26),
        Instr::JumpIfFalse(27),
        Instr::JumpIfNone(28),
        Instr::Unwrap,
        Instr::Return,
        Instr::Map { item: 29, len: 30 },
        Instr::Filter { item: 31, len: 32 },
        Instr::EndRegion,
        Instr::Call(2),
        Instr::Call(u16::MAX),
        Instr::StoreSlot(SlotId(33)),
        Instr::StoreOwn(34),
        Instr::Go { route: RouteId(35), replace: true },
        Instr::Go { route: RouteId(36), replace: false },
        Instr::Back,
        Instr::Dismiss,
        Instr::Exit,
        Instr::Answer,
        Instr::Send(ExternId(37)),
        Instr::SendInto { ext: ExternId(38), mutation: MutationId(39) },
        Instr::ClearMutation(MutationId(40)),
        Instr::Refresh(ReadId(41)),
        Instr::CallProp(42),
        Instr::Fire { object: ObjectId(43), trigger: StrId(44) },
        Instr::Haptic { has_intensity: false },
        Instr::Haptic { has_intensity: true },
        Instr::Now,
        Instr::AppOpen,
        Instr::Clear,
        Instr::Resource(ResourceId(45)),
        Instr::ResourceState { resource: ResourceId(46), ty: TypeId(47) },
        Instr::Fact(FactId(48)),
        Instr::Since,
        Instr::SinceFact(FactRef::AppOpen),
        Instr::SinceFact(FactRef::Clear),
        Instr::SinceFact(FactRef::Host(FactId(49))),
        Instr::SinceFact(FactRef::Derive(DeriveId(50))),
    ];
    code.extend(
        [
            RouterOp::New,
            RouterOp::Path { route: StackRouteId(51), count: 52 },
            RouterOp::Push,
            RouterOp::Back,
            RouterOp::Empty,
            RouterOp::Replace,
            RouterOp::Go,
            RouterOp::Open,
            RouterOp::Top,
            RouterOp::Depth,
            RouterOp::EntryId,
            RouterOp::EntryRoute,
            RouterOp::EntryParam(53),
            RouterOp::EntryPresented,
            RouterOp::Query(StrId(54)),
        ]
        .map(Instr::Router),
    );
    code.extend(EnvField::ALL.map(Instr::Env));
    code
}

/// Every value kind, with each of its words and a face.
fn every_value_kind() -> Vec<ValueKind> {
    vec![
        ValueKind::Number,
        ValueKind::Size,
        ValueKind::Fraction,
        ValueKind::Unsigned,
        ValueKind::Bool,
        ValueKind::Color,
        ValueKind::Faded,
        ValueKind::Text,
        ValueKind::TextRole,
        ValueKind::Role,
        ValueKind::Enablable,
        ValueKind::CheckState,
        ValueKind::FocusFlags,
        ValueKind::PlatformOpacity,
        ValueKind::PlatformDisplay,
        ValueKind::Weight,
        ValueKind::LineHeight,
        ValueKind::Share,
        ValueKind::SizeKind,
        ValueKind::BasisKind,
        ValueKind::FlexShrink,
        ValueKind::FlexBasisLength,
        ValueKind::LimitKind,
        ValueKind::InsetKind,
        ValueKind::Points(Measure { side: 3, floor: true }),
        ValueKind::Percent(Measure { side: 0, floor: false }),
        ValueKind::Keyword(Keywords::Direction),
        ValueKind::Keyword(Keywords::Justify),
        ValueKind::Keyword(Keywords::Align),
        ValueKind::Keyword(Keywords::AlignSelf),
        ValueKind::Keyword(Keywords::TextAlign),
        ValueKind::Keyword(Keywords::Visibility),
        ValueKind::Keyword(Keywords::BorderStyle),
        ValueKind::Keyword(Keywords::Overflow),
        ValueKind::Keyword(Keywords::TextDecoration),
        ValueKind::Keyword(Keywords::TextOverflow),
        ValueKind::Keyword(Keywords::WhiteSpaceWrap),
        ValueKind::Keyword(Keywords::WhiteSpace),
        ValueKind::Keyword(Keywords::TextTransform),
        ValueKind::Face(7),
        ValueKind::GradientStop { stop: 3, after: true },
        ValueKind::Shadow(primer_plan::property::ShadowPart::Color),
        ValueKind::Shadow(primer_plan::property::ShadowPart::OffsetX),
        ValueKind::Shadow(primer_plan::property::ShadowPart::OffsetY),
        ValueKind::Shadow(primer_plan::property::ShadowPart::Blur),
        ValueKind::Shadow(primer_plan::property::ShadowPart::Spread),
        ValueKind::Filter(primer_plan::property::FilterPart::Blur),
        ValueKind::Filter(primer_plan::property::FilterPart::DropShadowColor),
        ValueKind::Filter(primer_plan::property::FilterPart::BackdropBlur),
        ValueKind::Filter(primer_plan::property::FilterPart::BackdropSaturate),
    ]
}

/// Tables that hold every table, every case of every enum a row holds,
/// every instruction and every case of a value. They are not a plan that
/// loads: the form carries any tables.
fn every_case() -> Tables {
    let mut b = Builder::new("app ✓", "every case", 9);
    b.needs_server(true);
    let mut t = b.finish();
    t.header.level = 3;
    t.types = vec![
        TypeKind::Number,
        TypeKind::Boolean,
        TypeKind::Text,
        TypeKind::Duration,
        TypeKind::Moment,
        TypeKind::Enum { values: Rows::new(0, 2) },
        TypeKind::Shape { fields: Rows::new(1, 3), label: Some(StrId(0)) },
        TypeKind::List(TypeId(1)),
        TypeKind::Optional(TypeId(2)),
        TypeKind::Map { key: TypeId(5), value: TypeId(0) },
        TypeKind::TaggedEnum { variants: Rows::new(0, 2) },
    ];
    t.fields = vec![FieldRow { shape: TypeId(6), name: StrId(0), ty: TypeId(0), label: Some(StrId(1)) }];
    t.rules = [
        RuleKind::Required,
        RuleKind::Format(Format::Email),
        RuleKind::Format(Format::Url),
        RuleKind::Format(Format::Tel),
        RuleKind::Least(-0.0),
        RuleKind::Most(f64::MAX),
    ]
    .into_iter()
    .enumerate()
    .map(|(n, kind)| RuleRow { field: FieldId(n as u32), kind })
    .collect();
    t.enum_values = vec![EnumValueRow { of: TypeId(5), name: StrId(1) }];
    t.variants = vec![
        VariantRow { enum_ty: TypeId(10), name: StrId(0), fields: Rows::new(0, 0) },
        VariantRow { enum_ty: TypeId(10), name: StrId(1), fields: Rows::new(0, 1) },
    ];
    t.variant_fields = vec![VariantFieldRow { variant: VariantId(1), name: StrId(0), ty: TypeId(2) }];
    t.features = vec![FeatureRow { name: StrId(1) }];
    t.slots = vec![
        SlotRow { name: StrId(0), ty: TypeId(1), start: code(0, 2, 1), in_record: true, saved: false, persist: false },
        SlotRow { name: StrId(1), ty: TypeId(2), start: code(2, 1, 0), in_record: false, saved: true, persist: true },
    ];
    t.derives = vec![DeriveRow { name: StrId(0), ty: TypeId(1), body: code(3, 4, 5), fact: true }];
    t.actions = [Home::Client, Home::Server, Home::Either]
        .into_iter()
        .enumerate()
        .map(|(n, home)| ActionRow { name: StrId(n as u32), params: TypeId(6), writes: Rows::new(0, 1), body: code(1, 2, 3), home })
        .collect();
    t.writes = vec![WriteRow { action: ActionId(0), slot: SlotId(1) }];
    t.components = vec![ComponentRow {
        name: StrId(0),
        props: Rows::new(0, 2),
        slots: Rows::new(1, 1),
        actions: Rows::new(2, 3),
        bindings: Rows::new(4, 5),
        regions: Rows::new(6, 7),
        inputs: Rows::new(8, 9),
        engine_events: Rows::new(10, 11),
        objects: 12,
        root: ObjectId(13),
        canvas: 0xff12_3456,
        system_bars: primer_plan::ComponentSystemBars {
            status_bar: primer_plan::StatusBarAppearance::LightContent,
            home_bar: primer_plan::HomeBarAppearance::AutoHide,
            root_color_scheme: primer_plan::RootColorScheme::Dark,
            root_backdrop_light: 0xff11_1827,
            root_backdrop_dark: 0xff05_060a,
        },
    }];
    t.props = vec![
        PropRow { component: ComponentId(0), name: StrId(0), ty: PropType::Value(TypeId(1)) },
        PropRow { component: ComponentId(0), name: StrId(1), ty: PropType::Action(TypeId(6)) },
    ];
    t.component_slots = vec![OwnSlotRow { component: ComponentId(0), name: StrId(1), ty: TypeId(0), start: code(5, 6, 7) }];
    t.component_actions = vec![ComponentActionRow { component: ComponentId(0), name: StrId(0), params: TypeId(6), body: code(8, 9, 10) }];
    t.bindings = [When::Changes, When::EveryFrame]
        .into_iter()
        .map(|when| BindingRow { component: ComponentId(0), object: ObjectId(1), key: StrId(2), value: code(1, 1, 0), when })
        .collect();
    t.regions = [RegionKind::If, RegionKind::Hidden, RegionKind::Match, RegionKind::For, RegionKind::Use]
        .into_iter()
        .map(|kind| RegionRow {
            component: ComponentId(0),
            kind,
            subject: (kind != RegionKind::Use).then(|| code(1, 2, 0)),
            key: (kind == RegionKind::For).then(|| code(3, 4, 1)),
            item: (kind == RegionKind::For).then_some(TypeId(2)),
            object: ObjectId(5),
            reset: kind.resets(),
            arms: Rows::new(0, 2),
            seat: match kind {
                RegionKind::If => Some(Seat { after: Some(ObjectId(2)), order: 3 }),
                RegionKind::Match => Some(Seat { after: None, order: u32::MAX }),
                _ => None,
            },
        })
        .collect();
    t.arms = vec![
        ArmRow { region: RegionId(0), route: ArmRoute::Created, shows: Shows::Object(ObjectId(3)), site: Rows::empty(), slot: None },
        ArmRow {
            region: RegionId(1),
            route: ArmRoute::File,
            shows: Shows::Component { component: ComponentId(0), props: Rows::new(0, 2) },
            site: Rows::new(0, 2),
            slot: Some(SlotFill { component: ComponentId(1), props: Rows::new(2, 1) }),
        },
    ];
    t.object_arms = vec![
        ObjectArmRow { component: ComponentId(0), object: ObjectId(3), arm: primer_plan::ArmId(0) },
        ObjectArmRow { component: ComponentId(1), object: ObjectId(7), arm: primer_plan::ArmId(9) },
    ];
    t.elements = vec![
        ElementRow { component: ComponentId(0), at: ElementAt::Arm(primer_plan::ArmId(0)), objects: Rows::new(0, 2) },
        ElementRow {
            component: ComponentId(0),
            at: ElementAt::Instance { holder: ObjectId(4), seat: Seat { after: Some(ObjectId(5)), order: 1 } },
            objects: Rows::new(2, 1),
        },
        ElementRow { component: ComponentId(0), at: ElementAt::Under { element: ElementId(1), position: 0 }, objects: Rows::new(3, 1) },
    ];
    t.element_objects = vec![
        ElementObjectRow { kind: 1, parent: None, constants: Rows::new(0, 4), object: Some(ObjectId(3)) },
        ElementObjectRow { kind: u16::MAX, parent: Some(0), constants: Rows::new(4, 4), object: None },
    ];
    t.constants = vec![
        EngineValue::Number(-0.0),
        EngineValue::Number(f32::MAX),
        EngineValue::Unsigned(u32::MAX),
        EngineValue::Bool(true),
        EngineValue::Color(0x8000_00ff),
        EngineValue::Text(StrId(0)),
        EngineValue::Bytes(vec![0, 0xff, 7]),
        EngineValue::Object(1),
        EngineValue::Asset(StrId(1)),
    ]
    .into_iter()
    .enumerate()
    .map(|(n, value)| ConstantRow { property: n as u16, value })
    .collect();
    t.binding_targets = every_value_kind()
        .into_iter()
        .enumerate()
        .map(|(n, kind)| BindingTargetRow { binding: BindingId(1), element: ElementId(0), position: n as u32, property: 268, kind })
        .collect();
    t.site_constants = vec![
        primer_plan::SiteConstantRow { root: 0, position: 1, property: 4, value: EngineValue::Number(120.0) },
        primer_plan::SiteConstantRow { root: 1, position: 0, property: 9, value: EngineValue::Bool(true) },
    ];
    t.site_targets = vec![
        primer_plan::SiteTargetRow { binding: BindingId(1), arm: primer_plan::ArmId(1), root: 0, position: 1, property: 12, kind: ValueKind::Size },
    ];
    t.faces = vec![primer_plan::FaceRow { slots: Rows::new(0, 2) }];
    t.face_slots = vec![
        primer_plan::FaceSlotRow { weights: (400.0, 400.0), italic: false, asset: StrId(0) },
        primer_plan::FaceSlotRow { weights: (700.0, 700.0), italic: true, asset: StrId(1) },
    ];
    t.arm_props = vec![
        ArmPropRow { arm: primer_plan::ArmId(1), fill: ArmPropFill::Value(code(2, 3, 4)) },
        ArmPropRow { arm: primer_plan::ArmId(1), fill: ArmPropFill::Action { does: Does::Action(5), values: Rows::new(0, 1) } },
        ArmPropRow { arm: primer_plan::ArmId(1), fill: ArmPropFill::Action { does: Does::Prop(6), values: Rows::new(1, 0) } },
    ];
    t.handed = vec![HandedRow { fill: primer_plan::ArmPropId(1), body: code(7, 8, 9) }];
    t.inputs = vec![InputRow { component: ComponentId(0), object: ObjectId(1), input: StrId(2), ty: TypeId(3), value: code(4, 5, 6) }];
    t.motions = vec![primer_plan::MotionRow {
        component: ComponentId(0),
        arm: None,
        parts: Rows::new(0, 1),
        definition: 0,
        targets: Rows::empty(),
        inputs: Rows::empty(),
        triggers: Rows::new(0, 1),
        has_events: true,
    }];
    t.motion_parts = vec![primer_plan::MotionPartRow {
        kind: 53,
        constants: Rows::empty(),
    }];
    t.motion_triggers = vec![primer_plan::MotionTriggerRow {
        object: ObjectId(0),
        trigger: StrId(1),
        part: 0,
    }];
    t.engine_events = vec![EngineEventRow {
        component: ComponentId(0),
        object: ObjectId(1),
        event: StrId(2),
        values: TypeId(6),
        does: Does::Prop(1),
        arguments: Rows::new(0, 1),
    }];
    t.event_arguments = vec![EventArgumentRow { event: primer_plan::EngineEventId(0), body: code(1, 2, 3) }];
    t.routes = Presentation::ALL
        .into_iter()
        .enumerate()
        .map(|(n, presentation)| RouteRow {
            name: StrId(n as u32),
            component: ComponentId(0),
            presentation,
            close: (n % 2 == 0).then_some(ActionId(1)),
            props: Rows::new(0, 2),
        })
        .collect();
    t.route_props = vec![
        RoutePropRow { route: RouteId(0), fill: Fill::Value(code(1, 2, 3)) },
        RoutePropRow { route: RouteId(0), fill: Fill::Action { action: ActionId(2), leading: Rows::new(0, 2) } },
    ];
    t.router = Some(Router {
        slot: SlotId(1),
        location: Some(TypeId(6)),
        notfound: Some(StackRouteId(2)),
        navigate: Some(EntryId(0)),
    });
    // Each swipe once, and a row nested under none and one nested under a
    // row, filling its one parameter with its own.
    t.stack_routes = [
        (Swipe::Unsaid, None, vec![], RouteSurface::Default),
        (Swipe::None, Some(StackRouteId(0)), vec![0], RouteSurface::Default),
        (
            Swipe::Control {
                id: StrId(2),
                mode: primer_plan::SwipeMode::EdgeLeft,
            },
            None,
            vec![],
            RouteSurface::Web,
        ),
    ]
    .into_iter()
    .map(|(swipe, parent, fills, surface)| StackRouteRow {
            name: StrId(0),
            path: StrId(1),
            params: Rows::new(0, 1),
            component: ComponentId(0),
            presentation: Presentation::Sheet,
            detents: Rows::new(0, 5),
            swipe,
            props: Rows::new(0, 2),
            parent,
            fills,
            presentationend: parent.map(|_| ActionId(0)),
            timing: parent.map(|_| primer_plan::PresentationTiming {
                enter: primer_plan::TimingHalf {
                    duration_ms: 380,
                    curve: primer_plan::TimingCurve::SpringBounce {
                        duration_ms: 380,
                        bounce: 0.25,
                    },
                },
                exit: primer_plan::TimingHalf {
                    duration_ms: 260,
                    curve: primer_plan::TimingCurve::CubicBezier([0.4, 0.0, 1.0, 1.0]),
                },
            }),
            surface,
        })
        .collect();
    t.path_params = vec![PathParamRow { route: StackRouteId(0), name: StrId(1) }];
    t.detents = [D::Medium, D::Large, Detent::Points(320.5), Detent::Percent(-0.0), D::FitContent]
        .into_iter()
        .map(|detent| DetentRow { route: StackRouteId(0), detent })
        .collect();
    t.stack_props = vec![
        StackPropRow { route: StackRouteId(1), fill: Fill::Value(code(0, 1, 2)) },
        StackPropRow { route: StackRouteId(1), fill: Fill::Action { action: ActionId(0), leading: Rows::new(1, 1) } },
    ];
    t.swipe_controls = [SwipeDisabled::Never, SwipeDisabled::Always, SwipeDisabled::Bound(primer_plan::BindingId(1))]
        .into_iter()
        .map(|disabled| SwipeControlRow {
            component: ComponentId(0),
            id: StrId(2),
            object: ObjectId(3),
            handler: HandlerId(0),
            sides: Rows::new(0, 1),
            disabled,
        })
        .collect();
    t.swipe_sides = vec![SwipeSideRow { control: primer_plan::SwipeControlId(0), region: RegionId(0), arm: 1 }];
    t.islands = vec![
        IslandRow {
            component: ComponentId(0),
            object: ObjectId(2),
            control_kind: IslandRow::CONTROL_INPUT,
            appearance: IslandRow::APPEARANCE_PLATFORM,
            input_kind: 6,
            maxlength: 16383,
            autofocus: true,
            autocomplete: 1,
            return_key: 1,
        },
        IslandRow {
            component: ComponentId(0),
            object: ObjectId(3),
            control_kind: IslandRow::CONTROL_TOGGLE,
            appearance: IslandRow::APPEARANCE_CUSTOM,
            input_kind: 0,
            maxlength: 0,
            autofocus: false,
            autocomplete: 0,
            return_key: 0,
        },
    ];
    t.handlers = vec![HandlerRow {
        component: ComponentId(0),
        object: ObjectId(3),
        event: StrId(0),
        values: TypeId(6),
        does: Does::Action(0),
        arguments: Rows::new(0, 1),
    }];
    t.arguments = vec![ArgumentRow { handler: HandlerId(0), body: code(9, 8, 7) }];
    let ons = [On::Event(StrId(0)), On::Becomes(FactId(0)), On::BecomesNot(FactId(1)), On::Api, On::Rest(None), On::Rest(Some(TaskId(1)))];
    let frequencies = [Frequency::Always, Frequency::Once, Frequency::Every(86_400_000)];
    t.entries = ons
        .into_iter()
        .enumerate()
        .map(|(n, on)| EntryRow {
            starts: if n % 2 == 0 { Place::Client } else { Place::Server },
            on,
            if_: (n % 2 == 1).then(|| code(1, 2, 0)),
            frequency: frequencies[n % frequencies.len()],
            action: ActionId(0),
            exits: Rows::new(0, 1),
            within: (n == 2).then_some(-5),
            else_: (n == 2).then_some(ActionId(1)),
            answers: match n {
                3 => Some(Answers { send: StrId(1), answer: Some(TypeId(6)) }),
                4 => Some(Answers { send: StrId(2), answer: None }),
                _ => None,
            },
            wait_reads: if n == 0 { Rows::new(0, 1) } else { Rows::empty() },
            entry_surface: if n == 0 {
                EntrySurface::Web
            } else if n % 2 == 0 {
                EntrySurface::Client
            } else {
                EntrySurface::Server
            },
        })
        .collect();
    t.exits = vec![ExitRow { entry: EntryId(0), condition: code(4, 3, 2) }];
    t.entry_wait_reads = vec![primer_plan::EntryWaitReadRow { entry: EntryId(0), read: ReadId(0) }];
    t.goal = Some(PlanGoal { event: StrId(1), within_ms: 1_209_600_000 });
    t.externs = [
        AnsweredBy::App,
        AnsweredBy::Steps,
        AnsweredBy::Library(StrId(2)),
        AnsweredBy::Function { tool: StrId(0), function: StrId(1) },
    ]
        .into_iter()
        .enumerate()
        .map(|(n, by)| ExternRow {
            name: StrId((n % 3) as u32),
            params: TypeId(6),
            place: Place::ALL[n % 2],
            answer: (n > 0).then_some(TypeId(6)),
            source: n == 2,
            by,
        })
        .collect();
    t.mutations = [Mode::Drop, Mode::Newest, Mode::Queue, Mode::Parallel]
        .into_iter()
        .map(|mode| MutationRow {
            name: StrId(0),
            ty: TypeId(6),
            mode,
            then: (mode != Mode::Parallel).then_some(ActionId(2)),
            then_takes_value: mode == Mode::Queue,
            else_action: (mode != Mode::Parallel).then_some(ActionId(3)),
            else_takes_failure: mode == Mode::Newest,
            refreshes: Rows::new(0, 1),
        })
        .collect();
    t.refreshes = vec![RefreshRow { mutation: MutationId(0), read: ReadId(0) }];
    t.reads = vec![
        ReadRow {
            name: StrId(0),
            source: ExternId(2),
            arguments: code(1, 2, 3),
            when: Some(code(4, 5, 6)),
            position: 7,
            transient: true,
            answer: None,
            retry: Some(ReadRetry {
                max_attempts: 3,
                base_ms: 500,
                max_ms: 5_000,
            }),
        },
        ReadRow {
            name: StrId(1),
            source: ExternId(2),
            arguments: code(1, 2, 3),
            when: None,
            position: u32::MAX,
            transient: false,
            answer: Some(TypeId(6)),
            retry: None,
        },
    ];
    t.prepared = vec![PreparedRow { read: ReadId(1) }];
    t.resources = vec![
        ResourceRow { name: StrId(0), ty: TypeId(6), from: Place::Client, host_sets: true, holder: false },
        ResourceRow { name: StrId(1), ty: TypeId(6), from: Place::Server, host_sets: false, holder: true },
    ];
    t.facts = vec![
        FactRow { name: StrId(0), ty: TypeId(1), start: DataId(1), holder: true, call: None },
        FactRow {
            name: StrId(1),
            ty: TypeId(6),
            start: DataId(3),
            holder: false,
            call: Some(FactCall { library: StrId(2), function: StrId(3), params: TypeId(6), arguments: Rows::new(1, 3) }),
        },
    ];
    let schedules = [Schedule::After(250), Schedule::AfterMoment(code(1, 2, 0)), Schedule::Every(1_000), Schedule::Change];
    t.tasks = schedules
        .into_iter()
        .enumerate()
        .map(|(n, schedule)| TaskRow {
            name: StrId(0),
            when: code(1, 1, 0),
            key: (n == 1).then(|| code(2, 2, 2)),
            schedule,
            action: ActionId(1),
            phone: n == 3,
            starts: [None, Some(EntryId(4)), Some(EntryId(5)), None][n],
            waits: (n == 2).then(|| code(3, 1, 0)),
            within: (n == 0).then_some(60_000),
            else_: (n == 0).then_some(ActionId(0)),
        })
        .collect();
    t.hearings = vec![
        primer_plan::Hearing { event: "opened".to_owned(), values: vec!["source".to_owned()] },
        primer_plan::Hearing { event: "$app.open".to_owned(), values: Vec::new() },
    ];
    t.assets = vec![
        primer_plan::SceneAsset::PlatformFont { italic: false },
        primer_plan::SceneAsset::PlatformFont { italic: true },
        primer_plan::SceneAsset::Font { path: "fonts/brand.ttf".to_owned() },
        primer_plan::SceneAsset::Picture { path: "img/hero.png".to_owned(), width: 320, height: 180 },
        primer_plan::SceneAsset::Video { path: "vid/intro.mp4".to_owned(), width: 640, height: 360 },
        primer_plan::SceneAsset::Script { path: "scripts/bg.luau".to_owned() },
        primer_plan::SceneAsset::Shader { path: "shaders/glow.wgsl".to_owned() },
        primer_plan::SceneAsset::Model3d { path: "models/gem.glb".to_owned() },
        primer_plan::SceneAsset::Audio { path: "audio/chime.wav".to_owned() },
    ];
    t.transitions = vec![primer_plan::ComponentTransition {
        component: ComponentId(1),
        timing: primer_plan::PresentationTiming {
            enter: primer_plan::TimingHalf {
                duration_ms: 320,
                curve: primer_plan::TimingCurve::SpringPhysics {
                    stiffness: 300.0,
                    damping: 28.0,
                    mass: 1.0,
                },
            },
            exit: primer_plan::TimingHalf {
                duration_ms: 200,
                curve: primer_plan::TimingCurve::CubicBezier([0.4, 0.0, 0.2, 1.0]),
            },
        },
    }];
    t.shared_elements = vec![
        primer_plan::SharedElementRow {
            component: ComponentId(0),
            target: primer_plan::SharedElementTarget::Element(ElementId(0)),
            key: primer_plan::SharedElementKey::Static(StrId(0)),
            size_mode: primer_plan::FlightSizeMode::Layout,
            solid: true,
            plain_corners: Some([4.0, 4.0, 4.0, 4.0]),
            rest_pose: Some([[0.0, 0.0], [0.0, 0.0], [1.0, 1.0]]),
            transferable: None,
        },
        primer_plan::SharedElementRow {
            component: ComponentId(1),
            target: primer_plan::SharedElementTarget::Use(primer_plan::ArmId(1)),
            key: primer_plan::SharedElementKey::Binding(primer_plan::BindingId(0)),
            size_mode: primer_plan::FlightSizeMode::Scale,
            solid: false,
            plain_corners: None,
            rest_pose: None,
            transferable: Some(ComponentId(0)),
        },
    ];
    t.strings.extend(["", "héllo", "a line\nand a \"quote\"", "🙂"].map(str::to_owned));
    t.code = every_instruction();
    t.data = vec![
        number(-0.0),
        Value::Bool(false),
        Value::text("text"),
        Value::None,
        Value::some(number(1.5)),
        Value::Record(vec![Value::None, Value::List(vec![Value::Duration(-1), Value::Moment(256)])]),
    ];
    t
}

/// The tables through their bytes: they decode to the same tables, and
/// encode again to the same bytes.
fn through_bytes(name: &str, tables: &Tables) -> Vec<u8> {
    let bytes = encode_plan(tables).unwrap_or_else(|error| panic!("{name}: {error}"));
    let back = decode_plan(&bytes).unwrap_or_else(|error| panic!("{name}: {error}"));
    assert_eq!(&back, tables, "{name}: the tables come back");
    assert_eq!(encode_plan(&back).as_ref(), Ok(&bytes), "{name}: the same bytes again");
    bytes
}

#[test]
fn every_table_and_every_case_comes_back() {
    let tables = every_case();
    let bytes = through_bytes("every case", &tables);
    assert_eq!(bytes[..4], PLAN_MAGIC);
    assert_eq!(bytes[4..PREFIX_LEN], PLAN_FORMAT_VERSION.to_le_bytes());
}

/// A number in an instruction or a detent is carried by its bits, whatever
/// they are: a NaN, an infinity and `-0.0` come back bit for bit, and the
/// loader, not the form, refuses one that is not finite.
#[test]
fn an_instructions_number_comes_back_by_its_bits() {
    let odd = [f64::NAN, -f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.0, f64::from_bits(0x7ff0_0000_0000_0001)];
    let mut tables = Builder::new("app", "x", 1).finish();
    tables.code = odd.map(Instr::Number).to_vec();
    tables.detents = odd.map(|n| DetentRow { route: StackRouteId(0), detent: Detent::Points(n) }).to_vec();
    let bytes = encode_plan(&tables).unwrap();
    let back = decode_plan(&bytes).unwrap();
    let numbers: Vec<u64> = back.code.iter().map(|instr| match instr {
        Instr::Number(n) => n.to_bits(),
        other => panic!("{other:?}"),
    }).collect();
    assert_eq!(numbers, odd.map(f64::to_bits));
    let detents: Vec<u64> = back.detents.iter().map(|row| match row.detent {
        Detent::Points(n) => n.to_bits(),
        other => panic!("{other:?}"),
    }).collect();
    assert_eq!(detents, odd.map(f64::to_bits));
    assert_eq!(encode_plan(&back), Ok(bytes));
}

/// The smallest Experience plan: nothing but its header and two strings.
fn smallest() -> Tables {
    Builder::new("app", "smallest", 1).finish()
}

/// A plan whose stack is a router slot, with three routes, the second
/// nested under the first and the third under the second, its second
/// parameter filling the second's one; detents and a swipe's control; and
/// an action that opens the third; a task that fires 250 milliseconds after a flag holds;
/// an entry that pushes the first route; and a fact that answers
/// `count("opened")` of `nuxie/person`.
fn router_and_task() -> Tables {
    let mut b = Builder::new("Stillwater", "Paywall", 7);
    let text = b.text();
    let boolean = b.boolean();
    let nav = b.router("nav");
    let flag = b.slot("flag", boolean, |e| {
        e.boolean(false);
    });
    let home = b.component("Home");
    let detail = b.component("Detail");
    let title = b.value_prop(detail, "title", text);
    let start = b.stack_route("home", "/", &[], home, Presentation::Push);
    let shown = b.stack_route("detail", "/detail/:id", &["id"], detail, Presentation::Sheet);
    b.detent(shown, Detent::Medium).detent(shown, Detent::Points(320.0)).detent(shown, Detent::FitContent);
    b.swipe_control(shown, "close");
    b.stack_route_parent(shown, start, &[]);
    b.stack_fill_value(shown, title, |e| {
        e.param(0).entry_param(0);
    });
    let part = b.stack_route("part", "/detail/:id/part/:part", &["part", "id"], home, Presentation::Push);
    b.stack_route_parent(part, shown, &[1]);
    let begin = b.action("begin", &[], &[nav], |e| {
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(start, 0);
        });
    });
    b.action("open", &[("id", text)], &[nav], |e| {
        e.change_router(nav, RouterOp::Replace, |e| {
            e.param(0).path(shown, 1);
        });
    });
    b.action("nest", &[("id", text)], &[nav], |e| {
        e.change_router(nav, RouterOp::Open, |e| {
            e.text("intro").param(0).path(part, 2);
        });
    });
    let raise = b.action("raise", &[], &[flag], |e| {
        e.boolean(true).store(flag);
    });
    let after = b.task(
        "after",
        |e| {
            e.slot(flag);
        },
        TaskSchedule::After(250),
        raise,
    );
    // It reads only state, so it waits on what its `when` reads.
    b.task_waits(after, |e| {
        e.slot(flag);
    });
    let entry = b.entry(begin, &[]);
    b.entry_on_event(entry, Place::Client, "opened");
    let number = b.number();
    let opened = b.fact("count(\"opened\")", number, Value::number(0.0).unwrap());
    let duration = b.duration();
    let within = b.optional(duration);
    b.fact_call(opened, "nuxie/person", "count", &[("event", text), ("within", within)], &[Value::text("opened"), Value::None]);
    b.finish()
}

/// A server program: the entry answering `book_call` stores the email and
/// sends `create_contact` into a mutation, whose `then` tells sales and
/// answers with the contact.
fn server_program() -> Tables {
    let mut b = Builder::new("app", "exp", 1);
    b.server_program();
    let text = b.text();
    let contact = b.shape(&[("id", text)]);
    let email = b.slot("email", text, |e| {
        e.text("");
    });
    let create = b.declare_answered("create_contact", &[("email", text)], Place::Server, contact);
    let post = b.declare_told("post_message", &[("text", text)], Place::Server);
    let made = MutationId(0);
    let after = b.action("after_contact", &[], &[], |e| {
        e.text("New coach call").send(post, 1);
        e.mutation_value(made).unwrap().answer();
    });
    b.mutation("contact", contact, Mode::Newest, Some(after));
    let start = b.action("start", &[("email", text)], &[email], |e| {
        e.param(0).store(email);
        e.slot(email).send_into(create, made, 1);
    });
    b.answering("book_call", Some(contact), start);
    b.finish()
}

/// A host that performs every extern the tables name: the server, for a
/// server program.
fn provides(tables: &Tables) -> Provides {
    let externs: Vec<(String, Place)> =
        tables.externs.iter().map(|x| (tables.string(x.name).unwrap_or_default().to_owned(), x.place)).collect();
    let provides = Provides::nothing().performing(externs);
    if tables.header.kind == PlanKind::Server { provides.on_server() } else { provides }
}

/// A form of a name, an age and a contact shape whose email is required
/// and of the email form, with an action that stores whether the form is
/// valid and the problem with its name.
fn rules() -> Tables {
    let mut b = Builder::new("app", "rules", 1);
    let text = b.text();
    let number = b.number();
    let boolean = b.boolean();
    let maybe = b.optional(text);
    let contact = b.shape(&[("email", text)]);
    let form = b.shape(&[("name", text), ("age", number), ("contact", contact)]);
    b.rule(form, "name", RuleKind::Required)
        .rule(form, "name", RuleKind::Least(2.0))
        .rule(form, "age", RuleKind::Least(18.0))
        .rule(contact, "email", RuleKind::Required)
        .rule(contact, "email", RuleKind::Format(Format::Email));
    let name = b.field_of(form, "name");
    let valid = b.slot("valid", boolean, |e| {
        e.boolean(false);
    });
    let problem = b.slot("problem", maybe, |e| {
        e.none();
    });
    b.action("check", &[("form", form)], &[valid, problem], |e| {
        e.param(0).valid(form).store(valid);
        e.param(0).field(0).problem(name).store(problem);
    });
    b.finish()
}

/// A plan whose component `Card` holds an `if` on its prop `open`, held by
/// its root: the first arm shows the object `body`, which holds a `text`
/// beneath that arm, and the second shows `empty`. The text's binding
/// reads the prop `label`.
fn view_arms() -> Tables {
    let mut b = Builder::new("app", "view-arms", 1);
    let boolean = b.boolean();
    let text = b.text();
    let card = b.component("Card");
    b.value_prop(card, "open", boolean);
    b.value_prop(card, "label", text);
    let [body, words, empty] = ["body", "text", "empty"].map(|name| b.object(card, name));
    let shown = b.region(
        card,
        RegionKind::If,
        ObjectId(0),
        |e| {
            e.prop(0);
        },
        &[primer_plan::Arm::Object(body), primer_plan::Arm::Object(empty)],
    );
    let arm = b.arm_of(shown, 0).unwrap();
    b.under(card, words, arm);
    b.bind(card, words, "text", |e| {
        e.prop(1);
    });
    let route = b.route("card", card, Presentation::Push);
    b.fill_value(route, 0, |e| {
        e.boolean(true);
    })
    .fill_value(route, 1, |e| {
        e.text("Hello");
    });
    b.finish()
}

/// A plan whose component `Screen` holds an `if` on its prop `open`: its
/// first arm is created, an element made in `holder` after `sibling`, a
/// card with a text whose binding reads the prop `label` and writes two
/// engine properties; its second arm shows `empty` from the file. With
/// each instance a box is made in `frame`, with an element under it. Every
/// case of a constant's value is in it.
fn created() -> Tables {
    let mut b = Builder::new("app", "created", 1);
    let boolean = b.boolean();
    let text = b.text();
    let screen = b.component("Screen");
    b.value_prop(screen, "open", boolean);
    b.value_prop(screen, "label", text);
    let [holder, sibling, empty, frame, card, words] =
        ["holder", "sibling", "empty", "frame", "card", "text"].map(|name| b.object(screen, name));
    let region = b.region(
        screen,
        RegionKind::If,
        holder,
        |e| {
            e.prop(0);
        },
        &[primer_plan::Arm::Created(card), primer_plan::Arm::Object(empty)],
    );
    b.seat(region, Seat { after: Some(sibling), order: 0 });
    let arm = b.arm_of(region, 0).unwrap();
    let hello = b.string("Hello");
    let picture = b.string("picture.png");
    let made = b.element(
        screen,
        ElementAt::Arm(arm),
        &[
            MadeObject { kind: 1, parent: None, object: Some(card), constants: &[(4, EngineValue::Number(-0.5))] },
            MadeObject {
                kind: 134,
                parent: Some(0),
                object: Some(words),
                constants: &[(268, EngineValue::Text(hello)), (5, EngineValue::Object(0))],
            },
        ],
    );
    let boxed = b.element(
        screen,
        ElementAt::Instance { holder: frame, seat: Seat { after: None, order: 0 } },
        &[MadeObject {
            kind: 3,
            parent: None,
            object: None,
            constants: &[
                (7, EngineValue::Color(0xff11_2233)),
                (8, EngineValue::Bytes(vec![0, 1, 0xfe])),
                (9, EngineValue::Asset(picture)),
                (10, EngineValue::Unsigned(u32::MAX)),
            ],
        }],
    );
    b.element(
        screen,
        ElementAt::Under { element: boxed, position: 0 },
        &[MadeObject { kind: 2, parent: None, object: None, constants: &[(11, EngineValue::Bool(true))] }],
    );
    b.bind_made(
        screen,
        words,
        "text",
        &[
            MadeTarget { element: made, position: 1, property: 268, kind: ValueKind::Text },
            MadeTarget { element: made, position: 0, property: 4, kind: ValueKind::Points(Measure { side: 3, floor: true }) },
        ],
        |e| {
            e.prop(1);
        },
    );
    let route = b.route("screen", screen, Presentation::Push);
    b.fill_value(route, 0, |e| {
        e.boolean(true);
    })
    .fill_value(route, 1, |e| {
        e.text("Hi");
    });
    b.finish()
}

/// The plans of the vectors, by name.
fn vectors() -> Vec<(&'static str, Tables)> {
    vec![
        ("experience-smallest", smallest()),
        ("experience-router-and-task", router_and_task()),
        ("experience-rules", rules()),
        ("experience-view-arms", view_arms()),
        ("experience-created", created()),
        ("server-program", server_program()),
    ]
}

/// Each plan built here loads; through its bytes it loads again as the
/// same plan: the same tables, the same name, the same marks.
#[test]
fn a_loaded_plan_through_its_bytes_is_the_same_plan() {
    let mut plans = vectors();
    plans.push(("a header with every field set", {
        let mut b = Builder::new("app", "x", u32::MAX);
        b.needs_server(true);
        b.finish()
    }));
    for (name, tables) in plans {
        let provides = provides(&tables);
        let plan = Plan::load(tables, &provides).unwrap_or_else(|error| panic!("{name}: {error:?}"));
        let bytes = through_bytes(name, plan.tables());
        let again = Plan::load(decode_plan(&bytes).unwrap(), &provides).unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert_eq!(again.name(), plan.name(), "{name}: the same name");
        assert!(again == plan, "{name}: the same plan");
    }
}

fn folder() -> PathBuf {
    PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR"))).join("tests/vectors")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn the_vectors_decode_to_their_plans_and_encode_to_their_bytes() {
    let folder = folder();
    if std::env::var("NUXIE_PLAN_WRITE_VECTORS").as_deref() == Ok("1") {
        // Every line is printed before anything is checked: a build pool's
        // copy of the folder may refuse the write, and the lines are then
        // what comes back.
        for (name, tables) in vectors() {
            let encoded = encode_plan(&tables).unwrap_or_else(|error| panic!("{name}: {error}"));
            println!("vector {name} {}", hex(&encoded));
            if let Err(error) = std::fs::write(folder.join(format!("{name}.bin")), &encoded) {
                println!("{name}: not written here: {error}");
            }
        }
    }
    for (name, tables) in vectors() {
        let path = folder.join(format!("{name}.bin"));
        let encoded = encode_plan(&tables).unwrap_or_else(|error| panic!("{name}: {error}"));
        let kept = std::fs::read(&path)
            .unwrap_or_else(|error| panic!("{}: {error}; write the vectors with NUXIE_PLAN_WRITE_VECTORS=1", path.display()));
        let decoded = decode_plan(&kept).unwrap_or_else(|error| panic!("{name}: the kept bytes: {error}"));
        assert_eq!(decoded, tables, "{name}: the kept bytes decode to the plan");
        assert!(kept == encoded, "{name}: the plan encodes to the kept bytes\nkept    {}\nencoded {}", hex(&kept), hex(&encoded));
        let provides = provides(&decoded);
        let plan = Plan::load(decoded, &provides).unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert_eq!(plan.name(), Plan::load(tables, &provides).unwrap().name(), "{name}: the same name");
    }
}

/// Every file in the folder is a vector this test names.
#[test]
fn every_kept_vector_is_named_here() {
    let names: Vec<String> = vectors().into_iter().map(|(name, _)| format!("{name}.bin")).collect();
    for entry in std::fs::read_dir(folder()).unwrap() {
        let file = entry.unwrap().file_name();
        let file = file.to_string_lossy();
        if file.ends_with(".bin") {
            assert!(names.iter().any(|name| *name == file), "{file} is not a vector this test names");
        }
    }
}

/// The smallest plan's bytes, written out by hand from the form in
/// `src/bytes/mod.rs`, independent of the encoder.
#[test]
fn the_smallest_plan_is_written_as_the_form_says() {
    let mut expected = vec![0x50, 0x52, 0x4d, 0x50];
    expected.extend_from_slice(&PLAN_FORMAT_VERSION.to_le_bytes());
    expected.extend_from_slice(&1u32.to_le_bytes()); // level
    expected.extend_from_slice(&0u32.to_le_bytes()); // app: string 0
    expected.extend_from_slice(&1u32.to_le_bytes()); // experience: string 1
    expected.extend_from_slice(&1u32.to_le_bytes()); // version
    expected.push(0); // needs_server
    expected.push(1); // kind: an Experience plan
    // 74 empty tables, with the router's mark after the 48th and the goal's
    // mark after the 62nd (`entry_wait_reads`).
    for _ in 0..48 {
        expected.extend_from_slice(&0u32.to_le_bytes());
    }
    expected.push(0); // no router
    for _ in 0..14 {
        expected.extend_from_slice(&0u32.to_le_bytes());
    }
    expected.push(0); // no goal
    for _ in 0..12 {
        expected.extend_from_slice(&0u32.to_le_bytes());
    }
    // The string pool: "app" and "smallest".
    expected.extend_from_slice(&2u32.to_le_bytes());
    expected.extend_from_slice(&3u32.to_le_bytes());
    expected.extend_from_slice(b"app");
    expected.extend_from_slice(&8u32.to_le_bytes());
    expected.extend_from_slice(b"smallest");
    // No code, no data.
    expected.extend_from_slice(&0u32.to_le_bytes());
    expected.extend_from_slice(&0u32.to_le_bytes());
    assert_eq!(encode_plan(&smallest()), Ok(expected));
}

#[test]
fn a_header_is_written_field_by_field() {
    let tables = Tables {
        header: Header { level: 2, app: StrId(5), experience: StrId(6), version: 7, needs_server: true, kind: PlanKind::Server },
        ..smallest()
    };
    let bytes = encode_plan(&tables).unwrap();
    assert_eq!(bytes[PREFIX_LEN..PREFIX_LEN + 18], [2, 0, 0, 0, 5, 0, 0, 0, 6, 0, 0, 0, 7, 0, 0, 0, 1, 2]);
    assert_eq!(decode_plan(&bytes).map(|t| t.header), Ok(tables.header));
    let _: Result<Tables, BytesError> = decode_plan(&bytes);
}

#[test]
fn v35_haptics_and_input_keyboard_metadata_round_trip() {
    use primer_plan::{
        EngineValue, KEYFRAME_HAPTIC_DURATION_MS_KEY, KEYFRAME_HAPTIC_INTENSITY_KEY,
        KEYFRAME_HAPTIC_TYPE_KEY, LAYOUT_CSS_STYLE_HAPTIC_PREPARE_KEY, MadeMotionPart, MadeObject,
    };

    // 1. Non-haptic plan (3-field Device) reports `uses_haptics == false` and round-trips at v35.
    let mut legacy_dev = Builder::new("app", "legacy_dev", 1);
    let ty_bool = legacy_dev.ty(TypeKind::Boolean);
    let ty_text = legacy_dev.ty(TypeKind::Text);
    let dev_ty_3 = legacy_dev.shape(&[
        ("onLine", ty_bool),
        ("prefersReducedMotion", ty_bool),
        ("platform", ty_text),
    ]);
    let _dev = legacy_dev.resource("device", dev_ty_3, Place::Client, false);
    let legacy_tables = legacy_dev.finish();
    assert!(!legacy_tables.uses_haptics());
    let encoded_legacy = encode_plan(&legacy_tables).expect("v35 encode");
    assert_eq!(u16::from_le_bytes([encoded_legacy[4], encoded_legacy[5]]), PLAN_FORMAT_VERSION);
    assert_eq!(decode_plan(&encoded_legacy), Ok(legacy_tables));

    // 2. Instr::Haptic sets `uses_haptics` and round-trips at v35.
    let mut b_act = Builder::new("app", "haptic_act", 1);
    b_act.action("tap", &[], &[], |e| {
        e.text("medium");
        e.number(0.8);
        e.haptic(true);
    });
    let t_act = b_act.finish();
    assert!(t_act.uses_haptics());
    let b35 = encode_plan(&t_act).expect("v35 encode");
    assert_eq!(u16::from_le_bytes([b35[4], b35[5]]), PLAN_FORMAT_VERSION);
    assert_eq!(decode_plan(&b35), Ok(t_act));

    // 3. KeyFrameHaptic (60010) motion part sets `uses_haptics` and round-trips at v35.
    let mut b_kf = Builder::new("app", "haptic_kf", 1);
    let comp = b_kf.component("C");
    b_kf.motion(
        comp,
        None,
        &[MadeMotionPart {
            kind: KEYFRAME_HAPTIC_TYPE_KEY,
            constants: &[
                (KEYFRAME_HAPTIC_DURATION_MS_KEY, EngineValue::Unsigned(30)),
                (KEYFRAME_HAPTIC_INTENSITY_KEY, EngineValue::Number(0.75)),
            ],
        }],
        0,
        &[],
        &[],
        false,
    );
    let t_kf = b_kf.finish();
    assert!(t_kf.uses_haptics());
    assert_eq!(decode_plan(&encode_plan(&t_kf).unwrap()), Ok(t_kf));

    // 4. LayoutCssStyle.hapticPrepare (61114) constant sets `uses_haptics` and round-trips at v35.
    let mut b_prep = Builder::new("app", "haptic_prep", 1);
    let c2 = b_prep.component("C");
    let _el = b_prep.element(
        c2,
        ElementAt::Instance {
            holder: ObjectId(0),
            seat: primer_plan::Seat { after: None, order: 0 },
        },
        &[MadeObject {
            kind: 61001,
            parent: None,
            constants: &[(LAYOUT_CSS_STYLE_HAPTIC_PREPARE_KEY, EngineValue::Bool(true))],
            object: None,
        }],
    );
    let t_prep = b_prep.finish();
    assert!(t_prep.uses_haptics());
    assert_eq!(decode_plan(&encode_plan(&t_prep).unwrap()), Ok(t_prep));

    // 5. 4-field Device resource exposing supportsHaptics sets `uses_haptics` and round-trips at v35.
    let mut b_dev4 = Builder::new("app", "haptic_dev4", 1);
    let b_bool = b_dev4.ty(TypeKind::Boolean);
    let b_text = b_dev4.ty(TypeKind::Text);
    let dev_ty_4 = b_dev4.shape(&[
        ("onLine", b_bool),
        ("prefersReducedMotion", b_bool),
        ("platform", b_text),
        ("supportsHaptics", b_bool),
    ]);
    let _dev4 = b_dev4.resource("device", dev_ty_4, Place::Client, false);
    let t_dev4 = b_dev4.finish();
    assert!(t_dev4.uses_haptics());
    assert_eq!(decode_plan(&encode_plan(&t_dev4).unwrap()), Ok(t_dev4));

    // 6. v35 input metadata (`autofocus`, `autocomplete`, `return_key`) and keyboard env fields round-trip at v35.
    let mut b_v35 = Builder::new("app", "v35_input", 1);
    let c = b_v35.component("C");
    let obj = b_v35.object(c, "code");
    b_v35.island_input(c, obj, IslandRow::APPEARANCE_PLATFORM, 4, 6, true, 2, 1);
    b_v35.bind(c, obj, "padding-bottom", |e| {
        e.env(primer_plan::EnvField::BottomInset);
    });
    b_v35.bind(c, obj, "margin-bottom", |e| {
        e.env(primer_plan::EnvField::KeyboardInsetHeight);
    });
    let t_v35 = b_v35.finish();
    assert!(!t_v35.uses_haptics());
    assert_eq!(decode_plan(&encode_plan(&t_v35).unwrap()), Ok(t_v35));
}

#[test]
fn v41_anchors_and_overlays_round_trip_and_validate() {
    use primer_plan::{
        AnchorRow, DISMISS_EVENT, Does, LoadError, OverlayPlacement, OverlayRow, Problem, Provides,
        Table,
    };

    let mut b = Builder::new("app", "v41_overlays", 1);
    let c = b.component("C");
    let trigger = b.object(c, "trigger");
    let tip = b.object(c, "tip");
    let act = b.component_action(c, "close_tip", &[], |_| {});
    let dismiss_h = b.on(c, tip, DISMISS_EVENT, &[], Does::Action(act), &[]);
    b.anchor(c, trigger, "--info");
    b.overlay(
        c,
        tip,
        trigger,
        "--info",
        OverlayPlacement::BottomStart,
        8.0,
        true,
        false,
        Some(dismiss_h),
    );
    let tables = b.finish();
    let encoded = encode_plan(&tables).expect("v41 encode");
    assert_eq!(u16::from_le_bytes([encoded[4], encoded[5]]), PLAN_FORMAT_VERSION);
    let decoded = decode_plan(&encoded).expect("v41 decode");
    assert_eq!(decoded, tables);
    assert!(Plan::load(decoded.clone(), &Provides::nothing()).is_ok());

    // Malformed: bad anchor name (missing `--`)
    let mut bad_name = tables.clone();
    let bad_s = bad_name.strings.len() as u32;
    bad_name.strings.push("info".to_owned());
    bad_name.anchors[0].name = StrId(bad_s);
    assert!(matches!(
        Plan::load(bad_name, &Provides::nothing()),
        Err(LoadError::Malformed(m)) if m.table == Table::Anchors && m.field == "name" && m.problem == Problem::WrongKind
    ));

    // Malformed: duplicate anchor name in same component
    let mut dup_name = tables.clone();
    let extra_obj = ObjectId(dup_name.components[0].objects);
    dup_name.components[0].objects += 1;
    let first_name = dup_name.anchors[0].name;
    dup_name.anchors.push(AnchorRow {
        component: c,
        object: extra_obj,
        name: first_name,
    });
    assert!(matches!(
        Plan::load(dup_name, &Provides::nothing()),
        Err(LoadError::Malformed(m)) if m.table == Table::Anchors && m.field == "name" && m.problem == Problem::Duplicate
    ));

    // Malformed: overlay anchoring to itself
    let mut self_anchor = tables.clone();
    self_anchor.overlays[0].anchor = self_anchor.overlays[0].object;
    assert!(matches!(
        Plan::load(self_anchor, &Provides::nothing()),
        Err(LoadError::Malformed(m)) if m.table == Table::Overlays && m.field == "anchor" && m.problem == Problem::WrongKind
    ));

    // Malformed: overlay offset NaN
    let mut nan_offset = tables.clone();
    nan_offset.overlays[0].offset = f32::NAN;
    assert!(matches!(
        Plan::load(nan_offset, &Provides::nothing()),
        Err(LoadError::Malformed(m)) if m.table == Table::Overlays && m.field == "offset" && m.problem == Problem::NotFinite
    ));

    // Malformed: overlay pointing to nonexistent anchor row
    let mut missing_anchor = tables.clone();
    missing_anchor.anchors.clear();
    assert!(matches!(
        Plan::load(missing_anchor, &Provides::nothing()),
        Err(LoadError::Malformed(m)) if m.table == Table::Overlays && m.field == "anchor" && m.problem == Problem::NotOwned
    ));

    // Malformed: overlay dismiss handler belonging to wrong object
    let mut bad_dismiss = tables.clone();
    let wrong_h = HandlerId(bad_dismiss.handlers.len() as u32);
    let mut wrong_row = bad_dismiss.handlers[0].clone();
    wrong_row.object = trigger;
    bad_dismiss.handlers.push(wrong_row);
    bad_dismiss.overlays[0].dismiss = Some(wrong_h);
    assert!(matches!(
        Plan::load(bad_dismiss, &Provides::nothing()),
        Err(LoadError::Malformed(m)) if m.table == Table::Overlays && m.field == "dismiss" && m.problem == Problem::NotOwned
    ));

    // Valid: dismiss handler with bound authored action argument (0 event payload values)
    let mut b_bound = Builder::new("app", "v41_bound", 1);
    let comp2 = b_bound.component("Card");
    let trigger2 = b_bound.object(comp2, "trigger");
    let tip2 = b_bound.object(comp2, "tip");
    let str_ty = b_bound.text();
    let close_with_id = b_bound.component_action(comp2, "close_id", &[("id", str_ty)], |_| {});
    let dismiss_h2 = b_bound.on(
        comp2,
        tip2,
        DISMISS_EVENT,
        &[],
        Does::Action(close_with_id),
        &[&|e: &mut primer_plan::Emitter| {
            e.text("row-1");
        }],
    );
    b_bound.anchor(comp2, trigger2, "--info");
    b_bound.overlay(comp2, tip2, trigger2, "--info", OverlayPlacement::Bottom, 8.0, true, false, Some(dismiss_h2));
    assert!(
        Plan::load(b_bound.finish(), &Provides::nothing()).is_ok(),
        "dismiss handler with authored action arguments and 0 event payload values must load"
    );

    // Malformed: overlay dismiss handler declaring a non-empty event payload shape
    let mut b_payload = Builder::new("app", "v41_payload", 1);
    let comp3 = b_payload.component("Card");
    let trigger3 = b_payload.object(comp3, "trigger");
    let tip3 = b_payload.object(comp3, "tip");
    let bool_ty3 = b_payload.boolean();
    let close3 = b_payload.component_action(comp3, "close", &[], |_| {});
    let bad_h3 = b_payload.on(comp3, tip3, DISMISS_EVENT, &[("extra", bool_ty3)], Does::Action(close3), &[]);
    b_payload.anchor(comp3, trigger3, "--info");
    b_payload.overlay(comp3, tip3, trigger3, "--info", OverlayPlacement::Bottom, 8.0, true, false, Some(bad_h3));
    assert!(matches!(
        Plan::load(b_payload.finish(), &Provides::nothing()),
        Err(LoadError::Malformed(m)) if m.table == Table::Overlays && m.field == "dismiss" && m.problem == Problem::WrongKind
    ));

    // Malformed: duplicate overlay on same object
    let mut dup_overlay = tables.clone();
    let copy_row: OverlayRow = dup_overlay.overlays[0];
    dup_overlay.overlays.push(copy_row);
    assert!(matches!(
        Plan::load(dup_overlay, &Provides::nothing()),
        Err(LoadError::Malformed(m)) if m.table == Table::Overlays && m.field == "object" && m.problem == Problem::Duplicate
    ));
}

#[test]
fn v43_tagged_enum_and_append_round_trip_and_validate() {
    use primer_plan::{Builtin, LoadError, Problem, Provides, Table};

    let mut b = Builder::new("app", "v43_tagged_enum", 1);
    let text = b.text();
    let num = b.number();
    let list_text = b.list(text);
    let panel = b.tagged_enum(&[
        ("closed", &[]),
        ("creating", &[("draft", text)]),
        ("paging", &[("page", num), ("query", text)]),
    ]);
    let s_panel = b.slot("panel", panel, |e| {
        e.text("closed");
        e.record(1);
    });
    let s_items = b.slot("items", list_text, |e| {
        e.list(0);
    });
    b.action("push_item", &[("item", text)], &[s_items], |e| {
        e.slot(s_items).param(0).call(Builtin::Append).store(s_items);
    });
    b.action("open_create", &[("draft", text)], &[s_panel], |e| {
        e.text("creating").param(0).record(2).store(s_panel);
    });
    let tables = b.finish();
    let encoded = encode_plan(&tables).expect("v43 encode");
    assert_eq!(u16::from_le_bytes([encoded[4], encoded[5]]), PLAN_FORMAT_VERSION);
    let decoded = decode_plan(&encoded).expect("v43 decode");
    assert_eq!(decoded, tables);
    let plan = Plan::load(decoded, &Provides::nothing()).expect("v43 load");
    let t = plan.tables();

    // Fail-closed fits validation.
    assert!(t.fits(&Value::Record(vec![Value::text("closed")]), panel));
    assert!(t.fits(&Value::Record(vec![Value::text("creating"), Value::text("Notes")]), panel));
    assert!(t.fits(&Value::Record(vec![Value::text("paging"), number(2.0), Value::text("q")]), panel));
    // Forged / malformed values must be rejected.
    assert!(!t.fits(&Value::Record(vec![]), panel));
    assert!(!t.fits(&Value::Record(vec![number(1.0)]), panel));
    assert!(!t.fits(&Value::Record(vec![Value::text("unknown")]), panel));
    assert!(!t.fits(&Value::Record(vec![Value::text("closed"), Value::text("extra")]), panel));
    assert!(!t.fits(&Value::Record(vec![Value::text("creating")]), panel));
    assert!(!t.fits(&Value::Record(vec![Value::text("creating"), number(42.0)]), panel));

    // Malformed: 0 variants
    let mut empty_enum = tables.clone();
    empty_enum.types.push(TypeKind::TaggedEnum { variants: Rows::empty() });
    assert!(matches!(
        Plan::load(empty_enum, &Provides::nothing()),
        Err(LoadError::Malformed(m)) if m.table == Table::Types && m.field == "variants" && m.problem == Problem::WrongCount
    ));

    // Malformed: duplicate variant names
    let mut dup_var = tables.clone();
    let dup_name = dup_var.variants[0].name;
    dup_var.variants[1].name = dup_name;
    assert!(matches!(
        Plan::load(dup_var, &Provides::nothing()),
        Err(LoadError::Malformed(m)) if m.table == Table::Variants && m.field == "name" && m.problem == Problem::Duplicate
    ));

    // Malformed: duplicate field names within a variant
    let mut dup_field = tables.clone();
    let f0_name = dup_field.variant_fields[1].name;
    dup_field.variant_fields[2].name = f0_name;
    assert!(matches!(
        Plan::load(dup_field, &Provides::nothing()),
        Err(LoadError::Malformed(m)) if m.table == Table::VariantFields && m.field == "name" && m.problem == Problem::Duplicate
    ));

    // Malformed: orphan variant row not inside its enum's range
    let mut orphan_var = tables.clone();
    orphan_var.variants.push(VariantRow {
        enum_ty: panel,
        name: StrId(0),
        fields: Rows::empty(),
    });
    assert!(matches!(
        Plan::load(orphan_var, &Provides::nothing()),
        Err(LoadError::Malformed(m)) if m.table == Table::Variants && m.field == "enum_ty" && m.problem == Problem::NotOwned
    ));

    // Malformed: mutual recursion Shape -> TaggedEnum -> Shape
    let mut cyclic = Builder::new("app", "cyclic", 1);
    let num_ty = cyclic.number();
    let e_ty = cyclic.tagged_enum(&[("wrap", &[("inner", num_ty)])]);
    let s_ty = cyclic.shape(&[("e", e_ty)]);
    let mut cyclic_t = cyclic.finish();
    cyclic_t.variant_fields[0].ty = s_ty;
    assert!(matches!(
        Plan::load(cyclic_t, &Provides::nothing()),
        Err(LoadError::Malformed(m)) if m.table == Table::Types && m.problem == Problem::Recursive
    ));

    // Malformed: depth > MAX_VALUE_DEPTH across alternating Shape/TaggedEnum
    let mut deep = Builder::new("app", "deep", 1);
    let mut cur = deep.number();
    for i in 0..=primer_plan::limits::MAX_VALUE_DEPTH {
        if i % 2 == 0 {
            cur = deep.tagged_enum(&[("v", &[("x", cur)])]);
        } else {
            cur = deep.shape(&[("x", cur)]);
        }
    }
    assert!(matches!(
        Plan::load(deep.finish(), &Provides::nothing()),
        Err(LoadError::Malformed(m)) if m.table == Table::Types && m.problem == Problem::TooDeep
    ));
}
