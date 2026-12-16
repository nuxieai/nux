use crate::records::ast_array::AstArray;
use crate::records::ast_expr::AstExpr;
use crate::records::ast_expr_interp_string::AstExprInterpString;
use crate::records::cst_expr_interp_string::CstExprInterpString;
use crate::records::lexer::Lexer;
use crate::records::location::Location;
use crate::records::parser::Parser;
use crate::scratch::{ScratchExpr, ScratchPosition, ScratchString, ScratchString2};
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl Parser {
    pub fn parse_interp_string(
        &mut self,
    ) -> Result<*mut AstExpr, crate::records::parser::ParseAbort> {
        let mut guard =
            self.scratch_guard4::<ScratchString, ScratchString2, ScratchPosition, ScratchExpr>();
        let (strings, source_strings, string_positions, expressions) = guard.marks();
        let p = guard.parser();

        let start_location = p.lexer.current().location;
        let mut end_location = start_location;

        loop {
            let current_lexeme = *p.lexer.current();
            LUAU_ASSERT!(
                current_lexeme.r#type == crate::records::lexeme::Type::InterpStringBegin
                    || current_lexeme.r#type == crate::records::lexeme::Type::InterpStringMid
                    || current_lexeme.r#type == crate::records::lexeme::Type::InterpStringEnd
                    || current_lexeme.r#type == crate::records::lexeme::Type::InterpStringSimple
            );

            end_location = current_lexeme.location;

            let length = current_lexeme.get_length() as usize;
            let data_ptr = current_lexeme.data.as_data();
            let bytes = unsafe { core::slice::from_raw_parts(data_ptr as *const u8, length) };

            if p.options.store_cst_data {
                let source_string = p.copy_bytes(bytes);
                p.scratch_push(source_strings, source_string);
                p.scratch_push(string_positions, current_lexeme.location.begin);
            }

            let mut data = bytes.to_vec();
            if !Lexer::fixup_quoted_bytes(&mut data) {
                p.next_lexeme();
                return Ok(p.report_expr_error(
                    Location::new(start_location.begin, end_location.end),
                    AstArray {
                        data: core::ptr::null_mut(),
                        size: 0,
                    },
                    format_args!("Interpolated string literal contains malformed escape sequence"),
                )? as *mut AstExpr);
            }

            let chars = p.copy_bytes(&data);
            p.next_lexeme();
            p.scratch_push(strings, chars);

            if current_lexeme.r#type == crate::records::lexeme::Type::InterpStringEnd
                || current_lexeme.r#type == crate::records::lexeme::Type::InterpStringSimple
            {
                break;
            }

            let mut error_while_checking = false;

            match p.lexer.current().r#type {
                crate::records::lexeme::Type::InterpStringMid
                | crate::records::lexeme::Type::InterpStringEnd => {
                    error_while_checking = true;
                    p.next_lexeme();
                    let err = p.report_expr_error(
                        end_location,
                        AstArray {
                            data: core::ptr::null_mut(),
                            size: 0,
                        },
                        format_args!(
                            "Malformed interpolated string, expected expression inside '{{}}'"
                        ),
                    )? as *mut AstExpr;
                    p.scratch_push(expressions, err);
                }
                crate::records::lexeme::Type::BrokenString => {
                    error_while_checking = true;
                    p.next_lexeme();
                    let err = p.report_expr_error(
                        end_location,
                        AstArray {
                            data: core::ptr::null_mut(),
                            size: 0,
                        },
                        format_args!("Malformed interpolated string; did you forget to add a '`'?"),
                    )? as *mut AstExpr;
                    p.scratch_push(expressions, err);
                }
                _ => {
                    let expr = p.parse_expr_i32(0)?;
                    p.scratch_push(expressions, expr);
                }
            }

            if error_while_checking {
                break;
            }

            match p.lexer.current().r#type {
                crate::records::lexeme::Type::InterpStringBegin
                | crate::records::lexeme::Type::InterpStringMid
                | crate::records::lexeme::Type::InterpStringEnd => {}
                crate::records::lexeme::Type::BrokenInterpDoubleBrace => {
                    p.next_lexeme();
                    return Ok(p.report_expr_error(
                        end_location,
                        AstArray {
                            data: core::ptr::null_mut(),
                            size: 0,
                        },
                        format_args!("Double braces are not permitted within interpolated strings; did you mean '\\{{'?"),
                    )? as *mut AstExpr);
                }
                crate::records::lexeme::Type::BrokenString | crate::records::lexeme::Type::Eof => {
                    if p.lexer.current().r#type == crate::records::lexeme::Type::BrokenString {
                        p.next_lexeme();
                    }
                    let strings_array = p.copy_scratch(strings);
                    let expressions_array = p.copy_scratch(expressions);
                    let prev_end = p.lexer.previous_location().end;
                    let node = p.alloc(AstExprInterpString::new(
                        Location::new(start_location.begin, prev_end),
                        strings_array,
                        expressions_array,
                    ));

                    if p.options.store_cst_data {
                        let source_strings_array = p.copy_scratch(source_strings);
                        let string_positions_array = p.copy_scratch(string_positions);
                        let cst_node = p.alloc(CstExprInterpString::new(
                            source_strings_array,
                            string_positions_array,
                        ));
                        p.cst_node_map.try_insert(
                            node as *mut crate::records::ast_node::AstNode,
                            cst_node as *mut crate::records::cst_node::CstNode,
                        );
                    }

                    if let Some(top) = p.lexer.peek_brace_stack_top() {
                        if top == crate::enums::brace_type::BraceType::InterpolatedString {
                            let prev_loc = *p.lexer.previous_location();
                            p.report_location_c_char_item(
                                prev_loc,
                                format_args!(
                                    "Malformed interpolated string; did you forget to add a '}}'?"
                                ),
                            )?;
                        }
                    } else {
                        let prev_loc = *p.lexer.previous_location();
                        p.report_location_c_char_item(
                            prev_loc,
                            format_args!(
                                "Malformed interpolated string; did you forget to add a '`'?"
                            ),
                        )?;
                    }

                    return Ok(node as *mut AstExpr);
                }
                _ => {
                    let current_str = p.lexer.current().to_string();
                    return Ok(p.report_expr_error(
                        end_location,
                        AstArray {
                            data: core::ptr::null_mut(),
                            size: 0,
                        },
                        format_args!("Malformed interpolated string, got {}", current_str),
                    )? as *mut AstExpr);
                }
            }
        }

        let strings_array = p.copy_scratch(strings);
        let expressions_array = p.copy_scratch(expressions);
        let node = p.alloc(AstExprInterpString::new(
            Location::new(start_location.begin, end_location.end),
            strings_array,
            expressions_array,
        ));

        if p.options.store_cst_data {
            let source_strings_array = p.copy_scratch(source_strings);
            let string_positions_array = p.copy_scratch(string_positions);
            let cst_node = p.alloc(CstExprInterpString::new(
                source_strings_array,
                string_positions_array,
            ));
            p.cst_node_map.try_insert(
                node as *mut crate::records::ast_node::AstNode,
                cst_node as *mut crate::records::cst_node::CstNode,
            );
        }

        Ok(node as *mut AstExpr)
    }
}
