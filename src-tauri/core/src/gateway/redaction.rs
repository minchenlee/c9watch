//! Schema-driven egress projection. Unknown fields and opaque objects have
//! no output authority, even at the conversation ceiling. `session_fields.json`
//! classes each field of a session card and of a notification.
use serde_json::{Map, Value};
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sensitivity {
    Public,
    Metadata,
    Conversation,
}
impl Sensitivity {
    fn parse(value: &Value) -> Option<Self> {
        match value.as_str() {
            Some("public") => Some(Self::Public),
            Some("metadata") => Some(Self::Metadata),
            Some("conversation") => Some(Self::Conversation),
            _ => None,
        }
    }
}
pub fn schema() -> &'static Value {
    static SCHEMA: OnceLock<Value> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        serde_json::from_str(include_str!("session_fields.json")).expect("embedded field classes")
    })
}
fn resolve<'a>(schema: &'a Value, root: &'a Value) -> &'a Value {
    schema
        .get("$ref")
        .and_then(Value::as_str)
        .and_then(|r| r.strip_prefix("#/$defs/"))
        .and_then(|n| root["$defs"].get(n))
        .unwrap_or(schema)
}
fn fits(value: &Value, schema: &Value, root: &Value, depth: usize) -> bool {
    if depth > 64 {
        return false;
    }
    let schema = resolve(schema, root);
    if let Some(c) = schema.get("const") {
        return value == c;
    }
    if let Some(values) = schema.get("enum").and_then(Value::as_array) {
        return values.contains(value);
    }
    if let Some(alts) = schema
        .get("anyOf")
        .or_else(|| schema.get("oneOf"))
        .and_then(Value::as_array)
    {
        return alts.iter().any(|s| fits(value, s, root, depth + 1));
    }
    let type_matches = |name: &str| match name {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "null" => value.is_null(),
        "boolean" => value.is_boolean(),
        "number" => value.is_number(),
        "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
        _ => false,
    };
    if let Some(t) = schema.get("type") {
        let matched = t.as_str().is_some_and(type_matches)
            || t.as_array()
                .is_some_and(|a| a.iter().filter_map(Value::as_str).any(type_matches));
        if !matched {
            return false;
        }
    }
    if let Some(obj) = value.as_object() {
        if schema["required"].as_array().is_some_and(|required| {
            required
                .iter()
                .filter_map(Value::as_str)
                .any(|k| !obj.contains_key(k))
        }) {
            return false;
        }
        // Discriminator constants select the correct object variant.
        if let Some(props) = schema["properties"].as_object() {
            for (k, s) in props {
                if s.get("const").is_some()
                    && obj.get(k).is_some_and(|v| !fits(v, s, root, depth + 1))
                {
                    return false;
                }
            }
        }
    }
    true
}
pub fn project(value: &Value, schema: &Value, root: &Value, ceiling: Sensitivity) -> Value {
    project_at(value, schema, root, ceiling, 0)
}
fn project_at(
    value: &Value,
    schema: &Value,
    root: &Value,
    ceiling: Sensitivity,
    depth: usize,
) -> Value {
    if depth > 64 {
        return Value::Null;
    }
    let schema = resolve(schema, root);
    if let Some(alts) = schema
        .get("anyOf")
        .or_else(|| schema.get("oneOf"))
        .and_then(Value::as_array)
    {
        let mut projections = alts
            .iter()
            .filter(|s| fits(value, s, root, depth + 1))
            .map(|s| project_at(value, s, root, ceiling, depth + 1));
        let Some(mut common) = projections.next() else {
            return Value::Null;
        };
        // Ambiguous variants only disclose fields every matching variant permits.
        for next in projections {
            if let (Value::Object(a), Value::Object(b)) = (&mut common, &next) {
                a.retain(|k, v| b.get(k) == Some(v));
            } else if common != next {
                common = Value::Null;
            }
        }
        return common;
    }
    match value {
        Value::Object(input) => {
            let mut out = Map::new();
            if let Some(props) = schema["properties"].as_object() {
                for (name, field) in props {
                    let Some(mut class) = Sensitivity::parse(&field["x-sensitivity"]) else {
                        continue;
                    };
                    if let Some(by_type) = field.get("x-sensitivity-by-type") {
                        let declared = input
                            .get(name)
                            .and_then(|v| v["type"].as_str())
                            .and_then(|t| by_type.get(t))
                            .and_then(Sensitivity::parse);
                        class = declared.unwrap_or(Sensitivity::Conversation).max(class);
                        // Unknown value variants have no authority, even at the
                        // conversation ceiling. Set a typed redaction marker.
                        if declared.is_none() || class > ceiling {
                            if input.contains_key(name) {
                                if let Some(flag) = field["x-redaction-flag"].as_str() {
                                    out.insert(flag.into(), true.into());
                                }
                            }
                            continue;
                        }
                    }
                    if class > ceiling {
                        if input.contains_key(name) {
                            if let Some(flag) = field["x-redaction-flag"].as_str() {
                                out.insert(flag.into(), true.into());
                            }
                        }
                        continue;
                    }
                    if let Some(v) = input.get(name) {
                        out.insert(name.clone(), project_at(v, field, root, ceiling, depth + 1));
                    }
                }
            } else if let Some(items) = schema.get("additionalProperties").filter(|s| s.is_object())
            {
                for (name, v) in input {
                    out.insert(name.clone(), project_at(v, items, root, ceiling, depth + 1));
                }
            }
            Value::Object(out)
        }
        Value::Array(input) => Value::Array(
            schema
                .get("items")
                .map(|s| {
                    input
                        .iter()
                        .map(|v| project_at(v, s, root, ceiling, depth + 1))
                        .collect()
                })
                .unwrap_or_default(),
        ),
        _ => {
            if fits(value, schema, root, depth + 1) {
                value.clone()
            } else {
                Value::Null
            }
        }
    }
}
/// A reported session's id is `<source>/<session>`: names the user's hook
/// chose, classed like `reportedSource` (metadata). Other providers' ids are
/// opaque ids, public. Below `metadata`, a reported row gets a stable opaque
/// id instead (`reported-` + 16 hex of SHA-256 of the id), and its key and a
/// notification's `sessionId` follow.
fn opaque_reported_id(value: &mut Value, id_field: &str, ceiling: Sensitivity) {
    use sha2::{Digest, Sha256};
    if ceiling >= Sensitivity::Metadata || value["provider"] != "reported" {
        return;
    }
    let Some(id) = value[id_field].as_str() else {
        return;
    };
    let digest = Sha256::digest(id.as_bytes());
    let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    let opaque = format!("reported-{hex}");
    if let Some(obj) = value.as_object_mut() {
        obj.insert("sessionKey".into(), format!("reported:{opaque}").into());
        obj.insert(id_field.into(), opaque.into());
    }
}

