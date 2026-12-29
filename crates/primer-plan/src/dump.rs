//! A stable text dump of a plan, and its name.
//!
//! The dump has one line per row, pool entry and instruction, in table order.
//! It is what a failing test prints and what a person reads to see what a
//! plan holds. It depends on nothing but the tables, so the same plan always
//! dumps the same text on every platform.

use core::fmt::{self, Write};

use crate::flow::{
    ArmPropFill, Detent, Does, ElementAt, EngineValue, EntrySurface, Fill, FollowRef, Frequency, MotionTarget, On,
    PropType, RouteSurface, Seat, Shows, Swipe, SwipeDisabled, SwipeMode, When,
};
use crate::ids::{ActionId, Rows};
use crate::instr::{Builtin, Code, EnvField, Instr, RouterOp};
use crate::known::{FactRef, Schedule};
use crate::property::{FilterPart, Keywords, Measure, ShadowPart, ValueKind};
use crate::scene::{
    FlightSizeMode, PresentationTiming, SceneAsset, SharedElementKey, SharedElementTarget, TimingCurve, TimingHalf,
};
use crate::tables::{AnsweredBy, PlanKind, RuleKind, Tables, TypeKind};
use crate::value::Value;

/// A plan's name: a 64-bit FNV-1a hash of its text dump.
///
/// A plan has bytes now (see `bytes`), and its name is still this hash of
/// the dump. A hash of the bytes replaces it when plans are published.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PlanName(pub u64);

impl fmt::Display for PlanName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

/// The name, hashed as the dump is written: the dump itself is never held.
pub(crate) fn name_of(t: &Tables) -> PlanName {
    let mut unlimited = u64::MAX;
    metered_name(t, &mut unlimited).unwrap_or(PlanName(0))
}

/// The name, charging one unit of `left` per byte hashed; `None` when `left`
/// runs out first.
pub(crate) fn metered_name(t: &Tables, left: &mut u64) -> Option<PlanName> {
    let mut hasher = Fnv1a {
        hash: Fnv1a::OFFSET,
        left,
    };
    write_dump(&mut hasher, t).ok()?;
    Some(PlanName(hasher.hash))
}

impl Tables {
    /// The stable text dump of these tables, checked or not.
    pub fn dump(&self) -> String {
        dump(self)
    }

    /// The name these tables would have as a plan.
    pub fn name(&self) -> PlanName {
        name_of(self)
    }
}

/// 64-bit FNV-1a over the bytes written to it, one unit of `left` per byte.
/// Writing fails once `left` runs out.
struct Fnv1a<'a> {
    hash: u64,
    left: &'a mut u64,
}

impl Fnv1a<'_> {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
}

impl Write for Fnv1a<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let bytes = u64::try_from(s.len()).unwrap_or(u64::MAX);
        *self.left = self.left.checked_sub(bytes).ok_or(fmt::Error)?;
        for byte in s.bytes() {
            self.hash ^= u64::from(byte);
            self.hash = self.hash.wrapping_mul(Fnv1a::PRIME);
        }
        Ok(())
    }
}

pub(crate) fn dump(t: &Tables) -> String {
    let mut out = String::new();
    // Writing to a String cannot fail.
    let _ = write_dump(&mut out, t);
    out
}

/// Non-generic writer over `dyn Write` with small `#[inline(never)]` helpers
/// and a sticky error flag. Keeping error propagation inside `Out` avoids
/// hundreds of per-field `?` branches in `write_dump` while still stopping on
/// the first failed write (no further bytes are written to the underlying
/// sink once `err` is set) and performing zero temporary heap allocations
/// while hashing a plan's name.
struct Out<'a> {
    out: &'a mut dyn Write,
    err: bool,
}

impl<'a> Out<'a> {
    fn new(out: &'a mut dyn Write) -> Self {
        Self { out, err: false }
    }

    #[inline(never)]
    fn finish(&self) -> fmt::Result {
        if self.err { Err(fmt::Error) } else { Ok(()) }
    }

    #[inline(never)]
    fn s(&mut self, text: &str) {
        if !self.err && self.out.write_str(text).is_err() {
            self.err = true;
        }
    }

    #[inline(never)]
    fn nl(&mut self) -> fmt::Result {
        self.s("\n");
        self.finish()
    }

    #[inline(never)]
    fn u(&mut self, n: u64) {
        if !self.err && write!(self.out, "{n}").is_err() {
            self.err = true;
        }
    }

    #[inline(never)]
    fn ss(&mut self, prefix: &str, value: &str) {
        self.s(prefix);
        self.s(value);
    }

    #[inline(never)]
    fn su(&mut self, prefix: &str, n: u32) {
        self.s(prefix);
        self.u(u64::from(n));
    }

    #[inline(never)]
    fn si(&mut self, prefix: &str, n: i64) {
        self.s(prefix);
        if !self.err && write!(self.out, "{n}").is_err() {
            self.err = true;
        }
    }

    #[inline(never)]
    fn row(&mut self, name: &str, index: usize) {
        self.s(name);
        self.s(" ");
        self.u(index as u64);
    }

    #[inline(never)]
    fn yn(&mut self, prefix: &str, flag: bool) {
        self.ss(prefix, if flag { "yes" } else { "no" });
    }

    #[inline(never)]
    fn boolean(&mut self, prefix: &str, flag: bool) {
        self.ss(prefix, if flag { "true" } else { "false" });
    }

    #[inline(never)]
    fn rows_raw(&mut self, prefix: &str, start: u32, len: u32) {
        self.su(prefix, start);
        self.su("+", len);
    }

    fn rows<I>(&mut self, prefix: &str, r: Rows<I>) {
        self.rows_raw(prefix, r.start, r.len);
    }

    #[inline(never)]
    fn code(&mut self, prefix: &str, c: Code) {
        self.su(prefix, c.start);
        self.su("+", c.len);
        self.su("/", u32::from(c.locals));
    }

    #[inline(never)]
    fn opt_code(&mut self, prefix: &str, c: Option<Code>) {
        match c {
            Some(c) => self.code(prefix, c),
            None => self.ss(prefix, "none"),
        }
    }

    #[inline(never)]
    fn opt_id(&mut self, prefix: &str, tag: &str, id: Option<u32>) {
        self.s(prefix);
        match id {
            Some(v) => self.su(tag, v),
            None => self.s("none"),
        }
    }

    fn opt_action(&mut self, prefix: &str, a: Option<ActionId>) {
        self.opt_id(prefix, "a", a.map(|a| a.0));
    }

    #[inline(never)]
    fn does(&mut self, prefix: &str, does: Does) {
        self.s(prefix);
        match does {
            Does::Action(n) => self.su("action ", u32::from(n)),
            Does::Prop(n) => self.su("prop ", u32::from(n)),
        }
    }

    #[inline(never)]
    fn seat(&mut self, prefix: &str, seat: Option<Seat>) {
        self.s(prefix);
        match seat {
            None => self.s("none"),
            Some(Seat { after, order }) => {
                self.opt_id("after:", "o", after.map(|o| o.0));
                self.su(",order:", order);
            }
        }
    }

    #[inline(never)]
    fn fill(&mut self, fill: Fill) {
        match fill {
            Fill::Value(c) => self.code(" fill=value ", c),
            Fill::Action { action, leading } => {
                self.su(" fill=action a", action.0);
                self.rows(" leading=", leading);
            }
        }
    }

