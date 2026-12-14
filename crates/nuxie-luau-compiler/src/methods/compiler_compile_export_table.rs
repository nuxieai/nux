use crate::functions::sref_compiler::sref_ast_name;
use crate::records::compile_error::CompileError;
use crate::records::compiler::Compiler;
use nuxie_luau_bytecode::methods::bytecode_builder_get_string_hash::bytecode_builder_get_string_hash;
use nuxie_luau_common::enums::luau_opcode::LuauOpcode;
use nuxie_luau_common::macros::luau_assert::LUAU_ASSERT;

const K_DEFAULT_ALLOC_PC: u32 = !0u32;

fn get_import_id_2(id0: i32, id1: i32) -> u32 {
    LUAU_ASSERT!(((id0 | id1) as u32) < 1024);
    (2u32 << 30) | ((id0 as u32) << 20) | ((id1 as u32) << 10)
}

impl Compiler {
    pub fn compile_export_table(&mut self) {
        LUAU_ASSERT!(!self.exports.is_empty());
        LUAU_ASSERT!(!self.current_function.is_null());

        self.ensure_export_table(self.current_function as *mut _);

        let export_local = &mut self.exports.export_table_local as *mut _;

        let loc_node = self.current_function;
        let table_reg = self.get_local_reg(export_local);
        LUAU_ASSERT!(table_reg >= 0);
        let table_reg = table_reg as u8;

        if nuxie_luau_common::FFlag::DebugLuauUserDefinedClasses.get() {
            let exported_classes = self.exports.exported_classes.clone();
            for (class_local, class_reg) in exported_classes.iter() {
                let class_name_ref = unsafe { sref_ast_name((**class_local).name) };
                let class_name_cid =
                    unsafe { (*self.bytecode).add_constant_string(class_name_ref) };
                if class_name_cid < 0 {
                    unsafe {
                        CompileError::raise(
                            &(*loc_node).base.base.location,
                            format_args!("Exceeded constant limit; simplify the code to compile"),
                        );
                    }
                }

                unsafe {
                    (*self.bytecode).emit_abc(
                        LuauOpcode::LOP_SETTABLEKS,
                        *class_reg,
                        table_reg,
                        bytecode_builder_get_string_hash(class_name_ref) as u8,
                    );
                    (*self.bytecode).emit_aux(class_name_cid as u32);
                }
            }
        }

        if nuxie_luau_common::FFlag::LuauOptimizeExportTable.get() {
            let exported_functions = self.exports.exported_functions.clone();
            for func_local in exported_functions.iter() {
                let name_ref = unsafe { sref_ast_name((**func_local).name) };
                let cid = unsafe { (*self.bytecode).add_constant_string(name_ref) };
                if cid < 0 {
                    unsafe {
                        CompileError::raise(
                            &(**func_local).location,
                            format_args!("Exceeded constant limit; simplify the code to compile"),
                        );
                    }
                }

                let func_reg = self.get_local_reg(*func_local);
                unsafe {
                    (*self.bytecode).emit_abc(
                        LuauOpcode::LOP_SETTABLEKS,
                        func_reg as u8,
                        table_reg,
                        bytecode_builder_get_string_hash(name_ref) as u8,
                    );
                    (*self.bytecode).emit_aux(cid as u32);
                }
            }
        }

        let freeze_reg = self.alloc_reg(loc_node as *mut _, 2);
        let freeze_name = unsafe { (*self.names).get_or_add_c_str(c"freeze".as_ptr()) };
        let freeze_cid =
            unsafe { (*self.bytecode).add_constant_string(sref_ast_name(freeze_name)) };
        if freeze_cid < 0 {
            unsafe {
                CompileError::raise(
                    &(*loc_node).base.base.location,
                    format_args!("Exceeded constant limit; simplify the code to compile"),
                );
            }
        }

        let table_name = unsafe { (*self.names).get_or_add_c_str(c"table".as_ptr()) };
        let table_cid = unsafe { (*self.bytecode).add_constant_string(sref_ast_name(table_name)) };
        if table_cid < 0 {
            unsafe {
                CompileError::raise(
                    &(*loc_node).base.base.location,
                    format_args!("Exceeded constant limit; simplify the code to compile"),
                );
            }
        }

        let iid = get_import_id_2(table_cid, freeze_cid);
        let cid = unsafe { (*self.bytecode).add_import(iid) };

        if cid >= 0 && cid < 32768 {
            unsafe {
                (*self.bytecode).emit_ad(LuauOpcode::LOP_GETIMPORT, freeze_reg, cid as i16);
                (*self.bytecode).emit_aux(iid);
            }
        } else {
            unsafe {
                CompileError::raise(
                    &(*loc_node).base.base.location,
                    format_args!("Exceeded constant limit; simplify the code to compile"),
                );
            }
        }

        unsafe {
            (*self.bytecode).emit_abc(LuauOpcode::LOP_MOVE, freeze_reg + 1, table_reg, 0);
            (*self.bytecode).emit_abc(LuauOpcode::LOP_CALL, freeze_reg, 2, 2);
        }

        self.close_locals(0);
        unsafe {
            (*self.bytecode).emit_abc(LuauOpcode::LOP_RETURN, freeze_reg, 2, 0);
        }
    }
}
