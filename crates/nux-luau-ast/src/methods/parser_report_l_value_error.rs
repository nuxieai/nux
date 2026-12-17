use crate::arena::ExprId;
use crate::records::ast_expr::AstExprKind;
use crate::records::ast_stat::AstStatKind;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub fn report_l_value_error(
        &mut self,
        expr: ExprId,
    ) -> Result<ExprId, crate::records::parser::ParseAbort> {
        let location = self.arena.expr_location(expr);
        if let Some(AstExprKind::Local(local_expr)) = self.arena.expr(expr).map(|node| node.kind) {
            if let Some(name) = self
                .arena
                .local(local_expr.local)
                .filter(|l| l.is_const)
                .map(|l| l.name)
            {
                let expressions = self.arena.alloc_expr_slice(&[expr]);
                let name_str = self.lexer.names().as_str_lossy(name).into_owned();
                return self.report_expr_error(
                    location,
                    expressions,
                    format_args!(
                        "Variable '{}' is constant and may not be reassigned",
                        name_str
                    ),
                );
            }
        }

        if nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get() {
            let class_stat = self.get_matching_class(expr);
            if let Some(stat_node) = self.arena.stat(class_stat) {
                if let AstStatKind::Class(class_id) = stat_node.kind {
                    if let Some(class_decl) = self.arena.stat_class(class_id) {
                        let name_id = class_decl.name;
                        let line = stat_node.location.begin.line.saturating_add(1);
                        if let Some(name) = self.arena.local(name_id).map(|l| l.name) {
                            let expressions = self.arena.alloc_expr_slice(&[expr]);
                            let name_str = self.lexer.names().as_str_lossy(name).into_owned();
                            return self.report_expr_error(
                                location,
                                expressions,
                                format_args!(
                                    "'{}' refers to a class and cannot be used as a variable name (defined on line {})",
                                    name_str, line
                                ),
                            );
                        }
                    }
                }
            }
        }

        let expressions = self.arena.alloc_expr_slice(&[expr]);
        self.report_expr_error(
            location,
            expressions,
            format_args!("Assigned expression must be a variable or a field"),
        )
    }
}
