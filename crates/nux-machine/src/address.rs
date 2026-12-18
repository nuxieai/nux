//! An opened link's address, matched against the router's table, and the
//! query values an entry keeps from it.
//!
//! An address is what the host has of the link: a path, then an optional
//! `?query`, then an optional `#fragment`, with no scheme or domain and not
//! percent-decoded. [`matched`] reads only the plan's tables:
//!
//! - Only the path is matched. One leading `/` is dropped, and one trailing
//!   `/` is ignored, so `/plans/` is `/plans`; `/` is the empty path. The
//!   rest is split at each `/` into segments, and a route's path pattern is
//!   split the same way.
//! - The segments are compared one by one, and a row matches when it has
//!   as many as the address. A pattern segment that starts with `:` is a
//!   parameter: it takes exactly one segment, which is not empty and is
//!   percent-decoded. Any other pattern segment is fixed, compared with the
//!   address's segment once that is percent-decoded. A row whose pattern
//!   names a different number of parameters than its row lists matches
//!   nothing.
//! - Rows are tried in table order, and the first that matches wins.
//! - With no match, the table's `notfound` row, if it has one.
//! - None when there is no match and no `notfound` row, when the address is
//!   longer than a text value may be, when a segment does not decode to
//!   text (a `%` not followed by two hex digits, or bytes that are not
//!   UTF-8), or when the location would not fit a value.
//!
//! The location carries the query as handed: without its `?`, any
//! `#fragment` cut off, not decoded. [`query_value`] reads one value from
//! it by name.
//!
//! **The work.** Matching is counted by the bytes it reads: the address
//! once, then for each row tried, one and the whole of its pattern (which
//! is split before anything is compared), then the bytes of each address
//! segment it compares, until the row stops matching. Past
//! [`MATCH_WORK`] the address matches nothing. Both calls that ask
//! whether an address is taken, and the step that takes it, count the same
//! work from the same plan, so they always give the same answer.

use primer_plan::limits::MAX_STEPS;
use primer_plan::{Measure, Plan, RowId, StackRouteId, Tables, Value};

use crate::event::{Event, EventKind, Moment, Side};
use crate::record::Record;
use crate::router;
use crate::step::{StepResult, step};
use crate::view::View;

/// The most work one match may take: half the step's budget, so the step
/// that charges it always has room left to run the action.
pub(crate) const MATCH_WORK: u32 = MAX_STEPS / 2;

/// The location `address` names in the plan's router, as [`matched`] says,
/// and the work matching it took. None for a plan with no router.
pub(crate) fn matched_counted(t: &Tables, address: &str) -> Option<(Value, u32)> {
    let router = t.router?;
    if !Measure::text(address.len()).admitted() {
        return None;
    }
    let (path, query) = split(address);
    let mut work = Work(u32::try_from(address.len()).ok()?);
    // The address's segments, decoded once.
    let segments: Vec<String> = segments(path).map(decode_text).collect::<Option<_>>()?;
    let mut found: Option<(StackRouteId, Vec<Value>)> = None;
    for (at, row) in t.stack_routes.iter().enumerate() {
        work.spend(1)?;
        let Some(pattern) = t.string(row.path) else { continue };
        if let Some(params) = match_row(pattern, &segments, row.params.len as usize, &mut work)? {
            found = Some((StackRouteId(u32::try_from(at).ok()?), params));
            break;
        }
    }
    let (route, params) = match found {
        Some(found) => found,
        None => (router.notfound?, Vec::new()),
    };
    let location = router::location(route, params, query.to_owned());
    location.measure().filter(|measure| measure.admitted())?;
    Some((location, work.0))
}

/// The location `address` names in the plan's router: the first row whose
/// path matches it, or the `notfound` row when none does, carrying the
/// address's query. None when nothing matches and the table has no
/// `notfound` row, and for an address that cannot be matched (the module
/// note says which). Reads only the plan.
pub fn matched(t: &Tables, address: &str) -> Option<Value> {
    matched_counted(t, address).map(|(location, _)| location)
}

/// Whether `address` can be read at all: it is no longer than a text value
/// may be, and each segment of its path decodes to text. An address that
/// cannot is matched by nothing, the `notfound` row included ([`matched`]);
/// this says so apart from an address that is read and matches no row.
pub fn readable(address: &str) -> bool {
    Measure::text(address.len()).admitted() && segments(split(address).0).all(|segment| decode_text(segment).is_some())
}

/// Whether `address` is taken: it gives a location ([`matched`]) and the
/// root hears `navigate` (the router's `navigate` row). It depends on the
/// plan alone; what the author's code then does is not judged.
pub fn takes(t: &Tables, address: &str) -> bool {
    t.router.is_some_and(|router| router.navigate.is_some()) && matched(t, address).is_some()
}

