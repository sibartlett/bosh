//! A connection's settings: JSON checked against its integration's schema,
//! with the secrets the schema marks taken out to be sealed apart
//! ([integrations.md](../../../specs/integrations.md#settings-and-secrets)).
//!
//! A secret is a top-level property the schema marks `"writeOnly": true`,
//! and is text: a key, a password, a token, or an address that carries
//! credentials, as a whole. The check here is the shape the form is drawn
//! from (known properties, their JSON types, the required ones); the
//! integration reads its settings into its own types when it opens, and
//! says what else is wrong.

use std::collections::{BTreeMap, BTreeSet};

use schemars::Schema;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::secrets::Secret;

/// A connection's settings without its secrets: what may be stored as it
/// is, and shown.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Config(Map<String, Value>);

impl Config {
    pub fn new(values: Map<String, Value>) -> Self {
        Self(values)
    }

    pub fn as_map(&self) -> &Map<String, Value> {
        &self.0
    }

    /// The settings read into the integration's own type.
    pub fn parse<T: DeserializeOwned>(&self) -> Result<T, serde_json::Error> {
        T::deserialize(Value::Object(self.0.clone()))
    }
}

/// Settings that don't fit the schema. Says which setting, never its value.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SettingsError {
    #[error("settings must be a JSON object")]
    NotAnObject,
    #[error("there's no setting called {0:?}")]
    Unknown(String),
    #[error("the setting {0:?} is needed")]
    Missing(String),
    #[error("the setting {name:?} must be {expected}")]
    WrongType { name: String, expected: String },
    #[error("the secret {0:?} must be text, or null to remove it")]
    SecretNotText(String),
}

/// Settings as sent, split: what's stored as it is, and each secret sent
/// (`None` to remove it). A secret not sent keeps its saved value.
#[derive(Debug)]
pub(crate) struct Split {
    pub config: Config,
    pub secrets: BTreeMap<String, Option<Secret>>,
}

fn properties(schema: &Schema) -> Option<&Map<String, Value>> {
    schema.get("properties").and_then(Value::as_object)
}

/// Whether `schema`'s settings are only those it names.
pub fn is_closed(schema: &Schema) -> bool {
    schema.get("additionalProperties").and_then(Value::as_bool) == Some(false)
}

/// The names of the settings `schema` has.
pub fn property_names(schema: &Schema) -> BTreeSet<String> {
    properties(schema).map(|props| props.keys().cloned().collect()).unwrap_or_default()
}

