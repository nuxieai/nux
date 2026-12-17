use crate::enums::constant_number_parse_result::ConstantNumberParseResult;

#[derive(Debug, Clone, Copy)]
pub struct AstExprConstantNumber {
    pub value: f64,
    pub parse_result: ConstantNumberParseResult,
}
