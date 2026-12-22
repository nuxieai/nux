//! The conversion traits and their impls for the common Rust types, as in
//! the old binding crate, over this facade's handle types. Only the module
//! paths differ from that crate's source.

use super::error::{Error, Result};
use super::handles::{Function, LuaString, Table};
use super::multi::{MultiValue, Variadic};
use super::state::Lua;
use super::value::{Integer, Number, Value};

pub trait IntoLua: Sized {
    /// Perform the conversion.
    fn into_lua(self, lua: &Lua) -> Result<Value>;
}

/// Convert a single Lua [`Value`] into a Rust value.
///
/// Mirrors `mlua::FromLua`.
pub trait FromLua: Sized {
    /// Perform the conversion.
    fn from_lua(value: Value, lua: &Lua) -> Result<Self>;

    /// Convert an argument at 1-based position `i`. The default forwards to
    /// [`FromLua::from_lua`]; specific impls can produce nicer messages.
    /// Mirrors `mlua::FromLua::from_lua_arg`.
    fn from_lua_arg(arg: Value, _i: usize, _to: Option<&str>, lua: &Lua) -> Result<Self> {
        Self::from_lua(arg, lua)
    }
}

/// Convert a Rust value into a sequence of Lua values (multiple returns / args).
///
/// Mirrors `mlua::IntoLuaMulti`.
pub trait IntoLuaMulti: Sized {
    /// Perform the conversion.
    fn into_lua_multi(self, lua: &Lua) -> Result<MultiValue>;
}

/// Convert a sequence of Lua values into a Rust value.
///
/// Mirrors `mlua::FromLuaMulti`.
pub trait FromLuaMulti: Sized {
    /// Perform the conversion.
    fn from_lua_multi(values: MultiValue, lua: &Lua) -> Result<Self>;
}

// Any single-value type is trivially a multi-value of length one.
impl<T: IntoLua> IntoLuaMulti for T {
    fn into_lua_multi(self, lua: &Lua) -> Result<MultiValue> {
        let mut m = MultiValue::with_capacity(1);
        m.push_back(self.into_lua(lua)?);
        Ok(m)
    }
}

// And any single-value type can be parsed from the first of a multi-value
// (extra values are ignored, matching Lua's "take what you need" calling
// convention).
impl<T: FromLua> FromLuaMulti for T {
    fn from_lua_multi(mut values: MultiValue, lua: &Lua) -> Result<Self> {
        let v = values.pop_front().unwrap_or(Value::Nil);
        T::from_lua(v, lua)
    }
}
// ---------------------------------------------------------------------------
// Value itself
// ---------------------------------------------------------------------------

impl IntoLua for Value {
    fn into_lua(self, _lua: &Lua) -> Result<Value> {
        Ok(self)
    }
}

impl FromLua for Value {
    fn from_lua(value: Value, _lua: &Lua) -> Result<Self> {
        Ok(value)
    }
}

// ---------------------------------------------------------------------------
// Unit / nil
// ---------------------------------------------------------------------------
//
// NOTE: `()` is deliberately NOT a single-value (`IntoLua`/`FromLua`) type.
// In Lua, `()` means *zero* values, not one nil — so it implements only the
// multi-value traits below (producing/consuming no stack values). This also
// avoids a coherence clash with the blanket `impl<T: IntoLua> IntoLuaMulti`.

// `()` as a *multi* value means "no values" in both directions.
impl IntoLuaMulti for () {
    fn into_lua_multi(self, _lua: &Lua) -> Result<MultiValue> {
        Ok(MultiValue::new())
    }
}

