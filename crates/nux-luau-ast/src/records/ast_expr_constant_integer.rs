use crate::enums::constant_number_parse_result::ConstantNumberParseResult;

#[derive(Debug, Clone, Copy)]
#[allow(non_camel_case_types)]
pub struct AstExprConstantInteger {
    pub value: i64,
    pub parse_result: ConstantNumberParseResult,
}
