//! First-class static capability model for Primer `needs` clauses.
//!
//! Host externs (`resource`, `source`, `send`), library `tag`s, and
//! `export operation`s declare their capability footprint directly in Primer
//! syntax using brace-free `needs` clauses:
//!
//! ```primer
//! source diff(head: number): DraftChangeSummary  needs drafts.read
//! send openReview(): HostUiAck  needs drafts.review_ui, host_ui
//! send runOp(alias: string, operation: string, input_json: string, expected_head: number): ToolOpResult
//!   needs sibling.<alias>.<operation>, draft
//! ```
//!
//! Capabilities fall into two cleanly separated classes:
//! - [`CoreCapability`]: built-in execution/effect capabilities (`ui`,
//!   `device`, `cloud`, `host_ui`, `draft`) checked against the runtime context
//!   and used to derive `OperationMode` (`read` vs `stage_draft`). These never
//!   leak into domain manifest allowlists (`[capabilities].required`).
//! - [`CapabilityPattern`]: dotted domain capability identifiers or `<param>`
//!   templates (`drafts.read`, `experiments.stage`, `nux/app.camera`,
//!   `sibling.<alias>.<operation>`) resolved statically at call sites and
//!   checked against `[capabilities].required`.

use std::collections::BTreeSet;

use crate::syntax::{NeedsClause, Side, Span};

/// Maximum length in bytes of a canonical capability identifier.
pub const MAX_CAPABILITY_ID_BYTES: usize = 128;

/// Maximum length in bytes of one interpolated capability template segment.
pub const MAX_CAPABILITY_SEGMENT_BYTES: usize = 64;

/// Maximum number of distinct required capabilities a single compiled program
/// or `nux.toml` `[capabilities].required` list may carry (aligned with
/// `nux_bundle_verify::manifest::MAX_MANIFEST_CAPABILITIES`).
pub const MAX_REQUIRED_CAPABILITIES: usize = 256;

/// Maximum number of distinct library modules a single compiled program may
/// import (aligned with `nux_bundle_verify::manifest::MAX_MANIFEST_LIBRARIES`).
pub const MAX_IMPORTED_LIBRARIES: usize = 1024;

/// Built-in execution/effect capabilities recognized natively by Primer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CoreCapability {
    /// Active foreground view / navigation / haptic surface.
    Ui,
    /// Customer device-local state, store, and OS APIs.
    Device,
    /// Connected server / cloud execution (absent in standalone mode).
    Cloud,
    /// Trusted Workspace shell UI intent (forbidden in headless `export operation`).
    HostUi,
    /// Active mutable Draft scope (marks an `export operation` as `stage_draft`).
    Draft,
}

impl CoreCapability {
    /// Canonical spelling written in Primer `needs` clauses.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ui => "ui",
            Self::Device => "device",
            Self::Cloud => "cloud",
            Self::HostUi => "host_ui",
            Self::Draft => "draft",
        }
    }

    /// Parses a built-in core capability name.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "ui" => Some(Self::Ui),
            "device" => Some(Self::Device),
            "cloud" => Some(Self::Cloud),
            "host_ui" => Some(Self::HostUi),
            "draft" => Some(Self::Draft),
            _ => None,
        }
    }
}

/// One piece of a capability pattern (either literal text or a `<param>`
/// placeholder bound to a `string` parameter of the extern).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CapabilitySegment {
    Literal(String),
    Param(String),
}

/// One validated domain capability pattern declared in a `needs` clause.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityPattern {
    pub span: Span,
    /// Pattern as written (e.g. `"drafts.read"` or `"sibling.<alias>.<operation>"`).
    pub pattern: String,
    /// Parsed literal/placeholder segments.
    pub segments: Vec<CapabilitySegment>,
}

impl CapabilityPattern {
    /// Returns the static capability ID when the pattern has no `<param>` placeholders.
    pub fn static_id(&self) -> Option<&str> {
        match self.segments.as_slice() {
            [CapabilitySegment::Literal(id)] => Some(id.as_str()),
            _ => None,
        }
    }

