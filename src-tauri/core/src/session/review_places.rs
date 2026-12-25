//! Which checkout of the code a folder is in, and which Cargo package, for the
//! review card ([`super::review_work`]).
//!
//! A test run says something about the checkout that it ran in. After `git
//! worktree add ../base && cd ../base && npm test` it is known whether the
//! tests pass without the changes, and nothing about the tests of the work.
//!
//! A checkout is the innermost of these around a folder: a worktree or a
//! clone that the session made, a worktree that a tool made (known by its
//! path, because it can be gone by now), the git repository on disk, and the
//! session's own folder. A git submodule belongs to the repository around
//! it.

use super::review::{absolute_path, git_root, is_inside, is_same, real_path};
use super::review_scope::Usual;
use super::review_work::is_made_by_a_build;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

pub(super) struct Places {
    /// The checkout of the session's folder.
    here: PathBuf,
    /// The worktrees and clones that the session made.
    made: Vec<PathBuf>,
    /// The other folders that it copied the work to, or a part of it.
    copied: Vec<PathBuf>,
    home: Option<PathBuf>,
    /// What was looked up already.
    known: RefCell<HashMap<PathBuf, Place>>,
    manifests: RefCell<HashMap<PathBuf, Manifest>>,
    npm: RefCell<HashMap<PathBuf, Option<PathBuf>>>,
    with_tests: RefCell<HashMap<PathBuf, bool>>,
    with_folders: RefCell<HashMap<PathBuf, bool>>,
    usual: RefCell<HashMap<PathBuf, Usual>>,
}

/// A folder by its real path, and the checkout that it is in.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Place {
    pub folder: PathBuf,
    pub checkout: PathBuf,
}

/// What `cargo test` tests in a folder when it is not told, by the
/// `Cargo.toml` files that are there now.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Manifest {
    /// It is not there, or says more than is read here.
    Unknown,
    /// A package, and there is no workspace with others.
    Alone,
    /// This package of a workspace.
    Package(String),
    /// All packages of the workspace.
    Workspace,
}

impl Places {
    /// `project`: the session's folder. Without one, everything is there.
    pub fn new(project: Option<&Path>, home: Option<&Path>, made: Vec<PathBuf>) -> Self {
        let project = real_path(project.unwrap_or(Path::new("")));
        let around = worktree_by_name(&project)
            .into_iter()
            .chain(repository(&project));
        Self {
            here: innermost(around).unwrap_or(project),
            made,
            copied: Vec::new(),
            home: home.map(real_path),
            known: RefCell::default(),
            manifests: RefCell::default(),
            npm: RefCell::default(),
            with_tests: RefCell::default(),
            with_folders: RefCell::default(),
            usual: RefCell::default(),
        }
    }

    /// The checkout of the session's folder.
    pub fn here(&self) -> &Path {
        &self.here
    }

    /// `cp -r files to`, of the work or a part of it: what is there then is a
    /// checkout of its own, like `/tmp/try/1` and `/tmp/try/2`.
    pub fn add_copy(&mut self, files: &[PathBuf], to: &Path) {
        let inner = |file: &PathBuf| {
            let inner = file.strip_prefix(&self.here).ok()?;
            let is_whole = inner.as_os_str().is_empty();
            let is_file = file.extension().is_some() || is_made_by_a_build(file, &self.here);
            (is_whole || !is_file).then(|| inner.to_path_buf())
        };
        let mut inner = files.iter().filter_map(inner);
        let Some(inner) = inner.next() else {
            return;
        };
        // `cp -r src /tmp/try/src`
        let up = match to.ends_with(&inner) {
            true => inner.components().count(),
            false => 0,
        };
        let copy = to.ancestors().nth(up).unwrap_or(to);
        let is_known = {
            let mut known = self.made.iter().chain(&self.copied).chain([&self.here]);
            known.any(|known| is_inside(copy, known))
        };
        let is_around = is_inside(&self.here, copy) || self.home.as_deref() == Some(copy);
        if !is_known && !is_around {
            let around = repository(copy).filter(|around| around != copy);
            self.copied
                .extend(around.is_none().then(|| copy.to_path_buf()));
        }
    }

