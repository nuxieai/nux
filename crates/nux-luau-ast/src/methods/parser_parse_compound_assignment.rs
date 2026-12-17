use crate::arena::{ExprId, StatId};
use crate::records::ast_expr_binary::AstExprBinaryOp;
use crate::records::location::Location;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub fn parse_compound_assignment(
        &mut self,
        mut initial: ExprId,
        op: AstExprBinaryOp,
    ) -> Result<StatId, crate::records::parser::ParseAbort> {
        // C++ REASSIGNS `initial` to an error node and FALLS THROUGH to
        // nextLexeme()+parseExpr() — it does NOT return here. The port returned
        // early, so when the LHS is not an lvalue the operator (`+=` etc.) was
        // never consumed; parseBlockNoScope's statement loop then re-parsed the
        // same token forever, allocating until the process OOMs (machine crash).
        if !self.is_expr_l_value(initial) {
            initial = if nux_luau_common::FFlag::LuauExportValueSyntax.get() {
                self.report_l_value_error(initial)?
            } else {
                let loc = self.arena.expr_location(initial);
                let expressions = self.arena.alloc_expr_slice(&[initial]);
                self.report_expr_error(
                    loc,
                    expressions,
                    format_args!("Assigned expression must be a variable or a field"),
                )?
            };
        }

        let op_position = self.lexer.current().location.begin;
        self.next_lexeme();

        let value = self.parse_expr_i32(0)?;

        let location = Location::new(
            self.arena.expr_location(initial).begin,
            self.arena.expr_location(value).end,
        );
        let node = self
            .arena
            .alloc_stat_compound_assign(location, op, initial, value);

        if self.options.store_cst_data {
            self.record_cst_stat_compound_assign(node, op_position);
        }

        Ok(node)
    }
}
