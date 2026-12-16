use crate::enums::bc_imm_kind::BcImmKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BcImm {
    pub kind: BcImmKind,
    pub value: BcImmValue,
}

impl Default for BcImm {
    fn default() -> Self {
        Self {
            kind: BcImmKind::Int,
            value: BcImmValue::Int(0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BcImmValue {
    Boolean(bool),
    Int(i32),
    Import(u32),
}

impl BcImmValue {
    #[inline]
    pub fn default_for_kind(kind: BcImmKind) -> Self {
        match kind {
            BcImmKind::Boolean => Self::Boolean(false),
            BcImmKind::Int => Self::Int(0),
            BcImmKind::Import => Self::Import(0),
        }
    }

    #[inline]
    pub fn as_bool(self) -> bool {
        match self {
            Self::Boolean(v) => v,
            _ => false,
        }
    }

    #[inline]
    pub fn as_int(self) -> i32 {
        match self {
            Self::Int(v) => v,
            _ => 0,
        }
    }

    #[inline]
    pub fn as_import(self) -> u32 {
        match self {
            Self::Import(v) => v,
            _ => 0,
        }
    }
}
