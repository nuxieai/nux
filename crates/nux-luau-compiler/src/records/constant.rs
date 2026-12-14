use crate::enums::type_constant_folding::Type;

#[derive(Debug, Clone, Copy)]
pub struct Constant {
    pub(crate) r#type: Type,
    pub(crate) string_length: core::ffi::c_uint,
    pub(crate) data: ConstantData,
}

#[derive(Debug, Clone, Copy)]
pub enum ConstantData {
    None,
    Boolean(bool),
    Number(f64),
    Integer64(i64),
    Vectorf([f32; 4]),
    Vectord([f64; 4]),
    Table(usize),
    String(*const core::ffi::c_char),
}

impl ConstantData {
    #[inline]
    pub(crate) fn as_bool(self) -> bool {
        match self {
            Self::Boolean(v) => v,
            _ => false,
        }
    }

    #[inline]
    pub(crate) fn as_number(self) -> f64 {
        match self {
            Self::Number(v) => v,
            _ => 0.0,
        }
    }

    #[inline]
    pub(crate) fn as_integer64(self) -> i64 {
        match self {
            Self::Integer64(v) => v,
            _ => 0,
        }
    }

    #[inline]
    pub(crate) fn as_vectorf(self) -> [f32; 4] {
        match self {
            Self::Vectorf(v) => v,
            _ => [0.0; 4],
        }
    }

    #[inline]
    pub(crate) fn as_vectord(self) -> [f64; 4] {
        match self {
            Self::Vectord(v) => v,
            _ => [0.0; 4],
        }
    }

    #[inline]
    pub(crate) fn as_table(self) -> usize {
        match self {
            Self::Table(v) => v,
            _ => 0,
        }
    }

    #[inline]
    pub(crate) fn as_string(self) -> *const core::ffi::c_char {
        match self {
            Self::String(v) => v,
            _ => core::ptr::null(),
        }
    }
}

impl nux_luau_common::records::dense_hash_table::DenseDefault for Constant {
    fn dense_default() -> Self {
        Self::default()
    }
}

impl Default for Constant {
    fn default() -> Self {
        Self {
            r#type: Type::Type_Unknown,
            string_length: 0,
            data: ConstantData::None,
        }
    }
}

impl Default for ConstantData {
    fn default() -> Self {
        Self::None
    }
}
