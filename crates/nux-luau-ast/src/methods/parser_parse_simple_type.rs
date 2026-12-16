//! Node: `cxx:Method:Luau.Ast:Ast/src/Parser.cpp:3184:parseSimpleType`
//!
//! Faithful port of `Parser::parseSimpleType` — the type-atom dispatch for
//! all simple (non-suffixed) type annotations: `nil`, `true`, `false`, string
//! singletons, interpolated-string errors, `typeof`, qualified names (`a.b`),
//! a (possibly generic) NAME reference such as `A` / `B<number>`, `{ table }`,
//! `( function )`, and `function`. Generic arguments recurse back through
//! `parse_type_params` -> `parse_type` -> `parse_simple_type`, so nested
//! references parse too. CST positions for reference parameters, `typeof`
//! parens, and string-quote details are recorded only under `store_cst_data`.

use crate::records::ast_array::AstArray;
use crate::records::ast_name::AstName;
use crate::records::ast_node::AstNode;
use crate::records::ast_type::AstType;
use crate::records::ast_type_or_pack::AstTypeOrPack;
use crate::records::ast_type_reference::AstTypeReference;
use crate::records::ast_type_singleton_bool::AstTypeSingletonBool;
use crate::records::ast_type_singleton_string::AstTypeSingletonString;
use crate::records::ast_type_typeof::AstTypeTypeof;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::name::Name;
use crate::records::parser::Parser;
use crate::records::position::Position;
use crate::rtti::AstNodeClass;
use crate::scratch::ScratchPosition;
use alloc::boxed::Box;

impl Parser<'_, '_> {
    #[inline(never)]
    fn parse_simple_type_typeof(
        &mut self,
        start: Location,
    ) -> Result<AstTypeOrPack, crate::records::parser::ParseAbort> {
        let typeof_begin = *self.lexer.current();
        let open_paren_found = self.expect_and_consume_char('(', "typeof type")?;

        let expr = self.parse_expr_i32(0)?;

        let end = self.lexer.current().location;
        let close_paren_found = self.expect_match_and_consume(
            ')',
            &crate::records::match_lexeme::MatchLexeme::new(&typeof_begin),
            false,
        )?;

        let node = self.alloc(AstTypeTypeof::new(
            Location::new(start.begin, end.end),
            expr,
        )) as *mut AstType;
        if self.options.store_cst_data {
            self.record_cst_type_typeof(
                node as *mut AstNode,
                if open_paren_found {
                    typeof_begin.location.begin
                } else {
                    Position::missing()
                },
                if close_paren_found {
                    end.begin
                } else {
                    Position::missing()
                },
            );
        }
        Ok(AstTypeOrPack {
            r#type: node,
            type_pack: core::ptr::null_mut(),
        })
    }

    #[inline(never)]
    fn parse_simple_type_name_with_cst(
        &mut self,
        start: Location,
        prefix: Option<AstName>,
        prefix_point_position: Position,
        prefix_location: Option<Location>,
        prefix_local: *mut crate::records::ast_local::AstLocal,
        name: Name,
    ) -> Result<AstTypeOrPack, crate::records::parser::ParseAbort> {
        let mut has_parameters = false;
        let mut parameters = AstArray {
            data: core::ptr::null_mut(),
            size: 0,
        };
        let mut parameters_opening_position = Position::missing();
        let mut guard = self.scratch_guard::<ScratchPosition>();
        let parameters_comma_positions = guard.mark();
        let p = guard.parser();
        let mut parameters_closing_position = Position::missing();

        if p.lexer.current().r#type == Type::Less {
            has_parameters = true;
            parameters = p.parse_type_params(
                Some(&mut parameters_opening_position),
                Some(parameters_comma_positions),
                Some(&mut parameters_closing_position),
            )?;
        }

        let end = *p.lexer.previous_location();

