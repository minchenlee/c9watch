//! How well c9watch understands a harness's records (roadmap M2).
//!
//! Three cases are kept apart:
//!
//! - **(a) unknown but harmless record types**: counted in
//!   [`RecordHealth::unknown_types`]; the status is computed as usual.
//! - **(b) the data the status needs is not understood**: the last
//!   status-bearing record could not be read, or carries a value c9watch
//!   does not know. [`RecordHealth::uncertain`] holds why; the session is
//!   shown as uncertain (`statusCertainty`), never with a confident status.
//! - **(c) a whole source cannot be read**: not here; see
//!   `crate::harness::check_data_root` and `DetectionDiagnostics::unreadable_sources`.
//!
//! A last line without its newline is a record the harness is still
//! writing. It is never counted and never makes a session uncertain.

use super::source::SessionProvider;
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};

/// At most this many distinct type names are kept; the rest count as
/// [`OTHER_TYPE`].
pub(crate) const MAX_TYPE_NAMES: usize = 32;
/// Name counted for a type that is too long, has unusual characters, or
/// comes after [`MAX_TYPE_NAMES`] other names.
pub(crate) const OTHER_TYPE: &str = "(other)";
/// Name counted for a record without a type.
pub(crate) const NO_TYPE: &str = "(none)";
/// Bytes read from the end of a Claude Code transcript on each poll.
pub(crate) const LIVE_TAIL_BYTES: u64 = 256 * 1024;

/// Stop reasons of the Messages API that Claude Code writes. Each one means
/// the turn stopped or a tool call follows; any other value is (b).
const CLAUDE_STOP_REASONS: &[&str] = &[
    "end_turn",
    "tool_use",
    "max_tokens",
    "stop_sequence",
    "pause_turn",
    "refusal",
    "model_context_window_exceeded",
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecordHealth {
    /// Complete records read (lines, valid JSON or not).
    pub records: u64,
    /// Records of a type the registry does not list, by type name: (a).
    pub unknown_types: BTreeMap<String, u64>,
    /// Complete lines that are not JSON.
    pub unreadable_records: u64,
    /// Why the status cannot be trusted, from the last status-bearing
    /// record: (b). A later record that is understood clears it.
    pub uncertain: Option<String>,
}

impl RecordHealth {
    /// One complete line (without its newline).
    pub(crate) fn observe_line(&mut self, provider: SessionProvider, line: &str) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        match serde_json::from_str::<Value>(line) {
            Ok(value) => self.observe_value(provider, &value),
            Err(_) => self.observe_unreadable(provider),
        }
    }

    /// A complete line that is not JSON. Whatever it held, the status after
    /// it cannot be trusted until a record c9watch understands follows.
    /// Codex is the exception: no record clears its uncertainty (its status
    /// reads three event types only), so one bad line would mark the session
    /// for good; the line is counted, and the status left as it is.
    pub(crate) fn observe_unreadable(&mut self, provider: SessionProvider) {
        self.records += 1;
        self.unreadable_records += 1;
        if !matches!(provider, SessionProvider::Codex | SessionProvider::Opencode) {
            self.uncertain = Some("a record c9watch cannot read".to_string());
        }
    }

    /// One parsed record.
    pub(crate) fn observe_value(&mut self, provider: SessionProvider, value: &Value) {
        self.records += 1;
        let name = record_type(provider, value);
        if !crate::harness::is_known_record_type(provider, &name) {
            self.count_unknown(&name);
        }
        match provider {
            SessionProvider::ClaudeCode => self.claude_status_record(value),
            SessionProvider::Cursor => {
                if let Some(role) = value.get("role") {
                    self.uncertain = match role.as_str() {
                        Some("user" | "assistant") => None,
                        _ => Some(format!(
                            "a Cursor message with the role {}",
                            describe(role.as_str())
                        )),
                    };
                } else if value.get("type").and_then(Value::as_str) == Some("turn_ended") {
                    self.uncertain = None;
                }
            }
            SessionProvider::Pi => {
                if value.get("type").and_then(Value::as_str) == Some("message") {
                    let role = value.pointer("/message/role").and_then(Value::as_str);
                    match role {
                        Some("user" | "assistant" | "toolResult" | "system") => {
                            self.uncertain = None
                        }
                        // Pi 1.3.0 writes a `!command` result (`bashExecution`,
                        // often the last record of a turn) and extension
                        // messages (`custom`): known, and neither sets nor
                        // clears uncertainty, as they say nothing about the
                        // turn.
                        Some("bashExecution" | "custom") => {}
                        other => {
                            self.uncertain =
                                Some(format!("a Pi message with the role {}", describe(other)))
                        }
                    }
                }
            }
            // Codex's lifecycle reads task_started / task_complete /
            // turn_aborted only; other records never change it, so an
            // unknown one is (a), not (b). OpenCode has no record files;
            // a reported session has no records at all (only its status).
            SessionProvider::Codex | SessionProvider::Opencode | SessionProvider::Reported => {}
        }
    }

    fn claude_status_record(&mut self, value: &Value) {
        let kind = value.get("type").and_then(Value::as_str);
        if !matches!(kind, Some("user" | "assistant")) {
            return;
        }
        let kind = kind.unwrap_or_default();
        if serde_json::from_value::<super::SessionEntry>(value.clone()).is_err() {
            self.uncertain = Some(format!("a Claude Code {kind} record c9watch cannot read"));
            return;
        }
        if kind == "assistant" {
            match value.pointer("/message/stop_reason") {
                None | Some(Value::Null) => {}
                Some(Value::String(reason)) if CLAUDE_STOP_REASONS.contains(&reason.as_str()) => {}
                Some(other) => {
                    self.uncertain = Some(format!("the stop reason {}", describe(other.as_str())));
                    return;
                }
            }
        }
        self.uncertain = None;
    }

    fn count_unknown(&mut self, name: &str) {
        let name =
            if self.unknown_types.contains_key(name) || self.unknown_types.len() < MAX_TYPE_NAMES {
                name
            } else {
                OTHER_TYPE
            };
        *self.unknown_types.entry(name.to_string()).or_insert(0) += 1;
    }

    /// Adds `other`'s counts. `uncertain` is per session and not merged.
    pub(crate) fn add_counts(&mut self, other: &RecordHealth) {
        self.records += other.records;
        self.unreadable_records += other.unreadable_records;
        for (name, count) in &other.unknown_types {
            let name = if self.unknown_types.contains_key(name)
                || self.unknown_types.len() < MAX_TYPE_NAMES
            {
                name.as_str()
            } else {
                OTHER_TYPE
            };
            *self.unknown_types.entry(name.to_string()).or_insert(0) += count;
        }
    }
}

