//! Which git repository a session's folder belongs to, so the sessions of
//! one repository group together however many worktrees they run in.
//!
//! Orchestration tools give each task its own git worktree (Conductor,
//! Superset and Orca "workspaces", T3 Code and Codex worktree threads,
//! `claude --worktree`). Grouped by folder, one repository then shows as
//! several unrelated projects named after the worktree folders. Grouped by
//! repository, they are one project, and the worktree name tells the
//! sessions apart.
//!
//! Only the filesystem is read, never `git`: the nearest `.git` above the
//! folder is either the repository's own directory (a main checkout) or a
//! file `gitdir: <path>` (a linked worktree or a submodule). A linked
//! worktree's admin directory `<common>/worktrees/<name>` has a `commondir`
//! file naming the shared `.git` directory, whose parent is the main
//! checkout. A submodule (`<parent>/.git/modules/<name>`) has no
//! `commondir`, and is a repository of its own.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

/// The repository a folder belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoIdentity {
    /// The main checkout's folder (for a bare repository, the repository
    /// folder itself).
    pub root: String,
    /// The linked worktree's folder name. `None` in the main checkout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
}

impl RepoIdentity {
    /// The repository's display name: the main checkout's folder name,
    /// without a bare repository's `.git` suffix.
    pub fn name(&self) -> String {
        let base = Path::new(&self.root)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&self.root);
        base.strip_suffix(".git")
            .filter(|s| !s.is_empty())
            .unwrap_or(base)
            .to_string()
    }
}

/// At most this many folders are walked up from a session's folder.
const MAX_DEPTH: usize = 64;

/// How long a looked-up folder's answer is reused. Worktrees come and go,
/// but a session's folder does not move between polls.
const CACHE_TTL: Duration = Duration::from_secs(60);

static CACHE: LazyLock<Mutex<HashMap<String, (Option<RepoIdentity>, Instant)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// [`resolve`], with the answer for each folder reused for a minute.
pub fn resolve_cached(folder: &str) -> Option<RepoIdentity> {
    if folder.is_empty() {
        return None;
    }
    let now = Instant::now();
    if let Ok(cache) = CACHE.lock() {
        if let Some((identity, at)) = cache.get(folder) {
            if now.duration_since(*at) < CACHE_TTL {
                return identity.clone();
            }
        }
    }
    let identity = resolve(Path::new(folder));
    if let Ok(mut cache) = CACHE.lock() {
        if cache.len() > 4096 {
            cache.retain(|_, (_, at)| now.duration_since(*at) < CACHE_TTL);
        }
        cache.insert(folder.to_string(), (identity.clone(), now));
    }
    identity
}

/// The repository `folder` is in, from the nearest `.git` at or above it.
/// `None` when no `.git` is found or it cannot be read.
pub fn resolve(folder: &Path) -> Option<RepoIdentity> {
    if !folder.is_absolute() {
        return None;
    }
    for dir in folder.ancestors().take(MAX_DEPTH) {
        let dot_git = dir.join(".git");
        let Ok(meta) = std::fs::metadata(&dot_git) else {
            continue;
        };
        if meta.is_dir() {
            return Some(RepoIdentity {
                root: path_string(dir),
                worktree: None,
            });
        }
        if meta.is_file() {
            return from_gitdir_file(dir, &dot_git);
        }
        return None;
    }
    None
}

/// The identity of `top`, whose `.git` is the file `dot_git`.
fn from_gitdir_file(top: &Path, dot_git: &Path) -> Option<RepoIdentity> {
    let text = std::fs::read_to_string(dot_git).ok()?;
    let target = text
        .lines()
        .find_map(|l| l.strip_prefix("gitdir:"))
        .map(str::trim)
        .filter(|t| !t.is_empty())?;
    let admin = absolute_from(top, Path::new(target));
    let own = || RepoIdentity {
        root: path_string(top),
        worktree: None,
    };
    // A linked worktree's admin folder names the shared `.git` folder.
    let Ok(common) = std::fs::read_to_string(admin.join("commondir")) else {
        return Some(own());
    };
    let common = common.trim();
    if common.is_empty() {
        return Some(own());
    }
    let common = normalize(&absolute_from(&admin, Path::new(common)));
    let root = if common.file_name().is_some_and(|n| n == ".git") {
        common.parent()?.to_path_buf()
    } else if let Some(parent) = bare_owner(&common) {
        // The "bare repo + worktrees" layout: `proj/.git` is a file naming
        // `proj/.bare`, so `proj` is the repository.
        parent
    } else {
        // A bare repository: the shared folder is the repository.
        common
    };
    if root == normalize(top) {
        return Some(own());
    }
    Some(RepoIdentity {
        root: path_string(&root),
        worktree: top.file_name().and_then(|n| n.to_str()).map(str::to_string),
    })
}

/// The folder whose `.git` file points at the bare repository `common`, when
/// `common` sits directly inside it.
fn bare_owner(common: &Path) -> Option<PathBuf> {
    let parent = common.parent()?;
    let text = std::fs::read_to_string(parent.join(".git")).ok()?;
    let target = text
        .lines()
        .find_map(|l| l.strip_prefix("gitdir:"))
        .map(str::trim)
        .filter(|t| !t.is_empty())?;
    (normalize(&absolute_from(parent, Path::new(target))) == normalize(common))
        .then(|| parent.to_path_buf())
}

