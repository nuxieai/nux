use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_ast::records::ast_stat_return::AstStatReturn;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_inline_return(
        &mut self,
        stat: *mut AstStatReturn,
        _fallthrough: bool,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        self.set_debug_line_ast_node(stat as *mut AstNode);

        let Some(frame) = self.inline_frames.last().cloned() else {
            LUAU_ASSERT!(false, "inline_frames must not be empty");
            return Ok(());
        };

        let stat_ref = unsafe { &*stat };
        self.compile_expr_list_temp(&stat_ref.list, frame.target, frame.target_count, false)?;

        self.close_locals(frame.local_offset);

        let jump_label = self.bytecode.emit_label();
        self.bytecode.emit_ad(LuauOpcode::LOP_JUMP, 0, 0);

        if let Some(curr) = self.inline_frames.last_mut() {
            curr.return_jumps.push(jump_label);
        }

        Ok(())
    }
}
