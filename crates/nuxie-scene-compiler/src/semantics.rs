//! Authored accessibility metadata retained through scene lowering.
use serde_json::{Map, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum SceneSemanticRole {
    None = 0,
    Button = 1,
    Link = 2,
    Checkbox = 3,
    Switch = 4,
    Slider = 5,
    TextField = 6,
    Text = 7,
    Image = 8,
    Group = 9,
    List = 10,
    ListItem = 11,
    Tab = 12,
    TabList = 13,
    Dialog = 14,
    AlertDialog = 15,
    RadioGroup = 16,
    Radio = 17,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneSemanticBindingTarget {
    Label,
    Hint,
    Disabled,
    Selected,
}
impl SceneSemanticBindingTarget {
    pub fn from_property(name: &str) -> Option<Self> {
        Some(match name {
            "accessibilityLabel" => Self::Label,
            "accessibilityHint" => Self::Hint,
            "disabled" => Self::Disabled,
            "selected" => Self::Selected,
            _ => return None,
        })
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneSemanticBinding {
    pub target: SceneSemanticBindingTarget,
    pub view_model_path_ids: Vec<u32>,
    pub property_id: u32,
    pub semantic_view_model_node_id: Option<String>,
    pub semantic_property_name: Option<String>,
    pub converter_ids: Vec<String>,
    pub direction: Option<String>,
    pub once: Option<bool>,
    pub source_to_target_runs_first: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneSemantics {
    /// Authored text row supplying an inferred label; retained edits invalidate its owner.
    pub label_source_node_id: Option<String>,
    pub bindings: Vec<SceneSemanticBinding>,
    pub role: SceneSemanticRole,
    pub label: String,
    pub hint: String,
    /// Upstream's heading level: 0 for none, otherwise the level a screen
    /// reader announces and navigates by.
    pub heading_level: u32,
    pub disabled: bool,
    pub selected: bool,
}

/// Explicit authored labels opt a view into the semantic tree. Dynamic values
/// must be lowered to runtime bindings before they can be accepted here.
pub fn lower_semantics(props: &Map<String, Value>) -> Result<Option<SceneSemantics>, String> {
    lower_semantics_with_bindings(props, Vec::new())
}

pub fn lower_semantics_with_bindings(
    props: &Map<String, Value>,
    bindings: Vec<SceneSemanticBinding>,
) -> Result<Option<SceneSemantics>, String> {
    let declared = !bindings.is_empty()
        || [
            "accessibilityLabel",
            "accessibilityRole",
            "accessibilityHint",
            "accessibilityHeadingLevel",
        ]
        .iter()
        .any(|key| props.contains_key(*key));
    if !declared {
        return Ok(None);
    }
    let string = |key: &str| -> Result<String, String> {
        match props.get(key) {
            None => Ok(String::new()),
            Some(Value::String(value)) => Ok(value.clone()),
            Some(_) => Err(format!(
                "{key} requires a string; dynamic semantic bindings are not yet supported."
            )),
        }
    };
    let role = match string("accessibilityRole")?.as_str() {
        "" | "none" => SceneSemanticRole::None,
        "button" => SceneSemanticRole::Button,
        "link" => SceneSemanticRole::Link,
        "checkbox" => SceneSemanticRole::Checkbox,
        "switch" => SceneSemanticRole::Switch,
        "slider" => SceneSemanticRole::Slider,
        "textfield" => SceneSemanticRole::TextField,
        "text" => SceneSemanticRole::Text,
        "image" => SceneSemanticRole::Image,
        "group" => SceneSemanticRole::Group,
        "list" => SceneSemanticRole::List,
        "listitem" => SceneSemanticRole::ListItem,
        "tab" => SceneSemanticRole::Tab,
        "tablist" => SceneSemanticRole::TabList,
        "dialog" => SceneSemanticRole::Dialog,
        "alertdialog" => SceneSemanticRole::AlertDialog,
        "radiogroup" => SceneSemanticRole::RadioGroup,
        "radio" => SceneSemanticRole::Radio,
        other => return Err(format!("Unsupported accessibilityRole '{other}'.")),
    };
    let label = string("accessibilityLabel")?;
    if label.trim().is_empty()
        && !bindings
            .iter()
            .any(|binding| binding.target == SceneSemanticBindingTarget::Label)
    {
        return Err("Semantic declarations require a non-empty accessibilityLabel.".into());
    }
    let boolean = |key: &str| -> Result<bool, String> {
        match props.get(key) {
            None => Ok(false),
            Some(Value::Bool(value)) => Ok(*value),
            Some(_) => Err(format!(
                "{key} requires a boolean; dynamic semantic state bindings are not yet supported."
            )),
        }
    };
    let heading_level = match props.get("accessibilityHeadingLevel") {
        None => 0,
        Some(value) => value
            .as_u64()
            .filter(|level| (1..=u64::from(u32::MAX)).contains(level))
            .ok_or("accessibilityHeadingLevel requires a whole number from 1.")?
            as u32,
    };
    Ok(Some(SceneSemantics {
        label_source_node_id: None,
        bindings,
        role,
        label,
        hint: string("accessibilityHint")?,
        heading_level,
        disabled: boolean("disabled")?,
        selected: boolean("selected")?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn explicit_labels_preserve_localized_content_and_authored_state() {
        let value = json!({"accessibilityRole":"button", "accessibilityLabel":"Continuer", "accessibilityHint":"Étape suivante", "disabled":true, "selected":true});
        let semantics = lower_semantics(value.as_object().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(semantics.role, SceneSemanticRole::Button);
        assert_eq!(semantics.label, "Continuer");
        assert_eq!(semantics.hint, "Étape suivante");
        assert_eq!(semantics.heading_level, 0);
        assert!(semantics.disabled && semantics.selected);
    }
    #[test]
    fn a_heading_carries_its_level() {
        let value = json!({"accessibilityRole":"text", "accessibilityLabel":"Welcome", "accessibilityHeadingLevel":2});
        let semantics = lower_semantics(value.as_object().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(semantics.role, SceneSemanticRole::Text);
        assert_eq!(semantics.heading_level, 2);
        for level in [json!(0), json!(1.5), json!("2"), json!(-1)] {
            let value = json!({"accessibilityLabel":"Welcome", "accessibilityHeadingLevel":level});
            assert!(lower_semantics(value.as_object().unwrap()).is_err(), "{level}");
        }
    }
    #[test]
    fn incomplete_or_dynamic_semantics_fail_without_invented_labels() {
        for value in [
            json!({"accessibilityRole":"button"}),
            json!({"accessibilityLabel":" "}),
            json!({"accessibilityLabel":{"binding":"secret"}}),
            json!({"accessibilityLabel":"Continue", "disabled":{"binding":"disabled"}}),
            json!({"accessibilityLabel":"Continue", "accessibilityRole":"unknown"}),
        ] {
            assert!(lower_semantics(value.as_object().unwrap()).is_err());
        }
        assert_eq!(
            lower_semantics(json!({"name":"internal-node-id"}).as_object().unwrap()).unwrap(),
            None
        );
    }
}
