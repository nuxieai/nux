use crate::records::compiler::Compiler;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn close_locals(&mut self, start: usize) {
        LUAU_ASSERT!(start <= self.local_stack.len());
        let mut captured = false;
        let mut capture_reg = 255u8;
        for &local_ptr in self.local_stack.get(start..).unwrap_or(&[]) {
            if let Some(l) = self.locals.find(&local_ptr) {
                if l.captured {
                    captured = true;
                    capture_reg = capture_reg.min(l.reg);
                }
            }
        }
        if captured {
            {
                self.bytecode
                    .emit_abc(LuauOpcode::LOP_CLOSEUPVALS, capture_reg, 0, 0);
            }
        }
    }
}
