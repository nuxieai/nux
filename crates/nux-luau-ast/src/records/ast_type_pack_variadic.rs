use crate::arena::TypeId;

#[derive(Debug, Clone, Copy)]
pub struct AstTypePackVariadic {
    pub variadic_type: TypeId,
}
