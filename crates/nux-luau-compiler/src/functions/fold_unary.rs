use crate::enums::type_constant_folding::Type;
use crate::records::constant::{Constant, ConstantData};
use nux_luau_ast::records::ast_expr_unary::AstExprUnaryOp;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

pub fn fold_unary(result: &mut Constant, op: AstExprUnaryOp, arg: &Constant) {
    match op {
        AstExprUnaryOp::Not => {
            if arg.r#type != Type::Type_Unknown {
                result.r#type = Type::Type_Boolean;
                result.data = ConstantData::Boolean(!arg.is_truthful());
            }
        }
        AstExprUnaryOp::Minus => {
            if arg.r#type == Type::Type_Number {
                result.r#type = Type::Type_Number;
                result.data = ConstantData::Number(-arg.data.as_number());
            } else if arg.r#type == Type::Type_Vectorf {
                let v = arg.data.as_vectorf();
                result.r#type = Type::Type_Vectorf;
                result.data = ConstantData::Vectorf([-v[0], -v[1], -v[2], -v[3]]);
            } else if arg.r#type == Type::Type_Vectord {
                let v = arg.data.as_vectord();
                result.r#type = Type::Type_Vectord;
                result.data = ConstantData::Vectord([-v[0], -v[1], -v[2], -v[3]]);
            }
        }
        AstExprUnaryOp::Len => {
            if arg.r#type == Type::Type_String {
                result.r#type = Type::Type_Number;
                result.data = ConstantData::Number(f64::from(arg.string_len()));
            }
        }
        _ => {
            LUAU_ASSERT!(false);
        }
    }
}
