//! Flat pools for scroll containers (`ScrollConstraint`) and drag sources
//! (`DraggableConstraint`), implementing iOS `UIScrollView`-faithful inertia,
//! rubber-band, bounce-back, fast-flick chaining, velocity estimation,
//! animated reveals, child scroll-offset propagation, and direct
//! `AnimationFollow` source sampling.

use std::collections::HashMap;

use crate::id::{BoxId, DragId, NodeIdx, ObjectRef, ScrollId};
use crate::layout::LayoutTable;
use crate::nxcb::BorrowedValue;
use crate::transform::TransformTable;
use crate::tree::{DirtyBits, NodeFlags, NodeKind, TreeTable};

/// Schema type keys.
pub const TYPE_DRAGGABLE_CONSTRAINT: u16 = 520;
pub const TYPE_SCROLL_CONSTRAINT: u16 = 521;
pub const TYPE_CLAMPED_SCROLL_PHYSICS: u16 = 524;
pub const TYPE_ELASTIC_SCROLL_PHYSICS: u16 = 525;
pub const TYPE_DRAG_SOURCE: u16 = 60007;

/// `DraggableConstraint` (520) / `ScrollConstraint` (521) property keys.
pub const PROP_DRAG_DIRECTION: u16 = 722;
pub const PROP_SCROLL_SNAP: u16 = 724;
pub const PROP_SCROLL_PHYSICS_ID: u16 = 726;
pub const PROP_SCROLL_PHYSICS_TYPE: u16 = 727;
pub const PROP_ELASTIC_FRICTION: u16 = 728;
pub const PROP_ELASTIC_SPEED_MULT: u16 = 729;
pub const PROP_ELASTIC_FACTOR: u16 = 730;
pub const PROP_SCROLL_OFFSET_X: u16 = 759;
pub const PROP_SCROLL_OFFSET_Y: u16 = 760;
pub const PROP_SCROLL_PERCENT_X: u16 = 761;
pub const PROP_SCROLL_PERCENT_Y: u16 = 762;
pub const PROP_SCROLL_INTERACTIVE: u16 = 891;
pub const PROP_SCROLL_THRESHOLD: u16 = 894;
pub const PROP_SCROLL_VELOCITY_X: u16 = 1023;
pub const PROP_SCROLL_VELOCITY_Y: u16 = 1024;
pub const PROP_SCROLL_DRAG_MULTIPLIER: u16 = 1029;
pub const PROP_SCROLL_WHEEL_INTERACTIVE: u16 = 467;

/// `DragSource` (60007) property keys.
pub const PROP_DRAG_SOURCE_AXIS: u16 = 60044;
pub const PROP_DRAG_SOURCE_ARMED_POS: u16 = 60045;
pub const PROP_DRAG_SOURCE_ARMED_NEG: u16 = 60046;
pub const PROP_DRAG_SOURCE_TRAVEL: u16 = 60047;

/// Distance in points at which `DragSource` resistance begins and lift commits a swipe.
pub const SWIPE_THRESHOLD_POINTS: f32 = 64.0;
/// Fraction of finger movement applied past `SWIPE_THRESHOLD_POINTS`.
pub const SWIPE_PAST_RESISTANCE: f32 = 0.2;

// ---------------------------------------------------------------------------
// UIKit UIScrollView physics constants (traced to UIKitCore iOS 27.1 arm64)
// ---------------------------------------------------------------------------

/// `UIScrollViewDecelerationRateNormal` (`0x3fefef9db22d0e56`, per millisecond).
pub const IOS_DECELERATION_RATE_NORMAL: f64 = 0.998;
/// `UIScrollViewDecelerationRateFast` (`0x3fefae147ae147ae`, per millisecond).
pub const IOS_DECELERATION_RATE_FAST: f64 = 0.99;
/// Threshold in `-[UIScrollView setDecelerationRate:]` below which rates snap to `0.99`.
pub const IOS_DECELERATION_SNAP_THRESHOLD: f64 = 0.994;
/// Deceleration stop speed squared in `(pt/ms)^2`: `0.01^2 = 0.0001` (`10 pt/s`).
pub const IOS_DECEL_STOP_SPEED_PT_PER_MS_SQ: f64 = 0.0001;
/// Minimum release speed squared inside content range for coasting: `0.25^2 = 0.0625` (`250 pt/s`).
pub const IOS_RELEASE_MIN_SPEED_PT_PER_MS_SQ: f64 = 0.0625;
/// Minimum release speed squared to increment the fast-flick counter: `0.6^2 = 0.36` (`600 pt/s`).
pub const IOS_FAST_FLICK_MIN_SPEED_PT_PER_MS_SQ: f64 = 0.36;
/// Speed squared below which an in-flight drag resets the fast-flick chain: `0.13^2 = 0.0169`.
pub const IOS_FAST_FLICK_RESET_SPEED_PT_PER_MS_SQ: f64 = 0.0169;
/// Maximum gap between fast flicks to continue the fast-scroll multiplier chain (seconds).
pub const IOS_FAST_FLICK_CHAIN_WINDOW_S: f64 = 1.0;
/// Drag distance divisor in fast-scroll multiplier ramp (`min(d / 240, 0.9)`).
pub const IOS_FAST_FLICK_DISTANCE_SCALE: f64 = 240.0;
/// Cap on normalized drag distance term in fast-scroll multiplier ramp.
pub const IOS_FAST_FLICK_DISTANCE_CAP: f64 = 0.9;
/// Maximum fast-scroll multiplier (`UIScrollView._fastScrollMultiplier`).
pub const IOS_FAST_FLICK_MAX_MULTIPLIER: f64 = 16.0;
/// Minimum sample `dt` (seconds) accepted by `UIPanGestureRecognizer` before returning zero speed.
pub const IOS_VELOCITY_SAMPLE_MIN_DT_S: f64 = 0.001;
/// Minimum previous sample `dt` (seconds) required to blend `0.2 * curr + 0.8 * prev`.
pub const IOS_VELOCITY_PREV_MIN_DT_S: f64 = 1.1920928955078125e-7;
/// Current-sample blend weight in `UIPanGestureRecognizer velocityInView:`.
pub const IOS_PAN_BLEND_CURR: f64 = 0.2;
/// Previous-sample blend weight in `UIPanGestureRecognizer velocityInView:`.
pub const IOS_PAN_BLEND_PREV: f64 = 0.8;
/// Previous-update blend weight in `UIScrollView _endPanNormal:`.
pub const IOS_LIFT_BLEND_PREV: f64 = 0.75;
/// Current-update blend weight in `UIScrollView _endPanNormal:`.
pub const IOS_LIFT_BLEND_CURR: f64 = 0.25;
/// Touch rubber-band coefficient (`__UIScrollViewRubberBandCoefficient`).
pub const IOS_RUBBER_BAND_COEFF_TOUCH: f64 = 0.55;
/// Degenerate dimension guard in `__UIScrollViewRubberBandOffsetWithoutDecorationForOffset`.
pub const IOS_RUBBER_BAND_DEGENERATE_D: f64 = 2.22e-16;
/// Bounce-back exponential return rate per ms (`0xbf8495182a9930be`, ≈ `ln(0.99)`).
pub const IOS_BOUNCE_DECAY_RATE: f64 = -0.01005;
/// Distance band (pt) within which bounce-back is considered settled.
pub const IOS_BOUNCE_SETTLE_BAND_PT: f64 = 0.5;
/// Minimum overflow (pt) required for an axis to be considered scrollable (`_canScrollWithoutBouncing`).
pub const IOS_CAN_SCROLL_EPSILON: f64 = 0.0001;
/// Single-axis pan start angle gate: `tan(60°) = tan(1.0471975511965976 rad)`.
pub const IOS_SINGLE_AXIS_ANGLE_TAN: f64 = 1.732_050_807_568_877_2;
/// Duration (seconds) of `setContentOffset:animated:` and `scrollRectToVisible:animated:`.
pub const IOS_CONTENT_OFFSET_ANIM_DURATION_S: f32 = 0.3;
/// Fraction end-snap epsilon in `-[UIAnimation fractionForTime:]`.
pub const IOS_ANIM_END_SNAP_EPS: f64 = 0.001;
/// Still-finger hold duration (seconds) before lift that zeroes release velocity.
pub const IOS_HOLD_STILL_ZERO_VELOCITY_S: f64 = 0.1;

const SNAP_PULL_RATE: f32 = 12.0;
const SETTLE_EPSILON: f32 = 0.1;

// ---------------------------------------------------------------------------
// Pure UIKit physics helpers
// ---------------------------------------------------------------------------

/// Pixel-aligned rounding matching UIKit's `round_px(v) = floor(v) + round(frac(v) * scale) / scale`.
#[inline]
pub fn round_px(v: f64, scale: f64) -> f64 {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    if (scale - 1.0).abs() < 1e-6 {
        v.round()
    } else {
        let f = v.floor();
        f + ((v - f) * scale).round() / scale
    }
}

/// UIKit's deceleration exponential helper: `exp(x)` for `x < -0.5`, else `1 + x + x^2 / 2`.
#[inline]
pub fn ios_exp_decay(x: f64) -> f64 {
    if x < -0.5 {
        x.exp()
    } else {
        1.0 + x * (1.0 + 0.5 * x)
    }
}

/// Snap any deceleration rate to UIKit's two discrete rates (`0.99` below `0.994`, else `0.998`).
#[inline]
pub fn snap_ios_deceleration_rate(rate: f64) -> f64 {
    if rate < IOS_DECELERATION_SNAP_THRESHOLD {
        IOS_DECELERATION_RATE_FAST
    } else {
        IOS_DECELERATION_RATE_NORMAL
    }
}

/// UIKit touch rubber-band displacement: `D * (1 - 1 / (c * o / D + 1))`.
///
/// `o` is non-negative overscroll distance in points, `d` is the pixel-rounded
/// viewport extent on that axis, and `c` is the coefficient (`0.55` for touch).
#[inline]
pub fn rubber_band(o: f64, d: f64, c: f64) -> f64 {
    if o <= 0.0 {
        return 0.0;
    }
    if d.abs() < IOS_RUBBER_BAND_DEGENERATE_D {
        return o;
    }
    d * (1.0 - 1.0 / (c * o / d + 1.0))
}

/// Inverse of [`rubber_band`]: recovers raw overscroll `o` from displayed overscroll `shown`.
#[inline]
pub fn inverse_rubber_band(shown: f64, d: f64, c: f64) -> f64 {
    if shown <= 0.0 {
        return 0.0;
    }
    if d.abs() < IOS_RUBBER_BAND_DEGENERATE_D || c <= 0.0 {
        return shown;
    }
    let clamped = shown.min(d * 0.999);
    (d * clamped) / (c * (d - clamped))
}

/// UIKit `UIAnimation` curve 0 (`sin^2(pi * t / 2)`), with end snap within `0.001`.
#[inline]
pub fn ios_content_offset_curve(u: f64) -> f64 {
    let clamped = u.clamp(0.0, 1.0);
    if 1.0 - clamped < IOS_ANIM_END_SNAP_EPS {
        1.0
    } else {
        let s = (std::f64::consts::FRAC_PI_2 * clamped).sin();
        s * s
    }
}

/// Two-stage UIKit gesture velocity estimator shared by scrolling and future drag gestures.
///
/// 1. Pan sample blend (`UIPanGestureRecognizer velocityInView:`):
///    `0.2 * current_sample + 0.8 * previous_sample` when the previous sample's
///    `dt > 1.192e-7` s (with each sample returning `0` when `dt < 0.001` s).
/// 2. Lift blend (`UIScrollView _endPanNormal:`):
///    `0.75 * previous_update + 0.25 * current_update` when the previous update
///    velocity is non-zero.
///
/// All scroll velocities are tracked in `pt/ms` (matching UIKit's `_velocityScaleFactor = 0.001`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VelocityEstimator {
    prev_sample_vx: f64,
    prev_sample_vy: f64,
    prev_sample_dt: f64,
    curr_sample_vx: f64,
    curr_sample_vy: f64,
    curr_sample_dt: f64,
    has_sample: bool,

    prev_update_vx: f64,
    prev_update_vy: f64,
    curr_update_vx: f64,
    curr_update_vy: f64,

    idle_since_move_s: f64,
}

