//! Headless scene evaluation for `nux ask`: compiles an Experience folder,
//! opens a headless `nux-engine` scene via `nux-scene-driver` (with bundled
//! Roboto fallback so text shapes cleanly), steps to requested timestamps,
//! runs layout, and returns exact ground-truth measurements (`bounds`,
//! `text.size`, `path.length`, `inputs`).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::rc::Rc;

use nux_kernels::math::contour_measure::ContourMeasureIter;
use nux::engine::model3d::{Model3dEnvironmentPreset, Model3dToneMapping};
use nux::engine::scene3d::{CameraProjection, Scene3dShadowMode};
use nux::engine::script::{ScriptAssetRef, ScriptInputValue};
use nux::engine::shader::ShaderNodeRole;
use nux::engine::shape::PaintKind;
use nux::engine::{
    EngineDriver, EngineDriverRound, EngineFile, EngineHapticCommand, EngineHapticCommandKind,
    EnginePlayer, EnginePlayerEvent, EnginePointerEvent, EnginePressKind, EngineStepInput,
    EngineStepOutput, EngineWriter, HbFont, Model3dId, NodeIdx, NodeKind,
    ObjectRef as EngineObjectRef, Scene, Scene3dAudioCommand, Scene3dId, ScriptEventPayload,
    ScriptEventReport, ShaderId, ShapeId, TextId, VideoAssetEntry,
};
use nux::{EngineScriptBackend, EngineScriptHost};
use nux_render_api::{
    Factory, PersistentFactory, RecordingFactory, ShaderUniformValue, UniformField,
    UniformFieldKind,
};
use primer_compile::{Asset, ResolvedMedia};
use primer_folder::{
    Built, Compiled, Folder, SceneAsset, compile_script_asset, compile_shader_asset_for_spec,
};
use nux_machine::{
    Counts, Effect, Environment, Event, EventKind, Held, Known, KnownFact, KnownItem, Moment,
    Place, Record, RecordId, Side, Trigger, View, begin, component_view, step,
};
use primer_plan::{ComponentId, On, Place as PlanPlace, Plan, Value};
use nux_scene_driver::{
    Operation, PressReport as DriverPressReport, PressTarget, Stacked, surface_operations,
    surface_press_heard, surface_script_event_heard, surface_scroll_snap_heard,
    surface_scroll_snap_writeback,
};
use primer_plan::property::Written;
use serde_json::{Map, Number, Value as JsonValue};

use crate::check::{
    HEADER, Loaded, OwnedResolvedMedia, load, load_resolved_media, on_disk,
    unresolved_model3d_standins,
};
use crate::said::{self, Said};
use crate::{CLEAN, REFUSED, WRONG};

const FALLBACK_FONT: &[u8] =
    include_bytes!("../../../fixtures/fonts/roboto-input.ttf");

const DEFAULT_VIEWPORT: (f32, f32) = (390.0, 844.0);
const MAX_STEP_DT: f32 = 1.0 / 60.0;
const MAX_EVAL_TIME: f64 = 600.0;
const MAX_TIMESTAMPS: usize = 64;
const MAX_TARGETS: usize = 128;
const MAX_STEPS: usize = 64;
const MAX_READ_TEXTS: usize = 64;
const MAX_WAKES_PER_SAMPLE: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EvalReadKind {
    Bounds,
    TextSize,
    PathLength,
    Inputs,
    Haptics,
}

impl EvalReadKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Bounds => "bounds",
            Self::TextSize => "text.size",
            Self::PathLength => "path.length",
            Self::Inputs => "inputs",
            Self::Haptics => "haptics",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum EvalStep {
    TapElement {
        target: String,
        local: Option<(f32, f32)>,
        pointer_id: i32,
    },
    TapPoint {
        x: f32,
        y: f32,
        pointer_id: i32,
    },
    PointerDown {
        target: Option<String>,
        x: f32,
        y: f32,
        pointer_id: i32,
    },
    PointerMove {
        target: Option<String>,
        x: f32,
        y: f32,
        dt: f32,
        pointer_id: i32,
    },
    PointerUp {
        target: Option<String>,
        x: f32,
        y: f32,
        pointer_id: i32,
    },
    PointerCancel {
        pointer_id: i32,
    },
    At {
        seconds: f64,
    },
    Wait {
        seconds: f64,
    },
    Environment {
        reduce_motion: Option<bool>,
        dark: Option<bool>,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct EvalQuery {
    pub(crate) target: String,
    pub(crate) targets: Option<Vec<String>>,
    pub(crate) all_targets: bool,
    pub(crate) read: EvalReadKind,
    pub(crate) at: Vec<f64>,
    pub(crate) at_explicit: bool,
    pub(crate) viewport: Option<(f32, f32)>,
    pub(crate) event: Option<String>,
    pub(crate) component: Option<String>,
    pub(crate) reduce_motion: bool,
    pub(crate) dark: bool,
    pub(crate) steps: Vec<EvalStep>,
    pub(crate) read_texts: Vec<String>,
}

pub(crate) fn parse_viewport(raw: &str) -> Result<(f32, f32), String> {
    let trimmed = raw.trim();
    let (w_str, h_str) = trimmed
        .split_once('x')
        .or_else(|| trimmed.split_once('X'))
        .ok_or_else(|| format!("`--viewport` must be `WxH` (for example `390x844`), got `{trimmed}`"))?;
    let w: f32 = w_str
        .trim()
        .parse()
        .map_err(|_| format!("`--viewport` width `{}` is not a number", w_str.trim()))?;
    let h: f32 = h_str
        .trim()
        .parse()
        .map_err(|_| format!("`--viewport` height `{}` is not a number", h_str.trim()))?;
    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 || w > 16_384.0 || h > 16_384.0 {
        return Err(format!(
            "`--viewport` dimensions must be finite positive numbers up to 16384, got `{trimmed}`"
        ));
    }
    Ok((w, h))
}

pub(crate) fn parse_timestamps(raw: &str) -> Result<Vec<f64>, String> {
    let mut times = Vec::new();
    for part in raw.split(',') {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        let val: f64 = trimmed
            .parse()
            .map_err(|_| format!("`--at` timestamp `{trimmed}` is not a finite number"))?;
        if !val.is_finite() || val < 0.0 || val > MAX_EVAL_TIME {
            return Err(format!(
                "`--at` timestamp `{trimmed}` must be between 0 and {MAX_EVAL_TIME} seconds"
            ));
        }
        times.push(val);
    }
    if times.is_empty() {
        return Err("`--at` needs at least one timestamp in seconds (for example `--at 0,0.5,1.0`)".to_owned());
    }
    if times.len() > MAX_TIMESTAMPS {
        return Err(format!("`--at` accepts at most {MAX_TIMESTAMPS} timestamps"));
    }
    Ok(times)
}

fn parse_xy_pair(val: &JsonValue, label: &str) -> Result<(f32, f32), String> {
    let arr = val
        .as_array()
        .filter(|a| a.len() == 2)
        .ok_or_else(|| format!("`{label}` must be a `[x, y]` pair of numbers"))?;
    let x = arr[0]
        .as_f64()
        .ok_or_else(|| format!("`{label}` x coordinate must be a finite number"))? as f32;
    let y = arr[1]
        .as_f64()
        .ok_or_else(|| format!("`{label}` y coordinate must be a finite number"))? as f32;
    if !x.is_finite() || !y.is_finite() {
        return Err(format!("`{label}` coordinates must be finite numbers"));
    }
    Ok((x, y))
}

fn parse_optional_bool(obj: &Map<String, JsonValue>, keys: &[&str]) -> Result<Option<bool>, String> {
    let mut found: Option<bool> = None;
    for &key in keys {
        if let Some(val) = obj.get(key) {
            let b = val
                .as_bool()
                .ok_or_else(|| format!("`{key}` must be a boolean"))?;
            if let Some(prev) = found
                && prev != b
            {
                return Err(format!("conflicting values for `{key}`"));
            }
            found = Some(b);
        }
    }
    Ok(found)
}

fn parse_optional_dark(obj: &Map<String, JsonValue>) -> Result<Option<bool>, String> {
    let mut found = parse_optional_bool(obj, &["dark"])?;
    for key in ["prefersColorScheme", "colorScheme"] {
        if let Some(val) = obj.get(key) {
            let s = val
                .as_str()
                .ok_or_else(|| format!("`{key}` must be `\"light\"` or `\"dark\"`"))?;
            let is_dark = match s {
                "dark" => true,
                "light" => false,
                _ => {
                    return Err(format!(
                        "`{key}` must be `\"light\"` or `\"dark\"`, got `{s}`"
                    ));
                }
            };
            if let Some(prev) = found
                && prev != is_dark
            {
                return Err(format!("conflicting color scheme settings (`{key}`)"));
            }
            found = Some(is_dark);
        }
    }
    Ok(found)
}

fn parse_pointer_id(obj: &Map<String, JsonValue>) -> Result<i32, String> {
    match obj.get("pointerId") {
        None => Ok(1),
        Some(v) => {
            let n = v
                .as_i64()
                .ok_or_else(|| "`pointerId` must be an integer".to_owned())?;
            i32::try_from(n).map_err(|_| "`pointerId` out of 32-bit range".to_owned())
        }
    }
}

fn parse_eval_step(item: &JsonValue, idx: usize) -> Result<EvalStep, String> {
    let obj = item
        .as_object()
        .ok_or_else(|| format!("`steps[{idx}]` must be a JSON object"))?;

    if let Some(tap) = obj.get("tap") {
        let pointer_id = parse_pointer_id(obj)?;
        if let Some(target) = tap.as_str() {
            if target.is_empty() {
                return Err(format!("`steps[{idx}].tap` target ID must not be empty"));
            }
            let local = match obj.get("local") {
                None => None,
                Some(v) => Some(parse_xy_pair(v, &format!("steps[{idx}].local"))?),
            };
            return Ok(EvalStep::TapElement {
                target: target.to_owned(),
                local,
                pointer_id,
            });
        }
        if tap.is_array() {
            if obj.contains_key("local") {
                return Err(format!(
                    "`steps[{idx}].local` requires a string element ID in `tap`"
                ));
            }
            let (x, y) = parse_xy_pair(tap, &format!("steps[{idx}].tap"))?;
            return Ok(EvalStep::TapPoint { x, y, pointer_id });
        }
        return Err(format!(
            "`steps[{idx}].tap` must be an element ID string or `[x, y]` coordinates"
        ));
    }

    let opt_target = match obj.get("target").or_else(|| obj.get("id")) {
        None => None,
        Some(v) => {
            let s = v
                .as_str()
                .ok_or_else(|| format!("`steps[{idx}].target` must be a string"))?;
            if s.is_empty() {
                return Err(format!("`steps[{idx}].target` must not be empty"));
            }
            Some(s.to_owned())
        }
    };

    if let Some(down) = obj.get("pointerDown") {
        let pointer_id = parse_pointer_id(obj)?;
        let (x, y) = parse_xy_pair(down, &format!("steps[{idx}].pointerDown"))?;
        return Ok(EvalStep::PointerDown { target: opt_target, x, y, pointer_id });
    }
    if let Some(mv) = obj.get("pointerMove") {
        let pointer_id = parse_pointer_id(obj)?;
        let (x, y) = parse_xy_pair(mv, &format!("steps[{idx}].pointerMove"))?;
        let dt = match obj.get("dt") {
            None => MAX_STEP_DT,
            Some(v) => {
                let d = v
                    .as_f64()
                    .ok_or_else(|| format!("`steps[{idx}].dt` must be a finite number"))?;
                if !d.is_finite() || d < 0.0 || d > MAX_EVAL_TIME {
                    return Err(format!(
                        "`steps[{idx}].dt` must be between 0 and {MAX_EVAL_TIME} seconds"
                    ));
                }
                d as f32
            }
        };
        return Ok(EvalStep::PointerMove { target: opt_target, x, y, dt, pointer_id });
    }
    if let Some(up) = obj.get("pointerUp") {
        let pointer_id = parse_pointer_id(obj)?;
        let (x, y) = parse_xy_pair(up, &format!("steps[{idx}].pointerUp"))?;
        return Ok(EvalStep::PointerUp { target: opt_target, x, y, pointer_id });
    }
    if let Some(cancel) = obj.get("pointerCancel") {
        let is_true = cancel.as_bool().unwrap_or(false);
        if !is_true {
            return Err(format!("`steps[{idx}].pointerCancel` must be `true`"));
        }
        let pointer_id = parse_pointer_id(obj)?;
        return Ok(EvalStep::PointerCancel { pointer_id });
    }
    if let Some(at_val) = obj.get("at") {
        let seconds = at_val
            .as_f64()
            .ok_or_else(|| format!("`steps[{idx}].at` must be a finite number"))?;
        if !seconds.is_finite() || seconds < 0.0 || seconds > MAX_EVAL_TIME {
            return Err(format!(
                "`steps[{idx}].at` must be between 0 and {MAX_EVAL_TIME} seconds"
            ));
        }
        return Ok(EvalStep::At { seconds });
    }
    if let Some(wait_val) = obj.get("wait") {
        let seconds = wait_val
            .as_f64()
            .ok_or_else(|| format!("`steps[{idx}].wait` must be a finite number"))?;
        if !seconds.is_finite() || seconds < 0.0 || seconds > MAX_EVAL_TIME {
            return Err(format!(
                "`steps[{idx}].wait` must be between 0 and {MAX_EVAL_TIME} seconds"
            ));
        }
        return Ok(EvalStep::Wait { seconds });
    }

    let reduce_motion = parse_optional_bool(obj, &["reduceMotion", "prefersReducedMotion"])?;
    let dark = parse_optional_dark(obj)?;
    if reduce_motion.is_some() || dark.is_some() {
        return Ok(EvalStep::Environment { reduce_motion, dark });
    }

    Err(format!(
        "`steps[{idx}]` must specify one of `tap`, `pointerDown`, `pointerMove`, `pointerUp`, `pointerCancel`, `at`, `wait`, `reduceMotion`/`prefersReducedMotion`, or `dark`/`prefersColorScheme`"
    ))
}

pub(crate) fn parse_bounds_targets(raw: &str) -> Result<(String, Option<Vec<String>>, bool), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("`--bounds` requires a non-empty element ID (or comma-separated IDs, or `*`)".to_owned());
    }
    if trimmed == "*" {
        return Ok(("*".to_owned(), None, true));
    }
    if !trimmed.contains(',') {
        return Ok((trimmed.to_owned(), None, false));
    }
    let mut out = Vec::new();
    for part in trimmed.split(',') {
        let id = part.trim();
        if id.is_empty() {
            return Err(format!("`--bounds` list `{raw}` contains an empty element ID"));
        }
        if id == "*" {
            return Err("`--bounds *` cannot be combined with other element IDs".to_owned());
        }
        if !out.iter().any(|existing| existing == id) {
            out.push(id.to_owned());
        }
    }
    if out.len() > MAX_TARGETS {
        return Err(format!("`--bounds` accepts at most {MAX_TARGETS} element IDs"));
    }
    if out.len() == 1 {
        return Ok((out.remove(0), None, false));
    }
    Ok((String::new(), Some(out), false))
}

