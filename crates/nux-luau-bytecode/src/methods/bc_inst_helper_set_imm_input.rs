use crate::enums::bc_imm_kind::BcImmKind;
use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_imm::BcImmValue;
use crate::records::bc_inst_helper::BcInstHelper;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BcInstHelper<'_> {
    pub fn set_imm_input(&mut self, input_idx: u32, value: i32) {
        if self.get_bc_op(input_idx).kind == BcOpKind::None {
            let imm_op = self.graph.add_imm(BcImmKind::Int);
            self.set_bc_op(input_idx, imm_op);
        }

        let op = self.get_bc_op(input_idx);
        let Some(imm) = self.graph.imm_op(op) else {
            return;
        };

        LUAU_ASSERT!(imm.kind == BcImmKind::Int);
        imm.value = BcImmValue::Int(value);
    }
}