/// A value from a record, quoted when it is a short plain name, for a
/// reason the user reads. Anything else is not repeated.
fn describe(value: Option<&str>) -> String {
    match value {
        Some(v) if is_plain_name(v) => format!("\"{v}\""),
        Some(_) => "c9watch does not know".to_string(),
        None => "missing".to_string(),
    }
}

fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 48
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

/// The record's type as the registry names it: `type` (Claude Code, Codex,
/// Pi), `message:<role>` for a Pi message, and the role (or `type` when
/// there is none) for Cursor. Names that are not short plain names are
/// counted as [`OTHER_TYPE`], so no record content is repeated.
pub(crate) fn record_type(provider: SessionProvider, value: &Value) -> String {
    let raw_type = value.get("type").and_then(Value::as_str);
    let name = match provider {
        SessionProvider::Cursor => value
            .get("role")
            .and_then(Value::as_str)
            .or(raw_type)
            .map(str::to_string),
        SessionProvider::Pi if raw_type == Some("message") => Some(format!(
            "message:{}",
            value
                .pointer("/message/role")
                .and_then(Value::as_str)
                .unwrap_or("")
        )),
        _ => raw_type.map(str::to_string),
    };
    match name {
        None => NO_TYPE.to_string(),
        Some(name) if is_plain_name(&name) => name,
        Some(_) => OTHER_TYPE.to_string(),
    }
}

/// Complete lines of the last `max_bytes` of `file`. A first line cut by
/// the window and a last line without its newline are left out.
pub(crate) fn tail_lines(mut file: std::fs::File, max_bytes: u64) -> std::io::Result<Vec<String>> {
    let len = file.metadata()?.len();
    let start = len.saturating_sub(max_bytes);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take(max_bytes).read_to_end(&mut bytes)?;
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if start > 0 {
        match text.find('\n') {
            Some(i) => {
                text.drain(..=i);
            }
            None => return Ok(Vec::new()),
        }
    }
    let complete = match text.rfind('\n') {
        Some(i) => &text[..i],
        None => return Ok(Vec::new()),
    };
    Ok(complete.split('\n').map(str::to_string).collect())
}

/// [`RecordHealth`] of the last `max_bytes` of `file`.
pub(crate) fn scan_tail(
    provider: SessionProvider,
    file: std::fs::File,
    max_bytes: u64,
) -> std::io::Result<RecordHealth> {
    let mut health = RecordHealth::default();
    for line in tail_lines(file, max_bytes)? {
        health.observe_line(provider, &line);
    }
    Ok(health)
}

/// Feeds the lines of a reader that reads every line, including a last one
/// without a newline (Pi): a line that is not JSON counts only once another
/// line follows it, since the last one may still be written.
#[derive(Debug, Default)]
pub(crate) struct LineObserver {
    pending_unreadable: bool,
}

impl LineObserver {
    pub(crate) fn value(
        &mut self,
        health: &mut RecordHealth,
        provider: SessionProvider,
        value: &Value,
    ) {
        self.flush(health, provider);
        health.observe_value(provider, value);
    }

    pub(crate) fn unreadable(&mut self, health: &mut RecordHealth, provider: SessionProvider) {
        self.flush(health, provider);
        self.pending_unreadable = true;
    }

