//! The numbers the plan's byte form gives each case of every small enum a
//! row holds.
//!
//! Each table is written here by hand and never taken from a case's
//! position, its discriminant or its text: the plan's types may reorder or
//! rename their cases, and the bytes stay the same. Every number starts at
//! 1; 0 is no case. A case with nothing inside goes both ways here: to its
//! number by a `match` with no wildcard, so a case another change adds
//! fails to compile here, and back by a `match` on the numbers. A case that
//! carries something has only its number here; the row's file writes it
//! with what it carries, by a `match` with no wildcard of its own.
//!
//! A number no case has reads as [`BytesError::UnknownTag`], naming the
//! table.

use super::{BytesError, TagTable};
use crate::flow::{
    ArmRoute, EntrySurface, HomeBarAppearance, Presentation, RegionKind, RootColorScheme, RouteSurface,
    StatusBarAppearance, SwipeMode, When,
};
use crate::property::{FilterPart, Keywords, ShadowPart};
use crate::tables::{Format, Home, Mode, PlanKind, Place};

/// The error for a number `table` has no case for.
#[cold]
#[inline(never)]
pub(super) fn unknown(table: TagTable, found: u8) -> BytesError {
    BytesError::UnknownTag { table, found }
}

/// A plan's kind.
pub(super) fn plan_kind(kind: PlanKind) -> u8 {
    // A new case? Give it a number here and below, then see README.md in this folder.
    match kind {
        PlanKind::Experience => 1,
        PlanKind::Server => 2,
    }
}

pub(super) fn plan_kind_of(number: u8) -> Result<PlanKind, BytesError> {
    match number {
        1 => Ok(PlanKind::Experience),
        2 => Ok(PlanKind::Server),
        found => Err(unknown(TagTable::PlanKind, found)),
    }
}

/// The form a rule holds a text to.
pub(super) fn format(format: Format) -> u8 {
    // A new case? Give it a number here and below, then see README.md in this folder.
    match format {
        Format::Email => 1,
        Format::Url => 2,
        Format::Tel => 3,
    }
}

pub(super) fn format_of(number: u8) -> Result<Format, BytesError> {
    match number {
        1 => Ok(Format::Email),
        2 => Ok(Format::Url),
        3 => Ok(Format::Tel),
        found => Err(unknown(TagTable::Format, found)),
    }
}

/// Where an action can run.
pub(super) fn home(home: Home) -> u8 {
    // A new case? Give it a number here and below, then see README.md in this folder.
    match home {
        Home::Client => 1,
        Home::Server => 2,
        Home::Either => 3,
    }
}

pub(super) fn home_of(number: u8) -> Result<Home, BytesError> {
    match number {
        1 => Ok(Home::Client),
        2 => Ok(Home::Server),
        3 => Ok(Home::Either),
        found => Err(unknown(TagTable::Home, found)),
    }
}

/// A side: where an extern runs, which side starts an entry or a task,
/// where a resource comes from.
pub(super) fn place(place: Place) -> u8 {
    // A new case? Give it a number here and below, then see README.md in this folder.
    match place {
        Place::Client => 1,
        Place::Server => 2,
    }
}

pub(super) fn place_of(number: u8) -> Result<Place, BytesError> {
    match number {
        1 => Ok(Place::Client),
        2 => Ok(Place::Server),
        found => Err(unknown(TagTable::Place, found)),
    }
}

/// What a mutation does with a second send while one is out.
pub(super) fn mode(mode: Mode) -> u8 {
    // A new case? Give it a number here and below, then see README.md in this folder.
    match mode {
        Mode::Newest => 1,
        Mode::Queue => 2,
        Mode::Parallel => 3,
    }
}

pub(super) fn mode_of(number: u8) -> Result<Mode, BytesError> {
    match number {
        1 => Ok(Mode::Newest),
        2 => Ok(Mode::Queue),
        3 => Ok(Mode::Parallel),
        found => Err(unknown(TagTable::Mode, found)),
    }
}

/// When a binding is worked out.
pub(super) fn when(when: When) -> u8 {
    // A new case? Give it a number here and below, then see README.md in this folder.
    match when {
        When::Changes => 1,
        When::EveryFrame => 2,
    }
}

pub(super) fn when_of(number: u8) -> Result<When, BytesError> {
    match number {
        1 => Ok(When::Changes),
        2 => Ok(When::EveryFrame),
        found => Err(unknown(TagTable::When, found)),
    }
}

