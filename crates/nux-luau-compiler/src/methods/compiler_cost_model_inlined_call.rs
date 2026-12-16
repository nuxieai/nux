use crate::enums::type_constant_folding::Type;
use crate::functions::fold_constants::fold_constants;
use crate::functions::model_cost_cost_model::model_cost_ast_node_ast_local_usize_dense_hash_map_ast_expr_call_i32_dense_hash_map_ast_expr_constant;
use crate::functions::undo_changes_constant_folding::undo_changes_dense_hash_map_ast_expr_constant_expr_constant_change_log;
use crate::functions::undo_changes_constant_folding_alt_b::undo_changes_dense_hash_map_ast_local_constant_local_constant_change_log;
use crate::records::compiler::Compiler;
use crate::records::constant::{Constant, ConstantData};
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_expr_function::AstExprFunction;
use nux_luau_ast::records::ast_node::AstNode;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn cost_model_inlined_call(
        &mut self,
        expr: *mut AstExprCall,
        func: *mut AstExprFunction,
    ) -> Result<u64, crate::records::compiler::CompileAbort> {
        Ok(unsafe {
            let func_ref = &*func;
            let expr_ref = &*expr;

            for i in 0..func_ref.args.size {
                let var = *func_ref.args.data.add(i);
                let arg = if i < expr_ref.args.size {
                    *expr_ref.args.data.add(i)
                } else {
                    core::ptr::null_mut()
                };

                if i.saturating_add(1) == expr_ref.args.size
                    && func_ref.args.size > expr_ref.args.size
                    && self.is_expr_mult_ret(arg)
                {
                    break;
                }

                if self.variables.find(&var).is_some_and(|vv| vv.written) {
                    continue;
                }

                if arg.is_null() {
                    self.locstants.set(
                        var,
                        Constant {
                            r#type: Type::Type_Nil,
                            data: ConstantData::default(),
                        },
                    );
                } else if let Some(cv) = self.constants.find(&arg) {
                    if cv.r#type != Type::Type_Unknown {
                        self.locstants.set(var, *cv);
                    }
                }
            }

            self.expr_changes.clear();
            self.local_changes.clear();

            fold_constants(
                &mut self.constants,
                &mut self.variables,
                &mut self.locstants,
                &mut self.const_strings,
                self.builtins_fold.then_some(&self.builtins),
                &self.builtins_fold_library_k,
                self.options.vector_precision == 1,
                self.options.library_member_constant_cb,
                func_ref.body as *mut AstNode,
                self.names,
                &self.table_constants,
                Some(&mut self.expr_changes),
                Some(&mut self.local_changes),
            )
            .map_err(|e| self.abort_with_error(e))?;

            let cost = model_cost_ast_node_ast_local_usize_dense_hash_map_ast_expr_call_i32_dense_hash_map_ast_expr_constant(
                func_ref.body as *mut AstNode,
                func_ref.args.as_slice(),
                &self.builtins,
                &self.constants,
            );

            for i in 0..func_ref.args.size {
                let arg = *func_ref.args.data.add(i);
                if let Some(var) = self.locstants.find_mut(&arg) {
                    var.r#type = Type::Type_Unknown;
                }
            }

            undo_changes_dense_hash_map_ast_expr_constant_expr_constant_change_log(
                &mut self.constants,
                &self.expr_changes,
            );
            undo_changes_dense_hash_map_ast_local_constant_local_constant_change_log(
                &mut self.locstants,
                &self.local_changes,
            );

            cost
        })
    }
}
