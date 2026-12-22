//! Metadata-driven static capability annotations for Primer library declarations.
//!
//! Any library `.pr` file (built-in or host-supplied external package) may
//! annotate a `resource`, `source`, or `send` declaration with a leading doc
//! comment of the form:
//!
//! ```primer
//! // @capability drafts.read effect=read draft_required=false
//! source client diff(head: number): DraftChangeSummary
//!
//! // @capability sibling.<alias>.<operation> effect=stage_draft draft_required=true
//! send client runOp(alias: string, operation: string, input_json: string, expected_head: number): ToolOpResult
//! ```
//!
//! The compiler parses and validates these annotations statically, resolves
//! `<param>` placeholders from string-literal call arguments, derives the
//! deduplicated sorted capability inventory for the compiled program, and
//! enforces `used_capabilities ⊆ [capabilities].required` whenever declared
//! capabilities or a fail-closed [`crate::CatalogSpec`] require it.

use crate::syntax::{Comment, Span};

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

/// Effect class declared by a library extern's `@capability` metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CapabilityEffect {
    /// Side-effect-free read of host state.
    Read,
    /// Stages a mutation inside an active Draft without directly mutating Live.
    StageDraft,
    /// Triggers a trusted host UI action (such as opening review or preview).
    HostUi,
}

impl CapabilityEffect {
    /// Canonical string spelling used in `@capability` annotations and manifests.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::StageDraft => "stage_draft",
            Self::HostUi => "host_ui",
        }
    }

    /// Parses a canonical effect string (`read`, `stage_draft`, or `host_ui`).
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "read" => Some(Self::Read),
            "stage_draft" => Some(Self::StageDraft),
            "host_ui" => Some(Self::HostUi),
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

/// Parsed `@capability` metadata attached to a library `resource`, `source`, or `send`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityAnnotation {
    /// Span of the `@capability` comment line in the library source file.
    pub span: Span,
    /// Pattern as written (e.g. `"drafts.read"` or `"sibling.<alias>.<operation>"`).
    pub pattern: String,
    /// Parsed literal/placeholder segments.
    pub segments: Vec<CapabilitySegment>,
    /// Optional declared effect class (`effect=read|stage_draft|host_ui`).
    pub effect: Option<CapabilityEffect>,
    /// Optional draft requirement flag (`draft_required=true|false`).
    pub draft_required: Option<bool>,
}

impl CapabilityAnnotation {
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

/// Validates a concrete capability identifier (e.g. `"nux/app.camera"`,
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
        let ok = b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'.' | b'/');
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
/// with an ASCII lowercase letter or digit (matching `WORKSPACE_TOOL_IDENTIFIER_REGEX`
/// and kebab-case handles while forbidding `.` and `/` injection).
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

