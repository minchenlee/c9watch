//! Tests of the import passes. Temp directories only: every home is a copy
//! of the corpus in a temp dir, and the index and cost cache live there too.

use super::*;
use crate::session::activity::test_support::corpus_session_id;
use crate::session::corpus_support;
use crate::session::local_index::{index_path_in, IndexedActivity};
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

/// 2026-01-02T00:00:00Z: the mtime every staged file gets. The corpus
/// records are from 2026-01-01.
const OLD_MTIME_MS: i64 = 1_767_312_000_000;
/// 2026-06-01T00:00:00Z: the fixed clock of the passes.
const NOW: i64 = 1_780_272_000_000;
const DAY: i64 = 24 * 60 * 60 * 1000;

const CURSOR_ID: &str = "00000000-0000-4000-8000-000000030001";
const PI_ID: &str = "00000000-0000-7000-8000-000000020001";

/// A temp dir with every provider's corpus staged into one `home`, files
/// dated [`OLD_MTIME_MS`], plus the paths of the index and cost cache.
struct Fixture {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    index_path: PathBuf,
    cost_cache: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let corpus_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
        let mut home = PathBuf::new();
        for provider in ["claude-code", "codex", "cursor", "pi"] {
            home = corpus_support::stage_home(&corpus_root, provider, tmp.path());
        }
        set_mtimes(&home, OLD_MTIME_MS);
        Self {
            index_path: index_path_in(&tmp.path().join("data")),
            cost_cache: tmp.path().join("cost-cache.json"),
            home,
            _tmp: tmp,
        }
    }

    fn open(&self) -> LocalIndex {
        LocalIndex::open(&self.index_path).unwrap()
    }

    fn import(&self, index: &mut LocalIndex, now: i64) -> ImportReport {
        run_import(
            &self.home,
            &self.cost_cache,
            index,
            now,
            &ImportOptions::default(),
        )
        .unwrap()
    }

    fn claude_transcript(&self) -> PathBuf {
        self.home
            .join(".claude/projects/-Users-dev-project")
            .join(format!("{}.jsonl", claude_id()))
    }

    fn codex_rollout(&self) -> PathBuf {
        self.home.join(format!(
            ".codex/sessions/2026/01/01/rollout-2026-01-01T00-00-00-{}.jsonl",
            codex_id()
        ))
    }
}

fn claude_id() -> String {
    corpus_session_id(SessionProvider::ClaudeCode)
}

fn codex_id() -> String {
    corpus_session_id(SessionProvider::Codex)
}

fn claude() -> SessionIdentity {
    SessionIdentity::new(SessionProvider::ClaudeCode, claude_id())
}

fn codex() -> SessionIdentity {
    SessionIdentity::new(SessionProvider::Codex, codex_id())
}

fn cursor() -> SessionIdentity {
    SessionIdentity::new(SessionProvider::Cursor, CURSOR_ID)
}

fn pi() -> SessionIdentity {
    SessionIdentity::new(SessionProvider::Pi, PI_ID)
}

fn time(ms: i64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(u64::try_from(ms).unwrap())
}

fn set_mtime(path: &Path, ms: i64) {
    let file = if path.is_dir() {
        fs::File::open(path).unwrap()
    } else {
        fs::OpenOptions::new().write(true).open(path).unwrap()
    };
    file.set_modified(time(ms)).unwrap();
}

/// Every regular file under `dir`.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files.extend(files_under(&path));
        } else {
            files.push(path);
        }
    }
    files
}

fn set_mtimes(dir: &Path, ms: i64) {
    for file in files_under(dir) {
        set_mtime(&file, ms);
    }
}

/// Equal, costs to within a billionth: the Claude Code cost cache reads
/// costs back a few ULPs off (see `store::same_days`).
fn assert_same_days(got: &[CostDayInput], want: &[CostDayInput]) {
    assert_eq!(got.len(), want.len(), "{got:?} vs {want:?}");
    for (got, want) in got.iter().zip(want) {
        assert!((got.cost - want.cost).abs() <= 1e-9, "{got:?} vs {want:?}");
        let got = CostDayInput {
            cost: want.cost,
            ..got.clone()
        };
        assert_eq!(&got, want);
    }
}

