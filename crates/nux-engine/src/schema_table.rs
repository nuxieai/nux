//! Compact numeric-only schema lookup tables for `nux-engine`.
//!
//! Replaces runtime dependency on `nux-schema`'s full ~403-definition /
//! 960-property / 2,277-string reflection metadata (`~170-280 KiB`) with
//! sorted numeric arrays (~8.5 KiB total) mirroring upstream `rive-runtime`'s
//! `parentTypeKeys[]` + `CoreRegistry::objectSupportsProperty()` design.
//!
//! Exhaustively verified for 100% parity against `nux-schema` in `#[cfg(test)]`.

use crate::nxcb::BorrowedValue;
use crate::scene::{BatchProblem, DriverPropertyKind, OwnedPropertyValue};
use crate::tree::NodeKind;

const NO_PARENT: u16 = u16::MAX;
const MIXIN_OWNER_BASE: u16 = 0x8000;

const FIELD_KIND_MASK: u16 = 0x0007;
const FIELD_BOOL: u16 = 0;
const FIELD_BYTES: u16 = 1;
const FIELD_COLOR: u16 = 3;
const FIELD_DOUBLE: u16 = 4;
const FIELD_INT: u16 = 5;
const FIELD_STRING: u16 = 6;
const FIELD_UINT: u16 = 7;

const PROP_FLAG_IS_ID: u16 = 1 << 3;
const PROP_INIT_SHIFT: u32 = 4;

const INIT_NONE: u16 = 0;
const INIT_ZERO: u16 = 1;
const INIT_BOOL_TRUE: u16 = 2;
const INIT_DOUBLE_ONE: u16 = 3;
const INIT_UINT_MAX: u16 = 4;
const INIT_U32_BASE: u16 = 5;
const INIT_STR_BASE: u16 = 38;

const CREATE_OK: u8 = 0;
const CREATE_NOT_COMPONENT: u8 = 1;
const CREATE_REFUSED_NESTED_ARTBOARD: u8 = 2;
const CREATE_REFUSED_COMPONENT_LIST: u8 = 3;
const CREATE_REFUSED_KEYED_ROW_HOST: u8 = 4;
const CREATE_REFUSED_LEGACY_VM: u8 = 5;

/// Result of resolving a schema-defined stored field initializer.
pub(crate) enum StoredDefault {
    /// Property not in hierarchy or has no stored field initializer; caller may fall back.
    Missing,
    /// Property has a stored field initializer whose type does not match the requested `DriverPropertyKind`.
    KindMismatch,
    /// Matched schema default value.
    Value(OwnedPropertyValue),
}

/// Look up the [`NodeKind`] for a schema `type_key`.
#[inline]
pub(crate) fn node_kind(type_key: u16) -> Option<NodeKind> {
    let idx = DEF_TYPE_KEYS.binary_search(&type_key).ok()?;
    DEF_NODE_KINDS.get(idx).copied()
}

/// Classify a `CommandRecord::Create` type key (allowed, refused, non-component, or unknown).
pub(crate) fn classify_create_kind(kind: u16) -> Result<NodeKind, BatchProblem> {
    let Ok(idx) = DEF_TYPE_KEYS.binary_search(&kind) else {
        return Err(BatchProblem::UnknownKind(kind));
    };
    let Some(&nk) = DEF_NODE_KINDS.get(idx) else {
        return Err(BatchProblem::UnknownKind(kind));
    };
    let class = DEF_CREATE_CLASS
        .get(idx)
        .copied()
        .unwrap_or(CREATE_NOT_COMPONENT);
    match class {
        CREATE_OK => Ok(nk),
        CREATE_REFUSED_NESTED_ARTBOARD => Err(BatchProblem::RefusedKind {
            kind,
            reason: "nested artboards are not created by command",
        }),
        CREATE_REFUSED_COMPONENT_LIST => Err(BatchProblem::RefusedKind {
            kind,
            reason: "component lists are not created by command",
        }),
        CREATE_REFUSED_KEYED_ROW_HOST => Err(BatchProblem::RefusedKind {
            kind,
            reason: "keyed row hosts are not created by command",
        }),
        CREATE_REFUSED_LEGACY_VM => Err(BatchProblem::RefusedKind {
            kind,
            reason: "data binding belongs to legacy view models",
        }),
        _ => Err(BatchProblem::NotAComponent(kind)),
    }
}

/// Returns `true` if `property_key` is a schema `Id`-typed property key.
#[cfg_attr(not(test), allow(dead_code))]
#[inline]
pub(crate) fn is_id_property_key(property_key: u16) -> bool {
    let Ok(idx) = PROP_KEYS.binary_search(&property_key) else {
        return false;
    };
    PROP_META
        .get(idx)
        .is_some_and(|&meta| (meta & PROP_FLAG_IS_ID) != 0)
}

/// Resolve packed property metadata if `property_key` is defined on `type_key`,
/// any of its schema ancestors, or its runtime mixins.
pub(crate) fn property_meta_in_hierarchy(type_key: u16, property_key: u16) -> Option<u16> {
    let def_idx = DEF_TYPE_KEYS.binary_search(&type_key).ok()?;
    let prop_idx = PROP_KEYS.binary_search(&property_key).ok()?;
    let owner = *PROP_OWNERS.get(prop_idx)?;
    let owned = if owner >= MIXIN_OWNER_BASE {
        let mixin_idx = usize::from(owner & !MIXIN_OWNER_BASE);
        let def_u16 = u16::try_from(def_idx).ok()?;
        MIXIN_HOSTS
            .get(mixin_idx)
            .is_some_and(|hosts| hosts.contains(&def_u16))
    } else {
        let target = usize::from(owner);
        let mut cur = def_idx;
        let mut found = false;
        for _ in 0..DEF_PARENTS.len() {
            if cur == target {
                found = true;
                break;
            }
            let next = *DEF_PARENTS.get(cur)?;
            if next == NO_PARENT {
                break;
            }
            cur = usize::from(next);
        }
        found
    };
    owned.then(|| PROP_META.get(prop_idx).copied()).flatten()
}

/// Returns `true` if `value` matches the field kind encoded in `meta`.
#[inline]
pub(crate) fn value_fits_meta(meta: u16, value: &BorrowedValue<'_>) -> bool {
    let kind = meta & FIELD_KIND_MASK;
    match value {
        BorrowedValue::Number(_) => kind == FIELD_DOUBLE,
        BorrowedValue::Unsigned(_) => kind == FIELD_UINT || kind == FIELD_INT,
        BorrowedValue::Bool(_) => kind == FIELD_BOOL,
        BorrowedValue::Color(_) => kind == FIELD_COLOR,
        BorrowedValue::Text(_) => kind == FIELD_STRING,
        BorrowedValue::Bytes(_) => kind == FIELD_BYTES,
        BorrowedValue::Id(_) => (meta & PROP_FLAG_IS_ID) != 0 || kind == FIELD_UINT,
        BorrowedValue::Asset(_) => kind == FIELD_UINT,
    }
}

