//! In which checkouts a session worked, and how the work goes from one to
//! another, for [`super::review_work`].
//!
//! A worktree is made to do something in it, and what was done there comes to
//! another checkout: `git merge fix`. When no tests ran on it before, those
//! that run there after that are enough ([`Reader::bring`]). The command has to
//! name the worktree or its branch: which of several was merged is not known
//! otherwise.
//!
//! What came is from then on a change of the files in the other checkout, like
//! one that was made there ([`Origin`]): the tests have to be about it, and it
//! can be put away or changed back. Then it did not come.
//!
//! Subagents can have a worktree of their own. What they wrote there is a part
//! of the work too: the tests have to pass on it, there or where it came to
//! ([`Reader::own_checkouts`]).

use super::super::review::{is_inside, is_same};
use super::super::shell_edits::From;
use super::copies::is_written_over;
use super::lost_tests::{Removed, TestChange};
use super::undone::Versions;
use super::{At, Change, Kind, Place, Ran, Reader, When};
use std::collections::{BTreeMap, HashMap, HashSet};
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
pub(super) struct Branches(BTreeMap<PathBuf, Vec<String>>);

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
    /// Also what was not committed of them: `git -C ../fix diff -- src/a.ts |
    /// git apply`.
    ChangesOf(&'a [PathBuf]),
}

/// How work comes to a checkout.
#[derive(Debug, Clone, Copy)]
pub(super) struct Way<'a> {
    pub when: When,
    /// The command, as the card shows it.
    pub shown: &'a str,
    pub brought: Brought<'a>,
    /// The files are then just as they are where they come from.
    pub as_is: bool,
    pub kept: Kept,
}

/// Where git has what came to a checkout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Kept {
    /// Nowhere: `git apply`, `cp`.
    No,
    /// In the index: `git merge --squash`, `git checkout fix -- src`.
    Staged,
    /// In a commit: `git merge fix`.
    Committed,
}

/// Where a change comes from that was made in another checkout.
#[derive(Debug, Clone)]
pub(super) struct Origin {
    /// The file there.
    pub path: PathBuf,
    kept: Kept,
}

/// What came of one file.
struct Arriving {
    path: PathBuf,
    /// Where it is now.
    to: PathBuf,
    removed: Option<Removed>,
    tests: TestChange,
    is_minor: bool,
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
        let others = self.0.iter();
        let others = others.filter(|(checkout, _)| !is_same(checkout, here));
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

/// `git merge fix`, `git diff main...fix`, `git merge origin/fix`. Not `git
/// merge fix~1`, which leaves something out.
fn names_branch(command: &str, branch: &str) -> bool {
    around(command, branch).any(|(before, after)| {
        let is_start = !before.ends_with(|c: char| is_of_name(c) || c == '/');
        (is_start || before.ends_with("origin/"))
            && !after.starts_with(|c: char| is_of_name(c) || matches!(c, '/' | '~' | '^'))
    })
}

/// `cd ../app-fix && …`, `git -C .claude/worktrees/agent-a1 diff`
fn names_folder(command: &str, folder: &str) -> bool {
    around(command, folder).any(|(before, after)| {
        let is_end = !after.starts_with(|c: char| is_of_name(c) || c == '.');
        before.ends_with('/') && is_end
    })
}

/// Whether `cp from to` puts what was at `path` at `there`.
fn is_copied_to(path: &Path, from: &Path, to: &Path, there: &Path) -> bool {
    let Ok(inner) = path.strip_prefix(from) else {
        return false;
    };
    // `to` is a folder that is there, or what `from` is called there.
    let inside = from.file_name().map(|name| to.join(name));
    let ways = inside.into_iter().chain([to.to_path_buf()]);
    ways.map(|way| match inner.as_os_str().is_empty() {
        true => way,
        false => way.join(inner),
    })
    .any(|way| is_same(&way, there))
}

impl Change {
    /// Whether it came from another checkout, and git has no commit of it here.
    pub(super) fn is_uncommitted(&self) -> bool {
        let origin = self.origin.as_ref();
        origin.is_some_and(|origin| origin.kept != Kept::Committed)
    }

