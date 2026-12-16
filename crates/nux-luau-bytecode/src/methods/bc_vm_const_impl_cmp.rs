use crate::enums::bc_imm_kind::BcImmKind;
use crate::enums::bc_vm_const_kind::BcVmConstKind;
use crate::functions::three_way::three_way;
use crate::records::bc_function::BcFunction;
use crate::records::bc_imm::BcImm;
use crate::records::bc_op::BcOp;
use crate::records::bc_vm_const_impl::BcVmConstImpl;
use core::cmp::Ordering;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BcVmConstImpl {
    pub fn cmp_bc_op(&self, func: &BcFunction, lhs_op: &BcOp, rhs_op: &BcOp) -> Option<i32> {
        let lhs = func.const_op_ref(*lhs_op)?;
        let rhs = func.const_op_ref(*rhs_op)?;
        LUAU_ASSERT!(lhs.kind == rhs.kind);

        Some(match lhs.kind {
            BcVmConstKind::Number => three_way(&lhs.value.as_number(), &rhs.value.as_number()),
            BcVmConstKind::Integer => three_way(&lhs.value.as_integer(), &rhs.value.as_integer()),
            BcVmConstKind::Boolean => i32::from(lhs.value.as_bool() != rhs.value.as_bool()),
            BcVmConstKind::String => match lhs.value.as_bytes().cmp(rhs.value.as_bytes()) {
                Ordering::Less => -1,
                Ordering::Equal => 0,
                Ordering::Greater => 1,
            },
            _ => 0,
        })
    }

    pub fn cmp_bc_imm(&self, func: &BcFunction, lhs_op: &BcOp, rhs: &BcImm) -> Option<i32> {
        let lhs = func.const_op_ref(*lhs_op)?;

        if rhs.kind == BcImmKind::Int {
            if lhs.kind == BcVmConstKind::Number {
                return Some(three_way(
                    &lhs.value.as_number(),
                    &(rhs.value.as_int() as f64),
                ));
            }
            if lhs.kind == BcVmConstKind::Integer {
                return Some(three_way(
                    &lhs.value.as_integer(),
                    &(rhs.value.as_int() as i64),
                ));
            }
        } else if rhs.kind == BcImmKind::Boolean && lhs.kind == BcVmConstKind::Boolean {
            return Some(i32::from(lhs.value.as_bool() != rhs.value.as_bool()));
        }

        Some(0)
    }
}
