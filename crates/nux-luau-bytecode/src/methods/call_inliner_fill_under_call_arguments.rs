use crate::records::bc_function::VmConst;
use crate::records::bc_load_nil::BcLoadNil;
use crate::records::call_inliner::CallInliner;

impl<'a> CallInliner<'a> {
    pub fn fill_under_call_arguments(&mut self) {
        if self.call_params.len() as u8 >= self.target.numparams {
            return;
        }

        let inline_entry_block = self.map_block_op(self.target.entry_block);
        let call_param_size = self.call_params.len() as u8;
        self.call_params
            .resize(self.target.numparams as usize, Default::default());

        for param in (call_param_size.saturating_add(1)..=self.target.numparams).rev() {
            let mut load_nil = BcLoadNil::<VmConst>::create(self.caller);
            load_nil.set_out_reg(self.target_reg.wrapping_add(param));
            load_nil.prepend_to(inline_entry_block);
            if let Some(slot) = self.call_params.get_mut(param.saturating_sub(1) as usize) {
                *slot = load_nil.op();
            }
        }
    }
}