    /// Whether the pattern contains at least one `<param>` placeholder.
    pub fn has_params(&self) -> bool {
        self.segments
            .iter()
            .any(|seg| matches!(seg, CapabilitySegment::Param(_)))
    }
}

/// Validated `needs` capabilities attached to a `resource`, `source`, `send`,
/// `tag`, or `export operation`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeclaredNeeds {
    /// Span of the entire `needs` clause.
    pub span: Span,
    /// Built-in core capabilities (`ui`, `device`, `cloud`, `host_ui`, `draft`),
    /// each paired with its source span.
    pub core: Vec<(Span, CoreCapability)>,
    /// Dotted domain capabilities or `<param>` templates.
    pub domain: Vec<CapabilityPattern>,
}

impl DeclaredNeeds {
    /// Whether this `needs` clause declares `cap`.
    pub fn has_core(&self, cap: CoreCapability) -> bool {
        self.core.iter().any(|(_, c)| *c == cap)
    }

    /// Span of core capability `cap` if declared.
    pub fn core_span(&self, cap: CoreCapability) -> Option<Span> {
        self.core.iter().find(|(_, c)| *c == cap).map(|(s, _)| *s)
    }

    /// Whether this declaration triggers a host shell UI intent (`needs host_ui`).
    pub fn is_host_ui(&self) -> bool {
        self.has_core(CoreCapability::HostUi)
    }

    /// Whether this declaration requires an active Draft scope (`needs draft`).
    pub fn requires_draft(&self) -> bool {
        self.has_core(CoreCapability::Draft)
    }

    /// Whether this declaration requires the cloud/server runtime (`needs cloud`).
    pub fn is_cloud(&self) -> bool {
        self.has_core(CoreCapability::Cloud)
    }

    /// First domain pattern using a `<param>` placeholder, if any.
    pub fn first_param_pattern(&self) -> Option<&CapabilityPattern> {
        self.domain.iter().find(|pat| pat.has_params())
    }

    /// First core capability forbidden inside a headless `export operation`
    /// (`host_ui`, `ui`, or `device`), with its source span.
    pub fn forbidden_operation_core(&self) -> Option<(Span, CoreCapability)> {
        [CoreCapability::HostUi, CoreCapability::Ui, CoreCapability::Device]
            .into_iter()
            .find_map(|cap| self.core_span(cap).map(|span| (span, cap)))
    }

    /// Returns canonical string names of all declared core and static domain
    /// capabilities in deterministic sorted, deduplicated order.
    pub fn canonical_names(&self) -> Vec<String> {
        let mut out = BTreeSet::new();
        for (_, cap) in &self.core {
            out.insert(cap.as_str().to_owned());
        }
        for pat in &self.domain {
            if let Some(id) = pat.static_id() {
                out.insert(id.to_owned());
            }
        }
        out.into_iter().collect()
    }

    /// Returns static domain capability IDs declared in this clause.
    pub fn static_domain_ids(&self) -> Vec<String> {
        self.domain
            .iter()
            .filter_map(|pat| pat.static_id().map(str::to_owned))
            .collect()
    }

    /// Returns the structured [`primer_plan::FunctionTarget`] when this `needs`
    /// clause declares a static `functions.<tool>.<fn>` capability.
    pub fn function_target(&self) -> Option<primer_plan::FunctionTarget> {
        self.domain
            .iter()
            .filter_map(|pat| pat.static_id())
            .find_map(primer_plan::FunctionTarget::parse_capability)
    }

    /// Computes inferred capabilities missing from this declared `needs` clause
    /// (`inferred \ declared`), in canonical order (domain caps sorted, then
    /// core caps).
    pub fn missing_against(&self, inferred_core: CoreNeeds, inferred_domain: &BTreeSet<String>) -> Vec<String> {
        let mut missing = Vec::new();
        for id in inferred_domain {
            if !self.domain.iter().any(|pat| pat.static_id() == Some(id.as_str())) {
                missing.push(id.clone());
            }
        }
        for cap in inferred_core.iter() {
            if !self.has_core(cap) {
                missing.push(cap.as_str().to_owned());
            }
        }
        missing
    }

