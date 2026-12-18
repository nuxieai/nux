//! Time as the evaluator sees it (build plan section 7, item 10).
//!
//! A value worked out from `now` carries a [`Mark`] while it is on the
//! stack, in a local or kept as a derive's value. The value is what plain
//! evaluation gives at that `now`, each shift saturating at the `i64` edges
//! as unmarked arithmetic does, and the mark says what that is at every
//! `now`: a moment or a duration (or an optional holding one) that never
//! falls as `now` grows. [`marks`] is the one rule for what may be done with
//! it. Comparing a marked value with a fixed one records the exact moment
//! the answer next changes ([`flip_of`]); the earliest such moment of one
//! evaluation is its horizon, and the step's next wake is the earliest
//! horizon it saw. The loader refuses a plan that uses a marked value any
//! other way where a horizon is needed (`primer_plan`'s `load_time.rs`).

use primer_plan::Value;

use crate::eval::TripKind;
use crate::event::Moment;

const MIN: i128 = i64::MIN as i128;
const MAX: i128 = i64::MAX as i128;

/// `n` held to the `i64` range.
fn saturate(n: i128) -> i64 {
    i64::try_from(n.clamp(MIN, MAX)).unwrap_or(0)
}

/// A marked value at every `now`: `now + offset` held to `lo..=hi`. A chain
/// of saturating shifts of `now` always has this form, and another shift
/// keeps it ([`Mark::shift`]), so the mark loses nothing however long the
/// chain. The offset stays small: once `now + offset` is past `hi` (or
/// short of `lo`) for every `now` in the range, the value is that end
/// whatever `now` is, and the mark says so with offset 0 ([`Mark::new`]).
/// So the offset is always within `2^64` of zero, and a shift by an `i64`
/// stays far inside `i128`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    offset: i128,
    lo: i64,
    hi: i64,
}

impl Mark {
    /// The mark of `now` itself.
    pub(crate) const NOW: Mark = Mark {
        offset: 0,
        lo: i64::MIN,
        hi: i64::MAX,
    };

    /// `now + offset` held to `lo..=hi`, with `lo <= hi`, said with the
    /// smallest offset that means the same at every `now`.
    fn new(offset: i128, lo: i64, hi: i64) -> Mark {
        if lo == hi || offset >= i128::from(hi) - MIN {
            Mark { offset: 0, lo: hi, hi }
        } else if offset <= i128::from(lo) - MAX {
            Mark { offset: 0, lo, hi: lo }
        } else {
            Mark { offset, lo, hi }
        }
    }

    /// The mark of `v + d`, for `v` with this mark, saturating as plain
    /// arithmetic does: holding `now + offset` to `lo..=hi` and then `+ d`
    /// to the range is holding `now + offset + d` to `lo + d..=hi + d`, each
    /// end held to the range.
    fn shift(self, d: i128) -> Mark {
        let lo = saturate(i128::from(self.lo).saturating_add(d));
        let hi = saturate(i128::from(self.hi).saturating_add(d));
        Mark::new(self.offset.saturating_add(d), lo, hi)
    }

    /// The mark of `now - moment`, as plain `since` gives it.
    pub(crate) fn since(moment: i64) -> Mark {
        Mark::NOW.shift(i128::from(moment).saturating_neg())
    }

    /// The value at `t`, which may lie past the range while looking for a
    /// flip.
    fn at(self, t: i128) -> i64 {
        let value = t.saturating_add(self.offset).clamp(i128::from(self.lo), i128::from(self.hi));
        i64::try_from(value).unwrap_or(0)
    }
}

/// The whole milliseconds of a moment or a duration; 0 for anything else.
fn millis_of(value: &Value) -> i128 {
    match value {
        Value::Moment(ms) | Value::Duration(ms) => i128::from(*ms),
        _ => 0,
    }
}

/// What an operation does with time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TimeOp {
    Add,
    Subtract,
    Compare,
    /// Anything else: multiplying, dividing, the remainder, negating,
    /// `since` of a value.
    Other,
}

