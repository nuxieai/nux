use crate::methods::bytecode_graph_parser_rebuild_blocks::is_jump_trampoline_at;
use crate::records::bytecode_graph_parser::BytecodeGraphParser;
use crate::type_aliases::instruction::Instruction;

impl<'a> BytecodeGraphParser<'a> {
    pub fn is_jump_trampoline(&self, pc: usize, code: &[Instruction]) -> bool {
        is_jump_trampoline_at(pc, code)
    }
}
