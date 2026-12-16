use alloc::vec::Vec;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_interp_string::AstExprInterpString;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;
use nux_luau_common::records::dense_hash_map::DenseHashMap;

use crate::enums::type_constant_folding::Type;
use crate::records::constant::{ConstStrId, ConstStringPool, Constant, ConstantData};

pub fn fold_interp_string(
    result: &mut Constant,
    expr: &AstExprInterpString,
    constants: &mut DenseHashMap<*mut AstExpr, Constant>,
    const_strings: &mut ConstStringPool<'_>,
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
            result_length = result_length.saturating_add(c.string_len() as usize);
        }
    }

    const K_CONSTANT_FOLD_STRING_LIMIT: usize = 4096;
    if result_length > K_CONSTANT_FOLD_STRING_LIMIT {
        return;
    }

    if result_length == 0 {
        result.r#type = Type::Type_String;
        result.data = ConstantData::String(ConstStrId::EMPTY);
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
            tmp.extend_from_slice(const_strings.get(c.as_const_str()));
        }
    }

    if let Some(id) = const_strings.intern_bytes(&tmp) {
        result.r#type = Type::Type_String;
        result.data = ConstantData::String(id);
    }
}
