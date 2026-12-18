//! Authored vector paths shared by editor mounting and publication.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VectorGeometry {
    pub width: f32,
    pub height: f32,
    pub even_odd: bool,
    pub stroke_cap: u32,
    pub stroke_join: u32,
    pub contours: Vec<VectorContour>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_gradient: Option<VectorGradient>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke_gradient: Option<VectorGradient>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clips: Vec<VectorClip>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke_contours: Option<Vec<VectorContour>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VectorClip {
    pub even_odd: bool,
    pub contours: Vec<VectorContour>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VectorGradient {
    pub radial: bool,
    pub start_x: f32,
    pub start_y: f32,
    pub end_x: f32,
    pub end_y: f32,
    pub stops: Vec<VectorGradientStop>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VectorGradientStop {
    pub color: u32,
    pub position: f32,
}

impl VectorGradient {
    pub fn validate(&self) -> Result<(), &'static str> {
        if ![self.start_x, self.start_y, self.end_x, self.end_y]
            .into_iter()
            .all(f32::is_finite)
            || self.stops.len() < 2
            || self.stops.len() > 4096
            || self
                .stops
                .iter()
                .any(|stop| !stop.position.is_finite() || !(0.0..=1.0).contains(&stop.position))
            || self
                .stops
                .windows(2)
                .any(|pair| pair[0].position > pair[1].position)
        {
            return Err("Vector gradient needs finite endpoints and ordered stops within the complexity limit");
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VectorContour {
    pub closed: bool,
    pub vertices: Vec<VectorVertex>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VectorVertex {
    pub x: f32,
    pub y: f32,
    pub in_rotation: f32,
    pub in_distance: f32,
    pub out_rotation: f32,
    pub out_distance: f32,
}

impl VectorGeometry {
    pub fn validate(&self) -> Result<(), &'static str> {
        for gradient in [&self.fill_gradient, &self.stroke_gradient]
            .into_iter()
            .flatten()
        {
            gradient.validate()?;
        }
        if !self.width.is_finite()
            || !self.height.is_finite()
            || self.width <= 0.0
            || self.height <= 0.0
        {
            return Err("Vector viewport must have finite positive dimensions");
        }
        if self.stroke_cap > 2 || self.stroke_join > 2 {
            return Err("Unsupported vector stroke cap or join");
        }
        let contours: Vec<_> = self
            .contours
            .iter()
            .chain(self.stroke_contours.iter().flatten())
            .chain(self.clips.iter().flat_map(|c| &c.contours))
            .collect();
        if self.clips.len() > 64 {
            return Err("Vector clip nesting exceeds the supported limit");
        }
        let count: usize = contours.iter().map(|contour| contour.vertices.len()).sum();
        if self.contours.is_empty() || contours.len() > 1024 || count > 4096 || count == 0 {
            return Err("Vector geometry exceeds the supported path limits");
        }
        for contour in contours {
            if contour.vertices.is_empty() {
                return Err("Vector contour must contain vertices");
            }
            for vertex in &contour.vertices {
                if ![
                    vertex.x,
                    vertex.y,
                    vertex.in_rotation,
                    vertex.in_distance,
                    vertex.out_rotation,
                    vertex.out_distance,
                ]
                .into_iter()
                .all(f32::is_finite)
                    || vertex.in_distance < 0.0
                    || vertex.out_distance < 0.0
                {
                    return Err(
                        "Vector vertices must have finite coordinates and nonnegative handle lengths",
                    );
                }
            }
        }
        Ok(())
    }
}
