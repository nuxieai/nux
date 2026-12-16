use crate::enums::bc_imm_kind::BcImmKind;
use crate::enums::bc_op_kind::BcOpKind;
use crate::enums::bc_vm_const_kind::BcVmConstKind;
use crate::records::bc_function::BcFunction;
use crate::records::bc_op::BcOp;
use crate::records::bc_vm_const_impl::BcVmConstImpl;

impl BcVmConstImpl {
    pub fn falsey(&self, func: &BcFunction, falsey_op: &BcOp) -> Option<bool> {
        if falsey_op.kind == BcOpKind::VmConst {
            let vm_const = func.const_op_ref(*falsey_op)?;
            return Some(
                vm_const.kind == BcVmConstKind::Nil
                    || (vm_const.kind == BcVmConstKind::Boolean && !vm_const.value.as_bool()),
            );
        }
        if falsey_op.kind == BcOpKind::Imm {
            let imm = func.immediates.get(falsey_op.index as usize)?;
            return Some(imm.kind == BcImmKind::Boolean && !imm.value.as_bool());
        }
        None
    }
}