impl FromLuaMulti for () {
    fn from_lua_multi(_values: MultiValue, _lua: &Lua) -> Result<Self> {
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// bool
// ---------------------------------------------------------------------------

impl IntoLua for bool {
    fn into_lua(self, _lua: &Lua) -> Result<Value> {
        Ok(Value::Boolean(self))
    }
}

impl FromLua for bool {
    fn from_lua(value: Value, _lua: &Lua) -> Result<Self> {
        // Lua truthiness: nil and false are false, everything else is true.
        Ok(match value {
            Value::Nil => false,
            Value::Boolean(b) => b,
            _ => true,
        })
    }
}

// ---------------------------------------------------------------------------
// Integers (range-checked)
// ---------------------------------------------------------------------------

#[cold]
#[inline(never)]
pub(super) fn from_lua_err(from: &'static str, to: &'static str) -> Error {
    Error::FromLuaConversionError {
        from,
        to: to.to_owned(),
        message: None,
    }
}

#[cold]
#[inline(never)]
fn from_lua_err_msg(from: &'static str, to: &'static str, msg: &'static str) -> Error {
    Error::FromLuaConversionError {
        from,
        to: to.to_owned(),
        message: Some(msg.to_owned()),
    }
}

#[cold]
#[inline(never)]
fn to_lua_int_err(from: &'static str) -> Error {
    Error::ToLuaConversionError {
        from,
        to: "integer",
        message: Some("value out of i64 range".to_owned()),
    }
}

#[inline(never)]
fn into_lua_int(value: std::result::Result<i64, ()>, from: &'static str) -> Result<Value> {
    match value {
        Ok(as_i64) => Ok(Value::Integer(as_i64)),
        Err(()) => Err(to_lua_int_err(from)),
    }
}

#[inline(never)]
fn from_lua_float_to_int(f: f64, from: &'static str, to: &'static str, min: i128, max: i128) -> Result<i128> {
    if !f.is_finite() {
        return Err(from_lua_err_msg(
            from,
            to,
            "number has no integer representation",
        ));
    }
    let t = f.trunc();
    if t < (i128::MIN as f64) || t > (i128::MAX as f64) {
        return Err(from_lua_err_msg("number", to, "out of range"));
    }
    let wide = t as i128;
    if wide < min || wide > max {
        return Err(from_lua_err_msg("number", to, "out of range"));
    }
    Ok(wide)
}

#[inline(never)]
fn from_lua_int_i128(value: Value, to: &'static str, min: i128, max: i128) -> Result<i128> {
    match value {
        Value::Integer(i) => {
            let wide = i128::from(i);
            if wide < min || wide > max {
                return Err(from_lua_err_msg("number", to, "out of range"));
            }
            Ok(wide)
        }
        Value::Number(f) => from_lua_float_to_int(f, "number", to, min, max),
        Value::String(ref s) => {
            let text = s.to_string_lossy();
            let trimmed = text.trim();
            if let Ok(i) = trimmed.parse::<i64>() {
                let wide = i128::from(i);
                if wide < min || wide > max {
                    return Err(from_lua_err_msg("string", to, "out of range"));
                }
                Ok(wide)
            } else if let Ok(f) = trimmed.parse::<f64>() {
                from_lua_float_to_int(f, "string", to, min, max)
            } else {
                Err(from_lua_err_msg("string", to, "not a number"))
            }
        }
        other => Err(from_lua_err(other.type_name(), to)),
    }
}

macro_rules! impl_integer {
    ($($ty:ty),*) => {$(
        impl IntoLua for $ty {
            #[inline]
            fn into_lua(self, _lua: &Lua) -> Result<Value> {
                into_lua_int(i64::try_from(self).map_err(|_| ()), stringify!($ty))
            }
        }

        impl FromLua for $ty {
            #[inline]
            fn from_lua(value: Value, _lua: &Lua) -> Result<Self> {
                let wide = from_lua_int_i128(
                    value,
                    stringify!($ty),
                    <$ty>::MIN as i128,
                    <$ty>::MAX as i128,
                )?;
                Ok(wide as $ty)
            }
        }
    )*};
}

impl_integer!(i8, u8, i16, u16, i32, u32, i64, u64, isize, usize);

#[inline(never)]
fn from_lua_int_128_f64(value: Value, to: &'static str) -> Result<f64> {
    let n: f64 = match value {
        Value::Integer(i) => i as f64,
        Value::Number(f) => f,
        Value::String(ref s) => s
            .to_string_lossy()
            .trim()
            .parse::<f64>()
            .map_err(|_| from_lua_err_msg("string", to, "not a number"))?,
        other => return Err(from_lua_err(other.type_name(), to)),
    };
    if n.fract() != 0.0 || !n.is_finite() {
        return Err(from_lua_err_msg(
            "number",
            to,
            "number has no integer representation",
        ));
    }
    Ok(n)
}

// 128-bit integers exceed Luau's f64-backed number range, so they round-trip
// **lossily** through `f64` (matching mlua, which has no 128-bit Lua number).
// Values within f64's exactly-representable range survive the round trip.
macro_rules! impl_integer_128 {
    ($($ty:ty),*) => {$(
        impl IntoLua for $ty {
            fn into_lua(self, _lua: &Lua) -> Result<Value> {
                Ok(Value::Number(self as f64))
            }
        }

        impl FromLua for $ty {
            fn from_lua(value: Value, _lua: &Lua) -> Result<Self> {
                Ok(from_lua_int_128_f64(value, stringify!($ty))? as $ty)
            }
        }
    )*};
}

impl_integer_128!(i128, u128);

// `Integer` is `i64`, already covered by impl_integer.
const _: () = {
    // Compile-time assertion that Integer == i64.
    fn _assert(_x: Integer) -> i64 {
        _x
    }
};

// ---------------------------------------------------------------------------
// Floats
// ---------------------------------------------------------------------------

impl IntoLua for f64 {
    fn into_lua(self, _lua: &Lua) -> Result<Value> {
        Ok(Value::Number(self))
    }
}

impl FromLua for f64 {
    fn from_lua(value: Value, _lua: &Lua) -> Result<Self> {
        match value {
            Value::Number(n) => Ok(n),
            Value::Integer(i) => Ok(i as f64),
            // Lua coerces numeric strings to numbers (mirrors mlua).
            Value::String(ref s) => {
                let text = s.to_string_lossy();
                text.trim()
                    .parse::<f64>()
                    .map_err(|_| from_lua_err_msg("string", "f64", "not a number"))
            }
            other => Err(from_lua_err(other.type_name(), "f64")),
        }
    }
}

impl IntoLua for f32 {
    fn into_lua(self, _lua: &Lua) -> Result<Value> {
        Ok(Value::Number(self as Number))
    }
}

impl FromLua for f32 {
    fn from_lua(value: Value, lua: &Lua) -> Result<Self> {
        Ok(f64::from_lua(value, lua)? as f32)
    }
}

// ---------------------------------------------------------------------------
// Strings
// ---------------------------------------------------------------------------

impl IntoLua for String {
    fn into_lua(self, lua: &Lua) -> Result<Value> {
        Ok(Value::String(lua.create_string(&self)))
    }
}

impl IntoLua for &str {
    fn into_lua(self, lua: &Lua) -> Result<Value> {
        Ok(Value::String(lua.create_string(self)))
    }
}

impl IntoLua for &String {
    fn into_lua(self, lua: &Lua) -> Result<Value> {
        Ok(Value::String(lua.create_string(self)))
    }
}

impl FromLua for String {
    fn from_lua(value: Value, _lua: &Lua) -> Result<Self> {
        match value {
            Value::String(s) => s.to_str(),
            // Lua coerces numbers to strings in many contexts; mirror that.
            Value::Integer(i) => Ok(i.to_string()),
            Value::Number(n) => Ok(n.to_string()),
            other => Err(from_lua_err(other.type_name(), "String")),
        }
    }
}

impl IntoLua for LuaString {
    fn into_lua(self, _lua: &Lua) -> Result<Value> {
        Ok(Value::String(self))
    }
}

impl IntoLua for &LuaString {
    fn into_lua(self, _lua: &Lua) -> Result<Value> {
        Ok(Value::String(self.clone()))
    }
}

impl FromLua for LuaString {
    fn from_lua(value: Value, _lua: &Lua) -> Result<Self> {
        match value {
            Value::String(s) => Ok(s),
            Value::Integer(i) => Ok(_lua.create_string(i.to_string())),
            Value::Number(n) => Ok(_lua.create_string(n.to_string())),
            other => Err(from_lua_err(other.type_name(), "String")),
        }
    }
}

// ---------------------------------------------------------------------------
// Handles (Table, Function)
// ---------------------------------------------------------------------------

impl IntoLua for Table {
    fn into_lua(self, _lua: &Lua) -> Result<Value> {
        Ok(Value::Table(self))
    }
}

impl IntoLua for &Table {
    fn into_lua(self, _lua: &Lua) -> Result<Value> {
        Ok(Value::Table(self.clone()))
    }
}

impl FromLua for Table {
    fn from_lua(value: Value, _lua: &Lua) -> Result<Self> {
        match value {
            Value::Table(t) => Ok(t),
            other => Err(from_lua_err(other.type_name(), "Table")),
        }
    }
}

impl IntoLua for Function {
    fn into_lua(self, _lua: &Lua) -> Result<Value> {
        Ok(Value::Function(self))
    }
}

impl IntoLua for &Function {
    fn into_lua(self, _lua: &Lua) -> Result<Value> {
        Ok(Value::Function(self.clone()))
    }
}

impl FromLua for Function {
    fn from_lua(value: Value, _lua: &Lua) -> Result<Self> {
        match value {
            Value::Function(f) => Ok(f),
            other => Err(from_lua_err(other.type_name(), "Function")),
        }
    }
}

// ---------------------------------------------------------------------------
// Vector (Luau) <-> Value::Vector
// ---------------------------------------------------------------------------

impl IntoLua for super::value::Vector {
    fn into_lua(self, _lua: &Lua) -> Result<Value> {
        Ok(Value::Vector(self))
    }
}

impl FromLua for super::value::Vector {
    fn from_lua(value: Value, _lua: &Lua) -> Result<Self> {
        match value {
            Value::Vector(v) => Ok(v),
            other => Err(from_lua_err(other.type_name(), "vector")),
        }
    }
}

// ---------------------------------------------------------------------------
// Buffer (Luau) <-> Value::Buffer
// ---------------------------------------------------------------------------

impl IntoLua for super::handles::Buffer {
    fn into_lua(self, _lua: &Lua) -> Result<Value> {
        Ok(Value::Buffer(self))
    }
}

impl IntoLua for &super::handles::Buffer {
    fn into_lua(self, _lua: &Lua) -> Result<Value> {
        Ok(Value::Buffer(self.clone()))
    }
}

impl FromLua for super::handles::Buffer {
    fn from_lua(value: Value, _lua: &Lua) -> Result<Self> {
        match value {
            Value::Buffer(buf) => Ok(buf),
            other => Err(from_lua_err(other.type_name(), "buffer")),
        }
    }
}

// ---------------------------------------------------------------------------
// Option<T>
// ---------------------------------------------------------------------------

impl<T: IntoLua> IntoLua for Option<T> {
    fn into_lua(self, lua: &Lua) -> Result<Value> {
        match self {
            Some(v) => v.into_lua(lua),
            None => Ok(Value::Nil),
        }
    }
}

impl<T: FromLua> FromLua for Option<T> {
    fn from_lua(value: Value, lua: &Lua) -> Result<Self> {
        match value {
            Value::Nil => Ok(None),
            other => Ok(Some(T::from_lua(other, lua)?)),
        }
    }
}

// ---------------------------------------------------------------------------
// Vec<T> <-> sequence table
// ---------------------------------------------------------------------------

impl<T: IntoLua> IntoLua for Vec<T> {
    fn into_lua(self, lua: &Lua) -> Result<Value> {
        let table = lua.create_table();
        // Lua sequences are 1-based.
        for (index, item) in (1_i64..).zip(self) {
            table.set(index, item)?;
        }
        Ok(Value::Table(table))
    }
}

impl<T: IntoLua + Clone> IntoLua for &[T] {
    fn into_lua(self, lua: &Lua) -> Result<Value> {
        let table = lua.create_table();
        for (index, item) in (1_i64..).zip(self) {
            table.raw_set(index, item.clone())?;
        }
        Ok(Value::Table(table))
    }
}

impl<T: FromLua> FromLua for Vec<T> {
    fn from_lua(value: Value, _lua: &Lua) -> Result<Self> {
        match value {
            Value::Table(t) => {
                let len = t.raw_len();
                let mut out = Vec::with_capacity(len);
                for i in 1..=len {
                    out.push(t.raw_get::<T>(i as i64)?);
                }
                Ok(out)
            }
            other => Err(Error::FromLuaConversionError {
                from: other.type_name(),
                to: "Vec".to_string(),
                message: None,
            }),
        }
    }
}

// ---------------------------------------------------------------------------
// Fixed-size arrays [T; N] <-> sequence table
// ---------------------------------------------------------------------------

impl<T: IntoLua, const N: usize> IntoLua for [T; N] {
    fn into_lua(self, lua: &Lua) -> Result<Value> {
        let table = lua.create_table();
        for (index, item) in (1_i64..).zip(self) {
            table.raw_set(index, item)?;
        }
        Ok(Value::Table(table))
    }
}

impl<T: FromLua, const N: usize> FromLua for [T; N] {
    fn from_lua(value: Value, lua: &Lua) -> Result<Self> {
        // A Luau vector converts to an array of its components (matching mlua:
        // `let v: [f64; 3] = lua.load("vector.create(1,2,3)").eval()?`).
        if let Value::Vector(v) = value {
            if N == super::value::Vector::SIZE {
                let x = T::from_lua(Value::Number(v.x() as f64), lua)?;
                let y = T::from_lua(Value::Number(v.y() as f64), lua)?;
                let z = T::from_lua(Value::Number(v.z() as f64), lua)?;
                let comps = vec![x, y, z];
                return <[T; N]>::try_from(comps).map_err(|_| Error::FromLuaConversionError {
                    from: "vector",
                    to: format!("[T; {N}]"),
                    message: None,
                });
            }
            return Err(Error::FromLuaConversionError {
                from: "vector",
                to: format!("[T; {N}]"),
                message: Some(format!(
                    "expected array of length {}, got {N}",
                    super::value::Vector::SIZE
                )),
            });
        }
        let vec: Vec<T> = Vec::from_lua(value, lua)?;
        let len = vec.len();
        <[T; N]>::try_from(vec).map_err(|_| Error::FromLuaConversionError {
            from: "table",
            to: format!("[T; {N}]"),
            message: Some(format!("expected table of length {N}, got {len}")),
        })
    }
}

// ---------------------------------------------------------------------------
// HashMap / BTreeMap <-> table
// ---------------------------------------------------------------------------

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::Hash;

impl<K: IntoLua + Eq + Hash, V: IntoLua, S: std::hash::BuildHasher> IntoLua for HashMap<K, V, S> {
    fn into_lua(self, lua: &Lua) -> Result<Value> {
        let table = lua.create_table();
        for (k, v) in self {
            table.raw_set(k, v)?;
        }
        Ok(Value::Table(table))
    }
}

impl<K: FromLua + Eq + Hash, V: FromLua, S: std::hash::BuildHasher + Default> FromLua
    for HashMap<K, V, S>
{
    fn from_lua(value: Value, _lua: &Lua) -> Result<Self> {
        match value {
            Value::Table(t) => {
                let mut out = HashMap::with_hasher(S::default());
                for pair in t.pairs::<K, V>() {
                    let (k, v) = pair?;
                    out.insert(k, v);
                }
                Ok(out)
            }
            other => Err(Error::FromLuaConversionError {
                from: other.type_name(),
                to: "HashMap".to_string(),
                message: None,
            }),
        }
    }
}

impl<K: IntoLua + Ord, V: IntoLua> IntoLua for BTreeMap<K, V> {
    fn into_lua(self, lua: &Lua) -> Result<Value> {
        let table = lua.create_table();
        for (k, v) in self {
            table.raw_set(k, v)?;
        }
        Ok(Value::Table(table))
    }
}

impl<K: FromLua + Ord, V: FromLua> FromLua for BTreeMap<K, V> {
    fn from_lua(value: Value, _lua: &Lua) -> Result<Self> {
        match value {
            Value::Table(t) => {
                let mut out = BTreeMap::new();
                for pair in t.pairs::<K, V>() {
                    let (k, v) = pair?;
                    out.insert(k, v);
                }
                Ok(out)
            }
            other => Err(Error::FromLuaConversionError {
                from: other.type_name(),
                to: "BTreeMap".to_string(),
                message: None,
            }),
        }
    }
}

// ---------------------------------------------------------------------------
// HashSet / BTreeSet <-> table (values become keys mapped to `true`)
// ---------------------------------------------------------------------------

impl<T: IntoLua + Eq + Hash, S: std::hash::BuildHasher> IntoLua for HashSet<T, S> {
    fn into_lua(self, lua: &Lua) -> Result<Value> {
        let table = lua.create_table();
        for item in self {
            table.raw_set(item, true)?;
        }
        Ok(Value::Table(table))
    }
}

impl<T: FromLua + Eq + Hash, S: std::hash::BuildHasher + Default> FromLua for HashSet<T, S> {
    fn from_lua(value: Value, lua: &Lua) -> Result<Self> {
        from_lua_set(value, lua, "HashSet", |it| {
            let mut out = HashSet::with_hasher(S::default());
            for v in it {
                out.insert(v?);
            }
            Ok(out)
        })
    }
}

impl<T: IntoLua + Ord> IntoLua for BTreeSet<T> {
    fn into_lua(self, lua: &Lua) -> Result<Value> {
        let table = lua.create_table();
        for item in self {
            table.raw_set(item, true)?;
        }
        Ok(Value::Table(table))
    }
}

impl<T: FromLua + Ord> FromLua for BTreeSet<T> {
    fn from_lua(value: Value, lua: &Lua) -> Result<Self> {
        from_lua_set(value, lua, "BTreeSet", |it| {
            let mut out = BTreeSet::new();
            for v in it {
                out.insert(v?);
            }
            Ok(out)
        })
    }
}

/// A Lua table can represent a set in two ways (matching mlua): as a sequence
/// of values `{a, b, c}`, or as a map of keys `{[a] = true, ...}`. We support
/// both: if the table has a non-empty sequence part, take its values;
/// otherwise take its keys.
fn from_lua_set<T: FromLua, C>(
    value: Value,
    _lua: &Lua,
    to: &'static str,
    build: impl FnOnce(SetIter<T>) -> Result<C>,
) -> Result<C> {
    match value {
        Value::Table(t) => {
            if t.raw_len() > 0 {
                build(SetIter::Seq(t.sequence_values::<T>()))
            } else {
                let keys: Vec<Result<T>> =
                    t.pairs::<T, Value>().map(|p| p.map(|(k, _)| k)).collect();
                build(SetIter::Keys(keys.into_iter()))
            }
        }
        other => Err(Error::FromLuaConversionError {
            from: other.type_name(),
            to: to.to_string(),
            message: None,
        }),
    }
}

enum SetIter<T: FromLua> {
    Seq(super::handles::TableSequence<T>),
    Keys(std::vec::IntoIter<Result<T>>),
}

impl<T: FromLua> Iterator for SetIter<T> {
    type Item = Result<T>;
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            SetIter::Seq(s) => s.next(),
            SetIter::Keys(k) => k.next(),
        }
    }
}