impl VelocityEstimator {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Record a raw pan recognizer movement sample (in scroll-offset delta points)
    /// without advancing the scroll-view update blend (used while a touch moves
    /// before crossing the 10 pt slop threshold).
    pub fn record_pan_sample(&mut self, delta_x: f64, delta_y: f64, dt_s: f64) -> (f64, f64) {
        if !dt_s.is_finite() || dt_s <= 0.0 {
            return self.current_pan_velocity_ms();
        }
        if self.has_sample {
            self.prev_sample_vx = self.curr_sample_vx;
            self.prev_sample_vy = self.curr_sample_vy;
            self.prev_sample_dt = self.curr_sample_dt;
        }
        if dt_s < IOS_VELOCITY_SAMPLE_MIN_DT_S {
            self.curr_sample_vx = 0.0;
            self.curr_sample_vy = 0.0;
        } else {
            self.curr_sample_vx = delta_x / dt_s;
            self.curr_sample_vy = delta_y / dt_s;
        }
        self.curr_sample_dt = dt_s;
        self.has_sample = true;
        if delta_x.abs() > 1e-6 || delta_y.abs() > 1e-6 {
            self.idle_since_move_s = 0.0;
        } else {
            self.idle_since_move_s += dt_s;
        }
        self.current_pan_velocity_ms()
    }

    /// Current pan recognizer velocity in `pt/ms` (`0.2 * current + 0.8 * previous`).
    pub fn current_pan_velocity_ms(&self) -> (f64, f64) {
        if !self.has_sample {
            return (0.0, 0.0);
        }
        let (vx_s, vy_s) = if self.prev_sample_dt > IOS_VELOCITY_PREV_MIN_DT_S {
            (
                IOS_PAN_BLEND_CURR * self.curr_sample_vx + IOS_PAN_BLEND_PREV * self.prev_sample_vx,
                IOS_PAN_BLEND_CURR * self.curr_sample_vy + IOS_PAN_BLEND_PREV * self.prev_sample_vy,
            )
        } else {
            (self.curr_sample_vx, self.curr_sample_vy)
        };
        (vx_s * 0.001, vy_s * 0.001)
    }

    /// Record an active-drag movement update (advances both the pan recognizer sample
    /// and `UIScrollView`'s `prev_update`/`curr_update` velocity pair).
    pub fn record_drag_update(&mut self, delta_x: f64, delta_y: f64, dt_s: f64) -> (f64, f64) {
        let v_ms = self.record_pan_sample(delta_x, delta_y, dt_s);
        if dt_s.is_finite() && dt_s > 0.0 {
            self.prev_update_vx = self.curr_update_vx;
            self.prev_update_vy = self.curr_update_vy;
            self.curr_update_vx = v_ms.0;
            self.curr_update_vy = v_ms.1;
        }
        (self.curr_update_vx, self.curr_update_vy)
    }

    /// Accumulate idle time during a frame where the finger stayed down without moving.
    pub fn record_idle_frame(&mut self, dt_s: f64) {
        if dt_s.is_finite() && dt_s > 0.0 {
            self.idle_since_move_s += dt_s;
        }
    }

    /// Compute release velocity `(vx_ms, vy_ms, is_fast_flick)` at pointer lift
    /// matching `-[UIScrollView _endPanNormal:]`.
    pub fn release_velocity(&self, outside_bounds: bool, extra_idle_dt_s: f64) -> (f64, f64, bool) {
        let extra = if extra_idle_dt_s.is_finite() && extra_idle_dt_s > 0.0 {
            extra_idle_dt_s
        } else {
            0.0
        };
        let total_idle = self.idle_since_move_s.max(extra);
        if total_idle >= IOS_HOLD_STILL_ZERO_VELOCITY_S {
            return (0.0, 0.0, false);
        }
        if !self.has_sample {
            return (0.0, 0.0, false);
        }
        let pan_v = self.current_pan_velocity_ms();
        if pan_v.0 == 0.0 && pan_v.1 == 0.0 {
            return (0.0, 0.0, false);
        }

        let mut vx = self.curr_update_vx;
        let mut vy = self.curr_update_vy;
        let pvx = self.prev_update_vx;
        let pvy = self.prev_update_vy;

        let is_fast_flick = if outside_bounds {
            false
        } else {
            let speed_sq = vx * vx + vy * vy;
            if speed_sq < IOS_RELEASE_MIN_SPEED_PT_PER_MS_SQ {
                return (0.0, 0.0, false);
            }
            speed_sq >= IOS_FAST_FLICK_MIN_SPEED_PT_PER_MS_SQ
        };

        if pvx != 0.0 || pvy != 0.0 {
            vx = IOS_LIFT_BLEND_PREV * pvx + IOS_LIFT_BLEND_CURR * vx;
            vy = IOS_LIFT_BLEND_PREV * pvy + IOS_LIFT_BLEND_CURR * vy;
        }
        (vx, vy, is_fast_flick)
    }
}

/// Standard (non-bouncing) UIKit deceleration step (`_getStandardDecelerationOffset`).
pub fn step_standard_deceleration(
    dt_ms: f64,
    offset: &mut f64,
    vel_ms: &mut f64,
    min: f64,
    max: f64,
    f: f64,
    ln_f: f64,
    fast_mult: f64,
) {
    let max = max.max(min);
    let d = ios_exp_decay(dt_ms * ln_f);
    *offset += *vel_ms * f * (1.0 - d) / (1.0 - f) * fast_mult;
    *vel_ms *= d;
    if *offset < min {
        *offset = min;
        *vel_ms = 0.0;
    } else if *offset > max {
        *offset = max;
        *vel_ms = 0.0;
    }
}

/// Bouncing UIKit deceleration step (`_getBouncingDecelerationOffset`).
///
/// Returns `true` if this axis is still outside the `0.5 pt` bounce settle band.
#[allow(clippy::too_many_arguments)]
pub fn step_bouncing_deceleration(
    dt_ms: f64,
    offset: &mut f64,
    vel_ms: &mut f64,
    min: f64,
    max: f64,
    f: f64,
    ln_f: f64,
    fast_mult: &mut f64,
    fast_count: &mut u32,
    pixel_scale: f64,
) -> bool {
    let max = max.max(min);
    let last_offset = *offset;
    let mut bounce_dt = 0.0;
    let mut crossed_edge: Option<f64> = None;

    if last_offset >= min && last_offset <= max {
        if *vel_ms != 0.0 {
            let d = ios_exp_decay(dt_ms * ln_f);
            let delta = *vel_ms * f * (1.0 - d) / (1.0 - f) * *fast_mult;
            let trial = last_offset + delta;
            let inside_dt = if trial >= min && trial <= max {
                dt_ms
            } else if trial < min {
                crossed_edge = Some(min);
                let denom = last_offset - trial;
                let t = if denom.abs() > 1e-12 {
                    dt_ms * ((last_offset - min) / denom).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                bounce_dt = (dt_ms - t).max(0.0);
                t
            } else {
                crossed_edge = Some(max);
                let denom = trial - last_offset;
                let t = if denom.abs() > 1e-12 {
                    dt_ms * ((max - last_offset) / denom).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                bounce_dt = (dt_ms - t).max(0.0);
                t
            };

            if inside_dt > 0.0 {
                let d_in = if (inside_dt - dt_ms).abs() <= 1e-12 {
                    d
                } else {
                    ios_exp_decay(ln_f * inside_dt)
                };
                *offset = last_offset + *vel_ms * f * (1.0 - d_in) / (1.0 - f) * *fast_mult;
                *vel_ms *= d_in;
            }
        }
    } else {
        bounce_dt = dt_ms;
    }

    if bounce_dt > 0.0 {
        let d_b = ios_exp_decay(ln_f * bounce_dt);
        let s = ios_exp_decay(IOS_BOUNCE_DECAY_RATE * bounce_dt);
        let edge = crossed_edge.unwrap_or_else(|| if *offset < min { min } else { max });
        *offset = edge + s * (*offset - edge) + *vel_ms * f * s * (1.0 - d_b) / (1.0 - f);
        *vel_ms *= d_b * s;
        *fast_count = 0;
        *fast_mult = 1.0;
    }

    let still_bouncing = *offset < min - IOS_BOUNCE_SETTLE_BAND_PT
        || *offset > max + IOS_BOUNCE_SETTLE_BAND_PT
        || (max <= min
            && round_px(*offset, pixel_scale) != round_px(min, pixel_scale)
            && (*offset - min).abs() >= IOS_BOUNCE_SETTLE_BAND_PT);

    if still_bouncing {
        *fast_count = 0;
        *fast_mult = 1.0;
    }
    still_bouncing
}

/// Multi-frame animated scroll reveal state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RevealAnim {
    pub start_x: f32,
    pub start_y: f32,
    pub target_x: f32,
    pub target_y: f32,
    pub elapsed: f32,
    pub duration: f32,
}

/// Scroll physics mode attached to a `ScrollConstraint`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScrollPhysicsKind {
    Clamped,
    Elastic {
        friction: f32,
        speed_multiplier: f32,
        elastic_factor: f32,
    },
}

impl Default for ScrollPhysicsKind {
    fn default() -> Self {
        Self::Clamped
    }
}

/// Direction a committed `DragSource` swipe ended in (matches `nux_runtime::drag_source::SwipeDirection`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum SwipeDirection {
    Right = 0,
    Left = 1,
    Down = 2,
    Up = 3,
}

/// One swipe committed when the pointer lifted at or past 64pt in an armed direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwipeReport {
    pub node: NodeIdx,
    /// Object identity captured when the swipe committed, before any same-step
    /// driver rounds can drop `node`.
    pub object: Option<ObjectRef>,
    pub direction: SwipeDirection,
    pub displacement: f32,
}

