//! What the host says of the world a record runs in, and how a session
//! turns it into what the record knows.
//!
//! A phone's host knows what no plan can: whether the person is in the app
//! (`here`), whether anything else is in the way on the device (`clear`),
//! what the device says of itself (`device`: its connection and whether
//! the person asked for less motion), and what the person's clock shows. The host says each ([`World`]); the session holds
//! what it said, and every record it starts knows it from its first step
//! ([`World::known`]). While a record is open the session tells it each
//! change as a `known` event.
//!
//! - `here` and `clear` are true until the host says otherwise.
//! - `device` is a resource typed by a shape of booleans
//!   (`nux_client_host::device_resource`): `onLine` says whether the device
//!   has a connection, and `prefersReducedMotion` whether the person asked
//!   it for less motion, which is the environment's `reduce_motion`, false
//!   until the host hands one in. Until the host says the connection, the
//!   record holds `device` as the plan starts it.
//! - Each `next HH:MM` resource is the next moment, after the moment the
//!   record works it out, that the person's clock shows that time
//!   ([`Clock`]): her local time, which only the host can read. The
//!   session works each out again before each wake and each change of
//!   presence it delivers, at that delivery's moment, the steps of a
//!   catch-up included, and when the host hands in a new clock (she
//!   changed time zone). With no clock handed in, each stays as the plan
//!   starts it.
//! - What the host holds for the plan's reads in place of a server
//!   ([`Held`]): none until the host hands it in. A start begins with the
//!   held answers the device last heard from the server first, and with
//!   these only for the reads those leave out (`Session::held`).
//! - What a host with no store of its own replies to a read of a product
//!   ([`product_on_sale`]): one product the person has not bought.
//!
//! A name of the plan's that is none of these is left as the plan starts
//! it, so the world fits any plan.

use primer_plan::compact_map::CompactMap;

use nux_client_host::device_resource::{self, DEVICE, DeviceSays};
use nux_machine::{Held, HeldAnswer, Known, KnownFact, KnownItem, Moment, ResourceState, parse_moment_text};
use primer_plan::limits::{MAX_VALUE_DEPTH, MAX_VALUE_SIZE};
use primer_plan::{AnsweredBy, Number, Place as PlanPlace, Plan, ReadId, ResourceId, ResourceRow, RowId, SlotId, Tables, TypeId, TypeKind, Value};

use crate::SlotValue;

/// The person's clock, read by the host: when it next shows a time of
/// day. Only the host knows her time zone and its rules, so the session
/// asks it each time it works out a `next HH:MM` resource.
pub trait Clock {
    /// The first moment after `after` (not at it) at which the person's
    /// clock shows `hour`:`minute`, hours 0 to 23 and minutes 0 to 59, or
    /// none when the host cannot say.
    fn next_time_of_day(&self, after: Moment, hour: u8, minute: u8) -> Option<Moment>;
}

/// A millisecond count: a minute, an hour, a day.
const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// A clock that reads UTC: the clock of a host that cannot read the
/// person's own, such as a test, or the editor showing an Experience.
pub struct Utc;

impl Clock for Utc {
    /// The first moment after `after` whose time of day, in UTC, is
    /// `hour`:`minute`.
    fn next_time_of_day(&self, after: Moment, hour: u8, minute: u8) -> Option<Moment> {
        let time = i64::from(hour).checked_mul(HOUR)?.checked_add(i64::from(minute).checked_mul(MINUTE)?)?;
        let day = after.0.checked_div_euclid(DAY)?.checked_mul(DAY)?;
        let today = day.checked_add(time)?;
        let at = if today > after.0 { today } else { today.checked_add(DAY)? };
        Some(Moment(at))
    }
}

/// What the server holds, as a record starts, for a person who has never
/// paid: each read of `nuxie/person`'s source `customer` holds a customer
/// on the `"free"` plan, and each read of its `access` holds `false`. A
/// read is found by the source it asks, never by the program's name for
/// it; a `customer` read whose stated shape has no text field `plan` is
/// left asked, and so is every other read.
pub fn free_person(plan: &Plan) -> Held {
    let t = plan.tables();
    let answers = each_read_of(t, PERSON, |read, source| match source {
        "customer" => t.read_answer(read).and_then(|ty| on_free_plan(t, ty)),
        "access" => Some(Value::Bool(false)),
        _ => None,
    });
    Held { answers }
}

/// What the server holds, as a record starts, for a person in the first
/// case of every experiment: each read of `nuxie/experiments`'s source
/// `assigned` whose answer is an enum (or an option of an enum, for an
/// experiment with a holdout) holds that enum's first case, the first value
/// the read writes ([`empty`]). A read whose answer is neither is left asked.
pub fn first_cases(plan: &Plan) -> Held {
    let t = plan.tables();
    let answers = each_read_of(t, EXPERIMENTS, |read, source| {
        let ty = t.read_answer(read).filter(|_| source == "assigned")?;
        match t.type_kind(ty)? {
            TypeKind::Enum { .. } => empty(t, ty),
            TypeKind::Optional(inner) if matches!(t.type_kind(*inner), Some(TypeKind::Enum { .. })) => empty(t, *inner).map(Value::some),
            _ => None,
        }
    });
    Held { answers }
}

/// A product a store sells, as a read of `nux/store`'s `product` is
/// answered: every field of its `Product` but the id, which is the one the
/// read asked for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StoreProduct {
    pub title: &'static str,
    pub price: &'static str,
    pub period: &'static str,
    pub per_month: Option<&'static str>,
    pub owned: bool,
    /// Its introductory offer, when it has one.
    pub offer: Option<IntroOffer>,
}

/// A product's introductory offer, as both stores describe one: StoreKit's
/// `Product.SubscriptionOffer` with `type == .introductory`, and the first
/// pricing phase of the Google Play offer a purchase would take.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IntroOffer {
    /// How it is paid: `free_trial`, `pay_as_you_go` or `pay_up_front`
    /// (StoreKit's `paymentMode`).
    pub kind: &'static str,
    /// The price of one of its periods, as the store formats it.
    pub price: &'static str,
    /// The unit of one period: `day`, `week`, `month` or `year`.
    pub period: &'static str,
    /// How many of that unit one period is.
    pub units: f64,
    /// How many periods it lasts.
    pub periods: f64,
    /// Whether the person can take it.
    pub eligible: bool,
}

/// The names of `nux/store`'s `Product` fields that describe its
/// introductory offer, each the one place its name is spelled outside the
/// library's text (`primer-compile`'s `library/nux/store.pr`), which the
/// test `a_product_is_answered_in_the_order_its_shape_lists_its_fields`
/// holds to these. Each is a placeholder name until it is decided.
pub const OFFER: &str = "offer";
pub const OFFER_PRICE: &str = "offer_price";
pub const OFFER_PERIOD: &str = "offer_period";
pub const OFFER_UNITS: &str = "offer_units";
pub const OFFER_PERIODS: &str = "offer_periods";
pub const OFFER_ELIGIBLE: &str = "offer_eligible";

/// The product the store sells a free person, whatever product a read
/// asks for: one she has not bought, at a price a paywall can show, with
/// an introductory offer she can take, $0.99 for the first month.
pub const PRODUCT_ON_SALE: StoreProduct = StoreProduct {
    title: "Pro",
    price: "$4.99",
    period: "month",
    per_month: Some("$4.99"),
    owned: false,
    offer: Some(IntroOffer { kind: "pay_as_you_go", price: "$0.99", period: "month", units: 1.0, periods: 1.0, eligible: true }),
};

