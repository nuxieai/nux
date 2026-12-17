use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_expr::AstExprKind;
use nux_luau_ast::records::ast_expr_index_name::AstExprIndexName;
use nux_luau_ast::records::location::Location;
use nux_luau_bytecode::methods::bytecode_builder_get_string_hash::bytecode_builder_get_string_hash_bytes;
use nux_luau_common::enums::luau_bytecode_type::LuauBytecodeType;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_expr_index_name(
        &mut self,
        location: Location,
        expr_ref: &AstExprIndexName,
        target: u8,
        target_temp: bool,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        self.set_debug_line_location(&location);

        let (import_root, import1_index, import2_index) =
            match self.arena.expr(expr_ref.expr).map(|n| n.kind) {
                Some(AstExprKind::IndexName(idx_id)) => {
                    if let Some(index) = self.arena.expr_index_name(idx_id) {
                        let root = match self.arena.expr(index.expr).map(|n| n.kind) {
                            Some(AstExprKind::Global(g)) => Some(g),
                            _ => None,
                        };
                        (root, index.index, Some(expr_ref.index))
                    } else {
                        (None, expr_ref.index, None)
                    }
                }
                Some(AstExprKind::Global(g)) => (Some(g), expr_ref.index, None),
                _ => (None, expr_ref.index, None),
            };

        if let Some(root) = import_root {
            if self.can_import_chain(&root)
                && !(nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get()
                    && self.class_locals.contains(&root.name))
            {
                let id0 = self
                    .bytecode
                    .add_constant_string_bytes(self.names.as_bytes(root.name));
                let id1 = self
                    .bytecode
                    .add_constant_string_bytes(self.names.as_bytes(import1_index));
                let id2 = match import2_index {
                    Some(idx2) => self
                        .bytecode
                        .add_constant_string_bytes(self.names.as_bytes(idx2)),
                    None => -1,
                };

                if (0..1024).contains(&id0)
                    && (0..1024).contains(&id1)
                    && (import2_index.is_none() || (0..1024).contains(&id2))
                {
                    let iid = if import2_index.is_some() {
                        get_import_id_3(id0, id1, id2)
                    } else {
                        get_import_id_2(id0, id1)
                    };
                    let cid = self.bytecode.add_import(iid);
                    if (0..32768).contains(&cid) {
                        self.bytecode
                            .emit_ad(LuauOpcode::LOP_GETIMPORT, target, cid as i16);
                        self.bytecode.emit_aux(iid);
                        return Ok(());
                    }
                }
            }
        }

        let saved_reg_top = self.reg_top;
        let local_reg = self.get_expr_local_reg(expr_ref.expr);
        let reg = if local_reg >= 0 {
            local_reg as u8
        } else if target_temp {
            self.compile_expr_temp(expr_ref.expr, target)?;
            target
        } else {
            self.compile_expr_auto(expr_ref.expr)?
        };

        self.set_debug_line_location(&expr_ref.index_location);
        let bytes = self.names.as_bytes(expr_ref.index);
        let cid = self.bytecode.add_constant_string_bytes(bytes);
        let hash = bytecode_builder_get_string_hash_bytes(bytes) as u8;
        if cid < 0 {
            return Err(self.abort_compile(
                location,
                format_args!("Exceeded constant limit; simplify the code to compile"),
            ));
        }

        self.bytecode
            .emit_abc(LuauOpcode::LOP_GETTABLEKS, target, reg, hash);
        self.bytecode.emit_aux(cid as u32);
        self.hint_temporary_expr_reg_type(expr_ref.expr, reg as i32, LuauBytecodeType(4), 2);
        self.reg_top = saved_reg_top;

        Ok(())
    }
}

fn get_import_id_2(id0: i32, id1: i32) -> u32 {
    ((2u32) << 30) | ((id0 as u32) << 20) | ((id1 as u32) << 10)
}

fn get_import_id_3(id0: i32, id1: i32, id2: i32) -> u32 {
    ((3u32) << 30) | ((id0 as u32) << 20) | ((id1 as u32) << 10) | id2 as u32
}