/// The names of the settings `schema` marks secret.
pub fn secret_names(schema: &Schema) -> BTreeSet<String> {
    properties(schema)
        .map(|props| {
            props
                .iter()
                .filter(|(_, p)| p.get("writeOnly").and_then(Value::as_bool) == Some(true))
                .map(|(name, _)| name.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// Checks `settings` against `schema`'s shape and splits out its secrets.
pub(crate) fn split(schema: &Schema, settings: Value) -> Result<Split, SettingsError> {
    let Value::Object(settings) = settings else {
        return Err(SettingsError::NotAnObject);
    };
    let empty = Map::new();
    let props = properties(schema).unwrap_or(&empty);
    let closed = is_closed(schema);
    let secret = secret_names(schema);

    let mut config = Map::new();
    let mut secrets = BTreeMap::new();
    for (name, value) in settings {
        if secret.contains(&name) {
            match value {
                Value::String(text) => secrets.insert(name, Some(Secret::new(text))),
                Value::Null => secrets.insert(name, None),
                _ => return Err(SettingsError::SecretNotText(name)),
            };
            continue;
        }
        match props.get(&name) {
            Some(prop) => check_type(&name, prop, &value)?,
            None if closed => return Err(SettingsError::Unknown(name)),
            None => {}
        }
        config.insert(name, value);
    }
    Ok(Split { config: Config(config), secrets })
}

/// Splits a complete form without inheriting any saved credentials.
pub fn complete(schema: &Schema, settings: Value) -> Result<(Config, BTreeMap<String, Secret>), SettingsError> {
    let split = split(schema, settings)?;
    let secrets: BTreeMap<_, _> =
        split.secrets.into_iter().filter_map(|(name, value)| value.map(|v| (name, v))).collect();
    require(schema, |n| split.config.as_map().contains_key(n) || secrets.contains_key(n))?;
    Ok((split.config, secrets))
}

/// Checks that every setting `schema` requires is present, `has` saying
/// which are.
pub(crate) fn require(schema: &Schema, has: impl Fn(&str) -> bool) -> Result<(), SettingsError> {
    let required = schema.get("required").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    match required.iter().filter_map(Value::as_str).find(|name| !has(name)) {
        Some(name) => Err(SettingsError::Missing(name.to_owned())),
        None => Ok(()),
    }
}

fn check_type(name: &str, prop: &Value, value: &Value) -> Result<(), SettingsError> {
    let types: Vec<&str> = match prop.get("type") {
        Some(Value::String(t)) => vec![t.as_str()],
        // No type named (`"type": []`) is no constraint.
        Some(Value::Array(ts)) if ts.is_empty() => return Ok(()),
        Some(Value::Array(ts)) => ts.iter().filter_map(Value::as_str).collect(),
        _ => return Ok(()),
    };
    let fits = |t: &str| match t {
        "string" => value.is_string(),
        "integer" => value.is_i64() || value.is_u64(),
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        "null" => value.is_null(),
        _ => true,
    };
    if types.iter().any(|t| fits(t)) {
        Ok(())
    } else {
        Err(SettingsError::WrongType { name: name.to_owned(), expected: types.join(" or ") })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn schema() -> Schema {
        Schema::try_from(json!({
            "type": "object",
            "properties": {
                "address": { "type": "string" },
                "port": { "type": "integer" },
                "password": { "type": "string", "writeOnly": true }
            },
            "required": ["address", "password"],
            "additionalProperties": false
        }))
        .unwrap()
    }

    #[test]
    fn secrets_are_split_out() {
        let split = split(&schema(), json!({ "address": "http://tv", "password": "hunter2", "port": 80 })).unwrap();
        assert_eq!(split.config.as_map().len(), 2);
        assert!(!split.config.as_map().contains_key("password"));
        assert_eq!(split.secrets["password"].as_ref().map(Secret::expose), Some("hunter2"));
        assert_eq!(secret_names(&schema()), BTreeSet::from(["password".to_owned()]));
    }

    #[test]
    fn a_null_secret_is_removed_and_one_not_sent_is_kept() {
        let removed = split(&schema(), json!({ "address": "a", "password": null })).unwrap();
        assert_eq!(removed.secrets.get("password"), Some(&None));
        let kept = split(&schema(), json!({ "address": "a" })).unwrap();
        assert!(kept.secrets.is_empty());
    }

    #[test]
    fn errors_name_the_setting_never_its_value() {
        let unknown = split(&schema(), json!({ "nope": "hunter2" })).unwrap_err();
        assert_eq!(unknown, SettingsError::Unknown("nope".into()));
        let wrong = split(&schema(), json!({ "port": "hunter2" })).unwrap_err();
        assert_eq!(wrong.to_string(), "the setting \"port\" must be integer");
        let not_text = split(&schema(), json!({ "password": ["hunter2"] })).unwrap_err();
        assert!(!not_text.to_string().contains("hunter2"));
        assert_eq!(split(&schema(), json!([1])).unwrap_err(), SettingsError::NotAnObject);
    }

    #[test]
    fn what_is_required_must_be_there() {
        let s = schema();
        assert_eq!(require(&s, |n| n == "address"), Err(SettingsError::Missing("password".into())));
        assert_eq!(require(&s, |_| true), Ok(()));
    }
}
