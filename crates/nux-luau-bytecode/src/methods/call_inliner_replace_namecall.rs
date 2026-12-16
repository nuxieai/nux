use crate::records::bc_function::VmConst;
use crate::records::bc_get_table_ks::BcGetTableKS;
use crate::records::bc_inst_helper::BcInstHelper;
use crate::records::bc_move::BcMove;
use crate::records::bc_op::BcOp;
use crate::records::call_inliner::CallInliner;
use crate::type_aliases::reg::Reg;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a> CallInliner<'a> {
    pub fn replace_namecall(&mut self, namecall: BcOp, prev_block_op: BcOp) -> BcOp {
        let call_block = self
            .caller
            .instructions
            .get(self.call_op.index as usize)
            .map(|inst| inst.block)
            .unwrap_or_default();

        // move LOP_NAMECALL to call block
        let (table, hint, key, table_reg) = {
            let mut helper = BcInstHelper::new(self.caller, namecall);
            let table = helper.get_bc_op(0);
            let hint_op = helper.get_bc_op(1);
            let hint = helper
                .graph
                .imm_op(hint_op)
                .map_or(0, |imm| imm.value.as_int() as u32);
            let key = helper.get_bc_op(2).index;
            helper.prepend_to(call_block);
            let out_reg = helper.get_out_reg();
            LUAU_ASSERT!(self.target_reg == out_reg);
            let table_reg: Reg = out_reg.wrapping_add(1);
            (table, hint, key, table_reg)
        };
        if let Some(prev_blk) = self.caller.blocks.get_mut(prev_block_op.index as usize) {
            prev_blk.ops.pop_back();
        }

        // and replace it with LOP_MOVE + LOP_GETTABLEKS
        let move_op = {
            let mut move_helper = BcMove::<VmConst>::create(self.caller);
            move_helper.set_out_reg(table_reg);
            move_helper.set_src(table);
            move_helper.append_to(prev_block_op);
            move_helper.op()
        };

        // GETTABLEKS can clobber the original source register of NAMECALL and
        // put a function closure there. MOVE already holds the table.
        {
            let mut namecall_helper = BcInstHelper::new(self.caller, namecall);
            namecall_helper.set_bc_op(0, move_op);
        }

        let mut get_table_ks_helper = BcGetTableKS::<VmConst>::create(self.caller);
        get_table_ks_helper.set_source(move_op);
        get_table_ks_helper.set_hint(hint);
        get_table_ks_helper.set_key(key);
        get_table_ks_helper.set_out_reg(self.target_reg);
        get_table_ks_helper.append_to(prev_block_op);

        get_table_ks_helper.op()
    }
}
