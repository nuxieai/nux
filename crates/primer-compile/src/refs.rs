//! Compiler-backed symbol definitions, resolved references, and implicit
//! cross-shape spread dependencies powering `nux callers` and `nux rename`.
//!
//! Populated only when [`crate::CheckOptions::collect_refs`] is `true` so
//! ordinary compiles incur zero allocation overhead.

use crate::checked::{
    ComponentId, ExternId, FactId, FileId, FunctionId, ResourceId, SendId, ShapeId, TaggedEnumId,
    TokenId,
};
use crate::syntax::Span;

/// Stable compiler-resolved identity of one declared symbol in a
/// [`crate::checked::Checked`] program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SymbolId {
    Component(ComponentId),
    Action { component: ComponentId, index: usize },
    State { component: ComponentId, index: usize },
    Derive { component: ComponentId, index: usize },
    /// Root `resource name = source(...)` read.
    Resource { component: ComponentId, index: usize },
    /// Top-level `resource client|server name: Type` host resource.
    HostResource(ResourceId),
    Mutation { component: ComponentId, index: usize },
    Prop { component: ComponentId, index: usize },
    Shape(ShapeId),
    ShapeField { shape: ShapeId, index: usize },
    TaggedEnum(TaggedEnumId),
    EnumVariant { of: TaggedEnumId, index: usize },
    TypeAlias(usize),
    Function(FunctionId),
    Fact(FactId),
    Extern(ExternId),
    Send(SendId),
    Route { component: ComponentId, index: usize },
    Event(usize),
    Task { component: ComponentId, index: usize },
    Style(usize),
    ThemeToken(TokenId),
    Operation(usize),
}

/// High-level kind of a [`SymbolId`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SymbolKind {
    Component,
    Action,
    State,
    Derive,
    Resource,
    HostResource,
    Mutation,
    Prop,
    Shape,
    ShapeField,
    TaggedEnum,
    EnumVariant,
    TypeAlias,
    Function,
    Fact,
    Extern,
    Send,
    Route,
    Event,
    Task,
    Style,
    ThemeToken,
    Operation,
}

impl SymbolId {
    pub const fn kind(self) -> SymbolKind {
        match self {
            Self::Component(_) => SymbolKind::Component,
            Self::Action { .. } => SymbolKind::Action,
            Self::State { .. } => SymbolKind::State,
            Self::Derive { .. } => SymbolKind::Derive,
            Self::Resource { .. } => SymbolKind::Resource,
            Self::HostResource(_) => SymbolKind::HostResource,
            Self::Mutation { .. } => SymbolKind::Mutation,
            Self::Prop { .. } => SymbolKind::Prop,
            Self::Shape(_) => SymbolKind::Shape,
            Self::ShapeField { .. } => SymbolKind::ShapeField,
            Self::TaggedEnum(_) => SymbolKind::TaggedEnum,
            Self::EnumVariant { .. } => SymbolKind::EnumVariant,
            Self::TypeAlias(_) => SymbolKind::TypeAlias,
            Self::Function(_) => SymbolKind::Function,
            Self::Fact(_) => SymbolKind::Fact,
            Self::Extern(_) => SymbolKind::Extern,
            Self::Send(_) => SymbolKind::Send,
            Self::Route { .. } => SymbolKind::Route,
            Self::Event(_) => SymbolKind::Event,
            Self::Task { .. } => SymbolKind::Task,
            Self::Style(_) => SymbolKind::Style,
            Self::ThemeToken(_) => SymbolKind::ThemeToken,
            Self::Operation(_) => SymbolKind::Operation,
        }
    }
}

impl SymbolKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Component => "component",
            Self::Action => "action",
            Self::State => "state",
            Self::Derive => "derive",
            Self::Resource => "resource",
            Self::HostResource => "host_resource",
            Self::Mutation => "mutation",
            Self::Prop => "prop",
            Self::Shape => "shape",
            Self::ShapeField => "shape_field",
            Self::TaggedEnum => "enum",
            Self::EnumVariant => "variant",
            Self::TypeAlias => "type",
            Self::Function => "fn",
            Self::Fact => "derive",
            Self::Extern => "extern",
            Self::Send => "send",
            Self::Route => "route",
            Self::Event => "event",
            Self::Task => "task",
            Self::Style => "style",
            Self::ThemeToken => "theme_token",
            Self::Operation => "operation",
        }
    }

    /// Whether user-supplied kind qualifier `label` matches this symbol kind.
    pub fn matches_label(self, label: &str) -> bool {
        if self.as_str() == label {
            return true;
        }
        matches!(
            (self, label),
            (Self::Fact, "fact")
                | (Self::ShapeField, "field")
                | (Self::TaggedEnum, "tagged_enum")
                | (Self::EnumVariant, "case")
        )
    }
}

