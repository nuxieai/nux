//! Preview-first compiler-backed folder rename engine (`nux rename`).
//!
//! Pure and in-memory (zero filesystem I/O): resolves the target symbol via
//! [`primer_compile::refs::SymbolIndex`], plans span-exact [`FileEdit`]s
//! (including shorthand prop/field expansion and `use Foo as Bar` alias
//! preservation), enforces cross-shape `..base` spread projection safety and
//! lexical capture/collision checks, applies edits via [`crate::patch::apply_edits`],
//! recompiles the folder in memory, and verifies zero unexpected behavioral
//! drift in [`primer_compile::diff::SemanticDiff`].

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use primer_compile::checked::{Checked, ComponentId, FileId, ShapeId};
use primer_compile::diff::{
    SemanticDiff, diff_programs, diff_surfaces, summarize, summarize_with_symbol_rename,
};
use primer_compile::refs::{
    RefKind, SelectorResolution, SymbolDef, SymbolId, SymbolIndex, SymbolKind, SymbolRef,
};
use primer_compile::refusals::Refused;
use primer_compile::syntax::Span;
use primer_compile::{
    Asset, CatalogSpec, CheckOptions, Drawing, ExternalPackages, Header, HostFeatures,
    ResolvedMedia, byte_range, check_with_options, emit_with_warnings, is_name,
    reserved_for_answered_sends, reserved_for_any, reserved_for_types, words,
};
use primer_plan::AdmissionBudget;

use crate::codemod::FileChange;
use crate::patch::{FileEdit, PatchError, apply_edits};

/// Configuration for [`rename_folder`].
pub struct RenameOptions<'a> {
    /// Root module name without `.pr` (usually `"main"`).
    pub root: &'a str,
    pub assets: &'a [Asset<'a>],
    pub drawings: &'a [Drawing<'a>],
    pub media: &'a [ResolvedMedia<'a>],
    pub external: ExternalPackages<'a>,
    pub catalog: CatalogSpec<'a>,
    pub budget: AdmissionBudget,
    pub host_features: HostFeatures<'a>,
    pub targets: &'a [&'a str],
    pub declared_capabilities: Option<&'a [&'a str]>,
}

impl Default for RenameOptions<'static> {
    fn default() -> Self {
        Self {
            root: "main",
            assets: &[],
            drawings: &[],
            media: &[],
            external: ExternalPackages::default(),
            catalog: CatalogSpec::HOSTED,
            budget: AdmissionBudget::Mobile,
            host_features: HostFeatures::default(),
            targets: &[],
            declared_capabilities: None,
        }
    }
}

/// Candidate definition shown when a bare selector matches multiple symbols.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmbiguousCandidate {
    pub qualified_name: String,
    pub kind: &'static str,
    pub file: String,
    pub line: u32,
}

/// One cross-shape `..base` spread site that blocks a shape-field rename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpreadConflict {
    pub file: String,
    pub span: Span,
    pub reason: String,
}

/// Structured refusal returned when a rename cannot safely be performed.
#[derive(Debug, Clone)]
pub enum RenameRefusal {
    /// The input folder does not compile cleanly before renaming.
    InitialCompileFailed(Refused),
    /// The selector matched no symbol in the compiled program.
    NotFound { selector: String },
    /// A bare selector matched multiple symbols; the caller must qualify it.
    Ambiguous {
        selector: String,
        candidates: Vec<AmbiguousCandidate>,
    },
    /// The target symbol is declared inside a shipped or external library.
    LibrarySymbol { qualified_name: String, file: String },
    /// `new_name` is identical to the current symbol name.
    SameName { name: String },
    /// `new_name` is syntactically invalid or reserved in this symbol's role.
    InvalidIdentifier { new_name: String, reason: String },
    /// Renaming would collide with an existing declaration or alias in scope.
    Collision { new_name: String, reason: String },
    /// Renaming a shape field would drop an implicit cross-shape `..base` copy
    /// or newly introduce an implicit cross-shape match.
    SpreadProjectionChanged {
        field: String,
        new_name: String,
        conflicts: Vec<SpreadConflict>,
    },
    /// A recorded span did not match the expected identifier text in source.
    StaleSpan { file: String, span: Span, expected: String, found: String },
    /// Low-level patch application failed (overlap or out-of-bounds span).
    PatchFailed { file: String, error: PatchError },
    /// The patched in-memory folder failed compilation or plan emission.
    RecompileFailed(Refused),
    /// Re-checking revealed lexical capture (a reference changed which symbol it binds to).
    ScopeCapture { reason: String },
    /// Re-checking revealed unexpected non-rename behavioral drift in `SemanticDiff`.
    BehavioralDrift { summary: String, diff: SemanticDiff },
}

impl fmt::Display for RenameRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InitialCompileFailed(_) => {
                write!(f, "folder does not compile cleanly before rename")
            }
            Self::NotFound { selector } => write!(f, "no symbol matches `{selector}`"),
            Self::Ambiguous { selector, candidates } => {
                write!(f, "symbol `{selector}` is ambiguous; qualify as one of: ")?;
                for (idx, c) in candidates.iter().enumerate() {
                    if idx > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "`{}` ({}, {}:{})", c.qualified_name, c.kind, c.file, c.line)?;
                }
                Ok(())
            }
            Self::LibrarySymbol { qualified_name, file } => {
                write!(
                    f,
                    "cannot rename library symbol `{qualified_name}` declared in `{file}`"
                )
            }
            Self::SameName { name } => write!(f, "symbol is already named `{name}`"),
            Self::InvalidIdentifier { new_name, reason } => {
                write!(f, "invalid target name `{new_name}`: {reason}")
            }
            Self::Collision { new_name, reason } => {
                write!(f, "cannot rename to `{new_name}`: {reason}")
            }
            Self::SpreadProjectionChanged { field, new_name, conflicts } => {
                write!(
                    f,
                    "cannot rename shape field `{field}` to `{new_name}` because cross-shape `..base` spread projection would change"
                )?;
                for conflict in conflicts {
                    write!(
                        f,
                        "\n  {}:{}: {}",
                        conflict.file, conflict.span.start.line, conflict.reason
                    )?;
                }
                Ok(())
            }
            Self::StaleSpan { file, span, expected, found } => write!(
                f,
                "stale span in `{file}` at {}:{}: expected `{expected}`, found `{found}`",
                span.start.line, span.start.column
            ),
            Self::PatchFailed { file, error } => {
                write!(f, "failed to apply patch in `{file}`: {error}")
            }
            Self::RecompileFailed(_) => {
                write!(f, "patched folder failed compilation; refusing rename")
            }
            Self::ScopeCapture { reason } => {
                write!(f, "rename refused due to scope capture: {reason}")
            }
            Self::BehavioralDrift { summary, .. } => {
                write!(f, "rename refused due to unexpected semantic drift: {summary}")
            }
        }
    }
}

/// Verified preview/result of a folder-wide symbol rename.
#[derive(Debug, Clone)]
pub struct RenameReport {
    pub symbol: SymbolDef,
    pub old_name: String,
    pub new_name: String,
    pub new_qualified_name: String,
    /// Changed files sorted by path, each with `before`, `after`, `edits`, and `diff`.
    pub files: Vec<FileChange>,
    /// Total number of source edits planned/applied across all files.
    pub total_edits: usize,
    /// Number of references skipped because they bind through a local `use ... as Alias`.
    pub preserved_alias_refs: usize,
    /// Raw semantic diff between before and after compilations.
    pub semantic_diff: SemanticDiff,
}

const RENAME_HEADER: Header<'static> = Header { app: "app", experience: "rename", version: 1 };