    pub fn look_up(&self, folder: &Path) -> Place {
        if let Some(known) = self.known.borrow().get(folder) {
            return known.clone();
        }
        let path = absolute_path(&folder.to_string_lossy(), None, self.home.as_deref());
        let place = Place {
            checkout: self.checkout(&path),
            folder: path,
        };
        let mut known = self.known.borrow_mut();
        known.insert(folder.to_path_buf(), place.clone());
        place
    }

    /// What `cargo test` tests in `folder`. Of a worktree that is gone, what it
    /// does in the checkout that holds it.
    pub fn manifest(&self, folder: &Path) -> Manifest {
        let mut manifests = self.manifests.borrow_mut();
        let known = manifests.entry(folder.to_path_buf());
        let read = || match in_checkout_around(folder).filter(|_| !folder.exists()) {
            Some(same) => manifest_of(&same),
            None => manifest_of(folder),
        };
        known.or_insert_with(read).clone()
    }

    /// Which tests pytest runs in `folder` when it is not told.
    pub fn usual_of_pytest(&self, folder: &Path) -> Usual {
        let mut usual = self.usual.borrow_mut();
        let known = usual.entry(folder.to_path_buf());
        let read = || {
            let same = in_checkout_around(folder).filter(|_| !folder.exists());
            Usual::of_pytest(same.as_deref().unwrap_or(folder))
        };
        known.or_insert_with(read).clone()
    }

    /// Whether the file at `path` is in a package of the npm workspace in
    /// `root`: there is a `package.json` between them. When that is not on the
    /// disk, whether it is where most workspaces have their packages.
    pub fn is_in_package_of(&self, root: &Path, path: &Path) -> bool {
        /// `packages/web`
        const FOLDERS: &[&str] = &[
            "apps", "examples", "libs", "modules", "packages", "plugins", "projects", "services",
        ];
        let (Ok(inner), Some(folder)) = (path.strip_prefix(root), path.parent()) else {
            return false;
        };
        let mut npm = self.npm.borrow_mut();
        let read = || {
            let same = in_checkout_around(folder).filter(|_| !folder.exists());
            let start = same.as_deref().unwrap_or(folder);
            let mut around = start.ancestors();
            let nearest = around.find(|folder| folder.join("package.json").is_file())?;
            // As a folder of the checkout that `folder` is in.
            let depth = start.strip_prefix(nearest).ok()?.components().count();
            folder.ancestors().nth(depth).map(Path::to_path_buf)
        };
        let known = npm.entry(folder.to_path_buf()).or_insert_with(read);
        match known.as_deref().filter(|package| package.starts_with(root)) {
            Some(package) => package != root,
            None => {
                let mut parts = inner.iter().filter_map(|part| part.to_str());
                parts.next().is_some_and(|first| FOLDERS.contains(&first)) && parts.count() > 1
            }
        }
    }

    /// Whether a folder between `root` and the file at `path` has tests of its
    /// own: `packages/api/tests`.
    pub fn has_nearer_tests(&self, root: &Path, path: &Path) -> bool {
        const NAMES: &[&str] = &["__tests__", "spec", "test", "tests"];
        let mut with_tests = self.with_tests.borrow_mut();
        let mut has_tests = |folder: &Path| {
            let known = with_tests.entry(folder.to_path_buf());
            *known.or_insert_with(|| {
                let same = in_checkout_around(folder).filter(|_| !folder.exists());
                let folder = same.as_deref().unwrap_or(folder);
                NAMES.iter().any(|name| folder.join(name).is_dir())
            })
        };
        let folders = path.ancestors().skip(1);
        let mut between = folders.take_while(|folder| *folder != root && folder.starts_with(root));
        between.any(&mut has_tests)
    }