/// The kind of a region.
pub(super) fn region_kind(kind: RegionKind) -> u8 {
    // A new case? Give it a number here and below, then see README.md in this folder.
    match kind {
        RegionKind::If => 1,
        RegionKind::Hidden => 2,
        RegionKind::Match => 3,
        RegionKind::For => 4,
        RegionKind::Use => 5,
        RegionKind::Children => 6,
    }
}

pub(super) fn region_kind_of(number: u8) -> Result<RegionKind, BytesError> {
    match number {
        1 => Ok(RegionKind::If),
        2 => Ok(RegionKind::Hidden),
        3 => Ok(RegionKind::Match),
        4 => Ok(RegionKind::For),
        5 => Ok(RegionKind::Use),
        6 => Ok(RegionKind::Children),
        found => Err(unknown(TagTable::RegionKind, found)),
    }
}

/// How an arm's content reaches the engine.
pub(super) fn arm_route(route: ArmRoute) -> u8 {
    // A new case? Give it a number here and below, then see README.md in this folder.
    match route {
        ArmRoute::File => 1,
        ArmRoute::Created => 2,
    }
}

pub(super) fn arm_route_of(number: u8) -> Result<ArmRoute, BytesError> {
    match number {
        1 => Ok(ArmRoute::File),
        2 => Ok(ArmRoute::Created),
        found => Err(unknown(TagTable::ArmRoute, found)),
    }
}

/// The words of a property that takes words.
pub(super) fn keywords(words: Keywords) -> u8 {
    // A new case? Give it a number here and below, then see README.md in this folder.
    match words {
        Keywords::Direction => 1,
        Keywords::Justify => 2,
        Keywords::Align => 3,
        Keywords::AlignSelf => 4,
        Keywords::TextAlign => 5,
        Keywords::Visibility => 6,
        Keywords::BorderStyle => 7,
        Keywords::Overflow => 8,
        Keywords::TextDecoration => 9,
        Keywords::TextOverflow => 10,
        Keywords::WhiteSpaceWrap => 11,
        Keywords::WhiteSpace => 12,
        Keywords::TextTransform => 13,
    }
}

pub(super) fn keywords_of(number: u8) -> Result<Keywords, BytesError> {
    match number {
        1 => Ok(Keywords::Direction),
        2 => Ok(Keywords::Justify),
        3 => Ok(Keywords::Align),
        4 => Ok(Keywords::AlignSelf),
        5 => Ok(Keywords::TextAlign),
        6 => Ok(Keywords::Visibility),
        7 => Ok(Keywords::BorderStyle),
        8 => Ok(Keywords::Overflow),
        9 => Ok(Keywords::TextDecoration),
        10 => Ok(Keywords::TextOverflow),
        11 => Ok(Keywords::WhiteSpaceWrap),
        12 => Ok(Keywords::WhiteSpace),
        13 => Ok(Keywords::TextTransform),
        found => Err(unknown(TagTable::Keywords, found)),
    }
}

/// One part of a `box-shadow`.
pub(super) fn shadow_part(part: ShadowPart) -> u8 {
    // A new case? Give it a number here and below, then see README.md in this folder.
    match part {
        ShadowPart::Color => 1,
        ShadowPart::OffsetX => 2,
        ShadowPart::OffsetY => 3,
        ShadowPart::Blur => 4,
        ShadowPart::Spread => 5,
    }
}

pub(super) fn shadow_part_of(number: u8) -> Result<ShadowPart, BytesError> {
    match number {
        1 => Ok(ShadowPart::Color),
        2 => Ok(ShadowPart::OffsetX),
        3 => Ok(ShadowPart::OffsetY),
        4 => Ok(ShadowPart::Blur),
        5 => Ok(ShadowPart::Spread),
        found => Err(unknown(TagTable::ShadowPart, found)),
    }
}

/// One part of a CSS `filter` or `backdrop-filter` (`BoxFilter` `61006`).
pub(super) fn filter_part(part: FilterPart) -> u8 {
    match part {
        FilterPart::Blur => 1,
        FilterPart::Brightness => 2,
        FilterPart::Contrast => 3,
        FilterPart::Saturate => 4,
        FilterPart::Grayscale => 5,
        FilterPart::HueRotate => 6,
        FilterPart::Sepia => 7,
        FilterPart::Invert => 8,
        FilterPart::DropShadowOffsetX => 9,
        FilterPart::DropShadowOffsetY => 10,
        FilterPart::DropShadowBlur => 11,
        FilterPart::DropShadowColor => 12,
        FilterPart::BackdropBlur => 13,
        FilterPart::BackdropBrightness => 14,
        FilterPart::BackdropContrast => 15,
        FilterPart::BackdropSaturate => 16,
    }
}

