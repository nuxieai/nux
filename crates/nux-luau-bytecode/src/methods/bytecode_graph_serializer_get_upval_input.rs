use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_inst::BcInst;
use crate::records::bytecode_graph_serializer::BytecodeGraphSerializer;

impl BytecodeGraphSerializer<'_, '_> {
    pub fn get_upval_input(&mut self, insn: &mut BcInst, index: u8) -> u8 {
        let Some(&inp) = insn.ops.get(index as usize) else {
            self.error = true;
            return 0;
        };
        if inp.kind != BcOpKind::VmUpvalue || inp.index >= self.func.nups as u32 {
            self.error = true;
            return 0;
        }
        inp.index as u8
    }
}
