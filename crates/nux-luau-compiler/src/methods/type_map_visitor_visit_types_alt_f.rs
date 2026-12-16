use crate::functions::sref_compiler::with_ast_name_bytes;
use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_expr_global::AstExprGlobal;
use nux_luau_bytecode::methods::bytecode_builder_get_string_hash::bytecode_builder_get_string_hash_bytes;
use nux_luau_bytecode::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_expr_global(
        &mut self,
        expr: *mut AstExprGlobal,
        target: u8,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        unsafe {
            if self.can_import(expr) {
                let name = (*expr).name;
                let id0 = with_ast_name_bytes(name, |bytes| {
                    self.bytecode.add_constant_string_bytes(bytes)
                });

                if id0 < 0 {
                    let location = (*expr).base.base.location;
                    return Err(self.abort_compile(
                        location,
                        core::format_args!("Exceeded constant limit; simplify the code to compile"),
                    ));
                }

                if id0 < 1024 {
                    let iid = BytecodeBuilder::get_import_id(id0);
                    let cid = self.bytecode.add_import(iid);

                    if (0..32768).contains(&cid) {
                        self.bytecode
                            .emit_ad(LuauOpcode::LOP_GETIMPORT, target, cid as i16);
                        self.bytecode.emit_aux(iid);
                        return Ok(());
                    }
                }
            }

            let name = (*expr).name;
            let (cid, hash) = with_ast_name_bytes(name, |bytes| {
                (
                    self.bytecode.add_constant_string_bytes(bytes),
                    (bytecode_builder_get_string_hash_bytes(bytes) & 0xFF) as u8,
                )
            });

            if cid < 0 {
                let location = (*expr).base.base.location;
                return Err(self.abort_compile(
                    location,
                    core::format_args!("Exceeded constant limit; simplify the code to compile"),
                ));
            }

            self.bytecode
                .emit_abc(LuauOpcode::LOP_GETGLOBAL, target, 0, hash);
            self.bytecode.emit_aux(cid as u32);
        }

        Ok(())
    }
}