/// `path`, joined onto `base` when relative.
fn absolute_from(base: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

/// `path` with `.` and `..` folded away, without touching the filesystem
/// (so a symlinked home folder keeps the spelling the session used).
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Fill `repo_root` and `worktree` of each session from its folder.
pub(crate) fn fill(sessions: &mut [super::enrichment::Session]) {
    for session in sessions.iter_mut() {
        if let Some(identity) = resolve_cached(&session.project_path) {
            session.repo_root = Some(identity.root);
            session.worktree = identity.worktree;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn main_checkout_and_its_subfolders_are_the_repository() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("app");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::create_dir_all(repo.join("pkg/web")).unwrap();
        let want = Some(RepoIdentity {
            root: path_string(&repo),
            worktree: None,
        });
        assert_eq!(resolve(&repo), want);
        assert_eq!(resolve(&repo.join("pkg/web")), want);
    }

    #[test]
    fn linked_worktree_belongs_to_the_main_checkout() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("app");
        fs::create_dir_all(repo.join(".git/worktrees/fix-login")).unwrap();
        write(&repo.join(".git/worktrees/fix-login/commondir"), "../..\n");
        // Conductor-style: the worktree lives far from the repository.
        let wt = tmp.path().join("conductor/workspaces/app/fix-login");
        write(
            &wt.join(".git"),
            &format!(
                "gitdir: {}\n",
                repo.join(".git/worktrees/fix-login").display()
            ),
        );
        fs::create_dir_all(wt.join("src")).unwrap();
        let got = resolve(&wt.join("src")).unwrap();
        assert_eq!(got.root, path_string(&repo));
        assert_eq!(got.worktree.as_deref(), Some("fix-login"));
        assert_eq!(got.name(), "app");
    }

    #[test]
    fn relative_gitdir_inside_the_repository() {
        // `claude --worktree` and T3 Code keep worktrees inside the repo.
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("app");
        fs::create_dir_all(repo.join(".git/worktrees/feat")).unwrap();
        write(&repo.join(".git/worktrees/feat/commondir"), "../..");
        let wt = repo.join(".claude/worktrees/feat");
        write(&wt.join(".git"), "gitdir: ../../../.git/worktrees/feat");
        let got = resolve(&wt).unwrap();
        assert_eq!(got.root, path_string(&repo));
        assert_eq!(got.worktree.as_deref(), Some("feat"));
    }

    #[test]
    fn submodule_is_its_own_repository() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("app");
        fs::create_dir_all(repo.join(".git/modules/lib")).unwrap();
        let sub = repo.join("vendor/lib");
        write(&sub.join(".git"), "gitdir: ../../.git/modules/lib\n");
        let got = resolve(&sub).unwrap();
        assert_eq!(got.root, path_string(&sub));
        assert_eq!(got.worktree, None);
    }

    #[test]
    fn bare_repo_beside_its_worktrees_is_one_repository() {
        // proj/.bare is bare, proj/.git says `gitdir: ./.bare`, and the
        // worktrees sit in proj/main and proj/feat.
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("proj");
        fs::create_dir_all(proj.join(".bare/worktrees/feat")).unwrap();
        write(&proj.join(".git"), "gitdir: ./.bare\n");
        write(&proj.join(".bare/worktrees/feat/commondir"), "../..\n");
        write(&proj.join("feat/.git"), "gitdir: ../.bare/worktrees/feat\n");
        let top = resolve(&proj).unwrap();
        assert_eq!(top.root, path_string(&proj));
        let wt = resolve(&proj.join("feat")).unwrap();
        assert_eq!(wt.root, path_string(&proj));
        assert_eq!(wt.name(), "proj");
        assert_eq!(wt.worktree.as_deref(), Some("feat"));
    }

    #[test]
    fn worktree_of_a_bare_repository() {
        let tmp = tempfile::tempdir().unwrap();
        let bare = tmp.path().join("app.git");
        fs::create_dir_all(bare.join("worktrees/main")).unwrap();
        write(&bare.join("worktrees/main/commondir"), "../..");
        let wt = tmp.path().join("main");
        write(
            &wt.join(".git"),
            &format!("gitdir: {}", bare.join("worktrees/main").display()),
        );
        let got = resolve(&wt).unwrap();
        assert_eq!(got.root, path_string(&bare));
        assert_eq!(got.name(), "app");
        assert_eq!(got.worktree.as_deref(), Some("main"));
    }

    #[test]
    fn no_repository_or_unreadable_gitdir() {
        let tmp = tempfile::tempdir().unwrap();
        let plain = tmp.path().join("notes");
        fs::create_dir_all(&plain).unwrap();
        // tempdirs are not inside a repository in CI; guard anyway.
        if resolve(tmp.path()).is_none() {
            assert_eq!(resolve(&plain), None);
        }
        write(&plain.join(".git"), "not a gitdir line");
        assert_eq!(resolve(&plain), None);
        assert_eq!(resolve(Path::new("relative/path")), None);
    }
}
