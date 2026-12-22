//! Pure-Rust, device-free haptic command queue and scheduling primitives.
//!
//! `nux-engine` never links OS haptic frameworks or audio/vibration drivers.
//! Instead, motion tracks (`KeyFrameHaptic`) and pointer pre-warm hits
//! (`LayoutCssStyle.hapticPrepare`) enqueue deterministic [`EngineHapticCommand`]s
//! into [`HapticQueue`], which [`crate::EnginePlayer`] drains once per committed
//! step and `nux-capi` marshals onto the existing `"nux.haptic"` host command
//! contract.

use crate::compact_map::{CompactU64Map, CompactU64Set};
use crate::id::NodeIdx;
use crate::tree::TreeTable;

/// Maximum non-`Stop` haptic play commands published in a single engine step.
/// Lifecycle `Stop` commands live in a separate uncapped set and can never be
/// dropped by playback budget saturation.
pub const MAX_ENGINE_HAPTIC_PLAYS_PER_STEP: usize = 16;

/// Minimum physical pulse duration in milliseconds.
pub const MIN_HAPTIC_DURATION_MS: u32 = 1;

/// Maximum physical pulse duration in milliseconds.
pub const MAX_HAPTIC_DURATION_MS: u32 = 10_000;

/// Maximum number of pulses accepted in a single Luau `haptic({ ... })` call.
pub const MAX_SCRIPT_HAPTIC_PULSES_PER_CALL: usize = 64;

/// Maximum relative onset timestamp (`at`, in milliseconds) for a Luau haptic pulse.
pub const MAX_SCRIPT_HAPTIC_AT_MS: u32 = 30_000;

/// Closed set of 11 built-in perceptual haptic preset names.
pub const HAPTIC_PRESET_NAMES: [&str; 11] = [
    "selection",
    "light",
    "medium",
    "heavy",
    "soft",
    "rigid",
    "success",
    "warning",
    "error",
    "nudge",
    "buzz",
];

/// Returns the canonical `&'static str` for a built-in preset name, if valid.
pub fn canonical_haptic_preset(name: &str) -> Option<&'static str> {
    HAPTIC_PRESET_NAMES.iter().copied().find(|&p| p == name)
}

/// Canonical total duration in milliseconds for each built-in preset, used for
/// bounded owner expiry tracking.
pub fn preset_total_duration_ms(preset: &str) -> u32 {
    match preset {
        "selection" => 8,
        "light" => 15,
        "medium" => 25,
        "heavy" => 35,
        "soft" => 40,
        "rigid" => 10,
        "success" => 130,
        "warning" => 180,
        "error" => 290,
        "nudge" => 210,
        "buzz" => 1000,
        _ => 40,
    }
}

/// One physical haptic pulse inside an [`EngineHapticCommandKind::Pulses`] batch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EngineHapticPulse {
    /// Hardware inter-pulse off-delay in integer milliseconds relative to the
    /// previous pulse's end (`0` for the first pulse of a batch).
    pub delay_ms: u32,
    /// Physical pulse duration in real-world milliseconds (`1..=10_000`).
    pub duration_ms: u32,
    /// Normalized perceptual intensity (`0.0..=1.0`).
    pub intensity: f32,
    /// Unrounded within-step crossing time in milliseconds from the start of
    /// this step's `dt`, preserved strictly as deterministic evaluation metadata
    /// for `nux ask --eval`.
    pub eval_offset_ms: f32,
}

/// One deterministic haptic command drained from an engine step.
#[derive(Clone, Debug, PartialEq)]
pub struct EngineHapticCommand {
    /// Within-step trigger offset in milliseconds from the start of this step's
    /// `dt` (`0.0` for immediate/mount/stop triggers; accumulated crossing offset
    /// for motion sweeps). Used strictly as deterministic evaluation metadata;
    /// real-time hosts start pulse 0 immediately upon step receipt.
    pub offset_ms: f32,
    pub kind: EngineHapticCommandKind,
}

/// Payload of an [`EngineHapticCommand`].
#[derive(Clone, Debug, PartialEq)]
pub enum EngineHapticCommandKind {
    Prepare,
    Preset {
        owner_id: u64,
        preset: &'static str,
        intensity: f32,
    },
    Pulses {
        owner_id: u64,
        pulses: Vec<EngineHapticPulse>,
    },
    Stop {
        owner_id: u64,
    },
}

/// One custom haptic pulse requested by a Luau script (`context:haptic(...)` /
/// `scene:haptic(...)`) before normalization into hardware [`EngineHapticPulse`]s.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScriptHapticPulse {
    /// Relative onset time in milliseconds from call time (`0.0..=30_000.0`).
    pub at_ms: f32,
    /// Physical pulse duration in milliseconds (`1..=10_000`).
    pub duration_ms: u32,
    /// Normalized perceptual intensity (`0.0..=1.0`).
    pub intensity: f32,
}

/// Outbound haptic request queued by a Luau script instance before flushing
/// into [`HapticQueue`].
#[derive(Clone, Debug, PartialEq)]
pub enum ScriptHapticRequest {
    Preset {
        preset: &'static str,
        intensity: f32,
    },
    Pulses(Vec<ScriptHapticPulse>),
    Stop,
}

/// Forwarded haptic command or lifecycle teardown event emitted by a nested
/// sub-scene (such as an `Input<Component>` artboard inside a `<canvas>` script).
///
/// `scope_id` uniquely identifies the nested child `Scene` within its enclosing
/// script instance. The enclosing `Scene` remaps `(parent_script, scope_id,
/// child_owner_id)` to a unique parent-allocated owner ID in its own
/// [`HapticQueue`] so nested plays never collide with parent or sibling owners
/// and cancel cleanly on parent or child lifecycle boundaries.
#[derive(Clone, Debug, PartialEq)]
pub enum NestedHapticEvent {
    Command {
        scope_id: u64,
        command: EngineHapticCommand,
    },
    ScopeDropped {
        scope_id: u64,
    },
}

/// Coalesce a per-instance pending [`ScriptHapticRequest`] queue in O(1) time
/// and bounded space (`len <= 2`):
/// - `Stop` drops any prior unpublished plays and keeps a single leading `Stop`.
/// - `Preset` / `Pulses` replaces any trailing unpublished play while preserving
///   a leading `Stop`.
pub fn push_coalesced_script_haptic(
    queue: &mut Vec<ScriptHapticRequest>,
    req: ScriptHapticRequest,
) {
    match req {
        ScriptHapticRequest::Stop => {
            queue.clear();
            queue.push(ScriptHapticRequest::Stop);
        }
        play => {
            if matches!(
                queue.last(),
                Some(ScriptHapticRequest::Preset { .. } | ScriptHapticRequest::Pulses(_))
            ) {
                queue.pop();
            }
            queue.push(play);
        }
    }
}

/// Returns `true` iff `node` is alive, awake (no `ASLEEP`/`COLLAPSED` ancestor),
/// and CSS-visible (no `HIDDEN_IN_PLACE` without an explicit visible override).
#[inline]
pub(crate) fn is_haptic_owner_visible(tree: &TreeTable, node: NodeIdx) -> bool {
    tree.is_idx_alive(node) && tree.node_is_awake_in_tree(node) && tree.node_is_css_visible(node)
}

