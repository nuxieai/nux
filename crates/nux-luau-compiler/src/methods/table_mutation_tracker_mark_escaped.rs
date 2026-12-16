use crate::records::table_mutation_tracker::TableMutationTracker;
use nux_luau_ast::records::ast_expr::AstExpr;

impl<'a> TableMutationTracker<'a> {
    pub fn mark_escaped_impl(&mut self, expr: *mut AstExpr) {
        self.mark_escaped(expr);
    }
}

#[allow(non_snake_case)]
pub fn table_mutation_tracker_mark_escaped(tracker: &mut TableMutationTracker, expr: *mut AstExpr) {
    tracker.mark_escaped(expr);
}
