//! `nux callers <folder> <symbol> [--root <name>] [--lib <pkg>=<dir>]...
//!              [--standalone | --platform <standalone|nuxie>] [--json]`
//!
//! Read-only compiler-backed symbol definition and reference query powered by
//! [`primer_compile::refs::SymbolIndex`].

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::Write;
use std::path::PathBuf;

use primer_compile::json_string;
use primer_compile::refs::{RefKind, SelectorResolution, SymbolDef, SymbolRef};

use crate::check::{
    LIB_FLAG, PLATFORM_FLAG, ROOT_FLAG, STANDALONE_FLAG, is_flag, parse_lib_arg,
    parse_platform_arg, resolve_cli_platform, twice,
};
use crate::diff::{FolderCheckOutcome, check_folder_with_refs};
use crate::manifest_config::TargetPlatform;
use crate::said::{self, Said};
use crate::{CLEAN, JSON, REFUSED, asks_help, json_asked, lossy, usage};

pub(crate) const USAGE: &str = "  nux callers <folder> <symbol> [--root <name>] [--lib <pkg>=<dir>]...
              [--standalone | --platform <standalone|nuxie>] [--json]
      Read-only compiler-backed query listing the definition site and all
      references to <symbol> grouped by role (call, read, write, prop, import,
      story, take, ...). Supports qualified selectors (Component.action,
      Shape.field) or unique top-level names; lists disambiguation candidates
      when a bare name matches multiple symbols.
      Exits 0 on match, 1 on compile refusal, unknown or ambiguous symbol,
      and 2 when the command itself is wrong.
";

struct Asked {
    folder: PathBuf,
    symbol: String,
    json: bool,
    root: Option<String>,
    libs: Vec<(String, PathBuf)>,
    platform: Option<TargetPlatform>,
}