    /// Whether the project in `checkout` has a folder for a part of its code
    /// with this name: `web`, `packages/web`.
    pub fn has_folder(&self, checkout: &Path, name: &str) -> bool {
        const AROUND: &[&str] = &["", "apps", "crates", "libs", "packages", "services", "src"];
        let mut with = self.with_folders.borrow_mut();
        let known = with.entry(checkout.join(name));
        *known.or_insert_with(|| {
            let same = in_checkout_around(checkout).filter(|_| !checkout.exists());
            let checkout = same.as_deref().unwrap_or(checkout);
            let mut around = AROUND.iter();
            around.any(|around| checkout.join(around).join(name).is_dir())
        })
    }

    fn checkout(&self, folder: &Path) -> PathBuf {
        let known = self.made.iter().chain(&self.copied).chain([&self.here]);
        let around = known
            .filter(|checkout| is_inside(folder, checkout))
            .cloned()
            .chain(worktree_by_name(folder))
            .chain(repository(folder));
        innermost(around)
            .or_else(|| temporary(folder))
            .unwrap_or_else(|| self.top(folder))
    }

    /// For a folder that is in no repository, or in one that is gone: the
    /// first folder on the way to it from the user's home, or the second
    /// from the root. When that is still there, the first that is gone.
    fn top(&self, folder: &Path) -> PathBuf {
        let home = self.home.as_deref();
        let depth = match home.filter(|home| folder.starts_with(home)) {
            Some(home) => home.components().count() + 1,
            None => 3,
        };
        let mut ways: Vec<&Path> = folder.ancestors().collect();
        ways.truncate((ways.len() + 1).saturating_sub(depth));
        let gone = ways.iter().rev().find(|way| !way.exists());
        let top = gone.or(ways.last()).copied();
        top.unwrap_or(folder).to_path_buf()
    }

    /// `path` as a sentence names it: from the folder of the session's
    /// checkout when it is in there, and else in full.
    pub fn name_of(&self, path: &Path) -> String {
        let home = self.home.as_deref();
        let at_home = || home.and_then(|home| path.strip_prefix(home).ok());
        match path.strip_prefix(&self.here) {
            Ok(inner) => inner.display().to_string(),
            Err(_) => match at_home() {
                Some(inner) => format!("~/{}", inner.display()),
                None => path.display().to_string(),
            },
        }
    }

    /// Whether `checkout` is a repository or a worktree, as far as the disk
    /// and its name tell.
    pub fn is_repository(&self, checkout: &Path) -> bool {
        checkout.join(".git").exists() || worktree_by_name(checkout).as_deref() == Some(checkout)
    }

