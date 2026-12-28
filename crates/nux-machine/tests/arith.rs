//! Arithmetic always gives a finite number, and durations and moments
//! saturate.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use nux_machine::State;
use primer_plan::{Builder, Emitter, Instr, Plan, Provides, TypeId, Value};

/// The value of one derive of type `ty` whose body is `body`.
fn value_of(ty: fn(&mut Builder) -> TypeId, body: impl FnOnce(&mut Emitter)) -> Value {
    let mut b = Builder::new("app", "exp", 1);
    let ty = ty(&mut b);
    let derive = b.derive("x", ty, body);
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    State::new(&plan).unwrap().derive(derive).unwrap().clone()
}

fn number(n: f64) -> Value {
    Value::number(n).unwrap()
}

fn binary(a: f64, b: f64, op: Instr) -> Value {
    value_of(Builder::number, |e| {
        e.number(a).number(b).raw(op);
    })
}

#[test]
fn dividing_by_zero_gives_zero() {
    assert_eq!(binary(1.0, 0.0, Instr::Divide), number(0.0));
    assert_eq!(binary(-1.0, 0.0, Instr::Divide), number(0.0));
    assert_eq!(binary(0.0, 0.0, Instr::Divide), number(0.0));
    assert_eq!(binary(7.0, -0.0, Instr::Divide), number(0.0));
    assert_eq!(binary(7.0, 2.0, Instr::Divide), number(3.5));
}

#[test]
fn the_remainder_by_zero_is_zero() {
    assert_eq!(binary(5.0, 0.0, Instr::Remainder), number(0.0));
    assert_eq!(binary(-5.0, 0.0, Instr::Remainder), number(0.0));
    assert_eq!(binary(5.0, 3.0, Instr::Remainder), number(2.0));
}

#[test]
fn a_result_too_large_to_hold_is_the_largest_number_with_its_sign() {
    let max = f64::MAX;
    assert_eq!(binary(max, max, Instr::Add), number(max));
    assert_eq!(binary(-max, max, Instr::Subtract), number(-max));
    assert_eq!(binary(max, 2.0, Instr::Multiply), number(max));
    assert_eq!(binary(-max, 2.0, Instr::Multiply), number(-max));
    assert_eq!(binary(max, 0.5, Instr::Divide), number(max));
    assert_eq!(binary(max, -1e-300, Instr::Divide), number(-max));
}

#[test]
fn negative_zero_equals_zero() {
    let equal = value_of(Builder::boolean, |e| {
        e.number(-0.0).number(0.0).equal();
    });
    assert_eq!(equal, Value::Bool(true));
}

#[test]
fn durations_saturate() {
    let sum = value_of(Builder::duration, |e| {
        e.duration(i64::MAX).duration(1).add();
    });
    assert_eq!(sum, Value::Duration(i64::MAX));
    let difference = value_of(Builder::duration, |e| {
        e.duration(i64::MIN).duration(1).subtract();
    });
    assert_eq!(difference, Value::Duration(i64::MIN));
    let negated = value_of(Builder::duration, |e| {
        e.duration(i64::MIN).negate();
    });
    assert_eq!(negated, Value::Duration(i64::MAX));
}

#[test]
fn moments_saturate() {
    let later = value_of(Builder::moment, |e| {
        e.moment(i64::MAX - 5).duration(10).add();
    });
    assert_eq!(later, Value::Moment(i64::MAX));
    let earlier = value_of(Builder::moment, |e| {
        e.moment(i64::MIN + 5).duration(10).subtract();
    });
    assert_eq!(earlier, Value::Moment(i64::MIN));
    let between = value_of(Builder::duration, |e| {
        e.moment(i64::MIN).moment(i64::MAX).subtract();
    });
    assert_eq!(between, Value::Duration(i64::MIN));
    let ordinary = value_of(Builder::moment, |e| {
        e.moment(1_000).duration(250).add();
    });
    assert_eq!(ordinary, Value::Moment(1_250));
}

fn eval_parse_digits(text: &str, width: f64) -> Value {
    let mut b = Builder::new("app", "parse_digits", 1);
    let num_ty = b.number();
    let opt = b.optional(num_ty);
    let derive = b.derive("x", opt, |e| {
        e.text(text).number(width).call(primer_plan::Builtin::ParseDigits);
    });
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    State::new(&plan).unwrap().derive(derive).unwrap().clone()
}

fn eval_parse_int(text: &str) -> Value {
    let mut b = Builder::new("app", "parse_int", 1);
    let num_ty = b.number();
    let opt = b.optional(num_ty);
    let derive = b.derive("x", opt, |e| {
        e.text(text).call(primer_plan::Builtin::ParseInt);
    });
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    State::new(&plan).unwrap().derive(derive).unwrap().clone()
}

