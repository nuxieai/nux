//! Keys, value kinds and defaults of the CSS layout records, as
//! defs/nuxie/*.json allocate them (docs/CSS_LAYOUT.md, section 1).
//!
//! The five record types share one contiguous property band, 61000 to
//! 61107, so a key alone names its owner type and its slot.
//! `LayoutCssStyle`'s z-index keys (61099 and 61100), `BoxPaint`'s
//! percentages (61101 and 61102), `BoxBorder`'s style (61103) and
//! `LayoutCssStyle`'s `fadeOutside` and `aboveRank` (61106 and 61107) came
//! after the band filled; a
//! type's slots span from its first key to its last, and only its own keys
//! are its. 61104 and 61105 are `TextStyleCssText`'s (css_text.rs), so no
//! record here owns them.
//!
//! `LayoutCssStyle`'s `flightKey` (61108), `pressBackgroundColor` (61111), and
//! `hapticPrepare` (61114) have no numeric slot: the flight key is a uint kept
//! exact, the pressed background color is an optional 32-bit ARGB color, and
//! `hapticPrepare` is a bool kept outside the numeric slots (record.rs).
//! `visibility` (61109), `pressable` (61110), `pressOpacity` (61112) and
//! `pressScale` (61113) have slots.

/// The first and last property keys of the CSS record band.
pub const FIRST_KEY: u16 = 61000;
pub const LAST_KEY: u16 = HAPTIC_PREPARE;

pub const LAYOUT_CSS_STYLE: u16 = 61000;
pub const BOX_BORDER: u16 = 61001;
pub const BOX_GRADIENT: u16 = 61002;
pub const BOX_SHADOW: u16 = 61003;
pub const BOX_PAINT: u16 = 61004;

// LayoutCssStyle.
pub const DISPLAY: u16 = 61000;
pub const BOX_SIZING: u16 = 61001;
pub const POSITION: u16 = 61002;
pub const OVERFLOW_X: u16 = 61003;
pub const OVERFLOW_Y: u16 = 61004;
pub const DIRECTION: u16 = 61005;
pub const FLEX_DIRECTION: u16 = 61006;
pub const FLEX_WRAP: u16 = 61007;
pub const FLEX_GROW: u16 = 61008;
pub const FLEX_SHRINK: u16 = 61009;
pub const FLEX_BASIS_KIND: u16 = 61010;
pub const ALIGN_ITEMS: u16 = 61013;
pub const ALIGN_SELF: u16 = 61014;
pub const JUSTIFY_ITEMS: u16 = 61015;
pub const JUSTIFY_SELF: u16 = 61016;
pub const ALIGN_CONTENT: u16 = 61017;
pub const JUSTIFY_CONTENT: u16 = 61018;
pub const GRID_AUTO_FLOW: u16 = 61019;
pub const ASPECT_RATIO: u16 = 61020;
pub const WIDTH_KIND: u16 = 61021;
pub const HEIGHT_KIND: u16 = 61024;
pub const MIN_WIDTH_KIND: u16 = 61027;
pub const MIN_HEIGHT_KIND: u16 = 61030;
pub const MAX_WIDTH_KIND: u16 = 61033;
pub const MAX_HEIGHT_KIND: u16 = 61036;
/// Margin kind, length and percent per side: top, right, bottom, left.
pub const MARGIN_TOP_KIND: u16 = 61039;
/// Inset kind, length and percent per side: top, right, bottom, left.
pub const INSET_TOP_KIND: u16 = 61051;
/// Padding length and percent per side: top, right, bottom, left.
pub const PADDING_TOP: u16 = 61063;
/// Border widths: top, right, bottom, left.
pub const BORDER_TOP: u16 = 61071;
pub const ROW_GAP: u16 = 61075;
pub const COLUMN_GAP: u16 = 61077;
/// Radius percent parts: top left, top right, bottom right, bottom left.
pub const RADIUS_TOP_LEFT_PERCENT: u16 = 61079;

