//! What the identity check builds, and how each build is written down.
//!
//! The folders: every fixture folder of the compiler with a root
//! (`primer-compile/fixtures`), and every folder of `programs/` beside this
//! file, which draw what no fixture draws (pictures, a font's faces,
//! symbols, `svg` parts and their animations, fields, placeholders,
//! `move` rows and rounded corners). Each is read as `nux build` reads a
//! folder: every `.pr` file under it by its path, and every other file a
//! row of its kind and size, a picture's kind told from its first bytes
//! ([`primer_folder::asset_kind`]). Each is compiled as `nux build` compiles
//! one ([`primer_folder::compile`]), with the drawings of the six icon sets
//! as `nux build` hands them in (`nux-cli/symbols/`), and the plan named
//! by the folder's name ([`primer_folder::header`]).
//!
//! Each build is written as one line for each of its parts: the folder's
//! name, the part (`plan`, `server` when a send has steps, `views`, the
//! views holding the scene file, its address table and its assets), the
//! part's length in bytes, and the SHA-256 of its bytes, between tabs. A
//! folder the compiler refuses is one line: its name, `refused`, and the
//! id of each refusal and the detail of each fault.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

use primer_compile::words::SYMBOL_SETS;
use primer_compile::{Asset, AssetKind, Drawing};
use primer_folder::{Compiled, Folder, HEADER_BYTES, ROOT, Role, SOURCE, asset_kind, asset_kind_from_offset, compile, drawings_of_set, header, publication, reads_header, video_tail_offset};
use sha2::{Digest, Sha256};

/// The golden file: each line the builds wrote when it was generated.
pub const GOLDEN: &str = "tests/builds/golden.tsv";

/// This crate's folder.
pub fn crate_dir() -> PathBuf {
    PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")))
}

/// The crates' folder.
fn crates() -> PathBuf {
    crate_dir().parent().expect("the folder of the crates").to_path_buf()
}

/// Every folder to build, by the name its lines carry, in the order of
/// the names: the compiler's fixtures with a root, then this check's own
/// programs, each named `programs/<name>`.
fn folders() -> Vec<(String, PathBuf)> {
    let mut all = Vec::new();
    for (prefix, at) in [("", crates().join("primer-compile/fixtures")), ("programs/", crate_dir().join("tests/builds/programs"))] {
        let mut names: Vec<String> = fs::read_dir(&at)
            .unwrap_or_else(|error| panic!("{}: {error}", at.display()))
            .map(|entry| entry.expect("an entry").file_name().into_string().expect("a UTF-8 name"))
            .filter(|name| at.join(name).join(format!("{ROOT}{SOURCE}")).is_file())
            .collect();
        names.sort();
        all.extend(names.into_iter().map(|name| (format!("{prefix}{name}"), at.join(&name))));
    }
    all
}

/// Every file under `folder`, by its path inside it, `/` between its
/// parts, in the order `nux build` walks them: each folder's entries by
/// name.
fn walk(folder: &Path, inside: &str, found: &mut Vec<String>) {
    let at = if inside.is_empty() { folder.to_path_buf() } else { folder.join(inside) };
    let mut entries: Vec<fs::DirEntry> = fs::read_dir(&at).unwrap_or_else(|error| panic!("{}: {error}", at.display())).map(|entry| entry.expect("an entry")).collect();
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let name = entry.file_name().into_string().expect("a UTF-8 name");
        let path = if inside.is_empty() { name } else { format!("{inside}/{name}") };
        // Followed through a link: a test's files may be links to them
        // (Bazel's runfiles), which `nux build` would pass over.
        let kind = fs::metadata(entry.path()).expect("a file's kind");
        if kind.is_dir() {
            walk(folder, &path, found);
        } else if kind.is_file() {
            found.push(path);
        }
    }
}

