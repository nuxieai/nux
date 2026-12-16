use crate::records::bc_function::BcFunction;
use crate::records::bc_imm::BcImm;
use crate::records::bc_op::BcOp;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

pub trait VmConstOps {
    fn evaluate(
        &self,
        func: &mut BcFunction,
        lhs_op: &BcOp,
        rhs_op: &BcOp,
        op: LuauOpcode,
    ) -> Option<BcOp>;
    fn falsey(&self, func: &BcFunction, falsey_op: &BcOp) -> Option<bool>;
    fn cmp_bc_op(&self, func: &BcFunction, lhs_op: &BcOp, rhs_op: &BcOp) -> Option<i32>;
    fn cmp_bc_imm(&self, func: &BcFunction, lhs_op: &BcOp, rhs: &BcImm) -> Option<i32>;
    fn make_nil(&self, func: &mut BcFunction) -> BcOp;
    fn make_imm_bool(&self, value: bool) -> BcImm;
    fn make_imm_int(&self, value: i32) -> BcImm;
    fn is_orderable(&self, func: &BcFunction, vm_const_op: &BcOp) -> bool;
    fn kind_equals(&self, func: &BcFunction, lhs_op: &BcOp, rhs_op: &BcOp) -> Option<bool>;
    fn eq_bc_op(&self, func: &BcFunction, lhs_op: &BcOp, rhs_op: &BcOp) -> Option<bool>;
    fn eq_bool(&self, func: &BcFunction, lhs_op: &BcOp, rhs: bool) -> Option<bool>;
    fn eq_int(&self, func: &BcFunction, lhs_op: &BcOp, rhs: i32) -> Option<bool>;
    fn is_arithmetic_constant(&self, func: &BcFunction, vm_const_op: &BcOp) -> bool;
    fn as_number(&self, func: &BcFunction, vm_const_op: &BcOp) -> f64;
    fn as_imm(&self, func: &BcFunction, op: BcOp) -> BcImm;
}