/// Validates that renaming field `old_name -> new_name` on `target_shape` does
/// not drop an implicit cross-shape `..base` copy or newly introduce an implicit
/// cross-shape match.
pub fn check_spread_field_rename(
    index: &SymbolIndex,
    checked: &Checked,
    target_shape: ShapeId,
    old_name: &str,
    new_name: &str,
) -> Result<(), RenameRefusal> {
    let mut conflicts = Vec::new();
    let shape_name = |sid: ShapeId| -> &str {
        checked
            .shapes
            .get(sid.0)
            .map_or("<shape>", |s| s.name.text.as_str())
    };
    let file_path = |fid: FileId| -> String {
        checked
            .files
            .get(fid.0)
            .map_or_else(|| format!("<file:{}>", fid.0), |f| f.path.clone())
    };
    for spread in &index.implicit_spread_copies {
        if spread.src_shape == spread.dst_shape {
            continue;
        }
        if spread.src_shape != target_shape && spread.dst_shape != target_shape {
            continue;
        }
        // 1. Lost implicit copy: `old_name` was copied across shapes without an explicit override.
        if spread.copied_fields.iter().any(|f| f == old_name) {
            conflicts.push(SpreadConflict {
                file: file_path(spread.file),
                span: spread.spread_span,
                reason: format!(
                    "cross-shape spread `{} (..{})` implicitly copies `{old_name}`; materialize an explicit override `{old_name}=<base>.{old_name}` or rename both shapes",
                    shape_name(spread.dst_shape),
                    shape_name(spread.src_shape),
                ),
            });
            continue;
        }
        // 2. Newly introduced implicit match: opposite shape already has `new_name`
        //    and this spread site has no explicit override for `new_name`.
        let other_shape = if spread.src_shape == target_shape {
            spread.dst_shape
        } else {
            spread.src_shape
        };
        let other_has_new = checked
            .shapes
            .get(other_shape.0)
            .is_some_and(|s| s.fields.iter().any(|f| f.name.text == new_name));
        let overridden = spread.explicit_overrides.iter().any(|f| f == new_name)
            || (spread.dst_shape == target_shape
                && spread.explicit_overrides.iter().any(|f| f == old_name));
        if other_has_new && !overridden {
            conflicts.push(SpreadConflict {
                file: file_path(spread.file),
                span: spread.spread_span,
                reason: format!(
                    "cross-shape spread `{} (..{})` would newly start implicitly copying `{new_name}` from `{}`",
                    shape_name(spread.dst_shape),
                    shape_name(spread.src_shape),
                    shape_name(other_shape),
                ),
            });
        }
    }
    if conflicts.is_empty() {
        Ok(())
    } else {
        Err(RenameRefusal::SpreadProjectionChanged {
            field: format!("{}.{old_name}", shape_name(target_shape)),
            new_name: new_name.to_owned(),
            conflicts,
        })
    }
}

/// Plans and verifies a folder-wide symbol rename entirely in memory.
///
/// Never touches the filesystem. Callers implementing `--write` should write
/// `report.files` only after this function returns `Ok(report)`.
pub fn rename_folder(
    files: &[(String, String)],
    options: &RenameOptions<'_>,
    selector: &str,
    new_name: &str,
) -> Result<RenameReport, RenameRefusal> {
    let handed: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let before = check_with_options(&handed, make_check_options(options, true), options.root)
        .map_err(RenameRefusal::InitialCompileFailed)?;
    let Some(before_index) = before.symbols.as_ref() else {
        return Err(RenameRefusal::NotFound { selector: selector.to_owned() });
    };

    let file_paths: Vec<String> = before.files.iter().map(|f| display_path(files, &f.path)).collect();
    let def = match before_index.resolve_selector(selector, &file_paths) {
        SelectorResolution::Exact(def) => def.clone(),
        SelectorResolution::NotFound => {
            return Err(RenameRefusal::NotFound { selector: selector.to_owned() });
        }
        SelectorResolution::Ambiguous(candidates) => {
            let list = candidates
                .iter()
                .map(|c| {
                    let file = file_paths
                        .get(c.file.0)
                        .cloned()
                        .unwrap_or_else(|| format!("<file:{}>", c.file.0));
                    let selector_hint = before_index.disambiguated_selector(c, &file_paths);
                    AmbiguousCandidate {
                        qualified_name: selector_hint,
                        kind: c.kind.as_str(),
                        file,
                        line: c.name_span.start.line,
                    }
                })
                .collect();
            return Err(RenameRefusal::Ambiguous {
                selector: selector.to_owned(),
                candidates: list,
            });
        }
    };

    if def.is_library {
        let file = file_paths
            .get(def.file.0)
            .cloned()
            .unwrap_or_else(|| "<library>".to_owned());
        return Err(RenameRefusal::LibrarySymbol {
            qualified_name: def.qualified_name.clone(),
            file,
        });
    }

    if new_name == def.name {
        return Err(RenameRefusal::SameName { name: def.name.clone() });
    }

    validate_new_name(&def, new_name)?;

    if let SymbolId::ShapeField { shape, .. } = def.id {
        check_spread_field_rename(before_index, &before, shape, &def.name, new_name)?;
    }

    if def.kind == SymbolKind::Route {
        check_route_name_reads_safety(&before, before_index, &def, new_name)?;
    }

    check_static_collisions(before_index, &def, new_name, &file_paths)?;

    // Build per-user-file edits.
    let mut edits_by_user_file: BTreeMap<usize, Vec<FileEdit>> = BTreeMap::new();
    let mut preserved_alias_refs = 0usize;

    // 1. Definition site edit.
    let def_user_idx = resolve_user_file_index(files, &before, def.file)?;
    let def_source = files
        .get(def_user_idx)
        .map(|(_, text)| text.as_str())
        .unwrap_or("");
    let def_file_display = files
        .get(def_user_idx)
        .map(|(path, _)| path.as_str())
        .unwrap_or("");
    verify_span_text(def_source, def_file_display, def.name_span, &def.name, false)?;
    edits_by_user_file.entry(def_user_idx).or_default().push(
        FileEdit::new(def.name_span, new_name).with_label("rename.definition"),
    );

    // 2. Reference site edits.
    let all_refs = before_index.refs_for(def.id);
    for sym_ref in &all_refs {
        if before
            .files
            .get(sym_ref.file.0)
            .is_some_and(primer_compile::checked::SourceFile::is_library)
        {
            continue;
        }
        if sym_ref.via_alias {
            preserved_alias_refs = preserved_alias_refs.saturating_add(1);
            continue;
        }
        let user_idx = resolve_user_file_index(files, &before, sym_ref.file)?;
        let source = files
            .get(user_idx)
            .map(|(_, text)| text.as_str())
            .unwrap_or("");
        let path_display = files
            .get(user_idx)
            .map(|(path, _)| path.as_str())
            .unwrap_or("");

        let edit = build_ref_edit(before_index, &def, sym_ref, source, path_display, new_name)?;
        edits_by_user_file.entry(user_idx).or_default().push(edit);
    }

    // 3. Apply edits in memory with strict overlap / bounds checking.
    let mut patched_files: Vec<(String, String)> = files.to_vec();
    let mut changes: Vec<FileChange> = Vec::new();
    let mut total_edits = 0usize;

    for (user_idx, file_edits) in &edits_by_user_file {
        let Some((path, before_text)) = files.get(*user_idx) else {
            continue;
        };
        let outcome = apply_edits(before_text, file_edits).map_err(|error| {
            RenameRefusal::PatchFailed {
                file: path.clone(),
                error,
            }
        })?;
        if outcome.changed {
            total_edits = total_edits.saturating_add(outcome.applied);
            if let Some((_, slot)) = patched_files.get_mut(*user_idx) {
                *slot = outcome.text.clone();
            }
            changes.push(FileChange {
                index: *user_idx,
                path: path.clone(),
                before: before_text.clone(),
                after: outcome.text,
                edits_applied: outcome.applied,
                labels: vec!["rename".to_owned()],
            });
        }
    }
    changes.sort_by(|a, b| a.path.cmp(&b.path));

    // 4. Full in-memory recompile + emission verification.
    let patched_handed: Vec<(&str, &str)> = patched_files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let after = check_with_options(&patched_handed, make_check_options(options, true), options.root)
        .map_err(RenameRefusal::RecompileFailed)?;
    let (emit_res, _) = emit_with_warnings(&after, &patched_handed, &RENAME_HEADER);
    if let Err(refused) = emit_res {
        return Err(RenameRefusal::RecompileFailed(refused));
    }

    // 5. Bijective lexical capture check via post-rename SymbolIndex.
    if let Some(after_index) = after.symbols.as_ref() {
        verify_no_scope_capture(&before, before_index, &after, after_index, &def, new_name)?;
    }

    // 6. SemanticDiff behavioral equivalence verification.
    let semantic_diff = diff_programs(&before, &after);
    verify_no_behavioral_drift(&before, &after, &def, new_name, &semantic_diff)?;

    let new_qualified_name = match &def.owner {
        Some(owner) => format!("{owner}.{new_name}"),
        None => new_name.to_owned(),
    };

    Ok(RenameReport {
        symbol: def.clone(),
        old_name: def.name,
        new_name: new_name.to_owned(),
        new_qualified_name,
        files: changes,
        total_edits,
        preserved_alias_refs,
        semantic_diff,
    })
}

fn make_check_options<'a>(options: &RenameOptions<'a>, collect_refs: bool) -> CheckOptions<'a> {
    CheckOptions {
        assets: options.assets,
        drawings: options.drawings,
        media: options.media,
        external: options.external,
        catalog: options.catalog,
        budget: options.budget,
        host_features: options.host_features,
        targets: options.targets,
        declared_capabilities: options.declared_capabilities,
        verify_edits: false,
        preview_empty_root: false,
        collect_redundant_some: false,
        library_package: None,
        library_exports: None,
        collect_refs,
    }
}

fn display_path(files: &[(String, String)], checked_path: &str) -> String {
    let with_ext = format!("{checked_path}.pr");
    if files.iter().any(|(p, _)| p == &with_ext) {
        with_ext
    } else if files.iter().any(|(p, _)| p == checked_path) {
        checked_path.to_owned()
    } else {
        checked_path.to_owned()
    }
}

