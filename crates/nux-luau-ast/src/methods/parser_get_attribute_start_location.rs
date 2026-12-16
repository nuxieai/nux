use crate::records::ast_array::AstArray;
use crate::records::ast_attr::AstAttr;
use crate::records::location::Location;
use crate::records::parser::Parser;
use crate::scratch::{ScratchCstAttrList, ScratchMark};

impl Parser<'_, '_> {
    pub(crate) fn get_attribute_start_location(
        &self,
        attributes: &AstArray<*mut AstAttr>,
        cst_attr_lists: Option<ScratchMark<ScratchCstAttrList>>,
        default_location: Location,
    ) -> Location {
        let first_attr_location = attributes
            .as_slice()
            .first()
            .map(|&attr| unsafe { (*attr).base.location });
        let first_cst_position = cst_attr_lists
            .and_then(|lists| self.scratch_first(lists))
            .map(|&list| unsafe { (*list).at_bracket_position });

        match (first_attr_location, first_cst_position) {
            (Some(attr_loc), Some(at_bracket_pos)) => {
                if attr_loc.begin < at_bracket_pos {
                    attr_loc
                } else {
                    Location::new(at_bracket_pos, at_bracket_pos)
                }
            }
            (Some(attr_loc), None) => attr_loc,
            (None, Some(at_bracket_pos)) => Location::new(at_bracket_pos, at_bracket_pos),
            (None, None) => default_location,
        }
    }
}
