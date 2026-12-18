use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageBoxFit {
    Fill,
    #[default]
    Contain,
    Cover,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NormalizedImageCrop {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageBoxProjectionInput {
    pub box_width: f32,
    pub box_height: f32,
    pub intrinsic_width: f32,
    pub intrinsic_height: f32,
    pub fit: ImageBoxFit,
    pub crop: Option<NormalizedImageCrop>,
    /// Normalized Rive alignment in the inclusive range `-1..=1`.
    pub alignment_x: f32,
    /// Normalized Rive alignment in the inclusive range `-1..=1`.
    pub alignment_y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageBoxProjection {
    pub translate_x: f32,
    pub translate_y: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub rendered_width: f32,
    pub rendered_height: f32,
    pub crop: Option<NormalizedImageCrop>,
}

/// Durable root-Image dimensions before they enter Rive's `f32` geometry
/// domain. A complete positive canvas pair wins; otherwise the complete
/// intrinsic pair is the source-artboard size. Consumers must not default an
/// invalid canvas pair independently because that would make package metadata
/// disagree with the mounted and published Image artboard.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProjectdoImageDimensionsInput {
    pub canvas_width: Option<f64>,
    pub canvas_height: Option<f64>,
    pub intrinsic_width: Option<f64>,
    pub intrinsic_height: Option<f64>,
}

/// ProjectDO image resources become renderable only in the durable `ready`
/// lifecycle state. Keeping this tiny rule beside the shared image semantics
/// prevents editor mounting and publish lowering from inventing different
/// interpretations of pending/error images that retain asset metadata.
pub fn projectdo_image_status_is_ready(status: Option<&str>) -> bool {
    status == Some("ready")
}

pub fn resolve_projectdo_image_dimensions(
    input: ProjectdoImageDimensionsInput,
) -> Option<(f32, f32)> {
    let pair = |width: Option<f64>, height: Option<f64>| {
        let positive_f32 = |value: Option<f64>| {
            let value = value.filter(|value| value.is_finite() && *value > 0.0)? as f32;
            is_positive_finite(value).then_some(value)
        };
        Some((positive_f32(width)?, positive_f32(height)?))
    };
    pair(input.canvas_width, input.canvas_height)
        .or_else(|| pair(input.intrinsic_width, input.intrinsic_height))
}

pub fn normalize_image_crop(crop: NormalizedImageCrop) -> Option<NormalizedImageCrop> {
    if !crop.x.is_finite()
        || !crop.y.is_finite()
        || !crop.width.is_finite()
        || !crop.height.is_finite()
        || crop.width <= 0.0
        || crop.height <= 0.0
    {
        return None;
    }

    let x = crop.x.clamp(0.0, 1.0);
    let y = crop.y.clamp(0.0, 1.0);
    let width = crop.width.min(1.0 - x);
    let height = crop.height.min(1.0 - y);
    if width <= 0.0 || height <= 0.0 {
        return None;
    }

    let crop = NormalizedImageCrop {
        x,
        y,
        width,
        height,
    };
    ((crop.x, crop.y, crop.width, crop.height) != (0.0, 0.0, 1.0, 1.0)).then_some(crop)
}

pub fn project_image_box(input: ImageBoxProjectionInput) -> Option<ImageBoxProjection> {
    if !is_positive_finite(input.box_width)
        || !is_positive_finite(input.box_height)
        || !is_positive_finite(input.intrinsic_width)
        || !is_positive_finite(input.intrinsic_height)
    {
        return None;
    }

    let crop = input.crop.and_then(normalize_image_crop);
    let source_width = input.intrinsic_width * crop.map_or(1.0, |crop| crop.width);
    let source_height = input.intrinsic_height * crop.map_or(1.0, |crop| crop.height);
    if !is_positive_finite(source_width) || !is_positive_finite(source_height) {
        return None;
    }
    let (rendered_width, rendered_height) = match input.fit {
        ImageBoxFit::Fill => (input.box_width, input.box_height),
        ImageBoxFit::Contain => {
            let scale = (input.box_width / source_width).min(input.box_height / source_height);
            (source_width * scale, source_height * scale)
        }
        ImageBoxFit::Cover => {
            let scale = (input.box_width / source_width).max(input.box_height / source_height);
            (source_width * scale, source_height * scale)
        }
    };

    let alignment_x = normalized_alignment(input.alignment_x);
    let alignment_y = normalized_alignment(input.alignment_y);
    let translate_x = (input.box_width - rendered_width) * ((alignment_x + 1.0) * 0.5);
    let translate_y = (input.box_height - rendered_height) * ((alignment_y + 1.0) * 0.5);
    let (scale_x, scale_y) = if crop.is_some() {
        // A crop is represented by a normalized 0..1 mesh whose UVs select
        // the source rect, so the mesh itself scales directly to rendered px.
        (rendered_width, rendered_height)
    } else {
        // Plain Rive image geometry is expressed in intrinsic source pixels.
        (
            rendered_width / input.intrinsic_width,
            rendered_height / input.intrinsic_height,
        )
    };
    if !is_positive_finite(rendered_width)
        || !is_positive_finite(rendered_height)
        || !is_positive_finite(scale_x)
        || !is_positive_finite(scale_y)
        || !translate_x.is_finite()
        || !translate_y.is_finite()
    {
        return None;
    }

    Some(ImageBoxProjection {
        translate_x,
        translate_y,
        scale_x,
        scale_y,
        rendered_width,
        rendered_height,
        crop,
    })
}

fn is_positive_finite(value: f32) -> bool {
    value.is_finite() && value > 0.0
}

fn normalized_alignment(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::{
        project_image_box, projectdo_image_status_is_ready, resolve_projectdo_image_dimensions,
        ImageBoxFit, ImageBoxProjectionInput, NormalizedImageCrop, ProjectdoImageDimensionsInput,
    };

    #[test]
    fn root_image_dimensions_use_only_complete_positive_f32_pairs() {
        let dimensions = |canvas_width, canvas_height| {
            resolve_projectdo_image_dimensions(ProjectdoImageDimensionsInput {
                canvas_width,
                canvas_height,
                intrinsic_width: Some(4.0),
                intrinsic_height: Some(2.0),
            })
        };

        assert_eq!(dimensions(Some(80.0), Some(40.0)), Some((80.0, 40.0)));
        for invalid_canvas in [
            (None, None),
            (Some(-1.0), Some(40.0)),
            (Some(80.0), Some(f64::NAN)),
            (Some(1e-50), Some(40.0)),
        ] {
            assert_eq!(
                dimensions(invalid_canvas.0, invalid_canvas.1),
                Some((4.0, 2.0)),
                "canvas={invalid_canvas:?}"
            );
        }
        assert_eq!(
            resolve_projectdo_image_dimensions(ProjectdoImageDimensionsInput {
                canvas_width: None,
                canvas_height: None,
                intrinsic_width: Some(0.0),
                intrinsic_height: Some(2.0),
            }),
            None
        );
    }

    #[test]
    fn projectdo_image_readiness_is_exact_and_shared() {
        assert!(projectdo_image_status_is_ready(Some("ready")));
        for status in [
            None,
            Some("pending"),
            Some("error"),
            Some("READY"),
            Some(" ready "),
        ] {
            assert!(
                !projectdo_image_status_is_ready(status),
                "status={status:?}"
            );
        }
    }

    fn projection(fit: ImageBoxFit) -> super::ImageBoxProjection {
        project_image_box(ImageBoxProjectionInput {
            box_width: 80.0,
            box_height: 80.0,
            intrinsic_width: 4.0,
            intrinsic_height: 2.0,
            fit,
            crop: None,
            alignment_x: 0.0,
            alignment_y: 0.0,
        })
        .expect("valid image box")
    }

    #[test]
    fn projects_fill_contain_and_cover_into_source_local_geometry() {
        let fill = projection(ImageBoxFit::Fill);
        assert_eq!((fill.rendered_width, fill.rendered_height), (80.0, 80.0));
        assert_eq!((fill.translate_x, fill.translate_y), (0.0, 0.0));
        assert_eq!((fill.scale_x, fill.scale_y), (20.0, 40.0));

        let contain = projection(ImageBoxFit::Contain);
        assert_eq!(
            (contain.rendered_width, contain.rendered_height),
            (80.0, 40.0)
        );
        assert_eq!((contain.translate_x, contain.translate_y), (0.0, 20.0));
        assert_eq!((contain.scale_x, contain.scale_y), (20.0, 20.0));

        let cover = projection(ImageBoxFit::Cover);
        assert_eq!((cover.rendered_width, cover.rendered_height), (160.0, 80.0));
        assert_eq!((cover.translate_x, cover.translate_y), (-40.0, 0.0));
        assert_eq!((cover.scale_x, cover.scale_y), (40.0, 40.0));
    }

    #[test]
    fn applies_crop_to_the_source_aspect_before_projecting_the_mesh() {
        let projection = project_image_box(ImageBoxProjectionInput {
            box_width: 80.0,
            box_height: 80.0,
            intrinsic_width: 4.0,
            intrinsic_height: 2.0,
            fit: ImageBoxFit::Contain,
            crop: Some(NormalizedImageCrop {
                x: 0.5,
                y: 0.0,
                width: 0.5,
                height: 1.0,
            }),
            alignment_x: 0.0,
            alignment_y: 0.0,
        })
        .expect("valid cropped image box");

        assert_eq!(
            (projection.rendered_width, projection.rendered_height),
            (80.0, 80.0)
        );
        assert_eq!((projection.translate_x, projection.translate_y), (0.0, 0.0));
        assert_eq!((projection.scale_x, projection.scale_y), (80.0, 80.0));
        assert_eq!(
            projection.crop,
            Some(NormalizedImageCrop {
                x: 0.5,
                y: 0.0,
                width: 0.5,
                height: 1.0,
            })
        );
    }

    #[test]
    fn applies_normalized_alignment_to_the_remaining_or_overflowing_space() {
        let aligned = project_image_box(ImageBoxProjectionInput {
            box_width: 80.0,
            box_height: 80.0,
            intrinsic_width: 4.0,
            intrinsic_height: 2.0,
            fit: ImageBoxFit::Cover,
            crop: None,
            alignment_x: 1.0,
            alignment_y: -1.0,
        })
        .expect("valid aligned image box");

        assert_eq!(
            (aligned.rendered_width, aligned.rendered_height),
            (160.0, 80.0)
        );
        assert_eq!((aligned.translate_x, aligned.translate_y), (-80.0, 0.0));
    }

    #[test]
    fn rejects_non_positive_geometry_and_treats_a_full_crop_as_uncropped() {
        let invalid = project_image_box(ImageBoxProjectionInput {
            box_width: 0.0,
            box_height: 80.0,
            intrinsic_width: 4.0,
            intrinsic_height: 2.0,
            fit: ImageBoxFit::Contain,
            crop: None,
            alignment_x: 0.0,
            alignment_y: 0.0,
        });
        assert_eq!(invalid, None);

        let full_crop = project_image_box(ImageBoxProjectionInput {
            box_width: 80.0,
            box_height: 80.0,
            intrinsic_width: 4.0,
            intrinsic_height: 2.0,
            fit: ImageBoxFit::Contain,
            crop: Some(NormalizedImageCrop {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            }),
            alignment_x: 0.0,
            alignment_y: 0.0,
        })
        .expect("valid image box");
        assert_eq!(full_crop.crop, None);
        assert_eq!((full_crop.scale_x, full_crop.scale_y), (20.0, 20.0));
    }
}
