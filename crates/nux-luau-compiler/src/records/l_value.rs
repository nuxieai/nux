use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::location::Location;

use crate::enums::kind::Kind;
use crate::functions::sref_compiler::with_ast_name_bytes;
use crate::records::constant::{ConstStrId, ConstStringPool};

#[derive(Debug, Clone, Copy, Default)]
pub(crate) enum LValueName {
    #[default]
    None,
    AstName(AstName),
    ConstStr(ConstStrId),
}

impl LValueName {
    /// # Safety
    /// Any raw AST name pointer stored in `self` must remain live and valid
    /// for reads for the duration of this call.
    #[inline]
    pub(crate) unsafe fn with_bytes<R>(
        &self,
        const_strings: &ConstStringPool<'_>,
        f: impl FnOnce(&[u8]) -> R,
    ) -> R {
        match *self {
            Self::None => f(&[]),
            Self::AstName(name) => with_ast_name_bytes(name, f),
            Self::ConstStr(id) => f(const_strings.get(id)),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct LValue {
    pub(crate) kind: Kind,
    pub(crate) reg: u8,
    pub(crate) upval: u8,
    pub(crate) index: u8,
    pub(crate) number: u8,
    pub(crate) name: LValueName,
    pub(crate) location: Location,
}

impl Default for LValue {
    fn default() -> Self {
        Self {
            kind: Kind::Kind_Local,
            reg: 0,
            upval: 0,
            index: 0,
            number: 0,
            name: LValueName::None,
            location: Location::default(),
        }
    }
}
