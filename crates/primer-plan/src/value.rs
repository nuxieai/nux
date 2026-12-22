//! Values: what a slot holds, what code computes, what a constant is.

use crate::limits::{MAX_VALUE_DEPTH, MAX_VALUE_SIZE};

/// A number. Always finite: the only ways to make one are [`Number::new`],
/// which refuses a non-finite input, and [`Number::saturate`], which is the
/// rule that arithmetic always gives a finite number.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct Number(f64);

impl Number {
    pub const ZERO: Number = Number(0.0);
    pub const MAX: Number = Number(f64::MAX);

    /// The number, or `None` when `value` is infinite or NaN.
    pub fn new(value: f64) -> Option<Number> {
        value.is_finite().then_some(Number(value))
    }

    /// Arithmetic always gives a finite number: a result too large to hold is
    /// the largest number that can be held, with its sign, and a NaN is 0.
    pub fn saturate(value: f64) -> Number {
        if value.is_nan() {
            Number::ZERO
        } else if value == f64::INFINITY {
            Number(f64::MAX)
        } else if value == f64::NEG_INFINITY {
            Number(f64::MIN)
        } else {
            Number(value)
        }
    }

    pub fn get(self) -> f64 {
        self.0
    }

    /// The number as text: the one rule for how a number is shown, which
    /// the machine's `number_text` built-in calls. PROVISIONAL, UNIV-6504.
    ///
    /// - A whole number has no decimal point: `3`, not `3.0`.
    /// - Otherwise it has the fewest digits that read back as this same
    ///   number (`0.1`, `2.5`); when two such texts of that length read back,
    ///   the one nearer the number, and of two equally near the one farther from zero.
    /// - Never an exponent, however large or small the number: `1e21` is
    ///   `1` and 21 zeros, `5e-324` is `0.`, 323 zeros and `5`.
    /// - Negative zero is `0`; any other negative number leads with `-`.
    ///
    /// Rust's `{}` on an `f64` is this rule but for negative zero, which it
    /// writes `-0`.
    pub fn text(self) -> String {
        if self.0 == 0.0 { "0".to_owned() } else { format!("{}", self.0) }
    }
}

/// A value. Equality is structural; numbers compare by value, so `-0 == 0`.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Number(Number),
    Bool(bool),
    Text(String),
    /// The empty optional.
    None,
    /// A present optional.
    Some(Box<Value>),
    /// A shape's fields, by position.
    Record(Vec<Value>),
    List(Vec<Value>),
    /// Whole milliseconds.
    Duration(i64),
    /// Whole milliseconds since the Unix epoch.
    Moment(i64),
}

impl Value {
    /// A number value, or `None` when `value` is not finite.
    pub fn number(value: f64) -> Option<Value> {
        Number::new(value).map(Value::Number)
    }

    pub fn text(text: impl Into<String>) -> Value {
        Value::Text(text.into())
    }

    pub fn some(value: Value) -> Value {
        Value::Some(Box::new(value))
    }

    /// The name of this value's kind, for diagnostics.
    pub fn kind(&self) -> &'static str {
        match self {
            Value::Number(_) => "number",
            Value::Bool(_) => "boolean",
            Value::Text(_) => "text",
            Value::None | Value::Some(_) => "optional",
            Value::Record(_) => "record",
            Value::List(_) => "list",
            Value::Duration(_) => "duration",
            Value::Moment(_) => "moment",
        }
    }

    /// Whether this value is inside the limits ([`Measure::admitted`]).
    pub fn within_limits(&self) -> bool {
        self.measure().is_some()
    }

    /// Whether this value is inside `max_value_size` and [`MAX_VALUE_DEPTH`].
    pub fn within_limits_with(&self, max_value_size: u32) -> bool {
        self.measure_with(max_value_size).is_some()
    }

    /// This value's size, when it is inside the limits.
    pub fn size(&self) -> Option<u32> {
        self.measure().map(|m| m.size)
    }

    /// This value's size under an explicit `max_value_size` cap.
    pub fn size_with(&self, max_value_size: u32) -> Option<u32> {
        self.measure_with(max_value_size).map(|m| m.size)
    }

    /// This value's measure, or `None` when it is past the limits. Walks
    /// without recursion and stops as soon as a limit is passed, so it is
    /// safe on any value. Gives exactly what building the value up from its
    /// parts with [`Measure`] gives.
    pub fn measure(&self) -> Option<Measure> {
        self.measure_with(MAX_VALUE_SIZE)
    }

    /// Like [`Self::measure`], enforcing an explicit `max_value_size` cap.
    pub fn measure_with(&self, max_value_size: u32) -> Option<Measure> {
        let mut size: u32 = 1;
        let mut depth: u32 = 1;
        let mut pending: Vec<(&Value, u32)> = vec![(self, 1)];
        while let Some((value, at)) = pending.pop() {
            depth = depth.max(at);
            let children: &[Value] = match value {
                Value::Text(text) => {
                    size = size.saturating_add(text_units(text.len()));
                    &[]
                }
                Value::Some(inner) => core::slice::from_ref(&**inner),
                Value::Record(items) | Value::List(items) => items,
                _ => &[],
            };
            if !(Measure { size, depth }).admitted_with(max_value_size) {
                return None;
            }
            for child in children {
                size = size.saturating_add(1);
                if !(Measure { size, depth }).admitted_with(max_value_size) {
                    return None;
                }
                pending.push((child, at.saturating_add(1)));
            }
        }
        Some(Measure { size, depth })
    }

    /// Move the nested values out, leaving this one with none.
    fn take_children(&mut self, into: &mut Vec<Value>) {
        match self {
            Value::Some(inner) => into.push(core::mem::replace(&mut **inner, Value::None)),
            Value::Record(items) | Value::List(items) => into.append(items),
            _ => {}
        }
    }

    fn holds_containers(&self) -> bool {
        let container = |v: &Value| match v {
            Value::Some(_) => true,
            Value::Record(items) | Value::List(items) => !items.is_empty(),
            _ => false,
        };
        match self {
            Value::Some(inner) => container(inner),
            Value::Record(items) | Value::List(items) => items.iter().any(container),
            _ => false,
        }
    }
}