    #[inline(never)]
    fn follow_ref(&mut self, prefix: &str, r: FollowRef) {
        self.s(prefix);
        match r {
            FollowRef::File(o) => self.su("file o", o.0),
            FollowRef::Made { element, position } => {
                self.su("made e", element.0);
                self.su(" position=", position);
            }
            FollowRef::Presentation => self.s("presentation"),
        }
    }

    #[inline(never)]
    fn hex8(&mut self, prefix: &str, value: u32) {
        self.s(prefix);
        if !self.err && write!(self.out, "{value:08x}").is_err() {
            self.err = true;
        }
    }

    #[inline(never)]
    fn num(&mut self, n: f64) {
        if !self.err && number(self.out, n).is_err() {
            self.err = true;
        }
    }

    #[inline(never)]
    fn quoted(&mut self, s: &str) {
        if !self.err && quote(self.out, s).is_err() {
            self.err = true;
        }
    }

    #[inline(never)]
    fn val(&mut self, v: &Value) {
        if !self.err && value(self.out, v).is_err() {
            self.err = true;
        }
    }

    #[inline(never)]
    fn timing_half(&mut self, half: TimingHalf) {
        if self.err {
            return;
        }
        let res = match half.curve {
            TimingCurve::CubicBezier([x1, y1, x2, y2]) => {
                write!(self.out, "{}ms:cubic({x1},{y1},{x2},{y2})", half.duration_ms)
            }
            TimingCurve::SpringBounce { duration_ms, bounce } => {
                write!(self.out, "{duration_ms}ms:spring({bounce})")
            }
            TimingCurve::SpringPhysics { stiffness, damping, mass } => {
                write!(self.out, "{}ms:spring({stiffness},{damping},{mass})", half.duration_ms)
            }
        };
        if res.is_err() {
            self.err = true;
        }
    }

    #[inline(never)]
    fn timing(&mut self, prefix: &str, timing: PresentationTiming) {
        self.s(prefix);
        self.timing_half(timing.enter);
        self.s("/");
        self.timing_half(timing.exit);
    }

    #[inline(never)]
    fn engine_value(&mut self, value: &EngineValue) {
        match value {
            EngineValue::Number(n) => {
                if !self.err && write!(self.out, "number {n:?}#{:08x}", n.to_bits()).is_err() {
                    self.err = true;
                }
            }
            EngineValue::Unsigned(n) => self.su("unsigned ", *n),
            EngineValue::Bool(b) => self.boolean("bool ", *b),
            EngineValue::Color(c) => self.hex8("color 0x", *c),
            EngineValue::Text(s) => self.su("text s", s.0),
            EngineValue::Bytes(bytes) => {
                self.s("bytes ");
                for byte in bytes {
                    if self.err {
                        return;
                    }
                    if write!(self.out, "{byte:02x}").is_err() {
                        self.err = true;
                        return;
                    }
                }
            }
            EngineValue::Object(p) => self.su("object ", *p),
            EngineValue::Asset(s) => self.su("asset s", s.0),
        }
    }

    #[inline(never)]
    fn value_kind(&mut self, kind: ValueKind) {
        let plain = match kind {
            ValueKind::Number => "number",
            ValueKind::Size => "size",
            ValueKind::Fraction => "fraction",
            ValueKind::Unsigned => "unsigned",
            ValueKind::Bool => "bool",
            ValueKind::Color => "color",
            ValueKind::Faded => "faded",
            ValueKind::Text => "text",
            ValueKind::TextRole => "text_role",
            ValueKind::Role => "role",
            ValueKind::Enablable => "enablable",
            ValueKind::CheckState => "check_state",
            ValueKind::FocusFlags => "focus_flags",
            ValueKind::PlatformOpacity => "platform_opacity",
            ValueKind::PlatformDisplay => "platform_display",
            ValueKind::Weight => "weight",
            ValueKind::LineHeight => "line_height",
            ValueKind::Share => "share",
            ValueKind::SizeKind => "size_kind",
            ValueKind::BasisKind => "basis_kind",
            ValueKind::FlexShrink => "flex_shrink",
            ValueKind::FlexBasisLength => "flex_basis_length",
            ValueKind::LimitKind => "limit_kind",
            ValueKind::InsetKind => "inset_kind",
            ValueKind::ImageAsset => "image_asset",
            ValueKind::VideoAsset => "video_asset",
            ValueKind::PlaybackRate => "playback_rate",
            ValueKind::FlightKey => "flight_key",
            ValueKind::Points(m) => {
                self.measure("points ", m);
                return;
            }
            ValueKind::Percent(m) => {
                self.measure("percent ", m);
                return;
            }
            ValueKind::Keyword(words) => {
                let word = match words {
                    Keywords::Direction => "direction",
                    Keywords::Justify => "justify",
                    Keywords::Align => "align",
                    Keywords::AlignSelf => "align_self",
                    Keywords::TextAlign => "text_align",
                    Keywords::Visibility => "visibility",
                    Keywords::BorderStyle => "border_style",
                    Keywords::Overflow => "overflow",
                    Keywords::TextDecoration => "text_decoration",
                    Keywords::TextOverflow => "text_overflow",
                    Keywords::WhiteSpaceWrap => "white_space_wrap",
                    Keywords::WhiteSpace => "white_space",
                    Keywords::TextTransform => "text_transform",
                };
                self.ss("keyword ", word);
                return;
            }
            ValueKind::Face(table) => {
                self.su("face ", table);
                return;
            }
            ValueKind::GradientStop { stop, after } => {
                self.su("gradient_stop stop:", stop);
                self.boolean(",after:", after);
                return;
            }
            ValueKind::Shadow(part) => {
                let name = match part {
                    ShadowPart::Color => "color",
                    ShadowPart::OffsetX => "offset_x",
                    ShadowPart::OffsetY => "offset_y",
                    ShadowPart::Blur => "blur",
                    ShadowPart::Spread => "spread",
                };
                self.ss("shadow ", name);
                return;
            }
            ValueKind::Filter(part) => {
                let name = match part {
                    FilterPart::Blur => "blur",
                    FilterPart::Brightness => "brightness",
                    FilterPart::Contrast => "contrast",
                    FilterPart::Saturate => "saturate",
                    FilterPart::Grayscale => "grayscale",
                    FilterPart::HueRotate => "hue_rotate",
                    FilterPart::Sepia => "sepia",
                    FilterPart::Invert => "invert",
                    FilterPart::DropShadowOffsetX => "drop_shadow_offset_x",
                    FilterPart::DropShadowOffsetY => "drop_shadow_offset_y",
                    FilterPart::DropShadowBlur => "drop_shadow_blur",
                    FilterPart::DropShadowColor => "drop_shadow_color",
                    FilterPart::BackdropBlur => "backdrop_blur",
                    FilterPart::BackdropBrightness => "backdrop_brightness",
                    FilterPart::BackdropContrast => "backdrop_contrast",
                    FilterPart::BackdropSaturate => "backdrop_saturate",
                };
                self.ss("filter ", name);
                return;
            }
        };
        self.s(plain);
    }

    #[inline(never)]
    fn measure(&mut self, prefix: &str, m: Measure) {
        self.s(prefix);
        self.su("side:", u32::from(m.side));
        self.boolean(",floor:", m.floor);
    }

    #[inline(never)]
    fn constant_row(&mut self, table: &str, i: usize, property: u16, val: &EngineValue) -> fmt::Result {
        self.row(table, i);
        self.su(" property=", u32::from(property));
        self.s(" value=");
        self.engine_value(val);
        self.nl()
    }