/// [`PRODUCT_ON_SALE`] with the id `id`, as the fields of the shape `ty`,
/// in its order: the reply to a read of `nux/store`'s `product`. A field
/// is found by its name; none for a type that is not a shape, or a shape
/// with a field a product does not have.
pub fn product_on_sale<'a>(t: &Tables, ty: TypeId, id: &'a str) -> Option<Vec<SlotValue<'a>>> {
    let product = PRODUCT_ON_SALE;
    let offer = |field: fn(&IntroOffer) -> SlotValue<'static>| product.offer.as_ref().map_or(SlotValue::None, field);
    t.fields_of(ty)?
        .iter()
        .map(|field| match t.string(field.name)? {
            "id" => Some(SlotValue::Text(id)),
            "title" => Some(SlotValue::Text(product.title)),
            "price" => Some(SlotValue::Text(product.price)),
            "period" => Some(SlotValue::Text(product.period)),
            "per_month" => Some(product.per_month.map_or(SlotValue::None, SlotValue::Text)),
            "owned" => Some(SlotValue::Bool(product.owned)),
            OFFER => Some(offer(|o| SlotValue::Enum(o.kind))),
            OFFER_PRICE => Some(offer(|o| SlotValue::Text(o.price))),
            OFFER_PERIOD => Some(offer(|o| SlotValue::Text(o.period))),
            OFFER_UNITS => Some(offer(|o| SlotValue::Number(o.units))),
            OFFER_PERIODS => Some(offer(|o| SlotValue::Number(o.periods))),
            OFFER_ELIGIBLE => Some(offer(|o| SlotValue::Bool(o.eligible))),
            _ => None,
        })
        .collect()
}

/// The library whose sources say who the person is.
const PERSON: &str = "nuxie/person";

/// The library whose sources say which case of an experiment she is in.
const EXPERIMENTS: &str = "nuxie/experiments";

/// The answer `answer` gives each read of a source `library` declares, by
/// the read and the source's name, where it gives one. Only a source the
/// library declares: a source of the app's own that shares a name is the
/// app's to answer.
fn each_read_of(t: &Tables, library: &str, answer: impl Fn(ReadId, &str) -> Option<Value>) -> Vec<HeldAnswer> {
    t.reads
        .iter()
        .enumerate()
        .filter_map(|(at, row)| {
            let read = ReadId(u32::try_from(at).ok()?);
            let ext = t.externs.get(row.source.index()).filter(|ext| matches!(ext.by, AnsweredBy::Library(by) if t.string(by) == Some(library)))?;
            let value = answer(read, t.string(ext.name)?)?;
            Some(HeldAnswer { read, value })
        })
        .collect()
}

/// A customer of the shape `ty` on the `"free"` plan: its field `plan`,
/// text or optional text, is `"free"`, every other field empty.
fn on_free_plan(t: &Tables, ty: TypeId) -> Option<Value> {
    let fields = t.fields_of(ty)?;
    let mut values = Vec::with_capacity(fields.len());
    let mut found = false;
    for field in fields {
        let value = match (t.string(field.name), t.type_kind(field.ty)) {
            (Some("plan"), Some(TypeKind::Text)) => Some(Value::text("free")),
            (Some("plan"), Some(TypeKind::Optional(inner))) if matches!(t.type_kind(*inner), Some(TypeKind::Text)) => Some(Value::some(Value::text("free"))),
            _ => None,
        };
        found |= value.is_some();
        values.push(match value {
            Some(value) => value,
            None => empty(t, field.ty)?,
        });
    }
    found.then_some(Value::Record(values))
}

/// What the host has said of the world. A session holds one.
pub struct World {
    /// Whether the person is in the app.
    pub(crate) here: bool,
    /// Whether nothing else is in the way on the device.
    pub(crate) clear: bool,
    /// Whether the device has a connection, once the host has said.
    pub(crate) online: Option<bool>,
    /// Whether the person has asked the device for less motion: the
    /// environment's `reduce_motion`, as the host last handed it in.
    pub(crate) reduce_motion: bool,
    /// The platform the device runs on (`"ios"`, `"android"`, `"web"`, or `""`):
    /// the environment's `platform`, as the host last handed it in.
    pub(crate) platform: String,
    /// Whether the client hardware supports haptic playback: the environment's
    /// `supports_haptics`, as the host last handed it in.
    pub(crate) supports_haptics: bool,
    /// The person's clock, once the host has handed one in.
    pub(crate) clock: Option<Box<dyn Clock>>,
    /// What the host holds for the plan's reads in place of a server, for
    /// the reads the device's own held answers leave out.
    pub(crate) held: Held,
    /// Additional host-answered fact and resource overrides supplied by a
    /// deterministic runner (such as a recording take's `given` lines).
    pub(crate) overrides: Vec<KnownItem>,
    /// Host-supplied values for app-declared `resource client` declarations
    /// (excluding runtime-owned `"device"` and `next HH:MM` resources).
    pub(crate) host_resources: CompactMap<String, Value>,
}

impl Default for World {
    fn default() -> World {
        World {
            here: true,
            clear: true,
            online: None,
            reduce_motion: false,
            platform: String::new(),
            supports_haptics: false,
            clock: None,
            held: Held::default(),
            overrides: Vec::new(),
            host_resources: CompactMap::new(),
        }
    }
}

impl World {
    /// A world in which the person is in the app, nothing else is in the
    /// way, the device's connection and the person's clock are not said,
    /// and the host holds nothing for the plan's reads.
    pub fn new() -> World {
        World::default()
    }

    /// The same, with the device's connection said.
    pub fn with_online(mut self, online: bool) -> World {
        self.online = Some(online);
        self
    }

    /// The same, with the person asking the device for less motion, or
    /// not.
    pub fn with_reduce_motion(mut self, reduce_motion: bool) -> World {
        self.reduce_motion = reduce_motion;
        self
    }

    /// The same, with the platform name (`"ios"`, `"android"`, `"web"`).
    pub fn with_platform(mut self, platform: impl Into<String>) -> World {
        self.platform = platform.into();
        self
    }

    /// The same, with hardware haptic support reported (`device.supportsHaptics`).
    pub fn with_supports_haptics(mut self, supports_haptics: bool) -> World {
        self.supports_haptics = supports_haptics;
        self
    }

    /// The same, with the person's clock.
    pub fn with_clock(mut self, clock: Box<dyn Clock>) -> World {
        self.clock = Some(clock);
        self
    }

    /// The same, with what the host holds for the plan's reads in place
    /// of a server.
    pub fn with_held(mut self, held: Held) -> World {
        self.held = held;
        self
    }

    /// The same, with a host-supplied value for a `resource client` named
    /// `name` (ignored for runtime-owned `"device"` and `next HH:MM`
    /// resources).
    pub fn with_resource(mut self, name: impl Into<String>, value: Value) -> World {
        let name = name.into();
        if name != DEVICE && time_of_day(&name).is_none() {
            self.host_resources.insert(name, value);
        }
        self
    }

    /// What a record of `plan` started at `now` knows: the plan's starting
    /// world with [`World::items`] learned. `None` only for a plan whose
    /// starting values are missing, which the loader refuses.
    pub fn known(&self, plan: &Plan, now: Moment) -> Option<Known> {
        let mut known = Known::start(plan.tables())?;
        for item in self.items(plan, now) {
            known.learn(item);
        }
        Some(known)
    }

    /// Returns `session_now` clamped up to the latest override timestamp in
    /// `self.overrides` so [`nux_machine::Record::make`] validates all known
    /// timestamps cleanly during startup readiness probing.
    pub(crate) fn probe_now(&self, session_now: Moment) -> Moment {
        let mut max_ms = session_now.0;
        for item in &self.overrides {
            let changed = match item {
                KnownItem::Fact { changed, .. } | KnownItem::Resource { changed, .. } => changed.0,
            };
            if changed > max_ms {
                max_ms = changed;
            }
        }
        Moment(max_ms)
    }

