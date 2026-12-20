//! `nux init [dir] [--bundle-id <id>] [--nuxie | --platform <standalone|nuxie>] [--force] [--json]`:
//! scaffolds a minimal Primer Experience (`nux.toml`, `main.pr`, `main.test.pr`)
//! ready for `nux check`, `nux build --archive`, or Nuxie GitHub Sync.

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use primer_compile::json_string;

use crate::check::{PLATFORM_FLAG, is_flag, parse_platform_arg, twice};
use crate::manifest_config::{MANIFEST_FILE_NAME, TargetPlatform};
use crate::note::not_written;
use crate::said::{self, Said};
use crate::signing::{BUNDLE_ID_FLAG, FORCE_FLAG, fail_op, write_atomic};
use crate::{CLEAN, JSON, asks_help, json_asked, lossy, usage};

const NUXIE_FLAG: &str = "--nuxie";

pub(crate) const USAGE: &str = "  nux init [dir] [--bundle-id <id>] [--nuxie | --platform <standalone|nuxie>] [--force] [--json]
      Scaffolds a Primer Experience in [dir] (default `.`): nux.toml,
      main.pr, and main.test.pr. Defaults to `platform = \"standalone\"`;
      pass `--nuxie` or `--platform nuxie` for a Nuxie Cloud Experience.
      Refuses overwriting existing files unless --force is passed. Exits
      0 when written, 1 when files already exist, and 2 when arguments
      are wrong.
";

const TEMPLATE_MAIN: &str = r#"routes nav
  welcome "/"

event client opened()

component App
  state ready = false

  on opened
    open

  action open
    nav = push(nav, path("welcome"))

  action accept
    ready = true

  view
    for e in stack(nav) key=e.id
      Welcome ready=ready accept=accept

component Welcome
  props
    ready: boolean
    accept: action

  view
    column padding=24 gap=16
      text (ready ? "Ready to build" : "Welcome to Nux") id="heading" font-size=24
      button id="continue" press=accept
        text "Continue"
"#;

const TEMPLATE_TEST: &str = r#"test "welcome screen updates on tap"
  event opened
  expect text "heading" == "Welcome to Nux"
  tap "continue"
  expect text "heading" == "Ready to build"
"#;