/// Destroying a value never recurses, however deeply it nests: a value from
/// outside can nest past every limit, and is refused, and then dropped.
impl Drop for Value {
    fn drop(&mut self) {
        if !self.holds_containers() {
            return;
        }
        let mut pending = Vec::new();
        self.take_children(&mut pending);
        while let Some(mut value) = pending.pop() {
            value.take_children(&mut pending);
            // `value` now holds nothing nested; dropping it does not recurse.
        }
    }
}

/// A value as a host hands it, before it has a type: a boolean, a number, a
/// text or a duration as itself, an enum's value by its case's name, `none`
/// of no optional in particular, a list of such values, and a shape's
/// fields by their names. [`Tables::taken_as`](crate::Tables::taken_as) is
/// the one rule that makes it a value of a type, for a host's reply and a
/// test's answer alike.
#[derive(Clone, Debug, PartialEq)]
pub enum Plain {
    Bool(bool),
    Number(Number),
    Text(String),
    /// Whole milliseconds.
    Duration(i64),
    /// An enum's value, by its case's name.
    Case(String),
    None,
    List(Vec<Plain>),
    /// A shape's fields, each by its name.
    Fields(Vec<(String, Plain)>),
}

impl Plain {
    /// The measure of the value this is taken as a type with no optional in
    /// it: exactly that value's ([`Value::measure`]), a case a text of its
    /// word, `none` one unit, a shape's fields one record. Taken as an optional it is
    /// larger, by one unit and one level for each `some`. `None` past the
    /// limits. Walks without recursion and stops as soon as a limit is
    /// passed.
    pub fn measure(&self) -> Option<Measure> {
        self.measure_with(MAX_VALUE_SIZE)
    }

    /// Like [`Self::measure`], enforcing an explicit `max_value_size` cap.
    pub fn measure_with(&self, max_value_size: u32) -> Option<Measure> {
        let mut size: u32 = 1;
        let mut depth: u32 = 1;
        let mut pending: Vec<(&Plain, u32)> = vec![(self, 1)];
        while let Some((plain, at)) = pending.pop() {
            depth = depth.max(at);
            let mut children: Vec<&Plain> = Vec::new();
            match plain {
                Plain::Text(text) | Plain::Case(text) => size = size.saturating_add(text_units(text.len())),
                Plain::List(items) => children.extend(items),
                Plain::Fields(fields) => children.extend(fields.iter().map(|(_, value)| value)),
                Plain::Bool(_) | Plain::Number(_) | Plain::Duration(_) | Plain::None => {}
            }
            if !(Measure { size, depth }).admitted_with(max_value_size) {
                return None;
            }
            for child in children {
                size = size.saturating_add(1);
                if !(Measure { size, depth }).admitted_with(max_value_size) {
                    return None;
                }
                pending.push((child, at.saturating_add(1)));
            }
        }
        Some(Measure { size, depth })
    }
}

/// The units one text of `len` bytes adds to its node.
fn text_units(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

/// A value's size (one unit per value in it, plus one per byte of text) and
/// depth (1 for a value with nothing inside). Every way of making a value,
/// in the loader and the machine, is measured with this and admitted by
/// [`Measure::admitted`], the one size rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Measure {
    pub size: u32,
    pub depth: u32,
}

impl Measure {
    /// A value with nothing inside and no text.
    pub const LEAF: Measure = Measure { size: 1, depth: 1 };

