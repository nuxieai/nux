use crate::records::f_value::{FValue, FValueAtomic};

impl<T: FValueAtomic> FValue<T> {
    pub fn get_global(&self) -> T {
        T::load_atomic(&self.value)
    }
}