fn session(index: &LocalIndex, identity: &SessionIdentity) -> IndexedSession {
    index
        .get_session(identity)
        .unwrap()
        .unwrap_or_else(|| panic!("{identity:?} is not indexed"))
}

#[test]
fn corpus_import_fills_sessions_cost_days_and_activity() {
    let fx = Fixture::new();
    let mut index = fx.open();
    let report = fx.import(&mut index, NOW);

    assert_eq!(report.sessions_seen, 4, "{report:?}");
    assert_eq!(report.sessions_changed, 4, "{report:?}");
    assert_eq!(report.activity_extracted, 2, "{report:?}");
    assert_eq!(report.marked_gone, 0);
    assert_eq!(report.pruned, 0);
    assert!(!report.activity_pending);
    assert_eq!(index.last_import_ms().unwrap(), Some(NOW));

    for (identity, source) in [
        (claude(), fx.claude_transcript()),
        (codex(), fx.codex_rollout()),
    ] {
        let row = session(&index, &identity);
        assert_eq!(row.project.as_deref(), Some("/Users/dev/project"));
        assert_eq!(row.project_name.as_deref(), Some("project"));
        let stored = row.source.clone().expect("a source");
        assert_eq!(Path::new(&stored.path), source);
        assert_eq!(Some(stored.clone()), SourceRef::stat(&source));
        assert!(!row.source_gone());
        assert!(row.started_ms.is_some() && row.last_activity_ms.is_some());

        // The stored summary is the extractor's, with `waitingSince`
        // cleared, under the fingerprint of the current source.
        let live = session_activity_in(&fx.home, &identity.session_id, identity.provider)
            .unwrap()
            .summary;
        assert_eq!(row.activity, Some(IndexedActivity::from_summary(&live)));
        assert_eq!(
            row.activity_fingerprint.as_deref(),
            Some(activity_fingerprint(&stored).as_str())
        );
        assert!(row.activity.unwrap().summary.waiting_since.is_none());
    }

    let codex_row = session(&index, &codex());
    assert_eq!(codex_row.surface.as_deref(), Some("cli"));

    // Cursor and Pi: metadata and source, no activity extractor.
    let cursor_row = session(&index, &cursor());
    assert!(cursor_row
        .source
        .as_ref()
        .is_some_and(|s| s.path.ends_with(&format!("{CURSOR_ID}/{CURSOR_ID}.jsonl"))));
    assert_eq!(cursor_row.last_activity_ms, Some(OLD_MTIME_MS));
    assert!(cursor_row.activity.is_none());
    let pi_row = session(&index, &pi());
    assert!(pi_row
        .source
        .as_ref()
        .is_some_and(|s| s.path.ends_with(&format!("_{PI_ID}.jsonl"))));
    assert_eq!(pi_row.started_ms, Some(1_767_225_600_000));
    assert!(pi_row.activity.is_none());

    // Cost rows mirror the live records, without `session_name`.
    let live = crate::session::cost::session_records_in(&fx.home, &fx.cost_cache).unwrap();
    for identity in [claude(), codex(), pi()] {
        let mut want: Vec<CostDayInput> = live
            .iter()
            .filter(|r| {
                r.session_id == identity.session_id && r.provider == identity.provider.as_key()
            })
            .map(CostDayInput::from_record)
            .collect();
        want.sort_by(|a, b| (&a.date, &a.model).cmp(&(&b.date, &b.model)));
        assert!(!want.is_empty(), "{identity:?} has no live cost records");
        let got: Vec<CostDayInput> = index
            .cost_days_for(std::slice::from_ref(&identity))
            .unwrap()
            .into_iter()
            .map(|day| day.day)
            .collect();
        assert_same_days(&got, &want);
    }
    assert!(index.cost_days_for(&[cursor()]).unwrap().is_empty());
}

