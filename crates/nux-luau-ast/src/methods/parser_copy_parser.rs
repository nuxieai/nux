use crate::records::allocator::Allocator;
use crate::records::ast_array::AstArray;
use crate::records::parser::Parser;

pub(crate) fn copy_slice_with_allocator<T: Clone>(
    allocator: *mut Allocator,
    data: &[T],
) -> AstArray<T> {
    let size = data.len();
    let mut result = AstArray {
        data: core::ptr::null_mut(),
        size,
    };

    if size == 0 {
        return result;
    }

    unsafe {
        // allocator is a *mut Allocator in the Parser struct
        let storage = Allocator::allocate(
            &mut *allocator,
            core::mem::size_of::<T>().saturating_mul(size),
        ) as *mut T;

        result.data = storage;

        // The C++ implementation uses placement new with the copy constructor.
        // In Rust, for types that are Clone, we can use ptr::write with clone().
        // Since Luau AST nodes/types in this context are POD-like or managed by the arena
        // and don't have destructors (as noted in the C++ comment), this is a safe mapping.
        for (i, src) in data.iter().enumerate() {
            core::ptr::write(result.data.add(i), src.clone());
        }
    }

    result
}

impl Parser<'_, '_> {
    pub(crate) fn copy_slice<T: Clone>(&mut self, data: &[T]) -> AstArray<T> {
        copy_slice_with_allocator(self.allocator, data)
    }
}