    /// `checkout`, unless that is the user's home folder and no project.
    pub fn project<'a>(&self, checkout: &'a Path) -> Option<&'a Path> {
        let is_home = self.home.as_deref() == Some(checkout);
        let is_one = !is_home || self.here == checkout || self.is_repository(checkout);
        is_one.then_some(checkout)
    }

    /// Whether `checkout` is a folder that is there, and no project as far as
    /// the disk tells: `~/bin`.
    pub fn is_loose(&self, checkout: &Path) -> bool {
        let is_one = self.here == checkout || self.is_copy(checkout);
        !is_one && !self.is_repository(checkout) && checkout.exists()
    }

    /// Whether nothing tells what was in `checkout`: it is gone, and was not
    /// in a temporary folder.
    pub fn is_unknown(&self, checkout: &Path) -> bool {
        !checkout.exists() && !self.is_repository(checkout) && temporary(checkout).is_none()
    }

    /// Whether the session made `checkout`: a worktree or a clone.
    pub fn is_made(&self, checkout: &Path) -> bool {
        self.made.iter().any(|made| made == checkout)
    }

    /// Whether what runs at `place` can be about `checkout` too: a folder
    /// above it that is no checkout of its own (`cd .. && ./test-all.sh`).
    pub fn is_around(&self, place: &Place, checkout: &Path) -> bool {
        let Ok(inner) = checkout.strip_prefix(&place.folder) else {
            return false;
        };
        let known = self.made.iter().chain([&self.here]);
        let mut names = inner.iter().filter_map(|name| name.to_str());
        let is_checkout = known.into_iter().any(|known| *known == place.checkout)
            || place.checkout.join(".git").exists()
            // `.claude/worktrees/fix` is in the checkout that it is made from.
            || names.next().is_some_and(holds_worktrees);
        !is_checkout
    }

    /// The folders that the session copied the work to, or a part of it.
    pub fn copies(&self) -> impl Iterator<Item = &Path> {
        self.copied.iter().map(PathBuf::as_path)
    }

    pub fn is_copy(&self, checkout: &Path) -> bool {
        self.copies().any(|copy| is_same(copy, checkout))
    }

    /// Whether the folder at `path` is a checkout of its own.
    pub fn is_checkout(&self, path: &Path) -> bool {
        let is_repository = || path.extension().is_none() && self.is_repository(path);
        self.here == path || self.is_copy(path) || self.is_made(path) || is_repository()
    }

    /// Whether what is copied to `checkout` is only a copy: it is a temporary
    /// folder, and no worktree or clone that the session made there.
    pub fn is_for_copies(&self, checkout: &Path) -> bool {
        self.is_for_trying(checkout) && !self.is_made(checkout)
    }

    /// Whether `checkout` is there to try something in: the session made it,
    /// or it is in a temporary folder.
    pub fn is_for_trying(&self, checkout: &Path) -> bool {
        let is_one =
            || self.is_made(checkout) || self.is_temporary(checkout) || self.is_copy(checkout);
        self.here != checkout && is_one()
    }

    pub fn is_temporary(&self, checkout: &Path) -> bool {
        temporary(checkout).is_some()
    }
}

fn innermost(checkouts: impl Iterator<Item = PathBuf>) -> Option<PathBuf> {
    checkouts.max_by_key(|checkout| checkout.components().count())
}

/// The git repository or worktree on disk that holds `folder`.
fn repository(folder: &Path) -> Option<PathBuf> {
    let root = git_root(folder)?;
    // `.git` of a submodule: `gitdir: ../.git/modules/lib`.
    let is_submodule = std::fs::read_to_string(root.join(".git"))
        .is_ok_and(|text| text.starts_with("gitdir:") && text.contains("/modules/"));
    match root.parent().filter(|_| is_submodule) {
        Some(around) => repository(around).or(Some(root)),
        None => Some(root),
    }
}

/// The worktree that `folder` is in, by the names that tools give them:
/// `.claude/worktrees/<name>`, `.worktrees/<name>`. Any other
/// `worktrees/<name>` is one when it is gone, and so is `.wt/<name>` in a
/// repository: what is there shows itself.
fn worktree_by_name(folder: &Path) -> Option<PathBuf> {
    let parts: Vec<_> = folder.components().collect();
    let up_to = |end: usize| parts[..end].iter().collect::<PathBuf>();
    let mut all = 0..parts.len().checked_sub(1)?;
    let is = |at: usize, name: &str| parts[at].as_os_str() == name;
    let is_gone = |at: usize| !up_to(at + 2).exists();
    let by_name = |at: &usize| {
        let is_of_claude = *at > 0 && is(at - 1, ".claude");
        is(*at, ".worktrees") || (is(*at, "worktrees") && (is_of_claude || is_gone(*at)))
    };
    let in_hidden = |at: &usize| {
        let name = parts[*at].as_os_str().to_string_lossy();
        name.starts_with('.') && up_to(*at).join(".git").exists() && is_gone(*at)
    };
    let named = all.clone().rev().find(by_name);
    let at = named.or_else(|| all.find(in_hidden))?;
    Some(up_to(at + 2))
}

/// Whether a folder with this name in a checkout is a place for worktrees.
fn holds_worktrees(name: &str) -> bool {
    name.starts_with('.') || name == "worktrees"
}

