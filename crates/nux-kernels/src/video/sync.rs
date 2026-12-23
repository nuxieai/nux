//! Media clock reported by platform video players.

/// Current host media time, sampled on its owning context or extrapolated from
/// a bounded fresh native timestamp. This is distinct from a decoded frame PTS.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MediaClock {
    pub generation: u64,
    pub seconds: f64,
    pub rate: f64,
    pub playing: bool,
}
