use crate::enums::type_constant_folding::Type;
use crate::records::constant::{Constant, ConstantData};

pub(crate) fn cnum(v: f64) -> Constant {
    Constant {
        r#type: Type::Type_Number,
        string_length: 0,
        data: ConstantData::Number(v),
    }
}
