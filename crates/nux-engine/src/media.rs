//! Flat pool for bitmap/GPU images (`MediaTable`).
//!
//! Uses `nux_kernels::css_layout::replaced::resolve_replaced_size` during Taffy
//! measurement and submits directly via `Renderer::draw_image` with CSS/Rive
//! `fit` and `alignment` transforms.

use crate::compact_map::{CompactStringU32Map, CompactU64HashMap};
use std::rc::Rc;

use nux_kernels::css_layout::replaced::resolve_replaced_size;
use nux_kernels::math::mat2d::Mat2D;
use nux_render_api::{BlendMode, ImageFilter, ImageSampler, ImageWrap, RenderImage};
use taffy::prelude::{Size, Style};
use taffy::tree::LayoutInput;

use crate::id::{ImageId, NodeIdx};
use crate::nxcb::BorrowedValue;

/// Schema type key for `Image`.
pub const TYPE_IMAGE: u16 = 100;

/// Schema property keys for `Image` (100).
pub const PROP_IMAGE_ASSET_ID: u16 = 206;
pub const PROP_IMAGE_ORIGIN_X: u16 = 380;
pub const PROP_IMAGE_ORIGIN_Y: u16 = 381;
pub const PROP_IMAGE_FIT: u16 = 974;
pub const PROP_IMAGE_ALIGNMENT_X: u16 = 975;
pub const PROP_IMAGE_ALIGNMENT_Y: u16 = 976;
pub const PROP_IMAGE_SAMPLER_FILTER: u16 = 1076;
pub const PROP_IMAGE_SAMPLER_WRAP_X: u16 = 1077;
pub const PROP_IMAGE_SAMPLER_WRAP_Y: u16 = 1078;

/// Image fit modes matching Rive/CSS `Fit` enum discriminants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ImageFit {
    Fill = 0,
    Contain = 1,
    Cover = 2,
    FitWidth = 3,
    FitHeight = 4,
    None = 5,
    ScaleDown = 6,
}

impl ImageFit {
    pub(crate) fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Contain,
            2 => Self::Cover,
            3 => Self::FitWidth,
            4 => Self::FitHeight,
            5 => Self::None,
            6 => Self::ScaleDown,
            _ => Self::Fill,
        }
    }
}

pub struct ImageEntry {
    pub alive: bool,
    pub node: NodeIdx,
    pub asset_id: u32,
    pub origin_x: f32,
    pub origin_y: f32,
    pub fit: ImageFit,
    pub alignment_x: f32,
    pub alignment_y: f32,
    pub blend_mode: BlendMode,
    pub sampler: ImageSampler,
    /// Solved layout dimensions written back by `LayoutTable` (NaN when not in layout).
    pub layout_width: f32,
    pub layout_height: f32,
}

/// Flat typed pool for `Image` nodes and decoded `RenderImage` assets.
pub struct MediaTable {
    images: Vec<ImageEntry>,
    free_images: Vec<ImageId>,
    assets: CompactU64HashMap<u32, Rc<dyn RenderImage>>,
    asset_names: CompactStringU32Map<u32>,
    asset_sizes: CompactU64HashMap<u32, (f32, f32)>,
}

impl MediaTable {
    pub fn new() -> Self {
        Self {
            images: Vec::new(),
            free_images: Vec::new(),
            assets: CompactU64HashMap::new(),
            asset_names: CompactStringU32Map::new(),
            asset_sizes: CompactU64HashMap::new(),
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.images.is_empty()
    }

    /// Look up a decoded [`RenderImage`] registered under `name` (for `ShaderInputImage`).
    pub fn render_image_by_name(&self, name: &str) -> Option<&dyn RenderImage> {
        let id = self.asset_names.get(name)?;
        self.assets.get(&id).map(|rc| rc.as_ref())
    }

    /// Look up a decoded [`RenderImage`] registered under numeric `asset_id` (for `ShaderInputImage`).
    pub fn render_image_by_asset_id(&self, asset_id: u32) -> Option<&dyn RenderImage> {
        self.assets.get(&asset_id).map(|rc| rc.as_ref())
    }

    /// Register a decoded GPU `RenderImage` under `asset_id`.
    pub fn register_image(&mut self, asset_id: u32, image: Rc<dyn RenderImage>) {
        self.assets.insert(asset_id, image);
    }

    /// Register a decoded GPU `RenderImage` under both `asset_id` and `name`
    /// so `NXCB` `BorrowedValue::Asset(name)` resolves directly to `asset_id`.
    pub fn register_named_image(
        &mut self,
        asset_id: u32,
        name: impl Into<String>,
        image: Rc<dyn RenderImage>,
    ) {
        self.register_named_image_sized(asset_id, name, image, 0.0, 0.0);
    }

    /// Register a decoded GPU `RenderImage` with optional declared intrinsic
    /// `(width, height)` override when both are finite and `> 0.0`.
    pub fn register_named_image_sized(
        &mut self,
        asset_id: u32,
        name: impl Into<String>,
        image: Rc<dyn RenderImage>,
        width: f32,
        height: f32,
    ) {
        self.assets.insert(asset_id, image);
        self.asset_names.insert(name.into(), asset_id);
        if width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0 {
            self.asset_sizes.insert(asset_id, (width, height));
        } else {
            self.asset_sizes.remove(&asset_id);
        }
    }

    /// Reserve a named image asset slot before decoded pixels arrive (or clear
    /// its decoded pixels while keeping the name registered).
    pub fn register_image_placeholder(&mut self, asset_id: u32, name: impl Into<String>) {
        self.register_image_placeholder_sized(asset_id, name, 0.0, 0.0);
    }

    /// Reserve a named image placeholder slot with declared intrinsic
    /// `(width, height)` so CSS replaced-element layout reserves its aspect
    /// ratio before decoded pixels arrive.
    pub fn register_image_placeholder_sized(
        &mut self,
        asset_id: u32,
        name: impl Into<String>,
        width: f32,
        height: f32,
    ) {
        self.assets.remove(&asset_id);
        self.asset_names.insert(name.into(), asset_id);
        if width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0 {
            self.asset_sizes.insert(asset_id, (width, height));
        } else {
            self.asset_sizes.remove(&asset_id);
        }
    }

    /// Iterate over all alive `Image` node indices in flat table order.
    pub fn live_image_nodes(&self) -> impl Iterator<Item = NodeIdx> + '_ {
        self.images
            .iter()
            .filter(|img| img.alive)
            .map(|img| img.node)
    }