/// Parses a capability pattern (static ID or template containing `<param>`
/// placeholders) into ordered [`CapabilitySegment`]s.
pub fn parse_capability_pattern(pattern: &str) -> Result<Vec<CapabilitySegment>, String> {
    if pattern.is_empty() || pattern.len() > MAX_CAPABILITY_ID_BYTES {
        return Err(format!(
            "capability pattern `{pattern}` must be 1..={MAX_CAPABILITY_ID_BYTES} bytes"
        ));
    }
    if !pattern.contains('<') && !pattern.contains('>') {
        if !is_valid_capability_id(pattern) {
            return Err(format!(
                "invalid capability identifier `{pattern}` (expected lowercase dotted id like `drafts.read` or `nux/app.camera`)"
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

/// Parses `@capability` metadata comments attached to a library declaration.
///
/// Non-`@capability` comments are ignored. Returns `Err((span, message))` if
/// more than one `@capability` comment is attached to the same declaration or
/// if the annotation syntax is malformed.
pub fn parse_capability_annotations(
    comments: &[Comment],
) -> Result<Option<CapabilityAnnotation>, (Span, String)> {
    let mut found: Option<CapabilityAnnotation> = None;
    for comment in comments {
        let trimmed = comment.text.trim();
        let Some(after_tag) = trimmed.strip_prefix("@capability") else {
            continue;
        };
        if !after_tag.is_empty() && !after_tag.starts_with(char::is_whitespace) {
            continue;
        }
        if found.is_some() {
            return Err((
                comment.span,
                "a declaration may carry at most one `@capability` annotation".to_owned(),
            ));
        }
        let body = after_tag.trim();
        let mut tokens = body.split_whitespace();
        let Some(pattern) = tokens.next() else {
            return Err((
                comment.span,
                "`@capability` requires a capability identifier or template (for example `// @capability drafts.read effect=read`)".to_owned(),
            ));
        };
        let segments = parse_capability_pattern(pattern).map_err(|msg| (comment.span, msg))?;
        let mut effect: Option<CapabilityEffect> = None;
        let mut draft_required: Option<bool> = None;
        for token in tokens {
            let Some((key, val)) = token.split_once('=') else {
                return Err((
                    comment.span,
                    format!(
                        "unexpected token `{token}` in `@capability` annotation (expected `effect=...` or `draft_required=...`)"
                    ),
                ));
            };
            match key {
                "effect" => {
                    if effect.is_some() {
                        return Err((
                            comment.span,
                            "duplicate `effect=` key in `@capability` annotation".to_owned(),
                        ));
                    }
                    let Some(parsed) = CapabilityEffect::parse(val) else {
                        return Err((
                            comment.span,
                            format!(
                                "invalid `@capability` effect `{val}` (expected `read`, `stage_draft`, or `host_ui`)"
                            ),
                        ));
                    };
                    effect = Some(parsed);
                }
                "draft_required" => {
                    if draft_required.is_some() {
                        return Err((
                            comment.span,
                            "duplicate `draft_required=` key in `@capability` annotation".to_owned(),
                        ));
                    }
                    let parsed = match val {
                        "true" => true,
                        "false" => false,
                        _ => {
                            return Err((
                                comment.span,
                                format!(
                                    "invalid `@capability` draft_required value `{val}` (expected `true` or `false`)"
                                ),
                            ));
                        }
                    };
                    draft_required = Some(parsed);
                }
                other => {
                    return Err((
                        comment.span,
                        format!(
                            "unknown `@capability` metadata key `{other}` (expected `effect` or `draft_required`)"
                        ),
                    ));
                }
            }
        }
        found = Some(CapabilityAnnotation {
            span: comment.span,
            pattern: pattern.to_owned(),
            segments,
            effect,
            draft_required,
        });
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::Pos;

    fn comment(text: &str) -> Comment {
        Comment {
            span: Span::new(Pos::new(1, 1), Pos::new(1, 10)),
            text: text.to_owned(),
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
    fn parses_static_and_template_annotations() {
        let static_ann = parse_capability_annotations(&[
            comment(" Leading description"),
            comment(" @capability drafts.read effect=read draft_required=false"),
        ])
        .ok()
        .flatten();
        assert!(static_ann.is_some());
        if let Some(ann) = static_ann {
            assert_eq!(ann.static_id(), Some("drafts.read"));
            assert_eq!(ann.effect, Some(CapabilityEffect::Read));
            assert_eq!(ann.draft_required, Some(false));
        }

        let tpl_ann = parse_capability_annotations(&[comment(
            " @capability sibling.<alias>.<operation> effect=stage_draft draft_required=true",
        )])
        .ok()
        .flatten();
        assert!(tpl_ann.is_some());
        if let Some(ann) = tpl_ann {
            assert!(ann.has_params());
            assert_eq!(
                ann.segments,
                vec![
                    CapabilitySegment::Literal("sibling.".to_owned()),
                    CapabilitySegment::Param("alias".to_owned()),
                    CapabilitySegment::Literal(".".to_owned()),
                    CapabilitySegment::Param("operation".to_owned()),
                ]
            );
            assert_eq!(ann.effect, Some(CapabilityEffect::StageDraft));
            assert_eq!(ann.draft_required, Some(true));
        }
    }

    #[test]
    fn rejects_malformed_and_duplicate_annotations() {
        assert!(parse_capability_annotations(&[comment(" @capability")]).is_err());
        assert!(parse_capability_annotations(&[comment(" @capability Bad.Id")]).is_err());
        assert!(parse_capability_annotations(&[comment(" @capability drafts.read effect=bogus")]).is_err());
        assert!(parse_capability_annotations(&[comment(" @capability drafts.read unknown=1")]).is_err());
        assert!(parse_capability_annotations(&[
            comment(" @capability drafts.read"),
            comment(" @capability drafts.write"),
        ]).is_err());
    }
}