/// Normalize a Luau script pulse pattern into chronologically ordered hardware
/// pulses while preserving pulse 0's relative future `delay_ms` from call time.
///
/// Drops silent/non-positive/non-finite pulses, stably sorts by `at_ms`,
/// resolves coinciding `at_ms` (newest wins) and overlaps (truncating the
/// earlier pulse at the later rounded `at_ms`, min 1ms), and returns
/// `(first_eval_offset_ms, total_hw_ms_including_initial_delay, pulses)`.
pub fn normalize_script_pulses(
    raw: Vec<ScriptHapticPulse>,
) -> Option<(f32, u64, Vec<EngineHapticPulse>)> {
    let mut entries: Vec<ScriptHapticPulse> = raw
        .into_iter()
        .filter_map(|p| {
            if !p.at_ms.is_finite()
                || !p.intensity.is_finite()
                || p.intensity <= 0.0
                || p.duration_ms == 0
            {
                return None;
            }
            let intensity = p.intensity.clamp(0.0, 1.0);
            if !intensity.is_finite() || intensity <= 0.0 {
                return None;
            }
            Some(ScriptHapticPulse {
                at_ms: p.at_ms.clamp(0.0, MAX_SCRIPT_HAPTIC_AT_MS as f32),
                duration_ms: p
                    .duration_ms
                    .clamp(MIN_HAPTIC_DURATION_MS, MAX_HAPTIC_DURATION_MS),
                intensity,
            })
        })
        .collect();
    if entries.is_empty() {
        return None;
    }

    // Stable sort by onset time preserves newest-wins when two pulses share
    // the exact same timestamp.
    crate::compact_sort::sort_by(&mut entries, |a, b| a.at_ms.total_cmp(&b.at_ms));

    let mut out: Vec<EngineHapticPulse> = Vec::with_capacity(entries.len());
    let mut starts: Vec<u64> = Vec::with_capacity(entries.len());
    let mut hw_cursor_ms: u64 = 0;

    for entry in entries {
        let abs_start_ms = f64::from(entry.at_ms).round().max(0.0) as u64;

        // Drop any earlier pulse whose scheduled start is at or after this
        // pulse's rounded start (newest wins on coincidence).
        while let Some(&prev_start) = starts.last() {
            if abs_start_ms <= prev_start {
                out.pop();
                starts.pop();
                hw_cursor_ms = starts
                    .last()
                    .zip(out.last())
                    .map_or(0, |(&s, p)| s.saturating_add(u64::from(p.duration_ms)));
            } else {
                break;
            }
        }

        let delay_ms =
            if let (Some(&prev_start), Some(prev_pulse)) = (starts.last(), out.last_mut()) {
                if abs_start_ms < hw_cursor_ms {
                    let truncated = abs_start_ms
                        .saturating_sub(prev_start)
                        .clamp(u64::from(MIN_HAPTIC_DURATION_MS), u64::from(u32::MAX))
                        as u32;
                    prev_pulse.duration_ms = truncated;
                    hw_cursor_ms = prev_start.saturating_add(u64::from(truncated));
                    0u32
                } else {
                    abs_start_ms
                        .saturating_sub(hw_cursor_ms)
                        .min(u64::from(u32::MAX)) as u32
                }
            } else {
                // Pulse 0 preserves its relative future delay from call time.
                abs_start_ms.min(u64::from(u32::MAX)) as u32
            };

        let effective_start = if out.is_empty() {
            u64::from(delay_ms)
        } else {
            hw_cursor_ms.saturating_add(u64::from(delay_ms))
        };
        out.push(EngineHapticPulse {
            delay_ms,
            duration_ms: entry.duration_ms,
            intensity: entry.intensity,
            eval_offset_ms: entry.at_ms,
        });
        starts.push(effective_start);
        hw_cursor_ms = effective_start.saturating_add(u64::from(entry.duration_ms));
    }

    let first_offset = out.first()?.eval_offset_ms;
    Some((first_offset, hw_cursor_ms, out))
}

#[cfg(feature = "scripting-luau")]
fn haptic_host_err(msg: impl Into<String>) -> nux_luau_vm::HostError {
    nux_luau_vm::HostError::from(nux_luau_vm::Error::Host(msg.into()))
}

#[cfg(feature = "scripting-luau")]
fn parse_luau_pulse_fields(
    at_val: nux_luau_vm::Value,
    dur_val: nux_luau_vm::Value,
    int_val: nux_luau_vm::Value,
) -> Result<Option<ScriptHapticPulse>, nux_luau_vm::HostError> {
    use nux_luau_vm::Value;
    let at_f64 = match at_val {
        Value::Nil => 0.0,
        Value::Number(n) => n,
        Value::Integer(i) => i as f64,
        _ => return Err(haptic_host_err("haptic() pulse 'at' must be a number")),
    };
    let dur_f64 = match dur_val {
        Value::Number(n) => n,
        Value::Integer(i) => i as f64,
        _ => {
            return Err(haptic_host_err(
                "haptic() pulse 'duration' must be a number",
            ));
        }
    };
    let int_f64 = match int_val {
        Value::Nil => 0.5,
        Value::Number(n) => n,
        Value::Integer(i) => i as f64,
        _ => {
            return Err(haptic_host_err(
                "haptic() pulse 'intensity' must be a number",
            ));
        }
    };
    if !at_f64.is_finite()
        || !dur_f64.is_finite()
        || dur_f64 <= 0.0
        || !int_f64.is_finite()
        || int_f64 <= 0.0
    {
        return Ok(None);
    }
    let at_ms = at_f64.clamp(0.0, f64::from(MAX_SCRIPT_HAPTIC_AT_MS)) as f32;
    let duration_ms = dur_f64
        .clamp(
            f64::from(MIN_HAPTIC_DURATION_MS),
            f64::from(MAX_HAPTIC_DURATION_MS),
        )
        .round() as u32;
    let intensity = (int_f64 as f32).clamp(0.0, 1.0);
    if !intensity.is_finite() || intensity <= 0.0 {
        return Ok(None);
    }
    Ok(Some(ScriptHapticPulse {
        at_ms,
        duration_ms,
        intensity,
    }))
}

#[cfg(feature = "scripting-luau")]
fn parse_luau_pulse_table(
    ctx: &mut nux_luau_vm::HostCtx<'_>,
    tbl: &nux_luau_vm::Table,
) -> Result<Option<ScriptHapticPulse>, nux_luau_vm::HostError> {
    use nux_luau_vm::{HostError, Value};
    let at_val: Value = tbl.get_field(ctx, "at").map_err(HostError::from)?;
    let dur_val: Value = tbl.get_field(ctx, "duration").map_err(HostError::from)?;
    let int_val: Value = tbl.get_field(ctx, "intensity").map_err(HostError::from)?;
    parse_luau_pulse_fields(at_val, dur_val, int_val)
}