pub(crate) fn parse_eval_json(raw: &str) -> Result<EvalQuery, String> {
    let parsed: JsonValue =
        serde_json::from_str(raw).map_err(|e| format!("`--eval` is not valid JSON: {e}"))?;
    let obj = parsed
        .as_object()
        .ok_or_else(|| "`--eval` must be a JSON object".to_owned())?;

    let multi_targets_val = obj.get("targets").or_else(|| obj.get("ids"));
    let target_key = ["element", "text", "path", "shader", "model3d", "scene3d", "id", "target"]
        .into_iter()
        .find_map(|k| obj.get(k).and_then(JsonValue::as_str).map(|v| (k, v.to_owned())));

    let read_str = obj
        .get("read")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| "`--eval` JSON must include `\"read\"` (`bounds`, `text.size`, `path.length`, `inputs`, or `haptics`)".to_owned())?;

    let (key_used, target, targets, all_targets) = if let Some(multi) = multi_targets_val {
        if let Some(s) = multi.as_str() {
            if s.trim() == "*" {
                ("targets", "*".to_owned(), None, true)
            } else {
                return Err("`targets`/`ids` must be an array of element ID strings or `\"*\"`".to_owned());
            }
        } else if let Some(arr) = multi.as_array() {
            if arr.is_empty() {
                return Err("`targets`/`ids` must not be empty".to_owned());
            }
            if arr.len() > MAX_TARGETS {
                return Err(format!("`targets`/`ids` accepts at most {MAX_TARGETS} element IDs"));
            }
            let mut list = Vec::with_capacity(arr.len());
            for item in arr {
                let s = item
                    .as_str()
                    .ok_or_else(|| "every entry in `targets`/`ids` must be a string".to_owned())?;
                if s.is_empty() {
                    return Err("`targets`/`ids` entries must not be empty".to_owned());
                }
                if !list.iter().any(|existing| existing == s) {
                    list.push(s.to_owned());
                }
            }
            ("targets", String::new(), Some(list), false)
        } else {
            return Err("`targets`/`ids` must be an array of element ID strings or `\"*\"`".to_owned());
        }
    } else if let Some((k, t)) = target_key {
        if t.is_empty() {
            return Err("`--eval` target ID must not be empty".to_owned());
        }
        if t == "*" {
            (k, t, None, true)
        } else {
            (k, t, None, false)
        }
    } else if read_str == "haptics" {
        ("haptics", String::new(), None, false)
    } else {
        return Err(
            "`--eval` JSON must name a target (`id`, `target`, `scene3d`, `element`, `text`, `path`, `shader`, `model3d`, or `targets`)"
                .to_owned(),
        );
    };

    let read = match (key_used, read_str) {
        (_, "bounds") => EvalReadKind::Bounds,
        (_, "text.size") | ("text", "size") => EvalReadKind::TextSize,
        (_, "path.length") | ("path", "length") => EvalReadKind::PathLength,
        (_, "inputs") => EvalReadKind::Inputs,
        (_, "haptics") => EvalReadKind::Haptics,
        _ => {
            return Err(format!(
                "unsupported `read` value `{read_str}` (expected `bounds`, `text.size`, `path.length`, `inputs`, or `haptics`)"
            ));
        }
    };
    if (targets.is_some() || all_targets) && read != EvalReadKind::Bounds {
        return Err("multiple targets or `\"*\"` are supported for `read: \"bounds\"` only".to_owned());
    }

    let at_explicit = obj.contains_key("at");
    let at = match obj.get("at") {
        None => vec![0.0],
        Some(JsonValue::Number(n)) => {
            let v = n
                .as_f64()
                .ok_or_else(|| "`at` must be a finite number".to_owned())?;
            if !v.is_finite() || v < 0.0 || v > MAX_EVAL_TIME {
                return Err(format!("`at` must be between 0 and {MAX_EVAL_TIME} seconds"));
            }
            vec![v]
        }
        Some(JsonValue::Array(arr)) => {
            if arr.is_empty() {
                vec![0.0]
            } else if arr.len() > MAX_TIMESTAMPS {
                return Err(format!("`at` accepts at most {MAX_TIMESTAMPS} timestamps"));
            } else {
                let mut out = Vec::with_capacity(arr.len());
                for item in arr {
                    let v = item
                        .as_f64()
                        .ok_or_else(|| "every entry in `at` must be a finite number".to_owned())?;
                    if !v.is_finite() || v < 0.0 || v > MAX_EVAL_TIME {
                        return Err(format!(
                            "every entry in `at` must be between 0 and {MAX_EVAL_TIME} seconds"
                        ));
                    }
                    out.push(v);
                }
                out
            }
        }
        Some(_) => return Err("`at` must be a number or an array of numbers".to_owned()),
    };

    let viewport = match obj.get("viewport") {
        None => None,
        Some(JsonValue::Array(arr)) if arr.len() == 2 => {
            let w = arr
                .first()
                .and_then(JsonValue::as_f64)
                .ok_or_else(|| "`viewport` width must be a number".to_owned())? as f32;
            let h = arr
                .get(1)
                .and_then(JsonValue::as_f64)
                .ok_or_else(|| "`viewport` height must be a number".to_owned())? as f32;
            if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 || w > 16_384.0 || h > 16_384.0 {
                return Err("`viewport` dimensions must be finite positive numbers up to 16384".to_owned());
            }
            Some((w, h))
        }
        Some(JsonValue::String(s)) => Some(parse_viewport(s)?),
        Some(_) => return Err("`viewport` must be `[width, height]` or `\"WxH\"`".to_owned()),
    };

    let event = obj
        .get("event")
        .and_then(JsonValue::as_str)
        .map(str::to_owned);
    let component = obj
        .get("component")
        .and_then(JsonValue::as_str)
        .map(str::to_owned);
    let reduce_motion =
        parse_optional_bool(obj, &["reduceMotion", "prefersReducedMotion"])?.unwrap_or(false);
    let dark = parse_optional_dark(obj)?.unwrap_or(false);

    let steps = match obj.get("steps") {
        None => Vec::new(),
        Some(JsonValue::Array(arr)) => {
            if arr.len() > MAX_STEPS {
                return Err(format!("`steps` accepts at most {MAX_STEPS} entries"));
            }
            let mut parsed_steps = Vec::with_capacity(arr.len());
            for (idx, item) in arr.iter().enumerate() {
                parsed_steps.push(parse_eval_step(item, idx)?);
            }
            parsed_steps
        }
        Some(_) => return Err("`steps` must be an array of step objects".to_owned()),
    };

    let read_texts = match obj.get("readTexts") {
        None => Vec::new(),
        Some(JsonValue::Array(arr)) => {
            if arr.len() > MAX_READ_TEXTS {
                return Err(format!("`readTexts` accepts at most {MAX_READ_TEXTS} element IDs"));
            }
            let mut ids = Vec::with_capacity(arr.len());
            for item in arr {
                let s = item
                    .as_str()
                    .ok_or_else(|| "every entry in `readTexts` must be a string".to_owned())?;
                if s.is_empty() {
                    return Err("`readTexts` entries must not be empty".to_owned());
                }
                if !ids.iter().any(|existing| existing == s) {
                    ids.push(s.to_owned());
                }
            }
            ids
        }
        Some(_) => return Err("`readTexts` must be an array of element ID strings".to_owned()),
    };

    Ok(EvalQuery {
        target,
        targets,
        all_targets,
        read,
        at,
        at_explicit,
        viewport,
        event,
        component,
        reduce_motion,
        dark,
        steps,
        read_texts,
    })
}

#[derive(Clone, Debug)]
struct ActionHaptic {
    preset: String,
    intensity: f32,
}

#[derive(Clone, Debug)]
struct HapticEventReport {
    time_ms: f64,
    kind: HapticEventKind,
}

#[derive(Clone, Debug)]
enum HapticEventKind {
    Prepare,
    Preset {
        source: &'static str,
        owner_id: Option<u64>,
        preset: String,
        intensity: f32,
    },
    Pulse {
        owner_id: u64,
        duration_ms: u32,
        intensity: f32,
    },
    Stop {
        owner_id: u64,
    },
}

struct PendingDriver {
    plan: Rc<Plan>,
    machine: Rc<RefCell<Option<MachineState>>>,
    now_ms: Rc<Cell<i64>>,
    current_t_ms: Rc<Cell<f64>>,
    ops: Rc<RefCell<Vec<Operation>>>,
    action_haptics: Rc<RefCell<Vec<(f64, ActionHaptic)>>>,
    page_switch: Rc<RefCell<Option<Vec<Operation>>>>,
}

struct PageReconciler<'a> {
    file: &'a EngineFile,
    script_host: Rc<RefCell<EngineScriptHost>>,
    script_factory: Rc<RefCell<Box<dyn Factory>>>,
    plan: Rc<Plan>,
    machine: Rc<RefCell<Option<MachineState>>>,
    now_ms: Rc<Cell<i64>>,
    current_t_ms: Rc<Cell<f64>>,
    pending: Rc<RefCell<Vec<Operation>>>,
    pending_haptics: Rc<RefCell<Vec<(f64, ActionHaptic)>>>,
    page_switch: Rc<RefCell<Option<Vec<Operation>>>>,
    reduce_motion: Cell<bool>,
}

impl<'a> PageReconciler<'a> {
    fn attach_driver(&self, player: &mut EnginePlayer) {
        player.set_driver(Some(Box::new(PendingDriver {
            plan: Rc::clone(&self.plan),
            machine: Rc::clone(&self.machine),
            now_ms: Rc::clone(&self.now_ms),
            current_t_ms: Rc::clone(&self.current_t_ms),
            ops: Rc::clone(&self.pending),
            action_haptics: Rc::clone(&self.pending_haptics),
            page_switch: Rc::clone(&self.page_switch),
        })));
    }

    fn apply_pending_page_switch(
        &self,
        player: &mut EnginePlayer,
        time_ms: f64,
        mut sink: Option<&mut StepEventsSink>,
    ) -> Result<(), String> {
        const MAX_PAGE_SWITCHES: usize = 8;
        for _ in 0..MAX_PAGE_SWITCHES {
            let Some(switch_ops) = self.page_switch.borrow_mut().take() else {
                break;
            };
            let script_backend: Box<dyn nux::engine::ExternalScriptBackend> = Box::new(
                EngineScriptBackend::new(
                    Rc::clone(&self.script_host),
                    Rc::clone(&self.script_factory),
                ),
            );
            let mut fresh = self
                .file
                .instantiate_with_script_backend(0, Some(script_backend))
                .map_err(|err| format!("failed to instantiate scene: {err:?}"))?;
            fresh.scene.set_reduce_motion(self.reduce_motion.get());
            self.attach_driver(&mut fresh);
            *self.pending.borrow_mut() = switch_ops;
            *player = fresh;
            let out = player
                .step(&EngineStepInput { dt: 0.0, ..EngineStepInput::default() })
                .map_err(|e| format!("engine step failed: {e:?}"))?;
            if let Some(s) = sink.as_deref_mut() {
                s.drain_driver_haptics(&self.pending_haptics);
                s.record(time_ms, out);
            } else {
                self.pending_haptics.borrow_mut().clear();
            }
        }
        Ok(())
    }
}

impl EngineDriver for PendingDriver {
    fn drive(
        &mut self,
        round: EngineDriverRound<'_>,
        scene: &mut EngineWriter<'_>,
    ) -> Result<(), String> {
        if round.index == 0 {
            let ops = std::mem::take(&mut *self.ops.borrow_mut());
            for op in ops {
                apply_operation(scene, &op)?;
            }
        }
        let mut routed_ops = Vec::new();
        {
            let mut guard = self.machine.borrow_mut();
            if let Some(state) = guard.as_mut()
                && !state.ended
            {
                for ev in round.events {
                    let mut scroll_snap_ctx: Option<(u64, u32)> = None;
                    let matched_kind = match ev {
                        EnginePlayerEvent::ScriptEvent(sev) => {
                            let Some(EngineObjectRef::Id(created_id)) = sev.object else {
                                continue;
                            };
                            let payload = match &sev.payload {
                                ScriptEventPayload::None => None,
                                ScriptEventPayload::Bool(b) => Some(Value::Bool(*b)),
                                ScriptEventPayload::Number(n) => {
                                    primer_plan::Number::new(*n).map(Value::Number)
                                }
                                ScriptEventPayload::String(s) => Some(Value::text(s.as_str())),
                            };
                            let stack = state.record.stack();
                            let mut found = None;
                            for on in stack.iter().rev() {
                                let Some(comp) = on.component(self.plan.tables()) else {
                                    continue;
                                };
                                if let Ok(kind) = surface_script_event_heard(
                                    &self.plan,
                                    &state.view,
                                    comp,
                                    on.instance,
                                    created_id,
                                    &sev.name,
                                    payload.clone(),
                                ) {
                                    found = Some(kind);
                                    break;
                                }
                            }
                            found
                        }
                        EnginePlayerEvent::ScrollSnap(snap) => {
                            let Some(EngineObjectRef::Id(created_id)) = snap.object else {
                                continue;
                            };
                            scroll_snap_ctx = Some((created_id, snap.index));
                            let report = DriverPressReport {
                                target: PressTarget::Created(created_id),
                                path: &[],
                            };
                            let stack = state.record.stack();
                            let mut found = None;
                            for on in stack.iter().rev() {
                                let Some(comp) = on.component(self.plan.tables()) else {
                                    continue;
                                };
                                if let Ok(kind) = surface_scroll_snap_heard(
                                    &self.plan,
                                    &state.view,
                                    comp,
                                    on.instance,
                                    &report,
                                    snap.index,
                                ) {
                                    found = Some(kind);
                                    break;
                                }
                            }
                            found
                        }
                        EnginePlayerEvent::Press(press) => {
                            if press.kind != EnginePressKind::Tap {
                                continue;
                            }
                            let Some(EngineObjectRef::Id(created_id)) = press.object else {
                                continue;
                            };
                            let report = DriverPressReport {
                                target: PressTarget::Created(created_id),
                                path: &[],
                            };
                            let stack = state.record.stack();
                            let mut found = None;
                            for on in stack.iter().rev() {
                                let Some(comp) = on.component(self.plan.tables()) else {
                                    continue;
                                };
                                if let Ok(kind) = surface_press_heard(
                                    &self.plan,
                                    &state.view,
                                    comp,
                                    on.instance,
                                    &report,
                                ) {
                                    found = Some(kind);
                                    break;
                                }
                            }
                            found
                        }
                        _ => continue,
                    };
                    if let Some(kind) = matched_kind {
                        let event = Event {
                            now: Moment(self.now_ms.get()),
                            side: Side::Client,
                            plan: self.plan.name(),
                            generation: state.record.generation(),
                            kind,
                        };
                        let result = step(
                            &self.plan,
                            state.record.clone(),
                            std::mem::take(&mut state.view),
                            event,
                        );
                        let (mut tagged_ops, haptics, wake_update, ended) = collect_step_effects(&result.effects)?;
                        state.record = result.record;
                        state.view = result.view;
                        if let Some(next_wake) = wake_update {
                            state.next_wake = next_wake;
                        }
                        state.ended = ended;
                        let mut all_haptics = haptics;
                        if !state.ended {
                            let place = state.place;
                            let (settle_ops, settle_haptics, settle_wake, settle_ended) =
                                settle_ask_presentations(
                                    &self.plan,
                                    &mut state.record,
                                    &mut state.view,
                                    place,
                                    Moment(self.now_ms.get()),
                                )?;
                            tagged_ops.extend(settle_ops);
                            all_haptics.extend(settle_haptics);
                            if let Some(w) = settle_wake {
                                state.next_wake = w;
                            }
                            state.ended = settle_ended;
                        }
                        if !all_haptics.is_empty() {
                            let time_ms = self.current_t_ms.get();
                            let mut queue = self.action_haptics.borrow_mut();
                            for h in all_haptics {
                                queue.push((time_ms, h));
                            }
                        }
                        match state.reconcile_tagged_ops(&self.plan, tagged_ops) {
                            PageOps::Incremental(ops) => routed_ops.extend(ops),
                            PageOps::Switch(switch_ops) => {
                                *self.page_switch.borrow_mut() = Some(switch_ops);
                                routed_ops.clear();
                                break;
                            }
                        }
                    }
                    if let Some((created_id, snap_idx)) = scroll_snap_ctx {
                        let report = DriverPressReport {
                            target: PressTarget::Created(created_id),
                            path: &[],
                        };
                        let stack = state.record.stack();
                        for on in stack.iter().rev() {
                            let Some(comp) = on.component(self.plan.tables()) else {
                                continue;
                            };
                            if let Some(write) = surface_scroll_snap_writeback(
                                &self.plan,
                                &state.view,
                                comp,
                                on.instance,
                                &report,
                                snap_idx,
                            ) {
                                if let Ok(wb_ops) = surface_operations(&[write]) {
                                    routed_ops.extend(wb_ops);
                                }
                                break;
                            }
                        }
                    }
                }
            }
        }
        for op in routed_ops {
            apply_operation(scene, &op)?;
        }
        Ok(())
    }
}

