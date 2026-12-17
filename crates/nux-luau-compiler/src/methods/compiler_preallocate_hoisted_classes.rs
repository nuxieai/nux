use crate::records::compiler::Compiler;
use nux_luau_ast::arena::BlockId;
use nux_luau_ast::records::ast_stat::AstStatKind;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn preallocate_hoisted_classes(
        &mut self,
        body: BlockId,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let Some(block) = self.arena.block(body) else {
            return Ok(());
        };

        for &stat_id in self.arena.stats(block.body) {
            let Some(&node) = self.arena.stat(stat_id) else {
                continue;
            };
            if let AstStatKind::Class(class_id) = node.kind {
                if let Some(decl) = self.arena.stat_class(class_id) {
                    let reg = self.alloc_reg_loc(node.location, 1)?;
                    self.push_local(decl.name, reg, !0u32)?;
                    self.bytecode.emit_abc(LuauOpcode::LOP_LOADNIL, reg, 0, 0);
                }
            }
        }

        Ok(())
    }
}