    fn flush(&mut self, health: &mut RecordHealth, provider: SessionProvider) {
        if std::mem::take(&mut self.pending_unreadable) {
            health.observe_unreadable(provider);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn scan(provider: SessionProvider, text: &str) -> RecordHealth {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(text.as_bytes()).unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
        scan_tail(provider, file, 1 << 20).unwrap()
    }

    const CLAUDE_END: &str = r#"{"type":"assistant","uuid":"u2","timestamp":"2026-01-01T00:00:01Z","message":{"role":"assistant","model":"m","id":"msg_1","content":[{"type":"text","text":"done"}],"stop_reason":"end_turn"}}"#;

    #[test]
    fn unknown_types_are_counted_and_do_not_make_the_status_uncertain() {
        let text = format!(
            "{}\n{}\n{}\n",
            CLAUDE_END, r#"{"type":"brand-new-record"}"#, r#"{"type":"brand-new-record"}"#
        );
        let health = scan(SessionProvider::ClaudeCode, &text);
        assert_eq!(health.records, 3);
        assert_eq!(health.unknown_types.get("brand-new-record"), Some(&2));
        assert_eq!(health.uncertain, None);
    }

    #[test]
    fn an_unknown_stop_reason_makes_the_status_uncertain_until_a_known_record() {
        let odd = CLAUDE_END.replace("end_turn", "handed_off");
        let health = scan(SessionProvider::ClaudeCode, &format!("{odd}\n"));
        assert_eq!(
            health.uncertain.as_deref(),
            Some("the stop reason \"handed_off\"")
        );
        let health = scan(
            SessionProvider::ClaudeCode,
            &format!("{odd}\n{CLAUDE_END}\n"),
        );
        assert_eq!(health.uncertain, None);
    }

    #[test]
    fn a_status_record_that_does_not_parse_is_uncertain() {
        let health = scan(
            SessionProvider::ClaudeCode,
            "{\"type\":\"assistant\",\"message\":\"a new shape\"}\n",
        );
        assert_eq!(
            health.uncertain.as_deref(),
            Some("a Claude Code assistant record c9watch cannot read")
        );
    }

    #[test]
    fn a_last_line_without_newline_is_never_counted() {
        let text = format!("{CLAUDE_END}\n{{\"type\":\"assistant\",\"mess");
        let health = scan(SessionProvider::ClaudeCode, &text);
        assert_eq!(health.records, 1);
        assert_eq!(health.unreadable_records, 0);
        assert_eq!(health.uncertain, None);
    }

    #[test]
    fn a_complete_line_that_is_not_json_is_unreadable() {
        let health = scan(SessionProvider::Pi, "not json\n");
        assert_eq!(health.unreadable_records, 1);
        assert!(health.uncertain.is_some());
    }

    /// The review's case: nothing clears a Codex session's uncertainty, so a
    /// line that is not JSON is counted but does not mark it uncertain.
    #[test]
    fn a_codex_line_that_is_not_json_does_not_make_it_uncertain() {
        let health = scan(
            SessionProvider::Codex,
            "not json\n{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_complete\"}}\n",
        );
        assert_eq!(health.unreadable_records, 1);
        assert_eq!(health.uncertain, None);
    }

    #[test]
    fn a_cut_first_line_is_skipped() {
        let mut file = tempfile::tempfile().unwrap();
        write!(
            file,
            "{{\"type\":\"session_meta\"}}\n{{\"type\":\"event_msg\"}}\n"
        )
        .unwrap();
        let lines = tail_lines(file, 22).unwrap();
        assert_eq!(lines, vec![r#"{"type":"event_msg"}"#.to_string()]);
    }

    #[test]
    fn cursor_and_pi_unknown_roles_are_uncertain() {
        let cursor = scan(SessionProvider::Cursor, "{\"role\":\"narrator\"}\n");
        assert_eq!(
            cursor.uncertain.as_deref(),
            Some("a Cursor message with the role \"narrator\"")
        );
        assert_eq!(cursor.unknown_types.get("narrator"), Some(&1));
        let pi = scan(
            SessionProvider::Pi,
            "{\"type\":\"message\",\"message\":{\"role\":\"oracle\"}}\n",
        );
        assert_eq!(
            pi.uncertain.as_deref(),
            Some("a Pi message with the role \"oracle\"")
        );
        assert_eq!(pi.unknown_types.get("message:oracle"), Some(&1));
    }

    #[test]
    fn type_names_are_bounded_and_never_repeat_content() {
        let mut health = RecordHealth::default();
        for i in 0..40 {
            health.observe_value(
                SessionProvider::Codex,
                &serde_json::json!({ "type": format!("t{i}") }),
            );
        }
        health.observe_value(
            SessionProvider::Codex,
            &serde_json::json!({ "type": "a secret prompt with spaces" }),
        );
        assert_eq!(health.unknown_types.len(), MAX_TYPE_NAMES + 1);
        assert_eq!(health.unknown_types.get(OTHER_TYPE), Some(&9));
    }

    #[test]
    fn a_pending_unreadable_last_line_is_not_counted() {
        let mut health = RecordHealth::default();
        let mut observer = LineObserver::default();
        observer.unreadable(&mut health, SessionProvider::Pi);
        assert_eq!(health.unreadable_records, 0);
        observer.value(
            &mut health,
            SessionProvider::Pi,
            &serde_json::json!({"type":"session"}),
        );
        assert_eq!(health.unreadable_records, 1);
    }
}
