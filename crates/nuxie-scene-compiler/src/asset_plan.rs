use std::collections::{BTreeMap, BTreeSet};

use crate::ordinary_scene_view::ordered_visible_scene_views;
use crate::text_rule::text_run_scene_views;
use crate::{
    SceneView, rive_font_asset_unique_name, rive_font_request_parts_for,
    rive_image_asset_identity_key_for, rive_image_asset_kind_for, rive_image_asset_unique_name,
    rive_image_resource_asset_key_for, rive_image_source_asset_key_for,
    rive_scene_is_icon_component, rive_scene_is_image_component,
    rive_scene_is_text_or_text_input_component, scene_view_text_color,
};

/// Canonical encoded raster extents for ordinary document View assets.
///
/// Rive Image transforms are expressed against decoded pixel dimensions, so
/// editor mounting and exact publishing must agree on one deterministic size.
/// The envelope is the view's rendered size at phone density, so a
/// full-bleed image stays sharp on a 3x screen. These constants are the floor
/// for small or unsized views: images keep enough detail for ordinary editor
/// canvases, and icons match the browser asset pipeline's icon default.
pub const ORDINARY_VIEW_IMAGE_RASTER_SIZE: f32 = 512.0;
pub const ORDINARY_VIEW_ICON_RASTER_SIZE: f32 = 96.0;
/// Device pixels per point the raster envelope provides for.
pub const ORDINARY_VIEW_RASTER_PIXEL_RATIO: f32 = 3.0;
/// Largest raster edge, matching the device texture limit.
pub const MAX_ORDINARY_VIEW_RASTER_SIZE: f32 = 4096.0;

pub fn ordinary_view_image_raster_size(scene_view: &SceneView) -> f32 {
    let floor = if rive_scene_is_icon_component(scene_view.component_type.as_deref()) {
        ORDINARY_VIEW_ICON_RASTER_SIZE
    } else {
        ORDINARY_VIEW_IMAGE_RASTER_SIZE
    };
    let rendered = scene_view.width.max(scene_view.height);
    let device = if rendered.is_finite() && rendered > 0.0 {
        (rendered * ORDINARY_VIEW_RASTER_PIXEL_RATIO).ceil()
    } else {
        0.0
    };
    device.max(floor).min(MAX_ORDINARY_VIEW_RASTER_SIZE)
}

#[derive(Debug, Clone, PartialEq)]
pub struct RiveFontAssetPlanEntry {
    pub request_key: String,
    pub family: String,
    pub weight: String,
    pub style: String,
    /// Base `FileAsset.name` stored in the authored record.
    pub record_name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RiveImageAssetPlanEntry {
    /// Stable semantic identity used for deduplication and record naming.
    pub identity_key: String,
    /// App-owned resource-catalog key used to resolve editor bytes.
    pub resource_asset_key: String,
    /// Publish-time locator (URL/data key), intentionally separate from identity.
    pub source_asset_key: String,
    pub kind: String,
    /// Base `FileAsset.name` stored in the authored record.
    pub record_name: String,
    pub target_width: f32,
    pub target_height: f32,
    pub tint_color: Option<u32>,
}

/// A retained video source. Encoded bytes and browser URLs remain host-owned;
/// the authored file records the stable source key for external resolution.
#[derive(Debug, Clone, PartialEq)]
pub struct RiveVideoAssetPlanEntry {
    pub required: bool,
    pub identity_key: String,
    pub resource_asset_key: String,
    pub source_asset_key: String,
    pub record_name: String,
}

/// The file assets already-lowered scene views draw, in first-use order, as
/// typed views for resource preflight and public publish requests. It
/// contains no compiler graph or runtime handle types.
///
/// It numbers nothing. Rive resolves every font, image and video referencer
/// against one file-asset ordinal, which the exporter assigns once over the
/// boards it actually writes; a publish reads each number back from the
/// emitted records (UNIV-6047).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RiveSceneAssetPlan {
    pub fonts: Vec<RiveFontAssetPlanEntry>,
    pub images: Vec<RiveImageAssetPlanEntry>,
    pub videos: Vec<RiveVideoAssetPlanEntry>,
    /// The font request keys each text view's runs are set in, keyed by the
    /// view's node id: which text names which face.
    pub font_requests_by_view: BTreeMap<String, BTreeSet<String>>,
    font_index_by_request_key: BTreeMap<String, usize>,
    image_index_by_identity: BTreeMap<String, usize>,
    video_index_by_identity: BTreeMap<String, usize>,
}

