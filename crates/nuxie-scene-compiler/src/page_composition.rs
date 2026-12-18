//! What the page is built from: its step plans, which flights own which
//! elements, and the live-move record keys. The page is written by the
//! build's exporter (`nuxie-authoring`'s page step).

use std::collections::{BTreeMap, BTreeSet};

/// Ownership is established from every eligible match before suppressing any
/// flight. A matched ancestor on one Screen makes its descendants riders there,
/// including in other steps. Screen identities keep unrelated trees separate.
pub struct FlightOwnership<S: Ord, E: Ord> {
    matched: BTreeMap<S, BTreeSet<E>>,
}

impl<S: Ord, E: Ord> FlightOwnership<S, E> {
    pub fn new(occurrences: impl IntoIterator<Item = (S, E)>) -> Self {
        let mut matched = BTreeMap::<S, BTreeSet<E>>::new();
        for (screen, element) in occurrences {
            matched.entry(screen).or_default().insert(element);
        }
        Self { matched }
    }

    pub fn riding_parent(
        &self,
        screen: &S,
        element: &E,
        mut parent: impl FnMut(&E) -> Option<E>,
    ) -> Option<E> {
        let matched = self.matched.get(screen)?;
        let mut ancestor = parent(element);
        while let Some(element) = ancestor {
            if matched.contains(&element) {
                return Some(element);
            }
            ancestor = parent(&element);
        }
        None
    }

    pub fn flies(
        &self,
        outgoing: (&S, &E),
        incoming: (&S, &E),
        mut parent: impl FnMut(&S, &E) -> Option<E>,
    ) -> bool {
        self.riding_parent(outgoing.0, outgoing.1, |element| {
            parent(outgoing.0, element)
        })
        .is_none()
            && self
                .riding_parent(incoming.0, incoming.1, |element| {
                    parent(incoming.0, element)
                })
                .is_none()
    }
}

/// A resolved step plan. Unit and flight keys come from the walk's unit plan.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub name: String,
    pub from_artboard: String,
    pub to_artboard: String,
    pub units: Vec<StepUnit>,
    /// The step's flight timeline, as the project row names it
    /// (`{upper Screen}::step-motion::{step}:{incoming|outgoing}`), on every
    /// step with units. The page writes its index among the upper
    /// Screen's animations as the step's `flightAnimationId`.
    #[serde(default)]
    pub flight_timeline: Option<String>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepUnit {
    pub incoming_unit_key: u32,
    pub outgoing_unit_key: u32,
    pub incoming_flight_key: u32,
    pub outgoing_flight_key: u32,
    /// The zoom's rule for a two-version pair: 0 none, 1 leaving the source,
    /// 2 returning. Written only when it isn't 0.
    #[serde(default)]
    pub zoom: u32,
    /// This step flies one instance, the leaving Screen's, and lands it in
    /// the arriving Screen's place. Unset, each Screen's own copy flies and
    /// lands back in its own place.
    /// Written only when set.
    #[serde(default)]
    pub transfers: bool,
}

