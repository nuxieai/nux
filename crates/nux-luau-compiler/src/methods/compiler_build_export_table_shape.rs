use crate::records::compiler::Compiler;
use nux_luau_bytecode::records::table_shape::TableShape;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn build_export_table_shape(
        &mut self,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        LUAU_ASSERT!(nux_luau_common::FFlag::LuauOptimizeExportTable.get());

        let mut exported_shape = TableShape::default();
        if self.exports.exported_variables.len() >= TableShape::kMaxLength as usize {
            return Ok(());
        }

        let exported_variables = self.exports.exported_variables.clone();
        for exported_local in exported_variables {
            let Some(local_ref) = self.arena.local(exported_local) else {
                continue;
            };
            let local_name = local_ref.name;
            let local_loc = local_ref.location;
            let Some(variable) = self.variables.find(&exported_local).copied() else {
                return Err(self.abort_compile(
                    local_loc,
                    format_args!("Local does not have corresponding variable"),
                ));
            };

            let key_cid = self
                .bytecode
                .add_constant_string_bytes(self.names.as_bytes(local_name));
            if key_cid < 0 {
                return Ok(());
            }

            let idx = exported_shape.length as usize;
            if let Some(k_slot) = exported_shape.keys.get_mut(idx) {
                *k_slot = key_cid;
            }
            if let Some(c_slot) = exported_shape.constants.get_mut(idx) {
                *c_slot = -1;
            }
            if variable.constant && !variable.written {
                let value_cid = match variable.init.as_expr() {
                    Some(init_expr) => self.get_constant_index(init_expr)?,
                    None => -1,
                };
                if value_cid < 0 {
                    return Ok(());
                }
                if let Some(c_slot) = exported_shape.constants.get_mut(idx) {
                    *c_slot = value_cid;
                }
                exported_shape.hasConstants = true;
            }
            exported_shape.length = exported_shape.length.saturating_add(1);
        }

        if exported_shape.length > 0 {
            self.exports.exported_table_cid = self.bytecode.add_constant_table(&exported_shape);
        }

        Ok(())
    }
}