/// Look up the schema-defined stored field initializer for `(type_key, property)`.
pub(crate) fn stored_default_property_value(
    type_key: u16,
    property: u16,
    kind: DriverPropertyKind,
) -> StoredDefault {
    let Some(meta) = property_meta_in_hierarchy(type_key, property) else {
        return StoredDefault::Missing;
    };
    let init_tag = meta >> PROP_INIT_SHIFT;
    if init_tag == INIT_NONE {
        return StoredDefault::Missing;
    }
    let field_kind = meta & FIELD_KIND_MASK;
    match init_tag {
        INIT_ZERO => match (kind, field_kind) {
            (DriverPropertyKind::Number, FIELD_DOUBLE) => {
                StoredDefault::Value(OwnedPropertyValue::Number(0.0))
            }
            (DriverPropertyKind::Unsigned, FIELD_UINT | FIELD_INT) => {
                StoredDefault::Value(OwnedPropertyValue::Unsigned(0))
            }
            (DriverPropertyKind::Bool, FIELD_BOOL) => {
                StoredDefault::Value(OwnedPropertyValue::Bool(false))
            }
            (DriverPropertyKind::Color, FIELD_COLOR) => {
                StoredDefault::Value(OwnedPropertyValue::Color(0))
            }
            (DriverPropertyKind::Text, FIELD_STRING) => {
                StoredDefault::Value(OwnedPropertyValue::Text(String::new()))
            }
            _ => StoredDefault::KindMismatch,
        },
        INIT_BOOL_TRUE => match (kind, field_kind) {
            (DriverPropertyKind::Bool, FIELD_BOOL) => {
                StoredDefault::Value(OwnedPropertyValue::Bool(true))
            }
            _ => StoredDefault::KindMismatch,
        },
        INIT_DOUBLE_ONE => match (kind, field_kind) {
            (DriverPropertyKind::Number, FIELD_DOUBLE) => {
                StoredDefault::Value(OwnedPropertyValue::Number(1.0))
            }
            _ => StoredDefault::KindMismatch,
        },
        INIT_UINT_MAX => match (kind, field_kind) {
            (DriverPropertyKind::Unsigned, FIELD_UINT | FIELD_INT) => {
                StoredDefault::Value(OwnedPropertyValue::Unsigned(u32::MAX))
            }
            _ => StoredDefault::KindMismatch,
        },
        tag if tag >= INIT_STR_BASE => {
            let Some(idx) = tag.checked_sub(INIT_STR_BASE).map(usize::from) else {
                return StoredDefault::KindMismatch;
            };
            let Some(&s) = INIT_STR_POOL.get(idx) else {
                return StoredDefault::KindMismatch;
            };
            match (kind, field_kind) {
                (DriverPropertyKind::Text, FIELD_STRING) => {
                    StoredDefault::Value(OwnedPropertyValue::Text(s.to_owned()))
                }
                _ => StoredDefault::KindMismatch,
            }
        }
        tag => {
            let Some(idx) = tag.checked_sub(INIT_U32_BASE).map(usize::from) else {
                return StoredDefault::KindMismatch;
            };
            let Some(&bits) = INIT_U32_POOL.get(idx) else {
                return StoredDefault::KindMismatch;
            };
            match (kind, field_kind) {
                (DriverPropertyKind::Number, FIELD_DOUBLE) => {
                    StoredDefault::Value(OwnedPropertyValue::Number(f32::from_bits(bits)))
                }
                (DriverPropertyKind::Unsigned, FIELD_UINT | FIELD_INT) => {
                    StoredDefault::Value(OwnedPropertyValue::Unsigned(bits))
                }
                (DriverPropertyKind::Color, FIELD_COLOR) => {
                    StoredDefault::Value(OwnedPropertyValue::Color(bits))
                }
                _ => StoredDefault::KindMismatch,
            }
        }
    }
}

static DEF_TYPE_KEYS: [u16; 403] = [
    1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26,
    27, 28, 29, 30, 31, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52,
    53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76,
    77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 92, 93, 95, 96, 97, 98, 99, 100,
    103, 104, 105, 106, 107, 108, 109, 110, 111, 113, 114, 115, 116, 117, 118, 121, 122, 123, 124,
    125, 126, 127, 128, 129, 130, 131, 134, 135, 136, 137, 138, 139, 141, 142, 144, 145, 147, 148,
    153, 154, 155, 156, 157, 158, 159, 160, 161, 162, 163, 164, 165, 167, 168, 169, 170, 171, 174,
    175, 176, 177, 406, 407, 409, 420, 422, 426, 427, 428, 429, 430, 431, 432, 433, 434, 435, 436,
    437, 438, 439, 440, 441, 442, 443, 444, 445, 446, 447, 448, 449, 450, 451, 452, 471, 472, 473,
    474, 475, 476, 477, 478, 479, 480, 481, 482, 483, 484, 485, 486, 487, 488, 489, 490, 491, 492,
    493, 494, 495, 496, 497, 498, 499, 500, 501, 502, 503, 504, 505, 506, 507, 508, 509, 510, 511,
    512, 513, 514, 515, 516, 517, 519, 520, 521, 522, 523, 524, 525, 527, 528, 529, 530, 531, 532,
    533, 534, 535, 536, 537, 538, 539, 540, 541, 542, 543, 544, 545, 546, 547, 548, 559, 563, 564,
    565, 566, 567, 568, 569, 570, 571, 572, 573, 574, 575, 584, 585, 586, 587, 588, 590, 591, 592,
    593, 596, 597, 598, 599, 601, 602, 603, 606, 611, 612, 613, 614, 615, 616, 617, 618, 619, 620,
    621, 625, 626, 627, 629, 630, 631, 637, 640, 642, 643, 644, 645, 646, 647, 648, 649, 652, 653,
    654, 658, 659, 660, 662, 663, 664, 665, 666, 667, 668, 669, 670, 671, 672, 970, 971, 972, 973,
    974, 1034, 1035, 1037, 1038, 1039, 1043, 1044, 1056, 1057, 1058, 1066, 1067, 1068, 1069, 1071,
    1089, 1100, 1101, 60000, 60001, 60002, 60003, 60004, 60005, 60006, 60007, 60008, 60009, 60010,
    61000, 61001, 61002, 61003, 61004, 61005, 61006, 62001, 62002, 62003, 63000, 63001, 63002,
    63003, 63004, 63005, 63006, 63007, 63008, 63009, 63010, 63011, 63012, 63013, 63014, 63100,
    63101, 63102, 63103,
];

static DEF_PARENTS: [u16; 403] = [
    159, 35, 12, 14, 13, 33, 14, 14, NO_PARENT, NO_PARENT, 9, 1, 1, 101, 11, 305, 21, 9, 9, 20, 10,
    10, NO_PARENT, 20, NO_PARENT, NO_PARENT, NO_PARENT, 128, NO_PARENT, 151, 26, 33, 33, 13, 151,
    88, 35, 36, 37, 9, 10, 9, 9, 42, 9, 9, 10, 151, 14, 48, 26, NO_PARENT, 51, 52, 51, 52, 52, 63,
    132, 57, 57, 57, 63, NO_PARENT, 194, 64, 64, 66, 66, 57, 69, NO_PARENT, 71, 243, 71, 62, 9, 76,
    77, 77, 87, 151, 87, 82, 83, 83, 82, 77, 10, 12, 10, 90, 93, 90, 93, NO_PARENT, 12, 95, 97, 98,
    NO_PARENT, 10, 101, 10, 294, 102, 9, 325, 109, 116, 109, 109, 9, 112, 112, 112, NO_PARENT, 116,
    148, 264, 148, 148, 119, 12, 9, 9, 276, 128, 154, 97, 151, 9, 57, 1, 9, NO_PARENT, 9, 326,
    NO_PARENT, 138, 10, 10, 9, 142, 143, 9, 9, 87, 9, 116, 300, 28, 28, 154, NO_PARENT, 138, 206,
    161, 119, 12, 352, 97, 164, NO_PARENT, 9, NO_PARENT, 165, 166, 164, 164, 166, 165, 166, 10,
    228, 227, 166, 164, 164, 166, 164, NO_PARENT, NO_PARENT, 182, 166, 164, 151, 89, 89, 8, 8, 8,
    8, 8, NO_PARENT, NO_PARENT, 195, 196, 195, 198, 194, 198, 198, 292, 198, 116, NO_PARENT, 206,
    206, 9, 9, 10, 210, 210, 196, 200, NO_PARENT, 206, 234, 164, 166, 270, 206, 198, 10, 9, 1, 166,
    NO_PARENT, 227, 228, 12, 218, 218, 206, 234, 206, 76, 237, 237, 9, 240, 240, 69, 243, 341, 206,
    206, 206, 10, 206, 206, 206, NO_PARENT, 253, 253, 255, 253, 255, 253, 255, 253, 142, 262, 10,
    12, 166, 266, 164, 268, 8, 206, 12, 12, 273, 273, 361, 273, 273, 166, 279, 164, 281, 288, 8,
    206, 148, 195, 8, 288, 166, 164, 198, 292, 12, 9, 118, 148, 148, 300, NO_PARENT, 148, 206, 298,
    305, 11, 148, 147, 286, 121, 206, 292, 120, 294, 10, 97, NO_PARENT, 9, 10, 116, 194, 9, 97,
    338, 9, 51, NO_PARENT, 326, 326, 288, NO_PARENT, 330, 326, 326, 196, 9, 326, 330, 116, 338,
    341, 97, 154, 326, 330, 279, 281, 338, 200, 9, 279, 281, 9, 352, 9, 353, 151, 9, 10, 97, 21,
    10, 361, 98, 96, 9, 9, 154, 9, 9, 9, 148, 148, 28, 9, 9, 9, 9, 9, 9, 9, 10, 10, 10, 12, 9, 9,
    148, 148, 148, 148, 148, 148, 148, 148, 148, 9, 97, 12, 12, 9, 148, 148,
];

