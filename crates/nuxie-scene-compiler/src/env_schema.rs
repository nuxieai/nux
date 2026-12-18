//! The device-value contract shared with the platform hosts.
use serde_json::Value;
use std::sync::LazyLock;

pub fn schema() -> &'static Value {
    static SCHEMA: LazyLock<Value> = LazyLock::new(|| {
        serde_json::from_str(include_str!("../schemas/env-schema.json"))
            .expect("the checked-in environment schema is valid JSON")
    });
    &SCHEMA
}

/// Host-owned values carried by the editor, publisher and native SDK.
pub const ENV_ON_CANVAS: &[&str] = &[
    "reduceMotion",
    "fontScale",
    "safeArea",
    "width",
    "height",
    "fold",
    "layout",
    "colorScheme",
];

/// A missing observation uses neutral numeric carriers, never a closed posture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoldEnvironment {
    pub available: bool,
    pub state: u32,
    pub open_progress: f32,
    pub fold_progress: f32,
}

impl Default for FoldEnvironment {
    fn default() -> Self {
        Self { available: false, state: 0, open_progress: 1.0, fold_progress: 0.0 }
    }
}

impl FoldEnvironment {
    /// Deterministic Play adapter. Progress is already normalized by the viewer.
    pub fn preview(progress: Option<f32>) -> Result<Self, &'static str> {
        let Some(progress) = progress else { return Ok(Self::default()); };
        if !progress.is_finite() || !(0.0..=1.0).contains(&progress) {
            return Err("opening progress must be finite and within 0…1");
        }
        Ok(Self {
            available: true,
            state: if progress == 0.0 { 2 } else if progress == 1.0 { 4 } else { 3 },
            open_progress: progress,
            fold_progress: 1.0 - progress,
        })
    }
}

/// Where a hinge splits the screen (`env.layout.split`): no split is the
/// neutral 0s every host without an observation keeps.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SplitEnvironment {
    /// 0: none; 1: the band runs top to bottom (columns); 2: side to side (rows).
    pub axis: f32,
    /// Where the band begins along the split, in the screen's points.
    pub leading: f32,
    pub gap: f32,
}

/// The catalog device Play shows an iPhone Duo's inner display as.
pub const DUO_INNER_DEVICE: &str = "iPhone Duo";

/// The band a partly open Duo's hinge reserves in Play, in points: the
/// 40-point division measured on the inner display in the 2026-10 spike
/// (plans/iphone-duo-support-and-fold-bindings-plan.md). A preview profile,
/// not a runtime constant: on iOS the band is what UIKit reports.
pub const DUO_PREVIEW_HINGE_BAND: f32 = 40.0;

impl SplitEnvironment {
    /// Play's iPhone Duo profile: while the inner display shows and the
    /// device is part way open, the hinge crosses the display's middle along
    /// its long side, which runs top to bottom when it is turned
    /// (landscape) and side to side when it is upright. Flat open, closed,
    /// another device or no fold splits nothing.
    pub fn duo_preview(fold: &FoldEnvironment, device: Option<&str>, width: f32, height: f32) -> Self {
        let partly_open = fold.available && fold.state == 3;
        if !partly_open || device != Some(DUO_INNER_DEVICE) || !(width > 0.0 && height > 0.0) {
            return Self::default();
        }
        let band = DUO_PREVIEW_HINGE_BAND;
        if width >= height {
            Self { axis: 1.0, leading: width / 2.0 - band / 2.0, gap: band }
        } else {
            Self { axis: 2.0, leading: height / 2.0 - band / 2.0, gap: band }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_progress_is_finite_complementary_and_separate_from_availability() {
        for (input, state) in [(0.0, 2), (0.70987654, 3), (1.0, 4), (0.2, 3)] {
            let fold = FoldEnvironment::preview(Some(input)).unwrap();
            assert!(fold.available);
            assert_eq!(fold.state, state);
            assert_eq!(fold.open_progress, input);
            assert_eq!(fold.open_progress + fold.fold_progress, 1.0);
        }
        assert_eq!(FoldEnvironment::preview(None).unwrap(), FoldEnvironment::default());
        let half = FoldEnvironment::preview(Some(0.5)).unwrap();
        let turned = SplitEnvironment::duo_preview(&half, Some(DUO_INNER_DEVICE), 951.0, 669.0);
        assert_eq!(turned, SplitEnvironment { axis: 1.0, leading: 455.5, gap: 40.0 });
        let upright = SplitEnvironment::duo_preview(&half, Some(DUO_INNER_DEVICE), 669.0, 951.0);
        assert_eq!(upright, SplitEnvironment { axis: 2.0, leading: 455.5, gap: 40.0 });
        for (fold, device) in [
            (FoldEnvironment::preview(Some(1.0)).unwrap(), Some(DUO_INNER_DEVICE)),
            (FoldEnvironment::preview(Some(0.0)).unwrap(), Some(DUO_INNER_DEVICE)),
            (FoldEnvironment::default(), Some(DUO_INNER_DEVICE)),
            (half, Some("iPhone Duo (Folded)")),
            (half, None),
        ] {
            assert_eq!(SplitEnvironment::duo_preview(&fold, device, 951.0, 669.0), SplitEnvironment::default());
        }
        for input in [f32::NAN, f32::INFINITY, -0.1, 1.1] {
            assert!(FoldEnvironment::preview(Some(input)).is_err());
        }
    }
}
