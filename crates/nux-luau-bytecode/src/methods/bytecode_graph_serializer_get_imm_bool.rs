use crate::enums::bc_imm_kind::BcImmKind;
use crate::records::bc_inst::BcInst;
use crate::records::bytecode_graph_serializer::BytecodeGraphSerializer;

impl BytecodeGraphSerializer<'_, '_> {
    pub fn get_imm_bool(&mut self, insn: &mut BcInst, index: u8) -> bool {
        let Some(imm) = self.try_get_imm(insn, index) else {
            return false;
        };
        if imm.kind != BcImmKind::Boolean {
            self.error = true;
            return false;
        }
        imm.value.as_bool()
    }
}
