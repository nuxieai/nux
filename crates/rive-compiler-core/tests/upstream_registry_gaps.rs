//! Explicit diagnostic against the pinned upstream importer's own generated headers.
use regex::Regex;
use rive_compiler_core::{
    is_known_property_key, is_known_type_key, is_property_key_allowed_for_type,
};
use serde_json::json;
use std::{collections::BTreeMap, fs, path::PathBuf};

#[test]
#[ignore = "requires RIVE_PINNED_SOURCE from the pinned upstream importer build"]
fn reports_every_missing_upstream_type_and_property() {
    let root = PathBuf::from(std::env::var("RIVE_PINNED_SOURCE").expect("set RIVE_PINNED_SOURCE"));
    assert_eq!(
        fs::read_to_string(root.join("PIN")).unwrap().trim(),
        "39afeca44449b12d41c91aaf78f1ed96913ed69a"
    );
    let makefile = fs::read_to_string(
        PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")))
            .join("../../Makefile"),
    )
    .unwrap();
    let runtime_pin = Regex::new(r"(?m)^RIVE_RUNTIME_REF\s*[:?]?=\s*(\S+)")
        .unwrap()
        .captures(&makefile)
        .expect("runtime upstream pin")[1]
        .to_owned();
    assert_eq!(runtime_pin, "39afeca44449b12d41c91aaf78f1ed96913ed69a");
    // The optional inheritance clause includes standalone runtime mixins such
    // as ColorChannelsBase, whose property constants also occur in the registry.
    let class = Regex::new(r"class\s+(\w+Base)\s*(?::[^\{]+)?\{").unwrap();
    let field = Regex::new(r"static const uint16_t (typeKey|\w+PropertyKey)\s*=\s*(\d+)").unwrap();
    let mut definitions = BTreeMap::new();
    for entry in walkdir::WalkDir::new(root.join("include/rive/generated")) {
        let entry = entry.unwrap();
        if !entry.file_name().to_string_lossy().ends_with("_base.hpp") {
            continue;
        }
        let text = fs::read_to_string(entry.path()).unwrap();
        let owner = class.captures(&text).expect("generated base class");
        for f in field.captures_iter(&text) {
            let symbol = format!("{}::{}", &owner[1], &f[1]);
            assert!(
                definitions
                    .insert(symbol, f[2].parse::<u16>().unwrap())
                    .is_none()
            );
        }
    }
    let registry =
        fs::read_to_string(root.join("include/rive/generated/core_registry.hpp")).unwrap();
    let references = Regex::new(r"\b(\w+Base)::(typeKey|\w+PropertyKey)\b").unwrap();
    let mut types = BTreeMap::new();
    let mut keys = BTreeMap::new();
    for r in references.captures_iter(&registry) {
        let symbol = format!("{}::{}", &r[1], &r[2]);
        let key = *definitions
            .get(&symbol)
            .unwrap_or_else(|| panic!("unresolved upstream {symbol}"));
        if &r[2] == "typeKey" {
            types.insert(symbol, key);
        } else {
            keys.insert(symbol, key);
        }
    }
    assert_eq!(types.get("ComponentOriginBase::typeKey"), Some(&1039));
    assert_eq!(
        keys.get("ComponentOriginBase::originXPropertyKey"),
        Some(&1040)
    );
    assert_eq!(
        keys.get("ComponentOriginBase::originYPropertyKey"),
        Some(&1041)
    );
    assert!(
        types.len() > 200 && keys.len() > 500,
        "do not report a partial registry"
    );
    let missing_types: BTreeMap<_, _> = types
        .into_iter()
        .filter(|(_, key)| !is_known_type_key(*key))
        .collect();
    let missing_keys: BTreeMap<_, _> = keys
        .into_iter()
        .filter(|(_, key)| !is_known_property_key(*key))
        .collect();
    let report = json!({"upstream_ref": "39afeca44449b12d41c91aaf78f1ed96913ed69a",
        "missing_types": missing_types, "missing_keys": missing_keys});
    let text = serde_json::to_string_pretty(&report).unwrap();
    println!("{text}");
    if let Ok(path) = std::env::var("RIVE_REGISTRY_GAP_REPORT") {
        fs::write(path, text).unwrap();
    }
    // Exact inventories detect both new gaps and entries the compiler now supports.
    let expected_types = BTreeMap::from([
        ("FocusActionClearBase::typeKey".to_owned(), 1037),
        ("GridItemPlacementBase::typeKey".to_owned(), 1068),
        ("GridTrackBase::typeKey".to_owned(), 1058),
        ("KeyFrameIntBase::typeKey".to_owned(), 1067),
        ("LayoutNodeStyleBase::typeKey".to_owned(), 1057),
        ("LayoutParticipantBase::typeKey".to_owned(), 1066),
        ("ScriptModuleAssetBase::typeKey".to_owned(), 1071),
        ("TextStyleBackgroundBase::typeKey".to_owned(), 1069),
        ("TransitionFocusConditionBase::typeKey".to_owned(), 1038),
        ("ViewModelInstanceAssetBlobBase::typeKey".to_owned(), 1044),
        ("ViewModelInstanceAssetFontBase::typeKey".to_owned(), 1035),
        ("ViewModelPropertyAssetBlobBase::typeKey".to_owned(), 1043),
        ("ViewModelPropertyAssetFontBase::typeKey".to_owned(), 1034),
    ]);
    assert_eq!(missing_types, expected_types);
    let expected_keys = BTreeMap::from([
        ("ColorChannelsBase::colorAlphaPropertyKey".to_owned(), 218),
        ("ColorChannelsBase::colorBluePropertyKey".to_owned(), 210),
        ("ColorChannelsBase::colorGreenPropertyKey".to_owned(), 136),
        ("ColorChannelsBase::colorRedPropertyKey".to_owned(), 118),
        ("FocusDataBase::focusFlagsPropertyKey".to_owned(), 1033),
        (
            "GridItemPlacementBase::gridColumnPropertyKey".to_owned(),
            1047,
        ),
        (
            "GridItemPlacementBase::gridColumnSpanPropertyKey".to_owned(),
            1049,
        ),
        ("GridItemPlacementBase::gridRowPropertyKey".to_owned(), 1048),
        (
            "GridItemPlacementBase::gridRowSpanPropertyKey".to_owned(),
            1050,
        ),
        ("GridTrackBase::collectionPropertyKey".to_owned(), 1061),
        ("GridTrackBase::trackMaxTypePropertyKey".to_owned(), 1064),
        ("GridTrackBase::trackMaxValuePropertyKey".to_owned(), 1065),
        ("GridTrackBase::trackTypePropertyKey".to_owned(), 1062),
        ("GridTrackBase::trackValuePropertyKey".to_owned(), 1063),
        ("ImageAssetBase::samplerFilterPropertyKey".to_owned(), 1073),
        ("ImageAssetBase::samplerWrapXPropertyKey".to_owned(), 1074),
        ("ImageAssetBase::samplerWrapYPropertyKey".to_owned(), 1075),
        ("ImageBase::samplerFilterPropertyKey".to_owned(), 1076),
        ("ImageBase::samplerWrapXPropertyKey".to_owned(), 1077),
        ("ImageBase::samplerWrapYPropertyKey".to_owned(), 1078),
        ("KeyFrameIntBase::valuePropertyKey".to_owned(), 1068),
        (
            "LayoutComponentStyleBase::justifyItemsValuePropertyKey".to_owned(),
            1045,
        ),
        (
            "LayoutComponentStyleBase::layoutTypeValuePropertyKey".to_owned(),
            1059,
        ),
        (
            "LayoutNodeStyleBase::fractionalHeightPropertyKey".to_owned(),
            1058,
        ),
        (
            "LayoutNodeStyleBase::fractionalWidthPropertyKey".to_owned(),
            1057,
        ),
        ("LayoutNodeStyleBase::heightPropertyKey".to_owned(), 1067),
        ("LayoutNodeStyleBase::widthPropertyKey".to_owned(), 1066),
        (
            "LayoutSizingStyleBase::justifySelfValuePropertyKey".to_owned(),
            1046,
        ),
        (
            "ScriptModuleAssetBase::languagePropertyKey".to_owned(),
            1087,
        ),
        (
            "ScrollConstraintBase::computedContentHeightPropertyKey".to_owned(),
            1070,
        ),
        (
            "ScrollConstraintBase::computedContentWidthPropertyKey".to_owned(),
            1069,
        ),
        (
            "ScrollConstraintBase::dragMultiplierPropertyKey".to_owned(),
            1029,
        ),
        (
            "ScrollConstraintBase::virtualizeBufferPropertyKey".to_owned(),
            221,
        ),
        (
            "TextBase::verticalTrimBottomValuePropertyKey".to_owned(),
            1028,
        ),
        ("TextBase::verticalTrimTopValuePropertyKey".to_owned(), 1027),
        ("TextBase::verticalTrimValuePropertyKey".to_owned(), 1026),
        (
            "TextStyleBackgroundBase::cornerRadiusPropertyKey".to_owned(),
            1071,
        ),
    ]);
    assert_eq!(missing_keys, expected_keys);
    assert!(is_known_type_key(1039));
    for key in [4, 5, 1040, 1041] {
        assert!(is_property_key_allowed_for_type(1039, key));
    }
}
