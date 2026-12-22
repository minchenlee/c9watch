//! The one way c9watch writes a file of its own: settings, marks, names and
//! caches.
//!
//! The app and any number of `c9watch` commands run at the same time, and a
//! laptop can lose power at any moment. So every such file is written whole
//! to a temp file next to it and renamed over it: a reader sees the old file
//! or the new one, never half of one. A file that is read, changed and
//! written back goes through [`update_json`], which holds a lock that the
//! app and the CLI share; without it the last writer drops what the others
//! added.
//!
//! `scripts/test-state-files.mjs` fails when code elsewhere opens a file for
//! writing or renames one, outside a list of known cases. Not here on purpose: the hook state (`claude_hooks`) and
//! the reports (`session::report`), which are changed in place under locks of
//! their own, and the local index, which is SQLite.

use serde::de::DeserializeOwned;
use serde::Serialize;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Who may read the written file (Unix; elsewhere it changes nothing).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Only the user, whatever the old file allowed: the file holds parts of
    /// conversations or secrets.
    Private,
    /// As the replaced file; a new file only the user can read.
    Keep,
    /// These permission bits.
    Mode(u32),
}

/// Temp files older than this are left from a crash and removed by the next
/// write.
const STALE_TEMP_AGE: Duration = Duration::from_secs(60 * 60);

/// Replaces the file at `path` with something that must survive a power
/// cut: settings, marks, names. The folder is created when it is missing. A
/// symbolic link at `path` is followed: its target is replaced and the link
/// stays.
pub fn write(path: &Path, bytes: &[u8], access: Access) -> io::Result<()> {
    replace(&resolve_links(path)?, bytes, access, true)
}

/// [`write`] for a cache, which can be built again: not flushed to the disk.
pub fn write_cache(path: &Path, bytes: &[u8], access: Access) -> io::Result<()> {
    replace(&resolve_links(path)?, bytes, access, false)
}

/// [`write_cache`] in a folder that another program can write: a link at
/// `path` is replaced, so it cannot point the write elsewhere.
pub fn write_cache_no_follow(path: &Path, bytes: &[u8], access: Access) -> io::Result<()> {
    replace(path, bytes, access, false)
}

/// [`write`] for a harness's own file, whose caller refuses links: a link
/// that appeared since is replaced, not followed.
pub(crate) fn write_no_follow(path: &Path, bytes: &[u8], access: Access) -> io::Result<()> {
    replace(path, bytes, access, true)
}

fn replace(path: &Path, bytes: &[u8], access: Access, flush: bool) -> io::Result<()> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other(format!("{} names no file", path.display())))?
        .to_string_lossy()
        .into_owned();
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    remove_stale_temps(path, &name);
    let temp = path.with_file_name(format!(".{name}.{}.tmp", uuid::Uuid::new_v4()));
    let result =
        write_temp(&temp, path, bytes, access, flush).and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// Creates `temp` readable by the user only, never wider, and opens it up
/// (when `access` says so) before it takes the place of `path`.
fn write_temp(
    temp: &Path,
    path: &Path,
    bytes: &[u8],
    access: Access,
    flush: bool,
) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(temp)?;
    file.write_all(bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let permissions = match access {
            Access::Private => None,
            Access::Keep => fs::metadata(path).ok().map(|meta| meta.permissions()),
            Access::Mode(mode) => Some(fs::Permissions::from_mode(mode)),
        };
        if let Some(permissions) = permissions {
            file.set_permissions(permissions)?;
        }
    }
    #[cfg(not(unix))]
    let _ = (path, access);
    if flush {
        file.sync_all()?;
    }
    Ok(())
}

/// `path` with symbolic links followed (at most 40, as the kernel does),
/// the last one resolved even when its target does not exist yet.
fn resolve_links(path: &Path) -> io::Result<PathBuf> {
    let mut current = path.to_path_buf();
    for _ in 0..40 {
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let target = fs::read_link(&current)?;
                current = match current.parent() {
                    Some(parent) if target.is_relative() => parent.join(target),
                    _ => target,
                };
            }
            _ => return Ok(current),
        }
    }
    Err(io::Error::other(format!(
        "too many symbolic links at {}",
        path.display()
    )))
}

