use crate::records::ast_array::AstArray;
use crate::records::ast_type::AstType;
use crate::records::ast_type_function::AstTypeFunction;
use crate::records::ast_type_group::AstTypeGroup;
use crate::records::ast_type_intersection::AstTypeIntersection;
use crate::records::ast_type_list::AstTypeList;
use crate::records::ast_type_pack::AstTypePack;
use crate::records::ast_type_pack_explicit::AstTypePackExplicit;
use crate::records::ast_type_union::AstTypeUnion;
use crate::records::cst_type_function::CstTypeFunction;
use crate::records::cst_type_group::CstTypeGroup;
use crate::records::cst_type_pack_explicit::CstTypePackExplicit;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::parser::Parser;
use crate::records::position::Position;
use crate::scratch::{
    ScratchMark, ScratchOptArgName, ScratchPosition, ScratchPosition2, ScratchType,
};

impl Parser<'_, '_> {
    #[inline(never)]
    fn parse_return_type_unparenthesized(
        &mut self,
    ) -> Result<*mut AstTypePack, crate::records::parser::ParseAbort> {
        if crate::functions::should_parse_type_pack::should_parse_type_pack(&mut self.lexer) {
            return self.parse_type_pack();
        }
        let ty = self.parse_type_bool(false)?;
        let ty_loc = unsafe { (*ty).base.location };
        let types_array = self.copy_slice(&[ty]);
        let node = self.alloc(AstTypePackExplicit::new(
            ty_loc,
            AstTypeList {
                types: types_array,
                tail_type: core::ptr::null_mut(),
            },
        ));
        if self.options.store_cst_data {
            let cst_node = self.alloc(CstTypePackExplicit::cst_type_pack_explicit());
            self.cst_node_map.try_insert(
                node as *mut crate::records::ast_node::AstNode,
                cst_node as *mut crate::records::cst_node::CstNode,
            );
        }
        Ok(node as *mut AstTypePack)
    }

