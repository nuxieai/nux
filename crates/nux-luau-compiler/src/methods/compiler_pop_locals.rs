use crate::functions::sref_compiler::with_ast_name_bytes;
use crate::records::compiler::Compiler;
use nux_luau_common::enums::luau_bytecode_type::LBC_TYPE_ANY;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn pop_locals(&mut self, start: usize) {
        LUAU_ASSERT!(start <= self.local_stack.len());

        for (offset, &local) in self
            .local_stack
            .get(start..)
            .unwrap_or(&[])
            .iter()
            .enumerate()
        {
            let i = start.saturating_add(offset);
            let Some(l) = self.locals.find_mut(&local) else {
                LUAU_ASSERT!(false, "local missing from locals map");
                continue;
            };
            LUAU_ASSERT!(l.allocated);

            l.allocated = false;

            if self.options.debug_level >= 2 {
                let debugpc = self.bytecode.get_debug_pc();
                unsafe {
                    with_ast_name_bytes((*local).name, |bytes| {
                        self.bytecode
                            .push_debug_local_bytes(bytes, l.reg, l.debugpc, debugpc);
                    });
                }
            }

            if self.options.type_info_level >= 1 && i >= self.arg_count {
                let debugpc = self.bytecode.get_debug_pc();
                let ty = self
                    .local_types
                    .find(&local)
                    .copied()
                    .unwrap_or(LBC_TYPE_ANY);

                {
                    self.bytecode
                        .push_local_type_info(ty, l.reg, l.allocpc, debugpc);
                }
            }
        }

        self.local_stack.resize(start, core::ptr::null_mut());
    }
}
