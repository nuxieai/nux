use crate::enums::constant_number_parse_result::ConstantNumberParseResult;
use crate::functions::parse_double::parse_double;
use crate::functions::parse_integer_64::parse_integer_64;
use crate::records::ast_array::AstArray;
use crate::records::ast_expr::AstExpr;
use crate::records::ast_expr_constant_integer::AstExprConstantInteger;
use crate::records::ast_expr_constant_number::AstExprConstantNumber;
use crate::records::cst_expr_constant_integer::CstExprConstantInteger;
use crate::records::cst_expr_constant_number::CstExprConstantNumber;
use crate::records::parser::Parser;
use nux_luau_common::FFlag;

impl Parser<'_, '_> {
    pub fn parse_number(&mut self) -> Result<*mut AstExpr, crate::records::parser::ParseAbort> {
        // scratchData.assign(lexer.current().data, lexer.current().getLength());
        let current = *self.lexer.current();
        let start = current.location;
        let bytes = current.data_bytes(self.lexer.source()).unwrap_or(&[]);

        self.scratch_data.clear();
        self.scratch_data.extend_from_slice(bytes);

        let mut source_data = AstArray::default();
        if self.options.store_cst_data {
            source_data = self.copy_bytes(bytes);
        }

        // Remove all internal _
        if self.scratch_data.contains(&b'_') {
            self.scratch_data.retain(|&b| b != b'_');
        }

        Ok(
            if FFlag::LuauIntegerType2.get() && self.scratch_data.ends_with(b"i") {
                let mut value: i64 = 0;
                let num_str = core::str::from_utf8(&self.scratch_data).unwrap_or("");
                let result: ConstantNumberParseResult =
                    if num_str.starts_with("0x") || num_str.starts_with("0X") {
                        parse_integer_64(&mut value, num_str, 16)
                    } else if let Some(bin_str) = num_str
                        .strip_prefix("0b")
                        .or_else(|| num_str.strip_prefix("0B"))
                    {
                        parse_integer_64(&mut value, bin_str, 2)
                    } else {
                        parse_integer_64(&mut value, num_str, 10)
                    };

                self.next_lexeme();

                if result == ConstantNumberParseResult::Malformed {
                    return Ok(self.report_expr_error(
                        start,
                        AstArray::default(),
                        format_args!("Malformed integer"),
                    )? as *mut AstExpr);
                }

                if result != ConstantNumberParseResult::Ok {
                    return Ok(self.report_expr_error(
                        start,
                        AstArray::default(),
                        format_args!("Integer overflow"),
                    )? as *mut AstExpr);
                }

                let node = self.alloc(AstExprConstantInteger {
                    base: AstExpr {
                        base: crate::records::ast_node::AstNode {
                            class_index:
                                <AstExprConstantInteger as crate::rtti::AstNodeClass>::CLASS_INDEX,
                            location: start,
                        },
                    },
                    value,
                    parse_result: result,
                });

                if self.options.store_cst_data {
                    let cst_node = self.alloc(CstExprConstantInteger {
                        base: crate::records::cst_node::CstNode {
                            class_index:
                                <CstExprConstantInteger as crate::rtti::CstNodeClass>::CLASS_INDEX,
                        },
                        value: source_data,
                    });
                    self.cst_node_map.try_insert(
                        node as *mut crate::records::ast_node::AstNode,
                        cst_node as *mut crate::records::cst_node::CstNode,
                    );
                }

                node as *mut AstExpr
            } else {
                let mut value: f64 = 0.0;
                let num_str = core::str::from_utf8(&self.scratch_data).unwrap_or("");
                let result = parse_double(&mut value, num_str);

                self.next_lexeme();

                if result == ConstantNumberParseResult::Malformed {
                    return Ok(self.report_expr_error(
                        start,
                        AstArray::default(),
                        format_args!("Malformed number"),
                    )? as *mut AstExpr);
                }

                let node = self.alloc(AstExprConstantNumber {
                    base: AstExpr {
                        base: crate::records::ast_node::AstNode {
                            class_index:
                                <AstExprConstantNumber as crate::rtti::AstNodeClass>::CLASS_INDEX,
                            location: start,
                        },
                    },
                    value,
                    parse_result: result,
                });

                if self.options.store_cst_data {
                    let cst_node = self.alloc(CstExprConstantNumber {
                        base: crate::records::cst_node::CstNode {
                            class_index:
                                <CstExprConstantNumber as crate::rtti::CstNodeClass>::CLASS_INDEX,
                        },
                        value: source_data,
                    });
                    self.cst_node_map.try_insert(
                        node as *mut crate::records::ast_node::AstNode,
                        cst_node as *mut crate::records::cst_node::CstNode,
                    );
                }

                node as *mut AstExpr
            },
        )
    }
}
