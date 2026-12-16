use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_function::{BcFunction, VmConst};
use crate::records::bc_op::BcOp;

impl BcFunction {
    pub fn add_const(&mut self, value: &VmConst) -> BcOp {
        let idx = self.constants.len() as u32;
        self.constants.push(value.clone());
        BcOp::bc_op_bc_op_kind_u32(BcOpKind::VmConst, idx)
    }
}