pub(super) fn filter_part_of(number: u8) -> Result<FilterPart, BytesError> {
    match number {
        1 => Ok(FilterPart::Blur),
        2 => Ok(FilterPart::Brightness),
        3 => Ok(FilterPart::Contrast),
        4 => Ok(FilterPart::Saturate),
        5 => Ok(FilterPart::Grayscale),
        6 => Ok(FilterPart::HueRotate),
        7 => Ok(FilterPart::Sepia),
        8 => Ok(FilterPart::Invert),
        9 => Ok(FilterPart::DropShadowOffsetX),
        10 => Ok(FilterPart::DropShadowOffsetY),
        11 => Ok(FilterPart::DropShadowBlur),
        12 => Ok(FilterPart::DropShadowColor),
        13 => Ok(FilterPart::BackdropBlur),
        14 => Ok(FilterPart::BackdropBrightness),
        15 => Ok(FilterPart::BackdropContrast),
        16 => Ok(FilterPart::BackdropSaturate),
        found => Err(unknown(TagTable::FilterPart, found)),
    }
}

/// How a route is presented.
pub(super) fn presentation(presentation: Presentation) -> u8 {
    // A new case? Give it a number here and below, then see README.md in this folder.
    match presentation {
        Presentation::Push => 1,
        Presentation::Sheet => 2,
        Presentation::Cover => 3,
        Presentation::Fade => 4,
        Presentation::None => 5,
        Presentation::Custom => 6,
    }
}

pub(super) fn presentation_of(number: u8) -> Result<Presentation, BytesError> {
    match number {
        1 => Ok(Presentation::Push),
        2 => Ok(Presentation::Sheet),
        3 => Ok(Presentation::Cover),
        4 => Ok(Presentation::Fade),
        5 => Ok(Presentation::None),
        6 => Ok(Presentation::Custom),
        found => Err(unknown(TagTable::Presentation, found)),
    }
}

/// Interactive gesture mode for a `swipe=` control.
pub(super) fn swipe_mode(mode: SwipeMode) -> u8 {
    match mode {
        SwipeMode::ContentLeft => 1,
        SwipeMode::EdgeLeft => 2,
        SwipeMode::Down => 3,
    }
}

pub(super) fn swipe_mode_of(number: u8) -> Result<SwipeMode, BytesError> {
    match number {
        1 => Ok(SwipeMode::ContentLeft),
        2 => Ok(SwipeMode::EdgeLeft),
        3 => Ok(SwipeMode::Down),
        found => Err(unknown(TagTable::SwipeMode, found)),
    }
}

/// Which surface hosts a stack route.
pub(super) fn route_surface(surface: RouteSurface) -> u8 {
    // A new case? Give it a number here and below, then see README.md in this folder.
    match surface {
        RouteSurface::Default => 1,
        RouteSurface::Web => 2,
    }
}

pub(super) fn route_surface_of(number: u8) -> Result<RouteSurface, BytesError> {
    match number {
        1 => Ok(RouteSurface::Default),
        2 => Ok(RouteSurface::Web),
        found => Err(unknown(TagTable::RouteSurface, found)),
    }
}

/// Which surface triggers an entry row.
pub(super) fn entry_surface(surface: EntrySurface) -> u8 {
    // A new case? Give it a number here and below, then see README.md in this folder.
    match surface {
        EntrySurface::Client => 1,
        EntrySurface::Server => 2,
        EntrySurface::Web => 3,
    }
}

pub(super) fn entry_surface_of(number: u8) -> Result<EntrySurface, BytesError> {
    match number {
        1 => Ok(EntrySurface::Client),
        2 => Ok(EntrySurface::Server),
        3 => Ok(EntrySurface::Web),
        found => Err(unknown(TagTable::EntrySurface, found)),
    }
}

/// The numbers of a type's cases. What a case carries follows its number
/// (`tables.rs`).
pub(super) mod type_kind {
    pub(in super::super) const NUMBER: u8 = 1;
    pub(in super::super) const BOOLEAN: u8 = 2;
    pub(in super::super) const TEXT: u8 = 3;
    pub(in super::super) const DURATION: u8 = 4;
    pub(in super::super) const MOMENT: u8 = 5;
    pub(in super::super) const ENUM: u8 = 6;
    pub(in super::super) const SHAPE: u8 = 7;
    pub(in super::super) const LIST: u8 = 8;
    pub(in super::super) const OPTIONAL: u8 = 9;
    pub(in super::super) const MAP: u8 = 10;
}

