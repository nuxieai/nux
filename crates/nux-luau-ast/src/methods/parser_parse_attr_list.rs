use crate::functions::is_constant_literal::is_constant_literal;
use crate::functions::is_literal_table::is_literal_table;
use crate::records::ast_array::AstArray;
use crate::records::ast_attr::{AstAttr, AstAttrType};
use crate::records::ast_expr::AstExpr;
use crate::records::ast_name::AstName;
use crate::records::ast_node::AstNode;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::match_lexeme::MatchLexeme;
use crate::records::parser::Parser;
use crate::records::position::Position;
use crate::scratch::{
    PositionScratch, ScratchAttr, ScratchMark, ScratchPosition, ScratchPosition2,
};

impl Parser<'_, '_> {
    pub(crate) fn parse_attr_list(
        &mut self,
        attributes: ScratchMark<ScratchAttr>,
        collect_cst_attr_lists: bool,
    ) -> Result<(), crate::records::parser::ParseAbort> {
        let open = *self.lexer.current();
        nux_luau_common::LUAU_ASSERT!(open.r#type == Type::AttributeOpen);
        self.next_lexeme();

        let empty: AstArray<*mut AstExpr> = AstArray::default();
        let mut guard = self.scratch_guard::<ScratchPosition>();
        let comma_positions = guard.mark();
        let p = guard.parser();

        if p.lexer.current().r#type != Type(']' as i32) {
            loop {
                let name = p.parse_name("attribute name")?;
                let name_loc = name.location;
                let attr_name = name.name.value;
                let arg_open = *p.lexer.current();
                let arg_open_type = arg_open.r#type;

                if arg_open_type == Type::RawString
                    || arg_open_type == Type::QuotedString
                    || arg_open_type == Type('{' as i32)
                    || arg_open_type == Type('(' as i32)
                {
                    let open_paren_position = if arg_open_type == Type('(' as i32) {
                        arg_open.location.begin
                    } else {
                        Position::missing()
                    };
                    let mut arg_guard = p.scratch_guard::<ScratchPosition2>();
                    let arg_comma_positions = arg_guard.mark();
                    let p = arg_guard.parser();
                    let mut close_paren_position = Position::missing();
                    let (args, args_location, _) = if p.options.store_cst_data {
                        p.parse_call_list(
                            Some(PositionScratch::Secondary),
                            Some(&mut close_paren_position),
                        )?
                    } else {
                        p.parse_call_list(None, None)?
                    };

                    for arg in args.iter() {
                        if !is_constant_literal(*arg) && !is_literal_table(*arg) {
                            p.report(
                                args_location,
                                format_args!(
                                    "Only literals can be passed as arguments for attributes"
                                ),
                            )?;
                        }
                    }

                    let attr_name_str =
                        unsafe { core::ffi::CStr::from_ptr(attr_name).to_string_lossy() };
                    let ty = p.validate_attribute(name_loc, &attr_name_str, attributes, &args)?;
                    let node = p.alloc(
                        AstAttr::ast_attr_location_type_item_ast_array_ast_expr_ast_name(
                            Location::new(name_loc.begin, args_location.end),
                            ty.unwrap_or(AstAttrType::Unknown),
                            args,
                            AstName { value: attr_name },
                        ),
                    );
                    if p.options.store_cst_data {
                        p.record_cst_parametrized_attr(
                            node as *mut AstNode,
                            open_paren_position,
                            close_paren_position,
                            arg_comma_positions,
                        );
                    }
                    p.scratch_push(attributes, node);
                } else {
                    let attr_name_str =
                        unsafe { core::ffi::CStr::from_ptr(attr_name).to_string_lossy() };
                    let ty = p.validate_attribute(name_loc, &attr_name_str, attributes, &empty)?;
                    let node = p.alloc(
                        AstAttr::ast_attr_location_type_item_ast_array_ast_expr_ast_name(
                            name_loc,
                            ty.unwrap_or(AstAttrType::Unknown),
                            empty,
                            AstName { value: attr_name },
                        ),
                    );
                    if p.options.store_cst_data {
                        p.record_cst_attr(node as *mut AstNode, false);
                    }
                    p.scratch_push(attributes, node);
                }

                if p.lexer.current().r#type == Type(',' as i32) {
                    if p.options.store_cst_data {
                        let pos = p.lexer.current().location.begin;
                        p.scratch_push(comma_positions, pos);
                    }
                    p.next_lexeme();
                } else {
                    break;
                }
            }
        } else {
            let end_loc = p.lexer.current().location;
            p.report(
                Location::new(open.location.begin, end_loc.end),
                format_args!("Attribute list cannot be empty"),
            )?;
            let name_error = p.name_error;
            let node = p.alloc(
                AstAttr::ast_attr_location_type_item_ast_array_ast_expr_ast_name(
                    Location::new(open.location.begin, end_loc.end),
                    AstAttrType::Unknown,
                    empty,
                    name_error,
                ),
            );
            if p.options.store_cst_data {
                p.record_cst_attr(node as *mut AstNode, false);
            }
            p.scratch_push(attributes, node);
        }

        let closing_bracket_found =
            p.expect_match_and_consume(']', &MatchLexeme::new(&open), false)?;
        if p.options.store_cst_data {
            nux_luau_common::LUAU_ASSERT!(collect_cst_attr_lists);
            if collect_cst_attr_lists {
                let close_bracket_position = if closing_bracket_found {
                    p.lexer.previous_location().begin
                } else {
                    Position::missing()
                };
                p.push_cst_attr_list(open.location.begin, close_bracket_position, comma_positions);
            }
        }
        Ok(())
    }
}
