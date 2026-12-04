//! CLI contract v1 (roadmap M4): the `schema` number on JSON output, the
//! `--envelope` form of array output, and the JSON Schema files that
//! `c9watch schema <command>` prints.
//!
//! The rules are in `docs/cli-contract.md`. In short: every JSON object a
//! command prints has `schema`; a command that prints an array keeps the
//! array and prints `{schema, items}` only with `--envelope`; a new field
//! needs no new number; removing or renaming a field, changing its type or
//! meaning, or adding a status value needs a new number.
//!
//! The schema files live in `docs/schema/` and are compiled in, so the
//! binary prints exactly the file in the repository.

use serde::Serialize;

/// Schema number of the outputs this module versions: `list`, `status`,
/// `self`, `view`, `history --envelope`, `search`, `stop`, `tasks`, `cost`,
/// `index`, `tree`, `doctor`.
/// `watch`/`wait` (`watch::EVENT_SCHEMA`) and `activity`
/// (`session::activity::ACTIVITY_SCHEMA`) have their own numbers. Each
/// output's number moves on its own; all are 1 in contract v1.
pub const OUTPUT_SCHEMA: u32 = 1;

/// `value` with `schema` added in front of its fields. `value` must
/// serialize as a JSON object (a struct or a `serde_json` object).
#[derive(Serialize)]
pub struct Versioned<'a, T: Serialize> {
    schema: u32,
    #[serde(flatten)]
    inner: &'a T,
}

pub fn versioned<T: Serialize>(inner: &T) -> Versioned<'_, T> {
    Versioned {
        schema: OUTPUT_SCHEMA,
        inner,
    }
}

/// The `--envelope` form of an array output: `{"schema": 1, "items": [...]}`.
pub fn envelope(items: Vec<serde_json::Value>) -> serde_json::Value {
    serde_json::json!({ "schema": OUTPUT_SCHEMA, "items": items })
}

/// Prints `items` as the bare array (the default, unchanged since before
/// contract v1) or, with `--envelope`, as `{schema, items}`.
pub fn print_array(
    items: Vec<serde_json::Value>,
    envelope_requested: bool,
    pretty: bool,
) -> Result<(), String> {
    if envelope_requested {
        super::print_json(&envelope(items), pretty)
    } else {
        super::print_json(&items, pretty)
    }
}

/// Every name `c9watch schema` accepts, with its file in `docs/schema/`.
/// `error` is the `{"error": "..."}` object printed on stderr.
pub const SCHEMAS: &[(&str, &str)] = &[
    (
        "list",
        include_str!("../../../../docs/schema/list.schema.json"),
    ),
    (
        "status",
        include_str!("../../../../docs/schema/status.schema.json"),
    ),
    (
        "self",
        include_str!("../../../../docs/schema/self.schema.json"),
    ),
    (
        "view",
        include_str!("../../../../docs/schema/view.schema.json"),
    ),
    (
        "history",
        include_str!("../../../../docs/schema/history.schema.json"),
    ),
    (
        "search",
        include_str!("../../../../docs/schema/search.schema.json"),
    ),
    (
        "stop",
        include_str!("../../../../docs/schema/stop.schema.json"),
    ),
    (
        "watch",
        include_str!("../../../../docs/schema/watch.schema.json"),
    ),
    (
        "wait",
        include_str!("../../../../docs/schema/wait.schema.json"),
    ),
    (
        "tasks",
        include_str!("../../../../docs/schema/tasks.schema.json"),
    ),
    (
        "activity",
        include_str!("../../../../docs/schema/activity.schema.json"),
    ),
    (
        "cost",
        include_str!("../../../../docs/schema/cost.schema.json"),
    ),
    (
        "index",
        include_str!("../../../../docs/schema/index.schema.json"),
    ),
    (
        "tree",
        include_str!("../../../../docs/schema/tree.schema.json"),
    ),
    (
        "doctor",
        include_str!("../../../../docs/schema/doctor.schema.json"),
    ),
    (
        "error",
        include_str!("../../../../docs/schema/error.schema.json"),
    ),
];

/// Names accepted by `c9watch schema`, in the order of [`SCHEMAS`].
pub fn schema_names() -> Vec<&'static str> {
    SCHEMAS.iter().map(|(name, _)| *name).collect()
}

