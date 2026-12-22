//! A `use` a file lacks (`use.missing`): a name another file declares at
//! its top, or a library the compiler ships declares, read in a file that
//! does not bring it in.
//!
//! **The contract.** One refusal for each word a file lacks, at its first
//! read in that file: of the reads of the word in the file where it can
//! mean a declaration of another file, the one earliest in the file's text
//! (line, then column), whatever order the checker visits reads in. Every
//! other such read of the word in that file is held back, keyed by the
//! file and the word's spelling: the first read decides what the word is
//! for the file, and the next compile reports any other. When exactly one
//! top-level declaration of another file can be what the first read
//! means, the edit is the one `use` line that brings it in, put after the
//! file's last `use` line or at its top. With two or more there is no
//! edit, and the message names them, up to [`MAX_LISTED`], in the order of
//! the files' paths. The edit removes this refusal and promises nothing
//! about any other read, refusal or edit of the same compile: two
//! refusals' edits are each right alone, and need not combine. What stands
//! beneath a refused head is not read. A read in a test file finds its
//! names in another file (the root's, or a send's own for a `call` test's
//! steps): it is refused in the test file, where it is written, with no
//! edit, since a test file takes no `use` line, and its fix names the file
//! to bring the name into.
//!
//! **The rule** is one function, [`Checker::lacked`], which every place
//! that reads a name asks, through [`Checker::unknown_name`], before it
//! gives its answer for nothing of that name:
//!
//! 1. If the word names anything in the file, in any namespace
//!    ([`Checker::names_here`]), it is not lacked: a `use` cannot help, and
//!    the place gives its own answer. This runs first, however many
//!    candidates there are.
//! 2. The candidates are every top-level declaration of another file the
//!    read could mean, by name, in the order of the files' paths, each of a
//!    class the place takes, as the place's own set says ([`Reads`]). The
//!    other files are the files handed in and every library the compiler
//!    ships, whether or not a `use` reaches it.
//! 3. None: not lacked, and the place gives its own answer. One or more:
//!    lacked. The refusal of the earliest such read is held until the
//!    check of names is done ([`Checker::raise_lacking`]), with its line
//!    when there is one candidate and with no edit when there are more.
//!
//! **Bounded.** The candidates are read from indexes built once, in the
//! order of the files' paths: the top-level declarations by name, one list
//! for each [`Class`]. The files read build theirs when their names are declared. A library no
//! `use` reaches is read for its index the first time a read passes step
//! 1, at most once a check, so a program that lacks nothing never pays for
//! it; that index holds names, classes and places only, and nothing in it
//! comes into reach, is refused, or reaches the plan. A read borrows from
//! the indexes and copies nothing: one lookup gives every class of the
//! name, the count is the sum of the lengths of the lists the place takes,
//! and the message walks at most [`MAX_LISTED`] of them. Each file holds
//! at most one refusal for each word, which a read earlier in the text
//! replaces, and they are raised in one pass. The answer never depends on
//! the order the files were handed in.

use crate::hashed::{HashMap, HashSet};

use super::expr::function_reads;
use super::near::{self, Reads, takes_class};
use super::scope::{Cx, Site};
use super::{CLASSES, Checker, Class, Item, declared_class, denotes_class};
use crate::library::LIBRARIES;
use crate::limits::{MAX_LISTED, MAX_NAME_BYTES};
use crate::read::read;
use crate::refusals::{self as ids, Edit, Kind, Raised, Remedy, Seen, Written};
use crate::syntax::{self as syn, Span};
use crate::words;

/// The declarations of one name at the top of files, one list for each
/// [`Class`], each in the order of the files' paths.
type Runs<T> = [Vec<T>; CLASSES.len()];

/// One publicly exported item available from `provider_file` under `name`
/// (either declared directly there or re-exported via `export use`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ExportEntry<'a> {
    pub(super) provider_file: usize,
    pub(super) name: &'a str,
    pub(super) item: Item,
}

