use crate::records::bc_ref::BcRef;

impl<'a, T> BcRef<'a, T> {
    pub fn operator_deref(&self) -> Option<&T> {
        self.vec.get(self.op.index as usize)
    }
}