/// Shared Luau argument parser for built-in `<canvas>` `context:haptic(...)`
/// and `<scene3d>` `scene:haptic(...)`.
///
/// Supports all three overloads:
/// - `haptic(preset: string, intensity?: number)`
/// - `haptic({ at?: number, duration: number, intensity?: number })` (empty `{}` -> no-op)
/// - `haptic({ { at?, duration, intensity? }, ... })` (1-indexed, max 64 pulses)
#[cfg(feature = "scripting-luau")]
pub(crate) fn parse_luau_haptic_args(
    ctx: &mut nux_luau_vm::HostCtx<'_>,
    first_arg: isize,
) -> Result<Option<ScriptHapticRequest>, nux_luau_vm::HostError> {
    use nux_luau_vm::{HostError, Value};
    if (ctx.top() as isize) < first_arg {
        return Err(haptic_host_err(
            "haptic() expected preset string or pulse table",
        ));
    }
    match ctx.value(first_arg)? {
        Value::String(preset_str) => {
            let preset_name = preset_str.to_str(ctx).map_err(HostError::from)?;
            let second_arg = first_arg.saturating_add(1);
            let intensity_f64 = if (ctx.top() as isize) < second_arg {
                1.0
            } else {
                match ctx.value(second_arg)? {
                    Value::Nil => 1.0,
                    Value::Number(n) => n,
                    Value::Integer(i) => i as f64,
                    _ => return Err(haptic_host_err("haptic() intensity must be a number")),
                }
            };
            let Some(preset) = canonical_haptic_preset(&preset_name) else {
                return Ok(None);
            };
            if !intensity_f64.is_finite() || intensity_f64 <= 0.0 {
                return Ok(None);
            }
            let intensity = (intensity_f64 as f32).clamp(0.0, 1.0);
            if !intensity.is_finite() || intensity <= 0.0 {
                return Ok(None);
            }
            Ok(Some(ScriptHapticRequest::Preset { preset, intensity }))
        }
        Value::Table(tbl) => {
            let first_elem: Value = tbl.get(ctx, 1i64).map_err(HostError::from)?;
            if !first_elem.is_nil() {
                if tbl.raw_len(ctx).map_err(HostError::from)? > MAX_SCRIPT_HAPTIC_PULSES_PER_CALL {
                    return Err(haptic_host_err(format!(
                        "haptic() accepts at most {MAX_SCRIPT_HAPTIC_PULSES_PER_CALL} pulses per call"
                    )));
                }
                let mut pulses = Vec::new();
                let mut idx: i64 = 1;
                let mut cur = first_elem;
                while !cur.is_nil() {
                    if (idx as usize) > MAX_SCRIPT_HAPTIC_PULSES_PER_CALL {
                        return Err(haptic_host_err(format!(
                            "haptic() accepts at most {MAX_SCRIPT_HAPTIC_PULSES_PER_CALL} pulses per call"
                        )));
                    }
                    let Value::Table(pulse_tbl) = cur else {
                        return Err(haptic_host_err(format!(
                            "haptic() pulse entry at index {idx} must be a table"
                        )));
                    };
                    if let Some(pulse) = parse_luau_pulse_table(ctx, &pulse_tbl)? {
                        pulses.push(pulse);
                    }
                    idx = idx.saturating_add(1);
                    cur = tbl.get(ctx, idx).map_err(HostError::from)?;
                }
                if pulses.is_empty() {
                    Ok(None)
                } else {
                    Ok(Some(ScriptHapticRequest::Pulses(pulses)))
                }
            } else {
                let at_val: Value = tbl.get_field(ctx, "at").map_err(HostError::from)?;
                let dur_val: Value = tbl.get_field(ctx, "duration").map_err(HostError::from)?;
                let int_val: Value = tbl.get_field(ctx, "intensity").map_err(HostError::from)?;
                if at_val.is_nil() && dur_val.is_nil() && int_val.is_nil() {
                    return Ok(None);
                }
                match parse_luau_pulse_fields(at_val, dur_val, int_val)? {
                    Some(pulse) => Ok(Some(ScriptHapticRequest::Pulses(vec![pulse]))),
                    None => Ok(None),
                }
            }
        }
        _ => Err(haptic_host_err(
            "haptic() expected preset string or pulse table",
        )),
    }
}

#[derive(Clone, Debug)]
struct PendingPulseEntry {
    eval_offset_ms: f32,
    duration_ms: u32,
    intensity: f32,
}

#[derive(Clone, Debug)]
enum PendingOwnerPlay {
    Preset {
        offset_ms: f32,
        preset: &'static str,
        intensity: f32,
    },
    Pulses(Vec<PendingPulseEntry>),
    Pattern {
        offset_ms: f32,
        total_ms: u64,
        pulses: Vec<EngineHapticPulse>,
    },
    /// Already-normalized hardware pulse batch forwarded from a nested sub-scene.
    /// The child `Scene`'s `HapticQueue` already emitted any preemption `Stop`
    /// needed before this batch, so the parent anchors onto `now` when stopped
    /// and preserves Phase 1 motion chaining otherwise.
    ForwardedPulses {
        offset_ms: f32,
        total_ms: u64,
        last_onset_ms: u64,
        pulses: Vec<EngineHapticPulse>,
    },
}

#[derive(Clone, Copy, Debug)]
struct ActiveOwnerWindow {
    expires_at_sec: f64,
    last_onset_sec: f64,
    /// When `true` (set only for scripted `Preset`/`Pattern` plays inside a
    /// `forward_all_stops` nested sub-scene), local clock advancement does not
    /// auto-retire this owner so visibility teardown still forwards `Stop` to
    /// the enclosing player across child/host clock drift. Motion `Pulses`
    /// owners keep `false` so naturally completed motions retire cleanly.
    retain_until_stopped: bool,
}

/// Per-scene haptic command queue with bounded playback budget, same-step
/// per-owner pulse coalescing, bounded auto-expiring owner tracking, and
/// uncapped lifecycle stops.
#[derive(Clone, Debug)]
pub struct HapticQueue {
    next_owner_id: u64,
    clock_sec: f64,
    pending_prepare: bool,
    /// Pending play entries per `owner_id` (ordered by first enqueue within step).
    pending_order: Vec<u64>,
    pending_plays: CompactU64Map<PendingOwnerPlay>,
    /// Published `owner_id` -> `(expires_at_sec, last_onset_sec)` on `self.clock_sec`.
    active_owners: CompactU64Map<ActiveOwnerWindow>,
    /// Uncapped deduplicated stops for previously published active owners.
    pending_stops: CompactU64Set,
    /// When `true` (used by nested `Input<Component>` sub-scenes whose commands
    /// are forwarded into an enclosing player's `HapticQueue`), forward every
    /// explicit/preemption `Stop` unfiltered so the enclosing player's real-time
    /// clock authoritatively filters stops against published `active_owners`.
    forward_all_stops: bool,
}

impl Default for HapticQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl HapticQueue {
    pub fn new() -> Self {
        Self {
            next_owner_id: 1,
            clock_sec: 0.0,
            pending_prepare: false,
            pending_order: Vec::new(),
            pending_plays: CompactU64Map::new(),
            active_owners: CompactU64Map::new(),
            pending_stops: CompactU64Set::new(),
            forward_all_stops: false,
        }
    }

    /// Enable or disable unfiltered stop forwarding for nested sub-scenes.
    pub fn set_forward_all_stops(&mut self, enabled: bool) {
        self.forward_all_stops = enabled;
    }

    /// Allocate a monotonic engine-local `owner_id >= 1` (`0` is reserved for
    /// platform hosts' session-scoped action haptic owner).
    pub fn alloc_owner(&mut self) -> u64 {
        let id = self.next_owner_id;
        self.next_owner_id = self.next_owner_id.wrapping_add(1).max(1);
        id
    }

    /// Current monotonic engine haptic clock in seconds.
    pub fn clock_sec(&self) -> f64 {
        self.clock_sec
    }

    /// Advance the expiry clock by `dt_sec` and retire all expired active owners.
    /// Scripted owners inside a `forward_all_stops` nested sub-scene carry
    /// `retain_until_stopped = true` so visibility teardown still forwards
    /// `Stop` across child/host clock drift, while completed motion owners
    /// (`retain_until_stopped = false`) still expire and retire cleanly.
    pub fn advance_clock(&mut self, dt_sec: f32) {
        if dt_sec.is_finite() && dt_sec > 0.0 {
            self.clock_sec += f64::from(dt_sec);
        }
        let now = self.clock_sec;
        self.active_owners
            .retain(|_, window| window.retain_until_stopped || window.expires_at_sec > now);
    }

    /// Returns the number of currently tracked unexpired published owners.
    pub fn active_owner_count(&self) -> usize {
        self.active_owners.len()
    }

    /// Returns `true` when at least one owner is either actively playing or has
    /// an unpublished play queued for the current step.
    pub fn has_any_live_owners(&self) -> bool {
        !self.active_owners.is_empty() || !self.pending_plays.is_empty()
    }

