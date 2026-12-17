use crate::functions::always_terminates::{always_terminates, always_terminates_block};
use crate::records::compiler::Compiler;
use nux_luau_ast::arena::{BlockId, StatId};

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn always_terminates(&self, stat_id: StatId) -> bool {
        always_terminates(self.arena, &self.constants, stat_id)
    }

    pub fn always_terminates_block(&self, block_id: BlockId) -> bool {
        always_terminates_block(self.arena, &self.constants, block_id)
    }
}
