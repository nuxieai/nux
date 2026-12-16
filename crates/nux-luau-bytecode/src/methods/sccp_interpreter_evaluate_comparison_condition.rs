use crate::enums::bc_imm_kind::BcImmKind;
use crate::enums::condition_state::ConditionState;
use crate::enums::constness::Constness;
use crate::records::bc_function::BcFunction;
use crate::records::bc_op::BcOp;
use crate::records::constness_lattice::ConstnessLattice;
use crate::records::sccp_interpreter::SccpInterpreter;
use crate::records::sccp_state::SccpState;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a> SccpInterpreter<'a> {
    pub fn evaluate_comparison_condition(
        &mut self,
        state: &mut SccpState,
        func: &BcFunction,
        op: LuauOpcode,
        lhs: BcOp,
        rhs: BcOp,
    ) -> ConditionState {
        let lhs_const = state.operand_lattice(&lhs);
        let rhs_const = state.operand_lattice(&rhs);
        let is_ordering_op = matches!(
            op,
            LuauOpcode::LOP_JUMPIFLT
                | LuauOpcode::LOP_JUMPIFLE
                | LuauOpcode::LOP_JUMPIFNOTLT
                | LuauOpcode::LOP_JUMPIFNOTLE
        );
        let is_orderable = |lattice: &ConstnessLattice| {
            if lattice.kind == Constness::VmConstant {
                lattice
                    .vm_const
                    .is_some_and(|vm| self.impl_.is_orderable(func, &vm))
            } else if lattice.kind == Constness::ImmConstant {
                lattice
                    .imm_const
                    .is_some_and(|imm| imm.kind == BcImmKind::Int)
            } else {
                false
            }
        };

        if is_ordering_op && (!is_orderable(&lhs_const) || !is_orderable(&rhs_const)) {
            return ConditionState::Unknown;
        }

        if lhs_const.kind == Constness::VmConstant && rhs_const.kind == Constness::VmConstant {
            let (Some(l), Some(r)) = (lhs_const.vm_const, rhs_const.vm_const) else {
                return ConditionState::Unknown;
            };
            if self.impl_.kind_equals(func, &l, &r) != Some(true) {
                return ConditionState::Unknown;
            }
        }

        let apply_op = |cmp: i32| match op {
            LuauOpcode::LOP_JUMPIFEQ | LuauOpcode::LOP_JUMPIFNOTEQ => cmp == 0,
            LuauOpcode::LOP_JUMPIFLT | LuauOpcode::LOP_JUMPIFNOTLT => cmp < 0,
            LuauOpcode::LOP_JUMPIFLE | LuauOpcode::LOP_JUMPIFNOTLE => cmp <= 0,
            _ => {
                LUAU_ASSERT!(false, "Unhandled comparison opcode");
                false
            }
        };
        let condition = |value| {
            if value {
                ConditionState::AlwaysTrue
            } else {
                ConditionState::AlwaysFalse
            }
        };

        if lhs_const.kind == Constness::VmConstant && rhs_const.kind == Constness::VmConstant {
            if let (Some(l), Some(r)) = (lhs_const.vm_const, rhs_const.vm_const) {
                if let Some(cmp) = self.impl_.cmp_bc_op(func, &l, &r) {
                    return condition(apply_op(cmp));
                }
            }
        } else if lhs_const.kind == Constness::ImmConstant
            && rhs_const.kind == Constness::ImmConstant
        {
            let (Some(lhs_imm), Some(rhs_imm)) = (lhs_const.imm_const, rhs_const.imm_const) else {
                return ConditionState::Unknown;
            };
            let cmp = if lhs_imm.kind == BcImmKind::Int && rhs_imm.kind == BcImmKind::Int {
                let lv = lhs_imm.value.as_int();
                let rv = rhs_imm.value.as_int();
                i32::from(lv > rv).wrapping_sub(i32::from(lv < rv))
            } else if lhs_imm.kind == BcImmKind::Boolean && rhs_imm.kind == BcImmKind::Boolean {
                i32::from(lhs_imm.value.as_bool() != rhs_imm.value.as_bool())
            } else {
                return ConditionState::Unknown;
            };
            return condition(apply_op(cmp));
        } else if lhs_const.kind == Constness::VmConstant
            && rhs_const.kind == Constness::ImmConstant
        {
            if let (Some(l), Some(r)) = (lhs_const.vm_const, rhs_const.imm_const) {
                if let Some(cmp) = self.impl_.cmp_bc_imm(func, &l, &r) {
                    return condition(apply_op(cmp));
                }
            }
        } else if lhs_const.kind == Constness::ImmConstant
            && rhs_const.kind == Constness::VmConstant
        {
            if let (Some(l), Some(r)) = (lhs_const.imm_const, rhs_const.vm_const) {
                if let Some(cmp) = self.impl_.cmp_bc_imm(func, &r, &l) {
                    return condition(apply_op(cmp.wrapping_neg()));
                }
            }
        }

        ConditionState::Unknown
    }
}
