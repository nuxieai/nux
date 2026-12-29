//! What `nux check` says once the program compiles and its tests have run
//! ([`primer_folder::test`]): every test that plays a person, run on the
//! machine, then every test that starts with `call`, run over the server
//! program. Tests are written in the test files beside the root's file,
//! `main.test.pr` first and the others in the order of their names, and,
//! until every source has moved there, in the root and at the top of
//! other files.
//!
//! The text form prints, for each test that failed, the runner's failure
//! followed by an empty line; then the compiler's warnings as it writes
//! them ([`Warnings::text`]); then one line that counts, which, when there
//! is a warning, says how many and that they fail nothing
//! ([`Warnings::count`]); then, when a warning's id has a kind, the line
//! naming `nux explain` ([`Warnings::explain`]). With no warning it is the
//! failures and the count alone. The JSON form is the compiler's form of a
//! compile with nothing refused, with three more fields: the warnings
//! ([`Warnings::json`]) and how many more were found and not listed
//! ([`warnings::FIELD`], [`warnings::MORE_FIELD`]), then `tests`: one
//! value for each test, its name, its kind (`component`, a test that plays
//! a person, or `call`, a test that starts with `call`) and its failure or
//! `null`. A failure there carries what it expected and what was found as
//! fields of their own, beside its whole text.
//!
//! Each test names the file it is written in, and the runner is given
//! that file's text, or every file for a test that starts with `call`, so
//! a failure names the file and line where its step is written.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use primer_compile::{
    MediaKind, MediaSetting, MediaStep, MediaSummaryRow, ServerReadGroup, SvgMetrics,
    UnusedComponent, UnusedMediaResource, format_media_summary, format_server_read_advisories_text,
    json_string, server_read_groups_json,
};
use primer_compile::warnings::{self, Warnings};
use primer_folder::{Tested, TestedValue, Written};

/// Where each failing step is written, in the order of the tests.
pub(crate) fn failures(tested: &[Tested]) -> impl Iterator<Item = &Written> {
    tested.iter().filter_map(|test| test.failure.as_ref()).map(|failure| &failure.at)
}

/// Unresolved `nuxie/media` step surfaced under `--strict-media`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MissingMedia {
    pub(crate) key: String,
    pub(crate) file: String,
    pub(crate) line: u32,
    pub(crate) kind: &'static str,
}

/// Controls test filtering, per-test listing, and strict media gating in [`text`] and [`json`].
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ReportOptions {
    /// Active `--filter <pattern>` substring filter, if any.
    pub(crate) filter: Option<String>,
    /// Total compiled tests and takes before filtering.
    pub(crate) total_tests: usize,
    /// When `true` (`nux test`), prints per-test status lines (`ok` / `FAIL`).
    pub(crate) list_tests: bool,
    /// When `true` (`--strict-media`), missing or unused generated media fails `nux check`.
    pub(crate) strict_media: bool,
    /// Unresolved `nuxie/media` steps observed during the resolved-media compile.
    pub(crate) missing_media: Vec<MissingMedia>,
    /// Uncapped unused `nuxie/media` steps (never referenced by any reachable view,
    /// shader, canvas, or 3D scene), with `file` resolved to include `.pr`.
    pub(crate) unused_media_resources: Vec<UnusedMediaResource>,
    /// Uncapped unreferenced non-root components, with `file` resolved to include `.pr`.
    pub(crate) unused_components: Vec<UnusedComponent>,
    /// Live vs dead inline `svg` counts and source byte totals across Experience components.
    pub(crate) svg_metrics: SvgMetrics,
    /// Publish-time `nuxie/media` steps captured from the resolved-media compile
    /// (with `file` resolved to include `.pr` when present in the folder).
    pub(crate) media_steps: Vec<MediaStep>,
    /// Optional bounded failure-path exploration report (`nux test --explore`).
    pub(crate) explore_report: Option<nux_standalone_harness::ExploreReport>,
    /// Fail when `explore_report` reports any finding at or above `explore_min_severity` (`--strict-explore`).
    pub(crate) strict_explore: bool,
    /// Minimum severity tier for full repro output and `--strict-explore` gating (`--min-severity`).
    pub(crate) explore_min_severity: nux_standalone_harness::ExploreSeverity,
    /// Fail when `explore_report` truncated any search budget (`--fail-on-truncated`).
    pub(crate) fail_on_truncated: bool,
    /// When `true` (`--advisories`), prints non-blocking structured advisories in text output
    /// and always emits the `advisories` JSON field.
    pub(crate) show_advisories: bool,
    /// Non-blocking independent server-read advisories (`#10`), with `.pr` file paths resolved.
    pub(crate) server_read_advisories: Vec<ServerReadGroup>,
}