/// The indexes a read a file lacks is answered from, built once
/// ([`Checker::index_tops`], [`Checker::index_shipped`]), and the refusal
/// each file holds for each word it lacks.
#[derive(Default)]
pub(super) struct Tops<'a> {
    /// Each publicly exported name across files read, and its providers in path order.
    by_name: HashMap<&'a str, Runs<ExportEntry<'a>>>,
    /// For each file read, its publicly exported `(name, item)` pairs in deterministic order.
    by_file: Vec<Vec<(&'a str, Item)>>,
    /// The files read, in the order of their paths, the built-in file
    /// left out: what a name spelled near a word is looked for in
    /// ([`Checker::near_not_brought`]).
    order: Vec<usize>,
    /// The libraries no `use` reaches, once a read has needed them.
    shipped: Option<Shipped>,
    /// For each file, the refusal it holds for each word it lacks: that of
    /// the earliest read so far.
    pending: Vec<HashMap<String, Pending>>,
}

/// The libraries the compiler ships that no `use` reaches, as an index of
/// names, classes and places, in the order of their paths.
#[derive(Default)]
struct Shipped {
    /// Each library's path.
    paths: Vec<&'static str>,
    /// Each declaration at the top of one of them.
    declared: Vec<ShippedDeclaration>,
    /// Each name declared, and its declarations, by class.
    by_name: HashMap<String, Runs<usize>>,
}

/// One declaration at the top of a library no `use` reaches.
struct ShippedDeclaration {
    /// The library, by position in [`Shipped::paths`].
    library: usize,
    name: String,
    class: Class,
}

/// The refusal a file holds for a word it lacks, and the place of the read
/// it is for.
struct Pending {
    at: Span,
    refusal: Raised,
}

/// One declaration a read may mean.
#[derive(Debug, Clone, Copy)]
enum Candidate<'a> {
    /// A publicly exported item (direct or re-exported) in a file read.
    Named(ExportEntry<'a>),
    /// A declaration of the word itself, in a library no `use` reaches.
    Shipped(usize),
}

