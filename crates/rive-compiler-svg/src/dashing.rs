//! Resolve SVG dash phase per subpath into ordinary native stroke contours.
//! Rive's DashPath wraps whole paths and carries phase across subpaths, so its
//! offset semantics cannot directly represent the SVG stroke contract.
//! A dash an animation keys is the exception: `resolved` hands the dash as
//! written to the caller, which keys a DashPath where it draws as SVG does
//! (one contour, drawn on from its start) and drops the baked contours.
use super::*;
use nuxie_scene_compiler::portable_math::PortableMath;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, Copy)]
struct Segment {
    cubic: CubicSegment,
    straight: bool,
    length: f64,
}
fn mix(a: Point, b: Point, t: f64) -> Point {
    Point {
        x: a.x + (b.x - a.x) * t,
        y: a.y + (b.y - a.y) * t,
    }
}
fn split(c: CubicSegment, t: f64) -> (CubicSegment, CubicSegment) {
    let a = mix(c.from, c.control_a, t);
    let b = mix(c.control_a, c.control_b, t);
    let d = mix(c.control_b, c.to, t);
    let e = mix(a, b, t);
    let f = mix(b, d, t);
    let p = mix(e, f, t);
    (
        CubicSegment {
            from: c.from,
            control_a: a,
            control_b: e,
            to: p,
        },
        CubicSegment {
            from: p,
            control_a: f,
            control_b: d,
            to: c.to,
        },
    )
}
fn length(c: CubicSegment, depth: usize) -> f64 {
    let distance = |a: Point, b: Point| (a.x - b.x).portable_hypot(a.y - b.y);
    let chord = distance(c.from, c.to);
    let polygon = distance(c.from, c.control_a)
        + distance(c.control_a, c.control_b)
        + distance(c.control_b, c.to);
    if depth >= 16 || polygon - chord < 0.0001 {
        return (chord + polygon) / 2.0;
    }
    let (a, b) = split(c, 0.5);
    length(a, depth + 1) + length(b, depth + 1)
}
impl Segment {
    fn at_length(self, distance: f64) -> f64 {
        if self.length == 0.0 {
            return 0.0;
        }
        if self.straight {
            return (distance / self.length).clamp(0.0, 1.0);
        }
        if distance <= 0.0 {
            return 0.0;
        }
        if distance >= self.length {
            return 1.0;
        }
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..24 {
            let mid = (low + high) / 2.0;
            if length(split(self.cubic, mid).0, 0) < distance {
                low = mid;
            } else {
                high = mid;
            }
        }
        (low + high) / 2.0
    }
    fn slice(self, start: f64, end: f64) -> CubicSegment {
        let a = self.at_length(start);
        let b = self.at_length(end);
        if self.straight {
            let from = mix(self.cubic.from, self.cubic.to, a);
            let to = mix(self.cubic.from, self.cubic.to, b);
            return CubicSegment {
                from,
                control_a: from,
                control_b: to,
                to,
            };
        }
        let first = split(self.cubic, b).0;
        if a == 0.0 {
            first
        } else {
            split(first, a / b).1
        }
    }
}
fn segments(contour: &VectorContour) -> Vec<Segment> {
    contour
        .vertices
        .windows(2)
        .map(|p| (p[0], p[1]))
        .chain(if contour.closed {
            contour
                .vertices
                .last()
                .zip(contour.vertices.first())
                .map(|(a, b)| (*a, *b))
        } else {
            None
        })
        .map(|(a, b)| {
            let cubic = CubicSegment {
                from: Point { x: a.x, y: a.y },
                control_a: Point {
                    x: a.x + a.out_rotation.portable_cos() * a.out_distance,
                    y: a.y + a.out_rotation.portable_sin() * a.out_distance,
                },
                control_b: Point {
                    x: b.x + b.in_rotation.portable_cos() * b.in_distance,
                    y: b.y + b.in_rotation.portable_sin() * b.in_distance,
                },
                to: Point { x: b.x, y: b.y },
            };
            let straight = a.out_distance == 0.0 && b.in_distance == 0.0;
            let length = if straight {
                (b.x - a.x).portable_hypot(b.y - a.y)
            } else {
                length(cubic, 0)
            };
            Segment {
                cubic,
                straight,
                length,
            }
        })
        .collect()
}
/// A place along a contour's segments that only moves forward: the index
/// of a segment and the length of those before it, summed in order. Each
/// dash starts no earlier than the last, so the segments before it are
/// passed once for the whole contour, and stroking it with dashes is
/// linear in its segments and its dashes.
#[derive(Clone, Copy, Default)]
struct Cursor {
    index: usize,
    base: f64,
}

