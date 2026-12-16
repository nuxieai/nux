use crate::records::bc_function::BcFunction;
use crate::records::bc_imm::BcImm;
use crate::records::bc_op::BcOp;
use crate::records::bc_vm_const_impl::BcVmConstImpl;
use crate::records::vm_const_ops::VmConstOps;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

impl VmConstOps for BcVmConstImpl {
    fn evaluate(
        &self,
        func: &mut BcFunction,
        lhs_op: &BcOp,
        rhs_op: &BcOp,
        op: LuauOpcode,
    ) -> Option<BcOp> {
        BcVmConstImpl::evaluate(self, func, lhs_op, rhs_op, op)
    }

    fn falsey(&self, func: &BcFunction, falsey_op: &BcOp) -> Option<bool> {
        BcVmConstImpl::falsey(self, func, falsey_op)
    }

    fn cmp_bc_op(&self, func: &BcFunction, lhs_op: &BcOp, rhs_op: &BcOp) -> Option<i32> {
        BcVmConstImpl::cmp_bc_op(self, func, lhs_op, rhs_op)
    }

    fn cmp_bc_imm(&self, func: &BcFunction, lhs_op: &BcOp, rhs: &BcImm) -> Option<i32> {
        BcVmConstImpl::cmp_bc_imm(self, func, lhs_op, rhs)
    }

    fn make_nil(&self, func: &mut BcFunction) -> BcOp {
        BcVmConstImpl::make_nil(self, func)
    }

    fn make_imm_bool(&self, value: bool) -> BcImm {
        BcVmConstImpl::make_imm_bool(self, value)
    }

    fn make_imm_int(&self, value: i32) -> BcImm {
        BcVmConstImpl::make_imm_int(self, value)
    }

    fn is_orderable(&self, func: &BcFunction, vm_const_op: &BcOp) -> bool {
        BcVmConstImpl::is_orderable(self, func, vm_const_op)
    }

    fn kind_equals(&self, func: &BcFunction, lhs_op: &BcOp, rhs_op: &BcOp) -> Option<bool> {
        BcVmConstImpl::kind_equals(self, func, lhs_op, rhs_op)
    }

    fn eq_bc_op(&self, func: &BcFunction, lhs_op: &BcOp, rhs_op: &BcOp) -> Option<bool> {
        BcVmConstImpl::eq_bc_op(self, func, lhs_op, rhs_op)
    }

    fn eq_bool(&self, func: &BcFunction, lhs_op: &BcOp, rhs: bool) -> Option<bool> {
        BcVmConstImpl::eq_bool(self, func, lhs_op, rhs)
    }

    fn eq_int(&self, func: &BcFunction, lhs_op: &BcOp, rhs: i32) -> Option<bool> {
        BcVmConstImpl::eq_int(self, func, lhs_op, rhs)
    }

    fn is_arithmetic_constant(&self, func: &BcFunction, vm_const_op: &BcOp) -> bool {
        BcVmConstImpl::is_arithmetic_constant(self, func, vm_const_op)
    }

    fn as_number(&self, func: &BcFunction, vm_const_op: &BcOp) -> f64 {
        BcVmConstImpl::as_number(self, func, vm_const_op)
    }

    fn as_imm(&self, func: &BcFunction, op: BcOp) -> BcImm {
        BcVmConstImpl::as_imm(self, func, op)
    }
}
