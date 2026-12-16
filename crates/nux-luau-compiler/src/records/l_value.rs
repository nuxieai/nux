use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_ast::records::location::Location;

use crate::enums::kind::Kind;
use crate::records::constant::{ConstStrId, ConstStringPool};

#[derive(Debug, Clone, Copy, Default)]
pub(crate) enum LValueName {
    #[default]
    None,
    AstName(AstName),
    ConstStr(ConstStrId),
}

impl LValueName {
    #[inline]
    pub(crate) fn as_bytes<'a>(
        &self,
        names: &'a AstNameTable,
        const_strings: &'a ConstStringPool<'_>,
    ) -> &'a [u8] {
        match *self {
            Self::None => &[],
            Self::AstName(name) => names.as_bytes(name),
            Self::ConstStr(id) => const_strings.get(id),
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
