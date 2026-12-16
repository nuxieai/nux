use crate::records::compiler::Compiler;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn are_locals_captured(&self, start: usize) -> bool {
        LUAU_ASSERT!(start <= self.local_stack.len());

        for &local in self.local_stack.get(start..).unwrap_or(&[]) {
            let l = self.locals.find(&local);
            LUAU_ASSERT!(l.is_some());

            if l.is_some_and(|l| l.captured) {
                return true;
            }
        }

        false
    }
}