fn apply_operation(scene: &mut EngineWriter<'_>, op: &Operation) -> Result<(), String> {
    match op {
        Operation::Set { path, local_id, property, value } => {
            if !path.is_empty() {
                return Err("nested artboard paths are unsupported on headless evaluation surfaces".to_owned());
            }
            let target = EngineObjectRef::Loaded(*local_id);
            apply_written(scene, target, *property, value);
            Ok(())
        }
        Operation::SetCreated { path, id, property, value } => {
            if !path.is_empty() {
                return Err("nested artboard paths are unsupported on headless evaluation surfaces".to_owned());
            }
            let target = EngineObjectRef::Id(*id);
            apply_written(scene, target, *property, value);
            Ok(())
        }
        Operation::Commands { path, buffer } => {
            if !path.is_empty() {
                return Err("nested artboard paths are unsupported on headless evaluation surfaces".to_owned());
            }
            scene
                .apply_command_buffer(buffer)
                .map(drop)
                .map_err(|err| format!("command buffer failed: {err:?}"))
        }
        other => Err(format!("unsupported legacy operation on command surface: {other:?}")),
    }
}

fn apply_written(
    scene: &mut EngineWriter<'_>,
    target: EngineObjectRef,
    property: u16,
    value: &Written,
) {
    match value {
        Written::Number(v) => {
            let _ = scene.set_number(target, property, *v);
        }
        Written::Unsigned(v) => {
            let _ = scene.set_unsigned(target, property, *v);
        }
        Written::Bool(v) => {
            let _ = scene.set_bool(target, property, *v);
        }
        Written::Color(v) => {
            let _ = scene.set_color(target, property, *v);
        }
        Written::Text(v) => {
            let _ = scene.set_text(target, property, v);
        }
    }
}

struct MachineState {
    record: Record,
    view: View,
    place: Place,
    next_wake: Option<Moment>,
    ended: bool,
    active_page_bottom: Option<nux_machine::Instance>,
    page_ops: HashMap<nux_machine::Instance, Vec<Operation>>,
}

enum PageOps {
    Incremental(Vec<Operation>),
    Switch(Vec<Operation>),
}

impl MachineState {
    fn reconcile_tagged_ops(&mut self, plan: &Plan, tagged_ops: Vec<TaggedOperation>) -> PageOps {
        let stack = self.record.stack();
        let t = plan.tables();
        let mut bottom_by_inst: HashMap<nux_machine::Instance, nux_machine::Instance> = HashMap::new();
        let mut live_bottoms: HashSet<nux_machine::Instance> = HashSet::new();
        for (idx, on) in stack.iter().enumerate() {
            let b_idx = nux_machine::page::bottom(t, &stack, idx).unwrap_or(idx);
            if let Some(bottom) = stack.get(b_idx) {
                bottom_by_inst.insert(on.instance, bottom.instance);
                live_bottoms.insert(bottom.instance);
            }
        }
        self.page_ops.retain(|bottom, _| live_bottoms.contains(bottom));

        let top_bottom = if stack.is_empty() {
            None
        } else {
            let b_idx = nux_machine::page::bottom(t, &stack, stack.len().saturating_sub(1)).unwrap_or(0);
            stack.get(b_idx).map(|on| on.instance)
        };

        let mut incremental = Vec::new();
        for (inst, op) in tagged_ops {
            if let Some(&bottom) = bottom_by_inst.get(&inst) {
                self.page_ops.entry(bottom).or_default().push(op.clone());
                if Some(bottom) == top_bottom {
                    incremental.push(op);
                }
            }
        }

        if let Some(new_bottom) = top_bottom
            && Some(new_bottom) != self.active_page_bottom
        {
            self.active_page_bottom = Some(new_bottom);
            let switch_ops = self.page_ops.get(&new_bottom).cloned().unwrap_or_default();
            PageOps::Switch(switch_ops)
        } else {
            PageOps::Incremental(incremental)
        }
    }
}

struct StartedSession {
    ops: Vec<Operation>,
    startup_haptics: Vec<ActionHaptic>,
    machine: Option<MachineState>,
}

type TaggedOperation = (nux_machine::Instance, Operation);
type CollectedStepEffects = (Vec<TaggedOperation>, Vec<ActionHaptic>, Option<Option<Moment>>, bool);

fn collect_step_effects(effects: &[Effect]) -> Result<CollectedStepEffects, String> {
    let mut ops = Vec::new();
    let mut haptics = Vec::new();
    let mut wake_update = None;
    let mut ended = false;
    for effect in effects {
        match effect {
            Effect::Scene { instance, writes } => {
                let batch = surface_operations(writes)
                    .map_err(|e| format!("could not encode scene operations: {e:?}"))?;
                ops.extend(batch.into_iter().map(|op| (*instance, op)));
            }
            Effect::Haptic { preset, intensity } => {
                haptics.push(ActionHaptic {
                    preset: preset.as_str().to_owned(),
                    intensity: *intensity,
                });
            }
            Effect::WakeAt { at } => {
                wake_update = Some(*at);
            }
            Effect::End { .. } => {
                ended = true;
            }
            _ => {}
        }
    }
    Ok((ops, haptics, wake_update, ended))
}

fn apply_missing_ask_places(
    plan: &Plan,
    record: &mut Record,
    view: &mut View,
    place: Place,
    now: Moment,
) -> Result<CollectedStepEffects, String> {
    let mut ops = Vec::new();
    let mut haptics = Vec::new();
    let mut wake_update = None;
    let mut ended = record.ended().is_some();
    if ended {
        return Ok((ops, haptics, wake_update, ended));
    }
    let instances: Vec<_> = record
        .stack()
        .into_iter()
        .map(|on| on.instance)
        .filter(|inst| view.of(*inst).is_none_or(|iv| iv.place != place))
        .collect();
    for instance in instances {
        if ended {
            break;
        }
        let place_ev = Event {
            now,
            side: Side::Client,
            plan: plan.name(),
            generation: record.generation(),
            kind: EventKind::Place { instance, place },
        };
        let place_res = step(plan, record.clone(), std::mem::take(view), place_ev);
        let (place_ops, place_haptics, place_wake, place_ended) =
            collect_step_effects(&place_res.effects)?;
        ops.extend(place_ops);
        haptics.extend(place_haptics);
        if let Some(w) = place_wake {
            wake_update = Some(w);
        }
        ended = place_ended;
        *record = place_res.record;
        *view = place_res.view;
    }
    Ok((ops, haptics, wake_update, ended))
}

fn settle_ask_presentations(
    plan: &Plan,
    record: &mut Record,
    view: &mut View,
    place: Place,
    now: Moment,
) -> Result<CollectedStepEffects, String> {
    const MAX_SETTLE_CHAIN: usize = 16;
    let mut ops = Vec::new();
    let mut haptics = Vec::new();
    let mut wake_update = None;
    let (init_ops, init_haptics, init_wake, mut ended) =
        apply_missing_ask_places(plan, record, view, place, now)?;
    ops.extend(init_ops);
    haptics.extend(init_haptics);
    if let Some(w) = init_wake {
        wake_update = Some(w);
    }
    let next_unsettled = |record: &Record| -> Option<nux_machine::Instance> {
        record.stack().into_iter().find_map(|on| {
            matches!(on.shown, nux_machine::Shown::Entry(_))
                .then_some(on.instance)
                .filter(|inst| !record.is_presentation_settled(*inst))
        })
    };
    let initial_unsettled: Vec<nux_machine::Instance> = if ended {
        Vec::new()
    } else {
        record
            .stack()
            .into_iter()
            .filter_map(|on| {
                matches!(on.shown, nux_machine::Shown::Entry(_))
                    .then_some(on.instance)
                    .filter(|inst| !record.is_presentation_settled(*inst))
            })
            .collect()
    };
    let max_total = initial_unsettled.len().saturating_add(MAX_SETTLE_CHAIN);
    let mut chain_steps: usize = 0;
    for _ in 0..max_total {
        if ended {
            break;
        }
        let (p_ops, p_haptics, p_wake, p_ended) =
            apply_missing_ask_places(plan, record, view, place, now)?;
        ops.extend(p_ops);
        haptics.extend(p_haptics);
        if let Some(w) = p_wake {
            wake_update = Some(w);
        }
        ended = p_ended;
        if ended {
            break;
        }
        let Some(instance) = next_unsettled(record) else {
            break;
        };
        if !initial_unsettled.contains(&instance) {
            chain_steps = chain_steps.saturating_add(1);
            if chain_steps > MAX_SETTLE_CHAIN {
                return Err(format!(
                    "`presentationend=` exceeded the {MAX_SETTLE_CHAIN}-step presentation settlement chain limit"
                ));
            }
        }
        let ev = Event {
            now,
            side: Side::Client,
            plan: plan.name(),
            generation: record.generation(),
            kind: EventKind::PresentationEnd { instance },
        };
        let res = step(plan, record.clone(), std::mem::take(view), ev);
        let (step_ops, step_haptics, step_wake, step_ended) = collect_step_effects(&res.effects)?;
        ops.extend(step_ops);
        haptics.extend(step_haptics);
        if let Some(w) = step_wake {
            wake_update = Some(w);
        }
        ended = step_ended;
        *record = res.record;
        *view = res.view;
    }
    if !ended {
        let (p_ops, p_haptics, p_wake, p_ended) =
            apply_missing_ask_places(plan, record, view, place, now)?;
        ops.extend(p_ops);
        haptics.extend(p_haptics);
        if let Some(w) = p_wake {
            wake_update = Some(w);
        }
        ended = p_ended;
    }
    if !ended && next_unsettled(record).is_some() {
        return Err(format!(
            "`presentationend=` exceeded the {MAX_SETTLE_CHAIN}-step presentation settlement chain limit"
        ));
    }
    Ok((ops, haptics, wake_update, ended))
}

fn start_session(
    plan: &Plan,
    viewport: (f32, f32),
    requested_event: Option<&str>,
    requested_component: Option<&str>,
    dark: bool,
    reduce_motion: bool,
) -> Result<StartedSession, String> {
    let t = plan.tables();

    // 1. Explicit component preview requested via `component` field.
    if let Some(comp_name) = requested_component {
        let comp_id = find_component_by_name(plan, comp_name)
            .ok_or_else(|| format!("component `{comp_name}` not found in compiled plan"))?;
        let ops = preview_component_operations(plan, comp_id, viewport, dark, reduce_motion)?;
        return Ok(StartedSession { ops, startup_haptics: Vec::new(), machine: None });
    }

    // 2. Start Experience via matching client `on <event>` entry when present,
    //    skipping server entries for default selection and giving a clear error
    //    if an explicit server event is requested.
    let mut client_match: Option<(usize, String)> = None;
    let mut saw_server_match = false;
    for (idx, row) in t.entries.iter().enumerate() {
        let On::Event(name) = row.on else {
            continue;
        };
        let Some(event_name) = t.string(name) else {
            continue;
        };
        if let Some(want) = requested_event {
            if event_name != want {
                continue;
            }
            if row.starts == PlanPlace::Client {
                client_match = Some((idx, event_name.to_owned()));
                break;
            }
            saw_server_match = true;
        } else if row.starts == PlanPlace::Client {
            client_match = Some((idx, event_name.to_owned()));
            break;
        }
    }

    if let Some((entry_idx, event_name)) = client_match {
        let entry_id = primer_plan::EntryId(
            u32::try_from(entry_idx).map_err(|_| "entry index overflow".to_owned())?,
        );
        let mut known = Known::start(t)
            .ok_or_else(|| "failed to initialize known state".to_owned())?;
        for fact in [KnownFact::Here, KnownFact::Clear] {
            known.learn(KnownItem::Fact {
                fact,
                value: Value::Bool(true),
                changed: Moment(0),
                became_true: Some(Moment(0)),
            });
        }
        let trigger = Trigger::Event { name: event_name, fields: Vec::new() };
        let begun = begin(
            plan,
            &Counts::new(plan),
            &known,
            &Held::default(),
            entry_id,
            &trigger,
            Side::Client,
            Moment(0),
            RecordId(1),
            None,
        )
        .map_err(|e| format!("could not start Experience: {e:?}"))?;
        let env = Environment {
            dark,
            reduce_motion,
            ..Environment::default()
        };
        let view = View {
            environment: env,
            shared_surface: true,
            ..View::default()
        };
        let record: Record = begun.record;
        let event = Event {
            now: Moment(0),
            side: Side::Client,
            plan: plan.name(),
            generation: record.generation(),
            kind: begun.event.kind,
        };
        let result = step(plan, record, view, event);
        let (mut tagged_ops, mut startup_haptics, wake_update, mut ended) =
            collect_step_effects(&result.effects)?;
        let mut next_wake = wake_update.flatten();
        let mut cur_record = result.record;
        let mut cur_view = result.view;
        // Inform presented instances of the viewport width/height so `env(width)`/`env(height)` match `--viewport`,
        // including any instances pushed or replaced recursively during automatic presentation settlement.
        let place = Place {
            width: primer_plan::Number::new(f64::from(viewport.0))
                .unwrap_or(primer_plan::Number::ZERO),
            height: primer_plan::Number::new(f64::from(viewport.1))
                .unwrap_or(primer_plan::Number::ZERO),
            ..Place::default()
        };
        if !ended {
            let (settle_ops, settle_haptics, settle_wake, settle_ended) =
                settle_ask_presentations(plan, &mut cur_record, &mut cur_view, place, Moment(0))?;
            tagged_ops.extend(settle_ops);
            startup_haptics.extend(settle_haptics);
            if let Some(w) = settle_wake {
                next_wake = w;
            }
            ended = settle_ended;
        }
        // `ask_eval` renders into a single headless `EngineFile`. Preserve
        // operations grouped by native page bottom and return only operations
        // belonging to the surviving top native page (and its in-scene overlays)
        // so per-page command IDs never collide on the single scene.
        let mut state = MachineState {
            record: cur_record,
            view: cur_view,
            place,
            next_wake,
            ended,
            active_page_bottom: None,
            page_ops: HashMap::new(),
        };
        let ops = match state.reconcile_tagged_ops(plan, tagged_ops) {
            PageOps::Incremental(ops) | PageOps::Switch(ops) => ops,
        };
        if !ops.is_empty() || state.next_wake.is_some() || !startup_haptics.is_empty() {
            return Ok(StartedSession {
                ops,
                startup_haptics,
                machine: Some(state),
            });
        }
    } else if let Some(want) = requested_event {
        if saw_server_match {
            return Err(format!(
                "event `{want}` starts on the server; headless `nux ask` evaluates client views (select a client event or pass `component`)"
            ));
        }
        return Err(format!("no entry listening for event `{want}`"));
    }

    // 3. Fallback: preview the first component with a view directly (for view-only folders).
    let comp_id = (0..t.components.len())
        .find_map(|idx| {
            let cid = ComponentId(u32::try_from(idx).ok()?);
            let comp = t.components.get(idx)?;
            (comp.objects > 0).then_some(cid)
        })
        .ok_or_else(|| "compiled Experience has no component with a view to evaluate".to_owned())?;
    let ops = preview_component_operations(plan, comp_id, viewport, dark, reduce_motion)?;
    Ok(StartedSession { ops, startup_haptics: Vec::new(), machine: None })
}

fn find_component_by_name(plan: &Plan, name: &str) -> Option<ComponentId> {
    let t = plan.tables();
    for (idx, comp) in t.components.iter().enumerate() {
        if t.string(comp.name) == Some(name) {
            return u32::try_from(idx).ok().map(ComponentId);
        }
    }
    None
}

