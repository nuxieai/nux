use core::cmp::Ordering;
#[cfg(any(test, feature = "tools"))]
use std::collections::BTreeMap;

use nux_render_api::compact_hash_map::CompactU64HashMap;

use super::aabb::Aabb;
use super::vec2d::Vec2D;

#[derive(Clone, Copy, Debug)]
struct PointKey(Vec2D);
impl PointKey {
    #[inline]
    fn to_u64(self) -> u64 {
        let x = if self.0.x == 0.0 {
            0
        } else {
            self.0.x.to_bits()
        };
        let y = if self.0.y == 0.0 {
            0
        } else {
            self.0.y.to_bits()
        };
        (u64::from(x) << 32) | u64::from(y)
    }

    #[cfg(not(any(test, feature = "tools")))]
    #[inline]
    fn from_u64(packed: u64) -> Self {
        Self(Vec2D::new(
            f32::from_bits((packed >> 32) as u32),
            f32::from_bits(packed as u32),
        ))
    }
}
impl PartialEq for PointKey {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}
impl Eq for PointKey {}
impl PartialOrd for PointKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for PointKey {
    fn cmp(&self, other: &Self) -> Ordering {
        compare_points(self.0, other.0, 0, 1)
    }
}

#[cfg(any(test, feature = "tools"))]
type EdgeMap = BTreeMap<PointKey, Vec2D>;
#[cfg(not(any(test, feature = "tools")))]
type EdgeMap = CompactU64HashMap<u64, Vec2D>;

#[inline]
fn edge_insert(map: &mut EdgeMap, key: PointKey, value: Vec2D) {
    #[cfg(any(test, feature = "tools"))]
    {
        map.insert(key, value);
    }
    #[cfg(not(any(test, feature = "tools")))]
    {
        map.insert(key.to_u64(), value);
    }
}

