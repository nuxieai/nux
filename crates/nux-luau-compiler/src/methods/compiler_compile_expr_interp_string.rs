use crate::enums::type_constant_folding::Type;
use crate::functions::escape_and_append::escape_and_append_bytes;
use crate::records::compiler::Compiler;
use alloc::vec::Vec;
use nux_luau_ast::records::ast_expr_interp_string::AstExprInterpString;
use nux_luau_ast::records::location::Location;
use nux_luau_bytecode::methods::bytecode_builder_get_string_hash::bytecode_builder_get_string_hash_bytes;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_expr_interp_string(
        &mut self,
        location: Location,
        expr_ref: &AstExprInterpString,
        target: u8,
        target_temp: bool,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let arena = self.arena;
        let strings = arena.string_slices(expr_ref.strings);
        let expressions = arena.exprs(expr_ref.expressions);

        let mut format_capacity: usize = 0;
        for &string in strings {
            let bytes = arena.bytes(string);
            let pcts = bytes.iter().filter(|&&c| c == b'%').count();
            format_capacity = format_capacity
                .saturating_add(bytes.len())
                .saturating_add(pcts);
        }

        let mut skipped_sub_expr: usize = 0;
        for &sub_expr in expressions {
            if let Some(c) = self.constants.find(&sub_expr) {
                if c.r#type == Type::Type_String {
                    let bytes = self.const_strings.get(c.as_const_str());
                    let pcts = bytes.iter().filter(|&&ch| ch == b'%').count();
                    format_capacity = format_capacity
                        .saturating_add(bytes.len())
                        .saturating_add(pcts);
                    skipped_sub_expr = skipped_sub_expr.saturating_add(1);
                } else {
                    format_capacity = format_capacity.saturating_add(2);
                }
            } else {
                format_capacity = format_capacity.saturating_add(2);
            }
        }

        let mut format_string = Vec::with_capacity(format_capacity);
        for (i, &string) in strings.iter().enumerate() {
            escape_and_append_bytes(&mut format_string, arena.bytes(string));
            if let Some(&sub_expr) = expressions.get(i) {
                if let Some(c) = self.constants.find(&sub_expr) {
                    if c.r#type == Type::Type_String {
                        escape_and_append_bytes(
                            &mut format_string,
                            self.const_strings.get(c.as_const_str()),
                        );
                    } else {
                        format_string.extend_from_slice(b"%*");
                    }
                } else {
                    format_string.extend_from_slice(b"%*");
                }
            }
        }

        let format_string_index = self.bytecode.add_constant_string_bytes(&format_string);

        if format_string_index < 0 {
            return Err(self.abort_compile(
                location,
                format_args!("Exceeded constant limit; simplify the code to compile"),
            ));
        }

        let saved_reg_top = self.reg_top;
        let reg_count = 2usize
            .saturating_add(expressions.len())
            .saturating_sub(skipped_sub_expr);
        let target_top = nux_luau_common::FFlag::LuauCompileStringInterpTargetTop.get()
            && target_temp
            && u32::from(target) == self.reg_top.saturating_sub(1);
        let base_reg = if target_top {
            self.alloc_reg_loc(location, reg_count.saturating_sub(1) as u32)?
                .wrapping_sub(1)
        } else {
            self.alloc_reg_loc(location, reg_count as u32)?
        };

        self.emit_load_k(base_reg, format_string_index);

        let mut skipped: usize = 0;
        for (i, &sub_expr) in expressions.iter().enumerate() {
            if self
                .constants
                .find(&sub_expr)
                .is_none_or(|c| c.r#type != Type::Type_String)
            {
                let dst = base_reg
                    .wrapping_add(2)
                    .wrapping_add(i as u8)
                    .wrapping_sub(skipped as u8);
                self.compile_expr_temp_top(sub_expr, dst)?;
            } else {
                skipped = skipped.saturating_add(1);
            }
        }

        let hash = bytecode_builder_get_string_hash_bytes(b"format") as u8;
        let format_method_index = self.bytecode.add_constant_string_bytes(b"format");
        if format_method_index < 0 {
            return Err(self.abort_compile(
                location,
                format_args!("Exceeded constant limit; simplify the code to compile"),
            ));
        }

        self.bytecode
            .emit_abc(LuauOpcode::LOP_NAMECALL, base_reg, base_reg, hash);
        self.bytecode.emit_aux(format_method_index as u32);
        self.bytecode.emit_abc(
            LuauOpcode::LOP_CALL,
            base_reg,
            expressions
                .len()
                .saturating_add(2)
                .saturating_sub(skipped_sub_expr) as u8,
            2,
        );
        if target != base_reg {
            self.bytecode
                .emit_abc(LuauOpcode::LOP_MOVE, target, base_reg, 0);
        }

        self.reg_top = saved_reg_top;
        Ok(())
    }
}