impl RiveSceneAssetPlan {
    pub fn font(&self, request_key: &str) -> Option<&RiveFontAssetPlanEntry> {
        self.font_index_by_request_key
            .get(request_key)
            .and_then(|index| self.fonts.get(*index))
    }

    pub fn video(&self, identity_key: &str) -> Option<&RiveVideoAssetPlanEntry> {
        self.video_index_by_identity
            .get(identity_key)
            .and_then(|index| self.videos.get(*index))
    }

    pub fn image(&self, identity_key: &str) -> Option<&RiveImageAssetPlanEntry> {
        self.image_index_by_identity
            .get(identity_key)
            .and_then(|index| self.images.get(*index))
    }
}

pub fn rive_file_asset_runtime_unique_name(record_name: &str, asset_id: u32) -> String {
    let trimmed = record_name.trim();
    let base_name = trimmed
        .rfind('.')
        .map(|index| &trimmed[..index])
        .unwrap_or(trimmed);
    format!("{base_name}-{asset_id}")
}

pub fn build_rive_scene_asset_plan(scene_views: &[SceneView]) -> RiveSceneAssetPlan {
    let mut plan = RiveSceneAssetPlan::default();

    for scene_view in ordered_visible_scene_views(scene_views) {
        if rive_scene_is_text_or_text_input_component(scene_view.component_type.as_deref()) {
            for run in text_run_scene_views(scene_view) {
                let (family, weight, style, request_key) = rive_font_request_parts_for(&run);
                plan.font_requests_by_view
                    .entry(scene_view.node_id.clone())
                    .or_default()
                    .insert(request_key.clone());
                if plan.font_index_by_request_key.contains_key(&request_key) {
                    continue;
                }
                let record_name = run
                    .font_asset_unique_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| rive_font_asset_unique_name(&request_key));
                let index = plan.fonts.len();
                plan.fonts.push(RiveFontAssetPlanEntry {
                    request_key: request_key.clone(),
                    family,
                    weight,
                    style,
                    record_name,
                });
                plan.font_index_by_request_key.insert(request_key, index);
            }
        }

        // Posters use the same image identity as ordinary image elements. Planning
        // them through the image path below prevents duplicate raster resources.
        let poster_view = if scene_view.component_type.as_deref() == Some("Video") {
            if let Some(video) = &scene_view.video {
                if let Some(asset_id) = video
                    .source
                    .as_ref()
                    .and_then(|source| source.asset_id().ok())
                {
                    let identity_key = format!("video::{asset_id}");
                    if let Some(index) = plan.video_index_by_identity.get(&identity_key) {
                        plan.videos[*index].required |= !video.optional;
                    } else {
                        let record_name = rive_image_asset_unique_name(&identity_key);
                        let index = plan.videos.len();
                        plan.videos.push(RiveVideoAssetPlanEntry {
                            required: !video.optional,
                            identity_key: identity_key.clone(),
                            resource_asset_key: asset_id.to_string(),
                            source_asset_key: format!("asset:{asset_id}"),
                            record_name,
                        });
                        plan.video_index_by_identity.insert(identity_key, index);
                    }
                }
                video
                    .poster
                    .as_ref()
                    .and_then(|source| source.asset_id().ok())
                    .map(|asset_id| SceneView {
                        artboard_id: scene_view.artboard_id.clone(),
                        node_id: scene_view.node_id.clone(),
                        component_type: Some("Image".into()),
                        picture: Some(crate::ScenePicture::Workspace(asset_id.to_string())),
                        width: scene_view.width,
                        height: scene_view.height,
                        ..SceneView::default()
                    })
            } else {
                None
            }
        } else {
            None
        };
        let scene_view = poster_view.as_ref().unwrap_or(scene_view);

        plan_ordinary_image(&mut plan, scene_view);
        // A themed icon's picture in the dark appearance (UNIV-5152).
        if let Some(dark) = crate::scene_view_dark_icon(scene_view) {
            plan_ordinary_image(&mut plan, &dark);
        }
    }

    // Fixed component image values are file assets even without an ordinary
    // Image view using them. The bridge writes a typed asset reference here.
    for asset in ordered_visible_scene_views(scene_views).into_iter()
        .filter_map(|view| view.component_instance.as_ref())
        .flat_map(|instance| &instance.initial_overrides)
        .filter_map(|value| value.value.get("assetId").and_then(serde_json::Value::as_str))
    {
        let identity_key = crate::rive_image_asset_identity_key_from_parts(Some("Image"), asset, None);
        if plan.image_index_by_identity.contains_key(&identity_key) { continue; }
        let record_name = rive_image_asset_unique_name(&identity_key);
        let index = plan.images.len();
        plan.images.push(RiveImageAssetPlanEntry {
            identity_key: identity_key.clone(),
            resource_asset_key: asset.to_string(),
            source_asset_key: format!("asset:{asset}"),
            kind: "image".into(),
            record_name,
            target_width: ORDINARY_VIEW_IMAGE_RASTER_SIZE,
            target_height: ORDINARY_VIEW_IMAGE_RASTER_SIZE,
            tint_color: None,
        });
        plan.image_index_by_identity.insert(identity_key, index);
    }
    plan
}