static DEF_NODE_KINDS: [NodeKind; 403] = [
    NodeKind::Root,
    NodeKind::Node,
    NodeKind::Shape,
    NodeKind::Path,
    NodeKind::PathVertex,
    NodeKind::PathVertex,
    NodeKind::Path,
    NodeKind::Path,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Path,
    NodeKind::Node,
    NodeKind::PathVertex,
    NodeKind::Path,
    NodeKind::Path,
    NodeKind::Gradient,
    NodeKind::PaintColor,
    NodeKind::GradientStop,
    NodeKind::Paint,
    NodeKind::Paint,
    NodeKind::Gradient,
    NodeKind::Other,
    NodeKind::Paint,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::PathVertex,
    NodeKind::PathVertex,
    NodeKind::PathVertex,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Bone,
    NodeKind::Bone,
    NodeKind::Clip,
    NodeKind::Skin,
    NodeKind::Tendon,
    NodeKind::Weight,
    NodeKind::Weight,
    NodeKind::TrimPath,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Path,
    NodeKind::Path,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Constraint,
    NodeKind::Other,
    NodeKind::Constraint,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Node,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Image,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Node,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Text,
    NodeKind::TextRun,
    NodeKind::Other,
    NodeKind::TextStyle,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::TextStyleAxis,
    NodeKind::Other,
    NodeKind::Node,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::TextModifierRange,
    NodeKind::TextModifierGroup,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::TextStyleFeature,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Box,
    NodeKind::LayoutStyle,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Node,
    NodeKind::Node,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::DashPath,
    NodeKind::Dash,
    NodeKind::Node,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Node,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::DraggableConstraint,
    NodeKind::ScrollConstraint,
    NodeKind::DraggableConstraint,
    NodeKind::Other,
    NodeKind::ScrollPhysics,
    NodeKind::ScrollPhysics,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Feather,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Node,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::TextInput,
    NodeKind::Node,
    NodeKind::TextInputCursor,
    NodeKind::TextInputText,
    NodeKind::TextStyle,
    NodeKind::TextInputSelection,
    NodeKind::Node,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::ScriptedDrawable,
    NodeKind::Other,
    NodeKind::ScriptInput,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::ScriptInput,
    NodeKind::Path,
    NodeKind::Path,
    NodeKind::ScriptInput,
    NodeKind::Other,
    NodeKind::ScriptInput,
    NodeKind::ScriptInput,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::ScriptInput,
    NodeKind::ScriptedLayout,
    NodeKind::ScriptedPathEffect,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::ScriptedTransition,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::FocusData,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::SemanticData,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::ScriptedInterpolator,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::ComponentOrigin,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::LayoutParticipant,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Gradient,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::Video,
    NodeKind::TextDecoration,
    NodeKind::Other,
    NodeKind::Other,
    NodeKind::PropertyTransition,
    NodeKind::Other,
    NodeKind::DraggableConstraint,
    NodeKind::ScriptInput,
    NodeKind::ScriptInput,
    NodeKind::Other,
    NodeKind::CssStyle,
    NodeKind::BoxBorder,
    NodeKind::BoxGradient,
    NodeKind::BoxShadow,
    NodeKind::Other,
    NodeKind::TextCssText,
    NodeKind::BoxFilter,
    NodeKind::LiveStep,
    NodeKind::LiveStepUnit,
    NodeKind::LiveFlight,
    NodeKind::ShaderDrawable,
    NodeKind::ShaderEffect,
    NodeKind::ShaderPaint,
    NodeKind::ShaderInput,
    NodeKind::ShaderInput,
    NodeKind::ShaderInput,
    NodeKind::ShaderInput,
    NodeKind::ShaderInput,
    NodeKind::ShaderInput,
    NodeKind::ShaderInput,
    NodeKind::ShaderInput,
    NodeKind::ShaderInput,
    NodeKind::ShaderPass,
    NodeKind::Other,
    NodeKind::Model3d,
    NodeKind::Scene3d,
    NodeKind::Scene3dEventSlot,
    NodeKind::ScriptInput,
    NodeKind::ScriptInput,
];

static DEF_CREATE_CLASS: [u8; 403] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 1, 1, 1, 1, 1, 1, 0,
    0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 1,
    0, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 0, 0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1,
    1, 1, 1, 0, 1, 0, 0, 1, 0, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 5, 1, 0, 0,
    0, 1, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 1, 5, 5, 5, 5, 5, 5, 1, 5, 5, 5, 5, 1, 2, 2, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 5, 5, 5, 0, 0, 0, 0, 0, 1, 1, 1, 5, 5, 5, 5, 1, 5, 1,
    0, 0, 0, 5, 1, 5, 1, 0, 5, 5, 5, 5, 5, 0, 0, 0, 0, 0, 0, 1, 1, 1, 5, 5, 5, 0, 5, 5, 5, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 0, 0, 0, 3, 5, 5, 5, 5, 1, 5, 0, 0, 0, 0, 0, 0, 0, 5, 5, 5, 5, 1, 1, 5, 0, 1,
    1, 1, 5, 5, 1, 1, 0, 0, 0, 0, 0, 1, 1, 0, 5, 0, 0, 0, 0, 0, 0, 0, 5, 1, 0, 0, 0, 1, 1, 0, 0, 1,
    0, 0, 1, 1, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 1, 1, 1, 1, 1, 1, 0, 1, 1, 5, 5, 1, 1, 0, 5, 5,
    0, 0, 0, 0, 1, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0,
];

static MIXIN_HOSTS: [&[u16]; 1] = [&[17, 18]];

static PROP_KEYS: [u16; 966] = [
    4, 5, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 20, 21, 23, 24, 25, 26, 31, 32, 33, 34, 35,
    37, 38, 39, 40, 41, 42, 46, 47, 48, 49, 50, 51, 53, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64, 65,
    66, 67, 68, 69, 70, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 92, 93, 94, 95, 96, 97,
    98, 99, 100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 112, 113, 114, 115, 116,
    117, 118, 119, 120, 121, 122, 123, 124, 125, 126, 127, 128, 129, 136, 138, 140, 141, 149, 151,
    152, 155, 156, 157, 158, 160, 161, 162, 163, 164, 165, 166, 167, 168, 171, 172, 173, 174, 175,
    177, 178, 179, 180, 181, 182, 183, 184, 185, 186, 187, 188, 189, 190, 191, 192, 193, 194, 195,
    196, 197, 198, 199, 200, 201, 202, 203, 204, 206, 207, 208, 210, 212, 215, 216, 218, 221, 222,
    223, 224, 225, 227, 228, 229, 236, 237, 238, 239, 240, 243, 245, 246, 248, 249, 268, 269, 270,
    271, 272, 273, 274, 279, 280, 281, 284, 285, 286, 287, 288, 289, 292, 296, 297, 298, 299, 300,
    301, 302, 303, 304, 305, 306, 307, 308, 312, 313, 315, 316, 317, 318, 319, 320, 321, 322, 323,
    324, 325, 326, 327, 328, 329, 330, 331, 332, 333, 334, 335, 336, 337, 338, 339, 340, 349, 350,
    356, 357, 359, 362, 363, 364, 365, 366, 367, 368, 369, 370, 371, 372, 373, 376, 377, 378, 380,
    381, 389, 390, 392, 393, 395, 399, 400, 401, 405, 406, 407, 408, 410, 411, 412, 414, 415, 416,
    417, 418, 419, 420, 446, 447, 448, 449, 450, 451, 452, 453, 454, 455, 456, 457, 458, 459, 460,
    461, 462, 463, 464, 465, 466, 467, 468, 470, 481, 482, 483, 485, 486, 487, 489, 490, 493, 494,
    498, 499, 500, 501, 502, 503, 504, 505, 506, 507, 508, 509, 510, 511, 512, 513, 514, 515, 516,
    517, 518, 519, 523, 524, 530, 535, 536, 537, 538, 541, 546, 549, 550, 554, 555, 557, 560, 561,
    565, 566, 572, 574, 575, 577, 578, 579, 582, 583, 586, 587, 588, 589, 590, 591, 592, 593, 596,
    597, 598, 599, 604, 605, 606, 607, 608, 609, 610, 611, 612, 613, 614, 615, 616, 617, 618, 619,
    620, 621, 622, 623, 624, 625, 626, 627, 628, 629, 630, 631, 632, 634, 635, 636, 637, 638, 639,
    640, 641, 642, 643, 644, 645, 647, 650, 651, 652, 653, 654, 655, 656, 660, 662, 663, 664, 665,
    666, 667, 668, 669, 672, 673, 675, 676, 677, 679, 681, 682, 683, 685, 686, 687, 689, 690, 691,
    692, 693, 697, 698, 699, 700, 703, 705, 706, 707, 708, 709, 711, 713, 714, 715, 716, 717, 718,
    719, 722, 724, 725, 726, 727, 728, 729, 730, 731, 734, 743, 744, 745, 746, 747, 748, 749, 750,
    751, 752, 756, 757, 758, 759, 760, 761, 762, 763, 764, 765, 766, 770, 775, 776, 777, 778, 779,
    781, 782, 783, 784, 785, 786, 800, 806, 807, 808, 809, 810, 811, 814, 816, 817, 818, 823, 824,
    835, 836, 846, 848, 850, 851, 856, 858, 859, 860, 861, 862, 863, 864, 865, 866, 868, 869, 870,
    871, 872, 873, 874, 875, 876, 887, 888, 889, 891, 892, 893, 894, 895, 907, 908, 911, 912, 914,
    920, 921, 922, 926, 930, 931, 932, 934, 935, 952, 953, 954, 955, 956, 957, 962, 963, 965, 966,
    971, 972, 973, 974, 975, 976, 977, 978, 979, 980, 981, 982, 983, 984, 985, 986, 987, 988, 989,
    990, 991, 992, 993, 994, 995, 996, 997, 998, 1000, 1001, 1002, 1003, 1004, 1005, 1006, 1007,
    1008, 1009, 1010, 1011, 1014, 1015, 1016, 1018, 1019, 1020, 1021, 1022, 1023, 1024, 1025, 1026,
    1027, 1028, 1029, 1033, 1040, 1041, 1045, 1046, 1047, 1048, 1049, 1050, 1057, 1058, 1059, 1061,
    1062, 1063, 1064, 1065, 1066, 1067, 1068, 1069, 1070, 1071, 1073, 1074, 1075, 1076, 1077, 1078,
    1087, 1094, 1095, 1098, 1099, 1103, 1104, 1105, 1106, 1107, 60000, 60001, 60002, 60003, 60004,
    60005, 60006, 60007, 60008, 60009, 60010, 60011, 60012, 60013, 60014, 60015, 60016, 60017,
    60018, 60019, 60020, 60021, 60022, 60023, 60024, 60025, 60026, 60029, 60030, 60031, 60032,
    60033, 60034, 60035, 60036, 60037, 60038, 60039, 60040, 60041, 60042, 60043, 60044, 60045,
    60046, 60047, 60048, 60049, 60050, 60051, 60052, 60053, 60054, 60055, 60056, 61000, 61001,
    61002, 61003, 61004, 61005, 61006, 61007, 61008, 61009, 61010, 61011, 61012, 61013, 61014,
    61015, 61016, 61017, 61018, 61019, 61020, 61021, 61022, 61023, 61024, 61025, 61026, 61027,
    61028, 61029, 61030, 61031, 61032, 61033, 61034, 61035, 61036, 61037, 61038, 61039, 61040,
    61041, 61042, 61043, 61044, 61045, 61046, 61047, 61048, 61049, 61050, 61051, 61052, 61053,
    61054, 61055, 61056, 61057, 61058, 61059, 61060, 61061, 61062, 61063, 61064, 61065, 61066,
    61067, 61068, 61069, 61070, 61071, 61072, 61073, 61074, 61075, 61076, 61077, 61078, 61079,
    61080, 61081, 61082, 61083, 61084, 61085, 61086, 61087, 61088, 61089, 61090, 61091, 61092,
    61093, 61094, 61095, 61096, 61097, 61098, 61099, 61100, 61101, 61102, 61103, 61104, 61105,
    61106, 61107, 61108, 61109, 61110, 61111, 61112, 61113, 61114, 61120, 61121, 61122, 61123,
    61124, 61125, 61126, 61127, 61128, 61129, 61130, 61131, 61132, 61133, 61134, 61135, 62006,
    62007, 62008, 62009, 62010, 62011, 62012, 62026, 62029, 62030, 62031, 62032, 62033, 62034,
    62035, 62036, 62037, 62038, 62039, 62040, 62041, 62042, 62043, 62044, 62045, 62046, 62047,
    62048, 62049, 63000, 63001, 63002, 63003, 63004, 63005, 63006, 63007, 63008, 63009, 63010,
    63011, 63012, 63013, 63014, 63015, 63016, 63017, 63018, 63019, 63020, 63021, 63022, 63023,
    63030, 63031, 63032, 63033, 63034, 63035, 63036, 63037, 63038, 63039, 63040, 63041, 63042,
    63043, 63044, 63050, 63051, 63052, 63053, 63055, 63056, 63060, 63061, 63062, 63063, 63064,
    63065, 63066, 63067, 63068, 63069, 63070, 63071, 63072, 63073, 63100, 63101, 63102, 63103,
    63104, 63105, 63106, 63107, 63108, 63110, 63111, 63112,
];

