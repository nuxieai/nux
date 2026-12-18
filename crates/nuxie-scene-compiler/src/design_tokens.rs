//! Token values and provenance for legacy bindings and ordered file bindings.
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenSource {
    DesignSystem(String),
    Override,
    Held,
}

#[derive(Debug, Clone)]
pub struct ResolvedTokens {
    pub values: Map<String, Value>,
    pub sources: BTreeMap<String, TokenSource>,
    pub design_system_ids: Vec<String>,
    pub uses_project_default: bool,
}

pub fn tokens_by_id(systems: &[Value]) -> HashMap<String, Map<String, Value>> {
    systems
        .iter()
        .filter_map(|entry| {
            let id = entry
                .get("designSystemId")
                .or_else(|| entry.get("id"))?
                .as_str()?;
            Some((id.to_string(), entry.get("tokens")?.as_object()?.clone()))
        })
        .collect()
}

/// A screen's dark values (its binding's `darkTokens`): each token whose
/// value changes in dark mode, resolved by the Experience compiler (spec
/// decision 39). Empty for a screen with no dark theme.
pub fn dark_tokens(binding: Option<&Value>) -> Map<String, Value> {
    binding
        .and_then(|b| b.get("darkTokens"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

/// The `Theme` global's path id and name, and its instances' names: the
/// host contract (a host binds the instance matching the device's
/// appearance; spec decision 39).
pub const THEME_VIEW_MODEL_PATH_ID: u32 = 0x5468_6d00;
/// The `Theme` global's view model id in the editor's read model.
pub const THEME_VIEW_MODEL_ID: &str = "vm_theme";
pub const THEME_GLOBAL_NAME: &str = "Theme";
pub const THEME_LIGHT_INSTANCE: &str = "light";
pub const THEME_DARK_INSTANCE: &str = "dark";

/// A `Theme` color property's id: a stable hash of its name.
pub fn theme_property_id(name: &str) -> u32 {
    format!("Theme.{name}")
        .bytes()
        .fold(2_166_136_261_u32, |hash, byte| {
            (hash ^ u32::from(byte)).wrapping_mul(16_777_619)
        })
}

/// One color property of the `Theme` global and its color in each theme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeColorProperty {
    pub name: String,
    pub property_id: u32,
    pub light: u32,
    pub dark: u32,
}

/// The `Theme` global a document's screens describe (spec decision 39):
/// one color property per color token a screen gives a different dark
/// color, and, by screen, the property each of its themed tokens binds to.
/// A property is the token's name without `--`; when screens give one token
/// different colors, each further pair is a numbered copy (`surface 2`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DocumentTheme {
    pub properties: Vec<ThemeColorProperty>,
    pub by_screen: BTreeMap<String, BTreeMap<String, String>>,
}

pub fn document_theme(
    screen_bindings: &[Value],
    systems: &HashMap<String, Map<String, Value>>,
    default: Option<&str>,
) -> DocumentTheme {
    // (token, light, dark) for each screen's themed color tokens.
    let mut uses = Vec::new();
    for binding in screen_bindings {
        let Some(screen) = binding.get("screenId").and_then(Value::as_str) else {
            continue;
        };
        let dark = dark_tokens(Some(binding));
        if dark.is_empty() {
            continue;
        }
        let light_values = resolve(Some(binding), systems, default).values;
        let mut dark_values = light_values.clone();
        dark_values.extend(dark.clone());
        for token in dark.keys() {
            let reference = Value::String(format!("var({token})"));
            let (Some(light), Some(dark)) = (
                crate::quiet_color_value(Some(&reference), &light_values),
                crate::quiet_color_value(Some(&reference), &dark_values),
            ) else {
                continue;
            };
            if light != dark {
                uses.push((screen.to_string(), token.clone(), light, dark));
            }
        }
    }
    // The pair most screens use takes the plain name; ties go by color.
    let mut counts: BTreeMap<(String, u32, u32), usize> = BTreeMap::new();
    for (_, token, light, dark) in &uses {
        *counts.entry((token.clone(), *light, *dark)).or_default() += 1;
    }
    let mut pairs = counts.keys().cloned().collect::<Vec<_>>();
    pairs.sort_by_key(|pair| {
        (
            pair.0.clone(),
            std::cmp::Reverse(counts[pair]),
            pair.1,
            pair.2,
        )
    });
    let mut names = BTreeMap::new();
    let mut properties = Vec::new();
    for (index, (token, light, dark)) in pairs.iter().enumerate() {
        let copy = pairs[..index]
            .iter()
            .filter(|(other, _, _)| other == token)
            .count();
        let base = token.strip_prefix("--").unwrap_or(token);
        let name = if copy == 0 {
            base.to_string()
        } else {
            format!("{base} {}", copy + 1)
        };
        names.insert((token.clone(), *light, *dark), name.clone());
        properties.push(ThemeColorProperty {
            property_id: theme_property_id(&name),
            name,
            light: *light,
            dark: *dark,
        });
    }
    let mut by_screen: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for (screen, token, light, dark) in uses {
        let name = names[&(token.clone(), light, dark)].clone();
        by_screen.entry(screen).or_default().insert(token, name);
    }
    DocumentTheme {
        properties,
        by_screen,
    }
}

pub fn binding_for<'a>(bindings: &'a [Value], screen: &str) -> Option<&'a Value> {
    bindings
        .iter()
        .find(|b| b.get("screenId").and_then(Value::as_str) == Some(screen))
}

