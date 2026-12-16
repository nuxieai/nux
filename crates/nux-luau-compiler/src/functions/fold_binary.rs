use nux_luau_ast::records::ast_expr_binary::AstExprBinaryOp;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

use crate::enums::type_constant_folding::Type;
use crate::functions::constants_equal::constants_equal;
use crate::records::constant::{ConstStringPool, Constant, ConstantData};

pub fn fold_binary(
    result: &mut Constant,
    op: AstExprBinaryOp,
    la: &Constant,
    ra: &Constant,
    const_strings: &mut ConstStringPool<'_>,
) {
    const K_CONSTANT_FOLD_STRING_LIMIT: u32 = 4096;

    match op {
        AstExprBinaryOp::Add => {
            if la.r#type == Type::Type_Number && ra.r#type == Type::Type_Number {
                result.r#type = Type::Type_Number;
                result.data = ConstantData::Number(la.data.as_number() + ra.data.as_number());
            } else if la.r#type == Type::Type_Vectorf && ra.r#type == Type::Type_Vectorf {
                let [l0, l1, l2, l3] = la.data.as_vectorf();
                let [r0, r1, r2, r3] = ra.data.as_vectorf();
                result.r#type = Type::Type_Vectorf;
                result.data = ConstantData::Vectorf([l0 + r0, l1 + r1, l2 + r2, l3 + r3]);
            } else if la.r#type == Type::Type_Vectord && ra.r#type == Type::Type_Vectord {
                let [l0, l1, l2, l3] = la.data.as_vectord();
                let [r0, r1, r2, r3] = ra.data.as_vectord();
                result.r#type = Type::Type_Vectord;
                result.data = ConstantData::Vectord([l0 + r0, l1 + r1, l2 + r2, l3 + r3]);
            }
        }
        AstExprBinaryOp::Sub => {
            if la.r#type == Type::Type_Number && ra.r#type == Type::Type_Number {
                result.r#type = Type::Type_Number;
                result.data = ConstantData::Number(la.data.as_number() - ra.data.as_number());
            } else if la.r#type == Type::Type_Vectorf && ra.r#type == Type::Type_Vectorf {
                let [l0, l1, l2, l3] = la.data.as_vectorf();
                let [r0, r1, r2, r3] = ra.data.as_vectorf();
                result.r#type = Type::Type_Vectorf;
                result.data = ConstantData::Vectorf([l0 - r0, l1 - r1, l2 - r2, l3 - r3]);
            } else if la.r#type == Type::Type_Vectord && ra.r#type == Type::Type_Vectord {
                let [l0, l1, l2, l3] = la.data.as_vectord();
                let [r0, r1, r2, r3] = ra.data.as_vectord();
                result.r#type = Type::Type_Vectord;
                result.data = ConstantData::Vectord([l0 - r0, l1 - r1, l2 - r2, l3 - r3]);
            }
        }
        AstExprBinaryOp::Mul => {
            if la.r#type == Type::Type_Number && ra.r#type == Type::Type_Number {
                result.r#type = Type::Type_Number;
                result.data = ConstantData::Number(la.data.as_number() * ra.data.as_number());
            } else if la.r#type == Type::Type_Vectorf && ra.r#type == Type::Type_Vectorf {
                let [l0, l1, l2, l3] = la.data.as_vectorf();
                let [r0, r1, r2, r3] = ra.data.as_vectorf();
                let had_w = l3 != 0.0 || r3 != 0.0;
                let result_w = l3 * r3;
                if result_w == 0.0 || had_w {
                    result.r#type = Type::Type_Vectorf;
                    result.data = ConstantData::Vectorf([l0 * r0, l1 * r1, l2 * r2, result_w]);
                }
            } else if la.r#type == Type::Type_Number && ra.r#type == Type::Type_Vectorf {
                let ln = la.data.as_number() as f32;
                let [r0, r1, r2, r3] = ra.data.as_vectorf();
                let had_w = r3 != 0.0;
                let result_w = ln * r3;
                if result_w == 0.0 || had_w {
                    result.r#type = Type::Type_Vectorf;
                    result.data = ConstantData::Vectorf([ln * r0, ln * r1, ln * r2, result_w]);
                }
            } else if la.r#type == Type::Type_Vectorf && ra.r#type == Type::Type_Number {
                let [l0, l1, l2, l3] = la.data.as_vectorf();
                let rn = ra.data.as_number() as f32;
                let had_w = l3 != 0.0;
                let result_w = l3 * rn;
                if result_w == 0.0 || had_w {
                    result.r#type = Type::Type_Vectorf;
                    result.data = ConstantData::Vectorf([l0 * rn, l1 * rn, l2 * rn, result_w]);
                }
            } else if la.r#type == Type::Type_Vectord && ra.r#type == Type::Type_Vectord {
                let [l0, l1, l2, l3] = la.data.as_vectord();
                let [r0, r1, r2, r3] = ra.data.as_vectord();
                let had_w = l3 != 0.0 || r3 != 0.0;
                let result_w = l3 * r3;
                if result_w == 0.0 || had_w {
                    result.r#type = Type::Type_Vectord;
                    result.data = ConstantData::Vectord([l0 * r0, l1 * r1, l2 * r2, result_w]);
                }
            } else if la.r#type == Type::Type_Number && ra.r#type == Type::Type_Vectord {
                let ln = la.data.as_number();
                let [r0, r1, r2, r3] = ra.data.as_vectord();
                let had_w = r3 != 0.0;
                let result_w = ln * r3;
                if result_w == 0.0 || had_w {
                    result.r#type = Type::Type_Vectord;
                    result.data = ConstantData::Vectord([ln * r0, ln * r1, ln * r2, result_w]);
                }
            } else if la.r#type == Type::Type_Vectord && ra.r#type == Type::Type_Number {
                let [l0, l1, l2, l3] = la.data.as_vectord();
                let rn = ra.data.as_number();
                let had_w = l3 != 0.0;
                let result_w = l3 * rn;
                if result_w == 0.0 || had_w {
                    result.r#type = Type::Type_Vectord;
                    result.data = ConstantData::Vectord([l0 * rn, l1 * rn, l2 * rn, result_w]);
                }
            }
        }
        AstExprBinaryOp::Div => {
            if la.r#type == Type::Type_Number && ra.r#type == Type::Type_Number {
                result.r#type = Type::Type_Number;
                result.data = ConstantData::Number(la.data.as_number() / ra.data.as_number());
            } else if la.r#type == Type::Type_Vectorf && ra.r#type == Type::Type_Vectorf {
                let [l0, l1, l2, l3] = la.data.as_vectorf();
                let [r0, r1, r2, r3] = ra.data.as_vectorf();
                let had_w = l3 != 0.0 || r3 != 0.0;
                let result_w = l3 / r3;
                if result_w == 0.0 || had_w {
                    result.r#type = Type::Type_Vectorf;
                    result.data = ConstantData::Vectorf([l0 / r0, l1 / r1, l2 / r2, result_w]);
                }
            } else if la.r#type == Type::Type_Number && ra.r#type == Type::Type_Vectorf {
                let ln = la.data.as_number() as f32;
                let [r0, r1, r2, r3] = ra.data.as_vectorf();
                let had_w = r3 != 0.0;
                let result_w = ln / r3;
                if result_w == 0.0 || had_w {
                    result.r#type = Type::Type_Vectorf;
                    result.data = ConstantData::Vectorf([ln / r0, ln / r1, ln / r2, result_w]);
                }
            } else if la.r#type == Type::Type_Vectorf && ra.r#type == Type::Type_Number {
                let [l0, l1, l2, l3] = la.data.as_vectorf();
                let rn = ra.data.as_number() as f32;
                let had_w = l3 != 0.0;
                let result_w = l3 / rn;
                if result_w == 0.0 || had_w {
                    result.r#type = Type::Type_Vectorf;
                    result.data = ConstantData::Vectorf([l0 / rn, l1 / rn, l2 / rn, result_w]);
                }
            } else if la.r#type == Type::Type_Vectord && ra.r#type == Type::Type_Vectord {
                let [l0, l1, l2, l3] = la.data.as_vectord();
                let [r0, r1, r2, r3] = ra.data.as_vectord();
                let had_w = l3 != 0.0 || r3 != 0.0;
                let result_w = l3 / r3;
                if result_w == 0.0 || had_w {
                    result.r#type = Type::Type_Vectord;
                    result.data = ConstantData::Vectord([l0 / r0, l1 / r1, l2 / r2, result_w]);
                }
            } else if la.r#type == Type::Type_Number && ra.r#type == Type::Type_Vectord {
                let ln = la.data.as_number();
                let [r0, r1, r2, r3] = ra.data.as_vectord();
                let had_w = r3 != 0.0;
                let result_w = ln / r3;
                if result_w == 0.0 || had_w {
                    result.r#type = Type::Type_Vectord;
                    result.data = ConstantData::Vectord([ln / r0, ln / r1, ln / r2, result_w]);
                }
            } else if la.r#type == Type::Type_Vectord && ra.r#type == Type::Type_Number {
                let [l0, l1, l2, l3] = la.data.as_vectord();
                let rn = ra.data.as_number();
                let had_w = l3 != 0.0;
                let result_w = l3 / rn;
                if result_w == 0.0 || had_w {
                    result.r#type = Type::Type_Vectord;
                    result.data = ConstantData::Vectord([l0 / rn, l1 / rn, l2 / rn, result_w]);
                }
            }
        }
        AstExprBinaryOp::FloorDiv => {
            if la.r#type == Type::Type_Number && ra.r#type == Type::Type_Number {
                result.r#type = Type::Type_Number;
                result.data =
                    ConstantData::Number((la.data.as_number() / ra.data.as_number()).floor());
            } else if la.r#type == Type::Type_Vectorf && ra.r#type == Type::Type_Vectorf {
                let [l0, l1, l2, l3] = la.data.as_vectorf();
                let [r0, r1, r2, r3] = ra.data.as_vectorf();
                let had_w = l3 != 0.0 || r3 != 0.0;
                let result_w = (l3 / r3).floor();
                if result_w == 0.0 || had_w {
                    result.r#type = Type::Type_Vectorf;
                    result.data = ConstantData::Vectorf([
                        (l0 / r0).floor(),
                        (l1 / r1).floor(),
                        (l2 / r2).floor(),
                        result_w,
                    ]);
                }
            } else if la.r#type == Type::Type_Number && ra.r#type == Type::Type_Vectorf {
                let ln = la.data.as_number() as f32;
                let [r0, r1, r2, r3] = ra.data.as_vectorf();
                let had_w = r3 != 0.0;
                let result_w = (ln / r3).floor();
                if result_w == 0.0 || had_w {
                    result.r#type = Type::Type_Vectorf;
                    result.data = ConstantData::Vectorf([
                        (ln / r0).floor(),
                        (ln / r1).floor(),
                        (ln / r2).floor(),
                        result_w,
                    ]);
                }
            } else if la.r#type == Type::Type_Vectorf && ra.r#type == Type::Type_Number {
                let [l0, l1, l2, l3] = la.data.as_vectorf();
                let rn = ra.data.as_number() as f32;
                let had_w = l3 != 0.0;
                let result_w = (l3 / rn).floor();
                if result_w == 0.0 || had_w {
                    result.r#type = Type::Type_Vectorf;
                    result.data = ConstantData::Vectorf([
                        (l0 / rn).floor(),
                        (l1 / rn).floor(),
                        (l2 / rn).floor(),
                        result_w,
                    ]);
                }
            } else if la.r#type == Type::Type_Vectord && ra.r#type == Type::Type_Vectord {
                let [l0, l1, l2, l3] = la.data.as_vectord();
                let [r0, r1, r2, r3] = ra.data.as_vectord();
                let had_w = l3 != 0.0 || r3 != 0.0;
                let result_w = (l3 / r3).floor();
                if result_w == 0.0 || had_w {
                    result.r#type = Type::Type_Vectord;
                    result.data = ConstantData::Vectord([
                        (l0 / r0).floor(),
                        (l1 / r1).floor(),
                        (l2 / r2).floor(),
                        result_w,
                    ]);
                }
            } else if la.r#type == Type::Type_Number && ra.r#type == Type::Type_Vectord {
                let ln = la.data.as_number();
                let [r0, r1, r2, r3] = ra.data.as_vectord();
                let had_w = r3 != 0.0;
                let result_w = (ln / r3).floor();
                if result_w == 0.0 || had_w {
                    result.r#type = Type::Type_Vectord;
                    result.data = ConstantData::Vectord([
                        (ln / r0).floor(),
                        (ln / r1).floor(),
                        (ln / r2).floor(),
                        result_w,
                    ]);
                }
            } else if la.r#type == Type::Type_Vectord && ra.r#type == Type::Type_Number {
                let [l0, l1, l2, l3] = la.data.as_vectord();
                let rn = ra.data.as_number();
                let had_w = l3 != 0.0;
                let result_w = (l3 / rn).floor();
                if result_w == 0.0 || had_w {
                    result.r#type = Type::Type_Vectord;
                    result.data = ConstantData::Vectord([
                        (l0 / rn).floor(),
                        (l1 / rn).floor(),
                        (l2 / rn).floor(),
                        result_w,
                    ]);
                }
            }
        }
        AstExprBinaryOp::Mod => {
            if la.r#type == Type::Type_Number && ra.r#type == Type::Type_Number {
                let ln = la.data.as_number();
                let rn = ra.data.as_number();
                result.r#type = Type::Type_Number;
                result.data = ConstantData::Number(ln - (ln / rn).floor() * rn);
            }
        }
        AstExprBinaryOp::Pow => {
            if la.r#type == Type::Type_Number && ra.r#type == Type::Type_Number {
                result.r#type = Type::Type_Number;
                result.data = ConstantData::Number(la.data.as_number().powf(ra.data.as_number()));
            }
        }
        AstExprBinaryOp::Concat => {
            if la.r#type == Type::Type_String
                && ra.r#type == Type::Type_String
                && la.string_len().saturating_add(ra.string_len()) <= K_CONSTANT_FOLD_STRING_LIMIT
            {
                if let Some(id) = const_strings.concat(la.as_const_str(), ra.as_const_str()) {
                    result.r#type = Type::Type_String;
                    result.data = ConstantData::String(id);
                }
            }
        }
        AstExprBinaryOp::CompareNe => {
            if la.r#type != Type::Type_Unknown && ra.r#type != Type::Type_Unknown {
                result.r#type = Type::Type_Boolean;
                result.data = ConstantData::Boolean(!constants_equal(la, ra, const_strings));
            }
        }
        AstExprBinaryOp::CompareEq => {
            if la.r#type != Type::Type_Unknown && ra.r#type != Type::Type_Unknown {
                result.r#type = Type::Type_Boolean;
                result.data = ConstantData::Boolean(constants_equal(la, ra, const_strings));
            }
        }
        AstExprBinaryOp::CompareLt => {
            if la.r#type == Type::Type_Number && ra.r#type == Type::Type_Number {
                result.r#type = Type::Type_Boolean;
                result.data = ConstantData::Boolean(la.data.as_number() < ra.data.as_number());
            }
        }
        AstExprBinaryOp::CompareLe => {
            if la.r#type == Type::Type_Number && ra.r#type == Type::Type_Number {
                result.r#type = Type::Type_Boolean;
                result.data = ConstantData::Boolean(la.data.as_number() <= ra.data.as_number());
            }
        }
        AstExprBinaryOp::CompareGt => {
            if la.r#type == Type::Type_Number && ra.r#type == Type::Type_Number {
                result.r#type = Type::Type_Boolean;
                result.data = ConstantData::Boolean(la.data.as_number() > ra.data.as_number());
            }
        }
        AstExprBinaryOp::CompareGe => {
            if la.r#type == Type::Type_Number && ra.r#type == Type::Type_Number {
                result.r#type = Type::Type_Boolean;
                result.data = ConstantData::Boolean(la.data.as_number() >= ra.data.as_number());
            }
        }
        AstExprBinaryOp::And => {
            if la.r#type != Type::Type_Unknown {
                *result = if la.is_truthful() { *ra } else { *la };
            }
        }
        AstExprBinaryOp::Or => {
            if la.r#type != Type::Type_Unknown {
                *result = if la.is_truthful() { *la } else { *ra };
            }
        }
        _ => {
            LUAU_ASSERT!(false);
        }
    }
}