    #[inline(never)]
    fn part_row(&mut self, table: &str, i: usize, kind: u16, start: u32, len: u32) -> fmt::Result {
        self.row(table, i);
        self.su(" kind=", u32::from(kind));
        self.rows_raw(" constants=", start, len);
        self.nl()
    }

    #[inline(never)]
    fn event_row(&mut self, table: &str, i: usize, row: EventRowFields) -> fmt::Result {
        self.row(table, i);
        self.su(" component=c", row.component);
        self.su(" object=o", row.object);
        self.su(" event=s", row.event);
        self.su(" values=t", row.values);
        self.does(" does=", row.does);
        self.rows_raw(" arguments=", row.args_start, row.args_len);
        self.nl()
    }

    #[inline(never)]
    fn quoted_asset(&mut self, prefix: &str, path: &str) -> fmt::Result {
        self.s(prefix);
        self.quoted(path);
        self.nl()
    }

    #[inline(never)]
    fn sized_asset(&mut self, prefix: &str, path: &str, width: u32, height: u32) -> fmt::Result {
        self.s(prefix);
        self.quoted(path);
        self.su(" ", width);
        self.su("x", height);
        self.nl()
    }
}

/// Shared fields for `engine_event` and `handler` dump rows.
struct EventRowFields {
    component: u32,
    object: u32,
    event: u32,
    values: u32,
    does: Does,
    args_start: u32,
    args_len: u32,
}

