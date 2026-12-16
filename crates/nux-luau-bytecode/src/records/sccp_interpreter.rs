use crate::records::vm_const_ops::VmConstOps;

pub struct SccpInterpreter<'a> {
    pub(crate) impl_: &'a dyn VmConstOps,
}