/// Removes `.{name}.*.tmp` regular files next to `path` older than
/// [`STALE_TEMP_AGE`]. Best effort.
fn remove_stale_temps(path: &Path, name: &str) {
    let Some(entries) = path.parent().and_then(|dir| fs::read_dir(dir).ok()) else {
        return;
    };
    let prefix = format!(".{name}.");
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let file_name = file_name.to_string_lossy();
        if !file_name.starts_with(&prefix) || !file_name.ends_with(".tmp") {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        let stale = meta
            .modified()
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age >= STALE_TEMP_AGE);
        if meta.is_file() && stale {
            let _ = fs::remove_file(entry.path());
        }
    }
}

// ── Read, change, write back ────────────────────────────────────────

/// An exclusive lock on `<file>.lock`, shared by the app and the CLI, held
/// until it is dropped. The lock file stays: removing it would let two
/// writers lock two different files.
#[derive(Debug)]
pub struct Lock(#[allow(dead_code)] fs::File);

/// Waits until no other writer changes the file at `path`: a save takes
/// milliseconds.
pub fn lock(path: &Path) -> io::Result<Lock> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut name = path.as_os_str().to_owned();
    name.push(".lock");
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(name)?;
    loop {
        match file.lock() {
            // Some network folders have no locks: saving without one is
            // better than not saving.
            Err(e) if has_no_locks(&e) => break,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            result => break result?,
        }
    }
    Ok(Lock(file))
}

/// Whether `error` says that the file system has no locks. The kind alone
/// does not: macOS answers `ENOTSUP`, and NFS without a lock service
/// `ENOLCK`, which std has no kind for.
fn has_no_locks(error: &io::Error) -> bool {
    #[cfg(unix)]
    if let Some(code) = error.raw_os_error() {
        if [libc::ENOTSUP, libc::EOPNOTSUPP, libc::ENOLCK].contains(&code) {
            return true;
        }
    }
    error.kind() == io::ErrorKind::Unsupported
}

/// Why [`read_json`] gave nothing.
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("{0}")]
    Invalid(#[from] serde_json::Error),
}

/// The JSON file at `path`; the default when it is missing. A file that
/// cannot be read is an error, so that a save does not wipe what is in it.
pub fn read_json<T: DeserializeOwned + Default>(path: &Path) -> Result<T, ReadError> {
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e.into()),
    }
}

/// Reads the file at `path` with `read`, lets `change` change it, and writes
/// it back unless `change` says nothing changed (`false`). The lock is held
/// from the read to the write.
pub fn update_json<T: Serialize, R>(
    path: &Path,
    read: impl FnOnce(&Path) -> Result<T, String>,
    change: impl FnOnce(&mut T) -> (R, bool),
) -> Result<R, String> {
    let _lock = lock(path).map_err(|e| e.to_string())?;
    let mut value = read(path)?;
    let (out, changed) = change(&mut value);
    if changed {
        write_json(path, &value, Access::Keep)?;
    }
    Ok(out)
}

/// [`write`] of `value` as indented JSON.
pub fn write_json(path: &Path, value: &impl Serialize, access: Access) -> Result<(), String> {
    let text = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    write(path, &text, access).map_err(|e| e.to_string())
}

