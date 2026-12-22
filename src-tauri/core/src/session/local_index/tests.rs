//! Tests of the local index store. Temp directories only.

use super::*;
use crate::session::activity::ActivityCost;
use std::fs;
use std::path::Path;

const DAY: i64 = 24 * 60 * 60 * 1000;

fn temp() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn index_in(dir: &Path) -> PathBuf {
    index_path_in(dir)
}

fn id(provider: SessionProvider, session: &str) -> SessionIdentity {
    SessionIdentity::new(provider, session)
}

fn meta(session: &str, last_ms: i64) -> SessionMetaInput {
    SessionMetaInput {
        project: Some("/work/app".into()),
        project_name: Some("app".into()),
        surface: Some("cli".into()),
        agent_kind: Some("main".into()),
        title: IndexTitle::new("Release prep", TitleSource::Custom),
        started_ms: Some(last_ms - 1000),
        last_activity_ms: Some(last_ms),
        source: Some(SourceRef {
            path: format!("/home/u/.claude/projects/-work-app/{session}.jsonl"),
            size: Some(1234),
            mtime_ns: Some(42),
        }),
        ..SessionMetaInput::new(id(SessionProvider::ClaudeCode, session))
    }
}

fn day(date: &str, model: &str, cost: f64, tokens: u64) -> CostDayInput {
    CostDayInput {
        date: date.into(),
        model: model.into(),
        timestamp: format!("{date}T10:00:00Z"),
        cost,
        cost_available: true,
        input_tokens: tokens,
        cached_input_tokens: 1,
        output_tokens: 2,
        reasoning_output_tokens: 0,
        total_tokens: tokens + 2,
        counting: 2,
    }
}

fn summary(files: usize) -> ActivitySummary {
    ActivitySummary {
        started_at: Some("2026-11-01T10:00:00Z".into()),
        ended_at: Some("2026-11-01T11:00:00Z".into()),
        turns: 3,
        files_changed: (0..files)
            .map(|i| format!("/work/app/src/f{i:04}.rs"))
            .collect(),
        file_edits: files as u32,
        commands: 4,
        subagents: 1,
        tool_calls: 0,
        waits: 2,
        wait_ms: 5000,
        waiting_since: Some("2026-11-01T11:00:00Z".into()),
        active_ms: 60_000,
        cost: Some(ActivityCost {
            cost: Some(1.5),
            cost_available: true,
            model: Some("claude-sonnet-4-5".into()),
            input_tokens: 10,
            cached_input_tokens: 2,
            cache_write_tokens: 4,
            output_tokens: 3,
            reasoning_output_tokens: 0,
            total_tokens: 13,
            cache_write_tokens_unknown: false,
        }),
    }
}

/// A representative set of writes.
fn write_sample(index: &mut LocalIndex, now: i64) {
    index.upsert_session(&meta("s1", 10 * DAY), now).unwrap();
    index.upsert_session(&meta("s2", 20 * DAY), now).unwrap();
    let s1 = id(SessionProvider::ClaudeCode, "s1");
    index
        .set_activity(&s1, &summary(3), "1234:42", now)
        .unwrap();
    index
        .merge_cost_days(
            &s1,
            &[
                day("2026-11-01", "claude-sonnet-4-5", 0.5, 100),
                day("2026-11-02", "claude-opus-4-1", 2.0, 300),
            ],
            now,
        )
        .unwrap();
    index.mark_source_gone(&s1, now).unwrap();
    index.set_retention_days(Some(400)).unwrap();
}

fn raw(path: &Path) -> rusqlite::Connection {
    rusqlite::Connection::open(path).unwrap()
}