    /// Returns `true` iff `owner_id` is either actively playing (unexpired, or
    /// retained until stopped in a nested sub-scene) or has an unpublished play
    /// queued for the current step.
    pub fn has_live_owner(&self, owner_id: u64) -> bool {
        self.pending_plays.contains_key(&owner_id)
            || self
                .active_owners
                .get(&owner_id)
                .is_some_and(|w| w.retain_until_stopped || w.expires_at_sec > self.clock_sec)
    }

    /// Returns the expected pattern expiry timestamp on `self.clock_sec` if
    /// `owner_id` has either an unpublished play queued in this step or an
    /// unexpired previously published play.
    pub fn owner_expires_at(&self, owner_id: u64) -> Option<f64> {
        let active = self
            .active_owners
            .get(&owner_id)
            .copied()
            .filter(|w| w.expires_at_sec > self.clock_sec);
        match self.pending_plays.get(&owner_id) {
            Some(PendingOwnerPlay::Preset { preset, .. }) => {
                let dur_sec = f64::from(preset_total_duration_ms(preset)) / 1000.0;
                if dur_sec > 0.0 {
                    Some(self.clock_sec + dur_sec)
                } else {
                    active.map(|w| w.expires_at_sec)
                }
            }
            Some(PendingOwnerPlay::Pattern { total_ms, .. }) => {
                let dur_sec = (*total_ms as f64) / 1000.0;
                if dur_sec > 0.0 {
                    Some(self.clock_sec + dur_sec)
                } else {
                    active.map(|w| w.expires_at_sec)
                }
            }
            Some(PendingOwnerPlay::ForwardedPulses { total_ms, .. }) => {
                let pending_dur_sec = (*total_ms as f64) / 1000.0;
                if pending_dur_sec > 0.0 {
                    let base = match active {
                        Some(w) if w.last_onset_sec > self.clock_sec => w.expires_at_sec,
                        _ => self.clock_sec,
                    };
                    Some(base + pending_dur_sec)
                } else {
                    active.map(|w| w.expires_at_sec)
                }
            }
            Some(PendingOwnerPlay::Pulses(entries)) => {
                let pending_dur_sec = coalesce_owner_pulses(entries.clone())
                    .map_or(0.0, |(_, total_ms, _, _)| (total_ms as f64) / 1000.0);
                if pending_dur_sec > 0.0 {
                    Some(match active {
                        Some(prev) if prev.last_onset_sec > self.clock_sec => {
                            prev.expires_at_sec + pending_dur_sec
                        }
                        _ => self.clock_sec + pending_dur_sec,
                    })
                } else {
                    active.map(|w| w.expires_at_sec)
                }
            }
            None => active.map(|w| w.expires_at_sec),
        }
    }

    /// Discard unpublished per-step play/prepare commands without mutating
    /// already-published `active_owners` or dropping teardown `pending_stops`
    /// (used when a host driver faults before step commit).
    pub fn discard_pending(&mut self) {
        self.pending_prepare = false;
        self.pending_order.clear();
        self.pending_plays.clear();
    }

    /// Enqueue a deduplicated pre-warm hint (at most one `Prepare` per step).
    pub fn queue_prepare(&mut self) {
        self.pending_prepare = true;
    }

    /// Enqueue one custom haptic pulse for `owner_id`.
    ///
    /// Non-finite or `<= 0.0` intensities are silent no-ops and do not emit
    /// hardware commands or register an active owner.
    pub fn queue_pulse(
        &mut self,
        owner_id: u64,
        eval_offset_ms: f32,
        duration_ms: u32,
        intensity: f32,
    ) {
        if owner_id == 0 || !intensity.is_finite() || intensity <= 0.0 {
            return;
        }
        let clamped_intensity = intensity.clamp(0.0, 1.0);
        let clamped_duration = duration_ms.clamp(MIN_HAPTIC_DURATION_MS, MAX_HAPTIC_DURATION_MS);
        let safe_offset = if eval_offset_ms.is_finite() && eval_offset_ms >= 0.0 {
            eval_offset_ms
        } else {
            0.0
        };
        let entry = PendingPulseEntry {
            eval_offset_ms: safe_offset,
            duration_ms: clamped_duration,
            intensity: clamped_intensity,
        };
        match self.pending_plays.get_mut(&owner_id) {
            Some(PendingOwnerPlay::Pulses(list)) => {
                list.push(entry);
            }
            Some(slot) => {
                *slot = PendingOwnerPlay::Pulses(vec![entry]);
            }
            None => {
                self.pending_order.push(owner_id);
                self.pending_plays
                    .insert(owner_id, PendingOwnerPlay::Pulses(vec![entry]));
            }
        }
    }

    /// Enqueue a built-in preset for `owner_id`.
    pub fn queue_preset(
        &mut self,
        owner_id: u64,
        offset_ms: f32,
        preset: &'static str,
        intensity: f32,
    ) {
        if owner_id == 0 || !intensity.is_finite() || intensity <= 0.0 {
            return;
        }
        let Some(canonical) = canonical_haptic_preset(preset) else {
            return;
        };
        let clamped_intensity = intensity.clamp(0.0, 1.0);
        let safe_offset = if offset_ms.is_finite() && offset_ms >= 0.0 {
            offset_ms
        } else {
            0.0
        };
        if !self.pending_plays.contains_key(&owner_id) {
            self.pending_order.push(owner_id);
        }
        self.pending_plays.insert(
            owner_id,
            PendingOwnerPlay::Preset {
                offset_ms: safe_offset,
                preset: canonical,
                intensity: clamped_intensity,
            },
        );
    }

    /// Enqueue a normalized Luau script pulse pattern for `owner_id`, replacing
    /// any prior unpublished play for `owner_id` (newest wins). Silent/empty
    /// patterns are no-ops.
    pub fn queue_pulse_pattern(&mut self, owner_id: u64, raw_pulses: Vec<ScriptHapticPulse>) {
        if owner_id == 0 {
            return;
        }
        let Some((offset_ms, total_ms, pulses)) = normalize_script_pulses(raw_pulses) else {
            return;
        };
        if !self.pending_plays.contains_key(&owner_id) {
            self.pending_order.push(owner_id);
        }
        self.pending_plays.insert(
            owner_id,
            PendingOwnerPlay::Pattern {
                offset_ms,
                total_ms,
                pulses,
            },
        );
    }

    /// Enqueue a normalized hardware pulse batch forwarded from a nested
    /// sub-scene for `owner_id`, replacing any prior unpublished play for
    /// `owner_id`. Empty batches are no-ops.
    pub fn queue_forwarded_pulses(
        &mut self,
        owner_id: u64,
        offset_ms: f32,
        pulses: Vec<EngineHapticPulse>,
    ) {
        if owner_id == 0 || pulses.is_empty() {
            return;
        }
        let safe_offset = if offset_ms.is_finite() && offset_ms > 0.0 {
            offset_ms
        } else {
            0.0
        };
        let total_ms = pulses.iter().fold(0u64, |acc, p| {
            acc.saturating_add(u64::from(p.delay_ms))
                .saturating_add(u64::from(p.duration_ms))
        });
        if total_ms == 0 {
            return;
        }
        let last_dur = pulses.last().map_or(0u64, |p| u64::from(p.duration_ms));
        let last_onset_ms = total_ms.saturating_sub(last_dur);
        if !self.pending_plays.contains_key(&owner_id) {
            self.pending_order.push(owner_id);
        }
        self.pending_plays.insert(
            owner_id,
            PendingOwnerPlay::ForwardedPulses {
                offset_ms: safe_offset,
                total_ms,
                last_onset_ms,
                pulses,
            },
        );
    }