fn is_valid_kind_label(label: &str) -> bool {
    matches!(
        label,
        "component"
            | "action"
            | "state"
            | "derive"
            | "fact"
            | "resource"
            | "host_resource"
            | "mutation"
            | "prop"
            | "shape"
            | "shape_field"
            | "field"
            | "enum"
            | "tagged_enum"
            | "variant"
            | "case"
            | "type"
            | "fn"
            | "extern"
            | "send"
            | "route"
            | "event"
            | "task"
            | "style"
            | "theme_token"
            | "operation"
    )
}

/// Splits a leading `<kind>:` prefix (single `:`, never `::`) when `<kind>` is
/// a recognized [`SymbolKind`] label.
fn split_kind_prefix(input: &str) -> Option<(&str, &str)> {
    let bytes = input.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b':' {
            if bytes.get(i.saturating_add(1)) == Some(&b':') {
                return None;
            }
            let prefix = input.get(..i)?.trim();
            let rest = input.get(i.saturating_add(1)..)?;
            if is_valid_kind_label(prefix) {
                return Some((prefix, rest.trim()));
            }
            return None;
        }
    }
    None
}

/// One symbol definition recorded in [`SymbolIndex`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolDef {
    pub id: SymbolId,
    pub kind: SymbolKind,
    /// Unqualified identifier name as declared.
    pub name: String,
    /// Qualified lookup/display name (`Component.action`, `Shape.field`, or top-level `Name`).
    pub qualified_name: String,
    /// Owning component or shape name when this is a member symbol.
    pub owner: Option<String>,
    /// File declaring this symbol.
    pub file: FileId,
    /// Exact identifier span at the declaration site.
    pub name_span: Span,
    /// Whole declaration span (for display / context).
    pub decl_span: Span,
    /// True when declared in a shipped or external library (not editable by local rename).
    pub is_library: bool,
    /// True when declared in the type+value namespace (`shape`, `type`).
    pub in_type_namespace: bool,
    /// True when this is an answered `send` (subject to test step keyword rules).
    pub is_answered_send: bool,
}

/// Role of one resolved symbol reference in [`SymbolIndex`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RefKind {
    Call,
    Read,
    Write,
    Construct,
    Pattern,
    IsTest,
    TypeRef,
    PropArg,
    ShorthandProp,
    Import,
    AliasImport,
    StyleRef,
    RouteRef,
    EventRef,
    StoryRef,
    TakeRef,
}

impl RefKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Call => "call",
            Self::Read => "read",
            Self::Write => "write",
            Self::Construct => "construct",
            Self::Pattern => "pattern",
            Self::IsTest => "is_test",
            Self::TypeRef => "type",
            Self::PropArg => "prop_arg",
            Self::ShorthandProp => "shorthand_prop",
            Self::Import => "import",
            Self::AliasImport => "alias_import",
            Self::StyleRef => "style",
            Self::RouteRef => "route",
            Self::EventRef => "event",
            Self::StoryRef => "story",
            Self::TakeRef => "take",
        }
    }

    /// Coarse reference group reported by `nux callers`.
    pub const fn caller_group(self) -> &'static str {
        match self {
            Self::Call => "call",
            Self::Read => "read",
            Self::Write => "write",
            Self::Construct => "construct",
            Self::Pattern | Self::IsTest => "pattern",
            Self::TypeRef => "type",
            Self::PropArg | Self::ShorthandProp => "prop",
            Self::Import | Self::AliasImport => "import",
            Self::StyleRef => "style",
            Self::RouteRef => "route",
            Self::EventRef => "event",
            Self::StoryRef => "story",
            Self::TakeRef => "take",
        }
    }
}

/// One resolved reference to a [`SymbolId`] at an exact source span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolRef {
    pub file: FileId,
    pub span: Span,
    pub symbol: SymbolId,
    pub kind: RefKind,
    /// True when resolved via a file-local `use Foo as Bar` alias so callers
    /// still lists it while `nux rename Foo NewFoo` leaves `Bar` intact.
    pub via_alias: bool,
    /// For [`RefKind::ShorthandProp`], holds the prop/field name written in
    /// shorthand (`EggsPage(flock)` or `Profile(name)`).
    pub shorthand_target: Option<String>,
    /// True when `span` covers a quoted string token (such as `path("home")`).
    pub quoted: bool,
}