    /// Whether `self.overrides` contains an explicit override for `resource`.
    pub(crate) fn has_resource_override(&self, resource: ResourceId) -> bool {
        self.overrides
            .iter()
            .any(|item| matches!(item, KnownItem::Resource { resource: r, .. } if *r == resource))
    }

    /// Per-resource masks for `plan.tables().resources`:
    /// - `clock_dependent[res]`: `true` when `res` is a non-overridden
    ///   `next HH:MM` resource and `self.clock.is_some()` (its value changes
    ///   with `start(now)`).
    /// - `future_time_of_day[res]`: `true` when `res` is a non-overridden
    ///   `next HH:MM` resource (so direct `after(next HH:MM, ...)` is
    ///   guaranteed strictly future or `none` on a fresh start).
    pub(crate) fn clock_resource_masks(&self, plan: &Plan) -> (Vec<bool>, Vec<bool>) {
        let t = plan.tables();
        let mut clock_dependent = vec![false; t.resources.len()];
        let mut future_time_of_day = vec![false; t.resources.len()];
        let has_clock = self.clock.is_some();
        for (idx, row) in t.resources.iter().enumerate() {
            if let Ok(id) = u32::try_from(idx) {
                let res = ResourceId(id);
                let is_tod = t.string(row.name).is_some_and(|name| time_of_day(name).is_some());
                if is_tod && !self.has_resource_override(res) {
                    if let Some(slot) = future_time_of_day.get_mut(idx) {
                        *slot = true;
                    }
                    if has_clock
                        && let Some(slot) = clock_dependent.get_mut(idx)
                    {
                        *slot = true;
                    }
                }
            }
        }
        (clock_dependent, future_time_of_day)
    }

    /// Records a host-answered fact or resource override for subsequent
    /// starts, replacing any earlier override for the same fact or resource
    /// while preserving `Known::fact_holds` invariants:
    /// - a repeated `true` boolean keeps the earlier `(changed, became_true)`
    ///   pair so `became_true == Some(changed)` always holds;
    /// - a `false` boolean retains its historical `became_true` timestamp when
    ///   `<= changed`, so `since(fact)` keeps its last true moment;
    /// - non-boolean facts always clear `became_true`.
    pub(crate) fn set_override(&mut self, mut item: KnownItem) {
        if let KnownItem::Fact { fact, value, changed, became_true } = &mut item {
            let prev = self.overrides.iter().find_map(|existing| match existing {
                KnownItem::Fact { fact: f, value: prev_val, changed: prev_changed, became_true: prev_bt } if f == fact => {
                    Some((prev_val.clone(), *prev_changed, *prev_bt))
                }
                _ => None,
            });
            match value {
                Value::Bool(true) => {
                    if let Some((Value::Bool(true), prev_changed, prev_bt)) = prev {
                        let earlier = prev_bt.unwrap_or(prev_changed).0.min(changed.0);
                        *changed = Moment(earlier);
                        *became_true = Some(Moment(earlier));
                    } else {
                        *became_true = Some(*changed);
                    }
                }
                Value::Bool(false) => {
                    let incoming = became_true.filter(|bt| *bt <= *changed);
                    let carried = prev.and_then(|(prev_val, prev_changed, prev_bt)| {
                        prev_bt
                            .or_else(|| (prev_val == Value::Bool(true)).then_some(prev_changed))
                            .filter(|bt| *bt <= *changed)
                    });
                    *became_true = incoming.or(carried);
                }
                _ => {
                    *became_true = None;
                }
            }
        }
        self.overrides.retain(|existing| match (existing, &item) {
            (KnownItem::Fact { fact: a, .. }, KnownItem::Fact { fact: b, .. }) => a != b,
            (KnownItem::Resource { resource: a, .. }, KnownItem::Resource { resource: b, .. }) => a != b,
            _ => true,
        });
        self.overrides.push(item);
    }

    /// The world as `known` items, each changed at `now`, in the order a
    /// host hands them in: `here`, `clear`, then the resources the host has
    /// said, followed by any explicit overrides.
    pub fn items(&self, plan: &Plan, now: Moment) -> Vec<KnownItem> {
        let t = plan.tables();
        let mut items = vec![fact_item(KnownFact::Here, self.here, now), fact_item(KnownFact::Clear, self.clear, now)];
        for (at, row) in t.resources.iter().enumerate() {
            let (Some(name), Some(resource)) = (t.string(row.name), u32::try_from(at).ok().map(ResourceId)) else {
                continue;
            };
            let value = match time_of_day(name) {
                Some((hour, minute)) => self.next_at(now, hour, minute),
                None if name == DEVICE => self.said(t, row.ty),
                None if is_host_settable_resource(t, row) => self
                    .host_resources
                    .get(name)
                    .filter(|v| v.measure().is_some_and(|m| m.admitted_inside_some()) && t.fits(v, row.ty))
                    .cloned(),
                None => None,
            };
            if let Some(value) = value {
                items.push(KnownItem::Resource {
                    resource,
                    state: ResourceState::Ready(value),
                    changed: now,
                });
            }
        }
        for item in &self.overrides {
            items.push(match item {
                KnownItem::Fact { fact, value, changed, became_true } => KnownItem::Fact {
                    fact: *fact,
                    value: value.clone(),
                    changed: *changed,
                    became_true: match value {
                        Value::Bool(true) => Some(*changed),
                        Value::Bool(false) => became_true.filter(|bt| *bt <= *changed),
                        _ => None,
                    },
                },
                KnownItem::Resource { resource, state, changed } => KnownItem::Resource {
                    resource: *resource,
                    state: state.clone(),
                    changed: *changed,
                },
            });
        }
        items
    }

    /// Each `next HH:MM` resource worked out again at `now`, as a `known`
    /// item changed then, for each whose answer is not what `known` holds:
    /// what a device hands in when its clock has moved on. Empty when none
    /// changed, or with no clock.
    pub fn answers(&self, plan: &Plan, known: &Known, now: Moment) -> Vec<KnownItem> {
        let t = plan.tables();
        let mut items = Vec::new();
        for (at, row) in t.resources.iter().enumerate() {
            let Some((hour, minute)) = t.string(row.name).and_then(time_of_day) else {
                continue;
            };
            let (Some(resource), Some(next)) = (u32::try_from(at).ok().map(ResourceId), self.next_at(now, hour, minute)) else {
                continue;
            };
            let state = ResourceState::Ready(next);
            if known.resources.get(at).is_some_and(|held| held.state == state) {
                continue;
            }
            items.push(KnownItem::Resource { resource, state, changed: now });
        }
        items
    }

    /// The `device` resource of `plan` as the host last said it, changed at
    /// `now`: none when the plan has no such resource or the host has not
    /// said the connection.
    pub fn device(&self, plan: &Plan, now: Moment) -> Option<KnownItem> {
        self.device_with(plan, now, self.reduce_motion, self.platform.clone(), self.supports_haptics)
    }

    pub(crate) fn device_with(
        &self,
        plan: &Plan,
        now: Moment,
        reduce_motion: bool,
        platform: String,
        supports_haptics: bool,
    ) -> Option<KnownItem> {
        let t = plan.tables();
        let at = t.resources.iter().position(|row| t.string(row.name) == Some(DEVICE))?;
        let row = t.resources.get(at)?;
        let online = self.online?;
        let value = device_resource::value(
            t,
            row.ty,
            DeviceSays {
                online,
                reduce_motion,
                platform,
                supports_haptics,
            },
        )?;
        Some(KnownItem::Resource {
            resource: ResourceId(u32::try_from(at).ok()?),
            state: ResourceState::Ready(value),
            changed: now,
        })
    }

