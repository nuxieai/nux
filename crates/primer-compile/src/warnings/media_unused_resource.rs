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
    rule: "A `nuxie/media` resource that no reachable view, shader, canvas, 3D scene, or `play_audio` action references is never used and fails `--strict-media`.",
    fix: "Wire the media resource into a reachable view (`image`, `video`, `model3d`, `canvas`, or `scene3d`) or `play_audio` action, or remove the unused declaration.",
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
        MediaKind::Audio => "audio clip",
    }
}

struct EligibleUnusedStep {
    /// File index for both the structured JSON report and the compiler warning.
    file: usize,
    /// Span for the compiler warning (and its `start.line` for the JSON report).
    at: Span,
    /// File module path matching `file`.
    file_path: String,
    /// Optional `also` note pointing to the root `resource <name>` declaration
    /// when the step lives in a separate local `source server` file.
    also: Option<Seen>,
}

/// Shared eligibility & placement resolver used by both
/// [`unused_media_resources`] and [`find`] so `--strict-media` and
/// `media.unused_resource` warnings always cover the exact same set of steps.
///
/// - Steps declared on a root `resource` (`owner_read = Some(read_idx)`) are
///   owned by the root component's file: skipped only if the root file itself
///   is a library. When the `source server` step itself lives inside an
///   external/shipped library file, the diagnostic anchors at the root file's
///   `resource` declaration so the author gets an actionable local file:line.
/// - Steps declared inside a `send server` body (`owner_read = None`) are
///   skipped when that body lives in a library file.
fn eligible_unused_step(
    program: &Checked,
    idx: usize,
    step: &crate::media::MediaStep,
) -> Option<EligibleUnusedStep> {
    if program.used_media_steps.contains(&idx) {
        return None;
    }
    let (step_file, step_at, owner_read) = match program.media_step_places.get(idx) {
        Some(&(file_id, span, owner_read)) => (file_id.0, span, owner_read),
        None => {
            let file_idx = program
                .files
                .iter() // unmetered: fallback only when `media_step_places` is missing
                .position(|f| f.path == step.file)
                .unwrap_or(0);
            let line = step.line.max(1);
            (file_idx, Span::new(Pos::new(line, 1), Pos::new(line, 1)), None)
        }
    };
    let step_is_library = program
        .files
        .get(step_file)
        .is_some_and(crate::checked::SourceFile::is_library);

    if let Some(read_idx) = owner_read
        && let Some(root_comp) = program.components.get(program.root.0)
        && let Some(read) = root_comp.reads.get(read_idx)
        && read.media_asset.is_some()
    {
        let root_file = root_comp.file.0;
        if program
            .files
            .get(root_file)
            .is_some_and(crate::checked::SourceFile::is_library)
        {
            return None;
        }
        if step_is_library {
            let file_path = program
                .files
                .get(root_file)
                .map_or_else(|| step.file.clone(), |f| f.path.clone());
            return Some(EligibleUnusedStep {
                file: root_file,
                at: read.span,
                file_path,
                also: None,
            });
        }
        let also = (root_file != step_file || read.span != step_at).then(|| Seen {
            file: root_file,
            at: read.span,
            note: format!("declared on `resource {}` here", read.name.text),
        });
        return Some(EligibleUnusedStep {
            file: step_file,
            at: step_at,
            file_path: step.file.clone(),
            also,
        });
    }

    if step_is_library {
        return None;
    }
    Some(EligibleUnusedStep {
        file: step_file,
        at: step_at,
        file_path: step.file.clone(),
        also: None,
    })
}

/// Returns the complete uncapped list of unused publish-time `nuxie/media`
/// steps in deterministic order.
pub(crate) fn unused_media_resources(program: &Checked, meter: &Meter) -> Vec<UnusedMediaResource> {
    let mut out = Vec::new();
    for (idx, step) in meter.each(program.media_steps.iter().enumerate()) {
        let Some(eligible) = eligible_unused_step(program, idx, step) else {
            continue;
        };
        if !meter.charge(step.key.len().saturating_add(eligible.file_path.len()).max(1)) {
            break;
        }
        out.push(UnusedMediaResource {
            kind: step.kind,
            key: step.key.clone(),
            resource: step.resource.clone(),
            step: step.step.clone(),
            file: eligible.file_path,
            line: eligible.at.start.line.max(1),
        });
    }
    out
}

/// Finds every publish-time `nuxie/media` step that no reachable production
/// view, shader, canvas, or 3D scene references (directly or transitively via
/// `references=`).
pub(crate) fn find(program: &Checked, _tables: &Tables, meter: &Meter) -> Vec<Warned> {
    let mut out = Vec::new();
    for (idx, step) in meter.each(program.media_steps.iter().enumerate()) {
        let Some(eligible) = eligible_unused_step(program, idx, step) else {
            continue;
        };
        let what = kind_word(step.kind);
        let message = format!(
            "`{}` is a `nuxie/media` {what} that no reachable view, shader, canvas, 3D scene, or `play_audio` action references.",
            step.key
        );
        let fix = format!(
            "Wire `{}` into a reachable view (`image`, `video`, `model3d`, `canvas`, or `scene3d`) or `play_audio` action, or remove the unused declaration.",
            step.key
        );
        if !meter.charge(message.len().saturating_add(fix.len())) {
            break;
        }
        out.push(Warned {
            file: eligible.file,
            at: eligible.at,
            kind: KIND,
            message,
            fix: Cow::Owned(fix),
            write: None,
            also: match eligible.also {
                Some(seen) => vec![seen],
                None => Vec::new(),
            },
        });
    }
    out
}