pub(crate) fn media_kind_name(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Picture => "picture",
        MediaKind::Video => "video",
        MediaKind::Model3d => "model3d",
        MediaKind::Audio => "audio",
    }
}

fn test_label(test: &Tested) -> String {
    match test.kind {
        "take" => format!("take {}", test.name),
        "call" => format!("call {}", test.name),
        _ => format!("test \"{}\"", test.name),
    }
}

/// The text form: each test's failure, followed by an empty line, the
/// warnings, and the line that counts, which keeps the facts of a clean
/// compile, `files` the files read; then the line naming `nux explain`
/// for a warning, when its id has a kind.
pub(crate) fn text(
    files: &[(&str, &str)],
    tested: &[Tested],
    warnings: &Warnings,
    media: &[MediaSummaryRow],
    options: &ReportOptions,
) -> String {
    let mut out = String::new();
    if options.list_tests && !tested.is_empty() {
        for test in tested {
            let status = if test.failure.is_some() { "FAIL" } else { "ok  " };
            let _ = writeln!(out, "{status}  {}", test_label(test));
        }
        out.push('\n');
    }
    for test in tested {
        if let Some(failure) = &test.failure {
            let _ = write!(out, "{failure}\n\n");
        }
    }
    out.push_str(&warnings.text(files));
    for test in tested {
        if test.failure.is_none() && !test.needs_screen.is_empty() {
            let label = test_label(test);
            let count = if test.needs_screen.len() == 1 {
                "1 step needs a screen".to_string()
            } else {
                format!("{} steps need a screen", test.needs_screen.len())
            };
            let steps: Vec<String> = test.needs_screen.iter().map(|item| format!("{}, line {}", item.step, item.line)).collect();
            let _ = writeln!(out, "{label} passes; {count} ({})", steps.join("; "));
        }
    }
    let read = if files.len() == 1 { "1 file".to_string() } else { format!("{} files", files.len()) };
    let warned = warnings.count().map(|count| format!(" {count}")).unwrap_or_default();
    if let Some(pattern) = &options.filter
        && tested.is_empty()
    {
        let available = match options.total_tests {
            0 => "the Experience has no tests".to_string(),
            1 => "1 test available".to_string(),
            total => format!("{total} tests available"),
        };
        let _ = writeln!(out, "no test matched --filter \"{pattern}\" ({available}).{warned}");
        out.push_str(&warnings.explain().unwrap_or_default());
        if !media.is_empty() {
            out.push_str(&format_media_summary(media));
        }
        return out;
    }
    let tests_all = tested.iter().filter(|test| test.kind != "take").count();
    let tests_failed = tested.iter().filter(|test| test.kind != "take" && test.failure.is_some()).count();
    let takes_all = tested.iter().filter(|test| test.kind == "take").count();
    let takes_failed = tested.iter().filter(|test| test.kind == "take" && test.failure.is_some()).count();
    let summary = match (tests_all, takes_all) {
        (0, 0) => "and it has no test: write one for every story the Experience tells".to_string(),
        (all, 0) => format!("and {}", count_kind(all, tests_failed, "test", "tests")),
        (0, all) => format!("and {}", count_kind(all, takes_failed, "take", "takes")),
        (tests, takes) => format!("{}, and {}", count_kind(tests, tests_failed, "test", "tests"), count_kind(takes, takes_failed, "take", "takes")),
    };
    let filter_note = match &options.filter {
        Some(pattern) => {
            let skipped = options.total_tests.saturating_sub(tested.len());
            format!(" (filtered by `{pattern}`, {skipped} skipped)")
        }
        None => String::new(),
    };
    let _ = writeln!(out, "{read} read; the program compiles, {summary}{filter_note}.{warned}");
    out.push_str(&warnings.explain().unwrap_or_default());
    if !media.is_empty() {
        out.push_str(&format_media_summary(media));
    }
    if options.strict_media && !options.missing_media.is_empty() {
        for item in &options.missing_media {
            let _ = writeln!(
                out,
                "missing media: `{}` ({}:{}) has no resolved {} in `.nuxie/media/`.",
                item.key, item.file, item.line, item.kind
            );
        }
    }
    if options.strict_media && !options.unused_media_resources.is_empty() {
        for item in &options.unused_media_resources {
            let _ = writeln!(
                out,
                "unused media: `{}` ({}:{}) is declared in `nuxie/media` ({}) but never referenced by any reachable view, shader, canvas, or 3D scene.",
                item.key,
                item.file,
                item.line,
                media_kind_name(item.kind),
            );
        }
    }
    if let Some(explore) = &options.explore_report {
        out.push_str(&explore.text_with_min_severity(options.explore_min_severity));
    }
    if options.show_advisories {
        out.push_str(&format_server_read_advisories_text(
            &options.server_read_advisories,
        ));
    }
    out
}