fn write_dump(out: &mut dyn Write, t: &Tables) -> fmt::Result {
    let mut w = Out::new(out);
    let h = &t.header;
    w.su("header level=", h.level);
    w.su(" app=s", h.app.0);
    w.su(" experience=s", h.experience.0);
    w.su(" version=", h.version);
    w.yn(" needs_server=", h.needs_server);
    // Written only for a server program, so every Experience plan keeps the
    // dump, and so the name, it had before there were two kinds.
    if h.kind != PlanKind::Experience {
        w.ss(" kind=", h.kind.name());
    }
    w.nl()?;
    for (i, s) in t.strings.iter().enumerate() {
        w.row("string", i);
        w.s(" ");
        w.quoted(s);
        w.nl()?;
    }
    for (i, v) in t.data.iter().enumerate() {
        w.row("data", i);
        w.s(" ");
        w.val(v);
        w.nl()?;
    }
    for (i, kind) in t.types.iter().enumerate() {
        w.row("type", i);
        w.s(" ");
        match kind {
            TypeKind::Number => w.s("number"),
            TypeKind::Boolean => w.s("boolean"),
            TypeKind::Text => w.s("text"),
            TypeKind::Duration => w.s("duration"),
            TypeKind::Moment => w.s("moment"),
            TypeKind::Enum { values } => w.rows("enum values=", *values),
            TypeKind::Shape { fields, label } => {
                w.rows("shape fields=", *fields);
                if let Some(label) = label {
                    w.su(" label=s", label.0);
                }
            }
            TypeKind::List(item) => w.su("list of=t", item.0),
            TypeKind::Optional(item) => w.su("optional of=t", item.0),
            TypeKind::Map { key, value } => {
                w.su("map key=t", key.0);
                w.su(" value=t", value.0);
            }
            TypeKind::TaggedEnum { variants } => w.rows("tagged_enum variants=", *variants),
        }
        w.nl()?;
    }
    for (i, f) in t.fields.iter().enumerate() {
        w.row("field", i);
        w.su(" shape=t", f.shape.0);
        w.su(" name=s", f.name.0);
        w.su(" type=t", f.ty.0);
        if let Some(label) = f.label {
            w.su(" label=s", label.0);
        }
        w.nl()?;
    }
    // A line only for each rule, so a plan with none dumps as it did
    // before there were rules.
    for (i, rule) in t.rules.iter().enumerate() {
        w.row("rule", i);
        w.su(" field=", rule.field.0);
        w.s(" ");
        match rule.kind {
            RuleKind::Required => w.s("required"),
            RuleKind::Format(format) => w.ss("format=", format.name()),
            RuleKind::Least(n) => {
                w.s("least=");
                w.num(n);
            }
            RuleKind::Most(n) => {
                w.s("most=");
                w.num(n);
            }
        }
        w.nl()?;
    }
    for (i, v) in t.enum_values.iter().enumerate() {
        w.row("enum_value", i);
        w.su(" of=t", v.of.0);
        w.su(" name=s", v.name.0);
        w.nl()?;
    }
    for (i, v) in t.variants.iter().enumerate() {
        w.row("variant", i);
        w.su(" enum=t", v.enum_ty.0);
        w.su(" name=s", v.name.0);
        w.rows(" fields=", v.fields);
        w.nl()?;
    }
    for (i, f) in t.variant_fields.iter().enumerate() {
        w.row("variant_field", i);
        w.su(" variant=v", f.variant.0);
        w.su(" name=s", f.name.0);
        w.su(" type=t", f.ty.0);
        w.nl()?;
    }
    for (i, f) in t.features.iter().enumerate() {
        w.row("feature", i);
        w.su(" name=s", f.name.0);
        w.nl()?;
    }
    for (i, s) in t.slots.iter().enumerate() {
        w.row("slot", i);
        w.su(" name=s", s.name.0);
        w.su(" type=t", s.ty.0);
        w.code(" start=", s.start);
        w.yn(" record=", s.in_record);
        // Written only for a saved slot, so a plan with none keeps its name.
        if s.saved {
            w.s(" saved=yes");
        }
        // Written only for a slot the author marked, so a plan with none
        // keeps its name.
        if s.persist {
            w.s(" persist=yes");
        }
        w.nl()?;
    }
    for (i, d) in t.derives.iter().enumerate() {
        w.row("derive", i);
        w.su(" name=s", d.name.0);
        w.su(" type=t", d.ty.0);
        w.code(" body=", d.body);
        w.yn(" fact=", d.fact);
        w.nl()?;
    }
    for (i, a) in t.actions.iter().enumerate() {
        w.row("action", i);
        w.su(" name=s", a.name.0);
        w.su(" params=t", a.params.0);
        w.rows(" writes=", a.writes);
        w.code(" body=", a.body);
        w.ss(" home=", a.home.name());
        w.nl()?;
    }
    for (i, row) in t.writes.iter().enumerate() {
        w.row("write", i);
        w.su(" action=a", row.action.0);
        w.su(" slot=v", row.slot.0);
        w.nl()?;
    }
    for (i, c) in t.components.iter().enumerate() {
        w.row("component", i);
        w.su(" name=s", c.name.0);
        w.rows(" props=", c.props);
        w.rows(" slots=", c.slots);
        w.rows(" actions=", c.actions);
        w.rows(" bindings=", c.bindings);
        w.su(" objects=", c.objects);
        w.su(" root=o", c.root.0);
        w.nl()?;
        // A component with no view rows dumps as it did before they were
        // columns, so its plan keeps its name.
        if c.regions.len != 0 || c.inputs.len != 0 || c.engine_events.len != 0 {
            w.row("component_view", i);
            w.rows(" regions=", c.regions);
            w.rows(" inputs=", c.inputs);
            w.rows(" engine_events=", c.engine_events);
            w.nl()?;
        }
        if c.canvas != 0 {
            w.row("component_canvas", i);
            w.hex8(" argb=", c.canvas);
            w.nl()?;
        }
        if c.system_bars != crate::flow::ComponentSystemBars::default() {
            w.row("component_system_bars", i);
            w.ss(" status=", c.system_bars.status_bar.as_str());
            w.ss(" home=", c.system_bars.home_bar.as_str());
            w.ss(
                " scheme=",
                match c.system_bars.root_color_scheme {
                    crate::flow::RootColorScheme::None => "None",
                    crate::flow::RootColorScheme::Light => "Light",
                    crate::flow::RootColorScheme::Dark => "Dark",
                },
            );
            w.hex8(" light=", c.system_bars.root_backdrop_light);
            w.hex8(" dark=", c.system_bars.root_backdrop_dark);
            w.nl()?;
        }
    }
    for (i, p) in t.props.iter().enumerate() {
        w.row("prop", i);
        w.su(" component=c", p.component.0);
        w.su(" name=s", p.name.0);
        match p.ty {
            PropType::Value(ty) => w.su(" type=value t", ty.0),
            PropType::Action(ty) => w.su(" type=action t", ty.0),
        }
        w.nl()?;
    }
    for (i, v) in t.component_slots.iter().enumerate() {
        w.row("component_slot", i);
        w.su(" component=c", v.component.0);
        w.su(" name=s", v.name.0);
        w.su(" type=t", v.ty.0);
        w.code(" start=", v.start);
        w.nl()?;
    }
    for (i, a) in t.component_actions.iter().enumerate() {
        w.row("component_action", i);
        w.su(" component=c", a.component.0);
        w.su(" name=s", a.name.0);
        w.su(" params=t", a.params.0);
        w.code(" body=", a.body);
        w.nl()?;
    }
    for (i, b) in t.bindings.iter().enumerate() {
        let when = match b.when {
            When::Changes => "changes",
            When::EveryFrame => "every_frame",
        };
        w.row("binding", i);
        w.su(" component=c", b.component.0);
        w.su(" object=o", b.object.0);
        w.su(" key=s", b.key.0);
        w.code(" value=", b.value);
        w.ss(" when=", when);
        w.nl()?;
    }
    for (i, r) in t.regions.iter().enumerate() {
        w.row("region", i);
        w.su(" component=c", r.component.0);
        w.ss(" kind=", r.kind.name());
        w.opt_code(" subject=", r.subject);
        w.opt_code(" key=", r.key);
        w.opt_id(" item=", "t", r.item.map(|ty| ty.0));
        w.su(" object=o", r.object.0);
        w.boolean(" reset=", r.reset);
        w.rows(" arms=", r.arms);
        w.seat(" seat=", r.seat);
        w.nl()?;
    }
    for (i, a) in t.arms.iter().enumerate() {
        w.row("arm", i);
        w.su(" region=r", a.region.0);
        w.ss(" route=", a.route.name());
        match a.shows {
            Shows::Object(o) => w.su(" shows=object o", o.0),
            Shows::Component { component, props } => {
                w.su(" shows=component c", component.0);
                w.rows(" props=", props);
            }
        }
        w.rows(" site=", a.site);
        if let Some(slot) = a.slot {
            w.su(" slot=c", slot.component.0);
            w.rows(" slot_props=", slot.props);
        }
        w.nl()?;
    }
    for (i, one) in t.object_arms.iter().enumerate() {
        w.row("object_arm", i);
        w.su(" component=c", one.component.0);
        w.su(" object=o", one.object.0);
        w.su(" arm=m", one.arm.0);
        w.nl()?;
    }
    for (i, e) in t.elements.iter().enumerate() {
        w.row("element", i);
        w.su(" component=c", e.component.0);
        w.rows(" objects=", e.objects);
        match e.at {
            ElementAt::Arm(arm) => w.su(" at=arm m", arm.0),
            ElementAt::Instance { holder, seat } => {
                w.su(" at=instance holder=o", holder.0);
                w.seat(" seat=", Some(seat));
            }
            ElementAt::Under { element, position } => {
                w.su(" at=under e", element.0);
                w.su(" position=", position);
            }
        }
        w.nl()?;
    }
    for (i, o) in t.element_objects.iter().enumerate() {
        w.row("element_object", i);
        w.su(" kind=", u32::from(o.kind));
        w.opt_id(" parent=", "", o.parent);
        w.opt_id(" object=", "o", o.object.map(|o| o.0));
        w.rows(" constants=", o.constants);
        w.nl()?;
    }
    for (i, c) in t.constants.iter().enumerate() {
        w.constant_row("constant", i, c.property, &c.value)?;
    }
    for (i, b) in t.binding_targets.iter().enumerate() {
        w.row("binding_target", i);
        w.su(" binding=b", b.binding.0);
        w.su(" element=e", b.element.0);
        w.su(" position=", b.position);
        w.su(" property=", u32::from(b.property));
        w.s(" kind=");
        w.value_kind(b.kind);
        w.nl()?;
    }
    for (i, c) in t.site_constants.iter().enumerate() {
        w.row("site_constant", i);
        w.su(" root=", c.root);
        w.su(" position=", c.position);
        w.su(" property=", u32::from(c.property));
        w.s(" value=");
        w.engine_value(&c.value);
        w.nl()?;
    }
    for (i, s) in t.site_targets.iter().enumerate() {
        w.row("site_target", i);
        w.su(" binding=b", s.binding.0);
        w.su(" arm=m", s.arm.0);
        w.su(" root=", s.root);
        w.su(" position=", s.position);
        w.su(" property=", u32::from(s.property));
        w.s(" kind=");
        w.value_kind(s.kind);
        w.nl()?;
    }
    for (i, e) in t.exit_animations.iter().enumerate() {
        w.row("exit_animation", i);
        w.su(" element=e", e.element.0);
        w.su(" definition=", e.definition);
        w.rows(" objects=", e.objects);
        w.rows(" targets=", e.targets);
        w.nl()?;
    }
    for (i, o) in t.exit_objects.iter().enumerate() {
        w.part_row("exit_object", i, o.kind, o.constants.start, o.constants.len)?;
    }
    for (i, c) in t.exit_constants.iter().enumerate() {
        w.constant_row("exit_constant", i, c.property, &c.value)?;
    }
    for (i, t_row) in t.exit_targets.iter().enumerate() {
        w.row("exit_target", i);
        w.su(" element=e", t_row.element.0);
        w.su(" position=", t_row.position);
        w.nl()?;
    }
    for (i, f) in t.faces.iter().enumerate() {
        w.row("face", i);
        w.rows(" slots=", f.slots);
        w.nl()?;
    }
    for (i, s) in t.face_slots.iter().enumerate() {
        w.row("face_slot", i);
        w.s(" weights=");
        w.num(s.weights.0);
        w.s("..");
        w.num(s.weights.1);
        w.boolean(" italic=", s.italic);
        w.su(" asset=s", s.asset.0);
        w.nl()?;
    }
    for (i, f) in t.follows.iter().enumerate() {
        w.row("follow", i);
        w.su(" component=c", f.component.0);
        w.opt_id(" arm=", "m", f.arm.map(|a| a.0));
        w.rows(" parts=", f.parts);
        w.su(" animation=", f.animation);
        w.rows(" targets=", f.targets);
        w.follow_ref(" source=", f.source);
        w.nl()?;
    }
    for (i, p) in t.follow_parts.iter().enumerate() {
        w.part_row("follow_part", i, p.kind, p.constants.start, p.constants.len)?;
    }
    for (i, c) in t.follow_constants.iter().enumerate() {
        w.constant_row("follow_constant", i, c.property, &c.value)?;
    }
    for (i, tgt) in t.follow_targets.iter().enumerate() {
        w.row("follow_target", i);
        w.follow_ref(" target=", tgt.target);
        w.nl()?;
    }
    for (i, m) in t.motions.iter().enumerate() {
        w.row("motion", i);
        w.su(" component=c", m.component.0);
        w.opt_id(" arm=", "m", m.arm.map(|a| a.0));
        w.rows(" parts=", m.parts);
        w.su(" definition=", m.definition);
        w.rows(" targets=", m.targets);
        w.rows(" inputs=", m.inputs);
        if m.triggers.len > 0 {
            w.rows(" triggers=", m.triggers);
        }
        w.boolean(" has_events=", m.has_events);
        w.nl()?;
    }
    for (i, p) in t.motion_parts.iter().enumerate() {
        w.part_row("motion_part", i, p.kind, p.constants.start, p.constants.len)?;
    }
    for (i, c) in t.motion_constants.iter().enumerate() {
        w.constant_row("motion_constant", i, c.property, &c.value)?;
    }
    for (i, tgt) in t.motion_targets.iter().enumerate() {
        w.row("motion_target", i);
        match tgt.target {
            MotionTarget::File(o) => w.su(" target=file o", o.0),
            MotionTarget::Made { element, position } => {
                w.su(" target=made e", element.0);
                w.su(" position=", position);
            }
            MotionTarget::Part(p) => w.su(" target=part ", p),
        }
        w.nl()?;
    }
    for (i, inp) in t.motion_inputs.iter().enumerate() {
        w.row("motion_input", i);
        w.su(" input=", inp.input.0);
        w.su(" part=", inp.part);
        w.nl()?;
    }
    for (i, tr) in t.motion_triggers.iter().enumerate() {
        w.row("motion_trigger", i);
        w.su(" object=o", tr.object.0);
        w.su(" trigger=s", tr.trigger.0);
        w.su(" part=", tr.part);
        w.nl()?;
    }
    for (i, r) in t.arm_props.iter().enumerate() {
        w.row("arm_prop", i);
        w.su(" arm=m", r.arm.0);
        match r.fill {
            ArmPropFill::Value(c) => w.code(" fill=value ", c),
            ArmPropFill::Action { does, values } => {
                w.does(" fill=does ", does);
                w.rows(" values=", values);
            }
        }
        w.nl()?;
    }
    for (i, h) in t.handed.iter().enumerate() {
        w.row("handed", i);
        w.su(" fill=f", h.fill.0);
        w.code(" body=", h.body);
        w.nl()?;
    }
    for (i, n) in t.inputs.iter().enumerate() {
        w.row("input", i);
        w.su(" component=c", n.component.0);
        w.su(" object=o", n.object.0);
        w.su(" input=s", n.input.0);
        w.su(" type=t", n.ty.0);
        w.code(" value=", n.value);
        w.nl()?;
    }
    for (i, e) in t.engine_events.iter().enumerate() {
        w.event_row(
            "engine_event",
            i,
            EventRowFields {
                component: e.component.0,
                object: e.object.0,
                event: e.event.0,
                values: e.values.0,
                does: e.does,
                args_start: e.arguments.start,
                args_len: e.arguments.len,
            },
        )?;
    }
    for (i, g) in t.event_arguments.iter().enumerate() {
        w.row("event_argument", i);
        w.su(" event=n", g.event.0);
        w.code(" body=", g.body);
        w.nl()?;
    }
    for (i, r) in t.routes.iter().enumerate() {
        w.row("route", i);
        w.su(" name=s", r.name.0);
        w.su(" component=c", r.component.0);
        w.ss(" presentation=", r.presentation.name());
        w.opt_action(" close=", r.close);
        w.rows(" props=", r.props);
        w.nl()?;
    }
    for (i, r) in t.route_props.iter().enumerate() {
        w.row("route_prop", i);
        w.su(" route=p", r.route.0);
        w.fill(r.fill);
        w.nl()?;
    }
    // A plan with no router writes none of these lines.
    if let Some(router) = t.router {
        // A router with neither row an address reads writes neither, so a
        // plan with neither keeps its dump and its name; the location type
        // likewise, when the plan names none.
        w.su("router slot=v", router.slot.0);
        if let Some(ty) = router.location {
            w.su(" location=t", ty.0);
        }
        if let Some(nf) = router.notfound {
            w.su(" notfound=w", nf.0);
        }
        if let Some(nav) = router.navigate {
            w.su(" navigate=e", nav.0);
        }
        w.nl()?;
    }
    for (i, r) in t.stack_routes.iter().enumerate() {
        w.row("stack_route", i);
        w.su(" name=s", r.name.0);
        w.su(" path=s", r.path.0);
        w.rows(" params=", r.params);
        w.su(" component=c", r.component.0);
        w.ss(" presentation=", r.presentation.name());
        w.rows(" detents=", r.detents);
        match r.swipe {
            Swipe::Unsaid => w.s(" swipe=unsaid"),
            Swipe::None => w.s(" swipe=none"),
            Swipe::Control { id, mode } => {
                w.su(" swipe=s", id.0);
                match mode {
                    SwipeMode::ContentLeft => {}
                    _ => w.ss(":", mode.name()),
                }
            }
        }
        w.rows(" props=", r.props);
        // A row nested under none writes no parent, so a plan with no
        // nested rows keeps its dump and its name. A nested row writes its
        // parent, then which of its parameters fills each of the parent's.
        if let Some(p) = r.parent {
            w.su(" parent=w", p.0);
            w.s(" fills=[");
            for (j, fill) in r.fills.iter().enumerate() {
                if j > 0 {
                    w.s(",");
                }
                w.u(u64::from(*fill));
                w.finish()?;
            }
            w.s("]");
        }
        if let Some(a) = r.presentationend {
            w.su(" presentationend=a", a.0);
        }
        if let Some(tm) = r.timing {
            w.timing(" timing=", tm);
        }
        match r.surface {
            RouteSurface::Default => {}
            RouteSurface::Web => w.s(" surface=web"),
        }
        w.nl()?;
    }
    for (i, p) in t.path_params.iter().enumerate() {
        w.row("path_param", i);
        w.su(" route=w", p.route.0);
        w.su(" name=s", p.name.0);
        w.nl()?;
    }
    for (i, d) in t.detents.iter().enumerate() {
        w.row("detent", i);
        w.su(" route=w", d.route.0);
        w.ss(" detent=", d.detent.name());
        if let Detent::Points(n) | Detent::Percent(n) = d.detent {
            w.s(" ");
            w.num(n);
        }
        w.nl()?;
    }
    for (i, r) in t.stack_props.iter().enumerate() {
        w.row("stack_prop", i);
        w.su(" route=w", r.route.0);
        w.fill(r.fill);
        w.nl()?;
    }
    for (i, island) in t.islands.iter().enumerate() {
        w.row("island", i);
        w.su(" component=c", island.component.0);
        w.su(" object=o", island.object.0);
        w.su(" control_kind=", u32::from(island.control_kind));
        w.su(" appearance=", u32::from(island.appearance));
        w.su(" input_kind=", u32::from(island.input_kind));
        w.su(" maxlength=", island.maxlength);
        if island.autofocus {
            w.s(" autofocus=true");
        }
        if island.autocomplete != 0 {
            w.su(" autocomplete=", u32::from(island.autocomplete));
        }
        if island.return_key != 0 {
            w.su(" return_key=", u32::from(island.return_key));
        }
        w.nl()?;
    }
    for (i, anchor) in t.anchors.iter().enumerate() {
        w.row("anchor", i);
        w.su(" component=c", anchor.component.0);
        w.su(" object=o", anchor.object.0);
        w.su(" name=s", anchor.name.0);
        w.nl()?;
    }
    for (i, overlay) in t.overlays.iter().enumerate() {
        w.row("overlay", i);
        w.su(" component=c", overlay.component.0);
        w.su(" object=o", overlay.object.0);
        w.su(" anchor=o", overlay.anchor.0);
        w.su(" anchor_name=s", overlay.anchor_name.0);
        w.s(" placement=");
        w.s(overlay.placement.as_str());
        w.s(" offset=");
        w.num(f64::from(overlay.offset));
        if !overlay.flip {
            w.s(" flip=false");
        }
        if overlay.trap_focus {
            w.s(" trap_focus=true");
        }
        if let Some(h) = overlay.dismiss {
            w.su(" dismiss=h", h.0);
        }
        w.nl()?;
    }
    for (i, c) in t.swipe_controls.iter().enumerate() {
        w.row("swipe_control", i);
        w.su(" component=c", c.component.0);
        w.su(" id=s", c.id.0);
        w.su(" object=o", c.object.0);
        w.su(" handler=h", c.handler.0);
        w.rows(" sides=", c.sides);
        match c.disabled {
            SwipeDisabled::Never => w.s(" disabled=never"),
            SwipeDisabled::Always => w.s(" disabled=always"),
            SwipeDisabled::Bound(b) => w.su(" disabled=b", b.0),
        }
        w.nl()?;
    }
    for (i, side) in t.swipe_sides.iter().enumerate() {
        w.row("swipe_side", i);
        w.su(" control=x", side.control.0);
        w.su(" region=r", side.region.0);
        w.su(" arm=", side.arm);
        w.nl()?;
    }
    for (i, h) in t.handlers.iter().enumerate() {
        w.event_row(
            "handler",
            i,
            EventRowFields {
                component: h.component.0,
                object: h.object.0,
                event: h.event.0,
                values: h.values.0,
                does: h.does,
                args_start: h.arguments.start,
                args_len: h.arguments.len,
            },
        )?;
    }
    for (i, g) in t.arguments.iter().enumerate() {
        w.row("argument", i);
        w.su(" handler=h", g.handler.0);
        w.code(" body=", g.body);
        w.nl()?;
    }
    for (i, e) in t.entries.iter().enumerate() {
        w.row("entry", i);
        w.ss(" starts=", e.starts.name());
        match e.on {
            On::Event(name) => {
                w.su(" on=event(s", name.0);
                w.s(")");
            }
            On::Becomes(fact) => {
                w.su(" on=becomes(f", fact.0);
                w.s(")");
            }
            On::BecomesNot(fact) => {
                w.su(" on=becomes_not(f", fact.0);
                w.s(")");
            }
            On::Api => w.s(" on=api"),
            On::Rest(None) => w.s(" on=rest"),
            On::Rest(Some(task)) => {
                w.su(" on=rest(task", task.0);
                w.s(")");
            }
        }
        w.opt_code(" if=", e.if_);
        match e.frequency {
            Frequency::Always => w.s(" frequency=always"),
            Frequency::Once => w.s(" frequency=once"),
            Frequency::Every(ms) => {
                w.si(" frequency=every(", ms);
                w.s(")");
            }
        }
        w.su(" action=a", e.action.0);
        w.rows(" exits=", e.exits);
        match e.within {
            Some(ms) => w.si(" within=", ms),
            None => w.s(" within=none"),
        }
        w.opt_action(" else=", e.else_);
        if e.wait_reads.len > 0 {
            w.rows(" wait_reads=", e.wait_reads);
        }
        match e.entry_surface {
            EntrySurface::Web => w.s(" surface=web"),
            EntrySurface::Client | EntrySurface::Server => {}
        }
        w.nl()?;
        if let Some(answers) = e.answers {
            w.row("answers", i);
            w.su(" send=s", answers.send.0);
            w.opt_id(" answer=", "t", answers.answer.map(|ty| ty.0));
            w.nl()?;
        }
    }
    for (i, x) in t.exits.iter().enumerate() {
        w.row("exit", i);
        w.su(" entry=e", x.entry.0);
        w.code(" condition=", x.condition);
        w.nl()?;
    }
    for (i, wr) in t.entry_wait_reads.iter().enumerate() {
        w.row("entry_wait_read", i);
        w.su(" entry=e", wr.entry.0);
        w.su(" read=q", wr.read.0);
        w.nl()?;
    }
    if let Some(g) = t.goal {
        w.su("goal event=s", g.event.0);
        w.si(" within_ms=", g.within_ms);
        w.nl()?;
    }
    for (i, x) in t.externs.iter().enumerate() {
        w.row("extern", i);
        w.su(" name=s", x.name.0);
        w.su(" params=t", x.params.0);
        w.ss(" place=", x.place.name());
        // Written only for a declaration with an answer type; a told one has
        // none.
        if let Some(answer) = x.answer {
            w.su(" answer=t", answer.0);
        }
        // Written only for a source, so a plan with none keeps its name.
        if x.source {
            w.s(" source=yes");
        }
        // Written only when the app does not answer it, so a plan whose
        // rows the app answers keeps its name.
        match x.by {
            AnsweredBy::App => {}
            AnsweredBy::Steps => w.s(" by=steps"),
            AnsweredBy::Library(path) => w.su(" by=library s", path.0),
            AnsweredBy::Function { tool, function } => {
                w.su(" by=function s", tool.0);
                w.su(" s", function.0);
            }
        }
        w.nl()?;
    }
    for (i, m) in t.mutations.iter().enumerate() {
        w.row("mutation", i);
        w.su(" name=s", m.name.0);
        w.su(" type=t", m.ty.0);
        w.ss(" mode=", m.mode.name());
        w.opt_action(" then=", m.then);
        if m.then_takes_value {
            w.s(" then_takes_value=yes");
        }
        if m.else_action.is_some() {
            w.opt_action(" else=", m.else_action);
        }
        if m.else_takes_failure {
            w.s(" else_takes_failure=yes");
        }
        // Written only for a mutation that refreshes reads, so a plan with
        // none keeps its name.
        if m.refreshes.len > 0 {
            w.rows(" refreshes=", m.refreshes);
        }
        w.nl()?;
    }
    for (i, r) in t.refreshes.iter().enumerate() {
        w.row("refresh", i);
        w.su(" mutation=m", r.mutation.0);
        w.su(" read=q", r.read.0);
        w.nl()?;
    }
    for (i, r) in t.reads.iter().enumerate() {
        w.row("read", i);
        w.su(" name=s", r.name.0);
        w.su(" source=x", r.source.0);
        w.code(" arguments=", r.arguments);
        w.opt_code(" when=", r.when);
        w.su(" position=", r.position);
        // Written only for a transient read, so a plan with none keeps its
        // name.
        if r.transient {
            w.s(" transient=yes");
        }
        // Written only for a read that says its own answer type, so a plan
        // with none keeps its name.
        if let Some(answer) = r.answer {
            w.su(" answer=t", answer.0);
        }
        // Written only for a read with a retry policy, so a plan with none
        // keeps its name.
        if let Some(retry) = r.retry {
            w.su(" retry=backoff(", u32::from(retry.max_attempts));
            w.si(",base=", retry.base_ms);
            w.si(",max=", retry.max_ms);
            w.s(")");
        }
        w.nl()?;
    }
    for (i, p) in t.prepared.iter().enumerate() {
        w.row("prepare", i);
        w.su(" read=q", p.read.0);
        w.nl()?;
    }
    for (i, r) in t.resources.iter().enumerate() {
        w.row("resource", i);
        w.su(" name=s", r.name.0);
        w.su(" type=t", r.ty.0);
        w.ss(" from=", r.from.name());
        w.yn(" host_sets=", r.host_sets);
        w.yn(" holder=", r.holder);
        w.nl()?;
    }
    for (i, f) in t.facts.iter().enumerate() {
        w.row("fact", i);
        w.su(" name=s", f.name.0);
        w.su(" type=t", f.ty.0);
        w.su(" start=d", f.start.0);
        w.yn(" holder=", f.holder);
        // Written only for a fact that answers a call, so a plan with none
        // keeps its name.
        if let Some(call) = f.call {
            w.su(" call=s", call.library.0);
            w.su(".s", call.function.0);
            w.su(" params=t", call.params.0);
            w.rows(" arguments=", call.arguments);
        }
        w.nl()?;
    }
    for (i, k) in t.tasks.iter().enumerate() {
        w.row("task", i);
        w.su(" name=s", k.name.0);
        w.code(" when=", k.when);
        w.opt_code(" key=", k.key);
        match k.schedule {
            Schedule::After(ms) => w.si(" after=", ms),
            Schedule::AfterMoment(c) => w.code(" moment=", c),
            Schedule::Every(ms) => w.si(" every=", ms),
            Schedule::Change => w.s(" change"),
        }
        w.su(" action=a", k.action.0);
        // Written only for a task marked her phone's, so a plan with none
        // keeps its name.
        if k.phone {
            w.s(" phone=yes");
        }
        // Written only for a task that can start a record, likewise.
        if let Some(entry) = k.starts {
            w.su(" starts=e", entry.0);
        }
        // Written only for a task with a waiting condition, likewise: a
        // standing task writes none.
        if let Some(waits) = k.waits {
            w.code(" waits=", waits);
        }
        if let Some(ms) = k.within {
            w.si(" within=", ms);
        }
        if let Some(else_) = k.else_ {
            w.su(" else=a", else_.0);
        }
        w.nl()?;
    }
    for (i, h) in t.hearings.iter().enumerate() {
        w.row("hearing", i);
        w.s(" event=");
        w.quoted(&h.event);
        w.s(" values=[");
        for (j, v) in h.values.iter().enumerate() {
            if j > 0 {
                w.s(" ");
            }
            w.quoted(v);
            w.finish()?;
        }
        w.s("]");
        w.nl()?;
    }
    for (i, a) in t.assets.iter().enumerate() {
        w.row("asset", i);
        match a {
            SceneAsset::PlatformFont { italic } => {
                w.yn(" platform_font italic=", *italic);
                w.nl()?;
            }
            SceneAsset::Font { path } => w.quoted_asset(" font ", path)?,
            SceneAsset::Picture { path, width, height } => w.sized_asset(" picture ", path, *width, *height)?,
            SceneAsset::Video { path, width, height } => w.sized_asset(" video ", path, *width, *height)?,
            SceneAsset::Script { path } => w.quoted_asset(" script ", path)?,
            SceneAsset::Shader { path } => w.quoted_asset(" shader ", path)?,
            SceneAsset::Model3d { path } => w.quoted_asset(" model3d ", path)?,
            SceneAsset::Audio { path } => w.quoted_asset(" audio ", path)?,
        }
    }
    for (i, tr) in t.transitions.iter().enumerate() {
        w.row("transition", i);
        w.su(" component=c", tr.component.0);
        w.timing(" timing=", tr.timing);
        w.nl()?;
    }
    for (i, se) in t.shared_elements.iter().enumerate() {
        w.row("shared_element", i);
        w.su(" component=c", se.component.0);
        match se.target {
            SharedElementTarget::Element(e) => w.su(" target=e", e.0),
            SharedElementTarget::Use(a) => w.su(" target=a", a.0),
        }
        match se.key {
            SharedElementKey::Static(s) => w.su(" key=s", s.0),
            SharedElementKey::Binding(b) => w.su(" key=b", b.0),
        }
        let size_mode = match se.size_mode {
            FlightSizeMode::Scale => "scale",
            FlightSizeMode::Layout => "layout",
        };
        w.ss(" size=", size_mode);
        w.boolean(" solid=", se.solid);
        if let Some(corners) = se.plain_corners {
            w.s(" corners=(");
            for (idx, c) in corners.iter().enumerate() {
                if idx > 0 {
                    w.s(",");
                }
                w.num(f64::from(*c));
            }
            w.s(")");
        }
        if let Some(pose) = se.rest_pose {
            w.s(" pose=(");
            for (idx, v) in pose.iter().flatten().enumerate() {
                if idx > 0 {
                    w.s(",");
                }
                w.num(f64::from(*v));
            }
            w.s(")");
        }
        if let Some(comp) = se.transferable {
            w.su(" transferable=c", comp.0);
        }
        w.nl()?;
    }
    for (i, instr) in t.code.iter().enumerate() {
        w.row("code", i);
        w.s(" ");
        instruction(&mut w, *instr);
        w.nl()?;
    }
    Ok(())
}

