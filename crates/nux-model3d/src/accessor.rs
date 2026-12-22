//! Reads glTF accessors into plain arrays: every component type glTF allows,
//! normalized integers, byte strides, matrix column padding and sparse
//! substitution. Every range is checked before anything is allocated, so a
//! damaged or hostile file is refused, never indexed out of bounds.
//!
//! glTF lets primitives, skins and animation samplers share an accessor
//! (exporters write one primitive per material over the same vertices). Each
//! accessor is decoded once per read into the shape its users take, and they
//! all hold that one array, so it is counted against the budget, kept in
//! memory and uploaded once.
use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use super::budget::Budget;
use super::container::BufferData;
use super::error::{ReadError, ReadResult};
use super::model::MESHOPT;
use super::schema::{Accessor, Document};

/// The largest element glTF lays out, a MAT4 of floats, as zeros: what an
/// accessor with no buffer view reads.
const ZEROS: [u8; 64] = [0; 64];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Component {
    I8,
    U8,
    I16,
    U16,
    U32,
    F32,
}

impl Component {
    fn from_gltf(value: u32) -> Option<Self> {
        Some(match value {
            5120 => Self::I8,
            5121 => Self::U8,
            5122 => Self::I16,
            5123 => Self::U16,
            5125 => Self::U32,
            5126 => Self::F32,
            _ => return None,
        })
    }

    fn size(self) -> usize {
        match self {
            Self::I8 | Self::U8 => 1,
            Self::I16 | Self::U16 => 2,
            Self::U32 | Self::F32 => 4,
        }
    }

    fn read_u32(self, bytes: &[u8]) -> u32 {
        match self {
            Self::U8 => u32::from(bytes[0]),
            Self::U16 => u32::from(u16::from_le_bytes([bytes[0], bytes[1]])),
            Self::U32 => u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            // Callers read integers only from unsigned component types.
            Self::I8 | Self::I16 | Self::F32 => 0,
        }
    }

    /// A component as a float. Normalized integers map onto 0..1 (unsigned)
    /// or -1..1 (signed) as glTF defines; other integers keep their value.
    fn read_f32(self, bytes: &[u8], normalized: bool) -> f32 {
        match self {
            Self::F32 => f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            Self::I8 => {
                let value = f32::from(bytes[0] as i8);
                if normalized {
                    (value / 127.0).max(-1.0)
                } else {
                    value
                }
            }
            Self::U8 => {
                let value = f32::from(bytes[0]);
                if normalized { value / 255.0 } else { value }
            }
            Self::I16 => {
                let value = f32::from(i16::from_le_bytes([bytes[0], bytes[1]]));
                if normalized {
                    (value / 32767.0).max(-1.0)
                } else {
                    value
                }
            }
            Self::U16 => {
                let value = f32::from(u16::from_le_bytes([bytes[0], bytes[1]]));
                if normalized { value / 65535.0 } else { value }
            }
            Self::U32 => self.read_u32(bytes) as f32,
        }
    }

    fn is_unsigned(self) -> bool {
        matches!(self, Self::U8 | Self::U16 | Self::U32)
    }
}

/// Where each component of each element sits.
#[derive(Clone, Copy)]
struct Layout {
    component: Component,
    normalized: bool,
    components: usize,
    /// Rows per column: the component count for scalars and vectors.
    rows: usize,
    /// Bytes from one matrix column to the next; glTF starts every column on
    /// a 4-byte boundary.
    column_stride: usize,
    element_size: usize,
}

impl Layout {
    #[inline(never)]
    fn new(accessor: &Accessor, index: usize) -> ReadResult<Self> {
        let component = Component::from_gltf(accessor.component_type).ok_or_else(|| {
            ReadError::damaged_fmt(format_args!("accessor {index} has an unknown component type"))
        })?;
        let (components, rows) = match accessor.kind.as_str() {
            "SCALAR" => (1, 1),
            "VEC2" => (2, 2),
            "VEC3" => (3, 3),
            "VEC4" => (4, 4),
            "MAT2" => (4, 2),
            "MAT3" => (9, 3),
            "MAT4" => (16, 4),
            _ => {
                return Err(ReadError::damaged_fmt(format_args!(
                    "accessor {index} has an unknown type"
                )));
            }
        };
        let (column_stride, element_size) = if rows == components {
            (0, components * component.size())
        } else {
            let column = (rows * component.size()).next_multiple_of(4);
            (column, column * rows)
        };
        Ok(Self {
            component,
            normalized: accessor.normalized,
            components,
            rows,
            column_stride,
            element_size,
        })
    }

