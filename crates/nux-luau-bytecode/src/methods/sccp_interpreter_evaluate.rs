use crate::enums::bc_op_kind::BcOpKind;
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
    pub fn evaluate(
        &mut self,
        state: &mut SccpState,
        op: LuauOpcode,
        func: &mut BcFunction,
        inst_op: BcOp,
    ) -> ConstnessLattice {
        let Some((inst_op_code, op0, op1)) =
            func.instructions.get(inst_op.index as usize).map(|inst| {
                (
                    inst.op,
                    inst.ops.first().copied().unwrap_or_default(),
                    inst.ops.get(1).copied().unwrap_or_default(),
                )
            })
        else {
            return ConstnessLattice::from_kind(Constness::NotAConstant);
        };
        match op {
            LuauOpcode::LOP_LOADK | LuauOpcode::LOP_LOADKX => {
                LUAU_ASSERT!(op0.kind == BcOpKind::VmConst);
                ConstnessLattice::from_vm_const(Constness::VmConstant, op0)
            }
            LuauOpcode::LOP_LOADB | LuauOpcode::LOP_LOADN => {
                LUAU_ASSERT!(op0.kind == BcOpKind::Imm);
                ConstnessLattice::from_imm_const(
                    Constness::ImmConstant,
                    self.impl_.as_imm(func, op0),
                )
            }
            LuauOpcode::LOP_LOADNIL => {
                let nil = self.impl_.make_nil(func);
                ConstnessLattice::from_vm_const(Constness::VmConstant, nil)
            }
            LuauOpcode::LOP_ADD
            | LuauOpcode::LOP_SUB
            | LuauOpcode::LOP_MUL
            | LuauOpcode::LOP_DIV
            | LuauOpcode::LOP_MOD
            | LuauOpcode::LOP_POW
            | LuauOpcode::LOP_IDIV => self.evaluate_arith(state, op, func, inst_op),
            LuauOpcode::LOP_MOVE => state.operand_lattice(&op0),
            LuauOpcode::LOP_JUMPIF | LuauOpcode::LOP_JUMPIFNOT => {
                let condition = self.evaluate_condition(state, func, op0);
                if condition == ConditionState::Unknown {
                    return ConstnessLattice::from_kind(state.unknown_condition_constness([op0]));
                }
                let jumps_on_true = inst_op_code == LuauOpcode::LOP_JUMPIF;
                let takes_jump = (condition == ConditionState::AlwaysTrue) == jumps_on_true;
                ConstnessLattice::from_imm_const(
                    Constness::ImmConstant,
                    self.impl_.make_imm_bool(takes_jump),
                )
            }
            LuauOpcode::LOP_JUMPIFEQ
            | LuauOpcode::LOP_JUMPIFLE
            | LuauOpcode::LOP_JUMPIFLT
            | LuauOpcode::LOP_JUMPIFNOTEQ
            | LuauOpcode::LOP_JUMPIFNOTLE
            | LuauOpcode::LOP_JUMPIFNOTLT => {
                let condition =
                    self.evaluate_comparison_condition(state, func, inst_op_code, op0, op1);
                if condition == ConditionState::Unknown {
                    return ConstnessLattice::from_kind(
                        state.unknown_condition_constness([op0, op1]),
                    );
                }
                let negated = matches!(
                    inst_op_code,
                    LuauOpcode::LOP_JUMPIFNOTEQ
                        | LuauOpcode::LOP_JUMPIFNOTLE
                        | LuauOpcode::LOP_JUMPIFNOTLT
                );
                let takes_jump = (condition == ConditionState::AlwaysTrue) != negated;
                ConstnessLattice::from_imm_const(
                    Constness::ImmConstant,
                    self.impl_.make_imm_bool(takes_jump),
                )
            }
            LuauOpcode::LOP_JUMPXEQKNIL
            | LuauOpcode::LOP_JUMPXEQKB
            | LuauOpcode::LOP_JUMPXEQKN
            | LuauOpcode::LOP_JUMPXEQKS => {
                let condition = self.evaluate_xeqk_condition(state, func, inst_op);
                if condition == ConditionState::Unknown {
                    return ConstnessLattice::from_kind(state.unknown_condition_constness([op0]));
                }
                let Some(is_falsey) = self.impl_.falsey(func, &op1) else {
                    return ConstnessLattice::from_kind(state.unknown_condition_constness([op0]));
                };
                let negated = !is_falsey;
                let takes_jump = (condition == ConditionState::AlwaysTrue) != negated;
                ConstnessLattice::from_imm_const(
                    Constness::ImmConstant,
                    self.impl_.make_imm_bool(takes_jump),
                )
            }
            _ => ConstnessLattice::from_kind(Constness::NotAConstant),
        }
    }
}