#[inline]
fn edge_remove(map: &mut EdgeMap, key: PointKey) -> Option<Vec2D> {
    #[cfg(any(test, feature = "tools"))]
    {
        map.remove(&key)
    }
    #[cfg(not(any(test, feature = "tools")))]
    {
        map.remove(&key.to_u64())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContourPoint {
    pub vector: Vec2D,
    pub direction: i32,
}
impl ContourPoint {
    pub fn new(vector: Vec2D, direction: i32) -> Self {
        Self { vector, direction }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Contour<'a> {
    points: &'a [ContourPoint],
}
impl<'a> Contour<'a> {
    pub fn new(points: &'a [ContourPoint]) -> Self {
        Self { points }
    }
    pub fn size(self) -> usize {
        self.points.len()
    }
    pub fn point(self, index: usize) -> Vec2D {
        self.points[index].vector
    }
    pub fn point_reversed(self, index: usize, reversed: bool) -> Vec2D {
        if reversed {
            self.points[self.points.len() - 1 - index].vector
        } else {
            self.points[index].vector
        }
    }
    pub fn iter(self) -> ContourPointIter<'a> {
        ContourPointIter {
            contour: self.points,
            point_index: 0,
        }
    }
    pub fn is_clockwise(self) -> bool {
        let size = self.points.len();
        if size < 1 {
            return true;
        }
        let mut area = 0.0;
        for index in 1..size {
            area += Vec2D::cross(self.points[index - 1].vector, self.points[index].vector);
        }
        area += Vec2D::cross(self.points[size - 1].vector, self.points[0].vector);
        area * 0.5 >= 0.0
    }
}
pub struct ContourPointIter<'a> {
    contour: &'a [ContourPoint],
    point_index: usize,
}
impl<'a> Iterator for ContourPointIter<'a> {
    type Item = Vec2D;
    fn next(&mut self) -> Option<Vec2D> {
        let current = self.contour.get(self.point_index)?.vector;
        self.point_index += 1;
        while self.point_index < self.contour.len()
            && self.contour[self.point_index].vector == current
        {
            self.point_index += 1;
        }
        Some(current)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RectEvent {
    pub index: usize,
    pub size: f32,
    pub event_type: u8,
    pub x: f32,
    pub y: f32,
}
impl RectEvent {
    pub fn get_value(self, axis: u8) -> f32 {
        if axis == 0 { self.x } else { self.y }
    }
}

fn compare_f32(a: f32, b: f32) -> Ordering {
    if a < b {
        Ordering::Less
    } else if b < a {
        Ordering::Greater
    } else {
        Ordering::Equal
    }
}

struct RectEventLess {
    axis_a: u8,
    axis_b: u8,
}

impl RectEventLess {
    fn compare(&self, a: &RectEvent, b: &RectEvent) -> Ordering {
        // Order primarily along `axis_a`, breaking ties with open (`0`) before
        // close (`1`) so shared boundaries merge cleanly without dropping
        // `opened` to 0 and overwriting `begin_y` in `subdivide_rectangles`.
        compare_f32(a.get_value(self.axis_a), b.get_value(self.axis_a))
            .then_with(|| a.event_type.cmp(&b.event_type))
            .then_with(|| compare_f32(a.get_value(self.axis_b), b.get_value(self.axis_b)))
            .then_with(|| a.index.cmp(&b.index))
    }
}

struct PointLess {
    major: usize,
}

impl PointLess {
    fn compare(&self, a: &Vec2D, b: &Vec2D) -> Ordering {
        compare_points(*a, *b, self.major, 1 - self.major)
    }
}

// Keep one sort instantiation per element type; the axes are comparator data.
fn sort_events_by_axes(events: &mut [RectEvent], axis_a: u8, axis_b: u8) {
    let compare = RectEventLess { axis_a, axis_b };
    nux_render_api::compact_sort::sort_unstable_by(events, |a, b| compare.compare(a, b));
}

fn sort_points_by_axis(points: &mut [Vec2D], major: usize) {
    let compare = PointLess { major };
    nux_render_api::compact_sort::sort_unstable_by(points, |a, b| compare.compare(a, b));
}

#[derive(Debug, Default)]
pub struct RectanglesToContour {
    rect_events: Vec<RectEvent>,
    edges_horizontal: EdgeMap,
    edges_vertical: EdgeMap,
    unique_points: CompactU64HashMap<u64, Vec2D>,
    rectangles: Vec<Aabb>,
    subdivided_rectangles: Vec<Aabb>,
    rectangle_inclusion_bits: Vec<u8>,
    sorted_points_x: Vec<Vec2D>,
    sorted_points_y: Vec<Vec2D>,
    contour_points: Vec<ContourPoint>,
    contour_offsets: Vec<usize>,
}

impl RectanglesToContour {
    pub fn add_rect(&mut self, rect: Aabb) {
        if let Some(last) = self.rectangles.last().copied() {
            if last.min_y == rect.min_y && last.max_y == rect.max_y && last.max_x == rect.min_x {
                self.rectangles.pop();
                self.rectangles
                    .push(Aabb::new(last.min_x, last.min_y, rect.max_x, last.max_y));
                return;
            }
        }
        self.rectangles.push(rect);
    }
    pub fn reset(&mut self) {
        self.rectangles.clear();
    }
    pub fn contour_count(&self) -> usize {
        self.contour_offsets.len()
    }
    pub fn contour(&self, index: usize) -> Contour<'_> {
        assert!(index < self.contour_offsets.len());
        let end = self.contour_offsets[index];
        let start = if index == 0 {
            0
        } else {
            self.contour_offsets[index - 1]
        };
        Contour::new(&self.contour_points[start..end])
    }
    pub fn contours(&self) -> impl Iterator<Item = Contour<'_>> {
        (0..self.contour_count()).map(|index| self.contour(index))
    }
    fn is_rect_included(&self, index: usize) -> bool {
        self.rectangle_inclusion_bits[index / 8] & (1 << (index % 8)) != 0
    }
    fn mark_rect_included(&mut self, index: usize, included: bool) {
        if included {
            self.rectangle_inclusion_bits[index / 8] |= 1 << (index % 8);
        } else {
            self.rectangle_inclusion_bits[index / 8] &= !(1 << (index % 8));
        }
    }
    fn subdivide_rectangles(&mut self) {
        self.subdivided_rectangles.clear();
        self.unique_points.clear();
        self.rect_events.clear();
        if self.rectangles.is_empty() {
            return;
        }
        let vertical = sort_rect_events(&self.rectangles, &mut self.rect_events, 0, 1);
        let horizontal = sort_rect_events(&self.rectangles, &mut self.rect_events, 1, 0);
        let vertical_events = self.rect_events[vertical.clone()].to_vec();
        let horizontal_events = self.rect_events[horizontal].to_vec();
        self.rectangle_inclusion_bits
            .resize(self.rectangles.len() / 8 + 1, 0);
        self.rectangle_inclusion_bits.fill(0);
        self.mark_rect_included(vertical_events[0].index, true);
        let mut opened = 0;
        let mut begin_y = 0.0;
        for index in 0..vertical_events.len() - 1 {
            let event = vertical_events[index];
            self.mark_rect_included(event.index, event.event_type == 0);
            let next = vertical_events[index + 1];
            let begin_x = event.x;
            let end_x = next.x;
            if end_x - begin_x == 0.0 {
                continue;
            }
            for horizontal_index in 0..horizontal_events.len() {
                let horizontal = horizontal_events[horizontal_index];
                if self.is_rect_included(horizontal.index) {
                    if horizontal.event_type == 0 {
                        opened += 1;
                        if opened == 1 {
                            begin_y = horizontal.y;
                        }
                    } else {
                        opened -= 1;
                        let mut distance = 1;
                        while horizontal_index + distance < horizontal_events.len()
                            && !self.is_rect_included(
                                horizontal_events[horizontal_index + distance].index,
                            )
                        {
                            distance += 1;
                        }
                        let next = horizontal_events.get(horizontal_index + distance);
                        if next.is_none() || (opened == 0 && next.unwrap().y != horizontal.y) {
                            self.subdivided_rectangles.push(Aabb::new(
                                begin_x,
                                begin_y,
                                end_x,
                                horizontal.y,
                            ));
                        }
                    }
                }
            }
        }
    }
    fn add_unique_point(&mut self, point: Vec2D) {
        let key = PointKey(point).to_u64();
        if self.unique_points.remove(&key).is_none() {
            self.unique_points.insert(key, point);
        }
    }
    pub fn compute_contours(&mut self) {
        self.subdivide_rectangles();
        let rectangles = self.subdivided_rectangles.clone();
        for rect in rectangles {
            self.add_unique_point(Vec2D::new(rect.min_x, rect.min_y));
            self.add_unique_point(Vec2D::new(rect.max_x, rect.min_y));
            self.add_unique_point(Vec2D::new(rect.max_x, rect.max_y));
            self.add_unique_point(Vec2D::new(rect.min_x, rect.max_y));
        }
        self.sorted_points_x.clear();
        self.sorted_points_y.clear();
        for &point in self.unique_points.values() {
            self.sorted_points_x.push(point);
            self.sorted_points_y.push(point);
        }
        sort_points_by_axis(&mut self.sorted_points_x, 0);
        sort_points_by_axis(&mut self.sorted_points_y, 1);
        self.edges_horizontal.clear();
        self.edges_vertical.clear();
        let mut index = 0;
        while index < self.sorted_points_y.len() {
            let current_y = self.sorted_points_y[index].y;
            while index < self.sorted_points_y.len() && self.sorted_points_y[index].y == current_y {
                let a = self.sorted_points_y[index];
                let b = self.sorted_points_y[index + 1];
                edge_insert(&mut self.edges_horizontal, PointKey(a), b);
                edge_insert(&mut self.edges_horizontal, PointKey(b), a);
                index += 2;
            }
        }
        index = 0;
        while index < self.sorted_points_x.len() {
            let current_x = self.sorted_points_x[index].x;
            while index < self.sorted_points_x.len() && self.sorted_points_x[index].x == current_x {
                let a = self.sorted_points_x[index];
                let b = self.sorted_points_x[index + 1];
                edge_insert(&mut self.edges_vertical, PointKey(a), b);
                edge_insert(&mut self.edges_vertical, PointKey(b), a);
                index += 2;
            }
        }
        self.contour_points.clear();
        self.contour_offsets.clear();
        extract_polygons(
            &mut self.contour_points,
            &mut self.contour_offsets,
            &mut self.edges_horizontal,
            &mut self.edges_vertical,
        );
    }
}

fn compare_points(a: Vec2D, b: Vec2D, axis_a: usize, axis_b: usize) -> Ordering {
    let less = a[axis_a] < b[axis_a] || (a[axis_a] == b[axis_a] && a[axis_b] < b[axis_b]);
    let greater = b[axis_a] < a[axis_a] || (b[axis_a] == a[axis_a] && b[axis_b] < a[axis_b]);
    if less {
        Ordering::Less
    } else if greater {
        Ordering::Greater
    } else {
        Ordering::Equal
    }
}

fn sort_rect_events(
    rectangles: &[Aabb],
    output: &mut Vec<RectEvent>,
    axis_a: u8,
    axis_b: u8,
) -> core::ops::Range<usize> {
    let start = output.len();
    for (index, rect) in rectangles.iter().enumerate() {
        for point_index in 0..2 {
            let point = rect.corner(point_index);
            let event = RectEvent {
                event_type: point_index as u8,
                index,
                y: if axis_b == 0 {
                    point[axis_a as usize]
                } else {
                    point[axis_b as usize]
                },
                x: if axis_b == 0 {
                    point[axis_b as usize]
                } else {
                    point[axis_a as usize]
                },
                size: if point_index == 0 {
                    rect.corner(1)[axis_b as usize] - point[axis_b as usize]
                } else {
                    point[axis_b as usize] - rect.corner(0)[axis_b as usize]
                },
            };
            output.push(event);
        }
    }
    sort_events_by_axes(&mut output[start..], axis_a, axis_b);
    start..output.len()
}
fn first_horizontal_key(map: &EdgeMap) -> Option<PointKey> {
    #[cfg(any(test, feature = "tools"))]
    {
        map.keys().next().copied()
    }
    #[cfg(not(any(test, feature = "tools")))]
    {
        map.keys().next().map(PointKey::from_u64)
    }
}
fn extract_polygons(
    points: &mut Vec<ContourPoint>,
    offsets: &mut Vec<usize>,
    horizontal: &mut EdgeMap,
    vertical: &mut EdgeMap,
) {
    while let Some(start) = first_horizontal_key(horizontal) {
        let contour_start = points.len();
        edge_remove(horizontal, start);
        let first = ContourPoint::new(start.0, 0);
        points.push(first);
        loop {
            let current = *points.last().unwrap();
            let map = if current.direction == 0 {
                &mut *vertical
            } else {
                &mut *horizontal
            };
            let Some(next) = edge_remove(map, PointKey(current.vector)) else {
                break;
            };
            points.push(ContourPoint::new(
                next,
                if current.direction == 0 { 1 } else { 0 },
            ));
            if points.last() == Some(&first) {
                points.pop();
                break;
            }
        }
        offsets.push(points.len());
        for point in &points[contour_start..] {
            edge_remove(horizontal, PointKey(point.vector));
            edge_remove(vertical, PointKey(point.vector));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_merged_vertical_stack(count: usize) {
        let mut builder = RectanglesToContour::default();
        for i in 0..count {
            let y0 = (i as f32) * 10.0;
            let y1 = ((i + 1) as f32) * 10.0;
            builder.add_rect(Aabb::new(0.0, y0, 10.0, y1));
        }
        builder.compute_contours();
        assert_eq!(
            builder.contour_count(),
            1,
            "expected {count} vertically stacked touching rects to merge into 1 contour"
        );
        let contour = builder.contour(0);
        let pts: Vec<Vec2D> = contour.iter().collect();
        assert_eq!(pts.len(), 4, "merged rectangle should have 4 corners: {pts:?}");
        let min_x = pts.iter().map(|p| p.x).fold(f32::INFINITY, f32::min);
        let max_x = pts.iter().map(|p| p.x).fold(f32::NEG_INFINITY, f32::max);
        let min_y = pts.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
        let max_y = pts.iter().map(|p| p.y).fold(f32::NEG_INFINITY, f32::max);
        assert_eq!((min_x, max_x, min_y, max_y), (0.0, 10.0, 0.0, (count as f32) * 10.0));
    }

    #[test]
    fn vertically_stacked_touching_rects_merge_beyond_sort_threshold() {
        // 9 rects => 18 events (> 16 compact_sort heapsort threshold).
        assert_merged_vertical_stack(9);
        // 12 rects => 24 events (> 20 stdlib insertion-sort threshold).
        assert_merged_vertical_stack(12);
        // 25 rects => 50 events.
        assert_merged_vertical_stack(25);
    }

    #[test]
    fn vertically_stacked_rects_with_gap_produce_two_contours() {
        let mut builder = RectanglesToContour::default();
        for i in 0..10 {
            let y0 = (i as f32) * 10.0;
            builder.add_rect(Aabb::new(0.0, y0, 10.0, y0 + 10.0));
        }
        for i in 12..22 {
            let y0 = (i as f32) * 10.0;
            builder.add_rect(Aabb::new(0.0, y0, 10.0, y0 + 10.0));
        }
        builder.compute_contours();
        assert_eq!(builder.contour_count(), 2);
        let mut ranges: Vec<(f32, f32)> = builder
            .contours()
            .map(|c| {
                let pts: Vec<Vec2D> = c.iter().collect();
                assert_eq!(pts.len(), 4);
                let min_y = pts.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
                let max_y = pts.iter().map(|p| p.y).fold(f32::NEG_INFINITY, f32::max);
                (min_y, max_y)
            })
            .collect();
        ranges.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(ranges, vec![(0.0, 100.0), (120.0, 220.0)]);
    }
}