fn parse_args(args: &[OsString]) -> Result<Asked, Said> {
    let mut positionals: Vec<OsString> = Vec::new();
    let mut json = false;
    let mut root: Option<String> = None;
    let mut libs: Vec<(String, PathBuf)> = Vec::new();
    let mut standalone_flag = false;
    let mut platform_flag: Option<TargetPlatform> = None;

    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if arg == JSON {
            if json {
                return Err(twice(JSON));
            }
            json = true;
        } else if arg == STANDALONE_FLAG {
            if standalone_flag {
                return Err(twice(STANDALONE_FLAG));
            }
            standalone_flag = true;
        } else if arg == PLATFORM_FLAG {
            if platform_flag.is_some() {
                return Err(twice(PLATFORM_FLAG));
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => platform_flag = Some(parse_platform_arg(&lossy(value))?),
                None => {
                    return Err(Said::about_line(
                        &said::NO_VALUE,
                        format!("`{PLATFORM_FLAG}` has no platform (`standalone` or `nuxie`) after it"),
                    ));
                }
            }
        } else if arg == ROOT_FLAG {
            if root.is_some() {
                return Err(twice(ROOT_FLAG));
            }
            match rest.next().filter(|name| !is_flag(name)) {
                Some(name) => root = Some(lossy(name)),
                None => {
                    return Err(Said::about_line(
                        &said::NO_VALUE,
                        format!("`{ROOT_FLAG}` has no name after it"),
                    ));
                }
            }
        } else if arg == LIB_FLAG {
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => {
                    let (prefix, dir) = parse_lib_arg(&lossy(value))?;
                    if libs.iter().any(|(existing, _)| existing == &prefix) {
                        return Err(Said::about_line(
                            &said::FLAG_TWICE,
                            format!("`{LIB_FLAG}` is given twice for library `{prefix}`"),
                        ));
                    }
                    libs.push((prefix, dir));
                }
                None => {
                    return Err(Said::about_line(
                        &said::NO_VALUE,
                        format!("`{LIB_FLAG}` has no `<pkg>=<dir>` after it"),
                    ));
                }
            }
        } else if is_flag(arg) {
            return Err(Said::about_line(
                &said::UNKNOWN_FLAG,
                format!("`{}` is not a flag of `nux callers`", lossy(arg)),
            ));
        } else if positionals.len() >= 2 {
            return Err(Said::about_line(
                &said::EXTRA_ARGUMENT,
                format!("`{}` is an unexpected extra argument to `nux callers`", lossy(arg)),
            ));
        } else {
            positionals.push(arg.clone());
        }
    }

    let platform = resolve_cli_platform(standalone_flag, platform_flag)?;
    let mut iter = positionals.into_iter();
    let Some(folder_os) = iter.next() else {
        return Err(Said::about_line(
            &said::NO_FOLDER,
            "missing `<folder>` and `<symbol>` arguments".to_owned(),
        ));
    };
    let Some(symbol_os) = iter.next() else {
        return Err(Said::about_line(
            &said::BAD_VALUE,
            "missing `<symbol>` argument after `<folder>`".to_owned(),
        ));
    };
    let symbol = lossy(&symbol_os);
    if symbol.trim().is_empty() {
        return Err(Said::about_line(
            &said::BAD_VALUE,
            "`<symbol>` must not be empty".to_owned(),
        ));
    }

    Ok(Asked {
        folder: PathBuf::from(folder_os),
        symbol,
        json,
        root,
        libs,
        platform,
    })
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

    let checked_folder = match check_folder_with_refs(
        &asked.folder,
        asked.root.as_deref(),
        &asked.libs,
        asked.platform,
        true,
        "nux callers",
    ) {
        FolderCheckOutcome::Checked(done) => done,
        FolderCheckOutcome::CommandError(saids) => return said::say(out, asked.json, &saids),
        FolderCheckOutcome::Refused {
            refused,
            files,
            library_files,
        } => {
            let all_files: Vec<(&str, &str)> = files
                .iter()
                .chain(library_files.iter())
                .map(|(p, t)| (p.as_str(), t.as_str()))
                .collect();
            if asked.json {
                let _ = writeln!(out, "{}", refused.json());
            } else {
                let _ = out.write_all(refused.text(&all_files).as_bytes());
            }
            return REFUSED;
        }
    };

    let Some(index) = checked_folder.checked.symbols.as_ref() else {
        let msg = format!("no symbol matches `{}`", asked.symbol);
        write_not_found(out, asked.json, &asked.symbol, &msg);
        return REFUSED;
    };

    let file_paths: Vec<String> = checked_folder
        .checked
        .files
        .iter()
        .map(|f| display_path(&checked_folder.files, &f.path))
        .collect();

    match index.resolve_selector(&asked.symbol, &file_paths) {
        SelectorResolution::NotFound => {
            let msg = format!("no symbol matches `{}`", asked.symbol);
            write_not_found(out, asked.json, &asked.symbol, &msg);
            REFUSED
        }
        SelectorResolution::Ambiguous(candidates) => {
            write_ambiguous(out, asked.json, &asked.symbol, &candidates, &file_paths);
            REFUSED
        }
        SelectorResolution::Exact(def) => {
            let refs = index.refs_for(def.id);
            if asked.json {
                let json = render_exact_json(
                    &asked.symbol,
                    def,
                    &refs,
                    &file_paths,
                    &checked_folder.files,
                    &checked_folder.library_files,
                );
                let _ = writeln!(out, "{json}");
            } else {
                let text = render_exact_text(
                    def,
                    &refs,
                    &file_paths,
                    &checked_folder.files,
                    &checked_folder.library_files,
                );
                let _ = out.write_all(text.as_bytes());
            }
            CLEAN
        }
    }
}

fn display_path(files: &[(String, String)], checked_path: &str) -> String {
    let with_ext = format!("{checked_path}.pr");
    if files.iter().any(|(p, _)| p == &with_ext) {
        with_ext
    } else {
        checked_path.to_owned()
    }
}

fn role_bucket(kind: RefKind) -> &'static str {
    match kind {
        RefKind::Call => "call",
        RefKind::Read => "read",
        RefKind::Write => "write",
        RefKind::Construct => "construct",
        RefKind::Pattern | RefKind::IsTest => "pattern",
        RefKind::TypeRef => "type",
        RefKind::PropArg | RefKind::ShorthandProp => "prop",
        RefKind::Import | RefKind::AliasImport => "import",
        RefKind::StyleRef => "style",
        RefKind::RouteRef => "route",
        RefKind::EventRef => "event",
        RefKind::StoryRef => "story",
        RefKind::TakeRef => "take",
    }
}