/// The address input: `address` opened at `now`, on a client, for
/// `record`. Not taken when the record has not started or has ended, or
/// when [`takes`] says no: then nothing changes, the record and the view
/// come back as they were, and there are no effects. Taken, the `navigate`
/// event is delivered as one step ([`EventKind::Navigate`]), and what the
/// author's code then does is not judged: a step that changes nothing,
/// such as one whose `on navigate` line is spent, is still taken. The
/// step's result, and whether the address was taken.
pub fn navigate(plan: &Plan, record: Record, view: View, now: Moment, address: &str) -> (StepResult, bool) {
    let open = record.entry.is_some() && record.ended.is_none();
    if !open || !takes(plan.tables(), address) {
        let result = StepResult {
            record,
            view,
            effects: Vec::new(),
        };
        return (result, false);
    }
    let event = Event {
        now,
        side: Side::Client,
        plan: plan.name(),
        generation: record.generation,
        kind: EventKind::Navigate {
            address: address.to_owned(),
        },
    };
    (step(plan, record, view, event), true)
}

/// The work counted, and whether it is inside [`MATCH_WORK`].
struct Work(u32);

impl Work {
    fn spend(&mut self, n: usize) -> Option<()> {
        self.0 = self.0.saturating_add(u32::try_from(n).unwrap_or(u32::MAX));
        (self.0 <= MATCH_WORK).then_some(())
    }
}

/// The path and the query of an address: the path ends at the first `?` or
/// `#`; the query runs from after a `?` that comes first to the first `#`.
fn split(address: &str) -> (&str, &str) {
    let path_end = address.find(['?', '#']).unwrap_or(address.len());
    let (path, rest) = address.split_at(path_end);
    let query = match rest.strip_prefix('?') {
        Some(rest) => rest.split('#').next().unwrap_or(""),
        None => "",
    };
    (path, query)
}

/// A path's segments: one leading `/` dropped, one trailing `/` ignored,
/// the rest split at each `/`. The empty path and `/` have none.
fn segments(path: &str) -> impl Iterator<Item = &str> {
    let path = path.strip_prefix('/').unwrap_or(path);
    let path = path.strip_suffix('/').unwrap_or(path);
    path.split('/').filter(move |_| !path.is_empty())
}

/// Whether the pattern matches the decoded segments, and the parameter
/// values it takes in the order the pattern writes them. `Some(None)` for
/// no match; `None` when the work runs out. The pattern's bytes are
/// charged before it is split, so a row that is turned away by its number
/// of segments is paid for too.
fn match_row(pattern: &str, address: &[String], params: usize, work: &mut Work) -> Option<Option<Vec<Value>>> {
    work.spend(pattern.len())?;
    let pattern: Vec<&str> = segments(pattern).collect();
    if pattern.iter().filter(|segment| segment.starts_with(':')).count() != params || pattern.len() != address.len() {
        return Some(None);
    }
    let mut values = Vec::new();
    for (wanted, given) in pattern.iter().zip(address) {
        work.spend(given.len())?;
        if wanted.starts_with(':') {
            if given.is_empty() {
                return Some(None);
            }
            values.push(Value::Text(given.clone()));
        } else if *wanted != given.as_str() {
            return Some(None);
        }
    }
    Some(Some(values))
}

/// A path segment percent-decoded, or None when it does not decode to text:
/// a `%` not followed by two hex digits, or bytes that are not UTF-8. A `+`
/// is itself in a path.
fn decode_text(segment: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(segment.len());
    let mut rest = segment.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        if byte == b'%' {
            let (high, low) = match after {
                [high, low, ..] => (hex(*high)?, hex(*low)?),
                _ => return None,
            };
            bytes.push(high.wrapping_mul(16).wrapping_add(low));
            rest = after.get(2..).unwrap_or(&[]);
        } else {
            bytes.push(byte);
            rest = after;
        }
    }
    String::from_utf8(bytes).ok()
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte.wrapping_sub(b'0')),
        b'a'..=b'f' => Some(byte.wrapping_sub(b'a').wrapping_add(10)),
        b'A'..=b'F' => Some(byte.wrapping_sub(b'A').wrapping_add(10)),
        _ => None,
    }
}

