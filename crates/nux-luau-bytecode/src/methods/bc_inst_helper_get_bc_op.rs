use crate::records::bc_inst_helper::BcInstHelper;
use crate::records::bc_op::BcOp;

impl BcInstHelper<'_> {
    pub fn get_bc_op(&mut self, input_idx: u32) -> BcOp {
        let idx = input_idx as usize;
        let Some(inst_mut) = self.operator_deref_mut() else {
            return BcOp::default();
        };
        if idx >= inst_mut.ops.len() {
            inst_mut.ops.resize(input_idx.saturating_add(1));
        }
        inst_mut.ops.get(idx).copied().unwrap_or_default()
    }
}