/// The folder that `folder`, in `.claude/worktrees/fix`, is a copy of.
fn in_checkout_around(folder: &Path) -> Option<PathBuf> {
    let worktree = worktree_by_name(folder)?;
    let mut around = worktree.ancestors().skip(1);
    let is_for_them = |folder: &&Path| {
        let name = folder.file_name().and_then(|name| name.to_str());
        name.is_some_and(holds_worktrees)
    };
    let checkout = around.find(|folder| !is_for_them(folder))?;
    Some(checkout.join(folder.strip_prefix(&worktree).ok()?))
}

/// The folder in a temporary folder that `folder` is in, or the temporary
/// folder itself.
fn temporary(folder: &Path) -> Option<PathBuf> {
    // Asked for each change.
    static FOLDERS: LazyLock<Vec<PathBuf>> = LazyLock::new(|| {
        let own = std::env::temp_dir();
        let own = [real_path(&own), own].into_iter();
        let own = own.filter(|temp| temp.as_os_str().len() > 1);
        let known = [
            "/tmp",
            "/private/tmp",
            "/var/tmp",
            "/private/var/tmp",
            "/var/folders",
            "/private/var/folders",
        ];
        own.chain(known.map(PathBuf::from)).collect()
    });
    let temp = FOLDERS.iter().find(|temp| is_inside(folder, temp))?;
    let inner = folder.strip_prefix(temp).ok()?.components().next();
    Some(inner.map_or_else(|| temp.to_path_buf(), |inner| temp.join(inner)))
}

fn manifest_of(folder: &Path) -> Manifest {
    let mut texts = folder
        .ancestors()
        .filter_map(|folder| std::fs::read_to_string(folder.join("Cargo.toml")).ok());
    let Some(nearest) = texts.next() else {
        return Manifest::Unknown;
    };
    let is_workspace = |text: &str| value_in(text, "workspace", "members").is_some();
    let is_other = |text: &str| {
        // `[workspace]` with no members is one of its own.
        let has_table = text.lines().any(|line| line.trim() == "[workspace]");
        value_in(text, "workspace", "default-members").is_some()
            || (has_table && !is_workspace(text))
    };
    match value_in(&nearest, "package", "name") {
        _ if is_other(&nearest) => Manifest::Unknown,
        None if is_workspace(&nearest) => Manifest::Workspace,
        None => Manifest::Unknown,
        Some(name) if is_workspace(&nearest) || texts.any(|text| is_workspace(&text)) => {
            Manifest::Package(name)
        }
        Some(_) => Manifest::Alone,
    }
}