static PROP_OWNERS: [u16; 966] = [
    9, 9, 159, 159, 1, 1, 0, 0, 1, 1, 35, 35, 35, 88, 14, 14, 12, 101, 101, 4, 6, 305, 21, 21, 21,
    17, 18, 18, 19, 20, 21, 21, 23, 23, 23, 23, 24, 25, 26, 30, 30, 30, 30, 30, 30, 30, 128, 128,
    128, 128, 28, 151, 151, 29, 31, 31, 31, 32, 32, 5, 5, 5, 5, 34, 37, 38, 38, 39, 39, 39, 41, 41,
    41, 41, 41, 41, 41, 42, 42, 40, 40, 40, 40, 40, 40, 43, 43, 43, 43, 44, 44, 44, 44, 0x8000, 45,
    45, 46, 47, 14, 14, 48, 48, 49, 11, 12, 0x8000, 51, 53, 56, 58, 62, 62, 64, 66, 67, 62, 62, 6,
    6, 6, 6, 71, 72, 73, 74, 75, 76, 77, 78, 78, 79, 79, 87, 87, 81, 82, 82, 82, 83, 83, 83, 82,
    82, 82, 82, 83, 83, 83, 82, 159, 89, 90, 92, 93, 92, 94, 95, 97, 96, 98, 98, 0x8000, 100, 102,
    102, 0x8000, 238, 272, 103, 325, 107, 109, 110, 111, 0, 112, 114, 115, 117, 118, 120, 121, 122,
    122, 124, 106, 106, 106, 124, 104, 276, 276, 130, 123, 123, 123, 123, 123, 131, 131, 132, 133,
    74, 74, 134, 134, 134, 134, 134, 134, 134, 134, 134, 134, 134, 134, 123, 140, 140, 140, 140,
    144, 144, 141, 141, 141, 140, 140, 140, 141, 141, 141, 141, 141, 140, 140, 141, 140, 145, 145,
    145, 145, 62, 62, 146, 146, 97, 97, 147, 147, 147, 123, 123, 106, 106, 276, 123, 80, 80, 30,
    123, 140, 96, 96, 149, 276, 150, 300, 119, 107, 109, 113, 153, 153, 153, 158, 106, 106, 106,
    104, 106, 106, 125, 125, 125, 125, 123, 135, 135, 148, 12, 352, 20, 205, 205, 136, 136, 136,
    136, 136, 136, 136, 136, 136, 136, 136, 238, 238, 137, 23, 138, 139, 155, 156, 156, 106, 272,
    272, 362, 159, 160, 160, 352, 352, 352, 352, 160, 160, 160, 160, 160, 160, 160, 160, 160, 160,
    160, 160, 160, 160, 160, 160, 160, 160, 161, 325, 57, 62, 187, 117, 160, 163, 163, 164, 162,
    165, 168, 169, 172, 173, 174, 175, 178, 180, 181, 181, 89, 0, 182, 182, 183, 160, 160, 160,
    160, 185, 352, 160, 160, 160, 160, 160, 160, 352, 352, 160, 160, 160, 160, 160, 160, 160, 160,
    160, 160, 160, 160, 160, 160, 160, 160, 160, 160, 352, 352, 352, 352, 186, 160, 190, 189, 191,
    192, 193, 160, 160, 160, 160, 160, 187, 187, 199, 200, 201, 202, 292, 204, 352, 352, 182, 206,
    188, 188, 188, 188, 188, 188, 207, 209, 209, 210, 210, 214, 216, 218, 234, 123, 123, 270, 219,
    223, 224, 224, 225, 225, 226, 226, 226, 226, 123, 160, 159, 159, 229, 230, 235, 236, 236, 236,
    236, 236, 236, 236, 237, 238, 239, 238, 238, 242, 242, 242, 240, 239, 246, 246, 246, 248, 20,
    249, 249, 249, 249, 249, 250, 250, 250, 238, 238, 238, 238, 238, 208, 208, 208, 11, 257, 258,
    259, 262, 263, 2, 263, 263, 263, 263, 263, 265, 1, 1, 1, 1, 1, 1, 269, 271, 272, 272, 288, 281,
    284, 286, 291, 294, 238, 238, 295, 295, 295, 295, 295, 295, 295, 1, 1, 297, 107, 298, 298, 299,
    301, 301, 304, 166, 306, 252, 307, 307, 238, 310, 245, 238, 89, 89, 89, 100, 314, 245, 316,
    316, 317, 341, 319, 320, 123, 321, 321, 323, 324, 324, 324, 324, 166, 327, 328, 326, 177, 331,
    331, 331, 96, 96, 96, 334, 334, 272, 116, 171, 335, 335, 335, 335, 335, 335, 335, 335, 335,
    335, 335, 335, 335, 335, 335, 335, 335, 335, 335, 335, 335, 335, 335, 335, 335, 335, 335, 337,
    339, 89, 342, 219, 344, 344, 344, 344, 245, 238, 238, 238, 123, 123, 123, 238, 324, 349, 349,
    160, 352, 357, 357, 357, 357, 353, 353, 160, 354, 354, 354, 354, 354, 353, 353, 356, 238, 238,
    358, 99, 99, 99, 96, 96, 96, 359, 272, 272, 187, 272, 21, 21, 21, 21, 21, 363, 363, 363, 364,
    364, 364, 364, 364, 364, 364, 364, 364, 364, 364, 364, 364, 364, 364, 364, 364, 364, 364, 365,
    62, 265, 366, 265, 367, 367, 367, 367, 368, 368, 368, 368, 368, 369, 369, 369, 369, 369, 369,
    370, 370, 370, 370, 371, 372, 124, 368, 54, 54, 54, 373, 373, 374, 374, 374, 374, 374, 374,
    374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374,
    374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374,
    374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374,
    374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374, 374,
    374, 375, 376, 376, 376, 376, 376, 376, 376, 376, 376, 376, 376, 376, 377, 378, 378, 374, 374,
    378, 378, 375, 379, 379, 374, 374, 374, 374, 374, 374, 374, 374, 374, 380, 380, 380, 380, 380,
    380, 380, 380, 380, 380, 380, 380, 380, 380, 380, 380, 381, 381, 381, 382, 382, 382, 382, 382,
    382, 381, 383, 383, 383, 383, 383, 383, 383, 383, 383, 383, 383, 383, 383, 383, 383, 383, 383,
    383, 383, 384, 384, 384, 384, 384, 384, 384, 384, 384, 384, 385, 385, 385, 385, 385, 385, 385,
    385, 385, 384, 386, 386, 386, 386, 387, 388, 388, 389, 389, 389, 390, 390, 390, 390, 391, 392,
    393, 394, 395, 396, 396, 396, 396, 397, 397, 398, 398, 398, 398, 398, 398, 398, 398, 398, 398,
    398, 398, 398, 398, 399, 399, 399, 399, 399, 399, 399, 399, 399, 400, 401, 402,
];

