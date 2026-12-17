use nux_luau_ast::arena::{ExprId, FuncId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VarInit {
    #[default]
    None,
    Expr(ExprId),
    Func(FuncId),
}

impl VarInit {
    #[inline]
    pub const fn is_none(self) -> bool {
        matches!(self, Self::None)
    }

    #[inline]
    pub const fn is_some(self) -> bool {
        !self.is_none()
    }

    #[inline]
    pub const fn as_expr(self) -> Option<ExprId> {
        match self {
            Self::Expr(id) => Some(id),
            _ => None,
        }
    }

    #[inline]
    pub const fn as_func(self) -> Option<FuncId> {
        match self {
            Self::Func(id) => Some(id),
            _ => None,
        }
    }

    #[inline]
    pub const fn from_expr(id: ExprId) -> Self {
        if id.is_some() {
            Self::Expr(id)
        } else {
            Self::None
        }
    }

    #[inline]
    pub const fn from_func(id: FuncId) -> Self {
        if id.is_some() {
            Self::Func(id)
        } else {
            Self::None
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Variable {
    pub(crate) init: VarInit, // initial value of the variable; filled by trackValues
    pub(crate) written: bool, // is the variable ever assigned to? filled by trackValues
    pub(crate) constant: bool, // is the variable's value a compile-time constant? filled by constantFold
}

impl nux_luau_common::records::dense_hash_table::DenseDefault for Variable {
    fn dense_default() -> Self {
        Self::default()
    }
}
