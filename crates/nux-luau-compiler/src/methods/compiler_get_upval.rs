use crate::records::compiler::Compiler;
use nux_luau_ast::arena::LocalId;
use nux_luau_ast::records::location::Location;

const K_MAX_UPVALUE_COUNT: usize = 200;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn get_upval(
        &mut self,
        local: LocalId,
    ) -> Result<u8, crate::records::compiler::CompileAbort> {
        for (uid, &upval) in self.upvals.iter().enumerate() {
            if upval == local {
                return Ok(uid as u8);
            }
        }

        if self.upvals.len() >= K_MAX_UPVALUE_COUNT {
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
                    "Out of upvalue registers when trying to allocate {}: exceeded limit {}",
                    name, K_MAX_UPVALUE_COUNT
                ),
            ));
        }

        if self.variables.find(&local).is_some_and(|v| v.written) {
            if let Some(slot) = self.locals.get_or_insert(local) {
                slot.captured = true;
            }
        }

        self.upvals.push(local);
        Ok(self.upvals.len().saturating_sub(1) as u8)
    }
}
