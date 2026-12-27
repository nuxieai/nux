#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 495;

/// An `export operation` attempted to call a library extern requiring
/// `host_ui` (or `ui` / `client`), or declared one in its own `needs` clause.
pub const OPERATION_HOST_UI: Kind = Kind {
    id: "operation.host_ui",
    unit: Unit::Place,
    rule: "An `export operation` runs headless on the operation host and cannot require or call a library extern with `needs host_ui` (or `ui` / `client`).",
    fix: "Remove the `host_ui` call from the operation, or move UI actions into a component action.",
    wrong: wrong_with_catalog(
        main!("\
use openReview from \"acme/ui\"

shape Out
  ok: boolean

export operation bad_op(): Out  needs ui.review
  let opened = openReview()
  Out(ok=opened.ok)

event client started()

component App
  on started
    done
  action done
    exit
"),
        &[File {
            path: "acme/ui",
            text: "\
shape OpenReview
  ok: boolean

send openReview(): OpenReview  needs ui.review, host_ui
",
        }],
        crate::CatalogSpec::SANDBOXED,
        Some(&["ui.review"]),
        "main",
        "openReview()",
        0,
        Stage::Checking,
    ),
    right: main!("\
shape Out
  ok: boolean

export operation ok_op(): Out
  Out(ok=true)

event client started()

component App
  on started
    done
  action done
    exit
"),
};
