use alloc::vec::Vec;
use core::ffi::c_char;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_interp_string::AstExprInterpString;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;
use nux_luau_common::records::dense_hash_map::DenseHashMap;

use crate::enums::type_constant_folding::Type;
use crate::records::constant::{Constant, ConstantData};

pub fn fold_interp_string(
    result: &mut Constant,
    expr: &AstExprInterpString,
    constants: &mut DenseHashMap<*mut AstExpr, Constant>,
    string_table: &mut AstNameTable,
) {
    let strings = expr.strings.as_slice();
    let expressions = expr.expressions.as_slice();
    LUAU_ASSERT!(strings.len() == expressions.len().saturating_add(1));

    let mut result_length: usize = 0;
    for (index, string) in strings.iter().enumerate() {
        result_length = result_length.saturating_add(string.len());
        if let Some(&expr_ptr) = expressions.get(index) {
            let Some(c) = constants.find(&expr_ptr) else {
                LUAU_ASSERT!(false, "missing folded sub-expression constant");
                return;
            };
            LUAU_ASSERT!(c.r#type == Type::Type_String);
            result_length = result_length.saturating_add(c.string_length as usize);
        }
    }

    const K_CONSTANT_FOLD_STRING_LIMIT: usize = 4096;
    if result_length > K_CONSTANT_FOLD_STRING_LIMIT {
        return;
    }

    result.r#type = Type::Type_String;
    result.string_length = result_length as u32;

    if result_length == 0 {
        // C++ `result.valueString = ""` — a non-null pointer to a static empty C-string.
        // A null here later trips sref()'s `LUAU_ASSERT(data.begin())` when the folded
        // empty interpolation (e.g. `{empty}`) is emitted as a string constant.
        result.data = ConstantData::String(c"".as_ptr());
        return;
    }

    let mut tmp = Vec::with_capacity(result_length);

    for (index, string) in strings.iter().enumerate() {
        tmp.extend(string.as_slice().iter().map(|&b| b as u8));
        if let Some(&expr_ptr) = expressions.get(index) {
            let Some(c) = constants.find(&expr_ptr) else {
                LUAU_ASSERT!(false, "missing folded sub-expression constant");
                return;
            };
            let string_slice = c.get_string();
            tmp.extend(string_slice.as_slice().iter().map(|&b| b as u8));
        }
    }

    result.r#type = Type::Type_String;
    result.string_length = result_length as u32;
    let name = string_table.get_or_add(tmp.as_ptr() as *const c_char, tmp.len());
    result.data = ConstantData::String(name.value);
}
