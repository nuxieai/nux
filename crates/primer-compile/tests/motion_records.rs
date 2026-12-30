//! The engine's records of an element's animation, read back from the
//! file the compiler writes: the timeline of the `keyframes` block its
//! `animation=` plays, at the times and with the curves CSS gives them,
//! and the layer of the artboard's machine that plays it.
//!
//! Oracle: CSS Animations (a keyframe selector's percent is that share of
//! the duration; a missing `0%` or `100%` frame is the element's own
//! value; `animation-timing-function` defaults to `ease`, which is
//! `cubic-bezier(0.25, 0.1, 0.25, 1)`; `infinite` repeats and `alternate`
//! runs every second iteration backward; a delay waits before the first),
//! and the engine's timeline fields (`loopValue` 0 one shot, 1 loop, 2
//! ping-pong; a frame a millisecond at 1000 frames a second).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::collections::HashMap;

use primer_compile::engine_keys::{property_symbol_for_key, type_symbol_for_key};
use primer_compile::{Header, compile_with_scene};
use primer_plan::{ComponentId, ElementAt, ElementId, EngineValue, FollowRef, MotionTarget, ObjectId, Plan, RowId};

#[derive(Debug, Clone, PartialEq)]
enum D {
    Uint(u32),
    Double(f32),
    String(String),
    Color(u32),
    Bool(bool),
    Bytes(Vec<u8>),
}

const HEADER: Header<'static> = Header { app: "app", experience: "x", version: 1 };

/// A root that presents `Page` from `page.pr`.
const MAIN: &str = "use Page from \"page\"\n\nroutes nav\n  page \"/\"\n\nevent client opened()\n\ncomponent App\n  on opened\n    open\n\n  action open\n    nav = push(nav, path(\"page\"))\n\n  action close\n    exit\n\n  view\n    for e in stack(nav) key=e.id\n      Page(close=close)  presentation=\"cover\"\n";

/// `blocks`, and a page whose one text, with `own` written on it, plays
/// `animation`.
fn page(blocks: &str, own: &str, animation: &str) -> String {
    format!(
        "{blocks}\ncomponent Page\n  props\n    close: action\n  state busy = true\n\n  view\n    column\n      text \"Saving…\" {own} animation=\"{animation}\"\n      button press=close\n        text \"Close\"\n"
    )
}

fn compiled(page: &str) -> Result<Plan, Vec<&'static str>> {
    let files = [("main.pr", MAIN), ("page.pr", page)];
    compile_with_scene(&files, "main", &HEADER).map(|(plan, _, _)| plan).map_err(|refused| refused.refusals.iter().map(|refusal| refusal.id).collect())
}

/// Each refusal of `page` beside `MAIN`, and its message.
fn refusals(page: &str) -> Vec<(&'static str, String)> {
    let files = [("main.pr", MAIN), ("page.pr", page)];
    match compile_with_scene(&files, "main", &HEADER) {
        Ok(_) => Vec::new(),
        Err(refused) => refused.refusals.iter().map(|refusal| (refusal.id, refusal.message.clone())).collect(),
    }
}

fn scene(page: &str) -> Plan {
    let files = [("main.pr", MAIN), ("page.pr", page)];
    compile_with_scene(&files, "main", &HEADER).map(|(plan, _, _)| plan).unwrap_or_else(|refused| panic!("{}\n{:?}\n{page}", refused.text(&files), refused.faults))
}

/// One artboard's records as read back, its timelines and machine among
/// them: each record's type and its properties by the engine's names.
struct Board {
    component: ComponentId,
    objects: Vec<(String, Vec<(String, D)>)>,
    object_ids_by_flat: HashMap<usize, ObjectId>,
}

/// A keyed property of a timeline: the engine's name for it, and each
/// key's frame, value, and interpolation.
#[derive(Debug)]
struct Keyed {
    property: String,
    keys: Vec<(f64, f64, u32)>,
}

impl Board {
    /// The first viewed component's records (typically `Page`), reconstructed
    /// from the command-route `Plan::tables()` (`elements`, `motions`,
    /// `follows`, and `exit_animations`).
    fn of(plan: &Plan) -> Board {
        let t = plan.tables();
        let comp_id = (0..t.components.len())
            .map(|i| ComponentId(i as u32))
            .find(|&c| t.string(t.components[c.index()].name) == Some("Page"))
            .or_else(|| t.elements.first().map(|el| el.component))
            .expect("a viewed component");
        let convert_val = |v: &EngineValue, base: usize| -> D {
            match v {
                EngineValue::Number(n) => D::Double(*n),
                EngineValue::Unsigned(u) => D::Uint(*u),
                EngineValue::Bool(b) => D::Bool(*b),
                EngineValue::Color(c) => D::Color(*c),
                EngineValue::Text(s) | EngineValue::Asset(s) => D::String(t.string(*s).unwrap_or_default().to_owned()),
                EngineValue::Bytes(b) => D::Bytes(b.clone()),
                EngineValue::Object(local) => D::Uint((base + *local as usize) as u32),
            }
        };
        let arm_holder = |arm_id: primer_plan::ArmId| -> ObjectId {
            for region in t.regions_of(comp_id).unwrap_or(&[]) {
                let start = region.arms.start;
                let end = start + region.arms.len;
                if arm_id.0 >= start && arm_id.0 < end {
                    return region.object;
                }
            }
            ObjectId(0)
        };
        let mut objects: Vec<(String, Vec<(String, D)>)> = vec![("ArtboardBase".to_owned(), Vec::new())];
        let mut element_bases: HashMap<ElementId, usize> = HashMap::new();
        let mut object_ids: HashMap<ObjectId, usize> = HashMap::new();
        let mut object_ids_by_flat: HashMap<usize, ObjectId> = HashMap::new();
        object_ids.insert(ObjectId(0), 0);
        object_ids_by_flat.insert(0, ObjectId(0));
        for (ei, el) in t.elements.iter().enumerate() {
            if el.component != comp_id {
                continue;
            }
            let el_id = ElementId(ei as u32);
            let base = objects.len();
            element_bases.insert(el_id, base);
            let root_parent = match el.at {
                ElementAt::Under { element, position } => {
                    *element_bases
                        .get(&element)
                        .unwrap_or_else(|| panic!("missing parent element {element:?}"))
                        + position as usize
                }
                ElementAt::Instance { holder, .. } => *object_ids
                    .get(&holder)
                    .unwrap_or_else(|| panic!("missing instance holder {holder:?}")),
                ElementAt::Arm(arm) => {
                    let holder = arm_holder(arm);
                    *object_ids
                        .get(&holder)
                        .unwrap_or_else(|| panic!("missing arm holder {holder:?}"))
                }
            };
            let objs = t.element_objects_of(el_id).expect("element objects");
            for (pos, obj) in objs.iter().enumerate() {
                if let Some(oid) = obj.object {
                    object_ids.insert(oid, base + pos);
                    object_ids_by_flat.insert(base + pos, oid);
                }
                let row = el.objects.start + pos as u32;
                let mut props: Vec<(String, D)> = t
                    .constants_of(row)
                    .expect("constants")
                    .iter()
                    .map(|c| (property_symbol_for_key(c.property).unwrap_or_default().to_owned(), convert_val(&c.value, base)))
                    .collect();
                let parent = match obj.parent {
                    Some(p) => Some(base + p as usize),
                    None if pos == 0 => Some(root_parent),
                    None => None,
                };
                if let Some(parent) = parent {
                    props.push(("ComponentBase::parentIdPropertyKey".to_owned(), D::Uint(parent as u32)));
                }
                objects.push((type_symbol_for_key(obj.kind).unwrap_or_default().to_owned(), props));
            }
        }
        // Track flat index -> 0-based LinearAnimation index so `animationId`
        // lookups match `.riv` artboard animation indexing.
        let mut anim_index_by_flat: HashMap<usize, u32> = HashMap::new();
        let mut anim_count: u32 = 0;
        for (mi, m) in t.motions.iter().enumerate() {
            if m.component != comp_id {
                continue;
            }
            let mid = primer_plan::MotionId(mi as u32);
            let parts = t.motion_parts_of(mid).expect("motion parts");
            let targets = t.motion_targets_of(mid).expect("motion targets");
            let mbase = objects.len();
            for (pos, part) in parts.iter().enumerate() {
                if type_symbol_for_key(part.kind) == Some("LinearAnimationBase") {
                    anim_index_by_flat.insert(mbase + pos, anim_count);
                    anim_count += 1;
                }
            }
            for (pos, part) in parts.iter().enumerate() {
                let ty = type_symbol_for_key(part.kind).unwrap_or_default().to_owned();
                let pid = primer_plan::MotionPartId(m.parts.start + pos as u32);
                let mut props = Vec::new();
                for c in t.motion_constants_of(pid).expect("motion constants") {
                    let sym = property_symbol_for_key(c.property).unwrap_or_default().to_owned();
                    let val = if ty == "KeyedObjectBase" && sym == "KeyedObjectBase::objectIdPropertyKey" {
                        match c.value {
                            EngineValue::Unsigned(slot) => match targets.get(slot as usize).map(|r| r.target) {
                                Some(MotionTarget::Made { element, position }) => {
                                    let base = *element_bases
                                        .get(&element)
                                        .unwrap_or_else(|| panic!("missing element {element:?} for motion target slot {slot}"));
                                    D::Uint((base + position as usize) as u32)
                                }
                                Some(MotionTarget::Part(p)) => D::Uint((mbase + p as usize) as u32),
                                other => panic!("unexpected motion target slot {slot}: {other:?}"),
                            },
                            ref other => convert_val(other, mbase),
                        }
                    } else if (sym == "AnimationStateBase::animationIdPropertyKey" || sym == "BlendAnimationBase::animationIdPropertyKey")
                        && let EngineValue::Object(p) = c.value
                    {
                        let flat = mbase + p as usize;
                        let idx = *anim_index_by_flat
                            .get(&flat)
                            .unwrap_or_else(|| panic!("{sym} part {p} is not a LinearAnimationBase"));
                        D::Uint(idx)
                    } else {
                        convert_val(&c.value, mbase)
                    };
                    props.push((sym, val));
                }
                objects.push((ty, props));
            }
        }
        for (fi, f) in t.follows.iter().enumerate() {
            if f.component != comp_id {
                continue;
            }
            let fid = primer_plan::FollowId(fi as u32);
            let parts = t.follow_parts_of(fid).expect("follow parts");
            let targets = t.follow_targets_of(fid).expect("follow targets");
            let fbase = objects.len();
            for (pos, part) in parts.iter().enumerate() {
                if type_symbol_for_key(part.kind) == Some("LinearAnimationBase") {
                    anim_index_by_flat.insert(fbase + pos, anim_count);
                    anim_count += 1;
                }
            }
            let source_flat = match f.source {
                FollowRef::Made { element, position } => element_bases.get(&element).map(|b| (b + position as usize) as u32),
                _ => None,
            };
            let follow_anim_idx = *anim_index_by_flat
                .get(&(fbase + f.animation as usize))
                .unwrap_or_else(|| panic!("follow {fi} animation part {} is not a LinearAnimationBase", f.animation));
            for (pos, part) in parts.iter().enumerate() {
                let ty = type_symbol_for_key(part.kind).unwrap_or_default().to_owned();
                let pid = primer_plan::FollowPartId(f.parts.start + pos as u32);
                let mut props = Vec::new();
                for c in t.follow_constants_of(pid).expect("follow constants") {
                    let sym = property_symbol_for_key(c.property).unwrap_or_default().to_owned();
                    let val = if ty == "KeyedObjectBase" && sym == "KeyedObjectBase::objectIdPropertyKey" {
                        match c.value {
                            EngineValue::Unsigned(slot) => match targets.get(slot as usize).map(|r| r.target) {
                                Some(FollowRef::Made { element, position }) => {
                                    let base = *element_bases
                                        .get(&element)
                                        .unwrap_or_else(|| panic!("missing element {element:?} for follow target slot {slot}"));
                                    D::Uint((base + position as usize) as u32)
                                }
                                other => panic!("unexpected follow target slot {slot}: {other:?}"),
                            },
                            ref other => convert_val(other, fbase),
                        }
                    } else if sym == "AnimationFollowBase::animationIdPropertyKey" {
                        match &c.value {
                            EngineValue::Object(p) => D::Uint(
                                *anim_index_by_flat
                                    .get(&(fbase + *p as usize))
                                    .unwrap_or_else(|| panic!("AnimationFollowBase::animationId part {p} is not a LinearAnimationBase")),
                            ),
                            other => panic!("unexpected AnimationFollowBase::animationId value: {other:?}"),
                        }
                    } else {
                        convert_val(&c.value, fbase)
                    };
                    props.push((sym, val));
                }
                if ty == "AnimationFollowBase" {
                    if !props.iter().any(|(s, _)| s == "ComponentBase::parentIdPropertyKey") {
                        props.push(("ComponentBase::parentIdPropertyKey".to_owned(), D::Uint(0)));
                    }
                    if !props.iter().any(|(s, _)| s == "AnimationFollowBase::animationIdPropertyKey") {
                        props.push(("AnimationFollowBase::animationIdPropertyKey".to_owned(), D::Uint(follow_anim_idx)));
                    }
                    if let Some(src) = source_flat {
                        props.push(("AnimationFollowBase::sourceIdPropertyKey".to_owned(), D::Uint(src)));
                    }
                }
                objects.push((ty, props));
            }
        }
        Board { component: comp_id, objects, object_ids_by_flat }
    }

    fn get(&self, at: usize, name: &str) -> Option<&D> {
        let short = |symbol: &str| symbol.split("::").nth(1).and_then(|key| key.strip_suffix("PropertyKey")).map(str::to_owned);
        self.objects[at].1.iter().find(|(symbol, _)| short(symbol).as_deref() == Some(name)).map(|(_, value)| value)
    }

    /// A number, as the file holds it: a whole number or a double.
    fn number(&self, at: usize, name: &str) -> Option<f64> {
        match self.get(at, name)? {
            D::Uint(value) => Some(f64::from(*value)),
            D::Double(value) => Some(f64::from(*value)),
            D::Color(value) => Some(f64::from(*value)),
            D::Bool(value) => Some(f64::from(u8::from(*value))),
            other => panic!("{name} is {other:?}"),
        }
    }

    fn of_type(&self, ty: &str) -> Vec<usize> {
        (0..self.objects.len()).filter(|at| self.objects[*at].0 == ty).collect()
    }

    fn name(&self, at: usize) -> String {
        match self.get(at, "name") {
            Some(D::String(name)) => name.clone(),
            other => panic!("a record named {other:?}"),
        }
    }

    /// The timelines' names, in the order the file holds them.
    fn timelines(&self) -> Vec<String> {
        self.of_type("LinearAnimationBase").into_iter().map(|at| self.name(at)).collect()
    }

    /// The timeline named `name`.
    fn timeline(&self, name: &str) -> usize {
        self.of_type("LinearAnimationBase").into_iter().find(|at| self.name(*at) == name).unwrap_or_else(|| panic!("no timeline {name}: {:?}", self.timelines()))
    }

    /// The properties the timeline at `at` keys, and their keys.
    fn keyed(&self, at: usize) -> Vec<Keyed> {
        let mut keyed: Vec<Keyed> = Vec::new();
        for one in at + 1..self.objects.len() {
            match self.objects[one].0.as_str() {
                "LinearAnimationBase"
                | "StateMachineBase"
                | "EventBase"
                | "AnimationFollowBase" => break,
                "KeyedPropertyBase" => {
                    let key = self.number(one, "propertyKey").expect("a keyed property's key") as u16;
                    let property = property_symbol_for_key(key).unwrap_or_default();
                    keyed.push(Keyed { property: property.split("::").nth(1).and_then(|key| key.strip_suffix("PropertyKey")).unwrap_or_default().to_owned(), keys: Vec::new() });
                }
                "KeyFrameDoubleBase" | "KeyFrameColorBase" | "KeyFrameUintBase" => {
                    let frame = self.number(one, "frame").unwrap_or(0.0);
                    let value = self.number(one, "value").unwrap_or(0.0);
                    let interpolation = self.number(one, "interpolationType").unwrap_or(0.0) as u32;
                    keyed.last_mut().expect("a key under a keyed property").keys.push((frame, value, interpolation));
                }
                _ => {}
            }
        }
        keyed
    }

    /// The keys of `property` in the timeline named `name`: each frame and
    /// value.
    fn keys(&self, name: &str, property: &str) -> Vec<(f64, f64)> {
        let keyed = self.keyed(self.timeline(name));
        let found = keyed.iter().find(|keyed| keyed.property == property).unwrap_or_else(|| panic!("{name} keys no {property}: {keyed:?}"));
        found.keys.iter().map(|(frame, value, _)| (*frame, round(*value))).collect()
    }

    /// The interpolation type of each key of `property` in the timeline
    /// named `name`: 0 held, 1 linear, 2 along a curve.
    fn interpolations(&self, name: &str, property: &str) -> Vec<u32> {
        let keyed = self.keyed(self.timeline(name));
        let found = keyed.iter().find(|keyed| keyed.property == property).unwrap_or_else(|| panic!("{name} keys no {property}: {keyed:?}"));
        found.keys.iter().map(|(_, _, interpolation)| *interpolation).collect()
    }

    /// The four controls of each value curve, in the order the file holds
    /// them, to seven places.
    fn value_curves(&self) -> Vec<[f64; 4]> {
        let seven = |value: f64| (value * 1e7).round() / 1e7;
        self.of_type("CubicValueInterpolatorBase")
            .into_iter()
            .map(|at| ["x1", "y1", "x2", "y2"].map(|name| seven(self.number(at, name).unwrap_or(0.0))))
            .collect()
    }
}

/// A value read back from an `f32`, to three places.
fn round(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

const BREATHE: &str = "keyframes breathe\n  50% opacity=0.4\n";
const RISE: &str = "keyframes rise\n  0ms opacity=0\n  300ms opacity=1\n";

/// A frame at a percent is at that share of the duration `animation=`
/// writes, a frame a millisecond: `50%` of `1s` is 500, of `2s` 1000. The
/// first and last frames the block leaves out hold the text's own opacity,
/// 1, its initial value.
#[test]
fn a_percent_frame_lands_at_its_share_of_the_duration() {
    for (duration, written) in [(1000.0, "1s"), (2000.0, "2s")] {
        let r = Board::of(&scene(&page(BREATHE, "", &format!("breathe {written} infinite"))));
        let timeline = r.timeline("motion0");
        assert_eq!(r.number(timeline, "fps"), Some(1000.0));
        assert_eq!(r.number(timeline, "duration"), Some(duration));
        assert_eq!(r.keys("motion0", "opacity"), [(0.0, 1.0), (duration / 2.0, 0.4), (duration, 1.0)]);
    }
}

/// A block written in times lasts until its last frame; a duration
/// written beside it stretches each frame evenly to it.
#[test]
fn a_block_in_times_is_stretched_to_a_written_duration() {
    let r = Board::of(&scene(&page(RISE, "", "rise infinite")));
    assert_eq!(r.number(r.timeline("motion0"), "duration"), Some(300.0));
    assert_eq!(r.keys("motion0", "opacity"), [(0.0, 0.0), (300.0, 1.0)]);
    let r = Board::of(&scene(&page(RISE, "", "rise 600ms infinite")));
    assert_eq!(r.number(r.timeline("motion0"), "duration"), Some(600.0));
    assert_eq!(r.keys("motion0", "opacity"), [(0.0, 0.0), (600.0, 1.0)]);
}

/// `infinite` loops, `infinite alternate` ping-pongs, and once is a one
/// shot, which then puts the text's own value back and holds still.
#[test]
fn infinite_loops_and_alternate_ping_pongs() {
    for (written, loops) in [("breathe 1s", 0.0), ("breathe 1s infinite", 1.0), ("breathe 1s infinite alternate", 2.0)] {
        let r = Board::of(&scene(&page(BREATHE, "", written)));
        assert_eq!(r.number(r.timeline("motion0"), "loopValue").unwrap_or(0.0), loops, "{written}");
    }
    let r = Board::of(&scene(&page(BREATHE, "", "breathe 1s")));
    assert_eq!(r.timelines(), ["motion0", "motion0.rest", "motion.still"]);
    assert_eq!(r.keys("motion0.rest", "opacity"), [(0.0, 1.0)], "the own value, put back");
    assert!(r.keyed(r.timeline("motion.still")).is_empty());
}

/// A delay is a timeline as long as it that holds each keyed property at its
/// opening frame until the play begins (a transition at its exit time). An
/// animation with no delay starts at once.
#[test]
fn a_delay_holds_opening_frame_until_play_starts() {
    let r = Board::of(&scene(&page(BREATHE, "", "breathe 1s 250ms infinite")));
    assert_eq!(r.timelines(), ["motion0", "motion0.wait"]);
    let wait = r.timeline("motion0.wait");
    assert_eq!(r.number(wait, "duration"), Some(250.0));
    assert_eq!(r.keys("motion0.wait", "opacity"), [(0.0, 1.0)], "holds implicit 0% value during delay");
    assert_eq!(r.interpolations("motion0.wait", "opacity"), [0], "held interpolation during delay");
    // The states name the timelines by their place among the artboard's.
    let states: Vec<f64> = r.of_type("AnimationStateBase").into_iter().map(|at| r.number(at, "animationId").unwrap_or(0.0)).collect();
    assert_eq!(states, [1.0, 0.0], "the wait, then the animation");
    // A transition's flags hold "leaves at its exit time" in bit 2.
    let timed = r.of_type("StateTransitionBase").into_iter().filter(|at| r.number(*at, "flags").is_some_and(|flags| flags as u32 & 4 != 0)).count();
    assert_eq!(timed, 1, "the wait leaves at its exit time");

    // Staggered entrance (`0ms opacity=0 -> 300ms opacity=1`, resting own `opacity=1`):
    // holds `opacity=0` during the 400ms delay so the element never flashes before fading in,
    // then restores `opacity=1` after the one-shot play finishes.
    let r = Board::of(&scene(&page(RISE, "", "rise 300ms 400ms")));
    assert_eq!(r.timelines(), ["motion0", "motion0.wait", "motion0.rest", "motion.still"]);
    assert_eq!(r.number(r.timeline("motion0.wait"), "duration"), Some(400.0));
    assert_eq!(r.keys("motion0.wait", "opacity"), [(0.0, 0.0)], "staggered entrance holds 0% opacity during delay");
    assert_eq!(r.interpolations("motion0.wait", "opacity"), [0]);
    assert_eq!(r.keys("motion0", "opacity"), [(0.0, 0.0), (300.0, 1.0)]);
    assert_eq!(r.keys("motion0.rest", "opacity"), [(0.0, 1.0)], "restores own opacity after one-shot play");

    let r = Board::of(&scene(&page(BREATHE, "", "breathe 1s infinite")));
    assert_eq!(r.timelines(), ["motion0"]);
}

/// A frame's keys ease along the animation's curve, `ease` when none is
/// written; `linear` writes no curve of its own.
#[test]
fn a_curve_left_out_is_ease() {
    let r = Board::of(&scene(&page(BREATHE, "", "breathe 1s infinite")));
    let keyed = r.keyed(r.timeline("motion0"));
    let interpolations: Vec<u32> = keyed[0].keys.iter().map(|(_, _, interpolation)| *interpolation).collect();
    assert_eq!(interpolations[..2], [2, 2], "cubic from each key to the next");
    let cubic = r.of_type("CubicEaseInterpolatorBase");
    assert!(!cubic.is_empty());
    for at in cubic {
        let points: Vec<f64> = ["x1", "y1", "x2", "y2"].iter().map(|name| round(r.number(at, name).unwrap_or(0.0))).collect();
        assert_eq!(points, [0.25, 0.1, 0.25, 1.0]);
    }
    let r = Board::of(&scene(&page(BREATHE, "", "breathe 1s linear infinite")));
    let keyed = r.keyed(r.timeline("motion0"));
    assert!(keyed[0].keys[..2].iter().all(|(_, _, interpolation)| *interpolation == 1), "{keyed:?}");
    assert!(r.of_type("CubicEaseInterpolatorBase").is_empty());
}

/// A frame's own curve, written in quotes, eases its keys to the next
/// frame's in place of the animation's: `ease-out` is
/// `cubic-bezier(0, 0, 0.58, 1)`, and a `cubic-bezier(…)` its four numbers.
#[test]
fn a_frames_quoted_curve_eases_its_keys() {
    for (curve, held) in [("ease-out", [0.0, 0.0, 0.58, 1.0]), ("cubic-bezier(0.2, 0, 0, 1)", [0.2, 0.0, 0.0, 1.0])] {
        let block = format!("keyframes rise\n  0ms opacity=0 animation-timing-function=\"{curve}\"\n  300ms opacity=1\n");
        let r = Board::of(&scene(&page(&block, "", "rise linear")));
        let keyed = r.keyed(r.timeline("motion0"));
        assert_eq!(keyed[0].keys[0].2, 2, "{curve}: cubic from the first key: {keyed:?}");
        let cubic = r.of_type("CubicEaseInterpolatorBase");
        assert_eq!(cubic.len(), 1, "{curve}");
        let points: Vec<f64> = ["x1", "y1", "x2", "y2"].iter().map(|name| round(r.number(cubic[0], name).unwrap_or(0.0))).collect();
        assert_eq!(points, held, "{curve}");
    }
}

/// A first or last frame the block leaves out holds the element's own
/// value: written out, the records key it; worked out as the view runs,
/// the element is refused until the block writes those frames.
#[test]
fn an_own_value_fills_a_missing_frame_when_it_is_written_out() {
    let r = Board::of(&scene(&page(BREATHE, "opacity=0.8", "breathe 1s infinite")));
    assert_eq!(r.keys("motion0", "opacity"), [(0.0, 0.8), (500.0, 0.4), (1000.0, 0.8)]);
    let bound = page(BREATHE, "opacity=(busy ? 1 : 0.8)", "breathe 1s infinite");
    assert_eq!(compiled(&bound).err(), Some(vec!["keyframes.missing_frame"]));
    let whole = "keyframes breathe\n  0% opacity=1\n  50% opacity=0.4\n  100% opacity=1\n";
    let r = Board::of(&scene(&page(whole, "opacity=(busy ? 1 : 0.8)", "breathe 1s infinite")));
    assert_eq!(r.keys("motion0", "opacity"), [(0.0, 1.0), (500.0, 0.4), (1000.0, 1.0)]);
}

/// `flex` sets `flex-grow`: a frame the block leaves out holds the grow
/// `flex` gives, as CSS holds a longhand a shorthand sets.
#[test]
fn flex_gives_the_grow_a_left_out_frame_holds() {
    let block = "keyframes grow\n  50% flex-grow=1\n";
    let r = Board::of(&scene(&page(block, "flex=2", "grow 1s infinite")));
    assert_eq!(r.keys("motion0", "flexGrow"), [(0.0, 2.0), (500.0, 1.0), (1000.0, 2.0)]);
}

/// A length keyed in points and as a percent, the element's own value
/// among them, is refused; a 0 is either.
#[test]
fn a_length_in_points_and_as_a_percent_is_refused() {
    let mixed = "keyframes slide\n  0% padding-left=10\n  100% padding-left=\"50%\"\n";
    assert_eq!(compiled(&page(mixed, "", "slide 1s infinite")).err(), Some(vec!["keyframes.units"]));
    let own = "keyframes slide\n  50% padding-left=\"50%\"\n";
    assert_eq!(compiled(&page(own, "padding-left=10", "slide 1s infinite")).err(), Some(vec!["keyframes.units"]));
    assert!(compiled(&page(own, "", "slide 1s infinite")).is_ok(), "the own 0 is a percent too");
}

/// A border only the animation keys draws in the element's `color`,
/// worked out as the view runs, when the element shows no text.
#[test]
fn a_keyed_border_follows_a_worked_out_color() {
    let page = "keyframes ring\n  50% border-width=2\n\ncomponent Page\n  props\n    close: action\n  state busy = true\n\n  view\n    column\n      box width=40 height=40 color=(busy ? \"#ff0000\" : \"#00ff00\") animation=\"ring 1s infinite\"\n      button press=close\n        text \"Close\"\n";
    let r = Board::of(&scene(page));
    assert_eq!(r.timelines(), ["motion0"]);
}

/// In a block of percents, a work area written in times is checked
/// against the duration the use gives it.
#[test]
fn a_work_area_in_times_on_a_percent_block_is_checked_at_the_use() {
    let backward = "keyframes breathe work-start=800ms work-end=200ms\n  50% opacity=0.4\n";
    assert_eq!(compiled(&page(backward, "", "breathe 1.6s infinite")).err(), Some(vec!["keyframes.work"]));
    let past = "keyframes breathe work-end=2s\n  50% opacity=0.4\n";
    assert_eq!(compiled(&page(past, "", "breathe 1.6s infinite")).err(), Some(vec!["keyframes.work"]));
    let within = "keyframes breathe work-start=200ms work-end=800ms\n  50% opacity=0.4\n";
    assert!(compiled(&page(within, "", "breathe 1.6s infinite")).is_ok());
}

/// Keys less than a millisecond apart in one play land on one frame, a
/// frame a millisecond, and the later holds it.
#[test]
fn keys_on_one_millisecond_keep_the_later() {
    let block = "keyframes blink\n  0% opacity=0\n  1% opacity=0.5\n  100% opacity=1\n";
    let r = Board::of(&scene(&page(block, "", "blink 10ms infinite")));
    assert_eq!(r.keys("motion0", "opacity"), [(0.0, 0.5), (10.0, 1.0)]);
    let late = "keyframes fade\n  1% opacity=0.5\n  100% opacity=0\n";
    let r = Board::of(&scene(&page(late, "", "fade 10ms infinite")));
    assert_eq!(r.keys("motion0", "opacity"), [(0.0, 0.5), (10.0, 0.0)], "the own value at 0 gives way to the key a tenth of a millisecond on");
}

/// A `spacer` starts with a grow of 1: a frame its block leaves out holds
/// that grow, and a block that plays once gives it back.
#[test]
fn a_spacer_holds_its_starting_grow() {
    let page = "keyframes swell\n  50% flex-grow=2\n\ncomponent Page\n  props\n    close: action\n\n  view\n    column\n      spacer animation=\"swell 1s infinite\"\n      button press=close\n        text \"Close\"\n";
    let r = Board::of(&scene(page));
    assert_eq!(r.keys("motion0", "flexGrow"), [(0.0, 1.0), (500.0, 2.0), (1000.0, 1.0)]);
}

/// Where a used component's top element sits is the use's: its animation
/// keys its look, and refuses to key its place.
#[test]
fn a_used_components_top_element_keys_no_place() {
    let used = |block: &str| {
        format!("{block}\ncomponent Page\n  props\n    close: action\n\n  view\n    column\n      Bar()\n      button press=close\n        text \"Close\"\n\ncomponent Bar\n  view\n    box height=4 animation=\"swell 1s infinite\"\n")
    };
    assert_eq!(compiled(&used("keyframes swell\n  50% flex-grow=2\n")).err(), Some(vec!["animation.placement"]));
    assert_eq!(compiled(&used("keyframes swell\n  50% margin-top=8\n")).err(), Some(vec!["animation.placement"]));
    assert!(compiled(&used("keyframes swell\n  50% opacity=0.4\n")).is_ok(), "its look is its own");
}

/// A work area plays for a frame, a millisecond, at least, worked out in
/// the use's milliseconds: one that ends where it starts, or rounds to
/// no frame, is refused.
#[test]
fn a_work_area_plays_a_millisecond_at_least() {
    let ends_at_start = "keyframes breathe work-end=0%\n  50% opacity=0.4\n";
    assert_eq!(compiled(&page(ends_at_start, "", "breathe 1.6s infinite alternate")).err(), Some(vec!["keyframes.work"]));
    let rounds_away = "keyframes rise work-start=500ms work-end=502ms\n  0ms opacity=0\n  1000ms opacity=1\n";
    assert_eq!(compiled(&page(rounds_away, "", "rise 200ms infinite")).err(), Some(vec!["keyframes.work"]));
    assert!(compiled(&page(rounds_away, "", "rise 1s infinite")).is_ok(), "2ms of a 1s play");
    // Two ends a millisecond apart that the scene's frames cannot tell
    // apart are judged as the frames are written: one frame.
    let far = "keyframes far work-start=16777216ms work-end=16777217ms\n  0ms opacity=0\n  16777218ms opacity=1\n";
    assert_eq!(compiled(&page(far, "", "far 16777218ms infinite alternate")).err(), Some(vec!["keyframes.work"]));
}

/// A frame's value is written as any value's code is, each call of a `fn`
/// worked out where it is called: one that makes 2^10 calls, each handed
/// a long text, is past what one body holds, and is refused as any value
/// past it is.
#[test]
fn a_frame_value_written_through_many_calls_is_held_to_a_bodys_limits() {
    let mut functions = String::from("fn f0(s: string): boolean = s == s\n");
    for n in 1..=10 {
        functions.push_str(&format!("fn f{n}(s: string): boolean = f{}(s) and f{}(s)\n", n - 1, n - 1));
    }
    let long = "a".repeat(2000);
    let block = format!("{functions}\nkeyframes dim\n  50% opacity=(f10(\"{long}\") ? 0.4 : 0.6)\n");
    let refused = compiled(&page(&block, "", "dim 1s infinite")).err().expect("refused");
    assert_eq!(refused, ["limit.plan"]);
}

/// Each property a frame keys, and a value to key it with.
const KEYED: [(&str, &str); 25] = [
    ("opacity", "0.5"),
    ("padding-top", "4"),
    ("padding-right", "4"),
    ("padding-bottom", "4"),
    ("padding-left", "4"),
    ("margin-top", "4"),
    ("margin-right", "4"),
    ("margin-bottom", "4"),
    ("margin-left", "4"),
    ("gap", "4"),
    ("flex-grow", "1"),
    ("flex-shrink", "1"),
    ("border-width", "2"),
    ("border-radius", "4"),
    ("border-top-left-radius", "4"),
    ("border-top-right-radius", "4"),
    ("border-bottom-right-radius", "4"),
    ("border-bottom-left-radius", "4"),
    ("background-color", "\"#000000\""),
    ("border-color", "\"#000000\""),
    ("translate", "\"0 4\""),
    ("rotate", "4"),
    ("scale", "2"),
    ("font-size", "14"),
    ("letter-spacing", "1"),
];

/// Whether an element has a property is one answer, which the records,
/// the colors worked out and the animation all read: every property a
/// frame keys, keyed in every frame on an element whose `color` is
/// worked out as the view runs, compiles, its border among them, which
/// then follows that color where no frame keys it.
#[test]
fn every_keyed_property_compiles_beside_a_worked_out_color() {
    for (property, value) in KEYED {
        for (tag, shows_text) in [("text \"Saving…\"", true), ("box width=40 height=40", false)] {
            if !shows_text && matches!(property, "font-size" | "letter-spacing") {
                continue;
            }
            let page = format!(
                "keyframes k\n  0% {property}={value}\n  100% {property}={value}\n\ncomponent Page\n  props\n    close: action\n  state busy = true\n\n  view\n    column\n      {tag} color=(busy ? \"#ff0000\" : \"#00ff00\") animation=\"k 1s infinite\"\n      button press=close\n        text \"Close\"\n"
            );
            let r = Board::of(&scene(&page));
            assert_eq!(r.timelines(), ["motion0"], "{property} on {tag}");
        }
    }
}

/// A border only its animation draws, by keying `border-color`, follows
/// the element's `color` worked out as the view runs; a frame the block
/// leaves to that color is refused, since it is worked out.
#[test]
fn a_keyed_border_color_follows_a_worked_out_color() {
    let page = |block: &str| {
        format!("{block}\ncomponent Page\n  props\n    close: action\n  state busy = true\n\n  view\n    column\n      box width=40 height=40 color=(busy ? \"#ff0000\" : \"#00ff00\") animation=\"ring 1s infinite\"\n      button press=close\n        text \"Close\"\n")
    };
    assert!(compiled(&page("keyframes ring\n  0% border-color=\"#000000\"\n  100% border-color=\"#ffffff\"\n")).is_ok());
    assert_eq!(compiled(&page("keyframes ring\n  50% border-color=\"#000000\"\n")).err(), Some(vec!["keyframes.missing_frame"]));
}

/// A frame's value is read one of two ways: written out, as a style
/// reads it, or worked out by the machine from values written out. The
/// same value written either way keys the same: a negated call is worked
/// out as its number is.
#[test]
fn a_value_written_out_or_worked_out_keys_the_same() {
    let functions = "fn offset(x: number): number = x * 2\nfn same(x: number): number = x\n";
    for value in ["-8", "same(-8)", "-offset(4)", "(0 - offset(4))", "-same(8)"] {
        let block = format!("{functions}\nkeyframes nudge\n  0% margin-top=0\n  100% margin-top={value}\n");
        let r = Board::of(&scene(&page(&block, "", "nudge 1s infinite")));
        assert_eq!(r.keys("motion0", "marginTop"), [(0.0, 0.0), (1000.0, -8.0)], "{value}");
    }
    for value in ["0.4", "same(0.4)", "-same(-0.4)"] {
        let block = format!("{functions}\nkeyframes dim\n  0% opacity=1\n  100% opacity={value}\n");
        let r = Board::of(&scene(&page(&block, "", "dim 1s infinite")));
        assert_eq!(r.keys("motion0", "opacity"), [(0.0, 1.0), (1000.0, 0.4)], "{value}");
    }
}

/// A block's name that starts as a curve's word does is a name: only a
/// curve's whole word, or a call, is read as the curve.
#[test]
fn a_name_that_starts_as_a_curve_does_is_a_name() {
    for name in ["springboard", "elasticity", "bouncyball"] {
        let block = format!("keyframes {name}\n  50% opacity=0.4\n");
        let r = Board::of(&scene(&page(&block, "", &format!("{name} 1s infinite"))));
        assert_eq!(r.keys("motion0", "opacity"), [(0.0, 1.0), (500.0, 0.4), (1000.0, 1.0)], "{name}");
    }
    for curve in ["spring", "bouncy", "elastic-out"] {
        let written = page("keyframes breathe\n  50% opacity=0.4\n", "", &format!("breathe 1s {curve} infinite"));
        assert_eq!(compiled(&written).err(), Some(vec!["easing.value"]), "{curve}");
    }
}

/// A frame's value worked out from a function means what it means as the
/// Experience runs: dividing or taking a remainder by zero is 0, as the
/// machine works it out.
#[test]
fn a_worked_out_value_keeps_the_machines_arithmetic() {
    let functions = "fn alpha(x: number): number = x / x\nfn rest(x: number): number = 5 % x\n";
    for value in ["alpha(0)", "rest(0)"] {
        let block = format!("{functions}\nkeyframes dim\n  0% opacity=1\n  100% opacity={value}\n");
        let r = Board::of(&scene(&page(&block, "", "dim 1s infinite")));
        assert_eq!(r.keys("motion0", "opacity"), [(0.0, 1.0), (1000.0, 0.0)], "{value}");
    }
}

/// A call that leaves out an optional parameter hands it `none`, as it
/// does as the Experience runs, so a body that returns another parameter
/// keys that one's value.
#[test]
fn a_call_that_leaves_out_an_optional_keys_what_it_returns() {
    let block = "fn alpha(x: number, spare: option<number>): number = x\n\nkeyframes dim\n  0% opacity=1\n  100% opacity=alpha(0.4)\n";
    let r = Board::of(&scene(&page(block, "", "dim 1s infinite")));
    assert_eq!(r.keys("motion0", "opacity"), [(0.0, 1.0), (1000.0, 0.4)]);
}

/// A frame's value reads nothing that changes while the Experience runs:
/// a derive read, or handed to a `fn`, is refused, by its name.
#[test]
fn a_frame_value_that_reads_what_changes_is_refused() {
    for (declared, value, read) in [
        ("derive faint = 0.4\n", "faint", "faint"),
        ("derive faint = 0.4\nfn half(x: number): number = x / 2\n", "half(faint)", "faint"),
    ] {
        let block = format!("{declared}\nkeyframes dim\n  0% opacity=1\n  100% opacity={value}\n");
        let refused = refusals(&page(&block, "", "dim 1s infinite"));
        assert_eq!(refused.iter().map(|(id, _)| *id).collect::<Vec<_>>(), ["keyframes.value"], "{value}: {refused:?}");
        assert!(refused[0].1.contains(&format!("reads `{read}`, which changes while the Experience runs")), "{value}: {refused:?}");
    }
}

/// A text worked out for a color is read as a color is written: one that
/// is no color is refused, with what it was worked out as.
#[test]
fn a_worked_color_that_is_no_color_is_refused() {
    let block = "fn tint(): string = \"pale\"\n\nkeyframes wash\n  0% background-color=#000000\n  100% background-color=tint()\n";
    let refused = refusals(&page(block, "", "wash 1s infinite"));
    assert_eq!(refused, [("keyframes.value", "this value of `background-color` is worked out as `pale`, which is not a color".to_string())]);
    let block = "fn tint(): string = \"#2f7d63\"\n\nkeyframes wash\n  0% background-color=#000000\n  100% background-color=tint()\n";
    assert!(compiled(&page(block, "", "wash 1s infinite")).is_ok());
}

/// A value the machine stops working out, such as a text joined to itself
/// until it is past what a value may hold, is refused with what stopped
/// it, in the machine's words.
#[test]
fn a_worked_value_that_stops_the_machine_is_refused() {
    let mut value = String::from("\"#2f7d63\"");
    for _ in 0..14 {
        value = format!("twice({value})");
    }
    let block = format!("fn twice(s: string): string = `${{s}}${{s}}`\n\nkeyframes wash\n  0% background-color=#000000\n  100% background-color={value}\n");
    let refused = refusals(&page(&block, "", "wash 1s infinite"));
    assert_eq!(refused, [("keyframes.value", "this value of `background-color` cannot be worked out when the file compiles: a value grew past 32 levels deep or 65536 units".to_string())]);
}

/// A worked value counts as points where a length eases in one unit, even
/// one worked out as 0, and the refusal says so (UNIV-7840).
#[test]
fn a_worked_value_counts_as_points_beside_a_percent() {
    let block = "fn zero(): number = 0\n\nkeyframes slide\n  0% padding-top=zero()\n  100% padding-top=\"50%\"\n";
    let refused = refusals(&page(block, "", "slide 1s infinite"));
    assert_eq!(
        refused,
        [("keyframes.units", "`slide` keys `padding-top` both in points and as a percent, a value worked out when the file compiles counting as points: one key eases to the next only in one unit".to_string())]
    );
}

/// A program past one of a plan's limits, here one task more than a plan
/// holds, is refused as too large (`limit.plan`) whether or not a frame's
/// value is worked out over a copy of its plan: never a fault.
#[test]
fn a_program_past_a_plans_limits_is_too_large_beside_a_worked_frame_value() {
    let tasks: String = (0..65).map(|n| format!("  task t{n}  when waiting\n    change(close)\n\n")).collect();
    let main = MAIN.replace("  action open\n", &format!("  state waiting = true\n\n{tasks}  action open\n"));
    for value in ["0.5", "faded(2)"] {
        let page = page(&format!("fn faded(x: number): number = 1 / x\n\nkeyframes dim\n  0% opacity=1\n  100% opacity={value}\n"), "", "dim 1s infinite");
        let files = [("main.pr", main.as_str()), ("page.pr", page.as_str())];
        let refused = compile_with_scene(&files, "main", &HEADER).err().expect("refused");
        let ids: Vec<&str> = refused.refusals.iter().map(|refusal| refusal.id).collect();
        assert_eq!((ids, refused.faults.len()), (vec!["limit.plan"], 0), "{value}: {:?}", refused.faults);
    }
}

/// A program refused where its plan is written, here for a boolean shown
/// in a template, is refused for that alone beside a worked frame value:
/// its frames are not worked out over a plan that holds a refused body,
/// and nothing is a fault.
#[test]
fn a_program_refused_as_its_plan_is_written_is_refused_for_that_alone() {
    let main = MAIN.replace("  action open\n    nav = push(nav, path(\"page\"))\n", "  state flag = false\n  state note = \"\"\n\n  action open\n    note = `${flag}`\n    nav = push(nav, path(\"page\"))\n");
    let page = page("fn faded(x: number): number = 1 / x\n\nkeyframes dim\n  0% opacity=1\n  100% opacity=faded(2)\n", "", "dim 1s infinite");
    let files = [("main.pr", main.as_str()), ("page.pr", page.as_str())];
    let refused = compile_with_scene(&files, "main", &HEADER).err().expect("refused");
    let ids: Vec<&str> = refused.refusals.iter().map(|refusal| refusal.id).collect();
    assert_eq!((ids, refused.faults.len()), (vec!["template.not_text"], 0), "{:?}", refused.faults);
}

/// A worked number is held as a bound value is: past what the scene
/// stores at the largest `f32`, and below a length's floor at its floor.
#[test]
fn a_worked_number_past_its_range_is_held() {
    let block = "fn huge(): number = 1000000000000000000000 * 1000000000000000000000\n\nkeyframes nudge\n  0% margin-top=0\n  100% margin-top=huge()\n";
    let r = Board::of(&scene(&page(block, "", "nudge 1s infinite")));
    assert_eq!(r.keys("motion0", "marginTop"), [(0.0, 0.0), (1000.0, f64::from(f32::MAX))]);
    let block = "fn less(): number = 0 - 8\n\nkeyframes pad\n  0% padding-top=4\n  100% padding-top=less()\n";
    let r = Board::of(&scene(&page(block, "", "pad 1s infinite")));
    assert_eq!(r.keys("motion0", "paddingTop"), [(0.0, 4.0), (1000.0, 0.0)]);
}

/// A program with a router and a task that waits works its frame values
/// out over a copy of its plan written so far, which loads with its
/// derive rows before the tasks' waiting conditions are written; the plan
/// it ships is the one the value written out gives, byte for byte.
#[test]
fn a_frame_value_is_worked_out_beside_a_router_and_a_task() {
    let main = MAIN.replace("  action open\n", "  state waiting = true\n\n  task later  when waiting\n    change(close)\n\n  action open\n");
    let page = |value: &str| page(&format!("fn faded(x: number): number = 1 / x\n\nkeyframes dim\n  0% opacity=1\n  100% opacity={value}\n"), "", "dim 1s infinite");
    let built = |value: &str| {
        let page = page(value);
        let files = [("main.pr", main.as_str()), ("page.pr", page.as_str())];
        compile_with_scene(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}\n{:?}", refused.text(&files), refused.faults))
    };
    let (worked, written) = (built("faded(2)"), built("0.5"));
    assert_eq!(Board::of(&worked.0).keys("motion0", "opacity"), [(0.0, 1.0), (1000.0, 0.5)]);
    assert_eq!(worked.0, written.0, "the plan");
}

/// A block the author names with one of Nux's own curve words is played
/// by that name; a word of CSS's own curves is still read as a curve.
#[test]
fn a_block_named_as_a_nux_curve_is_played_by_its_name() {
    for name in ["spring", "bouncy", "elastic-out"] {
        let block = format!("keyframes {name}\n  50% opacity=0.4\n");
        let r = Board::of(&scene(&page(&block, "", &format!("{name} 1s infinite"))));
        assert_eq!(r.keys("motion0", "opacity"), [(0.0, 1.0), (500.0, 0.4), (1000.0, 1.0)], "{name}");
        // Once the name is read, the same word is a curve.
        let twice = page(&block, "", &format!("{name} 1s {name} infinite"));
        assert_eq!(compiled(&twice).err(), Some(vec!["easing.value"]), "{name} twice");
    }
}

/// Every time an animation is written in is held to the last frame the
/// engine keeps, the largest `f32` at or below `u32::MAX`: its duration,
/// its delay, and a block's own length and keys.
#[test]
fn a_time_past_the_engines_frames_is_held_at_the_last() {
    const LAST: f64 = 4_294_967_040.0;
    let r = Board::of(&scene(&page(BREATHE, "", "breathe 5000000s infinite")));
    assert_eq!(r.number(r.timeline("motion0"), "duration"), Some(LAST));
    let r = Board::of(&scene(&page(BREATHE, "", "breathe 1s 5000000s infinite")));
    assert_eq!(r.number(r.timeline("motion0.wait"), "duration"), Some(LAST));
    let long = "keyframes long\n  0ms opacity=0\n  5000000s opacity=1\n";
    let r = Board::of(&scene(&page(long, "", "long infinite")));
    assert_eq!(r.number(r.timeline("motion0"), "duration"), Some(LAST));
    assert_eq!(r.keys("motion0", "opacity"), [(0.0, 0.0), (LAST, 1.0)]);
}

/// A curve's control points are held to what the scene stores, an `f32`:
/// one too large to store plays as the largest, and is never a fault. A
/// margin has no bound, so its curve is written whole.
#[test]
fn a_curves_points_are_held_to_what_the_scene_stores() {
    let nudge = "keyframes nudge\n  50% margin-top=8\n";
    for (curve, held) in [("cubic-bezier(0.2, 1e40, 0.8, 1)", f64::from(f32::MAX)), ("cubic-bezier(0.2, -1e40, 0.8, 1)", f64::from(f32::MIN))] {
        let r = Board::of(&scene(&page(nudge, "", &format!("nudge 1s {curve} infinite"))));
        let cubic = r.of_type("CubicEaseInterpolatorBase");
        assert!(!cubic.is_empty(), "{curve}");
        for at in cubic {
            let points: Vec<f64> = ["x1", "y1", "x2", "y2"].iter().map(|name| r.number(at, name).unwrap_or(0.0)).collect();
            assert_eq!(points, [f64::from(0.2_f32), held, f64::from(0.8_f32), 1.0], "{curve}");
        }
    }
}

/// A curve that passes the end of `opacity`'s range is held at 1 while it
/// would pass it. `cubic-bezier(0, 2, 1, 2)` from 0 to 1 is `y(u) = 6u -
/// 6u² + u³`, which is 1 where `(u - 1)(u² - 5u + 1) = 0`, so at `u = (5 -
/// √21) / 2 = 0.2087122`, where its time is `x(u) = 3u² - 2u³ = 0.1124990`:
/// 168.7ms into a 1500ms play, frame 169. The part before is the curve's
/// own from `u = 0` to there, cut on both axes: its time controls are 0
/// and `u² / x(u) = 1 / (3 - 2u) = 0.3872103`, and its value controls `2u
/// = 0.4174243` and `4u - 2u² = 0.7477271`. From frame 169 to the end the
/// opacity holds at 1.
///
/// Oracle: the curve, worked by hand above, and CSS, which holds an
/// animated value to its property's range: Chrome 158.0.0.0 gives this
/// curve's opacity at 750ms as 1.
#[test]
fn an_overshooting_curve_holds_opacity_at_one() {
    let block = "keyframes fade\n  0% opacity=0\n  100% opacity=1\n";
    let r = Board::of(&scene(&page(block, "", "fade 1500ms cubic-bezier(0, 2, 1, 2) infinite")));
    assert_eq!(r.keys("motion0", "opacity"), [(0.0, 0.0), (169.0, 1.0), (1500.0, 1.0)]);
    assert_eq!(r.interpolations("motion0", "opacity")[..2], [2, 0], "the curve up to the crossing, then held");
    let [curve] = r.value_curves()[..] else { panic!("one value curve: {:?}", r.value_curves()) };
    for (written, by_hand) in curve.iter().zip([0.0, 0.417_424_3, 0.387_210_3, 0.747_727_1]) {
        assert!((written - by_hand).abs() < 1e-6, "{curve:?}");
    }
}

/// A curve that passes the start of a padding's range is held at 0 while
/// it would pass it. `cubic-bezier(0, -1, 1, 1)` is `y(u) = u(-5u² + 9u -
/// 3)`, below 0 until `u = (9 - √21) / 10 = 0.4417424`, where its time is
/// `3u² - 2u³ = 0.4130091`: frame 413 of a 1000ms play. The padding holds
/// at 0 until then, and eases along the rest of the curve to 8.
///
/// Oracle: the curve, worked by hand above, and CSS: Chrome 158.0.0.0
/// gives this curve's `padding-top` from 0 to 8px at 200ms as 0px.
#[test]
fn an_undershooting_curve_holds_padding_at_zero() {
    let block = "keyframes open\n  0% padding-top=0\n  100% padding-top=8\n";
    let r = Board::of(&scene(&page(block, "", "open 1s cubic-bezier(0, -1, 1, 1) infinite")));
    assert_eq!(r.keys("motion0", "paddingTop"), [(0.0, 0.0), (413.0, 0.0), (1000.0, 8.0)]);
    assert_eq!(r.interpolations("motion0", "paddingTop")[..2], [0, 2], "held, then the rest of the curve");
    assert_eq!(r.value_curves().len(), 1);
}

/// A margin and `letter-spacing` take any value, so a curve past its ends
/// is written whole: two keys and the curve as written.
#[test]
fn an_unbounded_property_keeps_its_curve_whole() {
    for (property, name) in [("margin-top", "marginTop"), ("letter-spacing", "letterSpacing")] {
        let block = format!("keyframes nudge\n  0% {property}=0\n  100% {property}=8\n");
        let r = Board::of(&scene(&page(&block, "", "nudge 1s cubic-bezier(0, -1, 1, 1) infinite")));
        assert_eq!(r.keys("motion0", name), [(0.0, 0.0), (1000.0, 8.0)], "{property}");
        assert!(r.value_curves().is_empty(), "{property}");
    }
}

/// A curve that passes its bound and comes back inside one frame holds
/// nothing. `cubic-bezier(0.25, 0, 0.25, 1.2)` from 0 to 0.9785 passes 1
/// at `u = 0.9110899` and comes back at `u = 0.9349610`, 8.987ms and
/// 9.492ms into an 11ms play: both on frame 9. The curve is cut there, at
/// 1, with no hold.
#[test]
fn a_crossing_pair_inside_one_frame_holds_nothing() {
    let block = "keyframes peek\n  0% opacity=0\n  100% opacity=0.9785\n";
    let r = Board::of(&scene(&page(block, "", "peek 11ms cubic-bezier(0.25, 0, 0.25, 1.2) infinite")));
    assert_eq!(r.keys("motion0", "opacity"), [(0.0, 0.0), (9.0, 1.0), (11.0, 0.979)]);
    assert_eq!(r.interpolations("motion0", "opacity")[..2], [2, 2], "two parts of the curve, no hold");
    assert_eq!(r.value_curves().len(), 2);
}

/// A curve as far past its ends as the scene stores is held too: every
/// key of `opacity` is inside 0 to 1, and it is never a fault.
#[test]
fn a_curve_past_what_the_scene_stores_holds_opacity_too() {
    for curve in ["cubic-bezier(0.2, 1e40, 0.8, 1)", "cubic-bezier(0.2, -1e40, 0.8, 1)"] {
        let r = Board::of(&scene(&page(BREATHE, "", &format!("breathe 1s {curve} infinite"))));
        let keys = r.keys("motion0", "opacity");
        assert!(keys.iter().all(|(_, value)| (0.0..=1.0).contains(value)), "{curve}: {keys:?}");
        assert!(keys.len() > 3, "{curve}: cut where it passes: {keys:?}");
    }
}

/// A page whose text rises once and runs `reveal` when it has.
const ENDS: &str = "keyframes rise\n  from opacity=0\n\ncomponent Page\n  props\n    close: action\n  state ready = false\n\n  action reveal\n    ready = true\n\n  view\n    column\n      text \"Saved\" id=\"line\" animation=\"rise 300ms\" animationend=reveal\n      button press=close\n        text \"Close\"\n";

/// `animationend=` is one `engine_events` row of the text's object, which
/// runs `reveal`, and the event that row names is one of the artboard's
/// own, which the text's layer fires once, on entering the state it holds
/// still in after the animation has played and the text's own values are
/// back.
///
/// Oracle: CSS Animations, `animationend` is dispatched once when an
/// animation that is not `infinite` completes; the plan format's
/// `engine_events` table (component, object, event name, action); the
/// engine's fire records (`StateMachineFireEvent`'s `eventId` is the local
/// id of an `Event` of the artboard).
#[test]
fn animationend_is_an_engine_event_the_layer_fires_when_the_animation_ends() {
    let files = [("main.pr", MAIN), ("page.pr", ENDS)];
    let (plan, names, _scene) = compile_with_scene(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let t = plan.tables();
    let page = t.components.iter().position(|row| t.string(row.name) == Some("Page")).expect("Page");
    let page = primer_plan::ComponentId(u32::try_from(page).unwrap());
    let line = names.object(page, "line").expect("the text's object");
    let [row] = &t.engine_events[..] else { panic!("one engine event: {:?}", t.engine_events) };
    assert_eq!((row.component, row.object), (page, line));
    assert!(matches!(row.does, primer_plan::Does::Action(0)), "Page's one action, reveal: {:?}", row.does);
    assert_eq!(row.arguments.len, 0, "reveal takes no value");
    let event = t.string(row.event).expect("its name");

    let r = Board::of(&plan);
    let named: Vec<usize> = r.of_type("EventBase").into_iter().filter(|at| r.name(*at) == event).collect();
    let [named] = named[..] else { panic!("one event named {event}: {named:?}") };
    let fires = r.of_type("StateMachineFireEventBase");
    let [fire] = fires[..] else { panic!("one fire: {fires:?}") };
    assert_eq!(r.number(fire, "eventId"), Some(named as f64), "the fire names the event by its local id");
    let state = (0..fire).rev().find(|at| r.objects[*at].0 == "AnimationStateBase").expect("the state that fires it");
    let timelines = r.timelines();
    let place = |name: &str| timelines.iter().position(|one| one == name).unwrap_or_else(|| panic!("no timeline {name}: {timelines:?}")) as f64;
    assert_eq!(r.number(state, "animationId"), Some(place("motion.still")), "fired by the state that holds still once the animation has played");
    let states: Vec<f64> = r.of_type("AnimationStateBase").into_iter().map(|at| r.number(at, "animationId").unwrap_or(0.0)).collect();
    assert_eq!(states, [place("motion0"), place("motion0.rest"), place("motion.still")], "it plays, puts back the text's own values, then holds still and fires");

    // With no `animationend=`, no event and no row.
    let quiet = ENDS.replace(" animationend=reveal", "");
    let files = [("main.pr", MAIN), ("page.pr", quiet.as_str())];
    let (plan, _, _scene) = compile_with_scene(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert!(plan.tables().engine_events.is_empty());
    let r = Board::of(&plan);
    assert!(r.of_type("StateMachineFireEventBase").is_empty());
    assert!(!r.of_type("EventBase").into_iter().any(|at| r.name(at).starts_with("animationend")));
}

/// `animationend=` beside an animation with `infinite`, which never ends,
/// on an element that plays none, and spelled another way, is refused
/// with the spelling that runs.
#[test]
fn animationend_waits_for_an_animation_that_ends() {
    let infinite = ENDS.replace("animation=\"rise 300ms\"", "animation=\"rise 300ms infinite\"");
    assert_eq!(compiled(&infinite).err(), Some(vec!["animationend.infinite"]));
    let none = ENDS.replace(" animation=\"rise 300ms\"", "");
    assert_eq!(compiled(&none).err(), Some(vec!["animationend.no_animation"]));
    for (spelled, id) in [("ended", "animationend.spelling"), ("animationEnd", "animationend.spelling"), ("onAnimationEnd", "foreign.on_animation_end")] {
        let written = ENDS.replace("animationend=reveal", &format!("{spelled}=reveal"));
        assert_eq!(compiled(&written).err(), Some(vec![id]), "{spelled}");
    }
}

/// A page whose coin drops for 450ms and settles for 300ms more, its block
/// cued at 450ms, and the count it adds 10 to there.
const CUES: &str = "keyframes drop\n  0ms translate=\"0 -120\"\n  450ms translate=\"0 0\" cue=\"landed\"\n  750ms translate=\"0 0\"\n\ncomponent Page\n  props\n    close: action\n  state coins = 0\n\n  action add_ten\n    coins = coins + 10\n\n  view\n    column\n      box id=\"coin\" width=24 height=24 animation=\"drop 750ms\" animationcue=add_ten\n      text `${coins} coins`\n      button press=close\n        text \"Close\"\n";

/// The callback keys of the timeline named `name`: for each, the local id
/// of the record it keys, the property it keys by the engine's name, and
/// its frame.
fn callbacks(r: &Board, name: &str) -> Vec<(f64, String, f64)> {
    let mut found = Vec::new();
    let (mut object, mut property) = (None, String::new());
    for one in r.timeline(name) + 1..r.objects.len() {
        match r.objects[one].0.as_str() {
            "LinearAnimationBase" | "StateMachineBase" => break,
            "KeyedObjectBase" => object = r.number(one, "objectId"),
            "KeyedPropertyBase" => property = property_symbol_for_key(r.number(one, "propertyKey").expect("a key") as u16).unwrap_or_default().to_owned(),
            "KeyFrameCallbackBase" => {
                assert!(r.get(one, "interpolationType").is_none(), "a callback key eases along nothing");
                found.push((object.expect("a key under a keyed object"), property.clone(), r.number(one, "frame").expect("a frame")));
            }
            _ => {}
        }
    }
    found
}

/// `animationcue=` is one `engine_events` row of the box's object, which
/// runs `add_ten`, and the event that row names is one of the artboard's
/// own, whose trigger the box's timeline keys with one callback key at the
/// frame the block's cue falls on: 450 of a 750ms play, and stretched with
/// the block, 900 of a 1500ms one. An `infinite` play keys it the same, on
/// a timeline that loops. With no `animationcue=` nothing is keyed.
///
/// Oracle: CSS Animations (a block in times written with a duration is
/// stretched evenly to it, so a time of the block lands at its share of
/// the duration); the engine's records (`KeyFrameCallback`, type 171,
/// keyed on `Event`'s `trigger`, 395, reports the event as a play passes
/// its frame, upstream's `KeyedObject::reportKeyedCallbacks`); the plan
/// format's `engine_events` table.
#[test]
fn animationcue_keys_its_event_at_the_cue_at_each_duration() {
    for (played, frame) in [("drop 750ms", 450.0), ("drop 1500ms", 900.0), ("drop 750ms infinite", 450.0)] {
        let page = CUES.replace("drop 750ms", played);
        let files = [("main.pr", MAIN), ("page.pr", page.as_str())];
        let (plan, names, _scene) = compile_with_scene(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let t = plan.tables();
        let component = t.components.iter().position(|row| t.string(row.name) == Some("Page")).expect("Page");
        let component = primer_plan::ComponentId(u32::try_from(component).unwrap());
        let coin = names.object(component, "coin").expect("the coin's object");
        let [row] = &t.engine_events[..] else { panic!("one engine event: {:?}", t.engine_events) };
        assert_eq!((row.component, row.object), (component, coin));
        assert!(matches!(row.does, primer_plan::Does::Action(0)), "Page's one action, add_ten: {:?}", row.does);
        let event = t.string(row.event).expect("its name");
        assert_eq!(event, format!("animationcue {}", coin.0));

        let r = Board::of(&plan);
        let named: Vec<usize> = r.of_type("EventBase").into_iter().filter(|at| r.name(*at) == event).collect();
        let [named] = named[..] else { panic!("one event named {event}: {named:?}") };
        assert_eq!(callbacks(&r, "motion0"), [(named as f64, "EventBase::triggerPropertyKey".to_owned(), frame)], "{played}");
        assert!(r.of_type("StateMachineFireEventBase").is_empty(), "{played}: no state fires the cue");
        let looped = if played.ends_with("infinite") { 1.0 } else { 0.0 };
        // A one shot is the engine's default, 0, which the file leaves out.
        assert_eq!(r.number(r.timeline("motion0"), "loopValue").unwrap_or(0.0), looped, "{played}");
    }
    let quiet = CUES.replace(" animationcue=add_ten", "");
    let r = Board::of(&scene(&quiet));
    assert!(r.of_type("KeyFrameCallbackBase").is_empty());
    assert!(!r.of_type("EventBase").into_iter().any(|at| r.name(at).starts_with("animationcue")));
}

/// A block holds one cue, at a time it plays; an element names an action
/// at a cue only beside an animation whose block writes one; a cue's name
/// is quoted text.
#[test]
fn a_cue_is_one_time_the_block_plays() {
    let twice = CUES.replace("  750ms translate=\"0 0\"\n", "  600ms cue=\"settled\"\n  750ms translate=\"0 0\"\n");
    assert_eq!(compiled(&twice).err(), Some(vec!["keyframes.cue_twice"]));
    let past = CUES.replace(" cue=\"landed\"", "").replace("  750ms translate=\"0 0\"\n", "  750ms translate=\"0 0\"\n  900ms cue=\"landed\"\n");
    assert_eq!(compiled(&past).err(), Some(vec!["keyframes.cue_past_end"]));
    let outside = CUES.replace("keyframes drop\n", "keyframes drop work-end=400ms\n");
    assert_eq!(compiled(&outside).err(), Some(vec!["keyframes.cue_past_end"]));
    let inside = CUES.replace("keyframes drop\n", "keyframes drop work-start=100ms work-end=500ms\n");
    assert_eq!(compiled(&inside).err(), None);
    let uncued = CUES.replace(" cue=\"landed\"", "");
    assert_eq!(compiled(&uncued).err(), Some(vec!["animationcue.no_cue"]));
    let unplayed = CUES.replace(" animation=\"drop 750ms\"", "");
    assert_eq!(compiled(&unplayed).err(), Some(vec!["animationcue.no_cue"]));
    let bare = CUES.replace("cue=\"landed\"", "cue=landed");
    assert_eq!(compiled(&bare).err(), Some(vec!["value.unquoted"]));
    // A block in percents takes a cue at a share of its length, and a line
    // with only a cue keys nothing.
    let percents = CUES.replace(
        "  0ms translate=\"0 -120\"\n  450ms translate=\"0 0\" cue=\"landed\"\n  750ms translate=\"0 0\"\n",
        "  0% translate=\"0 -120\"\n  60% cue=\"landed\"\n  100% translate=\"0 0\"\n",
    );
    let r = Board::of(&scene(&percents));
    let callbacks = callbacks(&r, "motion0");
    assert_eq!(callbacks.iter().map(|(_, _, frame)| *frame).collect::<Vec<_>>(), [450.0]);
    let frames: Vec<f64> = r.keys("motion0", "y").into_iter().map(|(frame, _)| frame).collect();
    assert_eq!(frames, [0.0, 750.0], "the cue's line keys nothing");
}

/// An element an `if` or a `match` shows plays only an `infinite`
/// animation, which runs from the component's start whether the arm is
/// shown or not, so it hears no cue: its action would run while the
/// element is hidden, and read a `case some(v)` binding while the subject
/// is `none`. The same element outside the arm hears it.
#[test]
fn an_element_an_if_or_a_match_shows_hears_no_cue() {
    let looped = CUES.replace("drop 750ms", "drop 750ms infinite");
    assert_eq!(compiled(&looped).err(), None);
    let shown = looped.replace("  state coins = 0\n", "  state coins = 0\n  state show = false\n").replace(
        "      box id=\"coin\" width=24 height=24 animation=\"drop 750ms infinite\" animationcue=add_ten\n",
        "      if show\n        box id=\"coin\" width=24 height=24 animation=\"drop 750ms infinite\" animationcue=add_ten\n",
    );
    assert_eq!(compiled(&shown).err(), Some(vec!["animationcue.in_if"]));
    let matched = looped
        .replace("  state coins = 0\n", "  state coins = 0\n  state choice: option<string> = none\n")
        .replace("  action add_ten\n    coins = coins + 10\n", "  action add_ten\n    coins = coins + 10\n  action record(v: string)\n    coins = coins + 1\n")
        .replace(
            "      box id=\"coin\" width=24 height=24 animation=\"drop 750ms infinite\" animationcue=add_ten\n",
            "      match choice\n        case some(v)\n          box id=\"coin\" width=24 height=24 animation=\"drop 750ms infinite\" animationcue=record(v)\n        case none\n          text \"None yet\"\n",
        );
    assert_eq!(compiled(&matched).err(), Some(vec!["animationcue.in_if"]));
}

/// A cue in a block in times falls inside a work area written in percents
/// when it sits on its edge exactly: `290ms` of a `1000ms` block is `29%`,
/// and `140ms` is `14%`, though `290 / 1000 * 100` is a little under 29 in
/// floating point and `140 / 1000 * 100` a little over 14.
///
/// Oracle: arithmetic (29% of 1000ms is 290ms; 14% of it is 140ms).
#[test]
fn a_cue_on_the_edge_of_a_work_area_in_percents_plays() {
    let block = |area: &str, cue: &str| {
        CUES.replace(
            "keyframes drop\n  0ms translate=\"0 -120\"\n  450ms translate=\"0 0\" cue=\"landed\"\n  750ms translate=\"0 0\"\n",
            &format!("keyframes drop {area}\n  0ms translate=\"0 -120\"\n  {cue} translate=\"0 0\" cue=\"landed\"\n  1000ms translate=\"0 0\"\n"),
        )
    };
    assert_eq!(compiled(&block("work-start=29%", "290ms")).err(), None);
    assert_eq!(compiled(&block("work-end=14%", "140ms")).err(), None);
    assert_eq!(compiled(&block("work-start=29%", "289ms")).err(), Some(vec!["keyframes.cue_past_end"]));
    assert_eq!(compiled(&block("work-end=14%", "141ms")).err(), Some(vec!["keyframes.cue_past_end"]));
}

/// A block in percents whose work area is written in times is judged for
/// each play that hears its cue: `60%` of a 500ms play is 300ms, before a
/// `work-start=` at 400ms, so the action would never run and the play is
/// refused; of a 1000ms play it is 600ms, inside, and the key lands there.
///
/// Oracle: CSS Animations (a percent of a block is that share of the
/// duration), and the work area as `Animation::frames` places it, a time
/// in a block in percents being that time of the play.
#[test]
fn a_percent_cue_is_judged_against_a_work_area_in_times_for_each_play() {
    let percents = CUES
        .replace(
            "keyframes drop\n  0ms translate=\"0 -120\"\n  450ms translate=\"0 0\" cue=\"landed\"\n  750ms translate=\"0 0\"\n",
            "keyframes drop work-start=400ms\n  0% translate=\"0 -120\"\n  60% cue=\"landed\"\n  100% translate=\"0 0\"\n",
        );
    let short = percents.replace("drop 750ms", "drop 500ms");
    assert_eq!(compiled(&short).err(), Some(vec!["keyframes.cue_past_end"]));
    let long = percents.replace("drop 750ms", "drop 1000ms");
    assert_eq!(compiled(&long).err(), None);
    let r = Board::of(&scene(&long));
    assert_eq!(callbacks(&r, "motion0").iter().map(|(_, _, frame)| *frame).collect::<Vec<_>>(), [600.0]);
    // One element that plays the block too briefly is refused beside one
    // that plays it long enough.
    let both = long.replace(
        "      text `${coins} coins`\n",
        "      box id=\"second\" width=24 height=24 animation=\"drop 500ms\" animationcue=add_ten\n      text `${coins} coins`\n",
    );
    assert_eq!(compiled(&both).err(), Some(vec!["keyframes.cue_past_end"]));
}

/// A frame keys `translate`, `rotate` and `scale` on the element's box,
/// where it is drawn: `translate` on its `x` and `y`, one length alone
/// across with 0 down; `rotate` in radians, from degrees or `turn`s;
/// `scale` on both its scales, one number alone on both.
///
/// Oracle: CSS Transforms 2's individual transform properties (one value
/// of `translate` is x, with y 0; one value of `scale` is both; `0.25turn`
/// is 90deg, -90deg is -pi/2 radians), interpolated each number apart as
/// CSS interpolates them.
#[test]
fn a_frame_keys_translate_rotate_and_scale_on_the_box() {
    let block = "keyframes rise\n  0% translate=\"0 24\" rotate=-90 scale=0.5\n  100% translate=10 rotate=\"0.25turn\" scale=\"1 2\"\n";
    let r = Board::of(&scene(&page(block, "", "rise 1s infinite")));
    assert_eq!(r.keys("motion0", "x"), [(0.0, 0.0), (1000.0, 10.0)]);
    assert_eq!(r.keys("motion0", "y"), [(0.0, 24.0), (1000.0, 0.0)]);
    assert_eq!(r.keys("motion0", "rotation"), [(0.0, -1.571), (1000.0, 1.571)]);
    assert_eq!(r.keys("motion0", "scaleX"), [(0.0, 0.5), (1000.0, 1.0)]);
    assert_eq!(r.keys("motion0", "scaleY"), [(0.0, 0.5), (1000.0, 2.0)]);
}

/// A `translate`, `rotate` or `scale` a frame works out when the file
/// compiles keys what the same value written out keys: `rotate=(45 + 45)`
/// a quarter turn in radians, `translate=(5 + 5)` 10 across and none down,
/// `scale=(1 + 1)` both sizes doubled.
///
/// Oracle: the same block with each value written out, and CSS, where a
/// value worked out by `calc()` is the value it comes to.
#[test]
fn a_move_worked_out_keys_as_one_written_out() {
    let keys = |block: &str| {
        let r = Board::of(&scene(&page(block, "", "turn 1s infinite")));
        ["x", "y", "rotation", "scaleX", "scaleY"].map(|property| r.keys("motion0", property))
    };
    let written = keys("keyframes turn\n  0% translate=0 rotate=0 scale=1\n  100% translate=10 rotate=90 scale=2\n");
    let worked = keys("keyframes turn\n  0% translate=0 rotate=0 scale=1\n  100% translate=(5 + 5) rotate=(45 + 45) scale=(1 + 1)\n");
    assert_eq!(worked, written);
    assert_eq!(written[2], [(0.0, 0.0), (1000.0, 1.571)], "a quarter turn in radians");
    assert_eq!(written[1], [(0.0, 0.0), (1000.0, 0.0)], "one length moves across only");
}

/// A first or last frame a block leaves out holds the element's own
/// `translate`, `rotate` or `scale`, as written on it, or its initial
/// value: none moved, unturned, at its own size.
#[test]
fn a_missing_frame_holds_the_element_s_own_move() {
    let block = "keyframes nudge\n  50% translate=\"0 0\" rotate=0 scale=2\n";
    let r = Board::of(&scene(&page(block, "translate=\"5 6\" rotate=30", "nudge 1s infinite")));
    assert_eq!(r.keys("motion0", "x"), [(0.0, 5.0), (500.0, 0.0), (1000.0, 5.0)]);
    assert_eq!(r.keys("motion0", "y"), [(0.0, 6.0), (500.0, 0.0), (1000.0, 6.0)]);
    assert_eq!(r.keys("motion0", "rotation"), [(0.0, 0.524), (500.0, 0.0), (1000.0, 0.524)]);
    assert_eq!(r.keys("motion0", "scaleX"), [(0.0, 1.0), (500.0, 2.0), (1000.0, 1.0)], "its initial size");
}

/// A `rotate` worked out as the view runs is the machine's, so a block
/// that keys `rotate` and leaves out a first or last frame has no own
/// turn the records could hold there: it is refused until the block
/// writes those frames, as a worked opacity is.
#[test]
fn a_worked_turn_fills_no_missing_frame() {
    let block = "keyframes nudge\n  50% rotate=0\n";
    assert_eq!(compiled(&page(block, "rotate=((busy ? 1 : 0) * 90)", "nudge 1s infinite")).err(), Some(vec!["keyframes.missing_frame"]));
    let whole = "keyframes nudge\n  0% rotate=90\n  50% rotate=0\n  100% rotate=90\n";
    assert_eq!(compiled(&page(whole, "rotate=((busy ? 1 : 0) * 90)", "nudge 1s infinite")).err(), None);
}

/// An element whose animation keys `rotate` or `scale` turns about its
/// center, with or without one written on it, so it has an origin record
/// at its center; one whose animation keys only `translate` has none.
///
/// Oracle: CSS's initial `transform-origin`, `50% 50%`, which applies to a
/// keyed turn as to a written one; the engine's `ComponentOrigin`, the
/// pivot of the box it is under, at its top left when there is none.
#[test]
fn a_keyed_turn_or_scale_turns_about_the_center() {
    let origin = |block: &str| {
        let r = Board::of(&scene(&page(block, "", "spin 1s infinite")));
        r.of_type("ComponentOriginBase")
            .into_iter()
            .map(|at| {
                let parent = r.number(at, "parentId").expect("an origin's parent") as usize;
                (r.objects[parent].0.clone(), r.number(at, "originX"), r.number(at, "originY"))
            })
            .collect::<Vec<_>>()
    };
    for block in ["keyframes spin\n  100% rotate=90\n", "keyframes spin\n  100% scale=2\n"] {
        assert_eq!(origin(block), [("LayoutComponentBase".to_owned(), Some(0.5), Some(0.5))], "{block}");
    }
    assert_eq!(origin("keyframes spin\n  100% translate=\"0 8\"\n"), [], "a box that only moves");
}

/// A frame's `translate`, `rotate` or `scale` written in a form the look
/// refuses is refused: a percent of a `translate`, the markup's
/// `translate-y`, an angle with no unit CSS has.
#[test]
fn a_frame_s_move_is_written_as_the_look_writes_it() {
    for (block, id) in [
        ("keyframes rise\n  0% translate=\"0 50%\"\n", "style.value"),
        ("keyframes rise\n  0% rotate=\"30degs\"\n", "style.value"),
        ("keyframes rise\n  0% translate-y=24\n", "keyframes.property"),
    ] {
        assert_eq!(compiled(&page(block, "", "rise 1s infinite")).err(), Some(vec![id]), "{block}");
    }
}

/// A page whose one `svg` draws `parts`, after `blocks`.
fn drawn(blocks: &str, parts: &str) -> String {
    format!(
        "{blocks}\ncomponent Page\n  props\n    close: action\n\n  view\n    column\n      svg viewBox=\"0 0 100 100\" width=100\n{parts}      button press=close\n        text \"Close\"\n"
    )
}

/// A part's `animation=` keys the part's own node: `rotate` about its
/// `transform-origin` (UNIV-7827, D1 and D2).
#[test]
fn a_part_keyed_by_animation_turns_its_node() {
    let block = "keyframes ring\n  0% rotate=0\n  100% rotate=-30\n";
    let parts = "        path id=\"clapper\" d=\"M10 10 L20 10 L20 20 Z\" fill=#000 transform-origin=\"12 4\" animation=\"ring 1s infinite\"\n";
    let r = Board::of(&scene(&drawn(block, parts)));
    assert_eq!(r.keys("motion0", "rotation"), [(0.0, 0.0), (1000.0, round(-30f64.to_radians()))]);
}

/// A part's move a function works out keys the number the function gives,
/// as the same number written out does.
#[test]
fn a_part_s_move_worked_out_by_a_function_keys_its_number() {
    let parts = "        path id=\"clapper\" d=\"M10 10 L20 10 L20 20 Z\" fill=#000 transform-origin=\"12 4\" animation=\"ring 1s infinite\"\n";
    let worked = Board::of(&scene(&drawn("fn tilt(): number = 0 - 30\n\nkeyframes ring\n  0% rotate=0\n  100% rotate=tilt()\n", parts)));
    assert_eq!(worked.keys("motion0", "rotation"), [(0.0, 0.0), (1000.0, round(-30f64.to_radians()))]);
}

/// A part's keyed paint is written in the frame as the value itself: one a
/// function works out is refused with what to write instead.
#[test]
fn a_part_s_paint_worked_out_by_a_function_is_refused() {
    let block = "fn leaf(): string = \"#16a34a\"\n\nkeyframes glow\n  0% fill=#ffffff\n  100% fill=leaf()\n";
    let parts = "        circle cx=50 cy=50 r=40 fill=#ffffff animation=\"glow 1s infinite\"\n";
    let refused = refusals(&drawn(block, parts));
    assert_eq!(refused, [("svg.paint_worked", "`fill` in a part's frame is written out; `leaf(…)` is worked out by a function".to_string())]);
}

/// A part's frame value that reads what changes while the Experience runs
/// is refused: a paint as a part's attribute read so is, and a move as a
/// box's frame value read so is, since a part's moves are read as a box's.
#[test]
fn a_part_s_frame_value_that_reads_what_changes_is_refused() {
    let parts = "        circle cx=50 cy=50 r=40 fill=#ffffff transform-origin=\"50 50\" animation=\"glow 1s infinite\"\n";
    for (frame, id) in [("rotate=half(faint)", "keyframes.value"), ("fill=shade(faint)", "svg.not_written_out")] {
        let block = format!(
            "derive faint = 0.4\nfn half(x: number): number = x / 2\nfn shade(x: number): string = \"#16a34a\"\n\nkeyframes glow\n  0% {}\n  100% {frame}\n",
            if frame.starts_with("rotate") { "rotate=0" } else { "fill=#ffffff" }
        );
        let refused = refusals(&drawn(&block, parts));
        assert_eq!(refused.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [id], "{frame}: {refused:?}");
    }
}

/// A part's frame keys its moves in the forms a box's frame takes: a
/// `scale` as a percent, `120%`, keys 1.2 on both its scales, and a
/// `rotate` in `turn`s keys its turn in radians.
///
/// Oracle: CSS Transforms 2, `scale: 120%` is `scale: 1.2`, and `0.25turn`
/// is 90 degrees, a quarter of 2 pi radians.
#[test]
fn a_part_s_frame_takes_a_box_s_forms_of_a_move() {
    let block = "keyframes grow\n  0% scale=1 rotate=0\n  100% scale=\"120%\" rotate=\"0.25turn\"\n";
    let parts = "        rect id=\"tile\" x=10 y=10 width=20 height=20 fill=#000 transform-origin=\"20 20\" animation=\"grow 1s infinite\"\n";
    let r = Board::of(&scene(&drawn(block, parts)));
    assert_eq!(r.keys("motion0", "scaleX"), [(0.0, 1.0), (1000.0, 1.2)]);
    assert_eq!(r.keys("motion0", "scaleY"), [(0.0, 1.0), (1000.0, 1.2)]);
    assert_eq!(r.keys("motion0", "rotation"), [(0.0, 0.0), (1000.0, round(90f64.to_radians()))]);
}

/// A nested part whose frames key `rotate` turns about its
/// `transform-origin`, in the drawing's units under the moves above it: at
/// a quarter turn the corner at (20, 10) of a 10 by 4 blade whose origin
/// is (15, 15), under a group moved (30, 30), lands at (50, 50).
///
/// Oracle: CSS Transforms 1, a turn about an origin `o` maps a point `p` to
/// `o + R(p - o)`; R(90deg), in SVG's units with y down, takes (5, -5) to
/// (5, 5), so (20, 10) lands at (20, 20), then the group's translate adds
/// (30, 30). At rest the blade's corners are (40, 40) to (50, 44).
#[test]
fn a_nested_part_s_keyed_turn_is_about_its_origin() {
    let block = "keyframes spin\n  0% rotate=0\n  100% rotate=90\n";
    let parts = "        g transform=\"translate(30 30)\"\n          rect id=\"blade\" x=10 y=10 width=10 height=4 fill=#000 transform-origin=\"15 15\" animation=\"spin 1s infinite\"\n";
    let r = Board::of(&scene(&drawn(block, parts)));
    let node = r.named("blade");
    // Within the key's rounding to a thousandth of a radian.
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01;
    let resting = r.drawn_under(node, &[]);
    for corner in [(40.0, 40.0), (50.0, 40.0), (50.0, 44.0), (40.0, 44.0)] {
        assert!(resting.iter().any(|p| near(*p, corner)), "rests with a corner at {corner:?}: {resting:?}");
    }
    let turned = r.drawn_under(node, &[(node, "rotation", r.keys("motion0", "rotation")[1].1)]);
    assert!(turned.iter().any(|p| near(*p, (50.0, 50.0))), "turned about (45, 45): {turned:?}");
}

/// A 2D matrix as SVG writes one, `a b c d e f`: a point `(x, y)` lands at
/// `(a x + c y + e, b x + d y + f)`.
type Matrix = [f64; 6];

fn times(m: Matrix, n: Matrix) -> Matrix {
    [m[0] * n[0] + m[2] * n[1], m[1] * n[0] + m[3] * n[1], m[0] * n[2] + m[2] * n[3], m[1] * n[2] + m[3] * n[3], m[0] * n[4] + m[2] * n[5] + m[4], m[1] * n[4] + m[3] * n[5] + m[5]]
}

/// The product of `ms`, the first on the left.
fn product(ms: &[Matrix]) -> Matrix {
    ms.iter().fold([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], |m, n| times(m, *n))
}

fn translate(x: f64, y: f64) -> Matrix {
    [1.0, 0.0, 0.0, 1.0, x, y]
}

fn rotate(degrees: f64) -> Matrix {
    let (sin, cos) = degrees.to_radians().sin_cos();
    [cos, sin, -sin, cos, 0.0, 0.0]
}

fn scale(x: f64, y: f64) -> Matrix {
    [x, 0.0, 0.0, y, 0.0, 0.0]
}

fn skew_x(degrees: f64) -> Matrix {
    [1.0, 0.0, degrees.to_radians().tan(), 1.0, 0.0, 0.0]
}

fn apply(m: Matrix, (x, y): (f64, f64)) -> (f64, f64) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

impl Board {
    /// The local id of the record at `at`'s parent.
    fn parent(&self, at: usize) -> usize {
        self.number(at, "parentId").expect("a parent") as usize
    }

    /// The record named `name`.
    fn named(&self, name: &str) -> usize {
        (0..self.objects.len()).find(|at| matches!(self.get(*at, "name"), Some(D::String(found)) if found == name)).unwrap_or_else(|| panic!("no record named {name}"))
    }

    /// Where the drawing's units take a point drawn by the record at `at`:
    /// each node from it up to the drawing's box, composed as the engine
    /// composes a node, its move, then its turn, then its scale, the
    /// parent's on the left. `playing` gives a node's value of a property
    /// in place of the one it rests at, as a key does.
    fn world(&self, at: usize, playing: &[(usize, &str, f64)]) -> Matrix {
        let mut at = at;
        let mut placed = Vec::new();
        while self.objects[at].0 != "LayoutComponentBase" {
            let value = |name: &str, starting: f64| playing.iter().find(|(node, property, _)| *node == at && *property == name).map_or_else(|| self.number(at, name).unwrap_or(starting), |(_, _, value)| *value);
            let (x, y, rotation) = (value("x", 0.0), value("y", 0.0), value("rotation", 0.0));
            let (sin, cos) = rotation.sin_cos();
            placed.push(product(&[translate(x, y), [cos, sin, -sin, cos, 0.0, 0.0], scale(value("scaleX", 1.0), value("scaleY", 1.0))]));
            at = self.parent(at);
        }
        placed.reverse();
        product(&placed)
    }

    /// Each vertex drawn beneath the node at `node`, where it lands in the
    /// drawing's units.
    fn drawn_under(&self, node: usize, playing: &[(usize, &str, f64)]) -> Vec<(f64, f64)> {
        let under = |mut at: usize| loop {
            if at == node {
                return true;
            }
            if at == 0 {
                return false;
            }
            at = self.parent(at);
        };
        self.of_type("StraightVertexBase")
            .into_iter()
            .filter(|at| under(*at))
            .map(|at| apply(self.world(self.parent(at), playing), (self.number(at, "x").unwrap_or(0.0), self.number(at, "y").unwrap_or(0.0))))
            .collect()
    }
    /// The keys of `property` on record `object` in the timeline named `name`,
    /// or empty when that timeline does not key `property` on `object`.
    fn keys_on(&self, name: &str, object: usize, property: &str) -> Vec<(f64, f64)> {
        let mut current: Option<usize> = None;
        let mut matching = false;
        let mut keys = Vec::new();
        for one in self.timeline(name) + 1..self.objects.len() {
            match self.objects[one].0.as_str() {
                "LinearAnimationBase" | "StateMachineBase" => break,
                "KeyedObjectBase" => {
                    current = self.number(one, "objectId").map(|id| id as usize);
                    matching = false;
                }
                "KeyedPropertyBase" => {
                    let key = self.number(one, "propertyKey").expect("a keyed property's key") as u16;
                    let symbol = property_symbol_for_key(key).unwrap_or_default();
                    let short = symbol.split("::").nth(1).and_then(|s| s.strip_suffix("PropertyKey")).unwrap_or_default();
                    matching = current == Some(object) && short == property;
                }
                "KeyFrameDoubleBase" | "KeyFrameColorBase" | "KeyFrameUintBase" if matching => {
                    let frame = self.number(one, "frame").unwrap_or(0.0);
                    let value = self.number(one, "value").unwrap_or(0.0);
                    keys.push((frame, round(value)));
                }
                _ => {}
            }
        }
        keys
    }

    /// Every keyed property value across `timelines` linearly evaluated at
    /// `frame`, ready to hand to [`Board::world`].
    fn sample_linear(&self, timelines: &[&str], frame: f64) -> Vec<(usize, String, f64)> {
        let mut out = Vec::new();
        for &name in timelines {
            let mut current: Option<usize> = None;
            let mut prop: Option<String> = None;
            let mut track: Vec<(f64, f64)> = Vec::new();
            let flush = |current: Option<usize>, prop: &mut Option<String>, track: &mut Vec<(f64, f64)>, out: &mut Vec<(usize, String, f64)>| {
                if let (Some(obj), Some(name)) = (current, prop.take())
                    && !track.is_empty()
                {
                    let value = if frame <= track[0].0 {
                        track[0].1
                    } else if frame >= track.last().unwrap().0 {
                        track.last().unwrap().1
                    } else {
                        let pair = track.windows(2).find(|w| frame >= w[0].0 && frame <= w[1].0).unwrap();
                        let t = (frame - pair[0].0) / (pair[1].0 - pair[0].0);
                        pair[0].1 + (pair[1].1 - pair[0].1) * t
                    };
                    out.push((obj, name, value));
                }
                track.clear();
            };
            for one in self.timeline(name) + 1..self.objects.len() {
                match self.objects[one].0.as_str() {
                    "LinearAnimationBase" | "StateMachineBase" => break,
                    "KeyedObjectBase" => {
                        flush(current, &mut prop, &mut track, &mut out);
                        current = self.number(one, "objectId").map(|id| id as usize);
                    }
                    "KeyedPropertyBase" => {
                        flush(current, &mut prop, &mut track, &mut out);
                        let key = self.number(one, "propertyKey").expect("a keyed property's key") as u16;
                        let symbol = property_symbol_for_key(key).unwrap_or_default();
                        prop = symbol.split("::").nth(1).and_then(|s| s.strip_suffix("PropertyKey")).map(str::to_owned);
                    }
                    "KeyFrameDoubleBase" => {
                        let at = self.number(one, "frame").unwrap_or(0.0);
                        let value = self.number(one, "value").unwrap_or(0.0);
                        track.push((at, value));
                    }
                    _ => {}
                }
            }
            flush(current, &mut prop, &mut track, &mut out);
        }
        out
    }

    /// Each vertex beneath `node` in drawing units at `frame` across
    /// `timelines` (all linear), applying every keyed node and vertex
    /// property.
    fn drawn_at(&self, node: usize, timelines: &[&str], frame: f64) -> Vec<(f64, f64)> {
        let sampled = self.sample_linear(timelines, frame);
        let playing: Vec<(usize, &str, f64)> = sampled.iter().map(|(id, name, v)| (*id, name.as_str(), *v)).collect();
        let under = |mut at: usize| loop {
            if at == node {
                return true;
            }
            if at == 0 {
                return false;
            }
            at = self.parent(at);
        };
        let value = |at: usize, name: &str| playing.iter().find(|(id, prop, _)| *id == at && *prop == name).map_or_else(|| self.number(at, name).unwrap_or(0.0), |(_, _, v)| *v);
        self.of_type("StraightVertexBase")
            .into_iter()
            .filter(|at| under(*at))
            .map(|at| apply(self.world(self.parent(at), &playing), (value(at, "x"), value(at, "y"))))
            .collect()
    }
}

/// Whether `drawn` and `expected` hold the same points, each to a
/// thousandth of a unit, the most a 32-bit float loses here.
fn same_points(drawn: &[(f64, f64)], expected: &[(f64, f64)]) -> bool {
    drawn.len() == expected.len() && expected.iter().all(|(x, y)| drawn.iter().any(|(dx, dy)| (dx - x).abs() < 1e-3 && (dy - y).abs() < 1e-3))
}

/// A keyed part under a `g` turned, scaled unevenly and skewed lands where
/// CSS puts it, at rest and as its key plays: the ancestors' matrix on
/// plain nodes above the part's, its own turn on its node, and its own
/// `transform` in its points (UNIV-7827, D2).
///
/// Oracle: CSS Transforms 2, an element's matrix is
/// `translate(origin) translate rotate scale transform translate(-origin)`,
/// and an SVG element's `transform` attribute is its `transform`; nested
/// elements multiply, the ancestor's on the left. Worked here with plain
/// matrices.
#[test]
fn a_keyed_part_under_a_turned_scaled_and_skewed_group_lands_where_css_puts_it() {
    let block = "keyframes ring\n  0% rotate=0\n  100% rotate=-30\n";
    let parts = "        g transform=\"translate(50 50) rotate(20) scale(2 1) skewX(30)\"\n          path id=\"clapper\" d=\"M10 0 L20 0 L20 10 Z\" fill=#000000 transform-origin=\"15 5\" transform=\"translate(3 4)\" animation=\"ring 1s linear infinite\"\n";
    let r = Board::of(&scene(&drawn(block, parts)));
    let node = r.named("clapper");
    let points = [(10.0, 0.0), (20.0, 0.0), (20.0, 10.0)];
    let above = product(&[translate(50.0, 50.0), rotate(20.0), scale(2.0, 1.0), skew_x(30.0)]);
    for degrees in [0.0, -30.0] {
        let css = product(&[above, translate(15.0, 5.0), rotate(degrees), translate(3.0, 4.0), translate(-15.0, -5.0)]);
        let expected: Vec<(f64, f64)> = points.iter().map(|point| apply(css, *point)).collect();
        let drawn = r.drawn_under(node, &[(node, "rotation", f64::to_radians(degrees))]);
        assert!(same_points(&drawn, &expected), "at {degrees}°: drawn {drawn:?}, CSS {expected:?}");
    }
    assert_eq!(r.keys("motion0", "rotation"), [(0.0, 0.0), (1000.0, round(-30f64.to_radians()))]);
}

/// A keyed part under a keyed `g`, each with its own origin, the part also
/// skewed by its own `transform` and the `g` under a turned, unevenly
/// scaled `g`: as both keys play, each corner lands where CSS's product
/// puts it.
///
/// Oracle: as above.
#[test]
fn a_keyed_part_under_a_keyed_group_lands_where_css_puts_it() {
    let blocks = "keyframes swing\n  0% rotate=0\n  100% rotate=40\n\nkeyframes grow\n  0% scale=1\n  100% scale=\"2 0.5\"\n";
    let parts = "        g transform=\"rotate(15) scale(1 3)\"\n          g id=\"arm\" transform-origin=\"10 10\" animation=\"swing 1s linear infinite\"\n            rect id=\"hand\" x=20 y=0 width=10 height=10 fill=#000000 transform=\"skewX(10)\" transform-origin=\"25 5\" animation=\"grow 1s linear infinite\"\n";
    let r = Board::of(&scene(&drawn(blocks, parts)));
    let (arm, hand) = (r.named("arm"), r.named("hand"));
    let corners = [(20.0, 0.0), (30.0, 0.0), (30.0, 10.0), (20.0, 10.0)];
    for (turn, (across, down)) in [(0.0, (1.0, 1.0)), (40.0, (2.0, 0.5))] {
        let css = product(&[
            rotate(15.0),
            scale(1.0, 3.0),
            translate(10.0, 10.0),
            rotate(turn),
            translate(-10.0, -10.0),
            translate(25.0, 5.0),
            scale(across, down),
            skew_x(10.0),
            translate(-25.0, -5.0),
        ]);
        let expected: Vec<(f64, f64)> = corners.iter().map(|corner| apply(css, *corner)).collect();
        let playing = [(arm, "rotation", f64::to_radians(turn)), (hand, "scaleX", across), (hand, "scaleY", down)];
        let drawn = r.drawn_under(hand, &playing);
        assert!(same_points(&drawn, &expected), "at {turn}° and {across}×{down}: drawn {drawn:?}, CSS {expected:?}");
    }
    assert_eq!(r.keys("motion0", "rotation"), [(0.0, 0.0), (1000.0, round(40f64.to_radians()))]);
    assert_eq!(r.keys("motion1", "scaleX"), [(0.0, 1.0), (1000.0, 2.0)]);
    assert_eq!(r.keys("motion1", "scaleY"), [(0.0, 1.0), (1000.0, 0.5)]);
}

/// With no `transform-origin`, a keyed part turns about the drawing's
/// top-left, `transform-box: view-box`'s `0 0`; with
/// `transform-box="fill-box"` it turns about its own box's top-left.
///
/// Oracle: CSS Transforms 1, `transform-origin`'s initial value is `0 0`
/// for an SVG element with no CSS layout box, and `transform-box`'s
/// initial value is `view-box`, as Chrome draws them.
#[test]
fn a_keyed_part_turns_about_chromes_default_origin() {
    let block = "keyframes ring\n  0% rotate=0\n  100% rotate=-30\n";
    let triangle = [(10.0, 10.0), (20.0, 10.0), (20.0, 20.0)];
    for (box_written, origin) in [("", (0.0, 0.0)), (" transform-box=\"fill-box\"", (10.0, 10.0))] {
        let parts = format!("        path id=\"clapper\" d=\"M10 10 L20 10 L20 20 Z\" fill=#000000{box_written} animation=\"ring 1s linear infinite\"\n");
        let r = Board::of(&scene(&drawn(block, &parts)));
        let node = r.named("clapper");
        assert_eq!((r.number(node, "x").unwrap_or(0.0), r.number(node, "y").unwrap_or(0.0)), origin, "{box_written:?}: the node sits at the origin");
        let css = product(&[translate(origin.0, origin.1), rotate(-30.0), translate(-origin.0, -origin.1)]);
        let expected: Vec<(f64, f64)> = triangle.iter().map(|point| apply(css, *point)).collect();
        let drawn = r.drawn_under(node, &[(node, "rotation", f64::to_radians(-30.0))]);
        assert!(same_points(&drawn, &expected), "{box_written:?}: drawn {drawn:?}, CSS {expected:?}");
    }
}

impl Board {
    /// Every keyed property named `property` in the timeline `name`, each
    /// its keys' frames and values.
    fn all_keys(&self, name: &str, property: &str) -> Vec<Vec<(f64, f64)>> {
        self.keyed(self.timeline(name)).into_iter().filter(|keyed| keyed.property == property).map(|keyed| keyed.keys.iter().map(|(frame, value, _)| (*frame, round(*value))).collect()).collect()
    }

    /// Every `colorValue` track in timeline `name` as `(frame, u32_argb)` pairs.
    fn color_tracks(&self, name: &str) -> Vec<Vec<(f64, u32)>> {
        self.keyed(self.timeline(name))
            .into_iter()
            .filter(|keyed| keyed.property == "colorValue")
            .map(|keyed| keyed.keys.iter().map(|(frame, value, _)| (*frame, *value as u32)).collect())
            .collect()
    }

    /// The keys of `property` on the object named `object_name` in timeline `name`.
    fn keys_of(&self, name: &str, object_name: &str, property: &str) -> Vec<(f64, f64)> {
        let target_id = self.named(object_name) as f64;
        let at = self.timeline(name);
        let mut on_target = false;
        let mut on_prop = false;
        let mut out = Vec::new();
        for one in at + 1..self.objects.len() {
            match self.objects[one].0.as_str() {
                "LinearAnimationBase"
                | "StateMachineBase"
                | "EventBase"
                | "AnimationFollowBase" => break,
                "KeyedObjectBase" => {
                    on_target = self.number(one, "objectId") == Some(target_id);
                    on_prop = false;
                }
                "KeyedPropertyBase" if on_target => {
                    let key = self.number(one, "propertyKey").expect("a keyed property's key") as u16;
                    let symbol = property_symbol_for_key(key).unwrap_or_default();
                    let short = symbol.split("::").nth(1).and_then(|k| k.strip_suffix("PropertyKey")).unwrap_or_default();
                    on_prop = short == property;
                }
                "KeyFrameDoubleBase" | "KeyFrameColorBase" | "KeyFrameUintBase" if on_target && on_prop => {
                    let frame = self.number(one, "frame").unwrap_or(0.0);
                    let value = self.number(one, "value").unwrap_or(0.0);
                    out.push((frame, round(value)));
                }
                _ => {}
            }
        }
        out
    }
}

/// A paint keyed on a `g` keys each shape beneath it that takes it, one
/// track each, at each shape's own `fill-opacity`; from `none` it does not
/// ease but flips at the curve's halfway, held on each side (UNIV-7827,
/// D3 and D4).
///
/// Oracle: SVG 2, `fill` is inherited and `fill-opacity` multiplies the
/// paint's alpha; CSS Values 4, a value that cannot be interpolated, as
/// `none` and a color cannot, flips at progress 0.5, which `linear`
/// reaches at half the duration. `#0000ff` at opacity 0.5 is alpha 128
/// (0.5 × 255 rounded).
#[test]
fn a_paint_keyed_on_a_group_keys_each_shape_and_flips_from_none() {
    let block = "keyframes tint\n  0% fill=\"none\"\n  100% fill=#0000ff\n";
    let parts = "        g fill=#ff0000 animation=\"tint 1s linear infinite\"\n          rect x=0 y=0 width=10 height=10\n          rect x=20 y=0 width=10 height=10 fill-opacity=0.5\n";
    let r = Board::of(&scene(&drawn(block, parts)));
    let mut tracks = r.all_keys("motion0", "colorValue");
    tracks.sort_by(|one, two| one[1].1.total_cmp(&two[1].1));
    let (whole, half) = (f64::from(0xff00_00ffu32), f64::from(0x8000_00ffu32));
    assert_eq!(tracks, [vec![(0.0, 0.0), (500.0, half), (1000.0, half)], vec![(0.0, 0.0), (500.0, whole), (1000.0, whole)]]);
}

/// A `stroke-width` keyed on a `g` keys each stroke beneath it at the
/// scale its shape's moves give it.
///
/// Oracle: SVG 2, a stroke's width is in the user units of the element
/// that draws it, so a `scale(2)` doubles it.
#[test]
fn a_stroke_width_keyed_on_a_group_is_scaled_as_each_shape_is() {
    let block = "keyframes weigh\n  0% stroke-width=1\n  100% stroke-width=3\n";
    let parts = "        g stroke=#000000 fill=\"none\" animation=\"weigh 1s linear infinite\"\n          circle cx=20 cy=20 r=10 transform=\"scale(2)\"\n";
    let r = Board::of(&scene(&drawn(block, parts)));
    assert_eq!(r.keys("motion0", "thickness"), [(0.0, 2.0), (1000.0, 6.0)]);
}

/// A paint keyed from `none` on a curve that passes halfway three times
/// flips three times: to the color, back to `none`, and to the color.
///
/// Oracle: CSS Values 4, a value that cannot be interpolated flips at
/// eased progress 0.5. `cubic-bezier(0, 2, 1, -1)`'s progress is
/// 10u³ − 15u² + 6u and its time 3u² − 2u³ for the curve's parameter u;
/// progress is 0.5 at u = 0.5 and u = 0.5 ± √60 / 20, so at times
/// 0.035242, 0.5 and 0.964758 of the duration, worked by hand: over 1s,
/// on the nearest whole millisecond the scene keys, 35, 500 and 965.
#[test]
fn a_paint_from_none_flips_at_each_pass_of_halfway() {
    let block = "keyframes tint\n  0% fill=\"none\"\n  100% fill=#0000ff\n";
    let parts = "        rect x=0 y=0 width=10 height=10 fill=#ff0000 animation=\"tint 1s cubic-bezier(0, 2, 1, -1) infinite\"\n";
    let r = Board::of(&scene(&drawn(block, parts)));
    let blue = f64::from(0xff00_00ffu32);
    assert_eq!(r.keys("motion0", "colorValue"), [(0.0, 0.0), (35.0, blue), (500.0, 0.0), (965.0, blue), (1000.0, blue)]);
}

const RED_GREEN: &str = "keyframes red\n  0% fill=#ff0000\n  100% fill=#ff0000\n\nkeyframes green\n  0% fill=#00ff00\n  100% fill=#00ff00\n";

/// A shape whose `fill` a part's own animation keys, and an animation on a
/// part above it or on the `svg` keys too, passing it down, is refused at
/// the part's `animation=`: two animations would key one paint.
///
/// Oracle: CSS Cascade 4, an animation sets a property's value on its own
/// element, which then inherits from there, so the part's own keys and the
/// ones it inherits are two timelines for one paint, which one track
/// cannot play.
#[test]
fn a_paint_keyed_on_a_part_and_above_it_is_refused() {
    let child = "rect x=0 y=0 width=10 height=10 animation=\"green 0.2s linear\"\n";
    let grouped = format!("        g fill=#0000ff animation=\"red 1s linear infinite\"\n          {child}");
    assert_eq!(compiled(&drawn(RED_GREEN, &grouped)).err(), Some(vec!["svg.paint_keyed_twice"]));
    let deeper = format!("        g fill=#0000ff animation=\"red 1s linear infinite\"\n          g\n            {child}");
    assert_eq!(compiled(&drawn(RED_GREEN, &deeper)).err(), Some(vec!["svg.paint_keyed_twice"]));
    let top = drawn(RED_GREEN, &format!("        {child}")).replace("width=100\n", "width=100 fill=#0000ff animation=\"red 1s linear infinite\"\n");
    assert_eq!(compiled(&top).err(), Some(vec!["svg.paint_keyed_twice"]));
}

/// Two animations in one drawing that do not key one paint on one shape
/// each play: an animation above keying `opacity`, or another paint; a
/// group keying a paint over a part with none; a part's own one-shot under
/// a group with none; and a part that writes its own `fill` under a group
/// that keys `fill`, which takes nothing from above, so its own animation
/// alone keys it.
///
/// Oracle: CSS Cascade 4, an element's own value wins over an inherited
/// one, so a shape that writes `fill` never takes the group's keyed `fill`;
/// SVG 2, `opacity` and `stroke` are other properties than `fill`.
#[test]
fn animations_that_key_no_paint_twice_each_play() {
    let blocks = format!("{RED_GREEN}\nkeyframes fade\n  0% opacity=1\n  100% opacity=0.5\n\nkeyframes ink\n  0% stroke=#000000\n  100% stroke=#ffffff\n");
    let rect = "rect x=0 y=0 width=10 height=10";
    for (parts, timelines) in [
        (format!("        g animation=\"fade 1s infinite\"\n          {rect} animation=\"green 0.2s\"\n"), 2),
        (format!("        g stroke=#000000 animation=\"ink 1s infinite\"\n          {rect} animation=\"green 0.2s\"\n"), 2),
        (format!("        g fill=#0000ff animation=\"red 1s infinite\"\n          {rect}\n"), 1),
        (format!("        g fill=#0000ff\n          {rect} animation=\"green 0.2s\"\n"), 1),
    ] {
        let r = Board::of(&scene(&drawn(&blocks, &parts)));
        let names = r.timelines();
        assert!(names.iter().any(|name| name == &format!("motion{}", timelines - 1)), "{parts}{names:?}");
    }
    let parts = format!("        g fill=#0000ff animation=\"red 1s linear infinite\"\n          {rect} fill=#16a34a animation=\"green 0.2s linear\"\n          rect x=50 y=0 width=10 height=10\n");
    let r = Board::of(&scene(&drawn(RED_GREEN, &parts)));
    let names = r.timelines();
    let (red, green) = (f64::from(0xffff_0000u32), f64::from(0xff00_ff00u32));
    assert_eq!(r.all_keys("motion0", "colorValue"), [vec![(0.0, red), (1000.0, red)]], "the group keys only the square that takes its fill: {names:?}");
    assert_eq!(r.all_keys("motion1", "colorValue"), [vec![(0.0, green), (200.0, green)]], "the square that writes its own keys it alone: {names:?}");
}

/// A `stroke-width` keyed from 0, or resting at 0, keys the stroke's
/// thickness as numbers from 0, and the stroke is drawn.
///
/// Oracle: SVG 2, a stroke 0 wide draws nothing and a wider one draws at
/// its width; CSS Values 4, a length eases from 0 as any number does.
#[test]
fn a_stroke_width_keyed_from_zero_keys_numbers_from_zero() {
    let shape = "rect x=0 y=0 width=10 height=10 fill=\"none\" stroke=#000000";
    for (block, width, expected) in [
        ("keyframes weigh\n  0% stroke-width=0\n  100% stroke-width=3\n", 1, [(0.0, 0.0), (1000.0, 3.0)]),
        ("keyframes weigh\n  0% stroke-width=1\n  100% stroke-width=3\n", 0, [(0.0, 1.0), (1000.0, 3.0)]),
    ] {
        let parts = format!("        {shape} stroke-width={width} animation=\"weigh 1s linear infinite\"\n");
        let r = Board::of(&scene(&drawn(block, &parts)));
        assert_eq!(r.keys("motion0", "thickness"), expected, "{block}");
    }
}

/// A shape that rests at `stroke="none"`, its frames keying `stroke-width`
/// before `stroke`, keys the width the stroke they bring in is drawn at.
///
/// Oracle: CSS Animations 1, each property a frame keys plays at once, so
/// the stroke the block brings in has the block's widths whatever order
/// the frame writes them in.
#[test]
fn a_width_keyed_beside_a_stroke_it_brings_in_keys_its_width() {
    let block = "keyframes draw\n  0% stroke-width=1 stroke=#000000\n  100% stroke-width=3 stroke=#ff0000\n";
    let parts = "        rect x=0 y=0 width=10 height=10 fill=#ffffff stroke=\"none\" animation=\"draw 1s linear infinite\"\n";
    let r = Board::of(&scene(&drawn(block, parts)));
    assert_eq!(r.keys("motion0", "thickness"), [(0.0, 1.0), (1000.0, 3.0)]);
}

/// A shape that rests at `stroke="none"` and `stroke-width=0`, its frames
/// keying both, keys the stroke's colors as well as its widths.
///
/// Oracle: CSS Animations 1, each property a frame keys plays at once, so
/// the stroke the block brings in is drawn at the block's widths in the
/// block's colors, black to red.
#[test]
fn a_stroke_keyed_beside_a_width_it_brings_in_keys_its_colors() {
    let block = "keyframes draw\n  0% stroke=#000000 stroke-width=1\n  100% stroke=#ff0000 stroke-width=3\n";
    let parts = "        rect x=0 y=0 width=10 height=10 fill=#ffffff stroke=\"none\" stroke-width=0 animation=\"draw 1s linear infinite\"\n";
    let r = Board::of(&scene(&drawn(block, parts)));
    let (black, red) = (f64::from(0xff00_0000u32), f64::from(0xffff_0000u32));
    assert_eq!(r.keys("motion0", "thickness"), [(0.0, 1.0), (1000.0, 3.0)]);
    assert!(r.all_keys("motion0", "colorValue").contains(&vec![(0.0, black), (1000.0, red)]), "{:?}", r.all_keys("motion0", "colorValue"));
}

/// A width a part keys under a group that rests at `stroke="none"` and
/// keys its `stroke` keys the width of the stroke the group brings in.
///
/// Oracle: CSS Cascade 4, the part inherits the group's animated `stroke`
/// and sets its own animated `stroke-width`: two properties, which compose,
/// so the stroke is drawn 1 wide to 3.
#[test]
fn a_width_keyed_under_a_stroke_keyed_above_keys_its_width() {
    let block = "keyframes ink\n  0% stroke=#000000\n  100% stroke=#ff0000\n\nkeyframes weigh\n  0% stroke-width=1\n  100% stroke-width=3\n";
    let parts = "        g stroke=\"none\" animation=\"ink 1s linear infinite\"\n          rect x=0 y=0 width=10 height=10 fill=#ffffff stroke-width=1 animation=\"weigh 1s linear infinite\"\n";
    let r = Board::of(&scene(&drawn(block, parts)));
    assert_eq!(r.keys("motion1", "thickness"), [(0.0, 1.0), (1000.0, 3.0)]);
}

/// A part that keys the paint it takes from above to the very value it
/// rests at, under a group that keys that paint, is refused as any two
/// animations of one paint are: each sets the value from its own element.
///
/// Oracle: CSS Cascade 4, the part's own animated `fill` wins over the
/// group's, so the part stays blue while the group turns red; a track the
/// group keys on the part's shape would turn it red.
#[test]
fn a_part_keying_its_resting_paint_under_a_group_keying_it_is_refused() {
    let block = "keyframes red\n  0% fill=#ff0000\n  100% fill=#ff0000\n\nkeyframes blue\n  0% fill=#0000ff\n  100% fill=#0000ff\n";
    let parts = "        g fill=#0000ff animation=\"red 1s linear infinite\"\n          rect x=0 y=0 width=10 height=10 animation=\"blue 1s linear infinite\"\n";
    assert_eq!(compiled(&drawn(block, parts)).err(), Some(vec!["svg.paint_keyed_twice"]));
}

/// A frame that leaves out a stroke's ends rests each of its two
/// properties at its own computed value: a width written 2 under
/// `stroke="none"` rests at 2, and a color written red under
/// `stroke-width=0` rests at red, though neither draws a stroke at rest.
///
/// Oracle: CSS Animations 1, a property a block leaves out at 0% and 100%
/// takes its computed value there; CSS Fill and Stroke 3, `stroke` and
/// `stroke-width` are two properties, each computed on its own, so a
/// stroke `none` leaves the width 2 and a width 0 leaves the color red.
#[test]
fn a_stroke_s_left_out_ends_rest_at_each_property_s_own_computed_value() {
    let block = "keyframes ink\n  50% stroke=#000000 stroke-width=4\n";
    let shape = "rect x=0 y=0 width=10 height=10 fill=#ffffff";
    let (black, red) = (f64::from(0xff00_0000u32), f64::from(0xffff_0000u32));
    let wide = Board::of(&scene(&drawn(block, &format!("        {shape} stroke=\"none\" stroke-width=2 animation=\"ink 1s linear infinite\"\n"))));
    assert_eq!(wide.keys("motion0", "thickness"), [(0.0, 2.0), (500.0, 4.0), (1000.0, 2.0)]);
    let red_rest = Board::of(&scene(&drawn(block, &format!("        {shape} stroke=#ff0000 stroke-width=0 animation=\"ink 1s linear infinite\"\n"))));
    assert!(red_rest.all_keys("motion0", "colorValue").contains(&vec![(0.0, red), (500.0, black), (1000.0, red)]), "{:?}", red_rest.all_keys("motion0", "colorValue"));
}

/// A part that rests at `stroke-width=0` under a group that keys its
/// `stroke` from the start draws no stroke while its own width key waits
/// out its delay: its stroke rests 0 wide.
///
/// Oracle: CSS Animations 1, during an `animation-delay` with no
/// `backwards` fill a property keeps its computed value, here the part's
/// own `stroke-width` of 0; SVG 2, a stroke 0 wide draws nothing.
#[test]
fn a_stroke_brought_in_above_stays_zero_wide_through_a_width_s_delay() {
    let block = "keyframes ink\n  0% stroke=#000000\n  100% stroke=#ff0000\n\nkeyframes weigh\n  0% stroke-width=1\n  100% stroke-width=3\n";
    let parts = "        g stroke=\"none\" animation=\"ink 1s linear infinite\"\n          rect x=0 y=0 width=10 height=10 fill=#ffffff stroke-width=0 animation=\"weigh 1s 0.5s linear\"\n";
    let r = Board::of(&scene(&drawn(block, parts)));
    let strokes = r.of_type("StrokeBase");
    assert_eq!(strokes.len(), 1, "one stroke");
    assert_eq!(r.number(strokes[0], "thickness").unwrap_or(1.0), 0.0, "rests 0 wide");
}

/// A stroke a key brings in to a shape that rests at `stroke="none"` is
/// drawn on the contours a written stroke is drawn on: dashed, and open
/// where the path is open.
///
/// Oracle: the same part with the stroke written, `stroke=#000000`, as
/// the walk draws it: the held stroke's paths are those paths.
#[test]
fn a_stroke_a_key_brings_in_is_drawn_on_the_written_strokes_contours() {
    let block = "keyframes ink\n  0% stroke=\"none\"\n  100% stroke=#000000\n";
    let path = "path d=\"M0 0 L50 0 L50 50\" fill=#ff0000 stroke-width=2 stroke-dasharray=\"4 2\"";
    let paths = |r: &Board| {
        let points = r.of_type("PointsPathBase");
        (points.len(), points.iter().filter(|at| r.number(**at, "isClosed").unwrap_or(0.0) == 1.0).count())
    };
    let keyed = Board::of(&scene(&drawn(block, &format!("        {path} stroke=\"none\" animation=\"ink 1s linear infinite\"\n"))));
    let written = Board::of(&scene(&drawn("", &format!("        {path} stroke=#000000\n"))));
    assert!(paths(&written).0 > 2, "the dashes are paths of their own: {:?}", paths(&written));
    assert_eq!(paths(&keyed), paths(&written));
}

/// A `fill` that rests at `none`, keyed to opaque colors, draws them
/// opaque: the shape keeps its own opacity, 1, and its fill rests clear.
///
/// Oracle: SVG 2, `fill="none"` paints nothing and an animated `fill`
/// replaces it with the keyed color at that color's own alpha; nothing
/// fades the shape itself.
#[test]
fn a_fill_resting_at_none_keyed_opaque_draws_opaque() {
    let block = "keyframes tint\n  0% fill=#00ff00\n  100% fill=#0000ff\n";
    let parts = "        rect x=0 y=0 width=10 height=10 fill=\"none\" animation=\"tint 1s linear infinite\"\n";
    let r = Board::of(&scene(&drawn(block, parts)));
    let (green, blue) = (f64::from(0xff00_ff00u32), f64::from(0xff00_00ffu32));
    assert_eq!(r.keys("motion0", "colorValue"), [(0.0, green), (1000.0, blue)]);
    for shape in r.of_type("ShapeBase") {
        assert_eq!(r.number(shape, "opacity").unwrap_or(1.0), 1.0, "a shape drawn faded");
    }
}

/// A shape that writes `fill="inherit"` takes a `fill` keyed above it as
/// one that writes none does, and rests at the paint above it.
///
/// Oracle: CSS Cascade 4, `inherit` takes the parent's computed value,
/// which an animation sets.
#[test]
fn a_shape_that_writes_inherit_takes_the_paint_keyed_above() {
    let block = "keyframes tint\n  0% fill=#00ff00\n  100% fill=#0000ff\n";
    let parts = "        g fill=#ff0000 animation=\"tint 1s linear infinite\"\n          rect x=0 y=0 width=10 height=10\n          rect x=20 y=0 width=10 height=10 fill=\"inherit\"\n";
    let r = Board::of(&scene(&drawn(block, parts)));
    let (green, blue) = (f64::from(0xff00_ff00u32), f64::from(0xff00_00ffu32));
    assert_eq!(r.all_keys("motion0", "colorValue"), [vec![(0.0, green), (1000.0, blue)], vec![(0.0, green), (1000.0, blue)]]);
}

/// A paint an animation keys is read as the walk reads any paint, so one
/// that is no color is refused where it is written, keyed or not.
#[test]
fn a_keyed_paint_written_as_no_color_is_refused() {
    let block = "keyframes tint\n  0% fill=#00ff00\n  100% fill=#0000ff\n";
    for animation in ["", " animation=\"tint 1s linear infinite\""] {
        let parts = format!("        rect x=0 y=0 width=10 height=10 fill=\"not-a-color\"{animation}\n");
        assert_eq!(compiled(&drawn(block, &parts)).err(), Some(vec!["svg.value"]), "{animation:?}");
    }
}

/// A paint keyed to `currentColor` takes the `color` the part, or a part
/// above it, writes, before the `svg`'s.
///
/// Oracle: SVG 2, `currentColor` is the element's own computed `color`,
/// which inherits from the nearest ancestor that sets it.
#[test]
fn a_paint_keyed_to_current_color_takes_the_parts_own_color() {
    let block = "keyframes warm\n  0% fill=#00ff00\n  100% fill=\"currentColor\"\n";
    let (green, red) = (f64::from(0xff00_ff00u32), f64::from(0xffff_0000u32));
    for parts in [
        "        rect x=0 y=0 width=10 height=10 color=#ff0000 fill=#00ff00 animation=\"warm 1s linear infinite\"\n",
        "        g color=#ff0000\n          rect x=0 y=0 width=10 height=10 fill=#00ff00 animation=\"warm 1s linear infinite\"\n",
    ] {
        let page = drawn(block, parts).replace("width=100\n", "width=100 color=#0000ff\n");
        let r = Board::of(&scene(&page));
        assert_eq!(r.keys("motion0", "colorValue"), [(0.0, green), (1000.0, red)], "{parts}");
    }
}

/// A keyed part right under the `svg` carries its uneven `scale` on its
/// node, as one under a group does, so its stroke stretches as Chrome's
/// does rather than being refused as an unkeyed part's is.
///
/// Oracle: CSS Transforms 1, the part's `scale` multiplies its own
/// coordinate space, the stroke's included.
#[test]
fn a_keyed_part_at_the_top_carries_its_uneven_scale() {
    let block = "keyframes spin\n  0% rotate=0\n  100% rotate=360\n";
    for wrapped in [false, true] {
        let part = "g id=\"wheel\" scale=\"2 1\" animation=\"spin 1s infinite\"\n";
        let circle = "circle cx=20 cy=20 r=10 fill=\"none\" stroke=#000000 stroke-width=2\n";
        let parts = if wrapped { format!("        g\n          {part}            {circle}") } else { format!("        {part}          {circle}") };
        let r = Board::of(&scene(&drawn(block, &parts)));
        let node = r.named("wheel");
        assert_eq!((r.number(node, "scaleX").unwrap_or(1.0), r.number(node, "scaleY").unwrap_or(1.0)), (2.0, 1.0), "wrapped {wrapped}");
    }
}

/// A block of headings, on a card and the badge inside it.
const TOGETHER: &str = "keyframes arrive\n  \"card\"\n    0ms opacity=0\n    300ms opacity=1\n  \"badge\"\n    0ms scale=0\n    200ms scale=0\n    450ms scale=1\n\ncomponent Page\n  props\n    close: action\n\n  view\n    column id=\"card\" opacity=0.9 animation=\"arrive\"\n      box id=\"badge\" width=12 height=12\n      button press=close\n        text \"Close\"\n";

/// A block whose headings name the card that plays it and the badge
/// inside it keys both on one timeline: one start and one length, its
/// last frame under any heading, 450ms. Each heading's frames key its own
/// element's record, at the times written, and a last frame the card's
/// heading leaves out holds the card's own opacity, 0.9.
///
/// Oracle: the block's frames, written above; the Skill's rule that a
/// block in times lasts until its last frame under any heading, and that
/// a frame a heading leaves out holds that element's own value.
#[test]
fn a_block_of_headings_keys_each_element_on_one_timeline() {
    let r = Board::of(&scene(TOGETHER));
    assert_eq!(r.timelines(), ["motion0", "motion0.rest", "motion.still"], "one timeline plays both");
    let timeline = r.timeline("motion0");
    assert_eq!(r.number(timeline, "duration"), Some(450.0));
    // Each object the timeline keys, and the properties keyed on it.
    let mut objects: Vec<(f64, Vec<String>)> = Vec::new();
    for at in timeline + 1..r.objects.len() {
        match r.objects[at].0.as_str() {
            "LinearAnimationBase" | "StateMachineBase" => break,
            "KeyedObjectBase" => objects.push((r.number(at, "objectId").unwrap_or(-1.0), Vec::new())),
            "KeyedPropertyBase" => {
                let key = r.number(at, "propertyKey").expect("a keyed property's key") as u16;
                let name = property_symbol_for_key(key).unwrap_or_default();
                let short = name.split("::").nth(1).and_then(|key| key.strip_suffix("PropertyKey")).unwrap_or_default().to_owned();
                objects.last_mut().expect("a property under an object").1.push(short);
            }
            _ => {}
        }
    }
    let [(card, card_keys), (badge, badge_keys)] = &objects[..] else { panic!("two objects keyed: {objects:?}") };
    assert_ne!(card, badge, "two records: {objects:?}");
    assert_eq!(card_keys, &["opacity"], "{objects:?}");
    assert_eq!(badge_keys, &["scaleX", "scaleY"], "{objects:?}");
    assert_eq!(r.keys("motion0", "opacity"), [(0.0, 0.0), (300.0, 1.0), (450.0, 0.9)]);
    assert_eq!(r.keys("motion0", "scaleX"), [(0.0, 0.0), (200.0, 0.0), (450.0, 1.0)]);
}

/// A heading's first or last frame left to an element's own value worked
/// out as the view runs is refused, naming the heading.
#[test]
fn a_heading_that_leaves_a_frame_to_a_worked_out_value_is_refused() {
    let page = TOGETHER.replace("box id=\"badge\" width=12 height=12\n", "box id=\"badge\" width=12 height=12 scale=(busy ? 1 : 2)\n").replace("    close: action\n", "    close: action\n  state busy = true\n").replace("    450ms scale=1\n", "    450ms opacity=1\n");
    let found = refusals(&page);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "keyframes.missing_frame");
    assert_eq!(
        found[0].1,
        "`arrive` leaves `scale` out of its last frame under `\"badge\"`, which then hold that `box`'s own `scale`, and that is worked out as the view runs"
    );
}

/// [`TOGETHER`] with a block `pulse` of the frames given, before the page.
fn with_pulse(page: &str, frames: &str) -> String {
    page.replace("component Page\n", &format!("keyframes pulse\n{frames}\ncomponent Page\n"))
}

/// A property of an element keyed by its own animation and by a heading
/// in another block is refused, wherever beneath the player the element
/// is: the block played on the element that holds it, or on one two
/// levels above.
///
/// Oracle: the Skill's rule that a property of an element is keyed by one
/// block.
#[test]
fn a_property_keyed_by_its_own_animation_and_a_heading_is_refused() {
    let own = TOGETHER.replace("box id=\"badge\" width=12 height=12\n", "box id=\"badge\" width=12 height=12 animation=\"pulse infinite\"\n");
    let held = with_pulse(&own, "  0ms scale=1\n  600ms scale=1.1\n");
    let above = held.replace(
        "    column id=\"card\" opacity=0.9 animation=\"arrive\"\n      box id=\"badge\" width=12 height=12 animation=\"pulse infinite\"\n",
        "    column animation=\"arrive\"\n      column\n        column id=\"card\" opacity=0.9\n          box id=\"badge\" width=12 height=12 animation=\"pulse infinite\"\n",
    );
    assert_ne!(above, held, "the block moves two levels up");
    for page in [held, above] {
        let found = refusals(&page);
        assert_eq!(found.len(), 1, "{found:?}\n{page}");
        assert_eq!(found[0].0, "keyframes.heading_overlap");
        assert_eq!(found[0].1, "`scale` of `\"badge\"` is keyed twice: by its own animation `pulse` and by the heading in `arrive`");
    }
}

/// A property keyed by headings in two other blocks that name the same
/// element is refused, naming both blocks, the earlier player's first.
///
/// Oracle: as above.
#[test]
fn a_property_keyed_by_headings_in_two_blocks_is_refused() {
    let page = with_pulse(TOGETHER, "  \"badge\"\n    0ms scale=1\n    600ms scale=1.1\n").replace(
        "    column id=\"card\" opacity=0.9 animation=\"arrive\"\n      box id=\"badge\" width=12 height=12\n      button press=close\n        text \"Close\"\n",
        "    column animation=\"pulse\"\n      column id=\"card\" opacity=0.9 animation=\"arrive\"\n        box id=\"badge\" width=12 height=12\n        button press=close\n          text \"Close\"\n",
    );
    assert!(page.contains("column animation=\"pulse\""), "the outer block is played");
    let found = refusals(&page);
    assert_eq!(found.len(), 1, "{found:?}\n{page}");
    assert_eq!(found[0].0, "keyframes.heading_overlap");
    assert_eq!(found[0].1, "`scale` of `\"badge\"` is keyed twice: by the heading in `pulse` and by the heading in `arrive`");
}

/// Its own animation and a heading in another block that key different
/// properties of one element compile.
///
/// Oracle: as above; the rule refuses only the same property.
#[test]
fn different_properties_from_two_blocks_compile() {
    let own = TOGETHER.replace("box id=\"badge\" width=12 height=12\n", "box id=\"badge\" width=12 height=12 animation=\"pulse infinite\"\n");
    let page = with_pulse(&own, "  0ms opacity=1\n  600ms opacity=0.6\n");
    assert_eq!(refusals(&page), Vec::new());
    scene(&page);
}

/// A block whose first heading's frames were all refused as they were
/// read is refused there alone: the frames of the headings after it,
/// in times, are not refused as mixed with percents.
///
/// Oracle: the program has no percent frame, so nothing in it mixes
/// percents and times.
#[test]
fn a_heading_whose_frames_were_all_refused_leaves_the_others_unmixed() {
    let page = TOGETHER.replace("    0ms opacity=0\n    300ms opacity=1\n", "    start opacity=0\n");
    assert_ne!(page, TOGETHER, "the card's frames are replaced");
    let found = refusals(&page);
    assert_eq!(found.iter().map(|(id, _)| *id).collect::<Vec<_>>(), ["keyframes.frame"], "{found:?}");
}

/// The warnings of `page` beside `MAIN`: each id and its edit's text.
fn warned(page: &str) -> Vec<(&'static str, Option<String>)> {
    let files = [("main.pr", MAIN), ("page.pr", page)];
    let program = primer_compile::check_in(&files, &[], &[], "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let (written, warnings) = primer_compile::emit_with_warnings(&program, &files, &HEADER);
    written.unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    warnings.warnings.iter().map(|warning| (warning.id, warning.write.as_ref().map(|edit| edit.text.clone()))).collect()
}

const WOBBLE: &str = "keyframes wobble fps=12 quantize=true\n  0ms opacity=0.4\n  250ms opacity=1\n  500ms opacity=0.4\n";

/// A block with `fps=` is written at that rate, its keys on its own whole
/// frames, and a use's duration is its speed, not a stretch of its keys:
/// 12 frames a second played at 333ms of its own 500ms is half again as
/// fast, 18 drawings a second (the engine's `LinearAnimation.speed`;
/// `quantize` holds each drawing to the next whole frame).
#[test]
fn a_block_with_a_frame_rate_plays_its_duration_as_speed() {
    let r = Board::of(&scene(&page(WOBBLE, "", "wobble infinite")));
    let timeline = r.timeline("motion0");
    assert_eq!(r.number(timeline, "fps"), Some(12.0));
    assert_eq!(r.number(timeline, "duration"), Some(6.0));
    assert_eq!(r.number(timeline, "speed"), None, "its own length plays at speed 1");
    assert_eq!(r.number(timeline, "quantize"), Some(1.0));
    assert_eq!(r.keys("motion0", "opacity"), [(0.0, 0.4), (3.0, 1.0), (6.0, 0.4)]);
    let r = Board::of(&scene(&page(WOBBLE, "", "wobble 333ms infinite")));
    let timeline = r.timeline("motion0");
    assert_eq!((r.number(timeline, "fps"), r.number(timeline, "duration")), (Some(12.0), Some(6.0)), "the keys are not stretched");
    assert_eq!(r.keys("motion0", "opacity"), [(0.0, 0.4), (3.0, 1.0), (6.0, 0.4)]);
    let speed = r.number(timeline, "speed").expect("a speed");
    assert!((speed * 12.0 - 18.0).abs() < 0.05, "18 drawings a second, at speed {speed}");
}

/// A block in percents with `fps=` takes its length from the use, at its
/// rate: `50%` of `1s` at 12 frames a second is frame 6 of 12.
#[test]
fn a_percent_block_with_a_frame_rate_keys_whole_frames_of_the_use() {
    let block = "keyframes breathe fps=12\n  50% opacity=0.4\n";
    let r = Board::of(&scene(&page(block, "", "breathe 1s infinite")));
    let timeline = r.timeline("motion0");
    assert_eq!((r.number(timeline, "fps"), r.number(timeline, "duration"), r.number(timeline, "speed")), (Some(12.0), Some(12.0), None));
    assert_eq!(r.number(timeline, "quantize"), None);
    assert_eq!(r.keys("motion0", "opacity"), [(0.0, 1.0), (6.0, 0.4), (12.0, 1.0)]);
}

/// A time between two frames plays at the nearest, held and warned with
/// the time of that frame as the edit; a time within half a millisecond
/// of a frame, as `83ms` is of 12's first, is on it. A work area's time is
/// judged the same.
#[test]
fn a_time_between_frames_lands_on_the_nearest_and_is_warned() {
    let off = "keyframes wobble fps=12 work-start=100ms\n  0ms opacity=0.4\n  83ms opacity=0.6\n  260ms opacity=1\n  500ms opacity=0.4\n";
    assert_eq!(warned(&page(off, "", "wobble infinite")), [("keyframes.off_frame", Some("83ms".to_owned())), ("keyframes.off_frame", Some("250ms".to_owned()))]);
    let r = Board::of(&scene(&page(off, "", "wobble infinite")));
    assert_eq!(r.keys("motion0", "opacity"), [(0.0, 0.4), (1.0, 0.6), (3.0, 1.0), (6.0, 0.4)]);
    assert!(warned(&page(WOBBLE, "", "wobble infinite")).is_empty());
}

/// Each `keyframes.off_frame` warning of `page`, with the page its edit
/// writes when it offers one.
fn off_frame_edits(page: &str) -> Vec<Option<String>> {
    let files = [("main.pr", MAIN), ("page.pr", page)];
    let program = primer_compile::check_in(&files, &[], &[], "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let (written, warnings) = primer_compile::emit_with_warnings(&program, &files, &HEADER);
    written.unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let offset = |pos: primer_compile::syntax::Pos| {
        let line_start: usize = page.split_inclusive('\n').take(pos.line as usize - 1).map(str::len).sum();
        line_start + page[line_start..].char_indices().nth(pos.column as usize - 1).map_or(page.len() - line_start, |(index, _)| index)
    };
    warnings
        .warnings
        .iter()
        .filter(|warning| warning.id == "keyframes.off_frame")
        .map(|warning| warning.write.as_ref().map(|edit| format!("{}{}{}", &page[..offset(edit.at.start)], edit.text, &page[offset(edit.at.end)..])))
        .collect()
}

/// The off-frame edit is offered only where writing it alone still
/// compiles: not onto a frame another frame lands on, where it could key
/// a property twice, nor a work area out of order or past the last frame,
/// nor the last frame of a block whose work area reads its length. The
/// warning is given either way; every edit it offers compiles and quiets
/// it.
#[test]
fn an_off_frame_edit_is_offered_only_where_it_compiles() {
    let no_edit: [&str; 4] = [
        // `20ms` lands on frame 0, where `0ms` already keys `opacity`.
        "keyframes wobble fps=12\n  0ms opacity=0.4\n  20ms opacity=0.8\n  500ms opacity=1\n",
        // `work-end=60ms` lands on frame 1 of `fps=16`, at `62.5ms`, written
        // `63ms`: past the last frame, `62ms`, which is on that frame.
        "keyframes wobble fps=16 work-end=60ms\n  0ms opacity=0.4\n  62ms opacity=1\n",
        // An unused block's `work-end=20ms` lands at `0ms`, at its start.
        &format!("{WOBBLE}keyframes idle fps=12 work-start=0ms work-end=20ms\n  0ms opacity=0.4\n  500ms opacity=1\n"),
        // The last frame moves the length that `work-end=50%` reads.
        "keyframes wobble fps=12 work-end=50%\n  0ms opacity=0.4\n  504ms opacity=1\n",
    ];
    for block in no_edit {
        assert_eq!(off_frame_edits(&page(block, "", "wobble infinite")), [None], "{block}");
    }
    let offered = [
        "keyframes wobble fps=12\n  0ms opacity=0.4\n  20ms opacity=0.8\n  260ms rotate=4\n  500ms opacity=1\n",
        "keyframes wobble fps=12 work-start=100ms work-end=410ms\n  0ms opacity=0.4\n  260ms opacity=0.8\n  500ms opacity=1\n",
        "keyframes wobble fps=272\n  0ms opacity=0.4\n  61ms opacity=0.8\n  500ms opacity=1\n",
    ];
    let mut pages: Vec<String> = offered.iter().map(|block| page(block, "", "wobble infinite")).collect();
    // A block of headings: each heading's frames are warned too, and one
    // that lands on a frame of its own heading gets no edit.
    let headed = TOGETHER.replace("keyframes arrive\n", "keyframes arrive fps=12\n");
    assert_eq!(off_frame_edits(&headed).iter().filter(|edit| edit.is_some()).count(), 2, "300ms and 200ms; 450ms is the block's length");
    let crowded = headed.replace("    0ms scale=0\n", "    0ms scale=0\n    20ms scale=0.5\n");
    let offers = off_frame_edits(&crowded).iter().map(Option::is_some).collect::<Vec<_>>();
    assert_eq!(offers, [true, false, true, false], "300ms; 20ms lands on the badge's 0ms; 200ms; 450ms is the length");
    pages.extend([headed, crowded]);
    for written in pages {
        let edits = off_frame_edits(&written);
        assert!(edits.iter().any(Option::is_some), "{written}");
        for edited in edits.iter().flatten() {
            assert!(off_frame_edits(edited).len() < edits.len(), "the edit compiles and quiets its warning:\n{edited}");
        }
    }
}

/// An off-frame edit is not offered where it would move the cue out of
/// the work area, nor move the work area past the cue: writing it alone
/// would be refused (`keyframes.cue_past_end`). A move that keeps the cue
/// inside is offered, and compiles.
///
/// Oracle: frames of `fps=12` fall every `83.3ms`: `200ms` lands on frame
/// 2, at `167ms`, before `work-start=18%` of `1000ms`, `180ms`; `210ms` and
/// `220ms` land on frame 3, at `250ms`, past a cue at `220ms` and within
/// a work area that starts at `210ms`.
#[test]
fn an_off_frame_edit_keeps_the_cue_inside_the_work_area() {
    let cued = |block: &str| {
        CUES.replace("keyframes drop\n  0ms translate=\"0 -120\"\n  450ms translate=\"0 0\" cue=\"landed\"\n  750ms translate=\"0 0\"\n", block)
    };
    let cue_moves_out = cued("keyframes drop fps=12 work-start=18%\n  0ms opacity=0\n  200ms cue=\"landed\"\n  1000ms opacity=1\n");
    assert_eq!(off_frame_edits(&cue_moves_out), [None], "200ms would move the cue to 167ms, before 180ms");
    let start_passes_cue = cued("keyframes drop fps=12 work-start=210ms\n  0ms opacity=0\n  220ms cue=\"landed\"\n  1000ms opacity=1\n");
    let edits = off_frame_edits(&start_passes_cue);
    assert_eq!(edits.iter().map(Option::is_some).collect::<Vec<_>>(), [false, true], "work-start=250ms would pass the cue; the cue's line to 250ms is inside");
    for edited in edits.iter().flatten() {
        assert!(off_frame_edits(edited).len() < edits.len(), "the edit compiles and quiets its warning:\n{edited}");
    }
}

/// A block of headings `a` and `b` on a column and the box inside it,
/// played forever.
fn headed(block: &str) -> String {
    format!("{block}\ncomponent Page\n  props\n    close: action\n\n  view\n    column id=\"a\" animation=\"arrive infinite\"\n      box id=\"b\" width=12 height=12\n      button press=close\n        text \"Close\"\n")
}

/// An off-frame edit that would move a block's length is not offered:
/// the length is where a percent of its work area falls and where each
/// heading's keys must end, so a frame moved past it, or the frame at it
/// moved, could leave the block refused.
#[test]
fn an_off_frame_edit_keeps_the_block_s_length() {
    // `b`'s `1510ms` lands at `2000ms`, past the length, `1550ms`: the
    // length would move `work-start=80%` past `work-end=1540ms`.
    let past = "keyframes arrive fps=1 work-start=80% work-end=1540ms\n  \"a\"\n    0ms opacity=0.4\n    1550ms opacity=1\n  \"b\"\n    0ms scale=0\n    1510ms scale=1\n";
    assert_eq!(off_frame_edits(&headed(past)), [None, None, None], "work-end=1540ms, 1550ms and 1510ms");
    // `b`'s `60ms` lands at `63ms`, past `a`'s last frame, `62ms`, on
    // frame 1 of `fps=16`: `a`'s keys would end before the block does.
    let beyond = "keyframes arrive fps=16\n  \"a\"\n    0ms opacity=0.4\n    62ms opacity=1\n  \"b\"\n    0ms scale=0\n    60ms scale=1\n";
    assert_eq!(off_frame_edits(&headed(beyond)), [None]);
    // `b`'s `510ms` is the length: moved down to `500ms`, `b`'s keys
    // would end before `a`'s `504ms`. `a`'s `504ms` lands at `500ms`, within
    // the length, and is offered; the edit compiles.
    let down = "keyframes arrive fps=12\n  \"a\"\n    0ms opacity=0.4\n    504ms opacity=1\n  \"b\"\n    0ms scale=0\n    510ms scale=1\n";
    let edits = off_frame_edits(&headed(down));
    assert_eq!(edits.iter().map(Option::is_some).collect::<Vec<_>>(), [true, false], "504ms offered, 510ms not");
    for edited in edits.iter().flatten() {
        assert_eq!(off_frame_edits(edited), [None], "the edit compiles and quiets its warning:\n{edited}");
    }
}

/// A time half a millisecond from a frame is on it, judged in one
/// division as the edit writes it: `63ms` is frame 17 of `fps=272`, at
/// `62.5ms`, and `61ms` is warned with the edit `63ms`.
#[test]
fn a_time_half_a_millisecond_from_a_frame_is_on_it() {
    let on = "keyframes wobble fps=272\n  0ms opacity=0.4\n  63ms opacity=0.8\n  500ms opacity=1\n";
    assert!(warned(&page(on, "", "wobble infinite")).is_empty());
    let off = "keyframes wobble fps=272\n  0ms opacity=0.4\n  61ms opacity=0.8\n  500ms opacity=1\n";
    assert_eq!(warned(&page(off, "", "wobble infinite")), [("keyframes.off_frame", Some("63ms".to_owned()))]);
    let thirteen = "keyframes wobble fps=560\n  0ms opacity=0.4\n  13ms opacity=0.8\n  500ms opacity=1\n";
    assert!(warned(&page(thirteen, "", "wobble infinite")).is_empty());
}

/// `fps=` is a whole number of 1 or more; one past a frame a millisecond
/// is held at it. `quantize=` is `true` or `false`, and `true` with no
/// `fps=` changes nothing and is warned.
#[test]
fn a_frame_rate_is_a_whole_number_and_quantize_alone_is_warned() {
    for written in ["0", "12.5", "\"12\"", "-1"] {
        let block = format!("keyframes wobble fps={written}\n  0ms opacity=0.4\n  500ms opacity=1\n");
        assert_eq!(compiled(&page(&block, "", "wobble infinite")).err(), Some(vec!["keyframes.fps"]), "fps={written}");
    }
    let twice = "keyframes wobble fps=12 fps=24\n  0ms opacity=0.4\n  500ms opacity=1\n";
    assert_eq!(compiled(&page(twice, "", "wobble infinite")).err(), Some(vec!["keyframes.fps"]));
    let word = "keyframes wobble fps=12 quantize=yes\n  0ms opacity=0.4\n  500ms opacity=1\n";
    assert_eq!(compiled(&page(word, "", "wobble infinite")).err(), Some(vec!["keyframes.fps"]));
    let huge = "keyframes wobble fps=100000000000\n  0ms opacity=0.4\n  500ms opacity=1\n";
    let r = Board::of(&scene(&page(huge, "", "wobble infinite")));
    assert_eq!(r.number(r.timeline("motion0"), "fps"), Some(1000.0), "held at a frame a millisecond");
    let alone = "keyframes wobble quantize=true\n  0ms opacity=0.4\n  500ms opacity=1\n";
    assert_eq!(warned(&page(alone, "", "wobble infinite")), [("keyframes.quantize_alone", Some(String::new()))]);
    let off = "keyframes wobble quantize=false\n  0ms opacity=0.4\n  500ms opacity=1\n";
    assert!(warned(&page(off, "", "wobble infinite")).is_empty());
}

/// A cat's tail and ear, each a part of one drawing, and the block that
/// names them: the tail swings, the ear twitches and darkens.
const GREET: &str = "keyframes greet\n  \"tail\"\n    0ms rotate=0\n    400ms rotate=25\n    800ms rotate=0\n  \"ear\"\n    0ms rotate=0 fill=#f4a259\n    200ms rotate=-15 fill=#c8742c\n    400ms rotate=0 fill=#f4a259\n";

/// The cat's tail and ear under a group, `group` written on the group.
fn cat_parts(group: &str) -> String {
    format!(
        "        g id=\"body\"{group}\n          path id=\"tail\" d=\"M60 70 L90 40\" fill=\"none\" stroke=#f4a259 stroke-width=6 transform-origin=\"60 70\"\n          path id=\"ear\" d=\"M30 30 L40 10 L50 30 Z\" fill=#f4a259 transform-origin=\"40 30\"\n"
    )
}

/// The cat after `blocks`, `svg` written on the `svg` and `group` on the
/// group.
fn cat(blocks: &str, svg: &str, group: &str) -> String {
    drawn(blocks, &cat_parts(group)).replace("width=100\n", &format!("width=100{svg}\n"))
}

/// The objects the timeline at `at` keys, each with the properties keyed
/// on it, in the order the file holds them.
fn keyed_objects(r: &Board, at: usize) -> Vec<(f64, Vec<String>)> {
    let mut objects: Vec<(f64, Vec<String>)> = Vec::new();
    for one in at + 1..r.objects.len() {
        match r.objects[one].0.as_str() {
            "LinearAnimationBase" | "StateMachineBase" => break,
            "KeyedObjectBase" => objects.push((r.number(one, "objectId").unwrap_or(-1.0), Vec::new())),
            "KeyedPropertyBase" => {
                let key = r.number(one, "propertyKey").expect("a keyed property's key") as u16;
                let name = property_symbol_for_key(key).unwrap_or_default();
                let short = name.split("::").nth(1).and_then(|key| key.strip_suffix("PropertyKey")).unwrap_or_default().to_owned();
                objects.last_mut().expect("a property under an object").1.push(short);
            }
            _ => {}
        }
    }
    objects
}

/// A block whose headings name two parts of a drawing, played on the
/// `svg` or on a group that holds them, keys both on one timeline (D:1970,
/// UNIV-7858): one start and one length, the last frame under any
/// heading, 800ms. The tail's turn keys its node; the ear's turn keys its
/// node, and its `fill` its color, at the times written, each held at its
/// resting value to the block's end.
///
/// Oracle: the block's frames, written above; the Skill's rule that a
/// block's headings key the elements beneath the one that plays it on one
/// clock, that a block in times lasts until its last frame under any
/// heading, and that a last frame a heading leaves out holds that
/// element's own value.
#[test]
fn a_block_on_the_svg_keys_two_parts_on_one_timeline() {
    for (svg, group) in [(" animation=\"greet\"", ""), ("", " animation=\"greet\"")] {
        let r = Board::of(&scene(&cat(GREET, svg, group)));
        assert_eq!(r.timelines(), ["motion0", "motion0.rest", "motion.still"], "one timeline plays both, {svg:?} {group:?}");
        let timeline = r.timeline("motion0");
        assert_eq!(r.number(timeline, "duration"), Some(800.0));
        let objects = keyed_objects(&r, timeline);
        let [(tail, tail_keys), (ear, ear_keys), (ear_color, color_keys)] = &objects[..] else { panic!("three objects keyed: {objects:?}") };
        assert!(tail != ear && ear != ear_color, "three records: {objects:?}");
        assert_eq!((tail_keys.as_slice(), ear_keys.as_slice(), color_keys.as_slice()), (&["rotation".to_owned()][..], &["rotation".to_owned()][..], &["colorValue".to_owned()][..]), "{objects:?}");
        let keyed = r.keyed(timeline);
        let keys = |one: &Keyed| one.keys.iter().map(|(frame, value, _)| (*frame, round(*value))).collect::<Vec<_>>();
        let turns: Vec<Vec<(f64, f64)>> = keyed.iter().filter(|one| one.property == "rotation").map(keys).collect();
        assert_eq!(turns, [vec![(0.0, 0.0), (400.0, round(25f64.to_radians())), (800.0, 0.0)], vec![(0.0, 0.0), (200.0, round(-15f64.to_radians())), (400.0, 0.0), (800.0, 0.0)]]);
        let colors: Vec<Vec<f64>> = keyed.iter().filter(|one| one.property == "colorValue").map(|one| one.keys.iter().map(|(frame, _, _)| *frame).collect()).collect();
        assert_eq!(colors, [vec![0.0, 200.0, 400.0, 800.0]], "the ear's fill at its frames, held to the block's end");
    }
}

/// A heading that names parts of a drawing in a block played on a box
/// above its `svg` joins those parts onto the outer box's timeline,
/// emitting the same tracks as playing the block directly on the `svg`.
#[test]
fn a_part_named_from_above_its_svg_joins_the_outer_timeline() {
    let page = cat(GREET, "", "").replace("    column\n      svg", "    column animation=\"greet\"\n      svg");
    let r = Board::of(&scene(&page));
    assert_eq!(r.timelines(), ["motion0", "motion0.rest", "motion.still"], "one timeline plays both parts from the outer column");
    let timeline = r.timeline("motion0");
    assert_eq!(r.number(timeline, "duration"), Some(800.0));
    let objects = keyed_objects(&r, timeline);
    let [(tail, tail_keys), (ear, ear_keys), (ear_color, color_keys)] = &objects[..] else {
        panic!("three objects keyed: {objects:?}")
    };
    assert!(tail != ear && ear != ear_color, "three records: {objects:?}");
    assert_eq!(
        (tail_keys.as_slice(), ear_keys.as_slice(), color_keys.as_slice()),
        (&["rotation".to_owned()][..], &["rotation".to_owned()][..], &["colorValue".to_owned()][..]),
        "{objects:?}"
    );
}

/// A heading that names a part of a drawing in a block played on an
/// element beside its `svg` is refused as outside the player, pointing to
/// the enclosing `column` that holds both.
#[test]
fn a_part_named_from_beside_its_svg_is_refused_as_outside() {
    let page = cat(GREET, "", "").replace("      button press=close\n", "      button press=close animation=\"greet\"\n");
    let found = refusals(&page);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "keyframes.heading_outside");
    assert_eq!(found[0].1, "`\"ear\"` is not this `button` or beneath it: `animation=` plays `greet` on an element that holds every element it names");
}

/// A heading that names a part beside the group that plays the block, not
/// beneath it, is refused as any element outside the player is.
///
/// Oracle: the Skill's rule that `animation=` goes on an element that holds
/// every element the block names.
#[test]
fn a_part_beside_the_group_that_plays_is_refused() {
    let parts = "        g id=\"body\" animation=\"greet\"\n          path id=\"tail\" d=\"M60 70 L90 40\" fill=\"none\" stroke=#f4a259 stroke-width=6\n        g id=\"head\"\n          path id=\"ear\" d=\"M30 30 L40 10 L50 30 Z\" fill=#f4a259\n";
    let found = refusals(&drawn(GREET, parts));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "keyframes.heading_outside");
    assert_eq!(found[0].1, "`\"ear\"` is not this `g` or beneath it: `animation=` plays `greet` on an element that holds every element it names");
}

/// A heading's frames that key on a part what a box takes are refused at
/// the player, naming the part by its heading and what it takes.
///
/// Oracle: SVG paints a shape with `fill`; a part of a drawing has no box.
#[test]
fn a_heading_that_keys_a_box_s_look_on_a_part_is_refused() {
    let page = cat(&GREET.replace("rotate=-15 fill=#c8742c", "rotate=-15 background-color=#c8742c"), " animation=\"greet\"", "");
    let found = refusals(&page);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "svg.part_property");
    assert_eq!(found[0].1, "`greet` keys `background-color` on `\"ear\"`, a part of a drawing, which takes `fill`");
}

/// A part's property keyed by its own animation and by a heading is
/// refused; so is a paint a heading keys on a part beneath a group whose
/// own animation keys that paint too, which passes it down.
///
/// Oracle: the Skill's rule that a property of an element is keyed by one
/// block; CSS Cascade 4, as for
/// [`a_paint_keyed_on_a_part_and_above_it_is_refused`].
#[test]
fn a_part_keyed_twice_through_a_heading_is_refused() {
    let twitch = format!("{GREET}\nkeyframes twitch\n  0ms rotate=0\n  100ms rotate=5\n");
    let own = cat(&twitch, " animation=\"greet\"", "").replace("transform-origin=\"40 30\"\n", "transform-origin=\"40 30\" animation=\"twitch infinite\"\n");
    let found = refusals(&own);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "keyframes.heading_overlap");
    assert_eq!(found[0].1, "`rotate` of `\"ear\"` is keyed twice: by its own animation `twitch` and by the heading in `greet`");
    let wave = format!("{RED_GREEN}\nkeyframes wave\n  \"ear\"\n    0ms fill=#000000\n    100ms fill=#ffffff\n");
    let above = cat(&wave, " animation=\"wave\"", " fill=#0000ff animation=\"red 1s infinite\"").replace("d=\"M30 30 L40 10 L50 30 Z\" fill=#f4a259", "d=\"M30 30 L40 10 L50 30 Z\"");
    let found = refusals(&above);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "svg.paint_keyed_twice");
    assert_eq!(found[0].1, "`wave` keys `fill` on `\"ear\"`, and `red` keys `fill` on the `g` above it, which passes it down to `\"ear\"`: two animations key one paint");
}

/// A check mark 120.53 long in the drawing's numbers.
const CHECK: &str = "path d=\"M10 50 L40 80 L90 20\" fill=\"none\" stroke=#000000 stroke-width=4";

/// A line that draws itself, `stroke-dasharray` one length past the line's
/// and `stroke-dashoffset` keyed from it to 0, keys the engine's dash: a
/// `DashPath` at offset 0 under the stroke, its dash keyed to the length
/// still drawn and its gap resting at the written one.
///
/// Oracle: SVG 2, a dash starts `stroke-dashoffset` before the path's
/// start, so the length drawn is the dash less the offset, 0 to 130 here;
/// `keyed_dash_frames` in `publisher-wasm` holds the engine's dash so keyed
/// to Chrome's frames.
#[test]
fn a_line_drawn_on_keys_the_dash_it_shows() {
    let block = "keyframes draw\n  from stroke-dashoffset=130\n  to stroke-dashoffset=0\n";
    let parts = format!("        {CHECK} stroke-dasharray=130 animation=\"draw 1s linear\"\n");
    let r = Board::of(&scene(&drawn(block, &parts)));
    assert_eq!(r.of_type("DashPathBase").len(), 1);
    let dashes = r.of_type("DashBase");
    assert_eq!(dashes.iter().map(|at| r.number(*at, "length")).collect::<Vec<_>>(), [Some(130.0), Some(130.0)]);
    assert_eq!(r.all_keys("motion0", "length"), [vec![(0.0, 0.0), (1000.0, 130.0)]]);
}

/// A keyed `stroke-dasharray` of one dash and one gap keys both of the
/// engine's lengths, the dash growing along the line.
///
/// Oracle: SVG 2, with no offset a dash draws from the path's start as
/// long as it is, and a gap past the line's end shows no next dash.
#[test]
fn a_keyed_dash_and_gap_key_both_lengths() {
    let block = "keyframes grow\n  from stroke-dasharray=\"0 130\"\n  to stroke-dasharray=\"130 130\"\n";
    let parts = format!("        {CHECK} stroke-dasharray=\"130 130\" animation=\"grow 1s linear\"\n");
    let r = Board::of(&scene(&drawn(block, &parts)));
    assert_eq!(r.all_keys("motion0", "length"), [vec![(0.0, 0.0), (1000.0, 130.0)], vec![(0.0, 130.0), (1000.0, 130.0)]]);
}

/// A keyed dash that the engine's one dash pattern along the whole path
/// does not draw as Chrome does is refused, each with why: several lines,
/// an offset below 0 or past the dash, a gap too short, no dash written,
/// three lengths, both dash properties keyed, or a dash keyed on a box.
///
/// Oracle: SVG 2, each subpath is dashed on its own and the pattern
/// repeats along it; `keyed_dash_frames` in `publisher-wasm` finds these
/// differ from the engine's dash in Chrome's frames.
#[test]
fn a_keyed_dash_the_engine_cannot_draw_is_refused() {
    let draw = "keyframes draw\n  from stroke-dashoffset=130\n  to stroke-dashoffset=0\n";
    let path = |extra: &str| format!("        {CHECK} {extra} animation=\"draw 1s linear\"\n");
    let grow = "keyframes grow\n  from stroke-dasharray=\"0 130\"\n  to stroke-dasharray=\"130 130\"\n";
    let cases = [
        (draw.to_owned(), path("stroke-dasharray=130").replace("L90 20", "L90 20 M10 90 L90 90"), "draws 2 lines"),
        ("keyframes draw\n  from stroke-dashoffset=130\n  to stroke-dashoffset=-130\n".to_owned(), path("stroke-dasharray=130"), "below 0"),
        ("keyframes draw\n  from stroke-dashoffset=140\n  to stroke-dashoffset=0\n".to_owned(), path("stroke-dasharray=130"), "past the dash"),
        (draw.to_owned(), path("stroke-dasharray=\"130 10\""), "so the next dash shows"),
        (draw.to_owned(), path(""), "no `stroke-dasharray`"),
        (grow.to_owned(), path("").replace("\"draw ", "\"grow "), "no `stroke-dasharray`"),
        ("keyframes draw\n  from stroke-dasharray=\"1 2 3\"\n  to stroke-dasharray=\"130 130\"\n".to_owned(), path(""), "3 lengths"),
        ("keyframes draw\n  from stroke-dasharray=\"130 130\" stroke-dashoffset=130\n  to stroke-dasharray=\"140 140\" stroke-dashoffset=0\n".to_owned(), path("stroke-dasharray=130"), "keyed on the same"),
    ];
    for (blocks, parts, why) in cases {
        let refused = refusals(&drawn(&blocks, &parts));
        assert!(refused.iter().any(|(id, message)| *id == "keyframes.dash_not_keyable" && message.contains(why)), "{why}: {refused:?}");
    }
    let inherited = format!("        g animation=\"draw 1s linear\"\n          {CHECK}\n");
    let refused = refusals(&drawn(draw, &inherited));
    assert!(refused.iter().any(|(id, message)| *id == "keyframes.dash_not_keyable" && message.contains("no `stroke-dasharray`")), "g over undashed stroke: {refused:?}");
    let boxed = refusals(&page(draw, "", "draw 1s linear"));
    assert!(boxed.iter().any(|(id, message)| *id == "svg.part_property" && message.contains("dashes the stroke")), "{boxed:?}");
}

/// A dash keyed in one block with a `stroke` keyed from `none`, or a
/// `stroke-width` from 0, on a line that draws no stroke as written is
/// refused, never dropped; keyed beside a stroke the line writes, the dash
/// is keyed as alone.
///
/// Oracle: SVG 2, the dash shapes whatever stroke draws, so a line drawn
/// on while its stroke comes in shows the dash at each frame; the engine's
/// dash sits under a stroke the part draws as written.
#[test]
fn a_dash_keyed_with_the_stroke_it_dashes_brought_in_is_refused() {
    let line = "path d=\"M10 50 L40 80 L90 20\" fill=\"none\" stroke-dasharray=130";
    for (block, written) in [
        ("keyframes draw\n  from stroke=\"none\" stroke-dashoffset=130\n  to stroke=#000000 stroke-dashoffset=0\n", "stroke=\"none\" stroke-width=4"),
        ("keyframes draw\n  from stroke-width=0 stroke-dashoffset=130\n  to stroke-width=4 stroke-dashoffset=0\n", "stroke=#000000 stroke-width=0"),
    ] {
        let parts = format!("        {line} {written} animation=\"draw 1s linear\"\n");
        let refused = refusals(&drawn(block, &parts));
        assert!(refused.iter().any(|(id, _)| *id == "keyframes.dash_stroke_keyed"), "{block}: {refused:?}");
    }
    let block = "keyframes draw\n  from stroke=#ff0000 stroke-dashoffset=130\n  to stroke=#000000 stroke-dashoffset=0\n";
    let parts = format!("        {line} stroke=#000000 stroke-width=4 animation=\"draw 1s linear\"\n");
    let r = Board::of(&scene(&drawn(block, &parts)));
    assert_eq!(r.all_keys("motion0", "length"), [vec![(0.0, 0.0), (1000.0, 130.0)]]);
}

/// A keyed dash eased by a `cubic-bezier()` that passes its keys is judged
/// at the farthest it reaches between them: refused where that passes the
/// offsets the engine draws, eased from a frame written or from the value
/// the part rests at, or between keys that land on one frame, and keyed
/// where it stays inside them.
///
/// Oracle: CSS Easing, a cubic Bézier's output past 0 to 1 carries the
/// value past its keys; `cubic-bezier(0.34, 1.56, 0.64, 1)` reaches about
/// 1.098 and `cubic-bezier(0.5, -1.5, 0.5, 1)` about -0.479 (sampled), so
/// an offset eased from 130 to 0 reaches about -12.7 and one from 0 to 130
/// about -62.3, each below 0, and one from 130 to 60 about 53.2, inside the
/// dash. SVG 2 draws an offset below 0 as the dash slid toward the far end.
#[test]
fn a_keyed_dash_a_curve_eases_past_its_keys_is_judged_where_it_reaches() {
    let over = "cubic-bezier(0.34, 1.56, 0.64, 1)";
    let under = "cubic-bezier(0.5, -1.5, 0.5, 1)";
    let path = |extra: &str, curve: &str| format!("        {CHECK} stroke-dasharray=130 {extra} animation=\"draw 1s {curve}\"\n");
    let cases = [
        ("keyframes draw\n  from stroke-dashoffset=130\n  to stroke-dashoffset=0\n", path("", over)),
        ("keyframes draw\n  from stroke-dashoffset=0\n  to stroke-dashoffset=130\n", path("", under)),
        ("keyframes draw\n  to stroke-dashoffset=0\n", path("stroke-dashoffset=130", over)),
        // The gap, eased from 200 toward 195 and far past, is held at 0
        // where the dash is 195: 45 of a line 200 long, so the next dash
        // shows there, though not at either key nor at the farthest.
        (
            "keyframes draw\n  from stroke-dasharray=\"155 200\"\n  to stroke-dasharray=\"156 195\"\n",
            "        path d=\"M0 10 L200 10\" fill=\"none\" stroke=#000000 stroke-width=4 stroke-dasharray=\"155 200\" stroke-dashoffset=150 animation=\"draw 1s cubic-bezier(0.5, 270, 0.5, 270)\"\n".to_owned(),
        ),
        // 99.99% and 100% land on one frame, the later holding it, so the
        // scene eases 130 to 0 along the first frame's curve.
        (
            "keyframes draw\n  from stroke-dashoffset=130 animation-timing-function=\"cubic-bezier(0.34, 1.56, 0.64, 1)\"\n  99.99% stroke-dashoffset=60 animation-timing-function=\"linear\"\n  to stroke-dashoffset=0\n",
            path("", "linear"),
        ),
    ];
    for (block, parts) in cases {
        let refused = refusals(&drawn(block, &parts));
        assert!(refused.iter().any(|(id, message)| *id == "keyframes.dash_not_keyable" && message.contains("eases past its keys") && (message.contains("below 0") || message.contains("next dash shows"))), "{block}{parts}: {refused:?}");
    }
    let block = "keyframes draw\n  from stroke-dashoffset=130\n  to stroke-dashoffset=60\n";
    let r = Board::of(&scene(&drawn(block, &path("", over))));
    let keys = r.all_keys("motion0", "length");
    assert_eq!(keys.iter().map(|keys| (keys.first().copied(), keys.last().copied())).collect::<Vec<_>>(), [(Some((0.0, 0.0)), Some((1000.0, 70.0)))]);
}

/// A keyed dash under a large scale is judged at its lengths as scaled:
/// keyed where each is a number the scene stores, refused where one is
/// past the largest, or past any number, never dropped and never keyed
/// as no number.
///
/// Oracle: the scene stores `f32`s, whose largest is about 3.4e38; a
/// length of 2 under a scale of 1e33 is 2e33, one under 1e76 is 1e76, and
/// 1e20 under 1e304 is past any `f64`. SVG 2 scales a dash with its line.
#[test]
fn a_keyed_dash_under_a_large_scale_is_judged_as_scaled() {
    let nested = |scale: &str, depth: usize, path: &str| {
        let mut parts = String::new();
        for level in 0..depth {
            parts.push_str(&format!("{}g scale=\"{scale}\"\n", " ".repeat(8 + level * 2)));
        }
        parts.push_str(&format!("{}{path}\n", " ".repeat(8 + depth * 2)));
        parts
    };
    let grow = "keyframes grow\n  from stroke-dasharray=\"0 2\"\n  to stroke-dasharray=\"2 2\"\n";
    let line = "path d=\"M0 0 L1 0\" fill=\"none\" stroke=#000000 stroke-width=1";
    let r = Board::of(&scene(&drawn(grow, &nested("1e33", 1, &format!("{line} stroke-dasharray=\"2 2\" animation=\"grow 1s linear\"")))));
    assert_eq!(r.of_type("DashPathBase").len(), 1);
    let keys = r.all_keys("motion0", "length");
    assert_eq!(keys.len(), 2, "{keys:?}");
    assert!(keys.iter().flatten().all(|(_, length)| length.is_finite()), "{keys:?}");
    let cases = [
        ("keyframes draw\n  from stroke-dashoffset=1\n  to stroke-dashoffset=0\n", nested("1e38", 2, &format!("{line} stroke-dasharray=1 animation=\"draw 1s linear\""))),
        ("keyframes draw\n  from stroke-dashoffset=\"1e20\"\n  to stroke-dashoffset=0\n", nested("1e38", 8, &format!("{line} stroke-dasharray=\"1e20\" animation=\"draw 1s linear\""))),
    ];
    for (block, parts) in cases {
        let refused = refusals(&drawn(block, &parts));
        assert!(refused.iter().any(|(id, message)| *id == "keyframes.dash_not_keyable" && message.contains("past the largest the scene stores")), "{parts}: {refused:?}");
    }
}

/// A keyed dash on a line a million times longer than the walk's own
/// marks keys as on any line: the walks that find what a key reaches read
/// the dashes and do not cut them, so their work does not grow with the
/// line.
///
/// Oracle: SVG 2, a dash of `1000000000000` along a line as long draws it
/// whole, and grown from 0 draws it on from the line's start; the walk's
/// marks are its own and draw nothing.
#[test]
fn a_keyed_dash_on_a_long_line_keys_as_on_any() {
    let grow = "keyframes grow\n  from stroke-dasharray=\"0 1000000000000\"\n  to stroke-dasharray=\"1000000000000 1000000000000\"\n";
    let parts = "        path d=\"M0 50 L1000000000000 50\" fill=\"none\" stroke=#000000 stroke-width=4 stroke-dasharray=1000000000000 animation=\"grow 1s linear\"\n";
    let r = Board::of(&scene(&drawn(grow, parts)));
    assert_eq!(r.of_type("DashPathBase").len(), 1);
    // As the scene stores it, an `f32`.
    let long = f64::from(1e12_f32);
    assert_eq!(r.all_keys("motion0", "length"), [vec![(0.0, 0.0), (1000.0, long)], vec![(0.0, long), (1000.0, long)]]);
}

/// A one-second block on a card, its heading `"badge"` written with
/// `range`, and the badge with a dot inside it, `dot` written on the dot.
fn ranged(range: &str, dot: &str) -> String {
    format!(
        "keyframes arrive\n  \"card\"\n    0ms opacity=0\n    1000ms opacity=1\n  \"badge\"{range}\n\ncomponent Page\n  props\n    close: action\n\n  view\n    column id=\"card\" animation=\"arrive\"\n      box id=\"badge\" width=12 height=12\n        box width=4 height=4{dot}\n      button press=close\n        text \"Close\"\n"
    )
}

impl Board {
    /// The keys of `visibility` in the timeline named `name`, one list for
    /// each record it keys, in the order the file holds them.
    fn visibility_keys(&self, name: &str) -> Vec<Vec<(f64, f64)>> {
        self.keyed(self.timeline(name))
            .into_iter()
            .filter(|keyed| keyed.property == "visibility")
            .map(|keyed| keyed.keys.iter().map(|(frame, value, _)| (*frame, *value)).collect())
            .collect()
    }

    /// The `visibility` each layout record holds, 0 where it holds none.
    fn visibilities(&self) -> Vec<f64> {
        self.of_type("LayoutCssStyleBase").into_iter().map(|at| self.number(at, "visibility").unwrap_or(0.0)).collect()
    }
}

/// A heading's range keys its element's `visibility`, 1 hidden and 0
/// visible, held from key to key: hidden before `from=`, visible from it,
/// hidden again from `to=`. A range with no `from=` starts at the block's
/// start, and one with no `to=` runs to its end. The dot inside the badge
/// inherits it, and its own record is keyed the same.
///
/// Oracle: Levi's decision (D:2400) that an element is drawn only within
/// its heading's range, keeping its place outside it as CSS's
/// `visibility: hidden` does, which a child inherits; the runtime's
/// `visibility` field, 0 visible and 1 hidden, with no value that
/// inherits.
#[test]
fn a_range_keys_visibility_at_its_edges_on_the_element_and_what_inherits_it() {
    for (range, keys) in [
        (" from=300ms to=600ms", vec![(0.0, 1.0), (300.0, 0.0), (600.0, 1.0)]),
        (" from=300ms", vec![(0.0, 1.0), (300.0, 0.0)]),
        (" to=600ms", vec![(0.0, 0.0), (600.0, 1.0)]),
    ] {
        let r = Board::of(&scene(&ranged(range, "")));
        assert_eq!(r.visibility_keys("motion0"), [keys.clone(), keys], "{range}");
        assert!(r.interpolations("motion0", "visibility").iter().all(|kind| *kind == 0), "held: {range}");
    }
}

/// A dot set `visible` under a ranged badge is not keyed: it stays
/// visible while its badge is hidden.
///
/// Oracle: CSS 2's `visibility`: a descendant of a hidden box is visible
/// when it has `visibility: visible`.
#[test]
fn a_child_set_visible_under_a_range_is_not_keyed() {
    let r = Board::of(&scene(&ranged(" from=300ms to=600ms", " visibility=\"visible\"")));
    assert_eq!(r.visibility_keys("motion0"), [vec![(0.0, 1.0), (300.0, 0.0), (600.0, 1.0)]]);
}

/// A box at `visibility="hidden"` holds 1 on its layout record, as does
/// the box beneath it, and a child set `visible` again holds 0, as does
/// every other.
///
/// Oracle: CSS 2's `visibility`, which a child inherits; the runtime's
/// field, which has no value that inherits.
#[test]
fn hidden_is_written_on_the_box_and_what_inherits_it() {
    let page = "component Page\n  props\n    close: action\n\n  view\n    column\n      box id=\"veil\" visibility=\"hidden\"\n        box width=4 height=4\n        box width=4 height=4 visibility=\"visible\"\n      button press=close\n        text \"Close\"\n";
    let r = Board::of(&scene(page));
    let hidden = r.visibilities().iter().filter(|value| **value == 1.0).count();
    assert_eq!(hidden, 2, "the box and its first child: {:?}", r.visibilities());
}

/// A style's `:disabled` or `:checked` part that does not hold sets no
/// `visibility`, so an enabled or unchecked control under a hidden box
/// stays hidden with it.
///
/// Oracle: CSS Cascade 4: a rule that does not match sets nothing, and
/// `visibility` inherits.
#[test]
fn a_part_that_does_not_hold_leaves_visibility_inherited() {
    let page = "style Shy\n  :disabled\n    visibility=\"hidden\"\n  :checked\n    visibility=\"hidden\"\n\ncomponent Page\n  props\n    close: action\n\n  view\n    column\n      box visibility=\"hidden\"\n        button press=close class=Shy disabled=false\n          text \"A\"\n        button role=\"radio\" checked=false press=close class=Shy\n          text \"B\"\n      button press=close\n        text \"Close\"\n";
    let r = Board::of(&scene(page));
    let without = Board::of(&scene(&page.replace("class=Shy ", "")));
    assert_eq!(r.visibilities(), without.visibilities(), "a part that does not hold changes nothing");
    // The box and both controls beneath it, at least, are hidden.
    assert!(r.visibilities().iter().filter(|value| **value == 1.0).count() >= 3, "{:?}", r.visibilities());
}

/// A range backwards, past the block's end, ending at its start or
/// starting at its end with no `to=`, or in
/// the other kind of mark is refused, and so is a `visibility` key
/// outside the range.
///
/// Oracle: the Skill's rule that a range is written in the block's kind
/// of mark, within its frames, `from=` before `to=`, and that the range
/// alone keys `visibility` outside it.
#[test]
fn a_range_out_of_its_block_is_refused() {
    let ids = |page: &str| refusals(page).into_iter().map(|(id, _)| id).collect::<Vec<_>>();
    for range in [" from=600ms to=300ms", " from=300ms to=1200ms", " to=0ms", " from=30%", " from=1000ms"] {
        assert_eq!(ids(&ranged(range, "")), ["keyframes.range"], "{range}");
    }
    assert_eq!(ids(&ranged(" from=300ms to=600ms\n    100ms visibility=\"visible\"", "")), ["keyframes.range"]);
}

/// A dot whose own animation keys `visibility` beneath a ranged badge is
/// refused: the two play on two clocks, and the dot's would take the
/// badge's value between its own keys.
///
/// Oracle: the Skill's rule that a property of an element is keyed by one
/// block; `visibility` is inherited, so the range keys the dot too.
#[test]
fn visibility_keyed_on_two_clocks_is_refused() {
    let blink = "keyframes blink\n  0ms visibility=\"visible\"\n  500ms visibility=\"hidden\"\n\n";
    let page = format!("{blink}{}", ranged(" from=300ms to=600ms", " animation=\"blink infinite\""));
    let found = refusals(&page);
    assert_eq!(found.iter().map(|(id, _)| *id).collect::<Vec<_>>(), ["keyframes.heading_overlap"], "{found:?}");
    // Refused where the plan is checked, so a plan written with no scene
    // is refused too.
    let files = [("main.pr", MAIN), ("page.pr", page.as_str())];
    let planned = primer_compile::compile(&files, "main", &HEADER).map(|_| ()).map_err(|refused| refused.refusals.iter().map(|refusal| refusal.id).collect::<Vec<_>>());
    assert_eq!(planned, Err(vec!["keyframes.heading_overlap"]));
}

/// A frame's `visibility` worked out is refused, a number or a text
/// alike, as on a tag: every element beneath takes it.
#[test]
fn a_worked_out_visibility_in_a_frame_is_refused() {
    for value in ["(1 + 1)", "(shown(1))"] {
        let page = format!(
            "fn shown(x: number): string = \"hidden\"\n\nkeyframes blink\n  0ms visibility={value}\n  500ms visibility=\"hidden\"\n\ncomponent Page\n  props\n    close: action\n\n  view\n    column animation=\"blink infinite\"\n      button press=close\n        text \"Close\"\n"
        );
        let found = refusals(&page);
        assert_eq!(found.iter().map(|(id, _)| *id).collect::<Vec<_>>(), ["visibility.worked"], "{value}: {found:?}");
    }
}

/// A ranged heading keys `visibility`, which a part of a drawing does not
/// take: a part that plays it is refused, not drawn throughout.
#[test]
fn a_ranged_heading_on_a_part_is_refused() {
    let page = "keyframes peek\n  \"dot\" from=300ms to=600ms\n    0ms opacity=0\n    1000ms opacity=1\n\ncomponent Page\n  props\n    close: action\n\n  view\n    column\n      svg viewBox=\"0 0 24 24\" width=24\n        circle id=\"dot\" cx=12 cy=12 r=4 animation=\"peek\"\n      button press=close\n        text \"Close\"\n";
    let found = refusals(page);
    assert_eq!(found.iter().map(|(id, _)| *id).collect::<Vec<_>>(), ["svg.part_property"], "{found:?}");
    assert!(found.iter().any(|(_, message)| message.contains("only for a stretch of the block")), "{found:?}");
}

/// Whether `keys`, a track's keys, are at `expected`, each frame exactly
/// and each value to a thousandth.
fn keys_near(keys: &[(f64, f64)], expected: &[(f64, f64)]) -> bool {
    keys.len() == expected.len() && keys.iter().zip(expected).all(|((frame, value), (at, number))| frame == at && (value - number).abs() < 2e-3)
}

/// A `path`'s keyed `d` keys each vertex point by point, each frame's
/// points where SVG draws that `d`: a `path` with a `transform` of its own,
/// and one under a turned and unevenly scaled `g`, has every key's points
/// through the same matrix as its resting ones, so a keyed `d` under a
/// transform lands where CSS puts it (UNIV-7802).
///
/// Oracle: SVG 2, an element's `transform` maps its path data into its
/// parent's units, the ancestors' on the left; path data interpolates
/// number by number in its own units, and an affine map takes the line
/// between two points to the line between their images, so each key's
/// points, mapped, are what the interpolated path maps to there. Worked
/// here with plain matrices.
#[test]
fn a_keyed_d_keys_each_vertex_where_its_transforms_put_it() {
    let block = "keyframes morph\n  0% d=\"M10 10 L20 10 L20 20 Z\"\n  100% d=\"M10 10 L30 10 L20 40 Z\"\n";
    let rest = [(10.0, 10.0), (20.0, 10.0), (20.0, 20.0)];
    let keyed = [(10.0, 10.0), (30.0, 10.0), (20.0, 40.0)];
    for (parts, matrix) in [
        ("        path d=\"M10 10 L20 10 L20 20 Z\" fill=#000000 animation=\"morph 1s linear infinite\"\n", product(&[])),
        (
            "        path d=\"M10 10 L20 10 L20 20 Z\" fill=#000000 transform=\"translate(5 0) scale(2)\" animation=\"morph 1s linear infinite\"\n",
            product(&[translate(5.0, 0.0), scale(2.0, 2.0)]),
        ),
        (
            "        g transform=\"translate(50 50) rotate(30) scale(1 2)\"\n          path d=\"M10 10 L20 10 L20 20 Z\" fill=#000000 transform=\"skewX(10)\" animation=\"morph 1s linear infinite\"\n",
            product(&[translate(50.0, 50.0), rotate(30.0), scale(1.0, 2.0), skew_x(10.0)]),
        ),
    ] {
        let r = Board::of(&scene(&drawn(block, parts)));
        let xs = r.all_keys("motion0", "x");
        let ys = r.all_keys("motion0", "y");
        assert_eq!((xs.len(), ys.len()), (3, 3), "a track of each vertex's place: {parts}");
        for (nth, (from, to)) in rest.iter().zip(keyed).enumerate() {
            let (from, to) = (apply(matrix, *from), apply(matrix, to));
            assert!(keys_near(&xs[nth], &[(0.0, from.0), (1000.0, to.0)]), "vertex {nth} across: {:?}, {from:?} to {to:?}: {parts}", xs[nth]);
            assert!(keys_near(&ys[nth], &[(0.0, from.1), (1000.0, to.1)]), "vertex {nth} down: {:?}, {from:?} to {to:?}: {parts}", ys[nth]);
        }
        assert_eq!(r.of_type("StraightVertexBase").len(), 3, "three straight vertices: {parts}");
        assert!(r.of_type("CubicDetachedVertexBase").is_empty(), "no handles: {parts}");
    }
}

/// Where each vertex of the first motion's keyed `d` lands at the end of
/// its keys, in the units of the node it is drawn in.
fn keyed_ends(r: &Board) -> Vec<(f64, f64)> {
    let (xs, ys) = (r.all_keys("motion0", "x"), r.all_keys("motion0", "y"));
    xs.iter().zip(&ys).filter_map(|(x, y)| Some((x.last()?.1, y.last()?.1))).collect()
}

/// A keyed `d` under a move measured in the box its shapes fill,
/// `transform-box="fill-box"`, on the `path` or on a `g` above it, is
/// moved about each frame's own box: turned about its center, or slid by
/// a percent of its width (UNIV-7802, agy round 5).
///
/// Oracle: CSS Transforms 1, the fill-box reference box is the object
/// bounding box of the element's own shapes, worked out from the path data
/// drawn at that moment. Worked by hand: a turn of 90° about `(35, 15)`
/// takes `(30, 10)` to `(40, 10)`; a slide of 100% of a box 20 wide moves
/// a point 20.
#[test]
fn a_keyed_d_moves_about_each_frame_s_own_fill_box() {
    let morph = |to: &str| format!("keyframes morph\n  0% d=\"M10 10 L20 10 L20 20 Z\"\n  100% d=\"{to}\"\n");
    for (to, parts, expected) in [
        (
            "M30 10 L40 10 L40 20 Z",
            "        path d=\"M10 10 L20 10 L20 20 Z\" fill=#16a34a transform-box=\"fill-box\" transform-origin=\"center\" rotate=90 animation=\"morph 1s linear infinite\"\n",
            [(40.0, 10.0), (40.0, 20.0), (30.0, 20.0)],
        ),
        (
            "M30 10 L40 10 L40 20 Z",
            "        g transform-box=\"fill-box\" transform-origin=\"center\" rotate=90\n          path d=\"M10 10 L20 10 L20 20 Z\" fill=#16a34a animation=\"morph 1s linear infinite\"\n",
            [(40.0, 10.0), (40.0, 20.0), (30.0, 20.0)],
        ),
        (
            "M10 10 L30 10 L30 20 Z",
            "        path d=\"M10 10 L20 10 L20 20 Z\" fill=#16a34a transform-box=\"fill-box\" translate=\"100% 0\" animation=\"morph 1s linear infinite\"\n",
            [(30.0, 10.0), (50.0, 10.0), (50.0, 20.0)],
        ),
    ] {
        let r = Board::of(&scene(&drawn(&morph(to), parts)));
        let ends = keyed_ends(&r);
        assert!(same_points(&ends, &expected), "keyed to {ends:?}, CSS {expected:?}: {parts}");
    }
}

/// A `path` whose `d` is keyed beside a turn or scale about its `fill-box`
/// center keys its origin wrapper nodes frame by frame so each frame turns
/// and scales about that frame's own box (UNIV-8001).
///
/// Oracle: CSS Transforms 1, `transform-box: fill-box` resolves
/// `transform-origin` against the element's object bounding box at each
/// frame. Worked by hand: `M10 10 L20 10 L20 20 Z` has center `(15, 15)`
/// and `M10 10 L30 10 L30 20 Z` has center `(20, 15)`. Turning `(10, 10),
/// (30, 10), (30, 20)` 90° clockwise about `(20, 15)` lands at
/// `(25, 5), (25, 25), (15, 25)`. Scaling by `2` about `(20, 15)` lands at
/// `(0, 5), (40, 5), (40, 25)`.
#[test]
fn a_keyed_d_keys_its_fill_box_origin_beside_rotate_and_scale() {
    let spin = |keys: &str, to: &str| format!("keyframes spin\n  0% {keys}=0 d=\"M10 10 L20 10 L20 20 Z\"\n  100% {keys}=90 d=\"{to}\"\n");
    let path = |written: &str| format!("        path id=\"leaf\" d=\"M10 10 L20 10 L20 20 Z\" fill=#16a34a {written}animation=\"spin 1s linear infinite\"\n");
    let fill_box = "transform-box=\"fill-box\" transform-origin=\"center\" ";

    // Rotate 0 -> 90 while box grows [10..20, 10..20] -> [10..30, 10..20].
    let r = Board::of(&scene(&drawn(&spin("rotate", "M10 10 L30 10 L30 20 Z"), &path(fill_box))));
    let part = r.named("leaf");
    let origin = r.parent(part);
    let vertex = r.of_type("StraightVertexBase")[0];
    let inv = r.parent(r.parent(r.parent(vertex)));
    assert_eq!(r.parent(inv), part, "inverse-origin wrapper sits directly beneath the part node");
    assert_eq!(r.keys_on("motion0", origin, "x"), [(0.0, 15.0), (1000.0, 20.0)], "origin x follows box center");
    assert_eq!(r.keys_on("motion0", origin, "y"), [(0.0, 15.0), (1000.0, 15.0)], "origin y follows box center");
    assert_eq!(r.keys_on("motion0", inv, "x"), [(0.0, 0.0), (1000.0, -5.0)], "inverse-origin x offsets by -Δo");
    assert_eq!(r.keys_on("motion0", inv, "y"), [(0.0, 0.0), (1000.0, 0.0)], "inverse-origin y offsets by -Δo");
    assert!(same_points(&r.drawn_at(part, &["motion0"], 0.0), &[(10.0, 10.0), (20.0, 10.0), (20.0, 20.0)]));
    assert!(same_points(&r.drawn_at(part, &["motion0"], 1000.0), &[(25.0, 5.0), (25.0, 25.0), (15.0, 25.0)]));
    // At 50% linear: d is [10..25, 10..20] (center 17.5, 15), rotated 45°.
    let mid_expected: Vec<(f64, f64)> = [(10.0, 10.0), (25.0, 10.0), (25.0, 20.0)]
        .into_iter()
        .map(|p| apply(product(&[translate(17.5, 15.0), rotate(45.0), translate(-17.5, -15.0)]), p))
        .collect();
    assert!(same_points(&r.drawn_at(part, &["motion0"], 500.0), &mid_expected));

    // Scale 1 -> 2 about fill-box center.
    let scale_block = "keyframes spin\n  0% scale=1 d=\"M10 10 L20 10 L20 20 Z\"\n  100% scale=2 d=\"M10 10 L30 10 L30 20 Z\"\n";
    let r = Board::of(&scene(&drawn(scale_block, &path(fill_box))));
    let part = r.named("leaf");
    assert!(same_points(&r.drawn_at(part, &["motion0"], 1000.0), &[(0.0, 5.0), (40.0, 5.0), (40.0, 25.0)]));

    // Cases whose origin does not change (same box, view-box origin, or a
    // slide in units alone) compile with no origin wrapper nodes.
    for (block, written) in [
        (spin("rotate", "M10 10 L20 10 L15 20 Z"), fill_box),
        (spin("rotate", "M10 10 L30 10 L30 20 Z"), "transform-origin=\"15 15\" "),
        ("keyframes spin\n  0% translate=\"0 0\" d=\"M10 10 L20 10 L20 20 Z\"\n  100% translate=\"5 0\" d=\"M10 10 L30 10 L30 20 Z\"\n".to_owned(), fill_box),
    ] {
        let r = Board::of(&scene(&drawn(&block, &path(written))));
        let part = r.named("leaf");
        let vertex = r.of_type("StraightVertexBase")[0];
        assert_eq!(r.parent(r.parent(r.parent(vertex))), part, "no inverse wrapper when origin is fixed: {block}");
    }
}

/// A static percent `translate` and a static `transform` beside a keyed `d`
/// and `rotate` under `transform-box="fill-box"` follow each frame's box:
/// percent `translate` scales with each frame's width, and `transform`'s
/// linear part scales the inverse-origin offset; a keyed `translate` that
/// omits `0%` or `100%` takes each frame's percent `translate` there.
///
/// Oracle: CSS Transforms 1, `T(o) · T(t) · R · S · transform · T(-o)`.
#[test]
fn a_keyed_d_keys_fill_box_percent_translate_and_transform() {
    // Static translate="50% 0" + keyed rotate + keyed d.
    let block = "keyframes spin\n  0% rotate=0 d=\"M10 10 L20 10 L20 20 Z\"\n  100% rotate=90 d=\"M10 10 L30 10 L30 20 Z\"\n";
    let parts = "        path id=\"leaf\" d=\"M10 10 L20 10 L20 20 Z\" fill=#16a34a transform-box=\"fill-box\" transform-origin=\"center\" translate=\"50% 0\" animation=\"spin 1s linear infinite\"\n";
    let r = Board::of(&scene(&drawn(block, parts)));
    let part = r.named("leaf");
    let origin = r.parent(part);
    // 0%: origin (15, 15) + 50% of 10 = (20, 15).
    // 100%: origin (20, 15) + 50% of 20 = (30, 15).
    assert_eq!(r.keys_on("motion0", origin, "x"), [(0.0, 20.0), (1000.0, 30.0)]);
    assert_eq!(r.keys_on("motion0", origin, "y"), [(0.0, 15.0), (1000.0, 15.0)]);
    // At 100%: rotated 90° about (20, 15) gives (25, 5), (25, 25), (15, 25), then + (10, 0).
    assert!(same_points(&r.drawn_at(part, &["motion0"], 1000.0), &[(35.0, 5.0), (35.0, 25.0), (25.0, 25.0)]));

    // Static transform="scale(2)" + keyed rotate + keyed d.
    let parts = "        path id=\"leaf\" d=\"M10 10 L20 10 L20 20 Z\" fill=#16a34a transform-box=\"fill-box\" transform-origin=\"center\" transform=\"scale(2)\" animation=\"spin 1s linear infinite\"\n";
    let r = Board::of(&scene(&drawn(block, parts)));
    let part = r.named("leaf");
    let vertex = r.of_type("StraightVertexBase")[0];
    let inv = r.parent(r.parent(r.parent(vertex)));
    assert_eq!(r.keys_on("motion0", inv, "x"), [(0.0, 0.0), (1000.0, -10.0)], "linear part of scale(2) multiplies -Δo");
    let css_100: Vec<(f64, f64)> = [(10.0, 10.0), (30.0, 10.0), (30.0, 20.0)]
        .into_iter()
        .map(|p| apply(product(&[translate(20.0, 15.0), rotate(90.0), scale(2.0, 2.0), translate(-20.0, -15.0)]), p))
        .collect();
    assert!(same_points(&r.drawn_at(part, &["motion0"], 1000.0), &css_100));

    // Keyed translate omitting 0% and 100% beside static translate="50% 0" and keyed d.
    let slide = "keyframes slide\n  0% d=\"M10 10 L20 10 L20 20 Z\"\n  50% translate=\"20 0\"\n  100% d=\"M10 10 L30 10 L30 20 Z\"\n";
    let parts = "        path id=\"leaf\" d=\"M10 10 L20 10 L20 20 Z\" fill=#16a34a transform-box=\"fill-box\" translate=\"50% 0\" animation=\"slide 1s linear infinite\"\n";
    let r = Board::of(&scene(&drawn(slide, parts)));
    let part = r.named("leaf");
    // 0%: 50% of 10 = 5; 50%: 20; 100%: 50% of 20 = 10.
    assert!(same_points(&r.drawn_at(part, &["motion0"], 0.0), &[(15.0, 10.0), (25.0, 10.0), (25.0, 20.0)]));
    assert!(same_points(&r.drawn_at(part, &["motion0"], 500.0), &[(30.0, 10.0), (45.0, 10.0), (45.0, 20.0)]));
    assert!(same_points(&r.drawn_at(part, &["motion0"], 1000.0), &[(20.0, 10.0), (40.0, 10.0), (40.0, 20.0)]));
}

/// A `g` above a keyed-`d` `path` that turns about its `fill-box` center
/// keys its origin on `d`'s clock, both when the `g` and `path` play on
/// two separate clocks and when one block of headings plays on the `svg`;
/// a static sibling under the `g` turns about that moving center too.
///
/// Oracle: CSS Transforms 1, a group's `fill-box` is the union of its
/// children's boxes; every child of the group turns about the group's
/// `transform-origin`.
#[test]
fn a_keyed_d_keys_an_enclosing_fill_box_group_s_origin() {
    // Two separate animations: `turn` on `g`, `morph` on `path`, plus a
    // static sibling `rect` under `g`.
    let blocks = "keyframes turn\n  0% rotate=0\n  100% rotate=90\n\nkeyframes morph\n  0% d=\"M10 10 L20 10 L20 20 Z\"\n  100% d=\"M10 10 L30 10 L30 20 Z\"\n";
    let parts = "        g id=\"branch\" transform-box=\"fill-box\" transform-origin=\"center\" animation=\"turn 1s linear infinite\"\n          path id=\"leaf\" d=\"M10 10 L20 10 L20 20 Z\" fill=#16a34a animation=\"morph 1s linear infinite\"\n          rect id=\"bud\" x=10 y=10 width=10 height=10 fill=#22c55e\n";
    let r = Board::of(&scene(&drawn(blocks, parts)));
    assert_eq!(r.timelines(), ["motion0", "motion1"]);
    let branch = r.named("branch");
    let origin = r.parent(branch);
    let leaf = r.named("leaf");
    let inv = r.parent(leaf);
    assert_eq!(r.parent(inv), branch, "inverse wrapper sits between branch and its children");
    // `branch`'s own animation (`motion0`) keys rotation; `leaf`'s animation
    // (`motion1`) keys `branch`'s origin and inverse-origin wrappers.
    assert_eq!(r.keys_on("motion1", origin, "x"), [(0.0, 15.0), (1000.0, 20.0)]);
    assert_eq!(r.keys_on("motion1", inv, "x"), [(0.0, 0.0), (1000.0, -5.0)]);
    let bud = r.named("bud");
    // At 100% on both clocks, `branch` has box [10..30, 10..20] (center 20, 15).
    // `bud` ([10..20, 10..20]) turned 90° clockwise about (20, 15) lands at [15..25, 5..15].
    let bud_100 = r.drawn_at(bud, &["motion0", "motion1"], 1000.0);
    assert!(same_points(&bud_100, &[(25.0, 5.0), (25.0, 15.0), (15.0, 15.0), (15.0, 5.0)]), "static sibling turns about moving group center: {bud_100:?}");

    // One block of headings played on the `svg` keys `branch`'s rotate and
    // `leaf`'s `d` together on one clock.
    let block = "keyframes bloom\n  \"branch\"\n    0% rotate=0\n    100% rotate=90\n  \"leaf\"\n    0% d=\"M10 10 L20 10 L20 20 Z\"\n    100% d=\"M10 10 L30 10 L30 20 Z\"\n";
    let page = format!(
        "{block}\ncomponent Page\n  props\n    close: action\n\n  view\n    column\n      svg viewBox=\"0 0 100 100\" width=100 animation=\"bloom 1s linear infinite\"\n        g id=\"branch\" transform-box=\"fill-box\" transform-origin=\"center\"\n          path id=\"leaf\" d=\"M10 10 L20 10 L20 20 Z\" fill=#16a34a\n      button press=close\n        text \"Close\"\n"
    );
    let r = Board::of(&scene(&page));
    assert_eq!(r.timelines(), ["motion0"]);
    let branch = r.named("branch");
    assert!(same_points(&r.drawn_at(branch, &["motion0"], 1000.0), &[(25.0, 5.0), (25.0, 25.0), (15.0, 25.0)]));
}

/// Frames that key only the move and not `d` add no origin keys (the engine
/// interpolates origin in lockstep with `d` between `d`'s keys); a one-shot
/// animation restores its origin wrappers to rest; and a static `fill-box`
/// group above a moved `path` keys its enclosing node's offset too.
#[test]
fn a_keyed_d_keys_origin_at_d_s_frames_and_restores_once() {
    // `d` keyed at 0% and 100%; `rotate` also keyed at 50%.
    let block = "keyframes sway\n  0% rotate=0 d=\"M10 10 L20 10 L20 20 Z\"\n  50% rotate=90\n  100% rotate=0 d=\"M10 10 L30 10 L30 20 Z\"\n";
    let parts = "        path id=\"leaf\" d=\"M10 10 L20 10 L20 20 Z\" fill=#16a34a transform-box=\"fill-box\" transform-origin=\"center\" animation=\"sway 1s linear infinite\"\n";
    let r = Board::of(&scene(&drawn(block, parts)));
    let part = r.named("leaf");
    let origin = r.parent(part);
    assert_eq!(r.keys_on("motion0", part, "rotation").len(), 3, "rotate has 3 keys");
    assert_eq!(r.keys_on("motion0", origin, "x"), [(0.0, 15.0), (1000.0, 20.0)], "origin keyed only at d's frames");
    // At 50%, d is [10..25, 10..20] (center 17.5, 15), rotated 90° -> (22.5, 7.5), (22.5, 22.5), (12.5, 22.5).
    assert!(same_points(&r.drawn_at(part, &["motion0"], 500.0), &[(22.5, 7.5), (22.5, 22.5), (12.5, 22.5)]));

    // One-shot animation whose 0% `d` differs from resting `d` restores
    // `origin` and `inverse` in `motion0.rest`.
    let once = "keyframes unfurl\n  0% rotate=0 d=\"M10 10 L30 10 L30 20 Z\"\n  100% rotate=90 d=\"M10 10 L40 10 L40 20 Z\"\n";
    let parts = "        path id=\"leaf\" d=\"M10 10 L20 10 L20 20 Z\" fill=#16a34a transform-box=\"fill-box\" transform-origin=\"center\" animation=\"unfurl 1s linear\"\n";
    let r = Board::of(&scene(&drawn(once, parts)));
    let part = r.named("leaf");
    let origin = r.parent(part);
    let vertex = r.of_type("StraightVertexBase")[0];
    let inv = r.parent(r.parent(r.parent(vertex)));
    assert_eq!(r.keys_on("motion0", origin, "x"), [(0.0, 20.0), (1000.0, 25.0)]);
    assert_eq!(r.keys_on("motion0.rest", origin, "x"), [(0.0, 15.0)], "origin restored to resting box center");
    assert_eq!(r.keys_on("motion0.rest", inv, "x"), [(0.0, 0.0)], "inverse restored to 0");

    // Static fill-box `g` with `rotate=45` above a moved `path` keying `d` and `rotate`.
    let spin = "keyframes spin\n  0% rotate=0 d=\"M10 10 L20 10 L20 20 Z\"\n  100% rotate=90 d=\"M10 10 L30 10 L30 20 Z\"\n";
    let parts = "        g transform-box=\"fill-box\" transform-origin=\"center\" rotate=45\n          path id=\"leaf\" d=\"M10 10 L20 10 L20 20 Z\" fill=#16a34a transform-box=\"fill-box\" transform-origin=\"center\" animation=\"spin 1s linear infinite\"\n";
    let r = Board::of(&scene(&drawn(spin, parts)));
    let part = r.named("leaf");
    // At 100%, both the static `g` (45°) and `leaf` (90°) turn about (20, 15),
    // totaling 135° about (20, 15).
    let expected: Vec<(f64, f64)> = [(10.0, 10.0), (30.0, 10.0), (30.0, 20.0)]
        .into_iter()
        .map(|p| apply(product(&[translate(20.0, 15.0), rotate(135.0), translate(-20.0, -15.0)]), p))
        .collect();
    assert!(same_points(&r.drawn_at(part, &["motion0"], 1000.0), &expected));
}

/// The refusal's fix plays: a `path` whose `d` and `rotate` are keyed
/// together, turned about a point of the drawing, lands each keyed vertex
/// where CSS turns it, the node's turn applied to the keyed points.
///
/// Oracle: CSS Transforms 1 with `transform-box: view-box`, a turn about a
/// fixed point of the drawing. Worked by hand: 90° about `(15, 15)` takes
/// `(x, y)` to `(30 - y, x)`.
#[test]
fn a_keyed_d_turned_about_a_point_of_the_drawing_lands_where_css_puts_it() {
    let block = "keyframes spin\n  0% rotate=0 d=\"M10 10 L20 10 L20 20 Z\"\n  100% rotate=90 d=\"M30 10 L40 10 L40 20 Z\"\n";
    let parts = "        path id=\"leaf\" d=\"M10 10 L20 10 L20 20 Z\" fill=#16a34a transform-origin=\"15 15\" animation=\"spin 1s linear infinite\"\n";
    let r = Board::of(&scene(&drawn(block, parts)));
    let node = r.named("leaf");
    let vertex = r.of_type("StraightVertexBase")[0];
    let world = r.world(r.parent(vertex), &[(node, "rotation", f64::to_radians(90.0))]);
    let ends: Vec<(f64, f64)> = keyed_ends(&r).into_iter().map(|point| apply(world, point)).collect();
    let expected = [(20.0, 30.0), (20.0, 40.0), (10.0, 40.0)];
    assert!(same_points(&ends, &expected), "drawn {ends:?}, CSS {expected:?}");
}

/// A vertex with a handle under any `d` it is keyed to is written with
/// both handles, its angles and lengths keyed beside its place: a line
/// keyed to a curve keys its vertices' handles from no length, along the
/// angle each grows to.
///
/// Oracle: a cubic's control points are its ends' handles; SVG draws a
/// cubic whose control points sit on its ends as a line.
#[test]
fn a_keyed_d_keys_handles_where_any_frame_has_one() {
    let block = "keyframes bend\n  0% d=\"M10 50 C10 50 90 50 90 50\"\n  100% d=\"M10 50 C10 10 90 10 90 50\"\n";
    let parts = "        path d=\"M10 50 C10 50 90 50 90 50\" fill=\"none\" stroke=#000000 animation=\"bend 1s linear infinite\"\n";
    let r = Board::of(&scene(&drawn(block, parts)));
    assert_eq!(r.of_type("CubicDetachedVertexBase").len(), 2, "both vertices take handles");
    let lengths = r.all_keys("motion0", "outDistance");
    assert_eq!(lengths.len(), 2);
    assert!(keys_near(&lengths[0], &[(0.0, 0.0), (1000.0, 40.0)]), "the first vertex's handle grows to 40: {lengths:?}");
    // Its angle where it has no length is the angle it grows along: up,
    // -90 degrees, the drawing's y running down.
    let up = -std::f64::consts::FRAC_PI_2;
    let angles = r.all_keys("motion0", "outRotation");
    assert!(keys_near(&angles[0], &[(0.0, up), (1000.0, up)]), "it grows straight up: {angles:?}");
}

/// A handle whose angle crosses the half turn eases the short way round,
/// from just under a half turn to just past it, not back through 0.
///
/// Oracle: SVG interpolates a control point by its numbers, which moves
/// it the short way between two points beside each other.
#[test]
fn a_keyed_handle_turns_the_short_way_round() {
    let block = "keyframes tip\n  0% d=\"M50 50 C40 49 20 20 10 10\"\n  100% d=\"M50 50 C40 51 20 20 10 10\"\n";
    let parts = "        path d=\"M50 50 C40 49 20 20 10 10\" fill=\"none\" stroke=#000000 animation=\"tip 1s linear infinite\"\n";
    let r = Board::of(&scene(&drawn(block, parts)));
    let angles = r.all_keys("motion0", "outRotation");
    let [(_, from), (_, to)] = angles[0][..] else { panic!("two keys: {angles:?}") };
    assert!((to - from).abs() < 0.3, "the short way, about 11 degrees: {from} to {to}");
}

/// A `d` of other commands than the `path`'s own, a `d` on a part that is
/// not a `path`, and a keyed `d` on a dashed `path` are refused; a `d` of
/// the same commands written relative compiles, and so does one on a
/// `path` that draws nothing.
///
/// Oracle: path data interpolates between paths of the same commands,
/// absolute and relative alike.
#[test]
fn a_keyed_d_is_refused_where_it_cannot_ease() {
    let own = "        path d=\"M4 12 L12 4 L20 12 Z\" fill=#000000 animation=\"morph 1s infinite\"\n";
    for (block, parts, id) in [
        ("keyframes morph\n  to d=\"M4 12 C4 2 20 2 20 12 Z\"\n", own, Some("keyframes.d_commands")),
        ("keyframes morph\n  to d=\"M4 12 L12 2 L20 12 L4 12 Z\"\n", own, Some("keyframes.d_commands")),
        ("keyframes morph\n  to d=\"M4 12 l8 -10 l8 10 z\"\n", own, None),
        ("keyframes morph\n  to d=\"M4 4 H20 V20 H4 Z\"\n", "        rect x=4 y=4 width=16 height=16 fill=#000000 animation=\"morph 1s infinite\"\n", Some("keyframes.d_on_shape")),
        ("keyframes morph\n  to d=\"M4 12 L12 2 L20 12 Z\"\n", "        g animation=\"morph 1s infinite\"\n          path d=\"M4 12 L12 4 L20 12 Z\"\n", Some("keyframes.d_on_shape")),
        (
            "keyframes morph\n  to d=\"M4 12 L12 2 L20 12 Z\"\n",
            "        path d=\"M4 12 L12 4 L20 12 Z\" fill=\"none\" stroke=#000000 stroke-dasharray=\"2 2\" animation=\"morph 1s infinite\"\n",
            Some("keyframes.d_dashed"),
        ),
        (
            "keyframes morph\n  to d=\"M4 12 L12 2 L20 12 Z\"\n",
            "        path d=\"M4 12 L12 4 L20 12 Z\" fill=\"none\" stroke=\"none\" animation=\"morph 1s infinite\"\n",
            None,
        ),
        // An open path with no paint at rest, and with a fill alone.
        ("keyframes morph\n  to d=\"M2 12 L12 20 L22 12\"\n", "        path d=\"M2 12 L12 4 L22 12\" fill=\"none\" stroke=\"none\" animation=\"morph 1s infinite\"\n", None),
        ("keyframes morph\n  to stroke=#16a34a d=\"M2 12 L12 20 L22 12\"\n", "        path d=\"M2 12 L12 4 L22 12\" fill=#16a34a stroke=\"none\" stroke-width=2 animation=\"morph 1s infinite\"\n", None),
        ("keyframes morph\n  to fill=#16a34a d=\"M2 12 L12 20 L22 12\"\n", "        path d=\"M2 12 L12 4 L22 12\" fill=\"none\" stroke=\"none\" animation=\"morph 1s infinite\"\n", None),
        // A `path` with no `d` of its own, or one that draws no shape,
        // has none of the commands its frames key.
        ("keyframes morph\n  from d=\"M4 12 L12 4 L20 12 Z\"\n  to d=\"M4 12 L12 2 L20 12 Z\"\n", "        path fill=#16a34a animation=\"morph 1s infinite\"\n", Some("keyframes.d_commands")),
        ("keyframes morph\n  from d=\"M4 12 L12 4 L20 12 Z\"\n  to d=\"M4 12 L12 2 L20 12 Z\"\n", "        path d=\"M4 12\" fill=#16a34a animation=\"morph 1s infinite\"\n", Some("keyframes.d_commands")),
        // An arc whose ends meet draws no point; keyed to one whose ends
        // part, it is refused, and keyed only to arcs whose ends meet it
        // keys nothing.
        (
            "keyframes sweep\n  0% d=\"M12 2 A10 10 0 0 1 12 2\"\n  100% d=\"M12 2 A10 10 0 0 1 22 12\"\n",
            "        path d=\"M12 2 A10 10 0 0 1 12 2\" fill=\"none\" stroke=#16a34a stroke-width=2 animation=\"sweep 1s infinite\"\n",
            Some("keyframes.d_commands"),
        ),
        // Two arcs that trade quarters, the same number of points in all,
        // and a subpath whose arc closes up in one `d` and the other's in
        // the other.
        (
            "keyframes swap\n  to d=\"M0 20 A10 10 0 0 1 10 10 L25 20 A10 10 0 1 1 45 20\"\n",
            "        path d=\"M0 20 A10 10 0 1 1 20 20 L25 20 A10 10 0 0 1 35 10\" fill=\"none\" stroke=#16a34a stroke-width=2 animation=\"swap 1s infinite\"\n",
            Some("keyframes.d_commands"),
        ),
        (
            "keyframes swap\n  to d=\"M0 0 A10 10 0 0 1 10 10 M10 10 A10 10 0 0 1 10 10\"\n",
            "        path d=\"M0 0 A10 10 0 0 1 0 0 M10 10 A10 10 0 0 1 20 20\" fill=\"none\" stroke=#16a34a stroke-width=2 animation=\"swap 1s infinite\"\n",
            Some("keyframes.d_commands"),
        ),
        (
            "keyframes sweep\n  0% d=\"M12 2 A10 10 0 0 1 12 2\"\n  100% d=\"M12 4 A10 10 0 0 1 12 4\"\n",
            "        path d=\"M12 2 A10 10 0 0 1 12 2\" fill=\"none\" stroke=#16a34a stroke-width=2 animation=\"sweep 1s infinite\"\n",
            None,
        ),
    ] {
        assert_eq!(compiled(&drawn(block, parts)).err(), id.map(|id| vec![id]), "{block}{parts}");
    }
}

/// A `path` that keys its dashes and its `d` together is refused, as one
/// dashed by `stroke-dasharray` alone is; keying either alone compiles.
///
/// Oracle: a keyed dash is judged against the line the resting `d` draws
/// (`keyframes.dash_not_keyable`), which a keyed `d` changes frame by frame.
#[test]
fn a_keyed_d_is_refused_beside_keyed_dashes() {
    let check = "        path d=\"M5 12 L10 17 L19 7\" fill=\"none\" stroke=#16a34a stroke-width=2 stroke-dasharray=24 animation=\"draw 600ms ease-out\"\n";
    let both = "keyframes draw\n  from stroke-dashoffset=24 d=\"M5 12 L10 17 L19 7\"\n  to stroke-dashoffset=0 d=\"M5 12 L10 18 L19 7\"\n";
    assert_eq!(compiled(&drawn(both, check)).err(), Some(vec!["keyframes.d_dashed"]), "{both}");
    let dashes = "keyframes draw\n  from stroke-dashoffset=24\n  to stroke-dashoffset=0\n";
    assert_eq!(compiled(&drawn(dashes, check)).err(), None, "{dashes}");
    let shape = "keyframes draw\n  from d=\"M5 12 L10 17 L19 7\"\n  to d=\"M5 12 L10 18 L19 7\"\n";
    assert_eq!(compiled(&drawn(shape, &check.replace(" stroke-dasharray=24", ""))).err(), None, "{shape}");
}

/// A `path` dashed by `stroke-dasharray` whose stroke a key brings in is
/// refused like one stroked at rest: its dashes are laid along the path
/// it rests with, whichever key draws them.
///
/// Oracle: SVG draws a dashed stroke wherever a stroke paint and width
/// above 0 meet, whether written or keyed.
#[test]
fn a_keyed_d_is_refused_on_a_dashed_stroke_a_key_brings_in() {
    let dashed = "        path d=\"M4 12 L12 4 L20 12 Z\" fill=\"none\" stroke=\"none\" stroke-width=2 stroke-dasharray=\"2 2\" animation=\"morph 1s infinite\"\n";
    let thin = "        path d=\"M4 12 L12 4 L20 12 Z\" fill=\"none\" stroke=#16a34a stroke-width=0 stroke-dasharray=\"2 2\" animation=\"morph 1s infinite\"\n";
    for (keys, parts) in [("to stroke=#16a34a d=\"M4 12 L12 2 L20 12 Z\"", dashed), ("to stroke-width=2 d=\"M4 12 L12 2 L20 12 Z\"", thin)] {
        let block = format!("keyframes morph\n  {keys}\n");
        assert_eq!(compiled(&drawn(&block, parts)).err(), Some(vec!["keyframes.d_dashed"]), "{block}{parts}");
    }
    // Undashed, the same stroke brought in keys the path's points, the
    // path closed or open.
    for (parts, keyed) in [
        (dashed.replace(" stroke-dasharray=\"2 2\"", ""), "d=\"M4 12 L12 2 L20 12 Z\""),
        ("        path d=\"M4 12 L12 4 L20 12\" fill=\"none\" stroke=\"none\" stroke-width=2 animation=\"morph 1s infinite\"\n".to_owned(), "d=\"M4 12 L12 2 L20 12\""),
    ] {
        let r = Board::of(&scene(&drawn(&format!("keyframes morph\n  to stroke=#16a34a {keyed}\n"), &parts)));
        // A stroke alone may draw an open path's straight runs apart, so
        // the tip is found by its keys, not its place.
        let ys = r.all_keys("motion0", "y");
        assert!(ys.iter().any(|track| keys_near(track, &[(0.0, 4.0), (1000.0, 2.0)])), "the tip rises: {ys:?}: {parts}");
    }
}

/// A block of headings keys `d` on the `path` its heading names: its
/// heading's frames, not the block's own, which a block of headings has
/// none of.
///
/// Oracle: the heading's frames are the ones the `path` plays.
#[test]
fn a_heading_keys_d_on_the_path_it_names() {
    let block = "keyframes morph\n  \"leaf\"\n    0% d=\"M4 20 L12 4 L20 20 Z\"\n    100% d=\"M4 20 L12 2 L20 20 Z\"\n";
    let parts = "        path id=\"leaf\" d=\"M4 20 L12 4 L20 20 Z\" fill=#16a34a animation=\"morph 1s linear infinite\"\n";
    let r = Board::of(&scene(&drawn(block, parts)));
    let ys = r.all_keys("motion0", "y");
    assert_eq!(ys.len(), 3, "a track of each vertex's place: {ys:?}");
    assert!(keys_near(&ys[1], &[(0.0, 4.0), (1000.0, 2.0)]), "the tip rises: {:?}", ys[1]);
}

/// A handle with no length at a frame takes the angle of the nearest frame
/// before it where it has one, and before any, the first after: a curve
/// that bends up and back to a line keeps its handle pointing up
/// throughout.
///
/// Oracle: SVG interpolates a control point by its numbers, so a handle
/// that shrinks into its vertex and grows back moves along one line.
#[test]
fn a_lengthless_handle_takes_the_nearest_angle_before_it() {
    let block = "keyframes bend\n  0% d=\"M10 50 C10 50 90 50 90 50\"\n  50% d=\"M10 50 C10 10 90 10 90 50\"\n  100% d=\"M10 50 C10 50 90 50 90 50\"\n";
    let parts = "        path d=\"M10 50 C10 50 90 50 90 50\" fill=\"none\" stroke=#000000 animation=\"bend 1s linear infinite\"\n";
    let r = Board::of(&scene(&drawn(block, parts)));
    let up = -std::f64::consts::FRAC_PI_2;
    let angles = r.all_keys("motion0", "outRotation");
    assert!(keys_near(&angles[0], &[(0.0, up), (500.0, up), (1000.0, up)]), "up at every frame: {angles:?}");
}

/// A frame's `d` written without quotes is refused at its value, as a
/// part's own is, the refusal covering the value and nothing past it.
#[test]
fn an_unquoted_keyed_d_is_refused_at_its_value() {
    let page = drawn("keyframes morph\n  to d=12\n", "        path d=\"M4 12 L12 4 L20 12 Z\" fill=#000000 animation=\"morph 1s infinite\"\n");
    let files = [("main.pr", MAIN), ("page.pr", page.as_str())];
    let refused = compile_with_scene(&files, "main", &HEADER).err().expect("refused");
    let [refusal] = &refused.refusals[..] else { panic!("one refusal: {:?}", refused.refusals) };
    assert_eq!(refusal.id, "svg.path_data", "{}", refusal.message);
    // `  to d=12`: the value starts at column 8 of line 2.
    assert_eq!((refusal.at.start.line, refusal.at.start.column, refusal.at.end.line, refusal.at.end.column), (2, 8, 2, 10), "{}", refusal.message);
}

/// A page with an `animator`: one layer that idles while `busy` holds,
/// then cheers, running `cheered` each time the cheer starts.
const ANIMATED: &str = "keyframes idle\n  \"pip\"\n    0ms opacity=1\n    400ms opacity=0.8\n\nkeyframes cheer\n  \"pip\"\n    0ms opacity=0.8\n    200ms opacity=0.4\n\ncomponent Page\n  props\n    close: action\n  state busy = true\n  state cheers = 0\n\n  action cheered\n    cheers = cheers + 1\n\n  animator\n    layer pip\n      entry\n        to idle\n      state idle animation=\"idle infinite alternate\"\n        to cheer when=(not busy) duration=150ms\n      state cheer animation=\"cheer\" entered=cheered\n        to idle when=busy exit-time=50%\n\n  view\n    column\n      text \"Pip\" id=\"pip\"\n      button press=close\n        text \"Close\"\n";

/// An `animator`'s layer is a layer of the artboard's machine: a state
/// for each of its states, each playing a timeline of the block's
/// headings, after the entry, any and exit states; a transition for each
/// `to` line, its `duration=` the mix in milliseconds and its
/// `exit-time=` a percent of the state's timeline; a number input for
/// each `when=`, which the transition waits on to equal 1; and a fire
/// record under the state that runs an action, naming the event it fires
/// as it starts.
///
/// Oracle: the engine's records of a state machine (an animation state's
/// `animationId` is its timeline's place; a transition's `duration` is in
/// milliseconds and its `exitTime` a percent while bit 2 of its flags is
/// set; a number condition's `inputId` is its input's place among the
/// machine's inputs; a fire record's `occursValue` 0 is at the state's
/// start, and its `eventId` the event's local id).
#[test]
fn an_animator_is_a_layer_of_states_moves_inputs_and_a_fire_record() {
    let r = Board::of(&scene(ANIMATED));
    let timelines = r.timelines();
    assert!(timelines.ends_with(&["animator.0.s0".to_owned(), "animator.0.s1".to_owned()]), "{timelines:?}");
    let first = timelines.len() - 2;
    assert_eq!(r.number(r.timeline("animator.0.s0"), "loopValue"), Some(2.0), "the idle state ping-pongs");
    assert_eq!(r.keys("animator.0.s1", "opacity"), [(0.0, 0.8), (200.0, 0.4)]);
    let inputs: Vec<String> = r.of_type("StateMachineNumberBase").into_iter().map(|at| if let Some(D::String(name)) = r.get(at, "name") { name.clone() } else { String::new() }).collect();
    let place = |name: &str| inputs.iter().position(|one| one == name).unwrap_or_else(|| panic!("no input {name}: {inputs:?}")) as f64;
    // The entry's move is the first, and waits on nothing.
    let (cheers, rests) = (place("when 1"), place("when 2"));
    let named = |at: usize, name: &str| matches!(r.get(at, "name"), Some(D::String(one)) if one == name);
    let layer = *r.of_type("StateMachineLayerBase").iter().find(|at| named(**at, "pip")).expect("the layer");
    let after = |ty: &str| r.of_type(ty).into_iter().filter(|at| *at > layer).collect::<Vec<usize>>();
    let states: Vec<f64> = after("AnimationStateBase").into_iter().map(|at| r.number(at, "animationId").unwrap_or(0.0)).collect();
    assert_eq!(states, [first as f64, first as f64 + 1.0], "each state plays its own timeline");
    let transitions = after("StateTransitionBase");
    assert_eq!(transitions.len(), 3, "the entry's move and the two states'");
    let durations: Vec<f64> = transitions.iter().map(|at| r.number(*at, "duration").unwrap_or(0.0)).collect();
    assert_eq!(durations, [0.0, 150.0, 0.0]);
    let back = transitions[2];
    assert_eq!(r.number(back, "exitTime"), Some(50.0), "half the cheer");
    assert_eq!(r.number(back, "flags").map(|flags| flags as u32 & 4), Some(4), "at an exit time");
    let conditions: Vec<(f64, f64)> = after("TransitionNumberConditionBase").into_iter().map(|at| (r.number(at, "inputId").unwrap_or(0.0), r.number(at, "value").unwrap_or(0.0))).collect();
    assert_eq!(conditions, [(cheers, 1.0), (rests, 1.0)], "each move waits on its own input holding");
    // The fire record of the cheer, under its state, names the event the
    // state fires as it starts.
    let fires = after("StateMachineFireEventBase");
    let [fire] = fires[..] else { panic!("one fire record: {fires:?}") };
    let cheer = after("AnimationStateBase")[1];
    assert!(fire > cheer && !r.objects[cheer + 1..fire].iter().any(|(ty, _)| ty.ends_with("StateBase")), "the fire record is the cheer's");
    assert_eq!(r.number(fire, "occursValue").unwrap_or(0.0), 0.0, "at the state's start");
    let event = r.number(fire, "eventId").expect("the event it fires") as usize;
    assert_eq!(r.objects[event].0, "EventBase");
    assert_eq!(r.name(event), "entered 0.1", "the event the plan hears the state by");
}

/// A component whose only animator plays nothing: one layer, its entry to
/// one `state` with no `animation=`.
const STILL: &str = "component Page\n  props\n    close: action\n\n  animator\n    layer main\n      entry\n        to idle\n      state idle\n\n  view\n    column\n      text \"Pip\" id=\"pip\"\n      button press=close\n        text \"Close\"\n";

/// A `state` with no `animation=` plays nothing: it is an animation state
/// of the layer playing a timeline of its own that keys nothing and lasts
/// 50ms, so the layer rests in it and each element keeps its look, and the
/// engine steps on to take a move from it.
///
/// Oracle: the engine's records of a state machine (an animation state's
/// `animationId` is its timeline's place; a timeline with no keyed objects
/// writes no value; upstream's `AnimationStateInstance` plays an empty
/// animation for a state with none).
#[test]
fn a_state_with_no_animation_plays_nothing() {
    let r = Board::of(&scene(STILL));
    let timelines = r.timelines();
    assert!(timelines.ends_with(&["animator.0.s0".to_owned()]), "{timelines:?}");
    let still = r.timeline("animator.0.s0");
    assert_eq!(r.number(still, "duration"), Some(50.0), "50 frames of a millisecond");
    assert_eq!(r.number(still, "fps").unwrap_or(1000.0), 1000.0);
    assert!(r.keyed(still).is_empty(), "it keys nothing");
    let named = |at: usize, name: &str| matches!(r.get(at, "name"), Some(D::String(one)) if one == name);
    let layer = *r.of_type("StateMachineLayerBase").iter().find(|at| named(**at, "main")).expect("the layer");
    let after = |ty: &str| r.of_type(ty).into_iter().filter(|at| *at > layer).collect::<Vec<usize>>();
    let states: Vec<f64> = after("AnimationStateBase").into_iter().map(|at| r.number(at, "animationId").unwrap_or(0.0)).collect();
    assert_eq!(states, [(timelines.len() - 1) as f64], "it plays that timeline");
    assert_eq!(after("StateTransitionBase").len(), 1, "the entry's move to it");
}

/// Beside a state that plays nothing, a state that plays a block is
/// written as it is with no such state: its own timeline, its moves and
/// its fire record.
#[test]
fn a_state_beside_one_that_plays_nothing_plays_as_before() {
    let beside = ANIMATED.replace(
        "        to idle when=busy exit-time=50%\n",
        "        to idle when=busy exit-time=50%\n        to rest when=busy\n      state rest\n        to idle when=(not busy)\n",
    );
    let r = Board::of(&scene(&beside));
    let timelines = r.timelines();
    assert!(timelines.ends_with(&["animator.0.s0".to_owned(), "animator.0.s1".to_owned(), "animator.0.s2".to_owned()]), "{timelines:?}");
    let first = timelines.len() - 3;
    assert_eq!(r.number(r.timeline("animator.0.s0"), "loopValue"), Some(2.0));
    assert_eq!(r.keys("animator.0.s1", "opacity"), [(0.0, 0.8), (200.0, 0.4)]);
    assert!(r.keyed(r.timeline("animator.0.s2")).is_empty(), "rest's timeline keys nothing");
    let layer = *r.of_type("StateMachineLayerBase").iter().find(|at| matches!(r.get(**at, "name"), Some(D::String(one)) if one == "pip")).expect("the layer");
    let after = |ty: &str| r.of_type(ty).into_iter().filter(|at| *at > layer).collect::<Vec<usize>>();
    let states: Vec<f64> = after("AnimationStateBase").into_iter().map(|at| r.number(at, "animationId").unwrap_or(0.0)).collect();
    assert_eq!(states, [first as f64, first as f64 + 1.0, first as f64 + 2.0], "each state plays its own timeline, rest one of nothing");
    let transitions = after("StateTransitionBase");
    assert_eq!(transitions.len(), 5, "the entry's move, idle's, cheer's two, and rest's");
    assert_eq!(after("StateMachineFireEventBase").len(), 1, "the cheer still fires as it starts");
    // A move from the state that plays nothing is written as from any
    // state: only cheer's own `exit-time=` waits.
    let waits: Vec<bool> = transitions.iter().map(|at| r.number(*at, "flags").is_some_and(|flags| flags as u32 & 4 == 4)).collect();
    assert_eq!(waits, [false, false, true, false, false]);
}

/// `exit-time=` waits through the animation of the state a move leaves:
/// beneath a state that plays nothing the engine would move at once, so it
/// is refused there, as beneath `entry` or `any`.
#[test]
fn an_exit_time_beneath_a_state_that_plays_nothing_is_refused() {
    let waiting = STILL.replace("      state idle\n", "      state idle\n        to idle exit-time=50%\n");
    let found = refusals(&waiting);
    assert_eq!(found.iter().map(|(id, _)| *id).collect::<Vec<_>>(), ["animator.setting"], "{found:?}");
    assert!(found[0].1.contains("`state idle` plays none"), "{found:?}");
    assert!(refusals(&STILL.replace("      state idle\n", "      state idle\n        to idle when=true\n")).is_empty(), "a move with no exit time is kept");
}

/// What an animator still may not be, with a state that plays nothing
/// legal: one with no layer, a layer with no entry or whose entry moves to
/// no state, a move to a state the layer does not have, and a state naming
/// a block that does not exist or that an element already plays.
#[test]
fn an_animator_that_plays_nothing_is_still_refused_where_it_is_wrong() {
    let cases: [(&str, &str, &str); 6] = [
        ("    layer main\n      entry\n        to idle\n      state idle\n", "", "syntax.nothing_beneath"),
        ("      entry\n        to idle\n      state idle\n", "      state idle\n", "animator.no_entry"),
        ("        to idle\n", "", "animator.no_entry"),
        ("        to idle\n", "        to gone\n", "animator.state_unknown"),
        ("      state idle\n", "      state idle animation=\"missing\"\n", "animation.unknown"),
        ("      state idle\n", "      state idle animation=\"rest 1s\"\n", "animation.two_drivers"),
    ];
    for (from, to, id) in cases {
        let page = STILL.replace(from, to);
        let page = if id == "animation.two_drivers" {
            format!("keyframes rest\n  \"pip\"\n    0% opacity=1\n    100% opacity=0.5\n\n{}", page.replace("    column\n", "    column animation=\"rest 1s\"\n"))
        } else {
            page
        };
        let found = refusals(&page);
        assert!(found.iter().any(|(one, _)| *one == id), "{id}: {found:?}\n{page}");
    }
}

/// A state that plays once and keys a property worked out as the view
/// runs: an element's own animation would put that value back as it ends,
/// which is refused, but a state holds its last frame until its layer
/// moves on, so it compiles and keys only its block's frames.
#[test]
fn a_state_that_plays_once_holds_its_last_frame_of_a_worked_out_value() {
    let worked = ANIMATED.replace("text \"Pip\" id=\"pip\"", "text \"Pip\" id=\"pip\" opacity=(busy ? 1 : 0.6)");
    let r = Board::of(&scene(&worked));
    assert_eq!(r.keys("animator.0.s1", "opacity"), [(0.0, 0.8), (200.0, 0.4)], "the cheer ends on its last frame, with nothing put back");
    assert_eq!(r.number(r.timeline("animator.0.s1"), "loopValue").unwrap_or(0.0), 0.0, "and plays once");
}

/// A state plays its block as an element's `animation=` does: at the
/// block's frame rate, its duration its speed and its `quantize` kept: a
/// 12-a-second block of 400ms played over 800ms is half as fast.
#[test]
fn a_state_plays_its_block_at_its_frame_rate_speed_and_quantize() {
    let stepped = ANIMATED
        .replace("keyframes idle\n", "keyframes idle fps=12 quantize=true\n")
        .replace("animation=\"idle infinite alternate\"", "animation=\"idle 800ms infinite alternate\"");
    let r = Board::of(&scene(&stepped));
    let timeline = r.timeline("animator.0.s0");
    assert_eq!(r.number(timeline, "fps"), Some(12.0));
    assert_eq!(r.number(timeline, "quantize"), Some(1.0));
    let duration = r.number(timeline, "duration").expect("a duration");
    let speed = r.number(timeline, "speed").expect("a speed");
    assert!((duration / 12.0 * 1000.0 / speed - 800.0).abs() < 1.0, "one play lasts 800ms: {duration} frames at speed {speed}");
    assert_eq!(r.number(r.timeline("animator.0.s1"), "fps").unwrap_or(1000.0), 1000.0, "a block with no fps= keeps a frame a millisecond");
}

/// `exit-time=` waits through the animation of the state a move leaves:
/// beneath `entry` or `any`, which play none, the engine would move at
/// once, so it is refused there, and kept beneath a state.
#[test]
fn an_exit_time_beneath_entry_or_any_is_refused() {
    for (from, to) in [("      entry\n        to idle\n", "      entry\n        to idle exit-time=50%\n"), ("      entry\n        to idle\n", "      entry\n        to idle\n      any\n        to cheer when=(not busy) exit-time=100%\n")] {
        let found = refusals(&ANIMATED.replace(from, to));
        assert_eq!(found.iter().map(|(id, _)| *id).collect::<Vec<_>>(), ["animator.setting"], "{found:?}");
        assert!(found[0].1.contains("plays none"), "{found:?}");
    }
    assert!(refusals(ANIMATED).is_empty(), "beneath a state it is kept");
}

/// A move's `exit-time=` is worked out in the playback of the state it
/// leaves: the engine counts a state's time in its timeline's time, so a
/// time on a state whose block plays at a speed other than 1 is scaled by
/// it, and a percent past `100%` is kept, counting across plays.
#[test]
fn an_exit_time_is_worked_out_in_the_state_it_leaves() {
    let fast = ANIMATED
        .replace("keyframes cheer\n", "keyframes cheer fps=12\n")
        .replace("animation=\"cheer\"", "animation=\"cheer 400ms\"")
        .replace("exit-time=50%", "exit-time=300ms");
    let r = Board::of(&scene(&fast));
    let speed = r.number(r.timeline("animator.0.s1"), "speed").expect("the cheer plays at a speed");
    let layer = *r.of_type("StateMachineLayerBase").iter().find(|at| matches!(r.get(**at, "name"), Some(D::String(one)) if one == "pip")).expect("the layer");
    let back = r.of_type("StateTransitionBase").into_iter().filter(|at| *at > layer).nth(2).expect("the cheer's move");
    let exit = r.number(back, "exitTime").expect("an exit time");
    assert!((exit - 300.0 * speed).abs() <= 1.0, "300ms of real time is {exit}ms of the cheer's timeline at speed {speed}");
    let twice = ANIMATED.replace("exit-time=50%", "exit-time=250%");
    let r = Board::of(&scene(&twice));
    let back = r.of_type("StateTransitionBase").into_iter().filter(|at| *at > layer).nth(2).expect("the cheer's move");
    assert_eq!(r.number(back, "exitTime"), Some(250.0), "two and a half plays");
}

/// A move's `duration=` or `exit-time=` past the last frame a scene
/// writes is held there, as an `animation=` duration is: it compiles,
/// neither refused nor a fault.
#[test]
fn a_moves_time_past_the_last_frame_is_held_there() {
    let long = ANIMATED.replace("duration=150ms", "duration=5000000s").replace("exit-time=50%", "exit-time=5000000s");
    let r = Board::of(&scene(&long));
    let layer = *r.of_type("StateMachineLayerBase").iter().find(|at| matches!(r.get(**at, "name"), Some(D::String(one)) if one == "pip")).expect("the layer");
    let transitions: Vec<usize> = r.of_type("StateTransitionBase").into_iter().filter(|at| *at > layer).collect();
    let last = 4_294_967_040.0;
    assert_eq!(r.number(transitions[1], "duration"), Some(last), "the mix held at the last frame");
    let exit = r.number(transitions[2], "exitTime").expect("an exit time");
    assert!((exit - last).abs() < 1000.0, "the exit time held there too: {exit}");
}

/// A scroll-followed animation writes one `AnimationFollow` record attached
/// to the artboard (`parentId = 0`), naming its `LinearAnimation` index, the
/// `ScrollConstraint` local id of its `scroll`, its axis (`y`/`block` = 0,
/// `x`/`inline` = 1), its range unit (`0` points, `1` fraction) and its
/// endpoints, with no state machine layer for the followed animation.
///
/// Oracle: `AnimationFollow` (type 60006, `defs/nuxie/animation_follow.json`:
/// `animationId`, `sourceId`, `axis` 0=y/1=x, `rangeUnit` 0=points/1=fraction,
/// `rangeStart`, `rangeEnd`) and CSS Scroll-Driven Animations (`scroll-timeline`
/// defaults to `block`; `animation-range` defaults to `normal` = 0%..100%;
/// duration in `animation=` is ignored).
#[test]
fn scroll_timeline_writes_animation_follow_record_with_source_axis_unit_and_range() {
    let make_page = |anim: &str, range: &str, scroll_tl: &str| {
        format!(
            "keyframes shrink\n  0% padding-top=40 padding-bottom=40\n  100% padding-top=12 padding-bottom=12\n\ncomponent Page\n  props\n    close: action\n  view\n    column height=\"100%\"\n      box id=\"header\" animation=\"{anim}\" animation-timeline=\"--plans\" {range}\n        text \"Choose a plan\"\n      scroll flex=1 scroll-timeline=\"{scroll_tl}\"\n        column\n          text \"Annual\"\n          button press=close\n            text \"Close\"\n"
        )
    };

    // 1. Points range (`"0 160"`), explicit `y` axis, duration omitted.
    let r = Board::of(&scene(&make_page("shrink linear", "animation-range=\"0 160\"", "--plans y")));
    let follows = r.of_type("AnimationFollowBase");
    assert_eq!(follows.len(), 1, "one AnimationFollow record");
    let follow = follows[0];
    let constraints = r.of_type("ScrollConstraintBase");
    assert_eq!(constraints.len(), 1, "one ScrollConstraint");
    assert_eq!(r.number(follow, "parentId"), Some(0.0), "attached to artboard");
    assert_eq!(r.number(follow, "animationId"), Some(0.0), "first LinearAnimation");
    assert_eq!(r.number(follow, "sourceId"), Some(constraints[0] as f64), "points to the scroll's ScrollConstraint");
    assert_eq!(r.number(follow, "axis"), Some(0.0), "y -> 0");
    assert_eq!(r.number(follow, "rangeUnit"), Some(0.0), "points -> 0");
    assert_eq!(r.number(follow, "rangeStart"), Some(0.0));
    assert_eq!(r.number(follow, "rangeEnd"), Some(160.0));
    assert_eq!(r.timelines(), ["motion0"], "no restoring timeline for a followed animation");
    assert!(r.of_type("AnimationStateBase").is_empty(), "no state machine animation state for a followed animation");
    assert_eq!(r.of_type("StateMachineLayerBase").len(), 0, "no motion layer for a followed animation");

    // 2. Percent range (`"0% 50%"`), `px` points, `block`/`y`/omitted axis, `normal` and omitted range, reversed range, duration ignored.
    let cases = [
        ("shrink 2s linear", "animation-range=\"0% 50%\"", "--plans", 0.0, 1.0, 0.0, 0.5),
        ("shrink linear", "animation-range=\"normal\"", "--plans block", 0.0, 1.0, 0.0, 1.0),
        ("shrink linear", "", "--plans", 0.0, 1.0, 0.0, 1.0),
        ("shrink 500ms linear", "animation-range=\"20px 180px\"", "--plans y", 0.0, 0.0, 20.0, 180.0),
        ("shrink linear", "animation-range=\"160 0\"", "--plans y", 0.0, 0.0, 160.0, 0.0),
        ("shrink linear", "animation-range=\"normal 50%\"", "--plans y", 0.0, 1.0, 0.0, 0.5),
        ("shrink linear", "animation-range=\"25% normal\"", "--plans y", 0.0, 1.0, 0.25, 1.0),
    ];
    for (anim, range, scroll_tl, axis, unit, start, end) in cases {
        let r = Board::of(&scene(&make_page(anim, range, scroll_tl)));
        let follows = r.of_type("AnimationFollowBase");
        assert_eq!(follows.len(), 1, "{anim} {range} {scroll_tl}");
        let follow = follows[0];
        assert_eq!(r.number(follow, "axis"), Some(axis), "{scroll_tl}");
        assert_eq!(r.number(follow, "rangeUnit"), Some(unit), "{range}");
        assert_eq!(r.number(follow, "rangeStart").map(round), Some(start), "{range}");
        assert_eq!(r.number(follow, "rangeEnd").map(round), Some(end), "{range}");
    }

    // 3. Overflow values past `f32`'s limit are held, never refused.
    let r = Board::of(&scene(&make_page("shrink linear", "animation-range=\"0 99999999999999999999999999999999999999999\"", "--plans y")));
    let follow = r.of_type("AnimationFollowBase")[0];
    assert_eq!(r.number(follow, "rangeStart"), Some(0.0));
    assert_eq!(r.number(follow, "rangeEnd"), Some(f64::from(f32::MAX)));

    // 4. When a time-based animation sits before a followed animation, `animationId`
    //    names the followed timeline's actual index in `artboard.animations`.
    let both = "keyframes pulse\n  50% opacity=0.4\n\nkeyframes shrink\n  0% padding-top=40\n  100% padding-top=12\n\ncomponent Page\n  props\n    close: action\n  view\n    column height=\"100%\"\n      text \"Live\" animation=\"pulse 1s infinite\"\n      box id=\"header\" animation=\"shrink linear\" animation-timeline=\"--plans\" animation-range=\"0 120\"\n        text \"Choose a plan\"\n      scroll flex=1 scroll-timeline=\"--plans y\"\n        column\n          text \"Annual\"\n          button press=close\n            text \"Close\"\n";
    let r = Board::of(&scene(both));
    let follow = r.of_type("AnimationFollowBase")[0];
    let anim_id = r.number(follow, "animationId").expect("animationId") as usize;
    let timelines = r.timelines();
    assert_eq!(timelines.get(anim_id).map(String::as_str), Some("motion1"), "animationId points to motion1 among {timelines:?}");
    assert_eq!(r.of_type("AnimationStateBase").len(), 1, "only the time-based animation gets an animation state");
    assert_eq!(r.of_type("StateMachineLayerBase").len(), 1, "only the one time-based animation's layer");

    // 5. A follower outside an `if` arm may follow a `scroll` inside it, and a
    //    follower inside an `if` arm may follow a `scroll` outside it.
    //    With `Scroll` and `Animation` lifted, the `if show` arm takes `ArmRoute::Created`
    //    and both followers emit command-route `follows` bound to the arm's created `ScrollConstraintBase`.
    let across_if = "keyframes shrink\n  0% padding-top=40\n  100% padding-top=12\n\ncomponent Page\n  props\n    close: action\n  state show = true\n  view\n    column height=\"100%\"\n      box id=\"header\" animation=\"shrink linear\" animation-timeline=\"--plans\" animation-range=\"0 120\"\n        text \"Choose a plan\"\n      if show\n        scroll flex=1 scroll-timeline=\"--plans y\"\n          column\n            box animation=\"shrink linear\" animation-timeline=\"--plans\" animation-range=\"0% 100%\"\n              text \"Annual\"\n            button press=close\n              text \"Close\"\n";
    let files = [("main.pr", MAIN), ("page.pr", across_if)];
    let (plan, _, _) = compile_with_scene(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let t = plan.tables();
    assert_eq!(t.follows.len(), 2, "both followers emit command-route follows");
    let scroll_source = t.follows[0].source;
    assert!(matches!(scroll_source, primer_plan::FollowRef::Made { .. }), "created scroll is a made follow source: {scroll_source:?}");
    assert_eq!(t.follows[1].source, scroll_source, "both followers reference the same created ScrollConstraint");
    assert_eq!(
        t.element_objects.iter().filter(|obj| type_symbol_for_key(obj.kind).as_deref() == Some("ScrollConstraintBase")).count(),
        1,
        "one command-made ScrollConstraintBase emitted for the scroll in the if arm"
    );
}

/// Refusals for `scroll-timeline`, `animation-timeline` and `animation-range`.
#[test]
fn scroll_timeline_refusals() {
    let cases = [
        (
            "component Page\n  props\n    close: action\n  view\n    column height=\"100%\" scroll-timeline=\"--plans y\"\n      button press=close\n        text \"Close\"\n",
            "scroll-timeline.not_scroll",
        ),
        (
            "component Page\n  props\n    close: action\n  view\n    column height=\"100%\"\n      scroll flex=1 scroll-timeline=\"plans y\"\n        button press=close\n          text \"Close\"\n",
            "scroll-timeline.value",
        ),
        (
            "component Page\n  props\n    close: action\n  view\n    column height=\"100%\"\n      scroll flex=1 scroll-timeline=\"--plans z\"\n        button press=close\n          text \"Close\"\n",
            "scroll-timeline.value",
        ),
        (
            "component Page\n  props\n    close: action\n  view\n    column height=\"100%\"\n      scroll flex=1 scroll-timeline=\"--plans x\"\n        button press=close\n          text \"Close\"\n",
            "scroll-timeline.value",
        ),
        (
            "component Page\n  props\n    close: action\n  view\n    column height=\"100%\"\n      scroll flex=1 scroll-timeline=\"--plans inline\"\n        button press=close\n          text \"Close\"\n",
            "scroll-timeline.value",
        ),
        (
            "component Page\n  props\n    close: action\n  view\n    column height=\"100%\"\n      scroll height=100 scroll-timeline=\"--plans y\"\n        text \"A\"\n      scroll flex=1 scroll-timeline=\"--plans y\"\n        button press=close\n          text \"Close\"\n",
            "scroll-timeline.value",
        ),
        (
            "keyframes shrink\n  0% padding-top=40\n  100% padding-top=12\ncomponent Page\n  props\n    close: action\n  view\n    column height=\"100%\"\n      box animation=\"shrink linear\" animation-timeline=\"--missing\"\n        text \"Header\"\n      scroll flex=1 scroll-timeline=\"--plans y\"\n        button press=close\n          text \"Close\"\n",
            "animation-timeline.unknown",
        ),
        (
            "component Page\n  props\n    close: action\n  view\n    column height=\"100%\"\n      box animation-timeline=\"--plans\"\n        text \"Header\"\n      scroll flex=1 scroll-timeline=\"--plans y\"\n        button press=close\n          text \"Close\"\n",
            "animation-timeline.no_animation",
        ),
        (
            "keyframes shrink\n  0% padding-top=40\n  100% padding-top=12\ncomponent Page\n  props\n    close: action\n  view\n    column height=\"100%\"\n      box animation=\"shrink linear infinite\" animation-timeline=\"--plans\"\n        text \"Header\"\n      scroll flex=1 scroll-timeline=\"--plans y\"\n        button press=close\n          text \"Close\"\n",
            "animation-timeline.with_infinite",
        ),
        (
            "keyframes shrink\n  0% padding-top=40\n  100% padding-top=12\ncomponent Page\n  props\n    close: action\n  view\n    column height=\"100%\"\n      box animation=\"shrink linear alternate\" animation-timeline=\"--plans\"\n        text \"Header\"\n      scroll flex=1 scroll-timeline=\"--plans y\"\n        button press=close\n          text \"Close\"\n",
            "animation-timeline.with_infinite",
        ),
        (
            "keyframes shrink\n  0% padding-top=40\n  100% padding-top=12\ncomponent Page\n  props\n    close: action\n  view\n    column height=\"100%\"\n      box animation=\"shrink linear\" animation-timeline=\"--plans\" animationend=close\n        text \"Header\"\n      scroll flex=1 scroll-timeline=\"--plans y\"\n        button press=close\n          text \"Close\"\n",
            "animation-timeline.with_infinite",
        ),
        (
            "keyframes shrink\n  0% padding-top=40\n  100% padding-top=12\ncomponent Page\n  props\n    close: action\n  view\n    column height=\"100%\"\n      box animation=\"shrink 1s 200ms linear\" animation-timeline=\"--plans\"\n        text \"Header\"\n      scroll flex=1 scroll-timeline=\"--plans y\"\n        button press=close\n          text \"Close\"\n",
            "animation-timeline.delay",
        ),
        (
            "keyframes shrink\n  0% padding-top=40\n  100% padding-top=12\ncomponent Page\n  props\n    close: action\n  view\n    column height=\"100%\"\n      box animation=\"shrink linear\" animation-timeline=\"--plans\" animation-range=\"120 120\"\n        text \"Header\"\n      scroll flex=1 scroll-timeline=\"--plans y\"\n        button press=close\n          text \"Close\"\n",
            "animation-range.value",
        ),
        (
            "keyframes shrink\n  0% padding-top=40\n  100% padding-top=12\ncomponent Page\n  props\n    close: action\n  view\n    column height=\"100%\"\n      box animation=\"shrink linear\" animation-timeline=\"--plans\" animation-range=\"0 50%\"\n        text \"Header\"\n      scroll flex=1 scroll-timeline=\"--plans y\"\n        button press=close\n          text \"Close\"\n",
            "animation-range.value",
        ),
        (
            "keyframes shrink\n  0% padding-top=40\n  100% padding-top=12\ncomponent Page\n  props\n    close: action\n  view\n    column height=\"100%\"\n      box animation=\"shrink 1s linear\" animation-range=\"0 120\"\n        text \"Header\"\n      scroll flex=1 scroll-timeline=\"--plans y\"\n        button press=close\n          text \"Close\"\n",
            "animation-range.value",
        ),
        (
            "keyframes shrink\n  0% padding-top=40\n  50% padding-top=26 cue=\"halfway\"\n  100% padding-top=12\ncomponent Page\n  props\n    close: action\n  view\n    column height=\"100%\"\n      box animation=\"shrink linear\" animation-timeline=\"--plans\" animationcue=close\n        text \"Header\"\n      scroll flex=1 scroll-timeline=\"--plans y\"\n        button press=close\n          text \"Close\"\n",
            "animationcue.with_timeline",
        ),
        (
            "keyframes shrink\n  0% padding-top=40\n  100% padding-top=12\ncomponent Page\n  props\n    close: action\n  view\n    column height=\"100%\"\n      box animation=\"shrink linear\" animation-timeline=\"--plans\" animation-range=\"-99999999999999999999999999999999999999999 99999999999999999999999999999999999999999\"\n        text \"Header\"\n      scroll flex=1 scroll-timeline=\"--plans y\"\n        button press=close\n          text \"Close\"\n",
            "animation-range.value",
        ),
    ];
    for (page_src, expected) in cases {
        let got = compiled(page_src).expect_err(page_src);
        assert_eq!(got, [expected], "{page_src}");
    }

    // A followed percent block ignores even a very short written duration
    // (such as `1ms`) so intermediate keys never collapse onto one frame.
    let short_written = "\
keyframes pulse
  0% opacity=1
  50% opacity=0.2
  100% opacity=1
component Page
  props
    close: action
  view
    column height=\"100%\"
      box animation=\"pulse 1ms linear\" animation-timeline=\"--plans\"
        text \"Header\"
      scroll flex=1 scroll-timeline=\"--plans y\"
        button press=close
          text \"Close\"
";
    let r = Board::of(&scene(short_written));
    assert_eq!(
        r.keys("motion0", "opacity"),
        [(0.0, 1.0), (500.0, 0.2), (1000.0, 1.0)],
        "followed percent block uses a fixed 1000-frame timeline even with 1ms written"
    );

    // A followed timed block whose only frame is at `0ms` suggests adding a
    // later frame rather than writing a duration that is ignored.
    let zero_timed = "\
keyframes flat
  0ms opacity=0.4
component Page
  props
    close: action
  view
    column height=\"100%\"
      box animation=\"flat linear\" animation-timeline=\"--plans\"
        text \"Header\"
      scroll flex=1 scroll-timeline=\"--plans y\"
        button press=close
          text \"Close\"
";
    let files = [("main.pr", MAIN), ("page.pr", zero_timed)];
    let err = compile_with_scene(&files, "main", &HEADER).expect_err("0ms-only followed block is refused");
    assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["animation.duration"]);
    let rendered = err.text(&files);
    assert!(rendered.contains("Add a later frame to `flat`"), "fix names adding a later frame:\n{rendered}");
}

/// Each corner radius longhand is keyable on its own in `keyframes`, in points
/// or as a percent: keying `border-top-left-radius` and `border-bottom-right-radius`
/// keys only those two corner properties (and leaves the other two corners alone),
/// and the box's `LayoutComponentStyleBase` unlinks corners so animating TL
/// never pulls the other three corners along.
#[test]
fn each_corner_radius_is_keyable_on_its_own() {
    let page = "\
keyframes morph
  0ms border-top-left-radius=0 border-bottom-right-radius=\"0%\"
  400ms border-top-left-radius=24 border-bottom-right-radius=\"50%\"

component Page
  props
    close: action

  view
    column
      box id=\"card\" width=120 height=80 background-color=#2f7d63 animation=\"morph\"
      button press=close
        text \"Close\"
";
    let r = Board::of(&scene(page));
    let keyed = r.keyed(r.timeline("motion0"));
    let names: Vec<&str> = keyed.iter().map(|one| one.property.as_str()).collect();
    assert!(names.contains(&"cornerRadiusTL"), "keys TL points: {names:?}");
    assert!(names.contains(&"radiusBottomRightPercent"), "keys BR percent: {names:?}");
    assert!(!names.contains(&"cornerRadiusTR") && !names.contains(&"cornerRadiusBL"), "leaves unkeyed corners alone: {names:?}");
    assert_eq!(r.keys("motion0", "cornerRadiusTL"), [(0.0, 0.0), (400.0, 24.0)]);
    assert_eq!(r.keys("motion0", "radiusBottomRightPercent"), [(0.0, 0.0), (400.0, 50.0)]);
    assert_eq!(r.keys("motion0.rest", "cornerRadiusTL"), [(0.0, 0.0)]);
    assert_eq!(r.keys("motion0.rest", "radiusBottomRightPercent"), [(0.0, 0.0)]);
    // Even with no static `border-radius`, the box's style unlinks corners so
    // keying TL never pulls the other three corners along.
    assert!(r.of_type("LayoutComponentStyleBase").iter().any(|at| r.get(*at, "linkCornerRadius") == Some(&D::Bool(false))));
}

/// Keying `border-radius` shorthand in `keyframes` expands onto all four
/// corner longhands (1-value and 1-to-4 value forms), and when a frame keys
/// both the shorthand and a corner longhand the later one wins per corner.
#[test]
fn border_radius_shorthand_is_keyable_and_cascades_with_corners() {
    let page = "\
keyframes pill
  0% border-radius=4
  100% border-radius=24

keyframes cascade
  0% border-radius=\"4 8 12 16\" border-top-left-radius=30
  50% border-bottom-right-radius=40 border-radius=10
  100% border-radius=20

component Page
  props
    close: action

  view
    column
      box id=\"pill\" width=120 height=80 background-color=#2f7d63 animation=\"pill 400ms linear\"
      box id=\"cascade\" width=120 height=80 background-color=#2f7d63 animation=\"cascade 400ms linear\"
      button press=close
        text \"Close\"
";
    let r = Board::of(&scene(page));
    for corner in ["cornerRadiusTL", "cornerRadiusTR", "cornerRadiusBR", "cornerRadiusBL"] {
        assert_eq!(r.keys("motion0", corner), [(0.0, 4.0), (400.0, 24.0)], "uniform shorthand keys {corner}");
    }
    assert_eq!(r.keys("motion1", "cornerRadiusTL"), [(0.0, 30.0), (200.0, 10.0), (400.0, 20.0)], "later corner overrides shorthand");
    assert_eq!(r.keys("motion1", "cornerRadiusTR"), [(0.0, 8.0), (200.0, 10.0), (400.0, 20.0)], "shorthand second corner");
    assert_eq!(r.keys("motion1", "cornerRadiusBR"), [(0.0, 12.0), (200.0, 10.0), (400.0, 20.0)], "later shorthand overrides earlier corner");
    assert_eq!(r.keys("motion1", "cornerRadiusBL"), [(0.0, 16.0), (200.0, 10.0), (400.0, 20.0)], "shorthand fourth corner");
}

/// An `animator` state whose block keys `visibility` or ranges a heading with
/// `from=`/`to=` attaches its visibility tracks to that state's timeline
/// (never faulting looking for an ordinary player) with discrete hold keys,
/// and two states of the same layer may both key `visibility` on one element.
#[test]
fn an_animator_state_block_supports_visibility_keys_and_ranged_headings() {
    let page = "\
keyframes blink
  \"badge\"
    0ms visibility=\"hidden\"
    200ms visibility=\"visible\"
    400ms visibility=\"hidden\"

keyframes window
  \"card\"
    0ms opacity=1
    1000ms opacity=1
  \"badge\" from=300ms to=700ms

component Page
  props
    close: action
  state active = false

  animator
    layer pip
      entry
        to first
      state first animation=\"blink\"
        to second when=active
      state second animation=\"window\"
        to first when=(not active)

  view
    column id=\"card\"
      text \"Badge\" id=\"badge\"
      button press=close
        text \"Close\"
";
    let r = Board::of(&scene(page));
    assert_eq!(
        r.keys("animator.0.s0", "visibility"),
        [(0.0, 1.0), (200.0, 0.0), (400.0, 1.0)],
        "visibility keys land on state 0's timeline (1 = hidden, 0 = visible)"
    );
    assert_eq!(
        r.keys("animator.0.s1", "visibility"),
        [(0.0, 1.0), (300.0, 0.0), (700.0, 1.0)],
        "ranged heading visibility keys land on state 1's timeline"
    );
}

/// UNIV-8094 Finding 1: a heading's `from=` and `to=` accept decimal times
/// (`0.4s`, `1.2s`, `400.5ms`) and decimal percents (`12.5%`, `87.5%`), matching
/// the frame grammar, in both own/joined blocks and animator states.
#[test]
fn heading_range_accepts_decimal_times_and_refuses_bad_ranges() {
    let page = "\
keyframes arrive
  \"card\"
    0s opacity=0
    0.4s opacity=0.5
    1.2s opacity=1
  \"hint\" from=0.4s to=1.2s
    0.4s opacity=0
    1.2s opacity=1

component Page
  props
    close: action

  view
    column id=\"card\" animation=\"arrive\"
      text \"Hint\" id=\"hint\"
      button press=close
        text \"Close\"
";
    let r = Board::of(&scene(page));
    assert_eq!(r.keys("motion0", "visibility"), [(0.0, 1.0), (400.0, 0.0), (1200.0, 1.0)]);

    // Decimal milliseconds and animator state placement also compile and emit.
    let anim = "\
keyframes arrive
  \"card\"
    0s opacity=1
    1.2s opacity=1
  \"hint\" from=400.5ms to=1.2s

component Page
  props
    close: action

  animator
    layer pip
      entry
        to on
      state on animation=\"arrive\"

  view
    column id=\"card\"
      text \"Hint\" id=\"hint\"
      button press=close
        text \"Close\"
";
    let r = Board::of(&scene(anim));
    assert_eq!(r.keys("animator.0.s0", "visibility"), [(0.0, 1.0), (401.0, 0.0), (1200.0, 1.0)]);

    // Decimal percents in a percent block compile.
    let pct = "\
keyframes arrive
  \"card\"
    0% opacity=0
    100% opacity=1
  \"hint\" from=12.5% to=87.5%

component Page
  props
    close: action

  view
    column id=\"card\" animation=\"arrive 1000ms\"
      text \"Hint\" id=\"hint\"
      button press=close
        text \"Close\"
";
    let r = Board::of(&scene(pct));
    assert_eq!(r.keys("motion0", "visibility"), [(0.0, 1.0), (125.0, 0.0), (875.0, 1.0)]);

    // Refusals for out-of-range, backwards, unit-mismatched and quoted ranges.
    for bad in [
        "from=0.4s to=1.5s",
        "from=1.2s to=0.4s",
        "from=\"0.4s\" to=1.2s",
        "from=40% to=1.2s",
    ] {
        let broken = page.replace("from=0.4s to=1.2s", bad);
        assert_eq!(compiled(&broken).err(), Some(vec!["keyframes.range"]), "{bad}");
    }
    let past_pct = pct.replace("from=12.5% to=87.5%", "from=12.5% to=120%");
    assert_eq!(compiled(&past_pct).err(), Some(vec!["keyframes.range"]));
}

/// UNIV-8095 Findings 2 & 3: a cue right on a nonzero `work-start=` on an
/// `infinite` loop (double-fire on wrap) and a cue within a frame of the start
/// on `infinite alternate` (skipped on turnaround) are refused; valid placements
/// still compile.
#[test]
fn cue_refuses_loop_work_start_boundary_and_alternate_start() {
    let at_start = CUES
        .replace("keyframes drop\n", "keyframes drop work-start=200ms work-end=750ms\n")
        .replace("  450ms translate=\"0 0\" cue=\"landed\"\n", "  200ms translate=\"0 0\" cue=\"landed\"\n")
        .replace("drop 750ms", "drop 750ms infinite");
    assert_eq!(compiled(&at_start).err(), Some(vec!["keyframes.cue_past_end"]));

    // One frame later on `infinite` with nonzero `work-start=` compiles.
    let later = at_start.replace("200ms translate=\"0 0\" cue=\"landed\"", "201ms translate=\"0 0\" cue=\"landed\"");
    assert_eq!(compiled(&later).err(), None);

    // One-shot at `work-start=` never wraps and compiles.
    let oneshot = at_start.replace("drop 750ms infinite", "drop 750ms");
    assert_eq!(compiled(&oneshot).err(), None);

    // `infinite alternate` refuses a cue at or within a frame of the start.
    let alt_zero = CUES
        .replace("  0ms translate=\"0 -120\"\n", "  0ms translate=\"0 -120\" cue=\"landed\"\n")
        .replace("  450ms translate=\"0 0\" cue=\"landed\"\n", "  450ms translate=\"0 0\"\n")
        .replace("drop 750ms", "drop 750ms infinite alternate");
    assert_eq!(compiled(&alt_zero).err(), Some(vec!["keyframes.cue_past_end"]));

    let alt_work_start = at_start.replace("drop 750ms infinite", "drop 750ms infinite alternate");
    assert_eq!(compiled(&alt_work_start).err(), Some(vec!["keyframes.cue_past_end"]));

    // Away from the start on `infinite alternate` compiles.
    let alt_mid = CUES.replace("drop 750ms", "drop 750ms infinite alternate");
    assert_eq!(compiled(&alt_mid).err(), None);
}

/// UNIV-8097 (a) & (b): a `d` keyed from a heading played on `svg` or `g`
/// (even when the `path` also plays its own unrelated animation) compiles and
/// emits vertex keys without faulting; and an unkeyed sibling under a `g` moved
/// about its `fill-box` gets matching x/y node tracks when a sibling `path`'s
/// `d` changes the group's box.
#[test]
fn keyed_d_from_headings_and_fill_box_group_shifts_compile_and_emit() {
    let from_svg = "\
keyframes morph
  \"blob\"
    0% d=\"M 0 0 L 20 0 L 20 20 L 0 20 Z\"
    100% d=\"M 0 0 L 60 0 L 60 20 L 0 20 Z\"

keyframes fade
  0% opacity=0.5
  100% opacity=1

component Page
  props
    close: action

  view
    column
      svg viewBox=\"0 0 120 120\" width=120 height=120 animation=\"morph 1s linear\"
        path id=\"blob\" d=\"M 0 0 L 20 0 L 20 20 L 0 20 Z\" fill=#16a34a animation=\"fade 1s linear\"
      button press=close
        text \"Close\"
";
    let r = Board::of(&scene(from_svg));
    assert!(!r.keys("motion0", "x").is_empty(), "joined `d` from `svg` emits vertex x keys");

    let from_g = "\
keyframes morph
  \"blob\"
    0% d=\"M 0 0 L 20 0 L 20 20 L 0 20 Z\"
    100% d=\"M 0 0 L 60 0 L 60 20 L 0 20 Z\"

component Page
  props
    close: action

  view
    column
      svg viewBox=\"0 0 120 120\" width=120 height=120
        g animation=\"morph 1s linear\"
          path id=\"blob\" d=\"M 0 0 L 20 0 L 20 20 L 0 20 Z\" fill=#16a34a
      button press=close
        text \"Close\"
";
    let r = Board::of(&scene(from_g));
    assert!(!r.keys("motion0", "x").is_empty(), "joined `d` from `g` emits vertex x keys");

    // Static `fill-box` group with percent translate: `path` grows from width
    // 20 to width 60, shifting the group's 50% translate from +10 to +30 (delta +20).
    let fill_box = "\
keyframes grow
  0% d=\"M 0 0 L 20 0 L 20 20 L 0 20 Z\"
  100% d=\"M 0 0 L 60 0 L 60 20 L 0 20 Z\"

component Page
  props
    close: action

  view
    column
      svg viewBox=\"0 0 120 120\" width=120 height=120
        g id=\"grp\" transform-box=\"fill-box\" translate=\"50% 0\"
          path id=\"blob\" d=\"M 0 0 L 20 0 L 20 20 L 0 20 Z\" fill=#16a34a animation=\"grow 1s linear\"
          rect id=\"sib\" x=0 y=0 width=10 height=10 fill=#ff0000
      button press=close
        text \"Close\"
";
    let r = Board::of(&scene(fill_box));
    let grp = r.named("grp");
    let origin = r.parent(grp);
    assert_eq!(r.keys_on("motion0", origin, "x"), [(0.0, 10.0), (1000.0, 30.0)], "origin wrapper follows fill-box 50% translate");
    let sib = r.named("sib");
    let sib_100 = r.drawn_at(sib, &["motion0"], 1000.0);
    assert!(same_points(&sib_100, &[(30.0, 0.0), (40.0, 0.0), (40.0, 10.0), (30.0, 10.0)]), "unkeyed sibling follows fill-box group to x=[30, 40]: {sib_100:?}");
}

/// UNIV-8098 Findings 2 & 3: keying a border width on a side whose style is or
/// may be `"none"` is refused across all placements (own `animation=`, joined
/// heading, `animator` state, style/`:disabled`/`class=`); and mixing a border
/// shorthand with a side longhand in one block produces one unified track per
/// side.
#[test]
fn border_none_key_refused_and_mixed_shorthand_side_unifies() {
    let base = "\
keyframes widen
  0% border-top-width=2
  100% border-top-width=8

keyframes widen-all
  0% border-width=2
  100% border-width=8

keyframes joined
  \"box\"
    0% border-top-width=2
    100% border-top-width=8

style Off
  border-top-style=\"none\"

style On
  border-top-style=\"solid\"
";
    // Static none on side + own animation.
    let own_none = format!(
        "{base}component Page\n  props\n    close: action\n  view\n    column\n      box width=80 height=40 border-top-style=\"none\" animation=\"widen 400ms\"\n      button press=close\n        text \"Close\"\n"
    );
    assert_eq!(compiled(&own_none).err(), Some(vec!["keyframes.property"]));

    // Static none on one side + shorthand `border-width` keyed.
    let shorthand_none = own_none.replace("animation=\"widen 400ms\"", "animation=\"widen-all 400ms\"");
    assert_eq!(compiled(&shorthand_none).err(), Some(vec!["keyframes.property"]));

    // Dynamic style that may be none.
    let maybe_none = format!(
        "{base}component Page\n  props\n    close: action\n  state on = false\n  view\n    column\n      box width=80 height=40 border-top-style=(on ? \"none\" : \"solid\") animation=\"widen 400ms\"\n      button press=close\n        text \"Close\"\n"
    );
    assert_eq!(compiled(&maybe_none).err(), Some(vec!["keyframes.property"]));

    // Style / `class=` making the side `"none"`.
    let via_class = format!(
        "{base}component Page\n  props\n    close: action\n  state on = false\n  view\n    column\n      box width=80 height=40 class=(on ? Off : On) animation=\"widen 400ms\"\n      button press=close\n        text \"Close\"\n"
    );
    assert_eq!(compiled(&via_class).err(), Some(vec!["keyframes.property"]));

    // Joined heading on a parent.
    let via_heading = format!(
        "{base}component Page\n  props\n    close: action\n  view\n    column animation=\"joined 400ms\"\n      box id=\"box\" width=80 height=40 border-top-style=\"none\"\n      button press=close\n        text \"Close\"\n"
    );
    assert_eq!(compiled(&via_heading).err(), Some(vec!["keyframes.property"]));

    // Animator state.
    let via_animator = format!(
        "{base}component Page\n  props\n    close: action\n  animator\n    layer b\n      entry\n        to on\n      state on animation=\"joined 400ms\"\n  view\n    column\n      box id=\"box\" width=80 height=40 border-top-style=\"none\"\n      button press=close\n        text \"Close\"\n"
    );
    assert_eq!(compiled(&via_animator).err(), Some(vec!["keyframes.property"]));

    // Keying a solid side when ANOTHER side is `"none"` compiles cleanly.
    let other_side_none = format!(
        "{base}component Page\n  props\n    close: action\n  view\n    column\n      box width=80 height=40 border-right-style=\"none\" border-top-style=\"solid\" animation=\"widen 400ms\"\n      button press=close\n        text \"Close\"\n"
    );
    assert_eq!(compiled(&other_side_none).err(), None);

    // Finding 3: shorthand in one frame + side in another emits ONE track per side.
    let mixed = "\
keyframes mix-width
  0% border-width=2
  100% border-top-width=10

keyframes mix-color
  0% border-color=#112233
  100% border-top-color=#ff0000

component Page
  props
    close: action

  view
    column
      box id=\"w\" width=80 height=40 border-width=4 border-color=#445566 animation=\"mix-width 400ms linear\"
      box id=\"c\" width=80 height=40 border-width=4 border-color=#445566 animation=\"mix-color 400ms linear\"
      button press=close
        text \"Close\"
";
    let r = Board::of(&scene(mixed));
    assert_eq!(r.keys("motion0", "borderTop"), [(0.0, 2.0), (400.0, 10.0)], "top width moves from shorthand 2 to side 10");
    assert_eq!(r.keys("motion0", "borderRight"), [(0.0, 2.0), (400.0, 4.0)], "other sides move from shorthand 2 to resting 4");
    assert_eq!(r.keys("motion0", "borderBottom"), [(0.0, 2.0), (400.0, 4.0)]);
    assert_eq!(r.keys("motion0", "borderLeft"), [(0.0, 2.0), (400.0, 4.0)]);
    let color_tracks = r.color_tracks("motion1");
    assert_eq!(color_tracks.len(), 4, "four per-side color tracks, never a duplicate shorthand track");
    assert!(color_tracks.iter().any(|keys| keys == &[(0.0, 0xff11_2233), (400.0, 0xffff_0000)]), "top color moves from #112233 to #ff0000: {color_tracks:?}");
    assert_eq!(
        color_tracks.iter().filter(|keys| *keys == &[(0.0, 0xff11_2233), (400.0, 0xff44_5566)]).count(),
        3,
        "other three sides move from #112233 to resting #445566: {color_tracks:?}"
    );
}

/// UNIV-8099 Findings 1 & 2: a colored `box-shadow` keyed to or from `none`
/// gives `none` the neighboring shadow's RGB at alpha 0 so fading preserves
/// hue, and `transition="box-shadow ..."` is refused with guidance to use a
/// `keyframes` block.
#[test]
fn keyed_box_shadow_none_keeps_neighbor_hue_and_transition_explains_keyframes() {
    let page = "\
keyframes fade-out
  0% box-shadow=\"0 8 24 #ff000080\"
  100% box-shadow=\"none\"

keyframes pulse
  50% box-shadow=\"0 8 24 #00cc4480\"

component Page
  props
    close: action

  view
    column
      box id=\"a\" width=80 height=40 background-color=#ffffff animation=\"fade-out 400ms linear\"
      box id=\"b\" width=80 height=40 background-color=#ffffff animation=\"pulse 400ms linear\"
      button press=close
        text \"Close\"
";
    let r = Board::of(&scene(page));
    assert_eq!(r.color_tracks("motion0"), vec![vec![(0.0, 0x80ff_0000), (400.0, 0x00ff_0000)]]);
    assert_eq!(
        r.color_tracks("motion1"),
        vec![vec![(0.0, 0x0000_cc44), (200.0, 0x8000_cc44), (400.0, 0x0000_cc44)]]
    );

    let transitioned = "\
component Page
  props
    close: action
  state on = false
  view
    column
      box width=80 height=40 box-shadow=(on ? \"0 8 24 #ff000080\" : \"none\") transition=\"box-shadow 200ms\"
      button press=close
        text \"Close\"
";
    let got = refusals(transitioned);
    assert_eq!(got.iter().map(|(id, _)| *id).collect::<Vec<_>>(), ["transition.property"]);
    assert!(got[0].1.contains("keyframes"), "{}", got[0].1);
}

/// UNIV-8101 Findings 1 & 2: dash reach is decided from SVG inheritance rather
/// than a stand-in `stroke-dasharray="1000037"`, so (a) a huge group scale
/// does not wrongly refuse a child that writes its own `stroke-dashoffset`, and
/// (b) no refusal (including undashed stroke-dashoffset or work limit) ever
/// mentions `1000037` or `1000073`.
#[test]
fn stroke_dashoffset_reach_never_uses_standin_dash_and_respects_child_override_under_huge_scale() {
    // Nested huge scales that overflow a scaled dash length: the child writes
    // its own `stroke-dashoffset=4`, so the group's keyed `stroke-dashoffset`
    // does not reach it and must not refuse it.
    let huge_scale = "\
keyframes shift
  0% stroke-dashoffset=0
  100% stroke-dashoffset=10

component Page
  props
    close: action

  view
    column
      svg viewBox=\"0 0 24 24\" width=24 height=24
        g transform=\"scale(1e200)\" animation=\"shift 1s linear\"
          g transform=\"scale(1e200)\"
            path d=\"M 0 0 L 1 0\" fill=\"none\" stroke=#16a34a stroke-width=2 stroke-dashoffset=4
      button press=close
        text \"Close\"
";
    assert_eq!(compiled(huge_scale).err(), None, "child with own stroke-dashoffset is not reached even under huge scale");

    // Without the child's own `stroke-dashoffset`, an undashed stroked path is
    // still refused as `keyframes.dash_not_keyable` without mentioning any stand-in.
    let undashed = huge_scale.replace(" stroke-dashoffset=4", "").replace("scale(1e200)", "scale(1)");
    let got = refusals(&undashed);
    assert_eq!(got.iter().map(|(id, _)| *id).collect::<Vec<_>>(), ["keyframes.dash_not_keyable"]);
    for (_, message) in &got {
        assert!(!message.contains("1000037") && !message.contains("1000073"), "{message}");
    }
}

/// UNIV-8117 Finding 1: a keyed `border-radius` shorthand with `rem` corners is
/// refused in the checker (`keyframes.value`) instead of faulting in emit, while
/// points, percent, and mixed points/percent shorthands compile and emit corner
/// tracks across every placement (own `animation=`, joined heading, and
/// `animator` state).
#[test]
fn keyed_border_radius_shorthand_refuses_rem_and_emits_points_and_percent() {
    // Every `rem` form of keyed `border-radius` (single bare, single quoted,
    // two-value, mixed points/rem, four-value) is refused with `keyframes.value`
    // and never faults.
    for value in ["1rem", "\"1rem\"", "\"1rem 2rem\"", "\"8 1rem\"", "\"1rem 2rem 3rem 4rem\""] {
        let page = format!(
            "\
keyframes round
  0% border-radius={value}
  100% border-radius=16

component Page
  props
    close: action

  view
    column
      box width=80 height=40 background-color=#16a34a animation=\"round 400ms linear\"
      button press=close
        text \"Close\"
"
        );
        let got = refusals(&page);
        assert_eq!(got.iter().map(|(id, _)| *id).collect::<Vec<_>>(), ["keyframes.value"], "value={value}: {got:?}");
    }

    // Points, percent, and mixed points/percent shorthands emit corner tracks
    // cleanly across own `animation=`, joined heading, and `animator` state.
    let points_and_percent = "\
keyframes pts
  0% border-radius=4
  100% border-radius=\"8 16\"

keyframes pct
  0% border-radius=\"10% 20% 30% 40%\"
  100% border-radius=\"50%\"

keyframes mixed
  \"card\"
    0% border-radius=\"8 25%\"
    100% border-radius=\"16 50%\"

keyframes state-pts
  \"c\"
    0% border-radius=4
    100% border-radius=\"8 16\"

component Page
  props
    close: action

  animator
    layer card
      entry
        to idle
      state idle animation=\"state-pts 400ms linear\"

  view
    column animation=\"mixed 400ms linear\"
      box id=\"a\" width=80 height=40 background-color=#16a34a animation=\"pts 400ms linear\"
      box id=\"b\" width=80 height=40 background-color=#16a34a animation=\"pct 400ms linear\"
      box id=\"card\" width=80 height=40 background-color=#16a34a
      box id=\"c\" width=80 height=40 background-color=#16a34a
      button press=close
        text \"Close\"
";
    let r = Board::of(&scene(points_and_percent));
    assert_eq!(r.keys("motion1", "cornerRadiusTL"), [(0.0, 4.0), (400.0, 8.0)]);
    assert_eq!(r.keys("motion1", "cornerRadiusTR"), [(0.0, 4.0), (400.0, 16.0)]);
    assert_eq!(r.keys("motion1", "cornerRadiusBR"), [(0.0, 4.0), (400.0, 8.0)]);
    assert_eq!(r.keys("motion1", "cornerRadiusBL"), [(0.0, 4.0), (400.0, 16.0)]);
    assert_eq!(r.keys("motion2", "radiusTopLeftPercent"), [(0.0, 10.0), (400.0, 50.0)]);
    assert_eq!(r.keys("motion2", "radiusTopRightPercent"), [(0.0, 20.0), (400.0, 50.0)]);
    assert_eq!(r.keys("motion2", "radiusBottomRightPercent"), [(0.0, 30.0), (400.0, 50.0)]);
    assert_eq!(r.keys("motion2", "radiusBottomLeftPercent"), [(0.0, 40.0), (400.0, 50.0)]);
    assert_eq!(r.keys("motion0", "cornerRadiusTL"), [(0.0, 8.0), (400.0, 16.0)]);
    assert_eq!(r.keys("motion0", "radiusTopRightPercent"), [(0.0, 25.0), (400.0, 50.0)]);
    assert_eq!(r.keys("animator.0.s0", "cornerRadiusTR"), [(0.0, 4.0), (400.0, 16.0)]);
}

/// `swiperight=` and `swipeleft=` emit one `DragSource` child of the element's
/// `LayoutComponent` (`axis = 1` for x, `armedPositive` for `swiperight`,
/// `armedNegative` for `swipeleft`, `travel = 64.0`), no listener records,
/// a `PropertyTransition` on `NodeBase::xPropertyKey` when `transition=` covers
/// `translate`, and `AnimationFollow` records whose `sourceId` points to that
/// `DragSource` when `-primer-drag-timeline=` is followed.
///
/// Oracle: `DragSource` (type 60007, `defs/nuxie/drag_source.json`: `axis` 60044,
/// `armedPositive` 60045, `armedNegative` 60046, `travel` 60047) and
/// `AnimationFollow` (type 60006, `defs/nuxie/animation_follow.json`).
#[test]
fn swipe_and_drag_timeline_write_drag_source_and_animation_follow_records() {
    let make_page = |swipe_attrs: &str, follower: &str| {
        format!(
            "keyframes fade\n  0% opacity=0.2\n  100% opacity=1\n\ncomponent Page\n  props\n    close: action\n  state count = 0\n  action accept\n    count = count + 1\n  action skip\n    count = count - 1\n  view\n    column height=\"100%\"\n{follower}\n      box id=\"card\" {swipe_attrs}\n        text \"Offer\"\n      button press=close\n        text \"Close\"\n"
        )
    };

    // 1. Both directions armed + drag timeline followed by a sibling with point range.
    let src = make_page(
        "swiperight=accept swipeleft=skip -primer-drag-timeline=\"--swipe x\" transition=\"translate 300ms -primer-spring(0.3)\"",
        "      box id=\"backdrop\" animation=\"fade linear\" animation-timeline=\"--swipe\" animation-range=\"0 160\"",
    );
    let files = [("main.pr", MAIN), ("page.pr", src.as_str())];
    let (built, names, _) = compile_with_scene(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}\n{:?}\n{src}", refused.text(&files), refused.faults));
    let r = Board::of(&built);
    let drags = r.of_type("DragSourceBase");
    assert_eq!(drags.len(), 1, "one DragSource record");
    let drag = drags[0];
    let card = r.of_type("LayoutComponentBase").into_iter().find(|&at| r.name(at) == "card").expect("card box");
    assert_eq!(r.number(drag, "parentId"), Some(card as f64), "DragSource is a child of card's LayoutComponent");
    assert_eq!(r.number(drag, "axis"), Some(1.0), "x axis -> 1");
    assert_eq!(r.number(drag, "armedPositive"), Some(1.0), "swiperight arms positive");
    assert_eq!(r.number(drag, "armedNegative"), Some(1.0), "swipeleft arms negative");
    assert_eq!(r.number(drag, "travel"), Some(64.0), "swipe commit travel is 64 points");

    // PropertyTransition on NodeBase::xPropertyKey (13) emitted for spring-back even with static translate.
    let transitions = r.of_type("PropertyTransitionBase");
    assert!(
        transitions.iter().any(|&at| r.number(at, "parentId") == Some(card as f64) && r.number(at, "propertyKey") == Some(13.0)),
        "expected PropertyTransition on NodeBase::xPropertyKey (13) for card {card}"
    );

    // AnimationFollow points to the DragSource.
    let follows = r.of_type("AnimationFollowBase");
    assert_eq!(follows.len(), 1, "one AnimationFollow record");
    let follow = follows[0];
    assert_eq!(r.number(follow, "parentId"), Some(0.0), "attached to artboard");
    assert_eq!(r.number(follow, "animationId"), Some(0.0), "first LinearAnimation");
    assert_eq!(r.number(follow, "sourceId"), Some(drag as f64), "sourceId points to DragSource");
    assert_eq!(r.number(follow, "axis"), Some(1.0), "x -> 1");
    assert_eq!(r.number(follow, "rangeUnit"), Some(0.0), "points -> 0");
    assert_eq!(r.number(follow, "rangeStart"), Some(0.0));
    assert_eq!(r.number(follow, "rangeEnd"), Some(160.0));

    // Handlers registered on card's box for both directions, with no StateMachineListener for swipe.
    let t = built.tables();
    let card_obj = names.object(r.component, "card").expect("card object id");
    assert_eq!(r.object_ids_by_flat.get(&card), Some(&card_obj), "card box record maps to card's plan ObjectId");
    assert!(
        t.handlers.iter().any(|h| h.component == r.component && h.object == card_obj && t.string(h.event) == Some("swiperight")),
        "swiperight handler on card box"
    );
    assert!(
        t.handlers.iter().any(|h| h.component == r.component && h.object == card_obj && t.string(h.event) == Some("swipeleft")),
        "swipeleft handler on card box"
    );
    // Neither the Close button (pressable = 1) nor the card (DragSource) emits a listener.
    assert_eq!(r.of_type("StateMachineListenerBase").len(), 0, "no StateMachineListenerBase emitted for press or swipe");

    // 2. Single-direction arming and default fraction range (0..1) + negative range.
    let right_only = Board::of(&scene(&make_page(
        "swiperight=accept -primer-drag-timeline=\"--swipe x\"",
        "      box id=\"backdrop\" animation=\"fade linear\" animation-timeline=\"--swipe\"",
    )));
    let drag = right_only.of_type("DragSourceBase")[0];
    assert_eq!(right_only.number(drag, "armedPositive"), Some(1.0));
    assert_eq!(right_only.number(drag, "armedNegative"), Some(0.0));
    let follow = right_only.of_type("AnimationFollowBase")[0];
    assert_eq!(right_only.number(follow, "rangeUnit"), Some(1.0), "omitted range defaults to fraction");
    assert_eq!(right_only.number(follow, "rangeStart"), Some(0.0));
    assert_eq!(right_only.number(follow, "rangeEnd"), Some(1.0));

    let left_only = Board::of(&scene(&make_page(
        "swipeleft=skip -primer-drag-timeline=\"--swipe x\"",
        "      box id=\"backdrop\" animation=\"fade linear\" animation-timeline=\"--swipe\" animation-range=\"0 -64\"",
    )));
    let drag = left_only.of_type("DragSourceBase")[0];
    assert_eq!(left_only.number(drag, "armedPositive"), Some(0.0));
    assert_eq!(left_only.number(drag, "armedNegative"), Some(1.0));
    let follow = left_only.of_type("AnimationFollowBase")[0];
    assert_eq!(left_only.number(follow, "rangeUnit"), Some(0.0));
    assert_eq!(left_only.number(follow, "rangeStart"), Some(0.0));
    assert_eq!(left_only.number(follow, "rangeEnd"), Some(-64.0));
}

/// Every accepted placement of swipe gestures and drag timelines checks AND
/// emits cleanly: on a box (with and without `id=`), inside an `if` arm,
/// inside a used component, inside a `for` row's component, and followed from
/// both a sibling and a child. A swipe written directly on a component use is
/// refused with `view.use_attribute`.
#[test]
fn swipe_and_drag_timeline_placements_check_and_emit() {
    // 1. Box without `id=`, followed by a child and a sibling, plus another swipe inside an `if` arm.
    let placements = "\
keyframes fade
  0% opacity=0.2
  100% opacity=1

component Page
  props
    close: action
  state show = true
  state count = 0
  action accept
    count = count + 1
  view
    column height=\"100%\"
      box id=\"sibling\" animation=\"fade linear\" animation-timeline=\"--card\"
        text \"Sibling\"
      box swiperight=accept -primer-drag-timeline=\"--card x\"
        box id=\"child\" animation=\"fade linear\" animation-timeline=\"--card\" animation-range=\"0 64\"
          text \"Child\"
      if show
        box id=\"arm_card\" swipeleft=accept -primer-drag-timeline=\"--arm x\"
          text \"In arm\"
      box id=\"arm_follower\" animation=\"fade linear\" animation-timeline=\"--arm\"
        text \"Follows arm\"
      button press=close
        text \"Close\"
";
    let files = [("main.pr", MAIN), ("page.pr", placements)];
    let (plan, names, _built) = compile_with_scene(&files, "main", &HEADER).expect("placements compile and emit");
    let t = plan.tables();
    let r = Board::of(&plan);
    let made_drags = t
        .element_objects
        .iter()
        .filter(|obj| type_symbol_for_key(obj.kind) == Some("DragSourceBase"))
        .count();
    assert_eq!(made_drags, 2, "top-level and if-arm boxes both emit command-made DragSource");
    assert_eq!(t.follows.len(), 3, "sibling, child, and across-arm followers emit command-route follows");
    let arm_card_obj = names.object(r.component, "arm_card").expect("arm_card object id");
    let right_handlers: Vec<_> = t
        .handlers
        .iter()
        .filter(|h| h.component == r.component && t.string(h.event) == Some("swiperight"))
        .collect();
    assert_eq!(right_handlers.len(), 1, "anonymous box on Page gets one swiperight handler");
    assert_ne!(right_handlers[0].object, arm_card_obj, "swiperight belongs to the top-level anonymous box, not arm_card");
    assert!(
        t.handlers.iter().any(|h| h.component == r.component && h.object == arm_card_obj && t.string(h.event) == Some("swipeleft")),
        "if-arm swipeleft handler belongs to Page's arm_card object"
    );

    // 2. Inside a used component and inside a `for` row's component (with NO press/scroll/animation so DragSource alone drives state machine emission).
    let nested_and_for = "\
shape Offer
  id: string
  title: string

routes nav
  home \"/\"

event client opened()

keyframes fade
  0% opacity=0.2
  100% opacity=1

component App
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home  presentation=\"cover\"

component Home
  state picked = \"\"
  derive offers = [Offer(id=\"a\", title=\"A\"), Offer(id=\"b\", title=\"B\")]
  action choose(id: string)
    picked = id
  view
    column
      UsedCard(accept=choose(\"used\"))
      column
        for offer in offers key=offer.id
          RowCard(title=offer.title, accept=choose(offer.id))

component UsedCard
  props
    accept: action
  view
    column
      box animation=\"fade linear\" animation-timeline=\"--used\"
        text \"Badge\"
      box swiperight=accept -primer-drag-timeline=\"--used x\"
        text \"Used\"

component RowCard
  props
    title: string
    accept: action
  view
    box swiperight=accept
      text title
";
    let files = [("main.pr", nested_and_for)];
    let (plan, _, _) = compile_with_scene(&files, "main", &HEADER).expect("nested use and for row compile and emit");
    let t = plan.tables();
    let swipe_components: std::collections::BTreeSet<&str> = t
        .handlers
        .iter()
        .filter(|h| t.string(h.event) == Some("swiperight"))
        .filter_map(|h| t.string(t.components[h.component.index()].name))
        .collect();
    assert_eq!(
        swipe_components,
        std::collections::BTreeSet::from(["RowCard", "UsedCard"]),
        "both UsedCard and RowCard emit swiperight handlers"
    );

    // 3. Swipe directly on a component use is refused with `view.use_attribute` and a fix.
    let on_use = "\
component Card
  view
    text \"Hi\"

component Page
  props
    close: action
  view
    column
      Card swiperight=close
";
    let got = compiled(on_use).expect_err("swiperight on component use must be refused");
    assert_eq!(got, ["view.use_attribute"]);
}

/// Refusals for `-primer-drag-timeline`, `swiperight=`/`swipeleft=`, and
/// `animation-timeline` against drag timelines.
#[test]
fn drag_timeline_and_swipe_refusals() {
    let cases = [
        // `-primer-drag-timeline` without `swiperight=` or `swipeleft=`.
        (
            "component Page\n  props\n    close: action\n  view\n    column\n      box -primer-drag-timeline=\"--swipe x\"\n        text \"Card\"\n      button press=close\n        text \"Close\"\n",
            "drag-timeline.not_draggable",
        ),
        // `-primer-drag-timeline` on a `scroll`.
        (
            "component Page\n  props\n    close: action\n  view\n    column\n      scroll flex=1 -primer-drag-timeline=\"--swipe y\"\n        text \"List\"\n      button press=close\n        text \"Close\"\n",
            "drag-timeline.not_draggable",
        ),
        // Missing `--` prefix.
        (
            "component Page\n  props\n    close: action\n  view\n    column\n      box swiperight=close -primer-drag-timeline=\"swipe x\"\n        text \"Card\"\n",
            "drag-timeline.value",
        ),
        // Missing axis (required for drag timelines).
        (
            "component Page\n  props\n    close: action\n  view\n    column\n      box swiperight=close -primer-drag-timeline=\"--swipe\"\n        text \"Card\"\n",
            "drag-timeline.value",
        ),
        // Invalid axis word (`block` is scroll-only; drag takes `x` or `y` only).
        (
            "component Page\n  props\n    close: action\n  view\n    column\n      box swiperight=close -primer-drag-timeline=\"--swipe block\"\n        text \"Card\"\n",
            "drag-timeline.value",
        ),
        // Duplicate drag timeline name in the same component.
        (
            "component Page\n  props\n    close: action\n  view\n    column\n      box swiperight=close -primer-drag-timeline=\"--swipe x\"\n        text \"A\"\n      box swipeleft=close -primer-drag-timeline=\"--swipe x\"\n        text \"B\"\n",
            "drag-timeline.value",
        ),
        // Drag timeline colliding with a scroll timeline name in the same component.
        (
            "component Page\n  props\n    close: action\n  view\n    column\n      scroll height=100 scroll-timeline=\"--same y\"\n        text \"A\"\n      box swiperight=close -primer-drag-timeline=\"--same x\"\n        text \"B\"\n",
            "drag-timeline.value",
        ),
        // `animation-timeline` referencing a drag timeline declared in another component.
        (
            "keyframes fade\n  0% opacity=0.2\n  100% opacity=1\ncomponent Child\n  props\n    accept: action\n  view\n    box swiperight=accept -primer-drag-timeline=\"--inner x\"\n      text \"Card\"\ncomponent Page\n  props\n    close: action\n  view\n    column\n      box animation=\"fade linear\" animation-timeline=\"--inner\"\n        text \"Backdrop\"\n      Child(accept=close)\n",
            "animation-timeline.unknown",
        ),
        // `swiperight=` on a `scroll`.
        (
            "component Page\n  props\n    close: action\n  view\n    column\n      scroll flex=1 swiperight=close\n        text \"List\"\n",
            "view.event",
        ),
        // `swiperight=` on an `input`.
        (
            "component Page\n  props\n    close: action\n  state v = \"\"\n  action edit(s: string)\n    v = s\n  view\n    column\n      input value=v change=edit label=\"Name\" swiperight=close\n",
            "view.event",
        ),
        // `y` axis on a horizontal swipe (`swiperight=`) is refused; only `x` matches horizontal swipes.
        (
            "component Page\n  props\n    close: action\n  view\n    column\n      box swiperight=close -primer-drag-timeline=\"--swipe y\"\n        text \"Card\"\n",
            "drag-timeline.value",
        ),
    ];
    for (page_src, expected) in cases {
        let got = compiled(page_src).expect_err(page_src);
        assert_eq!(got, [expected], "{page_src}");
    }
}

/// UNIV-8143 Finding 1: `-primer-drag-timeline="--swipe y"` on a horizontal swipe
/// is refused with `drag-timeline.value` offering `x`, and following that fix
/// compiles with matching `x` axes on both `DragSource` and `AnimationFollow`.
#[test]
fn drag_timeline_y_axis_on_horizontal_swipe_is_refused_and_fix_compiles() {
    let wrong = "\
keyframes fade
  0% opacity=0.2
  100% opacity=1

component Page
  props
    close: action
  view
    column
      box id=\"backdrop\" animation=\"fade linear\" animation-timeline=\"--swipe\"
        text \"Back\"
      box id=\"card\" swiperight=close -primer-drag-timeline=\"--swipe y\"
        text \"Card\"
";
    let got = compiled(wrong).expect_err("y axis on swiperight must be refused");
    assert!(got.contains(&"drag-timeline.value"), "expected drag-timeline.value in {got:?}");
    let fixed = wrong.replace("\"--swipe y\"", "\"--swipe x\"");
    let built = scene(&fixed);
    let r = Board::of(&built);
    let drag = r.of_type("DragSourceBase")[0];
    let follow = r.of_type("AnimationFollowBase")[0];
    assert_eq!(r.number(drag, "axis"), Some(1.0), "DragSource axis is x (1)");
    assert_eq!(r.number(follow, "axis"), Some(1.0), "AnimationFollow axis matches DragSource (1)");
}

/// UNIV-8143: when `animation-range=` is omitted on a drag timeline follower,
/// the default fraction range follows the armed direction: `0..-1` when only
/// `swipeleft=` is armed, `0..1` when only `swiperight=` is armed, and `0..1`
/// when both are armed.
#[test]
fn drag_timeline_default_range_follows_armed_direction() {
    let make = |swipe_attrs: &str| {
        format!(
            "\
keyframes fade
  0% opacity=0.2
  100% opacity=1

component Page
  props
    close: action
  view
    column height=\"100%\"
      box id=\"backdrop\" animation=\"fade linear\" animation-timeline=\"--swipe\"
        text \"Back\"
      box id=\"card\" {swipe_attrs} -primer-drag-timeline=\"--swipe x\"
        text \"Card\"
"
        )
    };
    for (attrs, expected_end) in [
        ("swipeleft=close", -1.0_f64),
        ("swiperight=close", 1.0_f64),
        ("swiperight=close swipeleft=close", 1.0_f64),
    ] {
        let built = scene(&make(attrs));
        let r = Board::of(&built);
        let follow = r.of_type("AnimationFollowBase")[0];
        assert_eq!(r.number(follow, "rangeUnit"), Some(1.0), "{attrs}: omitted range is fraction");
        assert_eq!(r.number(follow, "rangeStart"), Some(0.0), "{attrs}: rangeStart is 0");
        assert_eq!(r.number(follow, "rangeEnd"), Some(expected_end), "{attrs}: rangeEnd follows armed direction");
    }
}

/// UNIV-8657 item 2: when the same heading-based keyframes block is played
/// twice on one component (for example by an element's `animation=` and also
/// by an `animator` state), `keyframes.heading_overlap` says it is already
/// played on this component instead of naming the same block twice.
#[test]
fn heading_overlap_same_block_does_not_repeat_block_name() {
    let source = r#"keyframes entrance
  "title"
    0ms opacity=0
    300ms opacity=1

component Page
  props
    close: action

  animator
    layer main
      entry
        to idle
      state idle animation="entrance 300ms"

  view
    column animation="entrance 300ms"
      text "Hello" id="title"
      button press=close
        text "Close"
"#;
    let got = refusals(source);
    let (_, message) = got
        .iter()
        .find(|(id, _)| *id == "keyframes.heading_overlap")
        .unwrap_or_else(|| panic!("expected keyframes.heading_overlap in {got:?}"));
    assert_eq!(
        message,
        "`opacity` of `\"title\"` is keyed twice because `entrance` is already played on this component"
    );

    let two_elements = r#"keyframes entrance
  "title"
    0ms opacity=0
    300ms opacity=1

component Page
  props
    close: action

  view
    column animation="entrance 300ms"
      column animation="entrance 300ms"
        text "Hello" id="title"
        button press=close
          text "Close"
"#;
    let got_two = refusals(two_elements);
    let (_, two_message) = got_two
        .iter()
        .find(|(id, _)| *id == "keyframes.heading_overlap")
        .unwrap_or_else(|| panic!("expected keyframes.heading_overlap in {got_two:?}"));
    assert_eq!(
        two_message,
        "`opacity` of `\"title\"` is keyed twice because `entrance` is already played on this component"
    );
}

#[test]
fn haptic_tracks_compile_for_exit_scroll_drag_presentation_grouped_exit_arm_split_and_haptic_only() {
    let extract_follow_haptics = |plan: &primer_plan::Plan| -> Vec<(usize, Option<primer_plan::ArmId>, Vec<(u32, u32, f32)>)> {
        let t = plan.tables();
        let mut out = Vec::new();
        for (idx, follow) in t.follows.iter().enumerate() {
            let p_start = follow.parts.start as usize;
            let p_end = follow.parts.end().unwrap_or(follow.parts.start) as usize;
            let mut pulses = Vec::new();
            for part in &t.follow_parts[p_start..p_end] {
                if part.kind != primer_plan::KEYFRAME_HAPTIC_TYPE_KEY {
                    continue;
                }
                let c_start = part.constants.start as usize;
                let c_end = part.constants.end().unwrap_or(part.constants.start) as usize;
                let consts = &t.follow_constants[c_start..c_end];
                let frame = consts.iter().find_map(|c| match (c.property, &c.value) {
                    (67, primer_plan::EngineValue::Unsigned(f)) => Some(*f),
                    _ => None,
                });
                let dur = consts.iter().find_map(|c| match (c.property, &c.value) {
                    (p, primer_plan::EngineValue::Unsigned(d)) if p == primer_plan::KEYFRAME_HAPTIC_DURATION_MS_KEY => Some(*d),
                    _ => None,
                });
                let intensity = consts.iter().find_map(|c| match (c.property, &c.value) {
                    (p, primer_plan::EngineValue::Number(i)) if p == primer_plan::KEYFRAME_HAPTIC_INTENSITY_KEY => Some(*i),
                    _ => None,
                });
                pulses.push((
                    frame.expect("KeyFrameHaptic frame"),
                    dur.expect("KeyFrameHaptic durationMs"),
                    intensity.expect("KeyFrameHaptic intensity"),
                ));
            }
            out.push((idx, follow.arm, pulses));
        }
        out
    };

    let extract_exit_haptics = |plan: &primer_plan::Plan| -> Vec<(usize, usize, Vec<(u32, u32, f32)>)> {
        let t = plan.tables();
        let mut out = Vec::new();
        for (idx, exit) in t.exit_animations.iter().enumerate() {
            let o_start = exit.objects.start as usize;
            let o_end = exit.objects.end().unwrap_or(exit.objects.start) as usize;
            let mut pulses = Vec::new();
            for obj in &t.exit_objects[o_start..o_end] {
                if obj.kind != primer_plan::KEYFRAME_HAPTIC_TYPE_KEY {
                    continue;
                }
                let c_start = obj.constants.start as usize;
                let c_end = obj.constants.end().unwrap_or(obj.constants.start) as usize;
                let consts = &t.exit_constants[c_start..c_end];
                let frame = consts.iter().find_map(|c| match (c.property, &c.value) {
                    (67, primer_plan::EngineValue::Unsigned(f)) => Some(*f),
                    _ => None,
                });
                let dur = consts.iter().find_map(|c| match (c.property, &c.value) {
                    (p, primer_plan::EngineValue::Unsigned(d)) if p == primer_plan::KEYFRAME_HAPTIC_DURATION_MS_KEY => Some(*d),
                    _ => None,
                });
                let intensity = consts.iter().find_map(|c| match (c.property, &c.value) {
                    (p, primer_plan::EngineValue::Number(i)) if p == primer_plan::KEYFRAME_HAPTIC_INTENSITY_KEY => Some(*i),
                    _ => None,
                });
                pulses.push((
                    frame.expect("Exit KeyFrameHaptic frame"),
                    dur.expect("Exit KeyFrameHaptic durationMs"),
                    intensity.expect("Exit KeyFrameHaptic intensity"),
                ));
            }
            out.push((idx, exit.targets.len as usize, pulses));
        }
        out
    };

    let compile_ok_with = |label: &str, main_src: &str, page_src: &str| -> primer_plan::Plan {
        let files = [("main.pr", main_src), ("page.pr", page_src)];
        let (plan, _, _) = primer_compile::compile_with_scene(&files, "main", &HEADER)
            .unwrap_or_else(|refused| panic!("{label} must compile cleanly:\n{}", refused.text(&files)));
        // Prove PRMP v35 wire round-trip and full loader checks pass.
        let bytes = primer_plan::encode_plan(plan.tables())
            .unwrap_or_else(|err| panic!("{label} failed PRMP encode: {err:?}"));
        let decoded = primer_plan::decode_plan(&bytes)
            .unwrap_or_else(|err| panic!("{label} failed PRMP decode: {err:?}"));
        let reloaded = primer_plan::Plan::load(decoded, &primer_plan::Provides::nothing())
            .unwrap_or_else(|err| panic!("{label} failed PRMP reload: {err:?}"));
        assert!(reloaded.tables().uses_haptics(), "{label} must set uses_haptics()");
        reloaded
    };
    let compile_ok = |label: &str, page_src: &str| -> primer_plan::Plan {
        compile_ok_with(label, MAIN, page_src)
    };

    // 1. Scroll-timeline follow with visual + haptic track.
    let scroll_page = r#"keyframes rumble
  0% opacity=0.5
  100% opacity=1
  haptic
    50% duration=20ms intensity=0.8

component Page
  props
    close: action
  view
    column height="100%"
      box animation="rumble" animation-timeline="--list"
        text "Header"
      scroll flex=1 scroll-timeline="--list y"
        column
          text "Item"
          button press=close
            text "Close"
"#;
    let scroll_plan = compile_ok("scroll follow", scroll_page);
    let scroll_follows = extract_follow_haptics(&scroll_plan);
    assert_eq!(scroll_follows.len(), 1);
    assert_eq!(scroll_follows[0].2, vec![(500, 20, 0.8)]);

    // 2. Drag-timeline follow with visual + haptic track.
    let drag_page = r#"keyframes rumble
  0% opacity=0.5
  100% opacity=1
  haptic
    50% duration=25ms intensity=0.75

component Page
  props
    close: action
  view
    column
      box swipedown=close -primer-drag-timeline="--pull y" animation="rumble" animation-timeline="--pull"
        text "Drag"
      button press=close
        text "Close"
"#;
    let drag_plan = compile_ok("drag follow", drag_page);
    let drag_follows = extract_follow_haptics(&drag_plan);
    assert_eq!(drag_follows.len(), 1);
    assert_eq!(drag_follows[0].2, vec![(500, 25, 0.75)]);

    // 3. Presentation-timeline follow (mixed + haptic-only).
    let pres_page = r#"keyframes rumble
  0% opacity=0.5
  100% opacity=1
  haptic
    50% duration=20ms intensity=0.8

keyframes buzz_only
  haptic
    25% duration=15ms intensity=0.6
    75% duration=30ms intensity=0.9

component Page
  props
    close: action
  view
    column
      box animation="rumble" animation-timeline="-primer-presentation"
        text "Card"
      box animation="buzz_only" animation-timeline="-primer-presentation"
        text "HapticOnly"
      button press=close
        text "Close"
"#;
    let main_custom = MAIN.replace("presentation=\"cover\"", "presentation=\"custom\"");
    let pres_plan = compile_ok_with("presentation follow", &main_custom, pres_page);
    assert_eq!(pres_plan.tables().follows.len(), 2);
    assert!(pres_plan.tables().follows.iter().all(|f| matches!(f.source, primer_plan::FollowRef::Presentation)));
    let pres_follows = extract_follow_haptics(&pres_plan);
    assert_eq!(pres_follows[0].2, vec![(500, 20, 0.8)]);
    assert_eq!(pres_follows[1].2, vec![(250, 15, 0.6), (750, 30, 0.9)]);

    // 4. Exit animation (mixed visual + haptic deduplicated to 1 slot, plus haptic-only exit).
    let exit_page = r#"keyframes fade_out
  0ms opacity=1
  200ms opacity=0
  haptic
    0ms duration=20ms intensity=0.6

keyframes haptic_bye
  haptic
    50ms duration=30ms intensity=0.85

component Page
  props
    close: action
  state open = true
  view
    column
      if open
        box -primer-exit-animation="fade_out"
          text "Bye"
      if open
        box -primer-exit-animation="haptic_bye"
          text "BuzzBye"
      button press=close
        text "Close"
"#;
    let exit_plan = compile_ok("mixed + haptic-only exit", exit_page);
    let exits = extract_exit_haptics(&exit_plan);
    assert_eq!(exits.len(), 2);
    assert_eq!(exits[0].1, 1, "mixed exit visual + haptic on same box must share 1 ExitTargetRow slot");
    assert_eq!(exits[0].2, vec![(0, 20, 0.6)]);
    assert_eq!(exits[1].1, 1, "haptic-only exit must emit 1 ExitTargetRow slot for its owner");
    assert_eq!(exits[1].2, vec![(50, 30, 0.85)]);

    // 5. Grouped exit (parent + child both carry exit haptics, child delayed).
    let grouped_exit_page = r#"keyframes parent_out
  0ms opacity=1
  200ms opacity=0
  haptic
    0ms duration=20ms intensity=0.5

keyframes child_out
  haptic
    100ms duration=30ms intensity=0.9

component Page
  props
    close: action
  state open = true
  view
    column
      if open
        column -primer-exit-animation="parent_out"
          box -primer-exit-animation="child_out 200ms 50ms"
            text "Child"
      button press=close
        text "Close"
"#;
    let grouped_plan = compile_ok("grouped exit", grouped_exit_page);
    let grouped_exits = extract_exit_haptics(&grouped_plan);
    assert_eq!(grouped_exits.len(), 1, "grouped exit lowers into one leaving-root ExitAnimationRow");
    assert_eq!(grouped_exits[0].1, 2, "parent and child each get their own ExitTargetRow slot");
    // Child haptic at 100ms (out of 130ms natural length) stretched to 200ms => ~153.85ms, plus 50ms delay => ~204ms.
    assert_eq!(grouped_exits[0].2.len(), 2);
    assert_eq!(grouped_exits[0].2[0], (0, 20, 0.5));
    assert_eq!(grouped_exits[0].2[1].1, 30);
    assert!((grouped_exits[0].2[1].2 - 0.9).abs() < 1e-4);
    assert!(grouped_exits[0].2[1].0 >= 200 && grouped_exits[0].2[1].0 <= 210, "delayed child beat: {:?}", grouped_exits[0].2[1]);

    // 6. Arm-split follow: player at root (`arm=None`) drives heading inside `if show` (`arm=Some`),
    //    must attach haptic track ONLY to owner's arm (`None`) with zero duplicate pulses.
    let arm_split_page = r#"keyframes split_scroll
  "child"
    0% opacity=0.2
    100% opacity=1
  haptic
    50% duration=25ms intensity=0.7

component Page
  props
    close: action
  state show = true
  view
    column height="100%" animation="split_scroll" animation-timeline="--list"
      if show
        box id="child"
          text "Conditional"
      scroll flex=1 scroll-timeline="--list y"
        column
          text "Row"
          button press=close
            text "Close"
"#;
    let split_plan = compile_ok("arm-split follow", arm_split_page);
    let split_follows = extract_follow_haptics(&split_plan);
    assert_eq!(split_follows.len(), 2, "cross-arm follow must split into 2 FollowRows: {split_follows:?}");
    let with_haptics: Vec<_> = split_follows.iter().filter(|(_, _, p)| !p.is_empty()).collect();
    let without_haptics: Vec<_> = split_follows.iter().filter(|(_, _, p)| p.is_empty()).collect();
    assert_eq!(with_haptics.len(), 1, "haptic track must attach only to owner_arm (no duplicate pulses): {split_follows:?}");
    assert_eq!(with_haptics[0].1, None, "owner_arm at root is None");
    assert_eq!(with_haptics[0].2, vec![(500, 25, 0.7)]);
    assert_eq!(without_haptics.len(), 1);
    assert!(without_haptics[0].1.is_some(), "visual heading inside `if` sits in created arm");

    // 7. Haptic-only scroll follow (zero visual tracks).
    let haptic_only_scroll = r#"keyframes ticks
  haptic
    20% duration=15ms intensity=0.5
    80% duration=20ms intensity=0.9

component Page
  props
    close: action
  view
    column height="100%"
      box animation="ticks" animation-timeline="--list"
        text "Detents"
      scroll flex=1 scroll-timeline="--list y"
        column
          text "Item"
          button press=close
            text "Close"
"#;
    let haptic_scroll_plan = compile_ok("haptic-only scroll follow", haptic_only_scroll);
    let haptic_scroll_follows = extract_follow_haptics(&haptic_scroll_plan);
    assert_eq!(haptic_scroll_follows.len(), 1);
    assert_eq!(haptic_scroll_follows[0].2, vec![(200, 15, 0.5), (800, 20, 0.9)]);
}

#[test]
fn coincident_low_fps_haptic_frames_coalesce_without_duplicate_id_fault_on_follow_and_exit() {
    let main_custom = MAIN.replace("presentation=\"cover\"", "presentation=\"custom\"");

    // 1. Low-FPS (`fps=10`) Follow with distinct pulses at 50% and 51% (both round to frame 5):
    //    must compile with zero `animation.schema.duplicate_id` fault and coalesce newest-wins.
    let follow_page = r#"keyframes coarse_follow fps=10
  0% opacity=0.5
  100% opacity=1
  haptic
    50% duration=1ms intensity=0.4
    51% duration=1ms intensity=0.9

component Page
  props
    close: action
  view
    column height="100%"
      box animation="coarse_follow" animation-timeline="--list"
        text "ScrollFollow"
      box animation="coarse_follow" animation-timeline="-primer-presentation"
        text "PresFollow"
      scroll flex=1 scroll-timeline="--list y"
        column
          text "Row"
          button press=close
            text "Close"
"#;
    let files = [("main.pr", main_custom.as_str()), ("page.pr", follow_page)];
    let (plan, _, _) = primer_compile::compile_with_scene(&files, "main", &HEADER)
        .unwrap_or_else(|refused| panic!("coarse fps follow must compile cleanly:\n{}", refused.text(&files)));
    let bytes = primer_plan::encode_plan(plan.tables()).expect("encode coarse follow");
    let reloaded = primer_plan::Plan::load(
        primer_plan::decode_plan(&bytes).expect("decode coarse follow"),
        &primer_plan::Provides::nothing(),
    )
    .expect("load coarse follow");
    let t = reloaded.tables();
    assert_eq!(t.follows.len(), 2);
    for follow in &t.follows {
        let p_start = follow.parts.start as usize;
        let p_end = follow.parts.end().unwrap() as usize;
        let haptic_parts: Vec<_> = t.follow_parts[p_start..p_end]
            .iter()
            .filter(|p| p.kind == primer_plan::KEYFRAME_HAPTIC_TYPE_KEY)
            .collect();
        assert_eq!(haptic_parts.len(), 1, "coincident rounded follow pulses must coalesce into 1 keyframe");
        let c_start = haptic_parts[0].constants.start as usize;
        let c_end = haptic_parts[0].constants.end().unwrap() as usize;
        let intensity = t.follow_constants[c_start..c_end].iter().find_map(|c| match (c.property, &c.value) {
            (p, primer_plan::EngineValue::Number(i)) if p == primer_plan::KEYFRAME_HAPTIC_INTENSITY_KEY => Some(*i),
            _ => None,
        });
        assert!((intensity.expect("intensity") - 0.9).abs() < 1e-4, "newest pulse must win on frame collision");
    }

    // 2. Low-FPS (`fps=10`) Exit with distinct pulses at 50% and 51% (both round to frame 5):
    //    must compile cleanly and coalesce newest-wins.
    let exit_page = r#"keyframes coarse_exit fps=10
  0% opacity=1
  100% opacity=0
  haptic
    50% duration=1ms intensity=0.35
    51% duration=1ms intensity=0.85

component Page
  props
    close: action
  state open = true
  view
    column
      if open
        box -primer-exit-animation="coarse_exit 1000ms"
          text "Bye"
      button press=close
        text "Close"
"#;
    let exit_files = [("main.pr", MAIN), ("page.pr", exit_page)];
    let (exit_plan, _, _) = primer_compile::compile_with_scene(&exit_files, "main", &HEADER)
        .unwrap_or_else(|refused| panic!("coarse fps exit must compile cleanly:\n{}", refused.text(&exit_files)));
    let exit_bytes = primer_plan::encode_plan(exit_plan.tables()).expect("encode coarse exit");
    let exit_reloaded = primer_plan::Plan::load(
        primer_plan::decode_plan(&exit_bytes).expect("decode coarse exit"),
        &primer_plan::Provides::nothing(),
    )
    .expect("load coarse exit");
    let et = exit_reloaded.tables();
    assert_eq!(et.exit_animations.len(), 1);
    let o_start = et.exit_animations[0].objects.start as usize;
    let o_end = et.exit_animations[0].objects.end().unwrap() as usize;
    let exit_haptics: Vec<_> = et.exit_objects[o_start..o_end]
        .iter()
        .filter(|o| o.kind == primer_plan::KEYFRAME_HAPTIC_TYPE_KEY)
        .collect();
    assert_eq!(exit_haptics.len(), 1, "coincident rounded exit pulses must coalesce into 1 keyframe");
    let c_start = exit_haptics[0].constants.start as usize;
    let c_end = exit_haptics[0].constants.end().unwrap() as usize;
    let intensity = et.exit_constants[c_start..c_end].iter().find_map(|c| match (c.property, &c.value) {
        (p, primer_plan::EngineValue::Number(i)) if p == primer_plan::KEYFRAME_HAPTIC_INTENSITY_KEY => Some(*i),
        _ => None,
    });
    assert!((intensity.expect("intensity") - 0.85).abs() < 1e-4, "newest exit pulse must win on frame collision");
}

#[test]
fn haptic_only_animator_state_passes_and_emits_keyframe_haptic_with_both_properties() {
    let page_src = r#"keyframes heartbeat
  haptic
    0ms duration=35ms intensity=0.9
    250ms duration=20ms

component Page
  props
    close: action
  animator
    layer pulses
      entry
        to idle
      state idle animation="heartbeat infinite"
  view
    column
      text "Alive"
      button press=close
        text "Close"
"#;
    let files = [("main.pr", MAIN), ("page.pr", page_src)];
    let (plan, _, _) = primer_compile::compile_with_scene(&files, "main", &HEADER)
        .unwrap_or_else(|refused| panic!("expected haptic-only animator to compile:\n{}", refused.text(&files)));
    let t = plan.tables();
    let haptic_parts: Vec<_> = t
        .motion_parts
        .iter()
        .filter(|part| part.kind == primer_plan::KEYFRAME_HAPTIC_TYPE_KEY)
        .collect();
    assert_eq!(haptic_parts.len(), 2, "expected 2 KeyFrameHaptic parts in compiled PRMP");
    let mut found_pulses: Vec<(u32, f32)> = Vec::new();
    for part in haptic_parts {
        let start = part.constants.start as usize;
        let end = part.constants.end().unwrap_or(part.constants.start) as usize;
        let consts = &t.motion_constants[start..end];
        let dur = consts.iter().find_map(|c| {
            (c.property == primer_plan::KEYFRAME_HAPTIC_DURATION_MS_KEY)
                .then_some(&c.value)
                .and_then(|v| match *v {
                    primer_plan::EngineValue::Unsigned(d) => Some(d),
                    _ => None,
                })
        });
        let intensity = consts.iter().find_map(|c| {
            (c.property == primer_plan::KEYFRAME_HAPTIC_INTENSITY_KEY)
                .then_some(&c.value)
                .and_then(|v| match *v {
                    primer_plan::EngineValue::Number(i) => Some(i),
                    _ => None,
                })
        });
        found_pulses.push((
            dur.expect("KeyFrameHaptic must emit durationMs (60055)"),
            intensity.expect("KeyFrameHaptic must emit intensity (60056)"),
        ));
    }
    assert_eq!(found_pulses[0].0, 35);
    assert!((found_pulses[0].1 - 0.9).abs() < 1e-4);
    assert_eq!(found_pulses[1].0, 20);
    assert!((found_pulses[1].1 - 0.5).abs() < 1e-4);
}

#[test]
fn walk_and_map_distinguish_visual_haptic_heading_from_bare_haptic_track() {
    let source = r#"keyframes combo
  "haptic"
    0ms opacity=0
    300ms opacity=1
  haptic
    100ms duration=30ms intensity=0.85

routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=close)

component Home
  props
    close: action
  view
    column animation="combo"
      box id="haptic"
        text "Visual box named haptic"
      button press=close
        text "Close"
"#;
    let files = [("main.pr", source)];
    let checked = primer_compile::check(&files, "main")
        .unwrap_or_else(|refused| panic!("check failed:\n{}", refused.text(&files)));
    let (map, _) = primer_compile::emit_editor_map_and_lowering(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("emit_editor_map_and_lowering failed:\n{}", refused.text(&files)));
    let kf = map
        .keyframes
        .iter()
        .find(|k| k.name == "combo")
        .expect("combo keyframes in Map::keyframes");
    assert_eq!(kf.frames.len(), 2, "expected 2 visual frames under quoted \"haptic\"");
    let haptic_track = kf.haptic.as_ref().expect("expected bare haptic track in MapKeyframes");
    assert_eq!(haptic_track.pulses.len(), 1);
    assert!((haptic_track.pulses[0].time - 100.0).abs() < 1e-4);
    assert_eq!(haptic_track.pulses[0].duration_ms, 30);
    assert!((haptic_track.pulses[0].intensity - 0.85).abs() < 1e-4);

    // Distinct structural identities: visual heading `"haptic"` and bare `haptic` track must never collide.
    let parsed = primer_compile::read(source);
    let walked = primer_compile::walk_file(&parsed.file);
    let visual_frames: Vec<_> = walked
        .iter()
        .filter(|p| p.kind == primer_compile::WalkKind::Frame && p.name == "haptic")
        .collect();
    let haptic_frames: Vec<_> = walked
        .iter()
        .filter(|p| p.kind == primer_compile::WalkKind::Frame && p.name == "#haptic")
        .collect();
    assert_eq!(visual_frames.len(), 2, "expected 2 visual frames under quoted \"haptic\"");
    assert_eq!(haptic_frames.len(), 1, "expected 1 haptic pulse under bare #haptic");
    assert_ne!(visual_frames[0].head_hash, haptic_frames[0].head_hash);

    let json = map.json();
    assert!(
        json.contains("\"haptic\":{") && json.contains("\"durationMs\":30"),
        "MapKeyframes JSON must serialize haptic track: {json}"
    );
}

#[test]
fn device_supports_haptics_detected_in_animationend_and_disabled_style() {
    let animationend_source = r#"
use device from "nux/app"
use Device from "nux/app"

keyframes fade
  0ms opacity=0
  100ms opacity=1

routes nav
  home "/"

event client opened()

component App
  state supported = false
  on opened
    open
  action open
    nav = push(nav, path("home"))
  action mark(ok: boolean)
    supported = ok
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(dev=device, mark=mark, close=close)

component Home
  props
    dev: Device
    mark: action(boolean)
    close: action
  view
    column
      box animation="fade 100ms" animationend=mark(dev.supportsHaptics)
        text "Ready"
      button press=close
        text "Close"
"#;
    let files = [("main.pr", animationend_source)];
    let plan = primer_compile::compile(&files, "main", &HEADER)
        .unwrap_or_else(|refused| panic!("expected compile ok:\n{}", refused.text(&files)));
    assert!(plan.tables().uses_haptics(), "dev.supportsHaptics in animationend must set Tables::uses_haptics");
    let encoded = primer_plan::bytes::encode_plan(plan.tables()).expect("encode v34 plan");
    let decoded = primer_plan::bytes::decode_plan(&encoded).expect("decode v34 plan");
    let loaded = primer_plan::Plan::load(decoded, &primer_plan::Provides::nothing())
        .expect("compiled plan with 4-field Device shape must load cleanly");
    assert!(loaded.tables().uses_haptics());

    let disabled_style_source = r#"
use device from "nux/app"
use Device from "nux/app"

style BtnA
  background-color=#222222
  :disabled
    opacity=0.5

style BtnB
  background-color=#222222
  :disabled
    opacity=0.25

routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(dev=device, close=close)

component Home
  props
    dev: Device
    close: action
  view
    column
      button class=(dev.supportsHaptics ? BtnA : BtnB) disabled=true press=close
        text "Close"
"#;
    let files = [("main.pr", disabled_style_source)];
    let plan = primer_compile::compile(&files, "main", &HEADER)
        .unwrap_or_else(|refused| panic!("expected compile ok:\n{}", refused.text(&files)));
    assert!(plan.tables().uses_haptics(), "dev.supportsHaptics in :disabled style choice must set Tables::uses_haptics");

    // Negative control: passing `Device` to a child that only reads `dev.onLine` stays v33 (`uses_haptics == false`).
    let online_only_source = disabled_style_source.replace("dev.supportsHaptics", "dev.onLine");
    let files = [("main.pr", online_only_source.as_str())];
    let plan = primer_compile::compile(&files, "main", &HEADER)
        .unwrap_or_else(|refused| panic!("expected compile ok:\n{}", refused.text(&files)));
    assert!(!plan.tables().uses_haptics(), "reading only dev.onLine must keep 3-field Device shape");
}

#[test]
fn placed_child_component_with_conditional_root_and_haptic_animator_loads_cleanly() {
    let source = r#"
keyframes pulse
  haptic
    0ms duration=30ms intensity=0.8

routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=close)

component Badge
  props
    show: boolean
  animator
    layer main
      entry
        to buzz
      state buzz animation="pulse"
  view
    if show
      box
        text "Active"

component Home
  props
    close: action
  view
    column
      Badge(show=true)
      button press=close
        text "Done"
"#;
    let files = [("main.pr", source)];
    let plan = primer_compile::compile(&files, "main", &HEADER)
        .unwrap_or_else(|refused| panic!("expected compile ok:\n{}", refused.text(&files)));
    assert!(plan.tables().uses_haptics());
    let encoded = primer_plan::bytes::encode_plan(plan.tables()).expect("encode v34 plan");
    let decoded = primer_plan::bytes::decode_plan(&encoded).expect("decode v34 plan");
    let loaded = primer_plan::Plan::load(decoded, &primer_plan::Provides::nothing())
        .expect("placed child component with conditional root + haptic animator must pass Plan::load without MotionTarget::File error");
    assert!(loaded.tables().uses_haptics());
}

#[test]
fn top_level_haptic_tokens_compile_across_files_and_lower_to_v35_and_map() {
    let brand = r#"
haptic confirm = "success" intensity=0.8
haptic tick = "selection"

haptic coin_burst
  0ms duration=20ms intensity=0.4
  80ms duration=35ms intensity=0.9

haptic pct_pulse
  0% duration=15ms intensity=0.3
  50% duration=25ms intensity=0.7
"#;

    let main = r#"
keyframes celebrate
  0ms opacity=0
  300ms opacity=1
  haptic "coin_burst"

keyframes burst_only
  haptic "coin_burst"

keyframes shimmer
  0% opacity=0.4
  100% opacity=1
  haptic "pct_pulse"

routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  action confirm_default
    haptic "confirm"
  action confirm_override
    haptic "confirm" intensity=0.4
  action tick_action
    haptic "tick"
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(confirm_default=confirm_default, confirm_override=confirm_override, tick_action=tick_action, close=close)

component Home
  props
    confirm_default: action
    confirm_override: action
    tick_action: action
    close: action
  view
    column
      text "Celebrate" animation="celebrate"
      text "Burst" animation="burst_only"
      text "Shimmer" animation="shimmer 400ms"
      button id="confirm_default" press=confirm_default
        text "Confirm Default"
      button id="confirm_override" press=confirm_override
        text "Confirm Override"
      button id="tick_btn" press=tick_action
        text "Tick"
      button id="close" press=close
        text "Close"
"#;

    let test_file = r#"
test "brand haptic tokens lower cleanly in actions and tests"
  event opened
  expect not haptic "confirm"
  tap "confirm_default"
  expect haptic "confirm"
  tap "confirm_override"
  expect haptic "confirm" intensity=0.4
  tap "tick_btn"
  expect haptic "tick"
  tap "close"
  expect ended
"#;

    let files = [("brand.pr", brand), ("main.pr", main), ("main.test.pr", test_file)];
    let (plan, tests) = primer_compile::compile_with_tests(&files, "main", &HEADER)
        .unwrap_or_else(|refused| panic!("compile_with_tests failed:\n{}", refused.text(&files)));

    // 1. Verify PRMP v35 round-trip & Plan::load.
    let tables = plan.tables();
    assert!(tables.uses_haptics(), "plan using brand.pr haptic tokens must set Tables::uses_haptics");
    let encoded = primer_plan::bytes::encode_plan(tables).expect("encode v35 plan");
    assert_eq!(u16::from_le_bytes([encoded[4], encoded[5]]), primer_plan::PLAN_FORMAT_VERSION);
    let decoded = primer_plan::bytes::decode_plan(&encoded).expect("decode v35 plan");
    let loaded = primer_plan::Plan::load(decoded, &primer_plan::Provides::nothing())
        .expect("compiled plan using brand.pr haptic tokens must pass Plan::load");
    assert!(loaded.tables().uses_haptics());

    // 2. Verify action bytecode lowered preset aliases and default/overridden intensities at compile time.
    let find_action_code = |name: &str| -> Vec<&primer_plan::Instr> {
        let row = tables
            .actions
            .iter()
            .find(|a| tables.string(a.name) == Some(name))
            .unwrap_or_else(|| panic!("missing action {name}"));
        let start = row.body.start as usize;
        let end = start + row.body.len as usize;
        tables.code[start..end].iter().collect()
    };

    let default_code = find_action_code("confirm_default");
    assert!(
        default_code.iter().any(|i| matches!(i, primer_plan::Instr::Text(id) if tables.string(*id) == Some("success"))),
        "confirm_default must resolve preset alias to \"success\": {default_code:?}"
    );
    assert!(
        default_code.iter().any(|i| matches!(i, primer_plan::Instr::Number(n) if (*n - 0.8).abs() < 1e-12)),
        "confirm_default must emit declared default intensity 0.8: {default_code:?}"
    );
    assert!(
        default_code.iter().any(|i| matches!(i, primer_plan::Instr::Haptic { has_intensity: true })),
        "confirm_default must emit Instr::Haptic {{ has_intensity: true }}: {default_code:?}"
    );

    let override_code = find_action_code("confirm_override");
    assert!(
        override_code.iter().any(|i| matches!(i, primer_plan::Instr::Text(id) if tables.string(*id) == Some("success"))),
        "confirm_override must resolve preset alias to \"success\": {override_code:?}"
    );
    assert!(
        override_code.iter().any(|i| matches!(i, primer_plan::Instr::Number(n) if (*n - 0.4).abs() < 1e-12)),
        "confirm_override must emit caller override intensity 0.4: {override_code:?}"
    );

    let tick_code = find_action_code("tick_action");
    assert!(
        tick_code.iter().any(|i| matches!(i, primer_plan::Instr::Text(id) if tables.string(*id) == Some("selection"))),
        "tick_action must resolve preset alias to \"selection\": {tick_code:?}"
    );
    assert!(
        tick_code.iter().any(|i| matches!(i, primer_plan::Instr::Haptic { has_intensity: false })),
        "tick_action without default intensity must emit Instr::Haptic {{ has_intensity: false }}: {tick_code:?}"
    );

    // 3. Verify KeyFrameHaptic motion parts were emitted for referenced keyframes tracks.
    let haptic_parts = tables
        .motion_parts
        .iter()
        .filter(|part| part.kind == primer_plan::KEYFRAME_HAPTIC_TYPE_KEY)
        .count();
    assert!(
        haptic_parts >= 6,
        "expected >= 6 KeyFrameHaptic parts across celebrate, burst_only, and shimmer, got {haptic_parts}"
    );

    // 4. Verify compiled test expectations resolved aliases cleanly.
    assert_eq!(tests.len(), 1);
    let acts: Vec<&primer_compile::Act> = tests[0].steps.iter().map(|s| &s.act).collect();
    assert!(
        acts.iter().any(|a| matches!(a, primer_compile::Act::ExpectNotHaptic { preset: Some(p) } if p == "success")),
        "expect not haptic \"confirm\" must resolve to \"success\": {acts:?}"
    );
    assert!(
        acts.iter().any(|a| matches!(a, primer_compile::Act::ExpectHaptic { preset, intensity: None } if preset == "success")),
        "expect haptic \"confirm\" must resolve to \"success\" matching any intensity: {acts:?}"
    );
    assert!(
        acts.iter().any(|a| matches!(a, primer_compile::Act::ExpectHaptic { preset, intensity: Some(i) } if preset == "success" && (*i - 0.4).abs() < 1e-4)),
        "expect haptic \"confirm\" intensity=0.4 must resolve to \"success\" at 0.4: {acts:?}"
    );
    assert!(
        acts.iter().any(|a| matches!(a, primer_compile::Act::ExpectHaptic { preset, intensity: None } if preset == "selection")),
        "expect haptic \"tick\" must resolve to \"selection\": {acts:?}"
    );

    // 5. Verify editor Map & JSON expose brand.pr haptics and keyframes references with accurate file extents.
    let checked = primer_compile::check(&files, "main")
        .unwrap_or_else(|refused| panic!("check failed:\n{}", refused.text(&files)));
    let (map, _) = primer_compile::emit_editor_map_and_lowering(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("emit_editor_map_and_lowering failed:\n{}", refused.text(&files)));
    let brand_file_idx = map
        .files
        .iter()
        .position(|f| f.path == "brand.pr")
        .expect("brand.pr in Map::files") as u32;
    assert_eq!(map.haptics.len(), 4, "expected 4 top-level haptics in Map::haptics");
    assert_eq!(map.haptics[0].name, "confirm");
    assert_eq!(map.haptics[0].at.file, brand_file_idx);
    match &map.haptics[0].kind {
        primer_compile::map::MapHapticKind::Preset { preset, intensity, .. } => {
            assert_eq!(preset, "success");
            assert_eq!(*intensity, Some(0.8));
        }
        other => panic!("expected Preset for confirm, got {other:?}"),
    }
    assert_eq!(map.haptics[2].name, "coin_burst");
    let map_coin_burst_pulses = match &map.haptics[2].kind {
        primer_compile::map::MapHapticKind::Pattern { timed, pulses } => {
            assert!(*timed);
            assert_eq!(pulses.len(), 2);
            assert_eq!(pulses[0].duration_ms, 20);
            assert_eq!(pulses[1].duration_ms, 35);
            pulses
        }
        other => panic!("expected Pattern for coin_burst, got {other:?}"),
    };

    // Shared immutable Arc storage: Checked keyframes track shares the exact allocation with Checked::haptics.
    let checked_coin_burst_pulses = checked
        .haptics
        .iter()
        .find_map(|h| match &h.body {
            primer_compile::checked::HapticDeclBody::Pattern { pulses, .. } if h.name.text == "coin_burst" => Some(pulses),
            _ => None,
        })
        .expect("coin_burst in Checked::haptics");
    let checked_celebrate_pulses = &checked
        .keyframes
        .iter()
        .find(|k| k.name.text == "celebrate")
        .expect("celebrate in Checked::keyframes")
        .haptic
        .as_ref()
        .expect("celebrate haptic track in Checked")
        .pulses;
    assert!(
        std::sync::Arc::ptr_eq(checked_coin_burst_pulses, checked_celebrate_pulses),
        "Checked::keyframes haptic pattern reference must share Arc<[HapticPulseDecl]> without cloning"
    );

    let kf_celebrate = map
        .keyframes
        .iter()
        .find(|k| k.name == "celebrate")
        .expect("celebrate in Map::keyframes");
    let kf_haptic = kf_celebrate.haptic.as_ref().expect("celebrate haptic track");
    assert_eq!(kf_haptic.reference.as_deref(), Some("coin_burst"));
    assert_eq!(kf_haptic.pulses.len(), 2);
    assert!(
        std::sync::Arc::ptr_eq(map_coin_burst_pulses, &kf_haptic.pulses),
        "MapKeyframes haptic pattern reference must share Arc<[MapHapticPulse]> with Map::haptics"
    );
    assert_eq!(
        kf_haptic.pulses[0].at.file, brand_file_idx,
        "inlined pulse extent must reference declaring file brand.pr"
    );

    let json = map.json();
    assert!(
        json.contains("\"haptics\":[") && json.contains("\"name\":\"confirm\"") && json.contains("\"reference\":\"coin_burst\""),
        "Map::json must serialize top-level haptics and keyframes reference: {json}"
    );

    // 6. Verify walk_file visits WalkKind::Haptic and child #haptic pulses, and hashes track.reference.
    let parsed_brand = primer_compile::read(brand);
    let walked = primer_compile::walk_file(&parsed_brand.file);
    let haptic_nodes: Vec<_> = walked.iter().filter(|w| w.kind == primer_compile::WalkKind::Haptic).collect();
    assert_eq!(haptic_nodes.len(), 4);
    assert_eq!(haptic_nodes[0].name, "confirm");
    assert_eq!(haptic_nodes[2].name, "coin_burst");
    let burst_idx = walked.iter().position(|w| w.kind == primer_compile::WalkKind::Haptic && w.name == "coin_burst").unwrap();
    let burst_pulses: Vec<_> = walked
        .iter()
        .filter(|w| w.kind == primer_compile::WalkKind::Frame && w.name == "#haptic" && w.parent == Some(burst_idx))
        .collect();
    assert_eq!(burst_pulses.len(), 2);

    let parsed_a = primer_compile::read("keyframes k\n  0ms opacity=0\n  haptic \"a\"\n");
    let parsed_b = primer_compile::read("keyframes k\n  0ms opacity=0\n  haptic \"b\"\n");
    assert_ne!(
        primer_compile::walk_file(&parsed_a.file)[0].subtree_hash,
        primer_compile::walk_file(&parsed_b.file)[0].subtree_hash,
        "changing keyframes haptic reference name must change subtree_hash"
    );
}

#[test]
fn top_level_haptic_token_refusals() {
    let base_app = r#"
event client tapped()

component App
  on tapped
    go
  action go
    haptic "light"
"#;

    let assert_refused = |label: &str, files: &[(&str, &str)], expected_id: &str| {
        let Err(refused) = primer_compile::check(files, "main") else {
            panic!("{label}: expected refusal `{expected_id}`, but check succeeded");
        };
        assert!(
            refused.refusals.iter().any(|r| r.id == expected_id),
            "{label}: expected `{expected_id}`, got:\n{}",
            refused.text(files)
        );
    };

    // 1. Shadowing a built-in preset name (Form A & Form B).
    assert_refused(
        "shadow built-in preset alias",
        &[("main.pr", &format!("haptic success = \"light\"\n{base_app}"))],
        "name.reserved",
    );
    assert_refused(
        "shadow built-in preset pattern",
        &[("main.pr", &format!("haptic buzz\n  0ms duration=20ms\n{base_app}"))],
        "name.reserved",
    );

    // 2. Duplicate top-level haptic name across files.
    assert_refused(
        "duplicate haptic across brand.pr and main.pr",
        &[
            ("brand.pr", "haptic confirm = \"success\"\n"),
            ("main.pr", &format!("haptic confirm = \"light\"\n{base_app}")),
        ],
        "haptic.twice",
    );

    // 3. Invalid preset in Form A alias (unknown & chained alias).
    assert_refused(
        "invalid preset in alias",
        &[("main.pr", &format!("haptic confirm = \"thunder\"\n{base_app}"))],
        "haptic.preset",
    );
    assert_refused(
        "chained alias refused",
        &[("main.pr", &format!("haptic first_tap = \"light\"\nhaptic second_tap = \"first_tap\"\n{base_app}"))],
        "haptic.preset",
    );

    // 4. Out-of-range and non-numeric intensity in Form A alias.
    assert_refused(
        "intensity > 1 in alias",
        &[("main.pr", &format!("haptic confirm = \"success\" intensity=1.5\n{base_app}"))],
        "haptic.intensity",
    );
    assert_refused(
        "negative intensity in alias",
        &[("main.pr", &format!("haptic confirm = \"success\" intensity=-0.1\n{base_app}"))],
        "haptic.intensity",
    );
    assert_refused(
        "non-numeric intensity in alias",
        &[("main.pr", &format!("haptic confirm = \"success\" intensity=\"loud\"\n{base_app}"))],
        "haptic.intensity",
    );

    // 5. Empty Form B pattern block.
    assert_refused(
        "empty Form B pattern",
        &[("main.pr", &format!("haptic coin_burst\n{base_app}"))],
        "syntax.nothing_beneath",
    );

    // 6. Mixed units & overlapping pulses in Form B.
    assert_refused(
        "mixed units in Form B pattern",
        &[("main.pr", &format!("haptic bad_mix\n  0ms duration=20ms\n  50% duration=20ms\n{base_app}"))],
        "keyframes.mixed",
    );
    assert_refused(
        "overlapping pulses in Form B pattern",
        &[("main.pr", &format!("haptic bad_overlap\n  0ms duration=50ms\n  20ms duration=20ms\n{base_app}"))],
        "haptic.overlap",
    );

    // 7. Invoking multi-pulse pattern in an action or test.
    assert_refused(
        "multi-pulse pattern in action",
        &[(
            "main.pr",
            r#"
haptic coin_burst
  0ms duration=20ms intensity=0.5

event client tapped()

component App
  on tapped
    go
  action go
    haptic "coin_burst"
"#,
        )],
        "haptic.preset",
    );
    assert_refused(
        "multi-pulse pattern in expect haptic",
        &[
            (
                "main.pr",
                &format!("haptic coin_burst\n  0ms duration=20ms\n{base_app}"),
            ),
            (
                "main.test.pr",
                "test \"bad\"\n  event tapped\n  expect haptic \"coin_burst\"\n",
            ),
        ],
        "haptic.preset",
    );

    // 8. Unknown name, preset alias, duplicate track, and unit mismatch inside `keyframes`.
    let kf_shell = |brand_src: &str, kf_src: &str| {
        let main_src = format!(
            "{kf_src}\nroutes nav\n  home \"/\"\nevent client opened()\ncomponent App\n  on opened\n    open\n  action open\n    nav = push(nav, path(\"home\"))\n  action close\n    exit\n  view\n    for e in stack(nav) key=e.id\n      Home(close=close)\ncomponent Home\n  props\n    close: action\n  view\n    column\n      text \"Hi\" animation=\"k 300ms\"\n      button press=close\n        text \"Close\"\n"
        );
        (brand_src.to_string(), main_src)
    };

    let (b, m) = kf_shell("", "keyframes k\n  0ms opacity=0\n  300ms opacity=1\n  haptic \"nope\"\n");
    assert_refused("unknown pattern in keyframes", &[("brand.pr", &b), ("main.pr", &m)], "haptic.pattern");

    let (b, m) = kf_shell("haptic confirm = \"success\"\n", "keyframes k\n  0ms opacity=0\n  300ms opacity=1\n  haptic \"confirm\"\n");
    assert_refused("preset alias in keyframes", &[("brand.pr", &b), ("main.pr", &m)], "haptic.pattern");

    let (b, m) = kf_shell(
        "haptic coin_burst\n  0ms duration=20ms\n",
        "keyframes k\n  0ms opacity=0\n  300ms opacity=1\n  haptic\n    0ms duration=20ms\n  haptic \"coin_burst\"\n",
    );
    assert_refused("inline + ref duplicate haptic track in keyframes", &[("brand.pr", &b), ("main.pr", &m)], "haptic.heading_twice");

    let (b, m) = kf_shell(
        "haptic pct_pulse\n  0% duration=20ms\n",
        "keyframes k\n  0ms opacity=0\n  300ms opacity=1\n  haptic \"pct_pulse\"\n",
    );
    assert_refused("percent pattern in timed keyframes", &[("brand.pr", &b), ("main.pr", &m)], "keyframes.mixed");

    let (b, m) = kf_shell(
        "haptic coin_burst\n  0ms duration=20ms\n",
        "keyframes k\n  0% opacity=0\n  100% opacity=1\n  haptic \"coin_burst\"\n",
    );
    assert_refused("timed pattern in percent keyframes", &[("brand.pr", &b), ("main.pr", &m)], "keyframes.mixed");
}

#[test]
fn top_level_haptic_conditional_and_match_alias_resolution() {
    let brand_src = r#"
haptic confirm = "success" intensity=0.8
haptic tap = "light" intensity=0.4
haptic plain = "selection"

haptic coin_burst
  0ms duration=20ms intensity=0.5
"#;
    let main_src = r#"
event client go(flag: boolean, picked: option<string>)

component App
  on go
    run_all

  action run_all(flag: boolean, picked: option<string>)
    haptic flag ? "confirm" : "error"
    haptic flag ? "confirm" : "tap"
    haptic flag ? "confirm" : "error" intensity=0.25
    haptic flag ? "plain" : "warning"
    haptic (match picked { case none => "confirm", case some(v) => v == "x" ? "tap" : "error" })
"#;
    let files = [("brand.pr", brand_src), ("main.pr", main_src)];
    let checked = primer_compile::check(&files, "main")
        .unwrap_or_else(|refused| panic!("check failed:\n{}", refused.text(&files)));
    let app = checked.components.iter().find(|c| c.name.text == "App").expect("App component");
    let action = app.actions.iter().find(|a| a.name.text == "run_all").expect("run_all action");
    assert_eq!(action.steps.len(), 5);

    // Step 0: `flag ? "confirm" : "error"` -> rewrites `"confirm"` to `"success"` and synthesizes `flag ? 0.8 : 1.0`.
    match &action.steps[0] {
        primer_compile::checked::Step::Haptic { preset, intensity, .. } => {
            match &preset.kind {
                primer_compile::checked::ExprKind::If { then, otherwise, .. } => {
                    assert_eq!(then.kind, primer_compile::checked::ExprKind::Text("success".to_owned()));
                    assert_eq!(otherwise.kind, primer_compile::checked::ExprKind::Text("error".to_owned()));
                }
                other => panic!("expected If preset, got {other:?}"),
            }
            match &intensity.as_ref().expect("synthesized conditional intensity").kind {
                primer_compile::checked::ExprKind::If { then, otherwise, .. } => {
                    assert_eq!(then.kind, primer_compile::checked::ExprKind::Number(0.8));
                    assert_eq!(otherwise.kind, primer_compile::checked::ExprKind::Number(1.0));
                }
                other => panic!("expected If intensity, got {other:?}"),
            }
        }
        other => panic!("expected Step::Haptic at 0, got {other:?}"),
    }

    // Step 1: `flag ? "confirm" : "tap"` -> `"success"` / `"light"` with `0.8` / `0.4`.
    match &action.steps[1] {
        primer_compile::checked::Step::Haptic { preset, intensity, .. } => {
            match &preset.kind {
                primer_compile::checked::ExprKind::If { then, otherwise, .. } => {
                    assert_eq!(then.kind, primer_compile::checked::ExprKind::Text("success".to_owned()));
                    assert_eq!(otherwise.kind, primer_compile::checked::ExprKind::Text("light".to_owned()));
                }
                other => panic!("expected If preset, got {other:?}"),
            }
            match &intensity.as_ref().expect("synthesized dual-alias intensity").kind {
                primer_compile::checked::ExprKind::If { then, otherwise, .. } => {
                    assert_eq!(then.kind, primer_compile::checked::ExprKind::Number(0.8));
                    assert_eq!(otherwise.kind, primer_compile::checked::ExprKind::Number(0.4));
                }
                other => panic!("expected If intensity, got {other:?}"),
            }
        }
        other => panic!("expected Step::Haptic at 1, got {other:?}"),
    }

    // Step 2: explicit `intensity=0.25` overrides alias defaults while still rewriting `"confirm"` -> `"success"`.
    match &action.steps[2] {
        primer_compile::checked::Step::Haptic { preset, intensity, .. } => {
            match &preset.kind {
                primer_compile::checked::ExprKind::If { then, otherwise, .. } => {
                    assert_eq!(then.kind, primer_compile::checked::ExprKind::Text("success".to_owned()));
                    assert_eq!(otherwise.kind, primer_compile::checked::ExprKind::Text("error".to_owned()));
                }
                other => panic!("expected If preset, got {other:?}"),
            }
            assert_eq!(
                intensity.as_ref().map(|e| &e.kind),
                Some(&primer_compile::checked::ExprKind::Number(0.25))
            );
        }
        other => panic!("expected Step::Haptic at 2, got {other:?}"),
    }

    // Step 3: alias without declared intensity leaves `intensity == None`.
    match &action.steps[3] {
        primer_compile::checked::Step::Haptic { preset, intensity, .. } => {
            match &preset.kind {
                primer_compile::checked::ExprKind::If { then, otherwise, .. } => {
                    assert_eq!(then.kind, primer_compile::checked::ExprKind::Text("selection".to_owned()));
                    assert_eq!(otherwise.kind, primer_compile::checked::ExprKind::Text("warning".to_owned()));
                }
                other => panic!("expected If preset, got {other:?}"),
            }
            assert!(intensity.is_none(), "no branch alias carries default intensity");
        }
        other => panic!("expected Step::Haptic at 3, got {other:?}"),
    }

    // Step 4: nested `match` + `if` synthesizes matching `Match` intensity tree.
    match &action.steps[4] {
        primer_compile::checked::Step::Haptic { intensity, .. } => {
            assert!(
                matches!(
                    intensity.as_ref().map(|e| &e.kind),
                    Some(primer_compile::checked::ExprKind::Match { cases, .. }) if cases.len() == 2
                ),
                "expected Match intensity for match preset: {intensity:?}"
            );
        }
        other => panic!("expected Step::Haptic at 4, got {other:?}"),
    }

    // Emit plan and confirm raw alias names never leak into plan string table.
    let emitted = primer_compile::emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("emit failed:\n{}", refused.text(&files)));
    let strings: Vec<&str> = emitted.plan.tables().strings.iter().map(String::as_str).collect();
    assert!(strings.contains(&"success"));
    assert!(strings.contains(&"light"));
    assert!(strings.contains(&"selection"));
    assert!(!strings.contains(&"confirm"), "alias `confirm` leaked into emitted plan: {strings:?}");
    assert!(!strings.contains(&"tap"), "alias `tap` leaked into emitted plan: {strings:?}");
    assert!(!strings.contains(&"plain"), "alias `plain` leaked into emitted plan: {strings:?}");

    // Refusals: multi-pulse pattern, unknown literal, or invalid enum in conditional branches.
    let assert_refused = |label: &str, body: &str| {
        let src = format!(
            "event client go(flag: boolean, picked: option<string>, k: enum<\"light\", \"bogus\">)\ncomponent App\n  on go\n    act\n  action act(flag: boolean, picked: option<string>, k: enum<\"light\", \"bogus\">)\n    {body}\n"
        );
        let f = [("brand.pr", brand_src), ("main.pr", src.as_str())];
        let err = primer_compile::check(&f, "main")
            .expect_err(&format!("{label}: expected haptic.preset refusal"));
        assert!(
            err.refusals.iter().any(|r| r.id == "haptic.preset"),
            "{label}: expected haptic.preset, got:\n{}",
            err.text(&f)
        );
    };
    assert_refused("pattern in if branch", "haptic flag ? \"coin_burst\" : \"error\"");
    assert_refused("unknown literal in if branch", "haptic flag ? \"confirm\" : \"thunder\"");
    assert_refused(
        "pattern in match branch",
        "haptic (match picked { case none => \"coin_burst\", case some(v) => v == \"x\" ? \"error\" : \"light\" })",
    );
    assert_refused("invalid enum in if branch", "haptic flag ? k : \"confirm\"");
}

#[test]
fn action_only_experience_exposes_haptics_and_files_in_editor_maps() {
    let brand_src = r#"
haptic confirm = "success" intensity=0.8
"#;
    let main_src = r#"
event client ping()

component App
  on ping
    go
  action go
    haptic "confirm"
"#;
    let files = [("brand.pr", brand_src), ("main.pr", main_src)];
    let checked = primer_compile::check(&files, "main")
        .unwrap_or_else(|refused| panic!("check failed:\n{}", refused.text(&files)));

    let host = primer_compile::emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("emit_for_host failed:\n{}", refused.text(&files)));
    let (editor_map, _) = primer_compile::emit_editor_map_and_lowering(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("emit_editor_map_and_lowering failed:\n{}", refused.text(&files)));

    for (label, map) in [("emit_for_host", &host.map), ("emit_editor_map_and_lowering", &editor_map)] {
        assert!(map.components.is_empty(), "{label}: expected action-only experience with empty components");
        assert_eq!(map.haptics.len(), 1, "{label}: expected 1 haptic in Map::haptics");
        assert_eq!(map.haptics[0].name, "confirm");
        let file_idx = map.haptics[0].at.file as usize;
        assert_eq!(
            map.files.get(file_idx).map(|f| f.path.as_str()),
            Some("brand.pr"),
            "{label}: haptic.at.file ({file_idx}) must resolve to brand.pr in Map::files: {:?}",
            map.files
        );
    }
}

#[test]
fn haptic_pattern_unit_mismatch_and_repeated_reference_metering() {
    // 1. Unit mismatch must fail BEFORE cloning or charging pattern pulse count,
    //    so mismatching against a large pattern does not multiply work by `blocks * pulses`.
    let build_mismatch = |pulse_count: usize, block_count: usize| {
        let mut brand = String::from("haptic big\n");
        for i in 0..pulse_count {
            let at = i * 20;
            brand.push_str(&format!("  {at}ms duration=5ms intensity=0.5\n"));
        }
        let mut main = String::new();
        for b in 0..block_count {
            main.push_str(&format!("keyframes pct_{b}\n  0% opacity=0\n  100% opacity=1\n  haptic \"big\"\n\n"));
        }
        main.push_str("event client ping()\ncomponent App\n  on ping\n    go\n  action go\n    haptic \"light\"\n");
        (brand, main)
    };

    let (brand_small, main_small) = build_mismatch(2, 25);
    let (res_small, work_small) = primer_compile::check_with_work(
        &[("brand.pr", &brand_small), ("main.pr", &main_small)],
        "main",
    );
    let err_small = res_small.expect_err("small mismatch must fail");
    assert!(err_small.refusals.iter().any(|r| r.id == "keyframes.mixed"));

    let (brand_large, main_large) = build_mismatch(400, 25);
    let (res_large, work_large) = primer_compile::check_with_work(
        &[("brand.pr", &brand_large), ("main.pr", &main_large)],
        "main",
    );
    let err_large = res_large.expect_err("large mismatch must fail");
    assert!(err_large.refusals.iter().any(|r| r.id == "keyframes.mixed"));
    assert!(!work_large.exhausted(), "unit mismatch must not exhaust work budget: {work_large:?}");

    // Checking the 400-pulse declaration itself takes O(400) work, NOT O(25 * 400).
    let per_extra_pulse = (work_large.spent.saturating_sub(work_small.spent)) as f64 / 398.0;
    assert!(
        per_extra_pulse < 20.0,
        "unit mismatch appears to scale with blocks * pulses (delta={}, small={}, large={})",
        work_large.spent.saturating_sub(work_small.spent),
        work_small.spent,
        work_large.spent
    );

    // 2. Repeated matching references charge `pulses.len()` per reference BEFORE cloning,
    //    so a quadratic `blocks * pulses` bomb stops cleanly with `limit.work` inside budget.
    let mut bomb_brand = String::from("haptic giant\n");
    for i in 0..6_000 {
        let at = i * 20;
        bomb_brand.push_str(&format!("  {at}ms duration=5ms\n"));
    }
    let mut bomb_main = String::new();
    for b in 0..6_000 {
        bomb_main.push_str(&format!("keyframes k{b}\n  0ms opacity=0\n  haptic \"giant\"\n"));
    }
    bomb_main.push_str("event client ping()\ncomponent App\n  on ping\n    go\n  action go\n    haptic \"light\"\n");
    let (res_bomb, work_bomb) = primer_compile::check_with_work(
        &[("brand.pr", &bomb_brand), ("main.pr", &bomb_main)],
        "main",
    );
    let Err(err_bomb) = res_bomb else {
        panic!("quadratic pattern-copy bomb must hit limit.work, got Ok (work={work_bomb:?})");
    };
    assert!(work_bomb.exhausted(), "expected exhausted work budget: {work_bomb:?}");
    assert!(
        err_bomb.refusals.iter().any(|r| r.id == "limit.work"),
        "expected limit.work refusal, got: {:?}",
        err_bomb.refusals.iter().map(|r| r.id).collect::<Vec<_>>()
    );
}

#[test]
fn haptic_named_failure_does_not_shadow_builtin_failure_shape_in_map() {
    let main_src = r#"
haptic Failure = "error" intensity=0.9

routes nav
  home "/home"

event client started()

component App
  state err: option<Failure> = none
  on started
    open
  action open
    haptic "Failure"
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home(err=err)

component Home
  props
    err: option<Failure>
  view
    column
      if err != none
        text "err"
"#;
    let files = [("main.pr", main_src)];
    let checked = primer_compile::check(&files, "main")
        .unwrap_or_else(|refused| panic!("check failed:\n{}", refused.text(&files)));
    let host = primer_compile::emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("emit_for_host failed:\n{}", refused.text(&files)));
    let map = &host.map;

    let main_file = map
        .files
        .iter()
        .position(|f| !f.shipped && f.path == "main.pr")
        .expect("main.pr in Map::files") as u32;
    let builtin_failure = map
        .shapes
        .iter()
        .find(|s| s.name == "Failure" && map.files[s.file as usize].shipped)
        .expect("built-in Failure shape in Map::shapes");
    assert!(
        builtin_failure.in_files.contains(&main_file),
        "haptic `Failure` must NOT shadow built-in shape `Failure` in main.pr: in_files={:?}, main_file={main_file}",
        builtin_failure.in_files
    );
    assert!(
        map.haptics.iter().any(|h| h.name == "Failure"),
        "haptic `Failure` must still appear in Map::haptics"
    );
}

#[test]
fn swipe_mode_throw_threshold_and_cross_axis_emit_drag_source_properties() {
    let make_page = |swipe_attrs: &str| {
        format!(
            "keyframes tilt\n  0% opacity=0.4\n  100% opacity=1\n\ncomponent Page\n  props\n    close: action\n  state count = 0\n  action accept\n    count = count + 1\n  action skip\n    count = count - 1\n  view\n    column height=\"100%\"\n      box id=\"card\" {swipe_attrs}\n        text \"Card\"\n      button press=close\n        text \"Close\"\n"
        )
    };

    // 1. Throw mode with custom threshold and cross-axis tracking.
    let throw_src = make_page(
        "swiperight=accept swipeleft=skip swipe-mode=\"throw\" swipe-threshold=110 drag-cross-axis=0.45 -primer-drag-timeline=\"--swipe x\"",
    );
    let r = Board::of(&scene(&throw_src));
    let drags = r.of_type("DragSourceBase");
    assert_eq!(drags.len(), 1, "one DragSource record");
    let drag = drags[0];
    assert_eq!(r.number(drag, "mode"), Some(1.0), "throw mode -> 1");
    assert_eq!(r.number(drag, "threshold"), Some(110.0), "custom swipe-threshold emitted");
    assert_eq!(r.number(drag, "travel"), Some(110.0), "travel matches swipe-threshold");
    assert_eq!(r.number(drag, "crossAxis"), Some(f64::from(0.45_f32)), "drag-cross-axis emitted");

    // 2. Default tug mode with custom threshold only.
    let tug_src = make_page("swiperight=accept swipe-mode=\"tug\" swipe-threshold=90");
    let r2 = Board::of(&scene(&tug_src));
    let drag2 = r2.of_type("DragSourceBase")[0];
    assert_eq!(r2.number(drag2, "mode"), None, "default tug mode omits explicit mode property");
    assert_eq!(r2.number(drag2, "threshold"), Some(90.0), "custom threshold emitted");
    assert_eq!(r2.number(drag2, "travel"), Some(90.0), "travel matches threshold");
    assert_eq!(r2.number(drag2, "crossAxis"), None, "omitted cross-axis uses runtime default");

    // 3. Refusals: invalid values and writing swipe attributes without swipe handlers.
    for (label, attrs) in [
        ("swipe-mode without swipe handler", "swipe-mode=\"throw\""),
        ("swipe-threshold without swipe handler", "swipe-threshold=100"),
        ("drag-cross-axis without swipe handler", "drag-cross-axis=0.3"),
        ("invalid swipe-mode word", "swiperight=accept swipe-mode=\"fling\""),
        ("zero swipe-threshold", "swiperight=accept swipe-threshold=0"),
        ("negative swipe-threshold", "swiperight=accept swipe-threshold=-12"),
        ("f32 overflow swipe-threshold", "swiperight=accept swipe-threshold=1e300"),
        ("f32 underflow swipe-threshold", "swiperight=accept swipe-threshold=1e-300"),
        ("drag-cross-axis above 1", "swiperight=accept drag-cross-axis=1.5"),
        ("negative drag-cross-axis", "swiperight=accept drag-cross-axis=-0.1"),
    ] {
        let bad = make_page(attrs);
        let files = [("main.pr", MAIN), ("page.pr", bad.as_str())];
        let err = primer_compile::check(&files, "main")
            .expect_err(&format!("{label} must be refused"));
        assert!(!err.refusals.is_empty(), "{label} produced no refusals");
    }
}

/// A single inline `<svg>` mascot rig whose inner `<g>` and `<path>` parts are
/// driven by a component `animator` (`blend by=mood`, `mix`, `additive=true`
/// layer, `trigger`, `random=true`, transform/opacity/fill/stroke/stroke-width/
/// trim-start/trim-end/multi-state `d` morph) compiles with 0 refusals and 0
/// warnings, separating the origin node for animator-driven `translate`.
#[test]
fn svg_mascot_single_svg_animator_blend_mix_additive_trigger_random_and_d_morph_compiles_cleanly() {
    let page = r##"keyframes mood_calm
  "head"
    0ms rotate=0 translate="0 0"
    400ms rotate=4 translate="0 -2"
  "mouth"
    0ms d="M 38 42 Q 50 42 62 42" stroke=#334155 stroke-width=3
    400ms d="M 38 42 Q 50 44 62 42" stroke=#334155 stroke-width=3

keyframes mood_happy
  "head"
    0ms rotate=12 translate="0 -6"
    400ms rotate=18 translate="0 -8"
  "mouth"
    0ms d="M 38 40 Q 50 54 62 40" stroke=#16a34a stroke-width=4
    400ms d="M 38 39 Q 50 56 62 39" stroke=#16a34a stroke-width=4

keyframes wing_rest
  "wing_left"
    0ms rotate=0 opacity=0.9
    300ms rotate=-6 opacity=1
  "scarf"
    0ms trim-start=0 trim-end=0.6 fill=#f97316
    300ms trim-start=0 trim-end=1 fill=#fb923c

keyframes wing_flap
  "wing_left"
    0ms rotate=-25 opacity=1
    300ms rotate=15 opacity=0.8
  "scarf"
    0ms trim-start=0.1 trim-end=0.9 fill=#ea580c
    300ms trim-start=0 trim-end=1 fill=#f97316

keyframes boop_a
  "head"
    0ms rotate=0 translate="0 0" scale=1
    100ms rotate=-14 translate="0 -5" scale=1.08
    200ms rotate=0 translate="0 0" scale=1

keyframes boop_b
  "head"
    0ms rotate=0 translate="0 0"
    100ms rotate=14 translate="0 -3"
    200ms rotate=0 translate="0 0"

component Page
  props
    close: action

  state mood = 0.5
  state flap_w = 0.4

  action boop_now
    fire boop

  animator
    trigger boop
    layer body
      entry
        to mood_blend
      blend mood_blend by=mood
        0 animation="mood_calm infinite"
        1 animation="mood_happy infinite"
    layer wings
      entry
        to wing_mix
      mix wing_mix
        animation="wing_rest infinite" weight=1
        animation="wing_flap infinite" weight=flap_w
    layer react additive=true
      entry
        to idle
      state idle random=true
        to react_a on=boop weight=2
        to react_b on=boop weight=1
      state react_a animation="boop_a"
        to idle exit-time=100%
      state react_b animation="boop_b"
        to idle exit-time=100%

  view
    column gap=12
      svg id="mascot" viewBox="0 0 100 100" width=120 height=120
        g id="wing_left" transform-origin="25 55"
          path d="M 25 55 L 8 45 L 14 68 Z" fill=#f59e0b
        g id="head" transform-origin="50 35"
          circle cx=50 cy=35 r=22 fill=#fbbf24
          path id="mouth" d="M 38 42 Q 50 42 62 42" fill="none" stroke=#334155 stroke-width=3
        path id="scarf" d="M 30 60 L 70 60" fill=#f97316 stroke=#ea580c stroke-width=4 trim-start=0 trim-end=1
      button press=boop_now
        text "Boop"
      button press=close
        text "Close"
"##;
    let files = [("main.pr", MAIN), ("page.pr", page)];
    let checked = primer_compile::check(&files, "main").expect("single-svg mascot rig must check cleanly");
    let (emitted, warnings) = primer_compile::emit_with_warnings(&checked, &files, &HEADER);
    let (plan, _, _, _) = emitted.expect("single-svg mascot rig must emit cleanly");
    assert!(warnings.warnings.is_empty(), "expected 0 warnings, got {:?}", warnings.warnings);
    assert!(!plan.tables().motions.is_empty(), "animator lowers to command-route motion");
    // Verify `head` has `separate_origin = true` (since non-zero origin (50, 35)
    // and animator keys `translate` on it).
    let page_comp = checked
        .components
        .iter()
        .find(|c| c.name.text == "Page")
        .expect("Page component");
    let mut found_head = false;
    let mut stack = vec![&page_comp.view[0]];
    while let Some(node) = stack.pop() {
        if let primer_compile::checked::ViewNode::Element(el) = node {
            if let Some(svg) = &el.svg {
                let mut parts: Vec<_> = svg.parts.iter().collect();
                while let Some(part) = parts.pop() {
                    if part.id.as_ref().is_some_and(|i| i.text == "head") {
                        let moved = part.part.as_ref().and_then(|p| p.moved.as_ref()).expect("head is moved");
                        assert!(moved.separate_origin, "head must separate static origin for additive animator translate");
                        found_head = true;
                    }
                    if let Some(p) = &part.part {
                        parts.extend(&p.parts);
                    }
                }
            }
            stack.extend(&el.children);
        }
    }
    assert!(found_head, "located head part in checked AST");
}

/// Invalid properties on inner SVG parts (box looks like `background-color` or
/// `width`, ranged headings keying `visibility`, or `d` on `<g>`) still produce
/// accurate refusals when targeted from a component `animator` or outer box.
#[test]
fn svg_part_invalid_properties_from_animator_or_outer_box_refuse_cleanly() {
    let make_animator_page = |heading_line: &str, keys: &str| {
        format!(
            "keyframes bad\n  {heading_line}\n    0ms {keys}\n    200ms {keys}\n\ncomponent Page\n  props\n    close: action\n  animator\n    layer main\n      entry\n        to play\n      state play animation=\"bad\"\n  view\n    column\n      svg viewBox=\"0 0 100 100\" width=100\n        g id=\"head\" transform-origin=\"50 50\"\n          circle id=\"eye\" cx=50 cy=50 r=10 fill=#ffffff\n      button press=close\n        text \"Close\"\n"
        )
    };

    // 1. Box look `background-color` on `<circle>` via animator -> `svg.part_property` suggesting `fill`.
    let found = refusals(&make_animator_page("\"eye\"", "background-color=#ff0000"));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "svg.part_property");
    assert!(found[0].1.contains("takes `fill`"), "{found:?}");

    // 2. Box geometry `border-radius` on `<g>` via animator -> `svg.part_property`.
    let found = refusals(&make_animator_page("\"head\"", "border-radius=8"));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "svg.part_property");
    assert!(found[0].1.contains("has no box"), "{found:?}");

    // 3. Ranged heading (`from=` / `to=` -> `visibility`) on part via animator -> `svg.part_property`.
    let found = refusals(&make_animator_page("\"eye\" from=0ms to=100ms", "opacity=1"));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "svg.part_property");
    assert!(found[0].1.contains("only for a stretch of the block"), "{found:?}");

    // 4. `d` on `<g>` via animator -> `keyframes.d_on_shape`.
    let found = refusals(&make_animator_page("\"head\"", "d=\"M 0 0 L 10 10\""));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "keyframes.d_on_shape");

    // 5. Same box property refused from outer `<column animation=...>`.
    let outer = "keyframes bad\n  \"eye\"\n    0ms background-color=#ff0000\n    200ms background-color=#00ff00\n\ncomponent Page\n  props\n    close: action\n  view\n    column animation=\"bad\"\n      svg viewBox=\"0 0 100 100\" width=100\n        circle id=\"eye\" cx=50 cy=50 r=10 fill=#ffffff\n      button press=close\n        text \"Close\"\n";
    let found = refusals(outer);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "svg.part_property");
}

/// Duplicate IDs inside `<svg>` or colliding with outer component element IDs
/// are cleanly refused with `id.twice`.
#[test]
fn svg_part_duplicate_and_colliding_ids_are_refused() {
    let dup_inside = "component Page\n  props\n    close: action\n  view\n    column\n      svg viewBox=\"0 0 100 100\" width=100\n        g id=\"head\"\n          circle id=\"head\" cx=50 cy=50 r=10 fill=#ffffff\n      button press=close\n        text \"Close\"\n";
    let found = refusals(dup_inside);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "id.twice");

    let collide_outer = "component Page\n  props\n    close: action\n  view\n    column id=\"head\"\n      svg viewBox=\"0 0 100 100\" width=100\n        g id=\"head\"\n          circle cx=50 cy=50 r=10 fill=#ffffff\n      button press=close\n        text \"Close\"\n";
    let found = refusals(collide_outer);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "id.twice");
}

/// An SVG part inside an inline `for` body cannot be targeted across the row
/// boundary by a component `animator` (`keyframes.heading_use`), while a player
/// inside the same `for` body joins it cleanly.
#[test]
fn svg_part_inside_inline_for_respects_row_boundary() {
    let across_row = r##"keyframes pulse
  "dot"
    0ms opacity=0.3
    200ms opacity=1

component Page
  props
    close: action
  state items = ["a", "b"]
  animator
    layer main
      entry
        to run
      state run animation="pulse infinite"
  view
    column
      for item in items key=item
        svg viewBox="0 0 24 24" width=24
          circle id="dot" cx=12 cy=12 r=6 fill=#ffffff
      button press=close
        text "Close"
"##;
    let found = refusals(across_row);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "keyframes.heading_use");

    let inside_row = r##"keyframes pulse
  "dot"
    0ms opacity=0.3
    200ms opacity=1

component Page
  props
    close: action
  state items = ["a", "b"]
  view
    column
      for item in items key=item
        box animation="pulse infinite"
          svg viewBox="0 0 24 24" width=24
            circle id="dot" cx=12 cy=12 r=6 fill=#ffffff
      button press=close
        text "Close"
"##;
    let files = [("main.pr", MAIN), ("page.pr", inside_row)];
    primer_compile::check(&files, "main").expect("player inside same inline `for` body joins inner SVG part cleanly");
}

/// Outer `-primer-exit-animation` targeting inner SVG parts and a `transferable`
/// single-`<svg>` mascot component paired via `shared-element=` both compile
/// cleanly with zero warnings.
#[test]
fn svg_part_targeted_by_outer_exit_animation_and_transferable_mascot() {
    let exit_page = r##"keyframes leave_rig
  "card"
    0ms opacity=1
    200ms opacity=0
  "head"
    0ms rotate=0
    200ms rotate=25
  "mouth"
    0ms fill=#16a34a
    200ms fill=#dc2626

component Page
  props
    close: action
  state show = true
  view
    column
      if show
        column id="card" -primer-exit-animation="leave_rig"
          svg viewBox="0 0 100 100" width=100
            g id="head" transform-origin="50 50"
              circle cx=50 cy=50 r=20 fill=#fbbf24
              path id="mouth" d="M 40 55 L 60 55" fill=#16a34a
      button press=close
        text "Close"
"##;
    let files = [("main.pr", MAIN), ("page.pr", exit_page)];
    let checked = primer_compile::check(&files, "main").expect("outer exit animation targeting SVG parts must check");
    let (emitted, warnings) = primer_compile::emit_with_warnings(&checked, &files, &HEADER);
    let (plan, _, _, _) = emitted.expect("outer exit animation targeting SVG parts must emit");
    assert!(warnings.warnings.is_empty(), "expected 0 warnings, got {:?}", warnings.warnings);
    assert!(!plan.tables().exit_animations.is_empty(), "exit animation emitted");

    let transferable_main = r##"keyframes idle
  "head"
    0ms rotate=-6
    400ms rotate=6

keyframes excited
  "head"
    0ms rotate=15 translate="0 -5"
    400ms rotate=-15 translate="0 0"

routes nav
  one "/"
  two "/two"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("one"))
  action next
    nav = push(nav, path("two"))
  view
    for e in stack(nav) key=e.id
      if e.name == "one"
        PageOne(next=next)
      if e.name == "two"
        PageTwo

component Mascot transferable
  props
    mood: number
  animator
    layer body
      entry
        to mood_blend
      blend mood_blend by=mood
        0 animation="idle infinite"
        1 animation="excited infinite"
  view
    svg viewBox="0 0 100 100" width=100 height=100
      g id="head" transform-origin="50 50"
        circle cx=50 cy=50 r=20 fill=#fbbf24

component PageOne
  props
    next: action
  view
    column
      Mascot(mood=0) shared-element="hero_mascot"
      button press=next
        text "Next"

component PageTwo
  view
    column
      Mascot(mood=1) shared-element="hero_mascot"
"##;
    let t_files = [("main.pr", transferable_main)];
    let checked = primer_compile::check(&t_files, "main").expect("transferable SVG mascot must check");
    let (emitted, warnings) = primer_compile::emit_with_warnings(&checked, &t_files, &HEADER);
    let _ = emitted.expect("transferable SVG mascot must emit");
    assert!(warnings.warnings.is_empty(), "expected 0 warnings on transferable SVG mascot, got {:?}", warnings.warnings);
}

/// Mixing a non-animator animation with an `animator` on the same SVG part
/// property (directly or via inherited paint) is cleanly refused.
#[test]
fn svg_part_animator_conflict_with_own_or_inherited_non_animator_paint_refuses() {
    let direct_overlap = r##"keyframes spin_own
  0ms rotate=0
  200ms rotate=10

keyframes spin_anim
  "head"
    0ms rotate=0
    200ms rotate=20

component Page
  props
    close: action
  animator
    layer main
      entry
        to go
      state go animation="spin_anim infinite"
  view
    column
      svg viewBox="0 0 100 100" width=100
        g id="head" transform-origin="50 50" animation="spin_own infinite"
          circle cx=50 cy=50 r=15 fill=#fbbf24
      button press=close
        text "Close"
"##;
    let found = refusals(direct_overlap);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "keyframes.heading_overlap");

    let inherited_paint = r##"keyframes group_red
  0ms fill=#ff0000
  200ms fill=#00ff00

keyframes anim_blue
  "eye"
    0ms fill=#0000ff
    200ms fill=#ffffff

component Page
  props
    close: action
  animator
    layer main
      entry
        to go
      state go animation="anim_blue infinite"
  view
    column
      svg viewBox="0 0 100 100" width=100
        g fill=#ff0000 animation="group_red infinite"
          circle id="eye" cx=50 cy=50 r=15
      button press=close
        text "Close"
"##;
    let found = refusals(inherited_paint);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "svg.paint_keyed_twice");

    // Overlapping inherited paint within ONE single animator state block (same
    // clock keying both `<g id="group">` and its inheriting `<circle id="eye">`)
    // must also be refused with `svg.paint_keyed_twice`.
    let same_clock_inherited_paint = r##"keyframes bad_state
  "group"
    0ms fill=#ff0000
    200ms fill=#00ff00
  "eye"
    0ms fill=#0000ff
    200ms fill=#ffffff

component Page
  props
    close: action
  animator
    layer main
      entry
        to go
      state go animation="bad_state infinite"
  view
    column
      svg viewBox="0 0 100 100" width=100
        g id="group" fill=#ff0000
          circle id="eye" cx=50 cy=50 r=15
      button press=close
        text "Close"
"##;
    let found = refusals(same_clock_inherited_paint);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "svg.paint_keyed_twice");
}

/// Two independent `d` clocks (whether separate element animations or separate
/// `animator` layers) that both move the same `transform-box="fill-box"` group's
/// bounding box are refused cleanly with `keyframes.heading_overlap` rather than
/// emitting conflicting origin tracks.
#[test]
fn svg_fill_box_independent_d_clocks_refuse_cleanly() {
    let two_layers = r##"keyframes morph_left
  "left"
    0ms d="M 20 0 L 40 0 L 40 20 L 20 20 Z"
    200ms d="M 0 0 L 40 0 L 40 20 L 0 20 Z"

keyframes morph_right
  "right"
    0ms d="M 40 0 L 60 0 L 60 20 L 40 20 Z"
    200ms d="M 40 0 L 90 0 L 90 20 L 40 20 Z"

component Page
  props
    close: action
  animator
    layer a
      entry
        to run_a
      state run_a animation="morph_left infinite"
    layer b
      entry
        to run_b
      state run_b animation="morph_right infinite"
  view
    column
      svg viewBox="0 0 100 100" width=100
        g id="wing" transform-box="fill-box" transform-origin="50% 50%" rotate=45
          path id="left" d="M 20 0 L 40 0 L 40 20 L 20 20 Z" fill=#38bdf8
          path id="right" d="M 40 0 L 60 0 L 60 20 L 40 20 Z" fill=#f59e0b
      button press=close
        text "Close"
"##;
    let found = refusals(two_layers);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "keyframes.heading_overlap");

    let two_element_clocks = r##"keyframes morph_left
  0ms d="M 20 0 L 40 0 L 40 20 L 20 20 Z"
  200ms d="M 0 0 L 40 0 L 40 20 L 0 20 Z"

keyframes morph_right
  0ms d="M 40 0 L 60 0 L 60 20 L 40 20 Z"
  200ms d="M 40 0 L 90 0 L 90 20 L 40 20 Z"

component Page
  props
    close: action
  view
    column
      svg viewBox="0 0 100 100" width=100
        g id="wing" transform-box="fill-box" transform-origin="50% 50%" rotate=45
          path id="left" d="M 20 0 L 40 0 L 40 20 L 20 20 Z" fill=#38bdf8 animation="morph_left infinite"
          path id="right" d="M 40 0 L 60 0 L 60 20 L 40 20 Z" fill=#f59e0b animation="morph_right infinite"
      button press=close
        text "Close"
"##;
    let found = refusals(two_element_clocks);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "keyframes.heading_overlap");

    // Two independently morphing and rotating `<path>` elements with their own
    // `transform-box="fill-box"` inside a plain unmoved `<g>` have independent
    // bounding boxes and MUST compile cleanly without false overlap refusals.
    let independent_in_plain_group = r##"keyframes morph_a
  0ms d="M 10 10 L 30 10 L 30 30 L 10 30 Z" rotate=0
  200ms d="M 10 10 L 45 10 L 45 30 L 10 30 Z" rotate=45

keyframes morph_b
  0ms d="M 60 10 L 80 10 L 80 30 L 60 30 Z" rotate=0
  200ms d="M 55 10 L 90 10 L 90 30 L 55 30 Z" rotate=-45

component Page
  props
    close: action
  view
    column
      svg viewBox="0 0 100 100" width=100
        g
          path id="a" transform-box="fill-box" transform-origin="50% 50%" d="M 10 10 L 30 10 L 30 30 L 10 30 Z" fill=#38bdf8 animation="morph_a infinite"
          path id="b" transform-box="fill-box" transform-origin="50% 50%" d="M 60 10 L 80 10 L 80 30 L 60 30 Z" fill=#f59e0b animation="morph_b infinite"
      button press=close
        text "Close"
"##;
    let files = [("main.pr", MAIN), ("page.pr", independent_in_plain_group)];
    let checked = primer_compile::check(&files, "main").expect("independent fill-box paths in a plain group must check cleanly");
    let _ = primer_compile::emit(&checked, &HEADER).expect("independent fill-box paths in a plain group must emit cleanly");

    // An independent `d` animation on a descendant `<path>` that changes a
    // `fill-box` group's percentage `translate` while a separate clock keys
    // `translate` on that group must be refused (`keyframes.heading_overlap`)
    // rather than overwriting the authored translation.
    let independent_morph_vs_translate = r##"keyframes slide
  0ms translate="0 0"
  200ms translate="30 0"

keyframes morph
  0ms d="M 0 0 L 20 0 L 20 20 L 0 20 Z"
  200ms d="M 0 0 L 40 0 L 40 20 L 0 20 Z"

component Page
  props
    close: action
  view
    column
      svg viewBox="0 0 100 100" width=100
        g id="wing" transform-box="fill-box" transform-origin="0 0" translate="50% 0" animation="slide infinite"
          path id="blade" d="M 0 0 L 20 0 L 20 20 L 0 20 Z" fill=#38bdf8 animation="morph infinite"
      button press=close
        text "Close"
"##;
    let found = refusals(independent_morph_vs_translate);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "keyframes.heading_overlap");

    let two_layer_morph_vs_translate = r##"keyframes morph_only
  "box"
    0ms d="M 0 0 L 20 0 L 20 20 L 0 20 Z"
    200ms d="M 0 0 L 40 0 L 40 20 L 0 20 Z"

keyframes slide_only
  "box"
    0ms translate="0 0"
    200ms translate="30 0"

component Page
  props
    close: action
  animator
    layer morph_layer
      entry
        to m
      state m animation="morph_only infinite"
    layer slide_layer
      entry
        to s
      state s animation="slide_only infinite"
  view
    column
      svg viewBox="0 0 100 100" width=100
        path id="box" transform-box="fill-box" transform-origin="0 0" translate="50% 0" d="M 0 0 L 20 0 L 20 20 L 0 20 Z" fill=#38bdf8
      button press=close
        text "Close"
"##;
    let found = refusals(two_layer_morph_vs_translate);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "keyframes.heading_overlap");

    // Two overlapping `0..100` paths inside a rotated `fill-box` group that
    // independently shrink to `0..50` (each isolated walk sees no bbox change,
    // yet together they shift the center from 50 to 25) must be refused.
    let joint_shrink_overlap = r##"keyframes shrink_a
  "a"
    0ms d="M 0 0 L 100 0 L 100 20 L 0 20 Z"
    200ms d="M 0 0 L 50 0 L 50 20 L 0 20 Z"

keyframes shrink_b
  "b"
    0ms d="M 0 0 L 100 0 L 100 20 L 0 20 Z"
    200ms d="M 0 0 L 50 0 L 50 20 L 0 20 Z"

component Page
  props
    close: action
  animator
    layer la
      entry
        to run_a
      state run_a animation="shrink_a infinite"
    layer lb
      entry
        to run_b
      state run_b animation="shrink_b infinite"
  view
    column
      svg viewBox="0 0 100 100" width=100
        g id="wing" transform-box="fill-box" transform-origin="50% 50%" rotate=45
          path id="a" d="M 0 0 L 100 0 L 100 20 L 0 20 Z" fill=#38bdf8
          path id="b" d="M 0 0 L 100 0 L 100 20 L 0 20 Z" fill=#f59e0b
      button press=close
        text "Close"
"##;
    let found = refusals(joint_shrink_overlap);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "keyframes.heading_overlap");

    // A `fill-box` group whose only move is an identity transform (`rotate=0`,
    // `scale=1`) or absolute point `translate="10 0"` does not depend on its
    // bounding box, so independently morphing paths inside it compile cleanly.
    let identity_and_abs_translate_fill_box = r##"keyframes morph_left
  0ms d="M 20 0 L 40 0 L 40 20 L 20 20 Z"
  200ms d="M 0 0 L 40 0 L 40 20 L 0 20 Z"

keyframes morph_right
  0ms d="M 40 0 L 60 0 L 60 20 L 40 20 Z"
  200ms d="M 40 0 L 90 0 L 90 20 L 40 20 Z"

component Page
  props
    close: action
  view
    column
      svg viewBox="0 0 100 100" width=100
        g id="wing_abs" transform-box="fill-box" translate="10 0"
          path id="left_a" d="M 20 0 L 40 0 L 40 20 L 20 20 Z" fill=#38bdf8 animation="morph_left infinite"
          path id="right_a" d="M 40 0 L 60 0 L 60 20 L 40 20 Z" fill=#f59e0b animation="morph_right infinite"
        g id="wing_id" transform-box="fill-box" transform-origin="50% 50%" rotate=0 scale=1
          path id="left_b" d="M 20 0 L 40 0 L 40 20 L 20 20 Z" fill=#38bdf8 animation="morph_left infinite"
          path id="right_b" d="M 40 0 L 60 0 L 60 20 L 40 20 Z" fill=#f59e0b animation="morph_right infinite"
      button press=close
        text "Close"
"##;
    let files = [("main.pr", MAIN), ("page.pr", identity_and_abs_translate_fill_box)];
    let checked = primer_compile::check(&files, "main").expect("identity transform and absolute translate in fill-box groups must check cleanly");
    let _ = primer_compile::emit(&checked, &HEADER).expect("identity transform and absolute translate in fill-box groups must emit cleanly");

    // Mutually exclusive states on the SAME animator layer morphing different
    // paths inside one rotated `fill-box` group compile cleanly (they never
    // run simultaneously as independent layers).
    let exclusive_states_same_layer = r##"keyframes morph_left
  "left"
    0ms d="M 20 0 L 40 0 L 40 20 L 20 20 Z"
    200ms d="M 0 0 L 40 0 L 40 20 L 0 20 Z"

keyframes morph_right
  "right"
    0ms d="M 40 0 L 60 0 L 60 20 L 40 20 Z"
    200ms d="M 40 0 L 90 0 L 90 20 L 40 20 Z"

component Page
  props
    close: action
  state swap = false
  animator
    layer a
      entry
        to run_a
      state run_a animation="morph_left infinite"
        to run_b when=swap
      state run_b animation="morph_right infinite"
        to run_a when=(not swap)
  view
    column
      svg viewBox="0 0 100 100" width=100
        g id="wing" transform-box="fill-box" transform-origin="50% 50%" rotate=45
          path id="left" d="M 20 0 L 40 0 L 40 20 L 20 20 Z" fill=#38bdf8
          path id="right" d="M 40 0 L 60 0 L 60 20 L 40 20 Z" fill=#f59e0b
      button press=close
        text "Close"
"##;
    let files = [("main.pr", MAIN), ("page.pr", exclusive_states_same_layer)];
    let checked = primer_compile::check(&files, "main").expect("mutually exclusive states on one layer morphing different paths must check cleanly");
    let _ = primer_compile::emit(&checked, &HEADER).expect("mutually exclusive states on one layer morphing different paths must emit cleanly");

    // Mixing `stroke-dasharray` on a normal animation with `stroke-dashoffset`
    // on an exit animation of the same path is refused (`keyframes.dash_not_keyable`)
    // so the exit offset cannot inherit a stale mutated dash gap.
    let dasharray_normal_vs_dashoffset_exit = r##"keyframes dash_loop
  0ms stroke-dasharray="100 100"
  200ms stroke-dasharray="100 10"

keyframes dash_exit
  "card"
    0ms opacity=1
    200ms opacity=0
  "line"
    0ms stroke-dashoffset=0
    200ms stroke-dashoffset=100

component Page
  props
    close: action
  state show = true
  view
    column
      if show
        column id="card" -primer-exit-animation="dash_exit"
          svg viewBox="0 0 100 10" width=100
            path id="line" d="M 0 5 L 100 5" fill="none" stroke=#ffffff stroke-width=2 stroke-dasharray="100 100" animation="dash_loop infinite"
      button press=close
        text "Close"
"##;
    let found = refusals(dasharray_normal_vs_dashoffset_exit);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "keyframes.dash_not_keyable");
}

/// An `<svg>` with `-primer-enter-animation` keying `fill="currentColor"` on a
/// runtime-bound `color` refuses cleanly during emit (`svg.not_written_out`,
/// zero compiler faults), and an `<svg>` whose `-primer-enter-animation` and
/// outer heading both key `fill` is refused with `svg.paint_keyed_twice`.
#[test]
fn svg_enter_animation_dynamic_current_color_and_outer_paint_conflict_refuse_cleanly() {
    let dynamic_current_color = r##"keyframes warm
  0ms fill="currentColor"
  200ms fill=#ffffff

component Page
  props
    close: action
  state show = true
  view
    column
      if show
        svg viewBox="0 0 100 100" width=100 color=(show ? #ff0000 : #ffff00) -primer-enter-animation="warm"
          circle cx=50 cy=50 r=20
      button press=close
        text "Close"
"##;
    let files = [("main.pr", MAIN), ("page.pr", dynamic_current_color)];
    let checked = primer_compile::check(&files, "main").expect("dynamic currentColor enter animation checks");
    let err = primer_compile::emit(&checked, &HEADER).expect_err("dynamic currentColor enter animation must refuse at emit");
    assert!(err.faults.is_empty(), "must not emit a compiler fault: {:?}", err.faults);
    assert_eq!(err.refusals.len(), 1, "{:?}", err.refusals);
    assert_eq!(err.refusals[0].id, "svg.not_written_out");

    let enter_vs_outer_paint = r##"keyframes warm
  0ms fill=#00ff00
  200ms fill=#ffffff

keyframes cold
  "icon"
    0ms fill=#000000
    200ms fill=#ffff00

component Page
  props
    close: action
  state show = true
  view
    column animation="cold infinite"
      if show
        svg id="icon" viewBox="0 0 100 100" width=100 -primer-enter-animation="warm"
          circle cx=50 cy=50 r=20
      button press=close
        text "Close"
"##;
    let found = refusals(enter_vs_outer_paint);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "svg.paint_keyed_twice");
}

/// A scene-file `<svg>` with its own box-only `animation=` whose paint is
/// keyed by an outer heading does not emit a duplicate timeline or state-machine
/// layer for the SVG's own animation.
#[test]
fn svg_own_box_animation_with_joined_paint_does_not_emit_duplicate_player() {
    let page = r##"keyframes fade
  0ms opacity=0.5
  200ms opacity=1

keyframes tint
  "icon"
    0ms fill=#ff0000
    200ms fill=#00ff00

component Page
  props
    close: action
  view
    column animation="tint infinite"
      svg id="icon" viewBox="0 0 100 100" width=100 animation="fade infinite"
        circle cx=50 cy=50 r=20 fill=#ff0000
      button press=close
        text "Close"
"##;
    let r = Board::of(&scene(page));
    // Exactly two animations/layers: `tint` (on column + joined icon fill) and
    // `fade` (on icon opacity) — NOT a third empty duplicate for `fade`.
    assert_eq!(r.of_type("LinearAnimationBase").len(), 2, "expected 2 LinearAnimationBase timelines (tint + fade)");
    assert_eq!(r.of_type("StateMachineLayerBase").len(), 2, "expected 2 StateMachineLayerBase layers (tint + fade)");
}

/// `-primer-enter-animation` is included in `ElementDecl::keying()`, so
/// elements that only scale, rotate, or animate background/shadow/filter/border/
/// corners via `-primer-enter-animation` receive their required `ComponentOriginBase`
/// and look records, and keyframes blocks played only by `-primer-enter-animation`
/// evaluate worked frame expressions cleanly.
#[test]
fn enter_animation_emits_center_origin_look_records_and_worked_frame_values() {
    let page = r##"keyframes pop
  0% opacity=0 scale=0.2
  100% opacity=1 scale=1

keyframes spin
  0% rotate="-35deg"
  100% rotate="0deg"

keyframes slide_only
  0% translate="0 20" opacity=0
  100% translate="0 0" opacity=1

keyframes look_in
  0% background-color=#111111 box-shadow="0 2 8 #00000040" filter="blur(4)" border-width=1 border-top-left-radius=12
  100% background-color=#ffffff box-shadow="0 0 0 #00000000" filter="none" border-width=3 border-top-left-radius=4

keyframes expr_only
  0% scale=(1 / 2)
  100% scale=1

component Page
  props
    close: action
  view
    column
      box id="scaled" width=100 height=60 -primer-enter-animation="pop 350ms ease-out"
      box id="rotated" width=100 height=60 -primer-enter-animation="spin 350ms ease-out"
      box id="slid" width=100 height=60 -primer-enter-animation="slide_only 350ms ease-out"
      box id="styled" width=100 height=60 -primer-enter-animation="look_in 350ms ease-out"
      box id="worked" width=100 height=60 -primer-enter-animation="expr_only 350ms ease-out"
      button press=close
        text "Close"
"##;
    let r = Board::of(&scene(page));
    let named = |id: &str| {
        (0..r.objects.len())
            .find(|&at| matches!(r.get(at, "name"), Some(D::String(name)) if name == id))
            .unwrap_or_else(|| panic!("missing element `{id}`"))
    };
    let children_of = |parent: usize, ty: &str| -> Vec<usize> {
        r.of_type(ty)
            .into_iter()
            .filter(|&at| r.number(at, "parentId").map(|p| p as usize) == Some(parent))
            .collect()
    };
    let origin = |id: &str| {
        let origins = children_of(named(id), "ComponentOriginBase");
        origins.first().map(|at| (r.number(*at, "originX"), r.number(*at, "originY"), origins.len()))
    };
    assert_eq!(origin("scaled"), Some((Some(0.5), Some(0.5), 1)), "scale-only enter-animation emits center origin");
    assert_eq!(origin("rotated"), Some((Some(0.5), Some(0.5), 1)), "rotate-only enter-animation emits center origin");
    assert_eq!(origin("worked"), Some((Some(0.5), Some(0.5), 1)), "worked-expr scale enter-animation emits center origin");
    assert_eq!(origin("slid"), None, "translate/opacity-only enter-animation needs no origin");

    let styled = named("styled");
    assert!(!children_of(styled, "FillBase").is_empty(), "background-color/box-shadow enter-animation emits FillBase");
    assert!(!children_of(styled, "BoxFilterBase").is_empty(), "filter enter-animation emits BoxFilterBase");
    assert!(!children_of(styled, "StrokeBase").is_empty(), "border-width enter-animation emits StrokeBase");
    let style = r.number(styled, "styleId").expect("styled box styleId") as usize;
    assert_eq!(r.get(style, "linkCornerRadius"), Some(&D::Bool(false)), "unlinked corner radius enter-animation unlinks corners");
}

/// Because `ElementDecl::keying()` includes `enter_animation`, `-primer-enter-animation`
/// participates in the same emit and check refusals as `animation=` (text-only properties
/// on non-text boxes, runtime-bound resting values, `border-width` on `border-style="none"`,
/// and conflicting `visibility` clocks) with zero compiler faults.
#[test]
fn enter_animation_participates_in_motion_and_heading_refusals() {
    let text_only = r##"keyframes grow_text
  0% font-size=12
  100% font-size=20

component Page
  props
    close: action
  view
    column
      box width=100 height=40 -primer-enter-animation="grow_text 200ms"
      button press=close
        text "Close"
"##;
    let found = refusals(text_only);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "style.text_only");

    let bound_rest = r##"keyframes fade_in
  0% opacity=0
  100% opacity=1

component Page
  props
    close: action
  state dim = false
  view
    column
      box width=100 height=40 opacity=(dim ? 0.5 : 1) -primer-enter-animation="fade_in 200ms"
      button press=close
        text "Close"
"##;
    let files = [("main.pr", MAIN), ("page.pr", bound_rest)];
    let checked = primer_compile::check(&files, "main").expect("bound rest checks");
    let err = primer_compile::emit(&checked, &HEADER).expect_err("bound rest enter-animation must refuse cleanly");
    assert!(err.faults.is_empty(), "must not emit a compiler fault: {:?}", err.faults);
    assert_eq!(err.refusals.len(), 1, "{:?}", err.refusals);
    assert_eq!(err.refusals[0].id, "animation.ends_bound");

    let border_none = r##"keyframes widen
  0% border-width=1
  100% border-width=4

component Page
  props
    close: action
  view
    column
      box width=100 height=40 border-style="none" -primer-enter-animation="widen 200ms"
      button press=close
        text "Close"
"##;
    let found = refusals(border_none);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "keyframes.property");

    let veil_conflict = r##"keyframes show_a
  0% visibility="hidden"
  100% visibility="visible"

keyframes show_b
  0% visibility="hidden"
  100% visibility="visible"

component Page
  props
    close: action
  view
    column animation="show_a 200ms"
      box width=100 height=40 -primer-enter-animation="show_b 300ms"
      button press=close
        text "Close"
"##;
    let found = refusals(veil_conflict);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "keyframes.heading_overlap");
}
