use crate::arena::{TypeId, TypePackId};

/// Compact 8-byte `Copy` handle representing either a type annotation, a type
/// pack annotation, or an absent slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AstTypeOrPack {
    #[default]
    None,
    Type(TypeId),
    Pack(TypePackId),
}

impl AstTypeOrPack {
    #[inline]
    pub const fn as_type(self) -> Option<TypeId> {
        match self {
            Self::Type(id) if id.is_some() => Some(id),
            _ => None,
        }
    }

    #[inline]
    pub const fn as_type_pack(self) -> Option<TypePackId> {
        match self {
            Self::Pack(id) if id.is_some() => Some(id),
            _ => None,
        }
    }

    #[inline]
    pub const fn type_id(self) -> TypeId {
        match self {
            Self::Type(id) => id,
            _ => TypeId::NONE,
        }
    }

    #[inline]
    pub const fn type_pack_id(self) -> TypePackId {
        match self {
            Self::Pack(id) => id,
            _ => TypePackId::NONE,
        }
    }
}