// BoxBorder, BoxGradient and BoxShadow.
pub const BORDER_SIDES: u16 = 61083;
pub const GRADIENT_ANGLE: u16 = 61084;
pub const GRADIENT_SHAPE: u16 = 61085;
pub const GRADIENT_SIZE: u16 = 61086;
pub const GRADIENT_CENTER_X: u16 = 61087;
pub const GRADIENT_CENTER_Y: u16 = 61089;
pub const GRADIENT_RADIUS_X: u16 = 61091;
pub const GRADIENT_RADIUS_Y: u16 = 61093;
pub const GRADIENT_TO_CORNER: u16 = 61095;
pub const SHADOW_SPREAD: u16 = 61096;
pub const PAINT_WIDTH: u16 = 61097;
pub const PAINT_HEIGHT: u16 = 61098;
pub const Z_INDEX_KIND: u16 = 61099;
pub const Z_INDEX: u16 = 61100;
pub const PAINT_WIDTH_PERCENT: u16 = 61101;
pub const PAINT_HEIGHT_PERCENT: u16 = 61102;
pub const BORDER_STYLE: u16 = 61103;
/// `LayoutCssStyle`'s `fadeOutside`, past the CSS text keys: where a fading
/// Screen draws the element and what it holds. 0 in the Screen's picture; 1
/// outside it, at the Screen's fade below its first flight and at its own
/// strength above it; 2 outside it, at its own strength; 3 above every row
/// of its list, at its own strength. Files carry it only as keys, and layout
/// doesn't read it (group_opacity.rs reads it).
pub const FADE_OUTSIDE: u16 = 61106;
/// `LayoutCssStyle`'s `aboveRank`: the order of elements marked 3, higher
/// above lower, equal ranks in row order and then paint order. Read from the
/// record that gives the mark. Files carry it only as keys, and layout
/// doesn't read it (group_opacity.rs reads it).
pub const ABOVE_RANK: u16 = 61107;
/// `LayoutCssStyle`'s `flightKey`, past the band: 0, or the number a step
/// unit names to fly the element in place (docs/live-moves.md, Flying in
/// place). Nonzero keys are unique on one Screen. A uint kept outside the
/// record's slots, not keyable or bindable; layout doesn't read it.
pub const FLIGHT_KEY: u16 = 61108;
/// `LayoutCssStyle`'s `visibility`, CSS's: 0 visible, 1 hidden. A hidden
/// element keeps its place, since layout doesn't read it, but is not drawn,
/// hit or read (visibility.rs). It inherits: an element with no record takes
/// its parent's value.
pub const VISIBILITY: u16 = 61109;
/// `LayoutCssStyle`'s `pressable`: 1 when the element takes presses with no
/// listener, as a bound state machine instance derives them (its press
/// groups, docs/CSS_LAYOUT.md 4.8). Not keyable or bindable; layout doesn't
/// read it.
pub const PRESSABLE: u16 = 61110;
/// `LayoutCssStyle`'s `pressBackgroundColor`: ARGB color mixed over the box's
/// background while its press group holds a pointer (UNIV-7604). Kept outside
/// the numeric slots so unset is distinct from transparent black; not keyable
/// or bindable; layout doesn't read it.
pub const PRESS_BACKGROUND_COLOR: u16 = 61111;
/// `LayoutCssStyle`'s `pressOpacity`: multiplier (0 to 1) on the box's fade
/// while its press group holds a pointer (UNIV-7604). -1 means unset; not
/// keyable or bindable; layout doesn't read it.
pub const PRESS_OPACITY: u16 = 61112;
/// `LayoutCssStyle`'s `pressScale`: multiplier (above 0) on the box's drawn
/// scale about its center while its press group holds a pointer (UNIV-7604).
/// -1 means unset; not keyable or bindable; layout doesn't read it.
pub const PRESS_SCALE: u16 = 61113;
/// `LayoutCssStyle`'s `hapticPrepare`: true when `pointer_down` on this box
/// should enqueue a deduplicated engine `Prepare` haptic pre-warm hint. Kept
/// outside the numeric slots; not keyable or bindable; layout doesn't read it.
pub const HAPTIC_PREPARE: u16 = 61114;

/// How one property is stored. Enums are `uint8` on the wire and their
/// largest valid value is given; numbers are `double` (an f32 at run time).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Field {
    Enum { max: u8, default: u8 },
    Number { default: f32 },
}

/// Description of one property in the CSS record band: its stored [`Field`]
/// and whether layout (`css_layout::style`) reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct KeySpec {
    field: Field,
    reaches_layout: bool,
}