// ---------------------------------------------------------------------------
// char
// ---------------------------------------------------------------------------

impl IntoLua for char {
    fn into_lua(self, lua: &Lua) -> Result<Value> {
        Ok(Value::String(lua.create_string(self.to_string())))
    }
}

impl FromLua for char {
    fn from_lua(value: Value, lua: &Lua) -> Result<Self> {
        match value {
            Value::String(_) | Value::Integer(_) | Value::Number(_) => {}
            other => {
                return Err(Error::FromLuaConversionError {
                    from: other.type_name(),
                    to: "char".to_string(),
                    message: Some("expected string or integer".to_string()),
                });
            }
        }
        if let Value::Integer(_) | Value::Number(_) = value {
            let i = i64::from_lua(value, lua)?;
            let cp = u32::try_from(i).ok().and_then(char::from_u32);
            return cp.ok_or(Error::FromLuaConversionError {
                from: "number",
                to: "char".to_string(),
                message: Some("integer out of range for a unicode char".to_string()),
            });
        }
        let s = String::from_lua(value, lua)?;
        let mut chars = s.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) => Ok(c),
            _ => Err(Error::FromLuaConversionError {
                from: "string",
                to: "char".to_string(),
                message: Some("expected string to have exactly one char".to_string()),
            }),
        }
    }
}