    /// Whether it came to the checkout `there`.
    fn has_come_to(&self, there: &Path) -> bool {
        self.came.iter().any(|(_, to)| is_same(to, there))
    }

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
    pub(super) fn bring(&mut self, command: &str, to: Option<&Path>, way: Way) {
        let Some(to) = to else {
            return;
        };
        let brought = way.brought;
        let is_first = !self.arrived.contains(to);
        let at = (way.when.order(), to.to_path_buf());
        for from in self.branches.named_in(command, to) {
            let versions = &self.versions;
            let is_there = |place: &Option<Place>| {
                let place = place.as_ref();
                place.is_some_and(|place| is_same(&place.checkout, &from))
            };
            let is_in = |change: &Change, files: &[PathBuf]| {
                let path = change.path.as_deref();
                files.iter().any(|file| {
                    let own = file.strip_prefix(to).ok().map(|inner| from.join(inner));
                    own.zip(path)
                        .is_some_and(|(own, path)| is_inside(path, &own))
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
                Brought::ChangesOf(files) => is_in(change, files),
            };
            let own = self.changes.iter_mut().filter(|change| {
                let is_new = is_first || !change.has_come_to(to);
                is_there(&change.place) && is_new && is_brought(change)
            });
            let arriving = arriving(own, &at, |path| {
                let inner = path.strip_prefix(&from).ok()?;
                Some(to.join(inner))
            });
            self.arrive(way, arriving);
            self.arrived.insert(to.to_path_buf());
            if matches!(brought, Brought::Files(_) | Brought::ChangesOf(_)) {
                continue;
            }
            for run in self.runs.iter_mut().filter(|run| is_there(&run.place)) {
                run.came.push(at.clone());
            }
        }
    }

    /// `cp ../fix/src/a.ts src/a.ts`: these files or folders, some of which can
    /// be in other checkouts, are at `to` too.
    pub(super) fn bring_files(&mut self, when: When, files: &[PathBuf], to: &Path, shown: &str) {
        let there = self.place_at(to).checkout;
        let is_first = !self.arrived.contains(&there);
        let at = (when.order(), there.clone());
        let copied = &self.copied;
        let is_copied = |change: &&mut Change| {
            let own = change.place.as_ref().map(|place| &place.checkout);
            let (Some(own), Some(path)) = (own, change.path.as_deref()) else {
                return false;
            };
            let is_there = is_same(own, &there) || (!is_first && change.has_come_to(&there));
            let is_one = !is_there && files.iter().any(|file| is_inside(path, file));
            if !is_one || is_written_over(change, copied) {
                return false;
            }
            // Under the name that it has in the other checkout.
            let moved = path.strip_prefix(own).map(|inner| there.join(inner));
            let mut files = files.iter();
            change.removed.is_none()
                && moved.is_ok_and(|moved| files.any(|file| is_copied_to(path, file, to, &moved)))
        };
        let places = &self.places;
        let own = self.changes.iter_mut().filter(is_copied);
        let arriving = arriving(own, &at, |path| {
            let own = places.look_up(path.parent().unwrap_or(path)).checkout;
            Some(there.join(path.strip_prefix(own).ok()?))
        });
        let way = Way {
            when,
            shown,
            brought: Brought::Changes,
            as_is: false,
            kept: Kept::No,
        };
        self.arrive(way, arriving);
        self.arrived.insert(there);
    }

    /// Adds what came to the changes of the checkout that it is in now.
    fn arrive(&mut self, way: Way, files: Vec<Arriving>) {
        for file in files {
            let place = self.place_of(&file.to);
            let (mut removed, mut tests) = (file.removed, file.tests);
            if removed.is_some() {
                let (own, gone) = self.take_away(&file.to, false);
                (removed, tests) = (Some(own), tests.and(gone));
            } else {
                self.tests_came(way.when, &file.path, &file.to);
            }
            self.seen.insert(file.to.clone());
            self.versions.forget_copy(&file.to);
            if way.kept != Kept::Committed {
                self.uncommitted.insert(place.checkout.clone());
            }
            let as_is = way.as_is;
            self.change(
                way.when,
                Some(place),
                Kind::Merged { as_is },
                way.shown.to_string(),
            );
            if let Some(change) = self.changes.last_mut() {
                change.path = Some(file.to);
                change.removed = removed;
                change.tests = tests;
                change.is_minor = file.is_minor;
                change.origin = Some(Origin {
                    path: file.path,
                    kept: way.kept,
                });
            }
        }
    }

    /// git put other versions of the files at `path` in the checkout `to`,
    /// or, without it, of all files there. What came there can be gone.
    /// `from`: where git has what is there now.
    pub(super) fn forget_brought(
        &mut self,
        when: When,
        to: Option<&Path>,
        path: Option<&Path>,
        from: From,
    ) {
        let commit = to.and_then(|to| self.versions.last_commit(to));
        let commit = commit.filter(|_| from != From::Other).map(When::order);
        let is_left = |(at, there): &(At, PathBuf)| {
            to.is_some_and(|to| there != to) || commit.is_some_and(|commit| *at < commit)
        };
        let versions = &self.versions;
        let is_kept = |change: &Change, origin: &Origin| {
            let is_there = match from {
                From::Index => origin.kept >= Kept::Staged,
                From::Head => origin.kept == Kept::Committed,
                From::Other => false,
            };
            let own = to.zip(change.path.as_deref());
            let since = own.and_then(|(to, path)| versions.since(to, path, from));
            is_there || since.is_some_and(|since| since.order() > change.when.order())
        };
        let mut gone = Vec::new();
        for (index, change) in self.changes.iter().enumerate() {
            let Some(origin) = &change.origin else {
                continue;
            };
            let own = change.place.as_ref().map(|place| place.checkout.as_path());
            let is_there = |to: &Path| own.is_none_or(|own| own == to);
            let is_it = |path: &Path| {
                change
                    .path
                    .as_deref()
                    .is_some_and(|own| is_inside(own, path))
            };
            let is_about = to.is_none_or(is_there) && path.is_none_or(is_it);
            if is_about && !is_kept(change, origin) {
                gone.push(index);
            }
        }
        let mut went: HashSet<(At, PathBuf)> = HashSet::new();
        for index in gone {
            let change = &mut self.changes[index];
            change.turn(false, when, false);
            let origin = change.origin.as_ref();
            went.extend(origin.map(|origin| (change.when.order(), origin.path.clone())));
        }
        for change in self.changes.iter_mut().filter(|_| !went.is_empty()) {
            if let Some(path) = change.path.clone().filter(|_| !change.came.is_empty()) {
                change
                    .came
                    .retain(|(at, _)| !went.contains(&(*at, path.clone())));
            }
        }
        if path.is_some() {
            return;
        }
        for change in self
            .changes
            .iter_mut()
            .filter(|change| change.path.is_none())
        {
            change.came.retain(is_left);
        }
        for run in &mut self.runs {
            run.came.retain(is_left);
        }
    }

    /// `git reset`: the index has only what is in the last commit.
    pub(super) fn unstage_brought(&mut self, to: Option<&Path>) {
        for change in &mut self.changes {
            let own = change.place.as_ref().map(|place| place.checkout.as_path());
            if let Some(origin) = change.origin.as_mut().filter(|_| own == to) {
                if origin.kept == Kept::Staged {
                    origin.kept = Kept::No;
                }
            }
        }
    }

    /// Of each change, the arrivals that are left at the end: what came can
    /// have been put away, or changed back.
    pub(super) fn leave_out_what_went(&mut self) {
        let there = self.changes.iter().filter_map(|change| {
            let origin = change.origin.as_ref()?;
            Some((change.when.order(), origin.path.clone()))
        });
        let there: HashSet<(At, PathBuf)> = there.collect();
        for change in &mut self.changes {
            if let Some(path) = &change.path {
                change
                    .came
                    .retain(|(at, _)| there.contains(&(*at, path.clone())));
            }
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
    /// that are left, and that are none of `checkouts`. So is a copy next to
    /// the project in which an edit tool changed something, when the work is
    /// in the project.
    pub(super) fn own_checkouts(&self, checkouts: &HashSet<PathBuf>) -> HashSet<PathBuf> {
        let is_left = |change: &Change, checkout: &Path| {
            let dropped = self.dropped.get(checkout);
            change.kind == Kind::Own
                && !change.is_minor
                && dropped.is_none_or(|at| at.order() < change.when.order())
        };
        let own: HashSet<&PathBuf> = self.record.checkouts.iter().collect();
        let copies = self.copies();
        let is_edited_copy = |change: &Change, checkout: &Path| {
            let is_one = change.file.is_some() && copies.contains(checkout);
            is_one && !self.places.is_temporary(checkout)
        };
        let changed = self.changes.iter().filter_map(|change| {
            let checkout = &change.place.as_ref()?.checkout;
            let is_own = own.contains(checkout) || is_edited_copy(change, checkout);
            let is_own = is_own && !checkouts.contains(checkout);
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
        // `~/bin/deploy.py`: a script that no test of the project is about.
        let edited = written(&|change, _| change.file.is_some());
        let loose = edited
            .iter()
            .filter(|checkout| !ran.contains(*checkout) && self.places.is_loose(checkout));
        let loose: HashSet<&Path> = loose.map(PathBuf::as_path).collect();
        let is_written = |change: &Change, checkout: &Path| {
            (change.file.is_some() && !loose.contains(checkout))
                || checkout == here
                || is_work(change, checkout)
        };
        // What was only tried, in a worktree that is gone or in a copy, when
        // there is more.
        let copies = self.copies();
        let has_own_code = !written(&|change, at| at == here && change.is_of_code()).is_empty();
        let is_only_copy = |change: &Change, checkout: &Path| {
            // `cp -r . ../next`, and all that is edited is there.
            let is_work = change.file.is_some() && !self.places.is_temporary(checkout);
            copies.contains(checkout) && (has_own_code || !is_work)
        };
        let is_thrown_away = |change: &Change, checkout: &Path| {
            let dropped = self.dropped.get(checkout);
            let is_gone = dropped.is_some_and(|at| at.order() > change.when.order());
            (is_gone || is_only_copy(change, checkout)) && change.came.is_empty()
        };
        let mut found = written(&|change, checkout| {
            is_written(change, checkout) && !is_thrown_away(change, checkout)
        });
        if found.is_empty() {
            found = written(&is_written);
        }
        if found.is_empty() {
            let is_tried = |checkout: &Path| self.places.is_for_trying(checkout);
            found = written(&|_, checkout| ran.contains(checkout) && !is_tried(checkout));
        }
        // A worktree that files of the work were copied to, or one in a temporary
        // folder when tests ran in the project too.
        let copied = self.copied.iter().map(|copied| copied.checkout.as_path());
        let copied: HashSet<&Path> = copied.collect();
        let is_tried = |checkout: &Path| {
            let is_aside = || ran.contains(here) && self.places.is_temporary(checkout);
            let is_copy = copies.contains(checkout) || copied.contains(checkout);
            checkout != here && (is_copy || is_aside())
        };
        if found.is_empty() {
            found = written(&|_, checkout| ran.contains(checkout) && !is_tried(checkout));
        }
        if found.is_empty() {
            let is_one = |checkout: &Path| self.places.is_made(checkout) && !is_tried(checkout);
            found = written(&|change, checkout| change.is_of_code() && is_one(checkout));
        }
        if found.is_empty() {
            found = edited;
        }
        let is_around = |run: &Ran| {
            let place = run.place.as_ref();
            place.is_some_and(|place| found.iter().any(|work| self.places.is_around(place, work)))
        };
        if found.is_disjoint(&ran) && !self.runs.iter().any(is_around) {
            // A worktree of another version, or one that the work came to: what
            // ran there is looked at apart.
            let mut changes = self.changes.iter();
            let has_code = changes.any(|change| {
                let place = change.place.as_ref();
                let is_there = place.is_some_and(|place| found.contains(&place.checkout));
                is_there && change.kind == Kind::Own && !change.is_minor
            });
            let came_to = self.came_to();
            let is_apart = |checkout: &Path| {
                let is_made = has_code && self.places.is_made(checkout);
                is_made || is_tried(checkout) || came_to.contains(checkout)
            };
            let own = ran.iter().filter(|checkout| !is_apart(checkout));
            let own: Vec<PathBuf> = own.cloned().collect();
            if own.is_empty() || ran.contains(here) {
                found.insert(here.to_path_buf());
            } else {
                found.extend(own);
            }
        }
        found
    }
}

/// Marks the changes `own`, which are not there yet, as brought `at` that time
/// to that checkout, and says what that is for each file. `moved`: where a file
/// is then.
fn arriving<'a>(
    own: impl Iterator<Item = &'a mut Change>,
    at: &(At, PathBuf),
    moved: impl Fn(&Path) -> Option<PathBuf>,
) -> Vec<Arriving> {
    let mut files: Vec<Arriving> = Vec::new();
    let mut known: HashMap<PathBuf, usize> = HashMap::new();
    for change in own {
        let path = change.path.clone();
        let to = path.as_deref().and_then(&moved);
        if path.is_none() || to.is_some() {
            change.came.push(at.clone());
        }
        let (Some(path), Some(to)) = (path, to) else {
            continue;
        };
        let index = *known.entry(path.clone()).or_insert_with(|| {
            files.push(Arriving {
                path,
                to,
                removed: None,
                tests: TestChange::default(),
                is_minor: false,
            });
            files.len() - 1
        });
        let file = &mut files[index];
        file.tests = std::mem::take(&mut file.tests).and(change.tests.clone());
        (file.removed, file.is_minor) = (change.removed, change.is_minor);
    }
    files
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
            "git merge fix~1",
            "git cherry-pick fix^",
            "cp src/fix/a.ts src/a.ts",
            "ls ../app-fix.bak",
        ] {
            assert_eq!(named(command), Vec::<PathBuf>::new(), "{command}");
        }
    }
}
