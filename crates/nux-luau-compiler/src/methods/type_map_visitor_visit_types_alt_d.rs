use crate::functions::is_matching_global::is_matching_global;
use crate::records::type_map_visitor::TypeMapVisitor;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_ast::records::ast_stat_for_in::AstStatForIn;
use nux_luau_ast::records::ast_type::AstType;

pub fn visit_ast_stat_for_in(this: &mut TypeMapVisitor<'_, '_>, node: *mut AstStatForIn) -> bool {
    let Some(node_ref) = (unsafe { node.as_ref() }) else {
        return false;
    };

    let values = node_ref.values.as_slice();
    let vars = node_ref.vars.as_slice();

    for &expr_ptr in values {
        if !expr_ptr.is_null() {
            unsafe { nux_luau_ast::visit::ast_expr_visit(expr_ptr, this) };
        }
    }

    // This is similar to how Compiler matches builtin iteration, but we also handle generalized iteration case
    if let ([var0, var1], [value_ptr]) = (vars, values) {
        let call =
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprCall>(*value_ptr as *mut AstNode) };
        if let Some(call_ref) = unsafe { call.as_ref() } {
            if let [arg] = *call_ref.args.as_slice() {
                let func = call_ref.func;

                if is_matching_global(this.globals, func, c"ipairs".as_ptr()) {
                    if let Some(indexer) = unsafe { this.try_get_table_indexer(arg).as_ref() } {
                        this.record_resolved_type_ast_local_ast_type(
                            *var0,
                            &this.builtin_types.number_type as *const _ as *const AstType,
                        );
                        this.record_resolved_type_ast_local_ast_type(*var1, indexer.result_type);
                    }
                } else if is_matching_global(this.globals, func, c"pairs".as_ptr()) {
                    if let Some(indexer) = unsafe { this.try_get_table_indexer(arg).as_ref() } {
                        this.record_resolved_type_ast_local_ast_type(*var0, indexer.index_type);
                        this.record_resolved_type_ast_local_ast_type(*var1, indexer.result_type);
                    }
                }
            } else if let Some(indexer) = unsafe { this.try_get_table_indexer(*value_ptr).as_ref() }
            {
                this.record_resolved_type_ast_local_ast_type(*var0, indexer.index_type);
                this.record_resolved_type_ast_local_ast_type(*var1, indexer.result_type);
            }
        } else if let Some(indexer) = unsafe { this.try_get_table_indexer(*value_ptr).as_ref() } {
            this.record_resolved_type_ast_local_ast_type(*var0, indexer.index_type);
            this.record_resolved_type_ast_local_ast_type(*var1, indexer.result_type);
        }
    }

    for &var_ptr in vars {
        if let Some(var) = unsafe { var_ptr.as_ref() } {
            if !var.annotation.is_null() {
                this.record_resolved_type_ast_local_ast_type(var_ptr, var.annotation);
            }
        }
    }

    if !node_ref.body.is_null() {
        unsafe {
            nux_luau_ast::visit::ast_stat_visit(
                node_ref.body as *mut nux_luau_ast::records::ast_stat::AstStat,
                this,
            );
        }
    }

    false
}

impl<'a, 'enc> TypeMapVisitor<'a, 'enc> {
    pub fn visit_ast_stat_for_in(&mut self, node: *mut AstStatForIn) -> bool {
        visit_ast_stat_for_in(self, node)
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
