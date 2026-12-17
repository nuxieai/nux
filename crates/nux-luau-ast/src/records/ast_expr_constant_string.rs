use crate::arena::AstSlice;
use crate::enums::quote_style_ast::QuoteStyle;

#[derive(Debug, Clone, Copy)]
pub struct AstExprConstantString {
    pub value: AstSlice<u8>,
    pub quote_style: QuoteStyle,
}

#[allow(non_upper_case_globals)]
impl AstExprConstantString {
    pub const QuotedSimple: QuoteStyle = QuoteStyle::QuotedSimple;
    pub const QuotedSingle: QuoteStyle = QuoteStyle::QuotedSingle;
    pub const QuotedRaw: QuoteStyle = QuoteStyle::QuotedRaw;
    pub const Unquoted: QuoteStyle = QuoteStyle::Unquoted;
}

#[allow(non_camel_case_types)]
pub type ast_expr_constant_string = AstExprConstantString;