const fn le(max: u8) -> KeySpec {
    KeySpec {
        field: Field::Enum { max, default: 0 },
        reaches_layout: true,
    }
}
const LN: KeySpec = KeySpec {
    field: Field::Number { default: 0.0 },
    reaches_layout: true,
};
const fn ln(default: f32) -> KeySpec {
    KeySpec {
        field: Field::Number { default },
        reaches_layout: true,
    }
}
const fn pe(max: u8) -> KeySpec {
    KeySpec {
        field: Field::Enum { max, default: 0 },
        reaches_layout: false,
    }
}
const PN: KeySpec = KeySpec {
    field: Field::Number { default: 0.0 },
    reaches_layout: false,
};
const fn pn(default: f32) -> KeySpec {
    KeySpec {
        field: Field::Number { default },
        reaches_layout: false,
    }
}

/// Every property of the band, in key order from [`FIRST_KEY`], with its
/// storage kind and whether layout reads it.
const KEYS: [KeySpec; (LAST_KEY - FIRST_KEY + 1) as usize] = [
    le(4),   // 61000 display
    le(1),   // 61001 boxSizing
    le(3),   // 61002 position
    le(4),   // 61003 overflowX
    le(4),   // 61004 overflowY
    le(2),   // 61005 direction
    le(3),   // 61006 flexDirection
    le(2),   // 61007 flexWrap
    LN,      // 61008 flexGrow
    ln(1.0), // 61009 flexShrink
    le(7),   // 61010 flexBasisKind
    LN,      // 61011 flexBasis
    LN,      // 61012 flexBasisPercent
    le(10),  // 61013 alignItems
    le(10),  // 61014 alignSelf
    le(10),  // 61015 justifyItems
    le(10),  // 61016 justifySelf
    le(9),   // 61017 alignContent
    le(9),   // 61018 justifyContent
    le(3),   // 61019 gridAutoFlow
    LN,      // 61020 aspectRatio
    le(7),   // 61021 widthKind
    LN,      // 61022 width
    LN,      // 61023 widthPercent
    le(7),   // 61024 heightKind
    LN,      // 61025 height
    LN,      // 61026 heightPercent
    le(2),   // 61027 minWidthKind
    LN,      // 61028 minWidth
    LN,      // 61029 minWidthPercent
    le(2),   // 61030 minHeightKind
    LN,      // 61031 minHeight
    LN,      // 61032 minHeightPercent
    le(2),   // 61033 maxWidthKind
    LN,      // 61034 maxWidth
    LN,      // 61035 maxWidthPercent
    le(2),   // 61036 maxHeightKind
    LN,      // 61037 maxHeight
    LN,      // 61038 maxHeightPercent
    le(1),   // 61039 marginTopKind
    LN,      // 61040 marginTop
    LN,      // 61041 marginTopPercent
    le(1),   // 61042 marginRightKind
    LN,      // 61043 marginRight
    LN,      // 61044 marginRightPercent
    le(1),   // 61045 marginBottomKind
    LN,      // 61046 marginBottom
    LN,      // 61047 marginBottomPercent
    le(1),   // 61048 marginLeftKind
    LN,      // 61049 marginLeft
    LN,      // 61050 marginLeftPercent
    le(1),   // 61051 insetTopKind
    LN,      // 61052 insetTop
    LN,      // 61053 insetTopPercent
    le(1),   // 61054 insetRightKind
    LN,      // 61055 insetRight
    LN,      // 61056 insetRightPercent
    le(1),   // 61057 insetBottomKind
    LN,      // 61058 insetBottom
    LN,      // 61059 insetBottomPercent
    le(1),   // 61060 insetLeftKind
    LN,      // 61061 insetLeft
    LN,      // 61062 insetLeftPercent
    LN,      // 61063 paddingTop
    LN,      // 61064 paddingTopPercent
    LN,      // 61065 paddingRight
    LN,      // 61066 paddingRightPercent
    LN,      // 61067 paddingBottom
    LN,      // 61068 paddingBottomPercent
    LN,      // 61069 paddingLeft
    LN,      // 61070 paddingLeftPercent
    LN,      // 61071 borderTop
    LN,      // 61072 borderRight
    LN,      // 61073 borderBottom
    LN,      // 61074 borderLeft
    LN,      // 61075 rowGap
    LN,      // 61076 rowGapPercent
    LN,      // 61077 columnGap
    LN,      // 61078 columnGapPercent
    PN,      // 61079 radiusTopLeftPercent
    PN,      // 61080 radiusTopRightPercent
    PN,      // 61081 radiusBottomRightPercent
    PN,      // 61082 radiusBottomLeftPercent
    KeySpec {
        field: Field::Enum {
            max: 15,
            default: 15,
        },
        reaches_layout: false,
    }, // 61083 BoxBorder sides
    pn(180.0), // 61084 BoxGradient angle
    pe(1),   // 61085 shape
    pe(4),   // 61086 size
    PN,      // 61087 centerX
    pn(50.0), // 61088 centerXPercent
    PN,      // 61089 centerY
    pn(50.0), // 61090 centerYPercent
    PN,      // 61091 radiusX
    PN,      // 61092 radiusXPercent
    PN,      // 61093 radiusY
    PN,      // 61094 radiusYPercent
    pe(4),   // 61095 toCorner
    PN,      // 61096 BoxShadow spread
    PN,      // 61097 BoxPaint width
    PN,      // 61098 height
    pe(1),   // 61099 LayoutCssStyle zIndexKind
    PN,      // 61100 zIndex
    pn(100.0), // 61101 BoxPaint widthPercent
    pn(100.0), // 61102 heightPercent
    pe(2),   // 61103 BoxBorder style
    PN,      // 61104 TextStyleCssText's: no record here owns it
    PN,      // 61105 TextStyleCssText's: no record here owns it
    PN,      // 61106 LayoutCssStyle fadeOutside
    PN,      // 61107 aboveRank
    PN,      // 61108 flightKey: no slot (record.rs keeps it apart)
    pe(1),   // 61109 visibility
    pe(1),   // 61110 pressable
    PN,      // 61111 pressBackgroundColor: no slot (record.rs keeps it apart)
    pn(-1.0), // 61112 pressOpacity (-1 unset)
    pn(-1.0), // 61113 pressScale (-1 unset)
    PN,      // 61114 hapticPrepare: no slot (kept outside numeric slots)
];