    /// A text of `len` bytes.
    pub fn text(len: usize) -> Measure {
        Measure {
            size: text_units(len).saturating_add(1),
            depth: 1,
        }
    }

    /// A `some`, record or list holding values with these measures.
    pub fn holding(children: impl IntoIterator<Item = Measure>) -> Measure {
        let mut size: u32 = 1;
        let mut depth: u32 = 0;
        for child in children {
            size = size.saturating_add(child.size);
            depth = depth.max(child.depth);
        }
        Measure {
            size,
            depth: depth.saturating_add(1),
        }
    }

    /// A failure as a mutation holds it: one record of its three texts,
    /// its code's word of `code` bytes, `reason` of `reason` and `message`
    /// of `message`. The machine admits a failure by it
    /// (`Failure::measure`), and the compiler a test's `fails` step.
    pub fn failure(code: usize, reason: usize, message: usize) -> Measure {
        Measure::holding([Measure::text(code), Measure::text(reason), Measure::text(message)])
    }

    /// What a `some` or a field holds, given the container's measure: an
    /// upper bound for a field, exact for a `some`.
    pub fn inside(self) -> Measure {
        Measure {
            size: self.size.saturating_sub(1).max(1),
            depth: self.depth.saturating_sub(1).max(1),
        }
    }

    /// The size rule for a value a program reads inside a `some`: a
    /// mutation's answer and a read's are read as optionals (the mutation,
    /// the resource), and so is a failure (`failure(x)`), one unit and one
    /// level more than they are held. The machine admits a reply by this
    /// (`step::check`), and loads a record's answers and failures by it, so
    /// an answer or a failure it takes can always be read; the compiler
    /// holds a test's `answers` and `fails` steps to it.
    pub fn admitted_inside_some(self) -> bool {
        self.admitted_inside_some_with(MAX_VALUE_SIZE)
    }

    /// Like [`Self::admitted_inside_some`], enforcing an explicit `max_value_size` cap.
    pub fn admitted_inside_some_with(self, max_value_size: u32) -> bool {
        Measure::holding([self]).admitted_with(max_value_size)
    }

    /// The size rule: inside [`MAX_VALUE_SIZE`] and [`MAX_VALUE_DEPTH`].
    pub fn admitted(self) -> bool {
        self.admitted_with(MAX_VALUE_SIZE)
    }

    /// Like [`Self::admitted`], enforcing an explicit `max_value_size` cap.
    pub fn admitted_with(self, max_value_size: u32) -> bool {
        self.size <= max_value_size && self.depth <= MAX_VALUE_DEPTH
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::Number;

    fn text(value: f64) -> String {
        Number::new(value).map(Number::text).unwrap_or_default()
    }

    fn zeros(count: usize) -> String {
        "0".repeat(count)
    }

    /// The rule of [`Number::text`] on its case set: whole numbers, the
    /// fewest digits that read back, never an exponent, negative zero as 0.
    #[test]
    fn a_number_as_text() {
        let cases: Vec<(f64, String)> = vec![
            (0.0, "0".into()),
            (-0.0, "0".into()),
            (1.0, "1".into()),
            (-1.0, "-1".into()),
            (3.0, "3".into()),
            (0.1, "0.1".into()),
            (0.5, "0.5".into()),
            (2.5, "2.5".into()),
            (-2.5, "-2.5".into()),
            (1.0 / 3.0, "0.3333333333333333".into()),
            (1e21, format!("1{}", zeros(21))),
            (1e22, format!("1{}", zeros(22))),
            (123_456_789_012_345_680_000.0, "123456789012345680000".into()),
            // 9007199254740993 is no double: it is held as 9007199254740992.
            ("9007199254740993".parse().unwrap(), "9007199254740992".into()),
            (f64::MAX, format!("17976931348623157{}", zeros(292))),
            (f64::MIN, format!("-17976931348623157{}", zeros(292))),
            (1.797_693_134_862_315_7e308, format!("17976931348623157{}", zeros(292))),
            (5e-324, format!("0.{}5", zeros(323))),
            (2.225_073_858_507_201_4e-308, format!("0.{}22250738585072014", zeros(307))),
            (1e-7, "0.0000001".into()),
            (0.000_001, "0.000001".into()),
            // Two texts of 17 digits read back, equally near: the one farther from zero.
            (1_125_899_906_842_624.25, "1125899906842624.3".into()),
        ];
        for (value, expected) in cases {
            assert_eq!(text(value), expected, "{value:e}");
        }
    }

    /// The longest text a number makes is far inside the value size limit.
    #[test]
    fn the_longest_number_text_is_short() {
        assert_eq!(text(-5e-324).len(), 327);
        assert_eq!(text(f64::MIN).len(), 310);
        assert!(super::Measure::text(327).admitted());
    }
}