/// Presented displacement for raw finger delta `delta` along a `DragSource` axis:
/// 1:1 up to 64 points, then 0.2x past 64 points.
#[inline]
pub fn held_displacement(delta: f32) -> f32 {
    let mag = delta.abs();
    if mag <= SWIPE_THRESHOLD_POINTS {
        delta
    } else {
        delta.signum()
            * (SWIPE_THRESHOLD_POINTS + SWIPE_PAST_RESISTANCE * (mag - SWIPE_THRESHOLD_POINTS))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ScrollDirection {
    Horizontal = 0,
    Vertical = 1,
    Both = 2,
}

impl ScrollDirection {
    fn from_u32(v: u32) -> Self {
        match v {
            0 => Self::Horizontal,
            1 => Self::Vertical,
            _ => Self::Both,
        }
    }

    #[inline]
    pub fn allows_x(self) -> bool {
        matches!(self, Self::Both | Self::Horizontal)
    }

    #[inline]
    pub fn allows_y(self) -> bool {
        matches!(self, Self::Both | Self::Vertical)
    }
}

#[inline]
fn sign_i8(v: f64) -> i8 {
    if v > 1e-6 {
        1
    } else if v < -1e-6 {
        -1
    } else {
        0
    }
}

pub struct ScrollEntry {
    pub alive: bool,
    pub node: NodeIdx,
    pub owner_box: BoxId,
    pub owner_node: NodeIdx,
    pub direction: ScrollDirection,
    pub offset_x: f32,
    pub offset_y: f32,
    pub velocity_x: f32,
    pub velocity_y: f32,
    pub content_width: f32,
    pub content_height: f32,
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub interactive: bool,
    pub wheel_interactive: bool,
    pub snap: bool,
    pub physics: ScrollPhysicsKind,
    pub snap_target_x: Option<f32>,
    pub snap_target_y: Option<f32>,
    pub reveal: Option<RevealAnim>,
    pub threshold: f32,
    pub drag_multiplier: f32,
    pub active_drag: bool,
    pub moved_this_frame: bool,
    last_applied_x: f32,
    last_applied_y: f32,

    // Internal f64 UIScrollView physics state
    precise_offset_x: f64,
    precise_offset_y: f64,
    raw_offset_x: f64,
    raw_offset_y: f64,
    drag_origin_raw_x: f64,
    drag_origin_raw_y: f64,
    vel_ms_x: f64,
    vel_ms_y: f64,
    deceleration_rate: f64,
    is_decelerating: bool,
    velocity_estimator: VelocityEstimator,
    fast_flick_count: u32,
    fast_flick_multiplier: f64,
    fast_flick_start_multiplier: f64,
    fast_flick_end_time_s: f64,
    fast_flick_dir_x: i8,
    fast_flick_dir_y: i8,
}

impl ScrollEntry {
    fn new(node: NodeIdx, owner_box: BoxId, owner_node: NodeIdx) -> Self {
        Self {
            alive: true,
            node,
            owner_box,
            owner_node,
            direction: ScrollDirection::Vertical,
            offset_x: 0.0,
            offset_y: 0.0,
            velocity_x: 0.0,
            velocity_y: 0.0,
            content_width: 0.0,
            content_height: 0.0,
            viewport_width: 0.0,
            viewport_height: 0.0,
            interactive: true,
            wheel_interactive: true,
            snap: false,
            physics: ScrollPhysicsKind::Clamped,
            snap_target_x: None,
            snap_target_y: None,
            reveal: None,
            threshold: 10.0,
            drag_multiplier: 1.0,
            active_drag: false,
            moved_this_frame: false,
            last_applied_x: f32::NAN,
            last_applied_y: f32::NAN,
            precise_offset_x: 0.0,
            precise_offset_y: 0.0,
            raw_offset_x: 0.0,
            raw_offset_y: 0.0,
            drag_origin_raw_x: 0.0,
            drag_origin_raw_y: 0.0,
            vel_ms_x: 0.0,
            vel_ms_y: 0.0,
            deceleration_rate: IOS_DECELERATION_RATE_NORMAL,
            is_decelerating: false,
            velocity_estimator: VelocityEstimator::default(),
            fast_flick_count: 0,
            fast_flick_multiplier: 1.0,
            fast_flick_start_multiplier: 1.0,
            fast_flick_end_time_s: -10.0,
            fast_flick_dir_x: 0,
            fast_flick_dir_y: 0,
        }
    }

    #[inline]
    pub fn max_scroll_x(&self) -> f32 {
        (self.content_width - self.viewport_width).max(0.0)
    }

    #[inline]
    pub fn max_scroll_y(&self) -> f32 {
        (self.content_height - self.viewport_height).max(0.0)
    }

    #[inline]
    pub fn can_scroll_x(&self) -> bool {
        self.direction.allows_x()
            && (f64::from(self.max_scroll_x()) > IOS_CAN_SCROLL_EPSILON
                || self.precise_offset_x < -IOS_CAN_SCROLL_EPSILON
                || self.precise_offset_x > f64::from(self.max_scroll_x()) + IOS_CAN_SCROLL_EPSILON)
    }

    #[inline]
    pub fn can_scroll_y(&self) -> bool {
        self.direction.allows_y()
            && (f64::from(self.max_scroll_y()) > IOS_CAN_SCROLL_EPSILON
                || self.precise_offset_y < -IOS_CAN_SCROLL_EPSILON
                || self.precise_offset_y > f64::from(self.max_scroll_y()) + IOS_CAN_SCROLL_EPSILON)
    }

    #[inline]
    pub fn is_elastic(&self) -> bool {
        matches!(self.physics, ScrollPhysicsKind::Elastic { .. })
    }

    /// Configured deceleration rate per ms (`0.998` normal or `0.99` fast).
    #[inline]
    pub fn deceleration_rate(&self) -> f64 {
        self.deceleration_rate
    }

    /// Set deceleration rate, snapped to UIKit's two discrete rates (`0.99` or `0.998`).
    #[inline]
    pub fn set_deceleration_rate(&mut self, rate: f64) {
        self.deceleration_rate = snap_ios_deceleration_rate(rate);
    }

    /// Current fast-flick multiplier (`1.0..=16.0`).
    #[inline]
    pub fn fast_flick_multiplier(&self) -> f64 {
        self.fast_flick_multiplier
    }

    /// Current consecutive fast-flick count.
    #[inline]
    pub fn fast_flick_count(&self) -> u32 {
        self.fast_flick_count
    }

    /// Whether inertial deceleration or elastic bounce-back is currently active.
    #[inline]
    pub fn is_decelerating(&self) -> bool {
        self.is_decelerating
    }

    /// Destination scroll offset along X (in-flight reveal target when animating).
    #[inline]
    pub fn target_offset_x(&self) -> f32 {
        self.reveal.map_or(self.offset_x, |r| r.target_x)
    }

    /// Destination scroll offset along Y (in-flight reveal target when animating).
    #[inline]
    pub fn target_offset_y(&self) -> f32 {
        self.reveal.map_or(self.offset_y, |r| r.target_y)
    }

    /// Whether a focus-reveal scroll animation is currently active.
    #[inline]
    pub fn has_active_reveal(&self) -> bool {
        self.reveal.is_some()
    }

    #[inline]
    fn sync_public_offset(&mut self) {
        self.offset_x = self.precise_offset_x as f32;
        self.offset_y = self.precise_offset_y as f32;
    }

    #[inline]
    fn sync_public_velocity(&mut self) {
        self.velocity_x = (self.vel_ms_x * 1000.0) as f32;
        self.velocity_y = (self.vel_ms_y * 1000.0) as f32;
    }

    #[inline]
    fn reset_fast_flick(&mut self) {
        self.fast_flick_count = 0;
        self.fast_flick_multiplier = 1.0;
        self.fast_flick_start_multiplier = 1.0;
        self.fast_flick_dir_x = 0;
        self.fast_flick_dir_y = 0;
    }

    /// Stop active inertia/reveal on touch down so the user catches a coasting scroll.
    pub fn stop_motion_on_touch_down(&mut self) {
        self.vel_ms_x = 0.0;
        self.vel_ms_y = 0.0;
        self.sync_public_velocity();
        self.is_decelerating = false;
        self.snap_target_x = None;
        self.snap_target_y = None;
        self.reveal = None;
    }

    /// Resume elastic bounce-back if a touch caught an overscrolled view and lifted without dragging.
    pub fn resume_bounce_if_overscrolled(&mut self) {
        if !self.is_elastic() {
            return;
        }
        let max_x = f64::from(self.max_scroll_x());
        let max_y = f64::from(self.max_scroll_y());
        if self.precise_offset_x < 0.0
            || self.precise_offset_x > max_x
            || self.precise_offset_y < 0.0
            || self.precise_offset_y > max_y
        {
            self.is_decelerating = true;
        }
    }

    /// Initialize drag tracking state when a touch crosses the slop threshold.
    pub fn begin_drag(
        &mut self,
        clock_s: f64,
        pixel_scale: f64,
        seeded_estimator: VelocityEstimator,
    ) {
        self.active_drag = true;
        self.is_decelerating = false;
        self.snap_target_x = None;
        self.snap_target_y = None;
        self.reveal = None;
        self.vel_ms_x = 0.0;
        self.vel_ms_y = 0.0;
        self.sync_public_velocity();

        if clock_s - self.fast_flick_end_time_s > IOS_FAST_FLICK_CHAIN_WINDOW_S {
            self.reset_fast_flick();
        } else {
            self.fast_flick_start_multiplier = self.fast_flick_multiplier;
        }

        // Recover un-rubber-banded virtual offset if catching a bouncing scroll view.
        let max_x = f64::from(self.max_scroll_x());
        let max_y = f64::from(self.max_scroll_y());
        let dx = round_px(f64::from(self.viewport_width), pixel_scale);
        let dy = round_px(f64::from(self.viewport_height), pixel_scale);

        self.raw_offset_x = if self.precise_offset_x < 0.0 {
            -inverse_rubber_band(-self.precise_offset_x, dx, IOS_RUBBER_BAND_COEFF_TOUCH)
        } else if self.precise_offset_x > max_x {
            max_x
                + inverse_rubber_band(
                    self.precise_offset_x - max_x,
                    dx,
                    IOS_RUBBER_BAND_COEFF_TOUCH,
                )
        } else {
            self.precise_offset_x
        };
        self.raw_offset_y = if self.precise_offset_y < 0.0 {
            -inverse_rubber_band(-self.precise_offset_y, dy, IOS_RUBBER_BAND_COEFF_TOUCH)
        } else if self.precise_offset_y > max_y {
            max_y
                + inverse_rubber_band(
                    self.precise_offset_y - max_y,
                    dy,
                    IOS_RUBBER_BAND_COEFF_TOUCH,
                )
        } else {
            self.precise_offset_y
        };
        self.drag_origin_raw_x = self.raw_offset_x;
        self.drag_origin_raw_y = self.raw_offset_y;
        self.velocity_estimator = seeded_estimator;
    }

    /// Finalize a drag on pointer lift, computing UIKit's blended release velocity,
    /// enforcing the 250 pt/s coast floor inside bounds, updating the fast-flick
    /// counter, and starting closed-form deceleration / bounce-back.
    pub fn end_drag(&mut self, clock_s: f64, release_idle_dt_s: f64) {
        self.active_drag = false;
        let max_x = f64::from(self.max_scroll_x());
        let max_y = f64::from(self.max_scroll_y());
        let outside_x = self.precise_offset_x < 0.0 || self.precise_offset_x > max_x;
        let outside_y = self.precise_offset_y < 0.0 || self.precise_offset_y > max_y;
        let outside_bounds = outside_x || outside_y;

        let (mut vx_ms, mut vy_ms, is_fast_flick) = self
            .velocity_estimator
            .release_velocity(outside_bounds, release_idle_dt_s);

        if !self.direction.allows_x() || max_x <= IOS_CAN_SCROLL_EPSILON {
            vx_ms = 0.0;
        }
        if !self.direction.allows_y() || max_y <= IOS_CAN_SCROLL_EPSILON {
            vy_ms = 0.0;
        }

        let speed_mult = match self.physics {
            ScrollPhysicsKind::Elastic {
                speed_multiplier, ..
            } => f64::from(speed_multiplier),
            ScrollPhysicsKind::Clamped => 1.0,
        };
        if (speed_mult - 1.0).abs() > 1e-6 {
            vx_ms *= speed_mult;
            vy_ms *= speed_mult;
        }

        if outside_bounds {
            self.reset_fast_flick();
        } else if is_fast_flick && !self.snap {
            self.fast_flick_count = self.fast_flick_count.saturating_add(1);
            self.fast_flick_end_time_s = clock_s;
            self.fast_flick_dir_x = sign_i8(vx_ms);
            self.fast_flick_dir_y = sign_i8(vy_ms);
        } else {
            self.reset_fast_flick();
        }

        let speed_sq = vx_ms * vx_ms + vy_ms * vy_ms;
        if outside_bounds || speed_sq >= IOS_DECEL_STOP_SPEED_PT_PER_MS_SQ {
            self.vel_ms_x = vx_ms;
            self.vel_ms_y = vy_ms;
            self.is_decelerating = true;
        } else {
            self.vel_ms_x = 0.0;
            self.vel_ms_y = 0.0;
            self.is_decelerating = false;
        }
        self.sync_public_velocity();
    }

    /// Whether this scroller has non-zero remaining room along `axis` (`0=Y, 1=X`)
    /// for a scroll offset delta `delta_offset` (positive scrolls toward `max_scroll`).
    pub fn has_scroll_room(&self, axis: u8, delta_offset: f32) -> bool {
        if delta_offset.abs() <= 1e-6 {
            return false;
        }
        let (allowed, offset, max_s) = if axis == 1 {
            (
                self.direction.allows_x(),
                self.offset_x,
                self.max_scroll_x(),
            )
        } else {
            (
                self.direction.allows_y(),
                self.offset_y,
                self.max_scroll_y(),
            )
        };
        if !allowed || f64::from(max_s) <= IOS_CAN_SCROLL_EPSILON {
            return false;
        }
        if delta_offset > 0.0 {
            offset < max_s - 0.5
        } else {
            offset > 0.5
        }
    }

    /// Apply a raw pointer-scroll offset delta `(delta_x, delta_y)` with optional
    /// elastic rubber-banding. Returns `(unconsumed_dx, unconsumed_dy)` so an
    /// outer nested scroller can consume overflow delta cleanly.
    pub fn apply_scroll_delta(
        &mut self,
        delta_x: f32,
        delta_y: f32,
        dt: f32,
        allow_overscroll: bool,
    ) -> (f32, f32) {
        self.apply_scroll_delta_with_vel(
            delta_x,
            delta_y,
            delta_x,
            delta_y,
            dt,
            allow_overscroll,
            1.0,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn apply_scroll_delta_with_vel(
        &mut self,
        delta_x: f32,
        delta_y: f32,
        vel_dx: f32,
        vel_dy: f32,
        dt: f32,
        allow_overscroll: bool,
        pixel_scale: f64,
    ) -> (f32, f32) {
        self.snap_target_x = None;
        self.snap_target_y = None;
        self.reveal = None;
        self.is_decelerating = false;

        let mut rem_x = delta_x;
        let mut rem_y = delta_y;
        self.moved_this_frame = true;

        let max_x = f64::from(self.max_scroll_x());
        let max_y = f64::from(self.max_scroll_y());
        let allow_x_scroll = self.direction.allows_x() && max_x > IOS_CAN_SCROLL_EPSILON;
        let allow_y_scroll = self.direction.allows_y() && max_y > IOS_CAN_SCROLL_EPSILON;

        if allow_x_scroll {
            if allow_overscroll && self.is_elastic() {
                self.raw_offset_x += f64::from(delta_x);
                let d_x = round_px(f64::from(self.viewport_width), pixel_scale);
                self.precise_offset_x = if self.raw_offset_x < 0.0 {
                    -rubber_band(-self.raw_offset_x, d_x, IOS_RUBBER_BAND_COEFF_TOUCH)
                } else if self.raw_offset_x > max_x {
                    max_x + rubber_band(self.raw_offset_x - max_x, d_x, IOS_RUBBER_BAND_COEFF_TOUCH)
                } else {
                    self.raw_offset_x
                };
                rem_x = 0.0;
            } else {
                let prev = self.precise_offset_x;
                let target = (prev + f64::from(delta_x)).clamp(0.0, max_x);
                let consumed = target - prev;
                self.precise_offset_x = target;
                self.raw_offset_x = target;
                rem_x = delta_x - consumed as f32;
            }
        }

        if allow_y_scroll {
            if allow_overscroll && self.is_elastic() {
                self.raw_offset_y += f64::from(delta_y);
                let d_y = round_px(f64::from(self.viewport_height), pixel_scale);
                self.precise_offset_y = if self.raw_offset_y < 0.0 {
                    -rubber_band(-self.raw_offset_y, d_y, IOS_RUBBER_BAND_COEFF_TOUCH)
                } else if self.raw_offset_y > max_y {
                    max_y + rubber_band(self.raw_offset_y - max_y, d_y, IOS_RUBBER_BAND_COEFF_TOUCH)
                } else {
                    self.raw_offset_y
                };
                rem_y = 0.0;
            } else {
                let prev = self.precise_offset_y;
                let target = (prev + f64::from(delta_y)).clamp(0.0, max_y);
                let consumed = target - prev;
                self.precise_offset_y = target;
                self.raw_offset_y = target;
                rem_y = delta_y - consumed as f32;
            }
        }

        let eff_vdx = if allow_x_scroll {
            f64::from(vel_dx)
        } else {
            0.0
        };
        let eff_vdy = if allow_y_scroll {
            f64::from(vel_dy)
        } else {
            0.0
        };
        let (vx_ms, vy_ms) =
            self.velocity_estimator
                .record_drag_update(eff_vdx, eff_vdy, f64::from(dt));
        self.vel_ms_x = vx_ms;
        self.vel_ms_y = vy_ms;

        // Fast-flick multiplier update during drag (`_updatePanGesture` @0x1c4e4a514 / @0x1c4e4a7c4).
        if self.fast_flick_count > 0 && dt > 0.0 {
            let speed_sq = vx_ms * vx_ms + vy_ms * vy_ms;
            let flipped_x = self.fast_flick_dir_x != 0 && sign_i8(vx_ms) == -self.fast_flick_dir_x;
            let flipped_y = self.fast_flick_dir_y != 0 && sign_i8(vy_ms) == -self.fast_flick_dir_y;
            if speed_sq < IOS_FAST_FLICK_RESET_SPEED_PT_PER_MS_SQ || flipped_x || flipped_y {
                self.reset_fast_flick();
            } else if self.fast_flick_count >= 3 {
                let drag_dist = (self.raw_offset_x - self.drag_origin_raw_x)
                    .hypot(self.raw_offset_y - self.drag_origin_raw_y);
                let ramp = (drag_dist / IOS_FAST_FLICK_DISTANCE_SCALE)
                    .min(IOS_FAST_FLICK_DISTANCE_CAP)
                    * (1.0 + f64::from(self.fast_flick_count - 3) * 0.5);
                self.fast_flick_multiplier =
                    (self.fast_flick_start_multiplier + ramp).min(IOS_FAST_FLICK_MAX_MULTIPLIER);
            }
        }

        self.sync_public_offset();
        self.sync_public_velocity();
        (rem_x, rem_y)
    }

    pub fn clamp_offsets(&mut self) {
        let max_x = f64::from(self.max_scroll_x());
        let max_y = f64::from(self.max_scroll_y());
        self.precise_offset_x = self.precise_offset_x.clamp(0.0, max_x);
        self.precise_offset_y = self.precise_offset_y.clamp(0.0, max_y);
        self.raw_offset_x = self.raw_offset_x.clamp(0.0, max_x);
        self.raw_offset_y = self.raw_offset_y.clamp(0.0, max_y);
        self.sync_public_offset();
    }
}

pub struct DragEntry {
    pub alive: bool,
    pub node: NodeIdx,
    pub owner_node: NodeIdx,
    pub direction: ScrollDirection,
    pub offset_x: f32,
    pub offset_y: f32,
    pub travel_x: f32,
    pub travel_y: f32,
    pub active: bool,
    pub is_drag_source: bool,
    pub axis: u8,
    pub armed_positive: bool,
    pub armed_negative: bool,
    pub raw_delta: f32,
    pub presented: f32,
}

impl DragEntry {
    /// Evaluate whether releasing this `DragSource` commits a 64pt swipe.
    pub fn evaluate_swipe_on_release(&self) -> Option<SwipeReport> {
        if !self.is_drag_source {
            return None;
        }
        if self.raw_delta >= SWIPE_THRESHOLD_POINTS && self.armed_positive {
            let direction = if self.axis == 1 {
                SwipeDirection::Right
            } else {
                SwipeDirection::Down
            };
            return Some(SwipeReport {
                node: self.owner_node,
                object: None,
                direction,
                displacement: self.presented,
            });
        }
        if self.raw_delta <= -SWIPE_THRESHOLD_POINTS && self.armed_negative {
            let direction = if self.axis == 1 {
                SwipeDirection::Left
            } else {
                SwipeDirection::Up
            };
            return Some(SwipeReport {
                node: self.owner_node,
                object: None,
                direction,
                displacement: self.presented,
            });
        }
        None
    }
}

/// Statistics returned by [`ScrollTable::advance`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScrollAdvanceStats {
    pub active_scrolls: usize,
    pub offsets_applied: usize,
    pub owes_time: bool,
}

/// Flat pools for scroll containers and drag sources.
pub struct ScrollTable {
    scrolls: Vec<ScrollEntry>,
    free_scrolls: Vec<ScrollId>,
    box_to_scroll: HashMap<NodeIdx, ScrollId>,

    drags: Vec<DragEntry>,
    free_drags: Vec<DragId>,
    node_to_drag: HashMap<NodeIdx, DragId>,

    physics_nodes: HashMap<NodeIdx, (ScrollPhysicsKind, Option<ScrollId>)>,

    /// Monotonic simulation clock (seconds) used for the 1.0 s fast-flick chain window.
    clock_s: f64,
    /// Display scale (`px / pt`) used for pixel-aligned rubber-band range and drawn offsets.
    pixel_scale: f64,
    pixel_scale_explicit: bool,
}

impl ScrollTable {
    pub fn new() -> Self {
        Self {
            scrolls: Vec::new(),
            free_scrolls: Vec::new(),
            box_to_scroll: HashMap::new(),
            drags: Vec::new(),
            free_drags: Vec::new(),
            node_to_drag: HashMap::new(),
            physics_nodes: HashMap::new(),
            clock_s: 0.0,
            pixel_scale: 1.0,
            pixel_scale_explicit: false,
        }
    }

    /// Monotonic scroll physics clock in seconds.
    #[inline]
    pub fn clock_s(&self) -> f64 {
        self.clock_s
    }

    /// Display pixel scale (`px / pt`).
    #[inline]
    pub fn pixel_scale(&self) -> f64 {
        self.pixel_scale
    }

    /// Update the active display pixel scale (`px / pt`).
    pub fn set_pixel_scale(&mut self, scale: f32) {
        if scale.is_finite() && scale > 0.0 {
            self.pixel_scale = f64::from(scale);
            self.pixel_scale_explicit = true;
        }
    }

    /// Register a `ScrollPhysics` node (`ClampedScrollPhysics` / `ElasticScrollPhysics`).
    pub fn register_physics_node(
        &mut self,
        node: NodeIdx,
        kind: ScrollPhysicsKind,
        scroll: Option<ScrollId>,
    ) {
        self.physics_nodes.insert(node, (kind, scroll));
        if let Some(sid) = scroll {
            self.set_scroll_physics(sid, kind);
        }
    }

    /// Link a `ScrollConstraint` to a `ScrollPhysics` node referenced by `PROP_SCROLL_PHYSICS_ID` (726).
    pub fn link_physics_node(&mut self, scroll_id: ScrollId, physics_node: NodeIdx) -> bool {
        let Some((kind, linked)) = self.physics_nodes.get_mut(&physics_node) else {
            return false;
        };
        let kind_copy = *kind;
        *linked = Some(scroll_id);
        self.set_scroll_physics(scroll_id, kind_copy)
    }

    /// Update an elastic physics property on a `ScrollPhysics` node (and any linked `ScrollConstraint`).
    pub fn set_physics_node_property(
        &mut self,
        physics_node: NodeIdx,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some((kind, linked)) = self.physics_nodes.get_mut(&physics_node) else {
            return false;
        };
        let ScrollPhysicsKind::Elastic {
            friction,
            speed_multiplier,
            elastic_factor,
        } = kind
        else {
            return false;
        };
        let changed = match (property, value) {
            (PROP_ELASTIC_FRICTION, BorrowedValue::Number(v)) => {
                *friction = v.max(0.5);
                true
            }
            (PROP_ELASTIC_SPEED_MULT, BorrowedValue::Number(v)) => {
                *speed_multiplier = v.max(0.0);
                true
            }
            (PROP_ELASTIC_FACTOR, BorrowedValue::Number(v)) => {
                *elastic_factor = v.clamp(0.05, 1.0);
                true
            }
            _ => false,
        };
        if changed && let Some(sid) = *linked {
            let kind_copy = *kind;
            self.set_scroll_physics(sid, kind_copy);
        }
        changed
    }

    pub fn retire_physics_node(&mut self, physics_node: NodeIdx) {
        self.physics_nodes.remove(&physics_node);
    }

    #[inline]
    pub fn scroll(&self, id: ScrollId) -> Option<&ScrollEntry> {
        self.scrolls.get(id.as_usize()).filter(|s| s.alive)
    }

    #[inline]
    pub fn scroll_mut(&mut self, id: ScrollId) -> Option<&mut ScrollEntry> {
        self.scrolls.get_mut(id.as_usize()).filter(|s| s.alive)
    }

    #[inline]
    pub fn scroll_for_node(&self, owner_node: NodeIdx) -> Option<ScrollId> {
        self.box_to_scroll.get(&owner_node).copied()
    }

    #[inline]
    pub fn drag(&self, id: DragId) -> Option<&DragEntry> {
        self.drags.get(id.as_usize()).filter(|d| d.alive)
    }

    #[inline]
    pub fn drag_mut(&mut self, id: DragId) -> Option<&mut DragEntry> {
        self.drags.get_mut(id.as_usize()).filter(|d| d.alive)
    }

    #[inline]
    pub fn drag_for_node(&self, owner_node: NodeIdx) -> Option<DragId> {
        self.node_to_drag.get(&owner_node).copied()
    }

    pub fn alloc_scroll(
        &mut self,
        node: NodeIdx,
        owner_box: BoxId,
        owner_node: NodeIdx,
    ) -> ScrollId {
        let fresh = ScrollEntry::new(node, owner_box, owner_node);
        let id = if let Some(reused) = self.free_scrolls.pop() {
            if let Some(entry) = self.scrolls.get_mut(reused.as_usize()) {
                *entry = fresh;
            }
            reused
        } else {
            let id = ScrollId(self.scrolls.len() as u32);
            self.scrolls.push(fresh);
            id
        };
        self.box_to_scroll.insert(owner_node, id);
        id
    }

    pub fn retire_scroll(&mut self, id: ScrollId) {
        if let Some(entry) = self.scrolls.get_mut(id.as_usize())
            && entry.alive
        {
            entry.alive = false;
            self.box_to_scroll.remove(&entry.owner_node);
            self.free_scrolls.push(id);
        }
    }

    pub fn alloc_drag(
        &mut self,
        node: NodeIdx,
        owner_node: NodeIdx,
        is_drag_source: bool,
    ) -> DragId {
        let entry_val = DragEntry {
            alive: true,
            node,
            owner_node,
            direction: if is_drag_source {
                ScrollDirection::Vertical
            } else {
                ScrollDirection::Both
            },
            offset_x: 0.0,
            offset_y: 0.0,
            travel_x: 1.0,
            travel_y: 1.0,
            active: false,
            is_drag_source,
            axis: 0,
            armed_positive: false,
            armed_negative: false,
            raw_delta: 0.0,
            presented: 0.0,
        };
        let id = if let Some(reused) = self.free_drags.pop() {
            if let Some(entry) = self.drags.get_mut(reused.as_usize()) {
                *entry = entry_val;
            }
            reused
        } else {
            let id = DragId(self.drags.len() as u32);
            self.drags.push(entry_val);
            id
        };
        self.node_to_drag.insert(owner_node, id);
        id
    }

    /// Attach `ElasticScrollPhysics` or `ClampedScrollPhysics` to `id`.
    pub fn set_scroll_physics(&mut self, id: ScrollId, physics: ScrollPhysicsKind) -> bool {
        let Some(entry) = self.scrolls.get_mut(id.as_usize()) else {
            return false;
        };
        if !entry.alive {
            return false;
        }
        entry.physics = physics;
        true
    }

    /// Update an elastic physics property (`friction=728`, `speedMultiplier=729`, `elasticFactor=730`).
    pub fn set_physics_property(
        &mut self,
        id: ScrollId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(entry) = self.scrolls.get_mut(id.as_usize()) else {
            return false;
        };
        if !entry.alive {
            return false;
        }
        let ScrollPhysicsKind::Elastic {
            friction,
            speed_multiplier,
            elastic_factor,
        } = &mut entry.physics
        else {
            return false;
        };
        match (property, value) {
            (PROP_ELASTIC_FRICTION, BorrowedValue::Number(v)) => {
                *friction = v.max(0.5);
                true
            }
            (PROP_ELASTIC_SPEED_MULT, BorrowedValue::Number(v)) => {
                *speed_multiplier = v.max(0.0);
                true
            }
            (PROP_ELASTIC_FACTOR, BorrowedValue::Number(v)) => {
                *elastic_factor = v.clamp(0.05, 1.0);
                true
            }
            _ => false,
        }
    }

    /// Compute and latch the nearest direct child snap target for `id` when `snap == true`.
    /// Uses UIKit's exact deceleration projection (`x - (v - 0.01 * sgn(v)) / ln(f) * fastMult`).
    pub fn latch_snap_target(&mut self, id: ScrollId, tree: &TreeTable, layout: &LayoutTable) {
        let Some(s) = self.scrolls.get_mut(id.as_usize()) else {
            return;
        };
        if !s.alive || !s.snap {
            return;
        }
        let ln_f = s.deceleration_rate.ln();
        let project = |pos: f64, v_ms: f64, max_s: f32, fast_mult: f64| -> f32 {
            let dist = if v_ms.abs() > 0.01 {
                -(v_ms - 0.01 * v_ms.signum()) / ln_f * fast_mult
            } else {
                0.0
            };
            (pos + dist).clamp(0.0, f64::from(max_s)) as f32
        };
        let proj_x = project(
            s.precise_offset_x,
            s.vel_ms_x,
            s.max_scroll_x(),
            s.fast_flick_multiplier,
        );
        let proj_y = project(
            s.precise_offset_y,
            s.vel_ms_y,
            s.max_scroll_y(),
            s.fast_flick_multiplier,
        );

        let mut best_x: Option<(f32, f32)> = None;
        let mut best_y: Option<(f32, f32)> = None;
        let max_x = s.max_scroll_x();
        let max_y = s.max_scroll_y();
        let mut child = tree.first_child(s.owner_node);
        while child.is_some() {
            if !tree.flags(child).intersects(NodeFlags::COLLAPSED)
                && !tree.flags(child).intersects(NodeFlags::LEAVING)
            {
                let r = match tree.kind(child) {
                    NodeKind::Box => Some(layout.solved_rect(BoxId(tree.payload(child)))),
                    NodeKind::Text | NodeKind::Image => Some(layout.leaf_solved_rect(child)),
                    _ => None,
                };
                if let Some(r) = r {
                    if s.direction.allows_x() {
                        let cand = r.x.clamp(0.0, max_x);
                        let dist = (cand - proj_x).abs();
                        if best_x.is_none_or(|(d, _)| dist < d) {
                            best_x = Some((dist, cand));
                        }
                    }
                    if s.direction.allows_y() {
                        let cand = r.y.clamp(0.0, max_y);
                        let dist = (cand - proj_y).abs();
                        if best_y.is_none_or(|(d, _)| dist < d) {
                            best_y = Some((dist, cand));
                        }
                    }
                }
            }
            child = tree.next_sibling(child);
        }
        if let Some((_, tx)) = best_x {
            s.snap_target_x = Some(tx);
            s.vel_ms_x = 0.0;
            s.velocity_x = 0.0;
            s.is_decelerating = false;
            s.reveal = None;
        }
        if let Some((_, ty)) = best_y {
            s.snap_target_y = Some(ty);
            s.vel_ms_y = 0.0;
            s.velocity_y = 0.0;
            s.is_decelerating = false;
            s.reveal = None;
        }
    }

    pub fn retire_drag(&mut self, id: DragId) {
        if let Some(entry) = self.drags.get_mut(id.as_usize())
            && entry.alive
        {
            entry.alive = false;
            self.node_to_drag.remove(&entry.owner_node);
            self.free_drags.push(id);
        }
    }

    pub fn set_scroll_property(
        &mut self,
        id: ScrollId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(entry) = self.scrolls.get_mut(id.as_usize()) else {
            return false;
        };
        if !entry.alive {
            return false;
        }
        match (property, value) {
            (PROP_DRAG_DIRECTION, BorrowedValue::Unsigned(v)) => {
                entry.direction = ScrollDirection::from_u32(v);
                true
            }
            (PROP_SCROLL_OFFSET_X, BorrowedValue::Number(v)) => {
                entry.precise_offset_x = f64::from(v);
                entry.raw_offset_x = f64::from(v);
                entry.offset_x = v;
                entry.vel_ms_x = 0.0;
                entry.velocity_x = 0.0;
                entry.is_decelerating = false;
                entry.reveal = None;
                true
            }
            (PROP_SCROLL_OFFSET_Y, BorrowedValue::Number(v)) => {
                entry.precise_offset_y = f64::from(v);
                entry.raw_offset_y = f64::from(v);
                entry.offset_y = v;
                entry.vel_ms_y = 0.0;
                entry.velocity_y = 0.0;
                entry.is_decelerating = false;
                entry.reveal = None;
                true
            }
            (PROP_SCROLL_PERCENT_X, BorrowedValue::Number(p)) => {
                let next = p.clamp(0.0, 1.0) * entry.max_scroll_x();
                entry.precise_offset_x = f64::from(next);
                entry.raw_offset_x = f64::from(next);
                entry.offset_x = next;
                entry.vel_ms_x = 0.0;
                entry.velocity_x = 0.0;
                entry.is_decelerating = false;
                entry.reveal = None;
                true
            }
            (PROP_SCROLL_PERCENT_Y, BorrowedValue::Number(p)) => {
                let next = p.clamp(0.0, 1.0) * entry.max_scroll_y();
                entry.precise_offset_y = f64::from(next);
                entry.raw_offset_y = f64::from(next);
                entry.offset_y = next;
                entry.vel_ms_y = 0.0;
                entry.velocity_y = 0.0;
                entry.is_decelerating = false;
                entry.reveal = None;
                true
            }
            (PROP_SCROLL_INTERACTIVE, BorrowedValue::Bool(b)) => {
                entry.interactive = b;
                true
            }
            (PROP_SCROLL_WHEEL_INTERACTIVE, BorrowedValue::Bool(b)) => {
                entry.wheel_interactive = b;
                true
            }
            (PROP_SCROLL_SNAP, BorrowedValue::Bool(b)) => {
                entry.snap = b;
                true
            }
            (PROP_SCROLL_PHYSICS_TYPE, BorrowedValue::Unsigned(v)) => {
                entry.physics = if v == 0 {
                    ScrollPhysicsKind::Elastic {
                        friction: 8.0,
                        speed_multiplier: 1.0,
                        elastic_factor: 0.66,
                    }
                } else {
                    ScrollPhysicsKind::Clamped
                };
                true
            }
            (PROP_SCROLL_THRESHOLD, BorrowedValue::Number(v)) => {
                entry.threshold = v.max(0.0);
                true
            }
            (PROP_SCROLL_DRAG_MULTIPLIER, BorrowedValue::Number(v)) => {
                entry.drag_multiplier = v;
                true
            }
            (PROP_SCROLL_VELOCITY_X, BorrowedValue::Number(v)) => {
                entry.vel_ms_x = f64::from(v) * 0.001;
                entry.velocity_x = v;
                entry.is_decelerating = entry.vel_ms_x * entry.vel_ms_x
                    + entry.vel_ms_y * entry.vel_ms_y
                    >= IOS_DECEL_STOP_SPEED_PT_PER_MS_SQ;
                entry.reveal = None;
                true
            }
            (PROP_SCROLL_VELOCITY_Y, BorrowedValue::Number(v)) => {
                entry.vel_ms_y = f64::from(v) * 0.001;
                entry.velocity_y = v;
                entry.is_decelerating = entry.vel_ms_x * entry.vel_ms_x
                    + entry.vel_ms_y * entry.vel_ms_y
                    >= IOS_DECEL_STOP_SPEED_PT_PER_MS_SQ;
                entry.reveal = None;
                true
            }
            _ => false,
        }
    }

    pub fn set_drag_property(
        &mut self,
        id: DragId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(entry) = self.drags.get_mut(id.as_usize()) else {
            return false;
        };
        if !entry.alive {
            return false;
        }
        match (property, value) {
            (PROP_DRAG_DIRECTION, BorrowedValue::Unsigned(v)) => {
                entry.direction = ScrollDirection::from_u32(v);
                true
            }
            (PROP_DRAG_SOURCE_AXIS, BorrowedValue::Unsigned(v)) => {
                // DragSource axis: 0 = y (vertical), 1 = x (horizontal).
                entry.axis = if v == 1 { 1 } else { 0 };
                entry.direction = if v == 1 {
                    ScrollDirection::Horizontal
                } else {
                    ScrollDirection::Vertical
                };
                true
            }
            (PROP_DRAG_SOURCE_TRAVEL, BorrowedValue::Number(v)) => {
                let travel = v.max(0.0);
                entry.travel_x = travel;
                entry.travel_y = travel;
                true
            }
            (PROP_DRAG_SOURCE_ARMED_POS, BorrowedValue::Bool(b)) => {
                entry.armed_positive = b;
                true
            }
            (PROP_DRAG_SOURCE_ARMED_NEG, BorrowedValue::Bool(b)) => {
                entry.armed_negative = b;
                true
            }
            _ => false,
        }
    }

    /// Apply a wheel scroll delta `(dx, dy)` in points to `id`, returning
    /// `(changed, remaining_dx, remaining_dy)` so nested scroll containers can
    /// arbitrate overflow cleanly.
    pub fn scroll_wheel_overflow(&mut self, id: ScrollId, dx: f32, dy: f32) -> (bool, f32, f32) {
        let pixel_scale = self.pixel_scale;
        let Some(entry) = self.scrolls.get_mut(id.as_usize()) else {
            return (false, dx, dy);
        };
        if !entry.alive || !entry.wheel_interactive {
            return (false, dx, dy);
        }
        let prev = (entry.offset_x, entry.offset_y);
        let (rem_x, rem_y) =
            entry.apply_scroll_delta_with_vel(dx, dy, 0.0, 0.0, 0.0, false, pixel_scale);
        entry.vel_ms_x = 0.0;
        entry.vel_ms_y = 0.0;
        entry.velocity_x = 0.0;
        entry.velocity_y = 0.0;
        entry.is_decelerating = false;
        let changed = entry.offset_x.to_bits() != prev.0.to_bits()
            || entry.offset_y.to_bits() != prev.1.to_bits();
        (changed, rem_x, rem_y)
    }

    /// Apply a wheel scroll delta `(dx, dy)` in points to `id`.
    pub fn scroll_wheel(&mut self, id: ScrollId, dx: f32, dy: f32) -> bool {
        self.scroll_wheel_overflow(id, dx, dy).0
    }

    /// Sample `(position, travel)` for an `AnimationFollow` source node (either
    /// a `ScrollConstraint`, its owning scroll box, or a `DraggableConstraint`).
    pub fn sample_follow_source(&self, source_node: NodeIdx, axis: u8) -> Option<(f32, f32)> {
        if let Some(scroll_id) = self.box_to_scroll.get(&source_node).copied()
            && let Some(s) = self.scroll(scroll_id)
        {
            return if axis == 1 {
                Some((s.offset_x, s.max_scroll_x()))
            } else {
                Some((s.offset_y, s.max_scroll_y()))
            };
        }
        if let Some(s) = self
            .scrolls
            .iter()
            .find(|s| s.alive && s.node == source_node)
        {
            return if axis == 1 {
                Some((s.offset_x, s.max_scroll_x()))
            } else {
                Some((s.offset_y, s.max_scroll_y()))
            };
        }
        if let Some(drag_id) = self.node_to_drag.get(&source_node).copied()
            && let Some(d) = self.drag(drag_id)
        {
            return if axis == 1 {
                Some((d.offset_x, d.travel_x))
            } else {
                Some((d.offset_y, d.travel_y))
            };
        }
        if let Some(d) = self.drags.iter().find(|d| d.alive && d.node == source_node) {
            return if axis == 1 {
                Some((d.offset_x, d.travel_x))
            } else {
                Some((d.offset_y, d.travel_y))
            };
        }
        None
    }

    /// Update viewport & content extents from solved `LayoutTable` rects,
    /// step closed-form iOS scroll inertia / bounce-back / animated reveal physics,
    /// and apply scroll offsets to scrolled children.
    pub fn sync_and_advance(
        &mut self,
        dt: f32,
        tree: &mut TreeTable,
        layout: &LayoutTable,
        transforms: &mut TransformTable,
    ) -> ScrollAdvanceStats {
        let dt_pos = dt.max(0.0);
        self.clock_s += f64::from(dt_pos);
        if self.scrolls.is_empty() {
            return ScrollAdvanceStats::default();
        }
        let mut stats = ScrollAdvanceStats::default();
        let dt_ms = f64::from(dt_pos) * 1000.0;
        let pixel_scale = self.pixel_scale;
        let snap_drawn_pixels = self.pixel_scale_explicit && pixel_scale > 1.0;

        for s in &mut self.scrolls {
            if !s.alive || !tree.is_idx_alive(s.owner_node) {
                continue;
            }
            if tree.flags(s.owner_node).intersects(NodeFlags::ASLEEP) {
                continue;
            }
            // Refresh viewport & content extents from solved LayoutTable rects.
            // In CSS scroll containers, `ScrollConstraint` lives on the inner
            // content box whose parent is the scrolling viewport box (with
            // `overflow: scroll|hidden|clip`). Use the viewport's CSS padding
            // box and Taffy's scrollable overflow range (`scroll_width/height`)
            // so `max-height`, end padding, and shrink-to-fit match CSS exactly.
            let vp_parent = tree.parent(s.owner_node);
            let css_viewport = (vp_parent.is_some()
                && vp_parent != NodeIdx::ROOT
                && tree.kind(vp_parent) == NodeKind::Box
                && !tree.flags(vp_parent).contains(NodeFlags::HAS_SCROLL))
            .then(|| BoxId(tree.payload(vp_parent)))
            .filter(|&vp_box| layout.has_css_style(vp_box) && layout.box_clips_overflow(vp_box));

            if let Some(vp_box) = css_viewport {
                let vp = layout.solved_rect(vp_box);
                let [bt, br, bb, bl] = layout.solved_border(vp_box);
                s.viewport_width = (vp.width - bl - br).max(0.0);
                s.viewport_height = (vp.height - bt - bb).max(0.0);
                let (sw, sh) = layout.solved_scroll_range(vp_box);
                s.content_width = s.viewport_width + sw.max(0.0);
                s.content_height = s.viewport_height + sh.max(0.0);
            } else {
                let vp = layout.solved_rect(s.owner_box);
                s.viewport_width = vp.width;
                s.viewport_height = vp.height;

                let mut max_right = 0.0f32;
                let mut max_bottom = 0.0f32;
                let mut child = tree.first_child(s.owner_node);
                while child.is_some() {
                    if !tree.flags(child).intersects(NodeFlags::COLLAPSED) {
                        let r = match tree.kind(child) {
                            NodeKind::Box => Some(layout.solved_rect(BoxId(tree.payload(child)))),
                            NodeKind::Text | NodeKind::Image | NodeKind::Video => {
                                Some(layout.leaf_solved_rect(child))
                            }
                            _ => None,
                        };
                        if let Some(r) = r {
                            max_right = max_right.max(r.x + r.width);
                            max_bottom = max_bottom.max(r.y + r.height);
                        }
                    }
                    child = tree.next_sibling(child);
                }
                s.content_width = max_right;
                s.content_height = max_bottom;
            }

            // Step animated reveal, closed-form inertial deceleration / bounce-back,
            // and snap-to-child when not actively dragging.
            if !s.active_drag {
                let max_x = f64::from(s.max_scroll_x());
                let max_y = f64::from(s.max_scroll_y());

                if let Some(mut anim) = s.reveal {
                    anim.start_x = anim.start_x.clamp(0.0, max_x as f32);
                    anim.start_y = anim.start_y.clamp(0.0, max_y as f32);
                    anim.target_x = anim.target_x.clamp(0.0, max_x as f32);
                    anim.target_y = anim.target_y.clamp(0.0, max_y as f32);
                    anim.elapsed += dt_pos;
                    let no_remaining_travel = (anim.target_x - anim.start_x).abs() <= 1e-4
                        && (anim.target_y - anim.start_y).abs() <= 1e-4;
                    let u = if anim.duration <= 0.0 {
                        1.0
                    } else {
                        (f64::from(anim.elapsed) / f64::from(anim.duration)).clamp(0.0, 1.0)
                    };
                    let p = ios_content_offset_curve(u);
                    if p >= 1.0 || no_remaining_travel {
                        s.precise_offset_x = f64::from(anim.target_x);
                        s.precise_offset_y = f64::from(anim.target_y);
                        s.reveal = None;
                    } else {
                        let start_x = f64::from(anim.start_x);
                        let start_y = f64::from(anim.start_y);
                        let dx = (f64::from(anim.target_x) - start_x) * p;
                        let dy = (f64::from(anim.target_y) - start_y) * p;
                        s.precise_offset_x = (start_x + dx).clamp(0.0, max_x);
                        s.precise_offset_y = (start_y + dy).clamp(0.0, max_y);
                        s.reveal = Some(anim);
                        stats.owes_time = true;
                    }
                    s.vel_ms_x = 0.0;
                    s.vel_ms_y = 0.0;
                    s.is_decelerating = false;
                    s.sync_public_offset();
                    s.sync_public_velocity();
                } else if s.snap_target_x.is_some() || s.snap_target_y.is_some() {
                    let snap_alpha = 1.0 - f64::from((-SNAP_PULL_RATE * dt_pos).exp());
                    if let Some(target_x) = s.snap_target_x {
                        let tx = f64::from(target_x).clamp(0.0, max_x);
                        let diff = tx - s.precise_offset_x;
                        if diff.abs() <= f64::from(SETTLE_EPSILON) {
                            s.precise_offset_x = tx;
                            s.snap_target_x = None;
                        } else {
                            s.precise_offset_x += diff * snap_alpha;
                            stats.owes_time = true;
                        }
                        s.vel_ms_x = 0.0;
                    }
                    if let Some(target_y) = s.snap_target_y {
                        let ty = f64::from(target_y).clamp(0.0, max_y);
                        let diff = ty - s.precise_offset_y;
                        if diff.abs() <= f64::from(SETTLE_EPSILON) {
                            s.precise_offset_y = ty;
                            s.snap_target_y = None;
                        } else {
                            s.precise_offset_y += diff * snap_alpha;
                            stats.owes_time = true;
                        }
                        s.vel_ms_y = 0.0;
                    }
                    s.is_decelerating = false;
                    s.sync_public_offset();
                    s.sync_public_velocity();
                } else if s.is_decelerating {
                    if dt_ms > 0.0 {
                        let f = s.deceleration_rate;
                        let ln_f = f.ln();
                        let elastic = s.is_elastic();
                        let mut bouncing_x = false;
                        let mut bouncing_y = false;

                        if s.direction.allows_x() {
                            if elastic {
                                bouncing_x = step_bouncing_deceleration(
                                    dt_ms,
                                    &mut s.precise_offset_x,
                                    &mut s.vel_ms_x,
                                    0.0,
                                    max_x,
                                    f,
                                    ln_f,
                                    &mut s.fast_flick_multiplier,
                                    &mut s.fast_flick_count,
                                    pixel_scale,
                                );
                            } else {
                                step_standard_deceleration(
                                    dt_ms,
                                    &mut s.precise_offset_x,
                                    &mut s.vel_ms_x,
                                    0.0,
                                    max_x,
                                    f,
                                    ln_f,
                                    s.fast_flick_multiplier,
                                );
                            }
                        } else {
                            s.vel_ms_x = 0.0;
                        }

                        if s.direction.allows_y() {
                            if elastic {
                                bouncing_y = step_bouncing_deceleration(
                                    dt_ms,
                                    &mut s.precise_offset_y,
                                    &mut s.vel_ms_y,
                                    0.0,
                                    max_y,
                                    f,
                                    ln_f,
                                    &mut s.fast_flick_multiplier,
                                    &mut s.fast_flick_count,
                                    pixel_scale,
                                );
                            } else {
                                step_standard_deceleration(
                                    dt_ms,
                                    &mut s.precise_offset_y,
                                    &mut s.vel_ms_y,
                                    0.0,
                                    max_y,
                                    f,
                                    ln_f,
                                    s.fast_flick_multiplier,
                                );
                            }
                        } else {
                            s.vel_ms_y = 0.0;
                        }

                        let speed_sq = s.vel_ms_x * s.vel_ms_x + s.vel_ms_y * s.vel_ms_y;
                        if !bouncing_x
                            && !bouncing_y
                            && speed_sq < IOS_DECEL_STOP_SPEED_PT_PER_MS_SQ
                        {
                            s.vel_ms_x = 0.0;
                            s.vel_ms_y = 0.0;
                            s.precise_offset_x = s.precise_offset_x.clamp(0.0, max_x);
                            s.precise_offset_y = s.precise_offset_y.clamp(0.0, max_y);
                            s.is_decelerating = false;
                        } else {
                            stats.owes_time = true;
                        }
                    } else {
                        stats.owes_time = true;
                    }
                    s.sync_public_offset();
                    s.sync_public_velocity();
                } else {
                    // Stationary scroll: re-clamp cleanly if content shrank so the page
                    // is never left stranded past its end.
                    let clamped_x = s.precise_offset_x.clamp(0.0, max_x);
                    let clamped_y = s.precise_offset_y.clamp(0.0, max_y);
                    if clamped_x.to_bits() != s.precise_offset_x.to_bits()
                        || clamped_y.to_bits() != s.precise_offset_y.to_bits()
                    {
                        s.precise_offset_x = clamped_x;
                        s.precise_offset_y = clamped_y;
                        s.raw_offset_x = clamped_x;
                        s.raw_offset_y = clamped_y;
                        s.sync_public_offset();
                    }
                }
            } else {
                s.reveal = None;
                if !s.moved_this_frame && dt_pos > 0.0 {
                    s.velocity_estimator.record_idle_frame(f64::from(dt_pos));
                }
                s.moved_this_frame = false;
                if !s.is_elastic() {
                    s.clamp_offsets();
                }
            }

            stats.active_scrolls = stats.active_scrolls.saturating_add(1);

            // Apply scroll translation `(-drawn_x, -drawn_y)` to direct layout children
            // whenever the scroll offset changed or children were just laid out.
            let drawn_x = if snap_drawn_pixels {
                round_px(s.precise_offset_x, pixel_scale) as f32
            } else {
                s.offset_x
            };
            let drawn_y = if snap_drawn_pixels {
                round_px(s.precise_offset_y, pixel_scale) as f32
            } else {
                s.offset_y
            };
            let changed = drawn_x.to_bits() != s.last_applied_x.to_bits()
                || drawn_y.to_bits() != s.last_applied_y.to_bits();
            if changed || drawn_x != 0.0 || drawn_y != 0.0 {
                let mut child = tree.first_child(s.owner_node);
                while child.is_some() {
                    let kind = tree.kind(child);
                    if matches!(
                        kind,
                        NodeKind::Box | NodeKind::Text | NodeKind::Image | NodeKind::Video
                    ) {
                        let base = if kind == NodeKind::Box {
                            layout.solved_rect(BoxId(tree.payload(child)))
                        } else {
                            layout.leaf_solved_rect(child)
                        };
                        let target_x = base.x - drawn_x;
                        let target_y = base.y - drawn_y;
                        let ci = child.as_usize();
                        let mut moved = false;
                        if let Some(lx) = transforms.layout_x.get_mut(ci)
                            && lx.to_bits() != target_x.to_bits()
                        {
                            *lx = target_x;
                            moved = true;
                        }
                        if let Some(ly) = transforms.layout_y.get_mut(ci)
                            && ly.to_bits() != target_y.to_bits()
                        {
                            *ly = target_y;
                            moved = true;
                        }
                        if moved {
                            tree.mark_dirty(child, DirtyBits::WORLD_TRANSFORM);
                            stats.offsets_applied = stats.offsets_applied.saturating_add(1);
                        }
                    }
                    child = tree.next_sibling(child);
                }
                s.last_applied_x = drawn_x;
                s.last_applied_y = drawn_y;
            }
        }
        stats
    }

    /// Iterate all live `(ScrollId, &ScrollEntry)` pairs in pool order.
    pub fn live_scrolls(&self) -> impl Iterator<Item = (ScrollId, &ScrollEntry)> {
        self.scrolls
            .iter()
            .enumerate()
            .filter(|(_, s)| s.alive)
            .map(|(i, s)| (ScrollId(i as u32), s))
    }

    /// Directly set a scroller's content offset in artboard-local content units,
    /// stopping active inertia. Returns `Some(changed)` or `None` if not alive.
    pub fn set_content_offset(
        &mut self,
        id: ScrollId,
        offset_x: f32,
        offset_y: f32,
    ) -> Option<bool> {
        let s = self.scrolls.get_mut(id.as_usize()).filter(|s| s.alive)?;
        let next_x = if s.direction.allows_x() {
            offset_x
        } else {
            0.0
        };
        let next_y = if s.direction.allows_y() {
            offset_y
        } else {
            0.0
        };
        if s.offset_x.to_bits() == next_x.to_bits()
            && s.offset_y.to_bits() == next_y.to_bits()
            && s.reveal.is_none()
            && !s.is_decelerating
        {
            return Some(false);
        }
        s.precise_offset_x = f64::from(next_x);
        s.precise_offset_y = f64::from(next_y);
        s.raw_offset_x = f64::from(next_x);
        s.raw_offset_y = f64::from(next_y);
        s.offset_x = next_x;
        s.offset_y = next_y;
        s.vel_ms_x = 0.0;
        s.vel_ms_y = 0.0;
        s.velocity_x = 0.0;
        s.velocity_y = 0.0;
        s.is_decelerating = false;
        s.snap_target_x = None;
        s.snap_target_y = None;
        s.reveal = None;
        Some(true)
    }

    /// Snap any active reveal animations directly to their target offsets (used
    /// when `reduce_motion` is turned on while a reveal is in flight).
    pub fn snap_active_reveals(&mut self) -> bool {
        let mut snapped = false;
        for s in &mut self.scrolls {
            if !s.alive {
                continue;
            }
            if let Some(anim) = s.reveal.take() {
                let nx = anim.target_x.clamp(0.0, s.max_scroll_x());
                let ny = anim.target_y.clamp(0.0, s.max_scroll_y());
                s.precise_offset_x = f64::from(nx);
                s.precise_offset_y = f64::from(ny);
                s.raw_offset_x = f64::from(nx);
                s.raw_offset_y = f64::from(ny);
                s.offset_x = nx;
                s.offset_y = ny;
                s.vel_ms_x = 0.0;
                s.vel_ms_y = 0.0;
                s.velocity_x = 0.0;
                s.velocity_y = 0.0;
                s.is_decelerating = false;
                snapped = true;
            }
        }
        snapped
    }

    /// Move `id`'s content by `(dx, dy)` in wheel-delta sense (negative `dy` moves
    /// content up, increasing `offset_y`), clamped to `0..=max_scroll`.
    /// When `reduce_motion` is `false`, animates over `0.3 s` on iOS's `sin^2(pi*t/2)`
    /// curve; when `true`, snaps immediately.
    /// Returns `true` iff either scroll offset changed.
    pub fn scroll_by_clamped(
        &mut self,
        id: ScrollId,
        dx: f32,
        dy: f32,
        reduce_motion: bool,
    ) -> bool {
        let Some(s) = self.scrolls.get_mut(id.as_usize()).filter(|s| s.alive) else {
            return false;
        };
        let mut moved = false;
        let base_x = s.target_offset_x();
        let base_y = s.target_offset_y();
        let mut target_x = base_x;
        let mut target_y = base_y;
        if s.direction.allows_x() && dx.is_finite() && dx != 0.0 {
            let max_x = s.max_scroll_x();
            let next_x = (base_x - dx).clamp(0.0, max_x);
            if (next_x - base_x).abs() > 1e-4 {
                target_x = next_x;
                moved = true;
            }
        }
        if s.direction.allows_y() && dy.is_finite() && dy != 0.0 {
            let max_y = s.max_scroll_y();
            let next_y = (base_y - dy).clamp(0.0, max_y);
            if (next_y - base_y).abs() > 1e-4 {
                target_y = next_y;
                moved = true;
            }
        }
        if moved {
            s.vel_ms_x = 0.0;
            s.vel_ms_y = 0.0;
            s.velocity_x = 0.0;
            s.velocity_y = 0.0;
            s.is_decelerating = false;
            s.snap_target_x = None;
            s.snap_target_y = None;
            if reduce_motion {
                s.precise_offset_x = f64::from(target_x);
                s.precise_offset_y = f64::from(target_y);
                s.raw_offset_x = f64::from(target_x);
                s.raw_offset_y = f64::from(target_y);
                s.offset_x = target_x;
                s.offset_y = target_y;
                s.reveal = None;
            } else {
                s.reveal = Some(RevealAnim {
                    start_x: s.offset_x,
                    start_y: s.offset_y,
                    target_x,
                    target_y,
                    elapsed: 0.0,
                    duration: IOS_CONTENT_OFFSET_ANIM_DURATION_S,
                });
            }
        }
        moved
    }

    /// Minimally scroll ancestor `ScrollConstraint`s to bring `target`'s world
    /// bounds into view. When `reduce_motion` is `false`, starts a multi-frame
    /// `0.3 s` `sin^2(pi*t/2)` reveal animation (`owes_time = true` until settled);
    /// when `reduce_motion` is `true`, snaps immediately. Returns `true` iff any
    /// scroller moved or began revealing.
    pub fn reveal_node(
        &mut self,
        target: NodeIdx,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        reduce_motion: bool,
    ) -> bool {
        use nux_kernels::math::vec2d::Vec2D;
        let t_world = transforms.world(target);
        let t_rect = if tree.kind(target).is_layout_box() {
            layout.solved_rect(BoxId(tree.payload(target)))
        } else {
            layout.leaf_solved_rect(target)
        };
        let tp0 = t_world * Vec2D::new(0.0, 0.0);
        let tp1 = t_world * Vec2D::new(t_rect.width, t_rect.height);
        let t_min_x = tp0.x.min(tp1.x);
        let t_max_x = tp0.x.max(tp1.x);
        let t_min_y = tp0.y.min(tp1.y);
        let t_max_y = tp0.y.max(tp1.y);

        let mut any_moved = false;
        let mut cursor = tree.parent(target);
        while cursor.is_some() {
            if let Some(&sid) = self.box_to_scroll.get(&cursor)
                && let Some(s) = self.scrolls.get_mut(sid.as_usize())
                && s.alive
            {
                let vp_parent = tree.parent(s.owner_node);
                let vp_node = if vp_parent.is_some()
                    && vp_parent != NodeIdx::ROOT
                    && tree.kind(vp_parent) == NodeKind::Box
                    && !tree.flags(vp_parent).contains(NodeFlags::HAS_SCROLL)
                    && layout.has_css_style(BoxId(tree.payload(vp_parent)))
                    && layout.box_clips_overflow(BoxId(tree.payload(vp_parent)))
                {
                    vp_parent
                } else {
                    s.owner_node
                };
                let vp_box = BoxId(tree.payload(vp_node));
                let v_world = transforms.world(vp_node);
                let v_rect = layout.solved_rect(vp_box);
                let [bt, br, bb, bl] = layout.solved_border(vp_box);
                let vp0 = v_world * Vec2D::new(bl, bt);
                let vp1 =
                    v_world * Vec2D::new((v_rect.width - br).max(bl), (v_rect.height - bb).max(bt));
                let v_min_x = vp0.x.min(vp1.x);
                let v_max_x = vp0.x.max(vp1.x);
                let v_min_y = vp0.y.min(vp1.y);
                let v_max_y = vp0.y.max(vp1.y);

                let mut target_x = s.offset_x;
                let mut target_y = s.offset_y;
                let mut scroller_moved = false;
                if s.direction.allows_x() {
                    let target_w = t_max_x - t_min_x;
                    let vp_w = v_max_x - v_min_x;
                    let delta = if t_min_x < v_min_x {
                        t_min_x - v_min_x
                    } else if t_max_x > v_max_x {
                        if target_w > vp_w {
                            t_min_x - v_min_x
                        } else {
                            t_max_x - v_max_x
                        }
                    } else {
                        0.0
                    };
                    let next_x = (s.offset_x + delta).clamp(0.0, s.max_scroll_x());
                    if (next_x - s.offset_x).abs() > 1e-4 {
                        target_x = next_x;
                        scroller_moved = true;
                    }
                }
                if s.direction.allows_y() {
                    let target_h = t_max_y - t_min_y;
                    let vp_h = v_max_y - v_min_y;
                    let delta = if t_min_y < v_min_y {
                        t_min_y - v_min_y
                    } else if t_max_y > v_max_y {
                        if target_h > vp_h {
                            t_min_y - v_min_y
                        } else {
                            t_max_y - v_max_y
                        }
                    } else {
                        0.0
                    };
                    let next_y = (s.offset_y + delta).clamp(0.0, s.max_scroll_y());
                    if (next_y - s.offset_y).abs() > 1e-4 {
                        target_y = next_y;
                        scroller_moved = true;
                    }
                }
                if scroller_moved {
                    s.vel_ms_x = 0.0;
                    s.vel_ms_y = 0.0;
                    s.velocity_x = 0.0;
                    s.velocity_y = 0.0;
                    s.is_decelerating = false;
                    s.snap_target_x = None;
                    s.snap_target_y = None;
                    if reduce_motion {
                        s.precise_offset_x = f64::from(target_x);
                        s.precise_offset_y = f64::from(target_y);
                        s.raw_offset_x = f64::from(target_x);
                        s.raw_offset_y = f64::from(target_y);
                        s.offset_x = target_x;
                        s.offset_y = target_y;
                        s.reveal = None;
                    } else {
                        s.reveal = Some(RevealAnim {
                            start_x: s.offset_x,
                            start_y: s.offset_y,
                            target_x,
                            target_y,
                            elapsed: 0.0,
                            duration: IOS_CONTENT_OFFSET_ANIM_DURATION_S,
                        });
                    }
                    any_moved = true;
                } else if s.reveal.is_some() {
                    s.reveal = None;
                }
            }
            cursor = tree.parent(cursor);
        }
        any_moved
    }
}

impl Default for ScrollTable {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn simulate_decel(v0_pt_per_ms: f64, rate: f64, dt_schedule_ms: &[f64]) -> (f64, f64) {
        let f = snap_ios_deceleration_rate(rate);
        let ln_f = f.ln();
        let mut offset = 0.0;
        let mut v = v0_pt_per_ms;
        let mut elapsed_ms = 0.0;
        let mut idx = 0usize;
        while v * v >= IOS_DECEL_STOP_SPEED_PT_PER_MS_SQ && elapsed_ms < 20_000.0 {
            let dt = dt_schedule_ms[idx % dt_schedule_ms.len()];
            idx += 1;
            step_standard_deceleration(dt, &mut offset, &mut v, 0.0, 100_000.0, f, ln_f, 1.0);
            elapsed_ms += dt;
        }
        (offset, elapsed_ms / 1000.0)
    }

    #[test]
    fn ios_deceleration_distance_duration_and_rate_independence() {
        // UIKit snaps custom rates below 0.994 to 0.99, otherwise 0.998.
        assert_eq!(
            snap_ios_deceleration_rate(0.995),
            IOS_DECELERATION_RATE_NORMAL
        );
        assert_eq!(
            snap_ios_deceleration_rate(0.994),
            IOS_DECELERATION_RATE_NORMAL
        );
        assert_eq!(
            snap_ios_deceleration_rate(0.993),
            IOS_DECELERATION_RATE_FAST
        );

        // 1 pt/ms at 0.998: travels ~494 pt (499 - 5 pt stop cutoff) over ~2.30 s.
        let (d60, t60) = simulate_decel(1.0, IOS_DECELERATION_RATE_NORMAL, &[1000.0 / 60.0]);
        assert!((d60 - 494.0).abs() < 4.0, "1 pt/ms @60Hz distance={d60}");
        assert!((t60 - 2.30).abs() < 0.05, "1 pt/ms @60Hz duration={t60}");

        // 2 pt/ms at 0.998: travels ~993 pt over ~2.65 s.
        let (d2, t2) = simulate_decel(2.0, IOS_DECELERATION_RATE_NORMAL, &[1000.0 / 60.0]);
        assert!((d2 - 993.0).abs() < 6.0, "2 pt/ms @60Hz distance={d2}");
        assert!((t2 - 2.65).abs() < 0.05, "2 pt/ms @60Hz duration={t2}");

        // 1 pt/ms at 0.99 (fast): travels ~98 pt over ~0.46 s.
        let (dfast, tfast) = simulate_decel(1.0, IOS_DECELERATION_RATE_FAST, &[1000.0 / 60.0]);
        assert!((dfast - 98.0).abs() < 2.0, "1 pt/ms fast distance={dfast}");
        assert!((tfast - 0.46).abs() < 0.04, "1 pt/ms fast duration={tfast}");

        // Frame-rate independence: 30 Hz, 60 Hz, 120 Hz, and irregular frames agree closely.
        let (d30, _) = simulate_decel(1.0, IOS_DECELERATION_RATE_NORMAL, &[1000.0 / 30.0]);
        let (d120, _) = simulate_decel(1.0, IOS_DECELERATION_RATE_NORMAL, &[1000.0 / 120.0]);
        let (dirreg, _) = simulate_decel(
            1.0,
            IOS_DECELERATION_RATE_NORMAL,
            &[8.33, 33.33, 16.67, 41.67, 8.33],
        );
        assert!(
            (d30 - d120).abs() < 2.0 && (d60 - d120).abs() < 1.0 && (dirreg - d120).abs() < 2.0,
            "rate independence failed: d30={d30} d60={d60} d120={d120} dirreg={dirreg}"
        );
    }

    #[test]
    fn ios_velocity_estimator_blends_floor_and_hold_still() {
        // Two-stage blend: constant 1 pt/ms, then last move 2 pt/ms.
        // Pan blend: 0.2 * 2.0 + 0.8 * 1.0 = 1.2 pt/ms.
        // Lift blend: 0.75 * 1.0 + 0.25 * 1.2 = 1.05 pt/ms.
        let mut est = VelocityEstimator::default();
        est.record_drag_update(0.0, 16.0, 0.016); // 1.0 pt/ms
        est.record_drag_update(0.0, 16.0, 0.016); // 1.0 pt/ms (prev_update = 1.0)
        est.record_drag_update(0.0, 32.0, 0.016); // curr_sample = 2.0 -> pan = 1.2 pt/ms
        let (vx, vy, fast) = est.release_velocity(false, 0.0);
        assert_eq!(vx, 0.0);
        assert!((vy - 1.05).abs() < 1e-6, "expected 1.05 pt/ms, got {vy}");
        assert!(fast, "1.2 pt/ms >= 0.6 pt/ms is a fast flick");

        // Below 250 pt/s (0.25 pt/ms) inside bounds: zero coast.
        let mut slow = VelocityEstimator::default();
        slow.record_drag_update(0.0, 3.84, 0.016); // 240 pt/s = 0.24 pt/ms
        slow.record_drag_update(0.0, 3.84, 0.016);
        let (_, vy_slow, fast_slow) = slow.release_velocity(false, 0.0);
        assert_eq!(vy_slow, 0.0, "below 250 pt/s inside range must not coast");
        assert!(!fast_slow);

        // Outside bounds: slow velocity is preserved for bounce.
        let (_, vy_outside, _) = slow.release_velocity(true, 0.0);
        assert!(
            (vy_outside - 0.24).abs() < 1e-6,
            "outside bounds preserves release velocity for bounce: {vy_outside}"
        );

        // Above 250 pt/s (260 pt/s = 0.26 pt/ms) inside bounds: coasts, not a fast flick.
        let mut gentle = VelocityEstimator::default();
        gentle.record_drag_update(0.0, 4.16, 0.016);
        gentle.record_drag_update(0.0, 4.16, 0.016);
        let (_, vy_gentle, fast_gentle) = gentle.release_velocity(false, 0.0);
        assert!((vy_gentle - 0.26).abs() < 1e-6);
        assert!(!fast_gentle, "0.26 < 0.6 pt/ms is not a fast flick");

        // Hold still for >= 100 ms before lift zeroes velocity; single 8.3 ms 120Hz frame does not.
        let (_, vy_short_gap, _) = est.release_velocity(false, 0.0083);
        assert!((vy_short_gap - 1.05).abs() < 1e-6);
        let (_, vy_held, _) = est.release_velocity(false, 0.12);
        assert_eq!(
            vy_held, 0.0,
            "holding still 120ms before lift must zero coast"
        );

        // Sub-1ms sample dt yields 0 speed (UIKit _convertVelocitySample).
        let mut tiny_dt = VelocityEstimator::default();
        tiny_dt.record_drag_update(0.0, 50.0, 0.0005);
        assert_eq!(tiny_dt.current_pan_velocity_ms(), (0.0, 0.0));
    }

    #[test]
    fn ios_rubber_band_and_bounce_back_match_teardown_numbers() {
        // Rubber band on an 844 pt viewport with c = 0.55:
        // 100 -> 51.6, 400 -> 174.5, 1000 -> 333.0.
        let s100 = rubber_band(100.0, 844.0, IOS_RUBBER_BAND_COEFF_TOUCH);
        let s400 = rubber_band(400.0, 844.0, IOS_RUBBER_BAND_COEFF_TOUCH);
        let s1000 = rubber_band(1000.0, 844.0, IOS_RUBBER_BAND_COEFF_TOUCH);
        assert!((s100 - 51.6).abs() < 0.1, "o=100 -> {s100}");
        assert!((s400 - 174.5).abs() < 0.1, "o=400 -> {s400}");
        assert!((s1000 - 333.0).abs() < 0.1, "o=1000 -> {s1000}");

        // Inverse rubber band round-trips cleanly.
        assert!(
            (inverse_rubber_band(s400, 844.0, IOS_RUBBER_BAND_COEFF_TOUCH) - 400.0).abs() < 1e-6
        );

        // Bounce back from 100 pt past edge at rest: ~37 pt @ 100 ms, ~5 pt @ 300 ms,
        // enters 0.5 pt band around 530 ms.
        let f = IOS_DECELERATION_RATE_NORMAL;
        let ln_f = f.ln();
        let mut off = -100.0;
        let mut v = 0.0;
        let mut mult = 1.0;
        let mut count = 0u32;
        let step_ms = 10.0;
        let mut t_ms = 0.0;
        let mut at_100 = 0.0;
        let mut at_300 = 0.0;
        let mut settled_ms = 0.0;
        for _ in 0..100 {
            let bouncing = step_bouncing_deceleration(
                step_ms, &mut off, &mut v, 0.0, 500.0, f, ln_f, &mut mult, &mut count, 1.0,
            );
            t_ms += step_ms;
            if (t_ms - 100.0).abs() < 0.1 {
                at_100 = -off;
            }
            if (t_ms - 300.0).abs() < 0.1 {
                at_300 = -off;
            }
            if !bouncing {
                settled_ms = t_ms;
                break;
            }
        }
        assert!(
            (at_100 - 36.6).abs() < 1.0,
            "at 100ms expected ~37, got {at_100}"
        );
        assert!(
            (at_300 - 4.9).abs() < 0.5,
            "at 300ms expected ~5, got {at_300}"
        );
        assert!(
            (settled_ms - 530.0).abs() < 25.0,
            "expected settle ~530ms, got {settled_ms}"
        );

        // Flick into bottom edge overshoots past max, then settles smoothly back.
        let mut off2 = 480.0;
        let mut v2 = 2.0; // 2000 pt/s into max=500
        let mut peak = 500.0f64;
        let mut settled = false;
        for _ in 0..200 {
            let bouncing = step_bouncing_deceleration(
                1000.0 / 60.0,
                &mut off2,
                &mut v2,
                0.0,
                500.0,
                f,
                ln_f,
                &mut mult,
                &mut count,
                1.0,
            );
            peak = peak.max(off2);
            if !bouncing && v2 * v2 < IOS_DECEL_STOP_SPEED_PT_PER_MS_SQ {
                settled = true;
                break;
            }
        }
        assert!(
            peak > 540.0,
            "hard flick into end must overshoot past max=500 before bouncing back, peak={peak}"
        );
        assert!(settled, "overshot flick must settle back cleanly");
        assert!((off2 - 500.0).abs() <= IOS_BOUNCE_SETTLE_BAND_PT);
    }

    #[test]
    fn ios_pixel_rounding_and_content_offset_curve() {
        assert_eq!(round_px(51.63, 1.0), 52.0);
        assert_eq!(round_px(51.63, 2.0), 51.5);
        assert!((round_px(51.63, 3.0) - (51.0 + 2.0 / 3.0)).abs() < 1e-9);

        assert_eq!(ios_content_offset_curve(0.0), 0.0);
        assert!((ios_content_offset_curve(0.5) - 0.5).abs() < 1e-12);
        assert!(ios_content_offset_curve(0.1) < 0.03);
        assert_eq!(ios_content_offset_curve(0.9995), 1.0);
        assert_eq!(ios_content_offset_curve(1.0), 1.0);
    }
}
