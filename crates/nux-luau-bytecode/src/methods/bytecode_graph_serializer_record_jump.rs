use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_inst::BcInst;
use crate::records::bytecode_graph_serializer::BytecodeGraphSerializer;
use crate::records::jump_info::JumpInfo;

impl BytecodeGraphSerializer<'_, '_> {
    pub fn record_jump(&mut self, insn: &mut BcInst, index: u8) {
        let Some(&inp) = insn.ops.get(index as usize) else {
            self.error = true;
            return;
        };
        if inp.kind != BcOpKind::Block {
            self.error = true;
            return;
        }
        self.jumps.push(JumpInfo {
            op: insn.op,
            instructionPC: self.bcb.get_instruction_count() as u32,
            targetBlock: inp,
        });
    }
}