/// What a read a file lacks may mean, filtered to providers accessible from the requesting file.
struct Meant<'a, 's> {
    /// The accessible exports of the word in the files read, for each class the
    /// place takes.
    runs: [Vec<ExportEntry<'a>>; CLASSES.len()],
    /// The declarations of the word in the libraries no `use` reaches, for
    /// each class the place takes.
    shipped: [&'s [usize]; CLASSES.len()],
    count: usize,
}

impl<'a> Checker<'a> {
    /// Builds the indexes of the files read from their resolved public exports
    /// (including `export use` re-exports and aliases), once, in path order.
    pub(super) fn index_tops(&mut self, mut exports: Vec<HashMap<&'a str, super::Exported>>) {
        let count = self.files.len();
        let mut by_path: Vec<usize> = self.meter.each(0..count).collect();
        // The sort, charged a unit a file beside the walk above.
        self.meter.charge(count);
        let path = |file: usize| self.files.get(file).map_or("", |info| info.path);
        by_path.sort_by(|&one, &other| path(one).cmp(path(other))); // unmetered: charged above
        let mut by_name: HashMap<&'a str, Runs<ExportEntry<'a>>> = HashMap::new();
        let mut by_file: Vec<Vec<(&'a str, Item)>> = self.meter.each(0..count).map(|_| Vec::new()).collect();
        let mut order = Vec::new();
        for &file in self.meter.each(&by_path) {
            let Some(info) = self.files.get(file) else { continue };
            // `Failure` is in every file's reach: no `use` brings it.
            // Libraries outside the active closed `CatalogSpec` must never be
            // suggested as `use.missing` fixes.
            if info.shipped
                && (info.path == super::BUILT_IN_PATH
                    || !self.catalog.admits_shipped_library(info.path))
            {
                continue;
            }
            if info.external && !self.catalog.admits_external_library(info.path) {
                continue;
            }
            order.push(file);
            let Some(file_exports) = exports.get_mut(file).map(std::mem::take) else { continue };
            self.meter.charge(file_exports.len());
            let sorted_exports = file_exports.into_sorted_by(|a, b| a.0.cmp(b.0));
            let mut entries: Vec<(&'a str, Item)> = Vec::new();
            for (name, exported) in self.meter.each(sorted_exports) {
                let super::Exported::Item(item) = exported else { continue };
                if info.shipped && !self.catalog.admits_shipped_item(info.path, name) {
                    continue;
                }
                let Some(class) = self.class(item) else { continue };
                entries.push((name, item));
                let entry = ExportEntry { provider_file: file, name, item };
                let runs = by_name.entry(name).or_default();
                if let Some(run) = runs.get_mut(class as usize)
                    && run.last() != Some(&entry)
                {
                    run.push(entry);
                }
            }
            if let Some(slot) = by_file.get_mut(file) {
                *slot = entries;
            }
        }
        let pending = self.meter.each(0..count).map(|_| HashMap::new()).collect();
        self.tops = Tops { by_name, by_file, order, shipped: None, pending };
    }

    /// Builds the index of the libraries the compiler ships that no `use`
    /// reaches, the first time a read needs it: each read once, charged its
    /// text, and its declarations walked once, in the order of the paths.
    /// Only names, classes and places are kept; nothing read here comes
    /// into reach or is refused.
    fn index_shipped(&mut self) {
        if self.tops.shipped.is_some() {
            return;
        }
        let mut shipped = Shipped::default();
        let mut libraries: Vec<(&'static str, &'static str)> = self.meter.each(LIBRARIES.iter().copied()).collect();
        libraries.sort_unstable_by_key(|&(path, _)| path); // unmetered: the libraries, a fixed list
        let read_already: HashSet<&str> = self.meter.each(&self.files).filter(|info| info.shipped).map(|info| info.path).collect();
        for (path, text) in self.meter.each(libraries) {
            if read_already.contains(path) || !self.catalog.admits_shipped_library(path) {
                continue;
            }
            // Read as any file is: its bytes give the budget their share,
            // and reading them is charged.
            self.meter.read(path.len().saturating_add(text.len()));
            if !self.meter.charge(text.len()) {
                continue;
            }
            let library = shipped.paths.len();
            shipped.paths.push(path);
            let parsed = read(text);
            let mut seen: HashSet<String> = HashSet::new();
            for declaration in self.meter.each(&parsed.file.declarations) {
                let (Some(name), Some(class)) = (near::declared_name(declaration), declared_class(declaration)) else { continue };
                if !self.catalog.admits_shipped_item(path, &name.text) {
                    continue;
                }
                let name = name.text.clone();
                // A name declared twice is its first declaration.
                if !seen.insert(name.clone()) {
                    continue;
                }
                let at = shipped.declared.len();
                if let Some(run) = shipped.by_name.entry(name.clone()).or_default().get_mut(class as usize) {
                    run.push(at);
                }
                shipped.declared.push(ShippedDeclaration { library, name, class });
            }
        }
        self.tops.shipped = Some(shipped);
    }

    /// The one rule for a word a file lacks, as the module says. `word` is
    /// read at `cx`, at `at`, where nothing in reach is named so, by a
    /// place that takes what `reads` says. Asked only by
    /// [`Checker::unknown_name`] and the places its doc names. Gives true when the place says
    /// nothing more of it: the word is lacked, and the file holds its
    /// refusal for the earliest such read, which is raised once the check
    /// of names is done.
    pub(super) fn lacked(&mut self, cx: &Cx<'a>, word: &str, reads: Reads, at: Span) -> bool {
        // 1. A name the file has.
        if self.names_here(cx, word) {
            return false;
        }
        // A line the reader refused may have declared it: nothing is said
        // of this read until that line reads.
        if self.refused_may_declare(cx, word) {
            return true;
        }
        // A read inside a unit the reader left incomplete says nothing,
        // and holds back no later read of the word elsewhere.
        if self.silent(cx.file(), at) {
            return true;
        }
        self.index_shipped();
        // 2. The candidates, and 3. the refusal, with its line when there
        // is one candidate.
        let file = cx.file();
        let Some(meant) = self.meant(cx, word, reads) else { return false };
        let held = self.tops.pending.get(file).and_then(|pending| pending.get(word)).map(|pending| (pending.at, &pending.refusal));
        let refusal = {
            let refusal = self.lacking(cx, word, at, &meant);
            match held {
                // An earlier read holds the word, or one at the same place
                // whose refusal sorts first: this one is held back.
                Some((before, held)) if (before.start, before.end, said(held)) <= (at.start, at.end, said(&refusal)) => return true,
                _ => refusal,
            }
        };
        self.meter.charge(word.len());
        if let Some(pending) = self.tops.pending.get_mut(file) {
            match pending.get_mut(word) {
                Some(held) => *held = Pending { at, refusal },
                None => {
                    pending.insert(word.to_string(), Pending { at, refusal });
                }
            }
        }
        true
    }

    /// Raises the refusal each file holds for each word it lacks, once the
    /// check of names is done: one pass over them, each file's in the
    /// order of their places, then their words, so that the work running
    /// out partway raises the same ones in every compile.
    pub(super) fn raise_lacking(&mut self) {
        let pending = std::mem::take(&mut self.tops.pending);
        for file in self.meter.each(pending) {
            let held = file.into_sorted_by(|(a, one), (b, other)| (one.at.start, one.at.end, a).cmp(&(other.at.start, other.at.end, b))); // unmetered: each is charged as it is raised below
            for (_, held) in self.meter.each(held) {
                self.raise(held.refusal);
            }
        }
    }

    /// Whether `word` names anything in the file at `cx`, in any
    /// namespace: what the action or function at `cx` receives; the
    /// component's members; and the file's own declarations and what its
    /// `use` lines bring in. The one test both of whether a word is lacked
    /// and of whether the name a `use` line would bring in is free. Set
    /// lookups only.
    fn names_here(&self, cx: &Cx<'a>, word: &str) -> bool {
        let component = cx.component().and_then(|component| self.components.get(component));
        let file = self.files.get(cx.names());
        cx.locals.contains_key(word)
            || component.is_some_and(|info| info.members.contains_key(word) || info.broken.contains(word))
            || file.is_some_and(|info| info.scope.contains_key(word))
    }

    /// Whether a line the reader refused may have declared `word` where it
    /// is read at `cx`, so that nothing in reach being named so says
    /// nothing: a member line of the component, or a line at the top of
    /// the file, that may have declared names the reader did not read
    /// ([`syn::Broken::more`]); a name the file brings in that is broken
    /// where it is declared; or a declaration at the top of any file that
    /// is broken under this name, or may have declared names the reader
    /// did not read, which the read may lack a `use` of. A read inside a
    /// unit the reader left incomplete says nothing whatever this gives
    /// ([`Checker::silent`]). Set lookups.
    pub(super) fn refused_may_declare(&self, cx: &Cx<'a>, word: &str) -> bool {
        let component = cx.component().and_then(|component| self.components.get(component));
        let file = self.files.get(cx.names());
        self.tops_lost
            || self.broken_tops.contains(word)
            || component.is_some_and(|info| info.lost)
            || file.is_some_and(|info| info.lost || info.brings_broken)
    }

    /// Whether `word`, read as a value at `cx` where nothing in the file is
    /// named so, has candidates by step 2 of the rule: a declaration a
    /// `use` line would bring in. Asked without holding a refusal, by the
    /// look, which reads a bare word as a name, refused by
    /// [`Checker::lacked`] with the `use` it lacks, only when it is one.
    pub(super) fn lacks_a_use(&mut self, cx: &Cx<'a>, word: &str) -> bool {
        if self.names_here(cx, word) {
            return false;
        }
        self.index_shipped();
        self.meant(cx, word, Reads::Name(near::Takes::Read)).is_some()
    }

    /// The candidates for `word`, read at `cx` by a place that takes what
    /// `reads` says, filtered to providers the file at `cx` can legally import:
    /// `None` when there are none.
    fn meant<'s>(&'s self, cx: &Cx<'a>, word: &str, reads: Reads) -> Option<Meant<'a, 's>> {
        let takes = |class: Class| self.place_takes(cx, reads, class);
        let importer_file = cx.names();
        self.meter.charge(word.len());
        let mut meant = Meant {
            runs: std::array::from_fn(|_| Vec::new()),
            shipped: [&[]; CLASSES.len()],
            count: 0,
        };
        let shipped = self.tops.shipped.as_ref();
        if let Some(all) = self.tops.by_name.get(word) {
            for ((slot, run), &class) in meant.runs.iter_mut().zip(all.iter()).zip(CLASSES.iter()) { // unmetered: the classes, a fixed list
                if takes(class) {
                    let accessible: Vec<ExportEntry<'a>> = self
                        .meter
                        .each(run.iter())
                        .copied()
                        .filter(|entry| self.file_can_import(importer_file, entry.provider_file))
                        .collect();
                    meant.count = meant.count.saturating_add(accessible.len());
                    *slot = accessible;
                }
            }
        }
        if let Some(all) = shipped.and_then(|shipped| shipped.by_name.get(word)) {
            for ((slot, run), &class) in meant.shipped.iter_mut().zip(all.iter()).zip(CLASSES.iter()) { // unmetered: the classes, a fixed list
                if takes(class) {
                    *slot = run.as_slice();
                    meant.count = meant.count.saturating_add(run.len());
                }
            }
        }
        (meant.count > 0).then_some(meant)
    }

    /// Whether the place at `cx`, which takes what `reads` says, takes a
    /// declaration at the top of a file of `class`: the one test of it for
    /// a read a file lacks and for a name spelled near a word that another
    /// file declares. Inside a function's body, only what a function
    /// reads.
    fn place_takes(&self, cx: &Cx<'a>, reads: Reads, class: Class) -> bool {
        let root = cx.component().and_then(|component| self.components.get(component)).is_some_and(|info| info.root);
        let taken = match reads {
            Reads::Name(takes) => takes_class(takes, class, root),
            Reads::Type(allow) => allow.takes(class),
        };
        taken && (!matches!(cx.site(), Site::Function(_)) || function_reads(class))
    }

    /// The first [`MAX_LISTED`] candidates of `meant`, in the order of the
    /// files' paths: its lists merged, each already in that order, the
    /// first such list on a tie.
    fn first_candidates(&self, meant: &Meant<'a, '_>) -> Vec<Candidate<'a>> {
        // Every list, as a way to read its `index`th candidate.
        let lists = CLASSES.len().saturating_mul(2);
        let at = |list: usize, index: usize| -> Option<Candidate<'a>> {
            let classes = CLASSES.len();
            if list < classes {
                meant.runs.get(list)?.get(index).map(|&entry| Candidate::Named(entry))
            } else {
                meant.shipped.get(list - classes)?.get(index).map(|&declared| Candidate::Shipped(declared))
            }
        };
        let mut next = vec![0usize; lists]; // unmetered: a slot for each list, a fixed count
        let mut out = Vec::new();
        while out.len() < MAX_LISTED && self.meter.charge(1) {
            let mut best: Option<(&str, usize, Candidate<'a>)> = None;
            for (list, &index) in next.iter().enumerate() { // unmetered: the lists, a fixed count, one unit a step
                let Some(candidate) = at(list, index) else { continue };
                let path = self.path_of(candidate);
                if best.is_none_or(|(first, _, _)| path < first) {
                    best = Some((path, list, candidate));
                }
            }
            let Some((_, list, candidate)) = best else { break };
            out.push(candidate);
            if let Some(index) = next.get_mut(list) {
                *index = index.saturating_add(1);
            }
        }
        out
    }

    /// The path of the file or library a candidate is exported from.
    fn path_of(&self, candidate: Candidate<'a>) -> &str {
        match candidate {
            Candidate::Named(entry) => self.files.get(entry.provider_file).map_or("", |info| info.path),
            Candidate::Shipped(declared) => self.shipped_at(declared).map_or("", |(path, _, _)| path),
        }
    }

    /// The library a declaration of a library no `use` reaches is in, its
    /// name and its class.
    fn shipped_at(&self, declared: usize) -> Option<(&'static str, &str, Class)> {
        let shipped = self.tops.shipped.as_ref()?;
        let declaration = shipped.declared.get(declared)?;
        Some((*shipped.paths.get(declaration.library)?, declaration.name.as_str(), declaration.class))
    }

    /// The name a `use` of a candidate brings in, and where its underlying
    /// declaration lives when that is a file read.
    fn brought(&self, candidate: Candidate<'a>) -> Option<(&str, Option<(usize, &'a syn::Name)>)> {
        match candidate {
            Candidate::Named(entry) => Some((entry.name, self.declared_at(entry.item))),
            Candidate::Shipped(declared) => self.shipped_at(declared).map(|(_, name, _)| (name, None)),
        }
    }

    /// Whether a candidate is exported from a library (shipped or external).
    fn from_library(&self, candidate: Candidate<'a>) -> bool {
        match candidate {
            Candidate::Named(entry) => self.files.get(entry.provider_file).is_some_and(|info| info.is_library()),
            Candidate::Shipped(_) => true,
        }
    }

    /// What a candidate is, for a message: "a component declared in
    /// `done.pr`", "a function from `"nuxie/time"`"
    /// ([`near::declared_where`]).
    fn described(&self, candidate: Candidate<'a>) -> String {
        let at = near::declared_where(self.path_of(candidate), self.from_library(candidate));
        match candidate {
            Candidate::Named(entry) => format!("{} {at}", self.class(entry.item).map_or("what was refused", denotes_class)),
            Candidate::Shipped(declared) => format!("{} {at}", self.shipped_at(declared).map_or("what was refused", |(_, _, class)| denotes_class(class))),
        }
    }

    /// That the file whose names `cx` finds does not bring a name in, and
    /// that file as a message names it after "and": "this file does not
    /// bring it in" and "this file", or for a line of a test file, "`main.pr`
    /// does not bring it in" and "`main.pr`". The one saying of it.
    fn lacks_said(&self, cx: &Cx<'a>) -> (String, String) {
        let here = self.names_file(cx);
        if cx.written_elsewhere() { (format!("{here} does not bring it in"), here) } else { ("this file does not bring it in".to_string(), "this file".to_string()) }
    }

    /// The refusal of a read of `word` at `cx`, at `at`, which the file
    /// lacks: what the word may be and where each is declared, at most
    /// [`MAX_LISTED`] and a count of the rest, each declared in a file read
    /// among its other places; and with one candidate, the line that
    /// brings it in.
    fn lacking(&self, cx: &Cx<'a>, word: &str, at: Span, meant: &Meant<'a, '_>) -> Raised {
        let listed = self.first_candidates(meant);
        let mut described: Vec<String> = self.meter.each(listed.iter()).map(|&candidate| self.described(candidate)).collect();
        let also = self
            .meter
            .each(listed.iter())
            .filter_map(|&candidate| self.brought(candidate).and_then(|(_, place)| place))
            .map(|(file, name)| Seen { file, at: name.span, note: format!("`{}` is declared here", name.text) })
            .collect();
        let more = meant.count.saturating_sub(described.len());
        // The file whose names the line finds: this one, or for a line of a
        // test file, the file whose names it finds (`main.pr`), where the
        // `use` line goes; a test file has none.
        let here = self.names_file(cx);
        let (lacks, brings) = self.lacks_said(cx);
        let message = match (meant.count, described.pop()) {
            (_, None) => format!("`{word}` is declared in another file, and {lacks}"),
            (1, Some(one)) => format!("`{word}` is {one}, and {lacks}"),
            (2, Some(last)) => format!("`{word}` is {} and {last}, and {brings} brings in neither", described.join(", ")),
            (_, Some(last)) if more > 0 => {
                format!("`{word}` is {}, {last} and {more} more, and {brings} brings in none of them", described.join(", "))
            }
            (_, Some(last)) => format!("`{word}` is {} and {last}, and {brings} brings in none of them", described.join(", ")),
        };
        let write = match (meant.count, listed.first()) {
            (1, Some(&candidate)) => self.use_edit(cx, candidate),
            _ => None,
        };
        let kind = ids::USE_MISSING;
        // A line of a test file: the `use` goes in the file whose names it
        // finds, which this refusal's edit cannot reach, so the fix says it.
        if cx.written_elsewhere() {
            let fix = match (meant.count, listed.first()) {
                (1, Some(&candidate)) => {
                    let owner = self.brought(candidate).map_or(word, |(name, _)| name);
                    let path = self.path_of(candidate);
                    format!("Add `{} {owner} {} \"{path}\"` at the top of {here}, so `{word}` is in reach.", words::USE, words::FROM)
                }
                _ => format!("Bring the one meant into {here} with a `{}` line, after its other `{}` lines.", words::USE, words::USE),
            };
            return Raised { write, also, ..Raised::new(cx.file(), at, kind, message, Remedy::written(Written::UseWhereFound, fix)) };
        }
        Raised { write, also, ..Raised::new(cx.file(), at, kind, message, kind.remedy()) }
    }

    /// The edit that brings `candidate` into the file at `cx`: its one
    /// `use` line, after the file's last `use` line, or at its top when it
    /// has none. None where the line would not bring it in: the name it
    /// brings in names something in the file already ([`Self::names_here`]),
    /// or the path holds what quoted text cannot ([`words::quoted`]).
    fn use_edit(&self, cx: &Cx<'a>, candidate: Candidate<'a>) -> Option<Edit> {
        // A line of a test file: the line goes in another file than the
        // refusal's, and a test file takes none.
        if cx.written_elsewhere() {
            return None;
        }
        let line = self.use_line(cx, candidate)?;
        let info = self.files.get(cx.names())?;
        Some(match info.syntax.uses.last() {
            Some(used) => Edit { at: Span::new(used.span.end, used.span.end), text: format!("\n{line}") },
            None => {
                let top = syn::Pos::new(1, 1);
                Edit { at: Span::new(top, top), text: format!("{line}\n") }
            }
        })
    }
}

impl<'a> Checker<'a> {
    /// The `use` line that brings `candidate` into the file whose names
    /// `cx` finds: `use product from "nux/store"`. None where the line
    /// would not bring it in: the name it brings in names something in
    /// the file already ([`Self::names_here`]), or the path holds what
    /// quoted text cannot ([`words::quoted`]). The one writing of it, for
    /// an edit and for a fix that says it.
    fn use_line(&self, cx: &Cx<'a>, candidate: Candidate<'a>) -> Option<String> {
        let (name, _) = self.brought(candidate)?;
        if self.names_here(cx, name) {
            return None;
        }
        let path = words::quoted(self.path_of(candidate))?;
        Some(format!("{} {name} {} {path}", words::USE, words::FROM))
    }

