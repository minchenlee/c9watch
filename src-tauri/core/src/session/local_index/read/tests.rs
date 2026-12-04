//! Each read-path merge rule, on temp directories only.

use super::*;
use crate::session::activity::{session_activity_with_index, test_support, ActivitySummary};
use crate::session::local_index::{
    index_path_in, CostDayInput, IndexTitle, SessionMetaInput, SourceRef, TitleSource,
};
use std::path::PathBuf;

struct Fixture {
    dir: tempfile::TempDir,
    index_path: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let index_path = index_path_in(&dir.path().join("data"));
        Self { dir, index_path }
    }

    /// A source file under the temp dir; created when `exists`.
    fn source(&self, name: &str, exists: bool) -> PathBuf {
        let path = self.dir.path().join("sources").join(name);
        if exists {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "{}\n").unwrap();
        }
        path
    }

    /// Index one session with a source, a cost day and a summary; mark it
    /// gone when `gone`.
    fn add(&self, provider: SessionProvider, id: &str, source: &Path, gone: bool, ms: i64) {
        let mut index = LocalIndex::open(&self.index_path).unwrap();
        let identity = SessionIdentity::new(provider, id);
        let input = SessionMetaInput {
            project: Some("/work/app".into()),
            project_name: Some("app".into()),
            title: IndexTitle::new("Kept title", TitleSource::Custom),
            started_ms: Some(ms - 1000),
            last_activity_ms: Some(ms),
            source: Some(SourceRef {
                path: source.to_string_lossy().into_owned(),
                size: Some(3),
                mtime_ns: Some(1),
            }),
            ..SessionMetaInput::new(identity.clone())
        };
        index.upsert_session(&input, 1).unwrap();
        let day = CostDayInput {
            date: "2026-11-02".into(),
            model: "claude-sonnet-4-5".into(),
            timestamp: "2026-11-02T10:00:00Z".into(),
            cost: 2.0,
            cost_available: true,
            input_tokens: 10,
            total_tokens: 10,
            ..CostDayInput::default()
        };
        index.replace_cost_days(&identity, &[day], 1).unwrap();
        let summary = ActivitySummary {
            turns: 2,
            files_changed: vec!["/work/app/a.rs".into()],
            file_edits: 1,
            ..ActivitySummary::default()
        };
        index.set_activity(&identity, &summary, "fp", 1).unwrap();
        if gone {
            index.mark_source_gone(&identity, 2).unwrap();
        }
    }
}

fn live_entry(provider: &str, id: &str, timestamp: u64) -> HistoryEntry {
    HistoryEntry {
        session_id: id.into(),
        display: "live prompt".into(),
        timestamp,
        project: "/work/app".into(),
        project_name: "app".into(),
        custom_title: None,
        codex_title: None,
        cursor_title: None,
        ai_title: None,
        provider: provider.into(),
        surface: None,
        agent_kind: None,
        source_gone: false,
    }
}

fn live_record(provider: &str, id: &str, cost: f64) -> SessionCostRecord {
    SessionCostRecord {
        session_id: id.into(),
        project: "/work/app".into(),
        project_name: "app".into(),
        model: "claude-sonnet-4-5".into(),
        provider: provider.into(),
        surface: None,
        agent_kind: None,
        cost,
        cost_available: true,
        input_tokens: 5,
        cached_input_tokens: 0,
        output_tokens: 0,
        reasoning_output_tokens: 0,
        total_tokens: 5,
        timestamp: "2026-11-03T10:00:00Z".into(),
        date: "2026-11-03".into(),
        session_name: "live".into(),
        source_gone: false,
    }
}

fn keys(entries: &[HistoryEntry]) -> Vec<(String, bool)> {
    entries
        .iter()
        .map(|e| (format!("{}:{}", e.provider, e.session_id), e.source_gone))
        .collect()
}

#[test]
fn a_gone_session_whose_source_is_missing_is_added_and_marked() {
    let f = Fixture::new();
    let missing = f.source("gone.jsonl", false);
    f.add(SessionProvider::ClaudeCode, "gone", &missing, true, 5_000);
    let live = vec![
        live_entry("codex", "live", 9_000),
        live_entry("codex", "old", 1_000),
    ];
    let merged = merge_history(live, Some(&f.index_path));
    assert_eq!(
        keys(&merged),
        [
            ("codex:live".to_string(), false),
            ("claudeCode:gone".to_string(), true),
            ("codex:old".to_string(), false),
        ]
    );
    let gone = &merged[1];
    assert_eq!(gone.display, "");
    assert_eq!(gone.custom_title.as_deref(), Some("Kept title"));
    assert_eq!(gone.timestamp, 5_000);
    assert_eq!(serde_json::to_value(gone).unwrap()["sourceGone"], true);
    // Additive: a live entry's JSON has no such key.
    assert!(serde_json::to_value(&merged[0])
        .unwrap()
        .get("sourceGone")
        .is_none());
}