/// The numbers of a rule's kinds. What a case carries follows its number
/// (`tables.rs`).
pub(super) mod rule_kind {
    pub(in super::super) const REQUIRED: u8 = 1;
    pub(in super::super) const FORMAT: u8 = 2;
    pub(in super::super) const LEAST: u8 = 3;
    pub(in super::super) const MOST: u8 = 4;
}

/// The numbers of who answers an extern (`tables.rs`).
pub(super) mod answered_by {
    pub(in super::super) const APP: u8 = 1;
    pub(in super::super) const STEPS: u8 = 2;
    pub(in super::super) const LIBRARY: u8 = 3;
}

/// The numbers of a prop's type (`flow.rs`).
pub(super) mod prop_type {
    pub(in super::super) const VALUE: u8 = 1;
    pub(in super::super) const ACTION: u8 = 2;
}

/// The numbers of what an arm shows (`flow.rs`).
pub(super) mod shows {
    pub(in super::super) const OBJECT: u8 = 1;
    pub(in super::super) const COMPONENT: u8 = 2;
}

/// The numbers of where an element sits (`flow.rs`).
pub(super) mod element_at {
    pub(in super::super) const ARM: u8 = 1;
    pub(in super::super) const INSTANCE: u8 = 2;
    pub(in super::super) const UNDER: u8 = 3;
}

/// The numbers of an engine property's value (`flow.rs`).
pub(super) mod engine_value {
    pub(in super::super) const NUMBER: u8 = 1;
    pub(in super::super) const UNSIGNED: u8 = 2;
    pub(in super::super) const BOOL: u8 = 3;
    pub(in super::super) const COLOR: u8 = 4;
    pub(in super::super) const TEXT: u8 = 5;
    pub(in super::super) const BYTES: u8 = 6;
    pub(in super::super) const OBJECT: u8 = 7;
    pub(in super::super) const ASSET: u8 = 8;
}

/// The numbers of a value kind (`flow.rs`): the same numbers the views'
/// bytes give a target's kind.
pub(super) mod value_kind {
    pub(in super::super) const NUMBER: u8 = 1;
    pub(in super::super) const SIZE: u8 = 2;
    pub(in super::super) const UNSIGNED: u8 = 3;
    pub(in super::super) const BOOL: u8 = 4;
    pub(in super::super) const COLOR: u8 = 5;
    pub(in super::super) const FADED: u8 = 6;
    pub(in super::super) const TEXT: u8 = 7;
    pub(in super::super) const TEXT_ROLE: u8 = 8;
    pub(in super::super) const ROLE: u8 = 9;
    pub(in super::super) const ENABLABLE: u8 = 10;
    pub(in super::super) const CHECK_STATE: u8 = 11;
    pub(in super::super) const FOCUS_FLAGS: u8 = 12;
    pub(in super::super) const PLATFORM_OPACITY: u8 = 13;
    pub(in super::super) const PLATFORM_DISPLAY: u8 = 14;
    pub(in super::super) const WEIGHT: u8 = 15;
    pub(in super::super) const LINE_HEIGHT: u8 = 16;
    pub(in super::super) const SHARE: u8 = 17;
    pub(in super::super) const SIZE_KIND: u8 = 18;
    pub(in super::super) const BASIS_KIND: u8 = 19;
    pub(in super::super) const FLEX_SHRINK: u8 = 20;
    pub(in super::super) const FLEX_BASIS_LENGTH: u8 = 21;
    pub(in super::super) const LIMIT_KIND: u8 = 22;
    pub(in super::super) const INSET_KIND: u8 = 23;
    pub(in super::super) const POINTS: u8 = 24;
    pub(in super::super) const PERCENT: u8 = 25;
    pub(in super::super) const KEYWORD: u8 = 26;
    pub(in super::super) const FACE: u8 = 27;
    pub(in super::super) const FRACTION: u8 = 28;
    pub(in super::super) const GRADIENT_STOP: u8 = 29;
    pub(in super::super) const SHADOW: u8 = 30;
    pub(in super::super) const IMAGE_ASSET: u8 = 31;
    pub(in super::super) const VIDEO_ASSET: u8 = 32;
    pub(in super::super) const PLAYBACK_RATE: u8 = 33;
    pub(in super::super) const FILTER: u8 = 34;
    pub(in super::super) const FLIGHT_KEY: u8 = 35;
}