#[test]
fn a_second_pass_over_unchanged_sources_changes_nothing() {
    let fx = Fixture::new();
    let mut index = fx.open();
    let first = fx.import(&mut index, NOW);
    assert!(first.changed_anything());
    let before = index.dump();

    let second = fx.import(&mut index, NOW);
    assert!(!second.changed_anything(), "{second:?}");
    assert_eq!(second.sessions_seen, 4);
    assert!(!second.activity_pending);
    assert_eq!(second.activity_failed + second.activity_deferred, 0);
    assert_eq!(index.dump(), before);

    // A later clock alone changes no session row either.
    let third = fx.import(&mut index, NOW + DAY);
    assert!(!third.changed_anything(), "{third:?}");
}

#[test]
fn a_deleted_source_is_marked_gone_and_its_rows_are_kept() {
    let fx = Fixture::new();
    let mut index = fx.open();
    fx.import(&mut index, NOW);
    let claude_before = session(&index, &claude());
    let codex_before = session(&index, &codex());
    let cost_before = index.cost_days_for(&[claude(), codex()]).unwrap();

    fs::remove_file(fx.claude_transcript()).unwrap();
    fs::remove_file(fx.codex_rollout()).unwrap();
    let report = fx.import(&mut index, NOW + DAY);
    assert_eq!(report.marked_gone, 2, "{report:?}");
    assert_eq!(report.activity_extracted, 0);

    for (identity, before) in [(claude(), claude_before), (codex(), codex_before)] {
        let after = session(&index, &identity);
        assert_eq!(after.source_gone_ms, Some(NOW + DAY));
        assert_eq!(after.source, before.source);
        assert_eq!(after.activity, before.activity);
        assert_eq!(after.project, before.project);
    }
    let cost_after = index.cost_days_for(&[claude(), codex()]).unwrap();
    assert_same_days(
        &cost_after.into_iter().map(|d| d.day).collect::<Vec<_>>(),
        &cost_before.into_iter().map(|d| d.day).collect::<Vec<_>>(),
    );
    assert!(!session(&index, &pi()).source_gone());

    // Gone stays gone, with its first time, and changes nothing more.
    let again = fx.import(&mut index, NOW + 2 * DAY);
    assert!(!again.changed_anything(), "{again:?}");
    assert_eq!(session(&index, &claude()).source_gone_ms, Some(NOW + DAY));
}

#[test]
fn a_source_that_is_back_is_marked_present() {
    let fx = Fixture::new();
    let mut index = fx.open();
    fx.import(&mut index, NOW);
    let saved = fs::read(fx.claude_transcript()).unwrap();
    fs::remove_file(fx.claude_transcript()).unwrap();
    assert_eq!(fx.import(&mut index, NOW + DAY).marked_gone, 1);

    fs::write(fx.claude_transcript(), saved).unwrap();
    set_mtime(&fx.claude_transcript(), OLD_MTIME_MS);
    let report = fx.import(&mut index, NOW + 2 * DAY);
    assert_eq!(report.marked_present, 1, "{report:?}");
    assert_eq!(report.marked_gone, 0);
    assert!(!session(&index, &claude()).source_gone());
}

#[test]
fn an_unreadable_provider_root_marks_nothing_gone() {
    let fx = Fixture::new();
    let mut index = fx.open();
    fx.import(&mut index, NOW);

    // Tests run as root, so a mode change would not make a folder
    // unreadable: a regular file where each provider folder was does.
    for root in [
        fx.home.join(".claude/projects"),
        fx.home.join(".codex/sessions"),
        fx.home.join(".cursor/projects"),
        fx.home.join(".pi/agent/sessions"),
    ] {
        let aside = root.with_file_name("moved-aside");
        fs::rename(&root, &aside).unwrap();
        fs::write(&root, b"not a folder").unwrap();
        assert!(!provider_root_listable(&fx.home, provider_of(&root)));
    }
    let report = fx.import(&mut index, NOW + DAY);
    assert_eq!(report.marked_gone, 0, "{report:?}");
    assert!(index.list_gone_sessions().unwrap().is_empty());
    assert_eq!(index.list_sessions().unwrap().len(), 4);
}

