use crate::records::ast_array::AstArray;
use crate::records::ast_attr::AstAttr;
use crate::records::ast_type_or_pack::AstTypeOrPack;
use crate::records::location::Location;
use crate::records::parser::Parser;
use crate::scratch::{ScratchOptArgName, ScratchPosition, ScratchPosition2, ScratchType};

impl Parser<'_, '_> {
    #[inline(never)]
    fn parse_function_type_cst(
        &mut self,
        allow_pack: bool,
        attributes: &AstArray<*mut AstAttr>,
    ) -> Result<AstTypeOrPack, crate::records::parser::ParseAbort> {
        use crate::records::ast_node::AstNode;
        use crate::records::ast_type::AstType;
        use crate::records::ast_type_function::AstTypeFunction;
        use crate::records::ast_type_group::AstTypeGroup;
        use crate::records::ast_type_list::AstTypeList;
        use crate::records::ast_type_pack::AstTypePack;
        use crate::records::ast_type_pack_explicit::AstTypePackExplicit;
        use crate::records::cst_node::CstNode;
        use crate::records::cst_type_function::CstTypeFunction;
        use crate::records::cst_type_group::CstTypeGroup;
        use crate::records::cst_type_pack_explicit::CstTypePackExplicit;
        use crate::records::lexeme::Type;
        use crate::records::match_lexeme::MatchLexeme;
        use crate::records::position::Position;

        let mut force_function_type = self.lexer.current().r#type == Type('<' as i32);

        let begin = *self.lexer.current();

        let mut generics_open_position = Position::missing();
        let mut generics_close_position = Position::missing();

        let (generics, generic_packs, generics_comma_positions) = {
            let mut guard = self.scratch_guard::<ScratchPosition>();
            let local_generics_comma_positions = guard.mark();
            let p = guard.parser();
            let (generics, generic_packs) = p.parse_generic_type_list(
                false,
                Some(&mut generics_open_position),
                Some(local_generics_comma_positions),
                Some(&mut generics_close_position),
            )?;
            let generics_comma_positions = p.copy_scratch(local_generics_comma_positions);
            (generics, generic_packs, generics_comma_positions)
        };

        let parameter_start = *self.lexer.current();

        let open_args_found =
            self.expect_and_consume_type(Type('(' as i32), "function parameters")?;

        self.push_match_recovery_stop(Type::SkinnyArrow.0 as usize);

        let mut guard = self
            .scratch_guard4::<ScratchType, ScratchOptArgName, ScratchPosition, ScratchPosition2>();
        let (params, names, arg_comma_positions, name_colon_positions) = guard.marks();
        let p = guard.parser();
        let mut vararg_annotation = core::ptr::null_mut();

        if p.lexer.current().r#type != Type(')' as i32) {
            vararg_annotation = p.parse_type_list(
                params,
                names,
                Some(arg_comma_positions),
                Some(name_colon_positions),
            )?;
        }

        let close_args_location = p.lexer.current().location;
        let close_args_found =
            p.expect_match_and_consume(')', &MatchLexeme::new(&parameter_start), true)?;

        p.pop_match_recovery_stop(Type::SkinnyArrow.0 as usize);

        let param_types = p.copy_scratch(params);

        if !p.scratch_is_empty(names) {
            force_function_type = true;
        }

        let return_type_introducer = p.lexer.current().r#type == Type::SkinnyArrow
            || p.lexer.current().r#type == Type(':' as i32);

        if p.scratch_len(params) == 1
            && vararg_annotation.is_null()
            && !force_function_type
            && !return_type_introducer
        {
            if allow_pack {
                let node = p.alloc(AstTypePackExplicit::new(
                    begin.location,
                    AstTypeList {
                        types: param_types,
                        tail_type: core::ptr::null_mut(),
                    },
                ));
                let open_pos = if open_args_found {
                    parameter_start.location.begin
                } else {
                    Position::missing()
                };
                let close_pos = if close_args_found {
                    close_args_location.begin
                } else {
                    Position::missing()
                };
                let comma_positions_array = p.copy_scratch(arg_comma_positions);
                let cst_node = p.alloc(
                    CstTypePackExplicit::cst_type_pack_explicit_position_position_ast_array_position(
                        open_pos,
                        close_pos,
                        comma_positions_array,
                    ),
                );
                p.cst_node_map
                    .try_insert(node as *mut AstNode, cst_node as *mut CstNode);
                return Ok(AstTypeOrPack {
                    r#type: core::ptr::null_mut(),
                    type_pack: node as *mut AstTypePack,
                });
            } else {
                let first_param = p
                    .scratch_first(params)
                    .copied()
                    .unwrap_or(core::ptr::null_mut());
                let node = p.alloc(AstTypeGroup::new(
                    Location::new(parameter_start.location.begin, close_args_location.end),
                    first_param,
                ));
                let close_pos = if close_args_found {
                    close_args_location.begin
                } else {
                    Position::missing()
                };
                let cst_node = p.alloc(CstTypeGroup::new(close_pos));
                p.cst_node_map
                    .try_insert(node as *mut AstNode, cst_node as *mut CstNode);
                return Ok(AstTypeOrPack {
                    r#type: node as *mut AstType,
                    type_pack: core::ptr::null_mut(),
                });
            }
        }