// ---------------------------------------------------------------------------
// Cow<str>, Box<str>, CString
// ---------------------------------------------------------------------------

impl IntoLua for std::borrow::Cow<'_, str> {
    fn into_lua(self, lua: &Lua) -> Result<Value> {
        Ok(Value::String(lua.create_string(self.as_ref())))
    }
}

impl IntoLua for Box<str> {
    fn into_lua(self, lua: &Lua) -> Result<Value> {
        Ok(Value::String(lua.create_string(&*self)))
    }
}

impl FromLua for Box<str> {
    fn from_lua(value: Value, lua: &Lua) -> Result<Self> {
        Ok(String::from_lua(value, lua)?.into_boxed_str())
    }
}

impl IntoLua for std::ffi::CString {
    fn into_lua(self, lua: &Lua) -> Result<Value> {
        Ok(Value::String(lua.create_string(self.as_bytes())))
    }
}

impl FromLua for std::ffi::CString {
    fn from_lua(value: Value, _lua: &Lua) -> Result<Self> {
        let bytes = match value {
            Value::String(s) => s.as_bytes(),
            other => {
                return Err(Error::FromLuaConversionError {
                    from: other.type_name(),
                    to: "CString".to_string(),
                    message: None,
                });
            }
        };
        std::ffi::CString::new(bytes).map_err(|e| Error::FromLuaConversionError {
            from: "string",
            to: "CString".to_string(),
            message: Some(format!("interior nul byte: {e}")),
        })
    }
}