fn source_line_text<'a>(
    file_path: &str,
    line: u32,
    files: &'a [(String, String)],
    library_files: &'a [(String, String)],
) -> &'a str {
    let text = files
        .iter()
        .chain(library_files.iter())
        .find(|(p, _)| p == file_path)
        .map(|(_, t)| t.as_str());
    let Some(text) = text else {
        return "";
    };
    let idx = usize::try_from(line.saturating_sub(1)).unwrap_or(0);
    text.lines().nth(idx).map_or("", str::trim)
}

fn write_not_found(out: &mut dyn Write, json: bool, selector: &str, message: &str) {
    if json {
        let _ = writeln!(
            out,
            "{{\"ok\":false,\"error\":\"not_found\",\"selector\":{},\"message\":{}}}",
            json_string(selector),
            json_string(message),
        );
    } else {
        let _ = writeln!(out, "{message}");
    }
}

fn disambiguated_candidate_selector(
    candidate: &SymbolDef,
    file: &str,
    candidates: &[&SymbolDef],
) -> String {
    let dup_qname = candidates
        .iter()
        .filter(|other| other.qualified_name == candidate.qualified_name)
        .count()
        > 1;
    if candidate.owner.is_none() || dup_qname {
        format!("{file}::{}", candidate.qualified_name)
    } else {
        candidate.qualified_name.clone()
    }
}

fn write_ambiguous(
    out: &mut dyn Write,
    json: bool,
    selector: &str,
    candidates: &[&SymbolDef],
    file_paths: &[String],
) {
    if json {
        let mut buf = String::new();
        let _ = write!(
            buf,
            "{{\"ok\":false,\"error\":\"ambiguous\",\"selector\":{},\"message\":{},\"candidates\":[",
            json_string(selector),
            json_string(&format!(
                "symbol `{selector}` matches {} declarations; qualify it",
                candidates.len()
            )),
        );
        for (i, c) in candidates.iter().enumerate() {
            if i > 0 {
                buf.push(',');
            }
            let file = file_paths
                .get(c.file.0)
                .map_or("<unknown>", String::as_str);
            let qualified_hint = disambiguated_candidate_selector(c, file, candidates);
            let _ = write!(
                buf,
                "{{\"qualified_name\":{},\"kind\":{},\"file\":{},\"line\":{},\"column\":{}}}",
                json_string(&qualified_hint),
                json_string(c.kind.as_str()),
                json_string(file),
                c.name_span.start.line,
                c.name_span.start.column,
            );
        }
        buf.push_str("]}");
        let _ = writeln!(out, "{buf}");
    } else {
        let _ = writeln!(
            out,
            "Symbol `{selector}` is ambiguous ({} matches). Qualify as one of:",
            candidates.len()
        );
        for c in candidates {
            let file = file_paths
                .get(c.file.0)
                .map_or("<unknown>", String::as_str);
            let qualified_hint = disambiguated_candidate_selector(c, file, candidates);
            let _ = writeln!(
                out,
                "  {} ({}) at {}:{}:{}",
                qualified_hint,
                c.kind.as_str(),
                file,
                c.name_span.start.line,
                c.name_span.start.column
            );
        }
    }
}

fn write_ref_json(
    buf: &mut String,
    sym_ref: &SymbolRef,
    file_paths: &[String],
    files: &[(String, String)],
    library_files: &[(String, String)],
) {
    let file = file_paths
        .get(sym_ref.file.0)
        .map_or("<unknown>", String::as_str);
    let line_text = source_line_text(file, sym_ref.span.start.line, files, library_files);
    let _ = write!(
        buf,
        "{{\"file\":{},\"start\":{{\"line\":{},\"column\":{}}},\"end\":{{\"line\":{},\"column\":{}}},\"role\":{},\"kind\":{},\"via_alias\":{},\"line_text\":{}}}",
        json_string(file),
        sym_ref.span.start.line,
        sym_ref.span.start.column,
        sym_ref.span.end.line,
        sym_ref.span.end.column,
        json_string(role_bucket(sym_ref.kind)),
        json_string(sym_ref.kind.as_str()),
        sym_ref.via_alias,
        json_string(line_text),
    );
}