impl Cursor {
    /// Moves past each segment that ends before `at`, or, when `ending`,
    /// at `at` too.
    fn pass(&mut self, segments: &[Segment], at: f64, ending: bool) {
        while let Some(segment) = segments.get(self.index) {
            let end = self.base + segment.length;
            if end > at || (!ending && end == at) {
                break;
            }
            self.base = end;
            self.index += 1;
        }
    }
}

/// The part of `segments` from `start` to `end`, read from `cursor`,
/// which is moved to the first segment that reaches past `start`.
fn slice(segments: &[Segment], cursor: &mut Cursor, start: f64, end: f64) -> VectorContour {
    cursor.pass(segments, start, true);
    let mut result = None;
    let mut position = cursor.base;
    for segment in &segments[cursor.index.min(segments.len())..] {
        if position >= end {
            break;
        }
        let left = start.max(position);
        let right = end.min(position + segment.length);
        if right > left {
            let c = segment.slice(left - position, right - position);
            if result.is_none() {
                result = Some(VectorContour {
                    vertices: vec![vertex_at(c.from)],
                    ..Default::default()
                });
            }
            if segment.straight {
                push_line_vertex(&mut result, c.to);
            } else {
                push_cubic_vertex(&mut result, c.from, c.control_a, c.control_b, c.to);
            }
        }
        position += segment.length;
    }
    result.unwrap_or_default()
}

/// How long `contour` is, as its dashes are measured.
pub(crate) fn contour_length(contour: &VectorContour) -> f64 {
    segments(contour).iter().map(|s| s.length).sum()
}

/// The dashes of a stroke as read ([`VectorDash`]), once [`contours`] has
/// dashed `source` with the same `pattern`, `offset`, `scale` and
/// `viewport`: none where it did not. Each length is as scaled, in the
/// walk's `f64`, and is not held to what the scene stores: a caller that
/// keys one judges it against that range first, so two lengths that differ
/// still differ here.
pub(crate) fn resolved(
    source: &[VectorContour],
    pattern: &str,
    offset: &str,
    scale: f64,
    viewport: f64,
) -> Option<VectorDash> {
    let mut lengths: Vec<f64> = pattern
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .map(|v| parse_svg_length(v, viewport).map(|v| v * scale))
        .collect::<Option<_>>()?;
    if lengths.len() % 2 == 1 {
        lengths.extend(lengths.clone());
    }
    let offset = parse_svg_length(offset, viewport)? * scale;
    Some(VectorDash {
        lengths,
        offset,
        contour_lengths: source.iter().map(contour_length).collect(),
    })
}

/// Takes `units` from what is `left`: none, taking nothing, when fewer
/// are left.
fn spend(left: &AtomicUsize, units: usize) -> Option<()> {
    left.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |now| {
        now.checked_sub(units)
    })
    .ok()
    .map(|_| ())
}

