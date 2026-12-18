//! The drawings of the six icon sets a `symbol` may name, embedded in the
//! tool so a folder needs nothing added: one file per set under
//! `symbols/`, written from the committed icon snapshot by
//! `scripts/iconify-symbol-drawings.ts`. Each line is an icon's drawing,
//! read by [`primer_folder::drawing_of_line`].

use primer_compile::Drawing;
use primer_folder::{drawings_of_set, set_files};

/// Each set by its name, with its file.
pub const SYMBOL_SETS: [(&str, &str); 6] = [
    ("heroicons", include_str!("../symbols/heroicons.tsv")),
    ("lucide", include_str!("../symbols/lucide.tsv")),
    ("material-symbols", include_str!("../symbols/material-symbols.tsv")),
    ("ph", include_str!("../symbols/ph.tsv")),
    ("solar", include_str!("../symbols/solar.tsv")),
    ("tabler", include_str!("../symbols/tabler.tsv")),
];

/// Every drawing of the six sets, as `nux check` hands them to the
/// compiler beside a folder's files: a folder names any of them with
/// nothing added. Reading them is a walk over the sets' lines, each split
/// at its first three tabs ([`drawings_of_set`]); the compiler keeps them
/// in order and finds each name a `symbol` writes among them. A line that
/// is not a drawing, which `tests/symbols.rs` finds none of, is left out.
pub fn symbol_drawings() -> Vec<Drawing<'static>> {
    SYMBOL_SETS.into_iter().flat_map(|(set, file)| drawings_of_set(set, file)).collect()
}

/// The files a host keeps the six sets as ([`set_files`] of each), each
/// its path and its text, in the order of the paths: what
/// [`primer_folder::SYMBOL_FILES_SHA256`] is the digest of.
pub fn symbol_files() -> Vec<(String, String)> {
    let mut files: Vec<(String, String)> =
        SYMBOL_SETS.into_iter().flat_map(|(set, text)| set_files(set, text)).collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
}
