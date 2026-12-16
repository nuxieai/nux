use crate::records::type_map_visitor::TypeMapVisitor;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_local::AstLocal;
use nux_luau_ast::records::ast_stat_local::AstStatLocal;
use nux_luau_ast::records::ast_type::AstType;

pub fn visit_ast_stat_local(this: &mut TypeMapVisitor<'_, '_>, node: *mut AstStatLocal) -> bool {
    unsafe {
        if node.is_null() {
            return false;
        }

        let node_ref = &*node;

        // Visit all value expressions
        for &expr_ptr in node_ref.values.as_slice() {
            if !expr_ptr.is_null() {
                nux_luau_ast::visit::ast_expr_visit(expr_ptr, this);
            }
        }

        // Propagate types from values to variables
        let vars = node_ref.vars.as_slice();
        let values = node_ref.values.as_slice();

        for (i, &var_ptr) in vars.iter().enumerate() {
            if var_ptr.is_null() {
                continue;
            }

            let var = &*var_ptr;

            // Propagate from the value that's being assigned
            // This simple propagation doesn't handle type packs in tail position
            if var.annotation.is_null() {
                if let Some(&value_ptr) = values.get(i) {
                    if !value_ptr.is_null() {
                        if let Some(&type_ptr) = this.resolved_exprs.find(&value_ptr) {
                            this.resolved_locals.try_insert(var_ptr, type_ptr);
                        }
                    }
                }
            }
        }
    }

    false
}

impl<'a, 'enc> TypeMapVisitor<'a, 'enc> {
    pub fn visit_ast_stat_local(&mut self, node: *mut AstStatLocal) -> bool {
        visit_ast_stat_local(self, node)
    }
}

trait AstExprVisit {
    fn visit(&mut self, visitor: &mut TypeMapVisitor<'_, '_>);
}

impl AstExprVisit for AstExpr {
    fn visit(&mut self, visitor: &mut TypeMapVisitor<'_, '_>) {
        unsafe {
            nux_luau_ast::visit::ast_expr_visit(self as *mut AstExpr, visitor);
        }
    }
}