/// A number in Rust's shortest form that reads back as the same number, with
/// its bits, so `-0` and `0` differ in the dump although they compare equal.
#[inline(never)]
fn number(out: &mut dyn Write, n: f64) -> fmt::Result {
    write!(out, "{n:?}#{:016x}", n.to_bits())
}

/// A text in quotes on one line, as the dump writes it: a quote and a
/// backslash escaped, a control character as its code.
pub fn write_text(out: &mut impl Write, s: &str) -> fmt::Result {
    quote(out, s)
}

/// A value on one line, as the dump writes it. A number is its shortest
/// readable form and its 16 hex digit bit pattern.
pub fn write_value(out: &mut impl Write, v: &Value) -> fmt::Result {
    value(out, v)
}

#[inline(never)]
fn quote(out: &mut dyn Write, s: &str) -> fmt::Result {
    out.write_char('"')?;
    for c in s.chars() {
        match c {
            '"' => out.write_str("\\\"")?,
            '\\' => out.write_str("\\\\")?,
            c if (c as u32) < 0x20 || c == '\u{7f}' => write!(out, "\\u{{{:x}}}", c as u32)?,
            c => out.write_char(c)?,
        }
    }
    out.write_char('"')?;
    Ok(())
}

/// A value on one line. Iterative, so any value is safe to dump.
#[inline(never)]
fn value(out: &mut dyn Write, v: &Value) -> fmt::Result {
    enum Piece<'a> {
        Value(&'a Value),
        Text(&'static str),
    }
    let mut pending = vec![Piece::Value(v)];
    while let Some(piece) = pending.pop() {
        let v = match piece {
            Piece::Text(text) => {
                out.write_str(text)?;
                continue;
            }
            Piece::Value(v) => v,
        };
        match v {
            Value::Number(n) => number(out, n.get())?,
            Value::Bool(b) => out.write_str(if *b { "true" } else { "false" })?,
            Value::Text(s) => quote(out, s)?,
            Value::None => out.write_str("none")?,
            Value::Some(inner) => {
                out.write_str("some(")?;
                pending.push(Piece::Text(")"));
                pending.push(Piece::Value(inner));
            }
            Value::Record(items) | Value::List(items) => {
                let (open, close) = if matches!(v, Value::Record(_)) { ("{", "}") } else { ("[", "]") };
                out.write_str(open)?;
                pending.push(Piece::Text(close));
                for (i, item) in items.iter().enumerate().rev() {
                    pending.push(Piece::Value(item));
                    if i > 0 {
                        pending.push(Piece::Text(", "));
                    }
                }
            }
            Value::Duration(ms) => write!(out, "duration({ms})")?,
            Value::Moment(ms) => write!(out, "moment({ms})")?,
        }
    }
    Ok(())
}

#[inline(never)]
fn instruction(w: &mut Out<'_>, instr: Instr) {
    enum Op {
        Text(&'static str),
        One(&'static str, u32),
        Two(&'static str, u32, &'static str, u32),
        Number(f64),
        Bool(bool),
        I64(&'static str, i64),
        Call(u16),
        Go(u32, bool),
        Env(EnvField),
    }

    let op = match instr {
        Instr::None => Op::Text("none"),
        Instr::Some => Op::Text("some"),
        Instr::Item => Op::Text("item"),
        Instr::Add => Op::Text("add"),
        Instr::Subtract => Op::Text("subtract"),
        Instr::Multiply => Op::Text("multiply"),
        Instr::Divide => Op::Text("divide"),
        Instr::Remainder => Op::Text("remainder"),
        Instr::Negate => Op::Text("negate"),
        Instr::Equal => Op::Text("equal"),
        Instr::NotEqual => Op::Text("not_equal"),
        Instr::Less => Op::Text("less"),
        Instr::LessOrEqual => Op::Text("less_or_equal"),
        Instr::Greater => Op::Text("greater"),
        Instr::GreaterOrEqual => Op::Text("greater_or_equal"),
        Instr::Not => Op::Text("not"),
        Instr::Concat => Op::Text("concat"),
        Instr::Unwrap => Op::Text("unwrap"),
        Instr::Return => Op::Text("return"),
        Instr::EndRegion => Op::Text("end_region"),
        Instr::Haptic { has_intensity: true } => Op::Text("haptic intensity"),
        Instr::Haptic { has_intensity: false } => Op::Text("haptic"),
        Instr::Back => Op::Text("back"),
        Instr::Dismiss => Op::Text("dismiss"),
        Instr::Exit => Op::Text("exit"),
        Instr::Answer => Op::Text("answer"),
        Instr::Now => Op::Text("now"),
        Instr::AppOpen => Op::Text("app_open"),
        Instr::Clear => Op::Text("clear"),
        Instr::Since => Op::Text("since"),
        Instr::SinceFact(FactRef::AppOpen) => Op::Text("since_fact app_open"),
        Instr::SinceFact(FactRef::Clear) => Op::Text("since_fact clear"),
        Instr::SinceFact(FactRef::Host(f)) => Op::One("since_fact f", f.0),
        Instr::SinceFact(FactRef::Derive(d)) => Op::One("since_fact r", d.0),
        Instr::Router(RouterOp::Path { route, count }) => Op::Two("path w", route.0, " ", u32::from(count)),
        Instr::Router(RouterOp::EntryParam(n)) => Op::One("entry_param ", u32::from(n)),
        Instr::Router(RouterOp::Query(s)) => Op::One("router_query s", s.0),
        Instr::Router(op) => Op::Text(op.name()),
        Instr::Text(s) => Op::One("text s", s.0),
        Instr::Const(d) => Op::One("const d", d.0),
        Instr::Record(n) => Op::One("record ", u32::from(n)),
        Instr::List(n) => Op::One("list ", u32::from(n)),
        Instr::Slot(s) => Op::One("slot v", s.0),
        Instr::Derive(d) => Op::One("derive r", d.0),
        Instr::Param(p) => Op::One("param ", u32::from(p)),
        Instr::Own(n) => Op::One("own ", u32::from(n)),
        Instr::Prop(n) => Op::One("prop ", u32::from(n)),
        Instr::Local(l) => Op::One("local ", u32::from(l)),
        Instr::SetLocal(l) => Op::One("set_local ", u32::from(l)),
        Instr::Field(i) => Op::One("field ", u32::from(i)),
        Instr::Valid(ty) => Op::One("valid t", ty.0),
        Instr::Problem(field) => Op::One("problem field=", field.0),
        Instr::Jump(t) => Op::One("jump ", t),
        Instr::JumpIfFalse(t) => Op::One("jump_if_false ", t),
        Instr::JumpIfNone(t) => Op::One("jump_if_none ", t),
        Instr::StoreSlot(s) => Op::One("store_slot v", s.0),
        Instr::StoreOwn(n) => Op::One("store_own ", u32::from(n)),
        Instr::CallProp(n) => Op::One("call_prop ", u32::from(n)),
        Instr::Send(x) => Op::One("send x", x.0),
        Instr::ClearMutation(m) => Op::One("clear_mutation m", m.0),
        Instr::Mutation(m) => Op::One("mutation m", m.0),
        Instr::MutationPending(m) => Op::One("mutation_pending m", m.0),
        Instr::MutationFailed(m) => Op::One("mutation_failed m", m.0),
        Instr::Refresh(r) => Op::One("refresh q", r.0),
        Instr::ReadValue(r) => Op::One("read q", r.0),
        Instr::ReadPending(r) => Op::One("read_pending q", r.0),
        Instr::ReadFailed(r) => Op::One("read_failed q", r.0),
        Instr::ReadCurrent(r) => Op::One("read_current q", r.0),
        Instr::Resource(r) => Op::One("resource u", r.0),
        Instr::Fact(f) => Op::One("fact f", f.0),
        Instr::Map { item, len } => Op::Two("map local=", u32::from(item), " len=", len),
        Instr::Filter { item, len } => Op::Two("filter local=", u32::from(item), " len=", len),
        Instr::Fire { object, trigger } => Op::Two("fire o", object.0, " s", trigger.0),
        Instr::SendInto { ext, mutation } => Op::Two("send_into x", ext.0, " m", mutation.0),
        Instr::MutationFailure { mutation, ty } => Op::Two("mutation_failure m", mutation.0, " t", ty.0),
        Instr::ReadFailure { read, ty } => Op::Two("read_failure q", read.0, " t", ty.0),
        Instr::ResourceState { resource, ty } => Op::Two("resource_state u", resource.0, " t", ty.0),
        Instr::Number(n) => Op::Number(n),
        Instr::Bool(b) => Op::Bool(b),
        Instr::Duration(ms) => Op::I64("duration ", ms),
        Instr::Moment(ms) => Op::I64("moment ", ms),
        Instr::Call(n) => Op::Call(n),
        Instr::Go { route, replace } => Op::Go(route.0, replace),
        Instr::Env(field) => Op::Env(field),
    };

    match op {
        Op::Text(name) => w.s(name),
        Op::One(prefix, val) => w.su(prefix, val),
        Op::Two(p1, v1, p2, v2) => {
            w.su(p1, v1);
            w.su(p2, v2);
        }
        Op::Number(n) => {
            w.s("number ");
            w.num(n);
        }
        Op::Bool(b) => w.boolean("boolean ", b),
        Op::I64(prefix, n) => w.si(prefix, n),
        Op::Call(n) => {
            w.su("call ", u32::from(n));
            if let Some(builtin) = Builtin::from_number(n) {
                w.ss(" ", builtin.name());
            }
        }
        Op::Go(route, replace) => {
            w.su("go p", route);
            w.boolean(" replace=", replace);
        }
        Op::Env(field) => {
            w.s("env ");
            if !w.err && write!(w.out, "{field}").is_err() {
                w.err = true;
            }
        }
    }
}
