//! Claude Code in the local index (M14): its History sessions and cost
//! sessions, each with its transcript as source. Moved from
//! `local_index::import` in M7.

use crate::session::local_index::import::{entry, FoundMap, IndexPass};
use crate::session::local_index::{title_source_is_storable, IndexTitle, TitleSource};
use crate::session::local_index::{SessionMetaInput, SourceRef};
use crate::session::source::SessionProvider;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Claude Code: the sessions of `~/.claude/history.jsonl` whose transcript
/// exists (as History filters them), plus the cost sessions found above.
/// Each gets its transcript as source; `display` is never read into the
/// index. Its `custom-title` is read only when the title policy stores
/// `TitleSource::Custom`, which today it does not.
///
/// A cost session whose transcript is in no project folder (the cost cache
/// keeps records of deleted transcripts) gets the path the transcript would
/// have, `projects/<encoded cwd>/<id>.jsonl`, so the sweep marks it gone and
/// the read path shows it once the cache loses it. Rule for the rare record
/// without a cwd: no source, so it is never marked gone and lives only as
/// long as live cost data has it.
///
/// When the policy stores titles, the title is read again only when the
/// transcript's size or mtime differ from the stored ones: reading it
/// parses the whole file.
pub(crate) fn index_sessions(home: &Path, pass: &mut IndexPass<'_>) {
    let stored = pass.stored;
    let found: &mut FoundMap = pass.found;
    let projects_dir = home.join(".claude").join("projects");
    let transcripts = claude_transcript_paths(&projects_dir);

    let history_path = home.join(".claude").join("history.jsonl");
    if let Ok(content) = std::fs::read_to_string(&history_path) {
        for history in crate::session::history::parse_history_jsonl(&content) {
            let encoded = crate::session::detector::encode_path_for_matching(&history.project);
            let expected = projects_dir
                .join(encoded)
                .join(format!("{}.jsonl", history.session_id));
            let path = if expected.is_file() {
                Some(expected)
            } else {
                transcripts.get(&history.session_id).cloned()
            };
            // History drops a row without a transcript; so does the index.
            let Some(path) = path else { continue };
            let Some(meta) = SessionMetaInput::from_history_entry(&history) else {
                continue;
            };
            let session = entry(found, meta.identity.clone());
            session.merge(meta);
            session.meta.source = SourceRef::stat(&path);
        }
    }

    for ((provider, session_id), session) in found.iter_mut() {
        if *provider != SessionProvider::ClaudeCode.as_key() {
            continue;
        }
        if session.meta.source.is_none() {
            if let Some(path) = transcripts.get(session_id) {
                session.meta.source = SourceRef::stat(path);
            }
        }
        if session.meta.source.is_none() {
            if let Some(project) = session.meta.project.as_deref().filter(|p| !p.is_empty()) {
                let encoded = crate::session::detector::encode_path_for_matching(project);
                let path = projects_dir
                    .join(encoded)
                    .join(format!("{session_id}.jsonl"));
                session.meta.source = Some(SourceRef {
                    path: path.to_string_lossy().into_owned(),
                    size: None,
                    mtime_ns: None,
                });
                session.expected_source = true;
                continue;
            }
        }
        // The title policy stores no title today, so the transcript is not
        // read for one at all (see `title_source_is_storable`).
        if !title_source_is_storable(TitleSource::Custom) {
            continue;
        }
        let unchanged = stored
            .get(&session.meta.identity)
            .and_then(|row| row.source.as_ref())
            .is_some_and(|row| Some(row) == session.meta.source.as_ref());
        if let Some(source) = session.meta.source.as_ref().filter(|_| !unchanged) {
            let titles = crate::session::adapters::claude_code::enrich::get_cached_native_titles(
                Path::new(&source.path),
            );
            if let Some(title) = titles
                .custom
                .and_then(|text| IndexTitle::new(text, TitleSource::Custom))
            {
                session.meta.title = Some(title);
            }
        }
    }
}

/// `<projects_dir>/<project>/<session id>.jsonl` by session id, the files
/// `cost` scans. When two project folders hold the same id, the newer file
/// wins (then the greater path, so the choice is stable).
fn claude_transcript_paths(projects_dir: &Path) -> HashMap<String, PathBuf> {
    let mut paths: HashMap<String, (i64, PathBuf)> = HashMap::new();
    let Ok(projects) = std::fs::read_dir(projects_dir) else {
        return HashMap::new();
    };
    for project in projects.flatten() {
        let Ok(files) = std::fs::read_dir(project.path()) else {
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if stem.starts_with("agent-") || !path.is_file() {
                continue;
            }
            let mtime = SourceRef::stat(&path).and_then(|s| s.mtime_ns).unwrap_or(0);
            match paths.get(stem) {
                Some((kept, kept_path)) if (*kept, kept_path) >= (mtime, &path) => {}
                _ => {
                    paths.insert(stem.to_string(), (mtime, path));
                }
            }
        }
    }
    paths
        .into_iter()
        .map(|(id, (_, path))| (id, path))
        .collect()
}
