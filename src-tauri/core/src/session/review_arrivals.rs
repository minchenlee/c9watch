//! In which checkouts a session worked, and how the work goes from one to
//! another, for [`super::review_work`].
//!
//! A worktree is made to do something in it, and what was done there comes to
//! another checkout: `git merge fix`. When no tests ran on it before, those
//! that run there after that are enough ([`Reader::bring`]). The command has to
//! name the worktree, its branch, or a patch that was written there: which of
//! several was merged is not known otherwise.
//!
//! What came is from then on a change of the files in the other checkout, like
//! one that was made there ([`Origin`]): the tests have to be about it, and it
//! can be put away or changed back. Then it did not come.
//!
//! Subagents can have a worktree of their own. What they wrote there is a part
//! of the work too: the tests have to pass on it, there or where it came to
//! ([`Reader::own_checkouts`]).

use super::super::review::{is_inside, is_same};
use super::super::shell_edits::{looks_at_a_commit, meant_for, new_branch, From, MeantFor};
use super::copies::{is_written_over, written_over, Asides, Copied};
use super::lost_tests::{Removed, TestChange};
use super::undone::Versions;
use super::{At, Away, Change, Kind, Place, Ran, Reader, When};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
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

/// Where the changes in each checkout are in the list of all of them. The files
/// of the work can be copied to many folders, and then there are many.
#[derive(Default)]
pub(super) struct ByCheckout {
    /// How many from the start of the list are in here.
    known: usize,
    of: HashMap<PathBuf, Vec<usize>>,
}

impl ByCheckout {
    /// Those of `changes` in the checkouts for which `is_one` holds, in their
    /// order. The list only grew since the last time.
    fn changes<'a>(
        &mut self,
        changes: &'a mut [Change],
        is_one: impl Fn(&Path) -> bool,
    ) -> impl Iterator<Item = &'a mut Change> {
        for (index, change) in changes.iter().enumerate().skip(self.known) {
            if let Some(Place { checkout, .. }) = &change.place {
                match self.of.get_mut(checkout) {
                    Some(there) => there.push(index),
                    None => drop(self.of.insert(checkout.clone(), vec![index])),
                }
            }
        }
        self.known = changes.len();
        let there = self.of.iter().filter(|(checkout, _)| is_one(checkout));
        let mut found: Vec<usize> = there.flat_map(|(_, there)| there).copied().collect();
        found.sort_unstable();
        let (mut rest, mut next) = (changes.iter_mut(), 0);
        found.into_iter().filter_map(move |index| {
            let change = rest.nth(index - next);
            next = index + 1;
            change
        })
    }
}

