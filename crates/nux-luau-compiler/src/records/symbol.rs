use nux_luau_ast::arena::{AstArena, LocalId};
use nux_luau_ast::records::ast_name::AstName;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Symbol {
    pub local: LocalId,
    pub global: AstName,
}

impl Symbol {
    pub fn new() -> Self {
        Self {
            local: LocalId::NONE,
            global: AstName::new(),
        }
    }

    pub fn from_local(local: LocalId) -> Self {
        Self {
            local,
            global: AstName::new(),
        }
    }

    pub fn from_global(global: AstName) -> Self {
        Self {
            local: LocalId::NONE,
            global,
        }
    }

    pub fn ast_name(&self, arena: &AstArena) -> AstName {
        if let Some(local) = arena.local(self.local) {
            local.name
        } else {
            nux_luau_common::LUAU_ASSERT!(!self.global.is_empty());
            self.global
        }
    }
}

impl Default for Symbol {
    fn default() -> Self {
        Self::new()
    }
}

impl nux_luau_common::records::dense_hash_table::DenseDefault for Symbol {
    fn dense_default() -> Self {
        Self::default()
    }
}