    /// `device` as a value of the shape `ty`, from what the host said:
    /// none until it has said the connection.
    fn said(&self, t: &Tables, ty: TypeId) -> Option<Value> {
        let online = self.online?;
        device_resource::value(
            t,
            ty,
            DeviceSays {
                online,
                reduce_motion: self.reduce_motion,
                platform: self.platform.clone(),
                supports_haptics: self.supports_haptics,
            },
        )
    }

    /// Host-supplied `resource client` items currently held in this world for
    /// `plan`, changed at `now` (used when resuming a standalone checkpoint so
    /// values set before `resume` propagate into the resumed record).
    pub(crate) fn host_resource_items(&self, plan: &Plan, now: Moment) -> Vec<KnownItem> {
        let t = plan.tables();
        let mut items = Vec::new();
        for (at, row) in t.resources.iter().enumerate() {
            if !is_host_settable_resource(t, row) {
                continue;
            }
            let (Some(name), Some(resource)) = (t.string(row.name), u32::try_from(at).ok().map(ResourceId)) else {
                continue;
            };
            let Some(value) = self
                .host_resources
                .get(name)
                .filter(|v| v.measure().is_some_and(|m| m.admitted_inside_some()) && t.fits(v, row.ty))
            else {
                continue;
            };
            items.push(KnownItem::Resource {
                resource,
                state: ResourceState::Ready(value.clone()),
                changed: now,
            });
        }
        items
    }

    /// The moment the clock next shows `hour`:`minute` after `now`, as the
    /// value a `next HH:MM` resource holds. None with no clock, or when the
    /// clock answers a moment that is not after `now`.
    fn next_at(&self, now: Moment, hour: u8, minute: u8) -> Option<Value> {
        let at = self.clock.as_ref()?.next_time_of_day(now, hour, minute)?;
        (at.0 > now.0).then_some(Value::Moment(at.0))
    }
}

/// Whether `row` is a host-settable `resource client` (excluding runtime-owned
/// `"device"`, `next HH:MM` clock resources, and `Place::Server` resources).
pub(crate) fn is_host_settable_resource(t: &Tables, row: &ResourceRow) -> bool {
    row.from == PlanPlace::Client
        && row.host_sets
        && t.string(row.name).is_some_and(|name| name != DEVICE && time_of_day(name).is_none())
}

/// What `known` holds of what a launch's host says ([`World::items`]:
/// `here`, `clear`, the connection, each `next HH:MM`, and every host-settable
/// `resource client`) taken from `launch`, what this launch's device knows of
/// them: the plan's start (`Loading`) until this launch's host says them. A
/// launch after a kill learns them from its own host, never from the last one's.
pub(crate) fn keep_this_launch(t: &Tables, known: &mut Known, launch: Known) {
    known.here = launch.here;
    known.clear = launch.clear;
    for ((held, now), row) in known.resources.iter_mut().zip(launch.resources).zip(&t.resources) {
        let keep = t.string(row.name).is_some_and(|name| {
            name == DEVICE || time_of_day(name).is_some() || is_host_settable_resource(t, row)
        });
        if keep {
            *held = now;
        }
    }
}

/// Maximum JSON byte length accepted by `decode_resource_json` (1 MiB).
const MAX_RESOURCE_JSON_BYTES: usize = 1_048_576;
/// Maximum JSON nesting depth accepted by `decode_resource_json`.
const MAX_JSON_DEPTH: u32 = 64;
/// Maximum total JSON AST nodes accepted by `decode_resource_json`.
const MAX_JSON_NODES: usize = 65_536;

enum JsonValue {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<JsonValue>),
    Object(CompactMap<String, JsonValue>),
}

struct JsonParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    nodes: usize,
}

impl<'a> JsonParser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            nodes: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let byte = self.bytes.get(self.pos).copied()?;
        self.pos = self.pos.checked_add(1)?;
        Some(byte)
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            let Some(next) = self.pos.checked_add(1) else {
                break;
            };
            self.pos = next;
        }
    }

    fn charge_node(&mut self) -> Option<()> {
        self.nodes = self.nodes.checked_add(1)?;
        (self.nodes <= MAX_JSON_NODES).then_some(())
    }

    fn parse_value(&mut self, depth: u32) -> Option<JsonValue> {
        if depth >= MAX_JSON_DEPTH {
            return None;
        }
        self.charge_node()?;
        self.skip_ws();
        match self.peek()? {
            b'n' => {
                self.expect_literal(b"null")?;
                Some(JsonValue::Null)
            }
            b't' => {
                self.expect_literal(b"true")?;
                Some(JsonValue::Bool(true))
            }
            b'f' => {
                self.expect_literal(b"false")?;
                Some(JsonValue::Bool(false))
            }
            b'"' => self.parse_string().map(JsonValue::String),
            b'[' => self.parse_array(depth.checked_add(1)?),
            b'{' => self.parse_object(depth.checked_add(1)?),
            b'-' | b'0'..=b'9' => self.parse_number().map(JsonValue::Number),
            _ => None,
        }
    }

    fn expect_literal(&mut self, lit: &[u8]) -> Option<()> {
        let end = self.pos.checked_add(lit.len())?;
        if self.bytes.get(self.pos..end)? != lit {
            return None;
        }
        self.pos = end;
        Some(())
    }

    fn parse_hex4(&mut self) -> Option<u16> {
        let mut out: u16 = 0;
        for _ in 0..4 {
            let b = self.bump()?;
            let digit: u16 = match b {
                b'0'..=b'9' => u16::from(b.checked_sub(b'0')?),
                b'a'..=b'f' => u16::from(b.checked_sub(b'a')?).checked_add(10)?,
                b'A'..=b'F' => u16::from(b.checked_sub(b'A')?).checked_add(10)?,
                _ => return None,
            };
            out = out.checked_mul(16)?.checked_add(digit)?;
        }
        Some(out)
    }

    fn parse_string(&mut self) -> Option<String> {
        if self.bump()? != b'"' {
            return None;
        }
        let mut out = String::new();
        let mut chunk_start = self.pos;
        while let Some(b) = self.peek() {
            match b {
                b'"' => {
                    out.push_str(self.src.get(chunk_start..self.pos)?);
                    self.pos = self.pos.checked_add(1)?;
                    return Some(out);
                }
                b'\\' => {
                    out.push_str(self.src.get(chunk_start..self.pos)?);
                    self.pos = self.pos.checked_add(1)?;
                    let esc = self.bump()?;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let code = self.parse_hex4()?;
                            if (0xD800..=0xDBFF).contains(&code) {
                                // High surrogate: must be followed by \u<low surrogate>.
                                if self.bump()? != b'\\' || self.bump()? != b'u' {
                                    return None;
                                }
                                let low = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return None;
                                }
                                let hi = u32::from(code.checked_sub(0xD800)?);
                                let lo = u32::from(low.checked_sub(0xDC00)?);
                                let scalar = hi.checked_mul(0x400)?.checked_add(lo)?.checked_add(0x10000)?;
                                out.push(char::from_u32(scalar)?);
                            } else if (0xDC00..=0xDFFF).contains(&code) {
                                return None;
                            } else {
                                out.push(char::from_u32(u32::from(code))?);
                            }
                        }
                        _ => return None,
                    }
                    chunk_start = self.pos;
                }
                0x00..=0x1F => return None,
                _ => {
                    self.pos = self.pos.checked_add(1)?;
                }
            }
        }
        None
    }

    fn parse_number(&mut self) -> Option<String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos = self.pos.checked_add(1)?;
        }
        match self.bump()? {
            b'0' => {
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return None;
                }
            }
            b'1'..=b'9' => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos = self.pos.checked_add(1)?;
                }
            }
            _ => return None,
        }
        if self.peek() == Some(b'.') {
            self.pos = self.pos.checked_add(1)?;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return None;
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos = self.pos.checked_add(1)?;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos = self.pos.checked_add(1)?;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos = self.pos.checked_add(1)?;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return None;
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos = self.pos.checked_add(1)?;
            }
        }
        self.src.get(start..self.pos).map(str::to_owned)
    }

    fn parse_array(&mut self, depth: u32) -> Option<JsonValue> {
        if self.bump()? != b'[' {
            return None;
        }
        self.skip_ws();
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos = self.pos.checked_add(1)?;
            return Some(JsonValue::Array(items));
        }
        loop {
            items.push(self.parse_value(depth)?);
            self.skip_ws();
            match self.bump()? {
                b',' => continue,
                b']' => return Some(JsonValue::Array(items)),
                _ => return None,
            }
        }
    }

    fn parse_object(&mut self, depth: u32) -> Option<JsonValue> {
        if self.bump()? != b'{' {
            return None;
        }
        self.skip_ws();
        let mut entries: CompactMap<String, JsonValue> = CompactMap::new();
        if self.peek() == Some(b'}') {
            self.pos = self.pos.checked_add(1)?;
            return Some(JsonValue::Object(entries));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            if entries.contains_key(&key) {
                return None;
            }
            self.skip_ws();
            if self.bump()? != b':' {
                return None;
            }
            let val = self.parse_value(depth)?;
            entries.insert(key, val);
            self.skip_ws();
            match self.bump()? {
                b',' => continue,
                b'}' => return Some(JsonValue::Object(entries)),
                _ => return None,
            }
        }
    }
}