/// The database and its WAL, concatenated.
/// The database, `-wal` and `-shm` bytes together.
fn db_bytes(path: &Path) -> Vec<u8> {
    let mut bytes = fs::read(path).unwrap();
    for suffix in ["-wal", "-shm"] {
        let mut side = path.as_os_str().to_owned();
        side.push(suffix);
        if let Ok(more) = fs::read(PathBuf::from(side)) {
            bytes.extend(more);
        }
    }
    bytes
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

// ── Paths ───────────────────────────────────────────────────────────

#[test]
fn index_path_is_under_the_tauri_app_data_dir() {
    let conf: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../tauri.conf.json"))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(conf["identifier"], DATA_DIR_NAME);
    assert_eq!(
        index_path_in(Path::new("/data")),
        Path::new("/data/com.minchenlee.c9watch/local-index.sqlite3")
    );
    assert_eq!(
        default_index_path(),
        dirs::data_dir().map(|d| d.join(DATA_DIR_NAME).join(INDEX_FILE_NAME))
    );
}

// ── Open and migrate ────────────────────────────────────────────────

#[test]
fn fresh_file_is_created_and_migrated_to_v1() {
    let dir = temp();
    let path = index_in(&dir.path().join("nested"));
    let index = LocalIndex::open(&path).unwrap();
    assert_eq!(index.schema_version(), SCHEMA_VERSION);
    assert!(!index.is_read_only());
    assert_eq!(schema::user_version(&raw(&path)).unwrap(), SCHEMA_VERSION);
    let mode: String = raw(&path)
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    assert_eq!(
        index.retention_days().unwrap(),
        Some(DEFAULT_RETENTION_DAYS)
    );
    let stats = index.stats().unwrap();
    assert_eq!(stats.sessions, 0);
    assert_eq!(stats.retention_days, Some(365));
    assert!(stats.file_bytes > 0);
}

#[test]
fn reopening_keeps_the_data() {
    let dir = temp();
    let path = index_in(dir.path());
    let before = {
        let mut index = LocalIndex::open(&path).unwrap();
        write_sample(&mut index, 1000);
        index.dump()
    };
    let index = LocalIndex::open(&path).unwrap();
    assert_eq!(index.dump(), before);
    let s1 = index
        .get_session(&id(SessionProvider::ClaudeCode, "s1"))
        .unwrap()
        .unwrap();
    assert!(s1.source_gone());
    assert_eq!(s1.title, None, "the title policy stores no title");
    assert_eq!(index.retention_days().unwrap(), Some(400));
    let read_only = LocalIndex::open_read_only(&path).unwrap();
    assert_eq!(read_only.list_sessions().unwrap().len(), 2);
}

#[test]
fn read_only_open_of_a_missing_file_creates_nothing() {
    let dir = temp();
    let path = index_in(dir.path());
    assert!(matches!(
        LocalIndex::open_read_only(&path),
        Err(IndexError::NotFound(_))
    ));
    assert!(!path.parent().unwrap().exists());
}

#[test]
fn newer_schema_opens_read_only_and_is_never_rewritten() {
    let dir = temp();
    let path = index_in(dir.path());
    {
        let mut index = LocalIndex::open(&path).unwrap();
        write_sample(&mut index, 1000);
    }
    {
        // A later build: one more column and version.
        let conn = raw(&path);
        conn.execute_batch("ALTER TABLE sessions ADD COLUMN future TEXT")
            .unwrap();
        conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();
    }
    let original = fs::read(&path).unwrap();

    for read_only_open in [false, true] {
        let mut index = if read_only_open {
            LocalIndex::open_read_only(&path).unwrap()
        } else {
            LocalIndex::open(&path).unwrap()
        };
        assert!(index.is_read_only());
        assert_eq!(index.schema_version(), SCHEMA_VERSION + 1);
        assert_eq!(index.list_sessions().unwrap().len(), 2);
        assert_eq!(index.list_gone_sessions().unwrap().len(), 1);
        assert_eq!(index.stats().unwrap().cost_days, 2);
        let s1 = id(SessionProvider::ClaudeCode, "s1");
        assert!(matches!(
            index.upsert_session(&meta("s3", DAY), 5),
            Err(IndexError::ReadOnly { found, .. }) if found == SCHEMA_VERSION + 1
        ));
        assert!(index.mark_source_present(&s1, 5).is_err());
        assert!(index
            .merge_cost_days(&s1, &[day("2026-11-05", "m", 1.0, 1)], 5)
            .is_err());
        assert!(index.set_activity(&s1, &summary(1), "x", 5).is_err());
        assert!(index.set_retention_days(None).is_err());
        assert!(index.prune(i64::MAX).is_err());
        assert!(index.clear().is_err());
        drop(index);
        assert_eq!(fs::read(&path).unwrap(), original, "file changed");
    }
}

#[test]
fn a_garbage_file_is_neither_deleted_nor_modified() {
    let dir = temp();
    let path = index_in(dir.path());
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let garbage: Vec<u8> = (0..8192u32).map(|i| (i * 7 % 251) as u8).collect();
    fs::write(&path, &garbage).unwrap();
    assert!(LocalIndex::open(&path).is_err());
    assert!(LocalIndex::open_read_only(&path).is_err());
    assert_eq!(fs::read(&path).unwrap(), garbage);
}

#[test]
fn another_database_at_the_path_is_left_alone() {
    let dir = temp();
    let path = index_in(dir.path());
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    raw(&path)
        .execute_batch("CREATE TABLE other (x); INSERT INTO other VALUES (1);")
        .unwrap();
    let original = fs::read(&path).unwrap();
    assert!(matches!(
        LocalIndex::open(&path),
        Err(IndexError::NotAnIndex(_))
    ));
    assert_eq!(fs::read(&path).unwrap(), original);
}

// ── Concurrency ─────────────────────────────────────────────────────

#[test]
fn two_handles_write_concurrently_without_loss() {
    let dir = temp();
    let path = index_in(dir.path());
    // Two handles in one thread, interleaved.
    let mut a = LocalIndex::open(&path).unwrap();
    let mut b = LocalIndex::open(&path).unwrap();
    for i in 0..20 {
        a.upsert_session(&meta(&format!("a{i}"), DAY + i), 1)
            .unwrap();
        b.upsert_session(&meta(&format!("b{i}"), DAY + i), 1)
            .unwrap();
    }
    drop((a, b));
    // Two threads, each with its own handle, opening the file at once.
    let fresh = index_in(&dir.path().join("threads"));
    let threads: Vec<_> = ["x", "y"]
        .into_iter()
        .map(|prefix| {
            let path = fresh.clone();
            std::thread::spawn(move || {
                let mut index = LocalIndex::open(&path).unwrap();
                for i in 0..100 {
                    let key = format!("{prefix}{i}");
                    index.upsert_session(&meta(&key, DAY + i), 1).unwrap();
                    let identity = id(SessionProvider::ClaudeCode, &key);
                    index
                        .merge_cost_days(&identity, &[day("2026-11-01", "m", 1.0, 5)], 1)
                        .unwrap();
                    // Both threads also touch one shared row.
                    index.upsert_session(&meta("shared", DAY + i), 1).unwrap();
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    assert_eq!(
        LocalIndex::open(&path).unwrap().stats().unwrap().sessions,
        40
    );
    let stats = LocalIndex::open(&fresh).unwrap().stats().unwrap();
    assert_eq!(stats.sessions, 201);
    assert_eq!(stats.cost_days, 200);
}

// ── Writes ──────────────────────────────────────────────────────────

#[test]
fn running_the_same_writes_twice_leaves_identical_rows() {
    let dir = temp();
    let mut index = LocalIndex::open(&index_in(dir.path())).unwrap();
    write_sample(&mut index, 1000);
    let first = index.dump();
    // A later clock: nothing changes, so not even `updated_ms` moves.
    write_sample(&mut index, 9999);
    assert_eq!(index.dump(), first);
    let s2 = id(SessionProvider::ClaudeCode, "s2");
    assert!(!index.upsert_session(&meta("s2", 20 * DAY), 5000).unwrap());
    assert!(!index
        .mark_source_gone(&id(SessionProvider::ClaudeCode, "s1"), 7)
        .unwrap());
    assert!(!index.mark_source_present(&s2, 7).unwrap());
}

#[test]
fn metadata_upsert_never_clobbers_with_empty_values() {
    let dir = temp();
    let mut index = LocalIndex::open(&index_in(dir.path())).unwrap();
    let full = meta("s1", 10 * DAY);
    index.upsert_session(&full, 100).unwrap();
    let identity = full.identity.clone();
    let sparse = SessionMetaInput {
        project: Some(String::new()),
        project_name: None,
        started_ms: Some(10 * DAY + 5),
        last_activity_ms: Some(DAY),
        source: Some(SourceRef {
            path: String::new(),
            size: None,
            mtime_ns: None,
        }),
        ..SessionMetaInput::new(identity.clone())
    };
    assert!(!index.upsert_session(&sparse, 200).unwrap());
    let row = index.get_session(&identity).unwrap().unwrap();
    assert_eq!(row.project.as_deref(), Some("/work/app"));
    assert_eq!(row.project_name.as_deref(), Some("app"));
    assert_eq!(row.surface.as_deref(), Some("cli"));
    assert_eq!((row.title, row.title_source), (None, None));
    assert_eq!(row.started_ms, Some(10 * DAY - 1000));
    assert_eq!(row.last_activity_ms, Some(10 * DAY));
    assert_eq!(row.first_indexed_ms, 100);
    assert_eq!(row.updated_ms, 100);
    assert_eq!(row.source, full.source);

    // Real changes merge; `first_indexed_ms` stays.
    let newer = SessionMetaInput {
        project_name: Some("app-renamed".into()),
        started_ms: Some(DAY),
        last_activity_ms: Some(11 * DAY),
        parent_session_id: Some("parent".into()),
        source: Some(SourceRef {
            path: full.source.as_ref().unwrap().path.clone(),
            size: Some(9999),
            mtime_ns: None,
        }),
        ..SessionMetaInput::new(identity.clone())
    };
    assert!(index.upsert_session(&newer, 300).unwrap());
    let row = index.get_session(&identity).unwrap().unwrap();
    assert_eq!(row.project_name.as_deref(), Some("app-renamed"));
    assert_eq!(row.parent_session_id.as_deref(), Some("parent"));
    assert_eq!(row.started_ms, Some(DAY));
    assert_eq!(row.last_activity_ms, Some(11 * DAY));
    assert_eq!(row.first_indexed_ms, 100);
    assert_eq!(row.updated_ms, 300);
    let source = row.source.unwrap();
    assert_eq!((source.size, source.mtime_ns), (Some(9999), Some(42)));
}

/// Review follow-up B, store side: per (session, date) the side with more
/// tokens (summed over models) is kept whole; equal totals take live.
#[test]
fn a_stored_day_is_replaced_only_by_a_live_day_at_least_as_large() {
    let dir = temp();
    let mut index = LocalIndex::open(&index_in(dir.path())).unwrap();
    let s = id(SessionProvider::Codex, "t");
    let stored = [
        day("2026-11-01", "gpt", 1.0, 6),
        day("2026-11-01", "mini", 0.5, 4),
    ];
    let reset = |index: &mut LocalIndex| {
        index.clear().unwrap();
        index.merge_cost_days(&s, &stored, 1).unwrap();
    };
    let day_of = |index: &LocalIndex| -> Vec<(String, f64, u64)> {
        index
            .cost_days_for(std::slice::from_ref(&s))
            .unwrap()
            .into_iter()
            .map(|d| (d.day.model, d.day.cost, d.day.total_tokens))
            .collect()
    };
    // `day` adds 2 output tokens: the stored day totals 8 + 6 = 14.
    let kept = vec![("gpt".to_string(), 1.0, 8), ("mini".to_string(), 0.5, 6)];

    // Shrinking live day (one rollout of the day deleted): stored kept.
    reset(&mut index);
    assert!(!index
        .merge_cost_days(&s, &[day("2026-11-01", "gpt", 1.0, 6)], 2)
        .unwrap());
    assert_eq!(day_of(&index), kept);

    // Growing live day: replaced whole.
    reset(&mut index);
    assert!(index
        .merge_cost_days(&s, &[day("2026-11-01", "gpt", 2.0, 20)], 2)
        .unwrap());
    assert_eq!(day_of(&index), [("gpt".to_string(), 2.0, 22)]);

    // Equal totals: live taken.
    reset(&mut index);
    assert!(index
        .merge_cost_days(&s, &[day("2026-11-01", "other", 3.0, 12)], 2)
        .unwrap());
    assert_eq!(day_of(&index), [("other".to_string(), 3.0, 14)]);

    // A model change within the day, live smaller: no model of the live
    // side is added beside the stored ones.
    reset(&mut index);
    assert!(!index
        .merge_cost_days(&s, &[day("2026-11-01", "new-model", 9.0, 9)], 2)
        .unwrap());
    assert_eq!(day_of(&index), kept);
}

#[test]
fn cost_days_are_replaced_per_date_and_never_dropped() {
    let dir = temp();
    let mut index = LocalIndex::open(&index_in(dir.path())).unwrap();
    let s1 = id(SessionProvider::ClaudeCode, "s1");
    let s2 = id(SessionProvider::Codex, "s1");
    index
        .merge_cost_days(
            &s1,
            &[
                day("2026-11-01", "sonnet", 1.0, 10),
                day("2026-11-02", "sonnet", 2.0, 20),
            ],
            1,
        )
        .unwrap();
    index
        .merge_cost_days(&s2, &[day("2026-11-01", "gpt", 4.0, 40)], 1)
        .unwrap();
    // The day's primary model changed: the old row must not stay beside it.
    index
        .merge_cost_days(
            &s1,
            &[
                day("2026-11-01", "opus", 3.0, 30),
                day("2026-11-01", "opus", 0.5, 5),
            ],
            2,
        )
        .unwrap();
    let days = index.cost_days_for(&[s1.clone(), s2.clone()]).unwrap();
    assert_eq!(days.len(), 3);
    assert_eq!(days[0].identity, s1);
    assert_eq!(days[0].day.model, "opus");
    assert_eq!(days[0].day.cost, 3.5);
    assert_eq!(days[0].day.input_tokens, 35);
    // 2026-11-02 is not in the live set any more (its source file was
    // deleted): the stored day stays.
    assert_eq!(days[1].identity, s1);
    assert_eq!(
        (days[1].day.date.as_str(), days[1].day.cost),
        ("2026-11-02", 2.0)
    );
    assert_eq!(days[2].identity, s2);
    // An empty list deletes nothing.
    assert!(!index.merge_cost_days(&s1, &[], 3).unwrap());
    assert_eq!(
        index
            .cost_days_for(std::slice::from_ref(&s1))
            .unwrap()
            .len(),
        2
    );
    // The bare session row exists, so the read path can find it.
    assert!(index.get_session(&s2).unwrap().is_some());

    // Round trip to a cost record, without the prompt-derived session name.
    let record = SessionCostRecord {
        session_id: "s9".into(),
        repo_root: None,
        worktree: None,
        project: "/p".into(),
        project_name: "p".into(),
        model: "m".into(),
        provider: "codex".into(),
        surface: Some("cli".into()),
        agent_kind: Some("main".into()),
        cost: 1.25,
        cost_available: true,
        input_tokens: 1,
        cached_input_tokens: 2,
        output_tokens: 3,
        reasoning_output_tokens: 4,
        total_tokens: 10,
        timestamp: "2026-11-03T00:00:00Z".into(),
        date: "2026-11-03".into(),
        session_name: "fix the login bug".into(),
        source_gone: false,
    };
    let input = SessionMetaInput::from_cost_record(&record).unwrap();
    index.upsert_session(&input, 4).unwrap();
    index
        .merge_cost_days(&input.identity, &[CostDayInput::from_record(&record)], 4)
        .unwrap();
    let session = index.get_session(&input.identity).unwrap();
    let back = index
        .cost_days_for(std::slice::from_ref(&input.identity))
        .unwrap()[0]
        .to_cost_record(session.as_ref());
    let mut expected = record.clone();
    expected.session_name = String::new();
    assert_eq!(
        serde_json::to_value(&back).unwrap(),
        serde_json::to_value(&expected).unwrap()
    );
}

#[test]
fn activity_summary_round_trips_with_the_files_cap() {
    let dir = temp();
    let path = index_in(dir.path());
    let mut index = LocalIndex::open(&path).unwrap();
    let s1 = id(SessionProvider::Codex, "t1");
    let original = summary(FILES_CHANGED_CAP + 100);
    assert!(index.set_activity(&s1, &original, "fp", 10).unwrap());
    assert!(!index.set_activity(&s1, &original, "fp", 20).unwrap());
    let row = index.get_session(&s1).unwrap().unwrap();
    assert_eq!(row.activity_fingerprint.as_deref(), Some("fp"));
    let stored = row.activity.clone().unwrap();
    assert_eq!(stored.files_changed_total, (FILES_CHANGED_CAP + 100) as u32);
    let mut expected = original.clone();
    expected.waiting_since = None;
    expected.files_changed.truncate(FILES_CHANGED_CAP);
    assert_eq!(stored.summary, expected);
    let activity = row.to_session_activity().unwrap();
    assert_eq!(activity.session_key, "codex:t1");
    assert!(activity.events.is_empty());

    // A summary written by a newer build reads as none, not as an error.
    raw(&path)
        .execute("UPDATE sessions SET activity_schema = 99", [])
        .unwrap();
    let row = index.get_session(&s1).unwrap().unwrap();
    assert!(row.activity.is_none());
    assert!(row.to_session_activity().is_none());
    // So does an unreadable one.
    raw(&path)
        .execute(
            "UPDATE sessions SET activity_schema = 1, activity_json = '{broken'",
            [],
        )
        .unwrap();
    assert!(index.get_session(&s1).unwrap().unwrap().activity.is_none());
}

#[test]
fn gone_and_present_marks() {
    let dir = temp();
    let mut index = LocalIndex::open(&index_in(dir.path())).unwrap();
    let s1 = id(SessionProvider::ClaudeCode, "s1");
    assert!(!index.mark_source_gone(&s1, 5).unwrap(), "unknown row");
    index.upsert_session(&meta("s1", DAY), 1).unwrap();
    assert!(index.mark_source_gone(&s1, 5).unwrap());
    assert!(!index.mark_source_gone(&s1, 9).unwrap());
    assert_eq!(
        index.list_gone_sessions().unwrap()[0].source_gone_ms,
        Some(5)
    );
    assert!(index.mark_source_present(&s1, 10).unwrap());
    assert!(index.list_gone_sessions().unwrap().is_empty());
    assert_eq!(index.stats().unwrap().gone_sessions, 0);
}

#[test]
fn listing_skips_unknown_providers_and_sorts_by_activity() {
    let dir = temp();
    let path = index_in(dir.path());
    let mut index = LocalIndex::open(&path).unwrap();
    index.upsert_session(&meta("old", DAY), 1).unwrap();
    index.upsert_session(&meta("new", 3 * DAY), 1).unwrap();
    raw(&path)
        .execute(
            "INSERT INTO sessions (provider, session_id, first_indexed_ms, updated_ms) \
             VALUES ('futureHarness', 'x', 1, 1)",
            [],
        )
        .unwrap();
    let ids: Vec<_> = index
        .list_sessions()
        .unwrap()
        .into_iter()
        .map(|s| s.identity.session_id)
        .collect();
    assert_eq!(ids, ["new", "old"]);
    assert_eq!(index.stats().unwrap().sessions, 3);
}

// ── Retention ───────────────────────────────────────────────────────

#[test]
fn prune_uses_the_given_clock_and_the_retention() {
    let dir = temp();
    let mut index = LocalIndex::open(&index_in(dir.path())).unwrap();
    let now = 1_000 * DAY;
    index.set_retention_days(Some(10)).unwrap();
    let cutoff = now - 10 * DAY;
    assert_eq!(index.retention_cutoff_ms(now).unwrap(), Some(cutoff));
    let at_cutoff = |s: &str, ms: i64| SessionMetaInput {
        started_ms: None,
        ..meta(s, ms)
    };
    index
        .upsert_session(&at_cutoff("exact", cutoff), 1)
        .unwrap();
    index
        .upsert_session(&at_cutoff("older", cutoff - 1), 1)
        .unwrap();
    index
        .upsert_session(&at_cutoff("recent", now - DAY), 1)
        .unwrap();
    index
        .upsert_session(&at_cutoff("old-gone", cutoff - DAY), 1)
        .unwrap();
    index
        .upsert_session(&at_cutoff("mid", now - 5 * DAY), 1)
        .unwrap();
    let gone = id(SessionProvider::ClaudeCode, "old-gone");
    index.mark_source_gone(&gone, 2).unwrap();
    let older = id(SessionProvider::ClaudeCode, "older");
    index
        .merge_cost_days(&older, &[day("2026-01-01", "m", 1.0, 1)], 1)
        .unwrap();
    // A bare row with only its first-indexed time.
    index
        .merge_cost_days(
            &id(SessionProvider::Pi, "bare"),
            &[day("2026-01-01", "m", 1.0, 1)],
            now,
        )
        .unwrap();

    assert_eq!(index.prune(now).unwrap(), 2);
    let left: Vec<_> = index
        .list_sessions()
        .unwrap()
        .into_iter()
        .map(|s| s.identity.session_id)
        .collect();
    assert_eq!(left, ["bare", "recent", "mid", "exact"]);
    assert!(index.cost_days_for(&[older]).unwrap().is_empty());
    assert_eq!(index.stats().unwrap().cost_days, 1);
    assert_eq!(index.last_prune_ms().unwrap(), Some(now));
    // Same clock again: nothing more.
    assert_eq!(index.prune(now).unwrap(), 0);

    // Lowering the retention removes the next oldest.
    index.set_retention_days(Some(3)).unwrap();
    assert_eq!(index.prune(now).unwrap(), 2);
    // Forever keeps everything, however late the clock.
    index.set_retention_days(None).unwrap();
    assert_eq!(index.retention_days().unwrap(), None);
    assert_eq!(index.prune(i64::MAX).unwrap(), 0);
    assert_eq!(index.stats().unwrap().sessions, 2);
    assert!(matches!(
        index.set_retention_days(Some(0)),
        Err(IndexError::InvalidRetention(0))
    ));
}

#[test]
fn count_prunable_agrees_with_prune() {
    let now = 1_000 * DAY;
    for days in [None, Some(1), Some(3), Some(10), Some(30), Some(2000)] {
        let dir = temp();
        let path = index_in(dir.path());
        let mut index = LocalIndex::open(&path).unwrap();
        index.set_retention_days(days).unwrap();
        let ages = [0, 1, 3, 5, 10, 11, 40];
        for (i, age) in ages.iter().enumerate() {
            let name = format!("s{i}");
            // Exactly at a cutoff, and rows aged by start or first-indexed time only.
            let mut input = meta(&name, now - age * DAY);
            match i % 3 {
                0 => input.started_ms = None,
                1 => input.last_activity_ms = None,
                _ => {
                    input.last_activity_ms = None;
                    input.started_ms = None;
                }
            }
            let first_indexed = if i % 3 == 2 { now - age * DAY } else { 1 };
            index.upsert_session(&input, first_indexed).unwrap();
            if i % 2 == 0 {
                index
                    .mark_source_gone(&id(SessionProvider::ClaudeCode, &name), 2)
                    .unwrap();
            }
        }
        let gone_before = index.stats().unwrap().gone_sessions;
        let (count, gone) = index.count_prunable(now, days).unwrap();
        // Read-only: nothing changed.
        assert_eq!(index.stats().unwrap().sessions, ages.len() as u64);
        let removed = index.prune(now).unwrap() as u64;
        assert_eq!(count, removed, "days {days:?}");
        assert_eq!(
            gone,
            gone_before - index.stats().unwrap().gone_sessions,
            "days {days:?}"
        );
        assert_eq!(index.count_prunable(now, days).unwrap(), (0, 0));
    }
}

/// Sessions aged 0..`n` days at `now`, every other one gone.
fn aged_sessions(index: &mut LocalIndex, prefix: &str, now: i64, ages: &[i64]) {
    for (i, age) in ages.iter().enumerate() {
        let name = format!("{prefix}{i}");
        index
            .upsert_session(&meta(&name, now - age * DAY), 1)
            .unwrap();
        if i % 2 == 0 {
            index
                .mark_source_gone(&id(SessionProvider::ClaudeCode, &name), 2)
                .unwrap();
        }
    }
}

/// Review item 2: the confirmed retention change prunes only what the
/// user saw; rows added between the preview and the change refuse it.
#[test]
fn prune_expecting_removes_no_more_than_was_confirmed() {
    let now = 1_000 * DAY;
    let dir = temp();
    let path = index_in(dir.path());
    let mut index = LocalIndex::open(&path).unwrap();
    aged_sessions(&mut index, "a", now, &[1, 20, 40, 50]);
    let preview = index.preview_prunable(now, Some(30)).unwrap();
    assert_eq!((preview.sessions, preview.gone_sessions), (2, 1));
    assert_eq!(
        index.count_prunable(now, Some(30)).unwrap(),
        (preview.sessions, preview.gone_sessions)
    );

    // An import (another handle) adds an old gone session in between.
    let mut other = LocalIndex::open(&path).unwrap();
    aged_sessions(&mut other, "b", now, &[60]);
    drop(other);
    let outcome = index
        .prune_expecting(now, Some(30), &preview.digest)
        .unwrap();
    assert!(!outcome.applied);
    assert_eq!(
        (outcome.removes.sessions, outcome.removes.gone_sessions),
        (3, 2)
    );
    assert_eq!(
        outcome.removes,
        index.preview_prunable(now, Some(30)).unwrap()
    );
    // Nothing changed, the retention neither.
    assert_eq!(index.stats().unwrap().sessions, 5);
    assert_eq!(
        index.retention_days().unwrap(),
        Some(DEFAULT_RETENTION_DAYS)
    );
    assert_eq!(index.last_prune_ms().unwrap(), None);

    // Confirmed again with the new preview: applied.
    let outcome = index
        .prune_expecting(now, Some(30), &outcome.removes.digest)
        .unwrap();
    assert!(outcome.applied);
    assert_eq!(
        (outcome.removes.sessions, outcome.removes.gone_sessions),
        (3, 2)
    );
    assert_eq!(index.stats().unwrap().sessions, 2);
    assert_eq!(index.retention_days().unwrap(), Some(30));
    assert_eq!(index.last_prune_ms().unwrap(), Some(now));
}

/// Review finding 3: the check compared counts only, so a different old
/// row swapped in between the preview and the change (one previewed row
/// became recent, an unpreviewed old row arrived) was deleted unseen. The
/// digest of the keys refuses it.
#[test]
fn prune_expecting_refuses_a_swapped_row_with_the_same_counts() {
    let now = 1_000 * DAY;
    let dir = temp();
    let path = index_in(dir.path());
    let mut index = LocalIndex::open(&path).unwrap();
    aged_sessions(&mut index, "a", now, &[1, 20, 40, 50]);
    let preview = index.preview_prunable(now, Some(30)).unwrap();
    let mut other = LocalIndex::open(&path).unwrap();
    other.upsert_session(&meta("a3", now), 1).unwrap();
    other
        .upsert_session(&meta("swap", now - 60 * DAY), 1)
        .unwrap();
    drop(other);
    let outcome = index
        .prune_expecting(now, Some(30), &preview.digest)
        .unwrap();
    assert!(!outcome.applied, "{outcome:?}");
    assert_eq!(
        (outcome.removes.sessions, outcome.removes.gone_sessions),
        (preview.sessions, preview.gone_sessions),
        "same counts"
    );
    assert_ne!(outcome.removes.digest, preview.digest);
    assert_eq!(index.stats().unwrap().sessions, 5, "nothing removed");
    assert!(index
        .get_session(&id(SessionProvider::ClaudeCode, "swap"))
        .unwrap()
        .is_some());
}

#[test]
fn prune_expecting_with_other_sessions_or_forever() {
    let now = 1_000 * DAY;
    let dir = temp();
    let mut index = LocalIndex::open(&index_in(dir.path())).unwrap();
    aged_sessions(&mut index, "a", now, &[1, 40, 50]);
    let preview = index.preview_prunable(now, Some(30)).unwrap();
    // Fewer than previewed (a row was pruned meanwhile): other sessions,
    // so asked again.
    let mut other = LocalIndex::open(&index_in(dir.path())).unwrap();
    other.upsert_session(&meta("a1", now), 1).unwrap();
    drop(other);
    let outcome = index
        .prune_expecting(now, Some(30), &preview.digest)
        .unwrap();
    assert!(!outcome.applied);
    assert_eq!(
        (outcome.removes.sessions, outcome.removes.gone_sessions),
        (1, 1)
    );
    let outcome = index
        .prune_expecting(now, Some(30), &outcome.removes.digest)
        .unwrap();
    assert!(outcome.applied);
    assert_eq!(index.stats().unwrap().sessions, 2);
    // Forever removes nothing and stores the setting; its preview is the
    // digest of no sessions.
    let forever = index.preview_prunable(now, None).unwrap();
    assert_eq!(forever.digest, prune_digest(Vec::new()));
    let outcome = index.prune_expecting(now, None, &forever.digest).unwrap();
    assert_eq!((outcome.applied, outcome.removes.sessions), (true, 0));
    assert_eq!(index.retention_days().unwrap(), None);
    // A stale or made-up digest is refused.
    aged_sessions(&mut index, "g", now, &[90]);
    let outcome = index.prune_expecting(now, Some(30), "").unwrap();
    assert!(!outcome.applied);
    assert_eq!(index.stats().unwrap().sessions, 3);
    assert!(matches!(
        index.prune_expecting(now, Some(0), &forever.digest),
        Err(IndexError::InvalidRetention(0))
    ));
}

#[test]
fn the_prune_digest_is_order_free_and_keyed_by_provider_and_id() {
    let key = |p: &str, id: &str| (p.to_string(), id.to_string());
    let a = prune_digest(vec![key("codex", "x"), key("claudeCode", "y")]);
    assert_eq!(
        a,
        prune_digest(vec![key("claudeCode", "y"), key("codex", "x")])
    );
    assert_ne!(
        a,
        prune_digest(vec![key("claudeCode", "x"), key("codex", "y")])
    );
    // No two key lists run together: "ab"+"c" is not "a"+"bc".
    assert_ne!(
        prune_digest(vec![key("ab", "c")]),
        prune_digest(vec![key("a", "bc")])
    );
    assert_eq!(
        prune_digest(Vec::new()),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}

/// Review item 3: a title an earlier build stored on a GONE row (never
/// upserted again) is erased at the next writable open.
#[test]
fn a_title_left_on_a_gone_row_is_erased_at_the_next_open() {
    const OLD_TITLE: &str = "OLD-GONE-TITLE-a41c";
    let dir = temp();
    let path = index_in(dir.path());
    drop(LocalIndex::open(&path).unwrap());
    raw(&path)
        .execute(
            &format!(
                "INSERT INTO sessions (provider, session_id, project, title, title_source, \
                 first_indexed_ms, updated_ms, source_path, source_gone_ms) \
                 VALUES ('claudeCode', 'g', '/work/gone', '{OLD_TITLE}', 'custom', 1, 1, \
                 '/nonexistent/g.jsonl', 5)"
            ),
            [],
        )
        .unwrap();
    assert!(contains(&db_bytes(&path), OLD_TITLE), "the test planted it");
    // A read-only open changes nothing.
    drop(LocalIndex::open_read_only(&path).unwrap());
    let index = LocalIndex::open(&path).unwrap();
    let stored: (Option<String>, Option<String>) = raw(&path)
        .query_row(
            "SELECT title, title_source FROM sessions WHERE session_id = 'g'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(stored, (None, None));
    drop(index);
    let bytes = db_bytes(&path);
    assert!(
        !contains(&bytes, OLD_TITLE),
        "the old title is still on disk"
    );
    assert!(contains(&bytes, "/work/gone"), "positive control");
}

#[test]
fn count_prunable_on_a_read_only_handle_and_an_empty_file() {
    let dir = temp();
    let path = index_in(dir.path());
    let now = 1_000 * DAY;
    {
        let mut index = LocalIndex::open(&path).unwrap();
        assert_eq!(index.count_prunable(now, Some(1)).unwrap(), (0, 0));
        index
            .upsert_session(&meta("old", now - 50 * DAY), 1)
            .unwrap();
        index
            .mark_source_gone(&id(SessionProvider::ClaudeCode, "old"), 2)
            .unwrap();
        index.upsert_session(&meta("new", now), 1).unwrap();
    }
    let reader = LocalIndex::open_read_only(&path).unwrap();
    assert_eq!(reader.count_prunable(now, Some(30)).unwrap(), (1, 1));
    assert_eq!(reader.count_prunable(now, Some(90)).unwrap(), (0, 0));
    assert_eq!(reader.count_prunable(now, None).unwrap(), (0, 0));
}

#[test]
fn default_retention_applies_only_while_the_key_is_absent() {
    let dir = temp();
    let path = index_in(dir.path());
    let mut index = LocalIndex::open(&path).unwrap();
    let now = 2_000 * DAY;
    index
        .upsert_session(&meta("kept", now - 365 * DAY), 1)
        .unwrap();
    index
        .upsert_session(&meta("dropped", now - 365 * DAY - 1), 1)
        .unwrap();
    assert_eq!(index.prune(now).unwrap(), 1);
    // A value this build cannot read means forever, never "prune all".
    raw(&path)
        .execute(
            "INSERT INTO meta (key, value) VALUES ('retention_days', 'soon')",
            [],
        )
        .unwrap();
    assert_eq!(index.retention_days().unwrap(), None);
    assert_eq!(index.prune(i64::MAX).unwrap(), 0);
}

#[test]
fn clear_removes_rows_keeps_settings_and_erases_the_bytes() {
    let dir = temp();
    let path = index_in(dir.path());
    let mut index = LocalIndex::open(&path).unwrap();
    write_sample(&mut index, 1000);
    index
        .upsert_session(
            &SessionMetaInput {
                project: Some("/work/CLEAR-MARKER-7f3a".into()),
                ..meta("s3", DAY)
            },
            1000,
        )
        .unwrap();
    assert!(contains(&db_bytes(&path), "CLEAR-MARKER-7f3a"));
    assert_eq!(index.clear().unwrap(), 3);
    let stats = index.stats().unwrap();
    assert_eq!((stats.sessions, stats.cost_days), (0, 0));
    assert_eq!(index.retention_days().unwrap(), Some(400));
    assert!(!contains(&db_bytes(&path), "CLEAR-MARKER-7f3a"));
    assert_eq!(index.clear().unwrap(), 0);
}

// ── Privacy ─────────────────────────────────────────────────────────

#[test]
fn no_title_source_is_storable_until_the_owner_decides() {
    // Claude Code writes prompt text (`/fork`) and generated names
    // (`/rename` without a name) as `custom-title` too.
    for source in [
        TitleSource::Custom,
        TitleSource::HarnessName,
        TitleSource::Ai,
        TitleSource::Prompt,
    ] {
        assert!(!title_source_is_storable(source));
        assert!(IndexTitle::new("x", source).is_none());
    }

    // A title stored by a build with a wider policy is not read back.
    let dir = temp();
    let path = index_in(dir.path());
    let index = LocalIndex::open(&path).unwrap();
    raw(&path)
        .execute(
            "INSERT INTO sessions (provider, session_id, title, title_source, \
             first_indexed_ms, updated_ms) VALUES ('codex', 't', 'auto', 'ai', 1, 1)",
            [],
        )
        .unwrap();
    let row = index
        .get_session(&id(SessionProvider::Codex, "t"))
        .unwrap()
        .unwrap();
    assert_eq!((row.title, row.title_source), (None, None));
}

/// A title an earlier build of this branch stored (`custom`) is not read
/// back, and the next upsert of its session erases it from the file.
#[test]
fn a_title_stored_by_an_earlier_build_is_erased_at_the_next_upsert() {
    const OLD_TITLE: &str = "OLD-CUSTOM-TITLE-6f2d";
    let dir = temp();
    let path = index_in(dir.path());
    let mut index = LocalIndex::open(&path).unwrap();
    raw(&path)
        .execute(
            &format!(
                "INSERT INTO sessions (provider, session_id, project, title, title_source, \
                 first_indexed_ms, updated_ms) \
                 VALUES ('claudeCode', 's', '/work/app', '{OLD_TITLE}', 'custom', 1, 1)"
            ),
            [],
        )
        .unwrap();
    let identity = id(SessionProvider::ClaudeCode, "s");
    let row = index.get_session(&identity).unwrap().unwrap();
    assert_eq!((&row.title, &row.title_source), (&None, &None));
    assert_eq!(
        row.to_history_entry().custom_title,
        None,
        "not shown on read"
    );

    // An upsert with nothing new still rewrites the row without it.
    assert!(index
        .upsert_session(&SessionMetaInput::new(identity.clone()), 2)
        .unwrap());
    let stored: (Option<String>, Option<String>) = raw(&path)
        .query_row(
            "SELECT title, title_source FROM sessions WHERE session_id = 's'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(stored, (None, None));
    assert!(!index
        .upsert_session(&SessionMetaInput::new(identity), 3)
        .unwrap());
    drop(index);
    let bytes = db_bytes(&path);
    assert!(
        !contains(&bytes, OLD_TITLE),
        "the old title is still on disk"
    );
    assert!(contains(&bytes, "/work/app"), "positive control");
}

#[test]
fn conversation_content_never_reaches_the_file() {
    let dir = temp();
    let path = index_in(dir.path());
    let mut index = LocalIndex::open(&path).unwrap();
    let entries = [
        HistoryEntry {
            session_id: "c1".into(),
            repo_root: None,
            worktree: None,
            tree: None,
            display: "SECRET-DISPLAY-91c2 please refactor".into(),
            timestamp: 1_700_000_000_000,
            project: "/work/app".into(),
            project_name: "app".into(),
            custom_title: Some("KEPT-CUSTOM-55aa".into()),
            codex_title: None,
            cursor_title: None,
            ai_title: Some("SECRET-AITITLE-0b7e".into()),
            provider: "claudeCode".into(),
            surface: None,
            agent_kind: None,
            source_gone: false,
        },
        HistoryEntry {
            session_id: "x1".into(),
            repo_root: None,
            worktree: None,
            tree: None,
            display: "SECRET-DISPLAY-91c2 codex prompt".into(),
            timestamp: 1_700_000_100_000,
            project: "/work/api".into(),
            project_name: "api".into(),
            custom_title: None,
            codex_title: Some("SECRET-THREADNAME-3d1f".into()),
            cursor_title: None,
            ai_title: None,
            provider: "codex".into(),
            surface: Some("cli".into()),
            agent_kind: Some("main".into()),
            source_gone: false,
        },
    ];
    for entry in &entries {
        let input = SessionMetaInput::from_history_entry(entry).unwrap();
        index.upsert_session(&input, 1).unwrap();
        let record = SessionCostRecord {
            session_id: entry.session_id.clone(),
            repo_root: None,
            worktree: None,
            project: entry.project.clone(),
            project_name: entry.project_name.clone(),
            model: "claude-sonnet-4-5".into(),
            provider: entry.provider.clone(),
            surface: None,
            agent_kind: None,
            cost: 0.25,
            cost_available: true,
            input_tokens: 10,
            cached_input_tokens: 0,
            output_tokens: 5,
            reasoning_output_tokens: 0,
            total_tokens: 15,
            timestamp: "2026-11-01T00:00:00Z".into(),
            date: "2026-11-01".into(),
            session_name: "SECRET-SESSIONNAME-8e4c fix the".into(),
            source_gone: false,
        };
        index
            .upsert_session(&SessionMetaInput::from_cost_record(&record).unwrap(), 1)
            .unwrap();
        index
            .merge_cost_days(&input.identity, &[CostDayInput::from_record(&record)], 1)
            .unwrap();
        index
            .set_activity(&input.identity, &summary(4), "fp", 1)
            .unwrap();
    }
    let bytes = db_bytes(&path);
    for secret in [
        "SECRET-DISPLAY-91c2",
        "SECRET-AITITLE-0b7e",
        "SECRET-THREADNAME-3d1f",
        "SECRET-SESSIONNAME-8e4c",
    ] {
        assert!(!contains(&bytes, secret), "{secret} reached the index");
    }
    // No title at all (`custom-title` can hold prompt text).
    assert!(
        !contains(&bytes, "KEPT-CUSTOM-55aa"),
        "a custom title was stored"
    );
    // The scan sees what is stored.
    assert!(contains(&bytes, "/work/api"));
    assert!(contains(&bytes, "/work/app/src/f0003.rs"));
    let history = index
        .get_session(&id(SessionProvider::ClaudeCode, "c1"))
        .unwrap()
        .unwrap()
        .to_history_entry();
    assert_eq!(history.display, "");
    assert_eq!(history.custom_title, None);
    assert_eq!(history.ai_title, None);
    assert_eq!(history.timestamp, 1_700_000_000_000);
}

#[cfg(unix)]
#[test]
fn directory_and_files_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp();
    let path = index_in(&dir.path().join("data"));
    let mut index = LocalIndex::open(&path).unwrap();
    write_sample(&mut index, 1);
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(path.parent().unwrap()), 0o700);
    assert_eq!(mode(&path), 0o600);
    let mut wal = path.as_os_str().to_owned();
    wal.push("-wal");
    let wal = PathBuf::from(wal);
    assert!(wal.exists());
    assert_eq!(mode(&wal), 0o600);

    // An existing directory keeps its mode: it is the app's data dir.
    let shared = dir.path().join("shared");
    fs::create_dir(&shared).unwrap();
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o755)).unwrap();
    LocalIndex::open(&shared.join(INDEX_FILE_NAME)).unwrap();
    assert_eq!(mode(&shared), 0o755);
    assert_eq!(mode(&shared.join(INDEX_FILE_NAME)), 0o600);
}

/// Review item 6: processes creating the index at the same moment all
/// open it: the empty-file check runs under the write lock and the switch
/// to WAL is retried while another connection holds a lock.
#[test]
fn many_threads_create_a_fresh_index_at_once() {
    let dir = temp();
    for round in 0..15 {
        let path = index_in(&dir.path().join(format!("r{round}")));
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(6));
        let threads: Vec<_> = (0..6)
            .map(|t| {
                let path = path.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    let mut index = LocalIndex::open(&path)
                        .map_err(|e| format!("round {round} thread {t}: {e}"))?;
                    index
                        .upsert_session(&meta(&format!("t{t}"), DAY), 1)
                        .map_err(|e| format!("round {round} thread {t} write: {e}"))?;
                    Ok::<_, String>(())
                })
            })
            .collect();
        let errors: Vec<String> = threads
            .into_iter()
            .filter_map(|thread| thread.join().unwrap().err())
            .collect();
        assert!(errors.is_empty(), "{errors:?}");
        let index = LocalIndex::open(&path).unwrap();
        assert_eq!(index.stats().unwrap().sessions, 6);
        assert_eq!(index.schema_version(), SCHEMA_VERSION);
    }
}

/// Review finding 6: a summary stored before the M13 review fixes (stored
/// version 1) read `cacheWriteTokens: 0` as a fact, and its `model` came
/// from an earlier rule. It still reads, and the output stays valid against
/// the M13 contract (`cacheWriteTokens` is a required number): a Claude
/// Code cost keeps 0 with `cacheWriteTokensUnknown: true`, and `model` is
/// left out. A Codex cost keeps its 0 (Codex records no cache writes). The
/// current shape round-trips unchanged, without the flag.
#[test]
fn a_summary_stored_in_the_older_shape_still_reads() {
    let dir = temp();
    let path = index_in(dir.path());
    let mut index = LocalIndex::open(&path).unwrap();
    let s1 = id(SessionProvider::ClaudeCode, "old-shape");
    let s2 = id(SessionProvider::Codex, "old-codex");
    let current = summary(2);
    assert!(index.set_activity(&s1, &current, "fp", 10).unwrap());
    assert!(index.set_activity(&s2, &current, "fp", 10).unwrap());
    let mut expected = current.clone();
    expected.waiting_since = None;
    let row = index.get_session(&s1).unwrap().unwrap();
    assert!(!row.activity_unreadable);
    let stored = row.activity.clone().unwrap().summary;
    assert_eq!(stored, expected);
    assert_eq!(stored.cost.unwrap().cache_write_tokens, 4);
    let json = serde_json::to_value(row.to_session_activity().unwrap()).unwrap();
    assert!(json["summary"]["cost"]
        .get("cacheWriteTokensUnknown")
        .is_none());
    assert_eq!(json["summary"]["cost"]["model"], "claude-sonnet-4-5");

    let old = r#"{"summary":{"startedAt":"2026-11-01T10:00:00Z","endedAt":"2026-11-01T11:00:00Z","turns":3,"filesChanged":["/work/app/a.rs"],"fileEdits":1,"commands":4,"subagents":1,"waits":2,"waitMs":5000,"activeMs":60000,"cost":{"cost":1.5,"costAvailable":true,"model":"claude-sonnet-4-5","inputTokens":10,"cachedInputTokens":2,"outputTokens":3,"reasoningOutputTokens":0,"totalTokens":13}},"filesChangedTotal":1}"#;
    raw(&path)
        .execute(
            "UPDATE sessions SET activity_schema = 1, activity_json = ?1",
            [old],
        )
        .unwrap();
    let row = index.get_session(&s1).unwrap().unwrap();
    assert!(!row.activity_unreadable);
    let stored = row.activity.clone().expect("older shape unreadable");
    let cost = stored.summary.cost.clone().unwrap();
    assert_eq!(cost.cache_write_tokens, 0);
    assert!(cost.cache_write_tokens_unknown);
    assert_eq!(cost.model, None);
    assert_eq!(cost.cached_input_tokens, 2);
    assert_eq!(cost.cost, Some(1.5));
    assert_eq!(stored.summary.turns, 3);
    let json = serde_json::to_value(row.to_session_activity().unwrap()).unwrap();
    let cost = &json["summary"]["cost"];
    assert_eq!(cost["cacheWriteTokens"], 0);
    assert_eq!(cost["cacheWriteTokensUnknown"], true);
    assert!(cost.get("model").is_none());
    assert_eq!(json["schema"], 1, "the output schema is unchanged");

    let codex = index.get_session(&s2).unwrap().unwrap();
    let cost = codex.activity.unwrap().summary.cost.unwrap();
    assert_eq!(cost.cache_write_tokens, 0);
    assert!(
        !cost.cache_write_tokens_unknown,
        "Codex records no cache writes"
    );
    assert_eq!(cost.model, None);
}

/// A stored summary that does not parse is reported as unreadable, not as
/// no summary.
#[test]
fn a_corrupt_stored_summary_is_marked_unreadable() {
    let dir = temp();
    let path = index_in(dir.path());
    let mut index = LocalIndex::open(&path).unwrap();
    let s1 = id(SessionProvider::ClaudeCode, "corrupt");
    let s2 = id(SessionProvider::ClaudeCode, "none");
    index.set_activity(&s1, &summary(2), "fp", 10).unwrap();
    index.upsert_session(&meta("none", 5), 1).unwrap();
    raw(&path)
        .execute(
            "UPDATE sessions SET activity_json = '{broken' WHERE session_id = 'corrupt'",
            [],
        )
        .unwrap();
    let row = index.get_session(&s1).unwrap().unwrap();
    assert!(row.activity.is_none());
    assert!(row.activity_unreadable);
    let row = index.get_session(&s2).unwrap().unwrap();
    assert!(row.activity.is_none());
    assert!(!row.activity_unreadable);
    // A summary from a newer build is not read, and not unreadable either.
    raw(&path)
        .execute(
            "UPDATE sessions SET activity_schema = 99 WHERE session_id = 'corrupt'",
            [],
        )
        .unwrap();
    assert!(!index.get_session(&s1).unwrap().unwrap().activity_unreadable);
}

/// Claude Code usage was counted per transcript line before rule 2, so an
/// old stored day has more tokens than the same day read now. It must not
/// win over live data, in the store or when `cost` reads the index.
#[test]
fn days_counted_by_an_older_rule_give_way_to_live_days() {
    let dir = temp();
    let path = index_in(dir.path());
    let s = id(SessionProvider::ClaudeCode, "t");
    let old = |date: &str| CostDayInput {
        counting: 1,
        ..day(date, "claude-opus-5-6", 9.0, 900)
    };
    let live = day("2026-11-02", "claude-opus-5-6", 4.0, 400);
    let mut index = LocalIndex::open(&path).unwrap();
    // `merge_cost_days` writes rows as given: these are as version 2 left them.
    index
        .merge_cost_days(&s, &[old("2026-11-01"), old("2026-11-02")], 1)
        .unwrap();

    let record = IndexedCostDay {
        identity: s.clone(),
        day: live.clone(),
    }
    .to_cost_record(None);
    let merged = super::read::merge_cost_records(vec![record.clone()], Some(&path));
    assert_eq!(merged.len(), 1, "{merged:?}");
    assert_eq!(merged[0].cost, 4.0);

    assert!(index
        .merge_cost_days(&s, std::slice::from_ref(&live), 2)
        .unwrap());
    let stored = index.cost_days_for(std::slice::from_ref(&s)).unwrap();
    let stored: Vec<_> = stored.into_iter().map(|d| d.day).collect();
    assert_eq!(stored, [live]);
}

/// A version-2 file opened read-only is not migrated; its cost rows read as
/// rule 1. Opening it to write migrates it.
#[test]
fn cost_rows_of_a_version_2_file_are_rule_1() {
    let dir = temp();
    let path = index_in(dir.path());
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let conn = raw(&path);
    conn.execute_batch(schema::V1).unwrap();
    conn.execute_batch(schema::V2).unwrap();
    conn.execute_batch(
        "INSERT INTO cost_days VALUES ('claudeCode', 't', '2026-11-01', 'm', \
         '2026-11-01T10:00:00Z', 1.0, 1, 1, 0, 1, 0, 2); PRAGMA user_version = 2;",
    )
    .unwrap();
    drop(conn);
    let s = [id(SessionProvider::ClaudeCode, "t")];
    let counting = |index: &LocalIndex| index.cost_days_for(&s).unwrap()[0].day.counting;
    assert_eq!(counting(&LocalIndex::open_read_only(&path).unwrap()), 1);
    let index = LocalIndex::open(&path).unwrap();
    assert_eq!(index.schema_version(), SCHEMA_VERSION);
    assert_eq!(counting(&index), 1);
}
