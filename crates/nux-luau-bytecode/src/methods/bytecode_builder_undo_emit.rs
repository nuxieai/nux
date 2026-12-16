use crate::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BytecodeBuilder<'_> {
    pub fn undo_emit(&mut self, op: LuauOpcode) {
        LUAU_ASSERT!(!self.insns.is_empty());
        LUAU_ASSERT!(self.insns.last().is_some_and(|&w| (w & 0xff) == op as u32));

        self.insns.pop();
        self.lines.pop();
    }
}
