use crate::arena::{AstSlice, AttrId, TypeId, TypePackId};
use crate::records::ast_type::AstTypeKind;
use crate::records::ast_type_list::AstTypeList;
use crate::records::ast_type_or_pack::AstTypeOrPack;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::match_lexeme::MatchLexeme;
use crate::records::parser::Parser;
use crate::records::position::Position;
use crate::scratch::{ScratchOptArgName, ScratchPosition, ScratchPosition2, ScratchType};

impl Parser<'_, '_> {
    #[inline(never)]
    fn parse_function_type_cst(
        &mut self,
        allow_pack: bool,
        attributes: AstSlice<AttrId>,
    ) -> Result<AstTypeOrPack, crate::records::parser::ParseAbort> {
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
            let generics_comma_positions = p.copy_scratch_boxed(local_generics_comma_positions);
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
        let mut vararg_annotation = TypePackId::NONE;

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

        let param_types = p.copy_scratch_types(params);

        if !p.scratch_is_empty(names) {
            force_function_type = true;
        }

        let return_type_introducer = p.lexer.current().r#type == Type::SkinnyArrow
            || p.lexer.current().r#type == Type(':' as i32);

        if p.scratch_len(params) == 1
            && vararg_annotation.is_none()
            && !force_function_type
            && !return_type_introducer
        {
            if allow_pack {
                let node = p.arena.alloc_type_pack_explicit(
                    begin.location,
                    AstTypeList {
                        types: param_types,
                        tail_type: TypePackId::NONE,
                    },
                );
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
                p.record_cst_type_pack_explicit(node, open_pos, close_pos, arg_comma_positions);
                return Ok(AstTypeOrPack::Pack(node));
            } else {
                let first_param = p.scratch_first(params).copied().unwrap_or(TypeId::NONE);
                let node = p.arena.alloc_type_group(
                    Location::new(parameter_start.location.begin, close_args_location.end),
                    first_param,
                );
                let close_pos = if close_args_found {
                    close_args_location.begin
                } else {
                    Position::missing()
                };
                p.record_cst_type_group(node, close_pos);
                return Ok(AstTypeOrPack::Type(node));
            }
        }

        if !force_function_type && !return_type_introducer && allow_pack {
            let node = p.arena.alloc_type_pack_explicit(
                begin.location,
                AstTypeList {
                    types: param_types,
                    tail_type: vararg_annotation,
                },
            );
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
            p.record_cst_type_pack_explicit(node, open_pos, close_pos, arg_comma_positions);
            return Ok(AstTypeOrPack::Pack(node));
        }

        let param_names = p.copy_scratch_opt_arg_names(names);
        let return_arrow_position = p.lexer.current().location.begin;
        let node = p.parse_function_type_tail(
            &begin,
            attributes,
            generics,
            generic_packs,
            param_types,
            param_names,
            vararg_annotation,
        )?;

        if matches!(
            p.arena.type_node(node).map(|n| &n.kind),
            Some(AstTypeKind::Function(_))
        ) {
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
            p.record_cst_type_function(
                node,
                generics_open_position,
                generics_comma_positions,
                generics_close_position,
                open_args_pos,
                name_colon_positions,
                arg_comma_positions,
                close_args_pos,
                return_arrow_position,
            );
        }

        Ok(AstTypeOrPack::Type(node))
    }

    pub fn parse_function_type(
        &mut self,
        allow_pack: bool,
        attributes: AstSlice<AttrId>,
    ) -> Result<AstTypeOrPack, crate::records::parser::ParseAbort> {
        self.increment_recursion_counter("type annotation")?;

        if self.options.store_cst_data {
            return self.parse_function_type_cst(allow_pack, attributes);
        }

        let mut force_function_type = self.lexer.current().r#type == Type('<' as i32);
        let begin = *self.lexer.current();

        let (generics, generic_packs) = if force_function_type {
            self.parse_generic_type_list(false, None, None, None)?
        } else {
            (AstSlice::EMPTY, AstSlice::EMPTY)
        };

        let parameter_start = *self.lexer.current();
        self.expect_and_consume_type(Type('(' as i32), "function parameters")?;

        self.push_match_recovery_stop(Type::SkinnyArrow.0 as usize);

        let mut guard = self.scratch_guard2::<ScratchType, ScratchOptArgName>();
        let (params, names) = guard.marks();
        let p = guard.parser();
        let mut vararg_annotation = TypePackId::NONE;

        if p.lexer.current().r#type != Type(')' as i32) {
            vararg_annotation = p.parse_type_list(params, names, None, None)?;
        }

        let close_args_location = p.lexer.current().location;
        p.expect_match_and_consume(')', &MatchLexeme::new(&parameter_start), true)?;

        p.pop_match_recovery_stop(Type::SkinnyArrow.0 as usize);

        let param_types = p.copy_scratch_types(params);

        if !p.scratch_is_empty(names) {
            force_function_type = true;
        }

        let return_type_introducer = p.lexer.current().r#type == Type::SkinnyArrow
            || p.lexer.current().r#type == Type(':' as i32);

        if p.scratch_len(params) == 1
            && vararg_annotation.is_none()
            && !force_function_type
            && !return_type_introducer
        {
            if allow_pack {
                let node = p.arena.alloc_type_pack_explicit(
                    begin.location,
                    AstTypeList {
                        types: param_types,
                        tail_type: TypePackId::NONE,
                    },
                );
                return Ok(AstTypeOrPack::Pack(node));
            } else {
                let first_param = p.scratch_first(params).copied().unwrap_or(TypeId::NONE);
                let node = p.arena.alloc_type_group(
                    Location::new(parameter_start.location.begin, close_args_location.end),
                    first_param,
                );
                return Ok(AstTypeOrPack::Type(node));
            }
        }

        if !force_function_type && !return_type_introducer && allow_pack {
            let node = p.arena.alloc_type_pack_explicit(
                begin.location,
                AstTypeList {
                    types: param_types,
                    tail_type: vararg_annotation,
                },
            );
            return Ok(AstTypeOrPack::Pack(node));
        }

        let param_names = p.copy_scratch_opt_arg_names(names);
        let node = p.parse_function_type_tail(
            &begin,
            attributes,
            generics,
            generic_packs,
            param_types,
            param_names,
            vararg_annotation,
        )?;

        Ok(AstTypeOrPack::Type(node))
    }
}
