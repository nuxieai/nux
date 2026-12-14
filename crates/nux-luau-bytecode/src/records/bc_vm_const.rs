use crate::enums::bc_vm_const_kind::BcVmConstKind;
use alloc::sync::Arc;

#[derive(Debug, Clone)]
pub struct BcVmConst {
    pub kind: BcVmConstKind,
    pub value: BcVmConstValue,
}

impl PartialEq for BcVmConst {
    fn eq(&self, rhs: &Self) -> bool {
        if self.kind != rhs.kind {
            return false;
        }

        match (&self.value, &rhs.value) {
            (BcVmConstValue::Nil, BcVmConstValue::Nil) => true,
            (BcVmConstValue::Boolean(a), BcVmConstValue::Boolean(b)) => a == b,
            (BcVmConstValue::Number(a), BcVmConstValue::Number(b)) => a == b,
            (BcVmConstValue::Vectorf(a), BcVmConstValue::Vectorf(b)) => a == b,
            (BcVmConstValue::Vectord(a), BcVmConstValue::Vectord(b)) => a == b,
            (BcVmConstValue::String(a), BcVmConstValue::String(b)) => a == b,
            (BcVmConstValue::Import(a), BcVmConstValue::Import(b)) => a == b,
            (BcVmConstValue::Table(a), BcVmConstValue::Table(b)) => a == b,
            (BcVmConstValue::Closure(a), BcVmConstValue::Closure(b)) => a == b,
            (BcVmConstValue::Integer(a), BcVmConstValue::Integer(b)) => a == b,
            (BcVmConstValue::ClassShape(a), BcVmConstValue::ClassShape(b)) => a == b,
            _ => false,
        }
    }
}

#[derive(Debug, Clone)]
pub enum BcVmConstValue {
    Nil,
    Boolean(bool),
    Number(f64),
    Vectorf([f32; 4]),
    Vectord([f64; 4]),
    String(Arc<[u8]>),
    Import(u32),
    Table(u32),
    Closure(u32),
    Integer(i64),
    ClassShape(u32),
}

impl BcVmConstValue {
    #[inline]
    pub fn as_bool(&self) -> bool {
        match *self {
            Self::Boolean(v) => v,
            _ => false,
        }
    }

    #[inline]
    pub fn as_number(&self) -> f64 {
        match *self {
            Self::Number(v) => v,
            _ => 0.0,
        }
    }

    #[inline]
    pub fn as_vectorf(&self) -> [f32; 4] {
        match *self {
            Self::Vectorf(v) => v,
            _ => [0.0; 4],
        }
    }

    #[inline]
    pub fn as_vectord(&self) -> [f64; 4] {
        match *self {
            Self::Vectord(v) => v,
            _ => [0.0; 4],
        }
    }

    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            Self::String(v) => v.as_ref(),
            _ => &[],
        }
    }

    #[inline]
    pub fn as_arc_bytes(&self) -> Option<&Arc<[u8]>> {
        match self {
            Self::String(v) => Some(v),
            _ => None,
        }
    }

    #[inline]
    pub fn as_import(&self) -> u32 {
        match *self {
            Self::Import(v) => v,
            _ => 0,
        }
    }

    #[inline]
    pub fn as_table(&self) -> u32 {
        match *self {
            Self::Table(v) => v,
            _ => 0,
        }
    }

    #[inline]
    pub fn as_closure(&self) -> u32 {
        match *self {
            Self::Closure(v) => v,
            _ => 0,
        }
    }

    #[inline]
    pub fn as_integer(&self) -> i64 {
        match *self {
            Self::Integer(v) => v,
            _ => 0,
        }
    }

    #[inline]
    pub fn as_class_shape(&self) -> u32 {
        match *self {
            Self::ClassShape(v) => v,
            _ => 0,
        }
    }
}