fn preview_component_operations(
    plan: &Plan,
    comp_id: ComponentId,
    viewport: (f32, f32),
    dark: bool,
    reduce_motion: bool,
) -> Result<Vec<Operation>, String> {
    let env = Environment {
        dark,
        reduce_motion,
        ..Environment::default()
    };
    let place = Place {
        width: primer_plan::Number::new(f64::from(viewport.0))
            .unwrap_or(primer_plan::Number::ZERO),
        height: primer_plan::Number::new(f64::from(viewport.1))
            .unwrap_or(primer_plan::Number::ZERO),
        ..Place::default()
    };
    let (_, _, writes) = component_view(plan, comp_id, &[], &[], env, place)
        .map_err(|e| format!("could not build component view: {e:?}"))?;
    surface_operations(&writes).map_err(|e| format!("could not encode component view: {e:?}"))
}

fn open_headless_file(
    folder: &Path,
    built: &Built,
    loaded: &Loaded,
    viewport: (f32, f32),
    factory: &mut dyn Factory,
    script_host: &mut EngineScriptHost,
) -> Result<EngineFile, String> {
    let mut file = EngineFile::new_empty(viewport.0, viewport.1)
        .map_err(|e| format!("invalid viewport size: {e:?}"))?;
    let source_by_path: HashMap<&str, &str> = loaded
        .files
        .iter()
        .map(|(p, text)| (p.as_str(), text.as_str()))
        .collect();
    let unresolved_model3d = unresolved_model3d_standins(built, &loaded.assets);

    for asset in &built.scene_assets {
        match asset {
            SceneAsset::PlatformFont { italic } => {
                if let Some(font) = HbFont::decode(FALLBACK_FONT) {
                    if *italic {
                        file.register_font("System Italic", font);
                    } else {
                        file.register_font("System", font.clone());
                        file.register_font("", font);
                    }
                }
            }
            SceneAsset::Font { path } => {
                let bytes = fs::read(on_disk(folder, path)).unwrap_or_else(|_| FALLBACK_FONT.to_vec());
                let font = HbFont::decode(&bytes)
                    .or_else(|| HbFont::decode(FALLBACK_FONT))
                    .ok_or_else(|| format!("could not decode font `{path}`"))?;
                file.register_font(path.as_str(), font);
            }
            SceneAsset::Picture { path, width, height } => {
                let w = if *width > 0 { *width as f32 } else { 1.0 };
                let h = if *height > 0 { *height as f32 } else { 1.0 };
                let decoded = fs::read(on_disk(folder, path))
                    .ok()
                    .and_then(|bytes| factory.decode_image(&bytes).ok());
                if let Some(img) = decoded {
                    file.register_image_sized(path.as_str(), Rc::from(img), w, h);
                } else {
                    file.register_image_placeholder(path.as_str(), w, h);
                }
            }
            SceneAsset::Video { path, width, height } => {
                let w = if *width > 0 { *width as f32 } else { 1.0 };
                let h = if *height > 0 { *height as f32 } else { 1.0 };
                file.register_video(
                    path.as_str(),
                    VideoAssetEntry {
                        asset_id: u32::MAX,
                        source_key: path.clone(),
                        content_type: "video/mp4".to_owned(),
                        duration: 0.0,
                        width: w,
                        height: h,
                        encoded_bytes: None,
                    },
                );
            }
            SceneAsset::Shader { path } => {
                let wgsl = source_by_path
                    .get(path.as_str())
                    .copied()
                    .map(str::to_owned)
                    .or_else(|| fs::read_to_string(on_disk(folder, path)).ok())
                    .ok_or_else(|| format!("missing shader source `{path}`"))?;
                let spec = built.shader_specs.get(path).copied();
                let rstb = compile_shader_asset_for_spec(&wgsl, spec)
                    .map_err(|e| format!("failed to compile shader `{path}`: {e}"))?;
                script_host
                    .register_portable_shader(path.as_str(), &rstb)
                    .map_err(|e| format!("failed to register shader `{path}`: {e}"))?;
                file.register_shader(path.as_str(), rstb);
            }
            SceneAsset::Model3d { path } => {
                if unresolved_model3d.contains(path.as_str()) {
                    continue;
                }
                let disk_path = on_disk(folder, path);
                let meta = fs::symlink_metadata(&disk_path)
                    .map_err(|e| format!("could not read 3D model `{path}`: {e}"))?;
                if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                    return Err(format!("could not read 3D model `{path}`: it is not a regular file"));
                }
                let bytes = fs::read(&disk_path)
                    .map_err(|e| format!("could not read 3D model `{path}`: {e}"))?;
                file.register_model3d_validated(path.as_str(), &bytes)
                    .map_err(|e| format!("invalid 3D model `{path}`: {e}"))?;
            }
            SceneAsset::Audio { .. } => {}
            SceneAsset::Script { path } => {
                let luau = source_by_path
                    .get(path.as_str())
                    .copied()
                    .map(str::to_owned)
                    .or_else(|| fs::read_to_string(on_disk(folder, path)).ok())
                    .ok_or_else(|| format!("missing script source `{path}`"))?;
                let bytecode = compile_script_asset(&luau)
                    .map_err(|e| format!("failed to compile script `{path}`: {e}"))?;
                script_host
                    .register_script(path.as_str(), &bytecode, factory)
                    .map_err(|e| format!("failed to register script `{path}`: {e}"))?;
                file.register_script(path.as_str(), bytecode);
            }
        }
    }

    if let Some(font) = HbFont::decode(FALLBACK_FONT) {
        file.register_font("System", font.clone());
        file.register_font("System Italic", font.clone());
        file.register_font("", font);
    }

    Ok(file)
}

fn next_due_wake(machine: &Rc<RefCell<Option<MachineState>>>, target_ms: i64) -> Option<Moment> {
    let guard = machine.borrow();
    let state = guard.as_ref()?;
    if state.ended {
        return None;
    }
    let wake_moment = state.next_wake?;
    (wake_moment.0 <= target_ms).then_some(wake_moment)
}

#[derive(Default)]
struct StepEventsSink {
    script_events: Vec<ScriptEventReport>,
    audio_commands: Vec<Scene3dAudioCommand>,
    haptics: Vec<HapticEventReport>,
}

impl StepEventsSink {
    fn record(&mut self, substep_start_ms: f64, out: EngineStepOutput) {
        self.script_events.extend(out.script_events);
        self.audio_commands.extend(out.audio_commands);
        self.record_engine_haptics(substep_start_ms, out.haptic_commands);
    }

    fn record_engine_haptics(&mut self, substep_start_ms: f64, commands: Vec<EngineHapticCommand>) {
        for cmd in commands {
            let cmd_time_ms = substep_start_ms + f64::from(cmd.offset_ms);
            match cmd.kind {
                EngineHapticCommandKind::Prepare => {
                    self.haptics.push(HapticEventReport {
                        time_ms: cmd_time_ms,
                        kind: HapticEventKind::Prepare,
                    });
                }
                EngineHapticCommandKind::Preset { owner_id, preset, intensity } => {
                    self.haptics.push(HapticEventReport {
                        time_ms: cmd_time_ms,
                        kind: HapticEventKind::Preset {
                            source: "engine",
                            owner_id: Some(owner_id),
                            preset: preset.to_owned(),
                            intensity,
                        },
                    });
                }
                EngineHapticCommandKind::Pulses { owner_id, pulses } => {
                    for pulse in pulses {
                        self.haptics.push(HapticEventReport {
                            time_ms: substep_start_ms + f64::from(pulse.eval_offset_ms),
                            kind: HapticEventKind::Pulse {
                                owner_id,
                                duration_ms: pulse.duration_ms,
                                intensity: pulse.intensity,
                            },
                        });
                    }
                }
                EngineHapticCommandKind::Stop { owner_id } => {
                    self.haptics.push(HapticEventReport {
                        time_ms: cmd_time_ms,
                        kind: HapticEventKind::Stop { owner_id },
                    });
                }
            }
        }
    }

    fn record_action_haptics(&mut self, time_ms: f64, haptics: Vec<ActionHaptic>) {
        for h in haptics {
            self.haptics.push(HapticEventReport {
                time_ms,
                kind: HapticEventKind::Preset {
                    source: "action",
                    owner_id: None,
                    preset: h.preset,
                    intensity: h.intensity,
                },
            });
        }
    }

