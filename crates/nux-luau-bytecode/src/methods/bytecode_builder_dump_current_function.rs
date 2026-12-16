use crate::enums::dump_flags::DumpFlags;
use crate::functions::get_base_type_string::get_base_type_string;
use crate::records::bytecode_builder::BytecodeBuilder;
use alloc::string::String;
use alloc::vec::Vec;
use nux_luau_common::enums::luau_bytecode_type::{LuauBytecodeType, LBC_TYPE_OPTIONAL_BIT};
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::functions::format_append::formatAppend;
use nux_luau_common::functions::get_jump_target::get_jump_target;
use nux_luau_common::functions::get_op_length::get_op_length;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;
use nux_luau_common::macros::luau_insn_op::LUAU_INSN_OP;

impl BytecodeBuilder<'_> {
    pub fn dump_current_function(&self, dumpinstoffs: &mut Vec<i32>) -> String {
        if (self.dump_flags & (DumpFlags::Dump_Code as u32 | DumpFlags::Dump_Constants as u32)) == 0
        {
            return String::new();
        }

        let mut last_line = -1;
        let mut next_remark = 0usize;
        let mut result = String::new();

        if self.dump_flags & DumpFlags::Dump_Locals as u32 != 0 {
            for (i, l) in self.debug_locals.iter().enumerate() {
                if l.startpc == l.endpc {
                    LUAU_ASSERT!(l.startpc < self.lines.len() as u32);
                    let start_line = self.lines.get(l.startpc as usize).copied().unwrap_or(0);

                    formatAppend(
                        &mut result,
                        format_args!(
                            "local {}: reg {}, start pc {} line {}, no live range\n",
                            i, l.reg, l.startpc, start_line
                        ),
                    );
                } else {
                    LUAU_ASSERT!(l.startpc < l.endpc);
                    LUAU_ASSERT!(l.startpc < self.lines.len() as u32);
                    LUAU_ASSERT!(l.endpc <= self.lines.len() as u32);
                    let start_line = self.lines.get(l.startpc as usize).copied().unwrap_or(0);
                    let end_pc = l.endpc.saturating_sub(1);
                    let end_line = self.lines.get(end_pc as usize).copied().unwrap_or(0);

                    formatAppend(
                        &mut result,
                        format_args!(
                            "local {}: reg {}, start pc {} line {}, end pc {} line {}\n",
                            i, l.reg, l.startpc, start_line, end_pc, end_line
                        ),
                    );
                }
            }
        }

        if self.dump_flags & DumpFlags::Dump_Types as u32 != 0 {
            if let Some(last_fn) = self.functions.last() {
                for (arg_idx, &et) in last_fn.typeinfo.iter().skip(2).enumerate() {
                    let name = match self.try_get_userdata_type_name(LuauBytecodeType(et as u16)) {
                        Some(s) => s,
                        None => get_base_type_string(et),
                    };
                    let optional = if (et as u16 & LBC_TYPE_OPTIONAL_BIT.0) != 0 {
                        "?"
                    } else {
                        ""
                    };

                    formatAppend(
                        &mut result,
                        format_args!("R{}: {}{} [argument]\n", arg_idx, name, optional),
                    );
                }
            }

            for (i, l) in self.typed_upvals.iter().enumerate() {
                let name = match self.try_get_userdata_type_name(l.r#type) {
                    Some(s) => s,
                    None => get_base_type_string(l.r#type.0 as u8),
                };
                let optional = if (l.r#type.0 & LBC_TYPE_OPTIONAL_BIT.0) != 0 {
                    "?"
                } else {
                    ""
                };

                formatAppend(&mut result, format_args!("U{}: {}{}\n", i, name, optional));
            }

            for l in &self.typed_locals {
                let name = match self.try_get_userdata_type_name(l.r#type) {
                    Some(s) => s,
                    None => get_base_type_string(l.r#type.0 as u8),
                };
                let optional = if (l.r#type.0 & LBC_TYPE_OPTIONAL_BIT.0) != 0 {
                    "?"
                } else {
                    ""
                };

                formatAppend(
                    &mut result,
                    format_args!(
                        "R{}: {}{} from {} to {}\n",
                        l.reg, name, optional, l.startpc, l.endpc
                    ),
                );
            }
        }

        if self.dump_flags & DumpFlags::Dump_Constants as u32 != 0 {
            for i in 0..self.constants.len() {
                formatAppend(&mut result, format_args!("K{}: ", i));
                self.dump_constant(&mut result, i as i32, true);
                formatAppend(&mut result, format_args!("\n"));
            }
        }

        if self.dump_flags & DumpFlags::Dump_Code as u32 != 0 {
            let mut labels = vec![-1i32; self.insns.len()];

            let mut i = 0usize;
            while let Some(&insn) = self.insns.get(i) {
                let target = get_jump_target(insn, i as u32);

                if let Ok(target_idx) = usize::try_from(target) {
                    LUAU_ASSERT!(target_idx < self.insns.len());
                    if let Some(slot) = labels.get_mut(target_idx) {
                        *slot = 0;
                    }
                }

                let op = LuauOpcode::from(LUAU_INSN_OP(insn) as u8);
                let op_len = usize::try_from(get_op_length(op)).unwrap_or(1).max(1);
                i = i.saturating_add(op_len);
                LUAU_ASSERT!(i <= self.insns.len());
            }

            let mut next_label = 0i32;

            for label in &mut labels {
                if *label == 0 {
                    *label = next_label;
                    next_label = next_label.saturating_add(1);
                }
            }

            dumpinstoffs.resize(self.insns.len().saturating_add(1), -1);

            let mut i = 0usize;
            while let Some(&code) = self.insns.get(i) {
                let op = LUAU_INSN_OP(code) as u8;

                if let Some(slot) = dumpinstoffs.get_mut(i) {
                    *slot = result.len() as i32;
                }

                // C++: `if (op == LOP_PREPVARARGS) { i++; continue; }` — the vararg
                // prologue is a call-dispatch header with no "interesting" info and
                // is never disassembled.
                if op == LuauOpcode::LOP_PREPVARARGS as u8 {
                    i = i.saturating_add(1);
                    continue;
                }

                if self.dump_flags & DumpFlags::Dump_Remarks as u32 != 0 {
                    while let Some(&(remark_pc, remark_off)) = self.debug_remarks.get(next_remark) {
                        if remark_pc != i as u32 {
                            break;
                        }
                        let remark_start = remark_off as usize;
                        let remark_end = self
                            .debug_remarks
                            .get(next_remark.saturating_add(1))
                            .map_or(self.debug_remark_buffer.len(), |r| r.1 as usize);
                        let remark_str = self
                            .debug_remark_buffer
                            .get(remark_start..remark_end)
                            .and_then(|s| s.split('\0').next())
                            .unwrap_or("");
                        formatAppend(&mut result, format_args!("REMARK {}\n", remark_str));
                        next_remark = next_remark.saturating_add(1);
                    }
                }

                if self.dump_flags & DumpFlags::Dump_Source as u32 != 0 {
                    let line = self.lines.get(i).copied().unwrap_or(0);

                    if line > 0 && line != last_line {
                        let line_idx = (line.saturating_sub(1)) as usize;
                        LUAU_ASSERT!(line_idx < self.dump_source.len());
                        if let Some(src_line) = self.dump_source.get(line_idx) {
                            formatAppend(&mut result, format_args!("{:5}: {}\n", line, src_line));
                        }
                        last_line = line;
                    }
                }

                if self.dump_flags & DumpFlags::Dump_Lines as u32 != 0 {
                    let line = self.lines.get(i).copied().unwrap_or(0);
                    formatAppend(&mut result, format_args!("{}: ", line));
                }

                let cur_label = labels.get(i).copied().unwrap_or(-1);
                if cur_label != -1 {
                    formatAppend(&mut result, format_args!("L{}: ", cur_label));
                }

                let target = get_jump_target(code, i as u32);
                let target_label = usize::try_from(target)
                    .ok()
                    .and_then(|idx| labels.get(idx).copied())
                    .unwrap_or(-1);

                if let Some(slice) = self.insns.get(i..) {
                    self.dump_instruction(slice, &mut result, target_label);
                }

                let op = LuauOpcode::from(op);
                let op_len = usize::try_from(get_op_length(op)).unwrap_or(1).max(1);
                i = i.saturating_add(op_len);
                LUAU_ASSERT!(i <= self.insns.len());
            }

            if let Some(slot) = dumpinstoffs.get_mut(self.insns.len()) {
                *slot = result.len() as i32;
            }
        }

        result
    }
}