static PROP_META: [u16; 966] = [
    0x0016, 0x001f, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0034,
    0x0034, 0x0034, 0x0014, 0x0014, 0x0077, 0x0014, 0x0014, 0x0014, 0x0014, 0x0010, 0x0014, 0x0014,
    0x0014, 0x0243, 0x0253, 0x0014, 0x0017, 0x0020, 0x0014, 0x0034, 0x0034, 0x0017, 0x0017, 0x0020,
    0x001f, 0x0017, 0x0016, 0x00f7, 0x00f7, 0x0034, 0x0017, 0x0047, 0x0047, 0x0010, 0x0134, 0x0014,
    0x0154, 0x0034, 0x0017, 0x0017, 0x004f, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014,
    0x0014, 0x0014, 0x0014, 0x0013, 0x0014, 0x0014, 0x0014, 0x004f, 0x0017, 0x0020, 0x004f, 0x0034,
    0x0014, 0x0014, 0x0034, 0x0014, 0x0014, 0x0117, 0x0057, 0x0034, 0x0014, 0x0014, 0x0034, 0x0014,
    0x0014, 0x0117, 0x0057, 0x0117, 0x0057, 0x0014, 0x0014, 0x0014, 0x0017, 0x0007, 0x004f, 0x0017,
    0x004f, 0x004f, 0x0144, 0x0144, 0x0097, 0x0014, 0x0144, 0x0017, 0x0017, 0x0007, 0x0016, 0x0014,
    0x0010, 0x004f, 0x004f, 0x0017, 0x004f, 0x0017, 0x0014, 0x0017, 0x0017, 0x0014, 0x0014, 0x0014,
    0x0020, 0x004f, 0x0014, 0x004f, 0x004f, 0x004f, 0x0034, 0x004f, 0x0010, 0x0017, 0x01e4, 0x0017,
    0x0017, 0x0017, 0x0010, 0x0034, 0x0014, 0x0014, 0x0034, 0x0014, 0x0014, 0x0010, 0x0020, 0x0010,
    0x0010, 0x0020, 0x0010, 0x0010, 0x0017, 0x0010, 0x004f, 0x004f, 0x0034, 0x0034, 0x0010, 0x0014,
    0x0016, 0x0017, 0x004f, 0x0014, 0x0014, 0x0007, 0x0001, 0x0014, 0x0014, 0x0007, 0x0017, 0x0017,
    0x0001, 0x004f, 0x0017, 0x004f, 0x0057, 0x0014, 0x004f, 0x004f, 0x0010, 0x0014, 0x004f, 0x0014,
    0x0010, 0x0016, 0x0016, 0x0017, 0x0016, 0x0017, 0x0017, 0x0017, 0x004f, 0x001f, 0x01b4, 0x004f,
    0x0016, 0x0017, 0x0017, 0x0014, 0x0014, 0x0017, 0x0014, 0x0017, 0x0034, 0x001f, 0x01e4, 0x0017,
    0x0014, 0x0014, 0x004f, 0x004f, 0x0014, 0x0014, 0x01e4, 0x01e4, 0x0144, 0x0144, 0x0017, 0x004f,
    0x0020, 0x0017, 0x0014, 0x0034, 0x0014, 0x0017, 0x0014, 0x0014, 0x0014, 0x0034, 0x0017, 0x0017,
    0x0014, 0x0014, 0x0014, 0x0034, 0x0034, 0x0014, 0x0010, 0x0034, 0x0017, 0x0034, 0x0134, 0x0014,
    0x0154, 0x0034, 0x0057, 0x004f, 0x0017, 0x0057, 0x0001, 0x0276, 0x0014, 0x0020, 0x0010, 0x0014,
    0x0014, 0x0034, 0x0014, 0x0214, 0x0014, 0x0014, 0x0014, 0x0010, 0x0017, 0x004f, 0x0144, 0x0144,
    0x004f, 0x0014, 0x004f, 0x0017, 0x0002, 0x004f, 0x004f, 0x0002, 0x0057, 0x0034, 0x0034, 0x004f,
    0x0014, 0x0014, 0x0017, 0x004f, 0x004f, 0x0034, 0x0034, 0x0057, 0x0000, 0x0000, 0x0017, 0x0203,
    0x0014, 0x0047, 0x0117, 0x0010, 0x0117, 0x0017, 0x0017, 0x0007, 0x0000, 0x0000, 0x0034, 0x004f,
    0x0087, 0x0000, 0x0014, 0x0014, 0x0014, 0x0014, 0x0057, 0x0000, 0x0017, 0x0057, 0x0016, 0x0016,
    0x0014, 0x0266, 0x02a6, 0x004f, 0x0017, 0x0017, 0x004f, 0x004f, 0x0014, 0x0014, 0x0014, 0x0014,
    0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014,
    0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0034, 0x0017, 0x0017, 0x0057,
    0x0017, 0x0010, 0x0017, 0x004f, 0x004f, 0x001f, 0x0223, 0x0016, 0x001f, 0x0016, 0x001f, 0x001f,
    0x0016, 0x004f, 0x0014, 0x001f, 0x0016, 0x0016, 0x0001, 0x004f, 0x0017, 0x0017, 0x0001, 0x0017,
    0x0017, 0x004f, 0x0014, 0x0010, 0x0017, 0x0057, 0x0067, 0x0017, 0x0017, 0x0017, 0x0010, 0x0057,
    0x0057, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017,
    0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017,
    0x0017, 0x0010, 0x0016, 0x0014, 0x004f, 0x0233, 0x0020, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014,
    0x0014, 0x0010, 0x0017, 0x0233, 0x0014, 0x004f, 0x0016, 0x0017, 0x0017, 0x004f, 0x0016, 0x0214,
    0x0214, 0x0057, 0x0057, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0014, 0x0010, 0x0017, 0x004f,
    0x0034, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0014, 0x0010, 0x0014, 0x0010, 0x0014,
    0x0014, 0x0014, 0x0014, 0x0020, 0x0077, 0x0034, 0x0034, 0x0017, 0x0017, 0x0001, 0x0057, 0x004f,
    0x0017, 0x0034, 0x0034, 0x0034, 0x0034, 0x0057, 0x0010, 0x004f, 0x004f, 0x0017, 0x0194, 0x0034,
    0x0164, 0x004f, 0x0020, 0x0057, 0x0016, 0x0017, 0x0057, 0x0107, 0x0017, 0x01b4, 0x0014, 0x0014,
    0x0010, 0x0034, 0x0057, 0x004f, 0x0014, 0x0014, 0x0004, 0x0004, 0x0004, 0x0017, 0x0017, 0x0016,
    0x0010, 0x0017, 0x0017, 0x0034, 0x004f, 0x0010, 0x0004, 0x0020, 0x0014, 0x0034, 0x0034, 0x0014,
    0x004f, 0x0004, 0x0004, 0x0004, 0x0004, 0x0004, 0x0004, 0x0017, 0x004f, 0x0016, 0x0184, 0x004f,
    0x004f, 0x004f, 0x0233, 0x004f, 0x004f, 0x0010, 0x0010, 0x0057, 0x004f, 0x0214, 0x0214, 0x0057,
    0x0017, 0x0017, 0x0004, 0x0004, 0x0001, 0x0001, 0x0002, 0x0017, 0x0001, 0x004f, 0x004f, 0x004f,
    0x0017, 0x004f, 0x0017, 0x0034, 0x0014, 0x0020, 0x004f, 0x0017, 0x0014, 0x0010, 0x0034, 0x0214,
    0x0001, 0x004f, 0x0010, 0x0001, 0x0010, 0x004f, 0x0016, 0x004f, 0x004f, 0x004f, 0x004f, 0x004f,
    0x004f, 0x0000, 0x0000, 0x0000, 0x0017, 0x0017, 0x004f, 0x0001, 0x0017, 0x004f, 0x0047, 0x0017,
    0x0017, 0x0017, 0x0014, 0x0014, 0x001f, 0x0017, 0x0020, 0x0017, 0x0017, 0x0017, 0x0016, 0x0016,
    0x0016, 0x0017, 0x0017, 0x0017, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000,
    0x0000, 0x0007, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000,
    0x0017, 0x0017, 0x0010, 0x004f, 0x0002, 0x0017, 0x0017, 0x0057, 0x0017, 0x0127, 0x0004, 0x0004,
    0x0000, 0x0017, 0x0007, 0x0007, 0x0034, 0x00b7, 0x0014, 0x0014, 0x00b7, 0x00a7, 0x0015, 0x0015,
    0x0057, 0x0057, 0x0034, 0x0034, 0x0017, 0x0017, 0x0017, 0x0014, 0x0017, 0x0014, 0x0014, 0x0014,
    0x0015, 0x0004, 0x0004, 0x0014, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017,
    0x0010, 0x0010, 0x0010, 0x0014, 0x0014, 0x0014, 0x0034, 0x0034, 0x0016, 0x0296, 0x0014, 0x0017,
    0x0010, 0x0010, 0x0034, 0x0034, 0x0017, 0x0047, 0x0017, 0x0017, 0x0017, 0x0016, 0x0014, 0x0014,
    0x0020, 0x0014, 0x0014, 0x0010, 0x0014, 0x0010, 0x0017, 0x0010, 0x0047, 0x0047, 0x0010, 0x0014,
    0x0014, 0x01a4, 0x0034, 0x0017, 0x0014, 0x0014, 0x004f, 0x0010, 0x004f, 0x004f, 0x0017, 0x0017,
    0x0014, 0x0014, 0x0017, 0x0010, 0x0010, 0x0014, 0x004f, 0x004f, 0x0010, 0x0016, 0x0017, 0x0034,
    0x004f, 0x00e7, 0x0144, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0014,
    0x0034, 0x0017, 0x0014, 0x0014, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0014,
    0x0017, 0x0014, 0x0014, 0x0017, 0x0014, 0x0014, 0x0017, 0x0014, 0x0014, 0x0017, 0x0014, 0x0014,
    0x0017, 0x0014, 0x0014, 0x0017, 0x0014, 0x0014, 0x0017, 0x0014, 0x0014, 0x0017, 0x0014, 0x0014,
    0x0017, 0x0014, 0x0014, 0x0017, 0x0014, 0x0014, 0x0017, 0x0014, 0x0014, 0x0017, 0x0014, 0x0014,
    0x0017, 0x0014, 0x0014, 0x0017, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014,
    0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014,
    0x0014, 0x0014, 0x00c7, 0x01f4, 0x0017, 0x0017, 0x0014, 0x01d4, 0x0014, 0x01d4, 0x0014, 0x0014,
    0x0014, 0x0014, 0x0017, 0x0014, 0x0014, 0x0014, 0x0017, 0x0014, 0x01e4, 0x01e4, 0x0017, 0x0017,
    0x0017, 0x0014, 0x0014, 0x0017, 0x0017, 0x0017, 0x0013, 0x0214, 0x0214, 0x0010, 0x0014, 0x0034,
    0x0034, 0x0034, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0013, 0x0014, 0x0034,
    0x0034, 0x0034, 0x0016, 0x0016, 0x0016, 0x0017, 0x0017, 0x0017, 0x0017, 0x0017, 0x0010, 0x0047,
    0x0017, 0x0017, 0x0014, 0x0014, 0x0014, 0x0034, 0x0214, 0x0214, 0x0214, 0x0214, 0x0214, 0x0014,
    0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0214, 0x0214, 0x004f, 0x0017, 0x00d7, 0x00d7, 0x0057,
    0x0077, 0x0010, 0x0034, 0x0010, 0x0034, 0x004f, 0x0020, 0x0014, 0x0017, 0x00d7, 0x00d7, 0x0010,
    0x0034, 0x0034, 0x0010, 0x004f, 0x0034, 0x0010, 0x0034, 0x0014, 0x0014, 0x0014, 0x0014, 0x0014,
    0x0014, 0x0014, 0x0014, 0x0014, 0x0014, 0x0253, 0x0010, 0x0014, 0x004f, 0x004f, 0x004f, 0x0017,
    0x0034, 0x0010, 0x0016, 0x0286, 0x004f, 0x0014, 0x0014, 0x0174, 0x01c4, 0x0010, 0x0014, 0x0017,
    0x0034, 0x0017, 0x0016, 0x0014, 0x0010, 0x0010, 0x004f, 0x0010, 0x0034, 0x0017, 0x0034, 0x0017,
    0x0017, 0x0034, 0x0017, 0x0017, 0x004f, 0x004f,
];

