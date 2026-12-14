use crate::records::bytecode_graph_parser::BytecodeGraphParser;
use crate::type_aliases::instruction::Instruction;
use alloc::vec;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::functions::get_jump_target::get_jump_target;
use nux_luau_common::functions::get_op_length::get_op_length;
use nux_luau_common::functions::is_fallthrough::is_fallthrough;
use nux_luau_common::functions::is_fast_call::is_fast_call;
use nux_luau_common::functions::is_jump_d::isJumpD;
use nux_luau_common::functions::is_loop_jump::is_loop_jump;
use nux_luau_common::functions::is_skip_c::isSkipC;
use nux_luau_common::macros::luau_insn_b::LUAU_INSN_B;
use nux_luau_common::macros::luau_insn_c::LUAU_INSN_C;
use nux_luau_common::macros::luau_insn_e::LUAU_INSN_E;
use nux_luau_common::macros::luau_insn_op::LUAU_INSN_OP;

#[inline]
pub(crate) fn decode_opcode(insn: Instruction) -> Option<LuauOpcode> {
    let op = LuauOpcode::from_u8((LUAU_INSN_OP(insn) & 0xff) as u8)?;
    (op != LuauOpcode::LOP__COUNT).then_some(op)
}

#[inline]
pub(crate) fn is_trampoline_branch_op(op: LuauOpcode) -> bool {
    matches!(
        op,
        LuauOpcode::LOP_JUMPXEQKNIL
            | LuauOpcode::LOP_JUMPXEQKB
            | LuauOpcode::LOP_JUMPXEQKN
            | LuauOpcode::LOP_JUMPXEQKS
            | LuauOpcode::LOP_JUMPIF
            | LuauOpcode::LOP_JUMPIFNOT
            | LuauOpcode::LOP_JUMPIFEQ
            | LuauOpcode::LOP_JUMPIFLE
            | LuauOpcode::LOP_JUMPIFLT
            | LuauOpcode::LOP_JUMPIFNOTEQ
            | LuauOpcode::LOP_JUMPIFNOTLE
            | LuauOpcode::LOP_JUMPIFNOTLT
            | LuauOpcode::LOP_FORNPREP
            | LuauOpcode::LOP_FORNLOOP
    )
}

pub(crate) fn is_jump_trampoline_at(pc: usize, code: &[Instruction]) -> bool {
    let Some(&insn0) = code.get(pc) else {
        return false;
    };
    if decode_opcode(insn0) != Some(LuauOpcode::LOP_JUMP) {
        return false;
    }
    let Some(pc1) = pc.checked_add(1) else {
        return false;
    };
    let Some(&insn1) = code.get(pc1) else {
        return false;
    };
    if decode_opcode(insn1) != Some(LuauOpcode::LOP_JUMPX) {
        return false;
    }
    let Some(pc2) = pc.checked_add(2) else {
        return false;
    };
    let Some(&insn2) = code.get(pc2) else {
        return false;
    };
    let Ok(pc0_u32) = u32::try_from(pc) else {
        return false;
    };
    if usize::try_from(get_jump_target(insn0, pc0_u32)).ok() != Some(pc2) {
        return false;
    }
    let Ok(pc2_u32) = u32::try_from(pc2) else {
        return false;
    };
    usize::try_from(get_jump_target(insn2, pc2_u32)).ok() == Some(pc1)
}