        let node = p.alloc(AstTypeReference::new(
            Location::new(start.begin, end.end),
            prefix,
            name.name,
            prefix_location,
            name.location,
            has_parameters,
            parameters,
            prefix_local,
        )) as *mut AstType;
        p.record_cst_type_reference(
            node as *mut AstNode,
            prefix_point_position,
            parameters_opening_position,
            parameters_comma_positions,
            parameters_closing_position,
        );
        Ok(AstTypeOrPack {
            r#type: node,
            type_pack: core::ptr::null_mut(),
        })
    }

    #[inline(never)]
    fn report_unexpected_dot3_after_type_name(
        &mut self,
    ) -> Result<(), crate::records::parser::ParseAbort> {
        self.report(
            self.lexer.current().location,
            format_args!(
                "Unexpected '...' after type name; type pack is not allowed in this context"
            ),
        )?;
        self.next_lexeme();
        Ok(())
    }

    #[inline(never)]
    fn parse_simple_type_name(
        &mut self,
    ) -> Result<AstTypeOrPack, crate::records::parser::ParseAbort> {
        let start = self.lexer.current().location;
        let mut prefix: Option<AstName> = None;
        let mut prefix_point_position = Position::missing();
        let mut prefix_location: Option<Location> = None;
        let mut prefix_local = core::ptr::null_mut();
        let mut name = self.parse_name("type name")?;

        if self.lexer.current().r#type == Type(b'.' as i32) {
            prefix_point_position = self.lexer.current().location.begin;
            self.next_lexeme();

            prefix = Some(name.name);
            prefix_location = Some(name.location);

            if nux_luau_common::FFlag::LuauTrackPrefixLocal.get() {
                prefix_local = self
                    .local_map
                    .find(&name.name)
                    .copied()
                    .filter(|local| !local.is_null())
                    .unwrap_or(core::ptr::null_mut());
            }

            name = self.parse_index_name("field name", &prefix_point_position)?;
        } else if self.lexer.current().r#type == Type::Dot3 {
            self.report_unexpected_dot3_after_type_name()?;
        } else if self.lexer.names().eq_str(name.name, "typeof") {
            return self.parse_simple_type_typeof(start);
        }

        if self.options.store_cst_data {
            return self.parse_simple_type_name_with_cst(
                start,
                prefix,
                prefix_point_position,
                prefix_location,
                prefix_local,
                name,
            );
        }

        let mut has_parameters = false;
        let mut parameters = AstArray {
            data: core::ptr::null_mut(),
            size: 0,
        };
        if self.lexer.current().r#type == Type::Less {
            has_parameters = true;
            parameters = self.parse_type_params(None, None, None)?;
        }

        let end = *self.lexer.previous_location();

        let node = self.alloc(AstTypeReference::new(
            Location::new(start.begin, end.end),
            prefix,
            name.name,
            prefix_location,
            name.location,
            has_parameters,
            parameters,
            prefix_local,
        )) as *mut AstType;
        Ok(AstTypeOrPack {
            r#type: node,
            type_pack: core::ptr::null_mut(),
        })
    }

    /// Cold/non-recursive simple-type arms kept out-of-line so recursive type
    /// parsing (`parse_type_bool -> parse_simple_type -> parse_table_type /
    /// parse_function_type`) keeps a minimal stack frame in debug/WASM builds.
    #[inline(never)]
    fn parse_simple_type_other(
        &mut self,
        allow_pack: bool,
        in_declaration_context: bool,
    ) -> Result<AstTypeOrPack, crate::records::parser::ParseAbort> {
        let start = self.lexer.current().location;
        let ty = self.lexer.current().r#type;

        if ty == Type::Attribute || ty == Type::AttributeOpen {
            if !in_declaration_context {
                return Ok(AstTypeOrPack {
                    r#type: self.report_type_error(
                        start,
                        AstArray {
                            data: core::ptr::null_mut(),
                            size: 0,
                        },
                        format_args!("attributes are not allowed in declaration context"),
                    )? as *mut AstType,
                    type_pack: core::ptr::null_mut(),
                });
            } else {
                let attributes = Parser::parse_attributes(self, false)?;
                return self.parse_function_type(allow_pack, &attributes);
            }
        } else if ty == Type::ReservedNil {
            self.next_lexeme();
            let node = {
                let __alloc_val = AstTypeReference::new(
                    start,
                    None,
                    self.name_nil,
                    None,
                    start,
                    false,
                    AstArray {
                        data: core::ptr::null_mut(),
                        size: 0,
                    },
                    core::ptr::null_mut(),
                );
                self.alloc(__alloc_val) as *mut AstType
            };
            return Ok(AstTypeOrPack {
                r#type: node,
                type_pack: core::ptr::null_mut(),
            });
        } else if ty == Type::ReservedTrue {
            self.next_lexeme();
            return Ok(AstTypeOrPack {
                r#type: self.alloc(AstTypeSingletonBool::new(start, true)) as *mut AstType,
                type_pack: core::ptr::null_mut(),
            });
        } else if ty == Type::ReservedFalse {
            self.next_lexeme();
            return Ok(AstTypeOrPack {
                r#type: self.alloc(AstTypeSingletonBool::new(start, false)) as *mut AstType,
                type_pack: core::ptr::null_mut(),
            });
        } else if ty == Type::RawString || ty == Type::QuotedString {
            let mut style = crate::enums::quote_style_cst::QuoteStyle::QuotedDouble;
            let mut block_depth: u32 = 0;
            if self.options.store_cst_data {
                let (s, bd) = self.extract_string_details();
                style = s;
                block_depth = bd;
            }

            let mut original_string: Box<[u8]> = Box::default();

            if let Some(value) = self.parse_char_array(if self.options.store_cst_data {
                Some(&mut original_string)
            } else {
                None
            }) {
                let node = self.alloc(AstTypeSingletonString::new(start, value)) as *mut AstType;
                if self.options.store_cst_data {
                    self.record_cst_type_singleton_string(
                        node as *mut AstNode,
                        original_string,
                        style,
                        block_depth,
                    );
                }
                return Ok(AstTypeOrPack {
                    r#type: node,
                    type_pack: core::ptr::null_mut(),
                });
            } else {
                return Ok(AstTypeOrPack {
                    r#type: self.report_type_error(
                        start,
                        AstArray {
                            data: core::ptr::null_mut(),
                            size: 0,
                        },
                        format_args!("String literal contains malformed escape sequence"),
                    )? as *mut AstType,
                    type_pack: core::ptr::null_mut(),
                });
            }
        } else if ty == Type::InterpStringBegin || ty == Type::InterpStringSimple {
            self.parse_interp_string()?;
            return Ok(AstTypeOrPack {
                r#type: self.report_type_error(
                    start,
                    AstArray {
                        data: core::ptr::null_mut(),
                        size: 0,
                    },
                    format_args!("Interpolated string literals cannot be used as types"),
                )? as *mut AstType,
                type_pack: core::ptr::null_mut(),
            });
        } else if ty == Type::BrokenString {
            self.next_lexeme();
            return Ok(AstTypeOrPack {
                r#type: self.report_type_error(
                    start,
                    AstArray {
                        data: core::ptr::null_mut(),
                        size: 0,
                    },
                    format_args!("Malformed string; did you forget to finish it?"),
                )? as *mut AstType,
                type_pack: core::ptr::null_mut(),
            });
        } else if ty == Type::ReservedFunction {
            self.next_lexeme();

            return Ok(AstTypeOrPack {
                r#type: self.report_type_error(
                    start,
                    AstArray {
                        data: core::ptr::null_mut(),
                        size: 0,
                    },
                    format_args!(
                        "Using 'function' as a type annotation is not supported, consider replacing with a function type annotation e.g. '(...any) -> ...any'"
                    ),
                )? as *mut AstType,
                type_pack: core::ptr::null_mut(),
            });
        }

        // For a missing type annotation, capture 'space' between last token and the next one
        let ast_error_location = Location::new(self.lexer.previous_location().end, start.begin);
        // The parse error includes the next lexeme to make it easier to display where the error is.
        let parse_error_location = Location::new(self.lexer.previous_location().end, start.end);
        let current_str = self
            .lexer
            .current()
            .to_string(self.lexer.source(), self.lexer.names());
        Ok(AstTypeOrPack {
            r#type: self.report_missing_type_error(
                parse_error_location,
                ast_error_location,
                format_args!("Expected type, got {}", current_str),
            )? as *mut AstType,
            type_pack: core::ptr::null_mut(),
        })
    }

    pub fn parse_simple_type(
        &mut self,
        allow_pack: bool,
        in_declaration_context: bool,
    ) -> Result<AstTypeOrPack, crate::records::parser::ParseAbort> {
        self.increment_recursion_counter("type annotation")?;

        let ty = self.lexer.current().r#type;
        if ty == Type(b'{' as i32) {
            return Ok(AstTypeOrPack {
                r#type: self.parse_table_type(in_declaration_context)?,
                type_pack: core::ptr::null_mut(),
            });
        }
        if ty == Type('(' as i32) || ty == Type::Less {
            let empty_attrs = AstArray {
                data: core::ptr::null_mut(),
                size: 0,
            };
            return self.parse_function_type(allow_pack, &empty_attrs);
        }
        if ty == Type::Name {
            return self.parse_simple_type_name();
        }
        self.parse_simple_type_other(allow_pack, in_declaration_context)
    }
}
