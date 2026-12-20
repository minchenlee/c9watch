//! What a one-shot `c9watch` command learned from reading transcripts, kept
//! for the next one.
//!
//! The app keeps its transcript caches in memory and reads only what a file
//! gained since the last poll. A CLI command starts with empty caches, so
//! `list` read every live transcript from its first byte on every run. With
//! the store enabled, each cache starts from the entries the last command
//! saved and saves its own when one of them changed. An entry is used only
//! under the rule its cache already applies in memory: the same file
//! (identity, size and change time) or the same file grown, with the bytes
//! read so far checked again.
//!
//! The file holds what the session list shows and what the caches need to
//! go on: message counts, titles, subagent descriptions, peer names, the
//! commands that launched a `codex exec` and the results of orchestration
//! tools' start calls. It holds no prompts or replies, and can be deleted
//! at any time.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// File name of the store, in the app's data folder.
pub const FILE_NAME: &str = "scan-cache.json";

/// Layout of the file itself. A section carries its own version in its
/// name, so a change to what one cache keeps only drops that section.
const STORE_VERSION: u32 = 1;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoreFile {
    version: u32,
    /// The c9watch version that wrote the file.
    built_by: String,
    sections: BTreeMap<String, Value>,
}

#[derive(Default)]
struct State {
    path: Option<PathBuf>,
    /// Sections as read from the file.
    unread: Option<BTreeMap<String, Value>>,
    /// Names of the sections a cache took: those are written from the cache.
    taken: Vec<&'static str>,
    /// Sections a cache handed over itself (one that is not a static).
    put: BTreeMap<String, Value>,
    dirty: bool,
}

static STATE: Mutex<State> = Mutex::new(State {
    path: None,
    unread: None,
    taken: Vec::new(),
    put: BTreeMap::new(),
    dirty: false,
});

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// `scan-cache.json` under the user's data folder.
pub fn default_path() -> Option<PathBuf> {
    dirs::data_dir().map(|dir| dir.join(super::local_index::DATA_DIR_NAME).join(FILE_NAME))
}

/// Turns the store on for this process, at `path`. Nothing is read until a
/// cache asks for its section.
pub fn enable(path: PathBuf) {
    let mut state = state();
    if state.path.is_none() {
        state.path = Some(path);
    }
}

fn read_sections(path: &Path) -> BTreeMap<String, Value> {
    let Ok(bytes) = std::fs::read(path) else {
        return BTreeMap::new();
    };
    match serde_json::from_slice::<StoreFile>(&bytes) {
        Ok(file) if file.version == STORE_VERSION && file.built_by == env!("CARGO_PKG_VERSION") => {
            file.sections
        }
        _ => BTreeMap::new(),
    }
}

/// The stored section `name`, once per process: the caller's cache owns it
/// from here and gives it back through [`save`]. `None` when the store is
/// off, the section is missing or it does not parse.
pub(crate) fn take_section<T: DeserializeOwned>(name: &'static str) -> Option<T> {
    let mut state = state();
    let path = state.path.clone()?;
    if state.taken.contains(&name) {
        return None;
    }
    state.taken.push(name);
    let unread = state.unread.get_or_insert_with(|| read_sections(&path));
    serde_json::from_value(unread.get(name)?.clone()).ok()
}

/// Whether the store is on in this process.
pub(crate) fn is_enabled() -> bool {
    state().path.is_some()
}

/// Hands over section `name` as it should be written by the next [`save`],
/// for a cache [`save`] cannot reach.
pub(crate) fn put_section(name: &'static str, section: Value) {
    let mut state = state();
    if state.path.is_some() {
        state.put.insert(name.to_string(), section);
        state.dirty = true;
    }
}

/// Notes that a cache holds something the file does not.
pub(crate) fn mark_dirty() {
    let mut state = state();
    if state.path.is_some() {
        state.dirty = true;
    }
}

/// Writes the store when a cache changed since it was read: the sections
/// the caches took, as they are now, and the others as they were read.
pub fn save() {
    let (path, mut sections, taken, put) = {
        let mut state = state();
        let Some(path) = state.path.clone() else {
            return;
        };
        if !state.dirty {
            return;
        }
        state.dirty = false;
        let sections = match &state.unread {
            Some(unread) => unread.clone(),
            None => read_sections(&path),
        };
        (path, sections, state.taken.clone(), state.put.clone())
    };
    sections.extend(put);
    for name in taken {
        let value = match name {
            super::adapters::claude_code::enrich::STORE_SECTION => {
                super::adapters::claude_code::enrich::stored_section()
            }
            super::adapters::claude_code::enrich::TITLES_SECTION => {
                super::adapters::claude_code::enrich::stored_titles_section()
            }
            super::pi::COST_SECTION => super::pi::stored_cost_section(),
            super::agent_messages::STORE_SECTION => super::agent_messages::stored_section(),
            super::subagents::STORE_SECTION => super::subagents::stored_section(),
            // Handed over with `put_section`, or left as it was read.
            _ => continue,
        };
        match value {
            Some(value) => {
                sections.insert(name.to_string(), value);
            }
            None => {
                sections.remove(name);
            }
        }
    }
    let file = StoreFile {
        version: STORE_VERSION,
        built_by: env!("CARGO_PKG_VERSION").to_string(),
        sections,
    };
    let Ok(bytes) = serde_json::to_vec(&file) else {
        return;
    };
    if let Some(parent) = path.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            return;
        }
    }
    let temporary = path.with_extension(format!("json.{}.tmp", std::process::id()));
    if write_private(&temporary, &bytes).is_err() || std::fs::rename(&temporary, &path).is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
}

/// Writes a file that only the user can read. The kept results hold parts
/// of conversations (message starts, titles), like the records they come
/// from, which the harnesses keep private.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    #[cfg(unix)]
    {
        // A file left from an earlier run keeps its old mode otherwise.
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_private_file_is_readable_by_its_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kept.json");
        std::fs::write(&path, b"old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_private(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_file_of_another_version_has_no_sections() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let file = StoreFile {
            version: STORE_VERSION,
            built_by: env!("CARGO_PKG_VERSION").to_string(),
            sections: BTreeMap::from([("a".to_string(), Value::from(1))]),
        };
        std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
        assert_eq!(read_sections(&path).len(), 1);

        let older = StoreFile {
            version: STORE_VERSION + 1,
            ..file
        };
        std::fs::write(&path, serde_json::to_vec(&older).unwrap()).unwrap();
        assert!(read_sections(&path).is_empty());

        std::fs::write(&path, b"not json").unwrap();
        assert!(read_sections(&path).is_empty());
        assert!(read_sections(&dir.path().join("missing.json")).is_empty());
    }
}
