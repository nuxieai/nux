use crate::records::location::Location;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    #[allow(non_snake_case)]
    pub fn report_location_c_char_item(
        &mut self,
        location: Location,
        format: core::fmt::Arguments<'_>,
    ) -> Result<(), crate::records::parser::ParseAbort> {
        self.report(location, format)?;
        Ok(())
    }
}

#[allow(non_snake_case)]
pub fn parser_report(
    parser: &mut Parser<'_, '_>,
    location: Location,
    format: core::fmt::Arguments<'_>,
) -> Result<(), crate::records::parser::ParseAbort> {
    parser.report_location_c_char_item(location, format)?;
    Ok(())
}
