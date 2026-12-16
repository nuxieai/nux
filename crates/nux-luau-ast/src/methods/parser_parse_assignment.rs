//! Node: `cxx:Method:Luau.Ast:Ast/src/Parser.cpp:2004:parseAssignment`
//!
//! Faithful port of `Parser::parseAssignment` — `var {, var} = expr {, expr}`.
//! Each assignment target is validated as an l-value (a non-l-value is replaced
//! by an error node, gated on the export-value flag like the C++). The
//! target and value lists are gathered in scratch arenas (vars/values share the
//! comma-position arena, stack-disciplined) and copied into the node.

use crate::records::ast_expr::AstExpr;
use crate::records::ast_node::AstNode;
use crate::records::ast_stat::AstStat;
use crate::records::ast_stat_assign::AstStatAssign;
use crate::records::cst_node::CstNode;
use crate::records::cst_stat_assign::CstStatAssign;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::parser::Parser;
use crate::records::position::Position;
use crate::scratch::{ExprScratch, PositionScratch, ScratchExpr, ScratchExprAux, ScratchPosition};

impl Parser<'_, '_> {
    pub fn parse_assignment(
        &mut self,
        mut initial: *mut AstExpr,
    ) -> Result<*mut AstStat, crate::records::parser::ParseAbort> {
        if !self.is_expr_l_value(initial) {
            initial = if nux_luau_common::FFlag::LuauExportValueSyntax.get() {
                self.report_l_value_error(initial)? as *mut AstExpr
            } else {
                let expressions = self.copy_initializer_list_t(&[initial]);
                self.report_expr_error(
                    unsafe { (*initial).base.location },
                    expressions,
                    format_args!("Assigned expression must be a variable or a field"),
                )? as *mut AstExpr
            };
        }

        let mut lhs_guard = self.scratch_guard2::<ScratchExpr, ScratchPosition>();
        let (vars, vars_comma_positions) = lhs_guard.marks();
        let p = lhs_guard.parser();
        p.scratch_push(vars, initial);

        while p.lexer.current().r#type == Type(b',' as i32) {
            if p.options.store_cst_data {
                let pos = p.lexer.current().location.begin;
                p.scratch_push(vars_comma_positions, pos);
            }
            p.next_lexeme();

            let mut expr = p.parse_primary_expr(true)?;

            if !p.is_expr_l_value(expr) {
                expr = if nux_luau_common::FFlag::LuauExportValueSyntax.get() {
                    p.report_l_value_error(expr)? as *mut AstExpr
                } else {
                    let expressions = p.copy_initializer_list_t(&[expr]);
                    p.report_expr_error(
                        unsafe { (*expr).base.location },
                        expressions,
                        format_args!("Assigned expression must be a variable or a field"),
                    )? as *mut AstExpr
                };
            }

            p.scratch_push(vars, expr);
        }

        let vars_comma_range = p.scratch_range(vars_comma_positions);

        let equals_found = p.expect_and_consume_char('=', "assignment")?;
        let equals_position = if equals_found {
            p.lexer.previous_location().begin
        } else {
            Position::missing()
        };

        let mut rhs_guard = p.scratch_guard2::<ScratchExprAux, ScratchPosition>();
        let (values, values_comma_positions) = rhs_guard.marks();
        let p = rhs_guard.parser();
        let comma_slot = if p.options.store_cst_data {
            Some(PositionScratch::Primary)
        } else {
            None
        };
        p.parse_expr_list(ExprScratch::Aux, comma_slot)?;

        let vars_array = p.copy_scratch(vars);
        let values_array = p.copy_scratch(values);
        let last_value = p.scratch_last(values).copied();

        let location = unsafe {
            let begin = (*initial).base.location.begin;
            let end = last_value.map_or(Position::default(), |expr| (*expr).base.location.end);
            Location::new(begin, end)
        };
        let node = p.alloc(AstStatAssign::new(location, vars_array, values_array));

        if p.options.store_cst_data {
            let vars_comma = p.copy_scratch_range(vars_comma_range);
            let values_comma = p.copy_scratch(values_comma_positions);
            let cst_node = p.alloc(CstStatAssign::new(
                vars_comma,
                equals_position,
                values_comma,
            ));
            p.cst_node_map
                .try_insert(node as *mut AstNode, cst_node as *mut CstNode);
        }

        Ok(node as *mut AstStat)
    }
}
