use crate::records::bc_inst_helper::BcInstHelper;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BcInstHelper<'_> {
    pub fn int_imm_input(&mut self, input_idx: u32) -> i32 {
        let op = {
            let inst = self.operator_deref();
            LUAU_ASSERT!((input_idx as usize) < inst.ops.len());
            inst.ops
                .get(input_idx as usize)
                .copied()
                .unwrap_or_default()
        };
        let imm = self.graph.imm_op(op);

        imm.value.as_int()
    }
}
