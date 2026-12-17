use crate::enums::constant_number_parse_result::ConstantNumberParseResult;
use crate::records::ast_expr_constant_number::AstExprConstantNumber;

impl AstExprConstantNumber {
    pub const fn new(value: f64, parse_result: ConstantNumberParseResult) -> Self {
        Self {
            value,
            parse_result,
        }
    }
}

#[allow(non_snake_case)]
pub const fn ast_expr_constant_number_ast_expr_constant_number(
    value: f64,
    parse_result: ConstantNumberParseResult,
) -> AstExprConstantNumber {
    AstExprConstantNumber::new(value, parse_result)
}
