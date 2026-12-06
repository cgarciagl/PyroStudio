//! Validation of a Ragnos dataset spec: the JSON Schema from Ragnos (format v1)
//! plus the rules the guide states in prose and the schema cannot express.

use std::collections::{BTreeMap, HashSet};
use std::sync::OnceLock;

use jsonschema::error::ValidationErrorKind;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Ragnos' JSON Schema, copied verbatim (see `mod.rs` for the commit).
pub const SCHEMA_JSON: &str = include_str!("ragnos-dataset-spec-1.schema.json");

/// One problem with its JSON path, written like Ragnos does (`fields[3].type`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SpecIssue {
    /// `fields[3].type`; `$` for the root object.
    pub path: String,
    /// Message from the JSON Schema validator (English), or a Spanish fallback for `code`.
    pub message: String,
    /// Kind of problem, so the UI can show it in the interface language
    /// (`message` stays as the fallback for kinds it does not know).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// Values for the translated message (`property`, `value`...).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, String>,
}

fn validator() -> &'static jsonschema::Validator {
    static VALIDATOR: OnceLock<jsonschema::Validator> = OnceLock::new();
    VALIDATOR.get_or_init(|| {
        let schema: Value =
            serde_json::from_str(SCHEMA_JSON).expect("embedded Ragnos schema is valid JSON");
        jsonschema::draft202012::new(&schema).expect("embedded Ragnos schema compiles")
    })
}

/// `/fields/3/type` → `fields[3].type`; empty pointer → `$`.
pub fn pointer_to_path(pointer: &str) -> String {
    let mut path = String::new();
    for raw in pointer.split('/').skip(1) {
        let segment = raw.replace("~1", "/").replace("~0", "~");
        if !segment.is_empty() && segment.chars().all(|c| c.is_ascii_digit()) {
            path.push_str(&format!("[{segment}]"));
        } else {
            if !path.is_empty() {
                path.push('.');
            }
            path.push_str(&segment);
        }
    }
    if path.is_empty() {
        "$".into()
    } else {
        path
    }
}

fn join(base: &str, property: &str) -> String {
    if base == "$" {
        property.to_string()
    } else {
        format!("{base}.{property}")
    }
}

