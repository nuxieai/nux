use crate::arena::{AstSlice, AttrId};
use crate::enums::type_lexer::Type;
use crate::functions::is_enough_values::is_enough_values;
use crate::records::ast_array::AstArray;
use crate::records::ast_node::AstNode;
use crate::records::ast_stat::AstStat;
use crate::records::ast_stat_local::AstStatLocal;
use crate::records::ast_stat_local_function::AstStatLocalFunction;
use crate::records::location::Location;
use crate::records::parser::Parser;
use crate::records::position::Position;
use crate::scratch::{
    ExprScratch, PositionScratch, ScratchBinding, ScratchCstAttrList, ScratchExpr, ScratchLocal,
    ScratchMark, ScratchPosition,
};
use alloc::boxed::Box;

impl Parser<'_, '_> {
    pub(crate) fn parse_local(
        &mut self,
        start: Location,
        keyword_position: Position,
        attributes: AstSlice<AttrId>,
        is_const: bool,
        cst_attr_lists: Option<ScratchMark<ScratchCstAttrList>>,
    ) -> Result<*mut AstStat, crate::records::parser::ParseAbort> {
        if !is_const {
            self.next_lexeme();
        }

        Ok(if self.lexer.current().r#type == Type::ReservedFunction {
            let mut match_function = *self.lexer.current();
            self.next_lexeme();

            // C++ patches matchFunction's column to where `local` starts so that
            // `local function` and a column-0 `end` align for the missed-indentation
            // "did you forget to close X" suspect heuristic. The port patched only a
            // COPY (function_keyword_position) but passed the UNPATCHED match_function
            // to parse_function_body, so the end-match compared the `function` keyword
            // column (6) against `end` (0) and recorded the wrong suspect.
            let function_keyword_position = match_function.location.begin;
            if match_function.location.begin.line == start.begin.line {
                match_function.location.begin.column = start.begin.column;
            }

            let name = self.parse_name("variable name")?;

            self.push_match_recovery_stop(Type::ReservedEnd.0 as usize);

            let (body, var) = self.parse_function_body(
                false,
                &match_function,
                &name.name,
                Some(&name),
                attributes,
                is_const,
                None,
            )?;

            self.pop_match_recovery_stop(Type::ReservedEnd.0 as usize);

            let location = Location::new(start.begin, unsafe { (*body).base.base.location.end });

            let node = self.alloc(AstStatLocalFunction::new(
                location,
                var,
                body,
                is_const,
                if is_const && nux_luau_common::FFlag::LuauStoreConstKeywordBegin.get() {
                    keyword_position
                } else {
                    Position::missing()
                },
            ));

            if self.options.store_cst_data {
                self.record_cst_stat_local_function(
                    node as *mut AstNode,
                    cst_attr_lists,
                    keyword_position,
                    function_keyword_position,
                );
            }

            return Ok(node as *mut AstStat);
        } else {
            if !attributes.is_empty() {
                let loc = self.lexer.current().location;
                let current_str = self
                    .lexer
                    .current()
                    .to_string(self.lexer.source(), self.lexer.names());
                return Ok(self.report_stat_error(
                    loc,
                    AstArray {
                        data: core::ptr::null_mut(),
                        size: 0,
                    },
                    AstArray {
                        data: core::ptr::null_mut(),
                        size: 0,
                    },
                    format_args!(
                        "Expected 'function' after local declaration with attribute, but got {} instead",
                        current_str
                    ),
                )? as *mut AstStat);
            }

            self.push_match_recovery_stop(Type::Operator.0 as usize);

            let mut guard =
                self.scratch_guard4::<ScratchBinding, ScratchLocal, ScratchExpr, ScratchPosition>();
            let (names, vars, values, values_comma_positions) = guard.marks();
            let p = guard.parser();
            let mut vars_comma_positions: Box<[Position]> = Box::default();

            if p.options.store_cst_data {
                p.parse_binding_list(
                    names,
                    false,
                    Some(&mut vars_comma_positions),
                    None,
                    None,
                    is_const,
                )?;
            } else {
                p.parse_binding_list(names, false, None, None, None, is_const)?;
            }

            p.pop_match_recovery_stop(Type::Operator.0 as usize);

            let mut equals_sign_location = None;

            if p.lexer.current().r#type == Type::Operator {
                equals_sign_location = Some(p.lexer.current().location);
                p.next_lexeme();

                let comma_slot = if p.options.store_cst_data {
                    Some(PositionScratch::Primary)
                } else {
                    None
                };
                p.parse_expr_list(ExprScratch::Primary, comma_slot)?;
            }

            let names_len = p.scratch_len(names);
            for i in 0..names_len {
                if let Some(binding) = p.scratch_get(names, i).cloned() {
                    let local = p.push_local(&binding);
                    p.scratch_push(vars, local);
                }
            }

            let end = match p.scratch_last(values).copied() {
                None => *p.lexer.previous_location(),
                Some(last) => unsafe { (*last).base.location },
            };

            let vars_array = p.copy_scratch_locals(vars);
            let values_array = p.copy_scratch(values);
            let node = p.alloc(AstStatLocal::new(
                Location::new(start.begin, end.end),
                vars_array,
                values_array,
                equals_sign_location,
                is_const,
            ));

            if p.options.store_cst_data {
                p.record_cst_stat_local(
                    node as *mut AstNode,
                    names,
                    vars_comma_positions,
                    values_comma_positions,
                );
            }

            if is_const && !is_enough_values(p.scratch_slice(values), p.scratch_len(vars)) {
                p.report(
                    unsafe { (*node).base.base.location },
                    format_args!("Missing initializer in const declaration"),
                )?;
            }

            return Ok(node as *mut AstStat);
        })
    }
}
