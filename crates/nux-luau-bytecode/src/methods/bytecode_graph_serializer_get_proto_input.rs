use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_inst::BcInst;

impl crate::records::bytecode_graph_serializer::BytecodeGraphSerializer<'_, '_> {
    pub fn get_proto_input(&mut self, insn: &mut BcInst, index: u8) -> u16 {
        let Some(&inp) = insn.ops.get(index as usize) else {
            self.error = true;
            return 0;
        };
        if inp.kind != BcOpKind::VmProto || inp.index > 0xffff {
            self.error = true;
            return 0;
        }

        inp.index as u16
    }
}
