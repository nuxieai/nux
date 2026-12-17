use crate::records::compiler::Compiler;
use crate::records::undefined_local_visitor::UndefinedLocalVisitor;
use nux_luau_ast::arena::{BlockId, LocalId, StatId};
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_stat::AstStatKind;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn validate_continue_until(
        &mut self,
        cont: StatId,
        condition: *mut AstExpr,
        body: BlockId,
        start: usize,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let arena = self.arena;
        let mut visitor = UndefinedLocalVisitor {
            self_: self,
            undef: LocalId::NONE,
            locals: nux_luau_common::records::dense_hash_set::DenseHashSet::new(LocalId::NONE),
        };

        if let Some(body_ref) = arena.block(body) {
            for &stat_id in arena.stats(body_ref.body).get(start..).unwrap_or(&[]) {
                match arena.stat(stat_id).map(|node| node.kind) {
                    Some(AstStatKind::Local(local_id)) => {
                        if let Some(local_stat) = arena.stat_local(local_id) {
                            for &var in arena.locals(local_stat.vars) {
                                visitor.locals.insert(var);
                            }
                        }
                    }
                    Some(AstStatKind::LocalFunction(fn_id)) => {
                        if let Some(func_stat) = arena.stat_local_function(fn_id) {
                            visitor.locals.insert(func_stat.name);
                        }
                    }
                    _ => {}
                }
            }
        }

        unsafe {
            nux_luau_ast::visit::ast_expr_visit(arena, condition, &mut visitor);
        }

        let undef = visitor.undef;
        if let Some(undef_local) = self.local(undef) {
            let undef_name = undef_local.name;
            let cont_line = arena.stat_location(cont).begin.line.saturating_add(1);
            let cond_loc = unsafe { (*condition).base.location };
            let undef_str = self.names.as_str_lossy(undef_name).into_owned();
            return Err(self.abort_compile(
                cond_loc,
                format_args!(
                    "Local {} used in the repeat..until condition is undefined because continue statement on line {} jumps over it",
                    undef_str, cont_line
                ),
            ));
        }

        Ok(())
    }
}
