use crate::enums::type_constant_folding::Type;
use crate::functions::cvar::cvar;
use crate::records::constant::{ConstStrId, ConstStringPool, Constant, ConstantData};

#[inline]
pub(crate) fn cstring_empty() -> Constant {
    Constant {
        r#type: Type::Type_String,
        data: ConstantData::String(ConstStrId::EMPTY),
    }
}

#[inline]
pub(crate) fn cstring_bytes(const_strings: &mut ConstStringPool<'_>, bytes: &[u8]) -> Constant {
    match const_strings.intern_bytes(bytes) {
        Some(id) => Constant {
            r#type: Type::Type_String,
            data: ConstantData::String(id),
        },
        None => cvar(),
    }
}