fn resolve_user_file_index(
    files: &[(String, String)],
    checked: &Checked,
    file_id: FileId,
) -> Result<usize, RenameRefusal> {
    let Some(sf) = checked.files.get(file_id.0) else {
        return Err(RenameRefusal::NotFound {
            selector: format!("<file:{}>", file_id.0),
        });
    };
    if sf.is_library() {
        return Err(RenameRefusal::LibrarySymbol {
            qualified_name: sf.path.clone(),
            file: sf.path.clone(),
        });
    }
    if sf.handed < files.len() {
        return Ok(sf.handed);
    }
    let with_ext = format!("{}.pr", sf.path);
    files
        .iter()
        .position(|(p, _)| p == &with_ext || p == &sf.path)
        .ok_or_else(|| RenameRefusal::NotFound { selector: sf.path.clone() })
}

fn validate_new_name(def: &SymbolDef, new_name: &str) -> Result<(), RenameRefusal> {
    if new_name.is_empty() {
        return Err(RenameRefusal::InvalidIdentifier {
            new_name: new_name.to_owned(),
            reason: "name cannot be empty".to_owned(),
        });
    }
    let allows_hyphen = matches!(def.kind, SymbolKind::Style | SymbolKind::ThemeToken);
    if !is_name(new_name) || (!allows_hyphen && new_name.contains('-')) {
        return Err(RenameRefusal::InvalidIdentifier {
            new_name: new_name.to_owned(),
            reason: if allows_hyphen {
                "must be a valid Primer identifier (letters, digits, `_`, or single `-`)"
                    .to_owned()
            } else {
                "must be a valid Primer identifier (letters, digits, and `_`, starting with a letter or `_`)"
                    .to_owned()
            },
        });
    }
    if !matches!(def.kind, SymbolKind::ShapeField | SymbolKind::Style | SymbolKind::ThemeToken)
        && reserved_for_any().any(|word| word == new_name)
    {
        return Err(RenameRefusal::InvalidIdentifier {
            new_name: new_name.to_owned(),
            reason: format!("`{new_name}` is a reserved Primer keyword"),
        });
    }
    if def.in_type_namespace && reserved_for_types().any(|word| word == new_name) {
        return Err(RenameRefusal::InvalidIdentifier {
            new_name: new_name.to_owned(),
            reason: format!("`{new_name}` is a reserved Primer type word"),
        });
    }
    if def.is_answered_send && reserved_for_answered_sends().any(|word| word == new_name) {
        return Err(RenameRefusal::InvalidIdentifier {
            new_name: new_name.to_owned(),
            reason: format!("`{new_name}` is reserved because test steps can begin with it"),
        });
    }
    if def.kind == SymbolKind::Component && words::is_builtin_view_tag(new_name) {
        return Err(RenameRefusal::InvalidIdentifier {
            new_name: new_name.to_owned(),
            reason: format!("`{new_name}` is a built-in view tag"),
        });
    }
    if def.kind == SymbolKind::Prop && words::is_builtin_placement_attr(new_name) {
        return Err(RenameRefusal::InvalidIdentifier {
            new_name: new_name.to_owned(),
            reason: format!("`{new_name}` collides with a built-in component placement attribute"),
        });
    }
    if def.kind == SymbolKind::EnumVariant && matches!(new_name, "_" | "some" | "none" | "else") {
        return Err(RenameRefusal::InvalidIdentifier {
            new_name: new_name.to_owned(),
            reason: format!("`{new_name}` is reserved in enum case patterns"),
        });
    }
    if def.kind == SymbolKind::Route {
        if words::is_special_route_name(&def.name) {
            return Err(RenameRefusal::InvalidIdentifier {
                new_name: new_name.to_owned(),
                reason: format!(
                    "route `{}` has special unmatched-link fallback semantics and cannot be renamed",
                    def.name
                ),
            });
        }
        if words::is_special_route_name(new_name) {
            return Err(RenameRefusal::InvalidIdentifier {
                new_name: new_name.to_owned(),
                reason: format!(
                    "`{new_name}` is reserved for the unmatched-link fallback route and would change routing semantics"
                ),
            });
        }
    }
    Ok(())
}

fn check_static_collisions(
    index: &SymbolIndex,
    def: &SymbolDef,
    new_name: &str,
    file_paths: &[String],
) -> Result<(), RenameRefusal> {
    match def.id {
        // Component member: collides with any other non-Route member of the same component.
        SymbolId::Action { component, .. }
        | SymbolId::State { component, .. }
        | SymbolId::Derive { component, .. }
        | SymbolId::Resource { component, .. }
        | SymbolId::Mutation { component, .. }
        | SymbolId::Prop { component, .. }
        | SymbolId::Task { component, .. } => {
            for other in &index.defs {
                if other.id == def.id {
                    continue;
                }
                if same_component_member(other.id, component) && other.name == new_name {
                    return Err(RenameRefusal::Collision {
                        new_name: new_name.to_owned(),
                        reason: format!(
                            "`{}` already declares {} `{new_name}`",
                            def.owner.as_deref().unwrap_or("component"),
                            other.kind.as_str()
                        ),
                    });
                }
            }
        }
        SymbolId::Route { component, .. } => {
            for other in &index.defs {
                if other.id == def.id {
                    continue;
                }
                if matches!(other.id, SymbolId::Route { component: c, .. } if c == component)
                    && other.name == new_name
                {
                    return Err(RenameRefusal::Collision {
                        new_name: new_name.to_owned(),
                        reason: format!("route `{new_name}` is already declared"),
                    });
                }
            }
        }
        SymbolId::ShapeField { shape, .. } => {
            for other in &index.defs {
                if other.id == def.id {
                    continue;
                }
                if matches!(other.id, SymbolId::ShapeField { shape: s, .. } if s == shape)
                    && other.name == new_name
                {
                    return Err(RenameRefusal::Collision {
                        new_name: new_name.to_owned(),
                        reason: format!(
                            "shape `{}` already has field `{new_name}`",
                            def.owner.as_deref().unwrap_or("shape")
                        ),
                    });
                }
            }
        }
        SymbolId::EnumVariant { of, .. } => {
            for other in &index.defs {
                if other.id == def.id {
                    continue;
                }
                if matches!(other.id, SymbolId::EnumVariant { of: other_of, .. } if other_of == of)
                    && other.name == new_name
                {
                    return Err(RenameRefusal::Collision {
                        new_name: new_name.to_owned(),
                        reason: format!(
                            "enum `{}` already has case `{new_name}`",
                            def.owner.as_deref().unwrap_or("enum")
                        ),
                    });
                }
            }
        }
        SymbolId::ThemeToken(_) => {
            for other in &index.defs {
                if other.id != def.id
                    && matches!(other.id, SymbolId::ThemeToken(_))
                    && other.name == new_name
                {
                    return Err(RenameRefusal::Collision {
                        new_name: new_name.to_owned(),
                        reason: format!("theme already declares token `{new_name}`"),
                    });
                }
            }
        }
        // Top-level file-scoped declarations: check declaring file + every non-aliased importer.
        _ => {
            let mut affected_files: BTreeSet<FileId> = BTreeSet::new();
            affected_files.insert(def.file);
            for r in index.refs_for(def.id) {
                if r.kind == RefKind::Import && !r.via_alias {
                    affected_files.insert(r.file);
                }
            }
            for other in &index.defs {
                if other.id == def.id || other.owner.is_some() || other.kind == SymbolKind::ThemeToken {
                    continue;
                }
                if affected_files.contains(&other.file) && other.name == new_name {
                    let file_name = file_paths
                        .get(other.file.0)
                        .map(String::as_str)
                        .unwrap_or("<file>");
                    return Err(RenameRefusal::Collision {
                        new_name: new_name.to_owned(),
                        reason: format!(
                            "`{file_name}` already declares {} `{new_name}`",
                            other.kind.as_str()
                        ),
                    });
                }
            }
            for alias in &index.file_aliases {
                if affected_files.contains(&alias.file) && alias.local_name == new_name {
                    let file_name = file_paths
                        .get(alias.file.0)
                        .map(String::as_str)
                        .unwrap_or("<file>");
                    return Err(RenameRefusal::Collision {
                        new_name: new_name.to_owned(),
                        reason: format!("`{file_name}` already binds import alias `{new_name}`"),
                    });
                }
            }
        }
    }
    Ok(())
}

fn same_component_member(id: SymbolId, component: ComponentId) -> bool {
    matches!(
        id,
        SymbolId::Action { component: c, .. }
            | SymbolId::State { component: c, .. }
            | SymbolId::Derive { component: c, .. }
            | SymbolId::Resource { component: c, .. }
            | SymbolId::Mutation { component: c, .. }
            | SymbolId::Prop { component: c, .. }
            | SymbolId::Task { component: c, .. }
        if c == component
    )
}