    /// Cancel `owner_id`: removes any unpublished play queued in the current
    /// step and, if `owner_id` has an unexpired previously published play,
    /// enqueues an uncapped `Stop { owner_id }`.
    pub fn stop_owner(&mut self, owner_id: u64) {
        if owner_id == 0 {
            return;
        }
        if self.pending_plays.remove(&owner_id).is_some() {
            self.pending_order.retain(|&id| id != owner_id);
        }
        let active_unexpired = self
            .active_owners
            .remove(&owner_id)
            .is_some_and(|window| window.expires_at_sec > self.clock_sec);
        if self.forward_all_stops || active_unexpired {
            self.pending_stops.insert(owner_id);
        }
    }

    /// Drain all pending commands on step commit:
    /// 1. All deduplicated `Stop` commands first (never subject to playback cap).
    /// 2. Optional deduplicated `Prepare` hint.
    /// 3. Chronologically ordered, per-owner coalesced play commands bounded by
    ///    [`MAX_ENGINE_HAPTIC_PLAYS_PER_STEP`].
    pub fn take_pending(&mut self) -> Vec<EngineHapticCommand> {
        let now = self.clock_sec;
        self.active_owners
            .retain(|_, window| window.retain_until_stopped || window.expires_at_sec > now);

        let mut stops = std::mem::take(&mut self.pending_stops);
        let has_prepare = std::mem::take(&mut self.pending_prepare);
        let play_budget = MAX_ENGINE_HAPTIC_PLAYS_PER_STEP.saturating_sub(usize::from(has_prepare));

        // Coalesce per-owner play commands, sorted by first crossing offset.
        let pending_order = std::mem::take(&mut self.pending_order);
        let mut pending_plays = std::mem::take(&mut self.pending_plays);

        let mut coalesced: Vec<(f32, usize, u64, f64, f64, bool, EngineHapticCommand)> =
            Vec::with_capacity(pending_order.len());
        for (seq, owner_id) in pending_order.into_iter().enumerate() {
            let Some(play) = pending_plays.remove(&owner_id) else {
                continue;
            };
            match play {
                PendingOwnerPlay::Preset {
                    offset_ms,
                    preset,
                    intensity,
                } => {
                    let dur_sec = f64::from(preset_total_duration_ms(preset)) / 1000.0;
                    coalesced.push((
                        offset_ms,
                        seq,
                        owner_id,
                        dur_sec,
                        0.0,
                        true,
                        EngineHapticCommand {
                            offset_ms,
                            kind: EngineHapticCommandKind::Preset {
                                owner_id,
                                preset,
                                intensity,
                            },
                        },
                    ));
                }
                PendingOwnerPlay::Pulses(entries) => {
                    if let Some((offset_ms, total_ms, last_onset_ms, pulses)) =
                        coalesce_owner_pulses(entries)
                    {
                        let dur_sec = (total_ms as f64) / 1000.0;
                        let last_onset_offset_sec = (last_onset_ms as f64) / 1000.0;
                        coalesced.push((
                            offset_ms,
                            seq,
                            owner_id,
                            dur_sec,
                            last_onset_offset_sec,
                            false,
                            EngineHapticCommand {
                                offset_ms,
                                kind: EngineHapticCommandKind::Pulses { owner_id, pulses },
                            },
                        ));
                    }
                }
                PendingOwnerPlay::Pattern {
                    offset_ms,
                    total_ms,
                    pulses,
                } => {
                    let dur_sec = (total_ms as f64) / 1000.0;
                    coalesced.push((
                        offset_ms,
                        seq,
                        owner_id,
                        dur_sec,
                        0.0,
                        true,
                        EngineHapticCommand {
                            offset_ms,
                            kind: EngineHapticCommandKind::Pulses { owner_id, pulses },
                        },
                    ));
                }
                PendingOwnerPlay::ForwardedPulses {
                    offset_ms,
                    total_ms,
                    last_onset_ms,
                    pulses,
                } => {
                    let dur_sec = (total_ms as f64) / 1000.0;
                    let last_onset_offset_sec = (last_onset_ms as f64) / 1000.0;
                    coalesced.push((
                        offset_ms,
                        seq,
                        owner_id,
                        dur_sec,
                        last_onset_offset_sec,
                        false,
                        EngineHapticCommand {
                            offset_ms,
                            kind: EngineHapticCommandKind::Pulses { owner_id, pulses },
                        },
                    ));
                }
            }
        }

        crate::compact_sort::sort_by(&mut coalesced, |a, b| {
            a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1))
        });
        let emitted_plays: Vec<_> = coalesced.into_iter().take(play_budget).collect();

        // Communicate scripted preemption to the host: when a preempting
        // `Preset` or `Pattern` replaces an owner that is ALREADY unexpired on
        // the host (without an explicit prior `stopHaptics()`), emit an
        // explicit `Stop { owner_id }` before the replacement play so hosts
        // following Phase 1's `Pulses` chaining rule cancel the prior pattern
        // immediately instead of letting it run past the new owner expiry.
        for (_, _, owner_id, dur_sec, _, preempts_prior, _) in &emitted_plays {
            if *preempts_prior
                && *dur_sec > 0.0
                && (self.forward_all_stops || self.active_owners.contains_key(owner_id))
            {
                stops.insert(*owner_id);
            }
        }

        let mut out = Vec::with_capacity(
            stops
                .len()
                .saturating_add(usize::from(has_prepare))
                .saturating_add(emitted_plays.len()),
        );

        // 1. Uncapped lifecycle & preemption stops always go first.
        for owner_id in stops.iter() {
            out.push(EngineHapticCommand {
                offset_ms: 0.0,
                kind: EngineHapticCommandKind::Stop { owner_id },
            });
        }

        // 2. Deduplicated Prepare hint.
        if has_prepare && MAX_ENGINE_HAPTIC_PLAYS_PER_STEP > 0 {
            out.push(EngineHapticCommand {
                offset_ms: 0.0,
                kind: EngineHapticCommandKind::Prepare,
            });
        }

        // 3. Emit plays and update active owner expiry windows.
        for (_, _, owner_id, dur_sec, last_onset_offset_sec, preempts_prior, cmd) in emitted_plays {
            if dur_sec > 0.0 {
                // Only chain onto a prior batch's end for motion keyframe sweeps
                // when that prior batch still has an unstarted future pulse pending
                // on the host (spec §4.5 3-pulse unequal-frame rule). Scripted
                // `Pattern` and `Preset` plays always anchor `base_start = now`
                // so they preempt prior playback cleanly without drift.
                let base_start = if preempts_prior {
                    now
                } else {
                    match self.active_owners.get(&owner_id).copied() {
                        Some(prev) if prev.last_onset_sec > now => prev.expires_at_sec,
                        _ => now,
                    }
                };
                self.active_owners.insert(
                    owner_id,
                    ActiveOwnerWindow {
                        expires_at_sec: base_start + dur_sec,
                        last_onset_sec: base_start + last_onset_offset_sec,
                        retain_until_stopped: self.forward_all_stops && preempts_prior,
                    },
                );
            }
            out.push(cmd);
        }

        out
    }
}

