//! Arithmetic. It always gives a finite number: a result too large to hold is
//! the largest number that can be held, with its sign; dividing by zero gives
//! 0; a NaN gives 0. Durations and moments are whole milliseconds and
//! saturate at the ends of `i64`.

use primer_plan::{Number, Value};

use crate::eval::TripKind;

fn wrong(expected: &'static str, found: &Value) -> TripKind {
    TripKind::WrongKind {
        expected,
        found: found.kind(),
    }
}

fn number(n: f64) -> Value {
    Value::Number(Number::saturate(n))
}

/// Dividing by zero gives 0.
fn divide(a: f64, b: f64) -> f64 {
    if b == 0.0 { 0.0 } else { a / b }
}

/// The remainder of a number by zero is 0.
///
/// Provisional: this is choice 1 of the night log. The documents say only
/// that dividing by zero gives 0; this applies the same rule to `%` until the
/// parent thread decides (build plan, section 7, "For the parent thread" 1).
fn remainder(a: f64, b: f64) -> f64 {
    if b == 0.0 { 0.0 } else { a % b }
}

/// An operator on two numbers ([`numbers_worked`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NumberOperator {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
}

/// What `operator` makes of the numbers `a` and `b`, as the machine works
/// it out: always finite, a result too large to hold the largest number
/// that can be held, with its sign, and dividing or taking a remainder by
/// zero 0. The machine's arithmetic on numbers is this one function; a
/// compiler that works out a value when the file compiles asks the machine
/// ([`crate::value_at_start`]), so the value means what it means as the
/// Experience runs.
pub(crate) fn numbers_worked(operator: NumberOperator, a: f64, b: f64) -> f64 {
    let worked = match operator {
        NumberOperator::Add => a + b,
        NumberOperator::Subtract => a - b,
        NumberOperator::Multiply => a * b,
        NumberOperator::Divide => divide(a, b),
        NumberOperator::Remainder => remainder(a, b),
    };
    Number::saturate(worked).get()
}

pub(crate) fn add(a: Value, b: Value) -> Result<Value, TripKind> {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => Ok(number(numbers_worked(NumberOperator::Add, a.get(), b.get()))),
        (Value::Duration(a), Value::Duration(b)) => Ok(Value::Duration(a.saturating_add(b))),
        (Value::Moment(a), Value::Duration(b)) | (Value::Duration(b), Value::Moment(a)) => {
            Ok(Value::Moment(a.saturating_add(b)))
        }
        (Value::Number(_) | Value::Duration(_) | Value::Moment(_), b) => Err(wrong("number or duration", &b)),
        (a, _) => Err(wrong("number, duration or moment", &a)),
    }
}

pub(crate) fn subtract(a: Value, b: Value) -> Result<Value, TripKind> {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => Ok(number(numbers_worked(NumberOperator::Subtract, a.get(), b.get()))),
        (Value::Duration(a), Value::Duration(b)) => Ok(Value::Duration(a.saturating_sub(b))),
        (Value::Moment(a), Value::Duration(b)) => Ok(Value::Moment(a.saturating_sub(b))),
        (Value::Moment(a), Value::Moment(b)) => Ok(Value::Duration(a.saturating_sub(b))),
        (Value::Number(_) | Value::Duration(_) | Value::Moment(_), b) => Err(wrong("number, duration or moment", &b)),
        (a, _) => Err(wrong("number, duration or moment", &a)),
    }
}

fn numbers(a: Value, b: Value, op: fn(f64, f64) -> f64) -> Result<Value, TripKind> {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => Ok(number(op(a.get(), b.get()))),
        (Value::Number(_), b) => Err(wrong("number", &b)),
        (a, _) => Err(wrong("number", &a)),
    }
}

pub(crate) fn multiply(a: Value, b: Value) -> Result<Value, TripKind> {
    numbers(a, b, |a, b| numbers_worked(NumberOperator::Multiply, a, b))
}

pub(crate) fn divide_values(a: Value, b: Value) -> Result<Value, TripKind> {
    numbers(a, b, |a, b| numbers_worked(NumberOperator::Divide, a, b))
}

pub(crate) fn remainder_values(a: Value, b: Value) -> Result<Value, TripKind> {
    numbers(a, b, |a, b| numbers_worked(NumberOperator::Remainder, a, b))
}

pub(crate) fn negate(a: Value) -> Result<Value, TripKind> {
    match a {
        Value::Number(a) => Ok(number(-a.get())),
        Value::Duration(a) => Ok(Value::Duration(a.saturating_neg())),
        a => Err(wrong("number or duration", &a)),
    }
}

/// The order of two numbers, two durations or two moments, for `Less` and
/// the other ordered comparisons.
pub(crate) fn compare(a: &Value, b: &Value) -> Result<core::cmp::Ordering, TripKind> {
    match (a, b) {
        // Both are finite, so a partial comparison always has an answer.
        (Value::Number(a), Value::Number(b)) => {
            Ok(a.get().partial_cmp(&b.get()).unwrap_or(core::cmp::Ordering::Equal))
        }
        (Value::Duration(a), Value::Duration(b)) | (Value::Moment(a), Value::Moment(b)) => Ok(a.cmp(b)),
        (Value::Number(_) | Value::Duration(_) | Value::Moment(_), b) => Err(wrong(a.kind(), b)),
        (a, _) => Err(wrong("number, duration or moment", a)),
    }
}