/// Moves a file that is not what c9watch writes out of the way, for a file
/// whose loss must not stop later saves. Its content is kept next to it. A
/// symbolic link at `path` stays; its target is moved.
/// Call it with the [`lock`] held.
pub(crate) fn set_aside(path: &Path) -> io::Result<PathBuf> {
    let path = resolve_links(path)?;
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(format!(
        ".unreadable-{}",
        chrono::Utc::now().format("%Y%m%dT%H%M%S%3f")
    ));
    let aside = path.with_file_name(name);
    fs::rename(&path, &aside)?;
    Ok(aside)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[cfg(unix)]
    fn mode(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[cfg(unix)]
    fn old_file(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        fs::write(path, "old").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn access_decides_the_mode() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/state.json");
        write(&path, b"new", Access::Keep).unwrap();
        assert_eq!(mode(&path), 0o600);
        for kept in [0o600, 0o640, 0o644] {
            old_file(&path, kept);
            write(&path, b"new", Access::Keep).unwrap();
            assert_eq!(mode(&path), kept);
            write_cache(&path, b"newer", Access::Private).unwrap();
            assert_eq!(mode(&path), 0o600);
            assert_eq!(fs::read(&path).unwrap(), b"newer");
        }
        write_no_follow(&path, b"new", Access::Mode(0o664)).unwrap();
        assert_eq!(mode(&path), 0o664);
        assert_eq!(names(path.parent().unwrap()), ["state.json"]);
    }

    /// A linked file is written through: the link stays a link and its
    /// target gets the new content and keeps its mode.
    #[cfg(unix)]
    #[test]
    fn a_link_is_followed_unless_the_file_is_a_harness_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("real")).unwrap();
        let target = dir.path().join("real/state.json");
        old_file(&target, 0o600);
        let link = dir.path().join("state.json");
        std::os::unix::fs::symlink("real/state.json", &link).unwrap();
        let is_link = || fs::symlink_metadata(&link).unwrap().is_symlink();

        write(&link, b"new", Access::Keep).unwrap();
        assert!(is_link());
        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert_eq!(mode(&target), 0o600);

        // A dangling link: its target is created.
        fs::remove_file(&target).unwrap();
        write(&link, b"again", Access::Keep).unwrap();
        assert!(is_link());
        assert_eq!(fs::read(&target).unwrap(), b"again");

        // Set aside, the target moves and the link stays.
        let aside = set_aside(&link).unwrap();
        assert!(is_link() && !target.exists());
        assert_eq!(aside.parent(), target.parent());
        assert_eq!(fs::read(&aside).unwrap(), b"again");
        write(&link, b"again", Access::Keep).unwrap();

        write_no_follow(&link, b"own", Access::Private).unwrap();
        assert!(!is_link());
        assert_eq!(fs::read(&target).unwrap(), b"again");
    }

    /// Temp files a crash left behind are removed once they are an hour
    /// old; fresh ones (another writer's) and other files stay.
    #[test]
    fn stale_temp_files_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let old = std::time::SystemTime::now() - 2 * STALE_TEMP_AGE;
        for (name, is_old) in [
            (".a.json.dead.tmp", true),
            (".a.json.in-flight.tmp", false),
            (".b.json.dead.tmp", true),
        ] {
            let file = fs::File::create(dir.path().join(name)).unwrap();
            if is_old {
                file.set_modified(old).unwrap();
            }
        }
        write(&dir.path().join("a.json"), b"new", Access::Keep).unwrap();
        assert_eq!(
            names(dir.path()),
            [".a.json.in-flight.tmp", ".b.json.dead.tmp", "a.json"]
        );
    }

    #[test]
    fn a_failed_write_leaves_the_old_file_and_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        // A folder cannot be replaced by a file.
        let path = dir.path().join("state.json");
        fs::create_dir(&path).unwrap();
        assert!(write(&path, b"new", Access::Keep).is_err());
        assert_eq!(names(dir.path()), ["state.json"]);
    }

    #[test]
    fn updates_from_many_writers_all_stay() {
        type Map = BTreeMap<String, u32>;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        let read = |path: &Path| read_json::<Map>(path).map_err(|e| e.to_string());
        std::thread::scope(|scope| {
            for writer in 0..8 {
                let path = &path;
                scope.spawn(move || {
                    for n in 0..10 {
                        update_json(path, read, |map| {
                            map.insert(format!("{writer}-{n}"), n);
                            ((), true)
                        })
                        .unwrap();
                    }
                });
            }
        });
        assert_eq!(read(&path).unwrap().len(), 80);
        assert_eq!(names(dir.path()), ["state.json", "state.json.lock"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_without_locks_is_told_from_other_errors() {
        for code in [libc::ENOTSUP, libc::EOPNOTSUPP, libc::ENOLCK] {
            assert!(has_no_locks(&io::Error::from_raw_os_error(code)));
        }
        assert!(!has_no_locks(&io::Error::from_raw_os_error(libc::EIO)));
    }

    #[test]
    fn an_unreadable_file_is_an_error_and_is_not_written() {
        type Map = BTreeMap<String, u32>;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        fs::write(&path, "{\"a\":1").unwrap();
        assert!(matches!(
            read_json::<Map>(&path),
            Err(ReadError::Invalid(_))
        ));
        let out = update_json(
            &path,
            |path| read_json::<Map>(path).map_err(|e| e.to_string()),
            |_| ((), true),
        );
        assert!(out.is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{\"a\":1");
    }
}