    #[inline(never)]
    fn finish_return_type_single(
        &mut self,
        begin_location: Location,
        location: Location,
        close_parentheses_position: Position,
        vararg_annotation: *mut AstTypePack,
        result: ScratchMark<ScratchType>,
        comma_positions: ScratchMark<ScratchPosition>,
    ) -> Result<*mut AstTypePack, crate::records::parser::ParseAbort> {
        let first_ty = self
            .scratch_first(result)
            .copied()
            .unwrap_or(core::ptr::null_mut());
        let inner: *mut AstType = if vararg_annotation.is_null()
            && (!nux_luau_common::FFlag::LuauFunctionReturnTypePackLessTypeGroups.get()
                || self.lexer.current().r#type == Type('&' as i32)
                || self.lexer.current().r#type == Type('|' as i32))
        {
            let grouped = self.alloc(AstTypeGroup::new(location, first_ty)) as *mut AstType;
            if self.options.store_cst_data {
                let cst_node = self.alloc(CstTypeGroup::new(close_parentheses_position));
                self.cst_node_map.try_insert(
                    grouped as *mut crate::records::ast_node::AstNode,
                    cst_node as *mut crate::records::cst_node::CstNode,
                );
            }
            grouped
        } else {
            first_ty
        };

        let return_type = self.parse_type_suffix(inner, &begin_location)?;

        if nux_luau_common::DFFlag::DebugLuauReportReturnTypeVariadicWithTypeSuffix.get()
            && !vararg_annotation.is_null()
            && (crate::rtti::ast_node_is::<AstTypeUnion>(unsafe { &*return_type })
                || crate::rtti::ast_node_is::<AstTypeIntersection>(unsafe { &*return_type }))
        {
            crate::LUAU_TELEMETRY_PARSED_RETURN_TYPE_VARIADIC_WITH_TYPE_SUFFIX
                .store(true, core::sync::atomic::Ordering::Relaxed);
        }

        let end_pos = if self.scratch_len(result) == 1 {
            location.end
        } else {
            unsafe { (*return_type).base.location.end }
        };

        let types_array = self.copy_slice(&[return_type]);
        let node = self.alloc(AstTypePackExplicit::new(
            Location::new(location.begin, end_pos),
            AstTypeList {
                types: types_array,
                tail_type: vararg_annotation,
            },
        ));

        if self.options.store_cst_data {
            let cst = if nux_luau_common::FFlag::LuauFunctionReturnTypePackLessTypeGroups.get() {
                let commas = self.copy_scratch(comma_positions);
                CstTypePackExplicit::cst_type_pack_explicit_position_position_ast_array_position(
                    location.begin,
                    close_parentheses_position,
                    commas,
                )
            } else {
                CstTypePackExplicit::cst_type_pack_explicit()
            };
            let cst_node = self.alloc(cst);
            self.cst_node_map.try_insert(
                node as *mut crate::records::ast_node::AstNode,
                cst_node as *mut crate::records::cst_node::CstNode,
            );
        }
        Ok(node as *mut AstTypePack)
    }

    #[inline(never)]
    fn finish_return_type_pack_explicit(
        &mut self,
        location: Location,
        close_parentheses_position: Position,
        vararg_annotation: *mut AstTypePack,
        result: ScratchMark<ScratchType>,
        comma_positions: ScratchMark<ScratchPosition>,
    ) -> *mut AstTypePack {
        let types_array = self.copy_scratch(result);
        let node = self.alloc(AstTypePackExplicit::new(
            location,
            AstTypeList {
                types: types_array,
                tail_type: vararg_annotation,
            },
        ));

        if self.options.store_cst_data {
            let comma_positions_array = self.copy_scratch(comma_positions);
            let cst_node = self.alloc(
                CstTypePackExplicit::cst_type_pack_explicit_position_position_ast_array_position(
                    location.begin,
                    close_parentheses_position,
                    comma_positions_array,
                ),
            );
            self.cst_node_map.try_insert(
                node as *mut crate::records::ast_node::AstNode,
                cst_node as *mut crate::records::cst_node::CstNode,
            );
        }
        node as *mut AstTypePack
    }

    #[inline(never)]
    fn record_return_type_function_cst(
        &mut self,
        tail: *mut AstType,
        open_position: Position,
        close_parentheses_position: Position,
        return_arrow_position: Position,
        name_colon_positions: ScratchMark<ScratchPosition2>,
        comma_positions: ScratchMark<ScratchPosition>,
    ) {
        if !tail.is_null() && unsafe { crate::rtti::ast_node_is::<AstTypeFunction>(&*tail) } {
            let name_colon_positions_array = self.copy_scratch(name_colon_positions);
            let comma_positions_array = self.copy_scratch(comma_positions);
            let cst_node = self.alloc(CstTypeFunction::new(
                Position::missing(),
                AstArray::default(),
                Position::missing(),
                open_position,
                name_colon_positions_array,
                comma_positions_array,
                close_parentheses_position,
                return_arrow_position,
            ));
            self.cst_node_map.try_insert(
                tail as *mut crate::records::ast_node::AstNode,
                cst_node as *mut crate::records::cst_node::CstNode,
            );
        }
    }

    #[inline(never)]
    fn finish_return_type_tail(
        &mut self,
        begin_position: Position,
        tail: *mut AstType,
    ) -> *mut AstTypePack {
        let types_array = self.copy_slice(&[tail]);
        let tail_end = unsafe { (*tail).base.location.end };
        let node = self.alloc(AstTypePackExplicit::new(
            Location::new(begin_position, tail_end),
            AstTypeList {
                types: types_array,
                tail_type: core::ptr::null_mut(),
            },
        ));

        if self.options.store_cst_data {
            let cst_node = self.alloc(CstTypePackExplicit::cst_type_pack_explicit());
            self.cst_node_map.try_insert(
                node as *mut crate::records::ast_node::AstNode,
                cst_node as *mut crate::records::cst_node::CstNode,
            );
        }

        node as *mut AstTypePack
    }

    pub fn parse_return_type(
        &mut self,
    ) -> Result<*mut AstTypePack, crate::records::parser::ParseAbort> {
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

        let mut vararg_annotation: *mut AstTypePack = core::ptr::null_mut();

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
        // C++ passes `copy(result)` / `copy(resultNames)` — allocator copies. The port
        // previously passed raw pointers into the scratch vectors, but parse_function_type_tail
        // recursively parses the `-> ret` which reuses scratch_opt_arg_name (and
        // scratch_type). Copy before the recursion.
        let params_copy = p.copy_scratch(result);
        let param_names_copy = p.copy_scratch(result_names);
        let tail = p.parse_function_type_tail(
            &begin,
            AstArray::default(),
            AstArray::default(),
            AstArray::default(),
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
