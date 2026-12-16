use crate::records::ast_expr::AstExpr;
use crate::records::ast_expr_error::AstExprError;
use crate::records::ast_expr_local::AstExprLocal;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub fn report_l_value_error(
        &mut self,
        expr: *mut AstExpr,
    ) -> Result<*mut AstExprError, crate::records::parser::ParseAbort> {
        let local_expr = unsafe {
            crate::rtti::ast_node_as::<AstExprLocal>(expr as *mut crate::records::ast_node::AstNode)
        };
        if !local_expr.is_null() {
            let local = unsafe { &*local_expr };
            if !local.local.is_null() && unsafe { (*local.local).is_const } {
                let location = unsafe { (*expr).base.location };
                let expressions = self.copy_initializer_list_t(&[expr]);
                let name = unsafe { (*local.local).name };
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
            if !class_stat.is_null() {
                let (name, line, location) = unsafe {
                    (
                        (*(*class_stat).name).name,
                        (*class_stat)
                            .base
                            .base
                            .location
                            .begin
                            .line
                            .saturating_add(1),
                        (*expr).base.location,
                    )
                };
                let expressions = self.copy_initializer_list_t(&[expr]);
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

        let location = unsafe { (*expr).base.location };
        let expressions = self.copy_initializer_list_t(&[expr]);
        self.report_expr_error(
            location,
            expressions,
            format_args!("Assigned expression must be a variable or a field"),
        )
    }
}