fn verify_span_text(
    source: &str,
    file_display: &str,
    span: Span,
    expected: &str,
    allow_quoted: bool,
) -> Result<bool, RenameRefusal> {
    let Some((start, end)) = byte_range(source, span) else {
        return Err(RenameRefusal::StaleSpan {
            file: file_display.to_owned(),
            span,
            expected: expected.to_owned(),
            found: "<out of bounds>".to_owned(),
        });
    };
    let Some(slice) = source.get(start..end) else {
        return Err(RenameRefusal::StaleSpan {
            file: file_display.to_owned(),
            span,
            expected: expected.to_owned(),
            found: "<invalid UTF-8 range>".to_owned(),
        });
    };
    if slice == expected {
        return Ok(false);
    }
    if allow_quoted && slice == format!("\"{expected}\"") {
        return Ok(true);
    }
    Err(RenameRefusal::StaleSpan {
        file: file_display.to_owned(),
        span,
        expected: expected.to_owned(),
        found: slice.to_owned(),
    })
}

fn build_ref_edit(
    index: &SymbolIndex,
    def: &SymbolDef,
    sym_ref: &SymbolRef,
    source: &str,
    path_display: &str,
    new_name: &str,
) -> Result<FileEdit, RenameRefusal> {
    // Case A: Renaming a prop or shape field used in shorthand (`EggsPage(flock)` -> `EggsPage(new_name=flock)`).
    if sym_ref.kind == RefKind::ShorthandProp {
        verify_span_text(source, path_display, sym_ref.span, &def.name, false)?;
        return Ok(FileEdit::new(sym_ref.span, format!("{new_name}={}", def.name))
            .with_label("rename.shorthand_prop_expand"));
    }

    // Case B: Renaming a caller binding passed to a shorthand prop/field (`EggsPage(flock)` -> `EggsPage(flock=new_name)`).
    if let Some(shorthand) = index.shorthand_prop_at(sym_ref.file, sym_ref.span)
        && shorthand.symbol != def.id
    {
        verify_span_text(source, path_display, sym_ref.span, &def.name, false)?;
        let prop_name = shorthand.shorthand_target.as_deref().unwrap_or(&def.name);
        return Ok(FileEdit::new(sym_ref.span, format!("{prop_name}={new_name}"))
            .with_label("rename.shorthand_binding_expand"));
    }

    // Case C: Quoted or unquoted ref (e.g. `path("home")`, `expect route home`, `color="primary"`).
    if sym_ref.quoted {
        let was_quoted = verify_span_text(source, path_display, sym_ref.span, &def.name, true)?;
        let replacement = if was_quoted {
            format!("\"{new_name}\"")
        } else {
            new_name.to_owned()
        };
        return Ok(FileEdit::new(sym_ref.span, replacement).with_label("rename.quoted_ref"));
    }

    // Case D: Ordinary identifier ref.
    verify_span_text(source, path_display, sym_ref.span, &def.name, false)?;
    Ok(FileEdit::new(sym_ref.span, new_name).with_label("rename.ref"))
}

/// Verifies that no reference to the target symbol was captured by an inner
/// binding and no reference to another symbol was captured by the renamed symbol.
fn verify_no_scope_capture(
    before: &Checked,
    before_index: &SymbolIndex,
    after: &Checked,
    after_index: &SymbolIndex,
    def: &SymbolDef,
    new_name: &str,
) -> Result<(), RenameRefusal> {
    let before_file_path = before.files.get(def.file.0).map(|f| f.path.as_str()).unwrap_or("");
    let after_def = after_index.defs.iter().find(|cand| {
        let cand_path = after.files.get(cand.file.0).map(|f| f.path.as_str()).unwrap_or("");
        cand_path == before_file_path
            && cand.kind == def.kind
            && cand.owner == def.owner
            && cand.name == new_name
    });
    let Some(after_def) = after_def else {
        return Err(RenameRefusal::ScopeCapture {
            reason: format!(
                "renamed symbol `{new_name}` could not be resolved after patching"
            ),
        });
    };

    let before_refs_count = before_index.refs_for(def.id).len();
    let after_refs_count = after_index.refs_for(after_def.id).len();
    if after_refs_count != before_refs_count {
        return Err(RenameRefusal::ScopeCapture {
            reason: format!(
                "reference count for `{}` changed from {before_refs_count} to {after_refs_count} after renaming to `{new_name}` (a binding was shadowed or captured)",
                def.qualified_name
            ),
        });
    }

    // Also verify every OTHER symbol kept its exact reference count (catches the
    // case where one ref of target was lost AND one ref of another symbol was captured!).
    let mut before_counts: BTreeMap<(String, SymbolKind, String), usize> = BTreeMap::new();
    for d in &before_index.defs {
        if d.id == def.id {
            continue;
        }
        let path = before.files.get(d.file.0).map(|f| f.path.clone()).unwrap_or_default();
        let count = before_index.refs_for(d.id).len();
        before_counts.insert((path, d.kind, d.qualified_name.clone()), count);
    }

    for d in &after_index.defs {
        if d.id == after_def.id {
            continue;
        }
        // When renaming a Component or Shape, its children's `qualified_name` owner prefix updates too.
        let normalized_qname = normalize_child_qname(&d.qualified_name, def, new_name);
        let path = after.files.get(d.file.0).map(|f| f.path.clone()).unwrap_or_default();
        let after_count = after_index.refs_for(d.id).len();
        if let Some(&before_count) =
            before_counts.get(&(path.clone(), d.kind, normalized_qname.clone()))
            && before_count != after_count
        {
            return Err(RenameRefusal::ScopeCapture {
                reason: format!(
                    "unrelated symbol `{}` reference count changed from {before_count} to {after_count} after renaming `{}` to `{new_name}`",
                    d.qualified_name, def.qualified_name
                ),
            });
        }
    }

    Ok(())
}

fn normalize_child_qname(after_qname: &str, def: &SymbolDef, new_name: &str) -> String {
    if matches!(def.kind, SymbolKind::Component | SymbolKind::Shape | SymbolKind::TaggedEnum)
        && let Some(rest) = after_qname.strip_prefix(new_name).and_then(|s| s.strip_prefix('.'))
    {
        return format!("{}.{rest}", def.name);
    }
    after_qname.to_owned()
}

/// Verifies zero unexpected behavioral drift in `SemanticDiff` by comparing
/// `summarize(after)` against `summarize_with_symbol_rename(before, ...)` —
/// mutating only the resolved symbol's identity in a cloned `Checked` AST
/// prior to hashing and summarization.
fn verify_no_behavioral_drift(
    before: &Checked,
    after: &Checked,
    def: &SymbolDef,
    new_name: &str,
    raw_diff: &SemanticDiff,
) -> Result<(), RenameRefusal> {
    if !raw_diff.added_capabilities.is_empty() || !raw_diff.removed_capabilities.is_empty() {
        return Err(RenameRefusal::BehavioralDrift {
            summary: format!(
                "capabilities changed (+{:?} / -{:?})",
                raw_diff.added_capabilities, raw_diff.removed_capabilities
            ),
            diff: raw_diff.clone(),
        });
    }
    if raw_diff.is_empty() {
        return Ok(());
    }

    let expected_after = summarize_with_symbol_rename(before, def.id, &def.name, new_name);
    let actual_after = summarize(after);
    let residual = diff_surfaces(&expected_after, &actual_after);
    if residual.is_empty() {
        Ok(())
    } else {
        Err(RenameRefusal::BehavioralDrift {
            summary: residual.text().trim().to_owned(),
            diff: residual,
        })
    }
}

type SpanKey = (FileId, u32, u32, u32, u32);

const fn span_key(file: FileId, span: Span) -> SpanKey {
    (
        file,
        span.start.line,
        span.start.column,
        span.end.line,
        span.end.column,
    )
}

