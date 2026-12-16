use crate::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::functions::get_op_length::getOpLength;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;
use nux_luau_common::macros::luau_insn_d::LUAU_INSN_D;
use nux_luau_common::macros::luau_insn_e::LUAU_INSN_E;
use nux_luau_common::macros::luau_insn_op::LUAU_INSN_OP;

impl BytecodeBuilder<'_> {
    pub fn expand_jumps(&mut self) -> Vec<u32> {
        if !self.has_long_jumps {
            return Vec::new();
        }

        // we have some jump instructions that couldn't be patched which means their offset didn't fit into 16 bits
        // our strategy for replacing instructions is as follows: instead of
        //   OP jumpoffset
        // we will synthesize a jump trampoline before our instruction (note that jump offsets are relative to next instruction):
        //   JUMP +1
        //   JUMPX jumpoffset
        //   OP -2
        // the idea is that during forward execution, we will jump over JUMPX into OP; if OP decides to jump, it will jump to JUMPX
        // JUMPX can carry a 24-bit jump offset

        // jump trampolines expand the code size, which can increase existing jump distances.
        // because of this, we may need to expand jumps that previously fit into 16-bit just fine.
        // the worst-case expansion is 3x, so to be conservative we will repatch all jumps that have an offset >= 32767/3
        const K_MAX_JUMP_DISTANCE_CONSERVATIVE: i32 = 32767 / 3;

        // we will need to process jumps in order
        self.jumps.sort_by(|lhs, rhs| lhs.source.cmp(&rhs.source));

        // first, let's add jump thunks for every jump with a distance that's too big
        // we will create new instruction buffers, with remap table keeping track of the moves: remap[oldpc] = newpc
        let mut remap: Vec<u32> = vec![0; self.insns.len()];

        let mut newinsns: Vec<u32> = Vec::with_capacity(self.insns.len());
        let mut newlines: Vec<i32> = Vec::with_capacity(self.insns.len());

        LUAU_ASSERT!(self.insns.len() == self.lines.len());

        let mut current_jump: usize = 0;
        let mut pending_trampolines: usize = 0;
        let mut standalone_jumpx: Vec<(usize, usize)> = Vec::new();

        let mut i: usize = 0;
        while let Some(&insn) = self.insns.get(i) {
            let op = LUAU_INSN_OP(insn) as u8;
            LUAU_ASSERT!(op < LuauOpcode::LOP__COUNT as u8);

            if op == LuauOpcode::LOP_JUMPX as u8 {
                let target = i32::try_from(i)
                    .ok()
                    .and_then(|pc| pc.checked_add(1)?.checked_add(LUAU_INSN_E(insn)))
                    .and_then(|t| usize::try_from(t).ok());
                match target {
                    Some(target) => standalone_jumpx.push((i, target)),
                    None => self.jump_overflow = true,
                }
            }

            if let Some(jump) = self.jumps.get(current_jump) {
                if jump.source == i as u32 {
                    let offset = (jump.target as i32)
                        .wrapping_sub(jump.source as i32)
                        .wrapping_sub(1);

                    if offset.saturating_abs() > K_MAX_JUMP_DISTANCE_CONSERVATIVE {
                        // insert jump trampoline as described above; we keep JUMPX offset uninitialized in this pass
                        newinsns.push(LuauOpcode::LOP_JUMP as u32 | (1 << 16));
                        newinsns.push(LuauOpcode::LOP_JUMPX as u32);

                        let line = self.lines.get(i).copied().unwrap_or(0);
                        newlines.push(line);
                        newlines.push(line);

                        pending_trampolines = pending_trampolines.saturating_add(1);
                    }

                    current_jump = current_jump.saturating_add(1);
                }
            }

            let oplen = usize::try_from(getOpLength(LuauOpcode::from(op)))
                .unwrap_or(1)
                .max(1);

            // copy instruction and line info to the new stream
            for _ in 0..oplen {
                let Some(&word) = self.insns.get(i) else {
                    break;
                };
                if let Some(slot) = remap.get_mut(i) {
                    *slot = newinsns.len() as u32;
                }

                newinsns.push(word);
                newlines.push(self.lines.get(i).copied().unwrap_or(0));

                i = i.saturating_add(1);
            }
        }

        LUAU_ASSERT!(current_jump == self.jumps.len());
        LUAU_ASSERT!(pending_trampolines > 0);

        // now we need to recompute offsets for jump instructions - we could not do this in the first pass because the offsets are between *target*
        // instructions
        for jump in &mut self.jumps {
            let offset = (jump.target as i32)
                .wrapping_sub(jump.source as i32)
                .wrapping_sub(1);
            let Some(&remapped_target) = remap.get(jump.target as usize) else {
                self.jump_overflow = true;
                continue;
            };
            let Some(&remapped_source) = remap.get(jump.source as usize) else {
                self.jump_overflow = true;
                continue;
            };
            let newoffset = (remapped_target as i32)
                .wrapping_sub(remapped_source as i32)
                .wrapping_sub(1);

            if offset.saturating_abs() > K_MAX_JUMP_DISTANCE_CONSERVATIVE {
                // fix up jump trampoline
                let Some(trampoline_pos) = (remapped_source as usize).checked_sub(1) else {
                    self.jump_overflow = true;
                    continue;
                };
                let op_pos = remapped_source as usize;

                if let Some(insnt) = newinsns.get_mut(trampoline_pos) {
                    LUAU_ASSERT!(LUAU_INSN_OP(*insnt) == LuauOpcode::LOP_JUMPX as u32);

                    // patch JUMPX to JUMPX to target location; note that newoffset is the offset of the jump *relative to OP*, so we need to add 1 to make it
                    // relative to JUMPX
                    *insnt &= 0xff;
                    *insnt |= (newoffset.wrapping_add(1) as u32) << 8;
                }

                if let Some(insnj) = newinsns.get_mut(op_pos) {
                    // patch OP to OP -2
                    *insnj &= 0xffff;
                    *insnj |= ((-2i16) as u32) << 16;
                }

                pending_trampolines = pending_trampolines.saturating_sub(1);
            } else if let Some(insn) = newinsns.get_mut(remapped_source as usize) {
                // make sure jump instruction had the correct offset before we started
                LUAU_ASSERT!(LUAU_INSN_D(*insn) == offset);

                // patch instruction with the new offset
                LUAU_ASSERT!(i32::from(newoffset as i16) == newoffset);

                *insn &= 0xffff;
                *insn |= (newoffset as u32) << 16;
            }
        }

        LUAU_ASSERT!(pending_trampolines == 0);

        for (old_pc, old_target) in standalone_jumpx {
            let Some(&new_pc_u32) = remap.get(old_pc) else {
                self.jump_overflow = true;
                continue;
            };
            let Some(&new_target_u32) = remap.get(old_target) else {
                self.jump_overflow = true;
                continue;
            };
            let encoded = i32::try_from(new_pc_u32)
                .ok()
                .zip(i32::try_from(new_target_u32).ok())
                .and_then(|(new_pc_i32, new_target_i32)| {
                    new_target_i32
                        .checked_sub(new_pc_i32)
                        .and_then(|diff| diff.checked_sub(1))
                })
                .and_then(BytecodeBuilder::encode_jumpx_offset);
            match (encoded, newinsns.get_mut(new_pc_u32 as usize)) {
                (Some(encoded), Some(insn)) => {
                    *insn = (*insn & 0xff) | encoded;
                }
                _ => {
                    self.jump_overflow = true;
                }
            }
        }

        // this was hard, but we're done.
        core::mem::swap(&mut self.insns, &mut newinsns);
        core::mem::swap(&mut self.lines, &mut newlines);

        for debug_local in &mut self.debug_locals {
            // endpc is exclusive, to get the right remapping, we need to remap the location before the end
            if debug_local.startpc != debug_local.endpc {
                if let Some(&mapped) = debug_local
                    .endpc
                    .checked_sub(1)
                    .and_then(|idx| remap.get(idx as usize))
                {
                    debug_local.endpc = mapped.saturating_add(1);
                }
            } else if let Some(&mapped) = remap.get(debug_local.endpc as usize) {
                debug_local.endpc = mapped;
            }

            if let Some(&mapped) = remap.get(debug_local.startpc as usize) {
                debug_local.startpc = mapped;
            }
        }

        for typed_local in &mut self.typed_locals {
            // endpc is exclusive, to get the right remapping, we need to remap the location before the end
            if typed_local.startpc != typed_local.endpc {
                if let Some(&mapped) = typed_local
                    .endpc
                    .checked_sub(1)
                    .and_then(|idx| remap.get(idx as usize))
                {
                    typed_local.endpc = mapped.saturating_add(1);
                }
            } else if let Some(&mapped) = remap.get(typed_local.endpc as usize) {
                typed_local.endpc = mapped;
            }

            if let Some(&mapped) = remap.get(typed_local.startpc as usize) {
                typed_local.startpc = mapped;
            }
        }

        remap
    }
}
