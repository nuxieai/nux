#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 492;

/// A call to a library extern with a parameterized `@capability` template
/// (such as `sibling.<alias>.<operation>`) where a placeholder parameter was
/// not passed as a valid static string literal.
pub const CAPABILITY_DYNAMIC_ARGUMENT: Kind = Kind {
    id: "capability.dynamic_argument",
    unit: Unit::Place,
    rule: "Parameters referenced in a library extern's `@capability` template must be passed as valid lowercase string literals so required capabilities can be derived statically.",
    fix: "Pass a plain quoted lowercase identifier literal (such as `\"offer_review\"`) for this capability parameter.",
    wrong: wrong_with_catalog(
        main!("\
use run_op from \"acme/tools\"

event client started()

component App
  state target = \"offer_review\"
  on started
    run
  action run
    run_op(alias=target, op=\"summarize\")
    exit
"),
        &[File {
            path: "acme/tools",
            text: "\
// @capability sibling.<alias>.<op> effect=stage_draft draft_required=true
send client run_op(alias: string, op: string)
",
        }],
        crate::CatalogSpec::SANDBOXED,
        Some(&["sibling.offer_review.summarize"]),
        "main",
        "target",
        1,
        Stage::Checking,
    ),
    right: main!("\
use run_op from \"acme/tools\"

event client started()

component App
  on started
    run
  action run
    run_op(alias=\"offer_review\", op=\"summarize\")
    exit
"),
};