#[test]
fn live_data_wins_over_the_index() {
    let f = Fixture::new();
    let missing = f.source("s1.jsonl", false);
    f.add(SessionProvider::ClaudeCode, "s1", &missing, true, 5_000);
    let live = vec![live_entry("claudeCode", "s1", 9_000)];
    assert_eq!(merge_history(live.clone(), Some(&f.index_path)), live);

    // The same id under another provider is another session.
    let other = vec![live_entry("codex", "s1", 9_000)];
    assert_eq!(merge_history(other, Some(&f.index_path)).len(), 2);
}

#[test]
fn a_session_whose_source_still_exists_is_not_brought_back() {
    let f = Fixture::new();
    // Marked gone by an earlier import, but the file is there now: the live
    // path left it out for another reason (or could not read it).
    let present = f.source("present.jsonl", true);
    f.add(SessionProvider::Codex, "present", &present, true, 5_000);
    // Not marked gone: never added, whatever the file system says.
    let missing = f.source("unmarked.jsonl", false);
    f.add(SessionProvider::Codex, "unmarked", &missing, false, 5_000);
    let merged = merge_history(Vec::new(), Some(&f.index_path));
    assert!(merged.is_empty(), "{merged:?}");
    assert!(merge_cost_records(Vec::new(), Some(&f.index_path)).is_empty());
    for id in ["present", "unmarked"] {
        assert!(gone_activity(&f.index_path, SessionProvider::Codex, id).is_none());
    }
}

#[test]
fn no_index_or_a_missing_one_leaves_live_data_and_creates_nothing() {
    let f = Fixture::new();
    let live = vec![live_entry("codex", "live", 1)];
    assert_eq!(merge_history(live.clone(), None), live);
    assert_eq!(merge_history(live.clone(), Some(&f.index_path)), live);
    let records = vec![live_record("codex", "live", 1.0)];
    assert_eq!(merge_cost_records(records, Some(&f.index_path)).len(), 1);
    assert!(gone_activity(&f.index_path, SessionProvider::Codex, "live").is_none());
    assert!(!f.index_path.exists());
    assert!(!f.index_path.parent().unwrap().exists());
}

#[test]
fn an_unreadable_index_means_live_data_only() {
    let f = Fixture::new();
    std::fs::create_dir_all(f.index_path.parent().unwrap()).unwrap();
    std::fs::write(&f.index_path, b"this is not a database, just bytes").unwrap();
    let before = std::fs::read(&f.index_path).unwrap();
    let live = vec![live_entry("codex", "live", 1)];
    assert_eq!(merge_history(live.clone(), Some(&f.index_path)), live);
    let records = vec![live_record("codex", "live", 1.0)];
    assert_eq!(merge_cost_records(records, Some(&f.index_path)).len(), 1);
    assert!(gone_activity(&f.index_path, SessionProvider::Codex, "live").is_none());
    assert_eq!(std::fs::read(&f.index_path).unwrap(), before);
}

#[test]
fn an_index_with_a_newer_schema_is_still_read_and_never_rewritten() {
    let f = Fixture::new();
    let missing = f.source("gone.jsonl", false);
    f.add(SessionProvider::ClaudeCode, "gone", &missing, true, 5_000);
    rusqlite::Connection::open(&f.index_path)
        .unwrap()
        .pragma_update(None, "user_version", 99)
        .unwrap();
    let merged = merge_history(Vec::new(), Some(&f.index_path));
    assert_eq!(keys(&merged), [("claudeCode:gone".to_string(), true)]);
    let version: i64 = rusqlite::Connection::open(&f.index_path)
        .unwrap()
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 99);

    // A newer build that renamed the tables: live data only, no error.
    rusqlite::Connection::open(&f.index_path)
        .unwrap()
        .execute_batch(
            "ALTER TABLE sessions RENAME TO sessions_v99; \
             ALTER TABLE cost_days RENAME TO cost_days_v99;",
        )
        .unwrap();
    let live = vec![live_entry("codex", "live", 1)];
    assert_eq!(merge_history(live.clone(), Some(&f.index_path)), live);
    let records = vec![live_record("codex", "live", 1.0)];
    assert_eq!(merge_cost_records(records, Some(&f.index_path)).len(), 1);
    assert!(gone_activity(&f.index_path, SessionProvider::ClaudeCode, "gone").is_none());
}