impl<T: IntoLua> IntoLua for Box<[T]> {
    fn into_lua(self, lua: &Lua) -> Result<Value> {
        self.into_vec().into_lua(lua)
    }
}

impl<T: FromLua> FromLua for Box<[T]> {
    fn from_lua(value: Value, lua: &Lua) -> Result<Self> {
        Ok(Vec::<T>::from_lua(value, lua)?.into_boxed_slice())
    }
}

// ---------------------------------------------------------------------------
// Variadic<T>
// ---------------------------------------------------------------------------

impl<T: IntoLua> IntoLuaMulti for Variadic<T> {
    fn into_lua_multi(self, lua: &Lua) -> Result<MultiValue> {
        let vec: Vec<T> = self.into();
        let mut m = MultiValue::with_capacity(vec.len());
        for item in vec {
            m.push_back(item.into_lua(lua)?);
        }
        Ok(m)
    }
}

impl<T: FromLua> FromLuaMulti for Variadic<T> {
    fn from_lua_multi(values: MultiValue, lua: &Lua) -> Result<Self> {
        let mut out = Vec::with_capacity(values.len());
        for v in values {
            out.push(T::from_lua(v, lua)?);
        }
        Ok(Variadic::from(out))
    }
}

// ---------------------------------------------------------------------------
// Error <-> Value::Error  +  Result<T, E> : IntoLuaMulti
// ---------------------------------------------------------------------------