/// Plans `scene_view`'s picture: one file asset per image identity, sized
/// for the largest view that draws it.
fn plan_ordinary_image(plan: &mut RiveSceneAssetPlan, scene_view: &SceneView) {
    if !rive_scene_is_image_component(scene_view.component_type.as_deref()) {
        return;
    }
    let Some(identity_key) = rive_image_asset_identity_key_for(scene_view) else {
        return;
    };
    let Some(source_asset_key) = rive_image_source_asset_key_for(scene_view) else {
        return;
    };
    let Some(resource_asset_key) = rive_image_resource_asset_key_for(scene_view) else {
        return;
    };
    if let Some(existing_index) = plan.image_index_by_identity.get(&identity_key) {
        let existing = &mut plan.images[*existing_index];
        // One raster serves every ordinary view of this source, so it
        // is sized for the largest of them.
        if scene_view.artboard_id != scene_view.node_id
            && existing.target_width == existing.target_height
        {
            let raster_size = ordinary_view_image_raster_size(scene_view);
            existing.target_width = existing.target_width.max(raster_size);
            existing.target_height = existing.target_height.max(raster_size);
        }
        // A picture card can give its own address for a workspace picture.
        // Whichever view came first, the workspace's address is the one used.
        if matches!(scene_view.picture, Some(crate::ScenePicture::Workspace(_))) {
            existing.source_asset_key = source_asset_key.into_owned();
        }
        return;
    }
    let record_name = scene_view
        .image_asset_unique_name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| rive_image_asset_unique_name(&identity_key));
    let index = plan.images.len();
    let (target_width, target_height) = if scene_view.artboard_id == scene_view.node_id {
        (scene_view.width, scene_view.height)
    } else {
        let raster_size = ordinary_view_image_raster_size(scene_view);
        (raster_size, raster_size)
    };
    plan.images.push(RiveImageAssetPlanEntry {
        identity_key: identity_key.clone(),
        resource_asset_key: resource_asset_key.into_owned(),
        source_asset_key: source_asset_key.into_owned(),
        kind: rive_image_asset_kind_for(scene_view).to_string(),
        record_name,
        target_width,
        target_height,
        tint_color: rive_scene_is_icon_component(scene_view.component_type.as_deref())
            .then(|| scene_view_text_color(scene_view)),
    });
    plan.image_index_by_identity.insert(identity_key, index);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn video_sources_share_assets_and_posters_share_the_image_catalog() {
        use crate::video::{AuthoredVideo, VideoAssetSource};
        let video = |artboard: &str, source: &str, poster: &str| SceneView {
            artboard_id: artboard.into(),
            node_id: "video".into(),
            component_type: Some("Video".into()),
            video: Some(AuthoredVideo {
                source: Some(VideoAssetSource::Uri(source.into())),
                poster: Some(VideoAssetSource::Uri(poster.into())),
                ..AuthoredVideo::default()
            }),
            ..SceneView::default()
        };
        let plan = build_rive_scene_asset_plan(&[
            video("a", "asset:clip", "asset:poster"),
            video("b", "asset:clip", "asset:second-poster"),
            SceneView {
                artboard_id: "c".into(),
                node_id: "photo".into(),
                component_type: Some("Image".into()),
                picture: Some(crate::ScenePicture::Workspace("poster".into())),
                ..SceneView::default()
            },
            SceneView {
                artboard_id: "d".into(),
                node_id: "unresolved".into(),
                component_type: Some("Video".into()),
                video: Some(AuthoredVideo::default()),
                ..SceneView::default()
            },
            SceneView {
                artboard_id: "e".into(),
                node_id: "label".into(),
                component_type: Some("Text".into()),
                text_value: Some("Greeting".into()),
                ..SceneView::default()
            },
        ]);
        assert_eq!(plan.fonts.len(), 1);
        assert_eq!(plan.videos.len(), 1);
        let video = plan.video("video::clip").unwrap();
        assert_eq!(video.resource_asset_key, "clip");
        assert_eq!(video.source_asset_key, "asset:clip");
        assert_eq!(
            plan.images
                .iter()
                .map(|image| image.identity_key.as_str())
                .collect::<Vec<_>>(),
            ["image::poster", "image::second-poster"],
            "posters share the image catalog in first-use order"
        );
    }

    #[test]
    fn retained_video_delivery_is_required_if_any_reference_requires_it() {
        use crate::video::{AuthoredVideo, VideoAssetSource};
        for (optional_flags, required) in [([true, true], false), ([true, false], true), ([false, true], true)] {
            let views = optional_flags.map(|optional| SceneView {
                component_type: Some("Video".into()),
                video: Some(AuthoredVideo {
                    source: Some(VideoAssetSource::Uri("asset:clip".into())),
                    optional,
                    ..AuthoredVideo::default()
                }),
                ..SceneView::default()
            });
            let plan = build_rive_scene_asset_plan(&views);
            assert_eq!(plan.videos.len(), 1);
            assert_eq!(plan.videos[0].required, required);
        }
    }

    #[test]
    fn separates_image_identity_from_source() {
        let scene_views = vec![
            SceneView {
                artboard_id: "a".into(),
                node_id: "text-input".into(),
                component_type: Some("TextInput".into()),
                input_value: Some("Text".into()),
                font_family: Some("Inter".into()),
                font_weight: Some(json!(400)),
                ..SceneView::default()
            },
            SceneView {
                artboard_id: "b".into(),
                node_id: "image".into(),
                component_type: Some("Image".into()),
                picture: Some(crate::ScenePicture::Card {
                    asset: "asset-hero".into(),
                    address: "https://example.test/hero.png".into(),
                }),
                width: 80.0,
                height: 40.0,
                ..SceneView::default()
            },
        ];

        let plan = build_rive_scene_asset_plan(&scene_views);

        assert_eq!(plan.fonts.len(), 1);
        assert_eq!(plan.images.len(), 1);
        assert_eq!(plan.images[0].identity_key, "image::asset-hero");
        assert_eq!(plan.images[0].resource_asset_key, "asset-hero");
        assert_eq!(
            plan.images[0].source_asset_key,
            "https://example.test/hero.png"
        );
        assert_eq!(
            (plan.images[0].target_width, plan.images[0].target_height),
            (
                ORDINARY_VIEW_IMAGE_RASTER_SIZE,
                ORDINARY_VIEW_IMAGE_RASTER_SIZE,
            )
        );
    }

    #[test]
    fn ordinary_rasters_cover_the_rendered_size_at_phone_density() {
        let view = |node_id: &str, asset_key: &str, width: f32, height: f32| SceneView {
            artboard_id: "screen".into(),
            node_id: node_id.into(),
            component_type: Some("Image".into()),
            picture: Some(crate::ScenePicture::Workspace(asset_key.into())),
            width,
            height,
            ..SceneView::default()
        };
        let plan = build_rive_scene_asset_plan(&[
            view("painting", "asset-painting", 393.0, 852.0),
            view("poster", "asset-poster", 2000.0, 3000.0),
            view("unsized", "asset-unsized", 0.0, 0.0),
            view("thumb", "asset-shared", 40.0, 40.0),
            view("hero", "asset-shared", 300.0, 200.0),
        ]);
        let size = |source: &str| {
            let image = plan
                .images
                .iter()
                .find(|image| image.resource_asset_key == source)
                .expect("planned image source asset");
            (image.target_width, image.target_height)
        };
        assert_eq!(size("asset-painting"), (2556.0, 2556.0), "852 pt tall at 3x");
        assert_eq!(size("asset-poster"), (4096.0, 4096.0), "capped at the texture limit");
        assert_eq!(size("asset-unsized"), (512.0, 512.0), "unsized views keep the floor");
        assert_eq!(size("asset-shared"), (900.0, 900.0), "a shared source fits its largest view");
    }

    #[test]
    fn plans_canonical_ordinary_rasters_without_resizing_synthetic_root_images() {
        let asset_view = |artboard_id: &str,
                          node_id: &str,
                          component_type: &str,
                          asset_key: &str,
                          width: f32,
                          height: f32| SceneView {
            artboard_id: artboard_id.into(),
            node_id: node_id.into(),
            component_type: Some(component_type.into()),
            picture: Some(if component_type == "Icon" {
                crate::ScenePicture::Icon(asset_key.into())
            } else {
                crate::ScenePicture::Workspace(asset_key.into())
            }),
            width,
            height,
            ..SceneView::default()
        };
        let plan = build_rive_scene_asset_plan(&[
            asset_view("screen", "photo", "Image", "asset-photo", 80.0, 40.0),
            asset_view("screen", "star", "Icon", "lucide/star", 24.0, 24.0),
            asset_view("root-image", "root-image", "Image", "asset-root", 4.0, 2.0),
        ]);

        let dimensions = |source_asset_key: &str| {
            let image = plan
                .images
                .iter()
                .find(|image| image.resource_asset_key == source_asset_key)
                .expect("planned image source asset");
            (image.target_width, image.target_height)
        };
        assert_eq!(
            dimensions("asset-photo"),
            (
                ORDINARY_VIEW_IMAGE_RASTER_SIZE,
                ORDINARY_VIEW_IMAGE_RASTER_SIZE,
            ),
        );
        assert_eq!(
            dimensions("lucide/star"),
            (
                ORDINARY_VIEW_ICON_RASTER_SIZE,
                ORDINARY_VIEW_ICON_RASTER_SIZE,
            ),
        );
        assert_eq!(dimensions("asset-root"), (4.0, 2.0));
    }

    /// A named icon in a themed color is planned in each appearance's tint
    /// (UNIV-5152): its own picture, then the same icon in the dark value,
    /// which the `Theme` global's dark instance names.
    #[test]
    fn a_themed_icon_plans_its_dark_picture_after_its_light_one() {
        let icon = SceneView {
            artboard_id: "screen".into(),
            node_id: "tick".into(),
            component_type: Some("Icon".into()),
            picture: Some(crate::ScenePicture::Icon("lucide:check".into())),
            text_color: Some(0xff11_1111),
            theme_colors: vec![crate::SceneViewThemeColor {
                slot: crate::SceneViewThemeSlot::IconTint,
                property: "text".into(),
                light: 0xff11_1111,
                dark: 0xfff2_f2f2,
            }],
            width: 24.0,
            height: 24.0,
            ..SceneView::default()
        };
        let plan = build_rive_scene_asset_plan(std::slice::from_ref(&icon));
        let planned = plan
            .images
            .iter()
            .map(|image| (image.identity_key.as_str(), image.tint_color, image.target_width))
            .collect::<Vec<_>>();
        assert_eq!(
            planned,
            [
                ("icon::lucide:check::4279308561", Some(0xff11_1111), ORDINARY_VIEW_ICON_RASTER_SIZE),
                ("icon::lucide:check::4294111986", Some(0xfff2_f2f2), ORDINARY_VIEW_ICON_RASTER_SIZE),
            ]
        );
        let theme = crate::scene_view_theme_icon(&icon).unwrap();
        assert_eq!(theme.property, "lucide:check in text");
        assert_eq!((theme.light.as_str(), theme.dark.as_str()), (planned[0].0, planned[1].0));
        // An icon whose color has no dark value has one picture.
        let plain = SceneView {
            theme_colors: Vec::new(),
            ..icon
        };
        assert_eq!(build_rive_scene_asset_plan(&[plain]).images.len(), 1);
    }
}
