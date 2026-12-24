//! In which checkouts a session worked, and how the work goes from one to
//! another, for [`super::review_work`].
//!
//! A worktree is made to do something in it, and what was done there comes to
//! another checkout: `git merge fix`. When no tests ran on it before, those
//! that run there after that are enough ([`Reader::bring`]). The command has to
//! name the worktree or its branch: which of several was merged is not known
//! otherwise.
//!
//! Subagents can have a worktree of their own. What they wrote there is a part
//! of the work too: the tests have to pass on it, there or where it came to
//! ([`Reader::own_checkouts`]).

use super::super::shell_edits::From;
use super::undone::Versions;
use super::{At, Change, Kind, Place, Ran, Reader, When};
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// When the work came to a checkout that it was not done in, as places in the
/// record. After `git merge fix` in the repository, what a worktree has is
/// there too.
#[derive(Default)]
pub(super) struct Arrival {
    /// `git pull`, `git checkout fix`: it can have.
    pub possible: Option<At>,
    /// `git merge fix`
    pub sure: Option<At>,
}

/// The branches that are known to be in each checkout.
pub(super) struct Branches(HashMap<PathBuf, Vec<String>>);

/// What a command brings from another checkout, which its text names.
#[derive(Debug, Clone, Copy)]
pub(super) enum Brought<'a> {
    /// What was committed there: `git merge fix`.
    Commits,
    /// What the last commit there has: `git cherry-pick fix`.
    LastCommit,
    /// Also what was not committed: `git -C ../fix diff | git apply`.
    Changes,
    /// What was committed of these files or folders, by where they are now:
    /// `git checkout fix -- src/a.ts`.
    Files(&'a [PathBuf]),
}

impl Branches {
    /// Those of the checkouts that `subagents` had for themselves.
    pub fn of(subagents: &[PathBuf]) -> Self {
        let own = subagents.iter().map(|checkout| {
            let name = checkout.file_name().and_then(OsStr::to_str);
            // That is how Claude Code calls it.
            let is_made = is_made_by_claude(checkout);
            let branch = name.filter(|_| is_made);
            let branch = branch.map(|name| format!("worktree-{name}"));
            (checkout.clone(), branch.into_iter().collect())
        });
        Self(own.collect())
    }

    /// The session made the checkout, or a branch in it.
    pub fn add(&mut self, checkout: &Path, branch: Option<&str>) {
        let of_checkout = self.0.entry(checkout.to_path_buf()).or_default();
        of_checkout.extend(branch.map(str::to_string));
    }

    /// The checkouts but `here` that `command` names, by their folder or a
    /// branch.
    fn named_in(&self, command: &str, here: &Path) -> Vec<PathBuf> {
        let others = self.0.iter().filter(|(checkout, _)| *checkout != here);
        let named = others.filter(|(checkout, branches)| {
            let folder = checkout.file_name().and_then(OsStr::to_str);
            branches.iter().any(|branch| names_branch(command, branch))
                || folder.is_some_and(|folder| names_folder(command, folder))
        });
        named.map(|(checkout, _)| checkout.clone()).collect()
    }
}

/// Whether Claude Code made the worktree, for a subagent or a session.
pub(super) fn is_made_by_claude(checkout: &Path) -> bool {
    let around = checkout.parent();
    around.is_some_and(|around| around.ends_with(".claude/worktrees"))
}

/// The texts before and after each place in `command` that has `name`.
fn around<'a>(command: &'a str, name: &'a str) -> impl Iterator<Item = (&'a str, &'a str)> {
    let places = command.match_indices(name).filter(|_| !name.is_empty());
    places.map(|(at, name)| (&command[..at], &command[at + name.len()..]))
}

fn is_of_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_')
}

/// `git merge fix`, `git diff main...fix`, `git merge origin/fix`
fn names_branch(command: &str, branch: &str) -> bool {
    around(command, branch).any(|(before, after)| {
        let is_start = !before.ends_with(|c: char| is_of_name(c) || c == '/');
        (is_start || before.ends_with("origin/"))
            && !after.starts_with(|c: char| is_of_name(c) || c == '/')
    })
}

/// `cd ../app-fix && …`, `git -C .claude/worktrees/agent-a1 diff`
fn names_folder(command: &str, folder: &str) -> bool {
    around(command, folder).any(|(before, after)| {
        let is_end = !after.starts_with(|c: char| is_of_name(c) || c == '.');
        before.ends_with('/') && is_end
    })
}

impl Change {
    /// Whether it came to another checkout after `when`.
    pub(super) fn came_after(&self, when: When) -> bool {
        self.came.iter().any(|(at, _)| *at > when.order())
    }