fn provider_of(root: &Path) -> SessionProvider {
    let text = root.to_string_lossy();
    if text.contains(".claude") {
        SessionProvider::ClaudeCode
    } else if text.contains(".codex") {
        SessionProvider::Codex
    } else if text.contains(".cursor") {
        SessionProvider::Cursor
    } else {
        SessionProvider::Pi
    }
}

#[test]
fn sources_older_than_the_retention_are_skipped() {
    let fx = Fixture::new();
    let mut index = fx.open();
    index.set_retention_days(Some(30)).unwrap();
    let report = fx.import(&mut index, NOW);
    assert_eq!(report.sessions_seen, 4);
    assert_eq!(report.skipped_retention, 4, "{report:?}");
    assert_eq!(report.sessions_changed + report.cost_sessions_changed, 0);
    assert!(index.list_sessions().unwrap().is_empty());

    // Forever keeps them all.
    index.set_retention_days(None).unwrap();
    let report = fx.import(&mut index, NOW);
    assert_eq!(report.skipped_retention, 0);
    assert_eq!(index.list_sessions().unwrap().len(), 4);
}

#[test]
fn the_activity_budget_stops_the_pass_and_sets_pending() {
    let fx = Fixture::new();
    let mut index = fx.open();
    import_metadata(&fx.home, &fx.cost_cache, &mut index, NOW).unwrap();
    let options = ImportOptions {
        activity_budget: Some(Duration::ZERO),
        ..ImportOptions::default()
    };
    let first = import_activity(&fx.home, &mut index, NOW, &options).unwrap();
    assert_eq!(first.activity_extracted, 1, "one source per pass at least");
    assert!(first.activity_pending);

    let second = import_activity(&fx.home, &mut index, NOW, &options).unwrap();
    assert_eq!(second.activity_extracted, 1);
    assert!(!second.activity_pending);
    let third = import_activity(&fx.home, &mut index, NOW, &options).unwrap();
    assert_eq!(third, ImportReport::default());
    assert!(session(&index, &claude()).activity.is_some());
    assert!(session(&index, &codex()).activity.is_some());
}

#[test]
fn the_activity_pass_reads_the_oldest_source_first() {
    let fx = Fixture::new();
    let mut index = fx.open();
    set_mtime(&fx.codex_rollout(), OLD_MTIME_MS - DAY);
    import_metadata(&fx.home, &fx.cost_cache, &mut index, NOW).unwrap();
    let options = ImportOptions {
        activity_budget: Some(Duration::ZERO),
        ..ImportOptions::default()
    };
    import_activity(&fx.home, &mut index, NOW, &options).unwrap();
    assert!(session(&index, &codex()).activity.is_some());
    assert!(session(&index, &claude()).activity.is_none());
}

#[test]
fn a_source_modified_within_the_quiet_window_waits() {
    let fx = Fixture::new();
    let mut index = fx.open();
    set_mtime(&fx.claude_transcript(), NOW - 60_000);
    let report = fx.import(&mut index, NOW);
    assert_eq!(report.activity_deferred, 1, "{report:?}");
    assert_eq!(report.activity_extracted, 1);
    assert!(session(&index, &claude()).activity.is_none());
    assert!(session(&index, &codex()).activity.is_some());

    // Once quiet, the next pass reads it.
    let later = fx.import(&mut index, NOW + DEFAULT_QUIET_WINDOW_MS);
    assert_eq!(later.activity_extracted, 1, "{later:?}");
    assert_eq!(later.activity_deferred, 0);
    assert!(session(&index, &claude()).activity.is_some());
}

