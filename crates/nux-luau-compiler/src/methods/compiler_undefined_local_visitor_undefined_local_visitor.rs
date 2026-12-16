use crate::records::compiler::Compiler;
use crate::records::undefined_local_visitor::UndefinedLocalVisitor;
use nux_luau_common::records::dense_hash_set::DenseHashSet;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn undefined_local_visitor_undefined_local_visitor(
        &self,
    ) -> UndefinedLocalVisitor<'_, 'a, 'enc> {
        UndefinedLocalVisitor {
            self_: self,
            undef: core::ptr::null_mut(),
            locals: DenseHashSet::new(core::ptr::null_mut()),
        }
    }
}