fn charge_budget(remaining: &mut u32, cost: u32) -> Option<()> {
    *remaining = remaining.checked_sub(cost)?;
    Some(())
}

fn decode_json_value(
    t: &Tables,
    ty: TypeId,
    json: &JsonValue,
    depth: u32,
    remaining_size: &mut u32,
) -> Option<Value> {
    // Resource reads wrap every ready value in `Value::some`, adding 1 level
    // of depth (`admitted_inside_some`), so decoded values must stay strictly
    // below `MAX_VALUE_DEPTH`.
    if depth >= MAX_VALUE_DEPTH {
        return None;
    }
    let deeper = depth.checked_add(1)?;
    match (t.type_kind(ty)?, json) {
        (TypeKind::Optional(_), JsonValue::Null) => {
            charge_budget(remaining_size, 1)?;
            Some(Value::None)
        }
        (TypeKind::Optional(inner), other) => {
            charge_budget(remaining_size, 1)?;
            Some(Value::some(decode_json_value(t, *inner, other, deeper, remaining_size)?))
        }
        (TypeKind::Boolean, JsonValue::Bool(b)) => {
            charge_budget(remaining_size, 1)?;
            Some(Value::Bool(*b))
        }
        (TypeKind::Number, JsonValue::Number(raw)) => {
            charge_budget(remaining_size, 1)?;
            raw.parse::<f64>().ok().and_then(Number::new).map(Value::Number)
        }
        (TypeKind::Text, JsonValue::String(s)) => {
            let cost = 1u32.checked_add(u32::try_from(s.len()).ok()?)?;
            charge_budget(remaining_size, cost)?;
            Some(Value::text(s.as_str()))
        }
        (TypeKind::Enum { .. }, JsonValue::String(s)) if t.has_word(ty, s) => {
            let cost = 1u32.checked_add(u32::try_from(s.len()).ok()?)?;
            charge_budget(remaining_size, cost)?;
            Some(Value::text(s.as_str()))
        }
        (TypeKind::Duration, JsonValue::Number(raw)) => {
            charge_budget(remaining_size, 1)?;
            raw.parse::<i64>().ok().map(Value::Duration)
        }
        (TypeKind::Moment, JsonValue::Number(raw)) => {
            charge_budget(remaining_size, 1)?;
            raw.parse::<i64>().ok().map(Value::Moment)
        }
        (TypeKind::Moment, JsonValue::String(s)) => {
            charge_budget(remaining_size, 1)?;
            parse_moment_text(s).map(Value::Moment)
        }
        (TypeKind::List(item_ty), JsonValue::Array(items)) => {
            charge_budget(remaining_size, 1)?;
            if items.len() > *remaining_size as usize {
                return None;
            }
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(decode_json_value(t, *item_ty, item, deeper, remaining_size)?);
            }
            Some(Value::List(out))
        }
        (TypeKind::Shape { .. }, JsonValue::Object(entries)) => {
            let fields = t.fields_of(ty)?;
            charge_budget(remaining_size, 1)?;
            if fields.len() > *remaining_size as usize {
                return None;
            }
            let mut matched: usize = 0;
            let mut out = Vec::with_capacity(fields.len());
            for field in fields {
                let name = t.string(field.name)?;
                match entries.get(name) {
                    Some(val) => {
                        matched = matched.checked_add(1)?;
                        out.push(decode_json_value(t, field.ty, val, deeper, remaining_size)?);
                    }
                    None if matches!(t.type_kind(field.ty), Some(TypeKind::Optional(_))) => {
                        charge_budget(remaining_size, 1)?;
                        out.push(Value::None);
                    }
                    None => return None,
                }
            }
            // Reject any unknown field name (fail-closed) in O(1) without rescanning.
            if matched != entries.len() {
                return None;
            }
            Some(Value::Record(out))
        }
        (TypeKind::Map { key, value: val_ty }, JsonValue::Object(entries)) => {
            let keys = t.map_keys(*key)?;
            charge_budget(remaining_size, 1)?;
            if keys.len() > *remaining_size as usize {
                return None;
            }
            let mut matched: usize = 0;
            let mut out = Vec::with_capacity(keys.len());
            for map_key in keys {
                match entries.get(map_key) {
                    Some(val) => {
                        matched = matched.checked_add(1)?;
                        out.push(decode_json_value(t, *val_ty, val, deeper, remaining_size)?);
                    }
                    None if matches!(t.type_kind(*val_ty), Some(TypeKind::Optional(_))) => {
                        charge_budget(remaining_size, 1)?;
                        out.push(Value::None);
                    }
                    None => return None,
                }
            }
            // Reject any key that is not a declared case of the enum key type.
            if matched != entries.len() {
                return None;
            }
            Some(Value::Record(out))
        }
        (TypeKind::TaggedEnum { .. }, JsonValue::Object(entries)) => {
            let Some(JsonValue::String(tag)) = entries.get("case") else {
                return None;
            };
            let (_, variant) = t.find_variant(ty, tag)?;
            let fields = t.variant_fields_range(variant.fields)?;
            let tag_cost = 1u32.checked_add(u32::try_from(tag.len()).ok()?)?;
            charge_budget(remaining_size, 1u32.checked_add(tag_cost)?)?;
            if fields.len() > *remaining_size as usize {
                return None;
            }
            let mut matched: usize = 1;
            let mut out = Vec::with_capacity(fields.len().saturating_add(1));
            out.push(Value::text(tag.as_str()));
            for field in fields {
                let name = t.string(field.name)?;
                if name == "case" {
                    return None;
                }
                match entries.get(name) {
                    Some(val) => {
                        matched = matched.checked_add(1)?;
                        out.push(decode_json_value(t, field.ty, val, deeper, remaining_size)?);
                    }
                    None if matches!(t.type_kind(field.ty), Some(TypeKind::Optional(_))) => {
                        charge_budget(remaining_size, 1)?;
                        out.push(Value::None);
                    }
                    None => return None,
                }
            }
            if matched != entries.len() {
                return None;
            }
            Some(Value::Record(out))
        }
        _ => None,
    }
}

