use crate::enums::type_compiler::Type;
use crate::records::compiler::Compiler;
use crate::records::loop_jump::LoopJump;
use nux_luau_ast::records::location::Location;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn patch_loop_jumps(
        &mut self,
        location: Location,
        old_jumps: usize,
        end_label: usize,
        cont_label: usize,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        LUAU_ASSERT!(old_jumps <= self.loop_jumps.len());

        let jumps: Vec<LoopJump> = self.loop_jumps.get(old_jumps..).unwrap_or(&[]).to_vec();
        for lj in jumps {
            match lj.r#type {
                Type::Break => {
                    self.patch_jump_loc(location, lj.label, end_label)?;
                }
                Type::Continue => {
                    self.patch_jump_loc(location, lj.label, cont_label)?;
                }
            }
        }

        Ok(())
    }
}
