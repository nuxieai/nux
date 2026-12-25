//! Flat pools for scroll containers (`ScrollConstraint`) and drag sources
//! (`DraggableConstraint`), implementing iOS `UIScrollView`-faithful inertia,
//! rubber-band, bounce-back, fast-flick chaining, velocity estimation,
//! animated reveals, child scroll-offset propagation, and direct
//! `AnimationFollow` source sampling.

use crate::compact_map::{CompactU64HashMap, CompactU64U32Map};
use std::sync::LazyLock;

use nux_kernels::math::mat2d::Mat2D;

use crate::id::{BoxId, DragId, NodeIdx, ObjectRef, ScrollId};
use crate::layout::LayoutTable;
use crate::motion::{
    InterpolatorDef, MotionTable, spring_eval_ivp, spring_ivp_rest_time, spring_params_from_bounce,
    spring_params_from_physics,
};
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
/// Boolean marker matching `primer_plan::property::app_keys::PROP_CSS_OVERFLOW_SCROLLER`
/// for compiler-generated CSS overflow scroll-content wrappers whose active scroll
/// axes and interactivity track their parent viewport's computed CSS overflow.
pub const PROP_SCROLL_FOLLOWS_VIEWPORT_OVERFLOW: u16 = 64026;
/// Snapped & controlled `<scroll>` properties matching `primer_plan::property::app_keys`.
/// `0` = none (default), `1` = page (`±1` page flick cap), `2` = item.
pub const PROP_SCROLL_SNAP_MODE: u16 = 64060;
/// `0` = start (default), `1` = center.
pub const PROP_SCROLL_SNAP_ALIGN: u16 = 64061;
/// Controlled 0-based snap index (`Number`) written from Primer `index=`.
pub const PROP_SCROLL_TARGET_INDEX: u16 = 64062;
/// Programmatic scroll offset in points (`Number`) written from Primer `scroll-to=`.
pub const PROP_SCROLL_TO: u16 = 64063;

/// Minimum flick velocity in points/second to commit next/previous page in `snap="page"` mode.
pub const SNAP_PAGE_FLICK_MIN_VEL_PTS_S: f64 = 300.0;
/// Base natural angular frequency (rad/s) for critically damped snap IVP spring settle.
const SNAP_SPRING_OMEGA0: f64 = 14.0;
/// Critically damped ratio for snap IVP spring settle (zero ringing).
const SNAP_SPRING_ZETA: f64 = 1.0;
/// Idle debounce window (seconds) after the last mouse wheel / trackpad delta
/// before latching a snapped `<scroll>` onto its nearest stop.
const WHEEL_SNAP_IDLE_DELAY_S: f32 = 0.12;

/// `DragSource` (60007) property keys.
pub const PROP_DRAG_SOURCE_AXIS: u16 = 60044;
pub const PROP_DRAG_SOURCE_ARMED_POS: u16 = 60045;
pub const PROP_DRAG_SOURCE_ARMED_NEG: u16 = 60046;
pub const PROP_DRAG_SOURCE_TRAVEL: u16 = 60047;
/// Drag behavior mode on `DragSource` (`0` = tug/rubber-band, `1` = throw).
pub const PROP_DRAG_SOURCE_MODE: u16 = 60057;
/// Custom swipe commit threshold in points on `DragSource` (`0` = default 64pt).
pub const PROP_DRAG_SOURCE_THRESHOLD: u16 = 60058;
/// Cross-axis finger tracking multiplier in `0..=1` on `DragSource`.
pub const PROP_DRAG_SOURCE_CROSS_AXIS: u16 = 60059;

/// Distance in points at which `DragSource` resistance begins and lift commits a swipe.
pub const SWIPE_THRESHOLD_POINTS: f32 = 64.0;
/// Fraction of finger movement applied past `SWIPE_THRESHOLD_POINTS`.
pub const SWIPE_PAST_RESISTANCE: f32 = 0.2;
/// Minimum release velocity in `pt/s` along the drag axis to commit a swipe via velocity fling.
pub const SWIPE_FLING_MIN_VELOCITY_PT_S: f32 = 450.0;
/// Lookahead duration in seconds used to project release velocity for swipe fling commits.
pub const SWIPE_FLING_PROJECTION_S: f32 = 0.15;
/// Reverse velocity in `pt/s` strong enough to cancel a distance-threshold commit on lift.
pub const SWIPE_PULLBACK_CANCEL_VELOCITY_PT_S: f32 = 150.0;
/// Default cross-axis finger tracking multiplier in `DragMode::Throw`.
pub const DEFAULT_THROW_CROSS_AXIS: f32 = 0.35;
/// Default analytical IVP spring duration (seconds) when no `PropertyTransition` is attached.
const DEFAULT_DRAG_SPRING_DURATION_S: f64 = 0.32;
/// Default analytical IVP spring bounce when no `PropertyTransition` is attached.
const DEFAULT_DRAG_SPRING_BOUNCE: f64 = 0.12;
/// Minimum outward velocity (`pt/s`) for committed `DragMode::Throw` fly-off.
const MIN_FLY_OFF_SPEED_PT_S: f64 = 1200.0;
/// Velocity clamp (`pt/s`) for spring-back IVP injection.
const MAX_SPRING_BACK_VELOCITY_PT_S: f64 = 4000.0;
/// Velocity clamp (`pt/s`) for throw fly-off continuation.
const MAX_FLY_OFF_VELOCITY_PT_S: f64 = 6000.0;
/// Presented displacement threshold (points) for catching a box mid-spring-back.
const DRAG_CATCH_RETURN_THRESHOLD_PT: f32 = 0.5;
/// `NodeBase::xPropertyKey` (`13`) and `NodeBase::yPropertyKey` (`14`).
const PROP_NODE_X_KEY: u16 = 13;
const PROP_NODE_Y_KEY: u16 = 14;
/// Stillness window in seconds before pointer lift that zeros release velocity
/// (matches Android `VelocityTracker` 40 ms assume-stopped horizon).
pub const LIFT_STILL_S: f32 = 0.04;
/// Default leading-edge inset in points for `TransitionDragMode::EdgeLeft`.
pub const DEFAULT_EDGE_POP_INSET: f32 = 24.0;
/// Property key on a route root box configuring interactive presentation drag mode:
/// `0` = none, `1` = `ContentLeft`, `2` = `EdgeLeft`, `3` = `Down`; bit `8` (`0x100`) = RTL.
pub const PROP_TRANSITION_DRAG_MODE: u16 = 62051;
/// Property key on a route root box configuring interactive presentation drag travel in points.
pub const PROP_TRANSITION_DRAG_TRAVEL: u16 = 62052;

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

/// Minimum remaining distance / speed for IVP snap spring settlement.
const SNAP_SETTLE_POS_EPS: f64 = 0.25;
const SNAP_SETTLE_VEL_EPS: f64 = 5.0;
const DEFAULT_SCROLL_THRESHOLD: f32 = 10.0;

// ---------------------------------------------------------------------------
// AOSP Android-34 scroll physics constants
// (ViewConfiguration.java, OverScroller.java, EdgeEffect.java, Scroller.java,
//  ScrollView.java, VelocityTracker.cpp)
// ---------------------------------------------------------------------------

/// `ViewConfiguration.TOUCH_SLOP` (8 dp).
pub const ANDROID_TOUCH_SLOP_DP: f32 = 8.0;
/// `ViewConfiguration.MINIMUM_FLING_VELOCITY` (50 dp/s).
pub const ANDROID_MIN_FLING_VELOCITY_DP_S: f64 = 50.0;
/// `ViewConfiguration.MAXIMUM_FLING_VELOCITY` (8000 dp/s).
pub const ANDROID_MAX_FLING_VELOCITY_DP_S: f64 = 8000.0;
/// `ViewConfiguration.SCROLL_FRICTION` (`0.015`).
pub const ANDROID_SCROLL_FRICTION: f64 = 0.015;
/// `OverScroller.SplineOverScroller.DECELERATION_RATE` (`ln(0.78) / ln(0.9)`).
pub const ANDROID_DECELERATION_RATE: f64 = 2.358_201_815_415_162_5;
/// `OverScroller.SplineOverScroller.INFLEXION`.
pub const ANDROID_SPLINE_INFLEXION: f64 = 0.35;
/// `OverScroller.SplineOverScroller.START_TENSION`.
pub const ANDROID_SPLINE_START_TENSION: f64 = 0.5;
/// `OverScroller.SplineOverScroller.END_TENSION`.
pub const ANDROID_SPLINE_END_TENSION: f64 = 1.0;
/// `OverScroller.SplineOverScroller.P1` (`START_TENSION * INFLEXION`).
pub const ANDROID_SPLINE_P1: f64 = ANDROID_SPLINE_START_TENSION * ANDROID_SPLINE_INFLEXION;
/// `OverScroller.SplineOverScroller.P2` (`1 - END_TENSION * (1 - INFLEXION)`).
pub const ANDROID_SPLINE_P2: f64 =
    1.0 - ANDROID_SPLINE_END_TENSION * (1.0 - ANDROID_SPLINE_INFLEXION);
/// `OverScroller.SplineOverScroller` physical coefficient in dp/s²:
/// `GRAVITY_EARTH (9.80665) * 39.37 (in/m) * 160.0 (dp/in) * 0.84`.
/// Density cancels identically between `velocity_px`, `distance_px`, and `mPhysicalCoeff_px`.
pub const ANDROID_PHYSICAL_COEFF_DP: f64 = 9.80665 * 39.37 * 160.0 * 0.84;
/// `OverScroller.DEFAULT_DURATION` (250 ms = 0.25 s).
pub const ANDROID_CONTENT_OFFSET_ANIM_DURATION_S: f32 = 0.25;
/// `Scroller.ViscousFluidInterpolator.VISCOUS_FLUID_SCALE`.
pub const ANDROID_VISCOUS_FLUID_SCALE: f64 = 8.0;
/// `ImpulseVelocityTrackerStrategy::HORIZON` (100 ms = 0.1 s).
pub const ANDROID_VT_HORIZON_S: f64 = 0.100;
/// `VelocityTracker::ASSUME_POINTER_STOPPED_TIME` (40 ms = 0.04 s).
pub const ANDROID_VT_ASSUME_STOPPED_S: f64 = 0.040;
/// `VelocityTracker` history buffer capacity.
pub const ANDROID_VT_HISTORY_SIZE: usize = 20;
/// `EdgeEffect.NATURAL_FREQUENCY` (rad/s).
pub const ANDROID_EDGE_NATURAL_FREQ: f64 = 24.657;
/// `EdgeEffect.DAMPING_RATIO` (underdamped stretch spring).
pub const ANDROID_EDGE_DAMPING_RATIO: f64 = 0.98;
/// `EdgeEffect.ON_ABSORB_VELOCITY_ADJUSTMENT`.
pub const ANDROID_EDGE_ON_ABSORB_VEL_ADJ: f64 = 13.0;
/// `EdgeEffect.LINEAR_VELOCITY_TAKE_OVER` (px/s).
pub const ANDROID_EDGE_LINEAR_VEL_TAKEOVER_PX_S: f64 = 200.0;
/// `EdgeEffect.LINEAR_DISTANCE_TAKE_OVER` (px).
pub const ANDROID_EDGE_LINEAR_DIST_TAKEOVER_PX: f64 = 8.0;
/// `EdgeEffect.VELOCITY_THRESHOLD` (px/s).
pub const ANDROID_EDGE_VEL_THRESHOLD: f64 = 0.01;
/// `EdgeEffect.VALUE_THRESHOLD` (px).
pub const ANDROID_EDGE_VAL_THRESHOLD: f64 = 0.001;
/// `EdgeEffect.LINEAR_STRETCH_INTENSITY`.
pub const ANDROID_EDGE_LINEAR_STRETCH: f64 = 0.016;
/// `EdgeEffect.EXP_STRETCH_INTENSITY`.
pub const ANDROID_EDGE_EXP_STRETCH: f64 = 0.016;
/// `EdgeEffect.SCROLL_DIST_AFFECTED_BY_EXP_STRETCH`.
pub const ANDROID_EDGE_EXP_DIST: f64 = 0.33;
/// `ScrollView.FLING_DESTRETCH_FACTOR`.
pub const ANDROID_FLING_DESTRETCH_FACTOR: f64 = 4.0;

const ANDROID_SPLINE_SAMPLES: usize = 100;

/// Platform scroll physics behavior selected for a [`ScrollTable`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollPlatform {
    /// UIKit `UIScrollView` physics (iOS 27.1 disassembly).
    Ios,
    /// AOSP Android 14 `ScrollView` / `OverScroller` / `EdgeEffect` stretch physics.
    Android,
}

impl Default for ScrollPlatform {
    fn default() -> Self {
        #[cfg(target_os = "android")]
        {
            Self::Android
        }
        #[cfg(not(target_os = "android"))]
        {
            Self::Ios
        }
    }
}

struct AndroidSplineTables {
    position: [f64; ANDROID_SPLINE_SAMPLES + 1],
    time: [f64; ANDROID_SPLINE_SAMPLES + 1],
}

static ANDROID_SPLINE_TABLES: LazyLock<AndroidSplineTables> = LazyLock::new(|| {
    let mut position = [0.0f64; ANDROID_SPLINE_SAMPLES + 1];
    let mut time = [0.0f64; ANDROID_SPLINE_SAMPLES + 1];
    let mut x_min = 0.0f64;
    let mut y_min = 0.0f64;
    for i in 0..ANDROID_SPLINE_SAMPLES {
        let alpha = i as f64 / ANDROID_SPLINE_SAMPLES as f64;

        let mut x_max = 1.0f64;
        let mut x = 0.0f64;
        let mut coef = 0.0f64;
        for _ in 0..64 {
            x = x_min + (x_max - x_min) * 0.5;
            coef = 3.0 * x * (1.0 - x);
            let tx = coef * ((1.0 - x) * ANDROID_SPLINE_P1 + x * ANDROID_SPLINE_P2) + x * x * x;
            if (tx - alpha).abs() < 1e-5 {
                break;
            }
            if tx > alpha {
                x_max = x;
            } else {
                x_min = x;
            }
        }
        position[i] = coef * ((1.0 - x) * ANDROID_SPLINE_START_TENSION + x) + x * x * x;

        let mut y_max = 1.0f64;
        let mut y = 0.0f64;
        let mut y_coef = 0.0f64;
        for _ in 0..64 {
            y = y_min + (y_max - y_min) * 0.5;
            y_coef = 3.0 * y * (1.0 - y);
            let dy = y_coef * ((1.0 - y) * ANDROID_SPLINE_START_TENSION + y) + y * y * y;
            if (dy - alpha).abs() < 1e-5 {
                break;
            }
            if dy > alpha {
                y_max = y;
            } else {
                y_min = y;
            }
        }
        time[i] = y_coef * ((1.0 - y) * ANDROID_SPLINE_P1 + y * ANDROID_SPLINE_P2) + y * y * y;
    }
    position[ANDROID_SPLINE_SAMPLES] = 1.0;
    time[ANDROID_SPLINE_SAMPLES] = 1.0;
    AndroidSplineTables { position, time }
});

/// AOSP `OverScroller.SplineOverScroller.getSplineDeceleration` in dp/s.
#[inline]
fn android_spline_deceleration(velocity_dp_s: f64) -> f64 {
    (ANDROID_SPLINE_INFLEXION * velocity_dp_s.abs()
        / (ANDROID_SCROLL_FRICTION * ANDROID_PHYSICAL_COEFF_DP))
        .ln()
}

/// AOSP `OverScroller.SplineOverScroller.getSplineFlingDistance` in dp (always non-negative).
#[inline]
pub fn android_spline_fling_distance(velocity_dp_s: f64) -> f64 {
    if !velocity_dp_s.is_finite() || velocity_dp_s.abs() <= 1e-6 {
        return 0.0;
    }
    let l = android_spline_deceleration(velocity_dp_s);
    let decel_minus_one = ANDROID_DECELERATION_RATE - 1.0;
    ANDROID_SCROLL_FRICTION
        * ANDROID_PHYSICAL_COEFF_DP
        * ((ANDROID_DECELERATION_RATE / decel_minus_one) * l).exp()
}

/// AOSP `OverScroller.SplineOverScroller.getSplineFlingDuration` in seconds.
#[inline]
pub fn android_spline_fling_duration_s(velocity_dp_s: f64) -> f64 {
    if !velocity_dp_s.is_finite() || velocity_dp_s.abs() <= 1e-6 {
        return 0.0;
    }
    let l = android_spline_deceleration(velocity_dp_s);
    let decel_minus_one = ANDROID_DECELERATION_RATE - 1.0;
    (l / decel_minus_one).exp()
}

