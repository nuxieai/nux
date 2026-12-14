use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_op::BcOp;
use crate::records::bytecode_graph_parser::BytecodeGraphParser;
use crate::type_aliases::instruction::Instruction;
use crate::type_aliases::reg::Reg;
use alloc::vec::Vec;
use nuxie_luau_common::enums::luau_opcode::LuauOpcode;
use nuxie_luau_common::functions::get_jump_target::get_jump_target;
use nuxie_luau_common::functions::get_op_length::get_op_length;
use nuxie_luau_common::macros::luau_assert::LUAU_ASSERT;
use nuxie_luau_common::macros::luau_insn_a::LUAU_INSN_A;
use nuxie_luau_common::macros::luau_insn_aux_kv_16::LUAU_INSN_AUX_KV16;
use nuxie_luau_common::macros::luau_insn_aux_slot::LUAU_INSN_AUX_SLOT;
use nuxie_luau_common::macros::luau_insn_b::LUAU_INSN_B;
use nuxie_luau_common::macros::luau_insn_c::LUAU_INSN_C;
use nuxie_luau_common::macros::luau_insn_d::LUAU_INSN_D;
use nuxie_luau_common::macros::luau_insn_e::LUAU_INSN_E;
use nuxie_luau_common::macros::luau_insn_op::LUAU_INSN_OP;
impl<'a> BytecodeGraphParser<'a> {
    pub fn rebuild_graph(
        &mut self,
        code: *const Instruction,
        codesize: u32,
        lines: &mut Vec<u32>,
        pcs: &mut Vec<u32>,
    ) -> bool {
        let instructions_count = self.rebuild_blocks(code, codesize);
        if self.block_by_pc.size() > Self::K_MAX_CFG_BLOCKS as usize {
            return false;
        }

        self.producers
            .resize(self.func.blocks.len(), Default::default());
        pcs.resize(codesize as usize, 0);

        self.current_block = self.func.entry_block;

        for i in 0..self.func.numparams {
            self.add_producer(i, BcOp::bc_op_bc_op_kind_u32(BcOpKind::VmReg, i as u32));
        }

        for block_index in 0..self.func.blocks.len() {
            self.producers[block_index].unsealed_preds =
                self.func.blocks[block_index].predecessors.len() as u32;
        }
        for block_index in 0..self.func.blocks.len() {
            if self.producers[block_index].unsealed_preds == 0 {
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
            let insn = unsafe { *code.add(i as usize) };
            let op: LuauOpcode = unsafe { core::mem::transmute((LUAU_INSN_OP(insn) & 0xff) as u8) };
            let op_length = get_op_length(op) as u32;
            let aux = if op_length > 1 && i + 1 < codesize {
                unsafe { *code.add((i + 1) as usize) }
            } else {
                0
            };
            let node_op = self.func.add_inst();
            self.func
                .block_op(self.current_block)
                .append_instruction(node_op);
            let node = node_op;
            self.func.inst_op(node_op).block = self.current_block;
            if (i as usize) < lines.len() {
                self.func.inst_op(node_op).line = lines[i as usize];
            }
            self.func.inst_op(node_op).op = op;

            pcs[i as usize] = node_op.index;

            let parse_jump = |parser: &mut BytecodeGraphParser,
                              op: LuauOpcode,
                              jump_target: i32,
                              insn: u32,
                              aux: u32,
                              node_op: BcOp| {
                let node = node_op;
                parser.func.inst_op(node_op).op = op;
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
                        parser.add_vm_reg_input(node, LUAU_INSN_A(insn) as u8);
                        parser.add_vm_reg_input(node, (LUAU_INSN_A(insn) + 1) as u8);
                        parser.add_vm_reg_input(node, (LUAU_INSN_A(insn) + 2) as u8);
                        parser.add_jump_input(node, jump_target);
                        parser.func.regs.insert(node_op, LUAU_INSN_A(insn) as u8);
                        let __proj1 = parser.func.add_proj(node_op, 0);
                        parser.add_producer(LUAU_INSN_A(insn) as u8, __proj1);
                        let __proj2 = parser.func.add_proj(node_op, 1);
                        parser.add_producer((LUAU_INSN_A(insn) + 1) as u8, __proj2);
                        let __proj3 = parser.func.add_proj(node_op, 2);
                        parser.add_producer((LUAU_INSN_A(insn) + 2) as u8, __proj3);
                    }
                    LuauOpcode::LOP_FORNLOOP => {
                        parser.add_vm_reg_input(node, LUAU_INSN_A(insn) as u8);
                        parser.add_vm_reg_input(node, (LUAU_INSN_A(insn) + 1) as u8);
                        parser.add_vm_reg_input(node, (LUAU_INSN_A(insn) + 2) as u8);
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
                        self.add_vm_const_input(node, (aux >> (20 - 10 * component)) & 0x3ff);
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
                    self.add_imm_input_bc_inst_i32(node, (LUAU_INSN_C(insn) + 1) as i32);
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP_SETTABLEN => {
                    self.add_vm_reg_input(node, LUAU_INSN_A(insn) as u8);
                    self.add_vm_reg_input(node, LUAU_INSN_B(insn) as u8);
                    self.add_imm_input_bc_inst_i32(node, (LUAU_INSN_C(insn) + 1) as i32);
                }

                LuauOpcode::LOP_NEWCLOSURE => {
                    self.add_proto_input(node, LUAU_INSN_D(insn) as u32);
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP_NAMECALLUDATA | LuauOpcode::LOP_NAMECALL => {
                    self.add_vm_reg_input(node, LUAU_INSN_B(insn) as u8);
                    self.add_imm_input_bc_inst_i32(node, LUAU_INSN_C(insn) as i32);
                    if op == LuauOpcode::LOP_NAMECALLUDATA {
                        self.add_vm_const_input(node, LUAU_INSN_AUX_KV16(aux));
                        self.add_imm_input_bc_inst_i32(node, LUAU_INSN_AUX_SLOT!(aux) as i32);
                    } else {
                        self.add_vm_const_input(node, aux);
                    }
                    self.func.regs.insert(node_op, LUAU_INSN_A(insn) as u8);
                    let __proj4 = self.func.add_proj(node_op, 0);
                    self.add_producer(LUAU_INSN_A(insn) as u8, __proj4);
                    let __proj5 = self.func.add_proj(node_op, 1);
                    self.add_producer((LUAU_INSN_A(insn) + 1) as u8, __proj5);
                }

                LuauOpcode::LOP_CALL | LuauOpcode::LOP_CALLFB => {
                    let nparams = LUAU_INSN_B(insn) as i32 - 1;
                    let nresults = LUAU_INSN_C(insn) as i32 - 1;
                    self.add_imm_input_bc_inst_i32(node, nparams);
                    self.add_imm_input_bc_inst_i32(node, nresults);
                    if op == LuauOpcode::LOP_CALLFB {
                        self.add_imm_input_bc_inst_i32(node, aux as i32);
                    }

                    // Call target.
                    self.add_vm_reg_input(node, LUAU_INSN_A(insn) as u8);
                    // Fixed arguments.
                    let mut j = 1i32;
                    while j <= nparams {
                        self.add_vm_reg_input(node, (LUAU_INSN_A(insn) as i32 + j) as u8);
                        j += 1;
                    }

                    if nparams < 0 {
                        let producers_up_to_top = self.find_producers_up_to_top(
                            self.current_block,
                            (LUAU_INSN_A(insn) + 1) as u8,
                        );
                        for inp in producers_up_to_top {
                            self.func.add_use_inst(node, inp);
                        }
                    }

                    let block_producers: *mut _ =
                        &mut self.producers[self.current_block.index as usize];
                    self.apply_call(
                        unsafe { &mut *block_producers },
                        node_op,
                        LUAU_INSN_A(insn) as u8,
                        nresults,
                    );

                    self.func.regs.insert(node_op, LUAU_INSN_A(insn) as u8);
                    let mut j = 0i32;
                    while j < nresults {
                        let __proj6 = self.func.add_proj(node_op, j as u32);
                        self.add_producer((LUAU_INSN_A(insn) as i32 + j) as u8, __proj6);
                        j += 1;
                    }
                }

                LuauOpcode::LOP_RETURN => {
                    let nresults = LUAU_INSN_B(insn) as i32 - 1;
                    self.add_imm_input_bc_inst_i32(node, nresults);
                    let mut j = 0i32;
                    while j < nresults {
                        self.add_vm_reg_input(node, (LUAU_INSN_A(insn) as i32 + j) as u8);
                        j += 1;
                    }
                    if nresults < 0 {
                        let producers_up_to_top = self
                            .find_producers_up_to_top(self.current_block, LUAU_INSN_A(insn) as u8);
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
                    if self.is_jump_trampoline(i, code, codesize) {
                        // it is long jump trampoline
                        let long_offset = LUAU_INSN_E(unsafe { *code.add((i + 1) as usize) });
                        i += get_op_length(LuauOpcode::LOP_JUMP) as u32
                            + get_op_length(LuauOpcode::LOP_JUMPX) as u32;
                        let next_insn = unsafe { *code.add(i as usize) };
                        let next_op: LuauOpcode =
                            unsafe { core::mem::transmute((LUAU_INSN_OP(next_insn) & 0xff) as u8) };
                        let next_op_length = get_op_length(next_op) as u32;
                        let next_aux = if next_op_length > 1 && i + 1 < codesize {
                            unsafe { *code.add((i + 1) as usize) }
                        } else {
                            0
                        };
                        parse_jump(
                            self,
                            next_op,
                            (i as i32) + long_offset,
                            next_insn,
                            next_aux,
                            node_op,
                        );
                    } else {
                        self.add_jump_input(node, get_jump_target(insn, i));
                    }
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
                    let mut param = LUAU_INSN_B(insn);
                    while param <= LUAU_INSN_C(insn) {
                        self.add_vm_reg_input(node, param as u8);
                        param += 1;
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
                    let count = LUAU_INSN_C(insn) as i32 - 1;
                    self.add_imm_input_bc_inst_i32(node, aux as i32);
                    self.add_imm_input_bc_inst_i32(node, count);
                    self.add_vm_reg_input(node, LUAU_INSN_A(insn) as u8);
                    let mut param = 0i32;
                    while param < count {
                        self.add_vm_reg_input(node, (LUAU_INSN_B(insn) as i32 + param) as u8);
                        param += 1;
                    }
                    if count < 0 {
                        let producers_up_to_top = self
                            .find_producers_up_to_top(self.current_block, LUAU_INSN_B(insn) as u8);
                        for inp in producers_up_to_top {
                            self.func.add_use_inst(node, inp);
                        }
                    }
                }

                LuauOpcode::LOP_FORGPREP
                | LuauOpcode::LOP_FORGPREP_NEXT
                | LuauOpcode::LOP_FORGPREP_INEXT => {
                    self.add_vm_reg_input(node, LUAU_INSN_A(insn) as u8);
                    self.add_vm_reg_input(node, (LUAU_INSN_A(insn) + 1) as u8);
                    self.add_vm_reg_input(node, (LUAU_INSN_A(insn) + 2) as u8);
                    let loop_insn_pc = get_jump_target(insn, i);
                    self.add_jump_input(node, loop_insn_pc);
                    let loop_insn = unsafe { *code.add(loop_insn_pc as usize) };
                    let loop_insn_op: LuauOpcode =
                        unsafe { core::mem::transmute((LUAU_INSN_OP(loop_insn) & 0xff) as u8) };
                    LUAU_ASSERT!(
                        loop_insn_pc + 1 < codesize as i32
                            && loop_insn_op == LuauOpcode::LOP_FORGLOOP
                    );
                    let vars = unsafe { *code.add((loop_insn_pc + 1) as usize) } as i32 & 0xFF;
                    self.func.regs.insert(node_op, LUAU_INSN_A(insn) as u8);
                    let mut idx = 0i32;
                    while idx <= core::cmp::max(vars, 2) {
                        let __proj7 = self.func.add_proj(node_op, (2 + idx) as u32);
                        self.add_producer((LUAU_INSN_A(insn) as i32 + 2 + idx) as u8, __proj7);
                        idx += 1;
                    }
                }

                LuauOpcode::LOP_FORGLOOP => {
                    self.add_vm_reg_input(node, LUAU_INSN_A(insn) as u8);
                    self.add_vm_reg_input(node, (LUAU_INSN_A(insn) + 1) as u8);
                    self.add_vm_reg_input(node, (LUAU_INSN_A(insn) + 2) as u8);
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
                    self.func.add_use_inst(
                        node,
                        BcOp::bc_op_bc_op_kind_u32(BcOpKind::VmReg, LUAU_INSN_A(insn)),
                    );
                    let count = LUAU_INSN_B(insn) as i32 - 1;
                    self.add_imm_input_bc_inst_i32(node, count);
                    self.func.regs.insert(node_op, LUAU_INSN_A(insn) as u8);
                    if count < 0 {
                        let block_producers =
                            &mut self.producers[self.current_block.index as usize];
                        block_producers.multiReturn = node_op;
                        block_producers.multiReturnStart = LUAU_INSN_A(insn) as u8;
                        block_producers.invalidAfter = 255;
                    } else {
                        let mut j = 0i32;
                        while j < count {
                            let __proj8 = self.func.add_proj(node_op, j as u32);
                            self.add_producer((LUAU_INSN_A(insn) as i32 + j) as u8, __proj8);
                            j += 1;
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
                    LUAU_ASSERT!(false);
                    self.add_jump_input(node, get_jump_target(insn, i));
                }

                LuauOpcode::LOP_COVERAGE => {
                    self.add_imm_input_bc_inst_i32(node, LUAU_INSN_E(insn));
                }

                LuauOpcode::LOP_CAPTURE => {
                    let capture_type = LUAU_INSN_A(insn);
                    self.add_imm_input_bc_inst_i32(node, capture_type as i32);
                    if capture_type
                        == nuxie_luau_common::enums::luau_capture_type::LuauCaptureType::LCT_VAL
                            as u32
                        || capture_type
                            == nuxie_luau_common::enums::luau_capture_type::LuauCaptureType::LCT_REF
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
                    LUAU_ASSERT!(nuxie_luau_common::FFlag::DebugLuauUserDefinedClasses.get());
                    self.add_vm_reg_input(node, LUAU_INSN_A(insn) as u8);
                    self.add_vm_reg_input(node, LUAU_INSN_C(insn) as u8);
                    self.add_vm_const_input(node, aux);
                }

                LuauOpcode::LOP_NEWCLASS => {
                    LUAU_ASSERT!(nuxie_luau_common::FFlag::DebugLuauUserDefinedClasses.get());
                    self.add_vm_reg_input(node, LUAU_INSN_B(insn) as u8);
                    self.add_vm_const_input(node, aux);
                    self.add_producer(LUAU_INSN_A(insn) as u8, node_op);
                }

                LuauOpcode::LOP__COUNT => {
                    LUAU_ASSERT!(false);
                }

                _ => {}
            }

            i += op_length;
            if self.block_by_pc.contains_key(&i) {
                self.finalize_block(self.current_block);
                self.current_block = *self.block_by_pc.get(&i).unwrap();
            }
        }

        self.finalize_block(self.current_block);
        self.seal_all_remaining();
        true
    }
}