#[test]
fn a_source_the_extractor_cannot_read_is_counted_and_skipped() {
    let fx = Fixture::new();
    let mut index = fx.open();
    import_metadata(&fx.home, &fx.cost_cache, &mut index, NOW).unwrap();
    // The source path still exists, but as a folder: the extractor fails.
    fs::remove_file(fx.claude_transcript()).unwrap();
    fs::create_dir(fx.claude_transcript()).unwrap();
    set_mtime(&fx.claude_transcript(), OLD_MTIME_MS);

    let report = import_activity(&fx.home, &mut index, NOW, &ImportOptions::default()).unwrap();
    assert_eq!(report.activity_failed, 1, "{report:?}");
    assert_eq!(report.activity_extracted, 1);
    assert!(session(&index, &claude()).activity.is_none());
    assert!(session(&index, &codex()).activity.is_some());
}

#[test]
fn the_index_holds_no_prompt_display_or_command_text() {
    const MARKER: &str = "SECRET-INDEX-MARKER-41c7";
    let fx = Fixture::new();
    // Every prompt, assistant text and command of the corpus copies is
    // `redacted...`: put the marker there, in the temp copies only.
    for file in files_under(&fx.home) {
        let text = fs::read_to_string(&file).unwrap();
        fs::write(&file, text.replace("redacted", MARKER)).unwrap();
    }
    // A History row whose `display` is the marker.
    let history = format!(
        "{{\"display\":\"{MARKER} display\",\"timestamp\":1767225700000,\
         \"project\":\"/Users/dev/project\",\"sessionId\":\"{}\"}}\n",
        claude_id()
    );
    fs::write(fx.home.join(".claude/history.jsonl"), history).unwrap();
    set_mtimes(&fx.home, OLD_MTIME_MS);
    assert!(fs::read_to_string(fx.claude_transcript())
        .unwrap()
        .contains(MARKER));

    let mut index = fx.open();
    let report = fx.import(&mut index, NOW);
    assert_eq!(report.sessions_seen, 4);
    assert_eq!(report.activity_extracted, 2, "{report:?}");
    // The extractor saw the marker in the commands; the summary did not.
    let live = session_activity_in(&fx.home, &claude_id(), SessionProvider::ClaudeCode).unwrap();
    assert!(serde_json::to_string(&live.events)
        .unwrap()
        .contains(MARKER));

    let wal = {
        let mut name = fx.index_path.as_os_str().to_owned();
        name.push("-wal");
        PathBuf::from(name)
    };
    let contains = |path: &Path| {
        fs::read(path).is_ok_and(|bytes| {
            bytes
                .windows(MARKER.len())
                .any(|window| window == MARKER.as_bytes())
        })
    };
    assert!(!contains(&fx.index_path), "the database holds the marker");
    assert!(!contains(&wal), "the WAL holds the marker");
    assert!(index.dump().iter().all(|row| !row.contains(MARKER)));
    drop(index);
    assert!(!contains(&fx.index_path), "the database holds the marker");
    assert!(!contains(&wal), "the WAL holds the marker");
}

#[test]
fn an_import_writes_only_the_existing_caches() {
    let fx = Fixture::new();
    let snapshot = |home: &Path| -> BTreeMap<PathBuf, Vec<u8>> {
        files_under(home)
            .into_iter()
            .map(|path| {
                let bytes = fs::read(&path).unwrap();
                (path, bytes)
            })
            .collect()
    };
    let before = snapshot(&fx.home);
    let mut index = fx.open();
    fx.import(&mut index, NOW);
    let mut after = snapshot(&fx.home);

    // The Codex archive cache, written by the loader History and Cost use.
    let codex_cache = crate::session::codex_archive::default_cache_path(&fx.home);
    assert!(after.remove(&codex_cache).is_some());
    assert_eq!(after, before, "an import changed a file under home");
    // The Claude Code cost cache, at the path the caller chose.
    assert!(fx.cost_cache.is_file());
}
