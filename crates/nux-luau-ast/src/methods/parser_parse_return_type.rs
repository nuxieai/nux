use crate::arena::{AstSlice, TypeId, TypePackId};
use crate::records::ast_type::AstTypeKind;
use crate::records::ast_type_list::AstTypeList;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::parser::Parser;
use crate::records::position::Position;
use crate::scratch::{
    ScratchMark, ScratchOptArgName, ScratchPosition, ScratchPosition2, ScratchType,
};
use alloc::boxed::Box;

impl Parser<'_, '_> {
    #[inline(never)]
    fn parse_return_type_unparenthesized(
        &mut self,
    ) -> Result<TypePackId, crate::records::parser::ParseAbort> {
        if crate::functions::should_parse_type_pack::should_parse_type_pack(&mut self.lexer) {
            return self.parse_type_pack();
        }
        let ty = self.parse_type_bool(false)?;
        let ty_loc = self.arena.type_location(ty);
        let types_array = self.arena.alloc_type_slice(&[ty]);
        let node = self.arena.alloc_type_pack_explicit(
            ty_loc,
            AstTypeList {
                types: types_array,
                tail_type: TypePackId::NONE,
            },
        );
        if self.options.store_cst_data {
            self.record_cst_type_pack_explicit_empty(node);
        }
        Ok(node)
    }

    #[inline(never)]
    fn finish_return_type_single(
        &mut self,
        begin_location: Location,
        location: Location,
        close_parentheses_position: Position,
        vararg_annotation: TypePackId,
        result: ScratchMark<ScratchType>,
        comma_positions: ScratchMark<ScratchPosition>,
    ) -> Result<TypePackId, crate::records::parser::ParseAbort> {
        let first_ty = self.scratch_first(result).copied().unwrap_or(TypeId::NONE);
        let inner = if vararg_annotation.is_none()
            && (!nux_luau_common::FFlag::LuauFunctionReturnTypePackLessTypeGroups.get()
                || self.lexer.current().r#type == Type('&' as i32)
                || self.lexer.current().r#type == Type('|' as i32))
        {
            let grouped = self.arena.alloc_type_group(location, first_ty);
            if self.options.store_cst_data {
                self.record_cst_type_group(grouped, close_parentheses_position);
            }
            grouped
        } else {
            first_ty
        };

        let return_type = self.parse_type_suffix(inner, &begin_location)?;

        if nux_luau_common::DFFlag::DebugLuauReportReturnTypeVariadicWithTypeSuffix.get()
            && vararg_annotation.is_some()
            && matches!(
                self.arena.type_node(return_type).map(|n| &n.kind),
                Some(AstTypeKind::Union(_) | AstTypeKind::Intersection(_))
            )
        {
            crate::LUAU_TELEMETRY_PARSED_RETURN_TYPE_VARIADIC_WITH_TYPE_SUFFIX
                .store(true, core::sync::atomic::Ordering::Relaxed);
        }

        let end_pos = if self.scratch_len(result) == 1 {
            location.end
        } else {
            self.arena.type_location(return_type).end
        };

        let types_array = self.arena.alloc_type_slice(&[return_type]);
        let node = self.arena.alloc_type_pack_explicit(
            Location::new(location.begin, end_pos),
            AstTypeList {
                types: types_array,
                tail_type: vararg_annotation,
            },
        );

        if self.options.store_cst_data {
            if nux_luau_common::FFlag::LuauFunctionReturnTypePackLessTypeGroups.get() {
                self.record_cst_type_pack_explicit(
                    node,
                    location.begin,
                    close_parentheses_position,
                    comma_positions,
                );
            } else {
                self.record_cst_type_pack_explicit_empty(node);
            }
        }
        Ok(node)
    }

    #[inline(never)]
    fn finish_return_type_pack_explicit(
        &mut self,
        location: Location,
        close_parentheses_position: Position,
        vararg_annotation: TypePackId,
        result: ScratchMark<ScratchType>,
        comma_positions: ScratchMark<ScratchPosition>,
    ) -> TypePackId {
        let types_array = self.copy_scratch_types(result);
        let node = self.arena.alloc_type_pack_explicit(
            location,
            AstTypeList {
                types: types_array,
                tail_type: vararg_annotation,
            },
        );

        if self.options.store_cst_data {
            self.record_cst_type_pack_explicit(
                node,
                location.begin,
                close_parentheses_position,
                comma_positions,
            );
        }
        node
    }

    #[inline(never)]
    fn record_return_type_function_cst(
        &mut self,
        tail: TypeId,
        open_position: Position,
        close_parentheses_position: Position,
        return_arrow_position: Position,
        name_colon_positions: ScratchMark<ScratchPosition2>,
        comma_positions: ScratchMark<ScratchPosition>,
    ) {
        if matches!(
            self.arena.type_node(tail).map(|n| &n.kind),
            Some(AstTypeKind::Function(_))
        ) {
            self.record_cst_type_function(
                tail,
                Position::missing(),
                Box::default(),
                Position::missing(),
                open_position,
                name_colon_positions,
                comma_positions,
                close_parentheses_position,
                return_arrow_position,
            );
        }
    }

    #[inline(never)]
    fn finish_return_type_tail(&mut self, begin_position: Position, tail: TypeId) -> TypePackId {
        let types_array = self.arena.alloc_type_slice(&[tail]);
        let tail_end = self.arena.type_location(tail).end;
        let node = self.arena.alloc_type_pack_explicit(
            Location::new(begin_position, tail_end),
            AstTypeList {
                types: types_array,
                tail_type: TypePackId::NONE,
            },
        );

        if self.options.store_cst_data {
            self.record_cst_type_pack_explicit_empty(node);
        }

        node
    }

    pub fn parse_return_type(&mut self) -> Result<TypePackId, crate::records::parser::ParseAbort> {
        self.increment_recursion_counter("type annotation")?;
        let begin = *self.lexer.current();

        if begin.r#type != Type('(' as i32) {
            return self.parse_return_type_unparenthesized();
        }

        self.next_lexeme();
        self.push_match_recovery_stop(Type::SkinnyArrow.0 as usize);

        let mut guard = self
            .scratch_guard4::<ScratchType, ScratchOptArgName, ScratchPosition, ScratchPosition2>();
        let (result, result_names, comma_positions, name_colon_positions) = guard.marks();
        let p = guard.parser();

        let mut vararg_annotation = TypePackId::NONE;

        if p.lexer.current().r#type != Type(')' as i32) {
            if p.options.store_cst_data {
                vararg_annotation = p.parse_type_list(
                    result,
                    result_names,
                    Some(comma_positions),
                    Some(name_colon_positions),
                )?;
            } else {
                vararg_annotation = p.parse_type_list(result, result_names, None, None)?;
            }
        }

