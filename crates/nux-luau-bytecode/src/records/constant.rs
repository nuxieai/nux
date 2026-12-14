#[allow(non_camel_case_types)]
use crate::enums::r#type::Type;

#[derive(Debug, Clone, Copy)]
pub struct Constant {
    pub(crate) r#type: Type,
    pub(crate) value: ConstantValue,
}

#[derive(Debug, Clone, Copy)]
pub enum ConstantValue {
    Nil,
    Boolean(bool),
    Number(f64),
    Integer64(i64),
    Vectorf([f32; 4]),
    Vectord([f64; 4]),
    String(u32),
    Import(u32),
    Table(u32),
    Closure(u32),
    ClassShape(u32),
}

impl ConstantValue {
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
    pub(crate) fn as_string(self) -> u32 {
        match self {
            Self::String(v) => v,
            _ => 0,
        }
    }

    #[inline]
    pub(crate) fn as_import(self) -> u32 {
        match self {
            Self::Import(v) => v,
            _ => 0,
        }
    }

    #[inline]
    pub(crate) fn as_table(self) -> u32 {
        match self {
            Self::Table(v) => v,
            _ => 0,
        }
    }

    #[inline]
    pub(crate) fn as_closure(self) -> u32 {
        match self {
            Self::Closure(v) => v,
            _ => 0,
        }
    }

    #[inline]
    pub(crate) fn as_class_shape(self) -> u32 {
        match self {
            Self::ClassShape(v) => v,
            _ => 0,
        }
    }
}
