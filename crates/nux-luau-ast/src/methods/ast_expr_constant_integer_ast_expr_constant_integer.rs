use crate::enums::constant_number_parse_result::ConstantNumberParseResult;
use crate::records::ast_expr_constant_integer::AstExprConstantInteger;

impl AstExprConstantInteger {
    pub const fn new(value: i64, parse_result: ConstantNumberParseResult) -> Self {
        Self {
            value,
            parse_result,
        }
    }
}

#[allow(non_snake_case)]
pub const fn ast_expr_constant_integer_ast_expr_constant_integer(
    value: i64,
    parse_result: ConstantNumberParseResult,
) -> AstExprConstantInteger {
    AstExprConstantInteger::new(value, parse_result)
}