/// Implicit cross-shape `..base` spread dependency recorded for shape-field
/// rename safety checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImplicitSpreadCopy {
    pub file: FileId,
    pub spread_span: Span,
    pub dst_shape: ShapeId,
    pub src_shape: ShapeId,
    /// Field names implicitly copied from `src_shape` into `dst_shape`.
    pub copied_fields: Vec<String>,
    /// Field names explicitly overridden at this spread site.
    pub explicit_overrides: Vec<String>,
}

/// File-local `use Target as Local` alias binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileAlias {
    pub file: FileId,
    pub local_name: String,
    pub local_span: Span,
    pub target: SymbolId,
}

/// Outcome of resolving a user-supplied symbol selector (`Component.action`,
/// `Shape.field`, `Name`, or `file.pr::Name`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectorResolution<'a> {
    Exact(&'a SymbolDef),
    Ambiguous(Vec<&'a SymbolDef>),
    NotFound,
}

/// A direct comparison (`entry.name == "<lit>"`, `entry.name != "<lit>"`, or
/// `top(nav)?.name == some("<lit>")`) that consumes a specific `entry.name`
/// field read without letting the route-name string escape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectRouteCompare {
    pub file: FileId,
    pub field_span: Span,
    pub literal_span: Span,
    pub literal: String,
}

/// Complete compiler-backed symbol and reference index attached to
/// [`crate::checked::Checked`] when [`crate::CheckOptions::collect_refs`] is enabled.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SymbolIndex {
    pub defs: Vec<SymbolDef>,
    pub refs: Vec<SymbolRef>,
    pub implicit_spread_copies: Vec<ImplicitSpreadCopy>,
    pub file_aliases: Vec<FileAlias>,
    /// Every dynamic `entry.name` (`Field::Entry(EntryField::Name)`) read
    /// outside built-in `for e in stack(nav)` row dispatch.
    pub entry_name_reads: Vec<(FileId, Span)>,
    /// Subset of [`Self::entry_name_reads`] directly consumed by an equality/
    /// inequality comparison against a string literal.
    pub direct_route_compares: Vec<DirectRouteCompare>,
}

impl SymbolIndex {
    /// Looks up the definition for `id`.
    pub fn find_def(&self, id: SymbolId) -> Option<&SymbolDef> {
        self.defs.iter().find(|def| def.id == id)
    }

    /// Resolves a CLI selector such as `EggsPage.flock`, `Profile.name`,
    /// `EggsPage`, `buy`, `pages.pr::EggsPage`, `route:App.home`, or
    /// `style:main.pr::Card`.
    pub fn resolve_selector(
        &self,
        selector: &str,
        file_paths: &[String],
    ) -> SelectorResolution<'_> {
        let trimmed = selector.trim();
        if trimmed.is_empty() {
            return SelectorResolution::NotFound;
        }
        // Accept `[<kind>:][<file>::]<symbol>` and `[<file>::][<kind>:]<symbol>`.
        let (kind_filter, after_leading_kind) = match split_kind_prefix(trimmed) {
            Some((kind, rest)) => (Some(kind), rest),
            None => (None, trimmed),
        };
        let (file_filter, rest) = match after_leading_kind.split_once("::") {
            Some((file_part, tail)) => (Some(file_part.trim()), tail.trim()),
            None => (None, after_leading_kind),
        };
        let (kind_filter, sym_selector) = match (kind_filter, split_kind_prefix(rest)) {
            (None, Some((kind, tail))) => (Some(kind), tail),
            (existing, _) => (existing, rest),
        };
        if sym_selector.is_empty() {
            return SelectorResolution::NotFound;
        }
        let matches_file = |def: &SymbolDef| -> bool {
            let Some(wanted) = file_filter else {
                return true;
            };
            let wanted_stem = wanted.strip_suffix(".pr").unwrap_or(wanted);
            file_paths.get(def.file.0).is_some_and(|path| {
                let stem = path.strip_suffix(".pr").unwrap_or(path.as_str());
                path == wanted || stem == wanted_stem
            })
        };
        let matches_kind = |def: &SymbolDef| -> bool {
            kind_filter.is_none_or(|wanted| def.kind.matches_label(wanted))
        };

