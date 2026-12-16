use crate::enums::bc_imm_kind::BcImmKind;
use crate::records::bc_inst::BcInst;
use crate::records::bytecode_graph_serializer::BytecodeGraphSerializer;

impl BytecodeGraphSerializer<'_, '_> {
    pub fn get_imm_int(&mut self, insn: &mut BcInst, index: u8) -> i32 {
        let Some(imm) = self.try_get_imm(insn, index) else {
            return 0;
        };
        if imm.kind != BcImmKind::Int {
            self.error = true;
            return 0;
        }
        imm.value.as_int()
    }
}