        if !force_function_type && !return_type_introducer && allow_pack {
            let node = p.alloc(AstTypePackExplicit::new(
                begin.location,
                AstTypeList {
                    types: param_types,
                    tail_type: vararg_annotation,
                },
            ));
            let open_pos = if open_args_found {
                parameter_start.location.begin
            } else {
                Position::missing()
            };
            let close_pos = if close_args_found {
                close_args_location.begin
            } else {
                Position::missing()
            };
            let comma_positions_array = p.copy_scratch(arg_comma_positions);
            let cst_node = p.alloc(
                CstTypePackExplicit::cst_type_pack_explicit_position_position_ast_array_position(
                    open_pos,
                    close_pos,
                    comma_positions_array,
                ),
            );
            p.cst_node_map
                .try_insert(node as *mut AstNode, cst_node as *mut CstNode);
            return Ok(AstTypeOrPack {
                r#type: core::ptr::null_mut(),
                type_pack: node as *mut AstTypePack,
            });
        }

        let param_names = p.copy_scratch(names);
        let return_arrow_position = p.lexer.current().location.begin;
        let node = p.parse_function_type_tail(
            &begin,
            *attributes,
            generics,
            generic_packs,
            param_types,
            param_names,
            vararg_annotation,
        )?;

        if !node.is_null() && unsafe { crate::rtti::ast_node_is::<AstTypeFunction>(&*node) } {
            let names_colon_array = p.copy_scratch(name_colon_positions);
            let args_comma_array = p.copy_scratch(arg_comma_positions);
            let open_args_pos = if open_args_found {
                parameter_start.location.begin
            } else {
                Position::missing()
            };
            let close_args_pos = if close_args_found {
                close_args_location.begin
            } else {
                Position::missing()
            };
            let cst_node = p.alloc(CstTypeFunction::new(
                generics_open_position,
                generics_comma_positions,
                generics_close_position,
                open_args_pos,
                names_colon_array,
                args_comma_array,
                close_args_pos,
                return_arrow_position,
            ));
            p.cst_node_map
                .try_insert(node as *mut AstNode, cst_node as *mut CstNode);
        }

        Ok(AstTypeOrPack {
            r#type: node,
            type_pack: core::ptr::null_mut(),
        })
    }

    pub fn parse_function_type(
        &mut self,
        allow_pack: bool,
        attributes: &AstArray<*mut AstAttr>,
    ) -> Result<AstTypeOrPack, crate::records::parser::ParseAbort> {
        use crate::records::ast_type::AstType;
        use crate::records::ast_type_group::AstTypeGroup;
        use crate::records::ast_type_list::AstTypeList;
        use crate::records::ast_type_pack::AstTypePack;
        use crate::records::ast_type_pack_explicit::AstTypePackExplicit;
        use crate::records::lexeme::Type;
        use crate::records::match_lexeme::MatchLexeme;

        self.increment_recursion_counter("type annotation")?;

        if self.options.store_cst_data {
            return self.parse_function_type_cst(allow_pack, attributes);
        }

        let mut force_function_type = self.lexer.current().r#type == Type('<' as i32);
        let begin = *self.lexer.current();

        let (generics, generic_packs) = if force_function_type {
            self.parse_generic_type_list(false, None, None, None)?
        } else {
            (AstArray::default(), AstArray::default())
        };

        let parameter_start = *self.lexer.current();
        self.expect_and_consume_type(Type('(' as i32), "function parameters")?;

        self.push_match_recovery_stop(Type::SkinnyArrow.0 as usize);

        let mut guard = self.scratch_guard2::<ScratchType, ScratchOptArgName>();
        let (params, names) = guard.marks();
        let p = guard.parser();
        let mut vararg_annotation = core::ptr::null_mut();

        if p.lexer.current().r#type != Type(')' as i32) {
            vararg_annotation = p.parse_type_list(params, names, None, None)?;
        }

        let close_args_location = p.lexer.current().location;
        p.expect_match_and_consume(')', &MatchLexeme::new(&parameter_start), true)?;

        p.pop_match_recovery_stop(Type::SkinnyArrow.0 as usize);

        let param_types = p.copy_scratch(params);

        if !p.scratch_is_empty(names) {
            force_function_type = true;
        }

        let return_type_introducer = p.lexer.current().r#type == Type::SkinnyArrow
            || p.lexer.current().r#type == Type(':' as i32);

        if p.scratch_len(params) == 1
            && vararg_annotation.is_null()
            && !force_function_type
            && !return_type_introducer
        {
            if allow_pack {
                let node = p.alloc(AstTypePackExplicit::new(
                    begin.location,
                    AstTypeList {
                        types: param_types,
                        tail_type: core::ptr::null_mut(),
                    },
                ));
                return Ok(AstTypeOrPack {
                    r#type: core::ptr::null_mut(),
                    type_pack: node as *mut AstTypePack,
                });
            } else {
                let first_param = p
                    .scratch_first(params)
                    .copied()
                    .unwrap_or(core::ptr::null_mut());
                let node = p.alloc(AstTypeGroup::new(
                    Location::new(parameter_start.location.begin, close_args_location.end),
                    first_param,
                ));
                return Ok(AstTypeOrPack {
                    r#type: node as *mut AstType,
                    type_pack: core::ptr::null_mut(),
                });
            }
        }

        if !force_function_type && !return_type_introducer && allow_pack {
            let node = p.alloc(AstTypePackExplicit::new(
                begin.location,
                AstTypeList {
                    types: param_types,
                    tail_type: vararg_annotation,
                },
            ));
            return Ok(AstTypeOrPack {
                r#type: core::ptr::null_mut(),
                type_pack: node as *mut AstTypePack,
            });
        }

        let param_names = p.copy_scratch(names);
        let node = p.parse_function_type_tail(
            &begin,
            *attributes,
            generics,
            generic_packs,
            param_types,
            param_names,
            vararg_annotation,
        )?;

        Ok(AstTypeOrPack {
            r#type: node,
            type_pack: core::ptr::null_mut(),
        })
    }
}
