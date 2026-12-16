use crate::records::ast_array::AstArray;
use crate::records::ast_expr::AstExpr;
use crate::records::ast_expr_constant_string::AstExprConstantString;
use crate::records::ast_node::AstNode;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::parser::Parser;
use alloc::boxed::Box;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl Parser<'_, '_> {
    pub fn parse_string(&mut self) -> Result<*mut AstExpr, crate::records::parser::ParseAbort> {
        let location: Location = self.lexer.current().location;

        let style = match self.lexer.current().r#type {
            Type::QuotedString | Type::InterpStringSimple => AstExprConstantString::QuotedSimple,
            Type::RawString => AstExprConstantString::QuotedRaw,
            _ => {
                LUAU_ASSERT!(false);
                AstExprConstantString::QuotedSimple
            }
        };

        let mut full_style = crate::enums::quote_style_cst::QuoteStyle::QuotedDouble;
        let mut block_depth: u32 = 0;

        if self.options.store_cst_data {
            let (fs, bd) = self.extract_string_details();
            full_style = fs;
            block_depth = bd;
        }

        let mut original_string: Box<[u8]> = Box::default();

        Ok(
            if let Some(value) = self.parse_char_array(if self.options.store_cst_data {
                Some(&mut original_string)
            } else {
                None
            }) {
                let node = self.alloc(AstExprConstantString {
                    base: AstExpr {
                        base: crate::records::ast_node::AstNode {
                            class_index:
                                <AstExprConstantString as crate::rtti::AstNodeClass>::CLASS_INDEX,
                            location,
                        },
                    },
                    value,
                    quote_style: style,
                });

                if self.options.store_cst_data {
                    self.record_cst_expr_constant_string(
                        node as *mut AstNode,
                        original_string,
                        full_style,
                        block_depth,
                    );
                }

                node as *mut AstExpr
            } else {
                self.report_expr_error(
                    location,
                    AstArray {
                        data: core::ptr::null_mut(),
                        size: 0,
                    },
                    format_args!("String literal contains malformed escape sequence"),
                )? as *mut AstExpr
            },
        )
    }
}