    /// One component of an element, given the element's bytes.
    fn component_bytes<'b>(&self, element: &'b [u8], component: usize) -> &'b [u8] {
        let at = (component / self.rows) * self.column_stride
            + (component % self.rows) * self.component.size();
        &element[at..at + self.component.size()]
    }

    fn float(&self, element: &[u8], component: usize) -> f32 {
        self.component
            .read_f32(self.component_bytes(element, component), self.normalized)
    }

    fn integer(&self, element: &[u8], component: usize) -> u32 {
        self.component
            .read_u32(self.component_bytes(element, component))
    }
}

#[derive(Default)]
struct DecodedCache {
    index: HashMap<u64, u32>,
    buckets: Vec<Vec<((usize, TypeId), Box<dyn Any>)>>,
}

impl DecodedCache {
    fn hash_key(key: &(usize, TypeId)) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut h);
        h.finish()
    }

    #[inline(never)]
    fn get(&self, key: &(usize, TypeId)) -> Option<&dyn Any> {
        let h = Self::hash_key(key);
        let &slot = self.index.get(&h)?;
        self.buckets
            .get(slot as usize)?
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| &**v)
    }

    #[inline(never)]
    fn insert(&mut self, key: (usize, TypeId), value: Box<dyn Any>) {
        let h = Self::hash_key(&key);
        if let Some(&slot) = self.index.get(&h)
            && let Some(bucket) = self.buckets.get_mut(slot as usize)
        {
            if let Some((_, existing)) = bucket.iter_mut().find(|(k, _)| *k == key) {
                *existing = value;
            } else {
                bucket.push((key, value));
            }
            return;
        }
        let slot = self.buckets.len() as u32;
        self.buckets.push(vec![(key, value)]);
        self.index.insert(h, slot);
    }
}

#[derive(Default)]
struct SequenceCache {
    index: HashMap<u64, u32>,
    values: Vec<Arc<[u32]>>,
}

impl SequenceCache {
    fn get(&self, count: usize) -> Option<&Arc<[u32]>> {
        let &slot = self.index.get(&(count as u64))?;
        self.values.get(slot as usize)
    }

    fn insert(&mut self, count: usize, value: Arc<[u32]>) {
        let key = count as u64;
        if let Some(&slot) = self.index.get(&key)
            && let Some(existing) = self.values.get_mut(slot as usize)
        {
            *existing = value;
            return;
        }
        let slot = self.values.len() as u32;
        self.values.push(value);
        self.index.insert(key, slot);
    }
}

/// Reads accessors from one document's resolved buffers, counting what it
/// decodes against the read's budget.
pub(super) struct Accessors<'d, 'a> {
    document: &'d Document,
    buffers: &'d [BufferData<'a>],
    budget: &'d Budget,
    /// Every array decoded so far, by accessor and element type.
    decoded: RefCell<DecodedCache>,
    /// `0..n` for each vertex count a primitive without indices has.
    sequences: RefCell<SequenceCache>,
}

impl<'d, 'a> Accessors<'d, 'a> {
    pub fn new(document: &'d Document, buffers: &'d [BufferData<'a>], budget: &'d Budget) -> Self {
        Self {
            document,
            buffers,
            budget,
            decoded: RefCell::new(DecodedCache::default()),
            sequences: RefCell::new(SequenceCache::default()),
        }
    }

    /// The read's budget, for what is made from the file outside accessors.
    pub fn budget(&self) -> &'d Budget {
        self.budget
    }

