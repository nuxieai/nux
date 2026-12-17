use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_ast::records::location::Location;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn alloc_reg_loc(
        &mut self,
        location: Location,
        count: u32,
    ) -> Result<u8, crate::records::compiler::CompileAbort> {
        let top = self.reg_top;
        let k_max_register_count = 255;

        if top.saturating_add(count) > k_max_register_count {
            return Err(self.abort_compile(
                location,
                format_args!(
                    "Out of registers when trying to allocate {} registers: exceeded limit {}",
                    count, k_max_register_count
                ),
            ));
        }

        self.reg_top = self.reg_top.saturating_add(count);
        self.stack_size = core::cmp::max(self.stack_size, self.reg_top);

        Ok(top as u8)
    }

    pub fn alloc_reg(
        &mut self,
        node: *mut AstNode,
        count: u32,
    ) -> Result<u8, crate::records::compiler::CompileAbort> {
        let location = if node.is_null() {
            Location::default()
        } else {
            unsafe { (*node).location }
        };
        self.alloc_reg_loc(location, count)
    }
}