/// The numbers of what an arm gives a prop (`flow.rs`).
pub(super) mod arm_prop_fill {
    pub(in super::super) const VALUE: u8 = 1;
    pub(in super::super) const ACTION: u8 = 2;
}

/// The numbers of what a handler, an engine event or an arm's action fill
/// does (`flow.rs`).
pub(super) mod does {
    pub(in super::super) const ACTION: u8 = 1;
    pub(in super::super) const PROP: u8 = 2;
}

/// The numbers of what a route gives a prop (`flow.rs`).
pub(super) mod fill {
    pub(in super::super) const VALUE: u8 = 1;
    pub(in super::super) const ACTION: u8 = 2;
}

/// The numbers of a sheet's detent (`flow.rs`).
pub(super) mod detent {
    pub(in super::super) const MEDIUM: u8 = 1;
    pub(in super::super) const LARGE: u8 = 2;
    pub(in super::super) const POINTS: u8 = 3;
    pub(in super::super) const PERCENT: u8 = 4;
    pub(in super::super) const FIT_CONTENT: u8 = 5;
}

/// The numbers of what a swipe down does (`flow.rs`).
pub(super) mod swipe {
    pub(in super::super) const UNSAID: u8 = 1;
    pub(in super::super) const NONE: u8 = 2;
    pub(in super::super) const CONTROL: u8 = 3;
}

/// The numbers of when a swipe's control takes no press (`flow.rs`).
pub(super) mod swipe_disabled {
    pub(in super::super) const NEVER: u8 = 1;
    pub(in super::super) const ALWAYS: u8 = 2;
    pub(in super::super) const BOUND: u8 = 3;
}

/// The numbers of what starts an entry (`flow.rs`).
pub(super) mod on {
    pub(in super::super) const EVENT: u8 = 1;
    pub(in super::super) const BECOMES: u8 = 2;
    pub(in super::super) const BECOMES_NOT: u8 = 3;
    pub(in super::super) const API: u8 = 4;
    pub(in super::super) const REST: u8 = 5;
}

/// Static `status-bar=` appearance on a component's root view.
pub(super) fn status_bar_appearance(value: StatusBarAppearance) -> u8 {
    // A new case? Give it a number here and below, then see README.md in this folder.
    match value {
        StatusBarAppearance::Auto => 1,
        StatusBarAppearance::LightContent => 2,
        StatusBarAppearance::DarkContent => 3,
        StatusBarAppearance::Hidden => 4,
    }
}

pub(super) fn status_bar_appearance_of(number: u8) -> Result<StatusBarAppearance, BytesError> {
    match number {
        1 => Ok(StatusBarAppearance::Auto),
        2 => Ok(StatusBarAppearance::LightContent),
        3 => Ok(StatusBarAppearance::DarkContent),
        4 => Ok(StatusBarAppearance::Hidden),
        found => Err(unknown(TagTable::StatusBarAppearance, found)),
    }
}

/// Static `home-bar=` appearance on a component's root view.
pub(super) fn home_bar_appearance(value: HomeBarAppearance) -> u8 {
    // A new case? Give it a number here and below, then see README.md in this folder.
    match value {
        HomeBarAppearance::Auto => 1,
        HomeBarAppearance::LightContent => 2,
        HomeBarAppearance::DarkContent => 3,
        HomeBarAppearance::AutoHide => 4,
    }
}

pub(super) fn home_bar_appearance_of(number: u8) -> Result<HomeBarAppearance, BytesError> {
    match number {
        1 => Ok(HomeBarAppearance::Auto),
        2 => Ok(HomeBarAppearance::LightContent),
        3 => Ok(HomeBarAppearance::DarkContent),
        4 => Ok(HomeBarAppearance::AutoHide),
        found => Err(unknown(TagTable::HomeBarAppearance, found)),
    }
}

/// Static `color-scheme=` authored on a component's root view.
pub(super) fn root_color_scheme(value: RootColorScheme) -> u8 {
    // A new case? Give it a number here and below, then see README.md in this folder.
    match value {
        RootColorScheme::None => 1,
        RootColorScheme::Light => 2,
        RootColorScheme::Dark => 3,
    }
}

pub(super) fn root_color_scheme_of(number: u8) -> Result<RootColorScheme, BytesError> {
    match number {
        1 => Ok(RootColorScheme::None),
        2 => Ok(RootColorScheme::Light),
        3 => Ok(RootColorScheme::Dark),
        found => Err(unknown(TagTable::RootColorScheme, found)),
    }
}

