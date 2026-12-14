use crate::records::compiler::Compiler;
use alloc::vec::Vec;
use nuxie_luau_ast::records::ast_stat_class::AstStatClass;
use nuxie_luau_common::enums::luau_opcode::LuauOpcode;
use nuxie_luau_common::macros::luau_assert::LUAU_ASSERT;
use nuxie_luau_common::records::variant::Variant2;

impl Compiler {
    pub fn compile_class_declaration(&mut self, decl: *mut AstStatClass) {
        let class_local = self.class_locals.find(&unsafe { (*(*decl).name).name });
        LUAU_ASSERT!(class_local.is_some());
        let dest_reg = self.get_local_reg(*class_local.unwrap());
        LUAU_ASSERT!(dest_reg >= 0);
        let dest = dest_reg as u8;
        if nuxie_luau_common::FFlag::LuauExportValueSyntax.get() && unsafe { (*decl).exported } {
            self.ensure_export_table(decl as *mut _);
            *self
                .exports
                .exported_classes
                .get_or_insert(unsafe { (*decl).name }) = dest;
        }
        // C++ `RegScope _(this)` after pushLocal: reclaims the transient `temp` register on
        // scope exit so it doesn't leak past the declaration (the port had dropped this).
        let _rs = self.reg_scope_compiler();
        unsafe {
            if !(*decl).super_.is_null() {
                let super_reg = self.get_expr_local_reg((*decl).super_);
                let super_dest = self.alloc_reg(decl as *mut _, if super_reg < 0 { 1 } else { 0 });

                if super_reg >= 0 {
                    (*self.bytecode).emit_abc(LuauOpcode::LOP_NEWCLASS, dest, super_reg as u8, 0);
                } else {
                    self.compile_expr((*decl).super_, super_dest, false);
                    (*self.bytecode).emit_abc(LuauOpcode::LOP_NEWCLASS, dest, super_dest, 0);
                }
            } else {
                (*self.bytecode).emit_abc(LuauOpcode::LOP_NEWCLASS, dest, u8::MAX, 0);
            }
            let aux_offset = (*self.bytecode).emit_label();
            (*self.bytecode).emit_aux(0xDEADBEEF);
            // C++ builds `shape.className`/`propertyNames`/`methodNames` directly; the port
            // collected names into throwaway vecs and stored an empty default shape, so every
            // class constant dumped `(props: 0, methods: 0)`.
            let mut shape = nuxie_luau_bytecode::records::class_shape::ClassShape::default();
            let class_name = (*(*decl).name).name;
            let class_name_cid = (*self.bytecode)
                .add_constant_string(crate::functions::sref_compiler::sref_ast_name(class_name));
            self.check_constant(class_name_cid, &(*(*decl).name).location);
            shape.className = class_name_cid;
            let temp = self.alloc_reg(decl as *mut _, 1);
            for member in (*decl).members.as_slice() {
                match member {
                    Variant2::V0(prop) => {
                        let cid = (*self.bytecode).add_constant_string(
                            crate::functions::sref_compiler::sref_ast_name(prop.name),
                        );
                        self.check_constant(cid, &prop.name_location);
                        shape.propertyNames.push(cid);
                    }
                    Variant2::V1(method) => {
                        self.compile_expr_function(method.function, temp);
                        let cid = (*self.bytecode).add_constant_string(
                            crate::functions::sref_compiler::sref_ast_name(method.function_name),
                        );
                        self.check_constant(cid, &(*method.function).base.base.location);
                        shape.methodNames.push(cid);
                        (*self.bytecode).emit_abc(LuauOpcode::LOP_NEWCLASSMEMBER, dest, 0, temp);
                        (*self.bytecode).emit_aux(cid as u32);
                    }
                }
            }
            let class_const = (*self.bytecode).add_class_shape(shape);
            self.check_constant(class_const, &(*decl).base.base.location);
            (*self.bytecode).patch_aux(aux_offset, class_const);
        }
    }
}