    /// Whether git has it in a commit of its checkout `own`.
    fn is_committed(&self, own: &Path, versions: &Versions) -> bool {
        let path = self.is_about();
        let is_commit = matches!(self.kind, Kind::Merged { .. } | Kind::FromGit);
        if is_commit && path.is_none() {
            return true;
        }
        let since = versions.since(own, path.unwrap_or(own), From::Head);
        since.is_some_and(|since| self.when.order() < since.order())
    }
}

impl Reader<'_> {
    /// `command`, which does this in the checkout `to`, brought changes from
    /// the checkouts that it names.
    pub(super) fn bring(&mut self, when: When, command: &str, to: Option<&Path>, brought: Brought) {
        let Some(to) = to else {
            return;
        };
        let at = (when.order(), to.to_path_buf());
        for from in self.branches.named_in(command, to) {
            let versions = &self.versions;
            let is_there = |place: &Option<Place>| {
                let place = place.as_ref();
                place.is_some_and(|place| place.checkout == from)
            };
            let is_in = |change: &Change, files: &[PathBuf]| {
                let path = change.path.as_deref();
                files.iter().any(|file| {
                    let own = file.strip_prefix(to).ok().map(|inner| from.join(inner));
                    own.zip(path)
                        .is_some_and(|(own, path)| path.starts_with(own))
                })
            };
            let is_brought = |change: &Change| match brought {
                Brought::Changes => true,
                Brought::Commits => change.is_committed(&from, versions),
                Brought::LastCommit => {
                    versions.is_first_commit(&from) && change.is_committed(&from, versions)
                }
                Brought::Files(files) => {
                    is_in(change, files) && change.is_committed(&from, versions)
                }
            };
            let own = self.changes.iter_mut();
            for change in own.filter(|change| is_there(&change.place) && is_brought(change)) {
                change.came.push(at.clone());
            }
            if matches!(brought, Brought::Files(_)) {
                continue;
            }
            for run in self.runs.iter_mut().filter(|run| is_there(&run.place)) {
                run.came.push(at.clone());
            }
        }
    }

    /// `cp ../fix/src/a.ts src/a.ts`: these files or folders, some of which can
    /// be in other checkouts, are at `to` too.
    pub(super) fn bring_files(&mut self, when: When, files: &[PathBuf], to: &Path) {
        let to = self.place_at(to).checkout;
        for change in &mut self.changes {
            let own = change.place.as_ref().map(|place| &place.checkout);
            let path = change.path.as_deref().filter(|_| own != Some(&to));
            if path.is_some_and(|path| files.iter().any(|file| path.starts_with(file))) {
                change.came.push((when.order(), to.clone()));
            }
        }
    }

    /// git put other versions of all files in the checkout `to`. What came
    /// there can be gone. `is_kept`: what was committed there is not.
    pub(super) fn forget_brought(&mut self, to: Option<&Path>, is_kept: bool) {
        let commit = to.and_then(|to| self.versions.last_commit(to));
        let commit = commit.filter(|_| is_kept).map(When::order);
        let is_left = |(at, there): &(At, PathBuf)| {
            to.is_some_and(|to| there != to) || commit.is_some_and(|commit| *at < commit)
        };
        for change in &mut self.changes {
            change.came.retain(is_left);
        }
        for run in &mut self.runs {
            run.came.retain(is_left);
        }
    }

    /// When the work, which was done in `checkouts`, came to others.
    pub(super) fn arrivals(&self, checkouts: &HashSet<PathBuf>) -> HashMap<PathBuf, Arrival> {
        let mut arrivals: HashMap<PathBuf, Arrival> = HashMap::new();
        let mut has_work = false;
        for change in &self.changes {
            let Some(Place { checkout, .. }) = &change.place else {
                continue;
            };
            if checkouts.contains(checkout) {
                has_work |= change.kind == Kind::Own;
                continue;
            }
            let is_sure = match change.kind {
                Kind::Merged { .. } if has_work => true,
                // An older version is checked out to see how the tests did.
                Kind::FromGit if has_work && !self.places.is_for_trying(checkout) => false,
                _ => continue,
            };
            let arrival = arrivals.entry(checkout.clone()).or_default();
            let at = match is_sure {
                true => &mut arrival.sure,
                false => &mut arrival.possible,
            };
            at.get_or_insert(change.when.order());
        }
        arrivals
    }

    /// The checkouts that subagents had for themselves, with changes of theirs
    /// that are left, and that are none of `checkouts`.
    pub(super) fn own_checkouts(&self, checkouts: &HashSet<PathBuf>) -> HashSet<PathBuf> {
        let is_left = |change: &Change, checkout: &Path| {
            let dropped = self.dropped.get(checkout);
            change.kind == Kind::Own
                && !change.is_minor
                && dropped.is_none_or(|at| at.order() < change.when.order())
        };
        let own: HashSet<&PathBuf> = self.record.checkouts.iter().collect();
        let changed = self.changes.iter().filter_map(|change| {
            let checkout = &change.place.as_ref()?.checkout;
            let is_own = own.contains(checkout) && !checkouts.contains(checkout);
            (is_own && is_left(change, checkout)).then(|| checkout.clone())
        });
        changed.collect()
    }

    /// The checkouts that the session worked on: where it wrote files, and
    /// if nothing ran there, also where something did. A subagent's own
    /// worktree is not among them.
    pub(super) fn worked_on(&self) -> HashSet<PathBuf> {
        let here = self.places.here();
        // What a subagent did in a worktree of its own.
        let is_apart = |seq: u32, checkout: &Path| {
            let folder = self.record.folders.get(&seq);
            let own = folder.map(|folder| self.places.look_up(folder).checkout);
            self.record.elsewhere.contains(&seq) && own.is_none_or(|own| own == checkout)
        };
        let of = |when: &When, place: &Option<Place>| {
            let checkout = place.as_ref().map(|place| place.checkout.clone());
            checkout.filter(|checkout| !is_apart(when.seq, checkout))
        };
        let runs = self.runs.iter();
        let ran: HashSet<PathBuf> = runs.filter_map(|run| of(&run.when, &run.place)).collect();
        let written = |is_one: &dyn Fn(&Change, &Path) -> bool| -> HashSet<PathBuf> {
            let changes = self.changes.iter();
            changes
                .filter(|change| change.kind == Kind::Own)
                .filter_map(|change| Some((change, of(&change.when, &change.place)?)))
                .filter(|(change, checkout)| is_one(change, checkout))
                .map(|(_, checkout)| checkout)
                .collect()
        };
        // Code that a command wrote in another repository.
        let is_work = |change: &Change, checkout: &Path| {
            let is_tried = self.places.is_for_trying(checkout);
            change.is_of_code() && self.places.is_repository(checkout) && !is_tried
        };
        let mut found = written(&|change, checkout| {
            change.file.is_some() || checkout == here || is_work(change, checkout)
        });
        if found.is_empty() {
            let is_tried = |checkout: &Path| self.places.is_for_trying(checkout);
            found = written(&|_, checkout| ran.contains(checkout) && !is_tried(checkout));
        }
        if found.is_empty() {
            found = written(&|_, checkout| ran.contains(checkout));
        }
        if found.is_empty() {
            let is_made = |checkout: &Path| self.places.is_made(checkout);
            found = written(&|change, checkout| change.is_of_code() && is_made(checkout));
        }
        let is_around = |run: &Ran| {
            let place = run.place.as_ref();
            place.is_some_and(|place| found.iter().any(|work| self.places.is_around(place, work)))
        };
        if found.is_disjoint(&ran) && !self.runs.iter().any(is_around) {
            if ran.is_empty() || ran.contains(here) {
                found.insert(here.to_path_buf());
            } else {
                found.extend(ran);
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_checkouts_that_a_command_names() {
        let agent = PathBuf::from("/repo/app/.claude/worktrees/agent-a1");
        let mut branches = Branches::of(&[agent.clone(), PathBuf::from("/other/lib")]);
        let fix = Path::new("/repo/app-fix");
        branches.add(fix, Some("fix"));
        branches.add(Path::new("/repo/app"), Some("main"));
        let named = |command: &str| {
            let mut named = branches.named_in(command, Path::new("/repo/app"));
            named.sort();
            named
        };
        for command in [
            "git merge worktree-agent-a1",
            "for a in a1 b2; do git merge worktree-agent-$a; done; ls .claude/worktrees/agent-a1",
            "git -C .claude/worktrees/agent-a1 diff | git apply",
            "cd /repo/app/.claude/worktrees/agent-a1 && git diff",
        ] {
            assert_eq!(named(command), std::slice::from_ref(&agent), "{command}");
        }
        for command in [
            "git merge fix",
            "git merge origin/fix",
            "git diff main...fix | git apply",
            "git show fix:src/a.ts > src/a.ts",
            "cp ../app-fix/src/a.ts src/a.ts",
        ] {
            assert_eq!(named(command), [fix], "{command}");
        }
        for command in [
            "git merge fix-2",
            "git merge hotfix",
            "git merge feat/fix",
            "git merge main",
            "git merge worktree-agent-a12",
            "cp src/fix/a.ts src/a.ts",
            "ls ../app-fix.bak",
        ] {
            assert_eq!(named(command), Vec::<PathBuf>::new(), "{command}");
        }
    }
}
