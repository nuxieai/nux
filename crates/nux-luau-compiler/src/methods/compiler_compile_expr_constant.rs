use crate::enums::type_constant_folding::Type;
use crate::functions::sref_compiler_alt_c::with_ast_array_bytes;
use crate::records::compiler::Compiler;
use crate::records::constant::Constant;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_expr_constant(
        &mut self,
        node: *mut AstExpr,
        cv: &Constant,
        target: u8,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let location = unsafe { (*node).base.location };
        match cv.r#type {
            Type::Type_Nil => {
                self.bytecode
                    .emit_abc(LuauOpcode::LOP_LOADNIL, target, 0, 0);
            }
            Type::Type_Boolean => {
                let b = cv.data.as_bool();
                self.bytecode
                    .emit_abc(LuauOpcode::LOP_LOADB, target, u8::from(b), 0);
            }
            Type::Type_Number => {
                let d = cv.data.as_number();

                let fits_i16 = (f64::from(i16::MIN)..=f64::from(i16::MAX)).contains(&d)
                    && f64::from(d as i16) == d
                    && !(d == 0.0 && d.is_sign_negative());

                if fits_i16 {
                    self.bytecode
                        .emit_ad(LuauOpcode::LOP_LOADN, target, d as i16);
                } else {
                    let cid = self.bytecode.add_constant_number(d);
                    if cid < 0 {
                        return Err(self.abort_compile(
                            location,
                            format_args!("Exceeded constant limit; simplify the code to compile"),
                        ));
                    }
                    self.emit_load_k(target, cid);
                }
            }
            Type::Type_Integer => {
                let l = cv.data.as_integer64();
                let cid = self.bytecode.add_constant_integer(l);
                if cid < 0 {
                    return Err(self.abort_compile(
                        location,
                        format_args!("Exceeded constant limit; simplify the code to compile"),
                    ));
                }
                self.emit_load_k(target, cid);
            }
            Type::Type_Vectorf => {
                let [x, y, z, w] = cv.data.as_vectorf();
                let cid = self.bytecode.add_constant_vectorf(x, y, z, w);
                if cid < 0 {
                    return Err(self.abort_compile(
                        location,
                        format_args!("Exceeded constant limit; simplify the code to compile"),
                    ));
                }
                self.emit_load_k(target, cid);
            }
            Type::Type_Vectord => {
                let [x, y, z, w] = cv.data.as_vectord();
                let cid = self.bytecode.add_constant_vectord(x, y, z, w);
                if cid < 0 {
                    return Err(self.abort_compile(
                        location,
                        format_args!("Exceeded constant limit; simplify the code to compile"),
                    ));
                }
                self.emit_load_k(target, cid);
            }
            Type::Type_String => {
                let s = cv.get_string();
                let cid = unsafe {
                    with_ast_array_bytes(s, |bytes| self.bytecode.add_constant_string_bytes(bytes))
                };
                if cid < 0 {
                    return Err(self.abort_compile(
                        location,
                        format_args!("Exceeded constant limit; simplify the code to compile"),
                    ));
                }
                self.emit_load_k(target, cid);
            }
            _ => {
                nux_luau_common::macros::luau_assert::LUAU_ASSERT!(false);
            }
        }

        Ok(())
    }
}