impl IntoLua for super::value::LightUserData {
    fn into_lua(self, _lua: &Lua) -> Result<Value> {
        Ok(Value::LightUserData(self))
    }
}

impl FromLua for super::value::LightUserData {
    fn from_lua(value: Value, _lua: &Lua) -> Result<Self> {
        match value {
            Value::LightUserData(lud) => Ok(lud),
            other => Err(Error::FromLuaConversionError {
                from: other.type_name(),
                to: "LightUserData".to_string(),
                message: None,
            }),
        }
    }
}

impl IntoLua for Error {
    fn into_lua(self, _lua: &Lua) -> Result<Value> {
        Ok(Value::Error(Box::new(self)))
    }
}

impl FromLua for Error {
    fn from_lua(value: Value, _lua: &Lua) -> Result<Self> {
        Ok(match value {
            Value::Error(e) => *e,
            // Any other Lua value converts to a runtime error carrying its
            // string form (mirrors mlua's `convert::<Error>`).
            Value::String(s) => Error::RuntimeError(s.to_string_lossy()),
            other => Error::RuntimeError(other.to_string().unwrap_or_default()),
        })
    }
}

/// `Result<T, E>` spreads as the success values on `Ok`, or as `(nil, error)`
/// on `Err` — mirroring mlua's `IntoLuaMulti for Result`.
impl<T: IntoLuaMulti, E: IntoLua> IntoLuaMulti for std::result::Result<T, E> {
    fn into_lua_multi(self, lua: &Lua) -> Result<MultiValue> {
        match self {
            Ok(v) => v.into_lua_multi(lua),
            Err(e) => {
                let mut m = MultiValue::with_capacity(2);
                m.push_back(Value::Nil);
                m.push_back(e.into_lua(lua)?);
                Ok(m)
            }
        }
    }
}