fn render_exact_json(
    selector: &str,
    def: &SymbolDef,
    refs: &[&SymbolRef],
    file_paths: &[String],
    files: &[(String, String)],
    library_files: &[(String, String)],
) -> String {
    let def_file = file_paths
        .get(def.file.0)
        .map_or("<unknown>", String::as_str);
    let owner_json = def
        .owner
        .as_deref()
        .map_or_else(|| "null".to_owned(), json_string);

    let mut groups: BTreeMap<&'static str, Vec<&SymbolRef>> = BTreeMap::new();
    for sym_ref in refs {
        groups
            .entry(role_bucket(sym_ref.kind))
            .or_default()
            .push(*sym_ref);
    }

    let mut out = String::new();
    let _ = write!(
        out,
        "{{\"ok\":true,\"selector\":{},\"definition\":{{\"name\":{},\"qualified_name\":{},\"kind\":{},\"owner\":{},\"file\":{},\"start\":{{\"line\":{},\"column\":{}}},\"end\":{{\"line\":{},\"column\":{}}},\"is_library\":{}}},\"total_references\":{},\"groups\":{{",
        json_string(selector),
        json_string(&def.name),
        json_string(&def.qualified_name),
        json_string(def.kind.as_str()),
        owner_json,
        json_string(def_file),
        def.name_span.start.line,
        def.name_span.start.column,
        def.name_span.end.line,
        def.name_span.end.column,
        def.is_library,
        refs.len(),
    );

    for (gi, (role, bucket)) in groups.iter().enumerate() {
        if gi > 0 {
            out.push(',');
        }
        let _ = write!(out, "{}:[", json_string(role));
        for (ri, sym_ref) in bucket.iter().enumerate() {
            if ri > 0 {
                out.push(',');
            }
            write_ref_json(&mut out, sym_ref, file_paths, files, library_files);
        }
        out.push(']');
    }

    out.push_str("},\"references\":[");
    for (ri, sym_ref) in refs.iter().enumerate() {
        if ri > 0 {
            out.push(',');
        }
        write_ref_json(&mut out, sym_ref, file_paths, files, library_files);
    }
    out.push_str("]}");
    out
}

fn render_exact_text(
    def: &SymbolDef,
    refs: &[&SymbolRef],
    file_paths: &[String],
    files: &[(String, String)],
    library_files: &[(String, String)],
) -> String {
    let def_file = file_paths
        .get(def.file.0)
        .map_or("<unknown>", String::as_str);
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{} {} ({}:{}:{})",
        def.kind.as_str(),
        def.qualified_name,
        def_file,
        def.name_span.start.line,
        def.name_span.start.column,
    );
    if refs.is_empty() {
        let _ = writeln!(out, "0 references.");
        return out;
    }

    let mut groups: BTreeMap<&'static str, Vec<&SymbolRef>> = BTreeMap::new();
    for sym_ref in refs {
        groups
            .entry(role_bucket(sym_ref.kind))
            .or_default()
            .push(*sym_ref);
    }
    let noun = if refs.len() == 1 {
        "reference"
    } else {
        "references"
    };
    let _ = writeln!(out, "{} {noun}:", refs.len());
    for (role, bucket) in groups {
        let _ = writeln!(out, "  {role} ({}):", bucket.len());
        for sym_ref in bucket {
            let file = file_paths
                .get(sym_ref.file.0)
                .map_or("<unknown>", String::as_str);
            let line_text = source_line_text(file, sym_ref.span.start.line, files, library_files);
            let alias_note = if sym_ref.via_alias { " [via alias]" } else { "" };
            if line_text.is_empty() {
                let _ = writeln!(
                    out,
                    "    {}:{}:{}{alias_note}",
                    file, sym_ref.span.start.line, sym_ref.span.start.column
                );
            } else {
                let _ = writeln!(
                    out,
                    "    {}:{}:{}{alias_note}  {line_text}",
                    file, sym_ref.span.start.line, sym_ref.span.start.column
                );
            }
        }
    }
    out
}
