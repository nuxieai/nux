use crate::arena::AstSlice;
use crate::enums::quote_style_ast::QuoteStyle;
use crate::records::ast_expr_constant_string::AstExprConstantString;

impl AstExprConstantString {
    pub const fn new(value: AstSlice<u8>, quote_style: QuoteStyle) -> Self {
        Self { value, quote_style }
    }
}

#[allow(non_snake_case)]
pub const fn ast_expr_constant_string_ast_expr_constant_string(
    value: AstSlice<u8>,
    quote_style: QuoteStyle,
) -> AstExprConstantString {
    AstExprConstantString::new(value, quote_style)
}