        let location = Location::new(begin.location.begin, p.lexer.current().location.end);
        let close_paren_found = p.expect_match_and_consume(
            ')',
            &crate::records::match_lexeme::MatchLexeme::new(&begin),
            true,
        )?;
        let close_parentheses_position = if close_paren_found {
            p.lexer.previous_location().begin
        } else {
            Position::missing()
        };

        p.pop_match_recovery_stop(Type::SkinnyArrow.0 as usize);

        if p.lexer.current().r#type != Type::SkinnyArrow && p.scratch_is_empty(result_names) {
            if p.scratch_len(result) == 1 {
                return p.finish_return_type_single(
                    begin.location,
                    location,
                    close_parentheses_position,
                    vararg_annotation,
                    result,
                    comma_positions,
                );
            }

            return Ok(p.finish_return_type_pack_explicit(
                location,
                close_parentheses_position,
                vararg_annotation,
                result,
                comma_positions,
            ));
        }

        let return_arrow_position = p.lexer.current().location.begin;
        // Copy scratch slices into the arena before recursing into `-> ret`,
        // which reuses `scratch_opt_arg_name` and `scratch_type`.
        let params_copy = p.copy_scratch_types(result);
        let param_names_copy = p.copy_scratch_opt_arg_names(result_names);
        let tail = p.parse_function_type_tail(
            &begin,
            AstSlice::EMPTY,
            AstSlice::EMPTY,
            AstSlice::EMPTY,
            params_copy,
            param_names_copy,
            vararg_annotation,
        )?;

        if p.options.store_cst_data {
            p.record_return_type_function_cst(
                tail,
                location.begin,
                close_parentheses_position,
                return_arrow_position,
                name_colon_positions,
                comma_positions,
            );
        }

        Ok(p.finish_return_type_tail(location.begin, tail))
    }
}