fn eval_parse_number(text: &str) -> Value {
    let mut b = Builder::new("app", "parse_number", 1);
    let num_ty = b.number();
    let opt = b.optional(num_ty);
    let derive = b.derive("x", opt, |e| {
        e.text(text).call(primer_plan::Builtin::ParseNumber);
    });
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    State::new(&plan).unwrap().derive(derive).unwrap().clone()
}

#[test]
fn parse_builtins_match_conformance_vectors() {
    let some_num = |n: f64| Value::some(number(n));

    // parse_digits
    assert_eq!(eval_parse_digits("04", 2.0), some_num(4.0));
    assert_eq!(eval_parse_digits("0000", 4.0), some_num(0.0));
    assert_eq!(eval_parse_digits("2026", 4.0), some_num(2026.0));
    assert_eq!(eval_parse_digits("999999999999999", 15.0), some_num(999_999_999_999_999.0));
    assert_eq!(eval_parse_digits("4", 2.0), Value::None);
    assert_eq!(eval_parse_digits("004", 2.0), Value::None);
    assert_eq!(eval_parse_digits("-4", 2.0), Value::None);
    assert_eq!(eval_parse_digits("+4", 2.0), Value::None);
    assert_eq!(eval_parse_digits(" 4", 2.0), Value::None);
    assert_eq!(eval_parse_digits("٤٢", 2.0), Value::None);
    assert_eq!(eval_parse_digits("4", 0.0), Value::None);
    assert_eq!(eval_parse_digits("1234567890123456", 16.0), Value::None);
    assert_eq!(eval_parse_digits("04", 2.5), Value::None);
    assert_eq!(eval_parse_digits("04", -2.0), Value::None);

    // parse_int
    assert_eq!(eval_parse_int("0"), some_num(0.0));
    assert_eq!(eval_parse_int("0000"), some_num(0.0));
    assert_eq!(eval_parse_int("-0"), some_num(0.0));
    assert_eq!(eval_parse_int("42"), some_num(42.0));
    assert_eq!(eval_parse_int("-42"), some_num(-42.0));
    assert_eq!(eval_parse_int("9007199254740991"), some_num(9_007_199_254_740_991.0));
    assert_eq!(eval_parse_int("-9007199254740991"), some_num(-9_007_199_254_740_991.0));
    assert_eq!(eval_parse_int("9007199254740992"), Value::None);
    assert_eq!(eval_parse_int("-9007199254740992"), Value::None);
    assert_eq!(eval_parse_int(""), Value::None);
    assert_eq!(eval_parse_int("-"), Value::None);
    assert_eq!(eval_parse_int("+42"), Value::None);
    assert_eq!(eval_parse_int(" 42"), Value::None);
    assert_eq!(eval_parse_int("42 "), Value::None);
    assert_eq!(eval_parse_int("42.0"), Value::None);
    assert_eq!(eval_parse_int("1e3"), Value::None);
    assert_eq!(eval_parse_int("1_000"), Value::None);
    assert_eq!(eval_parse_int("٤٢"), Value::None);

    // parse_number
    assert_eq!(eval_parse_number("0"), some_num(0.0));
    assert_eq!(eval_parse_number("-0"), some_num(0.0));
    assert_eq!(eval_parse_number("-0.0"), some_num(0.0));
    assert_eq!(eval_parse_number("0000"), some_num(0.0));
    assert_eq!(eval_parse_number("3.14159"), some_num(3.14159));
    assert_eq!(eval_parse_number("-123.45"), some_num(-123.45));
    assert_eq!(eval_parse_number("9007199254740992"), some_num(9_007_199_254_740_992.0));
    assert_eq!(eval_parse_number(""), Value::None);
    assert_eq!(eval_parse_number("+3.5"), Value::None);
    assert_eq!(eval_parse_number(" 42"), Value::None);
    assert_eq!(eval_parse_number(".5"), Value::None);
    assert_eq!(eval_parse_number("5."), Value::None);
    assert_eq!(eval_parse_number("1e3"), Value::None);
    assert_eq!(eval_parse_number("NaN"), Value::None);
    assert_eq!(eval_parse_number("Infinity"), Value::None);
    assert_eq!(eval_parse_number("٤٢"), Value::None);
    // Overflow past f64::MAX -> none
    let huge = format!("1{}", "0".repeat(309));
    assert_eq!(eval_parse_number(&huge), Value::None);
}