/// The type that owns `key`, and its first property key.
pub fn owner(key: u16) -> Option<(u16, u16)> {
    match key {
        61000..=61082 => Some((LAYOUT_CSS_STYLE, 61000)),
        BORDER_SIDES | BORDER_STYLE => Some((BOX_BORDER, BORDER_SIDES)),
        61084..=61095 => Some((BOX_GRADIENT, GRADIENT_ANGLE)),
        SHADOW_SPREAD => Some((BOX_SHADOW, SHADOW_SPREAD)),
        PAINT_WIDTH..=PAINT_HEIGHT | PAINT_WIDTH_PERCENT..=PAINT_HEIGHT_PERCENT => {
            Some((BOX_PAINT, PAINT_WIDTH))
        }
        Z_INDEX_KIND..=Z_INDEX
        | FADE_OUTSIDE
        | ABOVE_RANK
        | FLIGHT_KEY
        | VISIBILITY
        | PRESSABLE
        | PRESS_BACKGROUND_COLOR
        | PRESS_OPACITY
        | PRESS_SCALE
        | HAPTIC_PREPARE => Some((LAYOUT_CSS_STYLE, 61000)),
        _ => None,
    }
}

/// The property range of a record type, as (first key, count).
pub fn range(type_key: u16) -> Option<(u16, usize)> {
    match type_key {
        // Its slots span the band to `hapticPrepare`; its flight key,
        // pressed background color, and `hapticPrepare` have no numeric slot (`field`).
        LAYOUT_CSS_STYLE => Some((61000, 115)),
        // Its slots span to its style.
        BOX_BORDER => Some((BORDER_SIDES, 21)),
        BOX_GRADIENT => Some((GRADIENT_ANGLE, 12)),
        BOX_SHADOW => Some((SHADOW_SPREAD, 1)),
        // Its slots span to its percentages.
        BOX_PAINT => Some((PAINT_WIDTH, 6)),
        _ => None,
    }
}

pub fn field(key: u16) -> Option<Field> {
    owner(key)?;
    if key == FLIGHT_KEY || key == PRESS_BACKGROUND_COLOR || key == HAPTIC_PREPARE {
        return None;
    }
    KEYS.get(usize::from(key - FIRST_KEY))
        .map(|spec| spec.field)
}

/// Whether layout (`css_layout::style`) reads `key`: a set of any key where
/// this is false does not change layout and does not mark layout dirty.
pub fn reaches_layout(key: u16) -> bool {
    if owner(key).is_none()
        || key == FLIGHT_KEY
        || key == PRESS_BACKGROUND_COLOR
        || key == HAPTIC_PREPARE
    {
        return false;
    }
    KEYS.get(usize::from(key - FIRST_KEY))
        .is_some_and(|spec| spec.reaches_layout)
}

