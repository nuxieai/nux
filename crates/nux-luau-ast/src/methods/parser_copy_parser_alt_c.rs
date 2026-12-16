use crate::records::ast_array::AstArray;
use crate::records::parser::Parser;

#[allow(non_snake_case)]
impl Parser<'_, '_> {
    pub fn copy_initializer_list_t<T: Clone>(&mut self, data: &[T]) -> AstArray<T> {
        self.copy_slice(data)
    }
}
