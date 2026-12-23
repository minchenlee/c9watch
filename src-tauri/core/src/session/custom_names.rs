use crate::state_file::{self, ReadError};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Serialize, Deserialize, Default)]
pub struct CustomNames {
    pub names: HashMap<String, String>,
}

#[derive(Debug, Serialize, Deserialize, Default)]
pub struct CustomTitles {
    pub titles: HashMap<String, String>,
}

fn path(filename: &str) -> PathBuf {
    dirs::home_dir()
        .expect("Failed to get home directory")
        .join(".claude")
        .join(filename)
}

fn load<T: DeserializeOwned + Default>(filename: &str) -> T {
    fs::read_to_string(path(filename))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

impl CustomNames {
    const FILE: &'static str = "session-monitor-names.json";

    pub fn load() -> Self {
        load(Self::FILE)
    }

    pub fn get(&self, session_id: &str) -> Option<&String> {
        self.names.get(session_id)
    }

    pub fn set(&mut self, session_id: String, name: String) {
        self.names.insert(session_id, name);
    }
}

impl CustomTitles {
    const FILE: &'static str = "session-monitor-titles.json";

    pub fn load() -> Self {
        load(Self::FILE)
    }

    /// Writes down the title of one session. The titles that the app and
    /// other `c9watch` commands save at the same moment stay.
    pub fn save_title(session_id: &str, title: &str) -> Result<(), String> {
        Self::save_title_at(&path(Self::FILE), session_id, title)
    }

    fn save_title_at(path: &Path, session_id: &str, title: &str) -> Result<(), String> {
        state_file::update_json(path, Self::read_for_update, |titles: &mut Self| {
            titles.set(session_id.to_string(), title.to_string());
            ((), true)
        })
        .map_err(|e| format!("Failed to save the title in {}: {e}", path.display()))
    }

    /// The titles to add one to. Versions before the lock wrote this file in
    /// place, so one may be half way through it: a file that is not JSON is
    /// read again a moment later. One that stays broken is set aside, so
    /// that it neither blocks every rename nor is lost.
    fn read_for_update(path: &Path) -> Result<Self, String> {
        for wait_ms in [50, 0] {
            match state_file::read_json(path) {
                Ok(titles) => return Ok(titles),
                Err(ReadError::Io(e)) => return Err(e.to_string()),
                Err(ReadError::Invalid(_)) => {
                    std::thread::sleep(std::time::Duration::from_millis(wait_ms))
                }
            }
        }
        let aside = state_file::set_aside(path).map_err(|e| e.to_string())?;
        crate::debug_log::log_warn(&format!(
            "The session titles were not readable and are now in {}",
            aside.display()
        ));
        Ok(Self::default())
    }

    pub fn get(&self, session_id: &str) -> Option<&String> {
        self.titles.get(session_id)
    }

    pub fn set(&mut self, session_id: String, title: String) {
        self.titles.insert(session_id, title);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_custom_names_get_missing_key() {
        let names = CustomNames::default();
        assert_eq!(names.get("nonexistent-session-id"), None);
    }

    #[test]
    fn test_custom_names_set_and_get() {
        let mut names = CustomNames::default();
        names.set("session-123".to_string(), "My Project".to_string());
        assert_eq!(names.get("session-123"), Some(&"My Project".to_string()));
    }

    #[test]
    fn test_custom_names_overwrite() {
        let mut names = CustomNames::default();
        names.set("session-123".to_string(), "Old Name".to_string());
        names.set("session-123".to_string(), "New Name".to_string());
        assert_eq!(names.get("session-123"), Some(&"New Name".to_string()));
    }

    #[test]
    fn test_custom_names_multiple_sessions() {
        let mut names = CustomNames::default();
        names.set("session-a".to_string(), "Project A".to_string());
        names.set("session-b".to_string(), "Project B".to_string());
        assert_eq!(names.get("session-a"), Some(&"Project A".to_string()));
        assert_eq!(names.get("session-b"), Some(&"Project B".to_string()));
        assert_eq!(names.get("session-c"), None);
    }

    #[test]
    fn test_custom_titles_get_missing_key() {
        let titles = CustomTitles::default();
        assert_eq!(titles.get("nonexistent-session-id"), None);
    }

    #[test]
    fn test_custom_titles_set_and_get() {
        let mut titles = CustomTitles::default();
        titles.set("session-123".to_string(), "Fix the bug".to_string());
        assert_eq!(titles.get("session-123"), Some(&"Fix the bug".to_string()));
    }

    #[test]
    fn test_custom_titles_overwrite() {
        let mut titles = CustomTitles::default();
        titles.set("session-123".to_string(), "Old Title".to_string());
        titles.set("session-123".to_string(), "New Title".to_string());
        assert_eq!(titles.get("session-123"), Some(&"New Title".to_string()));
    }

    #[test]
    fn test_custom_titles_multiple_sessions() {
        let mut titles = CustomTitles::default();
        titles.set("session-a".to_string(), "Fix the bug".to_string());
        titles.set("session-b".to_string(), "Add feature".to_string());
        assert_eq!(titles.get("session-a"), Some(&"Fix the bug".to_string()));
        assert_eq!(titles.get("session-b"), Some(&"Add feature".to_string()));
        assert_eq!(titles.get("session-c"), None);
    }

    #[test]
    fn titles_saved_at_the_same_moment_all_stay() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("titles.json");
        CustomTitles::save_title_at(&path, "old", "Kept").unwrap();
        std::thread::scope(|scope| {
            for writer in 0..8 {
                let path = &path;
                scope.spawn(move || {
                    for n in 0..5 {
                        let id = format!("{writer}-{n}");
                        CustomTitles::save_title_at(path, &id, "New").unwrap();
                    }
                });
            }
        });
        let saved: CustomTitles = state_file::read_json(&path).unwrap();
        assert_eq!(saved.titles.len(), 41);
        assert_eq!(saved.get("old"), Some(&"Kept".to_string()));
    }

    #[test]
    fn a_broken_titles_file_is_set_aside_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("titles.json");
        let broken = r#"{"titles":{"a":"Fix the b"#;
        fs::write(&path, broken).unwrap();
        CustomTitles::save_title_at(&path, "b", "Add feature").unwrap();

        let saved: CustomTitles = state_file::read_json(&path).unwrap();
        assert_eq!(saved.get("b"), Some(&"Add feature".to_string()));
        let aside: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|p| p.to_string_lossy().contains("titles.json.unreadable-"))
            .collect();
        assert_eq!(aside.len(), 1);
        assert_eq!(fs::read_to_string(&aside[0]).unwrap(), broken);
    }
}
