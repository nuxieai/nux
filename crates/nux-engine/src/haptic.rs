//! Pure-Rust, device-free haptic command queue and scheduling primitives.
//!
//! `nux-engine` never links OS haptic frameworks or audio/vibration drivers.
//! Instead, motion tracks (`KeyFrameHaptic`) and pointer pre-warm hits
//! (`LayoutCssStyle.hapticPrepare`) enqueue deterministic [`EngineHapticCommand`]s
//! into [`HapticQueue`], which [`crate::EnginePlayer`] drains once per committed
//! step and `nux-capi` marshals onto the existing `"nux.haptic"` host command
//! contract.

use std::collections::{BTreeMap, BTreeSet};

/// Maximum non-`Stop` haptic play commands published in a single engine step.
/// Lifecycle `Stop` commands live in a separate uncapped set and can never be
/// dropped by playback budget saturation.
pub const MAX_ENGINE_HAPTIC_PLAYS_PER_STEP: usize = 16;

/// Minimum physical pulse duration in milliseconds.
pub const MIN_HAPTIC_DURATION_MS: u32 = 1;

/// Maximum physical pulse duration in milliseconds.
pub const MAX_HAPTIC_DURATION_MS: u32 = 10_000;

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
}

#[derive(Clone, Copy, Debug)]
struct ActiveOwnerWindow {
    expires_at_sec: f64,
    last_onset_sec: f64,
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
    pending_plays: BTreeMap<u64, PendingOwnerPlay>,
    /// Published `owner_id` -> `(expires_at_sec, last_onset_sec)` on `self.clock_sec`.
    active_owners: BTreeMap<u64, ActiveOwnerWindow>,
    /// Uncapped deduplicated stops for previously published active owners.
    pending_stops: BTreeSet<u64>,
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
            pending_plays: BTreeMap::new(),
            active_owners: BTreeMap::new(),
            pending_stops: BTreeSet::new(),
        }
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
    pub fn advance_clock(&mut self, dt_sec: f32) {
        if dt_sec.is_finite() && dt_sec > 0.0 {
            self.clock_sec += f64::from(dt_sec);
        }
        let now = self.clock_sec;
        self.active_owners
            .retain(|_, window| window.expires_at_sec > now);
    }

    /// Returns the number of currently tracked unexpired published owners.
    pub fn active_owner_count(&self) -> usize {
        self.active_owners.len()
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
        let pending_dur_sec = self
            .pending_plays
            .get(&owner_id)
            .map_or(0.0, |play| match play {
                PendingOwnerPlay::Preset { preset, .. } => {
                    f64::from(preset_total_duration_ms(preset)) / 1000.0
                }
                PendingOwnerPlay::Pulses(entries) => coalesce_owner_pulses(entries.clone())
                    .map_or(0.0, |(_, total_ms, _, _)| (total_ms as f64) / 1000.0),
            });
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
        if let Some(window) = self.active_owners.remove(&owner_id)
            && window.expires_at_sec > self.clock_sec
        {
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
            .retain(|_, window| window.expires_at_sec > now);

        let mut out = Vec::with_capacity(
            self.pending_stops.len()
                + usize::from(self.pending_prepare)
                + self
                    .pending_order
                    .len()
                    .min(MAX_ENGINE_HAPTIC_PLAYS_PER_STEP),
        );

        // 1. Uncapped lifecycle stops always go first.
        for owner_id in std::mem::take(&mut self.pending_stops) {
            out.push(EngineHapticCommand {
                offset_ms: 0.0,
                kind: EngineHapticCommandKind::Stop { owner_id },
            });
        }

        let mut play_budget = MAX_ENGINE_HAPTIC_PLAYS_PER_STEP;

        // 2. Deduplicated Prepare hint.
        if std::mem::take(&mut self.pending_prepare) && play_budget > 0 {
            out.push(EngineHapticCommand {
                offset_ms: 0.0,
                kind: EngineHapticCommandKind::Prepare,
            });
            play_budget -= 1;
        }

        // 3. Coalesced per-owner play commands, sorted by first crossing offset.
        let pending_order = std::mem::take(&mut self.pending_order);
        let mut pending_plays = std::mem::take(&mut self.pending_plays);

        let mut coalesced: Vec<(f32, usize, u64, f64, f64, EngineHapticCommand)> =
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
                            EngineHapticCommand {
                                offset_ms,
                                kind: EngineHapticCommandKind::Pulses { owner_id, pulses },
                            },
                        ));
                    }
                }
            }
        }

        coalesced.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

        for (_, _, owner_id, dur_sec, last_onset_offset_sec, cmd) in
            coalesced.into_iter().take(play_budget)
        {
            if dur_sec > 0.0 {
                // Only chain onto a prior batch's end when that prior batch still
                // has an unstarted future pulse pending on the host (spec §4.5
                // 3-pulse unequal-frame rule). Otherwise incoming pulses preempt
                // already-started playback, avoiding unbounded deadline drift on
                // overlapping repeating loops.
                let base_start = match self.active_owners.get(&owner_id).copied() {
                    Some(prev) if prev.last_onset_sec > now => prev.expires_at_sec,
                    _ => now,
                };
                self.active_owners.insert(
                    owner_id,
                    ActiveOwnerWindow {
                        expires_at_sec: base_start + dur_sec,
                        last_onset_sec: base_start + last_onset_offset_sec,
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
    entries.sort_by(|a, b| a.eval_offset_ms.total_cmp(&b.eval_offset_ms));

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
}
