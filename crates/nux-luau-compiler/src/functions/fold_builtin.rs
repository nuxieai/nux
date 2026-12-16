use crate::enums::type_constant_folding::Type;
use crate::functions::bit_32::bit32;
use crate::functions::cbool::cbool;
use crate::functions::cnum::cnum;
use crate::functions::cstring_builtin_folding::cstring_c_char;
use crate::functions::cstring_builtin_folding_alt_b::cstring_c_char_usize;
use crate::functions::ctype::ctype;
use crate::functions::ctypeof::ctypeof;
use crate::functions::cvar::cvar;
use crate::functions::cvectord::cvectord;
use crate::functions::cvectorf::cvectorf;
use crate::records::constant::Constant;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_common::enums::luau_builtin_function::LuauBuiltinFunction::{self, *};

// C++ BuiltinFolding.cpp:17 `const double kRadDeg = kPi / 180.0;` (~0.0174533).
// The previous value was the inverse (180/pi), which swapped math.deg/math.rad folding.
const K_RAD_DEG: f64 = core::f64::consts::PI / 180.0;
const K_STRING_CHAR_FOLD_LIMIT: usize = 128;

#[inline]
fn as_num(c: &Constant) -> Option<f64> {
    (c.r#type == Type::Type_Number).then(|| c.data.as_number())
}

#[allow(non_snake_case)]
pub fn fold_builtin(
    string_table: &mut AstNameTable,
    bfid: i32,
    args: *const Constant,
    count: usize,
    vector_double_precision: bool,
) -> Constant {
    // `slice::from_raw_parts(null, 0)` is UB; builtins with no args pass a null
    // `args` pointer with count 0, so produce an empty slice in that case.
    let args = if count == 0 {
        &[][..]
    } else {
        unsafe { core::slice::from_raw_parts(args, count) }
    };

    let Some(builtin) = u8::try_from(bfid)
        .ok()
        .and_then(LuauBuiltinFunction::from_u8)
    else {
        return cvar();
    };

    match builtin {
        LBF_MATH_ABS => {
            if let [a0] = args {
                if let Some(x) = as_num(a0) {
                    return cnum(x.abs());
                }
            }
        }
        LBF_MATH_ACOS => {
            if let [a0] = args {
                if let Some(x) = as_num(a0) {
                    return cnum(x.acos());
                }
            }
        }
        LBF_MATH_ASIN => {
            if let [a0] = args {
                if let Some(x) = as_num(a0) {
                    return cnum(x.asin());
                }
            }
        }
        LBF_MATH_ATAN2 => {
            if let [a0, a1] = args {
                if let (Some(y), Some(x)) = (as_num(a0), as_num(a1)) {
                    return cnum(y.atan2(x));
                }
            }
        }
        LBF_MATH_ATAN => {
            if let [a0] = args {
                if let Some(x) = as_num(a0) {
                    return cnum(x.atan());
                }
            }
        }
        LBF_MATH_CEIL => {
            if let [a0] = args {
                if let Some(x) = as_num(a0) {
                    return cnum(x.ceil());
                }
            }
        }
        LBF_MATH_COSH => {
            if let [a0] = args {
                if let Some(x) = as_num(a0) {
                    return cnum(x.cosh());
                }
            }
        }
        LBF_MATH_COS => {
            if let [a0] = args {
                if let Some(x) = as_num(a0) {
                    return cnum(x.cos());
                }
            }
        }
        LBF_MATH_DEG => {
            if let [a0] = args {
                if let Some(x) = as_num(a0) {
                    return cnum(x / K_RAD_DEG);
                }
            }
        }
        LBF_MATH_EXP => {
            if let [a0] = args {
                if let Some(x) = as_num(a0) {
                    return cnum(x.exp());
                }
            }
        }
        LBF_MATH_FLOOR => {
            if let [a0] = args {
                if let Some(x) = as_num(a0) {
                    return cnum(x.floor());
                }
            }
        }
        LBF_MATH_FMOD => {
            if let [a0, a1] = args {
                if let (Some(x), Some(y)) = (as_num(a0), as_num(a1)) {
                    return cnum(x % y);
                }
            }
        }
        LBF_MATH_LDEXP => {
            if let [a0, a1] = args {
                if let (Some(n), Some(exp)) = (as_num(a0), as_num(a1)) {
                    return cnum(n * (2.0f64.powi(exp as i32)));
                }
            }
        }
        LBF_MATH_LOG10 => {
            if let [a0] = args {
                if let Some(x) = as_num(a0) {
                    return cnum(x.log10());
                }
            }
        }
        LBF_MATH_LOG => match args {
            [a0] => {
                if let Some(x) = as_num(a0) {
                    return cnum(x.ln());
                }
            }
            [a0, a1] => {
                if let (Some(x), Some(base)) = (as_num(a0), as_num(a1)) {
                    if base == 2.0 {
                        return cnum(x.log2());
                    } else if base == 10.0 {
                        return cnum(x.log10());
                    } else {
                        return cnum(x.ln() / base.ln());
                    }
                }
            }
            _ => {}
        },
        LBF_MATH_MAX => {
            if let [first, rest @ ..] = args {
                if let Some(mut r) = as_num(first) {
                    for arg in rest {
                        let Some(a) = as_num(arg) else {
                            return cvar();
                        };
                        r = if a > r { a } else { r };
                    }
                    return cnum(r);
                }
            }
        }
        LBF_MATH_MIN => {
            if let [first, rest @ ..] = args {
                if let Some(mut r) = as_num(first) {
                    for arg in rest {
                        let Some(a) = as_num(arg) else {
                            return cvar();
                        };
                        r = if a < r { a } else { r };
                    }
                    return cnum(r);
                }
            }
        }
        LBF_MATH_POW => {
            if let [a0, a1] = args {
                if let (Some(x), Some(y)) = (as_num(a0), as_num(a1)) {
                    return cnum(x.powf(y));
                }
            }
        }
        LBF_MATH_RAD => {
            if let [a0] = args {
                if let Some(x) = as_num(a0) {
                    return cnum(x * K_RAD_DEG);
                }
            }
        }
        LBF_MATH_SINH => {
            if let [a0] = args {
                if let Some(x) = as_num(a0) {
                    return cnum(x.sinh());
                }
            }
        }
        LBF_MATH_SIN => {
            if let [a0] = args {
                if let Some(x) = as_num(a0) {
                    return cnum(x.sin());
                }
            }
        }
        LBF_MATH_SQRT => {
            if let [a0] = args {
                if let Some(x) = as_num(a0) {
                    return cnum(x.sqrt());
                }
            }
        }
        LBF_MATH_TANH => {
            if let [a0] = args {
                if let Some(x) = as_num(a0) {
                    return cnum(x.tanh());
                }
            }
        }
        LBF_MATH_TAN => {
            if let [a0] = args {
                if let Some(x) = as_num(a0) {
                    return cnum(x.tan());
                }
            }
        }
        LBF_BIT32_ARSHIFT => {
            if let [a0, a1] = args {
                if let (Some(x), Some(y)) = (as_num(a0), as_num(a1)) {
                    let u = bit32(x);
                    let s = y as i32;
                    if (s as u32) < 32 {
                        return cnum((u as i32 >> s) as u32 as f64);
                    }
                }
            }
        }
        LBF_BIT32_BAND => {
            if let [first, rest @ ..] = args {
                if let Some(x) = as_num(first) {
                    let mut r = bit32(x);
                    for arg in rest {
                        let Some(v) = as_num(arg) else {
                            return cvar();
                        };
                        r &= bit32(v);
                    }
                    return cnum(f64::from(r));
                }
            }
        }
        LBF_BIT32_BNOT => {
            if let [a0] = args {
                if let Some(x) = as_num(a0) {
                    return cnum(f64::from(!bit32(x)));
                }
            }
        }
        LBF_BIT32_BOR => {
            if let [first, rest @ ..] = args {
                if let Some(x) = as_num(first) {
                    let mut r = bit32(x);
                    for arg in rest {
                        let Some(v) = as_num(arg) else {
                            return cvar();
                        };
                        r |= bit32(v);
                    }
                    return cnum(f64::from(r));
                }
            }
        }
        LBF_BIT32_BXOR => {
            if let [first, rest @ ..] = args {
                if let Some(x) = as_num(first) {
                    let mut r = bit32(x);
                    for arg in rest {
                        let Some(v) = as_num(arg) else {
                            return cvar();
                        };
                        r ^= bit32(v);
                    }
                    return cnum(f64::from(r));
                }
            }
        }
        LBF_BIT32_BTEST => {
            if let [first, rest @ ..] = args {
                if let Some(x) = as_num(first) {
                    let mut r = bit32(x);
                    for arg in rest {
                        let Some(v) = as_num(arg) else {
                            return cvar();
                        };
                        r &= bit32(v);
                    }
                    return cbool(r != 0);
                }
            }
        }
        LBF_BIT32_EXTRACT => {
            let parsed = match args {
                [a0, a1] => match (as_num(a0), as_num(a1)) {
                    (Some(x), Some(f)) => Some((bit32(x), f as i32, 1i32)),
                    _ => None,
                },
                [a0, a1, a2, ..] => match (as_num(a0), as_num(a1), as_num(a2)) {
                    (Some(x), Some(f), Some(w)) => Some((bit32(x), f as i32, w as i32)),
                    _ => None,
                },
                _ => None,
            };
            if let Some((u, f, w)) = parsed {
                if f >= 0 && w > 0 && f.checked_add(w).is_some_and(|end| end <= 32) {
                    let m = !(0xfffffffeu32 << w.saturating_sub(1));
                    return cnum(f64::from((u >> f) & m));
                }
            }
        }
        LBF_BIT32_LROTATE => {
            if let [a0, a1] = args {
                if let (Some(x), Some(y)) = (as_num(a0), as_num(a1)) {
                    let u = bit32(x);
                    let s = y as i32;
                    return cnum(f64::from(u.rotate_left((s & 31) as u32)));
                }
            }
        }
        LBF_BIT32_LSHIFT => {
            if let [a0, a1] = args {
                if let (Some(x), Some(y)) = (as_num(a0), as_num(a1)) {
                    let u = bit32(x);
                    let s = y as i32;
                    if (s as u32) < 32 {
                        return cnum(f64::from(u << s));
                    }
                }
            }
        }
        LBF_BIT32_REPLACE => {
            let parsed = match args {
                [a0, a1, a2] => match (as_num(a0), as_num(a1), as_num(a2)) {
                    (Some(n), Some(v), Some(f)) => Some((bit32(n), bit32(v), f as i32, 1i32)),
                    _ => None,
                },
                [a0, a1, a2, a3, ..] => match (as_num(a0), as_num(a1), as_num(a2), as_num(a3)) {
                    (Some(n), Some(v), Some(f), Some(w)) => {
                        Some((bit32(n), bit32(v), f as i32, w as i32))
                    }
                    _ => None,
                },
                _ => None,
            };
            if let Some((n, v, f, w)) = parsed {
                if f >= 0 && w > 0 && f.checked_add(w).is_some_and(|end| end <= 32) {
                    let m = !(0xfffffffeu32 << w.saturating_sub(1));
                    return cnum(f64::from((n & !(m << f)) | ((v & m) << f)));
                }
            }
        }
        LBF_BIT32_RROTATE => {
            if let [a0, a1] = args {
                if let (Some(x), Some(y)) = (as_num(a0), as_num(a1)) {
                    let u = bit32(x);
                    let s = y as i32;
                    return cnum(f64::from(u.rotate_right((s & 31) as u32)));
                }
            }
        }
        LBF_BIT32_RSHIFT => {
            if let [a0, a1] = args {
                if let (Some(x), Some(y)) = (as_num(a0), as_num(a1)) {
                    let u = bit32(x);
                    let s = y as i32;
                    if (s as u32) < 32 {
                        return cnum(f64::from(u >> s));
                    }
                }
            }
        }
        LBF_TYPE => {
            if let [a0] = args {
                if a0.r#type != Type::Type_Unknown {
                    return ctype(a0);
                }
            }
        }
        LBF_STRING_BYTE => match args {
            [a0] if a0.r#type == Type::Type_String => {
                if a0.string_length > 0 {
                    let s = a0.data.as_string();
                    return cnum(f64::from(unsafe { *s as u8 }));
                }
            }
            [a0, a1] if a0.r#type == Type::Type_String => {
                if let Some(idx_f) = as_num(a1) {
                    let i = idx_f as i32;
                    if i > 0 && (i as u32) <= a0.string_length {
                        let s = a0.data.as_string();
                        return cnum(f64::from(unsafe {
                            *s.add(i.saturating_sub(1) as usize) as u8
                        }));
                    }
                }
            }
            _ => {}
        },
        LBF_STRING_CHAR => {
            if count < K_STRING_CHAR_FOLD_LIMIT {
                let mut buf = [0 as core::ffi::c_char; K_STRING_CHAR_FOLD_LIMIT];
                for (slot, arg) in buf.iter_mut().zip(args.iter()) {
                    let Some(v) = as_num(arg) else {
                        return cvar();
                    };
                    let ch = v as i32;
                    if i32::from(ch as u8) != ch {
                        return cvar();
                    }
                    *slot = ch as core::ffi::c_char;
                }
                if count == 0 {
                    return cstring_c_char(c"".as_ptr());
                }
                let name = string_table.get_or_add(buf.as_ptr(), count);
                return cstring_c_char_usize(name.value, count);
            }
        }
        LBF_STRING_LEN => {
            if let [a0] = args {
                if a0.r#type == Type::Type_String {
                    return cnum(f64::from(a0.string_length));
                }
            }
        }
        LBF_TYPEOF => {
            if let [a0] = args {
                if a0.r#type != Type::Type_Unknown {
                    return ctypeof(a0);
                }
            }
        }
        LBF_STRING_SUB => {
            let parsed = match args {
                [a0, a1] if a0.r#type == Type::Type_String => {
                    as_num(a1).map(|s| (a0, s as i32, a0.string_length as i32))
                }
                [a0, a1, a2, ..] if a0.r#type == Type::Type_String => {
                    match (as_num(a1), as_num(a2)) {
                        (Some(s), Some(e)) => Some((a0, s as i32, e as i32)),
                        _ => None,
                    }
                }
                _ => None,
            };
            if let Some((a0, mut start, mut end)) = parsed {
                let str_ptr = a0.data.as_string();
                let len = a0.string_length;

                if start < 0 {
                    start = start.saturating_add((len as i32).saturating_add(1));
                }
                if end < 0 {
                    end = end.saturating_add((len as i32).saturating_add(1));
                }
                if end < 1 {
                    return cstring_c_char(c"".as_ptr());
                }
                start = start.max(1);
                end = end.min(len as i32);

                if start <= end {
                    let sub_len = end.saturating_sub(start).saturating_add(1) as usize;
                    let name = string_table.get_or_add(
                        unsafe { str_ptr.add(start.saturating_sub(1) as usize) },
                        sub_len,
                    );
                    return cstring_c_char_usize(name.value, sub_len);
                }
                return cstring_c_char(c"".as_ptr());
            }
        }
        LBF_MATH_CLAMP => {
            if let [a0, a1, a2] = args {
                if let (Some(v), Some(min), Some(max)) = (as_num(a0), as_num(a1), as_num(a2)) {
                    if min <= max {
                        let mut v = v;
                        if v < min {
                            v = min;
                        }
                        if v > max {
                            v = max;
                        }
                        return cnum(v);
                    }
                }
            }
        }
        LBF_MATH_SIGN => {
            if let [a0] = args {
                if let Some(v) = as_num(a0) {
                    return cnum(if v > 0.0 {
                        1.0
                    } else if v < 0.0 {
                        -1.0
                    } else {
                        0.0
                    });
                }
            }
        }
        LBF_MATH_ROUND => {
            if let [a0] = args {
                if let Some(x) = as_num(a0) {
                    return cnum(x.round());
                }
            }
        }
        LBF_VECTOR => {
            let components = match args {
                [a0, a1] => match (as_num(a0), as_num(a1)) {
                    (Some(x), Some(y)) => Some((x, y, 0.0, 0.0)),
                    _ => None,
                },
                [a0, a1, a2] => match (as_num(a0), as_num(a1), as_num(a2)) {
                    (Some(x), Some(y), Some(z)) => Some((x, y, z, 0.0)),
                    _ => None,
                },
                [a0, a1, a2, a3] => match (as_num(a0), as_num(a1), as_num(a2), as_num(a3)) {
                    (Some(x), Some(y), Some(z), Some(w)) => Some((x, y, z, w)),
                    _ => None,
                },
                _ => None,
            };
            if let Some((x, y, z, w)) = components {
                return if vector_double_precision {
                    cvectord(x, y, z, w)
                } else {
                    cvectorf(x as f32, y as f32, z as f32, w as f32)
                };
            }
        }
        LBF_MATH_LERP => {
            if let [a0, a1, a2] = args {
                if let (Some(a), Some(b), Some(t)) = (as_num(a0), as_num(a1), as_num(a2)) {
                    let v = if t == 1.0 { b } else { a + (b - a) * t };
                    return cnum(v);
                }
            }
        }
        LBF_MATH_ISNAN => {
            if let [a0] = args {
                if let Some(x) = as_num(a0) {
                    return cbool(x.is_nan());
                }
            }
        }
        LBF_MATH_ISINF => {
            if let [a0] = args {
                if let Some(x) = as_num(a0) {
                    return cbool(x.is_infinite());
                }
            }
        }
        LBF_MATH_ISFINITE => {
            if let [a0] = args {
                if let Some(x) = as_num(a0) {
                    return cbool(x.is_finite());
                }
            }
        }
        _ => {}
    }

    cvar()
}
