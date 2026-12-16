use crate::functions::cnum::cnum;
use crate::functions::cvar::cvar;
use crate::records::constant::Constant;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;

pub(crate) const kPi: f64 = core::f64::consts::PI;
pub(crate) const kNan: f64 = f64::NAN;
pub(crate) const kE: f64 = core::f64::consts::E;
#[allow(clippy::excessive_precision)]
pub(crate) const kPhi: f64 = 1.61803398874989484820;
pub(crate) const kSqrt2: f64 = core::f64::consts::SQRT_2;
#[allow(clippy::excessive_precision)]
pub(crate) const kTau: f64 = 6.28318530717958647693;

pub(crate) fn fold_builtin_math(names: &AstNameTable, index: AstName) -> Constant {
    match names.as_bytes(index) {
        b"pi" => cnum(kPi),
        b"huge" => cnum(f64::INFINITY),
        b"nan" => cnum(kNan),
        b"e" => cnum(kE),
        b"phi" => cnum(kPhi),
        b"sqrt2" => cnum(kSqrt2),
        b"tau" => cnum(kTau),
        _ => cvar(),
    }
}