/// Provisional choice 6 of the night log: what may be done with a value that
/// grows with time. The checker will refuse time compared with time
/// (`time.compared`), and the loader refuses every other use it cannot
/// follow; the machine still trips, never giving a wrong answer. Adding an
/// unmarked value to a marked one, or subtracting one from it, keeps the
/// mark, shifted by the unmarked value; comparing a marked value with an
/// unmarked one gives an unmarked boolean; anything else with a marked
/// operand (two marked values, a marked value subtracted from an unmarked
/// one, multiplying, dividing, negating, `since` of one) is a trip. The
/// answer is the result's mark, if it is marked.
pub(crate) fn marks(
    op: TimeOp,
    a: (&Value, Option<Mark>),
    b: (&Value, Option<Mark>),
) -> Result<Option<Mark>, TripKind> {
    match (op, a.1, b.1) {
        (_, None, None) => Ok(None),
        (TimeOp::Add, Some(k), None) => Ok(Some(k.shift(millis_of(b.0)))),
        (TimeOp::Add, None, Some(k)) => Ok(Some(k.shift(millis_of(a.0)))),
        (TimeOp::Subtract, Some(k), None) => Ok(Some(k.shift(millis_of(b.0).saturating_neg()))),
        (TimeOp::Compare, Some(_), None) | (TimeOp::Compare, None, Some(_)) => Ok(None),
        _ => Err(TripKind::TimeMisused),
    }
}

/// A comparison.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cmp {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
}

impl Cmp {
    /// `a cmp b` is `b (mirror cmp) a`.
    fn mirror(self) -> Cmp {
        match self {
            Cmp::Lt => Cmp::Gt,
            Cmp::Le => Cmp::Ge,
            Cmp::Gt => Cmp::Lt,
            Cmp::Ge => Cmp::Le,
            Cmp::Eq => Cmp::Eq,
            Cmp::Ne => Cmp::Ne,
        }
    }

    fn holds(self, x: i64, c: i64) -> bool {
        match self {
            Cmp::Lt => x < c,
            Cmp::Le => x <= c,
            Cmp::Gt => x > c,
            Cmp::Ge => x >= c,
            Cmp::Eq => x == c,
            Cmp::Ne => x != c,
        }
    }
}

/// The fixed side of a comparison of two time values of the same kind, with
/// `some` taken off both in step. At most `MAX_VALUE_DEPTH` layers, as every
/// value made is.
fn fixed_time(mut marked: &Value, mut fixed: &Value) -> Option<i64> {
    loop {
        match (marked, fixed) {
            (Value::Some(x), Value::Some(y)) => {
                marked = x;
                fixed = y;
            }
            (Value::Duration(_), Value::Duration(c)) | (Value::Moment(_), Value::Moment(c)) => return Some(*c),
            _ => return None,
        }
    }
}

/// When `v cmp c` next changes its answer, where `v` is the value marked `k`
/// and `c` is fixed. `v` never falls as `now` grows: it is below `c` until
/// the first `now` where `now + offset` reaches `c` (or always, or never, as
/// `lo` and `hi` allow), then equal to `c` until the first where `now +
/// offset` passes it. So the answer can change only at `c - offset` or the
/// moment after: of those two, the first later than `now`, not past the
/// range, where the answer differs from now's.
fn flip(cmp: Cmp, k: Mark, c: i64, now: Moment) -> Option<Moment> {
    let answer = |t: i128| cmp.holds(k.at(t), c);
    let at_now = answer(i128::from(now.0));
    let reach = i128::from(c).saturating_sub(k.offset);
    [reach, reach.saturating_add(1)]
        .into_iter()
        .find(|t| *t > i128::from(now.0) && *t <= MAX && answer(*t) != at_now)
        .and_then(|t| i64::try_from(t).ok())
        .map(Moment)
}

/// The moment the comparison `a cmp b` next changes by time alone, when
/// exactly one operand is marked.
pub(crate) fn flip_of(
    cmp: Cmp,
    now: Moment,
    a: (&Value, Option<Mark>),
    b: (&Value, Option<Mark>),
) -> Option<Moment> {
    match (a.1, b.1) {
        (Some(k), None) => fixed_time(a.0, b.0).and_then(|c| flip(cmp, k, c, now)),
        (None, Some(k)) => fixed_time(b.0, a.0).and_then(|c| flip(cmp.mirror(), k, c, now)),
        _ => None,
    }
}

/// The earlier of two optional moments.
pub(crate) fn earliest(a: Option<Moment>, b: Option<Moment>) -> Option<Moment> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, b) => b,
    }
}