/// Decodes a host-supplied UTF-8 JSON payload strictly against `ty` in `t`,
/// rejecting duplicate keys, trailing data, unknown fields/enum keys,
/// non-finite numbers, or values exceeding `primer-plan`'s `admitted_inside_some`
/// limits (enforcing the size budget incrementally before allocating).
pub(crate) fn decode_resource_json(t: &Tables, ty: TypeId, json: &str) -> Option<Value> {
    if json.len() > MAX_RESOURCE_JSON_BYTES {
        return None;
    }
    let mut parser = JsonParser::new(json);
    let parsed = parser.parse_value(0)?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return None;
    }
    // Reserve 1 unit for the `Value::some` wrapper added by `Instr::Resource`.
    let mut remaining_size = MAX_VALUE_SIZE.saturating_sub(1);
    let value = decode_json_value(t, ty, &parsed, 1, &mut remaining_size)?;
    value.measure().filter(|m| m.admitted_inside_some())?;
    t.fits(&value, ty).then_some(value)
}

/// Why [`decode_reply_json`] rejected a JSON reply payload.
pub(crate) enum ReplyJsonError {
    /// Input exceeded byte/value limits, was not valid UTF-8 JSON, or had trailing bytes.
    Malformed,
    /// Valid, carryable JSON that did not match the call's declared answer type.
    Mismatch,
}

/// Checks whether a parsed [`JsonValue`] stays within `primer-plan`'s
/// `MAX_VALUE_SIZE` and `MAX_VALUE_DEPTH` limits when carried inside `Some`.
fn json_value_within_limits(root: &JsonValue) -> bool {
    let mut size: u32 = 1;
    let mut depth: u32 = 1;
    let mut pending: Vec<(&JsonValue, u32)> = vec![(root, 1)];
    while let Some((node, at)) = pending.pop() {
        depth = depth.max(at);
        if !(primer_plan::Measure { size, depth }).admitted_inside_some() {
            return false;
        }
        match node {
            JsonValue::String(s) => {
                let bytes = u32::try_from(s.len()).unwrap_or(u32::MAX);
                size = size.saturating_add(bytes);
                if !(primer_plan::Measure { size, depth }).admitted_inside_some() {
                    return false;
                }
            }
            JsonValue::Array(items) => {
                for item in items {
                    size = size.saturating_add(1);
                    if !(primer_plan::Measure { size, depth }).admitted_inside_some() {
                        return false;
                    }
                    pending.push((item, at.saturating_add(1)));
                }
            }
            JsonValue::Object(entries) => {
                for val in entries.values() {
                    size = size.saturating_add(1);
                    if !(primer_plan::Measure { size, depth }).admitted_inside_some() {
                        return false;
                    }
                    pending.push((val, at.saturating_add(1)));
                }
            }
            JsonValue::Null | JsonValue::Bool(_) | JsonValue::Number(_) => {}
        }
    }
    true
}

/// Decodes a host-supplied UTF-8 JSON reply payload strictly against `answer`
/// in `t`, returning the positional answer values expected by `Reply::Value`
/// (the shape's fields in declaration order when `answer` is a shape, or a
/// single-element vector otherwise). Supports lists, optionals, and nested
/// shapes while distinguishing malformed/oversized JSON from well-formed type
/// mismatches.
pub(crate) fn decode_reply_json(
    t: &Tables,
    answer: TypeId,
    json: &str,
) -> Result<Vec<Value>, ReplyJsonError> {
    if json.len() > MAX_RESOURCE_JSON_BYTES {
        return Err(ReplyJsonError::Malformed);
    }
    let mut parser = JsonParser::new(json);
    let parsed = parser.parse_value(0).ok_or(ReplyJsonError::Malformed)?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err(ReplyJsonError::Malformed);
    }
    if !json_value_within_limits(&parsed) {
        return Err(ReplyJsonError::Malformed);
    }
    let parts = t.answer_parts(answer).ok_or(ReplyJsonError::Mismatch)?;
    let mut remaining_size = MAX_VALUE_SIZE.saturating_sub(1);
    let value = decode_json_value(t, answer, &parsed, 1, &mut remaining_size)
        .ok_or(ReplyJsonError::Mismatch)?;
    value
        .measure()
        .filter(|m| m.admitted_inside_some())
        .ok_or(ReplyJsonError::Malformed)?;
    if !t.fits(&value, answer) {
        return Err(ReplyJsonError::Mismatch);
    }
    parts.parts(value).ok_or(ReplyJsonError::Mismatch)
}

/// Decodes a UTF-8 JSON object mapping author-marked `persist` root slot names
/// to their typed Primer values (used when resuming from a hosted web surface).
/// An empty or whitespace-only payload returns an empty list.
pub(crate) fn decode_persisted_state_json(t: &Tables, json: &str) -> Option<Vec<(SlotId, Value)>> {
    if json.trim().is_empty() {
        return Some(Vec::new());
    }
    if json.len() > MAX_RESOURCE_JSON_BYTES {
        return None;
    }
    let mut parser = JsonParser::new(json);
    let parsed = parser.parse_value(0)?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return None;
    }
    let JsonValue::Object(entries) = parsed else {
        return None;
    };
    let mut out = Vec::with_capacity(entries.len());
    for (name, raw) in &entries {
        let (idx, row) = t
            .slots
            .iter()
            .enumerate()
            .find(|(_, row)| t.string(row.name) == Some(name.as_str()))?;
        if !row.persist {
            return None;
        }
        let slot = u32::try_from(idx).ok().map(SlotId)?;
        let mut remaining_size = MAX_VALUE_SIZE;
        let value = decode_json_value(t, row.ty, raw, 0, &mut remaining_size)?;
        value.measure()?;
        if !t.fits(&value, row.ty) {
            return None;
        }
        out.push((slot, value));
    }
    primer_plan::compact_sort::sort_by_key(&mut out, |(slot, _)| slot.0);
    Some(out)
}

/// A fact's item, changed at `now`; a fact that is true became true then.
fn fact_item(fact: KnownFact, value: bool, now: Moment) -> KnownItem {
    KnownItem::Fact {
        fact,
        value: Value::Bool(value),
        changed: now,
        became_true: value.then_some(now),
    }
}

/// The hour and minute a `next HH:MM` resource's name names.
pub fn time_of_day(name: &str) -> Option<(u8, u8)> {
    let clock = name.strip_prefix("next ")?;
    let (hour, minute) = clock.split_once(':')?;
    let two_digits = |part: &str| part.len() == 2 && part.bytes().all(|byte| byte.is_ascii_digit());
    if !two_digits(hour) || !two_digits(minute) {
        return None;
    }
    let hour: u8 = hour.parse().ok()?;
    let minute: u8 = minute.parse().ok()?;
    (hour < 24 && minute < 60).then_some((hour, minute))
}

/// The empty value of a type: empty text, zero, false, none, the first
/// enum value, an empty list, and records of empty values. None for a type
/// that holds itself past the depth a value can be nested to, or one the
/// plan does not hold. The first enum value is the first word of the
/// enum's type, which lists its words as the place that holds it writes
/// them: the one rule every stand-in is made by.
pub fn empty(t: &Tables, ty: TypeId) -> Option<Value> {
    empty_at(t, ty, 0)
}

/// How deep [`empty`] goes into a type that holds a shape.
const EMPTY_DEPTH: u32 = 32;

