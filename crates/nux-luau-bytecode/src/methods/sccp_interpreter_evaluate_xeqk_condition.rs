use crate::enums::bc_imm_kind::BcImmKind;
use crate::enums::bc_op_kind::BcOpKind;
use crate::enums::condition_state::ConditionState;
use crate::enums::constness::Constness;
use crate::records::bc_function::BcFunction;
use crate::records::bc_op::BcOp;
use crate::records::sccp_interpreter::SccpInterpreter;
use crate::records::sccp_state::SccpState;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a> SccpInterpreter<'a> {
    pub fn evaluate_xeqk_condition(
        &mut self,
        state: &mut SccpState,
        func: &mut BcFunction,
        inst_op: BcOp,
    ) -> ConditionState {
        let Some((inst_opcode, op0, op3)) =
            func.instructions.get(inst_op.index as usize).map(|i| {
                (
                    i.op,
                    i.ops.first().copied().unwrap_or_default(),
                    i.ops.get(3).copied().unwrap_or_default(),
                )
            })
        else {
            return ConditionState::Unknown;
        };
        let val_const = state.operand_lattice(&op0);
        let condition = |value| {
            if value {
                ConditionState::AlwaysTrue
            } else {
                ConditionState::AlwaysFalse
            }
        };

        match inst_opcode {
            LuauOpcode::LOP_JUMPXEQKNIL => {
                let nil = self.impl_.make_nil(func);
                if val_const.kind == Constness::VmConstant {
                    let Some(vm) = val_const.vm_const else {
                        return ConditionState::Unknown;
                    };
                    let Some(is_nil_kind) = self.impl_.kind_equals(func, &vm, &nil) else {
                        return ConditionState::Unknown;
                    };
                    if is_nil_kind {
                        if self.impl_.falsey(func, &vm) == Some(true) {
                            return ConditionState::AlwaysTrue;
                        }
                    } else {
                        return ConditionState::AlwaysFalse;
                    }
                } else if val_const.kind == Constness::ImmConstant {
                    return ConditionState::AlwaysFalse;
                }
            }
            LuauOpcode::LOP_JUMPXEQKB => {
                let cmp_imm_op = op3;
                LUAU_ASSERT!(cmp_imm_op.kind == BcOpKind::Imm);
                let is_bool_imm = val_const.kind == Constness::ImmConstant
                    && val_const
                        .imm_const
                        .is_some_and(|imm| imm.kind == BcImmKind::Boolean);
                if is_bool_imm || val_const.kind == Constness::VmConstant {
                    if let Some(vm) = val_const.vm_const {
                        if let Some(eq) = self.impl_.eq_bc_op(func, &vm, &cmp_imm_op) {
                            return condition(eq);
                        }
                    }
                }
            }
            LuauOpcode::LOP_JUMPXEQKN => {
                let cmp_const_op = op3;
                LUAU_ASSERT!(cmp_const_op.kind == BcOpKind::VmConst);
                if val_const.kind == Constness::VmConstant {
                    if let Some(vm) = val_const.vm_const {
                        if let Some(eq) = self.impl_.eq_bc_op(func, &vm, &cmp_const_op) {
                            return condition(eq);
                        }
                    }
                } else if val_const.kind == Constness::ImmConstant {
                    if let Some(imm) = val_const.imm_const {
                        if imm.kind == BcImmKind::Int {
                            if let Some(eq) =
                                self.impl_.eq_int(func, &cmp_const_op, imm.value.as_int())
                            {
                                return condition(eq);
                            }
                        }
                    }
                }
            }
            LuauOpcode::LOP_JUMPXEQKS => {
                let cmp_const_op = op3;
                LUAU_ASSERT!(cmp_const_op.kind == BcOpKind::VmConst);
                if val_const.kind == Constness::VmConstant {
                    if let Some(vm) = val_const.vm_const {
                        if let Some(eq) = self.impl_.eq_bc_op(func, &vm, &cmp_const_op) {
                            return condition(eq);
                        }
                    }
                }
            }
            _ => {}
        }

        ConditionState::Unknown
    }
}
