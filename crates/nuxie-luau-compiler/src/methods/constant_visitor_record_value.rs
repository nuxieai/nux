use crate::enums::type_constant_folding::Type;
use crate::records::constant::Constant;
use crate::records::constant_visitor::ConstantVisitor;
use nuxie_luau_ast::records::ast_local::AstLocal;
use nuxie_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a> ConstantVisitor<'a> {
    pub fn record_value(&mut self, local: *mut AstLocal, value: &Constant) {
        unsafe {
            // note: we rely on trackValues to have been run before us
            let v = self.variables.find_mut(&local);
            LUAU_ASSERT!(v.is_some());
            let v = v.unwrap();

            if !v.written {
                if value.r#type == Type::Type_Table {
                    v.constant = false;
                    *self.table_locals.get_or_insert(local) = *value;
                } else {
                    v.constant = value.r#type != Type::Type_Unknown;
                    let locals_ptr = self.locals as *mut _;
                    self.record_constant(&mut *locals_ptr, local, value);
                }
            }
        }
    }
}
