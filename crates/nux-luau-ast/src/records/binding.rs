use crate::records::ast_type::AstType;
use crate::records::name::Name;
use crate::records::position::Position;

#[derive(Debug, Clone)]
pub struct Binding {
    pub name: Name,
    pub annotation: *mut AstType,
    pub colon_position: Position,
    pub is_const: bool,
}

impl Default for Binding {
    fn default() -> Self {
        Self {
            name: Name::default(),
            annotation: core::ptr::null_mut(),
            colon_position: Position::default(),
            is_const: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::records::location::Location;

    #[test]
    fn binding_default_initializes_fields_safely() {
        let binding = Binding::default();
        assert!(binding.name.name.value.is_null());
        assert_eq!(binding.name.location, Location::default());
        assert!(binding.annotation.is_null());
        assert_eq!(binding.colon_position, Position { line: 0, column: 0 });
        assert!(!binding.is_const);
    }
}