/// A query part percent-decoded with `+` read as a space: a `%` not
/// followed by two hex digits stays as it is, and bytes that are not UTF-8
/// become replacement characters.
fn decode_query(part: &str) -> String {
    let mut bytes = Vec::with_capacity(part.len());
    let mut rest = part.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        match (byte, after) {
            (b'%', [high, low, ..]) if hex(*high).is_some() && hex(*low).is_some() => {
                let value = hex(*high).unwrap_or(0).wrapping_mul(16).wrapping_add(hex(*low).unwrap_or(0));
                bytes.push(value);
                rest = after.get(2..).unwrap_or(&[]);
            }
            (b'+', _) => {
                bytes.push(b' ');
                rest = after;
            }
            _ => {
                bytes.push(byte);
                rest = after;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// `query(entry, name)` over an entry's query: the first value of that
/// name, decoded ([`decode_query`]), or empty text when the name is absent
/// or the query is empty. The query is split at each `&`; a part with no
/// `=` is a name with an empty value; names are decoded the same way before
/// they are compared, and an empty part is skipped.
pub(crate) fn query_value(query: &str, name: &str) -> String {
    query
        .split('&')
        .filter(|part| !part.is_empty())
        .find_map(|part| {
            let (key, value) = part.split_once('=').unwrap_or((part, ""));
            (decode_query(key) == name).then(|| decode_query(value))
        })
        .unwrap_or_default()
}

/// Formats a router stack entry's declared path pattern, parameter values, and
/// optional raw query back into a canonical relative URL address matching
/// [`matched`] (e.g. `"/plans/pro?promo=save"`). Returns `None` if the route
/// row or path pattern is missing or a parameter is not text.
pub(crate) fn format_entry_address(t: &Tables, route: StackRouteId, params: &[Value], query: &str) -> Option<String> {
    let row = t.stack_routes.get(route.index())?;
    let pattern = t.string(row.path)?;
    let mut param_iter = params.iter();
    let mut formatted = String::new();
    let mut segment_count: usize = 0;
    for segment in segments(pattern) {
        formatted.push('/');
        segment_count = segment_count.saturating_add(1);
        if segment.starts_with(':') {
            let Value::Text(value) = param_iter.next()? else {
                return None;
            };
            encode_segment(value, &mut formatted);
        } else {
            formatted.push_str(segment);
        }
    }
    if segment_count == 0 {
        formatted.push('/');
    }
    if !query.is_empty() {
        formatted.push('?');
        formatted.push_str(query);
    }
    Some(formatted)
}

fn encode_segment(segment: &str, out: &mut String) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for &byte in segment.as_bytes() {
        if matches!(byte, b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            let high = usize::from(byte >> 4);
            let low = usize::from(byte & 0x0f);
            if let (Some(&hi), Some(&lo)) = (HEX.get(high), HEX.get(low)) {
                out.push(char::from(hi));
                out.push(char::from(lo));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::{MATCH_WORK, Work, decode_query, decode_text, match_row, query_value, segments, split};

    /// A row turned away by its number of segments still pays for its
    /// pattern, which is read whole to count them: many long patterns run
    /// the work out however short the address is.
    #[test]
    fn a_row_turned_away_by_its_segment_count_pays_for_its_pattern() {
        let pattern = "/a".repeat(1000);
        let address = ["x".to_owned()];
        let mut work = Work(0);
        assert_eq!(match_row(&pattern, &address, 0, &mut work), Some(None));
        assert_eq!(work.0, 2000);
        let mut work = Work(MATCH_WORK - 1999);
        assert_eq!(match_row(&pattern, &address, 0, &mut work), None);
    }

    #[test]
    fn an_address_splits_into_its_path_and_its_query() {
        assert_eq!(split("/plans?code=FRIEND#top"), ("/plans", "code=FRIEND"));
        assert_eq!(split("/plans#top?code=x"), ("/plans", ""));
        assert_eq!(split("/plans?"), ("/plans", ""));
        assert_eq!(split(""), ("", ""));
        assert_eq!(segments("/").count(), 0);
        assert_eq!(segments("").count(), 0);
        assert_eq!(segments("/a/b/").collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(segments("/a//").collect::<Vec<_>>(), ["a", ""]);
    }

    #[test]
    fn a_path_segment_decodes_or_is_not_text() {
        assert_eq!(decode_text("caf%C3%A9").as_deref(), Some("café"));
        assert_eq!(decode_text("a+b").as_deref(), Some("a+b"));
        assert_eq!(decode_text("100%"), None);
        assert_eq!(decode_text("%zz"), None);
        assert_eq!(decode_text("%FF"), None);
    }

    #[test]
    fn a_query_value_is_decoded_with_plus_as_a_space() {
        assert_eq!(query_value("a=1&code=x+y%21&code=z", "code"), "x y!");
        assert_eq!(query_value("code=FRIEND", "code"), "FRIEND");
        assert_eq!(query_value("", "code"), "");
        assert_eq!(query_value("other=1", "code"), "");
        assert_eq!(query_value("code&x=1", "code"), "");
        assert_eq!(query_value("my+name=1", "my name"), "1");
        assert_eq!(decode_query("100%"), "100%");
        assert_eq!(decode_query("%FFok"), "\u{FFFD}ok");
    }
}