/// Validates a raw Luau instruction stream before CFG/SSA graph reconstruction.
///
/// Rejects unknown opcode bytes, truncated multi-word instructions, out-of-bounds
/// or mid-instruction jump targets, malformed trampolines, `LOP_FORGPREP*` targets
/// that are not `LOP_FORGLOOP`, and invalid `LOP_CONCAT` register ranges so callers
/// can safely return `None` on corrupt input.
pub(crate) fn validate_instructions(code: &[Instruction]) -> Option<()> {
    let _ = i32::try_from(code.len()).ok()?;

    let mut valid_pc = vec![false; code.len()];
    let mut pc = 0usize;
    while pc < code.len() {
        let insn = *code.get(pc)?;
        let op = decode_opcode(insn)?;
        let op_len = usize::try_from(get_op_length(op)).ok()?;
        if op_len == 0 {
            return None;
        }
        let next_pc = pc.checked_add(op_len)?;
        if next_pc > code.len() {
            return None;
        }
        *valid_pc.get_mut(pc)? = true;
        pc = next_pc;
    }

    let check_target = |target: i32| -> Option<usize> {
        let target_usize = usize::try_from(target).ok()?;
        if !valid_pc.get(target_usize).copied().unwrap_or(false) {
            return None;
        }
        Some(target_usize)
    };

    pc = 0;
    while pc < code.len() {
        let insn = *code.get(pc)?;
        let op = decode_opcode(insn)?;
        let op_len = usize::try_from(get_op_length(op)).ok()?;
        let pc_u32 = u32::try_from(pc).ok()?;

        if op == LuauOpcode::LOP_JUMP && is_jump_trampoline_at(pc, code) {
            check_target(get_jump_target(insn, pc_u32))?;
            let pc1 = pc.checked_add(1)?;
            let pc2 = pc.checked_add(2)?;
            let insn1 = *code.get(pc1)?;
            let insn2 = *code.get(pc2)?;
            let next_op = decode_opcode(insn2)?;
            if !is_trampoline_branch_op(next_op) {
                return None;
            }
            let long_offset = LUAU_INSN_E(insn1);
            let long_target = i32::try_from(pc2).ok()?.checked_add(long_offset)?;
            check_target(long_target)?;
            let next_op_len = usize::try_from(get_op_length(next_op)).ok()?;
            pc = pc2.checked_add(next_op_len)?;
            continue;
        }

        if isJumpD(op)
            || op == LuauOpcode::LOP_JUMPX
            || is_fast_call(op)
            || (isSkipC(op) && LUAU_INSN_C(insn) != 0)
        {
            let target = get_jump_target(insn, pc_u32);
            let target_usize = check_target(target)?;
            let target_insn = *code.get(target_usize)?;
            if decode_opcode(target_insn)? == LuauOpcode::LOP_JUMPX {
                let target2 = get_jump_target(target_insn, u32::try_from(target_usize).ok()?);
                let target2_usize = check_target(target2)?;
                let target2_insn = *code.get(target2_usize)?;
                if decode_opcode(target2_insn)? == LuauOpcode::LOP_JUMPX {
                    let target3 = get_jump_target(target2_insn, u32::try_from(target2_usize).ok()?);
                    let target3_usize = check_target(target3)?;
                    let target3_insn = *code.get(target3_usize)?;
                    decode_opcode(target3_insn)?;
                }
            }
            if matches!(
                op,
                LuauOpcode::LOP_FORGPREP
                    | LuauOpcode::LOP_FORGPREP_NEXT
                    | LuauOpcode::LOP_FORGPREP_INEXT
            ) {
                let loop_insn = *code.get(target_usize)?;
                if decode_opcode(loop_insn)? != LuauOpcode::LOP_FORGLOOP {
                    return None;
                }
                if target_usize.checked_add(1)? >= code.len() {
                    return None;
                }
            }
        }

        if op == LuauOpcode::LOP_CONCAT && LUAU_INSN_B(insn) > LUAU_INSN_C(insn) {
            return None;
        }

        if matches!(
            op,
            LuauOpcode::LOP_NEWCLASS | LuauOpcode::LOP_NEWCLASSMEMBER
        ) && !nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get()
        {
            return None;
        }

        pc = pc.checked_add(op_len)?;
    }

    Some(())
}

