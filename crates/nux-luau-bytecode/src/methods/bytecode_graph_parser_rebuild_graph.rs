use crate::enums::bc_op_kind::BcOpKind;
use crate::methods::bytecode_graph_parser_rebuild_blocks::{
    decode_opcode, is_jump_trampoline_at, resolve_forgloop_pc, validate_instructions,
};
use crate::records::bc_op::BcOp;
use crate::records::bytecode_graph_parser::BytecodeGraphParser;
use crate::type_aliases::instruction::Instruction;
use alloc::vec::Vec;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::functions::get_jump_target::get_jump_target;
use nux_luau_common::functions::get_op_length::get_op_length;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;
use nux_luau_common::macros::luau_insn_a::LUAU_INSN_A;
use nux_luau_common::macros::luau_insn_aux_kv_16::LUAU_INSN_AUX_KV16;
use nux_luau_common::macros::luau_insn_aux_slot::LUAU_INSN_AUX_SLOT;
use nux_luau_common::macros::luau_insn_b::LUAU_INSN_B;
use nux_luau_common::macros::luau_insn_c::LUAU_INSN_C;
use nux_luau_common::macros::luau_insn_d::LUAU_INSN_D;
use nux_luau_common::macros::luau_insn_e::LUAU_INSN_E;
impl<'a> BytecodeGraphParser<'a> {
    pub fn rebuild_graph(
        &mut self,
        code: &[Instruction],
        lines: &[u32],
        pcs: &mut Vec<u32>,
    ) -> bool {
        if validate_instructions(code).is_none() {
            return false;
        }
        let Ok(codesize) = u32::try_from(code.len()) else {
            return false;
        };
        let Some(instructions_count) = self.rebuild_blocks_validated(code) else {
            return false;
        };
        // Preserving compiler-generated jump trampolines (JUMP +1; JUMPX E; <branch> -2) as
        // explicit blocks adds two interior blocks per trampoline; discount those recognized
        // trampoline blocks from the logical block budget while retaining a hard cap on total
        // physical blocks.
        let mut trampoline_extra_blocks: usize = 0;
        let mut scan_pc: usize = 0;
        while scan_pc < code.len() {
            let Some(&scan_insn) = code.get(scan_pc) else {
                return false;
            };
            let Some(scan_op) = decode_opcode(scan_insn) else {
                return false;
            };
            let Ok(scan_len) = usize::try_from(get_op_length(scan_op)) else {
                return false;
            };
            if scan_op == LuauOpcode::LOP_JUMP && is_jump_trampoline_at(scan_pc, code) {
                if let (Some(pc1), Some(pc2)) = (scan_pc.checked_add(1), scan_pc.checked_add(2)) {
                    if let (Ok(pc1_u32), Ok(pc2_u32)) = (u32::try_from(pc1), u32::try_from(pc2)) {
                        if self.block_by_pc.contains_key(&pc1_u32) {
                            trampoline_extra_blocks = trampoline_extra_blocks.saturating_add(1);
                        }
                        if self.block_by_pc.contains_key(&pc2_u32) {
                            trampoline_extra_blocks = trampoline_extra_blocks.saturating_add(1);
                        }
                    }
                    if let Some(op2_len) = code
                        .get(pc2)
                        .and_then(|&insn2| decode_opcode(insn2))
                        .and_then(|op2| usize::try_from(get_op_length(op2)).ok())
                    {
                        let Some(after_trampoline) = pc2.checked_add(op2_len) else {
                            return false;
                        };
                        scan_pc = after_trampoline;
                        continue;
                    }
                }
            }
            let Some(next_scan_pc) = scan_pc.checked_add(scan_len) else {
                return false;
            };
            scan_pc = next_scan_pc;
        }
        let logical_blocks = self
            .block_by_pc
            .size()
            .saturating_sub(trampoline_extra_blocks);
        if logical_blocks > Self::K_MAX_CFG_BLOCKS as usize
            || self.block_by_pc.size() > (Self::K_MAX_CFG_BLOCKS as usize).saturating_mul(3)
        {
            return false;
        }

        self.producers
            .resize(self.func.blocks.len(), Default::default());
        pcs.resize(codesize as usize, 0);

        self.current_block = self.func.entry_block;

        for i in 0..self.func.numparams {
            self.add_producer(i, BcOp::bc_op_bc_op_kind_u32(BcOpKind::VmReg, i as u32));
        }

        for (block_index, block) in self.func.blocks.iter().enumerate() {
            if let Some(prod) = self.producers.get_mut(block_index) {
                prod.unsealed_preds = block.predecessors.len() as u32;
            }
        }
        for block_index in 0..self.func.blocks.len() {
            if self
                .producers
                .get(block_index)
                .is_some_and(|prod| prod.unsealed_preds == 0)
            {
                self.seal_block(BcOp::bc_op_bc_op_kind_u32(
                    BcOpKind::Block,
                    block_index as u32,
                ));
            }
        }

        // Create instructions.
        self.current_block = self.func.entry_block;
        self.func.instructions.reserve(instructions_count);

        let mut i: u32 = 0;
        while i < codesize {
            let Some(&insn) = code.get(i as usize) else {
                return false;
            };
            let Some(op) = decode_opcode(insn) else {
                return false;
            };
            let Ok(op_length) = u32::try_from(get_op_length(op)) else {
                return false;
            };
            let aux = if op_length > 1 {
                let Some(next_idx) = (i as usize).checked_add(1) else {
                    return false;
                };
                match code.get(next_idx) {
                    Some(&word) => word,
                    None => return false,
                }
            } else {
                0
            };
            let node_op = self.func.add_inst();
            if let Some(block) = self.func.block_op(self.current_block) {
                block.append_instruction(node_op);
            }
            let node = node_op;
            if let Some(inst) = self.func.inst_op(node_op) {
                inst.block = self.current_block;
                if let Some(&line) = lines.get(i as usize) {
                    inst.line = line;
                }
                inst.op = op;
            }

            if let Some(pc_slot) = pcs.get_mut(i as usize) {
                *pc_slot = node_op.index;
            }

            let parse_jump = |parser: &mut BytecodeGraphParser,
                              op: LuauOpcode,
                              jump_target: i32,
                              insn: u32,
                              aux: u32,
                              node_op: BcOp| {
                let node = node_op;
                if let Some(inst) = parser.func.inst_op(node_op) {
                    inst.op = op;
                }
                match op {
                    LuauOpcode::LOP_JUMPXEQKNIL => {
                        parser.add_vm_reg_input(node, LUAU_INSN_A(insn) as u8);
                        parser.add_imm_input_bc_inst_bool(node, (aux >> 31) != 0);
                        parser.add_jump_input(node, jump_target);
                    }
                    LuauOpcode::LOP_JUMPXEQKB => {
                        parser.add_vm_reg_input(node, LUAU_INSN_A(insn) as u8);
                        parser.add_imm_input_bc_inst_bool(node, (aux >> 31) != 0);
                        parser.add_jump_input(node, jump_target);
                        parser.add_imm_input_bc_inst_bool(node, (aux & 0x1) != 0);
                    }
                    LuauOpcode::LOP_JUMPXEQKN | LuauOpcode::LOP_JUMPXEQKS => {
                        parser.add_vm_reg_input(node, LUAU_INSN_A(insn) as u8);
                        parser.add_imm_input_bc_inst_bool(node, (aux >> 31) != 0);
                        parser.add_jump_input(node, jump_target);
                        parser.add_vm_const_input(node, aux & 0xFFFFFF);
                    }
                    LuauOpcode::LOP_JUMPIF | LuauOpcode::LOP_JUMPIFNOT => {
                        parser.add_vm_reg_input(node, LUAU_INSN_A(insn) as u8);
                        parser.add_jump_input(node, jump_target);
                    }
                    LuauOpcode::LOP_JUMPIFEQ
                    | LuauOpcode::LOP_JUMPIFLE
                    | LuauOpcode::LOP_JUMPIFLT
                    | LuauOpcode::LOP_JUMPIFNOTEQ
                    | LuauOpcode::LOP_JUMPIFNOTLE
                    | LuauOpcode::LOP_JUMPIFNOTLT => {
                        parser.add_vm_reg_input(node, LUAU_INSN_A(insn) as u8);
                        parser.add_vm_reg_input(node, aux as u8);
                        parser.add_jump_input(node, jump_target);
                    }
                    LuauOpcode::LOP_FORNPREP => {
                        // forg loop protocol: A, A+1, A+2 are used for iteration protocol; A+3, ... are loop variables
                        let reg_a = LUAU_INSN_A(insn) as u8;
                        parser.add_vm_reg_input(node, reg_a);
                        parser.add_vm_reg_input(node, reg_a.wrapping_add(1));
                        parser.add_vm_reg_input(node, reg_a.wrapping_add(2));
                        parser.add_jump_input(node, jump_target);
                        parser.func.regs.insert(node_op, reg_a);
                        let __proj1 = parser.func.add_proj(node_op, 0);
                        parser.add_producer(reg_a, __proj1);
                        let __proj2 = parser.func.add_proj(node_op, 1);
                        parser.add_producer(reg_a.wrapping_add(1), __proj2);
                        let __proj3 = parser.func.add_proj(node_op, 2);
                        parser.add_producer(reg_a.wrapping_add(2), __proj3);
                    }
                    LuauOpcode::LOP_FORNLOOP => {
                        let reg_a = LUAU_INSN_A(insn) as u8;
                        parser.add_vm_reg_input(node, reg_a);
                        parser.add_vm_reg_input(node, reg_a.wrapping_add(1));
                        parser.add_vm_reg_input(node, reg_a.wrapping_add(2));
                        parser.add_jump_input(node, jump_target);
                    }
                    _ => {
                        LUAU_ASSERT!(false);
                    }
                }
            };

            match op {
                LuauOpcode::LOP_NOP | LuauOpcode::LOP_BREAK | LuauOpcode::LOP_NATIVECALL => {}

                LuauOpcode::LOP_LOADNIL => {
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP_LOADB => {
                    self.add_imm_input_bc_inst_bool(node, LUAU_INSN_B(insn) != 0);
                    self.add_jump_input(node, get_jump_target(insn, i));
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP_LOADN => {
                    self.add_imm_input_bc_inst_i32(node, LUAU_INSN_D(insn));
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP_LOADK => {
                    self.add_vm_const_input(node, LUAU_INSN_D(insn) as u32);
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP_MOVE => {
                    self.add_vm_reg_input(node, LUAU_INSN_B(insn) as u8);
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP_GETGLOBAL => {
                    self.add_imm_input_bc_inst_i32(node, LUAU_INSN_C(insn) as i32);
                    self.add_vm_const_input(node, aux);
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP_SETGLOBAL => {
                    self.add_vm_reg_input(node, LUAU_INSN_A(insn) as u8);
                    self.add_imm_input_bc_inst_i32(node, LUAU_INSN_C(insn) as u8 as i32);
                    self.add_vm_const_input(node, aux);
                }

                LuauOpcode::LOP_GETUPVAL => {
                    self.add_upval_input(node, LUAU_INSN_B(insn));
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP_SETUPVAL => {
                    self.add_vm_reg_input(node, LUAU_INSN_A(insn) as u8);
                    self.add_upval_input(node, LUAU_INSN_B(insn));
                }

                LuauOpcode::LOP_CLOSEUPVALS => {
                    self.func.add_use_inst(
                        node,
                        BcOp::bc_op_bc_op_kind_u32(BcOpKind::VmReg, LUAU_INSN_A(insn)),
                    );
                }

                LuauOpcode::LOP_GETIMPORT => {
                    self.add_vm_const_input(node, LUAU_INSN_D(insn) as u32);
                    let components_count = (aux >> 30) as i32;
                    self.add_imm_input_bc_inst_i32(node, components_count);
                    for component in 0..components_count {
                        let shift = 20i32.saturating_sub(10i32.saturating_mul(component));
                        let comp = aux.checked_shr(shift as u32).unwrap_or(0) & 0x3ff;
                        self.add_vm_const_input(node, comp);
                    }
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP_GETTABLE => {
                    self.add_vm_reg_input(node, LUAU_INSN_B(insn) as u8);
                    self.add_vm_reg_input(node, LUAU_INSN_C(insn) as u8);
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP_SETTABLE => {
                    self.add_vm_reg_input(node, LUAU_INSN_A(insn) as u8);
                    self.add_vm_reg_input(node, LUAU_INSN_B(insn) as u8);
                    self.add_vm_reg_input(node, LUAU_INSN_C(insn) as u8);
                }

                LuauOpcode::LOP_GETUDATAKS | LuauOpcode::LOP_GETTABLEKS => {
                    self.add_vm_reg_input(node, LUAU_INSN_B(insn) as u8);
                    self.add_imm_input_bc_inst_i32(node, LUAU_INSN_C(insn) as i32);
                    if op == LuauOpcode::LOP_GETUDATAKS {
                        self.add_vm_const_input(node, LUAU_INSN_AUX_KV16(aux));
                        self.add_imm_input_bc_inst_i32(node, LUAU_INSN_AUX_SLOT!(aux) as i32);
                    } else {
                        self.add_vm_const_input(node, aux);
                    }
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP_SETUDATAKS | LuauOpcode::LOP_SETTABLEKS => {
                    self.add_vm_reg_input(node, LUAU_INSN_A(insn) as u8);
                    self.add_vm_reg_input(node, LUAU_INSN_B(insn) as u8);
                    self.add_imm_input_bc_inst_i32(node, LUAU_INSN_C(insn) as i32);
                    if op == LuauOpcode::LOP_SETUDATAKS {
                        self.add_vm_const_input(node, LUAU_INSN_AUX_KV16(aux));
                        self.add_imm_input_bc_inst_i32(node, LUAU_INSN_AUX_SLOT!(aux) as i32);
                    } else {
                        self.add_vm_const_input(node, aux);
                    }
                }

                LuauOpcode::LOP_GETTABLEN => {
                    self.add_vm_reg_input(node, LUAU_INSN_B(insn) as u8);
                    self.add_imm_input_bc_inst_i32(node, LUAU_INSN_C(insn).wrapping_add(1) as i32);
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP_SETTABLEN => {
                    self.add_vm_reg_input(node, LUAU_INSN_A(insn) as u8);
                    self.add_vm_reg_input(node, LUAU_INSN_B(insn) as u8);
                    self.add_imm_input_bc_inst_i32(node, LUAU_INSN_C(insn).wrapping_add(1) as i32);
                }

                LuauOpcode::LOP_NEWCLOSURE => {
                    self.add_proto_input(node, LUAU_INSN_D(insn) as u32);
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP_NAMECALLUDATA | LuauOpcode::LOP_NAMECALL => {
                    let reg_a = LUAU_INSN_A(insn) as u8;
                    self.add_vm_reg_input(node, LUAU_INSN_B(insn) as u8);
                    self.add_imm_input_bc_inst_i32(node, LUAU_INSN_C(insn) as i32);
                    if op == LuauOpcode::LOP_NAMECALLUDATA {
                        self.add_vm_const_input(node, LUAU_INSN_AUX_KV16(aux));
                        self.add_imm_input_bc_inst_i32(node, LUAU_INSN_AUX_SLOT!(aux) as i32);
                    } else {
                        self.add_vm_const_input(node, aux);
                    }
                    self.func.regs.insert(node_op, reg_a);
                    let __proj4 = self.func.add_proj(node_op, 0);
                    self.add_producer(reg_a, __proj4);
                    let __proj5 = self.func.add_proj(node_op, 1);
                    self.add_producer(reg_a.wrapping_add(1), __proj5);
                }

                LuauOpcode::LOP_CALL | LuauOpcode::LOP_CALLFB => {
                    let reg_a = LUAU_INSN_A(insn) as u8;
                    let nparams = (LUAU_INSN_B(insn) as i32).wrapping_sub(1);
                    let nresults = (LUAU_INSN_C(insn) as i32).wrapping_sub(1);
                    self.add_imm_input_bc_inst_i32(node, nparams);
                    self.add_imm_input_bc_inst_i32(node, nresults);
                    if op == LuauOpcode::LOP_CALLFB {
                        self.add_imm_input_bc_inst_i32(node, aux as i32);
                    }

                    // Call target.
                    self.add_vm_reg_input(node, reg_a);
                    // Fixed arguments.
                    let mut j = 1i32;
                    while j <= nparams {
                        self.add_vm_reg_input(node, reg_a.wrapping_add(j as u8));
                        j = j.saturating_add(1);
                    }

                    if nparams < 0 {
                        let producers_up_to_top = self
                            .find_producers_up_to_top(self.current_block, reg_a.wrapping_add(1));
                        for inp in producers_up_to_top {
                            self.func.add_use_inst(node, inp);
                        }
                    }

                    if let Some(block_producers) =
                        self.producers.get_mut(self.current_block.index as usize)
                    {
                        BytecodeGraphParser::apply_call(block_producers, node_op, reg_a, nresults);
                    }

                    self.func.regs.insert(node_op, reg_a);
                    let mut j = 0i32;
                    while j < nresults {
                        let __proj6 = self.func.add_proj(node_op, j as u32);
                        self.add_producer(reg_a.wrapping_add(j as u8), __proj6);
                        j = j.saturating_add(1);
                    }
                }

                LuauOpcode::LOP_RETURN => {
                    let reg_a = LUAU_INSN_A(insn) as u8;
                    let nresults = (LUAU_INSN_B(insn) as i32).wrapping_sub(1);
                    self.add_imm_input_bc_inst_i32(node, nresults);
                    let mut j = 0i32;
                    while j < nresults {
                        self.add_vm_reg_input(node, reg_a.wrapping_add(j as u8));
                        j = j.saturating_add(1);
                    }
                    if nresults < 0 {
                        let producers_up_to_top =
                            self.find_producers_up_to_top(self.current_block, reg_a);
                        for inp in producers_up_to_top {
                            self.func.add_use_inst(node, inp);
                        }
                    }
                    if nresults == 0 {
                        self.func.add_use_inst(
                            node,
                            BcOp::bc_op_bc_op_kind_u32(BcOpKind::VmReg, LUAU_INSN_A(insn)),
                        );
                    }
                }

                LuauOpcode::LOP_JUMP => {
                    // Keep jump trampolines (JUMP +1; JUMPX E; <branch> -2) intact so direct
                    // jumps into interior PCs and JUMPX interrupt checks are preserved identically.
                    self.add_jump_input(node, get_jump_target(insn, i));
                }

                LuauOpcode::LOP_JUMPBACK => {
                    // repeat .. until loops use it for back edge.
                    self.add_jump_input(node, get_jump_target(insn, i));
                }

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
                | LuauOpcode::LOP_FORNLOOP => {
                    parse_jump(self, op, get_jump_target(insn, i), insn, aux, node_op);
                }

                LuauOpcode::LOP_ADD
                | LuauOpcode::LOP_SUB
                | LuauOpcode::LOP_MUL
                | LuauOpcode::LOP_DIV
                | LuauOpcode::LOP_MOD
                | LuauOpcode::LOP_POW
                | LuauOpcode::LOP_AND
                | LuauOpcode::LOP_OR => {
                    self.add_vm_reg_input(node, LUAU_INSN_B(insn) as u8);
                    self.add_vm_reg_input(node, LUAU_INSN_C(insn) as u8);
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP_ADDK
                | LuauOpcode::LOP_SUBK
                | LuauOpcode::LOP_MULK
                | LuauOpcode::LOP_DIVK
                | LuauOpcode::LOP_MODK
                | LuauOpcode::LOP_POWK
                | LuauOpcode::LOP_ANDK
                | LuauOpcode::LOP_ORK => {
                    self.add_vm_reg_input(node, LUAU_INSN_B(insn) as u8);
                    self.add_vm_const_input(node, LUAU_INSN_C(insn));
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP_CONCAT => {
                    LUAU_ASSERT!(LUAU_INSN_B(insn) <= LUAU_INSN_C(insn));
                    for param in LUAU_INSN_B(insn)..=LUAU_INSN_C(insn) {
                        self.add_vm_reg_input(node, param as u8);
                    }
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP_NOT | LuauOpcode::LOP_MINUS | LuauOpcode::LOP_LENGTH => {
                    self.add_vm_reg_input(node, LUAU_INSN_B(insn) as u8);
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP_NEWTABLE => {
                    self.add_imm_input_bc_inst_i32(node, LUAU_INSN_B(insn) as i32);
                    self.add_imm_input_bc_inst_i32(node, aux as i32);
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP_DUPTABLE => {
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                    self.add_vm_const_input(node, LUAU_INSN_D(insn) as u32);
                }

                LuauOpcode::LOP_SETLIST => {
                    let count = (LUAU_INSN_C(insn) as i32).wrapping_sub(1);
                    let reg_b = LUAU_INSN_B(insn) as u8;
                    self.add_imm_input_bc_inst_i32(node, aux as i32);
                    self.add_imm_input_bc_inst_i32(node, count);
                    self.add_vm_reg_input(node, LUAU_INSN_A(insn) as u8);
                    let mut param = 0i32;
                    while param < count {
                        self.add_vm_reg_input(node, reg_b.wrapping_add(param as u8));
                        param = param.saturating_add(1);
                    }
                    if count < 0 {
                        let producers_up_to_top =
                            self.find_producers_up_to_top(self.current_block, reg_b);
                        for inp in producers_up_to_top {
                            self.func.add_use_inst(node, inp);
                        }
                    }
                }

                LuauOpcode::LOP_FORGPREP
                | LuauOpcode::LOP_FORGPREP_NEXT
                | LuauOpcode::LOP_FORGPREP_INEXT => {
                    let reg_a = LUAU_INSN_A(insn) as u8;
                    self.add_vm_reg_input(node, reg_a);
                    self.add_vm_reg_input(node, reg_a.wrapping_add(1));
                    self.add_vm_reg_input(node, reg_a.wrapping_add(2));
                    let loop_insn_pc = get_jump_target(insn, i);
                    self.add_jump_input(node, loop_insn_pc);
                    let Ok(target_pc_usize) = usize::try_from(loop_insn_pc) else {
                        return false;
                    };
                    let Some(loop_pc_usize) = resolve_forgloop_pc(code, target_pc_usize) else {
                        return false;
                    };
                    let Some(loop_aux_idx) = loop_pc_usize.checked_add(1) else {
                        return false;
                    };
                    let Some(&loop_aux) = code.get(loop_aux_idx) else {
                        return false;
                    };
                    let vars = (loop_aux & 0xFF) as i32;
                    self.func.regs.insert(node_op, reg_a);
                    let max_idx = core::cmp::max(vars, 2);
                    let mut idx = 0i32;
                    while idx <= max_idx {
                        let proj_off = 2u32.wrapping_add(idx as u32);
                        let __proj7 = self.func.add_proj(node_op, proj_off);
                        self.add_producer(reg_a.wrapping_add(proj_off as u8), __proj7);
                        idx = idx.saturating_add(1);
                    }
                }

                LuauOpcode::LOP_FORGLOOP => {
                    let reg_a = LUAU_INSN_A(insn) as u8;
                    self.add_vm_reg_input(node, reg_a);
                    self.add_vm_reg_input(node, reg_a.wrapping_add(1));
                    self.add_vm_reg_input(node, reg_a.wrapping_add(2));
                    self.add_imm_input_bc_inst_bool(node, (aux >> 31) != 0);
                    let vars = (aux & 0xFF) as i32;
                    self.add_imm_input_bc_inst_i32(node, vars);
                    self.add_jump_input(node, get_jump_target(insn, i));
                }

                LuauOpcode::LOP_FASTCALL => {
                    // Note that FASTCALL will read the actual call arguments, such as argument/result registers and counts, from the CALL instruction
                    self.add_imm_input_bc_inst_i32(node, LUAU_INSN_A(insn) as i32);
                    // turn it in BcOp to CALL BcInst&.
                    self.add_imm_input_bc_inst_i32(node, LUAU_INSN_C(insn) as i32);
                }

                LuauOpcode::LOP_FASTCALL1 => {
                    self.add_imm_input_bc_inst_i32(node, LUAU_INSN_A(insn) as i32);
                    self.add_vm_reg_input(node, LUAU_INSN_B(insn) as u8);
                    // turn it in BcOp to CALL BcInst&.
                    self.add_imm_input_bc_inst_i32(node, LUAU_INSN_C(insn) as i32);
                }

                LuauOpcode::LOP_FASTCALL2 => {
                    self.add_imm_input_bc_inst_i32(node, LUAU_INSN_A(insn) as i32);
                    self.add_vm_reg_input(node, LUAU_INSN_B(insn) as u8);
                    self.add_vm_reg_input(node, (aux & 0xFF) as u8);
                    // turn it in BcOp to CALL BcInst&.
                    self.add_imm_input_bc_inst_i32(node, LUAU_INSN_C(insn) as i32);
                }

                LuauOpcode::LOP_FASTCALL2K => {
                    self.add_imm_input_bc_inst_i32(node, LUAU_INSN_A(insn) as i32);
                    self.add_vm_reg_input(node, LUAU_INSN_B(insn) as u8);
                    self.add_vm_const_input(node, aux);
                    // turn it in BcOp to CALL BcInst&.
                    self.add_imm_input_bc_inst_i32(node, LUAU_INSN_C(insn) as i32);
                }

                LuauOpcode::LOP_FASTCALL3 => {
                    self.add_imm_input_bc_inst_i32(node, LUAU_INSN_A(insn) as i32);
                    self.add_vm_reg_input(node, LUAU_INSN_B(insn) as u8);
                    self.add_vm_reg_input(node, (aux & 0xFF) as u8);
                    self.add_vm_reg_input(node, ((aux >> 8) & 0xFF) as u8);
                    // turn it in BcOp to CALL BcInst&.
                    self.add_imm_input_bc_inst_i32(node, LUAU_INSN_C(insn) as i32);
                }

                LuauOpcode::LOP_GETVARARGS => {
                    let reg_a = LUAU_INSN_A(insn) as u8;
                    self.func.add_use_inst(
                        node,
                        BcOp::bc_op_bc_op_kind_u32(BcOpKind::VmReg, LUAU_INSN_A(insn)),
                    );
                    let count = (LUAU_INSN_B(insn) as i32).wrapping_sub(1);
                    self.add_imm_input_bc_inst_i32(node, count);
                    self.func.regs.insert(node_op, reg_a);
                    if count < 0 {
                        if let Some(block_producers) =
                            self.producers.get_mut(self.current_block.index as usize)
                        {
                            block_producers.multiReturn = node_op;
                            block_producers.multiReturnStart = reg_a;
                            block_producers.invalidAfter = 255;
                        }
                    } else {
                        let mut j = 0i32;
                        while j < count {
                            let __proj8 = self.func.add_proj(node_op, j as u32);
                            self.add_producer(reg_a.wrapping_add(j as u8), __proj8);
                            j = j.saturating_add(1);
                        }
                    }
                }

                LuauOpcode::LOP_DUPCLOSURE => {
                    self.add_vm_const_input(node, LUAU_INSN_D(insn) as u32);
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP_PREPVARARGS => {
                    self.add_imm_input_bc_inst_i32(node, LUAU_INSN_A(insn) as i32);
                }

                LuauOpcode::LOP_LOADKX => {
                    self.add_vm_const_input(node, aux);
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP_JUMPX => {
                    self.add_jump_input(node, get_jump_target(insn, i));
                }

                LuauOpcode::LOP_COVERAGE => {
                    self.add_imm_input_bc_inst_i32(node, LUAU_INSN_E(insn));
                }

                LuauOpcode::LOP_CAPTURE => {
                    let capture_type = LUAU_INSN_A(insn);
                    self.add_imm_input_bc_inst_i32(node, capture_type as i32);
                    if capture_type
                        == nux_luau_common::enums::luau_capture_type::LuauCaptureType::LCT_VAL
                            as u32
                        || capture_type
                            == nux_luau_common::enums::luau_capture_type::LuauCaptureType::LCT_REF
                                as u32
                    {
                        self.add_vm_reg_input(node, LUAU_INSN_B(insn) as u8);
                    } else {
                        self.add_upval_input(node, LUAU_INSN_B(insn));
                    }
                    self.add_imm_input_bc_inst_i32(node, LUAU_INSN_C(insn) as i32);
                }

                LuauOpcode::LOP_SUBRK | LuauOpcode::LOP_DIVRK => {
                    self.add_vm_const_input(node, LUAU_INSN_B(insn));
                    self.add_vm_reg_input(node, LUAU_INSN_C(insn) as u8);
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP_IDIV => {
                    self.add_vm_reg_input(node, LUAU_INSN_B(insn) as u8);
                    self.add_vm_reg_input(node, LUAU_INSN_C(insn) as u8);
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP_IDIVK => {
                    self.add_vm_reg_input(node, LUAU_INSN_B(insn) as u8);
                    self.add_vm_const_input(node, LUAU_INSN_C(insn));
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP_CMPPROTO => {
                    self.add_vm_reg_input(node, LUAU_INSN_A(insn) as u8);
                    self.add_imm_input_bc_inst_i32(node, aux as i32);
                    self.add_jump_input(node, get_jump_target(insn, i));
                }

                LuauOpcode::LOP_NEWCLASSMEMBER => {
                    LUAU_ASSERT!(nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get());
                    self.add_vm_reg_input(node, LUAU_INSN_A(insn) as u8);
                    self.add_vm_reg_input(node, LUAU_INSN_C(insn) as u8);
                    self.add_vm_const_input(node, aux);
                }

                LuauOpcode::LOP_NEWCLASS => {
                    LUAU_ASSERT!(nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get());
                    self.add_vm_reg_input(node, LUAU_INSN_B(insn) as u8);
                    self.add_vm_const_input(node, aux);
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP__COUNT => {
                    LUAU_ASSERT!(false);
                }

                _ => {}
            }

            let Some(next_pc) = i.checked_add(op_length) else {
                return false;
            };
            i = next_pc;
            if let Some(&next_block) = self.block_by_pc.get(&i) {
                self.finalize_block(self.current_block);
                self.current_block = next_block;
            }
        }

        self.finalize_block(self.current_block);
        self.seal_all_remaining();
        true
    }
}
