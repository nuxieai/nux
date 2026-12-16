use crate::enums::bc_block_flag::BcBlockFlag;
use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_block::BcBlock;
use crate::records::bc_op::BcOp;
use crate::records::bytecode_graph_serializer::BytecodeGraphSerializer;
use nux_luau_common::LUAU_ASSERT;

impl BytecodeGraphSerializer<'_, '_> {
    pub fn reschedule(&mut self) -> Vec<BcOp> {
        let mut sorted_blocks: Vec<BcOp> = Vec::with_capacity(self.func.blocks.len());
        for (i, block) in self.func.blocks.iter().enumerate() {
            if (block.flags & BcBlockFlag::Dead as u8) == 0 {
                sorted_blocks.push(BcOp::bc_op_bc_op_kind_u32(BcOpKind::Block, i as u32));
            }
        }

        sorted_blocks.sort_by(|op_a, op_b| {
            let (a_sortkey, a_chainkey) = self
                .func
                .blocks
                .get(op_a.index as usize)
                .map_or((0, 0), |block| (block.sortkey, block.chainkey));
            let (b_sortkey, b_chainkey) = self
                .func
                .blocks
                .get(op_b.index as usize)
                .map_or((0, 0), |block| (block.sortkey, block.chainkey));

            if a_sortkey == b_sortkey {
                a_chainkey.cmp(&b_chainkey)
            } else {
                a_sortkey.cmp(&b_sortkey)
            }
        });

        LUAU_ASSERT!(sorted_blocks.last() == Some(&self.func.exit_block));
        sorted_blocks.pop();

        sorted_blocks
    }
}