pub fn legacy_sessions(data: &mut Value, ceiling: Sensitivity) {
    let root = schema();
    let session = &root["$defs"]["SessionView"];
    if let Some(sessions) = data.as_array_mut() {
        for value in sessions {
            opaque_reported_id(value, "id", ceiling);
            let mut out = project(value, session, root, ceiling);
            // Required conversation strings are blank on /ws for the old SPA.
            if let (Some(input), Some(output)) = (value.as_object(), out.as_object_mut()) {
                for name in session["required"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    let field = &session["properties"][name];
                    if input.get(name).is_some_and(Value::is_string)
                        && !output.contains_key(name)
                        && field["type"] == "string"
                        && Sensitivity::parse(&field["x-sensitivity"])
                            == Some(Sensitivity::Conversation)
                    {
                        output.insert(name.into(), "".into());
                    }
                }
            }
            *value = out;
        }
    }
}
pub fn legacy_notification(data: &mut Value, ceiling: Sensitivity) {
    let root = schema();
    let had_session_id = data.get("sessionId").is_some();
    let mut input = data.clone();
    opaque_reported_id(
        &mut input,
        if had_session_id { "sessionId" } else { "id" },
        ceiling,
    );
    if had_session_id {
        input["id"] = input["sessionId"].clone();
    }
    let mut out = project(&input, &root["$defs"]["NotificationEvent"], root, ceiling);
    if let Some(obj) = out.as_object_mut() {
        if ceiling < Sensitivity::Conversation {
            // Produced exclusively from projectPath, never from a session title.
            let title = obj
                .get("redactedTitle")
                .and_then(Value::as_str)
                .unwrap_or("c9watch")
                .to_string();
            obj.insert("title".into(), title.into());
        }
        obj.remove("redactedTitle");
        if had_session_id {
            if let Some(id) = obj.remove("id") {
                obj.insert("sessionId".into(), id);
            }
        }
    }
    *data = out;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn unknown_fields_and_nested_opaque_fields_do_not_leave_the_gateway() {
        let fixture = json!({"properties":{"known":{"type":"string","x-sensitivity":"metadata"},"opaque":{"x-sensitivity":"conversation"}}});
        let input =
            json!({"known":"path","unclassified":"secret","opaque":{"unclassified":"secret"}});
        let out = project(&input, &fixture, &json!({}), Sensitivity::Conversation);
        assert_eq!(out, json!({"known":"path","opaque":{}}));
        assert_eq!(
            project(&input, &fixture, &json!({}), Sensitivity::Public),
            json!({})
        );
    }
    #[test]
    fn session_cards_use_classified_projection() {
        let mut data = json!([{"id":"s1","projectPath":"/tmp/project","firstPrompt":"secret","latestMessage":"secret","customTitle":"secret","futureField":"secret"}]);
        legacy_sessions(&mut data, Sensitivity::Metadata);
        assert!(!data.to_string().contains("secret"), "{data}");
        assert_eq!(data[0]["projectPath"], "/tmp/project");
    }
    #[test]
    fn a_reported_card_keeps_its_provider_and_shows_its_source_from_metadata_up() {
        let card = json!([{"id":"my-agent/run-1","provider":"reported","reportedSource":"my-agent","pendingToolName":"shell"}]);
        let mut public = card.clone();
        legacy_sessions(&mut public, Sensitivity::Public);
        assert_eq!(public[0]["provider"], "reported");
        assert!(public[0].get("reportedSource").is_none(), "{public}");
        let mut metadata = card;
        legacy_sessions(&mut metadata, Sensitivity::Metadata);
        assert_eq!(metadata[0]["provider"], "reported");
        assert_eq!(metadata[0]["reportedSource"], "my-agent");
        assert_eq!(metadata[0]["id"], "my-agent/run-1");
    }
    #[test]
    fn below_metadata_a_reported_card_has_an_opaque_stable_id() {
        let card = json!([{"id":"my-agent/run-1","sessionKey":"reported:my-agent/run-1","provider":"reported","reportedSource":"my-agent"}]);
        let mut first = card.clone();
        legacy_sessions(&mut first, Sensitivity::Public);
        let mut second = card;
        legacy_sessions(&mut second, Sensitivity::Public);
        assert_eq!(first, second, "stable across polls");
        let text = first.to_string();
        assert!(
            !text.contains("my-agent") && !text.contains("run-1"),
            "{text}"
        );
        let id = first[0]["id"].as_str().unwrap();
        assert!(id.starts_with("reported-"), "{id}");
        assert_eq!(first[0]["sessionKey"], format!("reported:{id}"));
        // Other providers' ids are untouched.
        let mut codex = json!([{"id":"019f-abc","sessionKey":"codex:019f-abc","provider":"codex"}]);
        legacy_sessions(&mut codex, Sensitivity::Public);
        assert_eq!(codex[0]["id"], "019f-abc");
        // A notification about it carries the same opaque id.
        let mut note = json!({"sessionId":"my-agent/run-1","sessionKey":"reported:my-agent/run-1","provider":"reported","status":"needs_attention","title":"t","redactedTitle":"Reported","body":"b","pid":0,"name":"n","pendingTool":null});
        legacy_notification(&mut note, Sensitivity::Public);
        assert_eq!(note["sessionId"], id, "{note}");
        assert!(!note.to_string().contains("my-agent"), "{note}");
    }
}