/// The folder at `folder` as `nux build` reads it: its `.pr` files by
/// path with their text, in order, and every other file's row, in the
/// order of the paths.
fn read(folder: &Path) -> (Vec<(String, String)>, Vec<(String, AssetKind, u64)>) {
    let mut found = Vec::new();
    walk(folder, "", &mut found);
    let mut files = Vec::new();
    let mut assets = Vec::new();
    for path in found {
        let on_disk = folder.join(&path);
        if path.ends_with(SOURCE) {
            let text = fs::read_to_string(&on_disk).unwrap_or_else(|error| panic!("{}: {error}", on_disk.display()));
            files.push((path, text));
            continue;
        }
        let bytes = fs::read(&on_disk).unwrap_or_else(|error| panic!("{}: {error}", on_disk.display()));
        let size = u64::try_from(bytes.len()).expect("a size");
        let header: &[u8] = if reads_header(&path) { &bytes[..bytes.len().min(usize::try_from(HEADER_BYTES).expect("a size"))] } else { &[] };
        let mut kind = asset_kind(&path, header);
        if kind == AssetKind::Other {
            if let Some(offset) = video_tail_offset(&path, header) {
                let start = usize::try_from(offset).unwrap_or(bytes.len());
                if start < bytes.len() {
                    let end = start.saturating_add(usize::try_from(HEADER_BYTES).expect("a size")).min(bytes.len());
                    kind = asset_kind_from_offset(&path, &bytes[start..end]);
                }
            }
        }
        assets.push((path, kind, size));
    }
    files.sort();
    assets.sort_by(|a, b| a.0.cmp(&b.0));
    (files, assets)
}

/// Each of the six icon sets by its name, with its file, as `nux build`
/// embeds them (`nux-cli/symbols/`).
fn sets() -> Vec<(&'static str, String)> {
    SYMBOL_SETS
        .iter()
        .map(|set| {
            let path = crates().join(format!("nux-cli/symbols/{set}.tsv"));
            (*set, fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display())))
        })
        .collect()
}

/// One line of a build: the folder's name, the part, its length and the
/// SHA-256 of its bytes.
fn line(name: &str, part: &str, bytes: &[u8]) -> String {
    let digest: String = Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{name}\t{part}\t{}\t{digest}", bytes.len())
}

/// Every line the builds write, in the order of the folders.
pub fn lines() -> Vec<String> {
    let sets = sets();
    let drawings: Vec<Drawing<'_>> = sets.iter().flat_map(|(set, text)| drawings_of_set(set, text)).collect();
    let mut lines = Vec::new();
    for (name, at) in folders() {
        let (files, assets) = read(&at);
        let handed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        let rows: Vec<Asset<'_>> = assets.iter().map(|(path, kind, bytes)| Asset { path: path.as_str(), kind: *kind, bytes: *bytes }).collect();
        let label = name.rsplit('/').next().unwrap_or(&name).to_owned();
        let built = match compile(&Folder { root: ROOT, header: header(&label), files: &handed, assets: &rows, drawings: &drawings }) {
            Compiled::Built(built) => built,
            Compiled::Refused(refused) => {
                let mut why: Vec<String> = refused.refusals.iter().map(|refusal| refusal.id.to_owned()).collect();
                why.extend(refused.faults.iter().map(|fault| format!("fault: {}", fault.detail)));
                if refused.ran_out {
                    why.push("ran out of work".to_owned());
                }
                lines.push(format!("{name}\trefused\t{}", why.join(" ")));
                continue;
            }
        };
        lines.push(line(&name, "plan", &built.plan));
        if let Some(server) = &built.server {
            lines.push(line(&name, "server", server));
        }
    }
    lines
}

/// Compile `primer-compile/fixtures/stillwater` as `nux build --experience stillwater`
/// does, returning the published `plan.bin` and `manifest.json` bytes.
pub fn publish_stillwater() -> (Vec<u8>, Vec<u8>) {
    let at = crates().join("primer-compile/fixtures/stillwater");
    let (files, assets) = read(&at);
    let handed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let rows: Vec<Asset<'_>> = assets.iter().map(|(path, kind, bytes)| Asset { path: path.as_str(), kind: *kind, bytes: *bytes }).collect();
    let sets = sets();
    let drawings: Vec<Drawing<'_>> = sets.iter().flat_map(|(set, text)| drawings_of_set(set, text)).collect();
    let built = match compile(&Folder { root: ROOT, header: header("stillwater"), files: &handed, assets: &rows, drawings: &drawings }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("Stillwater refused to compile for publish: {}", refused.text(&handed)),
    };
    let published = publication(&built, |path| fs::read(at.join(path)).map_err(|error| error.to_string()))
        .unwrap_or_else(|unread| panic!("Stillwater asset {}: {}", unread.path, unread.error));
    let manifest = published.manifest(|role, file| match role {
        Role::Plan => "plan.bin".to_owned(),
        Role::Drawn => format!("sha256/{}", file.sha256),
    });
    (published.plan.bytes, manifest.into_bytes())
}