/// The schema file for `name`, as it is in `docs/schema/`.
pub fn schema_text(name: &str) -> Option<&'static str> {
    SCHEMAS
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, text)| *text)
}

/// `c9watch schema <name>`: prints the schema file unchanged (it is already
/// indented JSON; `--pretty` changes nothing).
pub(super) fn cmd_schema(name: &str) -> Result<(), String> {
    let text = schema_text(name).ok_or_else(|| {
        format!(
            "no schema for '{name}'; known: {}",
            schema_names().join(", ")
        )
    })?;
    print!("{text}");
    if !text.ends_with('\n') {
        println!();
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn versioned_puts_schema_first_and_keeps_the_fields() {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Out {
            session_id: String,
            n: u32,
        }
        let out = Out {
            session_id: "a".into(),
            n: 2,
        };
        assert_eq!(
            serde_json::to_string(&versioned(&out)).unwrap(),
            r#"{"schema":1,"sessionId":"a","n":2}"#
        );
        let value = serde_json::json!({"b": 1, "a": 2});
        assert_eq!(
            serde_json::to_value(versioned(&value)).unwrap(),
            serde_json::json!({"schema": 1, "a": 2, "b": 1})
        );
    }

    #[test]
    fn envelope_wraps_the_array_unchanged() {
        let items = vec![serde_json::json!({"x": 1}), serde_json::json!(2)];
        assert_eq!(
            envelope(items.clone()),
            serde_json::json!({"schema": 1, "items": items})
        );
    }

    #[test]
    fn every_schema_file_is_a_json_schema_with_a_matching_id() {
        for (name, text) in SCHEMAS {
            let schema: serde_json::Value = serde_json::from_str(text)
                .unwrap_or_else(|e| panic!("{name}.schema.json is not JSON: {e}"));
            assert_eq!(
                schema["$schema"], "https://json-schema.org/draft/2020-12/schema",
                "{name}"
            );
            // `$id` is an identifier that carries the schema number (v1),
            // not the path of the file while v1 is current.
            assert_eq!(
                schema["$id"],
                format!(
                    "https://raw.githubusercontent.com/minchenlee/c9watch/main/docs/schema/v1/{name}.schema.json"
                ),
                "{name}"
            );
            assert!(schema["title"].is_string(), "{name}: title");
            assert!(schema["description"].is_string(), "{name}: description");
            assert!(text.ends_with('\n'), "{name}: no final newline");
        }
    }

    // ── Goldens against the schema files ───────────────────────────
    //
    // Validator: the `jsonschema` crate (dev-dependency, default features
    // off: no network or file access; every `$ref` is inside its file).

    use serde_json::Value;
    use std::path::Path;

    pub(in crate::cli) fn schema_value(name: &str) -> Value {
        serde_json::from_str(schema_text(name).unwrap()).unwrap()
    }

    /// `schema` with `additionalProperties: false` on every object schema
    /// that lists `properties` and says nothing about other properties. The
    /// published files stay open (new fields are not breaking); a golden
    /// that passes the closed copy has no field the schema does not name.
    pub(in crate::cli) fn closed(schema: Value) -> Value {
        match schema {
            Value::Object(mut map) => {
                if map.contains_key("properties") && !map.contains_key("additionalProperties") {
                    map.insert("additionalProperties".into(), Value::Bool(false));
                }
                Value::Object(map.into_iter().map(|(k, v)| (k, closed(v))).collect())
            }
            Value::Array(items) => Value::Array(items.into_iter().map(closed).collect()),
            other => other,
        }
    }

    /// Placeholders the golden tests write for values that differ between
    /// runs, put back as values of the right type.
    /// `<TIME>` is a time string, except for the `timestamp` of a history
    /// entry, which is milliseconds since the epoch.
    fn denormalize(value: Value) -> Value {
        match value {
            Value::String(s) if s == "<PID>" => Value::from(4242),
            Value::String(s) if s == "<TIME>" => Value::from("2026-01-01T00:00:00+00:00"),
            Value::Array(items) => Value::Array(items.into_iter().map(denormalize).collect()),
            Value::Object(map) => {
                let history_entry = map.contains_key("firstPrompt") && map.contains_key("display");
                Value::Object(
                    map.into_iter()
                        .map(|(k, v)| match v {
                            Value::String(s)
                                if history_entry && k == "timestamp" && s == "<TIME>" =>
                            {
                                (k, Value::from(1_767_225_600_000_u64))
                            }
                            v => (k, denormalize(v)),
                        })
                        .collect(),
                )
            }
            other => other,
        }
    }

    pub(in crate::cli) fn assert_valid(schema_name: &str, instance: &Value, golden: &str) {
        assert_valid_against(schema_value(schema_name), schema_name, instance, golden);
    }

    /// [`assert_valid`] with the schema given: the published copy and the
    /// closed one.
    pub(in crate::cli) fn assert_valid_against(
        schema: Value,
        schema_name: &str,
        instance: &Value,
        golden: &str,
    ) {
        for (label, schema) in [("published", schema.clone()), ("closed", closed(schema))] {
            let validator = jsonschema::validator_for(&schema)
                .unwrap_or_else(|e| panic!("{schema_name}.schema.json: {e}"));
            let errors: Vec<String> = validator
                .iter_errors(instance)
                .map(|e| format!("{} at {}", e, e.instance_path()))
                .collect();
            assert!(
                errors.is_empty(),
                "{golden} does not match the {label} {schema_name}.schema.json:\n{}",
                errors.join("\n")
            );
        }
    }

    /// Which schema a golden file follows, from its name: the part before
    /// the first `-`. `index-gone-<command>` goldens are the output of
    /// `<command>` over the local index.
    fn schema_of_golden(file: &str) -> &'static str {
        let stem = file.trim_end_matches(".json");
        let stem = stem.strip_prefix("index-gone-").unwrap_or(stem);
        let command = stem.split('-').next().unwrap_or(stem);
        schema_names()
            .into_iter()
            .find(|name| *name == command)
            .unwrap_or_else(|| panic!("golden {file}: no schema named {command:?}"))
    }

    /// Every JSON golden in `tests/fixtures/cli-golden/` matches the schema
    /// of its command (roadmap M4). A golden is either the printed JSON
    /// itself, or `{"exit", "stdout", "stderr"}`; then each stdout value is
    /// checked against the command's schema and each stderr value against
    /// `error`. A text value in a stream (a usage error) is skipped.
    #[test]
    fn every_golden_matches_its_schema() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cli-golden");
        let mut checked = 0;
        let mut entries: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        entries.sort();
        for path in entries {
            let file = path.file_name().unwrap().to_string_lossy().into_owned();
            if !file.ends_with(".json") {
                continue; // `mail-*.txt`: text of removed commands.
            }
            let schema_name = schema_of_golden(&file);
            let golden: Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            let golden = denormalize(golden);
            let is_run = golden.as_object().is_some_and(|o| {
                o.len() == 3
                    && ["exit", "stdout", "stderr"]
                        .iter()
                        .all(|k| o.contains_key(*k))
            });
            if is_run {
                for value in golden["stdout"].as_array().unwrap() {
                    if !value.is_string() {
                        assert_valid(schema_name, value, &file);
                    }
                }
                for value in golden["stderr"].as_array().unwrap() {
                    if !value.is_string() {
                        assert_valid("error", value, &file);
                    }
                }
            } else {
                assert_valid(schema_name, &golden, &file);
            }
            checked += 1;
        }
        assert!(checked >= 29, "only {checked} goldens checked");
    }

    /// The `alert` lines of `watch --alert-*` (roadmap M11) match the
    /// `watch` schema, published and closed: every field they print is
    /// named there. No golden runs `watch` with alerts (an alert needs
    /// minutes of waiting), so each rule's line is built here.
    #[test]
    fn alert_lines_match_the_watch_schema() {
        use crate::session::alerts::{Alert, AlertRule};
        use crate::session::{SessionProvider, SessionStatus};
        let base = Alert {
            rule: AlertRule::Stalled,
            session_key: "claudeCode:a".into(),
            session_id: "a".into(),
            provider: SessionProvider::ClaudeCode,
            status: SessionStatus::Working,
            since_ms: Some(1_767_225_600_000),
            minutes: Some(15),
            cost_usd: None,
            threshold_usd: None,
        };
        let lines = [
            base.clone(),
            Alert {
                rule: AlertRule::Waiting,
                status: SessionStatus::WaitingForInput,
                minutes: Some(30),
                ..base.clone()
            },
            Alert {
                rule: AlertRule::Cost,
                since_ms: None,
                minutes: None,
                cost_usd: Some(5.42),
                threshold_usd: Some(5.0),
                ..base.clone()
            },
            Alert {
                rule: AlertRule::Error,
                status: SessionStatus::WaitingForInput,
                minutes: None,
                ..base
            },
        ];
        for alert in lines {
            let line = alert.event_json("2026-01-01T00:30:00+00:00");
            assert_valid("watch", &line, &format!("alert {}", alert.rule.as_str()));
        }
    }

    /// `self` prints `versioned(full_session(..))`, the full form of a
    /// `list` session with `schema`. No golden runs `self` (it needs a
    /// Claude Code parent process), so the sessions of every per-provider
    /// `list` golden (`list-<provider>.json`, built from the corpus or, for a
    /// provider with no real record yet, from a fixture labelled synthetic)
    /// are checked as `self` objects against the published and the closed
    /// copy; an unnamed field fails.
    #[test]
    fn list_golden_sessions_match_the_self_schema() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cli-golden");
        // `list-<provider>.json`, the key in kebab case (`list-claude-code`),
        // for every provider of the registry that has one.
        let goldens: Vec<String> = crate::harness::registry()
            .providers
            .iter()
            .map(|e| {
                let kebab: String = e
                    .provider
                    .as_key()
                    .chars()
                    .flat_map(|c| {
                        if c.is_ascii_uppercase() {
                            vec!['-', c.to_ascii_lowercase()]
                        } else {
                            vec![c]
                        }
                    })
                    .collect();
                format!("list-{kebab}")
            })
            .filter(|g| dir.join(format!("{g}.json")).is_file())
            .collect();
        // The corpus replays are among them.
        for corpus in [
            "list-claude-code",
            "list-codex",
            "list-cursor",
            "list-pi",
            "list-opencode",
        ] {
            assert!(goldens.iter().any(|g| g == corpus), "{corpus} is missing");
        }
        let mut checked = 0;
        for golden in &goldens {
            let golden = golden.as_str();
            let path = dir.join(format!("{golden}.json"));
            let list: Value =
                denormalize(serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap());
            for session in list["sessions"].as_array().unwrap() {
                let mut own = session.clone();
                own["schema"] = Value::from(OUTPUT_SCHEMA);
                assert_valid("self", &own, golden);
                let mut extra = own.clone();
                extra["unnamedField"] = Value::from(1);
                assert!(!jsonschema::validator_for(&closed(schema_value("self")))
                    .unwrap()
                    .is_valid(&extra));
                checked += 1;
            }
        }
        // At least one session per golden.
        assert!(checked >= goldens.len(), "only {checked} sessions checked");
    }

    /// Roadmap M2's additive fields are named in the schema files: a
    /// golden with them still matches the closed copies. No golden prints
    /// them (the corpus sessions are certain and readable).
    #[test]
    fn m2_fields_are_named_in_the_schema_files() {
        let golden = |name: &str| -> Value {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/cli-golden")
                .join(format!("{name}.json"));
            denormalize(serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap())
        };
        let mut list = golden("list-claude-code");
        let session = &mut list["sessions"][0];
        session["status"] = Value::from("Connecting");
        session["statusCertainty"] = Value::from("uncertain");
        session["statusCertaintyReason"] = Value::from("the stop reason \"x\"");
        list["diagnostics"]["unreadableSources"] = serde_json::json!([
            {"provider": "codex", "reason": "~/.codex/sessions is not a folder."}
        ]);
        assert_valid("list", &list, "list-claude-code + M2 fields");

        let mut own = list["sessions"][0].clone();
        own["schema"] = Value::from(OUTPUT_SCHEMA);
        assert_valid("self", &own, "self + M2 fields");

        // `tree`: the session of a node is a `list` session; diagnostics
        // are `list`'s.
        let mut tree = golden("tree");
        let node = &mut tree["roots"][0];
        assert!(node["session"].is_object(), "tree golden: no session node");
        node["status"] = Value::from("Connecting");
        node["session"]["status"] = Value::from("Connecting");
        node["session"]["statusCertainty"] = Value::from("uncertain");
        node["session"]["statusCertaintyReason"] = Value::from("the stop reason \"x\"");
        tree["diagnostics"]["unreadableSources"] = serde_json::json!([
            {"provider": "codex", "reason": "~/.codex/sessions is not a folder."}
        ]);
        assert_valid("tree", &tree, "tree + M2 fields");

        let mut status = golden("status")["stdout"][0].clone();
        status["uncertain"] = Value::from(1);
        assert_valid("status", &status, "status + uncertain");
        status["uncertain"] = Value::from(0);
        assert!(!jsonschema::validator_for(&schema_value("status"))
            .unwrap()
            .is_valid(&status));
    }

    /// The checks above can fail: a field the schema does not name fails the
    /// closed copy, and a fifth status value fails both.
    #[test]
    fn the_schema_check_rejects_unnamed_fields_and_new_status_values() {
        let golden = "list-claude-code.json";
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/cli-golden")
            .join(golden);
        let good =
            denormalize(serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap());
        let is_valid = |schema: &Value, instance: &Value| {
            jsonschema::validator_for(schema)
                .unwrap()
                .is_valid(instance)
        };
        assert!(is_valid(&closed(schema_value("list")), &good));

        let mut extra = good.clone();
        extra["sessions"][0]["unnamedField"] = Value::from(1);
        assert!(is_valid(&schema_value("list"), &extra));
        assert!(!is_valid(&closed(schema_value("list")), &extra));

        let mut status = good.clone();
        status["sessions"][0]["status"] = Value::from("NeedsPermission");
        assert!(!is_valid(&schema_value("list"), &status));

        let mut schema = good;
        schema["schema"] = Value::from(2);
        assert!(!is_valid(&schema_value("list"), &schema));
    }

    /// The `$defs` shared by several files are the same in each.
    #[test]
    fn shared_definitions_are_the_same_in_every_file() {
        let mut seen: std::collections::BTreeMap<String, (String, Value)> = Default::default();
        for name in schema_names() {
            let schema = schema_value(name);
            let Some(defs) = schema["$defs"].as_object() else {
                continue;
            };
            for (def, value) in defs {
                // `session` in `cost` is the cost of one session, not a live session.
                let key = if name == "cost" && !matches!(def.as_str(), "provider") {
                    format!("cost/{def}")
                } else if name == "activity" && def == "cost" {
                    "activity/cost".to_string()
                } else {
                    def.clone()
                };
                match seen.get(&key) {
                    Some((first, earlier)) => {
                        assert_eq!(earlier, value, "$defs/{def} differs in {first} and {name}")
                    }
                    None => {
                        seen.insert(key, (name.to_string(), value.clone()));
                    }
                }
            }
        }
        assert!(seen.contains_key("session") && seen.contains_key("status"));

        // `self` lists the session fields itself (so its closed copy works):
        // they are `list`'s session plus `schema`.
        let own = schema_value("self");
        let session = &schema_value("list")["$defs"]["session"];
        let mut properties = own["properties"].as_object().unwrap().clone();
        assert!(properties.remove("schema").is_some());
        assert_eq!(&Value::Object(properties), &session["properties"]);
        let mut required = own["required"].as_array().unwrap().clone();
        assert_eq!(required.remove(0), "schema");
        assert_eq!(&Value::Array(required), &session["required"]);
    }

    /// The frozen status values are the ones the code serializes.
    #[test]
    fn status_enum_is_the_four_frozen_values() {
        use crate::session::SessionStatus;
        let want: Vec<Value> = [
            SessionStatus::Working,
            SessionStatus::NeedsAttention,
            SessionStatus::WaitingForInput,
            SessionStatus::Connecting,
        ]
        .iter()
        .map(|s| serde_json::to_value(s).unwrap())
        .collect();
        for name in ["list", "status", "self", "watch", "wait"] {
            assert_eq!(
                schema_value(name)["$defs"]["status"]["enum"],
                Value::Array(want.clone()),
                "{name}"
            );
        }
    }
}
