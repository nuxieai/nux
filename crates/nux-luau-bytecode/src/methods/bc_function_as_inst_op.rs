use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_function::BcFunction;
use crate::records::bc_inst::BcInst;
use crate::records::bc_op::BcOp;

impl BcFunction {
    pub fn as_inst_op(&self, op: BcOp) -> *mut BcInst {
        if op.kind == BcOpKind::Inst {
            self.instructions
                .get(op.index as usize)
                .map_or(core::ptr::null_mut(), |inst| {
                    inst as *const BcInst as *mut BcInst
                })
        } else {
            core::ptr::null_mut()
        }
    }
}
