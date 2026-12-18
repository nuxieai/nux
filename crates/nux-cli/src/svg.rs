//! `nux svg <file>`: converts an SVG file into Nux inline `svg` lines printed
//! to stdout (Goal 2 Ask C2).

use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::Path;

use primer_compile::{json_string, svg};

use crate::{CLEAN, JSON, REFUSED, WRONG, asks_help, json_asked, lossy, said};

pub const USAGE: &str = "  nux svg <file> [--indent <n>] [--json]  Converts an SVG file into Primer inline `svg` lines.\n";

const INDENT_FLAG: &str = "--indent";

pub fn run(args: &[OsString], out: &mut dyn Write) -> i32 {
    if asks_help(args) {
        let _ = write!(out, "{USAGE}");
        return CLEAN;
    }
    let json = json_asked(args);
    let mut file: Option<&OsString> = None;
    let mut indent: usize = 0;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == JSON {
            continue;
        }
        if arg == INDENT_FLAG {
            let Some(val) = iter.next() else {
                let message = format!("`{INDENT_FLAG}` takes a number of spaces after it");
                return said::say(out, json, &[said::Said::about_line(&said::NO_VALUE, message)]);
            };
            let raw = lossy(val);
            match raw.parse::<usize>() {
                Ok(n) if n <= 64 => indent = n,
                _ => {
                    let message = format!("`{INDENT_FLAG}` expects a whole number of spaces from 0 to 64, not `{raw}`");
                    return said::say(out, json, &[said::Said::about_line(&said::UNKNOWN_FLAG, message)]);
                }
            }
            continue;
        }
        let text = lossy(arg);
        if text.starts_with('-') {
            let message = format!("`nux svg` takes no flag `{text}`");
            return said::say(out, json, &[said::Said::about_line(&said::UNKNOWN_FLAG, message)]);
        }
        if file.is_some() {
            let message = format!("`nux svg` takes one SVG file, and `{text}` is another");
            return said::say(out, json, &[said::Said::about_line(&said::EXTRA_ARGUMENT, message)]);
        }
        file = Some(arg);
    }

    let Some(file) = file else {
        let message = "`nux svg` needs the path of an SVG file: `nux svg <file>`".to_owned();
        return said::say(out, json, &[said::Said::about_line(&said::NO_FOLDER, message)]);
    };

    let path = Path::new(file);
    let markup = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => {
            let message = format!("could not read `{}`: {error}", path.display());
            return said::say(out, json, &[said::Said::about(&said::NO_FOLDER, path.display().to_string(), message)]);
        }
    };

    match svg::convert_markup(&markup, indent) {
        Ok(conversion) => {
            if json {
                let _ = write!(out, "{{\"lines\":{},\"dropped\":[", json_string(&conversion.lines));
                for (i, item) in conversion.dropped.iter().enumerate() {
                    if i > 0 {
                        let _ = write!(out, ",");
                    }
                    let _ = write!(out, "{}", json_string(item));
                }
                let _ = writeln!(out, "]}}");
            } else {
                let _ = write!(out, "{}", conversion.lines);
                if !conversion.dropped.is_empty() {
                    let _ = writeln!(out, "// dropped: {}", conversion.dropped.join(", "));
                }
            }
            CLEAN
        }
        Err(refusals) => {
            if json {
                let _ = write!(out, "{{\"refusals\":[");
                for (i, r) in refusals.iter().enumerate() {
                    if i > 0 {
                        let _ = write!(out, ",");
                    }
                    let _ = write!(out, "{{\"message\":{}", json_string(&r.message));
                    if let Some(line) = r.line {
                        let _ = write!(out, ",\"line\":{line}");
                    }
                    if let Some(col) = r.column {
                        let _ = write!(out, ",\"column\":{col}");
                    }
                    let _ = write!(out, "}}");
                }
                let _ = writeln!(out, "]}}");
            } else {
                for r in &refusals {
                    let _ = writeln!(out, "{}: {}", path.display(), r.message);
                }
            }
            let _ = WRONG;
            REFUSED
        }
    }
}
