use crate::records::compiler::Compiler;
use nux_luau_ast::arena::LocalId;
use nux_luau_ast::records::location::Location;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

const K_DEFAULT_ALLOC_PC: u32 = !0u32;
const K_MAX_LOCAL_COUNT: usize = 200;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn push_local(
        &mut self,
        local: LocalId,
        reg: u8,
        allocpc: u32,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        if self.local_stack.len() >= K_MAX_LOCAL_COUNT {
            let (name, location) = self.local(local).map_or_else(
                || (alloc::string::String::new(), Location::default()),
                |local_ref| {
                    (
                        self.names.as_str_lossy(local_ref.name).into_owned(),
                        local_ref.location,
                    )
                },
            );
            return Err(self.abort_compile(
                location,
                format_args!(
                    "Out of local registers when trying to allocate {}: exceeded limit {}",
                    name, K_MAX_LOCAL_COUNT
                ),
            ));
        }

        self.local_stack.push(local);

        let debugpc = self.bytecode.get_debug_pc();
        if let Some(l) = self.locals.get_or_insert(local) {
            LUAU_ASSERT!(!l.allocated);

            l.reg = reg;
            l.allocated = true;
            l.debugpc = debugpc;
            l.allocpc = if allocpc == K_DEFAULT_ALLOC_PC {
                l.debugpc
            } else {
                allocpc
            };
        }

        Ok(())
    }
}