    /// The second set of [`Checker::unknown_name`]: the names spelled near
    /// `word` that another file or a library the compiler ships declares
    /// at its top, which this file does not bring in.
    ///
    /// **The invariant.** A name is in this set exactly when that name,
    /// written here instead of `word`, would be answered `use.missing` with
    /// it among the candidates and the `use` line this set's fix gives: the
    /// set is the candidates of [`Self::meant`] for each of `reads`, what
    /// the place states it takes and [`Checker::unknown_name`] asks
    /// [`Self::lacked`] for, by the same tests, with a near spelling in
    /// place of the exact one. A name is weighed by [`Self::lacked`]'s own
    /// steps:
    ///
    /// - its spelling names nothing in the file, in any namespace
    ///   ([`Self::names_here`]), and no line the reader refused may have
    ///   declared it ([`Self::refused_may_declare`]);
    /// - the place takes its class ([`Self::place_takes`], which inside a
    ///   function's body takes only what a function reads);
    /// - a `use` line would bring it into the file whose names `cx` finds
    ///   ([`Self::use_line`]).
    ///
    /// What the place then does with the name once it is brought in is the
    /// place's own answer, as it is for `use.missing`.
    ///
    /// Each file read is walked in the order of the paths, then each
    /// library no `use` reaches, a unit for each name; the first two in the
    /// order of the paths are named. The refusal of `word`, at `at`, as the
    /// place says it (`kind`, `said`): with one such name, what it is and
    /// where, and the fix that writes it here and brings it in; with more,
    /// each named, with the place's own `fix`. None when there is none.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn near_not_brought(
        &mut self,
        cx: &Cx<'a>,
        word: &str,
        reads: &[Reads],
        at: Span,
        kind: Kind,
        said: &str,
        fix: &Remedy,
    ) -> Option<Raised> {
        self.index_shipped();
        // What each of what the place reads takes, as `use.missing` asks
        // each: a class any takes.
        let takes = |class: Class| reads.iter().any(|&read| self.place_takes(cx, read, class)); // unmetered: what the place reads, one or two
        let meter = self.meter;
        let near_word = |name: &str| meter.charge(1) && name.len() <= MAX_NAME_BYTES && near::near(word, name);
        // Written here, a name the file has, or one a refused line may
        // have declared, is never `use.missing` ([`Self::lacked`]'s first
        // steps).
        let free = |name: &str| !self.names_here(cx, name) && !self.refused_may_declare(cx, name);
        let mut found = Nearest::default();
        let mut keep = |candidate: Candidate<'a>, name, key| {
            if free(name) && self.use_line(cx, candidate).is_some() {
                found.see(key, candidate, name);
            }
        };
        let importer_file = cx.names();
        // The files read, each in the order its public exports are sorted.
        for (rank, &file) in self.meter.each(self.tops.order.iter().enumerate()) {
            if !self.file_can_import(importer_file, file) {
                continue;
            }
            let Some(info) = self.files.get(file) else { continue };
            let Some(entries) = self.tops.by_file.get(file) else { continue };
            for &(name, item) in self.meter.each(entries.iter()) {
                if near_word(name) && self.class(item).is_some_and(takes) {
                    let entry = ExportEntry { provider_file: file, name, item };
                    keep(Candidate::Named(entry), name, (info.path, rank));
                }
            }
        }
        // The libraries no `use` reaches, after every file read of the same
        // path, of which there is none.
        let after = self.tops.order.len();
        let shipped = self.tops.shipped.as_ref().map_or(&[][..], |shipped| shipped.declared.as_slice());
        for (at, declaration) in self.meter.each(shipped.iter().enumerate()) {
            let path = self.shipped_at(at).map_or("", |(path, _, _)| path);
            let key = (path, after.saturating_add(declaration.library));
            if near_word(&declaration.name) && takes(declaration.class) {
                keep(Candidate::Shipped(at), declaration.name.as_str(), key);
            }
        }
        let Nearest { first, second, count } = found;
        let (_, first, name) = first?;
        let file = cx.file();
        let also = |candidate: Candidate<'a>| {
            self.brought(candidate).and_then(|(_, place)| place).map(|(file, declared)| Seen { file, at: declared.span, note: format!("`{}` is declared here", declared.text) })
        };
        let Some((_, second, other)) = second else {
            // One: what it is and where, and the fix that writes it here
            // and brings it in.
            let (lacks, _) = self.lacks_said(cx);
            let message = format!("{said}; `{name}`, spelled near it, is {}, and {lacks}", self.described(first));
            let line = self.use_line(cx, first).unwrap_or_default();
            let here = self.names_file(cx);
            let others = if self.files.get(cx.names()).is_some_and(|info| !info.syntax.uses.is_empty()) {
                format!(", after its other `{}` lines", words::USE)
            } else {
                String::new()
            };
            let fix = Remedy::written(Written::NearNotBrought, format!("Write `{name}` here, and add `{line}` at the top of {here}{others}."));
            return Some(Raised { also: also(first).into_iter().collect(), ..Raised::new(file, at, kind, message, fix) });
        };
        let (one, two) = (format!("`{name}`, {}", self.described(first)), format!("`{other}`, {}", self.described(second)));
        let message = match count.saturating_sub(2) {
            0 => format!("{said}; {one}, and {two}, are each spelled near it"),
            more => format!("{said}; {one}, {two}, and {more} more are each spelled near it"),
        };
        let also = also(first).into_iter().chain(also(second)).collect();
        Some(Raised { also, ..Raised::new(file, at, kind, message, fix.clone()) })
    }
}

