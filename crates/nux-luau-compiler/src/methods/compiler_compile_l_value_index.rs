use crate::enums::kind::Kind;
use crate::enums::type_constant_folding::Type;
use crate::records::compiler::Compiler;
use crate::records::l_value::{LValue, LValueName};
use nux_luau_ast::records::ast_expr::AstExpr;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_l_value_index(
        &mut self,
        reg: u8,
        index: *mut AstExpr,
    ) -> Result<LValue, crate::records::compiler::CompileAbort> {
        let location = unsafe { (*index).base.location };
        let cv = self.get_constant(index);
        Ok(
            if cv.r#type == Type::Type_Number && {
                let value_number = cv.data.as_number();
                (1.0..=256.0).contains(&value_number)
                    && (value_number as i32) as f64 == value_number
            } {
                let value_number = cv.data.as_number();
                LValue {
                    kind: Kind::Kind_IndexNumber,
                    reg,
                    upval: 0,
                    index: 0,
                    number: (value_number as i32).wrapping_sub(1) as u8,
                    name: Default::default(),
                    location,
                }
            } else if cv.r#type == Type::Type_String {
                LValue {
                    kind: Kind::Kind_IndexName,
                    reg,
                    upval: 0,
                    index: 0,
                    number: 0,
                    // Preserves the full byte slice (including embedded NULs) from
                    // the compiler's constant string pool.
                    name: LValueName::ConstStr(cv.as_const_str()),
                    location,
                }
            } else {
                LValue {
                    kind: Kind::Kind_IndexExpr,
                    reg,
                    upval: 0,
                    index: self.compile_expr_auto(index)?,
                    number: 0,
                    name: Default::default(),
                    location,
                }
            },
        )
    }
}
