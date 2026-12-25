//! `media.unused_resource`: a publish-time `nuxie/media` step (`picture`,
//! `video`, or `model3d`) declared in the Experience that is never referenced
//! by any reachable production view, shader, canvas, or 3D scene (nor
//! transitively referenced via `references=` by one that is).

use std::borrow::Cow;

use primer_plan::Tables;

use super::{Example, Kind, Warned};
use crate::check::meter::Meter;
use crate::checked::Checked;
use crate::media::{MediaKind, UnusedMediaResource};
use crate::refusals::{File, Mark, Seen};
use crate::syntax::{Pos, Span};

const WARNED: &str = concat!(
    "\
use picture from \"nuxie/media\"

routes nav
  home \"/\"

event client started()

component App
  resource hero = picture(model=\"nano-banana-2\", prompt=\"a calm mountain lake at sunrise\")

  on started
    begin

  action begin
    nav = push(nav, path(\"home\"))

  action leave
    exit

  view
",
    // On a line of its own, so the emitter's test of its loops
    // reads it as text.
    "    for e in stack(nav) key=e.id\n",
    "      Home(close=leave)

component Home
  props
    close: action

  view
    column
      button press=close
        text \"Close\"
",
);

const QUIET: &str = concat!(
    "\
use picture from \"nuxie/media\"

routes nav
  home \"/\"

event client started()

component App
  resource hero = picture(model=\"nano-banana-2\", prompt=\"a calm mountain lake at sunrise\")

  on started
    begin

  action begin
    nav = push(nav, path(\"home\"))

  action leave
    exit

  view
",
    // On a line of its own, so the emitter's test of its loops
    // reads it as text.
    "    for e in stack(nav) key=e.id\n",
    "      Home(art=hero.address, close=leave)

component Home
  props
    art: string
    close: action

  view
    column
      image art width=300 height=200
      button press=close
        text \"Close\"
",
);

pub(crate) const KIND: Kind = Kind {
    id: "media.unused_resource",
    rule: "A `nuxie/media` resource that no reachable view, shader, canvas, or 3D scene references is never shown and fails `--strict-media`.",
    fix: "Wire the media resource into a reachable view (`image`, `video`, `model3d`, `canvas`, or `scene3d`) or remove the unused declaration.",
    warned: Example {
        files: &[File { path: "main.pr", text: WARNED }],
        root: "main",
        at: Mark {
            file: "main",
            text: "resource hero = picture(model=\"nano-banana-2\", prompt=\"a calm mountain lake at sunrise\")",
            nth: 0,
        },
        assets: &[],
        targets: &[],
    },
    quiet: &[File { path: "main.pr", text: QUIET }],
};

fn kind_word(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Picture => "picture",
        MediaKind::Video => "video",
        MediaKind::Model3d => "3D model",
    }
}

/// Returns the complete uncapped list of unused publish-time `nuxie/media`
/// steps in deterministic order.
pub(crate) fn unused_media_resources(program: &Checked, meter: &Meter) -> Vec<UnusedMediaResource> {
    let mut out = Vec::new();
    for (idx, step) in meter.each(program.media_steps.iter().enumerate()) {
        if program.used_media_steps.contains(&idx) {
            continue;
        }
        if !meter.charge(step.key.len().saturating_add(step.file.len()).max(1)) {
            break;
        }
        out.push(UnusedMediaResource {
            kind: step.kind,
            key: step.key.clone(),
            resource: step.resource.clone(),
            step: step.step.clone(),
            file: step.file.clone(),
            line: step.line,
        });
    }
    out
}

/// Finds every publish-time `nuxie/media` step that no reachable production
/// view, shader, canvas, or 3D scene references (directly or transitively via
/// `references=`).
pub(crate) fn find(program: &Checked, _tables: &Tables, meter: &Meter) -> Vec<Warned> {
    let root = program.components.get(program.root.0);
    let mut out = Vec::new();
    for (idx, step) in meter.each(program.media_steps.iter().enumerate()) {
        if program.used_media_steps.contains(&idx) {
            continue;
        }
        let (file, at) = match program.media_step_places.get(idx) {
            Some(&(file_id, span)) => (file_id.0, span),
            None => {
                let file_idx = program
                    .files
                    .iter() // unmetered: fallback only when `media_step_places` is missing
                    .position(|f| f.path == step.file)
                    .unwrap_or(0);
                let line = step.line.max(1);
                (file_idx, Span::new(Pos::new(line, 1), Pos::new(line, 1)))
            }
        };
        if program.files.get(file).is_some_and(crate::checked::SourceFile::is_library) {
            continue;
        }
        let what = kind_word(step.kind);
        let message = format!(
            "`{}` is a `nuxie/media` {what} that no reachable view, shader, canvas, or 3D scene references.",
            step.key
        );
        let fix = format!(
            "Wire `{}` into a reachable view (`image`, `video`, `model3d`, `canvas`, or `scene3d`) or remove the unused declaration.",
            step.key
        );
        let mut also = Vec::new();
        if let Some(root_comp) = root
            && let Some(read) = meter
                .each(&root_comp.reads)
                .find(|read| read.name.text == step.resource)
            && (root_comp.file.0 != file || read.span != at)
        {
            also.push(Seen {
                file: root_comp.file.0,
                at: read.span,
                note: format!("declared on `resource {}` here", read.name.text),
            });
        }
        if !meter.charge(message.len().saturating_add(fix.len())) {
            break;
        }
        out.push(Warned {
            file,
            at,
            kind: KIND,
            message,
            fix: Cow::Owned(fix),
            write: None,
            also,
        });
    }
    out
}