    /// Resolve declared or decoded intrinsic `(width, height)` for a named image asset.
    pub fn asset_dims(&self, name: &str) -> Option<(f32, f32)> {
        let asset_id = self.asset_names.get(name)?;
        if let Some(&(w, h)) = self.asset_sizes.get(&asset_id) {
            return Some((w, h));
        }
        self.assets
            .get(&asset_id)
            .map(|ri| (ri.width() as f32, ri.height() as f32))
    }

    #[inline]
    pub fn image(&self, id: ImageId) -> Option<&ImageEntry> {
        self.images.get(id.as_usize()).filter(|img| img.alive)
    }

    #[cfg(test)]
    #[inline]
    pub(crate) fn image_mut(&mut self, id: ImageId) -> Option<&mut ImageEntry> {
        self.images.get_mut(id.as_usize()).filter(|img| img.alive)
    }

    #[inline]
    pub fn asset(&self, asset_id: u32) -> Option<&Rc<dyn RenderImage>> {
        self.assets.get(&asset_id)
    }

    pub fn alloc_image(&mut self, node: NodeIdx) -> ImageId {
        if let Some(reused) = self.free_images.pop() {
            if let Some(entry) = self.images.get_mut(reused.as_usize()) {
                entry.alive = true;
                entry.node = node;
                entry.asset_id = 0;
                entry.origin_x = 0.5;
                entry.origin_y = 0.5;
                entry.fit = ImageFit::Fill;
                entry.alignment_x = 0.0;
                entry.alignment_y = 0.0;
                entry.blend_mode = BlendMode::SrcOver;
                entry.sampler = ImageSampler::LINEAR_CLAMP;
                entry.layout_width = f32::NAN;
                entry.layout_height = f32::NAN;
            }
            reused
        } else {
            let id = ImageId(self.images.len() as u32);
            self.images.push(ImageEntry {
                alive: true,
                node,
                asset_id: 0,
                origin_x: 0.5,
                origin_y: 0.5,
                fit: ImageFit::Fill,
                alignment_x: 0.0,
                alignment_y: 0.0,
                blend_mode: BlendMode::SrcOver,
                sampler: ImageSampler::LINEAR_CLAMP,
                layout_width: f32::NAN,
                layout_height: f32::NAN,
            });
            id
        }
    }

    pub fn retire_image(&mut self, id: ImageId) {
        if let Some(entry) = self.images.get_mut(id.as_usize())
            && entry.alive
        {
            entry.alive = false;
            self.free_images.push(id);
        }
    }

    pub fn set_solved_size(&mut self, id: ImageId, width: f32, height: f32) {
        if let Some(entry) = self.images.get_mut(id.as_usize())
            && entry.alive
        {
            entry.layout_width = width;
            entry.layout_height = height;
        }
    }