// ---------------------------------------------------------------------------
// MultiValue passthrough
// ---------------------------------------------------------------------------

impl IntoLuaMulti for MultiValue {
    fn into_lua_multi(self, _lua: &Lua) -> Result<MultiValue> {
        Ok(self)
    }
}

impl FromLuaMulti for MultiValue {
    fn from_lua_multi(values: MultiValue, _lua: &Lua) -> Result<Self> {
        Ok(values)
    }
}

// ---------------------------------------------------------------------------
// Tuples (IntoLuaMulti / FromLuaMulti) up to 12
// ---------------------------------------------------------------------------

// `IntoLuaMulti` for tuples: each element may itself spread to multiple values
// (e.g. a trailing `Variadic<T>`), so concatenate their `MultiValue`s.
macro_rules! impl_tuple_into {
    () => {};
    ($first:ident $($rest:ident)*) => {
        impl_tuple_into!($($rest)*);

        #[allow(non_snake_case)]
        impl<$first: IntoLuaMulti, $($rest: IntoLuaMulti,)*> IntoLuaMulti for ($first, $($rest,)*) {
            fn into_lua_multi(self, lua: &Lua) -> Result<MultiValue> {
                let ($first, $($rest,)*) = self;
                let mut m = MultiValue::new();
                for v in $first.into_lua_multi(lua)? { m.push_back(v); }
                $( for v in $rest.into_lua_multi(lua)? { m.push_back(v); } )*
                Ok(m)
            }
        }
    };
}