fn count_kind(all: usize, failed: usize, one: &str, many: &str) -> String {
    match (all, failed) {
        (1, 0) => format!("its 1 {one} passes"),
        (all, 0) => format!("its {all} {many} pass"),
        (1, _) => format!("its 1 {one} fails"),
        (all, 1) => format!("1 of its {all} {many} fails"),
        (all, failed) => format!("{failed} of its {all} {many} fail"),
    }
}

/// The JSON form: the fields of a compile with nothing refused, then the
/// warnings and how many more were found, then `tests`, followed by a line
/// break. A failure gives where it is written, what it expected as text,
/// what was found as a list of lines, and its whole text.
pub(crate) fn json(
    tested: &[Tested],
    warnings: &Warnings,
    media: &[MediaSummaryRow],
    options: &ReportOptions,
) -> String {
    let tests: Vec<String> = tested
        .iter()
        .map(|test| {
            let failure = test.failure.as_ref().map_or_else(
                || "null".to_string(),
                |failure| {
                    let found: Vec<String> = failure.found.iter().map(|line| json_string(line)).collect();
                    format!(
                        "{{{},\"expected\":{},\"found\":[{}],\"text\":{}}}",
                        place(&failure.at),
                        json_string(&failure.expected),
                        found.join(","),
                        json_string(&failure.to_string())
                    )
                },
            );
            let screen = if test.needs_screen.is_empty() {
                String::new()
            } else {
                let items: Vec<String> = test
                    .needs_screen
                    .iter()
                    .map(|item| format!("{{\"step\":{},\"line\":{}}}", json_string(item.step), item.line))
                    .collect();
                format!(",\"needs_screen\":[{}]", items.join(","))
            };
            let instances = if test.properties.is_empty() {
                String::new()
            } else {
                let mut grouped: BTreeMap<(&str, &str), BTreeMap<&str, BTreeMap<&str, String>>> = BTreeMap::new();
                for prop in &test.properties {
                    if let Some(encoded) = json_value(&prop.value) {
                        grouped
                            .entry((prop.path.as_str(), prop.component.as_str()))
                            .or_default()
                            .entry(prop.object.as_str())
                            .or_default()
                            .insert(prop.key.as_str(), encoded);
                    }
                }
                if grouped.is_empty() {
                    String::new()
                } else {
                    let entries: Vec<String> = grouped
                        .into_iter()
                        .map(|((path, component), objects)| {
                            let obj_fields: Vec<String> = objects
                                .into_iter()
                                .map(|(object, props)| {
                                    let fields: Vec<String> = props
                                        .into_iter()
                                        .map(|(key, val)| format!("{}:{val}", json_string(key)))
                                        .collect();
                                    format!("{}:{{{}}}", json_string(object), fields.join(","))
                                })
                                .collect();
                            format!(
                                "{{\"path\":{},\"component\":{},\"objects\":{{{}}}}}",
                                json_string(path),
                                json_string(component),
                                obj_fields.join(",")
                            )
                        })
                        .collect();
                    format!(",\"instances\":[{}]", entries.join(","))
                }
            };
            format!("{{\"name\":{},\"kind\":{},\"failure\":{failure}{screen}{instances}}}", json_string(&test.name), json_string(test.kind))
        })
        .collect();
    let media_field = if media.is_empty() {
        String::new()
    } else {
        let rows: Vec<String> = media
            .iter()
            .map(|row| {
                format!(
                    "{{\"owner\":{},\"subject\":{},\"when\":{},\"pictures\":{}}}",
                    json_string(&row.owner),
                    json_string(&row.subject),
                    json_string(row.when.word()),
                    row.pictures
                )
            })
            .collect();
        format!(",\"media\":[{}]", rows.join(","))
    };
    let media_steps_field = if options.media_steps.is_empty() {
        String::new()
    } else {
        let mut encoded = String::from(",\"media_steps\":[");
        for (index, step) in options.media_steps.iter().enumerate() {
            if index > 0 {
                encoded.push(',');
            }
            write_media_step_json(&mut encoded, step);
        }
        encoded.push(']');
        encoded
    };
    let filter_fields = match &options.filter {
        Some(pattern) => {
            let filtered_out = options.total_tests.saturating_sub(tested.len());
            format!(
                ",\"filter\":{},\"total_tests\":{},\"filtered_out\":{}",
                json_string(pattern),
                options.total_tests,
                filtered_out
            )
        }
        None => String::new(),
    };
    let missing_media_field = if options.strict_media {
        let items: Vec<String> = options
            .missing_media
            .iter()
            .map(|item| {
                format!(
                    "{{\"key\":{},\"file\":{},\"line\":{},\"kind\":{}}}",
                    json_string(&item.key),
                    json_string(&item.file),
                    item.line,
                    json_string(item.kind),
                )
            })
            .collect();
        format!(",\"missing_media\":[{}]", items.join(","))
    } else {
        String::new()
    };
    let unused_media_field = if options.strict_media || !options.unused_media_resources.is_empty() {
        let items: Vec<String> = options
            .unused_media_resources
            .iter()
            .map(|item| {
                format!(
                    "{{\"key\":{},\"resource\":{},\"step\":{},\"kind\":{},\"file\":{},\"line\":{}}}",
                    json_string(&item.key),
                    json_string(&item.resource),
                    json_opt_string(item.step.as_deref()),
                    json_string(media_kind_name(item.kind)),
                    json_string(&item.file),
                    item.line,
                )
            })
            .collect();
        format!(",\"unused_media_resources\":[{}]", items.join(","))
    } else {
        String::new()
    };
    let unused_components_field = if options.unused_components.is_empty() {
        String::new()
    } else {
        let items: Vec<String> = options
            .unused_components
            .iter()
            .map(|item| {
                format!(
                    "{{\"name\":{},\"file\":{},\"line\":{},\"svg_count\":{},\"svg_bytes\":{}}}",
                    json_string(&item.name),
                    json_string(&item.file),
                    item.line,
                    item.svg_count,
                    item.svg_bytes,
                )
            })
            .collect();
        format!(",\"unused_components\":[{}]", items.join(","))
    };
    let svg_metrics_field = if options.svg_metrics.is_empty() {
        String::new()
    } else {
        format!(
            ",\"svg_metrics\":{{\"live_count\":{},\"live_bytes\":{},\"dead_count\":{},\"dead_bytes\":{}}}",
            options.svg_metrics.live_count,
            options.svg_metrics.live_bytes,
            options.svg_metrics.dead_count,
            options.svg_metrics.dead_bytes,
        )
    };
    let explore_field = match &options.explore_report {
        Some(explore) => format!(",\"explore\":{}", explore.json_object()),
        None => String::new(),
    };
    let advisories_field = if options.show_advisories || !options.server_read_advisories.is_empty()
    {
        format!(
            ",\"advisories\":{{\"independent_server_reads\":{}}}",
            server_read_groups_json(&options.server_read_advisories)
        )
    } else {
        String::new()
    };
    format!(
        "{{\"stage\":\"written\",\"ran_out\":false,\"more\":0,\"refusals\":[],\"faults\":[],{}:{},{}:{},\"tests\":[{}]{media_field}{media_steps_field}{missing_media_field}{unused_media_field}{unused_components_field}{svg_metrics_field}{filter_fields}{explore_field}{advisories_field}}}\n",
        json_string(warnings::FIELD),
        warnings.json(),
        json_string(warnings::MORE_FIELD),
        warnings.more,
        tests.join(",")
    )
}

