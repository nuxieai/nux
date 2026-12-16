use crate::records::temp_vector::TempVector;

impl<'a, T> TempVector<'a, T> {
    pub fn back(&self) -> &T {
        nux_luau_common::LUAU_ASSERT!(self.size_ > 0);
        unsafe {
            &*(*self.storage)
                .as_ptr()
                .add(self.offset.saturating_add(self.size_.saturating_sub(1)))
        }
    }
}
