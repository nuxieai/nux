use crate::enums::bc_imm_kind::BcImmKind;
use crate::enums::bc_op_kind::BcOpKind;
use crate::enums::bc_vm_const_kind::BcVmConstKind;
use crate::records::bc_function::BcFunction;
use crate::records::bc_op::BcOp;
use crate::records::bc_vm_const_impl::BcVmConstImpl;

impl BcVmConstImpl {
    pub fn eq_bc_op(&self, func: &BcFunction, lhs_op: &BcOp, rhs_op: &BcOp) -> Option<bool> {
        if lhs_op.kind == BcOpKind::VmConst && rhs_op.kind == BcOpKind::VmConst {
            let lhs = func.const_op_ref(*lhs_op)?;
            let rhs = func.const_op_ref(*rhs_op)?;

            return match (lhs.kind, rhs.kind) {
                (BcVmConstKind::Number, BcVmConstKind::Number) => {
                    Some(lhs.value.as_number() == rhs.value.as_number())
                }
                (BcVmConstKind::Integer, BcVmConstKind::Integer) => {
                    Some(lhs.value.as_integer() == rhs.value.as_integer())
                }
                (BcVmConstKind::Number, BcVmConstKind::Integer) => {
                    Some(lhs.value.as_number() == rhs.value.as_integer() as f64)
                }
                (BcVmConstKind::Integer, BcVmConstKind::Number) => {
                    Some(lhs.value.as_integer() as f64 == rhs.value.as_number())
                }
                (BcVmConstKind::String, BcVmConstKind::String) => {
                    Some(lhs.value.as_bytes() == rhs.value.as_bytes())
                }
                _ => None,
            };
        }

        if lhs_op.kind == BcOpKind::VmConst && rhs_op.kind == BcOpKind::Imm {
            let lhs = func.const_op_ref(*lhs_op)?;
            let rhs = func.immediates.get(rhs_op.index as usize)?;
            if lhs.kind == BcVmConstKind::Boolean && rhs.kind == BcImmKind::Boolean {
                return Some(lhs.value.as_bool() == rhs.value.as_bool());
            }
        } else if lhs_op.kind == BcOpKind::Imm && rhs_op.kind == BcOpKind::Imm {
            let lhs = func.immediates.get(lhs_op.index as usize)?;
            let rhs = func.immediates.get(rhs_op.index as usize)?;
            if lhs.kind == BcImmKind::Boolean && rhs.kind == BcImmKind::Boolean {
                return Some(lhs.value.as_bool() == rhs.value.as_bool());
            }
            if lhs.kind == BcImmKind::Int && rhs.kind == BcImmKind::Int {
                return Some(lhs.value.as_int() == rhs.value.as_int());
            }
        }

        None
    }

    pub fn eq_bool(&self, func: &BcFunction, lhs_op: &BcOp, rhs: bool) -> Option<bool> {
        let lhs = func.const_op_ref(*lhs_op)?;
        if lhs.kind == BcVmConstKind::Boolean {
            Some(lhs.value.as_bool() == rhs)
        } else {
            None
        }
    }

    pub fn eq_int(&self, func: &BcFunction, lhs_op: &BcOp, rhs: i32) -> Option<bool> {
        let lhs = func.const_op_ref(*lhs_op)?;
        match lhs.kind {
            BcVmConstKind::Number => Some(rhs as f64 == lhs.value.as_number()),
            BcVmConstKind::Integer => Some(rhs as i64 == lhs.value.as_integer()),
            _ => None,
        }
    }
}
