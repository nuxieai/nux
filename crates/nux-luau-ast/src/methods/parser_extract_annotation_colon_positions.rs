use crate::records::ast_array::AstArray;
use crate::records::parser::Parser;
use crate::records::position::Position;
use crate::scratch::{ScratchBinding, ScratchMark, ScratchPosition};

impl Parser<'_, '_> {
    pub(crate) fn extract_annotation_colon_positions(
        &mut self,
        bindings: ScratchMark<ScratchBinding>,
    ) -> AstArray<Position> {
        let mut guard = self.scratch_guard::<ScratchPosition>();
        let positions = guard.mark();
        let p = guard.parser();
        let bindings_len = p.scratch_len(bindings);
        for i in 0..bindings_len {
            if let Some(colon_position) = p.scratch_get(bindings, i).map(|b| b.colon_position) {
                p.scratch_push(positions, colon_position);
            }
        }

        p.copy_scratch(positions)
    }
}
