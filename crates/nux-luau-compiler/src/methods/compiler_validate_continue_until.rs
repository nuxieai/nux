use crate::records::compile_error::CompileError;
use crate::records::compiler::Compiler;
use crate::records::undefined_local_visitor::UndefinedLocalVisitor;
use nux_luau_ast::arena::LocalId;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_stat::AstStat;
use nux_luau_ast::records::ast_stat_block::AstStatBlock;
use nux_luau_ast::records::ast_stat_local::AstStatLocal;
use nux_luau_ast::records::ast_stat_local_function::AstStatLocalFunction;
use nux_luau_ast::rtti;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn validate_continue_until(
        &mut self,
        cont: *mut AstStat,
        condition: *mut AstExpr,
        body: *mut AstStatBlock,
        start: usize,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let arena = self.arena;
        let mut visitor = UndefinedLocalVisitor {
            self_: self,
            undef: LocalId::NONE,
            locals: nux_luau_common::records::dense_hash_set::DenseHashSet::new(LocalId::NONE),
        };

        unsafe {
            let body_ref = &*body;
            for i in start..body_ref.body.size {
                let stat = *body_ref.body.data.add(i);
                let local_stat = rtti::ast_node_as::<AstStatLocal>(stat as *mut _);
                if !local_stat.is_null() {
                    for &var in arena.locals((*local_stat).vars) {
                        visitor.locals.insert(var);
                    }
                } else {
                    let func_stat = rtti::ast_node_as::<AstStatLocalFunction>(stat as *mut _);
                    if !func_stat.is_null() {
                        visitor.locals.insert((*func_stat).name);
                    }
                }
            }

            nux_luau_ast::visit::ast_expr_visit(arena, condition, &mut visitor);

            let undef = visitor.undef;
            if let Some(undef_local) = self.local(undef) {
                let undef_name = undef_local.name;
                let cont_line = (*cont).base.location.begin.line.saturating_add(1);
                let cond_loc = (*condition).base.location;
                let undef_str = self.names.as_str_lossy(undef_name).into_owned();
                return Err(self.abort_compile(
                    cond_loc,
                    format_args!(
                        "Local {} used in the repeat..until condition is undefined because continue statement on line {} jumps over it",
                        undef_str, cont_line
                    ),
                ));
            }
        }

        Ok(())
    }
}
