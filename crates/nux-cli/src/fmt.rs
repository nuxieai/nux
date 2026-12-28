//! `nux fmt <path>... [--check] [--json]`: formats `.pr` files in canonical
//! zero-config Primer style (`primer-fmt`), either writing changes in place
//! (default) or checking formatting without writing (`--check`).

use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use primer_compile::json_string;
use primer_fmt::{FormatOptions, format_source_with_options};

use crate::check::{is_flag, twice};
use crate::said::{self, Said};
use crate::{CLEAN, JSON, REFUSED, asks_help, json_asked, lossy, usage};

pub(crate) const USAGE: &str = "  nux fmt <path>... [--check] [--json]
      Formats .pr files in one or more files or directories using canonical
      zero-config Primer style (2-space indent, single-line sorted `use`,
      100-col bracket wrapping, comment-preserving). Writes formatted files in
      place by default; pass --check to verify without modifying files.
      Exits 0 when all files are formatted (or updated cleanly), 1 when --check
      finds unformatted files, and 2 when the command itself is wrong.
";

const CHECK_FLAG: &str = "--check";

/// Directory names skipped during recursive `nux fmt` discovery.
const SKIP_DIRS: &[&str] = &[".git", "target", "node_modules", "dist", ".next", ".turbo"];

struct Asked {
    paths: Vec<PathBuf>,
    check: bool,
    json: bool,
}

struct DiscoveredFile {
    display_path: String,
    disk_path: PathBuf,
    source: String,
}

pub(crate) fn run(args: &[OsString], out: &mut dyn Write) -> i32 {
    if asks_help(args) {
        usage(out);
        return CLEAN;
    }
    let asked = match parse_args(args) {
        Ok(asked) => asked,
        Err(said) => return said::say(out, json_asked(args), &[said]),
    };

    let discovered = match collect_targets(&asked.paths) {
        Ok(files) => files,
        Err(saids) => return said::say(out, asked.json, &saids),
    };

    let mut changed_paths: Vec<String> = Vec::new();
    let mut write_errors: Vec<Said> = Vec::new();

    for entry in &discovered {
        let res = format_source_with_options(&entry.source, FormatOptions::default());
        if res.changed {
            changed_paths.push(entry.display_path.clone());
            if !asked.check
                && let Err(err) = write_disk_file(&entry.disk_path, &entry.display_path, &res.formatted)
            {
                write_errors.push(err);
            }
        }
    }

    if !write_errors.is_empty() {
        return said::say(out, asked.json, &write_errors);
    }

    let ok = !asked.check || changed_paths.is_empty();
    let wrote = !asked.check;

    if asked.json {
        let mut json = String::new();
        let _ = write!(
            json,
            "{{\"ok\":{},\"check\":{},\"wrote\":{},\"files_scanned\":{},\"files_changed\":{},\"changed\":[",
            ok,
            asked.check,
            wrote,
            discovered.len(),
            changed_paths.len(),
        );
        for (idx, path) in changed_paths.iter().enumerate() {
            if idx > 0 {
                json.push(',');
            }
            json.push_str(&json_string(path));
        }
        json.push_str("]}");
        let _ = writeln!(out, "{json}");
    } else if asked.check {
        if changed_paths.is_empty() {
            let _ = writeln!(
                out,
                "All {} .pr file(s) are canonically formatted.",
                discovered.len()
            );
        } else {
            for path in &changed_paths {
                let _ = writeln!(out, "would format {path}");
            }
            let _ = writeln!(
                out,
                "{} of {} .pr file(s) need formatting. Run `nux fmt` to apply.",
                changed_paths.len(),
                discovered.len()
            );
        }
    } else if changed_paths.is_empty() {
        let _ = writeln!(
            out,
            "All {} .pr file(s) already formatted.",
            discovered.len()
        );
    } else {
        for path in &changed_paths {
            let _ = writeln!(out, "formatted {path}");
        }
        let _ = writeln!(
            out,
            "Formatted {} of {} .pr file(s).",
            changed_paths.len(),
            discovered.len()
        );
    }

    if ok { CLEAN } else { REFUSED }
}

fn parse_args(args: &[OsString]) -> Result<Asked, Said> {
    let mut paths = Vec::new();
    let mut check = false;
    let mut json = false;

    for arg in args {
        if arg == CHECK_FLAG {
            if check {
                return Err(twice(CHECK_FLAG));
            }
            check = true;
        } else if arg == JSON {
            if json {
                return Err(twice(JSON));
            }
            json = true;
        } else if is_flag(arg) {
            return Err(Said::about_line(
                &said::UNKNOWN_FLAG,
                format!("`{}` is not a flag of `nux fmt`", lossy(arg)),
            ));
        } else {
            paths.push(PathBuf::from(arg));
        }
    }

    if paths.is_empty() {
        return Err(Said::about_line(
            &said::NO_FOLDER,
            "`nux fmt` takes at least one `.pr` file or directory path".to_owned(),
        ));
    }

    Ok(Asked { paths, check, json })
}