/// The contours `source` is stroked along with dashes of `pattern`. A
/// drawing held to the import's caps is refused past 4096 lengths in its
/// pattern, 8192 dashes and gaps, 1024 dashes or 4096 of their vertices
/// in a shape. An `uncapped` one is held instead to the work its caller
/// left it, across every shape of the walk: a unit for each byte of the
/// pattern and offset, each dash or gap and each vertex, taken as they
/// are read and made ([`super::editable::WalkOptions::work`]).
pub(crate) fn contours<'a, N: SvgElement<'a>>(
    source: &[VectorContour],
    pattern: &str,
    offset: &str,
    scale: f64,
    viewport: f64,
    cap: u32,
    uncapped: Option<&AtomicUsize>,
    uncut: bool,
    node: N,
) -> Result<Option<Vec<VectorContour>>, SvgRefusal<'a, N>> {
    if let Some(left) = uncapped {
        // The pattern and offset are read again for each shape they
        // stroke, inherited from above or not.
        spend(left, pattern.len() + offset.len())
            .ok_or_else(|| refuse(node, None, SvgUnsupported::PathComplexity))?;
    }
    if pattern.trim() == "none" {
        return Ok(None);
    }
    let failure = || refuse(node, Some("stroke-dasharray"), SvgUnsupported::DashArray);
    let mut lengths: Vec<_> = pattern
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .map(|v| {
            parse_svg_length(v, viewport)
                .filter(|v| *v >= 0.0)
                .map(|v| v * scale)
                .ok_or_else(failure)
        })
        .collect::<Result<_, _>>()?;
    if lengths.is_empty() || (uncapped.is_none() && lengths.len() > 4096) {
        return Err(failure());
    }
    if lengths.len() % 2 == 1 {
        lengths.extend(lengths.clone());
    }
    let period: f64 = lengths.iter().sum();
    if period == 0.0 {
        return Ok(None);
    }
    let phase = parse_svg_length(offset, viewport)
        .map(|v| v * scale)
        .ok_or_else(|| refuse(node, Some("stroke-dashoffset"), SvgUnsupported::Length))?
        .rem_euclid(period);
    // Read, and not cut: the caller draws the dashes itself.
    if uncut {
        return Ok(Some(Vec::new()));
    }
    // Where in the pattern each contour starts: the same for every
    // contour, so found once, in one pass over the pattern.
    let (start_at, start_phase) = {
        let mut at = 0;
        let mut phase = phase;
        while phase > 0.0 && phase >= lengths[at] {
            phase -= lengths[at];
            at = (at + 1) % lengths.len();
        }
        (at, phase)
    };
    let mut output = Vec::new();
    let mut vertices = 0;
    for contour in source {
        let segments = segments(contour);
        let total: f64 = segments.iter().map(|s| s.length).sum();
        let mut at = start_at;
        let mut remaining = lengths[at] - start_phase;
        let mut position = 0.0;
        let mut iterations = 0;
        let first = output.len();
        let mut starts_at_zero = false;
        let mut ends_at_total = false;
        let mut cursor = Cursor::default();
        let mut point_cursor = Cursor::default();
        while position < total || (position == total && remaining == 0.0) {
            iterations += 1;
            if uncapped.is_none() && iterations > 8192 {
                return Err(refuse(node, None, SvgUnsupported::PathComplexity));
            }
            if let Some(left) = uncapped {
                spend(left, 1).ok_or_else(|| refuse(node, None, SvgUnsupported::PathComplexity))?;
            }
            let end = (position + remaining).min(total);
            if at % 2 == 0 && (end > position || (remaining == 0.0 && cap != 0)) {
                let mut chunk = slice(&segments, &mut cursor, position, end);
                if chunk.vertices.is_empty() && remaining == 0.0 {
                    // The first segment that reaches `position`, ending
                    // there or past it.
                    point_cursor.pass(&segments, position, false);
                    let point = segments
                        .get(point_cursor.index)
                        .map(|s| {
                            s.slice(position - point_cursor.base, position - point_cursor.base)
                                .from
                        })
                        .unwrap_or_else(|| {
                            contour
                                .vertices
                                .first()
                                .map(|v| Point { x: v.x, y: v.y })
                                .unwrap_or(Point { x: 0.0, y: 0.0 })
                        });
                    chunk.vertices = vec![vertex_at(point), vertex_at(point)];
                }
                vertices += chunk.vertices.len();
                let over = match uncapped {
                    None => vertices > 4096 || output.len() >= 1024,
                    Some(left) => spend(left, chunk.vertices.len()).is_none(),
                };
                if over {
                    return Err(refuse(node, None, SvgUnsupported::PathComplexity));
                }
                if output.len() == first {
                    starts_at_zero = position == 0.0;
                }
                ends_at_total = end == total;
                output.push(chunk);
            }
            position = end;
            if position == total {
                break;
            }
            at = (at + 1) % lengths.len();
            remaining = lengths[at];
        }
        // Preserve the join at a closed contour's seam, rather than adding caps.
        if contour.closed && starts_at_zero && ends_at_total {
            if output.len() == first + 1 {
                let path = &mut output[first];
                if path.vertices.len() > 1 {
                    let last = path.vertices.pop().unwrap();
                    path.vertices[0].in_rotation = last.in_rotation;
                    path.vertices[0].in_distance = last.in_distance;
                }
                path.closed = true;
            } else if output.len() > first + 1 {
                let start = output.remove(first);
                let end = output.last_mut().unwrap();
                if let Some(last) = end.vertices.last_mut() {
                    last.out_rotation = start.vertices[0].out_rotation;
                    last.out_distance = start.vertices[0].out_distance;
                }
                end.vertices.extend(start.vertices.into_iter().skip(1));
            }
        }
    }
    Ok(Some(output))
}