    /// Validates that an explicit `client`/`server` side does not contradict
    /// core placement capabilities (`cloud` vs `ui`/`device`/`host_ui`).
    pub fn validate_side_consistency(&self, place: Side) -> Option<(Span, String)> {
        match place {
            Side::Client | Side::Web => {
                let span = self.core_span(CoreCapability::Cloud)?;
                Some((
                    span,
                    "`needs cloud` cannot be declared on a `client` declaration; drop `client` or use `server`"
                        .to_owned(),
                ))
            }
            Side::Server => {
                let (span, cap) = [
                    CoreCapability::Ui,
                    CoreCapability::Device,
                    CoreCapability::HostUi,
                ]
                .into_iter()
                .find_map(|cap| self.core_span(cap).map(|span| (span, cap)))?;
                Some((
                    span,
                    format!(
                        "`needs {}` cannot be declared on a `server` declaration",
                        cap.as_str()
                    ),
                ))
            }
        }
    }
}

/// Bitset of inferred or declared built-in core capabilities (`ui`, `device`,
/// `cloud`, `host_ui`, `draft`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CoreNeeds {
    pub ui: bool,
    pub device: bool,
    pub cloud: bool,
    pub host_ui: bool,
    pub draft: bool,
}

impl CoreNeeds {
    pub fn from_declared(needs: &DeclaredNeeds) -> Self {
        Self {
            ui: needs.has_core(CoreCapability::Ui),
            device: needs.has_core(CoreCapability::Device),
            cloud: needs.has_core(CoreCapability::Cloud),
            host_ui: needs.has_core(CoreCapability::HostUi),
            draft: needs.has_core(CoreCapability::Draft),
        }
    }

    pub fn merge(&mut self, other: Self) {
        self.ui |= other.ui;
        self.device |= other.device;
        self.cloud |= other.cloud;
        self.host_ui |= other.host_ui;
        self.draft |= other.draft;
    }

    pub fn needs_client(self) -> bool {
        self.ui || self.device || self.host_ui
    }

    pub fn iter(self) -> Vec<CoreCapability> {
        let mut out = Vec::new();
        if self.ui {
            out.push(CoreCapability::Ui);
        }
        if self.device {
            out.push(CoreCapability::Device);
        }
        if self.cloud {
            out.push(CoreCapability::Cloud);
        }
        if self.host_ui {
            out.push(CoreCapability::HostUi);
        }
        if self.draft {
            out.push(CoreCapability::Draft);
        }
        out
    }

    /// Returns canonical string names of all core capabilities in `self`
    /// unioned with static domain capability IDs, sorted and deduplicated.
    pub fn canonical_names(self, domain: &BTreeSet<String>) -> Vec<String> {
        let mut out = domain.clone();
        for cap in self.iter() {
            out.insert(cap.as_str().to_owned());
        }
        out.into_iter().collect()
    }
}

/// Whether a raw syntax `NeedsClause` lists the core `cloud` capability.
pub(crate) fn clause_has_cloud(clause: &NeedsClause) -> bool {
    clause
        .items
        .iter()
        .any(|item| item.pattern == CoreCapability::Cloud.as_str())
}

/// Formats a non-empty list of capability names as a `needs a, b` clause
/// (with an optional leading `"  "` when inserted onto a header line).
pub(crate) fn format_needs_list(prefix: &str, items: &[String]) -> String {
    format!("{prefix}{} {}", crate::words::NEEDS, items.join(", "))
}