/// Merge multiple same-step pulses for one owner into a single chronologically
/// ordered hardware batch while retaining each pulse's exact unrounded
/// `eval_offset_ms`.
///
/// Non-overlapping pulses keep exact inter-pulse `delay_ms` with cumulative
/// rounding correction; overlapping pulses truncate or supersede the earlier
/// pulse (newest-pulse-wins preemption even within one step).
fn coalesce_owner_pulses(
    mut entries: Vec<PendingPulseEntry>,
) -> Option<(f32, u64, u64, Vec<EngineHapticPulse>)> {
    if entries.is_empty() {
        return None;
    }
    // Stable sort by crossing time preserves newest-wins when two pulses share
    // the exact same timestamp.
    crate::compact_sort::sort_by(&mut entries, |a, b| {
        a.eval_offset_ms.total_cmp(&b.eval_offset_ms)
    });

    let mut base_ms = f64::from(entries[0].eval_offset_ms);
    let mut out: Vec<EngineHapticPulse> = Vec::with_capacity(entries.len());
    // Track each emitted pulse's integer start and end relative to `base_ms`.
    let mut starts: Vec<u64> = Vec::with_capacity(entries.len());
    let mut hw_cursor_ms: u64 = 0;

    for entry in entries {
        let rel_start_f = (f64::from(entry.eval_offset_ms) - base_ms).max(0.0);
        let rel_start_ms = rel_start_f.round() as u64;

        // Drop any earlier pulse whose scheduled start is at or after this
        // pulse's start (newest wins on exact coincidence).
        while let Some(&prev_start) = starts.last() {
            if rel_start_ms <= prev_start {
                out.pop();
                starts.pop();
                hw_cursor_ms = starts
                    .last()
                    .zip(out.last())
                    .map_or(0, |(&s, p)| s.saturating_add(u64::from(p.duration_ms)));
            } else {
                break;
            }
        }

        let delay_ms =
            if let (Some(&prev_start), Some(prev_pulse)) = (starts.last(), out.last_mut()) {
                if rel_start_ms < hw_cursor_ms {
                    // Overlapping pulse inside a single step: truncate the earlier
                    // pulse at `rel_start_ms` so the newer pulse preempts cleanly.
                    let truncated = (rel_start_ms.saturating_sub(prev_start))
                        .clamp(u64::from(MIN_HAPTIC_DURATION_MS), u64::from(u32::MAX))
                        as u32;
                    prev_pulse.duration_ms = truncated;
                    hw_cursor_ms = prev_start.saturating_add(u64::from(truncated));
                    0u32
                } else {
                    rel_start_ms
                        .saturating_sub(hw_cursor_ms)
                        .min(u64::from(u32::MAX)) as u32
                }
            } else {
                // Re-anchor base if earlier coinciding pulses were dropped.
                base_ms = f64::from(entry.eval_offset_ms);
                0u32
            };

        let effective_start = if out.is_empty() {
            0u64
        } else {
            hw_cursor_ms.saturating_add(u64::from(delay_ms))
        };
        out.push(EngineHapticPulse {
            delay_ms,
            duration_ms: entry.duration_ms,
            intensity: entry.intensity,
            eval_offset_ms: entry.eval_offset_ms,
        });
        starts.push(effective_start);
        hw_cursor_ms = effective_start.saturating_add(u64::from(entry.duration_ms));
    }

    let first_offset = out.first()?.eval_offset_ms;
    let last_onset_ms = starts.last().copied().unwrap_or(0);
    Some((first_offset, hw_cursor_ms, last_onset_ms, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesces_non_overlapping_same_step_pulses_preserving_delay_and_eval_offsets() {
        let mut q = HapticQueue::new();
        let owner = q.alloc_owner();
        assert_eq!(owner, 1);

        q.queue_pulse(owner, 5.0, 3, 0.8);
        q.queue_pulse(owner, 12.0, 3, 0.6);

        let cmds = q.take_pending();
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].offset_ms, 5.0);
        assert_eq!(
            cmds[0].kind,
            EngineHapticCommandKind::Pulses {
                owner_id: owner,
                pulses: vec![
                    EngineHapticPulse {
                        delay_ms: 0,
                        duration_ms: 3,
                        intensity: 0.8,
                        eval_offset_ms: 5.0,
                    },
                    EngineHapticPulse {
                        delay_ms: 4,
                        duration_ms: 3,
                        intensity: 0.6,
                        eval_offset_ms: 12.0,
                    },
                ],
            }
        );
    }

    #[test]
    fn preserves_unrounded_fractional_eval_offsets_under_speed_scaling() {
        let mut q = HapticQueue::new();
        let owner = q.alloc_owner();
        q.queue_pulse(owner, 1.0, 1, 0.7);
        q.queue_pulse(owner, 4.5, 1, 0.9);

        let cmds = q.take_pending();
        assert_eq!(cmds.len(), 1);
        match &cmds[0].kind {
            EngineHapticCommandKind::Pulses { pulses, .. } => {
                assert_eq!(pulses.len(), 2);
                assert!((pulses[0].eval_offset_ms - 1.0).abs() < 1e-6);
                assert!((pulses[1].eval_offset_ms - 4.5).abs() < 1e-6);
            }
            other => panic!("expected Pulses, got {other:?}"),
        }
    }

    #[test]
    fn overlapping_same_step_pulse_truncates_earlier_pulse() {
        let mut q = HapticQueue::new();
        let owner = q.alloc_owner();
        q.queue_pulse(owner, 5.0, 20, 0.5);
        q.queue_pulse(owner, 12.0, 10, 0.9);

        let cmds = q.take_pending();
        assert_eq!(cmds.len(), 1);
        match &cmds[0].kind {
            EngineHapticCommandKind::Pulses { pulses, .. } => {
                assert_eq!(pulses.len(), 2);
                assert_eq!(pulses[0].delay_ms, 0);
                assert_eq!(pulses[0].duration_ms, 7);
                assert_eq!(pulses[1].delay_ms, 0);
                assert_eq!(pulses[1].duration_ms, 10);
            }
            other => panic!("expected Pulses, got {other:?}"),
        }
    }

    #[test]
    fn same_step_play_then_stop_cancels_silently_without_stop_cmd() {
        let mut q = HapticQueue::new();
        let owner = q.alloc_owner();
        q.queue_pulse(owner, 2.0, 30, 0.8);
        q.stop_owner(owner);

        assert!(q.take_pending().is_empty());
        assert_eq!(q.active_owner_count(), 0);
    }

    #[test]
    fn stops_are_uncapped_even_when_play_budget_saturated() {
        let mut q = HapticQueue::new();
        let mut owners = Vec::new();
        for _ in 0..24 {
            let id = q.alloc_owner();
            owners.push(id);
            q.queue_pulse(id, 0.0, 500, 0.7);
            let _ = q.take_pending();
        }
        assert_eq!(q.active_owner_count(), 24);

        // Stop all 24 active owners AND saturate the 16-command play budget in one step.
        for &id in &owners {
            q.stop_owner(id);
        }
        q.queue_prepare();
        for _ in 0..20 {
            let fresh = q.alloc_owner();
            q.queue_pulse(fresh, 0.0, 20, 0.5);
        }

        let cmds = q.take_pending();
        let stop_count = cmds
            .iter()
            .filter(|c| matches!(c.kind, EngineHapticCommandKind::Stop { .. }))
            .count();
        let play_count = cmds.len() - stop_count;
        assert_eq!(stop_count, 24, "all 24 stops must be emitted uncapped");
        assert_eq!(
            play_count, MAX_ENGINE_HAPTIC_PLAYS_PER_STEP,
            "play commands remain capped at 16"
        );
        // Stops must precede all play commands.
        assert!(
            cmds[..24]
                .iter()
                .all(|c| matches!(c.kind, EngineHapticCommandKind::Stop { .. }))
        );
    }

    #[test]
    fn expired_owners_auto_retire_and_emit_zero_stale_stops() {
        let mut q = HapticQueue::new();
        let owner = q.alloc_owner();
        q.queue_pulse(owner, 0.0, 30, 0.8);
        let cmds = q.take_pending();
        assert_eq!(cmds.len(), 1);
        assert_eq!(q.active_owner_count(), 1);

        // Advance past the 30ms pulse duration -> owner auto-retires.
        q.advance_clock(0.035);
        assert_eq!(q.active_owner_count(), 0);

        // Calling stop_owner after expiry produces zero stale Stop commands.
        q.stop_owner(owner);
        assert!(q.take_pending().is_empty());
    }

    #[test]
    fn prepare_is_deduplicated_and_zero_intensity_is_silent_noop() {
        let mut q = HapticQueue::new();
        q.queue_prepare();
        q.queue_prepare();
        let owner = q.alloc_owner();
        q.queue_pulse(owner, 0.0, 30, 0.0);
        q.queue_pulse(owner, 0.0, 30, f32::NAN);

        let cmds = q.take_pending();
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].kind, EngineHapticCommandKind::Prepare);
        assert_eq!(q.active_owner_count(), 0);
    }

    #[test]
    fn follow_up_batch_extends_unexpired_owner_deadline_for_stop() {
        let mut q = HapticQueue::new();
        let owner = q.alloc_owner();

        // Step 1 (16ms): 2ms @ 1ms and 2ms @ 14ms (total 15ms -> expires at 0.031).
        q.advance_clock(0.016);
        q.queue_pulse(owner, 1.0, 2, 0.7);
        q.queue_pulse(owner, 14.0, 2, 0.7);
        let _ = q.take_pending();

        // Step 2 (8ms, clock=0.024): 2ms @ 4ms must extend deadline past 0.031 (to 0.033).
        q.advance_clock(0.008);
        q.queue_pulse(owner, 4.0, 2, 0.8);
        let _ = q.take_pending();

        // Step 3 (3ms, clock=0.027): stopping owner must still emit Stop!
        q.advance_clock(0.003);
        q.stop_owner(owner);
        let cmds = q.take_pending();
        assert_eq!(
            cmds,
            vec![EngineHapticCommand {
                offset_ms: 0.0,
                kind: EngineHapticCommandKind::Stop { owner_id: owner },
            }]
        );
    }

    #[test]
    fn reanchors_base_after_coinciding_pulse_zero_replacement() {
        let mut q = HapticQueue::new();
        let owner = q.alloc_owner();

        // 0.4 replaces 0.0 -> 3.8 is 3.4ms after 0.4 (rounds to 3ms -> delay_ms = 0).
        q.queue_pulse(owner, 0.0, 3, 0.4);
        q.queue_pulse(owner, 0.4, 3, 0.7);
        q.queue_pulse(owner, 3.8, 3, 0.9);
        let cmds = q.take_pending();
        assert_eq!(cmds.len(), 1);
        match &cmds[0].kind {
            EngineHapticCommandKind::Pulses { pulses, .. } => {
                assert_eq!(pulses.len(), 2);
                assert!((pulses[0].eval_offset_ms - 0.4).abs() < 1e-5);
                assert_eq!(pulses[1].delay_ms, 0);
                assert!((pulses[1].eval_offset_ms - 3.8).abs() < 1e-5);
            }
            other => panic!("expected Pulses, got {other:?}"),
        }

        // 0.45 replaces 0.0, then 0.85 (0.40ms after 0.45) replaces 0.45 cleanly.
        let owner2 = q.alloc_owner();
        q.queue_pulse(owner2, 0.0, 3, 0.4);
        q.queue_pulse(owner2, 0.45, 3, 0.6);
        q.queue_pulse(owner2, 0.85, 3, 0.9);
        let cmds2 = q.take_pending();
        match &cmds2[0].kind {
            EngineHapticCommandKind::Pulses { pulses, .. } => {
                assert_eq!(pulses.len(), 1);
                assert!((pulses[0].eval_offset_ms - 0.85).abs() < 1e-5);
                assert!((pulses[0].intensity - 0.9).abs() < 1e-5);
            }
            other => panic!("expected single Pulses, got {other:?}"),
        }
    }

    #[test]
    fn overlapping_repeating_loop_pulses_do_not_drift_owner_expiry() {
        let mut q = HapticQueue::new();
        let owner = q.alloc_owner();

        // 100ms loop emitting a 200ms pulse every cycle for 200 cycles (20s):
        // each pulse preempts prior playback so expiry stays at now + 0.200s.
        for _ in 0..200 {
            q.advance_clock(0.100);
            q.queue_pulse(owner, 0.0, 200, 0.8);
            let _ = q.take_pending();
        }
        // Advancing 250ms past the last pulse must auto-retire immediately (no accumulated drift!).
        q.advance_clock(0.250);
        assert_eq!(q.active_owner_count(), 0);
        q.stop_owner(owner);
        assert!(q.take_pending().is_empty());
    }

    #[test]
    fn normalize_script_pulses_preserves_initial_delay_sorts_truncates_and_drops_silent() {
        let raw = vec![
            // Silent / non-finite / zero-duration pulses must be dropped.
            ScriptHapticPulse {
                at_ms: f32::NAN,
                duration_ms: 20,
                intensity: 0.8,
            },
            ScriptHapticPulse {
                at_ms: 10.0,
                duration_ms: 0,
                intensity: 0.8,
            },
            ScriptHapticPulse {
                at_ms: 10.0,
                duration_ms: 20,
                intensity: 0.0,
            },
            ScriptHapticPulse {
                at_ms: 10.0,
                duration_ms: 20,
                intensity: f32::INFINITY,
            },
            // Unsorted valid pulses with future onset, coincidence, and overlap:
            ScriptHapticPulse {
                at_ms: 80.0,
                duration_ms: 25,
                intensity: 0.9,
            },
            ScriptHapticPulse {
                at_ms: 50.0,
                duration_ms: 40,
                intensity: 0.4,
            },
            // Coincides with 50.0 (rounds to 50): newest wins!
            ScriptHapticPulse {
                at_ms: 50.4,
                duration_ms: 40,
                intensity: 0.7,
            },
        ];

        let (first_offset, total_ms, pulses) = normalize_script_pulses(raw).expect("normalized");
        assert!((first_offset - 50.4).abs() < 1e-5);
        // Pulse 0 at 50ms (truncated from 40ms to 30ms by pulse 1 at 80ms) + pulse 1 (25ms) = 105ms total from call time.
        assert_eq!(total_ms, 105);
        assert_eq!(pulses.len(), 2);
        assert_eq!(pulses[0].delay_ms, 50);
        assert_eq!(pulses[0].duration_ms, 30);
        assert!((pulses[0].intensity - 0.7).abs() < 1e-6);
        assert!((pulses[0].eval_offset_ms - 50.4).abs() < 1e-5);
        assert_eq!(pulses[1].delay_ms, 0);
        assert_eq!(pulses[1].duration_ms, 25);
        assert!((pulses[1].intensity - 0.9).abs() < 1e-6);
        assert!((pulses[1].eval_offset_ms - 80.0).abs() < 1e-5);
    }

    #[test]
    fn pattern_and_preset_preempt_without_drift_and_expiry_includes_initial_delay() {
        let mut q = HapticQueue::new();
        let owner = q.alloc_owner();

        // First enqueue a delayed script pattern: at=500ms, duration=100ms -> total_ms = 600ms.
        q.queue_pulse_pattern(
            owner,
            vec![ScriptHapticPulse {
                at_ms: 500.0,
                duration_ms: 100,
                intensity: 0.8,
            }],
        );
        assert!((q.owner_expires_at(owner).unwrap() - 0.600).abs() < 1e-6);
        let cmds = q.take_pending();
        assert_eq!(cmds.len(), 1);
        assert!((cmds[0].offset_ms - 500.0).abs() < 1e-5);
        match &cmds[0].kind {
            EngineHapticCommandKind::Pulses { owner_id, pulses } => {
                assert_eq!(*owner_id, owner);
                assert_eq!(pulses.len(), 1);
                assert_eq!(pulses[0].delay_ms, 500);
                assert_eq!(pulses[0].duration_ms, 100);
            }
            other => panic!("expected Pulses, got {other:?}"),
        }

        // At t=400ms (still inside 500ms initial delay), owner is still active -> stop emits Stop.
        q.advance_clock(0.400);
        assert_eq!(q.active_owner_count(), 1);
        q.stop_owner(owner);
        assert_eq!(
            q.take_pending(),
            vec![EngineHapticCommand {
                offset_ms: 0.0,
                kind: EngineHapticCommandKind::Stop { owner_id: owner },
            }]
        );

        // Even if a prior motion batch had an unstarted future pulse (last_onset > now),
        // Pattern and Preset must anchor base_start = now (preempt without drift).
        q.queue_pulse(owner, 0.0, 20, 0.5);
        q.queue_pulse(owner, 500.0, 20, 0.5);
        let _ = q.take_pending();
        let now = q.clock_sec();
        q.queue_preset(owner, 0.0, "light", 1.0);
        assert!(
            (q.owner_expires_at(owner).unwrap() - (now + 0.015)).abs() < 1e-6,
            "Preset must anchor at now, not chain onto prior expires_at"
        );
        let preempt_cmds = q.take_pending();
        assert_eq!(preempt_cmds.len(), 2, "{preempt_cmds:?}");
        assert_eq!(
            preempt_cmds[0].kind,
            EngineHapticCommandKind::Stop { owner_id: owner },
            "preempting an active owner with a Preset must emit Stop first"
        );
        assert!(matches!(
            preempt_cmds[1].kind,
            EngineHapticCommandKind::Preset {
                owner_id,
                preset: "light",
                ..
            } if owner_id == owner
        ));
        q.advance_clock(0.020);
        assert_eq!(q.active_owner_count(), 0);

        // Replacing an active 500ms scripted Pattern with a 10ms Pattern on the
        // next frame (without explicit stopHaptics) must emit Stop before the
        // replacement Pulses batch and update expiry to now + 10ms.
        let owner2 = q.alloc_owner();
        q.queue_pulse_pattern(
            owner2,
            vec![ScriptHapticPulse {
                at_ms: 0.0,
                duration_ms: 500,
                intensity: 0.9,
            }],
        );
        let first = q.take_pending();
        assert_eq!(
            first.len(),
            1,
            "brand-new owner must not emit Stop before first Pattern"
        );
        assert!(matches!(
            first[0].kind,
            EngineHapticCommandKind::Pulses { owner_id, .. } if owner_id == owner2
        ));

        q.advance_clock(0.016);
        let t_replace = q.clock_sec();
        q.queue_pulse_pattern(
            owner2,
            vec![ScriptHapticPulse {
                at_ms: 0.0,
                duration_ms: 10,
                intensity: 0.4,
            }],
        );
        let replaced = q.take_pending();
        assert_eq!(replaced.len(), 2, "{replaced:?}");
        assert_eq!(
            replaced[0].kind,
            EngineHapticCommandKind::Stop { owner_id: owner2 },
            "replacing an active Pattern must communicate Stop to host before replacement Pulses"
        );
        match &replaced[1].kind {
            EngineHapticCommandKind::Pulses { owner_id, pulses } => {
                assert_eq!(*owner_id, owner2);
                assert_eq!(pulses.len(), 1);
                assert_eq!(pulses[0].duration_ms, 10);
            }
            other => panic!("expected replacement Pulses, got {other:?}"),
        }
        assert!(
            (q.owner_expires_at(owner2).unwrap() - (t_replace + 0.010)).abs() < 1e-6,
            "active_owners must reflect replacement 10ms expiry"
        );

        // Once the 10ms replacement expires, a subsequent Pattern must NOT emit Stop.
        q.advance_clock(0.020);
        assert_eq!(q.active_owner_count(), 0);
        q.queue_pulse_pattern(
            owner2,
            vec![ScriptHapticPulse {
                at_ms: 0.0,
                duration_ms: 20,
                intensity: 0.6,
            }],
        );
        let after_expiry = q.take_pending();
        assert_eq!(
            after_expiry.len(),
            1,
            "expired owner must not emit stale Stop before new Pattern: {after_expiry:?}"
        );
        assert!(matches!(
            after_expiry[0].kind,
            EngineHapticCommandKind::Pulses { owner_id, .. } if owner_id == owner2
        ));

        // Nested sub-scene mode (`forward_all_stops = true`): local clock drift
        // past preset duration must NOT retire scripted `active_owners` (so
        // visibility teardown still forwards `Stop`), while completed motion
        // `Pulses` owners STILL expire and retire cleanly.
        let mut nested = HapticQueue::new();
        nested.set_forward_all_stops(true);
        let child = nested.alloc_owner();
        let motion_child = nested.alloc_owner();
        nested.queue_preset(child, 0.0, "light", 1.0); // 15ms scripted preset
        nested.queue_pulse(motion_child, 0.0, 20, 0.7); // 20ms motion pulse
        let _ = nested.take_pending();
        assert_eq!(nested.active_owner_count(), 2);
        nested.advance_clock(0.050); // 50ms > both local durations
        assert!(nested.has_any_live_owners());
        assert!(nested.has_live_owner(child));
        assert!(
            !nested.has_live_owner(motion_child),
            "completed nested motion owner must retire on clock expiry"
        );
        assert_eq!(nested.active_owner_count(), 1);
        nested.stop_owner(child);
        assert_eq!(
            nested.take_pending(),
            vec![EngineHapticCommand {
                offset_ms: 0.0,
                kind: EngineHapticCommandKind::Stop { owner_id: child },
            }]
        );
        assert!(!nested.has_live_owner(child));
        assert_eq!(nested.active_owner_count(), 0);
    }

    #[test]
    fn push_coalesced_script_haptic_preserves_leading_stop_and_keeps_o1_bound() {
        let mut q = Vec::new();
        push_coalesced_script_haptic(
            &mut q,
            ScriptHapticRequest::Preset {
                preset: "light",
                intensity: 0.5,
            },
        );
        push_coalesced_script_haptic(
            &mut q,
            ScriptHapticRequest::Preset {
                preset: "heavy",
                intensity: 1.0,
            },
        );
        assert_eq!(
            q,
            vec![ScriptHapticRequest::Preset {
                preset: "heavy",
                intensity: 1.0
            }]
        );

        push_coalesced_script_haptic(&mut q, ScriptHapticRequest::Stop);
        assert_eq!(q, vec![ScriptHapticRequest::Stop]);

        push_coalesced_script_haptic(&mut q, ScriptHapticRequest::Stop);
        assert_eq!(q, vec![ScriptHapticRequest::Stop]);

        push_coalesced_script_haptic(
            &mut q,
            ScriptHapticRequest::Preset {
                preset: "medium",
                intensity: 0.7,
            },
        );
        push_coalesced_script_haptic(
            &mut q,
            ScriptHapticRequest::Pulses(vec![ScriptHapticPulse {
                at_ms: 0.0,
                duration_ms: 25,
                intensity: 0.9,
            }]),
        );
        assert_eq!(
            q,
            vec![
                ScriptHapticRequest::Stop,
                ScriptHapticRequest::Pulses(vec![ScriptHapticPulse {
                    at_ms: 0.0,
                    duration_ms: 25,
                    intensity: 0.9,
                }])
            ]
        );

        push_coalesced_script_haptic(&mut q, ScriptHapticRequest::Stop);
        assert_eq!(q, vec![ScriptHapticRequest::Stop]);
    }
}