impl_tuple_into!(A B C D E F G H I J K L);

// `FromLuaMulti` for tuples. The **last** element is parsed as a `FromLuaMulti`
// (so it may be a trailing `Variadic<T>` that consumes every remaining value);
// the preceding elements each consume exactly one value via `FromLua`.
//
// Because every `FromLua` type is also `FromLuaMulti` (the blanket impl), a
// single impl per arity with the last slot bound `FromLuaMulti` subsumes the
// all-`FromLua` case as well — no overlapping impls. Mirrors mlua's tuple
// `FromLuaMulti`, which lets the final slot soak up the rest.
macro_rules! impl_tuple_from {
    // Base: a 1-tuple is just its single `FromLuaMulti` element.
    ($last:ident;) => {
        #[allow(non_snake_case)]
        impl<$last: FromLuaMulti> FromLuaMulti for ($last,) {
            fn from_lua_multi(values: MultiValue, lua: &Lua) -> Result<Self> {
                Ok(($last::from_lua_multi(values, lua)?,))
            }
        }
    };
    ($last:ident; $head0:ident $($head:ident)*) => {
        impl_tuple_from!($last; $($head)*);

        #[allow(non_snake_case)]
        impl<$head0: FromLua, $($head: FromLua,)* $last: FromLuaMulti>
            FromLuaMulti for ($head0, $($head,)* $last,)
        {
            fn from_lua_multi(mut values: MultiValue, lua: &Lua) -> Result<Self> {
                let $head0 = $head0::from_lua(values.pop_front().unwrap_or(Value::Nil), lua)?;
                $( let $head = $head::from_lua(values.pop_front().unwrap_or(Value::Nil), lua)?; )*
                let $last = $last::from_lua_multi(values, lua)?;
                Ok(($head0, $($head,)* $last,))
            }
        }
    };
}

// Arities 1..=12 (last element `FromLuaMulti`, the rest `FromLua`).
impl_tuple_from!(L; A B C D E F G H I J K);
