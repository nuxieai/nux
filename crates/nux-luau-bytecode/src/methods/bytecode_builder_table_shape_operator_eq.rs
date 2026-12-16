use crate::records::table_shape::TableShape;

impl TableShape {
    #[allow(non_snake_case)]
    pub(crate) fn operator_eq(&self, other: &TableShape) -> bool {
        if self.length != other.length {
            return false;
        }

        let len = self.length as usize;
        if self.keys.get(..len) != other.keys.get(..len) {
            return false;
        }

        if self.hasConstants != other.hasConstants {
            return false;
        }

        if self.hasConstants && self.constants.get(..len) != other.constants.get(..len) {
            return false;
        }

        true
    }
}