fn empty_at(t: &Tables, ty: TypeId, depth: u32) -> Option<Value> {
    let deeper = depth.checked_add(1).filter(|depth| *depth < EMPTY_DEPTH)?;
    Some(match t.type_kind(ty)? {
        TypeKind::Number => Value::number(0.0)?,
        TypeKind::Boolean => Value::Bool(false),
        TypeKind::Text => Value::text(""),
        TypeKind::Duration => Value::Duration(0),
        TypeKind::Moment => Value::Moment(0),
        TypeKind::Enum { .. } => Value::text(t.first_word(ty)?),
        TypeKind::Shape { .. } => Value::Record(
            t.fields_of(ty)?
                .iter()
                .map(|field| empty_at(t, field.ty, deeper))
                .collect::<Option<Vec<Value>>>()?,
        ),
        TypeKind::List(_) => Value::List(Vec::new()),
        TypeKind::Optional(_) => Value::None,
        TypeKind::Map { key, value } => {
            let count = enum_count(t, *key)?;
            let one = empty_at(t, *value, deeper)?;
            Value::Record(vec![one; count])
        }
        TypeKind::TaggedEnum { .. } => {
            let first = t.variants_of(ty)?.first()?;
            let tag = t.string(first.name)?;
            let fields = t.variant_fields_range(first.fields)?;
            let mut out = Vec::with_capacity(fields.len().saturating_add(1));
            out.push(Value::text(tag));
            for field in fields {
                out.push(empty_at(t, field.ty, deeper)?);
            }
            Value::Record(out)
        }
    })
}