    fn accessor(&self, index: usize) -> ReadResult<&'d Accessor> {
        self.document.accessors.get(index).ok_or_else(|| {
            ReadError::damaged_fmt(format_args!("accessor {index} does not exist"))
        })
    }

    /// The accessor's element count, without reading it.
    pub fn count(&self, index: usize) -> ReadResult<usize> {
        Ok(self.accessor(index)?.count)
    }

    /// Components per element: 1 for a scalar, 3 for a VEC3, 16 for a MAT4.
    pub fn components(&self, index: usize) -> ReadResult<usize> {
        Ok(Layout::new(self.accessor(index)?, index)?.components)
    }

    /// Whether the accessor has data of its own: a buffer view, or sparse
    /// values over zeros. Compressed primitives leave both out.
    pub fn has_data(&self, index: usize) -> ReadResult<bool> {
        let accessor = self.accessor(index)?;
        Ok(accessor.buffer_view.is_some() || accessor.sparse.is_some())
    }

    /// A buffer view's bytes and its byte stride.
    #[inline(never)]
    pub fn view(&self, index: usize) -> ReadResult<(&'d [u8], Option<usize>)> {
        let view = self.document.buffer_views.get(index).ok_or_else(|| {
            ReadError::damaged_fmt(format_args!("buffer view {index} does not exist"))
        })?;
        let buffer = match self.buffers.get(view.buffer) {
            Some(BufferData::Bytes(bytes)) => bytes.as_ref(),
            Some(BufferData::Outside(uri)) => {
                return Err(ReadError::OutsideFile { uri: uri.clone() }.boxed());
            }
            Some(BufferData::Empty)
                if MESHOPT
                    .iter()
                    .any(|name| view.extensions.contains_key(*name)) =>
            {
                return Err(ReadError::Meshopt.boxed());
            }
            Some(BufferData::Empty) => {
                return Err(ReadError::damaged_fmt(format_args!(
                    "buffer {} has no data",
                    view.buffer
                )));
            }
            None => {
                return Err(ReadError::damaged_fmt(format_args!(
                    "buffer {} does not exist",
                    view.buffer
                )));
            }
        };
        let bytes = view
            .byte_offset
            .checked_add(view.byte_length)
            .and_then(|end| buffer.get(view.byte_offset..end))
            .ok_or_else(|| {
                ReadError::damaged_fmt(format_args!("buffer view {index} runs past its buffer"))
            })?;
        Ok((bytes, view.byte_stride))
    }

    /// The bytes of `count` elements laid out as `layout`, `stride` apart,
    /// starting `offset` into a buffer view.
    #[inline(never)]
    fn elements(
        &self,
        accessor: usize,
        view: usize,
        offset: usize,
        count: usize,
        layout: &Layout,
        use_stride: bool,
    ) -> ReadResult<(&'d [u8], usize)> {
        let (bytes, byte_stride) = self.view(view)?;
        let stride = match byte_stride.filter(|_| use_stride) {
            Some(stride) if stride < layout.element_size => {
                return Err(ReadError::damaged_fmt(format_args!(
                    "buffer view {view} has a stride smaller than accessor {accessor}'s elements"
                )));
            }
            Some(stride) => stride,
            None => layout.element_size,
        };
        let length = match count {
            0 => Some(0),
            count => (count - 1)
                .checked_mul(stride)
                .and_then(|length| length.checked_add(layout.element_size)),
        };
        let bytes = length
            .and_then(|length| offset.checked_add(length))
            .and_then(|end| bytes.get(offset..end))
            .ok_or_else(|| {
                ReadError::damaged_fmt(format_args!(
                    "accessor {accessor} runs past its buffer view"
                ))
            })?;
        Ok((bytes, stride))
    }

    /// Every component of every element, as floats, and the component count
    /// per element.
    pub fn floats(&self, index: usize) -> ReadResult<(usize, Arc<[f32]>)> {
        let components = self.components(index)?;
        let values = self.decode(index, components, |layout, element, component| {
            layout.float(element, component)
        })?;
        Ok((components, values))
    }

    /// Each element as `N` floats. An element with fewer components reads 1
    /// for the rest, so a color without alpha is opaque; one with more is
    /// refused.
    pub fn vectors<const N: usize>(&self, index: usize) -> ReadResult<Arc<[[f32; N]]>> {
        if self.components(index)? > N {
            return Err(ReadError::damaged_fmt(format_args!(
                "accessor {index} has more components than its use takes"
            )));
        }
        self.decode(index, 1, |layout, element, _| {
            std::array::from_fn(|component| {
                if component < layout.components {
                    layout.float(element, component)
                } else {
                    1.0
                }
            })
        })
    }

    /// A scalar accessor of unsigned integers, as glTF writes indices.
    pub fn indices(&self, index: usize) -> ReadResult<Arc<[u32]>> {
        self.check_integers(index, "SCALAR", Component::is_unsigned)?;
        self.decode(index, 1, |layout, element, _| layout.integer(element, 0))
    }

    /// A VEC4 of unsigned bytes or shorts, as glTF writes joint indices.
    pub fn joints(&self, index: usize) -> ReadResult<Arc<[[u16; 4]]>> {
        self.check_integers(index, "VEC4", |component| {
            matches!(component, Component::U8 | Component::U16)
        })?;
        self.decode(index, 1, |layout, element, _| {
            // Bytes and shorts both fit.
            std::array::from_fn(|component| layout.integer(element, component) as u16)
        })
    }

    /// `0..count`: the indices of a primitive that has none.
    pub fn sequence(&self, count: usize) -> ReadResult<Arc<[u32]>> {
        if let Some(sequence) = self.sequences.borrow().get(count) {
            return Ok(Arc::clone(sequence));
        }
        let end = u32::try_from(count).map_err(|_| ReadError::too_large())?;
        self.budget.charge_for::<u32>(count)?;
        let sequence: Arc<[u32]> = (0..end).collect();
        self.sequences
            .borrow_mut()
            .insert(count, Arc::clone(&sequence));
        Ok(sequence)
    }

    #[inline(never)]
    fn check_integers(
        &self,
        index: usize,
        kind: &str,
        allowed: fn(Component) -> bool,
    ) -> ReadResult<()> {
        let accessor = self.accessor(index)?;
        let layout = Layout::new(accessor, index)?;
        if !allowed(layout.component) || layout.normalized {
            return Err(ReadError::damaged_fmt(format_args!(
                "accessor {index} should hold unsigned integers"
            )));
        }
        if accessor.kind != kind {
            return Err(ReadError::damaged_fmt(format_args!(
                "accessor {index} should be a {kind}"
            )));
        }
        Ok(())
    }

    #[inline(never)]
    fn prepare_decode(
        &self,
        index: usize,
        units: usize,
        elem_size: usize,
    ) -> ReadResult<PreparedDecode<'d>> {
        let accessor = self.accessor(index)?;
        let layout = Layout::new(accessor, index)?;
        let total = accessor
            .count
            .checked_mul(units)
            .ok_or_else(ReadError::too_large)?;
        self.budget.charge_count(total, elem_size)?;
        let source = match accessor.buffer_view {
            Some(view) => Some(self.elements(
                index,
                view,
                accessor.byte_offset,
                accessor.count,
                &layout,
                true,
            )?),
            None => None,
        };
        let sparse = match &accessor.sparse {
            Some(sparse) => {
                let targets = self.sparse_indices(index, accessor)?;
                let (bytes, stride) = self.elements(
                    index,
                    sparse.values.buffer_view,
                    sparse.values.byte_offset,
                    sparse.count,
                    &layout,
                    false,
                )?;
                Some((targets, bytes, stride))
            }
            None => None,
        };
        Ok(PreparedDecode {
            layout,
            total,
            source,
            sparse,
        })
    }

    /// The accessor read as `units` values of `T` per element, each made by
    /// `read` from the element's bytes and the value's position in it, with
    /// its sparse substitutes applied. Decoded once per accessor and `T`;
    /// later calls share the first one's array.
    fn decode<T: Copy + 'static>(
        &self,
        index: usize,
        units: usize,
        read: impl Fn(&Layout, &[u8], usize) -> T,
    ) -> ReadResult<Arc<[T]>> {
        let key = (index, TypeId::of::<T>());
        if let Some(decoded) = self.decoded.borrow().get(&key)
            && let Some(decoded) = decoded.downcast_ref::<Arc<[T]>>()
        {
            return Ok(Arc::clone(decoded));
        }
        let prep = self.prepare_decode(index, units, size_of::<T>())?;
        let layout = prep.layout;
        // Collecting from a range allocates the array once, at its size.
        let mut values: Arc<[T]> = match prep.source {
            Some((bytes, stride)) => (0..prep.total)
                .map(|value| {
                    let start = value / units * stride;
                    read(
                        &layout,
                        &bytes[start..start + layout.element_size],
                        value % units,
                    )
                })
                .collect(),
            None => {
                let zeros = &ZEROS[..layout.element_size];
                (0..prep.total)
                    .map(|value| read(&layout, zeros, value % units))
                    .collect()
            }
        };
        if let Some((targets, bytes, stride)) = prep.sparse
            && let Some(slots) = Arc::get_mut(&mut values)
        {
            for (substitute, target) in targets.into_iter().enumerate() {
                let start = substitute * stride;
                let element = &bytes[start..start + layout.element_size];
                for unit in 0..units {
                    slots[target * units + unit] = read(&layout, element, unit);
                }
            }
        }
        self.decoded
            .borrow_mut()
            .insert(key, Box::new(Arc::clone(&values)));
        Ok(values)
    }

    /// The elements a sparse accessor replaces, each checked against its
    /// element count.
    #[inline(never)]
    fn sparse_indices(&self, index: usize, accessor: &Accessor) -> ReadResult<Vec<usize>> {
        let Some(sparse) = &accessor.sparse else {
            return Ok(Vec::new());
        };
        let component = Component::from_gltf(sparse.indices.component_type)
            .filter(|component| component.is_unsigned())
            .ok_or_else(|| {
                ReadError::damaged_fmt(format_args!(
                    "accessor {index} has sparse indices of the wrong type"
                ))
            })?;
        let layout = Layout {
            component,
            normalized: false,
            components: 1,
            rows: 1,
            column_stride: 0,
            element_size: component.size(),
        };
        self.budget.charge_for::<usize>(sparse.count)?;
        let (bytes, _) = self.elements(
            index,
            sparse.indices.buffer_view,
            sparse.indices.byte_offset,
            sparse.count,
            &layout,
            false,
        )?;
        bytes
            .chunks_exact(component.size())
            .map(|bytes| component.read_u32(bytes) as usize)
            .map(|target| {
                if target < accessor.count {
                    Ok(target)
                } else {
                    Err(ReadError::damaged_fmt(format_args!(
                        "accessor {index} replaces an element it does not have"
                    )))
                }
            })
            .collect()
    }
}

struct PreparedDecode<'d> {
    layout: Layout,
    total: usize,
    source: Option<(&'d [u8], usize)>,
    sparse: Option<(Vec<usize>, &'d [u8], usize)>,
}