    fn drain_driver_haptics(&mut self, pending_haptics: &Rc<RefCell<Vec<(f64, ActionHaptic)>>>) {
        let drained = std::mem::take(&mut *pending_haptics.borrow_mut());
        for (time_ms, h) in drained {
            self.haptics.push(HapticEventReport {
                time_ms,
                kind: HapticEventKind::Preset {
                    source: "action",
                    owner_id: None,
                    preset: h.preset,
                    intensity: h.intensity,
                },
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn step_to(
    reconciler: &PageReconciler<'_>,
    player: &mut EnginePlayer,
    factory: &mut PersistentFactory<RecordingFactory>,
    current_t: &mut f64,
    target_t: f64,
    mut sink: Option<&mut StepEventsSink>,
) -> Result<(), String> {
    let plan = reconciler.plan.as_ref();
    let machine = &reconciler.machine;
    let now_ms = &reconciler.now_ms;
    let current_t_ms = &reconciler.current_t_ms;
    let pending = &reconciler.pending;
    let pending_haptics = &reconciler.pending_haptics;
    let target_ms = (target_t * 1000.0).round() as i64;
    let mut wakes_fired = 0usize;
    loop {
        let due_wake = if wakes_fired < MAX_WAKES_PER_SAMPLE {
            next_due_wake(machine, target_ms)
        } else {
            None
        };
        let stop_t = due_wake
            .map(|m| ((m.0.max(0) as f64) / 1000.0).clamp(*current_t, target_t))
            .unwrap_or(target_t);

        let remaining = (stop_t - *current_t).max(0.0);
        if remaining > 1e-9 {
            // Advance one bounded substep at a time so any script event fired
            // during an engine substep that schedules or replaces a wake is
            // observed before advancing past the new wake deadline.
            let substep_start_ms = *current_t * 1000.0;
            let dt = remaining.min(f64::from(MAX_STEP_DT)) as f32;
            *current_t = (*current_t + f64::from(dt)).min(stop_t);
            current_t_ms.set(*current_t * 1000.0);
            now_ms.set((*current_t * 1000.0).round() as i64);
            let out = player
                .step(&EngineStepInput { dt, ..EngineStepInput::default() })
                .map_err(|e| format!("engine step failed: {e:?}"))?;
            if let Some(s) = sink.as_deref_mut() {
                s.drain_driver_haptics(pending_haptics);
                s.record(substep_start_ms, out);
            } else {
                pending_haptics.borrow_mut().clear();
            }
            reconciler.apply_pending_page_switch(player, *current_t * 1000.0, sink.as_deref_mut())?;
            continue;
        }

        if let Some(wake_moment) = due_wake {
            *current_t = stop_t;
            let wake_ms = wake_moment.0 as f64;
            current_t_ms.set(wake_ms);
            wakes_fired = wakes_fired.saturating_add(1);
            let (page_ops, wake_haptics, same_wake) = {
                let mut guard = machine.borrow_mut();
                let Some(state) = guard.as_mut() else {
                    break;
                };
                if state.ended {
                    break;
                }
                let event = Event {
                    now: wake_moment,
                    side: Side::Client,
                    plan: plan.name(),
                    generation: state.record.generation(),
                    kind: EventKind::Wake,
                };
                let result = step(plan, state.record.clone(), std::mem::take(&mut state.view), event);
                let (mut tagged_ops, mut haptics, wake_update, ended) = collect_step_effects(&result.effects)?;
                state.record = result.record;
                state.view = result.view;
                state.next_wake = wake_update.flatten();
                state.ended = ended;
                if !state.ended {
                    let place = state.place;
                    let (settle_ops, settle_haptics, settle_wake, settle_ended) =
                        settle_ask_presentations(plan, &mut state.record, &mut state.view, place, wake_moment)?;
                    tagged_ops.extend(settle_ops);
                    haptics.extend(settle_haptics);
                    if let Some(w) = settle_wake {
                        state.next_wake = w;
                    }
                    state.ended = settle_ended;
                }
                let page_ops = state.reconcile_tagged_ops(plan, tagged_ops);
                (page_ops, haptics, state.next_wake == Some(wake_moment))
            };
            if let Some(s) = sink.as_deref_mut()
                && !wake_haptics.is_empty()
            {
                s.record_action_haptics(wake_ms, wake_haptics);
            }
            match page_ops {
                PageOps::Switch(switch_ops) => {
                    now_ms.set(wake_moment.0);
                    current_t_ms.set(wake_ms);
                    *reconciler.page_switch.borrow_mut() = Some(switch_ops);
                    reconciler.apply_pending_page_switch(player, wake_ms, sink.as_deref_mut())?;
                }
                PageOps::Incremental(ops) if !ops.is_empty() => {
                    now_ms.set(wake_moment.0);
                    current_t_ms.set(wake_ms);
                    pending.borrow_mut().extend(ops);
                    let out = player
                        .step(&EngineStepInput { dt: 0.0, ..EngineStepInput::default() })
                        .map_err(|e| format!("engine step failed: {e:?}"))?;
                    if let Some(s) = sink.as_deref_mut() {
                        s.drain_driver_haptics(pending_haptics);
                        s.record(wake_ms, out);
                    } else {
                        pending_haptics.borrow_mut().clear();
                    }
                    reconciler.apply_pending_page_switch(player, wake_ms, sink.as_deref_mut())?;
                }
                PageOps::Incremental(_) => {}
            }
            if same_wake {
                // Stop firing identical zero-progress wakes, but finish advancing to `target_t`.
                wakes_fired = MAX_WAKES_PER_SAMPLE;
            }
            continue;
        }

        break;
    }

    *current_t = target_t;
    current_t_ms.set(target_t * 1000.0);
    now_ms.set(target_ms);
    // Run one recording draw pass so text shaping, shape composition, and bounds are fully realized.
    let mut renderer = factory.borrow().make_renderer();
    let _ = player.scene.draw(&mut renderer, factory);
    Ok(())
}

fn find_slot_by_name(scene: &Scene, name: &str) -> Option<u32> {
    let mut fallback = None;
    for idx in 0..scene.tree.slot_count() {
        let Ok(raw) = u32::try_from(idx) else {
            break;
        };
        let node = NodeIdx(raw);
        if !scene.tree.is_idx_alive(node) {
            continue;
        }
        if scene.node_name(node) == Some(name) {
            if scene.tree.kind(node) == NodeKind::Box {
                return Some(raw);
            }
            if fallback.is_none() {
                fallback = Some(raw);
            }
        }
    }
    fallback
}

fn find_descendant_of_kind(scene: &Scene, root_slot: u32, want: NodeKind) -> Option<NodeIdx> {
    let mut stack = vec![root_slot];
    while let Some(cur) = stack.pop() {
        let node = NodeIdx(cur);
        if !scene.tree.is_idx_alive(node) {
            continue;
        }
        if scene.tree.kind(node) == want {
            return Some(node);
        }
        for child in scene.node_children(cur).into_iter().rev() {
            stack.push(child);
        }
    }
    None
}

fn json_f64(value: f64) -> JsonValue {
    if value.is_finite() {
        let rounded = if value.abs() < 1e-7 { 0.0 } else { value };
        Number::from_f64(rounded).map_or(JsonValue::Null, JsonValue::Number)
    } else {
        JsonValue::Null
    }
}

fn json_f32(value: f32) -> JsonValue {
    json_f64(f64::from(value))
}

fn collect_named_targets(scene: &Scene) -> Vec<String> {
    let mut names = Vec::new();
    for idx in 0..scene.tree.slot_count() {
        let Ok(raw) = u32::try_from(idx) else {
            break;
        };
        let node = NodeIdx(raw);
        if !scene.tree.is_idx_alive(node) {
            continue;
        }
        let Some(name) = scene.node_name(node) else {
            continue;
        };
        if name.is_empty() || names.iter().any(|existing: &String| existing == name) {
            continue;
        }
        if scene.node_world_bounds(raw).is_some() {
            names.push(name.to_owned());
            if names.len() >= MAX_TARGETS {
                break;
            }
        }
    }
    names
}

fn read_bounds_entry(scene: &Scene, target: &str, viewport: (f32, f32)) -> Result<Map<String, JsonValue>, String> {
    let slot = find_slot_by_name(scene, target)
        .ok_or_else(|| format!("element `{target}` not found in evaluated scene"))?;
    let aabb = scene
        .node_world_bounds(slot)
        .ok_or_else(|| format!("element `{target}` has no laid-out bounds"))?;
    let x = aabb.min_x;
    let y = aabb.min_y;
    let width = (aabb.max_x - aabb.min_x).max(0.0);
    let height = (aabb.max_y - aabb.min_y).max(0.0);
    let (vw, vh) = viewport;

    let ix0 = x.max(0.0);
    let iy0 = y.max(0.0);
    let ix1 = (x + width).min(vw);
    let iy1 = (y + height).min(vh);
    let inter_w = (ix1 - ix0).max(0.0);
    let inter_h = (iy1 - iy0).max(0.0);
    let area = width * height;
    let inside = if area > 0.0 {
        ((inter_w * inter_h) / area).clamp(0.0, 1.0)
    } else if x >= 0.0 && x <= vw && y >= 0.0 && y <= vh {
        1.0
    } else {
        0.0
    };

    let mut obj = Map::new();
    obj.insert("x".to_owned(), json_f32(x));
    obj.insert("y".to_owned(), json_f32(y));
    obj.insert("width".to_owned(), json_f32(width));
    obj.insert("height".to_owned(), json_f32(height));
    obj.insert("inside".to_owned(), json_f32(inside));
    Ok(obj)
}

fn read_bounds_sample(scene: &Scene, target: &str, viewport: (f32, f32), at: f64) -> Result<JsonValue, String> {
    let mut obj = read_bounds_entry(scene, target, viewport)?;
    let (vw, vh) = viewport;
    obj.insert("at".to_owned(), json_f64(at));
    obj.insert(
        "viewport".to_owned(),
        JsonValue::Array(vec![json_f32(vw), json_f32(vh)]),
    );
    Ok(JsonValue::Object(obj))
}

fn read_multi_bounds_sample(
    scene: &Scene,
    targets: &[String],
    viewport: (f32, f32),
    at: f64,
) -> Result<JsonValue, String> {
    let mut bounds_map = Map::new();
    for target in targets {
        let entry = read_bounds_entry(scene, target, viewport)?;
        bounds_map.insert(target.clone(), JsonValue::Object(entry));
    }
    let mut sample = Map::new();
    sample.insert("at".to_owned(), json_f64(at));
    sample.insert("bounds".to_owned(), JsonValue::Object(bounds_map));
    Ok(JsonValue::Object(sample))
}

fn read_element_text(scene: &Scene, target: &str) -> Option<String> {
    let slot = find_slot_by_name(scene, target)?;
    let text_node = find_descendant_of_kind(scene, slot, NodeKind::Text)?;
    let text_id = TextId(scene.tree.payload(text_node));
    let entry = scene.texts.text(text_id)?;
    let mut out = String::new();
    for &run_id in &entry.runs {
        if let Some(run) = scene.texts.run(run_id) {
            out.push_str(&run.text);
        }
    }
    Some(out)
}

fn read_texts_snapshot(scene: &Scene, ids: &[String]) -> JsonValue {
    let mut map = Map::new();
    for id in ids {
        let val = read_element_text(scene, id).map_or(JsonValue::Null, JsonValue::String);
        map.insert(id.clone(), val);
    }
    JsonValue::Object(map)
}

fn script_event_to_json(ev: &ScriptEventReport) -> JsonValue {
    let mut obj = Map::new();
    obj.insert("name".to_owned(), JsonValue::String(ev.name.clone()));
    let payload = match &ev.payload {
        ScriptEventPayload::None => JsonValue::Null,
        ScriptEventPayload::Bool(b) => JsonValue::Bool(*b),
        ScriptEventPayload::Number(n) => json_f64(*n),
        ScriptEventPayload::String(s) => JsonValue::String(s.clone()),
    };
    obj.insert("payload".to_owned(), payload);
    JsonValue::Object(obj)
}

fn audio_command_to_json(cmd: &Scene3dAudioCommand) -> JsonValue {
    let mut obj = Map::new();
    obj.insert("path".to_owned(), JsonValue::String(cmd.path.clone()));
    obj.insert(
        "action".to_owned(),
        JsonValue::String(if cmd.stop { "stop" } else { "play" }.to_owned()),
    );
    obj.insert("volume".to_owned(), json_f32(cmd.volume));
    obj.insert("pitch".to_owned(), json_f32(cmd.pitch));
    obj.insert("loop".to_owned(), JsonValue::Bool(cmd.looping));
    JsonValue::Object(obj)
}

fn haptic_event_to_json(ev: &HapticEventReport) -> JsonValue {
    let mut obj = Map::new();
    obj.insert("timeMs".to_owned(), json_f64(ev.time_ms));
    match &ev.kind {
        HapticEventKind::Prepare => {
            obj.insert("kind".to_owned(), JsonValue::String("prepare".to_owned()));
        }
        HapticEventKind::Preset { source, owner_id, preset, intensity } => {
            obj.insert("kind".to_owned(), JsonValue::String("preset".to_owned()));
            obj.insert("source".to_owned(), JsonValue::String((*source).to_owned()));
            if let Some(id) = owner_id {
                obj.insert("ownerId".to_owned(), JsonValue::Number(Number::from(*id)));
            }
            obj.insert("preset".to_owned(), JsonValue::String(preset.clone()));
            obj.insert("intensity".to_owned(), json_f32(*intensity));
        }
        HapticEventKind::Pulse { owner_id, duration_ms, intensity } => {
            obj.insert("kind".to_owned(), JsonValue::String("pulse".to_owned()));
            obj.insert("ownerId".to_owned(), JsonValue::Number(Number::from(*owner_id)));
            obj.insert(
                "durationMs".to_owned(),
                JsonValue::Number(Number::from(*duration_ms)),
            );
            obj.insert("intensity".to_owned(), json_f32(*intensity));
        }
        HapticEventKind::Stop { owner_id } => {
            obj.insert("kind".to_owned(), JsonValue::String("stop".to_owned()));
            obj.insert("ownerId".to_owned(), JsonValue::Number(Number::from(*owner_id)));
        }
    }
    JsonValue::Object(obj)
}

fn resolve_element_point(
    scene: &Scene,
    target: &str,
    local: Option<(f32, f32)>,
) -> Result<((f32, f32), (f32, f32)), String> {
    let slot = find_slot_by_name(scene, target)
        .ok_or_else(|| format!("element `{target}` not found in evaluated scene"))?;
    let aabb = scene
        .node_world_bounds(slot)
        .ok_or_else(|| format!("element `{target}` has no laid-out bounds"))?;
    let (lx, ly) = match local {
        Some((x, y)) => (x, y),
        None => ((aabb.max_x - aabb.min_x) * 0.5, (aabb.max_y - aabb.min_y) * 0.5),
    };
    Ok(((aabb.min_x + lx, aabb.min_y + ly), (lx, ly)))
}

#[allow(clippy::too_many_arguments)]
fn execute_eval_step(
    step_idx: usize,
    eval_step: &EvalStep,
    reconciler: &PageReconciler<'_>,
    player: &mut EnginePlayer,
    factory: &mut PersistentFactory<RecordingFactory>,
    current_t: &mut f64,
    read_texts: &[String],
    all_haptics: &mut Vec<HapticEventReport>,
) -> Result<JsonValue, String> {
    let plan = reconciler.plan.as_ref();
    let machine = &reconciler.machine;
    let now_ms = &reconciler.now_ms;
    let current_t_ms = &reconciler.current_t_ms;
    let pending = &reconciler.pending;
    let pending_haptics = &reconciler.pending_haptics;
    let mut result = Map::new();
    result.insert("step".to_owned(), JsonValue::Number(Number::from(step_idx)));
    let mut sink = StepEventsSink::default();

    match eval_step {
        EvalStep::TapElement { target, local, pointer_id } => {
            let ((wx, wy), (lx, ly)) = resolve_element_point(&player.scene, target, *local)?;
            let step_ms = *current_t * 1000.0;
            current_t_ms.set(step_ms);
            let down = player
                .step(&EngineStepInput {
                    dt: 0.0,
                    pointer_events: vec![EnginePointerEvent::Down {
                        x: wx,
                        y: wy,
                        pointer_id: *pointer_id,
                    }],
                    ..EngineStepInput::default()
                })
                .map_err(|e| format!("engine step failed: {e:?}"))?;
            let mut pointer_hit = down.pointer_hit;
            let mut consumed = down.taken_pointer;
            sink.drain_driver_haptics(pending_haptics);
            sink.record(step_ms, down);
            reconciler.apply_pending_page_switch(player, step_ms, Some(&mut sink))?;

            let up = player
                .step(&EngineStepInput {
                    dt: 0.0,
                    pointer_events: vec![EnginePointerEvent::Up {
                        x: wx,
                        y: wy,
                        pointer_id: *pointer_id,
                    }],
                    ..EngineStepInput::default()
                })
                .map_err(|e| format!("engine step failed: {e:?}"))?;
            pointer_hit |= up.pointer_hit;
            consumed |= up.taken_pointer;
            sink.drain_driver_haptics(pending_haptics);
            sink.record(step_ms, up);
            reconciler.apply_pending_page_switch(player, step_ms, Some(&mut sink))?;

            let mut renderer = factory.borrow().make_renderer();
            let _ = player.scene.draw(&mut renderer, factory);

            result.insert("action".to_owned(), JsonValue::String("tap".to_owned()));
            result.insert("target".to_owned(), JsonValue::String(target.clone()));
            result.insert(
                "point".to_owned(),
                JsonValue::Array(vec![json_f32(wx), json_f32(wy)]),
            );
            result.insert(
                "local".to_owned(),
                JsonValue::Array(vec![json_f32(lx), json_f32(ly)]),
            );
            result.insert("pointerHit".to_owned(), JsonValue::Bool(pointer_hit));
            result.insert("consumed".to_owned(), JsonValue::Bool(consumed));
        }
        EvalStep::TapPoint { x, y, pointer_id } => {
            let step_ms = *current_t * 1000.0;
            current_t_ms.set(step_ms);
            let down = player
                .step(&EngineStepInput {
                    dt: 0.0,
                    pointer_events: vec![EnginePointerEvent::Down {
                        x: *x,
                        y: *y,
                        pointer_id: *pointer_id,
                    }],
                    ..EngineStepInput::default()
                })
                .map_err(|e| format!("engine step failed: {e:?}"))?;
            let mut pointer_hit = down.pointer_hit;
            let mut consumed = down.taken_pointer;
            sink.drain_driver_haptics(pending_haptics);
            sink.record(step_ms, down);
            reconciler.apply_pending_page_switch(player, step_ms, Some(&mut sink))?;

            let up = player
                .step(&EngineStepInput {
                    dt: 0.0,
                    pointer_events: vec![EnginePointerEvent::Up {
                        x: *x,
                        y: *y,
                        pointer_id: *pointer_id,
                    }],
                    ..EngineStepInput::default()
                })
                .map_err(|e| format!("engine step failed: {e:?}"))?;
            pointer_hit |= up.pointer_hit;
            consumed |= up.taken_pointer;
            sink.drain_driver_haptics(pending_haptics);
            sink.record(step_ms, up);
            reconciler.apply_pending_page_switch(player, step_ms, Some(&mut sink))?;

            let mut renderer = factory.borrow().make_renderer();
            let _ = player.scene.draw(&mut renderer, factory);

            result.insert("action".to_owned(), JsonValue::String("tap".to_owned()));
            result.insert(
                "point".to_owned(),
                JsonValue::Array(vec![json_f32(*x), json_f32(*y)]),
            );
            result.insert("pointerHit".to_owned(), JsonValue::Bool(pointer_hit));
            result.insert("consumed".to_owned(), JsonValue::Bool(consumed));
        }
        EvalStep::PointerDown { target, x, y, pointer_id } => {
            let ((wx, wy), local_pair) = if let Some(t) = target {
                let (w, l) = resolve_element_point(&player.scene, t, Some((*x, *y)))?;
                (w, Some(l))
            } else {
                ((*x, *y), None)
            };
            let step_ms = *current_t * 1000.0;
            current_t_ms.set(step_ms);
            let out = player
                .step(&EngineStepInput {
                    dt: 0.0,
                    pointer_events: vec![EnginePointerEvent::Down {
                        x: wx,
                        y: wy,
                        pointer_id: *pointer_id,
                    }],
                    ..EngineStepInput::default()
                })
                .map_err(|e| format!("engine step failed: {e:?}"))?;
            let pointer_hit = out.pointer_hit;
            let consumed = out.taken_pointer;
            sink.drain_driver_haptics(pending_haptics);
            sink.record(step_ms, out);
            reconciler.apply_pending_page_switch(player, step_ms, Some(&mut sink))?;
            let mut renderer = factory.borrow().make_renderer();
            let _ = player.scene.draw(&mut renderer, factory);

            result.insert("action".to_owned(), JsonValue::String("pointerDown".to_owned()));
            if let Some(t) = target {
                result.insert("target".to_owned(), JsonValue::String(t.clone()));
            }
            result.insert(
                "point".to_owned(),
                JsonValue::Array(vec![json_f32(wx), json_f32(wy)]),
            );
            if let Some((lx, ly)) = local_pair {
                result.insert(
                    "local".to_owned(),
                    JsonValue::Array(vec![json_f32(lx), json_f32(ly)]),
                );
            }
            result.insert("pointerHit".to_owned(), JsonValue::Bool(pointer_hit));
            result.insert("consumed".to_owned(), JsonValue::Bool(consumed));
        }
        EvalStep::PointerMove { target, x, y, dt, pointer_id } => {
            let ((wx, wy), local_pair) = if let Some(t) = target {
                let (w, l) = resolve_element_point(&player.scene, t, Some((*x, *y)))?;
                (w, Some(l))
            } else {
                ((*x, *y), None)
            };
            let substep_start_ms = *current_t * 1000.0;
            let next_t = *current_t + f64::from(*dt);
            if next_t > MAX_EVAL_TIME {
                return Err(format!(
                    "`steps[{step_idx}]` advances past {MAX_EVAL_TIME} seconds"
                ));
            }
            *current_t = next_t;
            current_t_ms.set(*current_t * 1000.0);
            now_ms.set((*current_t * 1000.0).round() as i64);
            let out = player
                .step(&EngineStepInput {
                    dt: *dt,
                    pointer_events: vec![EnginePointerEvent::Move {
                        x: wx,
                        y: wy,
                        dt: *dt,
                        pointer_id: *pointer_id,
                    }],
                    ..EngineStepInput::default()
                })
                .map_err(|e| format!("engine step failed: {e:?}"))?;
            let pointer_hit = out.pointer_hit;
            let consumed = out.taken_pointer;
            sink.drain_driver_haptics(pending_haptics);
            sink.record(substep_start_ms, out);
            reconciler.apply_pending_page_switch(player, *current_t * 1000.0, Some(&mut sink))?;
            let mut renderer = factory.borrow().make_renderer();
            let _ = player.scene.draw(&mut renderer, factory);

            result.insert("action".to_owned(), JsonValue::String("pointerMove".to_owned()));
            if let Some(t) = target {
                result.insert("target".to_owned(), JsonValue::String(t.clone()));
            }
            result.insert(
                "point".to_owned(),
                JsonValue::Array(vec![json_f32(wx), json_f32(wy)]),
            );
            if let Some((lx, ly)) = local_pair {
                result.insert(
                    "local".to_owned(),
                    JsonValue::Array(vec![json_f32(lx), json_f32(ly)]),
                );
            }
            result.insert("pointerHit".to_owned(), JsonValue::Bool(pointer_hit));
            result.insert("consumed".to_owned(), JsonValue::Bool(consumed));
        }
        EvalStep::PointerUp { target, x, y, pointer_id } => {
            let ((wx, wy), local_pair) = if let Some(t) = target {
                let (w, l) = resolve_element_point(&player.scene, t, Some((*x, *y)))?;
                (w, Some(l))
            } else {
                ((*x, *y), None)
            };
            let step_ms = *current_t * 1000.0;
            current_t_ms.set(step_ms);
            let out = player
                .step(&EngineStepInput {
                    dt: 0.0,
                    pointer_events: vec![EnginePointerEvent::Up {
                        x: wx,
                        y: wy,
                        pointer_id: *pointer_id,
                    }],
                    ..EngineStepInput::default()
                })
                .map_err(|e| format!("engine step failed: {e:?}"))?;
            let pointer_hit = out.pointer_hit;
            let consumed = out.taken_pointer;
            sink.drain_driver_haptics(pending_haptics);
            sink.record(step_ms, out);
            reconciler.apply_pending_page_switch(player, step_ms, Some(&mut sink))?;
            let mut renderer = factory.borrow().make_renderer();
            let _ = player.scene.draw(&mut renderer, factory);

            result.insert("action".to_owned(), JsonValue::String("pointerUp".to_owned()));
            if let Some(t) = target {
                result.insert("target".to_owned(), JsonValue::String(t.clone()));
            }
            result.insert(
                "point".to_owned(),
                JsonValue::Array(vec![json_f32(wx), json_f32(wy)]),
            );
            if let Some((lx, ly)) = local_pair {
                result.insert(
                    "local".to_owned(),
                    JsonValue::Array(vec![json_f32(lx), json_f32(ly)]),
                );
            }
            result.insert("pointerHit".to_owned(), JsonValue::Bool(pointer_hit));
            result.insert("consumed".to_owned(), JsonValue::Bool(consumed));
        }
        EvalStep::PointerCancel { pointer_id } => {
            let step_ms = *current_t * 1000.0;
            current_t_ms.set(step_ms);
            let out = player
                .step(&EngineStepInput {
                    dt: 0.0,
                    pointer_events: vec![EnginePointerEvent::Cancel { pointer_id: *pointer_id }],
                    ..EngineStepInput::default()
                })
                .map_err(|e| format!("engine step failed: {e:?}"))?;
            let consumed = out.taken_pointer;
            sink.drain_driver_haptics(pending_haptics);
            sink.record(step_ms, out);
            reconciler.apply_pending_page_switch(player, step_ms, Some(&mut sink))?;
            let mut renderer = factory.borrow().make_renderer();
            let _ = player.scene.draw(&mut renderer, factory);

            result.insert("action".to_owned(), JsonValue::String("pointerCancel".to_owned()));
            result.insert("consumed".to_owned(), JsonValue::Bool(consumed));
        }
        EvalStep::At { seconds } => {
            if *seconds < *current_t - 1e-9 {
                return Err(format!(
                    "`steps[{step_idx}].at` ({seconds}) must not move backwards from current time ({current_t:.3})"
                ));
            }
            step_to(
                reconciler,
                player,
                factory,
                current_t,
                *seconds,
                Some(&mut sink),
            )?;
            result.insert("action".to_owned(), JsonValue::String("at".to_owned()));
            result.insert("at".to_owned(), json_f64(*current_t));
        }
        EvalStep::Wait { seconds } => {
            let target_t = *current_t + *seconds;
            if target_t > MAX_EVAL_TIME {
                return Err(format!(
                    "`steps[{step_idx}].wait` advances past {MAX_EVAL_TIME} seconds"
                ));
            }
            step_to(
                reconciler,
                player,
                factory,
                current_t,
                target_t,
                Some(&mut sink),
            )?;
            result.insert("action".to_owned(), JsonValue::String("wait".to_owned()));
            result.insert("at".to_owned(), json_f64(*current_t));
        }
        EvalStep::Environment { reduce_motion, dark } => {
            let mut new_rm = *reduce_motion;
            let mut new_dark = *dark;
            let step_ms = *current_t * 1000.0;
            current_t_ms.set(step_ms);
            let (page_ops, env_haptics) = {
                let mut guard = machine.borrow_mut();
                if let Some(state) = guard.as_mut()
                    && !state.ended
                {
                    let mut env = state.view.environment.clone();
                    if let Some(rm) = *reduce_motion {
                        env.reduce_motion = rm;
                    }
                    if let Some(d) = *dark {
                        env.dark = d;
                    }
                    new_rm = Some(env.reduce_motion);
                    new_dark = Some(env.dark);
                    let ev = Event {
                        now: Moment(now_ms.get()),
                        side: Side::Client,
                        plan: plan.name(),
                        generation: state.record.generation(),
                        kind: EventKind::Environment { environment: env },
                    };
                    let res = step(
                        plan,
                        state.record.clone(),
                        std::mem::take(&mut state.view),
                        ev,
                    );
                    let (tagged_ops, haptics, wake_update, ended) = collect_step_effects(&res.effects)?;
                    state.record = res.record;
                    state.view = res.view;
                    if let Some(next_wake) = wake_update {
                        state.next_wake = next_wake;
                    }
                    state.ended = ended;
                    let page_ops = state.reconcile_tagged_ops(plan, tagged_ops);
                    (page_ops, haptics)
                } else {
                    (PageOps::Incremental(Vec::new()), Vec::new())
                }
            };
            if !env_haptics.is_empty() {
                sink.record_action_haptics(step_ms, env_haptics);
            }
            if let Some(rm) = new_rm {
                reconciler.reduce_motion.set(rm);
                player.scene.set_reduce_motion(rm);
            }
            match page_ops {
                PageOps::Switch(switch_ops) => {
                    *reconciler.page_switch.borrow_mut() = Some(switch_ops);
                    reconciler.apply_pending_page_switch(player, step_ms, Some(&mut sink))?;
                }
                PageOps::Incremental(ops) => {
                    if !ops.is_empty() {
                        pending.borrow_mut().extend(ops);
                    }
                    let out = player
                        .step(&EngineStepInput { dt: 0.0, ..EngineStepInput::default() })
                        .map_err(|e| format!("engine step failed: {e:?}"))?;
                    sink.drain_driver_haptics(pending_haptics);
                    sink.record(step_ms, out);
                    reconciler.apply_pending_page_switch(player, step_ms, Some(&mut sink))?;
                }
            }
            let mut renderer = factory.borrow().make_renderer();
            let _ = player.scene.draw(&mut renderer, factory);

            result.insert("action".to_owned(), JsonValue::String("environment".to_owned()));
            if let Some(rm) = new_rm {
                result.insert("reduceMotion".to_owned(), JsonValue::Bool(rm));
            }
            if let Some(d) = new_dark {
                result.insert("dark".to_owned(), JsonValue::Bool(d));
            }
        }
    }

    let ended = machine.borrow().as_ref().is_some_and(|s| s.ended);
    result.insert(
        "events".to_owned(),
        JsonValue::Array(sink.script_events.iter().map(script_event_to_json).collect()),
    );
    result.insert(
        "audio".to_owned(),
        JsonValue::Array(sink.audio_commands.iter().map(audio_command_to_json).collect()),
    );
    result.insert(
        "haptics".to_owned(),
        JsonValue::Array(sink.haptics.iter().map(haptic_event_to_json).collect()),
    );
    all_haptics.extend(sink.haptics);
    result.insert("ended".to_owned(), JsonValue::Bool(ended));
    if !read_texts.is_empty() {
        result.insert("texts".to_owned(), read_texts_snapshot(&player.scene, read_texts));
    }
    Ok(JsonValue::Object(result))
}

fn read_text_size(scene: &mut Scene, target: &str, at: f64) -> Result<JsonValue, String> {
    let slot = find_slot_by_name(scene, target)
        .ok_or_else(|| format!("text element `{target}` not found in evaluated scene"))?;
    let text_node = find_descendant_of_kind(scene, slot, NodeKind::Text)
        .ok_or_else(|| format!("element `{target}` does not hold a text node"))?;
    let text_id = TextId(scene.tree.payload(text_node));
    let _ = scene.texts.ensure_shaped(text_id);
    let entry = scene
        .texts
        .text(text_id)
        .ok_or_else(|| format!("text node `{target}` is not alive"))?;
    let width = if entry.bounds.max_x > entry.bounds.min_x {
        entry.bounds.max_x - entry.bounds.min_x
    } else if entry.layout_width.is_finite() {
        entry.layout_width.max(0.0)
    } else {
        0.0
    };
    let height = if entry.bounds.max_y > entry.bounds.min_y {
        entry.bounds.max_y - entry.bounds.min_y
    } else if entry.layout_height.is_finite() {
        entry.layout_height.max(0.0)
    } else {
        0.0
    };
    let glyphs = scene.texts.collect_glyph_paint_items(text_id);
    let lines: u32 = glyphs
        .iter()
        .map(|g| g.meta.line_index.saturating_add(1))
        .max()
        .unwrap_or(if height > 0.0 { 1 } else { 0 });

    let mut obj = Map::new();
    obj.insert("at".to_owned(), json_f64(at));
    obj.insert("width".to_owned(), json_f32(width));
    obj.insert("height".to_owned(), json_f32(height));
    obj.insert("lines".to_owned(), JsonValue::Number(Number::from(lines)));
    Ok(JsonValue::Object(obj))
}

fn shape_paint_flags(scene: &Scene, sid: ShapeId) -> (bool, bool) {
    let Some(shape) = scene.shapes.shape(sid) else {
        return (false, false);
    };
    let mut has_fill = false;
    let mut has_stroke = false;
    for &pid in &shape.paints {
        if let Some(paint) = scene.shapes.paint(pid) {
            match paint.kind {
                PaintKind::Fill { .. } => has_fill = true,
                PaintKind::Stroke { .. } => has_stroke = true,
            }
        }
    }
    (has_fill, has_stroke)
}

fn shapes_have_same_geometry(scene: &Scene, a: ShapeId, b: ShapeId) -> bool {
    let (Some(sa), Some(sb)) = (scene.shapes.shape(a), scene.shapes.shape(b)) else {
        return false;
    };
    sa.composed.verbs() == sb.composed.verbs() && sa.composed.points() == sb.composed.points()
}

fn read_path_length(scene: &Scene, target: &str, at: f64) -> Result<JsonValue, String> {
    let slot = find_slot_by_name(scene, target)
        .ok_or_else(|| format!("path/svg element `{target}` not found in evaluated scene"))?;

    let mut painted_by_parent: Vec<(NodeIdx, Vec<ShapeId>)> = Vec::new();
    let mut parent_index: HashMap<NodeIdx, usize> = HashMap::new();
    let mut all_shapes: Vec<ShapeId> = Vec::new();
    let mut stack = vec![slot];
    while let Some(cur) = stack.pop() {
        let node = NodeIdx(cur);
        if !scene.tree.is_idx_alive(node) {
            continue;
        }
        if scene.tree.kind(node) == NodeKind::Shape {
            let sid = ShapeId(scene.tree.payload(node));
            if let Some(shape) = scene.shapes.shape(sid) {
                all_shapes.push(sid);
                if !shape.paints.is_empty() {
                    let parent = scene.tree.parent(node);
                    if let Some(&group_idx) = parent_index.get(&parent) {
                        if let Some((_, list)) = painted_by_parent.get_mut(group_idx) {
                            list.push(sid);
                        }
                    } else {
                        let group_idx = painted_by_parent.len();
                        parent_index.insert(parent, group_idx);
                        painted_by_parent.push((parent, vec![sid]));
                    }
                }
            }
        }
        for child in scene.node_children(cur).into_iter().rev() {
            stack.push(child);
        }
    }

    // Collapse compiler-emitted split stroke/fill copies of the same logical path
    // (`apart == true`: stroke-only `ShapeBase` immediately followed by fill-only
    // `ShapeBase` carrying the original un-dashed contours under the same parent).
    let mut logical_shapes: Vec<ShapeId> = Vec::new();
    for (_, siblings) in painted_by_parent {
        if let [first, second] = siblings.as_slice() {
            let (f0, s0) = shape_paint_flags(scene, *first);
            let (f1, s1) = shape_paint_flags(scene, *second);
            if !f0 && s0 && f1 && !s1 {
                logical_shapes.push(*second);
                continue;
            }
        }
        let mut idx = 0usize;
        while let Some(&cur) = siblings.get(idx) {
            if let Some(&next) = siblings.get(idx.saturating_add(1)) {
                let (f0, s0) = shape_paint_flags(scene, cur);
                let (f1, s1) = shape_paint_flags(scene, next);
                if !f0 && s0 && f1 && !s1 && shapes_have_same_geometry(scene, cur, next) {
                    idx = idx.saturating_add(1);
                    continue;
                }
            }
            logical_shapes.push(cur);
            idx = idx.saturating_add(1);
        }
    }

    let chosen = if !logical_shapes.is_empty() {
        logical_shapes
    } else {
        all_shapes
    };
    if chosen.is_empty() {
        return Err(format!("element `{target}` contains no SVG/vector shape contours"));
    }

    let mut total_length = 0.0f64;
    let mut contour_count = 0usize;
    for sid in chosen {
        let Some(shape) = scene.shapes.shape(sid) else {
            continue;
        };
        let mut iter = ContourMeasureIter::new(&shape.composed, 0.25);
        while let Some(contour) = iter.next() {
            total_length += f64::from(contour.length());
            contour_count = contour_count.saturating_add(1);
        }
    }

    let mut obj = Map::new();
    obj.insert("at".to_owned(), json_f64(at));
    obj.insert("length".to_owned(), json_f64(total_length));
    obj.insert("contours".to_owned(), JsonValue::Number(Number::from(contour_count)));
    Ok(JsonValue::Object(obj))
}

fn read_le_f32(buf: &[u8], offset: usize) -> Option<f32> {
    let end = offset.checked_add(4)?;
    let bytes: [u8; 4] = buf.get(offset..end)?.try_into().ok()?;
    Some(f32::from_le_bytes(bytes))
}

fn read_le_u32(buf: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    let bytes: [u8; 4] = buf.get(offset..end)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

fn read_le_i32(buf: &[u8], offset: usize) -> Option<i32> {
    let end = offset.checked_add(4)?;
    let bytes: [u8; 4] = buf.get(offset..end)?.try_into().ok()?;
    Some(i32::from_le_bytes(bytes))
}

fn decode_packed_field(ubo: &[u8], field: &UniformField) -> Option<JsonValue> {
    let off = field.byte_offset as usize;
    match field.kind {
        UniformFieldKind::F32 => Some(json_f32(read_le_f32(ubo, off)?)),
        UniformFieldKind::Vec2 => Some(JsonValue::Array(vec![
            json_f32(read_le_f32(ubo, off)?),
            json_f32(read_le_f32(ubo, off.checked_add(4)?)?),
        ])),
        UniformFieldKind::Vec3 => Some(JsonValue::Array(vec![
            json_f32(read_le_f32(ubo, off)?),
            json_f32(read_le_f32(ubo, off.checked_add(4)?)?),
            json_f32(read_le_f32(ubo, off.checked_add(8)?)?),
        ])),
        UniformFieldKind::Vec4 => Some(JsonValue::Array(vec![
            json_f32(read_le_f32(ubo, off)?),
            json_f32(read_le_f32(ubo, off.checked_add(4)?)?),
            json_f32(read_le_f32(ubo, off.checked_add(8)?)?),
            json_f32(read_le_f32(ubo, off.checked_add(12)?)?),
        ])),
        UniformFieldKind::Color => {
            let to_u8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            let r = to_u8(read_le_f32(ubo, off)?);
            let g = to_u8(read_le_f32(ubo, off.checked_add(4)?)?);
            let b = to_u8(read_le_f32(ubo, off.checked_add(8)?)?);
            let a = to_u8(read_le_f32(ubo, off.checked_add(12)?)?);
            let hex = if a == 255 {
                format!("#{r:02x}{g:02x}{b:02x}")
            } else {
                format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
            };
            Some(JsonValue::String(hex))
        }
        UniformFieldKind::Bool => Some(JsonValue::Bool(read_le_u32(ubo, off)? != 0)),
        UniformFieldKind::U32 => Some(JsonValue::Number(Number::from(read_le_u32(ubo, off)?))),
        UniformFieldKind::I32 => Some(JsonValue::Number(Number::from(read_le_i32(ubo, off)?))),
    }
}

fn uniform_value_to_json(val: &ShaderUniformValue) -> JsonValue {
    match *val {
        ShaderUniformValue::Float(v) => json_f32(v),
        ShaderUniformValue::Vec2([x, y]) => JsonValue::Array(vec![json_f32(x), json_f32(y)]),
        ShaderUniformValue::Vec3([x, y, z]) => {
            JsonValue::Array(vec![json_f32(x), json_f32(y), json_f32(z)])
        }
        ShaderUniformValue::Vec4([x, y, z, w]) => {
            JsonValue::Array(vec![json_f32(x), json_f32(y), json_f32(z), json_f32(w)])
        }
        ShaderUniformValue::Color(argb) => {
            let [a, r, g, b] = argb.to_be_bytes();
            let hex = if a == 255 {
                format!("#{r:02x}{g:02x}{b:02x}")
            } else {
                format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
            };
            JsonValue::String(hex)
        }
        ShaderUniformValue::Bool(b) => JsonValue::Bool(b),
        ShaderUniformValue::Int(i) => JsonValue::Number(Number::from(i)),
        ShaderUniformValue::Uint(u) => JsonValue::Number(Number::from(u)),
    }
}

enum InputTarget {
    Shader(ShaderId),
    Model3d(Model3dId),
    Scene3d(Scene3dId),
}

fn resolve_input_target(scene: &Scene, target: &str) -> Result<InputTarget, String> {
    let slot = find_slot_by_name(scene, target)
        .ok_or_else(|| format!("shader, model3d, or scene3d `{target}` not found in evaluated scene"))?;
    let node = NodeIdx(slot);

    // 1. Direct target node first (handles an explicit id on a ShaderEffect / ShaderPaint / Scene3d / Model3d / ShaderDrawable).
    match scene.tree.kind(node) {
        NodeKind::Scene3d => {
            let s3id = Scene3dId(scene.tree.payload(node));
            if scene.scene3d.entry(s3id).is_some() {
                return Ok(InputTarget::Scene3d(s3id));
            }
        }
        NodeKind::Model3d => {
            let mid = Model3dId(scene.tree.payload(node));
            if scene.models.model(mid).is_some() {
                return Ok(InputTarget::Model3d(mid));
            }
        }
        NodeKind::ShaderDrawable | NodeKind::ShaderEffect | NodeKind::ShaderPaint => {
            let sid = ShaderId(scene.tree.payload(node));
            if scene.shaders.shader(sid).is_some() {
                return Ok(InputTarget::Shader(sid));
            }
        }
        _ => {}
    }
    // 2. Primary scene / 3D / surface-shader drawables take priority over attached effects/paints
    //    so a `scene3d` or `model3d` with a nested `shader-effect` resolves to the primary scene.
    if let Some(scene3d_node) = find_descendant_of_kind(scene, slot, NodeKind::Scene3d) {
        let s3id = Scene3dId(scene.tree.payload(scene3d_node));
        if scene.scene3d.entry(s3id).is_some() {
            return Ok(InputTarget::Scene3d(s3id));
        }
    }
    if let Some(model_node) = find_descendant_of_kind(scene, slot, NodeKind::Model3d) {
        let mid = Model3dId(scene.tree.payload(model_node));
        if scene.models.model(mid).is_some() {
            return Ok(InputTarget::Model3d(mid));
        }
    }
    for kind in [NodeKind::ShaderDrawable, NodeKind::ShaderEffect, NodeKind::ShaderPaint] {
        if let Some(shader_node) = find_descendant_of_kind(scene, slot, kind) {
            let sid = ShaderId(scene.tree.payload(shader_node));
            if scene.shaders.shader(sid).is_some() {
                return Ok(InputTarget::Shader(sid));
            }
        }
    }
    // 3. Attached ShaderEffect or ShaderPaint on the box / text / shape node.
    if let Some(sid) = scene.shaders.owner_effect(node).or_else(|| scene.shaders.owner_paint(node)) {
        return Ok(InputTarget::Shader(sid));
    }
    // 4. Attached ShaderPaint on a child Text or Shape node.
    if let Some(text_node) = find_descendant_of_kind(scene, slot, NodeKind::Text)
        && let Some(sid) = scene.shaders.owner_paint(text_node)
    {
        return Ok(InputTarget::Shader(sid));
    }
    if let Some(shape_node) = find_descendant_of_kind(scene, slot, NodeKind::Shape)
        && let Some(sid) = scene.shaders.owner_paint(shape_node)
    {
        return Ok(InputTarget::Shader(sid));
    }

    Err(format!(
        "element `{target}` is neither a `shader`/`shader-effect`/`shader-paint`, a `model3d`, nor a `scene3d`"
    ))
}

fn read_inputs_sample(scene: &Scene, target: &str, at: f64) -> Result<(&'static str, JsonValue), String> {
    match resolve_input_target(scene, target)? {
        InputTarget::Shader(sid) => {
            let entry = scene
                .shaders
                .shader(sid)
                .ok_or_else(|| format!("shader `{target}` is not alive"))?;
            let mut values = BTreeMap::<String, JsonValue>::new();
            let overrides = scene.shaders.collect_uniform_inputs(sid);
            // Pack through `ShaderInterface::pack_inputs_ubo` and decode back so
            // reported values match the exact clamped and defaulted values the
            // shader receives on the GPU.
            if let Some(aid) = entry.asset_id
                && let Some(asset) = scene.shaders.registered_asset(aid)
            {
                let ubo = asset.interface.pack_inputs_ubo(&overrides);
                for field in &asset.interface.fields {
                    if let Some(val) = decode_packed_field(&ubo, field) {
                        values.insert(field.name.clone(), val);
                    }
                }
                for (name, val) in &overrides {
                    if !values.contains_key(name) {
                        values.insert(name.clone(), uniform_value_to_json(val));
                    }
                }
            } else {
                for (name, val) in &overrides {
                    values.insert(name.clone(), uniform_value_to_json(val));
                }
            }
            let mut values_map = Map::new();
            for (k, v) in values {
                values_map.insert(k, v);
            }

            let role = match entry.role {
                ShaderNodeRole::Surface => "shader",
                ShaderNodeRole::Effect => "shader-effect",
                ShaderNodeRole::Paint => "shader-paint",
            };
            let mut sample = Map::new();
            sample.insert("at".to_owned(), json_f64(at));
            sample.insert("time".to_owned(), json_f32(entry.time));
            sample.insert("paused".to_owned(), JsonValue::Bool(entry.paused));
            sample.insert("values".to_owned(), JsonValue::Object(values_map));
            Ok((role, JsonValue::Object(sample)))
        }
        InputTarget::Model3d(mid) => {
            let entry = scene
                .models
                .model(mid)
                .ok_or_else(|| format!("model3d `{target}` is not alive"))?;
            let env = match entry.environment_preset {
                Model3dEnvironmentPreset::Studio => "studio",
                Model3dEnvironmentPreset::Warm => "warm",
                Model3dEnvironmentPreset::Cool => "cool",
                Model3dEnvironmentPreset::Dark => "dark",
                Model3dEnvironmentPreset::Sunset => "sunset",
                Model3dEnvironmentPreset::Neon => "neon",
            };
            let tm = match entry.tone_mapping {
                Model3dToneMapping::AgX => "agx",
                Model3dToneMapping::Aces => "aces",
                Model3dToneMapping::Linear => "linear",
            };
            let mut values_map = Map::new();
            values_map.insert("yaw".to_owned(), json_f32(entry.yaw));
            values_map.insert("pitch".to_owned(), json_f32(entry.pitch));
            values_map.insert("distance".to_owned(), json_f32(entry.distance));
            values_map.insert("fov".to_owned(), json_f32(entry.fov));
            values_map.insert("orbit".to_owned(), JsonValue::Bool(entry.orbit_enabled));
            values_map.insert("autoRotate".to_owned(), json_f32(entry.auto_rotate_speed));
            values_map.insert("exposure".to_owned(), json_f32(entry.exposure));
            values_map.insert("environment".to_owned(), JsonValue::String(env.to_owned()));
            values_map.insert("toneMapping".to_owned(), JsonValue::String(tm.to_owned()));
            values_map.insert(
                "animationClip".to_owned(),
                JsonValue::String(entry.animation_clip.clone()),
            );
            values_map.insert("animationTime".to_owned(), json_f32(entry.animation_time));
            values_map.insert("paused".to_owned(), JsonValue::Bool(entry.paused));
            values_map.insert("shadow".to_owned(), JsonValue::Bool(entry.shadow));

            let mut sample = Map::new();
            sample.insert("at".to_owned(), json_f64(at));
            sample.insert("values".to_owned(), JsonValue::Object(values_map));
            Ok(("model3d", JsonValue::Object(sample)))
        }
        InputTarget::Scene3d(s3id) => {
            let entry = scene
                .scene3d
                .entry(s3id)
                .ok_or_else(|| format!("scene3d `{target}` is not alive"))?;
            let world = entry.world.borrow();
            let env = match world.environment {
                Model3dEnvironmentPreset::Studio => "studio",
                Model3dEnvironmentPreset::Warm => "warm",
                Model3dEnvironmentPreset::Cool => "cool",
                Model3dEnvironmentPreset::Dark => "dark",
                Model3dEnvironmentPreset::Sunset => "sunset",
                Model3dEnvironmentPreset::Neon => "neon",
            };
            let tm = match world.tone_mapping {
                Model3dToneMapping::AgX => "agx",
                Model3dToneMapping::Aces => "aces",
                Model3dToneMapping::Linear => "linear",
            };
            let shadow = match world.shadow_mode {
                Scene3dShadowMode::None => "none",
                Scene3dShadowMode::Contact => "contact",
                Scene3dShadowMode::Directional => "directional",
            };
            let mut diagnostics_map = Map::new();
            diagnostics_map.insert("paused".to_owned(), JsonValue::Bool(entry.paused));
            diagnostics_map.insert("timeScale".to_owned(), json_f32(entry.time_scale));
            diagnostics_map.insert("resolutionScale".to_owned(), json_f32(entry.resolution_scale));
            diagnostics_map.insert("environment".to_owned(), JsonValue::String(env.to_owned()));
            diagnostics_map.insert("exposure".to_owned(), json_f32(world.exposure));
            diagnostics_map.insert("toneMapping".to_owned(), JsonValue::String(tm.to_owned()));
            diagnostics_map.insert("shadow".to_owned(), JsonValue::String(shadow.to_owned()));
            diagnostics_map.insert(
                "entityCount".to_owned(),
                JsonValue::Number(Number::from(world.live_entity_count)),
            );
            diagnostics_map.insert(
                "lightCount".to_owned(),
                JsonValue::Number(Number::from(world.live_light_count)),
            );
            diagnostics_map.insert(
                "batchInstances".to_owned(),
                JsonValue::Number(Number::from(world.total_batch_instances)),
            );
            diagnostics_map.insert(
                "cameraPosition".to_owned(),
                JsonValue::Array(vec![
                    json_f32(world.camera.position[0]),
                    json_f32(world.camera.position[1]),
                    json_f32(world.camera.position[2]),
                ]),
            );
            match world.camera.projection {
                CameraProjection::Perspective { fov_deg, .. } => {
                    diagnostics_map.insert("cameraFov".to_owned(), json_f32(fov_deg));
                }
                CameraProjection::Ortho { height, .. } => {
                    diagnostics_map.insert("cameraOrthoHeight".to_owned(), json_f32(height));
                }
            }
            diagnostics_map.insert(
                "owesTime".to_owned(),
                JsonValue::Bool(scene.scene3d.effective_owes_time(s3id, &scene.tree)),
            );
            if let Some(err) = &entry.last_error {
                diagnostics_map.insert("error".to_owned(), JsonValue::String(format!("{err:?}")));
            }
            let mut bound = BTreeMap::<String, JsonValue>::new();
            for (k, v) in &entry.inputs {
                let jv = match v {
                    ScriptInputValue::Number(n) => json_f64(*n),
                    ScriptInputValue::Bool(b) => JsonValue::Bool(*b),
                    ScriptInputValue::String(s) => JsonValue::String(s.clone()),
                    ScriptInputValue::Color(argb) => {
                        let [a, r, g, b] = argb.to_be_bytes();
                        let hex = if a == 255 {
                            format!("#{r:02x}{g:02x}{b:02x}")
                        } else {
                            format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
                        };
                        JsonValue::String(hex)
                    }
                    ScriptInputValue::Trigger(t) => JsonValue::Number(Number::from(*t)),
                    ScriptInputValue::Image(asset_ref)
                    | ScriptInputValue::Video(asset_ref)
                    | ScriptInputValue::Model3d(asset_ref)
                    | ScriptInputValue::Material3d(asset_ref) => JsonValue::String(
                        asset_ref
                            .as_ref()
                            .map(ScriptAssetRef::display_label)
                            .unwrap_or_default(),
                    ),
                    ScriptInputValue::Artboard(asset_name) => {
                        JsonValue::String(asset_name.clone().unwrap_or_default())
                    }
                };
                bound.insert(k.clone(), jv);
            }
            let values_map: Map<String, JsonValue> = bound.into_iter().collect();

            let mut sample = Map::new();
            sample.insert("at".to_owned(), json_f64(at));
            sample.insert("time".to_owned(), json_f32(world.elapsed_time));
            sample.insert("paused".to_owned(), JsonValue::Bool(entry.paused));
            sample.insert("values".to_owned(), JsonValue::Object(values_map));
            sample.insert("diagnostics".to_owned(), JsonValue::Object(diagnostics_map));
            Ok(("scene3d", JsonValue::Object(sample)))
        }
    }
}

pub(crate) fn run_eval(
    folder: &Path,
    root: &str,
    query: &EvalQuery,
    viewport_override: Option<(f32, f32)>,
    emit_json: bool,
    out: &mut dyn Write,
) -> i32 {
    let loaded = match load(folder) {
        Ok(loaded) => loaded,
        Err(said) => return said::say(out, emit_json, &said),
    };
    let handed: Vec<(&str, &str)> = loaded
        .files
        .iter()
        .map(|(p, text)| (p.as_str(), text.as_str()))
        .collect();
    let rows: Vec<Asset<'_>> = loaded
        .assets
        .iter()
        .map(|(p, kind, bytes)| Asset { path: p.as_str(), kind: *kind, bytes: *bytes })
        .collect();
    let owned_media = load_resolved_media(folder, &loaded.assets);
    let resolved_media: Vec<ResolvedMedia<'_>> = owned_media
        .iter()
        .map(OwnedResolvedMedia::as_resolved)
        .collect();
    let drawings = crate::symbols::symbol_drawings();
    let built = match primer_folder::compile_with_media(
        &Folder {
            root,
            header: HEADER,
            files: &handed,
            assets: &rows,
            drawings: &drawings,
        },
        &resolved_media,
    ) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => {
            if emit_json {
                let _ = writeln!(out, "{}", refused.json());
            } else {
                let _ = write!(out, "{}", refused.text(&handed));
            }
            return REFUSED;
        }
    };

    let plan = built.loaded_plan();

    let viewport = viewport_override.or(query.viewport).unwrap_or(DEFAULT_VIEWPORT);
    let StartedSession { ops, startup_haptics, machine } = match start_session(
        plan,
        viewport,
        query.event.as_deref(),
        query.component.as_deref(),
        query.dark,
        query.reduce_motion,
    ) {
        Ok(session) => session,
        Err(msg) => {
            return emit_eval_error(out, emit_json, &msg);
        }
    };

    let mut factory = PersistentFactory::new(RecordingFactory::new());
    let Some(persistent_ctx) = factory.persistent_context() else {
        return emit_eval_error(
            out,
            emit_json,
            "PersistentFactory failed to yield a persistent context",
        );
    };
    let script_factory: Rc<RefCell<Box<dyn Factory>>> =
        Rc::new(RefCell::new(Box::new(persistent_ctx)));
    let script_host = Rc::new(RefCell::new(EngineScriptHost::new()));
    let file = {
        let mut host_ref = script_host.borrow_mut();
        match open_headless_file(
            folder,
            &built,
            &loaded,
            viewport,
            &mut factory,
            &mut host_ref,
        ) {
            Ok(file) => file,
            Err(msg) => return emit_eval_error(out, emit_json, &msg),
        }
    };
    let script_backend: Box<dyn nux::engine::ExternalScriptBackend> = Box::new(
        EngineScriptBackend::new(Rc::clone(&script_host), Rc::clone(&script_factory)),
    );
    let mut player = match file.instantiate_with_script_backend(0, Some(script_backend)) {
        Ok(player) => player,
        Err(err) => {
            return emit_eval_error(out, emit_json, &format!("failed to instantiate scene: {err:?}"));
        }
    };
    player.scene.set_reduce_motion(query.reduce_motion);
    let shared_plan = Rc::new(plan.clone());
    let shared_machine = Rc::new(RefCell::new(machine));
    let shared_now_ms = Rc::new(Cell::new(0i64));
    let shared_current_t_ms = Rc::new(Cell::new(0.0f64));
    let pending = Rc::new(RefCell::new(ops));
    let pending_haptics: Rc<RefCell<Vec<(f64, ActionHaptic)>>> = Rc::new(RefCell::new(Vec::new()));
    let page_switch: Rc<RefCell<Option<Vec<Operation>>>> = Rc::new(RefCell::new(None));
    let reconciler = PageReconciler {
        file: &file,
        script_host: Rc::clone(&script_host),
        script_factory: Rc::clone(&script_factory),
        plan: Rc::clone(&shared_plan),
        machine: Rc::clone(&shared_machine),
        now_ms: Rc::clone(&shared_now_ms),
        current_t_ms: Rc::clone(&shared_current_t_ms),
        pending: Rc::clone(&pending),
        pending_haptics: Rc::clone(&pending_haptics),
        page_switch: Rc::clone(&page_switch),
        reduce_motion: Cell::new(query.reduce_motion),
    };
    reconciler.attach_driver(&mut player);

    let mut eval_sink = StepEventsSink::default();
    if !startup_haptics.is_empty() {
        eval_sink.record_action_haptics(0.0, startup_haptics);
    }

    // Mount initial scene writes at t = 0 before advancing the evaluation clock
    // so mounted nodes receive the full elapsed time of positive timestamps
    // and any t = 0 mount pulses are captured into the haptic stream.
    let mount_out = match player.step(&EngineStepInput { dt: 0.0, ..EngineStepInput::default() }) {
        Ok(out) => out,
        Err(err) => {
            return emit_eval_error(out, emit_json, &format!("engine step failed: {err:?}"));
        }
    };
    eval_sink.drain_driver_haptics(&pending_haptics);
    eval_sink.record(0.0, mount_out);
    if let Err(msg) = reconciler.apply_pending_page_switch(&mut player, 0.0, Some(&mut eval_sink)) {
        return emit_eval_error(out, emit_json, &msg);
    }

    let mut current_t = 0.0f64;
    let mut step_results: Vec<JsonValue> = Vec::with_capacity(query.steps.len());
    if !query.steps.is_empty() {
        // Realize initial layout bounds before step 0 so tap targets have exact world AABBs.
        let mut renderer = factory.borrow().make_renderer();
        let _ = player.scene.draw(&mut renderer, &mut factory);

        for (step_idx, eval_step) in query.steps.iter().enumerate() {
            match execute_eval_step(
                step_idx,
                eval_step,
                &reconciler,
                &mut player,
                &mut factory,
                &mut current_t,
                &query.read_texts,
                &mut eval_sink.haptics,
            ) {
                Ok(res) => step_results.push(res),
                Err(msg) => return emit_eval_error(out, emit_json, &msg),
            }
        }
    }

    let ended_during_steps = !query.steps.is_empty()
        && shared_machine.borrow().as_ref().is_some_and(|s| s.ended);
    let sample_times: Vec<f64> = if ended_during_steps && !query.at_explicit {
        Vec::new()
    } else if !query.steps.is_empty() && !query.at_explicit {
        vec![current_t]
    } else {
        if !query.steps.is_empty()
            && let Some(&earliest) = query.at.iter().min_by(|a, b| a.total_cmp(b))
            && earliest < current_t - 1e-9
        {
            return emit_eval_error(
                out,
                emit_json,
                &format!(
                    "`at` timestamp ({earliest}) is earlier than post-steps time ({current_t:.3}); use `{{\"at\": ...}}` or `{{\"wait\": ...}}` inside `steps`"
                ),
            );
        }
        query.at.clone()
    };

    // Sort unique timestamps monotonically so we step forward cleanly once, then map back.
    let mut indexed_times: Vec<(usize, f64)> = sample_times.iter().copied().enumerate().collect();
    indexed_times.sort_by(|a, b| a.1.total_cmp(&b.1));

    let is_multi_bounds = query.all_targets || query.targets.is_some();
    let mut resolved_multi_targets: Option<Vec<String>> = query.targets.clone();
    let mut results_by_idx: Vec<Option<JsonValue>> = vec![None; sample_times.len()];
    let mut detected_kind: Option<&'static str> = None;

    let mut haptics_cursor = if query.steps.is_empty() { 0 } else { eval_sink.haptics.len() };
    for (orig_idx, target_t) in indexed_times {
        let haptics_before = haptics_cursor;
        if let Err(msg) = step_to(
            &reconciler,
            &mut player,
            &mut factory,
            &mut current_t,
            target_t,
            Some(&mut eval_sink),
        ) {
            return emit_eval_error(out, emit_json, &msg);
        }
        let sample = match query.read {
            EvalReadKind::Bounds if is_multi_bounds => {
                let names = resolved_multi_targets
                    .get_or_insert_with(|| collect_named_targets(&player.scene));
                read_multi_bounds_sample(&player.scene, names, viewport, target_t)
            }
            EvalReadKind::Bounds => {
                read_bounds_sample(&player.scene, &query.target, viewport, target_t)
            }
            EvalReadKind::TextSize => read_text_size(&mut player.scene, &query.target, target_t),
            EvalReadKind::PathLength => read_path_length(&player.scene, &query.target, target_t),
            EvalReadKind::Inputs => match read_inputs_sample(&player.scene, &query.target, target_t) {
                Ok((kind, sample)) => {
                    detected_kind = Some(kind);
                    Ok(sample)
                }
                Err(e) => Err(e),
            },
            EvalReadKind::Haptics => {
                let mut obj = Map::new();
                obj.insert("at".to_owned(), json_f64(target_t));
                let slice = eval_sink.haptics.get(haptics_before..).unwrap_or(&[]);
                obj.insert(
                    "newHaptics".to_owned(),
                    JsonValue::Array(slice.iter().map(haptic_event_to_json).collect()),
                );
                Ok(JsonValue::Object(obj))
            }
        };
        match sample {
            Ok(val) => {
                if let Some(slot) = results_by_idx.get_mut(orig_idx) {
                    *slot = Some(val);
                }
            }
            Err(msg) => return emit_eval_error(out, emit_json, &msg),
        }
        haptics_cursor = eval_sink.haptics.len();
    }

    let samples: Vec<JsonValue> = results_by_idx.into_iter().flatten().collect();
    let mut root_obj = Map::new();
    if is_multi_bounds {
        let names = resolved_multi_targets.unwrap_or_default();
        root_obj.insert(
            "targets".to_owned(),
            JsonValue::Array(names.into_iter().map(JsonValue::String).collect()),
        );
    } else if !query.target.is_empty() {
        root_obj.insert("target".to_owned(), JsonValue::String(query.target.clone()));
    }
    root_obj.insert("read".to_owned(), JsonValue::String(query.read.as_str().to_owned()));
    if let Some(kind) = detected_kind {
        root_obj.insert("kind".to_owned(), JsonValue::String(kind.to_owned()));
    }
    root_obj.insert(
        "viewport".to_owned(),
        JsonValue::Array(vec![json_f32(viewport.0), json_f32(viewport.1)]),
    );

    if samples.len() == 1
        && let Some(JsonValue::Object(first)) = samples.first()
    {
        for (k, v) in first {
            root_obj.insert(k.clone(), v.clone());
        }
    }
    root_obj.insert("samples".to_owned(), JsonValue::Array(samples));
    if !eval_sink.haptics.is_empty() || query.read == EvalReadKind::Haptics {
        root_obj.insert(
            "haptics".to_owned(),
            JsonValue::Array(eval_sink.haptics.iter().map(haptic_event_to_json).collect()),
        );
    }
    if !step_results.is_empty() {
        root_obj.insert("stepResults".to_owned(), JsonValue::Array(step_results));
        let ended = shared_machine.borrow().as_ref().is_some_and(|s| s.ended);
        root_obj.insert("ended".to_owned(), JsonValue::Bool(ended));
    }
    if !query.read_texts.is_empty() {
        root_obj.insert(
            "texts".to_owned(),
            read_texts_snapshot(&player.scene, &query.read_texts),
        );
    }

    let payload = JsonValue::Object(root_obj);
    if emit_json {
        if let Ok(text) = serde_json::to_string(&payload) {
            let _ = writeln!(out, "{text}");
        }
    } else {
        write_eval_text(out, &payload);
    }
    CLEAN
}

fn emit_eval_error(out: &mut dyn Write, emit_json: bool, message: &str) -> i32 {
    if emit_json {
        let mut obj = Map::new();
        obj.insert("error".to_owned(), JsonValue::String(message.to_owned()));
        if let Ok(text) = serde_json::to_string(&JsonValue::Object(obj)) {
            let _ = writeln!(out, "{text}");
        }
    } else {
        let _ = writeln!(out, "error: {message}");
    }
    REFUSED
}

fn write_eval_text(out: &mut dyn Write, payload: &JsonValue) {
    let target = payload
        .get("target")
        .and_then(JsonValue::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| {
            payload
                .get("targets")
                .and_then(JsonValue::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(JsonValue::as_str)
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .unwrap_or_default()
        });
    let read = payload.get("read").and_then(JsonValue::as_str).unwrap_or("");
    let _ = writeln!(out, "{read} {target}");
    if let Some(samples) = payload.get("samples").and_then(JsonValue::as_array) {
        for sample in samples {
            let at = sample.get("at").and_then(JsonValue::as_f64).unwrap_or(0.0);
            match read {
                "bounds" => {
                    if let Some(bounds_map) = sample.get("bounds").and_then(JsonValue::as_object) {
                        let _ = writeln!(out, "  at={at:.3}s");
                        for (id, entry) in bounds_map {
                            let x = entry.get("x").and_then(JsonValue::as_f64).unwrap_or(0.0);
                            let y = entry.get("y").and_then(JsonValue::as_f64).unwrap_or(0.0);
                            let w = entry.get("width").and_then(JsonValue::as_f64).unwrap_or(0.0);
                            let h = entry.get("height").and_then(JsonValue::as_f64).unwrap_or(0.0);
                            let inside = entry.get("inside").and_then(JsonValue::as_f64).unwrap_or(0.0);
                            let _ = writeln!(
                                out,
                                "    {id}: x={x:.2} y={y:.2} width={w:.2} height={h:.2} inside={inside:.3}"
                            );
                        }
                    } else {
                        let x = sample.get("x").and_then(JsonValue::as_f64).unwrap_or(0.0);
                        let y = sample.get("y").and_then(JsonValue::as_f64).unwrap_or(0.0);
                        let w = sample.get("width").and_then(JsonValue::as_f64).unwrap_or(0.0);
                        let h = sample.get("height").and_then(JsonValue::as_f64).unwrap_or(0.0);
                        let inside = sample.get("inside").and_then(JsonValue::as_f64).unwrap_or(0.0);
                        let _ = writeln!(
                            out,
                            "  at={at:.3}s x={x:.2} y={y:.2} width={w:.2} height={h:.2} inside={inside:.3}"
                        );
                    }
                }
                "text.size" => {
                    let w = sample.get("width").and_then(JsonValue::as_f64).unwrap_or(0.0);
                    let h = sample.get("height").and_then(JsonValue::as_f64).unwrap_or(0.0);
                    let lines = sample.get("lines").and_then(JsonValue::as_u64).unwrap_or(0);
                    let _ = writeln!(out, "  at={at:.3}s width={w:.2} height={h:.2} lines={lines}");
                }
                "path.length" => {
                    let len = sample.get("length").and_then(JsonValue::as_f64).unwrap_or(0.0);
                    let contours = sample.get("contours").and_then(JsonValue::as_u64).unwrap_or(0);
                    let _ = writeln!(out, "  at={at:.3}s length={len:.2} contours={contours}");
                }
                "inputs" => {
                    let values = sample
                        .get("values")
                        .and_then(|v| serde_json::to_string(v).ok())
                        .unwrap_or_else(|| "{}".to_owned());
                    if let Some(diag) = sample.get("diagnostics").and_then(|v| serde_json::to_string(v).ok()) {
                        let _ = writeln!(out, "  at={at:.3}s {values} diagnostics={diag}");
                    } else {
                        let _ = writeln!(out, "  at={at:.3}s {values}");
                    }
                }
                _ => {
                    if let Ok(line) = serde_json::to_string(sample) {
                        let _ = writeln!(out, "  {line}");
                    }
                }
            }
        }
    }
}

pub(crate) fn bad_flag_value(out: &mut dyn Write, json: bool, message: String) -> i32 {
    let _ = WRONG;
    said::say(out, json, &[Said::about_line(&said::NO_VALUE, message)])
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    fn minimal_glb() -> Vec<u8> {
        let mut bin = Vec::new();
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&f.to_le_bytes());
        }
        let json_str = format!(
            r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
            bin.len()
        );
        let mut json = json_str.into_bytes();
        while json.len() % 4 != 0 {
            json.push(b' ');
        }
        let total = 12usize
            .saturating_add(8)
            .saturating_add(json.len())
            .saturating_add(8)
            .saturating_add(bin.len());
        let mut glb = Vec::with_capacity(total);
        glb.extend_from_slice(b"glTF");
        glb.extend_from_slice(&2u32.to_le_bytes());
        glb.extend_from_slice(&(total as u32).to_le_bytes());
        glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        glb.extend_from_slice(&json);
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        glb.extend_from_slice(&bin);
        glb
    }

    #[test]
    fn open_headless_file_errors_when_non_standin_model3d_is_missing_on_disk() {
        let dir = std::env::temp_dir().join(format!(
            "nux-ask-eval-missing-model3d-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("media")).unwrap();
        fs::write(dir.join("media/vanished.glb"), minimal_glb()).unwrap();
        fs::write(
            dir.join("main.pr"),
            r#"use model3d from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Page()

component Page
  view
    model3d "media/vanished.glb" id="vanished" width=120 height=120
"#,
        )
        .unwrap();

        let loaded = load(&dir).expect("load folder");
        let handed: Vec<(&str, &str)> = loaded
            .files
            .iter()
            .map(|(p, text)| (p.as_str(), text.as_str()))
            .collect();
        let rows: Vec<Asset<'_>> = loaded
            .assets
            .iter()
            .map(|(p, kind, bytes)| Asset { path: p.as_str(), kind: *kind, bytes: *bytes })
            .collect();
        let drawings = crate::symbols::symbol_drawings();
        let Compiled::Built(built) = primer_folder::compile_with_media(
            &Folder {
                root: primer_folder::ROOT,
                header: HEADER,
                files: &handed,
                assets: &rows,
                drawings: &drawings,
            },
            &[],
        ) else {
            panic!("expected folder to compile while media/vanished.glb exists");
        };

        // Remove the direct on-disk model before opening the headless engine file.
        fs::remove_file(dir.join("media/vanished.glb")).unwrap();

        let mut factory = PersistentFactory::new(RecordingFactory::new());
        let mut script_host = EngineScriptHost::new();
        let err = match open_headless_file(
            &dir,
            &built,
            &loaded,
            DEFAULT_VIEWPORT,
            &mut factory,
            &mut script_host,
        ) {
            Ok(_) => panic!("missing non-standin GLB must return an error"),
            Err(err) => err,
        };
        assert!(
            err.contains("could not read 3D model `media/vanished.glb`"),
            "unexpected error message: {err}"
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