impl<'a> BytecodeGraphParser<'a> {
    pub fn rebuild_blocks(&mut self, code: &[Instruction]) -> Option<usize> {
        let codesize = u32::try_from(code.len()).ok()?;
        let entry_block = self.make_block(0);
        self.func.entry_block = entry_block;
        let exit_block = self.make_block(0xFFFFFFFFu32);
        self.func.exit_block = exit_block;
        let mut i: u32 = 0;
        let mut current_block = entry_block;
        let mut instruction_count: usize = 0;

        while i < codesize {
            let insn = *code.get(i as usize)?;
            let op = decode_opcode(insn)?;
            let target = get_jump_target(insn, i);
            if target >= 0 {
                let target_usize = usize::try_from(target).ok()?;
                let target_insn = *code.get(target_usize)?;
                let target_op = decode_opcode(target_insn)?;
                if target_op == LuauOpcode::LOP_JUMPX {
                    let target2 = get_jump_target(target_insn, u32::try_from(target_usize).ok()?);
                    if target2 >= 0 {
                        let target2_usize = usize::try_from(target2).ok()?;
                        let target2_insn = *code.get(target2_usize)?;
                        let target2_op = decode_opcode(target2_insn)?;
                        if target2_op == LuauOpcode::LOP_JUMPX {
                            // Double jumpx is not expected, but handle it anyway
                            let target3 =
                                get_jump_target(target2_insn, u32::try_from(target2_usize).ok()?);
                            if target3 >= 0 {
                                let target3_usize = usize::try_from(target3).ok()?;
                                let target3_insn = *code.get(target3_usize)?;
                                let _target3_op = decode_opcode(target3_insn)?;
                            }
                        }
                    }
                }
            }

            let is_trampoline_jumpx = op == LuauOpcode::LOP_JUMPX
                && i.checked_sub(1)
                    .is_some_and(|prev| self.is_jump_trampoline(prev as usize, code));
            let needs_block = target >= 0
                && !is_fast_call(op)
                && !is_trampoline_jumpx
                && !self.is_jump_trampoline(i as usize, code);
            if needs_block {
                let target_u32 = u32::try_from(target).ok()?;
                if !self.block_by_pc.contains_key(&target_u32) {
                    let new_block_op = self.make_block(target_u32);
                    if target_u32 < i {
                        // We are jumping back.
                        // The new block was created in the middle of the existing one.
                        // We need to maintain predecessor/successor relations.
                        let mut block_start_pc = target_u32.checked_sub(1)?;
                        while !self.block_by_pc.contains_key(&block_start_pc) && block_start_pc != 0
                        {
                            block_start_pc = block_start_pc.checked_sub(1)?;
                        }
                        let prev_block_op = *self.block_by_pc.get(&block_start_pc)?;
                        // Steal successors of the previous block.
                        let successors = self
                            .func
                            .blocks
                            .get(prev_block_op.index as usize)?
                            .successors
                            .clone();
                        self.func
                            .blocks
                            .get_mut(new_block_op.index as usize)?
                            .successors = successors.clone();
                        // Now it should only fallthrough to the new block.
                        self.func
                            .blocks
                            .get_mut(prev_block_op.index as usize)?
                            .successors
                            .clear();
                        self.add_successor(
                            prev_block_op,
                            new_block_op,
                            crate::enums::bc_block_edge_kind::BcBlockEdgeKind::Fallthrough,
                        );
                        // Update all successors to have the new block as a predecessor instead of the old one.
                        for edge in &successors {
                            let target_block = self.func.block_op(edge.target);
                            for back_edge in target_block.predecessors.iter_mut() {
                                if back_edge.target == prev_block_op {
                                    back_edge.target = new_block_op;
                                }
                            }
                        }
                    }
                }
                let edge_kind = if is_loop_jump(op) {
                    crate::enums::bc_block_edge_kind::BcBlockEdgeKind::Loop
                } else {
                    crate::enums::bc_block_edge_kind::BcBlockEdgeKind::Branch
                };
                let target_block = *self.block_by_pc.get(&target_u32)?;
                self.add_successor(current_block, target_block, edge_kind);
            }
            if op == LuauOpcode::LOP_RETURN {
                self.add_successor(
                    current_block,
                    exit_block,
                    crate::enums::bc_block_edge_kind::BcBlockEdgeKind::Fallthrough,
                );
            }
            let op_len = u32::try_from(get_op_length(op)).ok()?;
            i = i.checked_add(op_len)?;
            if (needs_block || (op == LuauOpcode::LOP_RETURN && i < codesize))
                && !self.block_by_pc.contains_key(&i)
            {
                self.make_block(i);
            }

            if let Some(&next_block) = self.block_by_pc.get(&i) {
                if is_fallthrough(op) {
                    self.add_successor(
                        current_block,
                        next_block,
                        crate::enums::bc_block_edge_kind::BcBlockEdgeKind::Fallthrough,
                    );
                }
                current_block = next_block;
            }
            instruction_count = instruction_count.checked_add(1)?;
        }
        Some(instruction_count)
    }
}
