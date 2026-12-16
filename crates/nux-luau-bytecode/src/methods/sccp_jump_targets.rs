use crate::enums::bc_op_kind::BcOpKind;
use crate::enums::condition_state::ConditionState;
use crate::records::bc_op::BcOp;
use crate::records::jump_target::JumpTarget;
use crate::records::sccp::Sccp;
use alloc::vec::Vec;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'func, 'ops> Sccp<'func, 'ops> {
    pub fn jump_targets(&mut self, inst_op: BcOp) -> Vec<JumpTarget> {
        let Some((op, ops)) = self
            .func
            .instructions
            .get(inst_op.index as usize)
            .map(|inst| (inst.op, inst.ops.clone()))
        else {
            return Vec::new();
        };
        let get_op = |idx: usize| ops.get(idx).copied().unwrap_or_default();
        match op {
            LuauOpcode::LOP_JUMP | LuauOpcode::LOP_JUMPBACK | LuauOpcode::LOP_JUMPX => {
                let target = get_op(0);
                LUAU_ASSERT!(target.kind == BcOpKind::Block);
                vec![JumpTarget {
                    dead: false,
                    block_op: target,
                    condition: ConditionState::AlwaysTrue,
                }]
            }
            LuauOpcode::LOP_JUMPIF | LuauOpcode::LOP_JUMPIFNOT => {
                let condition =
                    self.interpreter
                        .evaluate_condition(&mut self.state, self.func, get_op(0));
                self.conditional_targets(
                    inst_op,
                    get_op(1),
                    condition,
                    op == LuauOpcode::LOP_JUMPIF,
                )
            }
            LuauOpcode::LOP_JUMPIFEQ
            | LuauOpcode::LOP_JUMPIFLE
            | LuauOpcode::LOP_JUMPIFLT
            | LuauOpcode::LOP_JUMPIFNOTEQ
            | LuauOpcode::LOP_JUMPIFNOTLE
            | LuauOpcode::LOP_JUMPIFNOTLT => {
                let condition = self.interpreter.evaluate_comparison_condition(
                    &mut self.state,
                    self.func,
                    op,
                    get_op(0),
                    get_op(1),
                );
                let negated = matches!(
                    op,
                    LuauOpcode::LOP_JUMPIFNOTEQ
                        | LuauOpcode::LOP_JUMPIFNOTLE
                        | LuauOpcode::LOP_JUMPIFNOTLT
                );
                self.conditional_targets(inst_op, get_op(2), condition, !negated)
            }
            LuauOpcode::LOP_JUMPXEQKNIL
            | LuauOpcode::LOP_JUMPXEQKB
            | LuauOpcode::LOP_JUMPXEQKN
            | LuauOpcode::LOP_JUMPXEQKS => {
                let condition =
                    self.interpreter
                        .evaluate_xeqk_condition(&mut self.state, self.func, inst_op);
                let negated = self
                    .func
                    .immediates
                    .get(get_op(1).index as usize)
                    .is_some_and(|imm| imm.value.as_bool());
                self.conditional_targets(inst_op, get_op(2), condition, !negated)
            }
            LuauOpcode::LOP_FORNPREP
            | LuauOpcode::LOP_FORNLOOP
            | LuauOpcode::LOP_FORGPREP
            | LuauOpcode::LOP_FORGPREP_NEXT
            | LuauOpcode::LOP_FORGPREP_INEXT => {
                self.conditional_targets(inst_op, get_op(3), ConditionState::Unknown, true)
            }
            LuauOpcode::LOP_FORGLOOP => {
                self.conditional_targets(inst_op, get_op(5), ConditionState::Unknown, true)
            }
            LuauOpcode::LOP_CMPPROTO => {
                self.conditional_targets(inst_op, get_op(2), ConditionState::Unknown, true)
            }
            _ => Vec::new(),
        }
    }
}