/// The value of `key` in a table of a TOML file, without its quotes. Of one
/// that goes on in the next lines, the start.
fn value_in(text: &str, table: &str, key: &str) -> Option<String> {
    let mut lines = text.lines().map(str::trim);
    lines.find(|line| line.strip_prefix('[') == Some(&format!("{table}]")))?;
    let mut own = lines.take_while(|line| !line.starts_with('['));
    own.find_map(|line| {
        let (name, value) = line.split_once('=')?;
        let value = value.split('#').next().unwrap_or(value).trim();
        (name.trim() == key).then(|| value.trim_matches(['"', '\'']).to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_checkout_that_is_gone_is_told_by_its_path() {
        let made = vec![PathBuf::from("/work/base"), PathBuf::from("/work/app/copy")];
        let home = Path::new("/Users/me");
        let places = Places::new(Some(Path::new("/work/app")), Some(home), made);
        for (folder, expected) in [
            ("/work/app", "/work/app"),
            ("/work/app/web/src", "/work/app"),
            ("/work/app/web/../../base", "/work/base"),
            // Made by the session.
            ("/work/base/web", "/work/base"),
            ("/work/app/copy/src", "/work/app/copy"),
            // Made by a tool.
            (
                "/work/app/.claude/worktrees/fix/src",
                "/work/app/.claude/worktrees/fix",
            ),
            ("/work/app/.worktrees/fix", "/work/app/.worktrees/fix"),
            (
                "/Users/me/.codex/worktrees/1a2b/app",
                "/Users/me/.codex/worktrees/1a2b",
            ),
            ("/tmp/base/web", "/tmp/base"),
            ("/tmp", "/tmp"),
            // Nothing on disk tells what it was.
            ("/work/other/web", "/work/other"),
            ("/Users/me/code/lib/src", "/Users/me/code"),
            ("/Users/me", "/Users/me"),
        ] {
            let found = places.look_up(Path::new(folder)).checkout;
            // `/tmp` is a link on macOS.
            assert_eq!(found, real_path(Path::new(expected)), "{folder}");
        }
        let is_for_trying = |checkout: &str| places.is_for_trying(Path::new(checkout));
        assert!(is_for_trying("/work/base") && is_for_trying("/tmp/base"));
        assert!(!is_for_trying("/work/app") && !is_for_trying("/work/lib"));
        // What a folder that is no checkout holds.
        let is_around = |places: &Places, folder: &str, checkout: &str| {
            places.is_around(&places.look_up(Path::new(folder)), Path::new(checkout))
        };
        assert!(is_around(&places, "/work", "/work/app"));
        assert!(!is_around(&places, "/work/other", "/work/app"));
        assert!(!is_around(&places, "/work/app", "/work/app/copy"));
        assert!(!is_around(&places, "/work/lib", "/work/lib/.worktrees/a"));
        // A session in a temporary folder.
        let places = Places::new(Some(Path::new("/tmp/app")), None, Vec::new());
        let found = places.look_up(Path::new("/tmp/app/web")).checkout;
        assert_eq!(found, real_path(Path::new("/tmp/app")));
        assert!(!places.is_for_trying(&found));
        // The first folder that is gone, below one that is there.
        let places = Places::new(Some(Path::new("/work/app")), None, Vec::new());
        let gone = Path::new("/usr/share/c9watch-gone");
        assert_eq!(places.look_up(&gone.join("web/src")).checkout, gone);
        assert!(places.is_unknown(gone) && !places.is_unknown(Path::new("/usr/share")));
        assert!(!places.is_unknown(Path::new("/tmp/c9watch-gone")));
        // One in a worktree that is gone by now.
        let gone = Path::new("/work/app/.claude/worktrees/fix");
        assert_eq!(Places::new(Some(gone), None, Vec::new()).here(), gone);
    }

    /// `cp -r files to`
    #[test]
    fn where_a_copy_of_the_work_is() {
        for (files, to, expected) in [
            ("/work/app", "/work/try", Some("/work/try")),
            ("/work/app/src", "/work/try", Some("/work/try")),
            ("/work/app/src", "/work/try/src", Some("/work/try")),
            (
                "/work/app/libs/web",
                "/work/try/libs/web",
                Some("/work/try"),
            ),
            ("/work/app/libs/web", "/work/try/web", Some("/work/try/web")),
            // A file, or what a build made.
            ("/work/app/src/a.ts", "/work/try", None),
            ("/work/app/dist", "/work/try", None),
            // Nothing of the project.
            ("/work/lib/src", "/work/try", None),
            // In a checkout, or around one.
            ("/work/app/src", "/work/app/old", None),
            ("/work/app/src", "/work/base/src", None),
            ("/work/app", "/work", None),
            ("/work/app", "/Users/me", None),
        ] {
            let made = vec![PathBuf::from("/work/base")];
            let home = Some(Path::new("/Users/me"));
            let mut places = Places::new(Some(Path::new("/work/app")), home, made);
            places.add_copy(&[PathBuf::from(files)], Path::new(to));
            let copy = places.copies().next();
            assert_eq!(copy, expected.map(Path::new), "{files} {to}");
            if let Some(copy) = expected.map(Path::new) {
                let inner = places.look_up(&copy.join("src")).checkout;
                assert_eq!(inner, copy);
                assert!(places.is_checkout(copy) && places.is_for_trying(copy));
                assert!(!places.is_checkout(&copy.join("src")));
            }
        }
    }

    #[test]
    fn what_is_in_a_project() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("app");
        for path in [
            "package.json",
            "web/package.json",
            "web/src/a.ts",
            "src/a.ts",
            "api/tests/test_a.py",
            "api/login/a.py",
            "crates/core/src/a.rs",
            ".worktrees/kept/web/src/a.ts",
        ] {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "{}").unwrap();
        }
        let settings = "[pytest]\ntestpaths = tests\n";
        std::fs::write(root.join("api/pytest.ini"), settings).unwrap();
        let places = Places::new(Some(&root), None, Vec::new());
        // `fix` is gone.
        for root in [root.clone(), root.join(".worktrees/fix")] {
            let is_in_package = |path: &str| places.is_in_package_of(&root, &root.join(path));
            assert!(is_in_package("web/src/a.ts"));
            assert!(!is_in_package("src/a.ts") && !is_in_package("package.json"));
            let has_tests = |path: &str| places.has_nearer_tests(&root, &root.join(path));
            assert!(has_tests("api/a.py") && has_tests("api/login/a.py"));
            assert!(!has_tests("web/src/a.ts") && !has_tests("a.py"));
            assert!(places.has_folder(&root, "web") && places.has_folder(&root, "core"));
            assert!(!places.has_folder(&root, "cards"));
            let usual = |folder: &str| places.usual_of_pytest(&root.join(folder));
            assert_ne!(usual("api"), usual("web"));
            assert_eq!(usual("web"), usual("src"));
        }
        // Without files on the disk, by the usual names of folders.
        let gone = Path::new("/work/app");
        let is_in_package = |path: &str| places.is_in_package_of(gone, &gone.join(path));
        assert!(is_in_package("packages/web/a.ts") && is_in_package("apps/web/src/a.ts"));
        assert!(!is_in_package("src/web/a.ts") && !is_in_package("packages/a.ts"));
    }

    #[test]
    fn what_cargo_tests_in_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let write = |path: &str, text: &str| {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write(
            "app/Cargo.toml",
            "[package]\nname = \"app\" # the app\nversion = \"1.0.0\"\n\n\
             [workspace]\nmembers = [\n    \"core\",\n]\n",
        );
        write("app/core/Cargo.toml", "[package]\nname = \"app-core\"\n");
        write(
            "app/fuzz/Cargo.toml",
            "[package]\nname = \"fuzz\"\n\n[workspace]\n",
        );
        write("all/Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n");
        write("all/crates/a/Cargo.toml", "[package]\nname = \"a\"\n");
        write(
            "some/Cargo.toml",
            "[workspace]\nmembers = [\"a\", \"b\"]\ndefault-members = [\"a\"]\n",
        );
        write(
            "one/Cargo.toml",
            "[lib]\nname = \"x\"\n[package]\nname = 'one'\n",
        );
        let places = Places::new(None, None, Vec::new());
        for (folder, expected) in [
            ("app", Manifest::Package("app".to_string())),
            ("app/src/bin", Manifest::Package("app".to_string())),
            ("app/core/src", Manifest::Package("app-core".to_string())),
            ("app/fuzz", Manifest::Unknown),
            ("all", Manifest::Workspace),
            ("all/crates/a", Manifest::Package("a".to_string())),
            ("some", Manifest::Unknown),
            ("one/src", Manifest::Alone),
            ("none", Manifest::Unknown),
            // A worktree that is gone, of this project.
            (
                "app/.worktrees/fix/core/src",
                Manifest::Package("app-core".to_string()),
            ),
            ("all/.claude/worktrees/fix", Manifest::Workspace),
        ] {
            let found = places.manifest(&dir.path().join(folder));
            assert_eq!(found, expected, "{folder}");
        }
    }
}
