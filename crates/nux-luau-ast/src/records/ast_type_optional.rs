use crate::arena::TypeId;

#[derive(Debug, Clone, Copy)]
pub struct AstTypeOptional {
    pub type_: TypeId,
}
