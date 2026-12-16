use crate::records::bc_inst::BcInst;
use crate::records::bytecode_graph_serializer::BytecodeGraphSerializer;

impl BytecodeGraphSerializer<'_, '_> {
    pub fn get_reg_input(&mut self, insn: &mut BcInst, index: u8) -> u8 {
        let Some(&inp) = insn.ops.get(index as usize) else {
            self.error = true;
            return 0;
        };
        self.get_register(inp)
    }
}