static INIT_U32_POOL: [u32; 33] = [
    0x00000001, 0x00000002, 0x00000003, 0x00000004, 0x00000005, 0x00000006, 0x00000007, 0x0000000f,
    0x00000010, 0x0000001e, 0x0000003c, 0x0000007f, 0x000000ff, 0x001fffff, 0x3ed70a3d, 0x3f000000,
    0x3f147ae1, 0x3f28f5c3, 0x40200000, 0x40a00000, 0x41000000, 0x41200000, 0x41400000, 0x420c0000,
    0x42480000, 0x42c80000, 0x43340000, 0x663b82f6, 0xbf800000, 0xff000000, 0xff1d1d1d, 0xff747474,
    0xffffffff,
];

static INIT_STR_POOL: [&str; 5] = [
    "${",
    "https://public.rive.app/cdn/uuid",
    "model/gltf-binary",
    "video/mp4",
    "}",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::id::ObjectRef;
    use crate::nxcb::SCHEMA_DIGEST;
    use crate::scene::{
        classify_create_kind as scene_classify_create_kind, default_property_value,
        validate_property_value,
    };
    use nux_kernels::css_layout::keys as css_keys;
    use std::collections::BTreeSet;

    fn reference_node_kind(type_key: u16) -> Option<NodeKind> {
        match type_key {
            1 => return Some(NodeKind::Root),
            2 => return Some(NodeKind::Node),
            3 => return Some(NodeKind::Shape),
            4 | 7 | 8 | 12 | 15 | 16 | 51 | 52 | 619 | 620 => return Some(NodeKind::Path),
            5 | 6 | 14 | 34 | 35 | 36 => return Some(NodeKind::PathVertex),
            17 | 22 => return Some(NodeKind::Gradient),
            18 => return Some(NodeKind::PaintColor),
            19 => return Some(NodeKind::GradientStop),
            20 | 21 | 24 => return Some(NodeKind::Paint),
            40 | 41 => return Some(NodeKind::Bone),
            42 => return Some(NodeKind::Clip),
            43 => return Some(NodeKind::Skin),
            44 => return Some(NodeKind::Tendon),
            45 | 46 => return Some(NodeKind::Weight),
            47 => return Some(NodeKind::TrimPath),
            81 | 83 => return Some(NodeKind::Constraint),
            100 => return Some(NodeKind::Image),
            134 => return Some(NodeKind::Text),
            135 => return Some(NodeKind::TextRun),
            144 => return Some(NodeKind::TextStyleAxis),
            158 => return Some(NodeKind::TextModifierRange),
            159 => return Some(NodeKind::TextModifierGroup),
            164 => return Some(NodeKind::TextStyleFeature),
            409 => return Some(NodeKind::Box),
            420 => return Some(NodeKind::LayoutStyle),
            506 => return Some(NodeKind::DashPath),
            507 => return Some(NodeKind::Dash),
            520 | 60007 => return Some(NodeKind::DraggableConstraint),
            521 => return Some(NodeKind::ScrollConstraint),
            524 | 525 => return Some(NodeKind::ScrollPhysics),
            533 => return Some(NodeKind::Feather),
            569 => return Some(NodeKind::TextInput),
            571 => return Some(NodeKind::TextInputCursor),
            572 => return Some(NodeKind::TextInputText),
            573 => return Some(NodeKind::TextStyle),
            574 => return Some(NodeKind::TextInputSelection),
            603 => return Some(NodeKind::ScriptedDrawable),
            611 | 618 | 621 | 626 | 627 | 631 | 60008 | 60009 | 63102 | 63103 => {
                return Some(NodeKind::ScriptInput);
            }
            637 => return Some(NodeKind::ScriptedLayout),
            640 => return Some(NodeKind::ScriptedPathEffect),
            647 => return Some(NodeKind::ScriptedTransition),
            653 => return Some(NodeKind::FocusData),
            668 => return Some(NodeKind::SemanticData),
            972 => return Some(NodeKind::ScriptedInterpolator),
            1039 => return Some(NodeKind::ComponentOrigin),
            1066 => return Some(NodeKind::LayoutParticipant),
            60001 => return Some(NodeKind::Video),
            60002 => return Some(NodeKind::TextDecoration),
            60005 => return Some(NodeKind::PropertyTransition),
            css_keys::LAYOUT_CSS_STYLE => return Some(NodeKind::CssStyle),
            css_keys::BOX_BORDER => return Some(NodeKind::BoxBorder),
            css_keys::BOX_GRADIENT => return Some(NodeKind::BoxGradient),
            css_keys::BOX_SHADOW => return Some(NodeKind::BoxShadow),
            61005 => return Some(NodeKind::TextCssText),
            61006 => return Some(NodeKind::BoxFilter),
            62001 => return Some(NodeKind::LiveStep),
            62002 => return Some(NodeKind::LiveStepUnit),
            62003 => return Some(NodeKind::LiveFlight),
            63000 => return Some(NodeKind::ShaderDrawable),
            63001 => return Some(NodeKind::ShaderEffect),
            63002 => return Some(NodeKind::ShaderPaint),
            63003..=63011 => return Some(NodeKind::ShaderInput),
            63012 => return Some(NodeKind::ShaderPass),
            63014 => return Some(NodeKind::Model3d),
            63100 => return Some(NodeKind::Scene3d),
            63101 => return Some(NodeKind::Scene3dEventSlot),
            _ => {}
        }
        let def = nux_schema::definition_by_type_key(type_key)?;
        if def.is_a("Artboard") {
            return Some(NodeKind::Root);
        }
        if def.is_a("LayoutComponent") {
            return Some(NodeKind::Box);
        }
        if def.is_a("LayoutComponentStyle") {
            return Some(NodeKind::LayoutStyle);
        }
        if def.is_a("ScrollConstraint") {
            return Some(NodeKind::ScrollConstraint);
        }
        if def.is_a("DraggableConstraint") || def.is_a("DragSource") {
            return Some(NodeKind::DraggableConstraint);
        }
        if def.is_a("SemanticData") {
            return Some(NodeKind::SemanticData);
        }
        if def.is_a("TextInput") {
            return Some(NodeKind::TextInput);
        }
        if def.is_a("LayoutParticipant") {
            return Some(NodeKind::LayoutParticipant);
        }
        if def.is_a("ClippingShape") {
            return Some(NodeKind::Clip);
        }
        if def.is_a("Bone") {
            return Some(NodeKind::Bone);
        }
        if def.is_a("Skin") {
            return Some(NodeKind::Skin);
        }
        if def.is_a("Tendon") {
            return Some(NodeKind::Tendon);
        }
        if def.is_a("Weight") {
            return Some(NodeKind::Weight);
        }
        if def.is_a("IKConstraint") || def.is_a("TransformConstraint") {
            return Some(NodeKind::Constraint);
        }
        if def.is_a("PathVertex") {
            return Some(NodeKind::PathVertex);
        }
        if def.is_a("Shape") {
            return Some(NodeKind::Shape);
        }
        if def.is_a("Path") {
            return Some(NodeKind::Path);
        }
        if def.is_a("SolidColor") {
            return Some(NodeKind::PaintColor);
        }
        if def.is_a("LinearGradient") || def.is_a("RadialGradient") {
            return Some(NodeKind::Gradient);
        }
        if def.is_a("GradientStop") {
            return Some(NodeKind::GradientStop);
        }
        if def.is_a("Feather") {
            return Some(NodeKind::Feather);
        }
        if def.is_a("TrimPath") {
            return Some(NodeKind::TrimPath);
        }
        if def.is_a("DashPath") {
            return Some(NodeKind::DashPath);
        }
        if def.is_a("Dash") {
            return Some(NodeKind::Dash);
        }
        if def.is_a("ShapePaint") {
            return Some(NodeKind::Paint);
        }
        if def.is_a("TextValueRun") {
            return Some(NodeKind::TextRun);
        }
        if def.is_a("TextStyleAxis") {
            return Some(NodeKind::TextStyleAxis);
        }
        if def.is_a("TextStyleFeature") {
            return Some(NodeKind::TextStyleFeature);
        }
        if def.is_a("TextStyle") {
            return Some(NodeKind::TextStyle);
        }
        if def.is_a("Text") {
            return Some(NodeKind::Text);
        }
        if def.is_a("Image") {
            return Some(NodeKind::Image);
        }
        if def.is_a("Node") {
            return Some(NodeKind::Node);
        }
        Some(NodeKind::Other)
    }

    fn reference_classify_create_kind(kind: u16) -> Result<NodeKind, BatchProblem> {
        let Some(nk) = reference_node_kind(kind) else {
            return Err(BatchProblem::UnknownKind(kind));
        };
        let Some(def) = nux_schema::definition_by_type_key(kind) else {
            return Err(BatchProblem::UnknownKind(kind));
        };
        const REFUSED_KINDS: &[(&str, &str)] = &[
            (
                "NestedArtboard",
                "nested artboards are not created by command",
            ),
            (
                "ArtboardComponentList",
                "component lists are not created by command",
            ),
            ("KeyedRowHost", "keyed row hosts are not created by command"),
            ("DataBind", "data binding belongs to legacy view models"),
            (
                "DataConverter",
                "data binding belongs to legacy view models",
            ),
        ];
        const REFUSED_FAMILIES: &[(&str, &str)] =
            &[("ViewModel", "data binding belongs to legacy view models")];
        if let Some((_, reason)) = REFUSED_KINDS
            .iter()
            .find(|(name, _)| def.is_a(name))
            .or_else(|| {
                REFUSED_FAMILIES
                    .iter()
                    .find(|(prefix, _)| def.name.starts_with(prefix))
            })
        {
            return Err(BatchProblem::RefusedKind { kind, reason });
        }
        if !def.is_a("Component")
            && !matches!(
                nk,
                NodeKind::ScriptedTransition | NodeKind::ScriptedInterpolator
            )
        {
            return Err(BatchProblem::NotAComponent(kind));
        }
        Ok(nk)
    }

    fn reference_value_fits_prop(
        prop: &nux_schema::Property,
        property: u16,
        value: &BorrowedValue<'_>,
    ) -> bool {
        match value {
            BorrowedValue::Number(_) => matches!(prop.runtime_type, nux_schema::FieldKind::Double),
            BorrowedValue::Unsigned(_) => matches!(
                prop.runtime_type,
                nux_schema::FieldKind::Uint | nux_schema::FieldKind::Int
            ),
            BorrowedValue::Bool(_) => matches!(prop.runtime_type, nux_schema::FieldKind::Bool),
            BorrowedValue::Color(_) => matches!(prop.runtime_type, nux_schema::FieldKind::Color),
            BorrowedValue::Text(_) => matches!(prop.runtime_type, nux_schema::FieldKind::String),
            BorrowedValue::Bytes(_) => matches!(prop.runtime_type, nux_schema::FieldKind::Bytes),
            BorrowedValue::Id(_) => {
                (prop.declared_type == "Id" && nux_schema::is_id_property_key(property))
                    || matches!(prop.runtime_type, nux_schema::FieldKind::Uint)
            }
            BorrowedValue::Asset(_) => matches!(prop.runtime_type, nux_schema::FieldKind::Uint),
        }
    }

    fn reference_default_property_value(
        type_key: u16,
        property: u16,
        kind: DriverPropertyKind,
    ) -> Option<OwnedPropertyValue> {
        if let Some((_, prop)) = nux_schema::property_by_key_in_hierarchy(type_key, property)
            && let Some(init) = prop.stored_field_initializer()
        {
            return match (kind, init) {
                (DriverPropertyKind::Number, nux_schema::StoredFieldInitializer::Double(v)) => {
                    Some(OwnedPropertyValue::Number(v))
                }
                (DriverPropertyKind::Unsigned, nux_schema::StoredFieldInitializer::Uint(v)) => {
                    Some(OwnedPropertyValue::Unsigned(v as u32))
                }
                (DriverPropertyKind::Unsigned, nux_schema::StoredFieldInitializer::Int(v)) => {
                    Some(OwnedPropertyValue::Unsigned(v as u32))
                }
                (DriverPropertyKind::Bool, nux_schema::StoredFieldInitializer::Bool(v)) => {
                    Some(OwnedPropertyValue::Bool(v))
                }
                (DriverPropertyKind::Color, nux_schema::StoredFieldInitializer::Color(v)) => {
                    Some(OwnedPropertyValue::Color(v))
                }
                (DriverPropertyKind::Text, nux_schema::StoredFieldInitializer::String(s)) => {
                    Some(OwnedPropertyValue::Text(s.to_owned()))
                }
                _ => None,
            };
        }
        if css_keys::owner(property).is_some_and(|(owner, _)| owner == css_keys::LAYOUT_CSS_STYLE) {
            let def = css_keys::default_value(property);
            return match kind {
                DriverPropertyKind::Number => Some(OwnedPropertyValue::Number(def)),
                DriverPropertyKind::Unsigned => Some(OwnedPropertyValue::Unsigned(def as u32)),
                DriverPropertyKind::Bool => Some(OwnedPropertyValue::Bool(def != 0.0)),
                DriverPropertyKind::Color => Some(OwnedPropertyValue::Color(0)),
                DriverPropertyKind::Text => Some(OwnedPropertyValue::Text(String::new())),
            };
        }
        match kind {
            DriverPropertyKind::Number => Some(OwnedPropertyValue::Number(0.0)),
            DriverPropertyKind::Unsigned => Some(OwnedPropertyValue::Unsigned(0)),
            DriverPropertyKind::Bool => Some(OwnedPropertyValue::Bool(false)),
            DriverPropertyKind::Color => Some(OwnedPropertyValue::Color(0)),
            DriverPropertyKind::Text => Some(OwnedPropertyValue::Text(String::new())),
        }
    }

    fn owned_value_bit_eq(a: &Option<OwnedPropertyValue>, b: &Option<OwnedPropertyValue>) -> bool {
        match (a, b) {
            (Some(OwnedPropertyValue::Number(x)), Some(OwnedPropertyValue::Number(y))) => {
                x.to_bits() == y.to_bits()
            }
            _ => a == b,
        }
    }

    #[test]
    fn exhaustive_parity_type_keys_and_create_kind_and_id_keys() {
        // Tables must be strictly sorted for binary_search.
        assert!(DEF_TYPE_KEYS.windows(2).all(|w| w[0] < w[1]));
        assert!(PROP_KEYS.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(
            DEF_TYPE_KEYS.len(),
            nux_schema::generated::DEFINITIONS.len()
        );
        assert_ne!(SCHEMA_DIGEST, 0);

        // Exhaustively verify all 65,536 u16 values for:
        // 1. NodeKind::from_schema_type_key + schema_table::node_kind
        // 2. scene::classify_create_kind + schema_table::classify_create_kind
        // 3. schema_table::is_id_property_key
        for key in 0u16..=u16::MAX {
            let expected_nk = reference_node_kind(key);
            assert_eq!(
                NodeKind::from_schema_type_key(key),
                expected_nk,
                "NodeKind::from_schema_type_key mismatch for key {key}"
            );
            assert_eq!(
                node_kind(key),
                expected_nk,
                "schema_table::node_kind mismatch for key {key}"
            );

            let expected_create = reference_classify_create_kind(key);
            assert_eq!(
                scene_classify_create_kind(key),
                expected_create,
                "scene::classify_create_kind mismatch for key {key}"
            );
            assert_eq!(
                classify_create_kind(key),
                expected_create,
                "schema_table::classify_create_kind mismatch for key {key}"
            );

            assert_eq!(
                is_id_property_key(key),
                nux_schema::is_id_property_key(key),
                "is_id_property_key mismatch for key {key}"
            );
        }
    }

    #[test]
    fn exhaustive_parity_property_validation_and_defaults() {
        let mut all_prop_keys: BTreeSet<u16> = BTreeSet::new();
        for def in nux_schema::generated::DEFINITIONS {
            for prop in def.properties {
                all_prop_keys.insert(prop.key.int);
                for alt in prop.alternates {
                    all_prop_keys.insert(alt.int);
                }
            }
        }
        for mixin in nux_schema::generated::RUNTIME_MIXINS {
            for prop in mixin.properties {
                all_prop_keys.insert(prop.key.int);
                for alt in prop.alternates {
                    all_prop_keys.insert(alt.int);
                }
            }
        }
        // Include unknown / boundary / CSS keys.
        for extra in [0u16, 1, 9, 10, 9999, 60999, 61130, 65534, 65535] {
            all_prop_keys.insert(extra);
        }

        let samples = [
            BorrowedValue::Number(1.0),
            BorrowedValue::Unsigned(1),
            BorrowedValue::Bool(true),
            BorrowedValue::Color(0xFF00_0000),
            BorrowedValue::Text("x"),
            BorrowedValue::Bytes(&[]),
            BorrowedValue::Id(ObjectRef::Id(1)),
            BorrowedValue::Asset("a"),
        ];
        let driver_kinds = [
            DriverPropertyKind::Number,
            DriverPropertyKind::Unsigned,
            DriverPropertyKind::Bool,
            DriverPropertyKind::Color,
            DriverPropertyKind::Text,
        ];

        // Check every defined type_key plus unknown type keys.
        let mut type_keys: Vec<u16> = nux_schema::generated::DEFINITIONS
            .iter()
            .map(|d| d.type_key.int)
            .collect();
        type_keys.extend([0u16, 9999, 65535]);

        for &tk in &type_keys {
            let is_live_create = scene_classify_create_kind(tk).is_ok();
            for &pk in &all_prop_keys {
                // 1. Direct schema_table hierarchy + value_fits parity for every (tk, pk)
                let ref_prop = nux_schema::property_by_key_in_hierarchy(tk, pk).map(|(_, p)| p);
                let got_meta = property_meta_in_hierarchy(tk, pk);
                assert_eq!(
                    got_meta.is_some(),
                    ref_prop.is_some(),
                    "property_meta_in_hierarchy presence mismatch for tk={tk}, pk={pk}"
                );
                if let (Some(meta), Some(prop)) = (got_meta, ref_prop) {
                    for sample in &samples {
                        assert_eq!(
                            value_fits_meta(meta, sample),
                            reference_value_fits_prop(prop, pk, sample),
                            "value_fits_meta mismatch for tk={tk}, pk={pk}, val={sample:?}"
                        );
                    }
                }

                // 2. Full validate_property_value parity on every live CreateKind type key
                // (for all keys in nux-schema + unknown keys; engine-only 62050..=62052 & 64010..=64035
                // are not in nux-schema and are tested separately).
                if is_live_create {
                    for sample in &samples {
                        let expected = match ref_prop {
                            None => Err(BatchProblem::PropertyNotOnKind {
                                kind: tk,
                                property: pk,
                            }),
                            Some(prop) if reference_value_fits_prop(prop, pk, sample) => Ok(()),
                            Some(_) => Err(BatchProblem::ValueDoesNotFit { property: pk }),
                        };
                        assert_eq!(
                            validate_property_value(tk, pk, sample),
                            expected,
                            "validate_property_value mismatch for tk={tk}, pk={pk}, val={sample:?}"
                        );
                    }
                }

                // 3. Bit-for-bit default_property_value parity across all 5 DriverPropertyKind variants
                for kind in driver_kinds {
                    let got = default_property_value(tk, pk, kind);
                    let expected = reference_default_property_value(tk, pk, kind);
                    assert!(
                        owned_value_bit_eq(&got, &expected),
                        "default_property_value mismatch for tk={tk}, pk={pk}, kind={kind:?}: got={got:?}, expected={expected:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn static_table_stays_compact() {
        let total_bytes = std::mem::size_of_val(&DEF_TYPE_KEYS)
            + std::mem::size_of_val(&DEF_PARENTS)
            + std::mem::size_of_val(&DEF_NODE_KINDS)
            + std::mem::size_of_val(&DEF_CREATE_CLASS)
            + std::mem::size_of_val(&PROP_KEYS)
            + std::mem::size_of_val(&PROP_OWNERS)
            + std::mem::size_of_val(&PROP_META)
            + std::mem::size_of_val(&INIT_U32_POOL)
            + std::mem::size_of_val(&INIT_STR_POOL)
            + INIT_STR_POOL.iter().map(|s| s.len()).sum::<usize>()
            + std::mem::size_of_val(&MIXIN_HOSTS)
            + MIXIN_HOSTS
                .iter()
                .map(|h| std::mem::size_of_val(*h))
                .sum::<usize>();
        assert!(
            total_bytes < 12 * 1024,
            "compact schema table unexpectedly grew to {total_bytes} bytes"
        );
    }
}