/// Every problem of `spec`; empty when Ragnos will accept it.
pub fn validate_spec(spec: &Value) -> Vec<SpecIssue> {
    let mut issues = Vec::new();
    for error in validator().iter_errors(spec) {
        let base = pointer_to_path(error.instance_path().as_str());
        let message = error.to_string();
        let instance = error.instance();
        let value_text = match instance.as_ref() {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        let schema_issue = |path: String, code: &str, params: &[(&str, String)]| SpecIssue {
            path,
            message: message.clone(),
            code: Some(code.into()),
            params: params
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        };
        match error.kind() {
            // One issue per unexpected property, pointing at it.
            ValidationErrorKind::AdditionalProperties { unexpected } => {
                for property in unexpected {
                    issues.push(SpecIssue {
                        path: join(&base, property),
                        message: format!(
                            "unknown property '{property}' (only properties starting with 'x-' may be added)"
                        ),
                        code: Some("unknownProperty".into()),
                        params: [("property".to_string(), property.clone())].into(),
                    });
                }
            }
            ValidationErrorKind::Required { property } => {
                let property = property.as_str().unwrap_or_default().to_string();
                issues.push(schema_issue(
                    base,
                    "requiredProperty",
                    &[("property", property)],
                ));
            }
            ValidationErrorKind::Enum { .. } => {
                issues.push(schema_issue(
                    base,
                    "notAllowedValue",
                    &[("value", value_text)],
                ));
            }
            ValidationErrorKind::Constant { expected_value } => {
                issues.push(schema_issue(
                    base,
                    "constValue",
                    &[("expected", expected_value.to_string())],
                ));
            }
            ValidationErrorKind::Pattern { .. } => {
                let code = if base == "controller" || base.ends_with(".search.controller") {
                    "controllerPattern"
                } else if base == "menu.icon" {
                    "iconPattern"
                } else if base.starts_with("fields[") && base.ends_with(".name") {
                    "fieldNamePattern"
                } else {
                    "patternMismatch"
                };
                issues.push(schema_issue(base, code, &[("value", value_text)]));
            }
            ValidationErrorKind::Type { .. } => {
                issues.push(schema_issue(base, "wrongType", &[]));
            }
            ValidationErrorKind::MinLength { .. } => {
                issues.push(schema_issue(base, "emptyValue", &[]));
            }
            ValidationErrorKind::MinItems { .. } => {
                issues.push(schema_issue(base, "emptyList", &[]));
            }
            _ => issues.push(SpecIssue {
                path: base,
                message,
                code: None,
                params: BTreeMap::new(),
            }),
        }
    }
    // The prose rules read the spec defensively, so they run even when the
    // schema found problems: the user sees every issue at once.
    if spec.is_object() {
        issues.extend(guide_rules(spec));
    }
    issues
}

fn issue(path: String, code: &str, message: String) -> SpecIssue {
    SpecIssue {
        path,
        message,
        code: Some(code.into()),
        params: BTreeMap::new(),
    }
}

/// Rules from docs/spec/dataset-spec.md that the schema does not encode.
fn guide_rules(spec: &Value) -> Vec<SpecIssue> {
    let mut issues = Vec::new();
    let empty = Vec::new();
    let fields = spec
        .get("fields")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    let pk = spec
        .pointer("/primaryKey/name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let auto_increment = spec
        .pointer("/primaryKey/autoIncrement")
        .and_then(Value::as_bool)
        .unwrap_or(true);

    let mut names = HashSet::new();
    let mut pk_index = None;
    for (index, field) in fields.iter().enumerate() {
        let name = field
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !names.insert(name.to_string()) {
            issues.push(issue(
                format!("fields[{index}].name"),
                "duplicateField",
                format!("el campo '{name}' está repetido"),
            ));
        }
        if name == pk {
            pk_index = Some(index);
        }
        if field.get("search").is_some() {
            if field.get("type").is_some() {
                issues.push(issue(
                    format!("fields[{index}].type"),
                    "searchWithType",
                    "un campo con 'search' no lleva 'type'".into(),
                ));
            }
            let rules = field.get("rules").and_then(Value::as_str).unwrap_or("");
            if rules.split('|').any(|r| r.trim() == "integer") {
                issues.push(issue(
                    format!("fields[{index}].rules"),
                    "searchWithInteger",
                    "un campo con 'search' no lleva la regla 'integer'".into(),
                ));
            }
        }
    }

    match (auto_increment, pk_index) {
        (true, Some(index)) => issues.push(issue(
            format!("fields[{index}]"),
            "autoIncrementKeyInFields",
            format!("con autoIncrement true, la clave '{pk}' no va en fields"),
        )),
        (false, None) => issues.push(issue(
            "primaryKey.name".into(),
            "manualKeyNotInFields",
            format!("con autoIncrement false, la clave '{pk}' debe estar en fields"),
        )),
        _ => {}
    }

    // Grid columns and the sort field must be fields of the dataset (or its key).
    let known = |name: &str| names.contains(name) || name == pk;
    if let Some(grid) = spec.get("grid").and_then(Value::as_array) {
        for (index, column) in grid.iter().enumerate() {
            let name = column.as_str().unwrap_or_default();
            if !known(name) {
                issues.push(issue(
                    format!("grid[{index}]"),
                    "unknownGridField",
                    format!("la columna '{name}' no es un campo del dataset"),
                ));
            }
        }
    }
    if let Some(name) = spec.pointer("/sorting/field").and_then(Value::as_str) {
        if !known(name) {
            issues.push(issue(
                "sorting.field".into(),
                "unknownSortField",
                format!("el campo de orden '{name}' no es un campo del dataset"),
            ));
        }
    }
    issues
}