/// The names spelled near a word that another file declares, as the
/// second set of [`Checker::unknown_name`] counts them: the first two by
/// the path they are declared in (then the order the files are walked
/// in), each with the name it is written with, and how many in all.
#[derive(Default)]
struct Nearest<'a, 'k> {
    first: Option<((&'k str, usize), Candidate<'a>, &'k str)>,
    second: Option<((&'k str, usize), Candidate<'a>, &'k str)>,
    count: usize,
}

impl<'a, 'k> Nearest<'a, 'k> {
    fn see(&mut self, key: (&'k str, usize), candidate: Candidate<'a>, name: &'k str) {
        self.count = self.count.saturating_add(1);
        let seen = Some((key, candidate, name));
        match (&self.first, &self.second) {
            (None, _) => self.first = seen,
            (Some((first, _, _)), _) if key < *first => {
                self.second = self.first.take();
                self.first = seen;
            }
            (Some(_), None) => self.second = seen,
            (Some(_), Some((second, _, _))) if key < *second => self.second = seen,
            (Some(_), Some(_)) => {}
        }
    }
}

/// What tells two refusals of one place apart, so that which a file holds
/// never depends on the order its reads were visited in: the message, then
/// the edit.
fn said(refusal: &Raised) -> (&str, Option<(syn::Pos, syn::Pos, &str)>) {
    (refusal.message.as_str(), refusal.write.as_ref().map(|edit| (edit.at.start, edit.at.end, edit.text.as_str())))
}
