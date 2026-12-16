use crate::records::sccp_interpreter::SccpInterpreter;

impl<'a> SccpInterpreter<'a> {
    pub(crate) fn new(impl_: &'a dyn crate::records::vm_const_ops::VmConstOps) -> Self {
        Self { impl_ }
    }
}