fn json_opt_string(value: Option<&str>) -> String {
    match value {
        Some(text) => json_string(text),
        None => "null".to_owned(),
    }
}

fn write_settings_object(out: &mut String, fields: &BTreeMap<String, MediaSetting>) {
    out.push('{');
    for (index, (key, value)) in fields.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&json_string(key));
        out.push(':');
        value.write_json(out);
    }
    out.push('}');
}

fn write_media_step_json(out: &mut String, step: &MediaStep) {
    let _ = write!(
        out,
        "{{\"key\":{},\"resource\":{},\"step\":{},\"kind\":{},\"file\":{},\"line\":{},\"model\":{},\"prompt\":{},\"settings\":",
        json_string(&step.key),
        json_string(&step.resource),
        json_opt_string(step.step.as_deref()),
        json_string(media_kind_name(step.kind)),
        json_string(&step.file),
        step.line,
        json_string(&step.model),
        json_opt_string(step.prompt.as_deref()),
    );
    write_settings_object(out, &step.settings);
    out.push_str(",\"references\":[");
    for (index, reference) in step.references.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"field\":{},\"from_step\":{},\"from_revision\":{}}}",
            json_string(&reference.field),
            json_string(&reference.from_step),
            json_string(&reference.from_revision),
        );
    }
    let _ = write!(
        out,
        "],\"recipe\":{},\"revision\":{},\"chosen\":{},\"address\":{},\"width\":{},\"height\":{},\"bytes\":{},\"poster\":{},\"poster_width\":{},\"poster_height\":{},\"poster_bytes\":{},\"seconds\":",
        json_string(&step.recipe),
        json_string(&step.revision),
        json_opt_string(step.chosen.as_deref()),
        json_string(&step.address),
        step.width,
        step.height,
        step.bytes,
        json_opt_string(step.poster.as_deref()),
        step.poster_width,
        step.poster_height,
        step.poster_bytes,
    );
    MediaSetting::Number(step.seconds).write_json(out);
    out.push('}');
}