/// How many values an enum type has: the length of its range of rows, read
/// without reading the words.
fn enum_count(t: &Tables, ty: TypeId) -> Option<usize> {
    let TypeKind::Enum { values } = t.type_kind(ty)? else {
        return None;
    };
    Some(values.len as usize)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::arithmetic_side_effects)]

    use super::*;

    #[test]
    fn only_a_time_of_day_is_read_as_one() {
        assert_eq!(time_of_day("next 06:30"), Some((6, 30)));
        assert_eq!(time_of_day("next 23:59"), Some((23, 59)));
        for name in ["next 24:00", "next 6:30", "next 06:60", "later 06:30", "next 06-30", "next +6:30"] {
            assert_eq!(time_of_day(name), None, "{name}");
        }
    }

    /// Oracle: the clock's own arithmetic, a day of 24 hours from the
    /// start of day zero.
    #[test]
    fn the_next_evening_is_later_the_same_day_or_the_day_after() {
        let next = |now: i64| Utc.next_time_of_day(Moment(now), 18, 0);
        assert_eq!(next(9 * HOUR), Some(Moment(18 * HOUR)));
        assert_eq!(next(18 * HOUR), Some(Moment(DAY + 18 * HOUR)));
        assert_eq!(next(3 * DAY + 20 * HOUR), Some(Moment(4 * DAY + 18 * HOUR)));
        // An hour before day zero is 23:00 the day before.
        assert_eq!(next(-HOUR), Some(Moment(18 * HOUR)));
        assert_eq!(next(-7 * HOUR), Some(Moment(-6 * HOUR)));
    }

    fn plan_of(text: &str) -> Plan {
        let files = [("main.pr", text)];
        let header = primer_compile::Header { app: "app", experience: "world", version: 1 };
        primer_compile::compile_with_names(&files, "main", &header).unwrap_or_else(|refused| panic!("{}", refused.text(&files))).0
    }

    /// A free person holds an answer for `nuxie/person`'s `access`, and
    /// none for a source of the app's own that has the same name.
    #[test]
    fn only_the_person_librarys_reads_are_held() {
        let body = "event client started()\n\ncomponent Offer\n  resource pro = access(\"pro\")\n  state seen = false\n\n  on started\n    look\n\n  action look\n    seen = pro\n";
        let answers = free_person(&plan_of(&format!("use access from \"nuxie/person\"\n\n{body}"))).answers;
        assert_eq!(answers.len(), 1, "{answers:?}");
        assert_eq!(answers[0].value, Value::Bool(false));
        assert!(free_person(&plan_of(&format!("source access(name: string): boolean  needs server\n\n{body}"))).answers.is_empty());
    }

    /// Oracle: the fixture reads `enum<"calm", "sleep">`, so its first
    /// case is `"calm"`, held as that word.
    #[test]
    fn each_experiment_is_held_at_its_first_case() {
        let plan = plan_of(include_str!("../../primer-compile/fixtures/experiment/main.pr"));
        let answers = first_cases(&plan).answers;
        let [HeldAnswer { value, .. }] = &answers[..] else { panic!("one enum answer: {answers:?}") };
        assert_eq!(value, &Value::text("calm"));

        // An experiment with a holdout (`option<enum<...>>`) also holds its
        // first version in the preview run panel, wrapped in `some`.
        let with_holdout = plan_of(
            "use assigned from \"nuxie/experiments\"\n\nevent client started()\n\ncomponent Offer\n  resource headline: option<enum<\"calm\", \"sleep\">> = assigned(\"headline\", split=\"72 18\", holdout=10)\n  state seen = false\n\n  on started\n    look\n\n  action look\n    seen = headline != none\n",
        );
        let answers = first_cases(&with_holdout).answers;
        let [HeldAnswer { value, .. }] = &answers[..] else { panic!("one optional enum answer: {answers:?}") };
        assert_eq!(value, &Value::some(Value::text("calm")));
    }

    /// Oracle: `nux/store` declares `Product`'s fields as `id`, `title`,
    /// `price`, `period`, `per_month`, `owned`, then the offer's six
    /// ([`OFFER`] to [`OFFER_ELIGIBLE`]), in that order, and a reply gives a
    /// shape's fields in its order.
    #[test]
    fn a_product_is_answered_in_the_order_its_shape_lists_its_fields() {
        let plan = plan_of(
            "use product from \"nux/store\"\n\nevent client started()\n\ncomponent Offer\n  resource annual = product(ios=\"app.pro.yearly\", android=\"pro:yearly\")\n  state seen = false\n\n  on started\n    look\n\n  action look\n    seen = annual.owned\n",
        );
        let t = plan.tables();
        let declared = t.externs.iter().find(|one| t.string(one.name) == Some("product")).expect("the store's product");
        let shape = declared.answer.expect("it answers a Product");
        let names: Vec<_> = t.fields_of(shape).expect("a shape").iter().map(|field| t.string(field.name).expect("a name")).collect();
        assert_eq!(
            names,
            ["id", "title", "price", "period", "per_month", "owned", OFFER, OFFER_PRICE, OFFER_PERIOD, OFFER_UNITS, OFFER_PERIODS, OFFER_ELIGIBLE],
            "the library's `Product`, field by field"
        );
        let sale = PRODUCT_ON_SALE;
        let offer = sale.offer.expect("the product on sale has an offer");
        let expected = [
            SlotValue::Text("app.pro.yearly"),
            SlotValue::Text(sale.title),
            SlotValue::Text(sale.price),
            SlotValue::Text(sale.period),
            sale.per_month.map_or(SlotValue::None, SlotValue::Text),
            SlotValue::Bool(false),
            SlotValue::Enum("pay_as_you_go"),
            SlotValue::Text("$0.99"),
            SlotValue::Text("month"),
            SlotValue::Number(1.0),
            SlotValue::Number(1.0),
            SlotValue::Bool(true),
        ];
        assert_eq!(product_on_sale(t, shape, "app.pro.yearly").expect("every field of a product"), expected);
        assert!(offer.eligible, "the offer on sale is one she can take");
        assert!(!sale.owned && !sale.price.is_empty(), "the product on sale is not owned and has a price");
        let field = t.fields_of(shape).expect("a shape").first().expect("a field").ty;
        assert_eq!(product_on_sale(t, field, "app.pro.yearly"), None, "a type that is not a shape has no answer here");
    }

    /// Oracle: the count of reads. A shape of 10,000 fields of one enum of
    /// 100,000 words: listing the enum's words for each field to keep the
    /// first is a billion reads here, and reading each field's first word
    /// is ten thousand. Its empty value comes in moments, and is the
    /// enum's first word in each field; a map keyed by that enum holds as
    /// many empty values as the enum has words.
    #[test]
    fn a_shape_of_many_fields_of_an_enum_of_many_words_is_empty_in_linear_time() {
        const WORDS: u32 = 100_000;
        const FIELDS: u32 = 10_000;
        // By hand: the builder looks each new string up among those before it.
        let mut t = primer_plan::Builder::new("app", "empty", 1).finish();
        let words = TypeId(t.types.len() as u32);
        let start = t.enum_values.len() as u32;
        for n in 0..WORDS {
            t.enum_values.push(primer_plan::EnumValueRow { of: words, name: primer_plan::StrId(t.strings.len() as u32) });
            t.strings.push(format!("w{n}"));
        }
        t.types.push(TypeKind::Enum { values: primer_plan::Rows::new(start, WORDS) });
        let shape = TypeId(t.types.len() as u32);
        let first = t.fields.len() as u32;
        for n in 0..FIELDS {
            t.fields.push(primer_plan::FieldRow { shape, name: primer_plan::StrId(t.strings.len() as u32), ty: words, label: None });
            t.strings.push(format!("f{n}"));
        }
        t.types.push(TypeKind::Shape { fields: primer_plan::Rows::new(first, FIELDS), label: None });
        let number = TypeId(t.types.len() as u32);
        t.types.push(TypeKind::Number);
        let seats = TypeId(t.types.len() as u32);
        t.types.push(TypeKind::Map { key: words, value: number });

        let started = std::time::Instant::now();
        let value = empty(&t, shape).unwrap();
        assert!(started.elapsed().as_secs() < 5, "the empty value took {:?}", started.elapsed());
        let Value::Record(fields) = &value else { panic!("a record: {value:?}") };
        assert_eq!(fields.len(), FIELDS as usize);
        assert!(fields.iter().all(|field| *field == Value::text("w0")));
        let seated = empty(&t, seats);
        let Some(Value::Record(held)) = &seated else { panic!("a map is a record: {seated:?}") };
        assert_eq!(held.len(), WORDS as usize);
        assert!(held.iter().all(|seat| *seat == Value::number(0.0).unwrap()));
    }

    /// P2 #15 (UNIV-8281): `World::items` preserves an override's recorded
    /// `changed` and `became_true` timestamps instead of rewriting them to `now`,
    /// so giving a fact `true`, waiting, and then starting preserves elapsed time
    /// for `since(fact)`.
    #[test]
    fn world_override_preserves_changed_and_became_true_across_pre_start_wait() {
        let plan = plan_of(
            "resource ready: boolean  needs server\n\nevent client go()\n\ncomponent App\n  state waited = 0ms\n  on go\n    start\n  action start\n    waited = match since(ready) { case some(d) => d, case none => 0ms }\n",
        );
        assert!(!plan.tables().facts.is_empty(), "expected a compiled fact row");

        let mut world = World::new();
        let fact = KnownFact::Fact(primer_plan::FactId(0));
        world.set_override(KnownItem::Fact {
            fact,
            value: Value::Bool(true),
            changed: Moment(1_000),
            became_true: Some(Moment(1_000)),
        });

        let known_later = world.known(&plan, Moment(6_000)).expect("known at t=6000");
        let held = known_later.facts.first().expect("fact row held");
        assert_eq!(held.value, Value::Bool(true));
        assert_eq!(held.changed, Some(Moment(1_000)), "override changed timestamp must be preserved");
        assert_eq!(held.became_true, Some(Moment(1_000)), "override became_true must not be overwritten with start time");
    }

    /// Round 2 P2 #1 & #3 (UNIV-8281): repeated `true` overrides keep a valid
    /// `(changed, became_true)` pair satisfying `Known::fact_holds`, and a
    /// subsequent `false` override preserves the historical `became_true`.
    #[test]
    fn world_override_preserves_fact_holds_on_repeated_true_and_false_history() {
        let plan = plan_of(
            "resource ready: boolean  needs server\n\nevent client go()\n\ncomponent App\n  state waited = 0ms\n  on go\n    start\n  action start\n    waited = match since(ready) { case some(d) => d, case none => 0ms }\n",
        );
        let mut world = World::new();
        let fact = KnownFact::Fact(primer_plan::FactId(0));

        // 1. Set true at t=1000, then override true again at t=2000.
        world.set_override(KnownItem::Fact {
            fact,
            value: Value::Bool(true),
            changed: Moment(1_000),
            became_true: Some(Moment(1_000)),
        });
        world.set_override(KnownItem::Fact {
            fact,
            value: Value::Bool(true),
            changed: Moment(2_000),
            became_true: Some(Moment(2_000)),
        });
        let known_true = world.known(&plan, Moment(3_000)).expect("known after repeated true");
        let held = known_true.facts.first().expect("fact row held");
        assert_eq!(held.value, Value::Bool(true));
        assert_eq!(held.changed, Some(Moment(1_000)));
        assert_eq!(held.became_true, Some(Moment(1_000)));

        // 2. Override false at t=4000; historical became_true=1000 must survive.
        world.set_override(KnownItem::Fact {
            fact,
            value: Value::Bool(false),
            changed: Moment(4_000),
            became_true: None,
        });
        let known_false = world.known(&plan, Moment(5_000)).expect("known after false override");
        let held = known_false.facts.first().expect("fact row held");
        assert_eq!(held.value, Value::Bool(false));
        assert_eq!(held.changed, Some(Moment(4_000)));
        assert_eq!(held.became_true, Some(Moment(1_000)), "false override retains historical became_true");
    }

    #[test]
    fn world_json_round_trips_tagged_enum_and_fails_closed() {
        let plan = plan_of(
            "\
enum Panel
  closed
  creating(draft: string, hint: option<string>)

event client go()

component App
  state panel: Panel = closed  persist
  on go
    noop
  action noop
    panel = panel
",
        );
        let t = plan.tables();

        // 1. Valid unit variant decodes and fits `Tables::fits`.
        let unit = decode_persisted_state_json(t, r#"{"panel":{"case":"closed"}}"#)
            .expect("unit tagged enum JSON must decode");
        assert_eq!(unit, vec![(SlotId(0), Value::Record(vec![Value::text("closed")]))]);
        assert!(t.fits(&unit[0].1, t.slots[0].ty));

        // 2. Valid payload variant with explicit optional field and omitted optional field.
        let with_opt = decode_persisted_state_json(
            t,
            r#"{"panel":{"case":"creating","draft":"Notes","hint":"Work"}}"#,
        )
        .expect("payload tagged enum with optional must decode");
        assert_eq!(
            with_opt,
            vec![(
                SlotId(0),
                Value::Record(vec![
                    Value::text("creating"),
                    Value::text("Notes"),
                    Value::some(Value::text("Work")),
                ]),
            )]
        );
        let omitted_opt = decode_persisted_state_json(
            t,
            r#"{"panel":{"case":"creating","draft":"Notes"}}"#,
        )
        .expect("payload tagged enum with omitted optional field must decode as Value::None");
        assert_eq!(
            omitted_opt,
            vec![(
                SlotId(0),
                Value::Record(vec![Value::text("creating"), Value::text("Notes"), Value::None]),
            )]
        );

        // 3. Fail-closed rejections: missing `case`, non-string `case`, unknown tag,
        //    missing required field, extra unknown field, wrong field type.
        for bad in [
            r#"{"panel":{}}"#,
            r#"{"panel":{"case":123}}"#,
            r#"{"panel":{"case":"ghost"}}"#,
            r#"{"panel":{"case":"creating"}}"#,
            r#"{"panel":{"case":"closed","extra":1}}"#,
            r#"{"panel":{"case":"creating","draft":"Notes","extra":true}}"#,
            r#"{"panel":{"case":"creating","draft":42}}"#,
        ] {
            assert!(
                decode_persisted_state_json(t, bad).is_none(),
                "malformed tagged enum JSON `{bad}` must fail closed"
            );
        }
    }
}
