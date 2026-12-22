//! `take.unused`: a `take` declared in the Experience that no
//! `recording-device` names.

use std::borrow::Cow;

use primer_plan::Tables;

use super::{Example, Kind, Warned};
use crate::check::meter::Meter;
use crate::checked::{Checked, HostTagValue};
use crate::hashed::HashSet;
use crate::library;
use crate::refusals::{File, Mark};
use crate::words;

const WARNED: &str = "\
event client started()

component App
  on started
    finish
  action finish
    exit

take departure
  event started
  expect ended
";

const QUIET: &str = "\
use recording-device from \"nux/recording\"

event client started()

component App
  on started
    finish
  action finish
    exit

take departure
  event started
  expect ended

keyframes launch
  0s opacity=1
  3s opacity=1

component Launch
  view
    column width=1920 height=1080 animation=\"launch\"
      recording-device id=\"phone\" take=departure
";

/// A `take` that no `recording-device` names.
pub const KIND: Kind = Kind {
    id: "take.unused",
    rule: "Every `take` declared in the Experience is played by at least one `recording-device`; an unplayed take still runs as a test.",
    fix: "Play it on a device (`recording-device id=\"phone\" take=<name>`) or remove the take.",
    warned: Example {
        files: &[File { path: "main.pr", text: WARNED }],
        root: "main",
        at: Mark { file: "main", text: "departure", nth: 0 },
        assets: &[],
        targets: &[],
    },
    quiet: &[File { path: "main.pr", text: QUIET }],
};

/// Finds every `take` on the root that no `recording-device` names.
pub(super) fn find(program: &Checked, _tables: &Tables, meter: &Meter) -> Vec<Warned> {
    let Some(root) = program.components.get(program.root.0) else { return Vec::new() };
    let mut played: HashSet<&str> = HashSet::new();
    for component in meter.each(&program.components) {
        for tag in meter.each(&component.host_tags) {
            if tag.library != library::RECORDING || tag.tag.text != library::RECORDING_DEVICE {
                continue;
            }
            for attr in meter.each(&tag.attributes) {
                if let HostTagValue::Take(name) = &attr.value {
                    played.insert(name.as_str());
                }
            }
        }
    }
    let mut out = Vec::new();
    for test in meter.each(&root.tests) {
        if !test.take {
            continue;
        }
        let name = test.name.text.as_str();
        if played.contains(name) {
            continue;
        }
        let message = format!("no `{}` plays `{} {name}`", library::RECORDING_DEVICE, words::TAKE);
        let fix = format!("Play it on a device (`{} id=\"phone\" {}={name}`) or remove the `{}`.", library::RECORDING_DEVICE, words::TAKE, words::TAKE);
        if !meter.charge(message.len().saturating_add(fix.len())) {
            break;
        }
        out.push(Warned {
            file: test.file.0,
            at: test.name.span,
            kind: KIND,
            message,
            fix: Cow::Owned(fix),
            write: None,
            also: Vec::new(),
        });
    }
    out
}
