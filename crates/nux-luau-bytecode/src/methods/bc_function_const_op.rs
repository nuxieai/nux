use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_function::BcFunction;
use crate::records::bc_op::BcOp;
use crate::records::bc_vm_const::BcVmConst;

impl BcFunction {
    pub fn const_op(&mut self, op: BcOp) -> Option<&mut BcVmConst> {
        if op.kind != BcOpKind::VmConst {
            return None;
        }
        self.constants.get_mut(op.index as usize)
    }

    pub fn const_op_ref(&self, op: BcOp) -> Option<&BcVmConst> {
        if op.kind != BcOpKind::VmConst {
            return None;
        }
        self.constants.get(op.index as usize)
    }
}
