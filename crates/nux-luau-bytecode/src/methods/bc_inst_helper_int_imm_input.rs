use crate::enums::bc_imm_kind::BcImmKind;
use crate::records::bc_inst_helper::BcInstHelper;

impl BcInstHelper<'_> {
    pub fn int_imm_input(&mut self, input_idx: u32) -> Option<i32> {
        let op = self
            .operator_deref()?
            .ops
            .get(input_idx as usize)
            .copied()?;
        let imm = self.graph.imm_op(op)?;
        if imm.kind != BcImmKind::Int {
            return None;
        }
        Some(imm.value.as_int())
    }
}