/// Formats a list of backtick-quoted capability names for diagnostic messages.
pub(crate) fn format_quoted_caps(items: &[String]) -> String {
    items
        .iter()
        .map(|cap| format!("`{cap}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Validates a concrete domain capability identifier (e.g. `"nux/app.camera"`,
/// `"drafts.read"`, `"experiments.stage"`, `"sibling.offer_review.summarize"`).
///
/// Rules:
/// - Non-empty, at most [`MAX_CAPABILITY_ID_BYTES`] bytes.
/// - Starts with an ASCII lowercase letter (`a`–`z`).
/// - Contains only ASCII lowercase letters, digits, `_`, `-`, `.`, and `/`.
/// - Contains at least one `.` separating domain/namespace from capability action.
/// - Never ends with `.`, `/`, or `-`, and never contains `..`, `//`, `/.`, or `./`.
pub fn is_valid_capability_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    if bytes.len() > MAX_CAPABILITY_ID_BYTES || !first.is_ascii_lowercase() {
        return false;
    }
    let Some(&last) = bytes.last() else {
        return false;
    };
    if matches!(last, b'.' | b'/' | b'-') {
        return false;
    }
    let mut has_dot = false;
    let mut prev = 0u8;
    for &b in bytes {
        let ok = b.is_ascii_lowercase()
            || b.is_ascii_digit()
            || matches!(b, b'_' | b'-' | b'.' | b'/');
        if !ok {
            return false;
        }
        if b == b'.' {
            has_dot = true;
            if matches!(prev, b'.' | b'/') {
                return false;
            }
        }
        if b == b'/' && matches!(prev, b'/' | b'.') {
            return false;
        }
        prev = b;
    }
    has_dot
}

/// Validates one string-literal argument interpolated into a `<param>` slot of
/// a parameterized capability template (e.g. `alias` or `operation` in
/// `sibling.<alias>.<operation>`).
///
/// Rules: 1–64 bytes, ASCII lowercase letter/digit/underscore/hyphen, starting
/// with an ASCII lowercase letter or digit (forbidding `.` and `/` injection).
pub fn is_valid_capability_segment(segment: &str) -> bool {
    let bytes = segment.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    if bytes.len() > MAX_CAPABILITY_SEGMENT_BYTES {
        return false;
    }
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    bytes
        .iter()
        .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

fn is_valid_param_placeholder(name: &str) -> bool {
    let bytes = name.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    bytes
        .iter()
        .all(|&b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Parses a domain capability pattern (static ID or template containing
/// `<param>` placeholders) into ordered [`CapabilitySegment`]s.
pub fn parse_capability_pattern(pattern: &str) -> Result<Vec<CapabilitySegment>, String> {
    if pattern.is_empty() || pattern.len() > MAX_CAPABILITY_ID_BYTES {
        return Err(format!(
            "capability pattern `{pattern}` must be 1..={MAX_CAPABILITY_ID_BYTES} bytes"
        ));
    }
    if !pattern.contains('<') && !pattern.contains('>') {
        if !is_valid_capability_id(pattern) {
            return Err(format!(
                "invalid capability identifier `{pattern}` (expected a core capability like `ui`, `device`, `cloud`, `host_ui`, `draft`, or a lowercase dotted id like `drafts.read`)"
            ));
        }
        return Ok(vec![CapabilitySegment::Literal(pattern.to_owned())]);
    }

    let mut segments = Vec::new();
    let mut sample = String::with_capacity(pattern.len());
    let mut rest = pattern;
    while !rest.is_empty() {
        match rest.find('<') {
            Some(open_idx) => {
                let prefix = rest.get(..open_idx).unwrap_or("");
                if prefix.contains('>') {
                    return Err(format!(
                        "unmatched `>` in capability pattern `{pattern}`"
                    ));
                }
                if !prefix.is_empty() {
                    segments.push(CapabilitySegment::Literal(prefix.to_owned()));
                    sample.push_str(prefix);
                }
                let after_open = rest.get(open_idx.saturating_add(1)..).unwrap_or("");
                let Some(close_idx) = after_open.find('>') else {
                    return Err(format!(
                        "unclosed `<` placeholder in capability pattern `{pattern}`"
                    ));
                };
                let param = after_open.get(..close_idx).unwrap_or("");
                if !is_valid_param_placeholder(param) {
                    return Err(format!(
                        "invalid parameter placeholder `<{param}>` in capability pattern `{pattern}`"
                    ));
                }
                segments.push(CapabilitySegment::Param(param.to_owned()));
                sample.push('a');
                rest = after_open.get(close_idx.saturating_add(1)..).unwrap_or("");
            }
            None => {
                if rest.contains('>') {
                    return Err(format!(
                        "unmatched `>` in capability pattern `{pattern}`"
                    ));
                }
                segments.push(CapabilitySegment::Literal(rest.to_owned()));
                sample.push_str(rest);
                break;
            }
        }
    }
    if !is_valid_capability_id(&sample) {
        return Err(format!(
            "invalid capability template `{pattern}` (expected lowercase dotted pattern like `sibling.<alias>.<operation>`)"
        ));
    }
    Ok(segments)
}

/// Validates a parsed AST [`NeedsClause`] into structured [`DeclaredNeeds`].
pub fn parse_needs_clause(clause: &NeedsClause) -> Result<Option<DeclaredNeeds>, (Span, String)> {
    let Some(clause_span) = clause.span else {
        return Ok(None);
    };
    if clause.items.is_empty() {
        return Err((
            clause_span,
            "`needs` requires at least one capability (for example `needs drafts.read` or `needs experiments.stage, draft`)"
                .to_owned(),
        ));
    }

    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut core = Vec::new();
    let mut domain = Vec::new();

    for item in &clause.items {
        if !seen.insert(item.pattern.as_str()) {
            return Err((
                item.span,
                format!("duplicate capability `{}` in `needs` clause", item.pattern),
            ));
        }
        if let Some(built_in) = CoreCapability::parse(&item.pattern) {
            core.push((item.span, built_in));
        } else {
            let segments =
                parse_capability_pattern(&item.pattern).map_err(|msg| (item.span, msg))?;
            domain.push(CapabilityPattern {
                span: item.span,
                pattern: item.pattern.clone(),
                segments,
            });
        }
    }

    Ok(Some(DeclaredNeeds { span: clause_span, core, domain }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::{Need, Pos};

    fn sp() -> Span {
        Span::new(Pos::new(1, 1), Pos::new(1, 10))
    }

    fn clause(items: &[&str]) -> NeedsClause {
        NeedsClause {
            span: Some(sp()),
            items: items
                .iter()
                .map(|p| Need { span: sp(), pattern: (*p).to_owned() })
                .collect(),
        }
    }

    #[test]
    fn validates_capability_ids_and_segments() {
        assert!(is_valid_capability_id("drafts.read"));
        assert!(is_valid_capability_id("nux/app.camera"));
        assert!(is_valid_capability_id("nux/app.photos_add_only"));
        assert!(is_valid_capability_id("sibling.offer-review.find_friday"));
        assert!(!is_valid_capability_id(""));
        assert!(!is_valid_capability_id("nodot"));
        assert!(!is_valid_capability_id("Upper.read"));
        assert!(!is_valid_capability_id("drafts..read"));
        assert!(!is_valid_capability_id("drafts.read."));
        assert!(!is_valid_capability_id("nux//app.camera"));

        assert!(is_valid_capability_segment("offer_review"));
        assert!(is_valid_capability_segment("offer-review"));
        assert!(!is_valid_capability_segment(""));
        assert!(!is_valid_capability_segment("a.b"));
        assert!(!is_valid_capability_segment("a/b"));
        assert!(!is_valid_capability_segment("Upper"));
    }

    #[test]
    fn parses_core_domain_and_template_needs() {
        let parsed = parse_needs_clause(&clause(&[
            "sibling.<alias>.<operation>",
            "draft",
        ]))
        .ok()
        .flatten();
        assert!(parsed.is_some());
        if let Some(needs) = parsed {
            assert!(needs.requires_draft());
            assert!(!needs.is_host_ui());
            assert_eq!(needs.domain.len(), 1);
            if let Some(pat) = needs.domain.first() {
                assert!(pat.has_params());
                assert_eq!(
                    pat.segments,
                    vec![
                        CapabilitySegment::Literal("sibling.".to_owned()),
                        CapabilitySegment::Param("alias".to_owned()),
                        CapabilitySegment::Literal(".".to_owned()),
                        CapabilitySegment::Param("operation".to_owned()),
                    ]
                );
            }
        }
    }

    #[test]
    fn rejects_malformed_and_duplicate_needs() {
        assert!(parse_needs_clause(&clause(&["Bad.Id"])).is_err());
        assert!(parse_needs_clause(&clause(&["bogus"])).is_err());
        assert!(parse_needs_clause(&clause(&["drafts.read", "drafts.read"])).is_err());
        assert!(parse_needs_clause(&clause(&["draft", "draft"])).is_err());
    }
}
