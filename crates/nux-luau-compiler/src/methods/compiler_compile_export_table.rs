use crate::functions::sref_compiler::with_ast_name_bytes;
use crate::records::compiler::Compiler;
use nux_luau_bytecode::methods::bytecode_builder_get_string_hash::bytecode_builder_get_string_hash_bytes;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

fn get_import_id_2(id0: i32, id1: i32) -> u32 {
    LUAU_ASSERT!(((id0 | id1) as u32) < 1024);
    (2u32 << 30) | ((id0 as u32) << 20) | ((id1 as u32) << 10)
}

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_export_table(&mut self) -> Result<(), crate::records::compiler::CompileAbort> {
        LUAU_ASSERT!(!self.exports.is_empty());
        LUAU_ASSERT!(!self.current_function.is_null());

        self.ensure_export_table(self.current_function as *mut _)?;

        let export_local = &mut self.exports.export_table_local as *mut _;
        let loc_node = self.current_function;
        let loc = unsafe { (*loc_node).base.base.location };
        let table_reg = self.get_local_reg(export_local);
        LUAU_ASSERT!(table_reg >= 0);
        let table_reg = table_reg as u8;

        if nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get() {
            let exported_classes = self.exports.exported_classes.clone();
            for (&class_local, &class_reg) in exported_classes.iter() {
                let (class_name_cid, hash) = unsafe {
                    with_ast_name_bytes((*class_local).name, |bytes| {
                        (
                            self.bytecode.add_constant_string_bytes(bytes),
                            bytecode_builder_get_string_hash_bytes(bytes) as u8,
                        )
                    })
                };
                if class_name_cid < 0 {
                    return Err(self.abort_compile(
                        loc,
                        format_args!("Exceeded constant limit; simplify the code to compile"),
                    ));
                }

                self.bytecode
                    .emit_abc(LuauOpcode::LOP_SETTABLEKS, class_reg, table_reg, hash);
                self.bytecode.emit_aux(class_name_cid as u32);
            }
        }

        if nux_luau_common::FFlag::LuauOptimizeExportTable.get() {
            let exported_functions = self.exports.exported_functions.clone();
            for &func_local in exported_functions.iter() {
                let (func_loc, cid, hash) = unsafe {
                    let func_ref = &*func_local;
                    let (cid, hash) = with_ast_name_bytes(func_ref.name, |bytes| {
                        (
                            self.bytecode.add_constant_string_bytes(bytes),
                            bytecode_builder_get_string_hash_bytes(bytes) as u8,
                        )
                    });
                    (func_ref.location, cid, hash)
                };
                if cid < 0 {
                    return Err(self.abort_compile(
                        func_loc,
                        format_args!("Exceeded constant limit; simplify the code to compile"),
                    ));
                }

                let func_reg = self.get_local_reg(func_local);
                self.bytecode
                    .emit_abc(LuauOpcode::LOP_SETTABLEKS, func_reg as u8, table_reg, hash);
                self.bytecode.emit_aux(cid as u32);
            }
        }

        let freeze_reg = self.alloc_reg(loc_node as *mut _, 2)?;
        let freeze_cid = self.bytecode.add_constant_string_bytes(b"freeze");
        if freeze_cid < 0 {
            return Err(self.abort_compile(
                loc,
                format_args!("Exceeded constant limit; simplify the code to compile"),
            ));
        }

        let table_cid = self.bytecode.add_constant_string_bytes(b"table");
        if table_cid < 0 {
            return Err(self.abort_compile(
                loc,
                format_args!("Exceeded constant limit; simplify the code to compile"),
            ));
        }

        let iid = get_import_id_2(table_cid, freeze_cid);
        let cid = self.bytecode.add_import(iid);

        if (0..32768).contains(&cid) {
            self.bytecode
                .emit_ad(LuauOpcode::LOP_GETIMPORT, freeze_reg, cid as i16);
            self.bytecode.emit_aux(iid);
        } else {
            return Err(self.abort_compile(
                loc,
                format_args!("Exceeded constant limit; simplify the code to compile"),
            ));
        }

        self.bytecode.emit_abc(
            LuauOpcode::LOP_MOVE,
            freeze_reg.wrapping_add(1),
            table_reg,
            0,
        );
        self.bytecode
            .emit_abc(LuauOpcode::LOP_CALL, freeze_reg, 2, 2);

        self.close_locals(0);
        self.bytecode
            .emit_abc(LuauOpcode::LOP_RETURN, freeze_reg, 2, 0);

        Ok(())
    }
}