fn json_value(value: &TestedValue) -> Option<String> {
    match value {
        TestedValue::Number(n) => {
            if n.is_finite() { Some(format!("{n}")) } else { None }
        }
        TestedValue::Bool(flag) => Some(if *flag { "true".to_owned() } else { "false".to_owned() }),
        TestedValue::Text(text) => Some(json_string(text)),
        TestedValue::Null => Some("null".to_owned()),
    }
}

/// Where a step is written, as JSON fields: its file, its line and the
/// line's text.
fn place(at: &Written) -> String {
    format!("\"file\":{},\"line\":{},\"source\":{}", json_string(&at.file), at.line, json_string(&at.source))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

    use std::collections::BTreeMap;

    use primer_compile::warnings::Warnings;
    use primer_compile::{MediaKind, MediaReference, MediaSetting, MediaStep};
    use primer_folder::{NeedsScreen, Tested};

    use super::{ReportOptions, json, text};

    #[test]
    fn screen_needed_steps_are_reported_in_text_and_json() {
        let tested = vec![
            Tested {
                name: "departure".to_string(),
                kind: "take",
                file: "main.pr".to_string(),
                failure: None,
                needs_screen: vec![NeedsScreen { step: "swipe", line: 22 }],
                properties: Vec::new(),
            },
            Tested {
                name: "reads feed".to_string(),
                kind: "component",
                file: "main.test.pr".to_string(),
                failure: None,
                needs_screen: vec![
                    NeedsScreen { step: "scroll", line: 10 },
                    NeedsScreen { step: "flick", line: 12 },
                ],
                properties: Vec::new(),
            },
        ];
        let options = ReportOptions { filter: None, total_tests: 2, list_tests: false, ..ReportOptions::default() };
        let out = text(&[("main.pr", "")], &tested, &Warnings::default(), &[], &options);
        assert_eq!(
            out,
            "\
take departure passes; 1 step needs a screen (swipe, line 22)
test \"reads feed\" passes; 2 steps need a screen (scroll, line 10; flick, line 12)
1 file read; the program compiles, its 1 test passes, and its 1 take passes.
"
        );
        let j = json(&tested, &Warnings::default(), &[], &options);
        assert!(j.contains("\"name\":\"departure\",\"kind\":\"take\",\"failure\":null,\"needs_screen\":[{\"step\":\"swipe\",\"line\":22}]"));
        assert!(j.contains(
            "\"name\":\"reads feed\",\"kind\":\"component\",\"failure\":null,\"needs_screen\":[{\"step\":\"scroll\",\"line\":10},{\"step\":\"flick\",\"line\":12}]"
        ));
    }

    #[test]
    fn media_steps_json_handles_escaping_nested_settings_non_finite_floats_and_model3d() {
        let mut nested = BTreeMap::new();
        nested.insert("flag".to_owned(), MediaSetting::Bool(true));
        nested.insert("empty".to_owned(), MediaSetting::Null);
        nested.insert("frac".to_owned(), MediaSetting::Number(2.75));
        nested.insert("neg_zero".to_owned(), MediaSetting::Number(-0.0));
        nested.insert("whole".to_owned(), MediaSetting::Number(42.0));

        let mut settings = BTreeMap::new();
        settings.insert(
            "escaped_text".to_owned(),
            MediaSetting::Text("quote \" slash \\ line\ntab\tctrl\x07\x1f".to_owned()),
        );
        settings.insert("key\"with\\ctrl\x01".to_owned(), MediaSetting::Text("ok".to_owned()));
        settings.insert("nested".to_owned(), MediaSetting::Object(nested));
        settings.insert(
            "list".to_owned(),
            MediaSetting::List(vec![
                MediaSetting::Number(f64::NAN),
                MediaSetting::Number(f64::INFINITY),
                MediaSetting::Number(f64::NEG_INFINITY),
                MediaSetting::Bool(false),
                MediaSetting::Text("item".to_owned()),
            ]),
        );

        let escaped_prompt = "prompt \"quoted\" \\ path\nline2\tbell\x07us\x1f";
        let escaped_file = "dir/\"quoted\"\\media\t\x08.pr";

        let picture_step = MediaStep {
            kind: MediaKind::Picture,
            key: "hero/blend".to_owned(),
            resource: "hero".to_owned(),
            step: Some("blend".to_owned()),
            call: "hero()".to_owned(),
            file: escaped_file.to_owned(),
            line: 14,
            model: "xai/grok-imagine-image-2.0".to_owned(),
            prompt: Some(escaped_prompt.to_owned()),
            settings,
            references: vec![
                MediaReference {
                    field: "first".to_owned(),
                    from_step: "hero/a".to_owned(),
                    from_revision: "1".repeat(64),
                },
                MediaReference {
                    field: "second".to_owned(),
                    from_step: "hero/b".to_owned(),
                    from_revision: "2".repeat(64),
                },
            ],
            recipe: "a".repeat(64),
            revision: "b".repeat(64),
            address: ".nuxie/media/abcd.png".to_owned(),
            poster: None,
            poster_width: 0,
            poster_height: 0,
            poster_bytes: 0,
            width: 1024,
            height: 768,
            seconds: -0.0,
            chosen: Some(format!("sha256:{}", "c".repeat(64))),
            bytes: 12345,
        };

        let model3d_step = MediaStep {
            kind: MediaKind::Model3d,
            key: "mesh".to_owned(),
            resource: "mesh".to_owned(),
            step: None,
            call: "model3d(...)".to_owned(),
            file: "main.pr".to_owned(),
            line: 5,
            model: "tripo3d/h3.1/text-to-3d".to_owned(),
            prompt: None,
            settings: BTreeMap::new(),
            references: Vec::new(),
            recipe: "d".repeat(64),
            revision: "e".repeat(64),
            address: "media/mesh.glb".to_owned(),
            poster: None,
            poster_width: 0,
            poster_height: 0,
            poster_bytes: 0,
            width: 0,
            height: 0,
            seconds: f64::NAN,
            chosen: None,
            bytes: 0,
        };

        let inf_video_step = MediaStep {
            kind: MediaKind::Video,
            key: "clip_inf".to_owned(),
            resource: "clip_inf".to_owned(),
            step: None,
            call: "video(...)".to_owned(),
            file: "main.pr".to_owned(),
            line: 6,
            model: "veo-3.1-fast".to_owned(),
            prompt: None,
            settings: BTreeMap::new(),
            references: Vec::new(),
            recipe: "f".repeat(64),
            revision: "0".repeat(64),
            address: "media/clip_inf.mp4".to_owned(),
            poster: Some("media/clip_inf.poster.jpg".to_owned()),
            poster_width: 0,
            poster_height: 0,
            poster_bytes: 0,
            width: 0,
            height: 0,
            seconds: f64::INFINITY,
            chosen: None,
            bytes: 0,
        };

        let neg_inf_video_step = MediaStep {
            seconds: f64::NEG_INFINITY,
            key: "clip_neg_inf".to_owned(),
            resource: "clip_neg_inf".to_owned(),
            ..inf_video_step.clone()
        };

        let options = ReportOptions {
            media_steps: vec![picture_step, model3d_step, inf_video_step, neg_inf_video_step],
            ..ReportOptions::default()
        };
        let raw = json(&[], &Warnings::default(), &[], &options);
        assert!(raw.contains("\"neg_zero\":0"), "negative zero in settings must normalize to 0:\n{raw}");
        assert!(raw.contains("\"seconds\":0}"), "negative zero in seconds must normalize to 0:\n{raw}");
        assert!(!raw.contains(":-0"), "negative zero must never serialize as -0:\n{raw}");

        let parsed: serde_json::Value = serde_json::from_str(&raw).expect("valid JSON");
        let steps = parsed["media_steps"].as_array().expect("media_steps array");
        assert_eq!(steps.len(), 4);

        assert_eq!(steps[0]["kind"].as_str(), Some("picture"));
        assert_eq!(steps[0]["file"].as_str(), Some(escaped_file));
        assert_eq!(steps[0]["prompt"].as_str(), Some(escaped_prompt));
        assert_eq!(
            steps[0]["settings"],
            serde_json::json!({
                "escaped_text": "quote \" slash \\ line\ntab\tctrl\x07\x1f",
                "key\"with\\ctrl\x01": "ok",
                "list": [null, null, null, false, "item"],
                "nested": {
                    "empty": null,
                    "flag": true,
                    "frac": 2.75,
                    "neg_zero": 0,
                    "whole": 42
                }
            })
        );
        assert_eq!(
            steps[0]["references"],
            serde_json::json!([
                { "field": "first", "from_step": "hero/a", "from_revision": "1".repeat(64) },
                { "field": "second", "from_step": "hero/b", "from_revision": "2".repeat(64) }
            ])
        );
        assert_eq!(steps[0]["seconds"], serde_json::json!(0));

        assert_eq!(steps[1]["kind"].as_str(), Some("model3d"));
        assert!(steps[1]["step"].is_null());
        assert!(steps[1]["prompt"].is_null());
        assert!(steps[1]["seconds"].is_null());

        assert_eq!(steps[2]["kind"].as_str(), Some("video"));
        assert!(steps[2]["seconds"].is_null());

        assert_eq!(steps[3]["kind"].as_str(), Some("video"));
        assert!(steps[3]["seconds"].is_null());
    }
}
