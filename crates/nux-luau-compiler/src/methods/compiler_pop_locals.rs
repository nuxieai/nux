use crate::records::compiler::Compiler;
use nux_luau_ast::arena::LocalId;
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
            let Some((reg, debugpc_start, allocpc)) = self.locals.find_mut(&local).map(|l| {
                LUAU_ASSERT!(l.allocated);
                l.allocated = false;
                (l.reg, l.debugpc, l.allocpc)
            }) else {
                LUAU_ASSERT!(false, "local missing from locals map");
                continue;
            };

            if self.options.debug_level >= 2 {
                let debugpc = self.bytecode.get_debug_pc();
                let local_name = if local == self.exports.export_table_local_id {
                    self.exports.export_table_local.name
                } else {
                    self.arena
                        .local(local)
                        .map_or_else(Default::default, |l| l.name)
                };
                let bytes = self.names.as_bytes(local_name);
                self.bytecode
                    .push_debug_local_bytes(bytes, reg, debugpc_start, debugpc);
            }

            if self.options.type_info_level >= 1 && i >= self.arg_count {
                let debugpc = self.bytecode.get_debug_pc();
                let ty = self
                    .local_types
                    .find(&local)
                    .copied()
                    .unwrap_or(LBC_TYPE_ANY);

                self.bytecode
                    .push_local_type_info(ty, reg, allocpc, debugpc);
            }
        }

        self.local_stack.resize(start, LocalId::NONE);
    }
}