/// The registry's field id for a key: 0 for a uint (an enum), 2 for a
/// double, 3 for a color, 4 for a bool, as `CoreRegistry::property_field_id`
/// numbers them.
pub fn field_id(key: i32) -> Option<i32> {
    let key = u16::try_from(key).ok()?;
    if key == FLIGHT_KEY {
        return Some(0);
    }
    if key == PRESS_BACKGROUND_COLOR {
        return Some(3);
    }
    if key == HAPTIC_PREPARE {
        return Some(4);
    }
    match field(key)? {
        Field::Enum { .. } => Some(0),
        Field::Number { .. } => Some(2),
    }
}

pub fn default_value(key: u16) -> f32 {
    match field(key) {
        Some(Field::Enum { default, .. }) => f32::from(default),
        Some(Field::Number { default }) => default,
        None => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table is checked against the schema generated from the
    /// authoritative definition files in defs/nuxie/.
    #[test]
    fn keys_match_the_nuxie_definitions() {
        let mut seen = 0;
        for (file, type_key) in [
            ("nuxie/layout_css_style.json", LAYOUT_CSS_STYLE),
            ("nuxie/box_border.json", BOX_BORDER),
            ("nuxie/box_gradient.json", BOX_GRADIENT),
            ("nuxie/box_shadow.json", BOX_SHADOW),
            ("nuxie/box_paint.json", BOX_PAINT),
        ] {
            let definition = nux_schema::definition_by_type_key(type_key).expect(file);
            assert_eq!(definition.file, file, "{file}");
            for property in definition.properties {
                let (name, key) = (property.name, property.key.int);
                assert_eq!(owner(key).map(|(owner, _)| owner), Some(type_key), "{name}");
                if key == FLIGHT_KEY {
                    // Past the band, without a slot.
                    assert_eq!((property.declared_type, field(key)), ("uint", None));
                    assert_eq!(property.initial_value, Some("0"));
                    assert_eq!(field_id(i32::from(key)), Some(0));
                    continue;
                }
                if key == PRESS_BACKGROUND_COLOR {
                    // Kept outside numeric slots so unset is distinct from transparent.
                    assert_eq!((property.declared_type, field(key)), ("Color", None));
                    assert_eq!(property.initial_value, Some("0x00000000"));
                    assert_eq!(field_id(i32::from(key)), Some(3));
                    continue;
                }
                if key == HAPTIC_PREPARE {
                    // Kept outside numeric slots as an interaction pre-warm hint.
                    assert_eq!((property.declared_type, field(key)), ("bool", None));
                    assert_eq!(property.initial_value, Some("false"));
                    assert_eq!(field_id(i32::from(key)), Some(4));
                    continue;
                }
                let initial: f32 = property.initial_value.expect(name).parse().expect(name);
                match (property.declared_type, field(key)) {
                    ("uint8", Some(Field::Enum { default, .. })) => {
                        assert_eq!(f32::from(default), initial, "{name}")
                    }
                    ("double", Some(Field::Number { default })) => {
                        assert_eq!(default, initial, "{name}")
                    }
                    other => panic!("{name}: {other:?}"),
                }
                seen += 1;
            }
            let (first, count) = range(type_key).unwrap();
            assert!(owner(first).is_some() && owner(first + count as u16 - 1).is_some());
        }
        // Every key of the band a record here owns with a slot is one of
        // theirs: the band's keys less the CSS text record's two, the flight
        // key, pressBackgroundColor, and hapticPrepare, which have no numeric slot.
        let owned = (FIRST_KEY..=LAST_KEY)
            .filter(|&key| field(key).is_some())
            .count();
        assert_eq!(seen, owned);
        assert_eq!(owned, usize::from(LAST_KEY - FIRST_KEY + 1) - 5);
        // Layout keys are display through columnGapPercent; paint, draw-order
        // and interaction keys do not reach layout.
        for key in DISPLAY..=COLUMN_GAP + 1 {
            assert!(reaches_layout(key), "key {key} should reach layout");
        }
        for key in RADIUS_TOP_LEFT_PERCENT..=LAST_KEY {
            assert!(!reaches_layout(key), "key {key} should not reach layout");
        }
    }
}