fn collect_targets(paths: &[PathBuf]) -> Result<Vec<DiscoveredFile>, Vec<Said>> {
    let mut found = Vec::new();
    let mut errors = Vec::new();

    for target in paths {
        let shown = normalize_display(target);
        let meta = match fs::symlink_metadata(target) {
            Ok(meta) => meta,
            Err(error) => {
                errors.push(Said::about(
                    &said::UNREADABLE,
                    shown.clone(),
                    format!("`{shown}` cannot be read: {error}"),
                ));
                continue;
            }
        };
        if meta.file_type().is_symlink() {
            errors.push(Said::about(
                &said::UNREADABLE,
                shown.clone(),
                format!("refusing to follow symbolic link `{shown}`"),
            ));
            continue;
        }
        if meta.is_dir() {
            walk_dir(target, target, &mut found, &mut errors);
        } else if meta.is_file() {
            if !is_pr_file(target) {
                errors.push(Said::about(
                    &said::BAD_VALUE,
                    shown.clone(),
                    format!("`{shown}` is not a `.pr` file"),
                ));
                continue;
            }
            match read_utf8(target, &shown) {
                Ok(source) => found.push(DiscoveredFile {
                    display_path: shown,
                    disk_path: target.clone(),
                    source,
                }),
                Err(said) => errors.push(said),
            }
        }
    }

    if !errors.is_empty() {
        return Err(errors);
    }
    found.sort_by(|a, b| a.display_path.cmp(&b.display_path));
    Ok(found)
}

fn walk_dir(
    root: &Path,
    dir: &Path,
    found: &mut Vec<DiscoveredFile>,
    errors: &mut Vec<Said>,
) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            let shown = normalize_display(dir);
            errors.push(Said::about(
                &said::UNREADABLE,
                shown.clone(),
                format!("`{shown}` cannot be listed: {error}"),
            ));
            return;
        }
    };
    let mut sorted: Vec<_> = entries.filter_map(Result::ok).collect();
    sorted.sort_by_key(|entry| entry.file_name());

    for entry in sorted {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            let name = lossy(&entry.file_name());
            if SKIP_DIRS.contains(&name.as_str()) || name.starts_with("bazel-") {
                continue;
            }
            walk_dir(root, &path, found, errors);
        } else if file_type.is_file() && is_pr_file(&path) {
            let display = path
                .strip_prefix(root)
                .map(normalize_display)
                .unwrap_or_else(|_| normalize_display(&path));
            let display = if root.as_os_str() == "." || root.as_os_str().is_empty() {
                display
            } else {
                format!(
                    "{}/{}",
                    normalize_display(root).trim_end_matches('/'),
                    display
                )
            };
            match read_utf8(&path, &display) {
                Ok(source) => found.push(DiscoveredFile {
                    display_path: display,
                    disk_path: path,
                    source,
                }),
                Err(said) => errors.push(said),
            }
        }
    }
}

fn is_pr_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| name.ends_with(".pr"))
}

fn normalize_display(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn read_utf8(path: &Path, shown: &str) -> Result<String, Said> {
    let bytes = fs::read(path).map_err(|error| {
        Said::about(
            &said::UNREADABLE,
            shown.to_owned(),
            format!("`{shown}` cannot be read: {error}"),
        )
    })?;
    String::from_utf8(bytes).map_err(|_| {
        Said::about(
            &said::NOT_TEXT,
            shown.to_owned(),
            format!("`{shown}` is not UTF-8 text"),
        )
    })
}

fn write_disk_file(disk_path: &Path, shown: &str, content: &str) -> Result<(), Said> {
    if let Ok(meta) = fs::symlink_metadata(disk_path)
        && meta.file_type().is_symlink()
    {
        return Err(Said::about(
            &said::NOT_WRITTEN,
            shown.to_owned(),
            format!("refusing to write through symbolic link `{shown}`"),
        ));
    }
    fs::write(disk_path, content.as_bytes()).map_err(|error| {
        Said::about(
            &said::NOT_WRITTEN,
            shown.to_owned(),
            format!("`{shown}` could not be written: {error}"),
        )
    })
}
