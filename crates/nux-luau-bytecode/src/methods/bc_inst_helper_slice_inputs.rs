use crate::records::bc_inst_helper::BcInstHelper;
use crate::records::bc_op::BcOp;

impl BcInstHelper<'_> {
    pub fn slice_inputs(&self, start_from: u32) -> Vec<BcOp> {
        let Some(inst) = self.operator_deref() else {
            return Vec::new();
        };
        let ops = &inst.ops;
        let start = start_from as usize;
        ops.get(start..).map(|s| s.to_vec()).unwrap_or_default()
    }
}