/// Published live-move wire keys shared by the step and animation writers.
pub mod live_move_records {
    /// A compiled flight track's key, which the file writer maps to its
    /// `LiveFlight` property.
    pub const PROGRESS: u16 = 62003;
    /// A compiled flight track's key, which the file writer maps to its
    /// `LiveFlight` property.
    pub const PATH_X: u16 = 62004;
    /// A compiled flight track's key, which the file writer maps to its
    /// `LiveFlight` property.
    pub const PATH_Y: u16 = 62005;
    /// A compiled flight track's key, which the file writer maps to its
    /// `LiveFlight` property.
    pub const FADE: u16 = 62014;
    /// A compiled flight track's key, which the file writer maps to its
    /// `LiveFlight` property.
    pub const CORNER_TOP_LEFT: u16 = 62015;
    /// A compiled flight track's key, which the file writer maps to its
    /// `LiveFlight` property.
    pub const CORNER_TOP_RIGHT: u16 = 62016;
    /// A compiled flight track's key, which the file writer maps to its
    /// `LiveFlight` property.
    pub const CORNER_BOTTOM_RIGHT: u16 = 62017;
    /// A compiled flight track's key, which the file writer maps to its
    /// `LiveFlight` property.
    pub const CORNER_BOTTOM_LEFT: u16 = 62018;
    /// A compiled flight track's key, which the file writer maps to its
    /// `LiveFlight` property.
    pub const SHADOW_ALPHA: u16 = 62019;
    /// A compiled flight track's key, which the file writer maps to its
    /// `LiveFlight` property.
    pub const SHADOW_RED: u16 = 62020;
    /// A compiled flight track's key, which the file writer maps to its
    /// `LiveFlight` property.
    pub const SHADOW_GREEN: u16 = 62021;
    /// A compiled flight track's key, which the file writer maps to its
    /// `LiveFlight` property.
    pub const SHADOW_BLUE: u16 = 62022;
    /// A compiled flight track's key, which the file writer maps to its
    /// `LiveFlight` property.
    pub const SHADOW_BLUR: u16 = 62023;
    /// A compiled flight track's key, which the file writer maps to its
    /// `LiveFlight` property.
    pub const SHADOW_OFFSET_X: u16 = 62024;
    /// A compiled flight track's key, which the file writer maps to its
    /// `LiveFlight` property.
    pub const SHADOW_OFFSET_Y: u16 = 62025;
    /// Mirrors defs/nuxie/live_step.json on runtime branch claude/live-moves.
    pub const LIVE_STEP: u16 = 62001;
    /// Mirrors defs/nuxie/live_step.json on runtime branch claude/live-moves.
    pub const STEP_NAME: u16 = 62006;
    /// Mirrors defs/nuxie/live_step.json on runtime branch claude/live-moves.
    pub const FROM_ARTBOARD: u16 = 62007;
    /// Mirrors defs/nuxie/live_step.json on runtime branch claude/live-moves.
    pub const TO_ARTBOARD: u16 = 62008;
    /// Mirrors defs/nuxie/live_step_unit.json on runtime branch claude/live-moves.
    pub const LIVE_STEP_UNIT: u16 = 62002;
    /// Mirrors defs/nuxie/live_step_unit.json on runtime branch claude/live-moves.
    pub const INCOMING_UNIT_KEY: u16 = 62009;
    /// Mirrors defs/nuxie/live_step_unit.json on runtime branch claude/live-moves.
    pub const OUTGOING_UNIT_KEY: u16 = 62010;
    /// Mirrors defs/nuxie/live_step_unit.json on runtime branch claude/live-moves.
    pub const INCOMING_FLIGHT_KEY: u16 = 62011;
    /// Mirrors defs/nuxie/live_step_unit.json on runtime branch claude/live-moves.
    pub const OUTGOING_FLIGHT_KEY: u16 = 62012;
    /// Mirrors defs/nuxie/live_step_unit.json on runtime main.
    pub const ZOOM: u16 = 62026;
    /// Mirrors defs/nuxie/live_step_unit.json in the runtime change that
    /// reads it: a bool, written only when set.
    pub const TRANSFERS: u16 = 62029;
    /// Mirrors defs/nuxie/live_step.json in the runtime change that reads
    /// it: the step's flight timeline's index among the upper Screen's
    /// animations.
    pub const FLIGHT_ANIMATION_ID: u16 = 62030;
}

#[cfg(test)]
mod tests {
    use super::FlightOwnership;
    use std::collections::BTreeMap;

    #[test]
    fn riding_uses_screen_ownership_before_any_flight_is_removed() {
        let ownership = FlightOwnership::new([
            ("a", "grand"),
            ("b", "grand"),
            ("a", "card"),
            ("c", "card"),
            ("c", "title"),
            ("d", "title"),
        ]);
        let parents = BTreeMap::from([(("a", "card"), "grand"), (("c", "title"), "card")]);
        let parent = |screen: &&str, element: &&str| parents.get(&(*screen, *element)).copied();
        assert!(ownership.flies((&"a", &"grand"), (&"b", &"grand"), parent));
        assert!(!ownership.flies((&"a", &"card"), (&"c", &"card"), parent));
        assert!(
            !ownership.flies((&"c", &"title"), (&"d", &"title"), parent),
            "C's candidate card still owns the title when A's card cannot fly"
        );
    }

    #[test]
    fn a_match_elsewhere_does_not_extract_an_unrelated_screens_parent() {
        let ownership = FlightOwnership::new([
            ("a", "card"),
            ("b", "card"),
            ("b", "title"),
            ("c", "title"),
            ("d", "title"),
        ]);
        let parent = |_: &&str, element: &&str| (*element == "title").then_some("card");
        assert!(!ownership.flies((&"b", &"title"), (&"c", &"title"), parent));
        assert!(ownership.flies((&"c", &"title"), (&"d", &"title"), parent));
    }
}