/// The numbers of how often an entry may start (`flow.rs`).
pub(super) mod frequency {
    pub(in super::super) const ALWAYS: u8 = 1;
    pub(in super::super) const ONCE: u8 = 2;
    pub(in super::super) const EVERY: u8 = 3;
}

/// The numbers of when a task runs its action (`known.rs`).
pub(super) mod schedule {
    pub(in super::super) const AFTER: u8 = 1;
    pub(in super::super) const AFTER_MOMENT: u8 = 2;
    pub(in super::super) const EVERY: u8 = 3;
    pub(in super::super) const CHANGE: u8 = 4;
}

/// The numbers of which fact `since` reads (`instr.rs`).
pub(super) mod fact_ref {
    pub(in super::super) const HERE: u8 = 1;
    pub(in super::super) const CLEAR: u8 = 2;
    pub(in super::super) const HOST: u8 = 3;
    pub(in super::super) const DERIVE: u8 = 4;
}

/// The numbers of where a command-route follow object lives (`flow.rs`).
pub(super) mod follow_ref {
    pub(in super::super) const FILE: u8 = 1;
    pub(in super::super) const MADE: u8 = 2;
    pub(in super::super) const PRESENTATION: u8 = 3;
}

/// The numbers of what a command-route motion target slot names (`flow.rs`).
pub(super) mod motion_target {
    pub(in super::super) const FILE: u8 = 1;
    pub(in super::super) const MADE: u8 = 2;
    pub(in super::super) const PART: u8 = 3;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each case's number reads back as that case, no two cases share a
    /// number, and every other number reads as no case.
    fn both_ways<T: Copy + PartialEq + core::fmt::Debug>(cases: &[T], number: fn(T) -> u8, of: fn(u8) -> Result<T, BytesError>) {
        for case in cases {
            assert_eq!(of(number(*case)).ok(), Some(*case), "{case:?}");
        }
        let known = (0..=u8::MAX).filter(|n| of(*n).is_ok()).count();
        assert_eq!(known, cases.len(), "one number for each case, and no more");
        assert!(of(0).is_err(), "0 is no case");
    }

    #[test]
    fn the_code_tables_go_both_ways() {
        both_ways(&[PlanKind::Experience, PlanKind::Server], plan_kind, plan_kind_of);
        both_ways(&[Home::Client, Home::Server, Home::Either], home, home_of);
        both_ways(&Place::ALL, place, place_of);
        both_ways(&[Mode::Newest, Mode::Queue, Mode::Parallel], mode, mode_of);
        both_ways(&[When::Changes, When::EveryFrame], when, when_of);
        both_ways(
            &[RegionKind::If, RegionKind::Hidden, RegionKind::Match, RegionKind::For, RegionKind::Use, RegionKind::Children],
            region_kind,
            region_kind_of,
        );
        both_ways(&Presentation::ALL, presentation, presentation_of);
        both_ways(&SwipeMode::ALL, swipe_mode, swipe_mode_of);
        both_ways(&RouteSurface::ALL, route_surface, route_surface_of);
        both_ways(&EntrySurface::ALL, entry_surface, entry_surface_of);
        both_ways(&[ArmRoute::File, ArmRoute::Created], arm_route, arm_route_of);
        both_ways(
            &[
                Keywords::Direction,
                Keywords::Justify,
                Keywords::Align,
                Keywords::AlignSelf,
                Keywords::TextAlign,
                Keywords::Visibility,
                Keywords::BorderStyle,
                Keywords::Overflow,
                Keywords::TextDecoration,
                Keywords::TextOverflow,
                Keywords::WhiteSpaceWrap,
                Keywords::WhiteSpace,
                Keywords::TextTransform,
            ],
            keywords,
            keywords_of,
        );
        both_ways(
            &[ShadowPart::Color, ShadowPart::OffsetX, ShadowPart::OffsetY, ShadowPart::Blur, ShadowPart::Spread],
            shadow_part,
            shadow_part_of,
        );
        both_ways(&FilterPart::ALL, filter_part, filter_part_of);
        both_ways(&StatusBarAppearance::ALL, status_bar_appearance, status_bar_appearance_of);
        both_ways(&HomeBarAppearance::ALL, home_bar_appearance, home_bar_appearance_of);
        both_ways(&RootColorScheme::ALL, root_color_scheme, root_color_scheme_of);
    }
}