/// AOSP `Scroller.ViscousFluidInterpolator.getInterpolation`.
#[inline]
pub fn android_viscous_fluid_curve(u: f64) -> f64 {
    fn raw(mut x: f64) -> f64 {
        x *= ANDROID_VISCOUS_FLUID_SCALE;
        if x < 1.0 {
            x - (1.0 - (-x).exp())
        } else {
            let start = 0.367_879_441_17_f64; // 1/e
            let tail = 1.0 - (1.0 - x).exp();
            start + tail * (1.0 - start)
        }
    }
    let clamped = u.clamp(0.0, 1.0);
    if clamped <= 0.0 {
        return 0.0;
    }
    if clamped >= 1.0 {
        return 1.0;
    }
    let norm = 1.0 / raw(1.0);
    let offset = 1.0 - norm * raw(1.0);
    let interpolated = norm * raw(clamped);
    if interpolated > 0.0 {
        (interpolated + offset).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// AOSP `EdgeEffect.dampStretchVector` (Android 12–15 `TYPE_STRETCH`).
#[inline]
pub fn android_damp_stretch_vector(normalized_vec: f64) -> f64 {
    let clamped = normalized_vec.clamp(-1.0, 1.0);
    if clamped == 0.0 {
        return 0.0;
    }
    let sign = if clamped > 0.0 { 1.0 } else { -1.0 };
    let overscroll = clamped.abs();
    let linear_intensity = ANDROID_EDGE_LINEAR_STRETCH * overscroll;
    let scalar = std::f64::consts::E / ANDROID_EDGE_EXP_DIST;
    let exp_intensity = ANDROID_EDGE_EXP_STRETCH * (1.0 - (-overscroll * scalar).exp());
    sign * (linear_intensity + exp_intensity)
}

#[inline]
fn kinetic_energy_to_velocity(work: f64) -> f64 {
    if work == 0.0 {
        0.0
    } else {
        work.signum() * (2.0 * work.abs()).sqrt()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct ImpulseSample {
    x: f64,
    y: f64,
    t_s: f64,
}

/// AOSP Android 14 `ImpulseVelocityTrackerStrategy` (work/kinetic-energy
/// velocity estimator over a 100 ms horizon with 40 ms stopped-pointer timeout).
///
/// Tracks cumulative scroll-offset deltas in dp and returns velocity in `dp/s`,
/// clamped to `±ANDROID_MAX_FLING_VELOCITY_DP_S` (`8000 dp/s`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImpulseVelocityTracker {
    samples: [ImpulseSample; ANDROID_VT_HISTORY_SIZE],
    /// Index of oldest valid sample in `samples`.
    start: usize,
    /// Number of valid samples (`0..=ANDROID_VT_HISTORY_SIZE`).
    len: usize,
    cur_x: f64,
    cur_y: f64,
    cur_t_s: f64,
    /// Accumulated stationary time from consecutive zero-delta pointer move events.
    event_idle_s: f64,
    /// Accumulated stationary time from idle advance frames without pointer events.
    frame_idle_s: f64,
}

impl Default for ImpulseVelocityTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl ImpulseVelocityTracker {
    pub fn new() -> Self {
        let mut tracker = Self {
            samples: [ImpulseSample::default(); ANDROID_VT_HISTORY_SIZE],
            start: 0,
            len: 0,
            cur_x: 0.0,
            cur_y: 0.0,
            cur_t_s: 0.0,
            event_idle_s: 0.0,
            frame_idle_s: 0.0,
        };
        tracker.push_sample(ImpulseSample::default());
        tracker
    }

    /// Reset to an initial `ACTION_DOWN` anchor at `(0, 0, t = 0)`.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Scale all stored positions by `(sx, sy)` when latching a scroller with a
    /// custom `drag_multiplier` or restricted axis set.
    pub fn scale(&mut self, sx: f64, sy: f64) {
        for s in &mut self.samples {
            s.x *= sx;
            s.y *= sy;
        }
        self.cur_x *= sx;
        self.cur_y *= sy;
    }

    fn push_sample(&mut self, sample: ImpulseSample) {
        if self.len < ANDROID_VT_HISTORY_SIZE {
            let slot = (self.start + self.len) % ANDROID_VT_HISTORY_SIZE;
            self.samples[slot] = sample;
            self.len += 1;
        } else {
            self.samples[self.start] = sample;
            self.start = (self.start + 1) % ANDROID_VT_HISTORY_SIZE;
        }
    }

    #[inline]
    fn sample_at(&self, logical_idx: usize) -> ImpulseSample {
        self.samples[(self.start + logical_idx) % ANDROID_VT_HISTORY_SIZE]
    }

    /// Record a pointer delta `(delta_x, delta_y)` in scroll-offset dp over `dt_s` seconds.
    pub fn record_sample(&mut self, delta_x: f64, delta_y: f64, dt_s: f64) {
        if !dt_s.is_finite() || dt_s < 0.0 {
            return;
        }
        if dt_s == 0.0 && delta_x.abs() <= 1e-9 && delta_y.abs() <= 1e-9 {
            return;
        }
        // Expire prior impulse history after >= 40 ms of accumulated inactivity so
        // tiny jitter after a hold cannot resurrect an earlier fling.
        let stop_cutoff = ANDROID_VT_ASSUME_STOPPED_S - 1e-6;
        let prev_idle = self.event_idle_s.max(self.frame_idle_s);
        let expired = dt_s >= stop_cutoff || prev_idle >= stop_cutoff;

        self.cur_x += delta_x;
        self.cur_y += delta_y;
        self.cur_t_s += dt_s;

        if expired {
            self.start = 0;
            self.len = 0;
        }
        self.push_sample(ImpulseSample {
            x: self.cur_x,
            y: self.cur_y,
            t_s: self.cur_t_s,
        });

        self.frame_idle_s = 0.0;
        if delta_x.abs() > 1e-6 || delta_y.abs() > 1e-6 {
            self.event_idle_s = 0.0;
        } else {
            self.event_idle_s += dt_s;
        }
    }

    /// Accumulate idle time during a frame where the finger stayed down without moving.
    pub fn record_idle_frame(&mut self, dt_s: f64) {
        if dt_s.is_finite() && dt_s > 0.0 {
            self.frame_idle_s += dt_s;
        }
    }

    fn axis_velocity(&self, extract: impl Fn(ImpulseSample) -> f64) -> f64 {
        if self.len < 2 {
            return 0.0;
        }
        let newest_idx = self.len - 1;
        let newest_t = self.sample_at(newest_idx).t_s;

        // Walk backward from newest within HORIZON, stopping at any gap > ASSUME_POINTER_STOPPED_TIME.
        let mut oldest_idx = newest_idx;
        while oldest_idx > 0 {
            let prev = self.sample_at(oldest_idx - 1);
            let curr = self.sample_at(oldest_idx);
            if newest_t - prev.t_s > ANDROID_VT_HORIZON_S {
                break;
            }
            if curr.t_s - prev.t_s > ANDROID_VT_ASSUME_STOPPED_S {
                break;
            }
            oldest_idx -= 1;
        }
        if oldest_idx >= newest_idx {
            return 0.0;
        }

        // Exact AOSP `ImpulseVelocityTrackerStrategy::getVelocity` kinetic energy integration.
        let mut work = 0.0_f64;
        let mut first = true;
        for i in oldest_idx..newest_idx {
            let s0 = self.sample_at(i);
            let s1 = self.sample_at(i + 1);
            let dt = s1.t_s - s0.t_s;
            if dt <= 0.0 {
                continue;
            }
            let vprev = kinetic_energy_to_velocity(work);
            let vcurr = (extract(s1) - extract(s0)) / dt;
            work += (vcurr - vprev) * vcurr.abs();
            if first {
                work *= 0.5;
                first = false;
            }
        }
        kinetic_energy_to_velocity(work).clamp(
            -ANDROID_MAX_FLING_VELOCITY_DP_S,
            ANDROID_MAX_FLING_VELOCITY_DP_S,
        )
    }

    /// Compute release velocity `(vx_dp_s, vy_dp_s)` clamped to `±8000 dp/s`,
    /// returning `(0, 0)` if the pointer was stationary for `>= 40 ms`.
    pub fn release_velocity(&self, extra_idle_dt_s: f64) -> (f64, f64) {
        let extra = if extra_idle_dt_s.is_finite() && extra_idle_dt_s > 0.0 {
            extra_idle_dt_s
        } else {
            0.0
        };
        let total_idle = (self.event_idle_s + extra).max(self.frame_idle_s);
        if total_idle >= ANDROID_VT_ASSUME_STOPPED_S - 1e-6 {
            return (0.0, 0.0);
        }
        (self.axis_velocity(|s| s.x), self.axis_velocity(|s| s.y))
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct AndroidSplineFling {
    active: bool,
    start: f64,
    last_pos: f64,
    final_pos: f64,
    spline_distance: f64,
    spline_duration_s: f64,
    duration_s: f64,
    elapsed_s: f64,
    curr_velocity_dp_s: f64,
    /// `-1` if clamped to `min`, `+1` if clamped to `max`, `0` if unclamped.
    hit_edge: i8,
}

impl AndroidSplineFling {
    fn abort(&mut self) {
        self.active = false;
        self.curr_velocity_dp_s = 0.0;
        self.hit_edge = 0;
    }

    fn adjust_duration(spline_duration_s: f64, start: f64, old_final: f64, new_final: f64) -> f64 {
        let old_distance = old_final - start;
        if old_distance.abs() <= 1e-9 {
            return 0.0;
        }
        let new_distance = new_final - start;
        let x = (new_distance / old_distance).abs().clamp(0.0, 1.0);
        let index = (ANDROID_SPLINE_SAMPLES as f64 * x) as usize;
        if index < ANDROID_SPLINE_SAMPLES {
            let x_inf = index as f64 / ANDROID_SPLINE_SAMPLES as f64;
            let x_sup = (index + 1) as f64 / ANDROID_SPLINE_SAMPLES as f64;
            let tables = &*ANDROID_SPLINE_TABLES;
            let t_inf = tables.time[index];
            let t_sup = tables.time[index + 1];
            let time_coef = t_inf + (x - x_inf) / (x_sup - x_inf) * (t_sup - t_inf);
            spline_duration_s * time_coef
        } else {
            spline_duration_s
        }
    }

    fn start(&mut self, start: f64, velocity_dp_s: f64, min: f64, max: f64) {
        self.abort();
        if !velocity_dp_s.is_finite() || velocity_dp_s.abs() <= ANDROID_MIN_FLING_VELOCITY_DP_S {
            return;
        }
        let spline_duration_s = android_spline_fling_duration_s(velocity_dp_s);
        let total_distance = android_spline_fling_distance(velocity_dp_s);
        if spline_duration_s <= 1e-6 || total_distance <= 1e-6 {
            return;
        }
        let spline_distance = total_distance * velocity_dp_s.signum();
        let unclamped_final = start + spline_distance;
        let (final_pos, duration_s, hit_edge) = if unclamped_final < min {
            (
                min,
                Self::adjust_duration(spline_duration_s, start, unclamped_final, min),
                -1,
            )
        } else if unclamped_final > max {
            (
                max,
                Self::adjust_duration(spline_duration_s, start, unclamped_final, max),
                1,
            )
        } else {
            (unclamped_final, spline_duration_s, 0)
        };

        self.active = true;
        self.start = start;
        self.last_pos = start;
        self.final_pos = final_pos;
        self.spline_distance = spline_distance;
        self.spline_duration_s = spline_duration_s;
        self.duration_s = duration_s;
        self.elapsed_s = 0.0;
        self.curr_velocity_dp_s = velocity_dp_s;
        self.hit_edge = hit_edge;
    }

    fn evaluate_at(&self, t_norm: f64) -> (f64, f64) {
        let t = t_norm.clamp(0.0, 1.0);
        let index = (ANDROID_SPLINE_SAMPLES as f64 * t) as usize;
        let (distance_coef, velocity_coef) = if index < ANDROID_SPLINE_SAMPLES {
            let t_inf = index as f64 / ANDROID_SPLINE_SAMPLES as f64;
            let t_sup = (index + 1) as f64 / ANDROID_SPLINE_SAMPLES as f64;
            let tables = &*ANDROID_SPLINE_TABLES;
            let d_inf = tables.position[index];
            let d_sup = tables.position[index + 1];
            let vel_coef = (d_sup - d_inf) / (t_sup - t_inf);
            let dist_coef = d_inf + (t - t_inf) * vel_coef;
            (dist_coef, vel_coef)
        } else {
            (1.0, 0.0)
        };
        let distance = distance_coef * self.spline_distance;
        let curr_vel = if self.spline_duration_s > 1e-9 {
            velocity_coef * self.spline_distance / self.spline_duration_s
        } else {
            0.0
        };
        (self.start + distance, curr_vel)
    }

    /// Advance by `dt_s`, returning `(delta, curr_velocity_dp_s, Option<(edge_sign, impact_speed_dp_s)>)`.
    fn step(&mut self, dt_s: f64, min: f64, max: f64) -> (f64, f64, Option<(i8, f64)>) {
        if !self.active {
            return (0.0, 0.0, None);
        }
        let prev = self.last_pos;
        self.elapsed_s += dt_s.max(0.0);
        if self.elapsed_s >= self.duration_s || self.spline_duration_s <= 1e-9 {
            let impact = if self.hit_edge != 0 && self.spline_duration_s > 1e-9 {
                let t_hit = (self.duration_s / self.spline_duration_s).clamp(0.0, 1.0);
                let (_, v_hit) = self.evaluate_at(t_hit);
                let speed = v_hit.abs();
                if speed > 1.0 {
                    Some((self.hit_edge, speed))
                } else {
                    None
                }
            } else {
                None
            };
            let pos = self.final_pos.clamp(min, max);
            self.last_pos = pos;
            self.active = false;
            self.curr_velocity_dp_s = 0.0;
            self.hit_edge = 0;
            return (pos - prev, 0.0, impact);
        }

        let t = (self.elapsed_s / self.spline_duration_s).clamp(0.0, 1.0);
        let (pos, vel) = self.evaluate_at(t);
        let clamped = pos.clamp(min, max);
        self.last_pos = clamped;
        self.curr_velocity_dp_s = vel;
        (clamped - prev, vel, None)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum AndroidEdgeState {
    #[default]
    Idle,
    Pull,
    Recede,
}

/// AOSP Android 12–15 `EdgeEffect` (`TYPE_STRETCH`) spring state for one edge.
#[derive(Clone, Copy, Debug, Default)]
struct AndroidEdgeEffect {
    state: AndroidEdgeState,
    /// Normalized pull/stretch distance in `0.0..=1.0`.
    distance: f64,
    /// Spring velocity in physical pixels/second.
    velocity_px_s: f64,
}

impl AndroidEdgeEffect {
    fn reset(&mut self) {
        self.state = AndroidEdgeState::Idle;
        self.distance = 0.0;
        self.velocity_px_s = 0.0;
    }

    #[inline]
    fn is_finished(&self) -> bool {
        self.state == AndroidEdgeState::Idle
    }

    /// AOSP `EdgeEffect.onPullDistance(deltaDistance)` — returns consumed delta.
    fn on_pull_distance(&mut self, delta_distance: f64) -> f64 {
        let final_distance = (self.distance + delta_distance).max(0.0);
        let delta = final_distance - self.distance;
        if delta == 0.0 && self.distance == 0.0 {
            return 0.0;
        }
        let next = final_distance.min(1.0);
        self.distance = next;
        self.velocity_px_s = 0.0;
        self.state = if self.distance <= 0.0 {
            AndroidEdgeState::Idle
        } else {
            AndroidEdgeState::Pull
        };
        delta
    }

    /// AOSP `EdgeEffect.onRelease()`.
    fn on_release(&mut self) {
        if self.state != AndroidEdgeState::Pull {
            return;
        }
        self.velocity_px_s = 0.0;
        if self.distance <= 0.0 {
            self.distance = 0.0;
            self.state = AndroidEdgeState::Idle;
        } else {
            self.state = AndroidEdgeState::Recede;
        }
    }

    /// AOSP `EdgeEffect.onAbsorb(velocity)` (velocity in dp/s, converted to px/s via `pixel_scale`).
    fn on_absorb(&mut self, velocity_dp_s: f64, pixel_scale: f64) {
        let scale = if pixel_scale.is_finite() && pixel_scale > 0.0 {
            pixel_scale
        } else {
            1.0
        };
        self.state = AndroidEdgeState::Recede;
        self.velocity_px_s = velocity_dp_s * scale * ANDROID_EDGE_ON_ABSORB_VEL_ADJ;
    }

    /// Hold an active receding stretch on `ACTION_DOWN` so touch catches it cleanly.
    fn on_catch(&mut self) {
        if self.state == AndroidEdgeState::Recede && self.distance > 0.0 {
            self.velocity_px_s = 0.0;
            self.state = AndroidEdgeState::Pull;
        }
    }

    /// Step the underdamped stretch spring (`EdgeEffect.updateSpring`).
    /// Returns `true` while the animation is still active.
    fn step(&mut self, dt_s: f64, extent_dp: f64, pixel_scale: f64) -> bool {
        if self.state != AndroidEdgeState::Recede {
            return false;
        }
        if !extent_dp.is_finite() || extent_dp <= 1e-3 {
            self.reset();
            return false;
        }
        if !dt_s.is_finite() || dt_s <= 0.0 {
            return true;
        }
        let scale = if pixel_scale.is_finite() && pixel_scale > 0.0 {
            pixel_scale
        } else {
            1.0
        };
        let height_px = extent_dp * scale;

        if self.velocity_px_s.abs() <= ANDROID_EDGE_LINEAR_VEL_TAKEOVER_PX_S
            && (self.distance * height_px).abs() < ANDROID_EDGE_LINEAR_DIST_TAKEOVER_PX
            && self.velocity_px_s != 0.0
            && self.distance != 0.0
            && self.velocity_px_s.signum() == -self.distance.signum()
        {
            self.velocity_px_s =
                self.velocity_px_s.signum() * ANDROID_EDGE_LINEAR_VEL_TAKEOVER_PX_S;
            let target_distance = self.distance + (self.velocity_px_s * dt_s / height_px);
            if target_distance <= 0.0 || target_distance.signum() != self.distance.signum() {
                self.reset();
                return false;
            }
            self.distance = target_distance;
            return true;
        }

        let w0 = ANDROID_EDGE_NATURAL_FREQ;
        let zeta = ANDROID_EDGE_DAMPING_RATIO;
        let damped_freq = w0 * (1.0 - zeta * zeta).sqrt();

        let cos_coeff = self.distance * height_px;
        let sin_coeff = (zeta * w0 * cos_coeff + self.velocity_px_s) / damped_freq;
        let exp_term = (-zeta * w0 * dt_s).exp();
        let (sin_wd, cos_wd) = (damped_freq * dt_s).sin_cos();

        let dist_px = exp_term * (cos_coeff * cos_wd + sin_coeff * sin_wd);
        let vel_px = dist_px * (-w0 * zeta)
            + exp_term * (-damped_freq * cos_coeff * sin_wd + damped_freq * sin_coeff * cos_wd);

        self.distance = dist_px / height_px;
        self.velocity_px_s = vel_px;

        if self.distance > 1.0 {
            self.distance = 1.0;
            self.velocity_px_s = 0.0;
        }

        let disp_px = self.distance * height_px;
        if disp_px < 0.0
            || (self.velocity_px_s.abs() < ANDROID_EDGE_VEL_THRESHOLD
                && disp_px < ANDROID_EDGE_VAL_THRESHOLD)
        {
            self.reset();
            return false;
        }
        true
    }
}

/// Build an edge-anchored stretch `Mat2D` for a scroll container viewport `(vw, vh)`
/// given Android stretch vectors `(vec_x, vec_y)`.
/// Positive `vec` stretches from the start edge (`0`); negative `vec` stretches
/// from the end edge (`vw` / `vh`). Returns `None` when no stretch is active.
fn android_stretch_matrix(vec_x: f64, vec_y: f64, vw: f32, vh: f32) -> Option<Mat2D> {
    let active_x = vec_x.abs() > 1e-6 && vw > 0.0;
    let active_y = vec_y.abs() > 1e-6 && vh > 0.0;
    if !active_x && !active_y {
        return None;
    }
    let (sx, tx) = if active_x {
        let s = (1.0 + vec_x.abs()) as f32;
        let t = if vec_x < 0.0 { vw * (1.0 - s) } else { 0.0 };
        (s, t)
    } else {
        (1.0, 0.0)
    };
    let (sy, ty) = if active_y {
        let s = (1.0 + vec_y.abs()) as f32;
        let t = if vec_y < 0.0 { vh * (1.0 - s) } else { 0.0 };
        (s, t)
    } else {
        (1.0, 0.0)
    };
    Some(Mat2D::new(sx, 0.0, 0.0, sy, tx, ty))
}

/// Consume a fling delta out of an active opposite-side stretch (`ScrollView.consumeFlingInStretch`).
fn consume_android_fling_in_stretch(
    unconsumed: f64,
    extent_dp: f64,
    edge_start: &mut AndroidEdgeEffect,
    edge_end: &mut AndroidEdgeEffect,
) -> f64 {
    if extent_dp <= 1e-3 {
        return unconsumed;
    }
    if unconsumed > 0.0 && edge_start.distance > 0.0 {
        let delta_dist = -unconsumed * ANDROID_FLING_DESTRETCH_FACTOR / extent_dp;
        let consumed =
            -extent_dp / ANDROID_FLING_DESTRETCH_FACTOR * edge_start.on_pull_distance(delta_dist);
        if (consumed - unconsumed).abs() > 1e-6 {
            edge_start.reset();
        }
        return unconsumed - consumed;
    }
    if unconsumed < 0.0 && edge_end.distance > 0.0 {
        let delta_dist = unconsumed * ANDROID_FLING_DESTRETCH_FACTOR / extent_dp;
        let consumed =
            extent_dp / ANDROID_FLING_DESTRETCH_FACTOR * edge_end.on_pull_distance(delta_dist);
        if (consumed - unconsumed).abs() > 1e-6 {
            edge_end.reset();
        }
        return unconsumed - consumed;
    }
    unconsumed
}

// ---------------------------------------------------------------------------
// Pure UIKit physics helpers
// ---------------------------------------------------------------------------

/// Pixel-aligned rounding: `(v * scale).round() / scale`.
/// Matches UIKit's `floor(v) + round(frac(v) * scale) / scale` identically for
/// integer display scales (`1x`, `2x`, `3x`) and remains strictly monotonic at
/// fractional Android densities (e.g. `2.625x`, `2.75x`).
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
        (v * scale).round() / scale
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
    // Cap at 0.85 * d so catching a fast momentum bounce past the viewport extent
    // never reconstructs an effectively infinite virtual raw offset.
    let clamped = shown.min(d * 0.85);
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

    event_idle_s: f64,
    frame_idle_s: f64,
}

impl VelocityEstimator {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Scale all stored velocities by `(sx, sy)` when latching a scroller with a
    /// custom `drag_multiplier` or restricted axis set.
    pub fn scale(&mut self, sx: f64, sy: f64) {
        self.prev_sample_vx *= sx;
        self.prev_sample_vy *= sy;
        self.curr_sample_vx *= sx;
        self.curr_sample_vy *= sy;
        self.prev_update_vx *= sx;
        self.prev_update_vy *= sy;
        self.curr_update_vx *= sx;
        self.curr_update_vy *= sy;
    }

    fn clear_velocity_history(&mut self) {
        self.prev_sample_vx = 0.0;
        self.prev_sample_vy = 0.0;
        self.prev_sample_dt = 0.0;
        self.curr_sample_vx = 0.0;
        self.curr_sample_vy = 0.0;
        self.curr_sample_dt = 0.0;
        self.has_sample = false;
        self.prev_update_vx = 0.0;
        self.prev_update_vy = 0.0;
        self.curr_update_vx = 0.0;
        self.curr_update_vy = 0.0;
    }

    /// Record a raw pan recognizer movement sample (in scroll-offset delta points)
    /// without advancing the scroll-view update blend (used while a touch moves
    /// before crossing the 10 pt slop threshold).
    pub fn record_pan_sample(&mut self, delta_x: f64, delta_y: f64, dt_s: f64) -> (f64, f64) {
        if !dt_s.is_finite() || dt_s <= 0.0 {
            return self.current_pan_velocity_ms();
        }
        // Expire stale velocity history after a stationary hold >= 100 ms so a tiny
        // micro-jitter right before lift cannot blend with an earlier fast drag.
        let prev_idle = self.event_idle_s.max(self.frame_idle_s);
        if dt_s >= IOS_HOLD_STILL_ZERO_VELOCITY_S || prev_idle >= IOS_HOLD_STILL_ZERO_VELOCITY_S {
            self.clear_velocity_history();
            self.event_idle_s = 0.0;
            self.frame_idle_s = 0.0;
            if dt_s >= IOS_HOLD_STILL_ZERO_VELOCITY_S {
                return (0.0, 0.0);
            }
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
        self.frame_idle_s = 0.0;
        if delta_x.abs() > 1e-6 || delta_y.abs() > 1e-6 {
            self.event_idle_s = 0.0;
        } else {
            self.event_idle_s += dt_s;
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
            self.frame_idle_s += dt_s;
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
        let total_idle = (self.event_idle_s + extra).max(self.frame_idle_s);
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

    /// Compute lift-blended release velocity `(vx_ms, vy_ms)` without the
    /// `250 pt/s` coasting floor, used to seed analytical snap IVP springs
    /// with continuous finger velocity on lift (zero velocity kink).
    pub fn raw_release_velocity_ms(&self, extra_idle_dt_s: f64) -> (f64, f64) {
        let extra = if extra_idle_dt_s.is_finite() && extra_idle_dt_s > 0.0 {
            extra_idle_dt_s
        } else {
            0.0
        };
        let total_idle = (self.event_idle_s + extra).max(self.frame_idle_s);
        if total_idle >= IOS_HOLD_STILL_ZERO_VELOCITY_S || !self.has_sample {
            return (0.0, 0.0);
        }
        let pan_v = self.current_pan_velocity_ms();
        if pan_v.0 == 0.0 && pan_v.1 == 0.0 {
            return (0.0, 0.0);
        }
        let mut vx = self.curr_update_vx;
        let mut vy = self.curr_update_vy;
        let pvx = self.prev_update_vx;
        let pvy = self.prev_update_vy;
        if pvx != 0.0 || pvy != 0.0 {
            vx = IOS_LIFT_BLEND_PREV * pvx + IOS_LIFT_BLEND_CURR * vx;
            vy = IOS_LIFT_BLEND_PREV * pvy + IOS_LIFT_BLEND_CURR * vy;
        }
        (vx, vy)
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

/// Snap behavior configured on a `ScrollConstraint` (`PROP_SCROLL_SNAP_MODE`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum ScrollSnapMode {
    #[default]
    None = 0,
    /// Full-viewport paging stops (`0, W, 2W, ...`) capped to `±1` page per flick.
    Page = 1,
    /// Snap stops computed from item child rects (supporting single-container descent).
    Item = 2,
}

impl ScrollSnapMode {
    #[inline]
    pub fn from_u32(v: u32) -> Self {
        match v {
            1 => Self::Page,
            2 => Self::Item,
            _ => Self::None,
        }
    }
}

/// Stop alignment for snapped `ScrollConstraint` (`PROP_SCROLL_SNAP_ALIGN`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum ScrollSnapAlign {
    #[default]
    Start = 0,
    Center = 1,
}

impl ScrollSnapAlign {
    #[inline]
    pub fn from_u32(v: u32) -> Self {
        match v {
            1 => Self::Center,
            _ => Self::Start,
        }
    }
}

/// Committed snap index change reported by `ScrollTable` / `Scene::step` when a
/// snapped `ScrollConstraint` settles onto a different 0-based page or item stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollSnapReport {
    pub node: NodeIdx,
    /// Object identity captured when the snap committed, before any same-step
    /// driver rounds can drop `node`.
    pub object: Option<ObjectRef>,
    /// 0-based committed page or item index.
    pub index: u32,
}

/// Analytical IVP damped-spring settle state for one snapped scroll axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapSpring {
    pub target: f64,
    pub x0: f64,
    pub v0: f64,
    pub omega0: f64,
    pub zeta: f64,
    pub elapsed: f64,
    pub rest_time: f64,
}

impl SnapSpring {
    /// Start an analytical critically-damped IVP spring from `current` to `target`
    /// seeded with release velocity `v0_pts_s` (in points/second). Returns `None`
    /// when already settled within tolerance.
    pub fn new(current: f64, target: f64, v0_pts_s: f64, is_item_mode: bool) -> Option<Self> {
        let x0 = current - target;
        let v0 = if v0_pts_s.is_finite() { v0_pts_s } else { 0.0 };
        if x0.abs() <= 0.25 && v0.abs() <= 5.0 {
            return None;
        }
        let zeta = SNAP_SPRING_ZETA;
        // For long multi-item coasts moving toward the target (`x0 * v0 < 0`),
        // cap `omega0` at `2*zeta*|v0|/|x0|` so initial acceleration `a(0) <= 0`
        // (smooth monotonic deceleration without an artificial speed-up spike).
        let omega0 = if is_item_mode && x0 * v0 < 0.0 && v0.abs() > 250.0 && x0.abs() > 1.0 {
            (2.0 * zeta * v0.abs() / x0.abs()).clamp(4.0, SNAP_SPRING_OMEGA0)
        } else {
            SNAP_SPRING_OMEGA0
        };
        let rest_time = crate::motion::spring_ivp_rest_time(omega0, zeta, x0, v0).max(0.0);
        Some(Self {
            target,
            x0,
            v0,
            omega0,
            zeta,
            elapsed: 0.0,
            rest_time,
        })
    }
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

/// Drag behavior mode for `DragSource` (type 60007).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum DragMode {
    /// Default tug mode: 1:1 up to threshold, `0.2x` rubber-band past threshold,
    /// springs back to rest on lift.
    #[default]
    Tug = 0,
    /// Card-throw mode: 1:1 unbounded finger tracking with gentle cross-axis
    /// freedom and velocity-continued fly-off on commit.
    Throw = 1,
}

impl DragMode {
    #[inline]
    pub fn from_u32(v: u32) -> Self {
        match v {
            1 => Self::Throw,
            _ => Self::Tug,
        }
    }
}

/// Presented displacement for raw finger delta `delta` along a `DragSource` axis:
/// 1:1 up to 64 points, then 0.2x past 64 points.
#[inline]
pub fn held_displacement(delta: f32) -> f32 {
    held_displacement_with_threshold(delta, SWIPE_THRESHOLD_POINTS)
}

/// Presented displacement for raw finger delta `delta` with custom resistance
/// knee `threshold`: 1:1 up to `threshold`, then `0.2x` past `threshold`.
#[inline]
pub fn held_displacement_with_threshold(delta: f32, threshold: f32) -> f32 {
    rubberband_displacement(0.0, delta, threshold, SWIPE_PAST_RESISTANCE)
}

/// Invert [`held_displacement_with_threshold`] so catching a moving element
/// mid-spring-back continues smoothly from its live presented displacement
/// without jumping, even past `threshold`.
#[inline]
pub fn invert_held_displacement_with_threshold(presented: f32, threshold: f32) -> f32 {
    let k = threshold.max(0.0);
    let mag = presented.abs();
    if mag <= k {
        presented
    } else {
        presented.signum() * (k + (mag - k) / SWIPE_PAST_RESISTANCE)
    }
}

/// Inverse-resistance rubberband displacement when re-catching a moving element
/// from `base` and dragging by `delta` with threshold `knee` and slope `resistance`.
///
/// If `|base| > knee`, inverts the resistance curve first so catching a bouncing
/// sheet/card past the knee produces zero visual jump.
#[inline]
pub fn rubberband_displacement(base: f32, delta: f32, knee: f32, resistance: f32) -> f32 {
    let k = knee.max(0.0);
    let r = resistance.clamp(1e-4, 1.0);
    let raw_base = if base.abs() <= k {
        base
    } else {
        base.signum() * (k + (base.abs() - k) / r)
    };
    let raw = raw_base + delta;
    let mag = raw.abs();
    if mag <= k {
        raw
    } else {
        raw.signum() * (k + r * (mag - k))
    }
}

/// Convenience inverse-resistance swipe displacement using `SWIPE_THRESHOLD_POINTS`
/// (`64pt`) and `SWIPE_PAST_RESISTANCE` (`0.2`).
#[inline]
pub fn swipe_displacement(base: f32, delta: f32) -> f32 {
    rubberband_displacement(base, delta, SWIPE_THRESHOLD_POINTS, SWIPE_PAST_RESISTANCE)
}

/// Interactive route presentation drag mode registered on a route root box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum TransitionDragMode {
    #[default]
    None = 0,
    /// Full-width horizontal swipe back (iOS 26 style), yielding to inner horizontal scrollers with room.
    ContentLeft = 1,
    /// Leading-edge-only horizontal swipe back, overriding inner horizontal scrollers.
    EdgeLeft = 2,
    /// Downward drag-to-dismiss, yielding to vertical scrollers until at top (`offset_y <= 0`).
    Down = 3,
}

impl TransitionDragMode {
    #[inline]
    pub fn decode_property(raw: u32) -> (Self, bool) {
        let rtl = (raw & 0x100) != 0;
        let mode = match raw & 0xFF {
            1 => Self::ContentLeft,
            2 => Self::EdgeLeft,
            3 => Self::Down,
            _ => Self::None,
        };
        (mode, rtl)
    }
}

/// Configuration for an engine-owned interactive presentation drag constraint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransitionDragConfig {
    pub mode: TransitionDragMode,
    /// Travel distance in points corresponding to `1.0` full presentation scrub (0 = auto from viewport).
    pub travel: f32,
    pub rtl: bool,
}

impl Default for TransitionDragConfig {
    fn default() -> Self {
        Self {
            mode: TransitionDragMode::None,
            travel: 0.0,
            rtl: false,
        }
    }
}

/// Lifecycle phase of an engine-claimed interactive presentation drag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum PresentationDragPhase {
    Begin = 0,
    Scrub = 1,
    Release = 2,
    Cancel = 3,
}

/// Interactive presentation drag report emitted by `InputTable` / `EnginePlayer::step`.
///
/// `progress` is in presentation convention: `1.0` = top route fully presented,
/// `0.0` = top route fully dismissed/away (may rubberband slightly outside `[0.0, 1.0]`).
/// `velocity` is in progress units per second (negative = moving toward dismiss `0.0`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PresentationDragReport {
    pub node: NodeIdx,
    /// Object identity captured when the presentation drag emitted, before any
    /// same-step driver rounds can drop `node`.
    pub object: Option<ObjectRef>,
    pub phase: PresentationDragPhase,
    pub progress: f32,
    pub velocity: f32,
    pub commit: bool,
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
    authored_direction: ScrollDirection,
    pub offset_x: f32,
    pub offset_y: f32,
    pub velocity_x: f32,
    pub velocity_y: f32,
    pub content_width: f32,
    pub content_height: f32,
    /// Temporary bottom scroll inset added while a soft keyboard overlaps this
    /// vertical scroll viewport (matches iOS `UIScrollView` / Android `imeNestedScroll`
    /// without altering any child layout sizes).
    pub keyboard_bottom_inset: f32,
    /// When `true`, `keyboard_bottom_inset` is being held only while the dismiss
    /// return reveal animates back to the un-inset `max_scroll_y`, and is cleared
    /// once that reveal settles.
    pending_clear_keyboard_inset: bool,
    /// `true` iff `self.reveal` was started by automatic keyboard avoidance
    /// (opening scroll-into-view or dismiss return), so keyboard avoidance never
    /// cancels user/script-initiated scroll reveal animations.
    keyboard_reveal_active: bool,
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub interactive: bool,
    pub wheel_interactive: bool,
    authored_interactive: bool,
    authored_wheel_interactive: bool,
    follows_viewport_overflow: bool,
    pub snap: bool,
    pub snap_mode: ScrollSnapMode,
    pub snap_align: ScrollSnapAlign,
    pub physics: ScrollPhysicsKind,
    pub snap_target_x: Option<f32>,
    pub snap_target_y: Option<f32>,
    pub snap_spring_x: Option<SnapSpring>,
    pub snap_spring_y: Option<SnapSpring>,
    /// Last 0-based snap index reported to Primer (or applied programmatically),
    /// used to distinguish Primer echoes from genuine programmatic navigation.
    pub reported_snap_index: Option<u32>,
    /// Last 0-based snap index written by Primer via `PROP_SCROLL_TARGET_INDEX`.
    authored_snap_index: Option<u32>,
    /// Pending programmatic `index=` target awaiting layout/animation.
    pending_programmatic_index: Option<u32>,
    /// Pending programmatic `scroll-to=` offset awaiting layout/animation.
    pending_scroll_to: Option<f32>,
    /// Last `scroll-to=` offset written by Primer (prevents redundant re-trigger).
    last_authored_scroll_to: Option<f32>,
    /// `true` once the first non-zero layout pass has settled for this scroller.
    initial_layout_settled: bool,
    /// Monotonic counter bumped on each committed snap report or programmatic index sync.
    pub snap_write_generation: u64,
    /// Set on pointer cancel so a snapped scroller never strands halfway between stops.
    pub(crate) pending_snap_after_cancel: bool,
    /// Remaining idle debounce window (seconds) after a wheel/trackpad scroll on a snapped scroller.
    wheel_snap_idle_s: Option<f32>,
    last_release_vel_x_pts_s: f64,
    last_release_vel_y_pts_s: f64,
    pub reveal: Option<RevealAnim>,
    pub threshold: f32,
    pub drag_multiplier: f32,
    pub active_drag: bool,
    /// `true` while a touch is held down on this scroller (including before slop is crossed),
    /// so catching a bouncing iOS scroller holds its overscroll under the finger instead of
    /// snapping back to bounds on the next advance.
    pub touch_holding: bool,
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

    // Internal AOSP Android-34 physics state
    impulse_tracker: ImpulseVelocityTracker,
    android_fling_x: AndroidSplineFling,
    android_fling_y: AndroidSplineFling,
    pending_android_vel_x: Option<f64>,
    pending_android_vel_y: Option<f64>,
    edge_left: AndroidEdgeEffect,
    edge_right: AndroidEdgeEffect,
    edge_top: AndroidEdgeEffect,
    edge_bottom: AndroidEdgeEffect,
}

impl ScrollEntry {
    fn new(node: NodeIdx, owner_box: BoxId, owner_node: NodeIdx) -> Self {
        Self {
            alive: true,
            node,
            owner_box,
            owner_node,
            direction: ScrollDirection::Vertical,
            authored_direction: ScrollDirection::Vertical,
            offset_x: 0.0,
            offset_y: 0.0,
            velocity_x: 0.0,
            velocity_y: 0.0,
            content_width: 0.0,
            content_height: 0.0,
            keyboard_bottom_inset: 0.0,
            pending_clear_keyboard_inset: false,
            keyboard_reveal_active: false,
            viewport_width: 0.0,
            viewport_height: 0.0,
            interactive: true,
            wheel_interactive: true,
            authored_interactive: true,
            authored_wheel_interactive: true,
            follows_viewport_overflow: false,
            snap: false,
            snap_mode: ScrollSnapMode::None,
            snap_align: ScrollSnapAlign::Start,
            physics: ScrollPhysicsKind::Clamped,
            snap_target_x: None,
            snap_target_y: None,
            snap_spring_x: None,
            snap_spring_y: None,
            reported_snap_index: None,
            authored_snap_index: None,
            pending_programmatic_index: None,
            pending_scroll_to: None,
            last_authored_scroll_to: None,
            initial_layout_settled: false,
            snap_write_generation: 0,
            pending_snap_after_cancel: false,
            wheel_snap_idle_s: None,
            last_release_vel_x_pts_s: 0.0,
            last_release_vel_y_pts_s: 0.0,
            reveal: None,
            threshold: 10.0,
            drag_multiplier: 1.0,
            active_drag: false,
            touch_holding: false,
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
            impulse_tracker: ImpulseVelocityTracker::new(),
            android_fling_x: AndroidSplineFling::default(),
            android_fling_y: AndroidSplineFling::default(),
            pending_android_vel_x: None,
            pending_android_vel_y: None,
            edge_left: AndroidEdgeEffect::default(),
            edge_right: AndroidEdgeEffect::default(),
            edge_top: AndroidEdgeEffect::default(),
            edge_bottom: AndroidEdgeEffect::default(),
        }
    }

    #[inline]
    pub fn max_scroll_x(&self) -> f32 {
        (self.content_width - self.viewport_width).max(0.0)
    }

    #[inline]
    pub fn max_scroll_y(&self) -> f32 {
        (self.content_height + self.keyboard_bottom_inset - self.viewport_height).max(0.0)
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

    /// Platform-effective touch slop threshold in logical points/dp.
    /// Primer's compiler writes `10.0` as the default `ScrollConstraint` threshold;
    /// on Android, that default resolves to AOSP's `8.0 dp` `ViewConfiguration.TOUCH_SLOP`,
    /// while explicit non-default thresholds remain honored.
    #[inline]
    pub fn effective_threshold(&self, platform: ScrollPlatform) -> f32 {
        if platform == ScrollPlatform::Android
            && (self.threshold - DEFAULT_SCROLL_THRESHOLD).abs() < 1e-4
        {
            ANDROID_TOUCH_SLOP_DP
        } else {
            self.threshold
        }
    }

    /// Current Android `EdgeEffect` damped stretch vector `(vec_x, vec_y)`.
    /// Positive values stretch from the start edge (`left`/`top`); negative values
    /// stretch from the end edge (`right`/`bottom`).
    #[inline]
    pub fn android_stretch_vector(&self) -> (f32, f32) {
        let vx = android_damp_stretch_vector(self.edge_left.distance)
            - android_damp_stretch_vector(self.edge_right.distance);
        let vy = android_damp_stretch_vector(self.edge_top.distance)
            - android_damp_stretch_vector(self.edge_bottom.distance);
        (vx as f32, vy as f32)
    }

    /// Normalized Android `EdgeEffect` pull distances `(left, right, top, bottom)` in `0.0..=1.0`.
    #[inline]
    pub fn android_edge_distances(&self) -> (f32, f32, f32, f32) {
        (
            self.edge_left.distance as f32,
            self.edge_right.distance as f32,
            self.edge_top.distance as f32,
            self.edge_bottom.distance as f32,
        )
    }

    /// Whether any Android `EdgeEffect` stretch is currently active (pulling or receding).
    #[inline]
    pub fn has_active_android_edge(&self) -> bool {
        !self.edge_left.is_finished()
            || !self.edge_right.is_finished()
            || !self.edge_top.is_finished()
            || !self.edge_bottom.is_finished()
    }

    fn reset_android_state(&mut self) {
        self.android_fling_x.abort();
        self.android_fling_y.abort();
        self.pending_android_vel_x = None;
        self.pending_android_vel_y = None;
        self.edge_left.reset();
        self.edge_right.reset();
        self.edge_top.reset();
        self.edge_bottom.reset();
    }

    /// Recompute `is_decelerating` from both axes so modifying one axis does not
    /// stall active motion on the perpendicular axis.
    fn recompute_decelerating(&mut self, platform: ScrollPlatform) {
        if platform == ScrollPlatform::Android {
            let x_active = self.direction.allows_x()
                && (self.android_fling_x.active || self.pending_android_vel_x.is_some());
            let y_active = self.direction.allows_y()
                && (self.android_fling_y.active || self.pending_android_vel_y.is_some());
            self.is_decelerating = x_active || y_active;
        } else {
            let vx = if self.direction.allows_x() {
                self.vel_ms_x
            } else {
                0.0
            };
            let vy = if self.direction.allows_y() {
                self.vel_ms_y
            } else {
                0.0
            };
            let max_x = f64::from(self.max_scroll_x());
            let max_y = f64::from(self.max_scroll_y());
            let outside = self.is_elastic()
                && (self.precise_offset_x < 0.0
                    || self.precise_offset_x > max_x
                    || self.precise_offset_y < 0.0
                    || self.precise_offset_y > max_y);
            self.is_decelerating =
                outside || (vx * vx + vy * vy >= IOS_DECEL_STOP_SPEED_PT_PER_MS_SQ);
        }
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

    /// Whether this scroller currently has any autonomous motion in flight
    /// (inertia, bounce-back, Android edge stretch, animated reveal, or child snap)
    /// that a touch down catches.
    #[inline]
    pub fn is_snapping_enabled(&self) -> bool {
        self.snap || self.snap_mode != ScrollSnapMode::None
    }

    #[inline]
    pub fn effective_snap_mode(&self) -> ScrollSnapMode {
        if self.snap_mode != ScrollSnapMode::None {
            self.snap_mode
        } else if self.snap {
            ScrollSnapMode::Item
        } else {
            ScrollSnapMode::None
        }
    }

    #[inline]
    pub fn is_moving(&self) -> bool {
        self.is_decelerating
            || self.reveal.is_some()
            || self.snap_target_x.is_some()
            || self.snap_target_y.is_some()
            || self.snap_spring_x.is_some()
            || self.snap_spring_y.is_some()
            || self.pending_snap_after_cancel
            || self.wheel_snap_idle_s.is_some()
            || self.has_active_android_edge()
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

    #[inline]
    fn clear_reveal(&mut self) {
        self.reveal = None;
        self.keyboard_reveal_active = false;
        if self.pending_clear_keyboard_inset {
            self.keyboard_bottom_inset = 0.0;
            self.pending_clear_keyboard_inset = false;
        }
    }

    #[inline]
    pub fn clear_snap(&mut self) {
        self.snap_target_x = None;
        self.snap_target_y = None;
        self.snap_spring_x = None;
        self.snap_spring_y = None;
        self.pending_snap_after_cancel = false;
        self.wheel_snap_idle_s = None;
    }

    #[inline]
    pub fn clear_snap_x(&mut self) {
        self.snap_target_x = None;
        self.snap_spring_x = None;
        self.pending_snap_after_cancel = false;
        self.wheel_snap_idle_s = None;
    }

    #[inline]
    pub fn clear_snap_y(&mut self) {
        self.snap_target_y = None;
        self.snap_spring_y = None;
        self.pending_snap_after_cancel = false;
        self.wheel_snap_idle_s = None;
    }

    /// Stop active inertia/reveal on touch down so the user catches a coasting scroll.
    pub fn stop_motion_on_touch_down(&mut self) {
        self.vel_ms_x = 0.0;
        self.vel_ms_y = 0.0;
        self.sync_public_velocity();
        self.is_decelerating = false;
        self.android_fling_x.abort();
        self.android_fling_y.abort();
        self.pending_android_vel_x = None;
        self.pending_android_vel_y = None;
        self.clear_snap();
        self.last_release_vel_x_pts_s = 0.0;
        self.last_release_vel_y_pts_s = 0.0;
        self.clear_reveal();
        self.edge_left.on_catch();
        self.edge_right.on_catch();
        self.edge_top.on_catch();
        self.edge_bottom.on_catch();
    }

    /// Resume elastic bounce-back (iOS) or release held edge stretch (Android)
    /// if a touch caught an overscrolled view and lifted without dragging.
    pub fn resume_bounce_if_overscrolled(&mut self) {
        self.edge_left.on_release();
        self.edge_right.on_release();
        self.edge_top.on_release();
        self.edge_bottom.on_release();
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
        self.begin_drag_for_platform(
            ScrollPlatform::Ios,
            clock_s,
            pixel_scale,
            seeded_estimator,
            ImpulseVelocityTracker::new(),
        );
    }

    /// Platform-aware drag start when a touch crosses the slop threshold.
    pub fn begin_drag_for_platform(
        &mut self,
        platform: ScrollPlatform,
        clock_s: f64,
        pixel_scale: f64,
        mut seeded_estimator: VelocityEstimator,
        mut seeded_impulse: ImpulseVelocityTracker,
    ) {
        let mult = f64::from(self.drag_multiplier);
        let sx = if self.can_scroll_x() { mult } else { 0.0 };
        let sy = if self.can_scroll_y() { mult } else { 0.0 };
        seeded_estimator.scale(sx, sy);
        seeded_impulse.scale(sx, sy);

        self.active_drag = true;
        self.touch_holding = true;
        self.is_decelerating = false;
        self.android_fling_x.abort();
        self.android_fling_y.abort();
        self.pending_android_vel_x = None;
        self.pending_android_vel_y = None;
        self.snap_target_x = None;
        self.snap_target_y = None;
        self.snap_spring_x = None;
        self.snap_spring_y = None;
        self.pending_programmatic_index = None;
        self.pending_scroll_to = None;
        self.last_release_vel_x_pts_s = 0.0;
        self.last_release_vel_y_pts_s = 0.0;
        self.clear_reveal();
        self.vel_ms_x = 0.0;
        self.vel_ms_y = 0.0;
        self.sync_public_velocity();

        if platform == ScrollPlatform::Android {
            self.reset_fast_flick();
            let max_x = f64::from(self.max_scroll_x());
            let max_y = f64::from(self.max_scroll_y());
            self.precise_offset_x = self.precise_offset_x.clamp(0.0, max_x);
            self.precise_offset_y = self.precise_offset_y.clamp(0.0, max_y);
            self.raw_offset_x = self.precise_offset_x;
            self.raw_offset_y = self.precise_offset_y;
            self.drag_origin_raw_x = self.raw_offset_x;
            self.drag_origin_raw_y = self.raw_offset_y;
            self.velocity_estimator = seeded_estimator;
            self.impulse_tracker = seeded_impulse;
            self.sync_public_offset();
            return;
        }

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
        self.impulse_tracker = seeded_impulse;
    }

    /// Finalize a drag on pointer lift (iOS default wrapper).
    pub fn end_drag(&mut self, clock_s: f64, release_idle_dt_s: f64) {
        self.end_drag_for_platform(ScrollPlatform::Ios, clock_s, 1.0, release_idle_dt_s);
    }

    /// Platform-aware drag finalization on pointer lift.
    pub fn end_drag_for_platform(
        &mut self,
        platform: ScrollPlatform,
        clock_s: f64,
        pixel_scale: f64,
        release_idle_dt_s: f64,
    ) {
        self.active_drag = false;
        let max_x = f64::from(self.max_scroll_x());
        let max_y = f64::from(self.max_scroll_y());

        if platform == ScrollPlatform::Android {
            let (mut vx_dp_s, mut vy_dp_s) =
                self.impulse_tracker.release_velocity(release_idle_dt_s);
            if !self.direction.allows_x() || max_x <= IOS_CAN_SCROLL_EPSILON {
                vx_dp_s = 0.0;
            }
            if !self.direction.allows_y() || max_y <= IOS_CAN_SCROLL_EPSILON {
                vy_dp_s = 0.0;
            }
            let speed_mult = match self.physics {
                ScrollPhysicsKind::Elastic {
                    speed_multiplier, ..
                } => f64::from(speed_multiplier),
                ScrollPhysicsKind::Clamped => 1.0,
            };
            if (speed_mult - 1.0).abs() > 1e-6 {
                vx_dp_s = (vx_dp_s * speed_mult).clamp(
                    -ANDROID_MAX_FLING_VELOCITY_DP_S,
                    ANDROID_MAX_FLING_VELOCITY_DP_S,
                );
                vy_dp_s = (vy_dp_s * speed_mult).clamp(
                    -ANDROID_MAX_FLING_VELOCITY_DP_S,
                    ANDROID_MAX_FLING_VELOCITY_DP_S,
                );
            }
            self.last_release_vel_x_pts_s = vx_dp_s;
            self.last_release_vel_y_pts_s = vy_dp_s;

            let elastic = self.is_elastic();
            let finish_axis = |v_dp_s: f64,
                               offset: f64,
                               max_scroll: f64,
                               viewport: f64,
                               fling: &mut AndroidSplineFling,
                               edge_start: &mut AndroidEdgeEffect,
                               edge_end: &mut AndroidEdgeEffect|
             -> f64 {
                fling.abort();
                if v_dp_s.abs() > ANDROID_MIN_FLING_VELOCITY_DP_S {
                    let can_fling =
                        (offset > 0.0 || v_dp_s > 0.0) && (offset < max_scroll || v_dp_s < 0.0);
                    if can_fling {
                        let mut fling_min = 0.0;
                        let mut fling_max = max_scroll;
                        if !edge_start.is_finished() && v_dp_s > 0.0 {
                            let stretch_dist = edge_start.distance * viewport;
                            if android_spline_fling_distance(v_dp_s) < stretch_dist {
                                edge_start.on_absorb(-v_dp_s, pixel_scale);
                                edge_end.on_release();
                                return 0.0;
                            }
                            // Account for spline travel consumed destretching `edge_start`.
                            fling_max = max_scroll + stretch_dist / ANDROID_FLING_DESTRETCH_FACTOR;
                        } else if !edge_end.is_finished() && v_dp_s < 0.0 {
                            let stretch_dist = edge_end.distance * viewport;
                            if android_spline_fling_distance(-v_dp_s) < stretch_dist {
                                edge_end.on_absorb(v_dp_s, pixel_scale);
                                edge_start.on_release();
                                return 0.0;
                            }
                            // Account for spline travel consumed destretching `edge_end`.
                            fling_min = -(stretch_dist / ANDROID_FLING_DESTRETCH_FACTOR);
                        }
                        fling.start(offset, v_dp_s, fling_min, fling_max);
                        if v_dp_s <= 0.0 || edge_start.is_finished() {
                            edge_start.on_release();
                        }
                        if v_dp_s >= 0.0 || edge_end.is_finished() {
                            edge_end.on_release();
                        }
                        return if fling.active { v_dp_s * 0.001 } else { 0.0 };
                    }
                    if elastic {
                        if !edge_start.is_finished() {
                            edge_start.on_absorb(-v_dp_s, pixel_scale);
                            edge_end.on_release();
                            return 0.0;
                        }
                        if !edge_end.is_finished() {
                            edge_end.on_absorb(v_dp_s, pixel_scale);
                            edge_start.on_release();
                            return 0.0;
                        }
                    }
                }
                edge_start.on_release();
                edge_end.on_release();
                0.0
            };

            self.vel_ms_x = finish_axis(
                vx_dp_s,
                self.precise_offset_x,
                max_x,
                f64::from(self.viewport_width),
                &mut self.android_fling_x,
                &mut self.edge_left,
                &mut self.edge_right,
            );
            self.vel_ms_y = finish_axis(
                vy_dp_s,
                self.precise_offset_y,
                max_y,
                f64::from(self.viewport_height),
                &mut self.android_fling_y,
                &mut self.edge_top,
                &mut self.edge_bottom,
            );
            self.is_decelerating = self.android_fling_x.active || self.android_fling_y.active;
            self.sync_public_velocity();
            return;
        }

        let outside_x = self.precise_offset_x < 0.0 || self.precise_offset_x > max_x;
        let outside_y = self.precise_offset_y < 0.0 || self.precise_offset_y > max_y;
        let outside_bounds = outside_x || outside_y;

        let (mut vx_ms, mut vy_ms, is_fast_flick) = self
            .velocity_estimator
            .release_velocity(outside_bounds, release_idle_dt_s);
        let (mut raw_vx_ms, mut raw_vy_ms) = self
            .velocity_estimator
            .raw_release_velocity_ms(release_idle_dt_s);

        if !self.direction.allows_x() || max_x <= IOS_CAN_SCROLL_EPSILON {
            vx_ms = 0.0;
            raw_vx_ms = 0.0;
        }
        if !self.direction.allows_y() || max_y <= IOS_CAN_SCROLL_EPSILON {
            vy_ms = 0.0;
            raw_vy_ms = 0.0;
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
            raw_vx_ms *= speed_mult;
            raw_vy_ms *= speed_mult;
        }
        self.last_release_vel_x_pts_s = raw_vx_ms * 1000.0;
        self.last_release_vel_y_pts_s = raw_vy_ms * 1000.0;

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
        self.apply_scroll_delta_with_vel_for_platform(
            ScrollPlatform::Ios,
            delta_x,
            delta_y,
            vel_dx,
            vel_dy,
            dt,
            allow_overscroll,
            pixel_scale,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn apply_scroll_delta_with_vel_for_platform(
        &mut self,
        platform: ScrollPlatform,
        delta_x: f32,
        delta_y: f32,
        vel_dx: f32,
        vel_dy: f32,
        dt: f32,
        allow_overscroll: bool,
        pixel_scale: f64,
    ) -> (f32, f32) {
        self.clear_snap();
        self.clear_reveal();
        self.is_decelerating = false;
        self.android_fling_x.abort();
        self.android_fling_y.abort();

        let mut rem_x = delta_x;
        let mut rem_y = delta_y;
        self.moved_this_frame = true;

        let max_x = f64::from(self.max_scroll_x());
        let max_y = f64::from(self.max_scroll_y());
        let allow_x_scroll = self.direction.allows_x() && max_x > IOS_CAN_SCROLL_EPSILON;
        let allow_y_scroll = self.direction.allows_y() && max_y > IOS_CAN_SCROLL_EPSILON;

        if platform == ScrollPlatform::Android {
            let elastic = self.is_elastic();
            let apply_android_axis = |delta: f32,
                                      offset: &mut f64,
                                      raw_offset: &mut f64,
                                      max_scroll: f64,
                                      viewport: f64,
                                      edge_start: &mut AndroidEdgeEffect,
                                      edge_end: &mut AndroidEdgeEffect|
             -> f32 {
                let mut d = f64::from(delta);
                let can_overscroll = allow_overscroll && elastic && viewport > 1e-3;
                // AOSP ScrollView.java:832-844: consume active edge stretch before scrolling.
                if can_overscroll {
                    if d < 0.0 && edge_end.distance > 0.0 {
                        let consumed = viewport * edge_end.on_pull_distance(d / viewport);
                        d -= consumed;
                    } else if d > 0.0 && edge_start.distance > 0.0 {
                        let consumed = -viewport * edge_start.on_pull_distance(-d / viewport);
                        d -= consumed;
                    }
                }
                let prev = *offset;
                let target = (prev + d).clamp(0.0, max_scroll);
                let unconsumed = (prev + d) - target;
                *offset = target;
                *raw_offset = target;

                // AOSP ScrollView.java:857-870: feed unconsumed pull into start/end EdgeEffect.
                if can_overscroll && unconsumed.abs() > 1e-9 {
                    if unconsumed < 0.0 {
                        edge_start.on_pull_distance(-unconsumed / viewport);
                        if !edge_end.is_finished() {
                            edge_end.on_release();
                        }
                    } else {
                        edge_end.on_pull_distance(unconsumed / viewport);
                        if !edge_start.is_finished() {
                            edge_start.on_release();
                        }
                    }
                    0.0
                } else {
                    unconsumed as f32
                }
            };

            if allow_x_scroll {
                rem_x = apply_android_axis(
                    delta_x,
                    &mut self.precise_offset_x,
                    &mut self.raw_offset_x,
                    max_x,
                    f64::from(self.viewport_width),
                    &mut self.edge_left,
                    &mut self.edge_right,
                );
            }
            if allow_y_scroll {
                rem_y = apply_android_axis(
                    delta_y,
                    &mut self.precise_offset_y,
                    &mut self.raw_offset_y,
                    max_y,
                    f64::from(self.viewport_height),
                    &mut self.edge_top,
                    &mut self.edge_bottom,
                );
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
            self.impulse_tracker
                .record_sample(eff_vdx, eff_vdy, f64::from(dt));
            let (vx_dp_s, vy_dp_s) = self.impulse_tracker.release_velocity(0.0);
            self.vel_ms_x = vx_dp_s * 0.001;
            self.vel_ms_y = vy_dp_s * 0.001;
            self.sync_public_offset();
            self.sync_public_velocity();
            return (rem_x, rem_y);
        }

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
                let base = self.precise_offset_x.clamp(0.0, max_x);
                let target = (base + f64::from(delta_x)).clamp(0.0, max_x);
                let consumed = target - base;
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
                let base = self.precise_offset_y.clamp(0.0, max_y);
                let target = (base + f64::from(delta_y)).clamp(0.0, max_y);
                let consumed = target - base;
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

/// Post-release animation running on a `DragSource`.
#[derive(Clone, Copy, Debug)]
pub enum DragAnim {
    None,
    /// Analytical 3-regime IVP damped harmonic oscillator spring-back to `(0, 0)`
    /// seeded with actual release velocity.
    SpringBackIvp {
        omega0: f64,
        zeta: f64,
        x0: f64,
        vx0: f64,
        y0: f64,
        vy0: f64,
        elapsed: f64,
        rest_time: f64,
        reducible: bool,
    },
    /// Authored non-spring `PropertyTransition` curve returning to `(0, 0)`.
    SpringBackTimed {
        start_x: f32,
        start_y: f32,
        elapsed: f32,
        duration: f32,
        interp: Option<InterpolatorDef>,
        reducible: bool,
    },
    /// Velocity-continued off-screen fly-off for a committed `DragMode::Throw` swipe.
    FlyOff {
        start_x: f64,
        start_y: f64,
        vx: f64,
        vy: f64,
        elapsed: f64,
        duration: f64,
    },
}

/// Pending release queued by `InputTable::pointer_up`/`pointer_cancel` so `Scene`
/// can resolve `PropertyTransition` specs, viewport extents, and `reduce_motion`
/// immediately after pointer lift.
#[derive(Clone, Copy, Debug)]
pub struct DragReleasePending {
    pub committed_dir: Option<SwipeDirection>,
    pub vx_raw: f64,
    pub vy_raw: f64,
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
    pub mode: DragMode,
    /// Custom commit threshold in points (`<= 0` uses `SWIPE_THRESHOLD_POINTS`).
    pub threshold: f32,
    /// Cross-axis tracking multiplier in `0..=1` (used when `cross_axis_explicit` is true).
    pub cross_axis: f32,
    pub cross_axis_explicit: bool,
    pub raw_delta: f32,
    pub presented: f32,
    /// Inverted raw delta captured when catching a moving box mid-spring-back.
    pub catch_raw_delta: f32,
    /// Cross-axis offset captured when catching a moving box mid-spring-back.
    pub catch_cross_offset: f32,
    pub caught_in_flight: bool,
    pub vel_estimator: VelocityEstimator,
    pub impulse_tracker: ImpulseVelocityTracker,
    pub vel_samples: u32,
    pub moved_this_frame: bool,
    pub anim: DragAnim,
    pub pending_release: Option<DragReleasePending>,
}

impl DragEntry {
    /// Effective swipe commit threshold in points (default `64.0`).
    #[inline]
    pub fn effective_threshold(&self) -> f32 {
        if self.threshold.is_finite() && self.threshold > 0.0 {
            self.threshold
        } else {
            SWIPE_THRESHOLD_POINTS
        }
    }

    /// Effective cross-axis tracking multiplier in `0..=1`: `0.0` in `Tug` mode
    /// and `0.35` in `Throw` mode unless explicitly overridden.
    #[inline]
    pub fn effective_cross_axis(&self) -> f32 {
        if self.cross_axis_explicit {
            self.cross_axis.clamp(0.0, 1.0)
        } else if self.mode == DragMode::Throw {
            DEFAULT_THROW_CROSS_AXIS
        } else {
            0.0
        }
    }

    /// Whether a post-release spring-back or fly-off animation is currently running.
    #[inline]
    pub fn is_animating(&self) -> bool {
        !matches!(self.anim, DragAnim::None)
    }

    /// Whether a committed `Throw` fly-off is currently in progress.
    #[inline]
    pub fn is_flying_off(&self) -> bool {
        matches!(self.anim, DragAnim::FlyOff { .. })
    }

    /// Whether initial movement `axis_delta` along this source's axis should
    /// engage a drag: either toward an armed direction or returning toward rest
    /// from an already-displaced armed side.
    #[inline]
    pub fn accepts_drag_start(&self, axis_delta: f32) -> bool {
        if !self.is_drag_source {
            return true;
        }
        let toward_pos = axis_delta > 0.0;
        let toward_neg = axis_delta < 0.0;
        let pos_ok = self.armed_positive
            && (toward_pos || (self.presented > DRAG_CATCH_RETURN_THRESHOLD_PT && toward_neg));
        let neg_ok = self.armed_negative
            && (toward_neg || (self.presented < -DRAG_CATCH_RETURN_THRESHOLD_PT && toward_pos));
        pos_ok || neg_ok
    }

    /// Map a raw finger displacement along the drag axis to visual presented displacement.
    #[inline]
    pub fn presented_from_raw(&self, raw_delta: f32) -> f32 {
        let on_unarmed =
            (raw_delta > 0.0 && !self.armed_positive) || (raw_delta < 0.0 && !self.armed_negative);
        if on_unarmed {
            return raw_delta * SWIPE_PAST_RESISTANCE;
        }
        match self.mode {
            DragMode::Tug => held_displacement_with_threshold(raw_delta, self.effective_threshold()),
            DragMode::Throw => raw_delta,
        }
    }

    /// Invert [`Self::presented_from_raw`] so catching a box mid-spring-back
    /// continues seamlessly without jumping.
    #[inline]
    pub fn raw_from_presented(&self, presented: f32) -> f32 {
        let on_unarmed =
            (presented > 0.0 && !self.armed_positive) || (presented < 0.0 && !self.armed_negative);
        if on_unarmed {
            return presented / SWIPE_PAST_RESISTANCE;
        }
        match self.mode {
            DragMode::Tug => {
                invert_held_displacement_with_threshold(presented, self.effective_threshold())
            }
            DragMode::Throw => presented,
        }
    }

    /// Current cross-axis visual offset (`offset_y` on X axis, `offset_x` on Y axis).
    #[inline]
    pub fn cross_offset(&self) -> f32 {
        if self.axis == 1 {
            self.offset_y
        } else {
            self.offset_x
        }
    }

    /// Compute raw release velocity `(vx_pt_s, vy_pt_s)` in points/second using
    /// the active platform's velocity tracker. Requires at least two movement
    /// samples so synthetic single-step jumps never synthesize spurious flings.
    pub fn release_velocity(&self, platform: ScrollPlatform, release_idle_dt: f32) -> (f64, f64) {
        if self.vel_samples < 2 {
            return (0.0, 0.0);
        }
        let idle = f64::from(release_idle_dt.max(0.0));
        if platform == ScrollPlatform::Android {
            self.impulse_tracker.release_velocity(idle)
        } else {
            // Pass `outside_bounds = true` so gentle drag release/pull-back speeds
            // (e.g. 150..250 pt/s) are preserved instead of zeroed by scroll's
            // in-bounds inertial deadzone (`IOS_RELEASE_MIN_SPEED_PT_PER_MS_SQ`).
            let (vx_ms, vy_ms, _) = self.vel_estimator.release_velocity(true, idle);
            (vx_ms * 1000.0, vy_ms * 1000.0)
        }
    }

    /// Evaluate whether releasing this `DragSource` commits a swipe given zero release velocity.
    pub fn evaluate_swipe_on_release(&self) -> Option<SwipeReport> {
        self.evaluate_swipe_on_release_with_velocity(0.0)
    }

    /// Evaluate whether releasing this `DragSource` commits a swipe using distance
    /// threshold (guarded against strong pullback) or velocity fling projection.
    pub fn evaluate_swipe_on_release_with_velocity(&self, v_axis_pt_s: f32) -> Option<SwipeReport> {
        if !self.is_drag_source {
            return None;
        }
        let threshold = self.effective_threshold();
        let v = if v_axis_pt_s.is_finite() {
            v_axis_pt_s
        } else {
            0.0
        };
        let projected = self.raw_delta + v * SWIPE_FLING_PROJECTION_S;

        if self.armed_positive {
            let distance_commit =
                self.raw_delta >= threshold && v > -SWIPE_PULLBACK_CANCEL_VELOCITY_PT_S;
            let fling_commit = self.raw_delta >= 0.0
                && v >= SWIPE_FLING_MIN_VELOCITY_PT_S
                && projected >= threshold;
            if distance_commit || fling_commit {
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
        }
        if self.armed_negative {
            let distance_commit =
                self.raw_delta <= -threshold && v < SWIPE_PULLBACK_CANCEL_VELOCITY_PT_S;
            let fling_commit = self.raw_delta <= 0.0
                && v <= -SWIPE_FLING_MIN_VELOCITY_PT_S
                && projected <= -threshold;
            if distance_commit || fling_commit {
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
        }
        None
    }

    /// Clear live drag offsets and any running spring-back/fly-off animation.
    #[inline]
    pub fn reset_live_state(&mut self) {
        self.active = false;
        self.offset_x = 0.0;
        self.offset_y = 0.0;
        self.raw_delta = 0.0;
        self.presented = 0.0;
        self.catch_raw_delta = 0.0;
        self.catch_cross_offset = 0.0;
        self.caught_in_flight = false;
        self.vel_estimator.reset();
        self.impulse_tracker.reset();
        self.vel_samples = 0;
        self.moved_this_frame = false;
        self.anim = DragAnim::None;
        self.pending_release = None;
    }
}

/// Scroll-invariant geometry signature for the focused input and its enclosing
/// vertical scroller chain, used to detect true layout/transform changes
/// without being triggered by user or programmatic scroll offset changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyboardAvoidanceKey {
    pub artboard_height: i64,
    pub input_min_y: i64,
    pub input_max_y: i64,
    pub viewports: Vec<(i64, i64, i64, i64)>,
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
    box_to_scroll: CompactU64U32Map<NodeIdx, ScrollId>,

    drags: Vec<DragEntry>,
    free_drags: Vec<DragId>,
    node_to_drag: CompactU64U32Map<NodeIdx, DragId>,

    physics_nodes: CompactU64HashMap<NodeIdx, (ScrollPhysicsKind, Option<ScrollId>)>,

    /// Monotonic simulation clock (seconds) used for the 1.0 s fast-flick chain window.
    clock_s: f64,
    /// Display scale (`px / pt`) used for pixel-aligned rubber-band range and drawn offsets.
    pixel_scale: f64,
    pixel_scale_explicit: bool,
    /// Active scroll physics platform (`Ios` on Apple/desktop by default, `Android` on Android).
    platform: ScrollPlatform,
    /// Host reduced-motion preference: snaps reveals & snap springs immediately.
    reduce_motion: bool,
    /// Queued committed snap index changes awaiting drain by `Scene`.
    pending_snaps: Vec<ScrollSnapReport>,
}

impl ScrollTable {
    pub fn new() -> Self {
        Self {
            scrolls: Vec::new(),
            free_scrolls: Vec::new(),
            box_to_scroll: CompactU64U32Map::new(),
            drags: Vec::new(),
            free_drags: Vec::new(),
            node_to_drag: CompactU64U32Map::new(),
            physics_nodes: CompactU64HashMap::new(),
            clock_s: 0.0,
            pixel_scale: 1.0,
            pixel_scale_explicit: false,
            platform: ScrollPlatform::default(),
            reduce_motion: false,
            pending_snaps: Vec::new(),
        }
    }

    /// Update the host reduced-motion preference for scroll reveals and snap settles.
    pub fn set_reduce_motion(&mut self, reduced: bool) {
        self.reduce_motion = reduced;
    }

    /// Drain committed [`ScrollSnapReport`]s queued since the previous drain.
    pub fn drain_snaps(&mut self, out: &mut Vec<ScrollSnapReport>) {
        out.append(&mut self.pending_snaps);
    }

    /// Active scroll physics platform (`Ios` or `Android`).
    #[inline]
    pub fn platform(&self) -> ScrollPlatform {
        self.platform
    }

    /// Switch the scroll physics platform (`Ios` or `Android`).
    pub fn set_platform(&mut self, platform: ScrollPlatform) {
        self.platform = platform;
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
        self.box_to_scroll.get(&owner_node)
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
        self.node_to_drag.get(&owner_node)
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
            mode: DragMode::Tug,
            threshold: 0.0,
            cross_axis: 0.0,
            cross_axis_explicit: false,
            raw_delta: 0.0,
            presented: 0.0,
            catch_raw_delta: 0.0,
            catch_cross_offset: 0.0,
            caught_in_flight: false,
            vel_estimator: VelocityEstimator::default(),
            impulse_tracker: ImpulseVelocityTracker::new(),
            vel_samples: 0,
            moved_this_frame: false,
            anim: DragAnim::None,
            pending_release: None,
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

    /// Resolve the node that owns the Primer `<scroll>` element for reporting
    /// (`vp_parent` when wrapped in Primer's synthetic CSS content box, else `owner_node`).
    fn scroll_report_node(owner_node: NodeIdx, tree: &TreeTable, layout: &LayoutTable) -> NodeIdx {
        let vp_parent = tree.parent(owner_node);
        if vp_parent.is_some()
            && vp_parent != NodeIdx::ROOT
            && tree.kind(vp_parent) == NodeKind::Box
            && !tree.flags(vp_parent).contains(NodeFlags::HAS_SCROLL)
            && layout.has_css_style(BoxId(tree.payload(vp_parent)))
        {
            vp_parent
        } else {
            owner_node
        }
    }

    /// Collect sorted snap stop offsets along one axis (`axis_x = true` for X, `false` for Y).
    ///
    /// - `ScrollSnapMode::Page`: stops at `0, W, 2W, ...` capped at `max_scroll` (0.5 pt guard).
    /// - `ScrollSnapMode::Item`: inspects visible layout children of `owner_node`; if there is
    ///   a single `Box` layout container child (e.g. `<row>` / `<column>` inside `<scroll>`),
    ///   descends into it to collect the item boxes and adds the container's origin offset.
    #[allow(clippy::too_many_arguments)]
    fn collect_snap_stops(
        owner_node: NodeIdx,
        mode: ScrollSnapMode,
        align: ScrollSnapAlign,
        axis_x: bool,
        viewport_extent: f32,
        max_scroll: f32,
        tree: &TreeTable,
        layout: &LayoutTable,
    ) -> Vec<f32> {
        let max_s = max_scroll.max(0.0);
        match mode {
            ScrollSnapMode::None => Vec::new(),
            ScrollSnapMode::Page => {
                let mut stops = Vec::new();
                stops.push(0.0);
                if viewport_extent > 1.0 && max_s > 0.5 {
                    let mut k = 1usize;
                    loop {
                        let pos = (k as f32) * viewport_extent;
                        if pos >= max_s - 0.5 {
                            stops.push(max_s);
                            break;
                        }
                        stops.push(pos);
                        k += 1;
                        if k >= 10_000 {
                            break;
                        }
                    }
                }
                stops
            }
            ScrollSnapMode::Item => {
                let collect_visible_children = |parent: NodeIdx| {
                    let mut out = Vec::new();
                    let mut child = tree.first_child(parent);
                    while child.is_some() {
                        if !tree.flags(child).intersects(NodeFlags::COLLAPSED)
                            && !tree.flags(child).intersects(NodeFlags::LEAVING)
                        {
                            let r = match tree.kind(child) {
                                NodeKind::Box => {
                                    Some(layout.solved_rect(BoxId(tree.payload(child))))
                                }
                                NodeKind::Text | NodeKind::Image | NodeKind::Video => {
                                    Some(layout.leaf_solved_rect(child))
                                }
                                _ => None,
                            };
                            if let Some(r) = r {
                                out.push((child, r));
                            }
                        }
                        child = tree.next_sibling(child);
                    }
                    out
                };

                let direct = collect_visible_children(owner_node);
                let (origin, items) = if direct.len() == 1
                    && tree.kind(direct[0].0) == NodeKind::Box
                {
                    let nested = collect_visible_children(direct[0].0);
                    let has_box_child = nested
                        .iter()
                        .any(|(n, _)| tree.kind(*n) == NodeKind::Box);
                    if !nested.is_empty()
                        && (has_box_child || f64::from(max_s) > IOS_CAN_SCROLL_EPSILON)
                    {
                        let orig = if axis_x { direct[0].1.x } else { direct[0].1.y };
                        (orig, nested)
                    } else {
                        (0.0, direct)
                    }
                } else {
                    (0.0, direct)
                };

                items
                    .into_iter()
                    .map(|(_, r)| {
                        let (pos, size) = if axis_x {
                            (origin + r.x, r.width)
                        } else {
                            (origin + r.y, r.height)
                        };
                        let raw = match align {
                            ScrollSnapAlign::Start => pos,
                            ScrollSnapAlign::Center => pos + size * 0.5 - viewport_extent * 0.5,
                        };
                        raw.clamp(0.0, max_s)
                    })
                    .collect()
            }
        }
    }

    /// Return the 0-based index of the stop closest to `pos`, tie-breaking in
    /// `vel_dir` (`> 0` prefers higher index, `< 0` prefers lower index).
    fn nearest_stop_index(stops: &[f32], pos: f32, vel_dir: f64) -> usize {
        if stops.is_empty() {
            return 0;
        }
        let mut best_idx = 0usize;
        let mut best_dist = (stops[0] - pos).abs();
        for (i, &s) in stops.iter().enumerate().skip(1) {
            let d = (s - pos).abs();
            let better = if (d - best_dist).abs() <= 1e-3 {
                vel_dir > 0.0
            } else {
                d < best_dist
            };
            if better {
                best_dist = d;
                best_idx = i;
            }
        }
        best_idx
    }

    /// Compute and latch the snap target (page or item) for `id` using an
    /// analytical IVP damped spring seeded with actual release velocity `v0`,
    /// emitting a [`ScrollSnapReport`] when the committed 0-based index changes.
    pub fn latch_snap_target(&mut self, id: ScrollId, tree: &TreeTable, layout: &LayoutTable) {
        self.latch_snap_target_inner(id, tree, layout, true);
    }

    /// Snap a mid-flight caught scroller cleanly back to its nearest stop when
    /// the finger lifted without crossing drag slop (`v0 = 0`).
    pub fn latch_snap_after_catch(&mut self, id: ScrollId, tree: &TreeTable, layout: &LayoutTable) {
        self.latch_snap_target_inner(id, tree, layout, false);
    }

    /// Latch snaps for any scrollers flagged by pointer cancellation so they
    /// immediately launch their IVP settle spring and queue any `ScrollSnapReport`.
    pub fn latch_pending_snaps(&mut self, tree: &TreeTable, layout: &LayoutTable) -> bool {
        let mut ids: Vec<ScrollId> = Vec::new();
        for (idx, s) in self.scrolls.iter_mut().enumerate() {
            if s.alive && s.pending_snap_after_cancel {
                s.pending_snap_after_cancel = false;
                if s.is_snapping_enabled() {
                    ids.push(ScrollId(idx as u32));
                }
            }
        }
        let any = !ids.is_empty();
        for sid in ids {
            self.latch_snap_after_catch(sid, tree, layout);
        }
        any
    }

    fn latch_snap_target_inner(
        &mut self,
        id: ScrollId,
        tree: &TreeTable,
        layout: &LayoutTable,
        from_drag: bool,
    ) {
        let platform = self.platform;
        let reduce_motion = self.reduce_motion;
        let Some(s) = self.scrolls.get_mut(id.as_usize()) else {
            return;
        };
        if !s.alive {
            return;
        }
        let mode = s.effective_snap_mode();
        if mode == ScrollSnapMode::None {
            return;
        }
        let ln_f = s.deceleration_rate.ln();
        let project = |pos: f64, v_ms: f64, max_s: f32, fast_mult: f64| -> f32 {
            let dist = if platform == ScrollPlatform::Android {
                let v_dp_s = v_ms * 1000.0;
                if v_dp_s.abs() > ANDROID_MIN_FLING_VELOCITY_DP_S {
                    android_spline_fling_distance(v_dp_s) * v_dp_s.signum()
                } else {
                    0.0
                }
            } else if v_ms.abs() > 0.01 {
                -(v_ms - 0.01 * v_ms.signum()) / ln_f * fast_mult
            } else {
                0.0
            };
            (pos + dist).clamp(0.0, f64::from(max_s)) as f32
        };

        let pick_axis = |axis_x: bool,
                         current_offset: f64,
                         drag_origin_raw: f64,
                         vel_ms: f64,
                         release_vel_pts_s: f64,
                         viewport_extent: f32,
                         max_s: f32,
                         fast_mult: f64,
                         owner_node: NodeIdx,
                         align: ScrollSnapAlign|
         -> Option<(usize, f32, f64)> {
            let stops = Self::collect_snap_stops(
                owner_node,
                mode,
                align,
                axis_x,
                viewport_extent,
                max_s,
                tree,
                layout,
            );
            if stops.is_empty() {
                return None;
            }
            let v0_pts_s = if !from_drag {
                0.0
            } else if release_vel_pts_s.abs() > (vel_ms * 1000.0).abs() {
                release_vel_pts_s
            } else {
                vel_ms * 1000.0
            };
            let target_idx = match mode {
                ScrollSnapMode::None => return None,
                ScrollSnapMode::Page => {
                    if !from_drag {
                        Self::nearest_stop_index(&stops, current_offset as f32, 0.0)
                    } else {
                        let start_idx =
                            Self::nearest_stop_index(&stops, drag_origin_raw as f32, 0.0);
                        let origin_pos = f64::from(stops[start_idx]);
                        let delta = current_offset - origin_pos;
                        let half_page = 0.5 * f64::from(viewport_extent.max(1.0));
                        let last_idx = stops.len() - 1;
                        if (delta > half_page && v0_pts_s >= -SNAP_PAGE_FLICK_MIN_VEL_PTS_S)
                            || (v0_pts_s > SNAP_PAGE_FLICK_MIN_VEL_PTS_S && delta >= -1.0)
                        {
                            (start_idx + 1).min(last_idx)
                        } else if (delta < -half_page && v0_pts_s <= SNAP_PAGE_FLICK_MIN_VEL_PTS_S)
                            || (v0_pts_s < -SNAP_PAGE_FLICK_MIN_VEL_PTS_S && delta <= 1.0)
                        {
                            start_idx.saturating_sub(1)
                        } else {
                            start_idx
                        }
                    }
                }
                ScrollSnapMode::Item => {
                    let proj = if !from_drag {
                        current_offset.clamp(0.0, f64::from(max_s)) as f32
                    } else {
                        project(current_offset, vel_ms, max_s, fast_mult)
                    };
                    Self::nearest_stop_index(&stops, proj, v0_pts_s)
                }
            };
            Some((target_idx, stops[target_idx], v0_pts_s))
        };

        let owner_node = s.owner_node;
        let align = s.snap_align;
        let fast_mult = s.fast_flick_multiplier;
        let max_x = s.max_scroll_x();
        let max_y = s.max_scroll_y();
        let res_x = if s.direction.allows_x() {
            pick_axis(
                true,
                s.precise_offset_x,
                s.drag_origin_raw_x,
                s.vel_ms_x,
                s.last_release_vel_x_pts_s,
                s.viewport_width,
                max_x,
                fast_mult,
                owner_node,
                align,
            )
        } else {
            None
        };
        let res_y = if s.direction.allows_y() {
            pick_axis(
                false,
                s.precise_offset_y,
                s.drag_origin_raw_y,
                s.vel_ms_y,
                s.last_release_vel_y_pts_s,
                s.viewport_height,
                max_y,
                fast_mult,
                owner_node,
                align,
            )
        } else {
            None
        };

        let mut committed_index: Option<u32> = None;
        if let Some((idx, tx, v0)) = res_x {
            if !s.direction.allows_y() {
                committed_index = Some(idx as u32);
            }
            if reduce_motion {
                s.precise_offset_x = f64::from(tx);
                s.raw_offset_x = f64::from(tx);
                s.snap_spring_x = None;
                s.snap_target_x = None;
                s.vel_ms_x = 0.0;
                s.velocity_x = 0.0;
            } else if let Some(spring) =
                SnapSpring::new(s.precise_offset_x, f64::from(tx), v0, mode == ScrollSnapMode::Item)
            {
                s.snap_spring_x = Some(spring);
                s.snap_target_x = Some(tx);
                s.vel_ms_x = v0 * 0.001;
                s.velocity_x = v0 as f32;
            } else {
                s.precise_offset_x = f64::from(tx);
                s.raw_offset_x = f64::from(tx);
                s.snap_spring_x = None;
                s.snap_target_x = None;
                s.vel_ms_x = 0.0;
                s.velocity_x = 0.0;
            }
            s.android_fling_x.abort();
            s.pending_android_vel_x = None;
            s.edge_left.on_release();
            s.edge_right.on_release();
            s.is_decelerating = false;
            s.clear_reveal();
            s.sync_public_offset();
            s.sync_public_velocity();
        }
        if let Some((idx, ty, v0)) = res_y {
            committed_index = Some(idx as u32);
            if reduce_motion {
                s.precise_offset_y = f64::from(ty);
                s.raw_offset_y = f64::from(ty);
                s.snap_spring_y = None;
                s.snap_target_y = None;
                s.vel_ms_y = 0.0;
                s.velocity_y = 0.0;
            } else if let Some(spring) =
                SnapSpring::new(s.precise_offset_y, f64::from(ty), v0, mode == ScrollSnapMode::Item)
            {
                s.snap_spring_y = Some(spring);
                s.snap_target_y = Some(ty);
                s.vel_ms_y = v0 * 0.001;
                s.velocity_y = v0 as f32;
            } else {
                s.precise_offset_y = f64::from(ty);
                s.raw_offset_y = f64::from(ty);
                s.snap_spring_y = None;
                s.snap_target_y = None;
                s.vel_ms_y = 0.0;
                s.velocity_y = 0.0;
            }
            s.android_fling_y.abort();
            s.pending_android_vel_y = None;
            s.edge_top.on_release();
            s.edge_bottom.on_release();
            s.is_decelerating = false;
            s.clear_reveal();
            s.sync_public_offset();
            s.sync_public_velocity();
        }
        if let Some(next_idx) = committed_index {
            let changed = s.reported_snap_index != Some(next_idx)
                || s.authored_snap_index.is_some_and(|a| a != next_idx);
            s.reported_snap_index = Some(next_idx);
            if changed {
                s.snap_write_generation = s.snap_write_generation.saturating_add(1);
                let report_node = Self::scroll_report_node(owner_node, tree, layout);
                self.pending_snaps.push(ScrollSnapReport {
                    node: report_node,
                    object: None,
                    index: next_idx,
                });
            }
        }
    }

    /// Retire a drag entry and return its former `owner_node` (when `is_drag_source`)
    /// so the caller can clear any held additive drag offset on `TransformTable`.
    pub fn retire_drag(&mut self, id: DragId) -> Option<NodeIdx> {
        if let Some(entry) = self.drags.get_mut(id.as_usize())
            && entry.alive
        {
            let owner = entry.is_drag_source.then_some(entry.owner_node);
            entry.alive = false;
            entry.reset_live_state();
            self.node_to_drag.remove(&entry.owner_node);
            self.free_drags.push(id);
            return owner;
        }
        None
    }

    /// Whether any live `DragSource` has a pending release waiting to start
    /// spring-back or fly-off.
    #[inline]
    pub fn has_pending_drag_releases(&self) -> bool {
        self.drags
            .iter()
            .any(|d| d.alive && d.is_drag_source && d.pending_release.is_some())
    }

    /// Start spring-back or fly-off animations for all `DragSource` entries
    /// released on pointer lift/cancel. Returns `true` if any transform drag
    /// offset changed immediately (e.g. under `reduce_motion`).
    pub fn begin_pending_drag_releases(
        &mut self,
        tree: &mut TreeTable,
        layout: &LayoutTable,
        transforms: &mut TransformTable,
        motions: &MotionTable,
        reduce_motion: bool,
    ) -> bool {
        let mut immediate_change = false;
        let root_w = transforms.width.first().copied().unwrap_or(0.0);
        let root_h = transforms.height.first().copied().unwrap_or(0.0);
        for d in &mut self.drags {
            if !d.alive || !d.is_drag_source {
                continue;
            }
            let Some(rel) = d.pending_release.take() else {
                continue;
            };
            d.caught_in_flight = false;
            d.catch_raw_delta = 0.0;
            d.catch_cross_offset = 0.0;
            d.vel_estimator.reset();
            d.impulse_tracker.reset();
            d.vel_samples = 0;
            d.moved_this_frame = false;

            if !tree.is_idx_alive(d.owner_node) {
                d.reset_live_state();
                continue;
            }

            // Committed `DragMode::Throw`: launch velocity-continued fly-off off-screen.
            if let Some(dir) = rel.committed_dir
                && d.mode == DragMode::Throw
            {
                if reduce_motion {
                    d.offset_x = 0.0;
                    d.offset_y = 0.0;
                    d.presented = 0.0;
                    d.raw_delta = 0.0;
                    d.anim = DragAnim::None;
                    if transforms.set_drag_offset(d.owner_node, 0.0, 0.0) {
                        tree.mark_dirty(d.owner_node, DirtyBits::LOCAL_TRANSFORM);
                        immediate_change = true;
                    }
                    continue;
                }
                let sign = match dir {
                    SwipeDirection::Right | SwipeDirection::Down => 1.0_f64,
                    SwipeDirection::Left | SwipeDirection::Up => -1.0_f64,
                };
                let (vp_ext, card_ext) = if d.axis == 1 {
                    let vw = if root_w > 1.0 { f64::from(root_w) } else { 400.0 };
                    let cw = if tree.kind(d.owner_node).is_layout_box() {
                        f64::from(layout.solved_rect(BoxId(tree.payload(d.owner_node))).width)
                    } else {
                        200.0
                    };
                    (vw, cw)
                } else {
                    let vh = if root_h > 1.0 { f64::from(root_h) } else { 800.0 };
                    let ch = if tree.kind(d.owner_node).is_layout_box() {
                        f64::from(layout.solved_rect(BoxId(tree.payload(d.owner_node))).height)
                    } else {
                        200.0
                    };
                    (vh, ch)
                };
                let start_axis = f64::from(if d.axis == 1 { d.offset_x } else { d.offset_y });
                let offscreen_dist =
                    (vp_ext + card_ext * 0.5).max(start_axis.abs() + 240.0);
                let target_axis = sign * offscreen_dist;
                let dist_rem = (target_axis - start_axis).abs().max(1.0);
                let cross_factor = f64::from(d.effective_cross_axis());
                let sanitize_vel = |v: f64, max: f64| -> f64 {
                    if v.is_finite() {
                        v.clamp(-max, max)
                    } else {
                        0.0
                    }
                };
                let (vx_raw, vy_raw) = (
                    sanitize_vel(rel.vx_raw, MAX_FLY_OFF_VELOCITY_PT_S),
                    sanitize_vel(rel.vy_raw, MAX_FLY_OFF_VELOCITY_PT_S),
                );
                let (mut vx, mut vy, v_axis_mag) = if d.axis == 1 {
                    let v_primary = if sign > 0.0 {
                        vx_raw.max(MIN_FLY_OFF_SPEED_PT_S)
                    } else {
                        vx_raw.min(-MIN_FLY_OFF_SPEED_PT_S)
                    };
                    let v_cross = vy_raw * cross_factor;
                    (v_primary, v_cross, v_primary.abs())
                } else {
                    let v_primary = if sign > 0.0 {
                        vy_raw.max(MIN_FLY_OFF_SPEED_PT_S)
                    } else {
                        vy_raw.min(-MIN_FLY_OFF_SPEED_PT_S)
                    };
                    let v_cross = vx_raw * cross_factor;
                    (v_cross, v_primary, v_primary.abs())
                };
                let duration = (dist_rem / v_axis_mag.max(MIN_FLY_OFF_SPEED_PT_S)).clamp(0.08, 0.40);
                // Ensure the thrown card always clears `offscreen_dist` within `duration`,
                // even on tall tablet/desktop viewports where `dist_rem / v_axis_mag > 0.40s`.
                let ensured_primary = sign * v_axis_mag.max(dist_rem / duration);
                if d.axis == 1 {
                    vx = ensured_primary;
                } else {
                    vy = ensured_primary;
                }
                d.anim = DragAnim::FlyOff {
                    start_x: f64::from(d.offset_x),
                    start_y: f64::from(d.offset_y),
                    vx,
                    vy,
                    elapsed: 0.0,
                    duration,
                };
                continue;
            }

            // Non-committed release (or committed `Tug` release): spring back to `(0, 0)`.
            if d.offset_x.abs() < 1e-3 && d.offset_y.abs() < 1e-3 {
                d.offset_x = 0.0;
                d.offset_y = 0.0;
                d.presented = 0.0;
                d.raw_delta = 0.0;
                d.anim = DragAnim::None;
                if transforms.set_drag_offset(d.owner_node, 0.0, 0.0) {
                    tree.mark_dirty(d.owner_node, DirtyBits::LOCAL_TRANSFORM);
                    immediate_change = true;
                }
                continue;
            }

            let axis_prop = if d.axis == 1 {
                PROP_NODE_X_KEY
            } else {
                PROP_NODE_Y_KEY
            };
            let authored = motions.lookup_property_transition(d.owner_node, axis_prop);
            let reducible = authored.is_none_or(|(spec, _)| spec.reducible);
            if reduce_motion && reducible {
                d.offset_x = 0.0;
                d.offset_y = 0.0;
                d.presented = 0.0;
                d.raw_delta = 0.0;
                d.anim = DragAnim::None;
                if transforms.set_drag_offset(d.owner_node, 0.0, 0.0) {
                    tree.mark_dirty(d.owner_node, DirtyBits::LOCAL_TRANSFORM);
                    immediate_change = true;
                }
                continue;
            }

            // Compute visual release velocity along both axes, accounting for
            // unarmed-side / past-threshold rubber-band resistance slope.
            let past_knee = d.mode == DragMode::Tug
                && d.raw_delta.abs() > d.effective_threshold();
            let unarmed_side = (d.raw_delta > 0.0 && !d.armed_positive)
                || (d.raw_delta < 0.0 && !d.armed_negative);
            let primary_slope = if unarmed_side || past_knee {
                f64::from(SWIPE_PAST_RESISTANCE)
            } else {
                1.0
            };
            let cross_factor = f64::from(d.effective_cross_axis());
            let sanitize_spring_vel = |v: f64| -> f64 {
                if v.is_finite() {
                    v.clamp(-MAX_SPRING_BACK_VELOCITY_PT_S, MAX_SPRING_BACK_VELOCITY_PT_S)
                } else {
                    0.0
                }
            };
            let (vx0, vy0) = if d.axis == 1 {
                (
                    sanitize_spring_vel(rel.vx_raw * primary_slope),
                    sanitize_spring_vel(rel.vy_raw * cross_factor),
                )
            } else {
                (
                    sanitize_spring_vel(rel.vx_raw * cross_factor),
                    sanitize_spring_vel(rel.vy_raw * primary_slope),
                )
            };

            let x0 = f64::from(d.offset_x);
            let y0 = f64::from(d.offset_y);
            match authored {
                Some((
                    spec,
                    Some(InterpolatorDef::Spring {
                        bounce,
                        stiffness,
                        damping,
                        mass,
                    }),
                )) => {
                    let (w, z) = if stiffness > 0.0 {
                        spring_params_from_physics(stiffness, damping, mass)
                    } else {
                        spring_params_from_bounce(f64::from(spec.duration.max(1e-4)), f64::from(bounce))
                    };
                    let rest_x = spring_ivp_rest_time(w, z, x0, vx0);
                    let rest_y = spring_ivp_rest_time(w, z, y0, vy0);
                    let rest_time = rest_x.max(rest_y);
                    if rest_time <= 1e-4 {
                        d.offset_x = 0.0;
                        d.offset_y = 0.0;
                        d.presented = 0.0;
                        d.raw_delta = 0.0;
                        d.anim = DragAnim::None;
                        if transforms.set_drag_offset(d.owner_node, 0.0, 0.0) {
                            tree.mark_dirty(d.owner_node, DirtyBits::LOCAL_TRANSFORM);
                            immediate_change = true;
                        }
                    } else {
                        d.anim = DragAnim::SpringBackIvp {
                            omega0: w,
                            zeta: z,
                            x0,
                            vx0,
                            y0,
                            vy0,
                            elapsed: 0.0,
                            rest_time,
                            reducible,
                        };
                    }
                }
                Some((spec, interp)) => {
                    let duration = spec.duration.max(0.0);
                    if duration <= 0.0 {
                        d.offset_x = 0.0;
                        d.offset_y = 0.0;
                        d.presented = 0.0;
                        d.raw_delta = 0.0;
                        d.anim = DragAnim::None;
                        if transforms.set_drag_offset(d.owner_node, 0.0, 0.0) {
                            tree.mark_dirty(d.owner_node, DirtyBits::LOCAL_TRANSFORM);
                            immediate_change = true;
                        }
                    } else {
                        d.anim = DragAnim::SpringBackTimed {
                            start_x: d.offset_x,
                            start_y: d.offset_y,
                            elapsed: 0.0,
                            duration,
                            interp,
                            reducible,
                        };
                    }
                }
                None => {
                    // No authored `transition="translate ..."`: use crisp analytical IVP spring.
                    let (w, z) = spring_params_from_bounce(
                        DEFAULT_DRAG_SPRING_DURATION_S,
                        DEFAULT_DRAG_SPRING_BOUNCE,
                    );
                    let rest_x = spring_ivp_rest_time(w, z, x0, vx0);
                    let rest_y = spring_ivp_rest_time(w, z, y0, vy0);
                    let rest_time = rest_x.max(rest_y);
                    if rest_time <= 1e-4 {
                        d.offset_x = 0.0;
                        d.offset_y = 0.0;
                        d.presented = 0.0;
                        d.raw_delta = 0.0;
                        d.anim = DragAnim::None;
                        if transforms.set_drag_offset(d.owner_node, 0.0, 0.0) {
                            tree.mark_dirty(d.owner_node, DirtyBits::LOCAL_TRANSFORM);
                            immediate_change = true;
                        }
                    } else {
                        d.anim = DragAnim::SpringBackIvp {
                            omega0: w,
                            zeta: z,
                            x0,
                            vx0,
                            y0,
                            vy0,
                            elapsed: 0.0,
                            rest_time,
                            reducible: true,
                        };
                    }
                }
            }
        }
        immediate_change
    }

    /// Land any reducible running `DragSource` spring-back/fly-off immediately
    /// when Reduce Motion is enabled. Returns `true` if any drag snapped.
    pub fn snap_reducible_drags(
        &mut self,
        tree: &mut TreeTable,
        transforms: &mut TransformTable,
    ) -> bool {
        let mut snapped = false;
        for d in &mut self.drags {
            if !d.alive || !d.is_drag_source {
                continue;
            }
            let reducible = match d.anim {
                DragAnim::None => false,
                DragAnim::SpringBackIvp { reducible, .. }
                | DragAnim::SpringBackTimed { reducible, .. } => reducible,
                DragAnim::FlyOff { .. } => true,
            };
            if reducible {
                d.offset_x = 0.0;
                d.offset_y = 0.0;
                d.presented = 0.0;
                d.raw_delta = 0.0;
                d.anim = DragAnim::None;
                if tree.is_idx_alive(d.owner_node)
                    && transforms.set_drag_offset(d.owner_node, 0.0, 0.0)
                {
                    tree.mark_dirty(d.owner_node, DirtyBits::LOCAL_TRANSFORM);
                }
                snapped = true;
            }
        }
        snapped
    }

    /// Iterate owner nodes of all live `DragSource` entries (for stacking context sync).
    pub fn live_drag_source_owners(&self) -> impl Iterator<Item = NodeIdx> + '_ {
        self.drags
            .iter()
            .filter(|d| d.alive && d.is_drag_source)
            .map(|d| d.owner_node)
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
                let dir = ScrollDirection::from_u32(v);
                entry.authored_direction = dir;
                entry.direction = dir;
                if !entry.direction.allows_x() {
                    entry.android_fling_x.abort();
                    entry.pending_android_vel_x = None;
                    entry.vel_ms_x = 0.0;
                    entry.velocity_x = 0.0;
                }
                if !entry.direction.allows_y() {
                    entry.android_fling_y.abort();
                    entry.pending_android_vel_y = None;
                    entry.vel_ms_y = 0.0;
                    entry.velocity_y = 0.0;
                }
                entry.recompute_decelerating(self.platform);
                true
            }
            (PROP_SCROLL_OFFSET_X, BorrowedValue::Number(v)) => {
                entry.precise_offset_x = f64::from(v);
                entry.raw_offset_x = f64::from(v);
                entry.offset_x = v;
                entry.vel_ms_x = 0.0;
                entry.velocity_x = 0.0;
                entry.clear_snap_x();
                entry.clear_reveal();
                entry.android_fling_x.abort();
                entry.pending_android_vel_x = None;
                entry.edge_left.reset();
                entry.edge_right.reset();
                entry.recompute_decelerating(self.platform);
                true
            }
            (PROP_SCROLL_OFFSET_Y, BorrowedValue::Number(v)) => {
                entry.precise_offset_y = f64::from(v);
                entry.raw_offset_y = f64::from(v);
                entry.offset_y = v;
                entry.vel_ms_y = 0.0;
                entry.velocity_y = 0.0;
                entry.clear_snap_y();
                entry.clear_reveal();
                entry.android_fling_y.abort();
                entry.pending_android_vel_y = None;
                entry.edge_top.reset();
                entry.edge_bottom.reset();
                entry.recompute_decelerating(self.platform);
                true
            }
            (PROP_SCROLL_PERCENT_X, BorrowedValue::Number(p)) => {
                let next = p.clamp(0.0, 1.0) * entry.max_scroll_x();
                entry.precise_offset_x = f64::from(next);
                entry.raw_offset_x = f64::from(next);
                entry.offset_x = next;
                entry.vel_ms_x = 0.0;
                entry.velocity_x = 0.0;
                entry.clear_snap_x();
                entry.clear_reveal();
                entry.android_fling_x.abort();
                entry.pending_android_vel_x = None;
                entry.edge_left.reset();
                entry.edge_right.reset();
                entry.recompute_decelerating(self.platform);
                true
            }
            (PROP_SCROLL_PERCENT_Y, BorrowedValue::Number(p)) => {
                let next = p.clamp(0.0, 1.0) * entry.max_scroll_y();
                entry.precise_offset_y = f64::from(next);
                entry.raw_offset_y = f64::from(next);
                entry.offset_y = next;
                entry.vel_ms_y = 0.0;
                entry.velocity_y = 0.0;
                entry.clear_snap_y();
                entry.clear_reveal();
                entry.android_fling_y.abort();
                entry.pending_android_vel_y = None;
                entry.edge_top.reset();
                entry.edge_bottom.reset();
                entry.recompute_decelerating(self.platform);
                true
            }
            (PROP_SCROLL_INTERACTIVE, BorrowedValue::Bool(b)) => {
                entry.authored_interactive = b;
                entry.interactive = b;
                true
            }
            (PROP_SCROLL_WHEEL_INTERACTIVE, BorrowedValue::Bool(b)) => {
                entry.authored_wheel_interactive = b;
                entry.wheel_interactive = b;
                true
            }
            (PROP_SCROLL_FOLLOWS_VIEWPORT_OVERFLOW, BorrowedValue::Bool(b)) => {
                entry.follows_viewport_overflow = b;
                true
            }
            (PROP_SCROLL_SNAP, BorrowedValue::Bool(b)) => {
                entry.snap = b;
                if b {
                    if entry.snap_mode == ScrollSnapMode::None {
                        entry.snap_mode = ScrollSnapMode::Item;
                    }
                } else {
                    entry.snap_mode = ScrollSnapMode::None;
                }
                true
            }
            (PROP_SCROLL_SNAP_MODE, BorrowedValue::Unsigned(v)) => {
                let mode = ScrollSnapMode::from_u32(v);
                entry.snap_mode = mode;
                entry.snap = mode != ScrollSnapMode::None;
                true
            }
            (PROP_SCROLL_SNAP_ALIGN, BorrowedValue::Unsigned(v)) => {
                entry.snap_align = ScrollSnapAlign::from_u32(v);
                true
            }
            (PROP_SCROLL_TARGET_INDEX, BorrowedValue::Number(v)) => {
                if !v.is_finite() {
                    return true;
                }
                let idx = v.max(0.0).round() as u32;
                // Distinguish Primer acknowledging our own `ScrollSnapReport` from a
                // genuine Primer-initiated programmatic navigation so an echo never
                // cancels our in-flight IVP snap spring or triggers a feedback loop.
                if entry.reported_snap_index == Some(idx) {
                    entry.authored_snap_index = Some(idx);
                    return true;
                }
                entry.authored_snap_index = Some(idx);
                // Never interrupt an active finger drag with a programmatic index write.
                if !entry.active_drag && !entry.touch_holding {
                    entry.pending_programmatic_index = Some(idx);
                }
                true
            }
            (PROP_SCROLL_TO, BorrowedValue::Number(v)) => {
                if !v.is_finite() {
                    return true;
                }
                let target = v.max(0.0);
                if entry
                    .last_authored_scroll_to
                    .is_some_and(|prev| (prev - target).abs() <= 1e-4)
                {
                    return true;
                }
                // Never interrupt an active finger drag with a programmatic scroll-to write,
                // and only cache `last_authored_scroll_to` when actually accepted so a
                // subsequent write to the same target after drag lift is not dropped.
                if !entry.active_drag && !entry.touch_holding {
                    entry.last_authored_scroll_to = Some(target);
                    entry.pending_scroll_to = Some(target);
                }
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
                entry.clear_snap_x();
                if self.platform == ScrollPlatform::Android {
                    entry.android_fling_x.abort();
                    if entry.direction.allows_x()
                        && f64::from(v).abs() > ANDROID_MIN_FLING_VELOCITY_DP_S
                    {
                        // Defer spline projection to `sync_and_advance` after layout bounds refresh.
                        entry.pending_android_vel_x = Some(f64::from(v));
                    } else {
                        entry.pending_android_vel_x = None;
                    }
                }
                entry.recompute_decelerating(self.platform);
                entry.clear_reveal();
                true
            }
            (PROP_SCROLL_VELOCITY_Y, BorrowedValue::Number(v)) => {
                entry.vel_ms_y = f64::from(v) * 0.001;
                entry.velocity_y = v;
                entry.clear_snap_y();
                if self.platform == ScrollPlatform::Android {
                    entry.android_fling_y.abort();
                    if entry.direction.allows_y()
                        && f64::from(v).abs() > ANDROID_MIN_FLING_VELOCITY_DP_S
                    {
                        // Defer spline projection to `sync_and_advance` after layout bounds refresh.
                        entry.pending_android_vel_y = Some(f64::from(v));
                    } else {
                        entry.pending_android_vel_y = None;
                    }
                }
                entry.recompute_decelerating(self.platform);
                entry.clear_reveal();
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
            (PROP_DRAG_SOURCE_MODE, BorrowedValue::Unsigned(v)) => {
                entry.mode = DragMode::from_u32(v);
                true
            }
            (PROP_DRAG_SOURCE_THRESHOLD, BorrowedValue::Number(v)) => {
                entry.threshold = if v.is_finite() && v > 0.0 { v } else { 0.0 };
                true
            }
            (PROP_DRAG_SOURCE_CROSS_AXIS, BorrowedValue::Number(v)) => {
                if v.is_finite() {
                    entry.cross_axis = v.clamp(0.0, 1.0);
                    entry.cross_axis_explicit = true;
                }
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
        let platform = self.platform;
        let Some(entry) = self.scrolls.get_mut(id.as_usize()) else {
            return (false, dx, dy);
        };
        if !entry.alive || !entry.wheel_interactive {
            return (false, dx, dy);
        }
        let prev = (entry.offset_x, entry.offset_y);
        let (rem_x, rem_y) = entry.apply_scroll_delta_with_vel_for_platform(
            platform,
            dx,
            dy,
            0.0,
            0.0,
            0.0,
            false,
            pixel_scale,
        );
        entry.vel_ms_x = 0.0;
        entry.vel_ms_y = 0.0;
        entry.velocity_x = 0.0;
        entry.velocity_y = 0.0;
        entry.is_decelerating = false;
        entry.android_fling_x.abort();
        entry.android_fling_y.abort();
        let changed = entry.offset_x.to_bits() != prev.0.to_bits()
            || entry.offset_y.to_bits() != prev.1.to_bits();
        if changed && entry.is_snapping_enabled() {
            entry.wheel_snap_idle_s = Some(WHEEL_SNAP_IDLE_DELAY_S);
        }
        (changed, rem_x, rem_y)
    }

    /// Apply a wheel scroll delta `(dx, dy)` in points to `id`.
    pub fn scroll_wheel(&mut self, id: ScrollId, dx: f32, dy: f32) -> bool {
        self.scroll_wheel_overflow(id, dx, dy).0
    }

    /// Sample `(position, travel)` for an `AnimationFollow` source node (either
    /// a `ScrollConstraint`, its owning scroll box, or a `DraggableConstraint`).
    pub fn sample_follow_source(&self, source_node: NodeIdx, axis: u8) -> Option<(f32, f32)> {
        if let Some(scroll_id) = self.box_to_scroll.get(&source_node)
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
        if let Some(drag_id) = self.node_to_drag.get(&source_node)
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
        if self.scrolls.is_empty() && self.drags.is_empty() {
            return ScrollAdvanceStats::default();
        }
        let mut stats = ScrollAdvanceStats::default();
        let dt_ms = f64::from(dt_pos) * 1000.0;
        let pixel_scale = self.pixel_scale;
        let platform = self.platform;
        let reduce_motion = self.reduce_motion;
        let snap_drawn_pixels = self.pixel_scale_explicit && pixel_scale > 1.0;

        let mut snap_ids_to_latch: Vec<ScrollId> = Vec::new();
        for (scroll_idx, s) in self.scrolls.iter_mut().enumerate() {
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
            let css_viewport_parent = (vp_parent.is_some()
                && vp_parent != NodeIdx::ROOT
                && tree.kind(vp_parent) == NodeKind::Box
                && !tree.flags(vp_parent).contains(NodeFlags::HAS_SCROLL))
            .then(|| BoxId(tree.payload(vp_parent)))
            .filter(|&vp_box| layout.has_css_style(vp_box));

            let css_viewport = css_viewport_parent.filter(|&vp_box| {
                if s.follows_viewport_overflow {
                    layout.box_is_scroll_container(vp_box)
                } else {
                    layout.box_clips_overflow(vp_box)
                }
            });

            if let Some(vp_box) = css_viewport {
                let vp = layout.solved_rect(vp_box);
                let [bt, br, bb, bl] = layout.solved_border(vp_box);
                s.viewport_width = (vp.width - bl - br).max(0.0);
                s.viewport_height = (vp.height - bt - bb).max(0.0);
                let (sw, sh) = layout.solved_scroll_range(vp_box);
                s.content_width = s.viewport_width + sw.max(0.0);
                s.content_height = s.viewport_height + sh.max(0.0);
            } else if s.follows_viewport_overflow {
                // Viewport currently computes `overflow: visible` on both axes, so no
                // CSS scroll container is established.
                let vp = layout.solved_rect(s.owner_box);
                s.viewport_width = vp.width;
                s.viewport_height = vp.height;
                s.content_width = vp.width;
                s.content_height = vp.height;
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

            // For Primer's CSS overflow scroll-content wrappers (`PROP_SCROLL_FOLLOWS_VIEWPORT_OVERFLOW`),
            // derive live user-scrollable axes and interactivity from the viewport's computed CSS
            // `overflow-x`/`overflow-y` while keeping the solved scroll range intact for `hidden`
            // (preserving existing scroll offsets) and preserving single-axis gesture arbitration
            // when only one computed `auto` axis has scroll room.
            if s.follows_viewport_overflow {
                let (ov_x, ov_y) = css_viewport_parent
                    .map(|vp_box| layout.box_scroll_axes(vp_box))
                    .unwrap_or((false, false));
                let eff_x = s.authored_direction.allows_x() && ov_x;
                let eff_y = s.authored_direction.allows_y() && ov_y;
                if !eff_x {
                    s.vel_ms_x = 0.0;
                    s.velocity_x = 0.0;
                    s.android_fling_x.abort();
                    s.pending_android_vel_x = None;
                }
                if !eff_y {
                    s.vel_ms_y = 0.0;
                    s.velocity_y = 0.0;
                    s.android_fling_y.abort();
                    s.pending_android_vel_y = None;
                }
                match (eff_x, eff_y) {
                    (true, true) => {
                        let room_x = f64::from(s.max_scroll_x()) > IOS_CAN_SCROLL_EPSILON
                            || s.precise_offset_x < -IOS_CAN_SCROLL_EPSILON
                            || s.precise_offset_x
                                > f64::from(s.max_scroll_x()) + IOS_CAN_SCROLL_EPSILON;
                        let room_y = f64::from(s.max_scroll_y()) > IOS_CAN_SCROLL_EPSILON
                            || s.precise_offset_y < -IOS_CAN_SCROLL_EPSILON
                            || s.precise_offset_y
                                > f64::from(s.max_scroll_y()) + IOS_CAN_SCROLL_EPSILON;
                        s.direction = match (room_x, room_y) {
                            (true, false) => ScrollDirection::Horizontal,
                            (false, true) => ScrollDirection::Vertical,
                            _ => ScrollDirection::Both,
                        };
                        s.interactive = s.authored_interactive;
                        s.wheel_interactive = s.authored_wheel_interactive;
                    }
                    (true, false) => {
                        s.direction = ScrollDirection::Horizontal;
                        s.interactive = s.authored_interactive;
                        s.wheel_interactive = s.authored_wheel_interactive;
                    }
                    (false, true) => {
                        s.direction = ScrollDirection::Vertical;
                        s.interactive = s.authored_interactive;
                        s.wheel_interactive = s.authored_wheel_interactive;
                    }
                    (false, false) => {
                        s.direction = s.authored_direction;
                        s.interactive = false;
                        s.wheel_interactive = false;
                        s.active_drag = false;
                        s.touch_holding = false;
                        s.is_decelerating = false;
                    }
                }
            }

            // If a dismiss return reveal was interrupted (by a drag, property write,
            // or non-keyboard reveal clear), drop the temporary keyboard inset right away
            // before computing `max_scroll_y` for this frame.
            if s.pending_clear_keyboard_inset && (s.reveal.is_none() || s.active_drag) {
                s.keyboard_bottom_inset = 0.0;
                s.pending_clear_keyboard_inset = false;
                s.keyboard_reveal_active = false;
                if s.active_drag {
                    s.reveal = None;
                }
            }

            // Apply pending programmatic `index=` / `scroll-to=` once layout extents
            // and stops are available (never interrupting an active finger drag).
            let has_layout = s.viewport_width > 0.0 || s.viewport_height > 0.0;
            if has_layout && !s.active_drag && !s.touch_holding {
                let axis_x = s.direction.allows_x() && !s.direction.allows_y();
                let vp_ext = if axis_x {
                    s.viewport_width
                } else {
                    s.viewport_height
                };
                let max_s = if axis_x {
                    s.max_scroll_x()
                } else {
                    s.max_scroll_y()
                };
                let snap_mode = s.effective_snap_mode();
                let anim_duration = if platform == ScrollPlatform::Android {
                    ANDROID_CONTENT_OFFSET_ANIM_DURATION_S
                } else {
                    IOS_CONTENT_OFFSET_ANIM_DURATION_S
                };

                let mut pending_mount_deferred = false;
                let mut cached_stops: Option<Vec<f32>> = None;

                if let Some(target_idx) = s.pending_programmatic_index {
                    if snap_mode == ScrollSnapMode::None {
                        // `PROP_SCROLL_TARGET_INDEX` arrived before `PROP_SCROLL_SNAP_MODE`;
                        // keep pending until snap mode is configured.
                        pending_mount_deferred = true;
                    } else {
                        let stops = Self::collect_snap_stops(
                            s.owner_node,
                            snap_mode,
                            s.snap_align,
                            axis_x,
                            vp_ext,
                            max_s,
                            tree,
                            layout,
                        );
                        if stops.is_empty()
                            || (!s.initial_layout_settled && target_idx > 0 && stops.len() <= 1)
                        {
                            // Wait for `<for>` / dynamic children to mount before consuming
                            // an initial non-zero `index=`.
                            pending_mount_deferred = true;
                        } else {
                            s.pending_programmatic_index = None;
                            let clamped = (target_idx as usize).min(stops.len() - 1);
                            let target = stops[clamped];
                            s.reported_snap_index = Some(clamped as u32);
                            s.snap_write_generation = s.snap_write_generation.saturating_add(1);
                            let curr = if axis_x {
                                s.precise_offset_x as f32
                            } else {
                                s.precise_offset_y as f32
                            };
                            s.clear_snap();
                            s.vel_ms_x = 0.0;
                            s.vel_ms_y = 0.0;
                            s.is_decelerating = false;
                            s.android_fling_x.abort();
                            s.android_fling_y.abort();
                            s.pending_android_vel_x = None;
                            s.pending_android_vel_y = None;
                            if !s.initial_layout_settled
                                || reduce_motion
                                || (curr - target).abs() <= 0.5
                            {
                                s.clear_reveal();
                                if axis_x {
                                    s.precise_offset_x = f64::from(target);
                                    s.raw_offset_x = f64::from(target);
                                } else {
                                    s.precise_offset_y = f64::from(target);
                                    s.raw_offset_y = f64::from(target);
                                }
                            } else {
                                s.keyboard_reveal_active = false;
                                let (tx, ty) = if axis_x {
                                    (target, s.precise_offset_y as f32)
                                } else {
                                    (s.precise_offset_x as f32, target)
                                };
                                s.reveal = Some(RevealAnim {
                                    start_x: s.precise_offset_x as f32,
                                    start_y: s.precise_offset_y as f32,
                                    target_x: tx,
                                    target_y: ty,
                                    elapsed: 0.0,
                                    duration: anim_duration,
                                });
                                stats.owes_time = true;
                            }
                            s.sync_public_offset();
                            s.sync_public_velocity();
                        }
                        cached_stops = Some(stops);
                    }
                }

                if let Some(scroll_to_raw) = s.pending_scroll_to {
                    if !s.initial_layout_settled && scroll_to_raw > 0.5 && max_s <= 0.5 {
                        // Wait for scrollable content (`<for>` rows) to mount before consuming
                        // an initial non-zero `scroll-to=`.
                        pending_mount_deferred = true;
                    } else {
                        s.pending_scroll_to = None;
                        let target = scroll_to_raw.clamp(0.0, max_s);
                        let curr = if axis_x {
                            s.precise_offset_x as f32
                        } else {
                            s.precise_offset_y as f32
                        };
                        s.clear_snap();
                        s.vel_ms_x = 0.0;
                        s.vel_ms_y = 0.0;
                        s.is_decelerating = false;
                        s.android_fling_x.abort();
                        s.android_fling_y.abort();
                        s.pending_android_vel_x = None;
                        s.pending_android_vel_y = None;
                        if !s.initial_layout_settled
                            || reduce_motion
                            || (curr - target).abs() <= 0.5
                        {
                            s.clear_reveal();
                            if axis_x {
                                s.precise_offset_x = f64::from(target);
                                s.raw_offset_x = f64::from(target);
                            } else {
                                s.precise_offset_y = f64::from(target);
                                s.raw_offset_y = f64::from(target);
                            }
                        } else {
                            s.keyboard_reveal_active = false;
                            let (tx, ty) = if axis_x {
                                (target, s.precise_offset_y as f32)
                            } else {
                                (s.precise_offset_x as f32, target)
                            };
                            s.reveal = Some(RevealAnim {
                                start_x: s.precise_offset_x as f32,
                                start_y: s.precise_offset_y as f32,
                                target_x: tx,
                                target_y: ty,
                                elapsed: 0.0,
                                duration: anim_duration,
                            });
                            stats.owes_time = true;
                        }
                        s.sync_public_offset();
                        s.sync_public_velocity();
                    }
                }

                if snap_mode != ScrollSnapMode::None && s.reported_snap_index.is_none() {
                    let stops = cached_stops.take().unwrap_or_else(|| {
                        Self::collect_snap_stops(
                            s.owner_node,
                            snap_mode,
                            s.snap_align,
                            axis_x,
                            vp_ext,
                            max_s,
                            tree,
                            layout,
                        )
                    });
                    if !stops.is_empty() {
                        let curr = if axis_x {
                            s.precise_offset_x as f32
                        } else {
                            s.precise_offset_y as f32
                        };
                        s.reported_snap_index =
                            Some(Self::nearest_stop_index(&stops, curr, 0.0) as u32);
                    }
                    cached_stops = Some(stops);
                }

                if !pending_mount_deferred {
                    let ready = if snap_mode != ScrollSnapMode::None {
                        cached_stops
                            .as_ref()
                            .map_or_else(
                                || {
                                    !Self::collect_snap_stops(
                                        s.owner_node,
                                        snap_mode,
                                        s.snap_align,
                                        axis_x,
                                        vp_ext,
                                        max_s,
                                        tree,
                                        layout,
                                    )
                                    .is_empty()
                                },
                                |v| !v.is_empty(),
                            )
                    } else {
                        true
                    };
                    if ready {
                        s.initial_layout_settled = true;
                    }
                }
            }

            // Collect deferred pointer-cancel snaps and tick wheel-idle snap timers.
            if s.pending_snap_after_cancel {
                s.pending_snap_after_cancel = false;
                if s.is_snapping_enabled() && !s.active_drag && !s.touch_holding {
                    snap_ids_to_latch.push(ScrollId(scroll_idx as u32));
                }
            }
            if let Some(rem) = s.wheel_snap_idle_s {
                if s.active_drag || s.touch_holding || !s.is_snapping_enabled() {
                    s.wheel_snap_idle_s = None;
                } else {
                    let next = rem - dt_pos;
                    if next <= 0.0 {
                        s.wheel_snap_idle_s = None;
                        snap_ids_to_latch.push(ScrollId(scroll_idx as u32));
                    } else {
                        s.wheel_snap_idle_s = Some(next);
                        stats.owes_time = true;
                    }
                }
            }

            // Step animated reveal, closed-form inertial deceleration / bounce-back,
            // and IVP snap spring when not actively dragging.
            if !s.active_drag {
                let max_x = f64::from(s.max_scroll_x());
                let max_y = f64::from(s.max_scroll_y());

                if let Some(mut anim) = s.reveal {
                    if s.pending_clear_keyboard_inset {
                        let uninset_max_y = (s.content_height - s.viewport_height).max(0.0);
                        anim.target_y = anim.target_y.min(uninset_max_y);
                    }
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
                    let p = if platform == ScrollPlatform::Android {
                        android_viscous_fluid_curve(u)
                    } else {
                        ios_content_offset_curve(u)
                    };
                    if p >= 1.0 || no_remaining_travel {
                        s.clear_reveal();
                        let settled_max_x = f64::from(s.max_scroll_x());
                        let settled_max_y = f64::from(s.max_scroll_y());
                        s.precise_offset_x = f64::from(anim.target_x).clamp(0.0, settled_max_x);
                        s.precise_offset_y = f64::from(anim.target_y).clamp(0.0, settled_max_y);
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
                } else if s.snap_spring_x.is_some() || s.snap_spring_y.is_some() {
                    let elastic = s.is_elastic();
                    if let Some(mut spring) = s.snap_spring_x {
                        spring.target = spring.target.clamp(0.0, max_x);
                        spring.elapsed += f64::from(dt_pos);
                        let (x, v) = crate::motion::spring_eval_ivp(
                            spring.omega0,
                            spring.zeta,
                            spring.x0,
                            spring.v0,
                            spring.elapsed,
                        );
                        if spring.elapsed >= spring.rest_time
                            || (x.abs() <= SNAP_SETTLE_POS_EPS && v.abs() <= SNAP_SETTLE_VEL_EPS)
                        {
                            s.precise_offset_x = spring.target;
                            s.raw_offset_x = spring.target;
                            s.vel_ms_x = 0.0;
                            s.snap_spring_x = None;
                            s.snap_target_x = None;
                        } else {
                            let next = spring.target + x;
                            s.precise_offset_x = if elastic { next } else { next.clamp(0.0, max_x) };
                            s.raw_offset_x = s.precise_offset_x;
                            s.vel_ms_x = v * 0.001;
                            s.snap_spring_x = Some(spring);
                            s.snap_target_x = Some(spring.target as f32);
                            stats.owes_time = true;
                        }
                    }
                    if let Some(mut spring) = s.snap_spring_y {
                        spring.target = spring.target.clamp(0.0, max_y);
                        spring.elapsed += f64::from(dt_pos);
                        let (x, v) = crate::motion::spring_eval_ivp(
                            spring.omega0,
                            spring.zeta,
                            spring.x0,
                            spring.v0,
                            spring.elapsed,
                        );
                        if spring.elapsed >= spring.rest_time
                            || (x.abs() <= SNAP_SETTLE_POS_EPS && v.abs() <= SNAP_SETTLE_VEL_EPS)
                        {
                            s.precise_offset_y = spring.target;
                            s.raw_offset_y = spring.target;
                            s.vel_ms_y = 0.0;
                            s.snap_spring_y = None;
                            s.snap_target_y = None;
                        } else {
                            let next = spring.target + x;
                            s.precise_offset_y = if elastic { next } else { next.clamp(0.0, max_y) };
                            s.raw_offset_y = s.precise_offset_y;
                            s.vel_ms_y = v * 0.001;
                            s.snap_spring_y = Some(spring);
                            s.snap_target_y = Some(spring.target as f32);
                            stats.owes_time = true;
                        }
                    }
                    s.is_decelerating = false;
                    s.sync_public_offset();
                    s.sync_public_velocity();
                } else if s.is_decelerating && platform == ScrollPlatform::Android {
                    // Materialize any deferred `PROP_SCROLL_VELOCITY_*` flings now that layout
                    // extents (`max_x`, `max_y`) have been refreshed.
                    if let Some(vx) = s.pending_android_vel_x.take() {
                        if s.direction.allows_x() && max_x > IOS_CAN_SCROLL_EPSILON {
                            s.android_fling_x.start(s.precise_offset_x, vx, 0.0, max_x);
                        } else {
                            s.android_fling_x.abort();
                            s.vel_ms_x = 0.0;
                            s.precise_offset_x = s.precise_offset_x.clamp(0.0, max_x);
                            s.raw_offset_x = s.precise_offset_x;
                        }
                    }
                    if let Some(vy) = s.pending_android_vel_y.take() {
                        if s.direction.allows_y() && max_y > IOS_CAN_SCROLL_EPSILON {
                            s.android_fling_y.start(s.precise_offset_y, vy, 0.0, max_y);
                        } else {
                            s.android_fling_y.abort();
                            s.vel_ms_y = 0.0;
                            s.precise_offset_y = s.precise_offset_y.clamp(0.0, max_y);
                            s.raw_offset_y = s.precise_offset_y;
                        }
                    }

                    let dt_s = f64::from(dt_pos);
                    if dt_s > 0.0 {
                        let elastic = s.is_elastic();
                        if s.direction.allows_x()
                            && s.android_fling_x.active
                            && max_x > IOS_CAN_SCROLL_EPSILON
                        {
                            let destretch_x = (s.edge_left.distance.max(s.edge_right.distance))
                                * f64::from(s.viewport_width)
                                / ANDROID_FLING_DESTRETCH_FACTOR;
                            let step_min_x = -destretch_x;
                            let step_max_x = max_x + destretch_x;
                            let (delta_x, vel_dp_s, impact) =
                                s.android_fling_x.step(dt_s, step_min_x, step_max_x);
                            let rem_x = consume_android_fling_in_stretch(
                                delta_x,
                                f64::from(s.viewport_width),
                                &mut s.edge_left,
                                &mut s.edge_right,
                            );
                            s.precise_offset_x = (s.precise_offset_x + rem_x).clamp(0.0, max_x);
                            s.raw_offset_x = s.precise_offset_x;
                            s.vel_ms_x = vel_dp_s * 0.001;
                            let hit_shrunk_max = vel_dp_s > 0.0
                                && s.precise_offset_x >= max_x - 1e-3
                                && s.android_fling_x.final_pos > step_max_x + 1e-3
                                && s.edge_left.is_finished();
                            let hit_shrunk_min = vel_dp_s < 0.0
                                && s.precise_offset_x <= 1e-3
                                && s.android_fling_x.final_pos < step_min_x - 1e-3
                                && s.edge_right.is_finished();
                            if hit_shrunk_max || hit_shrunk_min {
                                s.android_fling_x.abort();
                                s.vel_ms_x = 0.0;
                            }
                            if let Some((edge_sign, impact_speed)) = impact
                                && elastic
                                && max_x > IOS_CAN_SCROLL_EPSILON
                            {
                                if edge_sign < 0 && s.precise_offset_x <= 1e-3 {
                                    s.edge_left.on_absorb(impact_speed, pixel_scale);
                                } else if edge_sign > 0 && s.precise_offset_x >= max_x - 1e-3 {
                                    s.edge_right.on_absorb(impact_speed, pixel_scale);
                                }
                            }
                            if !s.android_fling_x.active {
                                s.edge_left.on_release();
                                s.edge_right.on_release();
                            }
                        } else {
                            s.android_fling_x.abort();
                            s.vel_ms_x = 0.0;
                            s.precise_offset_x = s.precise_offset_x.clamp(0.0, max_x);
                            s.raw_offset_x = s.precise_offset_x;
                            s.edge_left.on_release();
                            s.edge_right.on_release();
                        }

                        if s.direction.allows_y()
                            && s.android_fling_y.active
                            && max_y > IOS_CAN_SCROLL_EPSILON
                        {
                            let destretch_y = (s.edge_top.distance.max(s.edge_bottom.distance))
                                * f64::from(s.viewport_height)
                                / ANDROID_FLING_DESTRETCH_FACTOR;
                            let step_min_y = -destretch_y;
                            let step_max_y = max_y + destretch_y;
                            let (delta_y, vel_dp_s, impact) =
                                s.android_fling_y.step(dt_s, step_min_y, step_max_y);
                            let rem_y = consume_android_fling_in_stretch(
                                delta_y,
                                f64::from(s.viewport_height),
                                &mut s.edge_top,
                                &mut s.edge_bottom,
                            );
                            s.precise_offset_y = (s.precise_offset_y + rem_y).clamp(0.0, max_y);
                            s.raw_offset_y = s.precise_offset_y;
                            s.vel_ms_y = vel_dp_s * 0.001;
                            let hit_shrunk_max = vel_dp_s > 0.0
                                && s.precise_offset_y >= max_y - 1e-3
                                && s.android_fling_y.final_pos > step_max_y + 1e-3
                                && s.edge_top.is_finished();
                            let hit_shrunk_min = vel_dp_s < 0.0
                                && s.precise_offset_y <= 1e-3
                                && s.android_fling_y.final_pos < step_min_y - 1e-3
                                && s.edge_bottom.is_finished();
                            if hit_shrunk_max || hit_shrunk_min {
                                s.android_fling_y.abort();
                                s.vel_ms_y = 0.0;
                            }
                            if let Some((edge_sign, impact_speed)) = impact
                                && elastic
                                && max_y > IOS_CAN_SCROLL_EPSILON
                            {
                                if edge_sign < 0 && s.precise_offset_y <= 1e-3 {
                                    s.edge_top.on_absorb(impact_speed, pixel_scale);
                                } else if edge_sign > 0 && s.precise_offset_y >= max_y - 1e-3 {
                                    s.edge_bottom.on_absorb(impact_speed, pixel_scale);
                                }
                            }
                            if !s.android_fling_y.active {
                                s.edge_top.on_release();
                                s.edge_bottom.on_release();
                            }
                        } else {
                            s.android_fling_y.abort();
                            s.vel_ms_y = 0.0;
                            s.precise_offset_y = s.precise_offset_y.clamp(0.0, max_y);
                            s.raw_offset_y = s.precise_offset_y;
                            s.edge_top.on_release();
                            s.edge_bottom.on_release();
                        }

                        s.is_decelerating = s.android_fling_x.active || s.android_fling_y.active;
                        if s.is_decelerating {
                            stats.owes_time = true;
                        }
                    } else {
                        s.is_decelerating = s.android_fling_x.active || s.android_fling_y.active;
                        if s.is_decelerating {
                            stats.owes_time = true;
                        }
                    }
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
                        s.recompute_decelerating(ScrollPlatform::Ios);
                        if s.is_decelerating {
                            stats.owes_time = true;
                        }
                    }
                    s.sync_public_offset();
                    s.sync_public_velocity();
                } else if !s.touch_holding {
                    // Stationary scroll: re-clamp cleanly if content shrank so the page
                    // is never left stranded past its end (skipped while a finger holds
                    // a caught overscrolled view before slop or lift).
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
                if platform == ScrollPlatform::Android {
                    let dt_s = f64::from(dt_pos);
                    let vw = f64::from(s.viewport_width);
                    let vh = f64::from(s.viewport_height);
                    let left_active = s.edge_left.step(dt_s, vw, pixel_scale);
                    let right_active = s.edge_right.step(dt_s, vw, pixel_scale);
                    let top_active = s.edge_top.step(dt_s, vh, pixel_scale);
                    let bottom_active = s.edge_bottom.step(dt_s, vh, pixel_scale);
                    if left_active || right_active || top_active || bottom_active {
                        stats.owes_time = true;
                    }
                }
            } else {
                s.clear_reveal();
                if !s.moved_this_frame && dt_pos > 0.0 {
                    s.velocity_estimator.record_idle_frame(f64::from(dt_pos));
                    s.impulse_tracker.record_idle_frame(f64::from(dt_pos));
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

            // Apply or clear Android `EdgeEffect` edge-anchored content stretch on
            // `s.owner_node`'s children (viewport box and overflow clip remain unscaled).
            let stretch_mat = if platform == ScrollPlatform::Android {
                let (vx, vy) = s.android_stretch_vector();
                android_stretch_matrix(
                    f64::from(vx),
                    f64::from(vy),
                    s.viewport_width,
                    s.viewport_height,
                )
            } else {
                None
            };
            if transforms.set_child_transform(s.owner_node, stretch_mat) {
                let mut child = tree.first_child(s.owner_node);
                while child.is_some() {
                    if tree.kind(child).participates_in_transform_tree() {
                        tree.mark_dirty(child, DirtyBits::WORLD_TRANSFORM);
                        stats.offsets_applied = stats.offsets_applied.saturating_add(1);
                    }
                    child = tree.next_sibling(child);
                }
            }
        }
        for sid in snap_ids_to_latch {
            self.latch_snap_after_catch(sid, tree, layout);
            if let Some(s) = self.scrolls.get(sid.as_usize())
                && s.is_moving()
            {
                stats.owes_time = true;
            }
        }

        // Advance `DragSource` spring-back / throw fly-off animations and apply
        // live additive `(drag_x, drag_y)` offsets to `TransformTable` without
        // clobbering authored `translate=`.
        let dt_f64 = f64::from(dt_pos);
        for d in &mut self.drags {
            if !d.alive || !d.is_drag_source || !tree.is_idx_alive(d.owner_node) {
                continue;
            }
            let hidden = tree.any_in_ancestry_has_flag(
                d.owner_node,
                NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0),
            );
            if hidden {
                if d.active || d.is_animating() || d.offset_x != 0.0 || d.offset_y != 0.0 {
                    d.reset_live_state();
                    if transforms.set_drag_offset(d.owner_node, 0.0, 0.0) {
                        tree.mark_dirty(d.owner_node, DirtyBits::LOCAL_TRANSFORM);
                        stats.offsets_applied = stats.offsets_applied.saturating_add(1);
                    }
                }
                continue;
            }
            if d.active {
                if !d.moved_this_frame && dt_pos > 0.0 {
                    d.vel_estimator.record_idle_frame(dt_f64);
                    d.impulse_tracker.record_idle_frame(dt_f64);
                }
                d.moved_this_frame = false;
            } else {
                match &mut d.anim {
                    DragAnim::None => {}
                    DragAnim::SpringBackIvp {
                        omega0,
                        zeta,
                        x0,
                        vx0,
                        y0,
                        vy0,
                        elapsed,
                        rest_time,
                        ..
                    } => {
                        *elapsed += dt_f64;
                        if *elapsed >= *rest_time {
                            d.offset_x = 0.0;
                            d.offset_y = 0.0;
                            d.presented = 0.0;
                            d.raw_delta = 0.0;
                            d.anim = DragAnim::None;
                        } else {
                            let (nx, _) = spring_eval_ivp(*omega0, *zeta, *x0, *vx0, *elapsed);
                            let (ny, _) = spring_eval_ivp(*omega0, *zeta, *y0, *vy0, *elapsed);
                            d.offset_x = nx as f32;
                            d.offset_y = ny as f32;
                            d.presented = if d.axis == 1 { d.offset_x } else { d.offset_y };
                            d.raw_delta = d.raw_from_presented(d.presented);
                            stats.owes_time = true;
                        }
                    }
                    DragAnim::SpringBackTimed {
                        start_x,
                        start_y,
                        elapsed,
                        duration,
                        interp,
                        ..
                    } => {
                        *elapsed += dt_pos;
                        if *elapsed >= *duration || *duration <= 0.0 {
                            d.offset_x = 0.0;
                            d.offset_y = 0.0;
                            d.presented = 0.0;
                            d.raw_delta = 0.0;
                            d.anim = DragAnim::None;
                        } else {
                            let factor = (*elapsed / *duration).clamp(0.0, 1.0);
                            let progress = match interp {
                                Some(i) => i.evaluate(factor, *duration),
                                None => factor,
                            };
                            let rem = 1.0 - progress;
                            d.offset_x = *start_x * rem;
                            d.offset_y = *start_y * rem;
                            d.presented = if d.axis == 1 { d.offset_x } else { d.offset_y };
                            d.raw_delta = d.raw_from_presented(d.presented);
                            stats.owes_time = true;
                        }
                    }
                    DragAnim::FlyOff {
                        start_x,
                        start_y,
                        vx,
                        vy,
                        elapsed,
                        duration,
                    } => {
                        *elapsed += dt_f64;
                        let dur = (*duration).max(1e-4);
                        if *elapsed >= dur {
                            let leaving =
                                tree.any_in_ancestry_has_flag(d.owner_node, NodeFlags::LEAVING);
                            if leaving {
                                let t = dur;
                                let (nx, ny) = if d.axis == 1 {
                                    (*start_x + *vx * t, *start_y + *vy * t * 0.7)
                                } else {
                                    (*start_x + *vx * t * 0.7, *start_y + *vy * t)
                                };
                                d.offset_x = nx as f32;
                                d.offset_y = ny as f32;
                                d.presented = if d.axis == 1 { d.offset_x } else { d.offset_y };
                                d.raw_delta = d.presented;
                            } else {
                                d.offset_x = 0.0;
                                d.offset_y = 0.0;
                                d.presented = 0.0;
                                d.raw_delta = 0.0;
                            }
                            d.anim = DragAnim::None;
                        } else {
                            let t = *elapsed;
                            let u = (t / dur).clamp(0.0, 1.0);
                            let (nx, ny) = if d.axis == 1 {
                                (*start_x + *vx * t, *start_y + *vy * t * (1.0 - 0.3 * u))
                            } else {
                                (*start_x + *vx * t * (1.0 - 0.3 * u), *start_y + *vy * t)
                            };
                            d.offset_x = nx as f32;
                            d.offset_y = ny as f32;
                            d.presented = if d.axis == 1 { d.offset_x } else { d.offset_y };
                            d.raw_delta = d.presented;
                            stats.owes_time = true;
                        }
                    }
                }
            }

            if transforms.set_drag_offset(d.owner_node, d.offset_x, d.offset_y) {
                tree.mark_dirty(d.owner_node, DirtyBits::LOCAL_TRANSFORM);
                stats.offsets_applied = stats.offsets_applied.saturating_add(1);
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
            && s.snap_spring_x.is_none()
            && s.snap_spring_y.is_none()
            && s.snap_target_x.is_none()
            && s.snap_target_y.is_none()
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
        s.clear_snap();
        s.clear_reveal();
        s.reset_android_state();
        Some(true)
    }

    /// Update only the horizontal content offset `offset_x` without cancelling
    /// perpendicular vertical flings or reveals (used by single-line text caret tracking).
    pub fn set_content_offset_x(&mut self, id: ScrollId, offset_x: f32) -> Option<bool> {
        let platform = self.platform;
        let s = self.scrolls.get_mut(id.as_usize()).filter(|s| s.alive)?;
        if !s.direction.allows_x() {
            return Some(false);
        }
        if (s.offset_x - offset_x).abs() <= 1e-4 {
            return Some(false);
        }
        s.precise_offset_x = f64::from(offset_x);
        s.raw_offset_x = f64::from(offset_x);
        s.offset_x = offset_x;
        s.vel_ms_x = 0.0;
        s.velocity_x = 0.0;
        s.android_fling_x.abort();
        s.pending_android_vel_x = None;
        s.edge_left.reset();
        s.edge_right.reset();
        s.clear_snap_x();
        s.recompute_decelerating(platform);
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
                s.keyboard_reveal_active = false;
                if s.pending_clear_keyboard_inset {
                    s.keyboard_bottom_inset = 0.0;
                    s.pending_clear_keyboard_inset = false;
                }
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
            if let Some(spring_x) = s.snap_spring_x.take() {
                let nx = (spring_x.target as f32).clamp(0.0, s.max_scroll_x());
                s.precise_offset_x = f64::from(nx);
                s.raw_offset_x = f64::from(nx);
                s.offset_x = nx;
                s.vel_ms_x = 0.0;
                s.velocity_x = 0.0;
                s.snap_target_x = None;
                s.is_decelerating = false;
                snapped = true;
            }
            if let Some(spring_y) = s.snap_spring_y.take() {
                let ny = (spring_y.target as f32).clamp(0.0, s.max_scroll_y());
                s.precise_offset_y = f64::from(ny);
                s.raw_offset_y = f64::from(ny);
                s.offset_y = ny;
                s.vel_ms_y = 0.0;
                s.velocity_y = 0.0;
                s.snap_target_y = None;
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
        let platform = self.platform;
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
            s.clear_snap();
            s.reset_android_state();
            s.clear_reveal();
            if reduce_motion || !s.is_elastic() {
                s.precise_offset_x = f64::from(target_x);
                s.precise_offset_y = f64::from(target_y);
                s.raw_offset_x = f64::from(target_x);
                s.raw_offset_y = f64::from(target_y);
                s.offset_x = target_x;
                s.offset_y = target_y;
            } else {
                s.reveal = Some(RevealAnim {
                    start_x: s.offset_x,
                    start_y: s.offset_y,
                    target_x,
                    target_y,
                    elapsed: 0.0,
                    duration: if platform == ScrollPlatform::Android {
                        ANDROID_CONTENT_OFFSET_ANIM_DURATION_S
                    } else {
                        IOS_CONTENT_OFFSET_ANIM_DURATION_S
                    },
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

        let platform = self.platform;
        let mut any_moved = false;
        let mut cursor = tree.parent(target);
        while cursor.is_some() {
            if let Some(sid) = self.box_to_scroll.get(&cursor)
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
                    s.clear_snap();
                    s.reset_android_state();
                    s.clear_reveal();
                    if reduce_motion {
                        s.precise_offset_x = f64::from(target_x);
                        s.precise_offset_y = f64::from(target_y);
                        s.raw_offset_x = f64::from(target_x);
                        s.raw_offset_y = f64::from(target_y);
                        s.offset_x = target_x;
                        s.offset_y = target_y;
                    } else {
                        s.reveal = Some(RevealAnim {
                            start_x: s.offset_x,
                            start_y: s.offset_y,
                            target_x,
                            target_y,
                            elapsed: 0.0,
                            duration: if platform == ScrollPlatform::Android {
                                ANDROID_CONTENT_OFFSET_ANIM_DURATION_S
                            } else {
                                IOS_CONTENT_OFFSET_ANIM_DURATION_S
                            },
                        });
                    }
                    any_moved = true;
                } else if s.reveal.is_some() {
                    s.clear_reveal();
                }
            }
            cursor = tree.parent(cursor);
        }
        any_moved
    }

    /// Compute a scroll-invariant geometry signature for `focused_node` and its
    /// enclosing vertical scrollers. Changes when the focused input or any
    /// enclosing viewport translates, resizes, or changes content extent, while
    /// remaining invariant under vertical scroll offset changes.
    pub fn keyboard_avoidance_key(
        &self,
        focused_node: Option<NodeIdx>,
        artboard_height: f32,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
    ) -> Option<KeyboardAvoidanceKey> {
        use nux_kernels::math::vec2d::Vec2D;
        #[inline]
        fn q(v: f32) -> i64 {
            if v.is_finite() {
                (f64::from(v) * 100.0).round() as i64
            } else {
                0
            }
        }
        #[inline]
        fn transformed_y_bounds(world: Mat2D, x0: f32, y0: f32, x1: f32, y1: f32) -> (f32, f32) {
            let p0 = world * Vec2D::new(x0, y0);
            let p1 = world * Vec2D::new(x1, y0);
            let p2 = world * Vec2D::new(x1, y1);
            let p3 = world * Vec2D::new(x0, y1);
            (
                p0.y.min(p1.y).min(p2.y).min(p3.y),
                p0.y.max(p1.y).max(p2.y).max(p3.y),
            )
        }

        let target_node = focused_node.filter(|&node| {
            tree.is_idx_alive(node)
                && (tree.kind(node) == NodeKind::TextInput || tree.kind(node).is_layout_box())
        })?;
        let mut active_chain: Vec<ScrollId> = Vec::new();
        let mut cursor = tree.parent(target_node);
        while cursor.is_some() {
            if let Some(sid) = self.box_to_scroll.get(&cursor)
                && let Some(s) = self.scrolls.get(sid.as_usize())
                && s.alive
                && s.direction.allows_y()
            {
                active_chain.push(sid);
            }
            cursor = tree.parent(cursor);
        }
        if active_chain.is_empty() {
            return None;
        }
        let innermost_owner_node = self.scrolls.get(active_chain[0].as_usize())?.owner_node;
        let input_box_node = self.keyboard_input_box_node(target_node, innermost_owner_node, tree);
        let t_world = transforms.world(input_box_node);
        let t_rect = if tree.kind(input_box_node).is_layout_box() {
            layout.solved_rect(BoxId(tree.payload(input_box_node)))
        } else {
            layout.leaf_solved_rect(input_box_node)
        };
        let (t_min_y, t_max_y) =
            transformed_y_bounds(t_world, 0.0, 0.0, t_rect.width, t_rect.height);

        let mut scroll_shifts: Vec<f32> = Vec::with_capacity(active_chain.len());
        let mut raw_vps: Vec<(f32, f32, f32, f32)> = Vec::with_capacity(active_chain.len());
        for &sid in &active_chain {
            let s = self.scrolls.get(sid.as_usize())?;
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
            let (v_min_y, v_max_y) = transformed_y_bounds(
                v_world,
                bl,
                bt,
                (v_rect.width - br).max(bl),
                (v_rect.height - bb).max(bt),
            );
            let owner_world = transforms.world(s.owner_node);
            let axis_y =
                (owner_world * Vec2D::new(0.0, 1.0)) - (owner_world * Vec2D::new(0.0, 0.0));
            let displayed_y = if s.last_applied_y.is_finite() {
                s.last_applied_y
            } else {
                s.offset_y
            };
            scroll_shifts.push(displayed_y * axis_y.y);
            raw_vps.push((v_min_y, v_max_y, s.content_height, s.viewport_height));
        }

        let total_scroll_shift: f32 = scroll_shifts.iter().copied().sum();
        let mut viewports = Vec::with_capacity(raw_vps.len());
        for (i, &(v_min_y, v_max_y, content_h, viewport_h)) in raw_vps.iter().enumerate() {
            let outer_shift: f32 = scroll_shifts[i + 1..].iter().copied().sum();
            viewports.push((
                q(v_min_y + outer_shift),
                q(v_max_y + outer_shift),
                q(content_h),
                q(viewport_h),
            ));
        }
        Some(KeyboardAvoidanceKey {
            artboard_height: q(artboard_height),
            input_min_y: q(t_min_y + total_scroll_shift),
            input_max_y: q(t_max_y + total_scroll_shift),
            viewports,
        })
    }

    fn keyboard_input_box_node(
        &self,
        target_node: NodeIdx,
        innermost_owner_node: NodeIdx,
        tree: &TreeTable,
    ) -> NodeIdx {
        if tree.kind(target_node) == NodeKind::TextInput {
            let p1 = tree.parent(target_node);
            let p2 = if p1.is_some() { tree.parent(p1) } else { NodeIdx::NONE };
            let p3 = if p2.is_some() { tree.parent(p2) } else { NodeIdx::NONE };
            let is_horiz_scroll = |n: NodeIdx| {
                n.is_some()
                    && n != innermost_owner_node
                    && self
                        .box_to_scroll
                        .get(&n)
                        .and_then(|id| self.scrolls.get(id.as_usize()))
                        .is_some_and(|s| s.alive && s.direction.allows_x() && !s.direction.allows_y())
            };
            if is_horiz_scroll(p2)
                && p3.is_some()
                && p3 != innermost_owner_node
                && tree.kind(p3).is_layout_box()
            {
                p3
            } else if is_horiz_scroll(p1)
                && p2.is_some()
                && p2 != innermost_owner_node
                && tree.kind(p2).is_layout_box()
            {
                p2
            } else if p1.is_some()
                && p1 != innermost_owner_node
                && tree.kind(p1).is_layout_box()
            {
                p1
            } else {
                target_node
            }
        } else {
            target_node
        }
    }

    /// Returns `true` iff any alive scroller currently holds a temporary keyboard bottom inset
    /// or an in-flight automatic keyboard reveal.
    pub fn has_active_keyboard_inset(&self) -> bool {
        self.scrolls
            .iter()
            .any(|s| s.alive && (s.keyboard_bottom_inset > 0.0 || s.keyboard_reveal_active))
    }

    /// Automatic `<scroll>` keyboard avoidance:
    /// 1. Phase 1 (inner-to-outer) uses each enclosing vertical scroller's natural scroll
    ///    capacity first so inner lists scroll their own content before moving outer scrollers.
    /// 2. Phase 2 (outer-to-inner) resolves each scroller's final viewport position after outer
    ///    scroll shifts, computes its exact final `keyboard_bottom_inset` overlap against
    ///    `keyboard_top_y`, and allocates any remaining vertical reveal across the chain without
    ///    multi-frame nested-scroller oscillation.
    /// 3. Restores `keyboard_bottom_inset = 0` and cancels in-flight keyboard reveals when focus
    ///    clears or the keyboard dismisses, leaving user/script-initiated scroll reveals intact.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_keyboard_avoidance(
        &mut self,
        focused_node: Option<NodeIdx>,
        keyboard_inset_height: f32,
        artboard_height: f32,
        clearance: f32,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        reduce_motion: bool,
    ) -> bool {
        use nux_kernels::math::vec2d::Vec2D;
        #[inline]
        fn transformed_y_bounds(world: Mat2D, x0: f32, y0: f32, x1: f32, y1: f32) -> (f32, f32) {
            let p0 = world * Vec2D::new(x0, y0);
            let p1 = world * Vec2D::new(x1, y0);
            let p2 = world * Vec2D::new(x1, y1);
            let p3 = world * Vec2D::new(x0, y1);
            let min_y = p0.y.min(p1.y).min(p2.y).min(p3.y);
            let max_y = p0.y.max(p1.y).max(p2.y).max(p3.y);
            (min_y, max_y)
        }
        #[inline]
        fn desired_delta_world(
            t_min_y: f32,
            t_max_y: f32,
            v_min_y: f32,
            v_max_y: f32,
            keyboard_top_y: f32,
            clearance: f32,
        ) -> f32 {
            let clamped_bottom = v_max_y.min(keyboard_top_y);
            let available_h = (clamped_bottom - v_min_y).max(0.0);
            let target_h = (t_max_y - t_min_y).max(0.0);
            let eff_clearance = clearance.min(((available_h - target_h) * 0.5).max(0.0));
            let visible_bottom = (clamped_bottom - eff_clearance).max(v_min_y);
            let visible_top = v_min_y + eff_clearance;
            if target_h >= available_h {
                t_min_y - v_min_y
            } else if t_max_y > visible_bottom {
                t_max_y - visible_bottom
            } else if t_min_y < visible_top {
                t_min_y - visible_top
            } else {
                0.0
            }
        }

        let platform = self.platform;
        let kb_h = if keyboard_inset_height.is_finite() {
            keyboard_inset_height.max(0.0)
        } else {
            0.0
        };
        let valid_target = focused_node.filter(|&node| {
            tree.is_idx_alive(node)
                && (tree.kind(node) == NodeKind::TextInput || tree.kind(node).is_layout_box())
        });
        let mut active_chain: Vec<ScrollId> = Vec::new();
        if kb_h > 0.0
            && let Some(target_node) = valid_target
        {
            let mut cursor = tree.parent(target_node);
            while cursor.is_some() {
                if let Some(sid) = self.box_to_scroll.get(&cursor)
                    && let Some(s) = self.scrolls.get(sid.as_usize())
                    && s.alive
                    && s.direction.allows_y()
                {
                    active_chain.push(sid);
                }
                cursor = tree.parent(cursor);
            }
        }

        let mut any_changed = false;

        // Clear temporary keyboard inset and/or active keyboard reveal on any non-active scroller.
        for (idx, s) in self.scrolls.iter_mut().enumerate() {
            if !s.alive || active_chain.contains(&ScrollId(idx as u32)) {
                continue;
            }
            if s.keyboard_bottom_inset > 0.0 {
                let restored_max_y = (s.content_height - s.viewport_height).max(0.0);
                // Compare actual current `s.offset_y` against `restored_max_y` so closing the
                // keyboard mid-open stops any unfinished opening reveal instead of scrolling
                // further down toward `restored_max_y`.
                if s.offset_y > restored_max_y + 1e-4 {
                    let target_x = s.target_offset_x().clamp(0.0, s.max_scroll_x());
                    let preserved_user_target_y = if !s.keyboard_reveal_active {
                        s.reveal.map(|r| r.target_y.clamp(0.0, restored_max_y))
                    } else {
                        None
                    };
                    let desired_target_y = preserved_user_target_y.unwrap_or(restored_max_y);
                    s.vel_ms_y = 0.0;
                    s.velocity_y = 0.0;
                    s.is_decelerating = false;
                    s.clear_snap_y();
                    s.reset_android_state();
                    if reduce_motion {
                        s.keyboard_bottom_inset = 0.0;
                        s.pending_clear_keyboard_inset = false;
                        s.keyboard_reveal_active = false;
                        s.precise_offset_y = f64::from(desired_target_y);
                        s.raw_offset_y = f64::from(desired_target_y);
                        s.offset_y = desired_target_y;
                        s.reveal = None;
                    } else if let Some(user_target_y) = preserved_user_target_y {
                        s.pending_clear_keyboard_inset = true;
                        if let Some(ref mut anim) = s.reveal {
                            anim.target_y = user_target_y;
                        }
                    } else {
                        let already_returning = s.pending_clear_keyboard_inset
                            && s.keyboard_reveal_active
                            && s.reveal.is_some_and(|r| (r.target_y - restored_max_y).abs() <= 1e-4);
                        if !already_returning {
                            s.pending_clear_keyboard_inset = true;
                            s.keyboard_reveal_active = true;
                            s.reveal = Some(RevealAnim {
                                start_x: s.offset_x,
                                start_y: s.offset_y,
                                target_x,
                                target_y: restored_max_y,
                                elapsed: 0.0,
                                duration: if platform == ScrollPlatform::Android {
                                    ANDROID_CONTENT_OFFSET_ANIM_DURATION_S
                                } else {
                                    IOS_CONTENT_OFFSET_ANIM_DURATION_S
                                },
                            });
                        }
                    }
                    any_changed = true;
                } else {
                    s.keyboard_bottom_inset = 0.0;
                    s.pending_clear_keyboard_inset = false;
                    if s.keyboard_reveal_active {
                        s.reveal = None;
                        s.keyboard_reveal_active = false;
                    }
                    any_changed = true;
                }
            } else if s.keyboard_reveal_active {
                s.reveal = None;
                s.keyboard_reveal_active = false;
                s.pending_clear_keyboard_inset = false;
                any_changed = true;
            }
        }

        if active_chain.is_empty() {
            return any_changed;
        }
        let Some(target_node) = valid_target else {
            return any_changed;
        };
        let Some(innermost_owner_node) = self
            .scrolls
            .get(active_chain[0].as_usize())
            .filter(|s| s.alive)
            .map(|s| s.owner_node)
        else {
            return any_changed;
        };

        let input_box_node =
            self.keyboard_input_box_node(target_node, innermost_owner_node, tree);

        let t_world = transforms.world(input_box_node);
        let t_rect = if tree.kind(input_box_node).is_layout_box() {
            layout.solved_rect(BoxId(tree.payload(input_box_node)))
        } else {
            layout.leaf_solved_rect(input_box_node)
        };
        let (base_t_min_y, base_t_max_y) =
            transformed_y_bounds(t_world, 0.0, 0.0, t_rect.width, t_rect.height);
        let keyboard_top_y = (artboard_height - kb_h).max(0.0);

        struct ChainPlan {
            sid: ScrollId,
            v_min_y: f32,
            v_max_y: f32,
            /// Signed world-Y displacement per +1 local scroll unit (`0.0` when near-horizontal).
            proj_y: f32,
            displayed_y: f32,
            base_max_y: f32,
            content_height: f32,
            viewport_height: f32,
            planned_y: f32,
            planned_inset: f32,
            needed_move: bool,
        }

        let mut chain: Vec<ChainPlan> = Vec::with_capacity(active_chain.len());
        for sid in active_chain {
            let Some(s) = self.scrolls.get(sid.as_usize()).filter(|s| s.alive) else {
                continue;
            };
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
            let (v_min_y, v_max_y) = transformed_y_bounds(
                v_world,
                bl,
                bt,
                (v_rect.width - br).max(bl),
                (v_rect.height - bb).max(bt),
            );
            let owner_world = transforms.world(s.owner_node);
            let axis_y =
                (owner_world * Vec2D::new(0.0, 1.0)) - (owner_world * Vec2D::new(0.0, 0.0));
            let proj_y = if axis_y.y.abs() >= 1e-4 { axis_y.y } else { 0.0 };
            let displayed_y = if s.last_applied_y.is_finite() {
                s.last_applied_y
            } else {
                s.offset_y
            };
            let base_max_y = (s.content_height - s.viewport_height).max(0.0);
            chain.push(ChainPlan {
                sid,
                v_min_y,
                v_max_y,
                proj_y,
                displayed_y,
                base_max_y,
                content_height: s.content_height,
                viewport_height: s.viewport_height,
                planned_y: displayed_y,
                planned_inset: 0.0,
                needed_move: false,
            });
        }

        // Phase 1 (inner-to-outer): spend natural scroll capacity before relying on keyboard insets.
        let mut cur_min_y = base_t_min_y;
        let mut cur_max_y = base_t_max_y;
        for plan in &mut chain {
            if plan.proj_y == 0.0 {
                continue;
            }
            let delta_world = desired_delta_world(
                cur_min_y,
                cur_max_y,
                plan.v_min_y,
                plan.v_max_y,
                keyboard_top_y,
                clearance,
            );
            let natural_cap = plan.base_max_y.max(plan.displayed_y);
            let next_y = (plan.displayed_y + delta_world / plan.proj_y).clamp(0.0, natural_cap);
            if (next_y - plan.displayed_y).abs() > 1e-4 {
                plan.needed_move = true;
            }
            let achieved_world = (next_y - plan.displayed_y) * plan.proj_y;
            plan.planned_y = next_y;
            cur_min_y -= achieved_world;
            cur_max_y -= achieved_world;
        }

        // Phase 2 (outer-to-inner): compute exact post-outer-scroll viewport overlaps and resolve
        // any remaining obscured distance using the exact final `keyboard_bottom_inset`.
        let mut outer_shift_world = 0.0_f32;
        for i in (0..chain.len()).rev() {
            let inner_shift_below: f32 = chain[..i]
                .iter()
                .map(|c| (c.planned_y - c.displayed_y) * c.proj_y)
                .sum();
            let plan = &mut chain[i];
            if plan.proj_y == 0.0 {
                continue;
            }
            let eff_v_min_y = plan.v_min_y - outer_shift_world;
            let eff_v_max_y = plan.v_max_y - outer_shift_world;
            let overlap_world = (eff_v_max_y - keyboard_top_y).max(0.0);
            plan.planned_inset = overlap_world / plan.proj_y.abs();
            let final_max_y =
                (plan.content_height + plan.planned_inset - plan.viewport_height).max(0.0);
            plan.planned_y = plan.planned_y.clamp(0.0, final_max_y);

            let total_shift = outer_shift_world
                + (plan.planned_y - plan.displayed_y) * plan.proj_y
                + inner_shift_below;
            let eff_t_min_y = base_t_min_y - total_shift;
            let eff_t_max_y = base_t_max_y - total_shift;
            let delta_world = desired_delta_world(
                eff_t_min_y,
                eff_t_max_y,
                eff_v_min_y,
                eff_v_max_y,
                keyboard_top_y,
                clearance,
            );
            let next_y = (plan.planned_y + delta_world / plan.proj_y).clamp(0.0, final_max_y);
            if (next_y - plan.displayed_y).abs() > 1e-4 {
                plan.needed_move = true;
            }
            plan.planned_y = next_y;
            outer_shift_world += (plan.planned_y - plan.displayed_y) * plan.proj_y;
        }

        // Commit resolved insets and scroll targets.
        for plan in chain {
            let Some(s) = self.scrolls.get_mut(plan.sid.as_usize()).filter(|s| s.alive) else {
                continue;
            };
            s.pending_clear_keyboard_inset = false;
            if (s.keyboard_bottom_inset - plan.planned_inset).abs() > 1e-4 {
                s.keyboard_bottom_inset = plan.planned_inset;
                any_changed = true;
            }
            let abs_proj = plan.proj_y.abs().max(1e-4);
            let target_y = plan.planned_y.clamp(0.0, s.max_scroll_y());
            let existing_target_y = s.target_offset_y();
            let retarget_tol = if s.keyboard_reveal_active && s.reveal.is_some() {
                (0.5 / abs_proj).max(1e-2)
            } else {
                1e-4
            };

            if !plan.needed_move && (target_y - plan.displayed_y).abs() <= 1e-4 {
                if s.keyboard_reveal_active
                    && let Some(anim) = s.reveal
                    && (anim.target_y - s.offset_y).abs() > (0.5 / abs_proj).max(1e-2)
                {
                    s.reveal = None;
                    s.keyboard_reveal_active = false;
                    any_changed = true;
                }
            } else if (target_y - existing_target_y).abs() > retarget_tol {
                let target_x = s.target_offset_x().clamp(0.0, s.max_scroll_x());
                s.vel_ms_y = 0.0;
                s.velocity_y = 0.0;
                s.is_decelerating = false;
                s.clear_snap_y();
                s.reset_android_state();
                if reduce_motion {
                    s.precise_offset_y = f64::from(target_y);
                    s.raw_offset_y = f64::from(target_y);
                    s.offset_y = target_y;
                    s.reveal = None;
                    s.keyboard_reveal_active = false;
                } else {
                    s.keyboard_reveal_active = true;
                    s.reveal = Some(RevealAnim {
                        start_x: s.offset_x,
                        start_y: s.offset_y,
                        target_x,
                        target_y,
                        elapsed: 0.0,
                        duration: if platform == ScrollPlatform::Android {
                            ANDROID_CONTENT_OFFSET_ANIM_DURATION_S
                        } else {
                            IOS_CONTENT_OFFSET_ANIM_DURATION_S
                        },
                    });
                }
                any_changed = true;
            }
        }
        any_changed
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

    #[test]
    fn android_impulse_velocity_tracker_energy_horizon_and_stop_timeout() {
        // Constant 1000 dp/s over 8 ms samples -> exact 1000 dp/s.
        let mut vt = ImpulseVelocityTracker::new();
        for _ in 0..5 {
            vt.record_sample(0.0, 8.0, 0.008);
        }
        let (vx, vy) = vt.release_velocity(0.0);
        assert_eq!(vx, 0.0);
        assert!((vy - 1000.0).abs() < 1e-6, "expected 1000 dp/s, got {vy}");

        // Accelerating flick: 500 dp/s then 1500 dp/s -> kinetic energy work integration:
        // work0 = 0.5 * 500^2 = 125_000; work1 = 125_000 + (1500 - 500) * 1500 = 1_625_000;
        // v = sqrt(2 * 1_625_000) = sqrt(3_250_000) ~= 1802.7756 dp/s.
        let mut accel = ImpulseVelocityTracker::new();
        accel.record_sample(0.0, 5.0, 0.010);
        accel.record_sample(0.0, 15.0, 0.010);
        let (_, vy_accel) = accel.release_velocity(0.0);
        let expected_accel = (3_250_000.0_f64).sqrt();
        assert!(
            (vy_accel - expected_accel).abs() < 1e-3,
            "expected {expected_accel}, got {vy_accel}"
        );

        // 100 ms horizon discards older slow samples when followed by > 100 ms of fast motion.
        let mut horizon = ImpulseVelocityTracker::new();
        horizon.record_sample(0.0, 1.0, 0.010); // 100 dp/s (will fall outside 100 ms horizon)
        for _ in 0..12 {
            horizon.record_sample(0.0, 10.0, 0.010); // 120 ms at 1000 dp/s
        }
        let (_, vy_horizon) = horizon.release_velocity(0.0);
        assert!(
            (vy_horizon - 1000.0).abs() < 1e-3,
            "samples older than 100 ms must drop out of horizon: {vy_horizon}"
        );

        // 40 ms ASSUME_POINTER_STOPPED_TIME: holding still >= 40 ms before lift zeroes velocity;
        // a single 16 ms frame does not.
        let (_, vy_short_gap) = vt.release_velocity(0.016);
        assert!((vy_short_gap - 1000.0).abs() < 1e-6);
        let (_, vy_stopped) = vt.release_velocity(0.045);
        assert_eq!(
            vy_stopped, 0.0,
            "holding >= 40 ms before lift must zero fling"
        );

        // Inter-sample gap >= 40 ms clears prior history (single remaining anchor -> 0 velocity).
        let mut gap = ImpulseVelocityTracker::new();
        gap.record_sample(0.0, 20.0, 0.010);
        gap.record_sample(0.0, 20.0, 0.050); // >= 40 ms gap resets buffer to 1 sample
        assert_eq!(gap.release_velocity(0.0), (0.0, 0.0));

        // Clamped at MAXIMUM_FLING_VELOCITY = 8000 dp/s.
        let mut extreme = ImpulseVelocityTracker::new();
        extreme.record_sample(0.0, 200.0, 0.010); // 20_000 dp/s
        let (_, vy_max) = extreme.release_velocity(0.0);
        assert_eq!(vy_max, ANDROID_MAX_FLING_VELOCITY_DP_S);
    }

    #[test]
    fn android_spline_fling_distance_duration_and_rate_independence() {
        // Verify AOSP OverScroller.SplineOverScroller formulas at 1000 dp/s and 3000 dp/s.
        let d1000 = android_spline_fling_distance(1000.0);
        let t1000 = android_spline_fling_duration_s(1000.0);
        let d3000 = android_spline_fling_distance(3000.0);
        let t3000 = android_spline_fling_duration_s(3000.0);
        assert!(
            (d1000 - 194.31).abs() < 0.5,
            "1000 dp/s AOSP spline distance expected ~194.31 dp, got {d1000}"
        );
        assert!(
            (t1000 - 0.555).abs() < 0.005,
            "1000 dp/s AOSP spline duration expected ~0.555 s, got {t1000}"
        );
        assert!(
            d3000 > d1000 * 5.0 && t3000 > t1000 * 2.0,
            "3000 dp/s spline should scale superlinearly (d3000={d3000}, t3000={t3000})"
        );

        // Frame-rate independence across 60 Hz, 90 Hz, and 120 Hz.
        let run_fling = |dt_s: f64| -> (f64, f64) {
            let mut f = AndroidSplineFling::default();
            f.start(0.0, 2000.0, 0.0, 100_000.0);
            let mut pos = 0.0;
            let mut elapsed = 0.0;
            while f.active && elapsed < 10.0 {
                let (delta, _, _) = f.step(dt_s, 0.0, 100_000.0);
                pos += delta;
                elapsed += dt_s;
            }
            (pos, elapsed)
        };
        let (p60, t60) = run_fling(1.0 / 60.0);
        let (p90, t90) = run_fling(1.0 / 90.0);
        let (p120, t120) = run_fling(1.0 / 120.0);
        assert!(
            (p60 - p120).abs() < 1e-6 && (p90 - p120).abs() < 1e-6,
            "spline final pos must be frame-rate exact: p60={p60} p90={p90} p120={p120}"
        );
        assert!(
            (t60 - t120).abs() <= 1.0 / 60.0 + 1e-6 && (t90 - t120).abs() <= 1.0 / 60.0 + 1e-6,
            "spline duration must agree within one frame: t60={t60} t90={t90} t120={t120}"
        );

        // Edge clamp via adjustDuration shortens duration and reports non-zero edge impact speed.
        let mut clamped = AndroidSplineFling::default();
        clamped.start(0.0, 3000.0, 0.0, 200.0);
        assert!(clamped.active);
        assert!(clamped.duration_s < clamped.spline_duration_s);
        let mut pos = 0.0;
        let mut impact = None;
        for _ in 0..120 {
            let (delta, _, hit) = clamped.step(1.0 / 120.0, 0.0, 200.0);
            pos += delta;
            if hit.is_some() {
                impact = hit;
                break;
            }
        }
        assert!((pos - 200.0).abs() < 1e-6);
        let (edge_sign, impact_speed) = impact.expect("clamped spline must report edge impact");
        assert_eq!(edge_sign, 1);
        assert!(
            impact_speed > 1000.0,
            "fast fling hitting 200 dp edge must retain high impact speed: {impact_speed}"
        );
    }

    #[test]
    fn android_edge_effect_stretch_spring_and_viscous_fluid_curve() {
        // dampStretchVector: 0 -> 0, 1.0 -> ~0.032, odd symmetry.
        assert_eq!(android_damp_stretch_vector(0.0), 0.0);
        let max_stretch = android_damp_stretch_vector(1.0);
        assert!(
            (max_stretch - 0.032).abs() < 0.0005,
            "max stretch at d=1.0 expected ~0.032, got {max_stretch}"
        );
        assert!(
            (android_damp_stretch_vector(-0.5) + android_damp_stretch_vector(0.5)).abs() < 1e-9
        );

        // Pull, clamp to 1.0, destretch partially, and return to Idle at 0.
        let mut edge = AndroidEdgeEffect::default();
        assert!(edge.is_finished());
        let c1 = edge.on_pull_distance(0.4);
        assert!((c1 - 0.4).abs() < 1e-9);
        assert!((edge.distance - 0.4).abs() < 1e-9);
        assert!(!edge.is_finished());
        let c2 = edge.on_pull_distance(-0.6);
        assert!((c2 - (-0.4)).abs() < 1e-9);
        assert_eq!(edge.distance, 0.0);
        assert!(edge.is_finished());

        // onAbsorb launches positive stretch peak then springs back cleanly to Idle.
        edge.on_absorb(1500.0, 2.0);
        assert!(!edge.is_finished());
        let mut peak = 0.0f64;
        let mut settled = false;
        for _ in 0..240 {
            let active = edge.step(1.0 / 120.0, 600.0, 2.0);
            peak = peak.max(edge.distance);
            if !active {
                settled = true;
                break;
            }
        }
        assert!(peak > 0.2 && peak <= 1.0, "absorb peak={peak}");
        assert!(settled && edge.is_finished() && edge.distance == 0.0);

        // ViscousFluidInterpolator: 0 -> 0, 1 -> 1, monotonic ease-out.
        assert_eq!(android_viscous_fluid_curve(0.0), 0.0);
        assert_eq!(android_viscous_fluid_curve(1.0), 1.0);
        let mid = android_viscous_fluid_curve(0.5);
        assert!(
            mid > 0.75 && mid < 0.98,
            "viscous fluid midpoint should ease out strongly, got {mid}"
        );
        assert!(android_viscous_fluid_curve(0.25) < mid);
        assert!(mid < android_viscous_fluid_curve(0.75));
    }
}
