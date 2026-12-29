#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 517;

/// Invalid or disallowed `retry=` clause on a `resource`.
pub const RESOURCE_RETRY: Kind = Kind {
    id: "resource.retry",
    unit: Unit::Place,
    rule: "A `resource` that asks a source may declare `retry=backoff(<attempts>, base=<duration>, max=<duration>)` with literal bounds: `1..=10`, `1ms <= base <= 60s`, and `base <= max <= 5m`.",
    fix: "Write `retry=backoff(<attempts>, base=<duration>, max=<duration>)` with literal bounds (`1..=10`, `1ms <= base <= 60s`, `base <= max <= 5m`), or remove `retry=` on a handed-in resource.",
    wrong: wrong(main!("\
shape Item
  name: string

source fetch_item(): Item  needs server

component App
  resource item = fetch_item()  retry=backoff(0, base=500ms, max=5s)
"), "0", 0, Stage::Checking),
    right: main!("\
shape Item
  name: string

source fetch_item(): Item  needs server

component App
  resource item = fetch_item()  retry=backoff(3, base=500ms, max=5s)
"),
};
