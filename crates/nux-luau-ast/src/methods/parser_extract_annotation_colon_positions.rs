use crate::records::parser::Parser;
use crate::records::position::Position;
use crate::scratch::{ScratchBinding, ScratchMark};
use alloc::boxed::Box;
use alloc::vec::Vec;

impl Parser<'_, '_> {
    pub(crate) fn extract_annotation_colon_positions(
        &self,
        bindings: ScratchMark<ScratchBinding>,
    ) -> Box<[Position]> {
        let slice = self.scratch_slice(bindings);
        if slice.is_empty() {
            Box::default()
        } else {
            slice
                .iter()
                .map(|b| b.colon_position)
                .collect::<Vec<_>>()
                .into_boxed_slice()
        }
    }
}
