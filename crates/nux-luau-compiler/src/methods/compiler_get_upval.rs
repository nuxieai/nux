use crate::records::compile_error::CompileError;
use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_local::AstLocal;

const K_MAX_UPVALUE_COUNT: usize = 200;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn get_upval(
        &mut self,
        local: *mut AstLocal,
    ) -> Result<u8, crate::records::compiler::CompileAbort> {
        for (uid, &upval) in self.upvals.iter().enumerate() {
            if upval == local {
                return Ok(uid as u8);
            }
        }

        if self.upvals.len() >= K_MAX_UPVALUE_COUNT {
            let local_ref = unsafe { &*local };
            let name = unsafe { core::ffi::CStr::from_ptr(local_ref.name.value) }.to_string_lossy();
            return Err(self.abort_compile(
                local_ref.location,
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
