//! Writes the six icon sets `nux check` reads ([`nux_cli::SYMBOL_SETS`])
//! as the files a server keeps them as ([`nux_cli::symbol_files`]): each
//! set whole, and split by the first character of its names. Each is
//! written into the folder named, which must not hold anything yet, at the
//! path a server keeps it at ([`primer_folder::kept_at`]), so the folder's
//! paths are the keys to put the files at. The same sets always give the
//! same files. From the repository's root:
//!
//! ```text
//! bash tools/nuxie-editor/scripts/bazel.sh run -p nux-cli --example symbol_files -- <folder>
//! ```
//!
//! When the sets are not the ones [`primer_folder::SYMBOL_FILES_SHA256`]
//! names, nothing is written: a server would look for them under another
//! folder. A host compiles with them by name ([`primer_folder::by_name`]);
//! nothing here is committed.

use std::fs;
use std::path::PathBuf;

fn main() {
    let mut args = std::env::args_os().skip(1);
    let (Some(folder), None) = (args.next(), args.next()) else {
        eprintln!("usage: symbol_files <folder>");
        std::process::exit(2);
    };
    let folder = PathBuf::from(folder);
    if fs::read_dir(&folder).is_ok_and(|mut entries| entries.next().is_some()) {
        eprintln!("{} holds files already: name a folder that holds none", folder.display());
        std::process::exit(2);
    }
    let files = nux_cli::symbol_files();
    let digest = primer_folder::files_sha256(&files);
    if digest != primer_folder::SYMBOL_FILES_SHA256 {
        eprintln!(
            "the sets' files have the SHA-256 {digest}, and primer_folder::SYMBOL_FILES_SHA256 names {}: set it to the sets' digest",
            primer_folder::SYMBOL_FILES_SHA256
        );
        std::process::exit(1);
    }
    let mut bytes = 0usize;
    for (path, text) in &files {
        let at = folder.join(primer_folder::kept_at(path));
        if let Some(parent) = at.parent() {
            fs::create_dir_all(parent).unwrap_or_else(|error| panic!("{}: {error}", parent.display()));
        }
        fs::write(&at, text).unwrap_or_else(|error| panic!("{}: {error}", at.display()));
        bytes += text.len();
    }
    println!("{} files, {bytes} bytes, in {}", files.len(), folder.join(primer_folder::kept_at("")).display());
}