/// Fail-closed safety check for route renames built directly on the compiler's
/// exhaustive `entry_name_reads` and `direct_route_compares` index:
///
/// 1. Every dynamic `entry.name` read outside built-in `for e in stack(nav)`
///    dispatch must be directly consumed by an equality/inequality comparison
///    against a string literal (`entry.name == "x"`, `entry.name != "x"`, or
///    `top(nav)?.name == some("x")`). Any read that escapes into coalescing
///    (`??`), general `match`/`if`, a `derive`/`state`/`let`, a prop, rendered
///    text, or any call is refused fail-closed.
/// 2. No direct `entry.name` comparison may already compare against `new_name`,
///    since renaming `def.name -> new_name` would change that comparison's truth
///    value.
fn check_route_name_reads_safety(
    before: &Checked,
    before_index: &SymbolIndex,
    def: &SymbolDef,
    new_name: &str,
) -> Result<(), RenameRefusal> {
    let direct_consumed: BTreeSet<SpanKey> = before_index
        .direct_route_compares
        .iter()
        .map(|cmp| span_key(cmp.file, cmp.field_span))
        .collect();

    for &(file, span) in &before_index.entry_name_reads {
        if !direct_consumed.contains(&span_key(file, span)) {
            let file_name = before
                .files
                .get(file.0)
                .map_or("<file>", |f| f.path.as_str());
            return Err(RenameRefusal::BehavioralDrift {
                summary: format!(
                    "cannot prove renaming route `{}` to `{new_name}` preserves behavior: `entry.name` is read dynamically outside a direct literal comparison at `{file_name}:{}:{}`",
                    def.name, span.start.line, span.start.column
                ),
                diff: SemanticDiff::default(),
            });
        }
    }

    for cmp in &before_index.direct_route_compares {
        if cmp.literal == new_name {
            let file_name = before
                .files
                .get(cmp.file.0)
                .map_or("<file>", |f| f.path.as_str());
            return Err(RenameRefusal::BehavioralDrift {
                summary: format!(
                    "cannot rename route `{}` to `{new_name}`: direct `entry.name` comparison against `\"{new_name}\"` at `{file_name}:{}:{}` would change truth value",
                    def.name, cmp.literal_span.start.line, cmp.literal_span.start.column
                ),
                diff: SemanticDiff::default(),
            });
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

    use super::*;

    fn opts() -> RenameOptions<'static> {
        RenameOptions::default()
    }

    #[test]
    fn expands_shorthand_prop_when_renaming_prop_and_when_renaming_caller_binding() {
        let files = vec![
            (
                "main.pr".to_owned(),
                "\
use EggsPage from \"./pages\"

routes nav
  home \"/\"

event client started()

component App
  state flock = 3
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    // keep flock comment intact
    for e in stack(nav) key=e.id
      EggsPage(flock)
"
                .to_owned(),
            ),
            (
                "pages.pr".to_owned(),
                "\
export component EggsPage
  props
    flock: number
  view
    text `flock ${flock}`
    text \"flock\"
"
                .to_owned(),
            ),
        ];

        // 1. Rename prop `EggsPage.flock` -> `egg_count`:
        //    EggsPage(flock) -> EggsPage(egg_count=flock), comment & literal text preserved!
        let r1 = rename_folder(&files, &opts(), "EggsPage.flock", "egg_count")
            .expect("rename prop succeeds");
        let main1 = r1.files.iter().find(|f| f.path == "main.pr").expect("main changed");
        let pages1 = r1.files.iter().find(|f| f.path == "pages.pr").expect("pages changed");
        assert!(main1.after.contains("EggsPage(egg_count=flock)"), "{}", main1.after);
        assert!(main1.after.contains("// keep flock comment intact"), "{}", main1.after);
        assert!(pages1.after.contains("egg_count: number"), "{}", pages1.after);
        assert!(pages1.after.contains("text `flock ${egg_count}`"), "{}", pages1.after);
        assert!(pages1.after.contains("text \"flock\""), "unrelated string literal must stay intact:\n{}", pages1.after);

        // 2. Rename caller binding `App.flock` -> `bird_count`:
        //    EggsPage(flock) -> EggsPage(flock=bird_count), EggsPage prop untouched!
        let r2 = rename_folder(&files, &opts(), "App.flock", "bird_count")
            .expect("rename caller state succeeds");
        assert_eq!(r2.files.len(), 1, "only main.pr changes");
        let main2 = &r2.files[0];
        assert!(main2.after.contains("state bird_count = 3"), "{}", main2.after);
        assert!(main2.after.contains("EggsPage(flock=bird_count)"), "{}", main2.after);
        assert!(main2.after.contains("// keep flock comment intact"), "{}", main2.after);
    }

    #[test]
    fn preserves_as_import_alias_while_updating_exported_source_name() {
        let files = vec![
            (
                "main.pr".to_owned(),
                "\
use Badge as Pill from \"./badge\"

routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Pill(label=\"New\")
"
                .to_owned(),
            ),
            (
                "badge.pr".to_owned(),
                "\
export component Badge
  props
    label: string
  view
    text label
"
                .to_owned(),
            ),
        ];

        let report =
            rename_folder(&files, &opts(), "Badge", "Chip").expect("rename exported component");
        assert_eq!(report.preserved_alias_refs, 1);
        let main = report.files.iter().find(|f| f.path == "main.pr").expect("main updated");
        let badge = report.files.iter().find(|f| f.path == "badge.pr").expect("badge updated");
        assert!(main.after.contains("use Chip as Pill from \"./badge\""), "{}", main.after);
        assert!(main.after.contains("Pill(label=\"New\")"), "local alias preserved:\n{}", main.after);
        assert!(badge.after.contains("export component Chip"), "{}", badge.after);
    }

    #[test]
    fn refuses_scope_capture_shadowing_and_reserved_words() {
        let files = vec![(
            "main.pr".to_owned(),
            "\
derive greeting = \"hi\"

event client started()

component App
  state count = 0
  derive label = `${greeting} ${count}`
  on started
    bump
  action bump
    let next = count + 1
    count = next
"
            .to_owned(),
        )];

        // Reserved keyword refused.
        let r_reserved = rename_folder(&files, &opts(), "App.count", "if");
        assert!(
            matches!(r_reserved, Err(RenameRefusal::InvalidIdentifier { .. })),
            "expected InvalidIdentifier, got: {r_reserved:?}"
        );

        // Same-component collision refused.
        let r_collision = rename_folder(&files, &opts(), "App.count", "label");
        assert!(
            matches!(r_collision, Err(RenameRefusal::Collision { .. })),
            "expected Collision, got: {r_collision:?}"
        );

        // Renaming `App.count` to `next` is captured by `let next = ...` inside `bump`.
        let r_local = rename_folder(&files, &opts(), "App.count", "next");
        assert!(
            matches!(
                r_local,
                Err(RenameRefusal::ScopeCapture { .. } | RenameRefusal::RecompileFailed(_))
            ),
            "expected ScopeCapture or RecompileFailed, got: {r_local:?}"
        );

        // Renaming `App.count` to `greeting` captures top-level `fact greeting` in `label`!
        let r_outer = rename_folder(&files, &opts(), "App.count", "greeting");
        assert!(
            matches!(r_outer, Err(RenameRefusal::ScopeCapture { .. })),
            "expected ScopeCapture, got: {r_outer:?}"
        );
    }

    #[test]
    fn renames_through_export_use_reexports_and_shape_fields_in_tests() {
        let files = vec![
            (
                "main.pr".to_owned(),
                "\
use Order from \"./reexport\"

send fetch_order(): Order  needs client

routes nav
  home \"/\"

event client opened()

component App
  mutation latest: Order then on_order
  state total = 0

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))
    send latest = fetch_order()

  action on_order(o: Order)
    total = o.amount

  view
    for e in stack(nav) key=e.id
      Home(total=total)

component Home
  props
    total: number
  view
    text `${total}`
"
                .to_owned(),
            ),
            (
                "reexport.pr".to_owned(),
                "export use Order from \"./types\"\n".to_owned(),
            ),
            (
                "types.pr".to_owned(),
                "\
export shape Order
  amount: number
  currency: string
"
                .to_owned(),
            ),
            (
                "main.test.pr".to_owned(),
                "\
test \"loads order\"
  event opened
  fetch_order answers amount=42 currency=\"USD\"
  expect state total == 42
"
                .to_owned(),
            ),
        ];

        // 1. Rename re-exported shape `Order` -> `Receipt` across all 3 files.
        let r_shape = rename_folder(&files, &opts(), "Order", "Receipt")
            .expect("rename re-exported shape succeeds");
        assert_eq!(r_shape.files.len(), 3);
        let reexport = r_shape.files.iter().find(|f| f.path == "reexport.pr").expect("reexport");
        assert!(reexport.after.contains("export use Receipt from \"./types\""), "{}", reexport.after);
        let types = r_shape.files.iter().find(|f| f.path == "types.pr").expect("types");
        assert!(types.after.contains("export shape Receipt"), "{}", types.after);
        let main = r_shape.files.iter().find(|f| f.path == "main.pr").expect("main");
        assert!(main.after.contains("use Receipt from \"./reexport\""), "{}", main.after);
        assert!(main.after.contains("action on_order(o: Receipt)"), "{}", main.after);

        // 2. Rename shape field `Order.amount` -> `cents` across `types.pr`, `main.pr`, and `main.test.pr`!
        let r_field = rename_folder(&files, &opts(), "Order.amount", "cents")
            .expect("rename shape field succeeds");
        assert_eq!(r_field.files.len(), 3);
        let test_change = r_field
            .files
            .iter()
            .find(|f| f.path == "main.test.pr")
            .expect("test updated");
        assert!(
            test_change.after.contains("fetch_order answers cents=42 currency=\"USD\""),
            "{}",
            test_change.after
        );
        let main_change = r_field.files.iter().find(|f| f.path == "main.pr").expect("main updated");
        assert!(main_change.after.contains("total = o.cents"), "{}", main_change.after);
    }

    #[test]
    fn cross_shape_spread_safety_refuses_lost_copy_and_new_implicit_match() {
        // Real Wave A1 `..base` spreads (both cross-shape and same-shape),
        // collection builtins (`find`/`any`/`all`/`count`/`contains`/`remove`),
        // and open-value `match` (`Pattern::Text`/`Number`) — compiler populates
        // `SymbolIndex::implicit_spread_copies` automatically!
        let files = vec![(
            "main.pr".to_owned(),
            "\
shape Src
  mrr: number
  churn: number
  tag: string

shape Dst
  mrr: number
  note: option<number>
  extra: string

routes nav
  home \"/\"

event client opened()

component App
  state base = Src(mrr=10, churn=1, tag=\"pro\")
  state items = [Src(mrr=10, churn=1, tag=\"pro\")]
  state latest = Src(mrr=0, churn=0, tag=\"\")

  derive copy = Src(..base, churn=2)
  derive projected = Dst(..base, extra=\"ok\")
  derive matched = any(items, x => x.churn > 0)
  derive all_pos = all(items, x => x.churn >= 0)
  derive first_hit = find(items, x => x.churn == 1)
  derive how_many = count(items, x => x.churn > 0)
  derive has_base = contains(items, base)
  derive pruned = remove(items, base)
  derive tier_code = match base.tag { case \"pro\" => 1, case _ => 0 }

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))
    latest = Src(..base, churn=3)

  view
    for e in stack(nav) key=e.id
      Page(n=how_many + tier_code + copy.mrr + projected.mrr + latest.mrr, ok=matched and all_pos and has_base and length(pruned) >= 0)

component Page
  props
    n: number
    ok: boolean
  view
    text `${n} ${ok ? \"yes\" : \"no\"}`
"
            .to_owned(),
        )];

        // 0. Compiler automatically populates `implicit_spread_copies` for `Dst(..base, extra="ok")`.
        let handed: Vec<(&str, &str)> = files.iter().map(|(p, t)| (p.as_str(), t.as_str())).collect();
        let checked = check_with_options(
            &handed,
            CheckOptions {
                collect_refs: true,
                ..CheckOptions::default()
            },
            "main",
        )
        .expect("compiles cleanly");
        let index = checked.symbols.as_ref().expect("symbols");
        assert_eq!(
            index.implicit_spread_copies.len(),
            1,
            "expected 1 cross-shape spread entry (excluding same-shape Src(..base)): {:#?}",
            index.implicit_spread_copies
        );
        assert_eq!(index.implicit_spread_copies[0].copied_fields, vec!["mrr"]);
        assert_eq!(index.implicit_spread_copies[0].explicit_overrides, vec!["extra"]);

        // 1. Renaming `Src.mrr` -> `net_mrr` drops implicit copy of `mrr` in `Dst(..base, extra="ok")` -> REFUSED!
        let err1 = rename_folder(&files, &opts(), "Src.mrr", "net_mrr")
            .expect_err("must refuse lost implicit cross-shape copy");
        assert!(matches!(err1, RenameRefusal::SpreadProjectionChanged { .. }), "{err1:?}");
        assert!(err1.to_string().contains("implicitly copies `mrr`"), "{err1}");

        // 2. Renaming un-overridden `Dst.note` -> `churn` newly matches `Src.churn` at `Dst(..base, extra="ok")` -> REFUSED!
        let err2 = rename_folder(&files, &opts(), "Dst.note", "churn")
            .expect_err("must refuse newly introduced implicit cross-shape match");
        assert!(matches!(err2, RenameRefusal::SpreadProjectionChanged { .. }), "{err2:?}");
        assert!(err2.to_string().contains("newly start implicitly copying `churn`"), "{err2}");

        // 3. Renaming `Src.churn` -> `voluntary_churn` (used in same-shape `Src(..base, churn=2)`,
        //    collection builtins `any`/`all`/`find`/`count`) SUCCEEDS with zero semantic drift!
        let r_churn = rename_folder(&files, &opts(), "Src.churn", "voluntary_churn")
            .expect("renaming field used in same-shape spread & collection builtins must succeed");
        let after_churn = &r_churn.files.first().expect("main.pr").after;
        assert!(after_churn.contains("Src(..base, voluntary_churn=2)"), "{after_churn}");
        assert!(after_churn.contains("any(items, x => x.voluntary_churn > 0)"), "{after_churn}");
        assert!(after_churn.contains("find(items, x => x.voluntary_churn == 1)"), "{after_churn}");
        assert!(after_churn.contains("count(items, x => x.voluntary_churn > 0)"), "{after_churn}");

        // 4. Renaming `Src.tag` -> `tier` (used in Wave A1 open-value `match base.tag` and
        //    implicitly copied in same-shape `Src(..base, churn=2)`) SUCCEEDS cleanly!
        let r_tag = rename_folder(&files, &opts(), "Src.tag", "tier")
            .expect("renaming field implicitly copied in same-shape spread & open-value match must succeed");
        let after_tag = &r_tag.files.first().expect("main.pr").after;
        assert!(after_tag.contains("match base.tier"), "{after_tag}");
        assert!(after_tag.contains("tier=\"pro\""), "{after_tag}");

        // 5. Renaming state `App.base` -> `seed` updates `..base` spread bases, `contains`,
        //    `remove`, and open-value `match base.tag` cleanly!
        let r_base = rename_folder(&files, &opts(), "App.base", "seed")
            .expect("renaming state used in ..base spread, contains, remove, and match must succeed");
        let after_base = &r_base.files.first().expect("main.pr").after;
        assert!(after_base.contains("Src(..seed, churn=2)"), "{after_base}");
        assert!(after_base.contains("Dst(..seed, extra=\"ok\")"), "{after_base}");
        assert!(after_base.contains("contains(items, seed)"), "{after_base}");
        assert!(after_base.contains("remove(items, seed)"), "{after_base}");
        assert!(after_base.contains("match seed.tag"), "{after_base}");

        // 6. Wave A1 open-value `match entry.name { case "home" => ... }` is automatically refused
        //    fail-closed on route rename `home` -> `landing`!
        let match_route_files = vec![(
            "main.pr".to_owned(),
            "\
routes nav
  home \"/\"
event client opened()
component App
  derive on_home = match top(nav) { case some(e) => match e.name { case \"home\" => true, case _ => false }, case none => false }
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Page(ok=on_home)
component Page
  props
    ok: boolean
  view
    text `${ok ? \"yes\" : \"no\"}`
"
            .to_owned(),
        )];
        let err_route = rename_folder(&match_route_files, &opts(), "home", "landing")
            .expect_err("open-value match on entry.name must be refused fail-closed on route rename");
        assert!(matches!(err_route, RenameRefusal::BehavioralDrift { .. }), "{err_route:?}");
    }

    #[test]
    fn refuses_notfound_route_renames_and_updates_entry_name_comparisons_preserving_route_path() {
        let files = vec![(
            "main.pr".to_owned(),
            "\
routes nav
  home \"/home\"
  notfound \"/404\"

event client opened()

component App
  derive is_home = match top(nav) { case some(entry) => entry.name == \"home\", case none => false }

  derive is_home_opt = top(nav)?.name == some(\"home\")

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Page(active=is_home and is_home_opt)
      if e.name == \"notfound\"
        Page(active=false)

component Page
  props
    active: boolean
  view
    text `${active ? \"yes\" : \"no\"}`
"
            .to_owned(),
        )];

        // 1. Renaming `notfound` -> `fallback` is refused because `notfound` has special fallback semantics.
        let err_from = rename_folder(&files, &opts(), "notfound", "fallback")
            .expect_err("renaming `notfound` must be refused");
        assert!(matches!(err_from, RenameRefusal::InvalidIdentifier { .. }), "{err_from:?}");

        // 2. Renaming `home` -> `notfound` is refused because it changes fallback routing semantics.
        let err_to = rename_folder(&files, &opts(), "home", "notfound")
            .expect_err("renaming route to `notfound` must be refused");
        assert!(matches!(err_to, RenameRefusal::InvalidIdentifier { .. }), "{err_to:?}");

        // 3. Renaming `home` -> `landing` succeeds, keeps URL `"/home"` intact, AND updates
        //    both `entry.name == "home"` and `top(nav)?.name == some("home")`!
        let report = rename_folder(&files, &opts(), "home", "landing")
            .expect("renaming route `home` -> `landing` succeeds");
        let after = &report.files.first().expect("main.pr changed").after;
        assert!(after.contains("  landing \"/home\""), "URL path must remain `/home`:\n{after}");
        assert!(after.contains("entry.name == \"landing\""), "entry.name comparison must update:\n{after}");
        assert!(
            after.contains("top(nav)?.name == some(\"landing\")"),
            "optional-chain comparison must update:\n{after}"
        );
        assert!(after.contains("path(\"landing\")"), "{after}");
        assert!(after.contains("if e.name == \"landing\""), "{after}");
    }

    #[test]
    fn renames_hearing_action_router_state_guarded_send_aliased_story_event_nested_field_and_long_expr() {
        let files = vec![
            (
                "main.pr".to_owned(),
                "\
use Order from \"./events\"
use started as launch from \"./events\"
use ping as send_ping from \"./events\"
use log_order from \"./events\"

routes nav
  home \"/\"

component App
  state score = 1
  mutation res: Order

  derive long_guard = (score > 0 and score < 1000) and (score + 1 > 1 and score + 2 > 2) and (score + 3 > 3 and score + 4 > 4) and (score + 5 > 5 and score + 6 > 6) and (score + 7 > 7 and score + 8 > 8) and (score + 9 > 9 and score + 10 > 10) and (score + 11 > 11 and score + 12 > 12) and (score + 13 > 13 and score + 14 > 14)

  on launch
    once(open)

  action open
    nav = push(nav, path(\"home\"))
    if not pending(res) and long_guard
      send res = send_ping(order=Order(amount=score))
    log_order(order=Order(amount=score))

  view
    for e in stack(nav) key=e.id
      Page(ok=long_guard)

component Page
  props
    ok: boolean
  view
    text `${ok ? \"yes\" : \"no\"}`
"
                .to_owned(),
            ),
            (
                "events.pr".to_owned(),
                "\
export shape Order
  amount: number

export event client started()
export send ping(order: Order): Order  needs client
export send log_order(order: Order)  needs server
"
                .to_owned(),
            ),
            (
                "main.test.pr".to_owned(),
                "\
test \"runs cleanly\"
  event launch
  expect sent log_order order.amount=1
  send_ping answers amount=1
"
                .to_owned(),
            ),
        ];

        // 1. Rename hearing action `App.open` -> `App.boot` updates `once(open)`.
        let r_act = rename_folder(&files, &opts(), "App.open", "boot")
            .expect("rename hearing action succeeds");
        let main_act = &r_act.files.iter().find(|f| f.path == "main.pr").expect("main").after;
        assert!(main_act.contains("once(boot)"), "{main_act}");
        assert!(main_act.contains("action boot"), "{main_act}");

        // 2. Rename router state `App.nav` -> `App.router_stack` updates `routes`, `stack(...)`, `push(...)`.
        let r_nav = rename_folder(&files, &opts(), "App.nav", "router_stack")
            .expect("rename router state succeeds");
        let main_nav = &r_nav.files.iter().find(|f| f.path == "main.pr").expect("main").after;
        assert!(main_nav.contains("routes router_stack"), "{main_nav}");
        assert!(main_nav.contains("for e in stack(router_stack) key=e.id"), "{main_nav}");
        assert!(main_nav.contains("router_stack = push(router_stack, path(\"home\"))"), "{main_nav}");

        // 3. Rename guarded local send `log_order` -> `audit_order` succeeds with zero false BehavioralDrift.
        let r_send = rename_folder(&files, &opts(), "log_order", "audit_order")
            .expect("rename local send succeeds");
        let test_send = &r_send
            .files
            .iter()
            .find(|f| f.path == "main.test.pr")
            .expect("test")
            .after;
        assert!(test_send.contains("expect sent audit_order order.amount=1"), "{test_send}");

        // 4. Rename aliased extern `ping` -> `submit_order` preserves `send_ping` in main.pr & main.test.pr!
        let r_ext = rename_folder(&files, &opts(), "ping", "submit_order")
            .expect("rename aliased extern succeeds");
        assert!(r_ext.preserved_alias_refs >= 2, "expected preserved alias refs in main.pr + main.test.pr");
        assert!(
            r_ext.files.iter().all(|f| f.path != "main.test.pr"),
            "aliased `send_ping answers` in main.test.pr must stay untouched"
        );

        // 5. Rename aliased event `started` -> `begun` preserves `on launch` AND `event launch` in main.test.pr!
        let r_ev = rename_folder(&files, &opts(), "started", "begun")
            .expect("rename aliased event succeeds");
        assert!(r_ev.preserved_alias_refs >= 2, "expected preserved alias refs for event");
        assert!(
            r_ev.files.iter().all(|f| f.path != "main.test.pr"),
            "aliased `event launch` in main.test.pr must stay untouched"
        );

        // 6. Rename nested shape field `Order.amount` -> `cents` updates `expect sent log_order order.cents=1`!
        let r_field = rename_folder(&files, &opts(), "Order.amount", "cents")
            .expect("rename nested shape field succeeds");
        let test_field = &r_field
            .files
            .iter()
            .find(|f| f.path == "main.test.pr")
            .expect("test")
            .after;
        assert!(test_field.contains("expect sent log_order order.cents=1"), "{test_field}");
        assert!(test_field.contains("send_ping answers cents=1"), "{test_field}");

        // 7. Rename `App.score` -> `points` inside a >256-byte hashed expression (`#h:...`) succeeds with zero drift!
        let r_long = rename_folder(&files, &opts(), "App.score", "points")
            .expect("rename inside long hashed expression must succeed without false drift");
        let main_long = &r_long.files.iter().find(|f| f.path == "main.pr").expect("main").after;
        assert!(main_long.contains("state points = 1"), "{main_long}");
        assert!(main_long.contains("points + 14 > 14"), "{main_long}");
    }

    #[test]
    fn refuses_dynamic_entry_name_reads_and_destination_collisions_on_route_rename() {
        let cases: &[(&str, &str)] = &[
            (
                "coalescing with empty fallback",
                "\
routes nav
  home \"/home\"
event client opened()
component App
  derive is_home = (top(nav)?.name ?? \"\") == \"home\"
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Page(ok=is_home)
component Page
  props
    ok: boolean
  view
    text `${ok ? \"yes\" : \"no\"}`
",
            ),
            (
                "coalescing with route-valued fallback",
                "\
routes nav
  home \"/home\"
event client opened()
component App
  derive is_home = (top(nav)?.name ?? \"home\") == \"home\"
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Page(ok=is_home)
component Page
  props
    ok: boolean
  view
    text `${ok ? \"yes\" : \"no\"}`
",
            ),
            (
                "expression match arm binding",
                "\
routes nav
  home \"/home\"
event client opened()
component App
  derive is_home = match (top(nav)?.name ?? some(\"\")) { case some(n) => n == \"home\", case none => false }
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Page(ok=is_home)
component Page
  props
    ok: boolean
  view
    text `${ok ? \"yes\" : \"no\"}`
",
            ),
            (
                "prop passed into rendered text template comparison",
                "\
routes nav
  home \"/home\"
event client opened()
component App
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Page(title=top(nav)?.name ?? \"\")
component Page
  props
    title: string
  view
    text `${title == \"home\" ? \"Welcome\" : \"Back\"}`
",
            ),
            (
                "prop compared against destination name `landing`",
                "\
routes nav
  home \"/home\"
event client opened()
component App
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Page(title=top(nav)?.name ?? \"\")
component Page
  props
    title: string
  view
    text `${title == \"landing\" ? \"Match\" : \"Other\"}`
",
            ),
            (
                "direct entry.name comparison against destination name `landing`",
                "\
routes nav
  home \"/home\"
event client opened()
component App
  derive is_landing = match top(nav) { case some(entry) => entry.name == \"landing\", case none => false }
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Page(ok=is_landing)
component Page
  props
    ok: boolean
  view
    text `${ok ? \"yes\" : \"no\"}`
",
            ),
        ];

        for (label, src) in cases {
            let files = vec![("main.pr".to_owned(), (*src).to_owned())];
            let err = rename_folder(&files, &opts(), "home", "landing")
                .expect_err(&format!("case `{label}` must be refused fail-closed"));
            assert!(
                matches!(err, RenameRefusal::BehavioralDrift { .. }),
                "case `{label}` expected BehavioralDrift, got {err:?}"
            );
        }
    }

    #[test]
    fn renames_event_with_independent_goal_literal_and_disambiguates_same_owner_route_vs_action() {
        let files = vec![(
            "main.pr".to_owned(),
            "\
goal \"opened\" within 7d

routes nav
  home \"/\"

event client opened()

component App
  on opened
    home

  action home
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Page

component Page
  view
    text \"Hi\"
"
            .to_owned(),
        )];

        // 1. Renaming `event client opened()` -> `started` succeeds and preserves independent `goal "opened"`.
        let r_ev = rename_folder(&files, &opts(), "opened", "started")
            .expect("event rename must not trip on independent goal literal");
        let after_ev = &r_ev.files.first().expect("main.pr").after;
        assert!(after_ev.contains("goal \"opened\" within 7d"), "{after_ev}");
        assert!(after_ev.contains("event client started()"), "{after_ev}");
        assert!(after_ev.contains("on started"), "{after_ev}");

        // 2. Route `home` and Action `home` share file + owner + `App.home`:
        //    bare `home` and `App.home` are ambiguous and suggest `route:App.home` / `action:App.home`!
        let amb = rename_folder(&files, &opts(), "home", "landing")
            .expect_err("route vs action collision must be ambiguous");
        let RenameRefusal::Ambiguous { candidates, .. } = amb else {
            panic!("expected Ambiguous, got {amb:?}");
        };
        let hints: Vec<&str> = candidates.iter().map(|c| c.qualified_name.as_str()).collect();
        assert!(hints.contains(&"route:App.home"), "expected route:App.home hint: {hints:?}");
        assert!(hints.contains(&"action:App.home"), "expected action:App.home hint: {hints:?}");

        // 3. Kind-qualified `route:App.home` renames ONLY the route.
        let r_route = rename_folder(&files, &opts(), "route:App.home", "landing")
            .expect("route:App.home must resolve uniquely");
        let after_route = &r_route.files.first().expect("main.pr").after;
        assert!(after_route.contains("  landing \"/\""), "{after_route}");
        assert!(after_route.contains("path(\"landing\")"), "{after_route}");
        assert!(after_route.contains("action home"), "action must stay `home`:\n{after_route}");

        // 4. Kind-qualified `action:App.home` renames ONLY the action.
        let r_act = rename_folder(&files, &opts(), "action:App.home", "go_home")
            .expect("action:App.home must resolve uniquely");
        let after_act = &r_act.files.first().expect("main.pr").after;
        assert!(after_act.contains("action go_home"), "{after_act}");
        assert!(after_act.contains("    go_home"), "{after_act}");
        assert!(after_act.contains("  home \"/\""), "route must stay `home`:\n{after_act}");
    }

    #[test]
    fn rename_tagged_enum_and_scoped_single_variant_preserves_other_enum() {
        let types_pr = "\
export enum Panel
  closed
  creating(draft: string)
  searching(query: string)

export enum Modal
  closed
  creating(title: string)
";
        let main_pr = "\
use Panel as Sheet from \"./types\"
use Modal from \"./types\"

routes nav
  home \"/\"

event client opened()

shape Out
  label: string

export operation describe(flag: boolean): Out
  let p: Sheet = flag ? Sheet.creating(\"Op\") : closed
  let label =
    match p
      case closed => \"none\"
      case creating(d) => d
      case searching(q) => q
  Out(label=label)

component App
  state panel: Sheet = Sheet.creating(\"Notes\")
  state modal: Modal = Modal.creating(\"Confirm\")
  state other_label = \"\"
  derive is_p = panel is creating
  derive is_p_qual = panel is Sheet.creating
  derive is_m = modal is creating
  derive inline_p = match panel { case creating(q), searching(q) => q, case closed => \"\" }
  derive block_p =
    match panel
      case closed => \"idle\"
      case creating(d) => d
      case searching(q) => q

  on opened
    start

  action start
    nav = push(nav, path(\"home\"))

  action pick_local
    let local_p = Sheet.creating(\"Draft\")
    if case creating(d) = local_p
      panel = Sheet.creating(d)

  action update
    match panel
      case closed
        panel = creating(\"Fresh\")
      case creating(d)
        panel = searching(d)
      case searching(q)
        panel = closed
    match modal
      case closed
        modal = Modal.creating(\"Again\")
      case creating(t)
        other_label = t

  view
    for e in stack(nav) key=e.id
      Screen(panel=panel, modal=modal, on_update=update)

component Screen
  props
    panel: Sheet
    modal: Modal
    on_update: action
  view
    column
      if case creating(d) = panel
        text d id=\"p_draft\"
      keep if case creating(_) = panel
        text \"retained\" id=\"p_kept\"
      match panel
        case closed => text \"Closed\" id=\"p_closed\"
        case creating(d) => text d id=\"p_open\"
        case searching(q) => text q id=\"p_search\"
      match modal
        case closed => text \"MClosed\" id=\"m_closed\"
        case creating(t) => text t id=\"m_open\"
      button id=\"go\" press=on_update
        text \"Go\"
";
        let test_pr = "\
test \"panel and modal creating\"
  event opened
  expect state panel is creating
  expect state panel is Sheet.creating
  expect state panel == creating(\"Notes\")
  expect state panel == Sheet.creating(\"Notes\")
  expect state modal is creating
  expect state modal == Modal.creating(\"Confirm\")
";
        let files = vec![
            ("types.pr".to_owned(), types_pr.to_owned()),
            ("main.pr".to_owned(), main_pr.to_owned()),
            ("main.test.pr".to_owned(), test_pr.to_owned()),
        ];

        // 1. Bare `creating` is ambiguous between `Panel.creating` and `Modal.creating`.
        let amb = rename_folder(&files, &opts(), "creating", "authoring")
            .expect_err("bare `creating` must be ambiguous across Panel and Modal");
        let RenameRefusal::Ambiguous { candidates, .. } = amb else {
            panic!("expected Ambiguous, got {amb:?}");
        };
        let hints: Vec<&str> = candidates.iter().map(|c| c.qualified_name.as_str()).collect();
        assert!(hints.contains(&"Panel.creating"), "{hints:?}");
        assert!(hints.contains(&"Modal.creating"), "{hints:?}");

        // 2. Scoped `Panel.creating` -> `authoring` updates every Panel.creating site
        //    (decl, bare & qualified constructors, `is`, all 5 match sites, `if case`,
        //    shared OR arm, stories) and leaves Modal.creating 100% untouched!
        let r = rename_folder(&files, &opts(), "Panel.creating", "authoring")
            .expect("scoped Panel.creating -> authoring must succeed with zero semantic drift");
        let after_types = &r.files.iter().find(|f| f.path == "types.pr").unwrap().after;
        let after_main = &r.files.iter().find(|f| f.path == "main.pr").unwrap().after;
        let after_test = &r.files.iter().find(|f| f.path == "main.test.pr").unwrap().after;

        assert!(after_types.contains("export enum Panel\n  closed\n  authoring(draft: string)"), "{after_types}");
        assert!(after_types.contains("export enum Modal\n  closed\n  creating(title: string)"), "Modal.creating must remain untouched:\n{after_types}");
        assert!(after_main.contains("Sheet.authoring(\"Op\")"), "{after_main}");
        assert!(after_main.contains("Sheet.authoring(\"Notes\")"), "{after_main}");
        assert!(after_main.contains("panel is authoring"), "{after_main}");
        assert!(after_main.contains("panel is Sheet.authoring"), "{after_main}");
        assert!(after_main.contains("case authoring(q), searching(q) => q"), "{after_main}");
        assert!(after_main.contains("if case authoring(d) = local_p"), "{after_main}");
        assert!(after_main.contains("keep if case authoring(_) = panel"), "{after_main}");
        assert!(after_main.contains("Modal.creating(\"Confirm\")"), "Modal constructor must stay creating:\n{after_main}");
        assert!(after_main.contains("modal is creating"), "Modal `is` must stay creating:\n{after_main}");
        assert!(after_main.contains("Modal.creating(\"Again\")"), "Modal action constructor must stay creating:\n{after_main}");
        assert!(after_test.contains("expect state panel is authoring"), "{after_test}");
        assert!(after_test.contains("expect state panel is Sheet.authoring"), "{after_test}");
        assert!(after_test.contains("expect state panel == authoring(\"Notes\")"), "{after_test}");
        assert!(after_test.contains("expect state panel == Sheet.authoring(\"Notes\")"), "{after_test}");
        assert!(after_test.contains("expect state modal is creating"), "{after_test}");
        assert!(after_test.contains("expect state modal == Modal.creating(\"Confirm\")"), "{after_test}");

        // 3. Renaming `Panel` -> `Drawer` updates decl + `use Panel as Sheet` while preserving alias `Sheet`.
        let r_enum = rename_folder(&files, &opts(), "Panel", "Drawer")
            .expect("renaming Panel -> Drawer must succeed");
        let after_types2 = &r_enum.files.iter().find(|f| f.path == "types.pr").unwrap().after;
        let after_main2 = &r_enum.files.iter().find(|f| f.path == "main.pr").unwrap().after;
        assert!(after_types2.contains("export enum Drawer"), "{after_types2}");
        assert!(after_main2.contains("use Drawer as Sheet from \"./types\""), "{after_main2}");
        assert!(after_main2.contains("Sheet.creating(\"Notes\")"), "alias Sheet must be preserved:\n{after_main2}");

        // 4. Refusals: collision with existing variant, reserved word, and lexical scope capture.
        assert!(matches!(
            rename_folder(&files, &opts(), "Panel.creating", "closed"),
            Err(RenameRefusal::Collision { .. })
        ));
        assert!(matches!(
            rename_folder(&files, &opts(), "Panel.creating", "none"),
            Err(RenameRefusal::InvalidIdentifier { .. })
        ));
        assert!(matches!(
            rename_folder(&files, &opts(), "Panel.creating", "some"),
            Err(RenameRefusal::InvalidIdentifier { .. })
        ));
        let capture_files = vec![(
            "main.pr".to_owned(),
            "\
enum Panel
  closed
  creating(draft: string)

component App
  state shadow = 1
  state panel: Panel = closed
  action go
    panel = creating(\"hi\")
"
            .to_owned(),
        )];
        let cap_err = rename_folder(&capture_files, &opts(), "Panel.creating", "shadow")
            .expect_err("renaming bare variant to an in-scope state name must fail closed");
        assert!(
            matches!(cap_err, RenameRefusal::ScopeCapture { .. } | RenameRefusal::RecompileFailed(_)),
            "expected scope capture or recompile refusal, got {cap_err:?}"
        );
    }
}
