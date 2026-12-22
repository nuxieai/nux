#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 489;

/// An import of a library or specific library declaration that is outside the
/// closed [`crate::CatalogSpec`] active for this build.
pub const CATALOG_LIBRARY_DISALLOWED: Kind = Kind {
    id: "catalog.library_disallowed",
    unit: Unit::Place,
    rule: "A build can only import libraries and declarations admitted by its active catalog.",
    fix: "Remove this import, replace it with an admitted library for this catalog, or switch to a catalog that provides it.",
    wrong: wrong_with_catalog(
        main!("\
use product from \"nux/store\"

event client started()

component App
  resource pro = product(ios=\"pro\")
  on started
    run
  action run
    exit
"),
        &[],
        crate::CatalogSpec::SANDBOXED,
        Some(&[]),
        "main",
        "\"nux/store\"",
        0,
        Stage::Checking,
    ),
    right: main!("\
event client started()

component App
  on started
    run
  action run
    exit
"),
};