/// What a command can call the work in a checkout.
pub(super) struct Branches {
    /// The branches that are known to be in each checkout.
    of: BTreeMap<PathBuf, Vec<String>>,
    /// By the patches that were written, the checkouts whose changes are in
    /// them: `git -C ../fix diff > fix.patch`.
    patches: BTreeMap<PathBuf, Vec<PathBuf>>,
}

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
        Self {
            of: own.collect(),
            patches: BTreeMap::new(),
        }
    }

    /// The session made the checkout, or a branch in it.
    pub fn add(&mut self, checkout: &Path, branch: Option<&str>) {
        let of_checkout = self.of.entry(checkout.to_path_buf()).or_default();
        of_checkout.extend(branch.map(str::to_string));
    }

    pub fn has(&self, checkout: &Path) -> bool {
        self.of.contains_key(checkout)
    }

    /// The checkouts whose branches are all among `names`.
    pub fn only_on(&self, names: &[String]) -> Vec<PathBuf> {
        let of = self.of.iter().filter(|(_, branches)| {
            !branches.is_empty() && branches.iter().all(|branch| names.contains(branch))
        });
        of.map(|(checkout, _)| checkout.clone()).collect()
    }

    /// The checkouts but `here` that `command` names, by their folder, a
    /// branch or a patch.
    fn named_in(&self, command: &str, here: &Path) -> Vec<PathBuf> {
        fn name(path: &Path) -> Option<&str> {
            path.file_name().and_then(OsStr::to_str)
        }
        let named = self.of.iter().filter(|(checkout, branches)| {
            branches.iter().any(|branch| names_branch(command, branch))
                || name(checkout).is_some_and(|folder| names_folder(command, folder))
        });
        let patches = self.patches.iter().filter(|(patch, _)| {
            let is_named = |patch| names_branch(command, patch) || names_folder(command, patch);
            name(patch).is_some_and(is_named)
        });
        let named = named.map(|(checkout, _)| checkout);
        let named = named.chain(patches.flat_map(|(_, from)| from));
        let named: BTreeSet<&PathBuf> = named.collect();
        let others = named.into_iter().filter(|from| !is_same(from, here));
        others.cloned().collect()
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

/// Whether `git stash` put `change` away, and it was not brought back.
fn is_put_away(change: &Change, away: &HashMap<Option<PathBuf>, Vec<Away>>) -> bool {
    let is_in = |of: &Away| {
        let since = of.changes.since.map(|since| since.order());
        let at = change.when.order();
        let is_named = |path: &Path| of.named.iter().any(|named| is_inside(path, named));
        at < of.changes.when.order()
            && since.is_none_or(|since| since < at)
            && (of.named.is_empty() || change.path.as_deref().is_some_and(is_named))
    };
    let own = change.place.as_ref().map(|place| &place.checkout);
    let mut there = away.iter().filter(|(checkout, _)| checkout.as_ref() == own);
    there.any(|(_, away)| away.iter().any(is_in))
}

/// Whether the file of `change` still has it. `copied`: what wrote over some
/// files since.
fn is_left(
    change: &Change,
    away: &HashMap<Option<PathBuf>, Vec<Away>>,
    copied: &[&Copied],
) -> bool {
    !change.is_gone() && !is_put_away(change, away) && !is_written_over(change, copied)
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

    /// `is_there`: whether what came at a time of the file at a path is left.
    fn leave_out_what_went(&mut self, is_there: impl Fn(&(At, PathBuf)) -> bool) {
        let Some(path) = self.path.as_ref().filter(|_| !self.came.is_empty()) else {
            return;
        };
        let came = std::mem::take(&mut self.came).into_iter();
        let (came, went): (Vec<_>, Vec<_>) =
            came.partition(|(at, _)| is_there(&(*at, path.clone())));
        self.came = came;
        self.went.extend(went);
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
    pub(super) fn is_committed(&self, own: &Path, versions: &Versions) -> bool {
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
    /// `words` made this checkout, or a branch in it.
    pub(super) fn note_branch(&mut self, checkout: &Path, words: &[String]) {
        self.branches.add(checkout, new_branch(words));
        let meant_for = meant_for(words);
        if meant_for != MeantFor::Any {
            self.meant_for.insert(checkout.to_path_buf(), meant_for);
        }
    }

    /// Whether something that was done in `checkout` came to another one.
    pub(super) fn has_given(&self, checkout: &Path) -> bool {
        self.changes.iter().any(|change| {
            let place = change.place.as_ref();
            !change.came.is_empty() && place.is_some_and(|place| is_same(&place.checkout, checkout))
        })
    }

    /// `git checkout HEAD~1` in a worktree or a clone in which nothing was done
    /// yet: it is there to look at that version.
    pub(super) fn note_look(&mut self, checkout: &Path, words: &[String]) {
        let has_own = || {
            self.committed.contains(checkout)
                || self.changes.iter().any(|change| {
                    let place = change.place.as_ref();
                    change.kind == Kind::Own
                        && place.is_some_and(|place| is_same(&place.checkout, checkout))
                })
        };
        if self.places.is_made(checkout) && looks_at_a_commit(words) && !has_own() {
            self.meant_for
                .insert(checkout.to_path_buf(), MeantFor::Look);
        }
    }

    /// The patch at `path` was written. `from`: the checkout in which
    /// `command`, which shows changes, did it.
    pub(super) fn note_patch(&mut self, path: &Path, from: Option<&Path>, command: &str) {
        let here = self.places.here();
        let named = from.map(|_| self.branches.named_in(command, here));
        let mut checkouts = named.unwrap_or_default();
        if checkouts.is_empty() {
            let own = from.filter(|from| !is_same(from, here));
            checkouts.extend(own.map(Path::to_path_buf));
        }
        self.branches.patches.insert(path.to_path_buf(), checkouts);
    }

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
            let is_in = |change: &Change, files: &[PathBuf]| {
                let path = change.path.as_deref();
                files.iter().any(|file| {
                    let own = file.strip_prefix(to).ok().map(|inner| from.join(inner));
                    own.zip(path)
                        .is_some_and(|(own, path)| is_inside(path, &own))
                })
            };
            let away = &self.away;
            let is_brought = |change: &Change| match brought {
                Brought::Changes => !change.is_gone() && !is_put_away(change, away),
                Brought::Commits => change.is_committed(&from, versions),
                Brought::LastCommit => {
                    versions.is_first_commit(&from) && change.is_committed(&from, versions)
                }
                Brought::Files(files) => {
                    is_in(change, files) && change.is_committed(&from, versions)
                }
                Brought::ChangesOf(files) => {
                    is_in(change, files) && !change.is_gone() && !is_put_away(change, away)
                }
            };
            let there = |checkout: &Path| is_same(checkout, &from);
            let own = self.by_checkout.changes(&mut self.changes, there);
            let own = own.filter(|change| {
                let is_new = is_first || !change.has_come_to(to);
                is_new && is_brought(change)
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
            let is_there = |run: &&mut Ran| {
                let place = run.place.as_ref();
                place.is_some_and(|place| is_same(&place.checkout, &from))
            };
            for run in self.runs.iter_mut().filter(is_there) {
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
        // Most copies are of other files.
        let (copied, away) = (written_over(&self.copied, files), &self.away);
        let is_copied = |change: &&mut Change| {
            let own = change.place.as_ref().map(|place| &place.checkout);
            let (Some(own), Some(path)) = (own, change.path.as_deref()) else {
                return false;
            };
            let is_there = is_same(own, &there) || (!is_first && change.has_come_to(&there));
            let is_one = !is_there && files.iter().any(|file| is_inside(path, file));
            if !is_one || !is_left(change, away, &copied) {
                return false;
            }
            // Under the name that it has in the other checkout. What came from
            // there is no change of it: see [`Self::copy`].
            let moved = path.strip_prefix(own).map(|inner| there.join(inner));
            let origin = change.origin.as_ref().map(|origin| &origin.path);
            let mut files = files.iter();
            change.removed.is_none()
                && moved.is_ok_and(|moved| {
                    let is_one = files.any(|file| is_copied_to(path, file, to, &moved));
                    is_one && origin != Some(&moved)
                })
        };
        let places = &self.places;
        let has_one = |checkout: &Path| {
            let mut files = files.iter();
            files.any(|file| is_inside(file, checkout) || is_inside(checkout, file))
        };
        let own = self.by_checkout.changes(&mut self.changes, has_one);
        let own = own.filter(is_copied);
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

    /// Of what came to other checkouts from the file or folder at `path`, what
    /// that still has: when it came, and the file.
    pub(super) fn still_at(&self, path: &Path) -> HashSet<(At, PathBuf)> {
        let files = [path.to_path_buf()];
        let copied = written_over(&self.copied, &files);
        let came = self.changes.iter().filter(|change| {
            let own = change.path.as_deref();
            let is_one = !change.came.is_empty() && own.is_some_and(|own| is_inside(own, path));
            is_one && is_left(change, &self.away, &copied)
        });
        let came = came.flat_map(|change| {
            let file = change.path.iter();
            file.flat_map(|file| change.came.iter().map(|(at, _)| (*at, file.clone())))
        });
        came.collect()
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
            change.leave_out_what_went(|came| !went.contains(came));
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
            change.leave_out_what_went(|came| there.contains(came));
        }
    }

    /// What came to a copy of the work was there until it was put back, and the
    /// work still has it. What ran there after that is known not to have it:
    /// see [`super::copies`].
    pub(super) fn keep_what_went(&mut self, checkouts: &HashSet<PathBuf>) {
        let is_copy = |there: &Path| !checkouts.contains(there) && self.places.is_for_trying(there);
        for change in &mut self.changes {
            let went = std::mem::take(&mut change.went).into_iter();
            change.came.extend(went.filter(|(_, to)| is_copy(to)));
        }
        let is_one = |change: &Change| {
            let place = change.place.as_ref();
            change.is_gone()
                && change.origin.is_some()
                && place.is_some_and(|place| is_copy(&place.checkout))
        };
        let turned = std::mem::take(&mut self.turned).into_iter();
        let (kept, turned): (Vec<Change>, _) = turned.partition(is_one);
        self.turned = turned;
        if !kept.is_empty() {
            self.changes.extend(kept.into_iter().map(|change| Change {
                gone: Vec::new(),
                ..change
            }));
            self.changes.sort_by_key(|change| change.when.order());
        }
    }

    /// Files were copied from another checkout to the project: `cp
    /// ../fix/src/a.ts src/`. What ran on them there came with them, if that
    /// is all that was changed by then. If not, it can have.
    pub(super) fn bring_runs(&mut self) {
        let here = self.places.here();
        let own = |place: &Option<Place>| {
            let place = place.as_ref().filter(|place| place.checkout != here);
            place.map(|place| place.checkout.clone())
        };
        let mut gave: BTreeMap<PathBuf, BTreeSet<PathBuf>> = BTreeMap::new();
        for change in self.changes.iter().filter(|change| !change.came.is_empty()) {
            if let Some(from) = own(&change.place) {
                let to = change.came.iter().map(|(_, to)| to.clone());
                gave.entry(from).or_default().extend(to);
            }
        }
        if gave.is_empty() {
            return;
        }
        let (mut changes, mut runs) = (HashMap::new(), HashMap::new());
        for change in &self.changes {
            let is_one = change.kind == Kind::Own && !change.is_minor;
            if let Some(from) = own(&change.place).filter(|_| is_one) {
                changes.entry(from).or_insert_with(Vec::new).push(change);
            }
        }
        for run in &mut self.runs {
            if let Some(from) = own(&run.place) {
                runs.entry(from).or_insert_with(Vec::new).push(run);
            }
        }
        for (from, checkouts) in gave {
            let changes = changes.get(&from).map_or(&[][..], Vec::as_slice);
            let Some(runs) = runs.get_mut(&from) else {
                continue;
            };
            for to in checkouts {
                let mut changes = changes.iter().peekable();
                // Whether all changes before the run came, and when the first
                // and the last of them did.
                let (mut is_all, mut first, mut last) = (true, None, None);
                for run in runs.iter_mut() {
                    while let Some(change) =
                        changes.next_if(|change| change.when.order() < run.when.order())
                    {
                        let came = change.came.iter().filter(|(_, there)| *there == to);
                        let came = came.map(|(at, _)| *at).min();
                        is_all &= came.is_some();
                        first = first.into_iter().chain(came).min();
                        last = last.max(came);
                    }
                    if run.came.iter().any(|(_, there)| *there == to) {
                        continue;
                    }
                    match (is_all, first, last) {
                        (true, _, Some(last)) => run.came.push((last, to.clone())),
                        (true, _, None) => run.is_after_arrival = true,
                        (false, Some(first), _) => run.came_in_part.push((first, to.clone())),
                        (false, None, _) => {}
                    }
                }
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
    /// that are left, and that are none of `checkouts`. So is a copy or a
    /// worktree next to the project in which an edit tool changed something,
    /// when that was only to try it.
    pub(super) fn own_checkouts(
        &self,
        checkouts: &HashSet<PathBuf>,
        asides: &Asides,
    ) -> HashSet<PathBuf> {
        let is_left = |change: &Change, checkout: &Path| {
            let dropped = self.dropped.get(checkout);
            change.kind == Kind::Own
                && !change.is_minor
                && dropped.is_none_or(|at| at.order() < change.when.order())
        };
        let own: HashSet<&PathBuf> = self.record.checkouts.iter().collect();
        let is_edited_aside = |change: &Change, checkout: &Path| {
            let is_one = change.file.is_some() && asides.has(checkout);
            is_one && !asides.has_given(checkout) && !self.places.is_temporary(checkout)
        };
        let changed = self.changes.iter().filter_map(|change| {
            let checkout = &change.place.as_ref()?.checkout;
            let is_own = own.contains(checkout) || is_edited_aside(change, checkout);
            let is_own = is_own && !checkouts.contains(checkout);
            (is_own && is_left(change, checkout)).then(|| checkout.clone())
        });
        changed.collect()
    }

    /// Whether a subagent did in `checkout`, a worktree of its own, what is at
    /// the place `seq` of the record.
    pub(super) fn is_of_subagent(&self, seq: u32, checkout: &Path) -> bool {
        let folder = self.record.folders.get(&seq);
        let own = folder.map(|folder| self.places.look_up(folder).checkout);
        self.record.elsewhere.contains(&seq) && own.is_none_or(|own| own == checkout)
    }

    /// The checkouts that the session worked on: where it wrote files, and
    /// if nothing ran there, also where something did. A subagent's own
    /// worktree is not among them, and neither is one of `asides` when there
    /// is more.
    pub(super) fn worked_on(&self, asides: &Asides) -> HashSet<PathBuf> {
        let here = self.places.here();
        let of = |when: &When, place: &Option<Place>| {
            let checkout = place.as_ref().map(|place| place.checkout.clone());
            checkout.filter(|checkout| !self.is_of_subagent(when.seq, checkout))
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
        // `~/bin/deploy.py`: a script that no test of the project is about.
        let edited = written(&|change, _| change.file.is_some());
        let loose = edited
            .iter()
            .filter(|checkout| !ran.contains(*checkout) && self.places.is_loose(checkout));
        let loose: HashSet<&Path> = loose.map(PathBuf::as_path).collect();
        let changed = self
            .changes
            .iter()
            .filter_map(|change| change.place.as_ref());
        let changed: HashSet<&Path> = changed.map(|place| place.checkout.as_path()).collect();
        let (copies, places) = (self.copies(), &self.places);
        let is_repository = |checkout: &&Path| {
            !copies.contains(checkout)
                && (places.is_made(checkout) || places.is_repository(checkout))
        };
        let repositories: HashSet<&Path> = changed.into_iter().filter(is_repository).collect();
        let is_written = |change: &Change, checkout: &Path| {
            if checkout == here || (change.file.is_some() && !loose.contains(checkout)) {
                return true;
            }
            let is_of_code = change.is_of_code();
            if !places.is_for_trying(checkout) {
                // Code that a command wrote in another repository.
                return is_of_code && repositories.contains(checkout);
            }
            // The card needs no test of a file in a temporary folder.
            let is_edited = change.by_tool && !change.is_minor;
            let is_meant = || self.meant_for.get(checkout) == Some(&MeantFor::Work);
            (self.delivered.contains(checkout) && (is_edited || is_of_code))
                || (repositories.contains(checkout) && (is_edited || (is_of_code && is_meant())))
        };
        let mut found = written(&|change, checkout| {
            is_written(change, checkout) && !asides.is_left_out(checkout)
        });
        if found.is_empty() {
            let is_tried = |checkout: &Path| self.places.is_for_trying(checkout);
            found = written(&|_, checkout| ran.contains(checkout) && !is_tried(checkout));
        }
        // One in a temporary folder when tests ran in the project too, or a
        // clone of it that no edit tool changed.
        let is_tried = |checkout: &Path| {
            let is_of_project = || copies.contains(checkout) || places.is_made(checkout);
            let is_aside = || ran.contains(here) || is_of_project();
            asides.is_only_tried(checkout) || (asides.has(checkout) && is_aside())
        };
        if found.is_empty() {
            found = written(&|_, checkout| ran.contains(checkout) && !is_tried(checkout));
        }
        if found.is_empty() {
            let is_one = |checkout: &Path| self.places.is_made(checkout) && !is_tried(checkout);
            found = written(&|change, checkout| change.is_of_code() && is_one(checkout));
        }
        if found.is_empty() {
            let is_left = |checkout: &PathBuf| !asides.is_only_tried(checkout);
            found = edited
                .iter()
                .filter(|checkout| is_left(checkout))
                .cloned()
                .collect();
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
            let copied_to = self.copied_to();
            let is_apart = |checkout: &Path| {
                let is_made = has_code && self.places.is_made(checkout);
                let has_come = came_to.contains(checkout) || copied_to.contains(checkout);
                is_made || is_tried(checkout) || has_come
            };
            let own = ran.iter().filter(|checkout| !is_apart(checkout));
            let own: Vec<PathBuf> = own.cloned().collect();
            if own.is_empty() || ran.contains(here) {
                found.insert(here.to_path_buf());
            } else {
                found.extend(own);
            }
        }
        if self.is_back_and_tested(&found) {
            found.insert(here.to_path_buf());
        }
        found
    }

    /// Whether an edit in the project was changed back after all that ran in
    /// the checkouts `found`, and the last test run is one of the project, and
    /// passed. The last run on the work is then that one.
    fn is_back_and_tested(&self, found: &HashSet<PathBuf>) -> bool {
        let here = self.places.here();
        let is_here = |place: &Option<Place>| {
            let place = place.as_ref();
            place.is_some_and(|place| place.checkout == here)
        };
        let tested = self.runs.iter().filter(|run| run.has_tested());
        let there = tested.clone().filter(|run| {
            let place = run.place.as_ref();
            place.is_some_and(|place| found.contains(&place.checkout))
        });
        let last_there = there.map(|run| run.when.order()).max();
        let mut turned = self.turned.iter();
        let is_back = turned.any(|change| {
            is_here(&change.place) && change.is_edit() && Some(change.turned().order()) > last_there
        });
        let last = tested.max_by_key(|run| run.when.order());
        is_back && last.is_some_and(|run| run.has_passed() && is_here(&run.place))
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
        // `cd ../app-fix && git diff > /tmp/work.patch`
        let patch = PathBuf::from("/tmp/work.patch");
        branches.patches.insert(patch, vec![fix.to_path_buf()]);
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
            "git apply /tmp/work.patch",
            "cd /tmp && patch -d ../repo/app -p1 < work.patch",
            // In two ways, and once.
            "git -C ../app-fix show fix > /tmp/work.patch; git apply /tmp/work.patch",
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
            "git apply /tmp/other-work.patch",
        ] {
            assert_eq!(named(command), Vec::<PathBuf>::new(), "{command}");
        }
    }
}