pub(crate) fn run(args: &[OsString], out: &mut dyn Write) -> i32 {
    if asks_help(args) {
        usage(out);
        return CLEAN;
    }
    let json = json_asked(args);
    let mut dir: Option<PathBuf> = None;
    let mut bundle_id: Option<String> = None;
    let mut nuxie_flag = false;
    let mut platform_flag: Option<TargetPlatform> = None;
    let mut force = false;

    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if arg == JSON {
            continue;
        } else if arg == FORCE_FLAG {
            if force {
                return said::say(out, json, &[twice(FORCE_FLAG)]);
            }
            force = true;
        } else if arg == NUXIE_FLAG {
            if nuxie_flag {
                return said::say(out, json, &[twice(NUXIE_FLAG)]);
            }
            nuxie_flag = true;
        } else if arg == PLATFORM_FLAG {
            if platform_flag.is_some() {
                return said::say(out, json, &[twice(PLATFORM_FLAG)]);
            }
            match rest.next().filter(|v| !is_flag(v)) {
                Some(v) => match parse_platform_arg(&lossy(v)) {
                    Ok(parsed) => platform_flag = Some(parsed),
                    Err(err) => return said::say(out, json, &[err]),
                },
                None => {
                    return said::say(
                        out,
                        json,
                        &[Said::about_line(
                            &said::NO_VALUE,
                            format!("`{PLATFORM_FLAG}` has no platform (`standalone` or `nuxie`) after it"),
                        )],
                    );
                }
            }
        } else if arg == BUNDLE_ID_FLAG {
            if bundle_id.is_some() {
                return said::say(out, json, &[twice(BUNDLE_ID_FLAG)]);
            }
            match rest.next().filter(|v| !is_flag(v)) {
                Some(v) => {
                    let s = lossy(v);
                    if s.trim().is_empty() {
                        return said::say(
                            out,
                            json,
                            &[Said::about_line(
                                &said::BAD_VALUE,
                                format!("`{BUNDLE_ID_FLAG}` must not be empty"),
                            )],
                        );
                    }
                    bundle_id = Some(s);
                }
                None => {
                    return said::say(
                        out,
                        json,
                        &[Said::about_line(
                            &said::NO_VALUE,
                            format!("`{BUNDLE_ID_FLAG}` has no id after it"),
                        )],
                    );
                }
            }
        } else if is_flag(arg) {
            return said::say(
                out,
                json,
                &[Said::about_line(
                    &said::UNKNOWN_FLAG,
                    format!("`{}` is not a flag of `nux init`", lossy(arg)),
                )],
            );
        } else if dir.is_none() {
            dir = Some(PathBuf::from(arg));
        } else {
            return said::say(
                out,
                json,
                &[Said::about_line(
                    &said::EXTRA_ARGUMENT,
                    format!("`{}` follows the target directory", lossy(arg)),
                )],
            );
        }
    }

    if nuxie_flag && platform_flag.is_some() {
        return said::say(
            out,
            json,
            &[Said::about_line(
                &said::BAD_VALUE,
                format!(
                    "`{NUXIE_FLAG}` cannot be combined with `{PLATFORM_FLAG}` (use either `{NUXIE_FLAG}` or `{PLATFORM_FLAG} <standalone|nuxie>`)"
                ),
            )],
        );
    }
    let platform = if nuxie_flag {
        TargetPlatform::Nuxie
    } else {
        platform_flag.unwrap_or(TargetPlatform::Standalone)
    };
    let platform_word = match platform {
        TargetPlatform::Standalone => "standalone",
        TargetPlatform::Nuxie => "nuxie",
    };

    let target = dir.unwrap_or_else(|| PathBuf::from("."));
    if target.as_os_str().is_empty() {
        return said::say(
            out,
            json,
            &[Said::about_line(
                &said::BAD_VALUE,
                "target directory for `nux init` must not be empty".to_owned(),
            )],
        );
    }

    let resolved_bundle_id = bundle_id.unwrap_or_else(|| default_bundle_id(&target));
    let nux_toml = format!(
        "[experience]\nroot = \"main\"\nbundle_id = {}\nplatform = \"{platform_word}\"\n",
        json_string(&resolved_bundle_id),
    );

    let files: [(&str, &str); 3] = [
        (MANIFEST_FILE_NAME, &nux_toml),
        ("main.pr", TEMPLATE_MAIN),
        ("main.test.pr", TEMPLATE_TEST),
    ];

    if let Ok(meta) = fs::symlink_metadata(&target) {
        if meta.file_type().is_symlink() {
            return fail_op(
                out,
                json,
                "init.symlink",
                &format!("refusing to scaffold into symlinked path `{}`", target.display()),
            );
        }
        if !meta.file_type().is_dir() {
            return fail_op(
                out,
                json,
                "init.not_dir",
                &format!("target `{}` exists and is not a directory", target.display()),
            );
        }
    }

    for (name, _) in &files {
        let path = target.join(name);
        if let Ok(meta) = fs::symlink_metadata(&path) {
            if meta.file_type().is_symlink() {
                return fail_op(
                    out,
                    json,
                    "init.symlink",
                    &format!("refusing to overwrite symlink `{}`", path.display()),
                );
            }
            if !meta.file_type().is_file() {
                return fail_op(
                    out,
                    json,
                    "init.not_file",
                    &format!("refusing to overwrite non-file entry `{}`", path.display()),
                );
            }
            if !force {
                return fail_op(
                    out,
                    json,
                    "init.exists",
                    &format!(
                        "refusing to overwrite existing `{}` (pass `{FORCE_FLAG}` to replace)",
                        path.display()
                    ),
                );
            }
        }
    }

    if let Err(error) = fs::create_dir_all(&target) {
        return said::say(out, json, &[not_written(&target, &error.to_string())]);
    }
    let mut created: Vec<PathBuf> = Vec::with_capacity(files.len());
    for (name, contents) in &files {
        let path = target.join(name);
        if force {
            if let Err(error) = write_atomic(&path, contents.as_bytes()) {
                return said::say(out, json, &[not_written(&path, &error)]);
            }
        } else {
            let mut opts = OpenOptions::new();
            opts.write(true).create_new(true);
            match opts.open(&path) {
                Ok(mut file) => {
                    if let Err(error) = file.write_all(contents.as_bytes()) {
                        drop(file);
                        let _ = fs::remove_file(&path);
                        for prev in &created {
                            let _ = fs::remove_file(prev);
                        }
                        return said::say(out, json, &[not_written(&path, &error.to_string())]);
                    }
                    created.push(path);
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    for prev in &created {
                        let _ = fs::remove_file(prev);
                    }
                    return fail_op(
                        out,
                        json,
                        "init.exists",
                        &format!(
                            "refusing to overwrite existing `{}` (pass `{FORCE_FLAG}` to replace)",
                            path.display()
                        ),
                    );
                }
                Err(error) => {
                    for prev in &created {
                        let _ = fs::remove_file(prev);
                    }
                    return said::say(out, json, &[not_written(&path, &error.to_string())]);
                }
            }
        }
    }

    let shown = lossy(target.as_os_str());
    if json {
        let line = format!(
            "{{\"initialized\":{},\"bundleId\":{},\"platform\":{},\"files\":[\"{MANIFEST_FILE_NAME}\",\"main.pr\",\"main.test.pr\"]}}\n",
            json_string(&shown),
            json_string(&resolved_bundle_id),
            json_string(platform_word),
        );
        let _ = out.write_all(line.as_bytes());
    } else {
        let msg = match platform {
            TargetPlatform::Standalone => format!(
                "Initialized standalone Primer Experience in `{shown}` (bundleId: `{resolved_bundle_id}`).\nNext: run `nux check {shown}` and `nux build {shown} dist.nux --archive`.\n"
            ),
            TargetPlatform::Nuxie => format!(
                "Initialized Nuxie Primer Experience in `{shown}` (bundleId: `{resolved_bundle_id}`).\nNext: run `nux check {shown}` or push to your linked GitHub repository.\n"
            ),
        };
        let _ = out.write_all(msg.as_bytes());
    }
    CLEAN
}

fn default_bundle_id(target: &Path) -> String {
    let raw_name = target
        .file_name()
        .map(lossy)
        .or_else(|| {
            fs::canonicalize(target)
                .ok()
                .and_then(|p| p.file_name().map(lossy))
        })
        .unwrap_or_default();
    let slug: String = raw_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_owned();
    if slug.is_empty() {
        "com.example.experience".to_owned()
    } else {
        format!("com.example.{slug}")
    }
}