#[test]
fn cost_adds_gone_sessions_once_and_never_doubles_a_live_one() {
    let f = Fixture::new();
    let missing_a = f.source("a.jsonl", false);
    let missing_b = f.source("b.jsonl", false);
    // `a` is still in the live data (the Claude Code cost cache keeps the
    // records of deleted transcripts), `b` is only in the index.
    f.add(SessionProvider::ClaudeCode, "a", &missing_a, true, 5_000);
    f.add(SessionProvider::ClaudeCode, "b", &missing_b, true, 6_000);
    let live = vec![live_record("claudeCode", "a", 1.0)];
    let merged = merge_cost_records(live, Some(&f.index_path));
    assert_eq!(merged.len(), 2);
    assert!(!merged[0].source_gone);
    let b = &merged[1];
    assert_eq!((b.session_id.as_str(), b.source_gone), ("b", true));
    assert_eq!(b.session_name, "Kept title");
    assert_eq!(b.project, "/work/app");
    let data = crate::session::cost::aggregate(&merged);
    assert_eq!(data.total_cost, 3.0);
    assert_eq!(data.total_tokens, 15);
    let json = serde_json::to_value(&data).unwrap();
    let sessions = json["projectCosts"][0]["sessions"].as_array().unwrap();
    let marked: Vec<_> = sessions
        .iter()
        .map(|s| {
            (
                s["sessionId"].as_str().unwrap(),
                s.get("sourceGone").cloned(),
            )
        })
        .collect();
    assert!(marked.contains(&("b", Some(serde_json::json!(true)))));
    assert!(marked.contains(&("a", None)));
}

#[test]
fn activity_falls_back_to_the_stored_summary_only_after_the_live_lookup_fails() {
    let f = Fixture::new();
    let home = f.dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let missing = f.source("gone.jsonl", false);
    let id = "00000000-0000-4000-8000-0000000000aa";
    f.add(SessionProvider::ClaudeCode, id, &missing, true, 5_000);

    assert!(session_activity_with_index(&home, id, SessionProvider::ClaudeCode, None).is_err());

    let activity =
        session_activity_with_index(&home, id, SessionProvider::ClaudeCode, Some(&f.index_path))
            .unwrap();
    assert!(activity.source_gone);
    assert!(activity.events.is_empty());
    assert_eq!(activity.summary.turns, 2);
    assert_eq!(activity.session_key, format!("claudeCode:{id}"));
    let json = serde_json::to_value(&activity).unwrap();
    assert_eq!(json["sourceGone"], true);
    assert_eq!(json["events"], serde_json::json!([]));

    // Another provider's session with the same id is not this one.
    let codex = session_activity_with_index(&home, id, SessionProvider::Codex, Some(&f.index_path));
    assert!(codex.is_err());
}

/// The live corpus session wins even when the index has a gone row for it,
/// and its JSON is unchanged (no `sourceGone` key).
#[test]
fn activity_of_a_live_session_ignores_the_index() {
    let provider = SessionProvider::ClaudeCode;
    let (_tmp, home) = test_support::staged_corpus_home(provider);
    let id = test_support::corpus_session_id(provider);
    let f = Fixture::new();
    let missing = f.source("gone.jsonl", false);
    f.add(provider, &id, &missing, true, 5_000);
    let activity = session_activity_with_index(&home, &id, provider, Some(&f.index_path)).unwrap();
    assert!(!activity.source_gone);
    assert_eq!(activity, test_support::corpus_activity(provider));
    assert!(serde_json::to_value(&activity)
        .unwrap()
        .get("sourceGone")
        .is_none());
}

#[test]
fn history_and_cost_with_index_on_an_empty_home() {
    let f = Fixture::new();
    let home = f.dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let missing = f.source("gone.jsonl", false);
    f.add(SessionProvider::Codex, "gone", &missing, true, 5_000);
    let entries =
        crate::session::history::get_history_with_index(&home, Some(&f.index_path)).unwrap();
    assert_eq!(keys(&entries), [("codex:gone".to_string(), true)]);
    let cost = crate::session::cost::get_cost_data_with_index(
        &home,
        &home.join("cost-cache.json"),
        Some(&f.index_path),
    )
    .unwrap();
    assert_eq!(cost.total_cost, 2.0);
    assert!(!home.join("cost-cache.json").exists());
}