    /// Write a property on an `Image` (100). Returns `true` if a layout-affecting field changed.
    pub fn set_image_property(
        &mut self,
        id: ImageId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let resolved_asset = match (property, value) {
            (PROP_IMAGE_ASSET_ID, BorrowedValue::Unsigned(v)) => Some(v),
            (PROP_IMAGE_ASSET_ID, BorrowedValue::Asset("")) => Some(u32::MAX),
            (PROP_IMAGE_ASSET_ID, BorrowedValue::Asset(name)) => self.asset_names.get(name),
            _ => None,
        };
        let Some(entry) = self.images.get_mut(id.as_usize()) else {
            return false;
        };
        if !entry.alive {
            return false;
        }
        if let Some(next) = resolved_asset {
            return if entry.asset_id != next {
                entry.asset_id = next;
                true
            } else {
                false
            };
        }
        match (property, value) {
            (PROP_IMAGE_ORIGIN_X, BorrowedValue::Number(v)) => set_f32(&mut entry.origin_x, v),
            (PROP_IMAGE_ORIGIN_Y, BorrowedValue::Number(v)) => set_f32(&mut entry.origin_y, v),
            (PROP_IMAGE_FIT, BorrowedValue::Unsigned(v)) => {
                let next = ImageFit::from_u8(v as u8);
                if entry.fit != next {
                    entry.fit = next;
                    true
                } else {
                    false
                }
            }
            (PROP_IMAGE_ALIGNMENT_X, BorrowedValue::Number(v)) => {
                set_f32(&mut entry.alignment_x, v)
            }
            (PROP_IMAGE_ALIGNMENT_Y, BorrowedValue::Number(v)) => {
                set_f32(&mut entry.alignment_y, v)
            }
            (PROP_IMAGE_SAMPLER_FILTER, BorrowedValue::Unsigned(v)) => {
                entry.sampler.filter = if v == 1 {
                    ImageFilter::Nearest
                } else {
                    ImageFilter::Bilinear
                };
                false
            }
            (PROP_IMAGE_SAMPLER_WRAP_X, BorrowedValue::Unsigned(v)) => {
                entry.sampler.wrap_x = map_wrap(v);
                false
            }
            (PROP_IMAGE_SAMPLER_WRAP_Y, BorrowedValue::Unsigned(v)) => {
                entry.sampler.wrap_y = map_wrap(v);
                false
            }
            _ => false,
        }
    }

    /// Taffy measure callback for an `Image` replaced element.
    pub fn measure_for_taffy(&self, id: ImageId, style: &Style, input: LayoutInput) -> Size<f32> {
        let natural = self
            .image(id)
            .and_then(|img| {
                if let Some(&(w, h)) = self.asset_sizes.get(&img.asset_id)
                    && w > 0.0
                    && h > 0.0
                {
                    return Some(Size {
                        width: w,
                        height: h,
                    });
                }
                self.assets.get(&img.asset_id).map(|ri| Size {
                    width: ri.width() as f32,
                    height: ri.height() as f32,
                })
            })
            .unwrap_or(Size::ZERO);
        resolve_replaced_size(style, input, natural)
    }

    /// Compute the local image placement transform inside its world box, honoring
    /// `fit`, `alignment`, and `origin`.
    pub fn draw_transform(&self, id: ImageId, world: Mat2D) -> Option<(&dyn RenderImage, Mat2D)> {
        let entry = self.image(id)?;
        let asset = self.assets.get(&entry.asset_id)?;
        let nat_w = asset.width() as f32;
        let nat_h = asset.height() as f32;
        if nat_w <= 0.0 || nat_h <= 0.0 {
            return None;
        }
        let local = if entry.layout_width.is_finite() && entry.layout_height.is_finite() {
            let box_w = entry.layout_width;
            let box_h = entry.layout_height;
            let (sx, sy) = match entry.fit {
                ImageFit::Fill => (box_w / nat_w, box_h / nat_h),
                ImageFit::Contain => {
                    let s = (box_w / nat_w).min(box_h / nat_h);
                    (s, s)
                }
                ImageFit::Cover => {
                    let s = (box_w / nat_w).max(box_h / nat_h);
                    (s, s)
                }
                ImageFit::FitWidth => {
                    let s = box_w / nat_w;
                    (s, s)
                }
                ImageFit::FitHeight => {
                    let s = box_h / nat_h;
                    (s, s)
                }
                ImageFit::None => (1.0, 1.0),
                ImageFit::ScaleDown => {
                    let s = (box_w / nat_w).min(box_h / nat_h).min(1.0);
                    (s, s)
                }
            };
            let draw_w = nat_w * sx;
            let draw_h = nat_h * sy;
            // Alignment is in [-1, 1] (0 = centered).
            let tx = (box_w - draw_w) * 0.5 * (1.0 + entry.alignment_x);
            let ty = (box_h - draw_h) * 0.5 * (1.0 + entry.alignment_y);
            Mat2D::new(sx, 0.0, 0.0, sy, tx, ty)
        } else {
            Mat2D::new(
                1.0,
                0.0,
                0.0,
                1.0,
                -entry.origin_x * nat_w,
                -entry.origin_y * nat_h,
            )
        };
        Some((asset.as_ref(), world * local))
    }
}

impl Default for MediaTable {
    fn default() -> Self {
        Self::new()
    }
}

fn map_wrap(v: u32) -> ImageWrap {
    match v {
        1 => ImageWrap::Repeat,
        2 => ImageWrap::Mirror,
        _ => ImageWrap::Clamp,
    }
}

#[inline]
fn set_f32(slot: &mut f32, value: f32) -> bool {
    if slot.to_bits() != value.to_bits() {
        *slot = value;
        true
    } else {
        false
    }
}
