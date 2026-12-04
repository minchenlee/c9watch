//! Test support shared by the core's unit tests and the binary-level tests
//! in `src-tauri/tests/`: staging a corpus `home` tree, and comparing output
//! with a golden file byte for byte.
//!
//! This file is not a test target. It is included with `#[path]`:
//!
//! - in the core as `crate::session::corpus_support` (test builds only);
//! - in `src-tauri/tests/cli_golden.rs` as `corpus_support`.
//!
//! It uses only `std` and `serde_json`, and takes every directory as an
//! argument, because `CARGO_MANIFEST_DIR` differs between the two crates.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

/// Copies the directory `from` into `to`, byte for byte.
pub fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    let entries = std::fs::read_dir(from)
        .unwrap_or_else(|e| panic!("{}: cannot read the corpus tree: {e}", from.display()));
    for entry in entries {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// Copies `<corpus_root>/<provider_dir>/home` into `<tmp>/home` and returns
/// that home. `provider_dir` is the corpus folder name (`claude-code`,
/// `codex`, ...). The records are not changed: no mtime, no content.
pub fn stage_home(corpus_root: &Path, provider_dir: &str, tmp: &Path) -> PathBuf {
    let home = tmp.join("home");
    copy_tree(&corpus_root.join(provider_dir).join("home"), &home);
    home
}

/// `sessionId` of the first sample in `<corpus_root>/<provider_dir>/manifest.json`.
pub fn sample_session_id(corpus_root: &Path, provider_dir: &str) -> String {
    let path = corpus_root.join(provider_dir).join("manifest.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: cannot read the manifest: {e}", path.display()));
    let manifest: serde_json::Value = serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("{}: is not JSON: {e}", path.display()));
    manifest["samples"][0]["sessionId"]
        .as_str()
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| panic!("{}: the first sample needs a `sessionId`", path.display()))
        .to_string()
}

/// Compares `got` with `<golden_dir>/<name>.json` byte for byte. Nothing is
/// normalized: timestamps, ids and paths must be equal as written.
///
/// With `UPDATE_GOLDEN` set (as for the other golden tests) the file is
/// rewritten with `got` and the check passes.
pub fn check_raw_golden(golden_dir: &Path, name: &str, got: &str) {
    let path = golden_dir.join(format!("{name}.json"));
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(golden_dir).unwrap();
        std::fs::write(&path, got).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "missing golden {} ({e}); run with UPDATE_GOLDEN=1",
            path.display()
        )
    });
    assert!(
        got == want,
        "golden {name} differs from {}\n--- got ---\n{got}\n--- want ---\n{want}",
        path.display()
    );
}
