use crate::records::compiler::Compiler;
use alloc::vec::Vec;
use nux_luau_ast::records::ast_stat_class::AstStatClass;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;
use nux_luau_common::records::variant::Variant2;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_class_declaration(
        &mut self,
        decl: *mut AstStatClass,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let Some(&class_local) = self.class_locals.find(&unsafe { (*(*decl).name).name }) else {
            LUAU_ASSERT!(false, "class missing from class_locals");
            return Ok(());
        };
        let dest_reg = self.get_local_reg(class_local);
        LUAU_ASSERT!(dest_reg >= 0);
        let dest = dest_reg as u8;
        if nux_luau_common::FFlag::LuauExportValueSyntax.get() && unsafe { (*decl).exported } {
            self.ensure_export_table(decl as *mut _)?;
            *self
                .exports
                .exported_classes
                .get_or_insert(unsafe { (*decl).name }) = dest;
        }
        // C++ `RegScope _(this)` after pushLocal: reclaims the transient `temp` register on
        // scope exit so it doesn't leak past the declaration (the port had dropped this).
        let saved_reg_top = self.reg_top;
        unsafe {
            if !(*decl).super_.is_null() {
                let super_reg = self.get_expr_local_reg((*decl).super_);
                let super_dest =
                    self.alloc_reg(decl as *mut _, if super_reg < 0 { 1 } else { 0 })?;

                if super_reg >= 0 {
                    self.bytecode
                        .emit_abc(LuauOpcode::LOP_NEWCLASS, dest, super_reg as u8, 0);
                } else {
                    self.compile_expr((*decl).super_, super_dest, false)?;
                    self.bytecode
                        .emit_abc(LuauOpcode::LOP_NEWCLASS, dest, super_dest, 0);
                }
            } else {
                self.bytecode
                    .emit_abc(LuauOpcode::LOP_NEWCLASS, dest, u8::MAX, 0);
            }
            let aux_offset = self.bytecode.emit_label();
            self.bytecode.emit_aux(0xDEADBEEF);
            // C++ builds `shape.className`/`propertyNames`/`methodNames` directly; the port
            // collected names into throwaway vecs and stored an empty default shape, so every
            // class constant dumped `(props: 0, methods: 0)`.
            let mut shape = nux_luau_bytecode::records::class_shape::ClassShape::default();
            let class_name = (*(*decl).name).name;
            let class_name_cid =
                crate::functions::sref_compiler::with_ast_name_bytes(class_name, |bytes| {
                    self.bytecode.add_constant_string_bytes(bytes)
                });
            self.check_constant(class_name_cid, &(*(*decl).name).location)?;
            shape.className = class_name_cid;
            let temp = self.alloc_reg(decl as *mut _, 1)?;
            for member in (*decl).members.as_slice() {
                match member {
                    Variant2::V0(prop) => {
                        let cid = crate::functions::sref_compiler::with_ast_name_bytes(
                            prop.name,
                            |bytes| self.bytecode.add_constant_string_bytes(bytes),
                        );
                        self.check_constant(cid, &prop.name_location)?;
                        shape.propertyNames.push(cid);
                    }
                    Variant2::V1(method) => {
                        self.compile_expr_function(method.function, temp)?;
                        let cid = crate::functions::sref_compiler::with_ast_name_bytes(
                            method.function_name,
                            |bytes| self.bytecode.add_constant_string_bytes(bytes),
                        );
                        self.check_constant(cid, &(*method.function).base.base.location)?;
                        shape.methodNames.push(cid);
                        self.bytecode
                            .emit_abc(LuauOpcode::LOP_NEWCLASSMEMBER, dest, 0, temp);
                        self.bytecode.emit_aux(cid as u32);
                    }
                }
            }
            let class_const = self.bytecode.add_class_shape(shape);
            self.check_constant(class_const, &(*decl).base.base.location)?;
            self.bytecode.patch_aux(aux_offset, class_const);
        }

        self.reg_top = saved_reg_top;
        Ok(())
    }
}