pub fn resolve(
    binding: Option<&Value>,
    systems: &HashMap<String, Map<String, Value>>,
    default: Option<&str>,
) -> ResolvedTokens {
    let explicit = binding
        .and_then(|b| b.get("designSystemId"))
        .and_then(Value::as_str);
    let files = binding
        .and_then(|b| b.get("designSystemIds"))
        .and_then(Value::as_array);
    let ids: Vec<String> = match files {
        Some(ids) => ids
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        None => explicit
            .or(default)
            .into_iter()
            .map(str::to_string)
            .collect(),
    };
    let mut values = Map::new();
    let mut sources = BTreeMap::new();
    for id in &ids {
        if let Some(tokens) = systems.get(id) {
            for (key, value) in tokens {
                values.insert(key.clone(), value.clone());
                sources.insert(key.clone(), TokenSource::DesignSystem(id.clone()));
            }
        }
    }
    let overrides = binding
        .and_then(|b| b.get("overrides"))
        .and_then(Value::as_object);
    if let Some(overrides) = overrides {
        for (key, value) in overrides {
            values.insert(key.clone(), value.clone());
            sources.insert(key.clone(), TokenSource::Override);
        }
    }
    if let Some(origins) = binding
        .and_then(|b| b.get("tokenSources"))
        .and_then(Value::as_object)
    {
        for (key, origin) in origins {
            let (value, source) = match origin.as_str() {
                Some(id) => (
                    systems.get(id).and_then(|t| t.get(key)),
                    TokenSource::DesignSystem(id.into()),
                ),
                None => (overrides.and_then(|t| t.get(key)), TokenSource::Override),
            };
            if let Some(value) = value {
                values.insert(key.clone(), value.clone());
                sources.insert(key.clone(), source);
            } else {
                values.remove(key);
                sources.remove(key);
            }
        }
    }
    if let Some(held) = binding
        .and_then(|b| b.get("heldTokens"))
        .and_then(Value::as_object)
    {
        values = held.clone();
        sources = held
            .keys()
            .map(|key| (key.clone(), TokenSource::Held))
            .collect();
    }
    ResolvedTokens {
        values,
        sources,
        design_system_ids: ids,
        uses_project_default: files.is_none() && explicit.is_none(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn file_tokens_follow_the_winning_css_source_and_keep_aliases() {
        let systems = tokens_by_id(&[
            json!({"id":"file:base.css","tokens":{"--accent":"#112233","--alias":"var(--accent)"}}),
            json!({"id":"file:brand.css","tokens":{"--accent":"#aabbcc"}}),
        ]);
        let binding = json!({"designSystemIds":["file:base.css","file:brand.css"],
            "overrides":{"--accent":"#445566"},
            "tokenSources":{"--accent":"file:brand.css","--alias":"file:base.css"}});
        let tokens = resolve(Some(&binding), &systems, None);
        assert_eq!(tokens.values["--accent"], "#aabbcc");
        assert_eq!(
            tokens.sources["--accent"],
            TokenSource::DesignSystem("file:brand.css".into())
        );
        assert_eq!(
            crate::resolve_style_value(&json!("var(--alias)"), &tokens.values).as_ref(),
            &json!("#aabbcc")
        );
        let held =
            json!({"designSystemIds":["file:base.css"], "heldTokens":{"--accent":"#778899"}});
        let tokens = resolve(Some(&held), &systems, None);
        assert_eq!(
            tokens.values,
            json!({"--accent":"#778899"}).as_object().unwrap().clone()
        );
        assert_eq!(tokens.sources["--accent"], TokenSource::Held);
    }

    #[test]
    fn legacy_default_and_override_still_resolve() {
        let systems = tokens_by_id(&[json!({"id":"brand","tokens":{"--space":"8px"}})]);
        let binding = json!({"designSystemId":null,"overrides":{"--space":"12px"}});
        let tokens = resolve(Some(&binding), &systems, Some("brand"));
        assert_eq!(tokens.values["--space"], "12px");
        assert!(tokens.uses_project_default);
        assert_eq!(tokens.sources["--space"], TokenSource::Override);
        let explicit_empty = json!({"designSystemIds":[]});
        assert!(
            resolve(Some(&explicit_empty), &systems, Some("brand"))
                .values
                .is_empty()
        );
    }

    /// A name drops only the leading `--`: `--surface` and `----surface`
    /// stay two properties.
    #[test]
    fn a_theme_name_drops_only_the_token_prefix() {
        let systems = tokens_by_id(&[json!({"id":"file:tokens.css","tokens":{
            "--surface":"#ffffff","----surface":"#eeeeee"}})]);
        let theme = document_theme(
            &[json!({
                "screenId": "a", "designSystemIds": ["file:tokens.css"],
                "tokenSources": {}, "overrides": null,
                "darkTokens": {"--surface":"#121212","----surface":"#222222"},
            })],
            &systems,
            None,
        );
        let mut names = theme.properties.iter().map(|p| p.name.as_str()).collect::<Vec<_>>();
        names.sort_unstable();
        assert_eq!(names, ["--surface", "surface"]);
    }

    /// Spec decision 39 (UNIV-3502): the `Theme` global holds each color
    /// token a screen gives a different dark color, named without `--`,
    /// and a numbered copy when screens disagree on one token's colors.
    #[test]
    fn the_document_theme_names_each_varying_color_once() {
        let systems = tokens_by_id(&[json!({"id":"file:tokens.css","tokens":{
            "--surface":"#ffffff","--text":"#111111","--gap":"8px","--same":"#808080"}})]);
        let screen = |id: &str, dark: Value, overrides: Value| {
            json!({
                "screenId": id, "designSystemIds": ["file:tokens.css"],
                "tokenSources": {}, "overrides": overrides, "darkTokens": dark,
            })
        };
        let theme = document_theme(
            &[
                screen(
                    "a",
                    json!({"--surface":"#121212","--text":"#f2f2f2","--gap":"4px","--same":"#808080"}),
                    Value::Null,
                ),
                // Screen b agrees on --surface but its --text is its own.
                screen(
                    "b",
                    json!({"--surface":"#121212","--text":"#eeeeee"}),
                    Value::Null,
                ),
                // Screen c gives --surface another light value.
                screen(
                    "c",
                    json!({"--surface":"#000000"}),
                    json!({"--surface":"#fafafa"}),
                ),
                json!({"screenId":"d","designSystemIds":["file:tokens.css"],"tokenSources":{},"overrides":null}),
            ],
            &systems,
            None,
        );
        let named = theme
            .properties
            .iter()
            .map(|p| (p.name.as_str(), p.light, p.dark))
            .collect::<Vec<_>>();
        assert_eq!(
            named,
            [
                ("surface", 0xffff_ffff_u32, 0xff12_1212_u32),
                ("surface 2", 0xfffa_fafa, 0xff00_0000),
                ("text", 0xff11_1111, 0xffee_eeee),
                ("text 2", 0xff11_1111, 0xfff2_f2f2),
            ]
        );
        assert_eq!(
            theme.by_screen["a"],
            BTreeMap::from([
                ("--surface".to_string(), "surface".to_string()),
                ("--text".to_string(), "text 2".to_string()),
            ])
        );
        assert_eq!(theme.by_screen["b"]["--text"], "text");
        assert_eq!(theme.by_screen["c"]["--surface"], "surface 2");
        assert!(!theme.by_screen.contains_key("d"));
        assert_eq!(
            theme.properties[0].property_id,
            theme_property_id("surface")
        );
    }
}