        // 1. Qualified selector (`Owner.member`) or file-scoped selector (`file.pr::Name`):
        //    check exact `qualified_name` matches first so `main.pr::count` can select
        //    top-level `count` cleanly while `App.count` selects `App`'s member.
        //    Bare unqualified selectors (`count`) skip straight to step 2 so top-level
        //    declarations and component/shape members with the same name are properly
        //    reported as ambiguous instead of silently preferring the top-level symbol.
        if sym_selector.contains('.') || file_filter.is_some() {
            let exact: Vec<&SymbolDef> = self
                .defs
                .iter()
                .filter(|def| {
                    matches_file(def) && matches_kind(def) && def.qualified_name == sym_selector
                })
                .collect();
            if exact.len() == 1
                && let Some(only) = exact.first()
            {
                return SelectorResolution::Exact(only);
            }
            if exact.len() > 1 {
                // Prefer non-library definitions when a local symbol shares a name with a library symbol.
                let local: Vec<&SymbolDef> =
                    exact.iter().copied().filter(|d| !d.is_library).collect();
                if local.len() == 1
                    && let Some(only) = local.first()
                {
                    return SelectorResolution::Exact(only);
                }
                return SelectorResolution::Ambiguous(if local.len() > 1 { local } else { exact });
            }

            if sym_selector.contains('.') {
                return SelectorResolution::NotFound;
            }
        }

        // 2. Unqualified match by bare `def.name` across both top-level and member declarations.
        let by_name: Vec<&SymbolDef> = self
            .defs
            .iter()
            .filter(|def| matches_file(def) && matches_kind(def) && def.name == sym_selector)
            .collect();
        if by_name.is_empty() {
            return SelectorResolution::NotFound;
        }
        if by_name.len() == 1
            && let Some(only) = by_name.first()
        {
            return SelectorResolution::Exact(only);
        }
        let local: Vec<&SymbolDef> = by_name.iter().copied().filter(|d| !d.is_library).collect();
        if local.len() == 1
            && let Some(only) = local.first()
        {
            return SelectorResolution::Exact(only);
        }
        SelectorResolution::Ambiguous(if local.len() > 1 { local } else { by_name })
    }

    /// Formats a canonical disambiguated selector for `candidate` and verifies
    /// via round-trip [`Self::resolve_selector`] against the entire symbol index
    /// that it uniquely resolves back to `candidate` (including kind-qualified
    /// forms like `action:App.home` or `style:main.pr::Card`).
    pub fn disambiguated_selector(
        &self,
        candidate: &SymbolDef,
        file_paths: &[String],
    ) -> String {
        let file = file_paths
            .get(candidate.file.0)
            .map_or("<unknown>", String::as_str);
        let kind = candidate.kind.as_str();
        let proposals = [
            if candidate.owner.is_some() {
                Some(candidate.qualified_name.clone())
            } else {
                None
            },
            Some(format!("{file}::{}", candidate.qualified_name)),
            if candidate.owner.is_some() {
                Some(format!("{kind}:{}", candidate.qualified_name))
            } else {
                None
            },
            Some(format!("{kind}:{file}::{}", candidate.qualified_name)),
        ];
        for proposal in proposals.into_iter().flatten() {
            if matches!(
                self.resolve_selector(&proposal, file_paths),
                SelectorResolution::Exact(found) if found.id == candidate.id
            ) {
                return proposal;
            }
        }
        format!("{kind}:{file}::{}", candidate.qualified_name)
    }

    /// Returns all references to `id` in deterministic `(file, span, kind)` order.
    pub fn refs_for(&self, id: SymbolId) -> Vec<&SymbolRef> {
        self.refs.iter().filter(|r| r.symbol == id).collect()
    }

    /// Finds any co-located `ShorthandProp` reference at `(file, span)` so
    /// renaming a caller binding expands `Comp(binding)` to `Comp(prop=new_name)`.
    pub fn shorthand_prop_at(&self, file: FileId, span: Span) -> Option<&SymbolRef> {
        self.refs
            .iter()
            .find(|r| r.file == file && r.span == span && r.kind == RefKind::ShorthandProp)
    }

    /// Deterministically sorts and deduplicates all tables.
    pub(crate) fn finalize(&mut self) {
        self.defs.sort_by(|a, b| {
            a.file
                .cmp(&b.file)
                .then_with(|| a.name_span.start.line.cmp(&b.name_span.start.line))
                .then_with(|| a.name_span.start.column.cmp(&b.name_span.start.column))
                .then_with(|| a.qualified_name.cmp(&b.qualified_name))
                .then_with(|| a.id.cmp(&b.id))
        });
        self.defs.dedup_by(|a, b| a.id == b.id);

        self.refs.sort_by(|a, b| {
            a.file
                .cmp(&b.file)
                .then_with(|| a.span.start.line.cmp(&b.span.start.line))
                .then_with(|| a.span.start.column.cmp(&b.span.start.column))
                .then_with(|| a.span.end.line.cmp(&b.span.end.line))
                .then_with(|| a.span.end.column.cmp(&b.span.end.column))
                .then_with(|| a.symbol.cmp(&b.symbol))
                .then_with(|| a.kind.cmp(&b.kind))
        });
        self.refs.dedup_by(|a, b| {
            a.file == b.file
                && a.span == b.span
                && a.symbol == b.symbol
                && a.kind == b.kind
                && a.via_alias == b.via_alias
                && a.quoted == b.quoted
        });

        self.file_aliases.sort_by(|a, b| {
            a.file
                .cmp(&b.file)
                .then_with(|| a.local_name.cmp(&b.local_name))
                .then_with(|| a.target.cmp(&b.target))
        });
        self.file_aliases.dedup_by(|a, b| {
            a.file == b.file && a.local_name == b.local_name && a.target == b.target
        });

        self.implicit_spread_copies.sort_by(|a, b| {
            a.file
                .cmp(&b.file)
                .then_with(|| a.spread_span.start.line.cmp(&b.spread_span.start.line))
                .then_with(|| a.spread_span.start.column.cmp(&b.spread_span.start.column))
                .then_with(|| a.dst_shape.cmp(&b.dst_shape))
                .then_with(|| a.src_shape.cmp(&b.src_shape))
        });

        self.entry_name_reads.sort_by(|(fa, sa), (fb, sb)| {
            fa.cmp(fb)
                .then_with(|| sa.start.line.cmp(&sb.start.line))
                .then_with(|| sa.start.column.cmp(&sb.start.column))
                .then_with(|| sa.end.line.cmp(&sb.end.line))
                .then_with(|| sa.end.column.cmp(&sb.end.column))
        });
        self.entry_name_reads.dedup();

        self.direct_route_compares.sort_by(|a, b| {
            a.file
                .cmp(&b.file)
                .then_with(|| a.field_span.start.line.cmp(&b.field_span.start.line))
                .then_with(|| a.field_span.start.column.cmp(&b.field_span.start.column))
                .then_with(|| a.literal_span.start.line.cmp(&b.literal_span.start.line))
                .then_with(|| a.literal_span.start.column.cmp(&b.literal_span.start.column))
        });
        self.direct_route_compares.dedup();
    }
}

