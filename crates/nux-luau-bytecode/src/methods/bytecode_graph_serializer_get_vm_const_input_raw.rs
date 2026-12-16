use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_inst::BcInst;
use crate::records::bytecode_graph_serializer::BytecodeGraphSerializer;

impl BytecodeGraphSerializer<'_, '_> {
    pub fn get_vm_const_input_raw(&mut self, insn: &mut BcInst, index: u8) -> u32 {
        let Some(&inp) = insn.ops.get(index as usize) else {
            self.error = true;
            return 0;
        };
        if inp.kind != BcOpKind::VmConst || (inp.index as usize) >= self.func.constants.len() {
            self.error = true;
            return 0;
        }
        if let Some(consts) = &self.consts {
            if let Some(&remapped) = consts.get(inp.index as usize) {
                remapped
            } else {
                self.error = true;
                0
            }
        } else {
            inp.index
        }
    }
}