/// Internal accumulator used by `Checker` when `CheckOptions::collect_refs` is true.
#[derive(Debug, Default)]
pub(crate) struct SymbolCollector {
    pub(crate) index: SymbolIndex,
}

impl SymbolCollector {
    pub(crate) fn record_entry_name_read(&mut self, file: usize, field_span: Span) {
        self.index.entry_name_reads.push((FileId(file), field_span));
    }

    pub(crate) fn record_direct_route_compare(
        &mut self,
        file: usize,
        field_span: Span,
        literal_span: Span,
        literal: String,
    ) {
        self.index.direct_route_compares.push(DirectRouteCompare {
            file: FileId(file),
            field_span,
            literal_span,
            literal,
        });
    }

    pub(crate) fn record_implicit_spread_copy(&mut self, copy: ImplicitSpreadCopy) {
        self.index.implicit_spread_copies.push(copy);
    }
    pub(crate) fn is_alias_in_file(&self, file: usize, written: &str, symbol: SymbolId) -> bool {
        let fid = FileId(file);
        self.index
            .file_aliases
            .iter()
            .any(|alias| alias.file == fid && alias.local_name == written && alias.target == symbol)
    }

    pub(crate) fn record_alias(
        &mut self,
        file: usize,
        local_name: String,
        local_span: Span,
        target: SymbolId,
    ) {
        self.index.file_aliases.push(FileAlias {
            file: FileId(file),
            local_name,
            local_span,
            target,
        });
    }

    pub(crate) fn record_ref(
        &mut self,
        file: usize,
        span: Span,
        symbol: SymbolId,
        kind: RefKind,
        via_alias: bool,
        shorthand_target: Option<String>,
        quoted: bool,
    ) {
        if span == Span::default() || span.start >= span.end {
            return;
        }
        self.index.refs.push(SymbolRef {
            file: FileId(file),
            span,
            symbol,
            kind,
            via_alias,
            shorthand_target,
            quoted,
        });
    }

    #[allow(dead_code)]
    pub(crate) fn record_implicit_spread(&mut self, copy: ImplicitSpreadCopy) {
        self.index.implicit_spread_copies.push(copy);
    }

    pub(crate) fn into_index(mut self) -> SymbolIndex {
        self.index.finalize();
        self.index
    }
}
