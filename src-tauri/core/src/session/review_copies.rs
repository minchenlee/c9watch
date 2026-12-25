//! Copies of the work in which the session only tried something, for
//! [`super::review_work`].
//!
//! `cp -r . /tmp/try && cd /tmp/try && sed -i s/+/-/ src/add.ts && npm test`:
//! an agent breaks a copy on purpose, to see that the tests find it. What the
//! tests say there is about the work as long as both have the same code, and
//! no longer. Nobody has to test a copy, so one in which no test passed is left
//! out, and so is a backup.
//!
//! A worktree or a clone can be there for the same ([`Asides`]). The session
//! worked in it when it made a branch there by name, when its commits are
//! somewhere else too, or when an edit tool changed code there and nothing of
//! the project. What comes from one of the others to the project is work from
//! then on, and so are the runs that failed on it ([`Tried::differs`]).

use super::super::review::{is_inside, is_same, is_test_path};
use super::super::shell_edits::MeantFor;
use super::again::{Copies, InCopy, UnseenRun};
use super::arrivals::Arrival;
use super::undone::{Undone, Versions};
use super::updates::{CanHave, Given};
use super::{
    gap, is_code, is_made_by_a_build, is_of_settings, passes_by_checkout, At, Change, Kind, Place,
    Ran, Reader, Relation, RunResult, When,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// A file or folder that was copied to where it is in another checkout too:
/// `cp -r src ../fix/`.
pub(super) struct Copied {
    when: When,
    /// The checkout that it comes from.
    from: PathBuf,
    pub checkout: PathBuf,
    to: PathBuf,
    /// The command ran, and worked.
    is_sure: bool,
    /// Changes of the work were put away then: `git stash`.
    is_without: bool,
    /// git made the checkout, and it has all that was done by then: `git
    /// commit`, `git worktree add ../fix`.
    is_by_git: bool,
    /// Nothing else was copied then that comes from somewhere else.
    is_all: bool,
}

/// The checkouts next to that of the project that can be there only to try or
/// to look at something: copies of the work, worktrees of another version, and
/// those in a temporary folder. Not one with a new branch that was made for it
/// by name, or whose commits went on.
#[derive(Default)]
pub(super) struct Asides {
    all: HashSet<PathBuf>,
    /// Those among them that hold no work, whatever was done there. When the
    /// session changed code somewhere else, those are all that it made.
    only_tried: HashSet<PathBuf>,
    /// Those in which no change is the work: also a temporary folder of which
    /// nothing is known, when the session changed code somewhere else. The
    /// tests that ran there can still be those of the work.
    not_changed_for_it: HashSet<PathBuf>,
    /// Those from which a change came to the work.
    have_given: HashSet<PathBuf>,
}

impl Asides {
    pub fn has(&self, checkout: &Path) -> bool {
        self.all.contains(checkout)
    }

    pub fn is_only_tried(&self, checkout: &Path) -> bool {
        self.only_tried.contains(checkout)
    }

    /// Whether what was changed in `checkout` is no change of the work.
    pub fn is_left_out(&self, checkout: &Path) -> bool {
        self.is_only_tried(checkout) || self.not_changed_for_it.contains(checkout)
    }

    pub fn has_given(&self, checkout: &Path) -> bool {
        self.have_given.contains(checkout)
    }
}

/// `cp -r src ../try/`, or the way back. What is at `path` in the copy is then
/// what the work has there.
struct Same {
    when: When,
    path: PathBuf,
    is_back: bool,
    /// It came with the version, which git can change for another one.
    is_by_git: bool,
}

/// Something that made the code of a checkout another one, or that undid it.
#[derive(Default)]
struct Turn {
    at: At,
    /// The file or folder; `None`: not known.
    path: Option<PathBuf>,
    /// Which change it is. The next turn of the same one undoes this one.
    change: usize,
    /// An edit tool made it, and so the record shows what it changed.
    is_shown: bool,
    /// git put the checkout on another version: `git checkout HEAD~1`.
    is_version: bool,
    /// It is gone once git puts the file back as the last commit has it.
    is_uncommitted: bool,
    /// git put the file back so; without one, all files: `git stash`.
    is_put_back: bool,
}

/// Which version a copy of the work has of what the session did not change.
#[derive(Clone, Copy)]
enum Version<'a> {
    /// That of the work, as far as the record tells.
    Same,
    Other,
    /// It can be that of the work.
    CanBe(&'a CanHave),
    /// It has what the last commit of the work had. What was not committed
    /// before the session is not known.
    Committed,
}

/// A checkout that the work came to, or from, and that is there to try
/// something in.
struct Tried<'a> {
    checkout: &'a Path,
    /// Nothing of the work is known to have come there.
    is_new: bool,
    /// It is no worktree or clone, only a copy.
    is_copy: bool,
    /// The work does not go on there: what a command did that is not known
    /// makes the code another one.
    is_aside: bool,
    /// A change that was made there came to the work.
    has_given: bool,
    /// When the first of these was made.
    given: Option<At>,
    /// When each of them that git has not there came to the work, and the file.
    gave: Vec<(At, PathBuf)>,
    /// The checkouts of the work that have the same code, or had it.
    works: BTreeSet<&'a Path>,
    /// What was copied, in the order of the record.
    same: Vec<Same>,
    /// What was done there and did not come back.
    others: Vec<Turn>,
    /// What came there from the work and was put back.
    went: Vec<Turn>,
    /// When git put the files, or all in a folder, back as its last commit has
    /// them: `git checkout -- src`.
    put_back: Vec<(At, PathBuf)>,
    /// git made it, and so the last commit is the version that it was made
    /// from.
    is_by_git: bool,
    /// When git can have brought what is in the work, and what.
    updated: Option<&'a BTreeMap<At, CanHave>>,
    /// When git put it on a version that is not that of the work.
    left: Option<&'a BTreeSet<At>>,
    /// When it was made again in the same folder.
    renewed: Option<&'a BTreeSet<At>>,
    /// When something that was done there came back, or was copied back again.
    back: HashSet<At>,
}

/// How the code of a copy is not that of the work.
struct Differs<'a> {
    /// Something that was done to the work is missing: when the last of it was
    /// done.
    without: Option<At>,
    /// The same of what was done before anything was copied there: `git
    /// worktree add ../base HEAD`, `cp tests/new.test.ts ../base/tests/`, to
    /// see the test fail without what makes it pass.
    lacks: Option<At>,
    /// Something was done there that is not in the work.
    has_more: bool,
    /// That can be nothing: a command changed the same files again, and can
    /// have changed them back, or it is only not known which version git
    /// brought.
    can_be_same: bool,
    /// Nothing else is different than the version, or can be.
    is_only_version: bool,
    /// What git can have brought then.
    can_have: Option<&'a CanHave>,
}

impl<'t> Tried<'t> {
    /// Something else than a [`Change`] made the code another one, for good.
    fn turn(&mut self, at: At, path: Option<PathBuf>) {
        self.others.push(Turn {
            at,
            path,
            change: usize::MAX - self.others.len(),
            ..Turn::default()
        });
    }

    /// git put all files back at `at`, also what came from the work.
    fn put_back_all(&mut self, at: At, given: &Given) {
        let before = self.put_back.partition_point(|(other, _)| *other < at);
        self.put_back
            .insert(before, (at, self.checkout.to_path_buf()));
        let came = given.to(self.checkout).iter();
        for path in came.filter_map(|came| came.path_before(at)) {
            self.went.push(Turn {
                at,
                path: Some(path.to_path_buf()),
                change: usize::MAX - self.went.len(),
                is_shown: true,
                ..Turn::default()
            });
        }
    }

    fn is_whole(&self, same: &Same) -> bool {
        is_same(&same.path, self.checkout)
    }

    /// For each of the `runs` there, how the code was another one than that of
    /// the work. `work`: what was done to that, with paths from its folder.
    /// Both are in the order of the record. `is_in`: whether the commit that it
    /// was made from had what was done to the file then.
    fn differs(
        &self,
        runs: &[At],
        work: &[Turn],
        is_in: impl Fn(&Path, At) -> bool,
    ) -> Vec<Differs<'t>> {
        enum Step<'a, 't> {
            Turn(Option<PathBuf>, (bool, usize)),
            /// It is there anew, with the last commit of the work.
            New,
            PutBack(&'a Path),
            Version(Version<'t>),
            Same(&'a Same),
            Run,
        }
        let Some(end) = runs.last() else {
            return Vec::new();
        };
        let first = self.same.iter().find(|same| !same.is_back);
        let after = |at: At| work.partition_point(|turn| turn.at <= at);
        let start = match first {
            Some(first) => after(first.when.order()),
            // What was done to the work is missing there.
            None if self.is_new => 0,
            None => work.len(),
        };
        let since = work[start..after(*end).max(start)].iter();
        let of_work = since.filter(|turn| !self.back.contains(&turn.at));
        let there = |turn: &Turn| {
            let path = turn.path.as_ref().map(|path| self.checkout.join(path));
            (turn.at, path, (true, turn.change))
        };
        let of_work = of_work.map(there);
        // Nothing of it is left in the work after `cp ../try/src/a.ts src/`.
        let is_left = |(at, path, _): &(At, Option<PathBuf>, (bool, usize))| {
            let mut later = self.same.iter().filter(|same| same.is_back);
            !later.any(|same| {
                let is_of_it = |path: &PathBuf| is_inside(path, &same.path);
                same.when.order() > *at && path.as_ref().is_some_and(is_of_it)
            })
        };
        let of_work = of_work.filter(is_left);
        let went = self.went.iter();
        let went = went.map(|turn| (turn.at, turn.path.clone(), (true, turn.change)));
        let of_work = of_work.chain(went);
        let of_work = of_work.map(|(at, path, change)| (at, Step::Turn(path, change)));
        let others = self.others.iter();
        let is_new = |at: &At| self.renewed.is_some_and(|renewed| renewed.contains(at));
        let others = others.map(|turn| {
            let step = match turn.is_version {
                true if is_new(&turn.at) => Step::New,
                true => Step::Version(Version::Other),
                false => Step::Turn(turn.path.clone(), (false, turn.change)),
            };
            (turn.at, step)
        });
        let left = self.left.into_iter().flatten();
        let left = left.map(|at| (*at, Step::Version(Version::Other)));
        let updated = self.updated.into_iter().flatten();
        let updated = updated.map(|(at, brought)| {
            let version = Version::CanBe(brought);
            (*at, Step::Version(version))
        });
        let put_back = self.put_back.iter();
        let put_back = put_back.map(|(at, path)| (*at, Step::PutBack(path)));
        let same = self.same.iter();
        let same = same.map(|same| (same.when.order(), Step::Same(same)));
        let runs = runs.iter().map(|run| (*run, Step::Run));
        // A command that copies what it made: in this order.
        let steps = put_back.chain(of_work).chain(others).chain(left);
        let steps = steps.chain(updated).chain(same).chain(runs);
        let mut steps: Vec<(At, Step)> = steps.collect();
        steps.sort_by_key(|(at, _)| *at);

        let not_shown = self.others.iter().filter(|turn| !turn.is_shown);
        let not_shown: HashSet<usize> = not_shown.map(|turn| turn.change).collect();
        let uncommitted = self.others.iter().filter(|turn| turn.is_uncommitted);
        let uncommitted: HashSet<usize> = uncommitted.map(|turn| turn.change).collect();
        // What only one of both has, and since when.
        let mut other: HashMap<(Option<PathBuf>, (bool, usize)), At> = HashMap::new();
        let mut lacks = match first.is_some_and(|first| !self.is_whole(first)) {
            true => self.missed(&work[..start], is_in),
            false => HashMap::new(),
        };
        let mut version = Version::Same;
        let mut differs = Vec::new();
        for (at, step) in steps {
            match step {
                Step::Turn(path, change) => {
                    let turn = (path, change);
                    if other.remove(&turn).is_none() {
                        other.insert(turn, at);
                    }
                }
                Step::New => {
                    lacks.clear();
                    other.clear();
                    for (at, path, change) in work[..after(at)].iter().map(there) {
                        let turn = (path, change);
                        if other.remove(&turn).is_none() {
                            other.insert(turn, at);
                        }
                    }
                    version = Version::Same;
                }
                Step::PutBack(path) => {
                    other.retain(|(own, (is_of_work, change)), _| {
                        let is_there = own.as_ref().is_some_and(|own| is_inside(own, path));
                        *is_of_work || !is_there || !uncommitted.contains(change)
                    });
                    if !self.is_by_git && matches!(version, Version::Same) {
                        version = Version::Committed;
                    }
                }
                Step::Version(new) => {
                    if matches!(new, Version::CanBe(brought) if brought.is_new) {
                        other.retain(|(_, (is_of_work, _)), _| !is_of_work);
                    }
                    version = new;
                }
                Step::Same(same) if self.is_whole(same) => {
                    lacks.clear();
                    other.clear();
                    version = Version::Same;
                }
                Step::Same(same) => {
                    let is_there = |path: &Path| is_inside(path, &same.path);
                    lacks.retain(|(path, _), _| !is_there(path));
                    other.retain(|(path, _), _| !path.as_deref().is_some_and(is_there));
                }
                Step::Run => {
                    let of_work = other.iter().filter(|((_, (is_of_work, _)), _)| *is_of_work);
                    let without = of_work.map(|(_, at)| *at).max();
                    // How often each file was changed, and whether a command
                    // did that.
                    let mut files: HashMap<Option<&Path>, (usize, bool)> = HashMap::new();
                    for (path, (_, change)) in other.keys() {
                        let (times, by_command) = files.entry(path.as_deref()).or_default();
                        *times += 1;
                        *by_command |= not_shown.contains(change);
                    }
                    let can_be_back = |(path, (times, by_command)): (&Option<&Path>, &(_, _))| {
                        path.is_some() && *times > 1 && *by_command
                    };
                    let has_own = other.keys().any(|(_, (is_of_work, _))| !is_of_work);
                    let (is_same, can_have) = match version {
                        Version::Same => (true, None),
                        Version::Other => (false, None),
                        Version::CanBe(brought) => (brought.is_new, Some(brought)),
                        Version::Committed => (true, None),
                    };
                    differs.push(Differs {
                        without,
                        lacks: lacks.values().copied().max(),
                        has_more: has_own || !matches!(version, Version::Same),
                        can_be_same: is_same && without.is_none() && files.iter().all(can_be_back),
                        is_only_version: other.is_empty() && !matches!(version, Version::Same),
                        can_have: can_have.filter(|_| other.is_empty()),
                    });
                }
            }
        }
        differs
    }

    /// Which of the turns of the `work` before anything was copied there are
    /// missing until their files are, by the file there and the change; and
    /// when they were. `is_in`: see [`Self::differs`].
    fn missed(
        &self,
        work: &[Turn],
        is_in: impl Fn(&Path, At) -> bool,
    ) -> HashMap<(PathBuf, usize), At> {
        let mut missed: HashMap<(PathBuf, usize), At> = HashMap::new();
        for turn in work {
            let path = turn.path.as_ref().map(|path| self.checkout.join(path));
            if turn.is_put_back {
                let is_kept = |own: &Path| path.as_ref().is_some_and(|path| !is_inside(own, path));
                missed.retain(|(own, _), _| is_kept(own));
                continue;
            }
            let Some((inner, path)) = turn.path.as_ref().zip(path) else {
                continue;
            };
            let is_there = is_in(inner, turn.at) || self.back.contains(&turn.at);
            let one = (path, turn.change);
            if !is_there && missed.remove(&one).is_none() {
                missed.insert(one, turn.at);
            }
        }
        missed
    }

    /// Whether all of the work, which began at `first`, came there before `at`.
    fn has_all_before(&self, at: At, first: Option<At>) -> bool {
        let same = self.same_before(at, None);
        same.zip(first)
            .is_some_and(|(same, first)| first < same.order())
    }

    /// Whether the `run` there, which failed, lacks what can have changed the
    /// work at `of` since, and the same tests passed on that before it: `cp -r
    /// . /tmp/try`, `./gen.sh`, `npm test`. `possible`: when something can have
    /// changed it. `passes`: what passed there.
    fn is_older(&self, run: &Ran, of: &Path, possible: &[At], passes: &[&Ran]) -> bool {
        let ran = run.when.order();
        let mut latest_first = self.same.iter().rev();
        let same = latest_first.find(|same| !same.is_back && same.when.order() < ran);
        let missing = same.and_then(|same| {
            let first = possible.partition_point(|at| *at <= same.when.order());
            possible.get(first)
        });
        let Some(missing) = missing else {
            return false;
        };
        let back = self.back.iter().filter(|at| **at < ran).max();
        let since = back.map_or(missing, |back| back.max(missing));
        let mut passes = passes.iter().filter(|pass| {
            let passed = pass.when.order();
            *since < passed && passed < ran
        });
        passes.any(|pass| {
            let moved = pass.scope.moved(of, self.checkout);
            moved.rerun_of(&run.scope) == Relation::Covers && !pass.has_fewer_than(run)
        })
    }

    /// What had been copied there from the work before `at`. `of`: see
    /// [`Self::copied`]; `work`: see [`Self::differs`]; `possible`: when
    /// something can have changed the work, by the checkout.
    fn copies(
        &self,
        at: At,
        of: &Rc<HashMap<PathBuf, Vec<At>>>,
        work: &[Turn],
        possible: &HashMap<&Path, Vec<At>>,
    ) -> Copies {
        let same = self.copies_of_files();
        let same = same.map(|same| (same.when.order(), &same.path));
        let before: Vec<(At, &PathBuf)> = same.filter(|(copied, _)| *copied < at).collect();
        let last = before.iter().map(|(copied, _)| *copied).max();
        let last = last.unwrap_or_default();
        let came = |turn: &&Turn| {
            let path = turn.path.as_ref().map(|path| self.checkout.join(path));
            let mut before = before.iter();
            before.any(|(copied, to)| {
                turn.at < *copied && path.as_ref().is_none_or(|path| is_inside(path, to))
            })
        };
        let done = &work[..work.partition_point(|turn| turn.at < last)];
        let changed = done.iter().rev().find(came).map(|turn| turn.at);
        let can_be = self.works.iter().filter_map(|of| possible.get(of));
        let can_be = can_be.filter_map(|all| {
            let before = all.partition_point(|at| *at < last);
            all[..before].last().copied()
        });
        Copies {
            of: Rc::clone(of),
            from: self.works.iter().map(|of| of.to_path_buf()).collect(),
            last,
            changed: changed.into_iter().chain(can_be).max(),
        }
    }

    /// What was copied there from the work, and not by git.
    fn copies_of_files(&self) -> impl Iterator<Item = &Same> {
        let same = self.same.iter();
        same.filter(|same| !(same.is_back || same.is_by_git))
    }

    /// What was copied there from the work, by where it is in that.
    fn copied(&self) -> Rc<HashMap<PathBuf, Vec<At>>> {
        let mut copied: HashMap<PathBuf, Vec<At>> = HashMap::new();
        for same in self.copies_of_files() {
            let Ok(inner) = same.path.strip_prefix(self.checkout) else {
                continue;
            };
            for of in &self.works {
                let of_file = copied.entry(in_checkout(of, inner)).or_default();
                of_file.push(same.when.order());
            }
        }
        Rc::new(copied)
    }

    /// When the file or folder at `path` there, or without that all of it, was
    /// last what the work had, before `at`.
    fn same_before(&self, at: At, path: Option<&Path>) -> Option<When> {
        let before = self.same.partition_point(|same| same.when.order() < at);
        let mut latest_first = self.same[..before].iter().rev();
        let last = latest_first.find(|same| {
            self.is_whole(same) || path.is_some_and(|path| is_inside(path, &same.path))
        });
        last.map(|same| same.when)
    }
}

impl Change {
    /// Whether the code is another one with it, or can be. In a worktree the
    /// work can go on, with `git pull`: that counts only in an aside. An
    /// install leaves the code as it is, and so does a new `.env`.
    fn makes_other_code(&self, is_aside: bool) -> bool {
        let is_one = match self.kind {
            Kind::Own => true,
            Kind::FromGit | Kind::Possible => is_aside && !self.sets_up,
            Kind::Merged { .. } => false,
        };
        let is_other = |path: &Path| {
            let is_shown = || !is_hidden(path);
            let is_gone_or_minor = self.removed.is_some() || self.is_minor;
            is_code(path) || is_of_settings(path) || (is_gone_or_minor && is_shown())
        };
        is_one && self.path.as_deref().is_none_or(is_other)
    }

    /// Whether git has the file at `own`, its checkout, and not this change of
    /// it. That is gone then once git puts the file back.
    pub(super) fn is_uncommitted_at(&self, own: &Path, versions: &Versions) -> bool {
        self.kind == Kind::Own
            && self.path.is_some()
            && !self.is_new
            && !self.is_committed(own, versions)
    }

    /// Whether a command wrote a folder, and it is not known which files.
    fn is_of_folder(&self) -> bool {
        let path = self.path.as_deref();
        let is_one = |path: &Path| path.extension().is_none() && !is_hidden(path);
        self.kind == Kind::Own && self.removed.is_none() && path.is_some_and(is_one)
    }
}

/// Those of `copied` that wrote over some of `files`, or something in them.
pub(super) fn written_over<'a>(copied: &'a [Copied], files: &[PathBuf]) -> Vec<&'a Copied> {
    let is_one = |to: &Path| {
        let mut files = files.iter();
        files.any(|file| is_inside(file, to) || is_inside(to, file))
    };
    let sure = copied.iter().filter(|copied| copied.is_sure);
    sure.filter(|copied| is_one(&copied.to)).collect()
}

/// Whether the file that `change` was about was `copied` over since.
pub(super) fn is_written_over(change: &Change, copied: &[&Copied]) -> bool {
    let latest_first = copied.iter().rev();
    let mut since = latest_first.take_while(|copied| copied.when.order() > change.when.order());
    let path = change.path.as_deref();
    path.is_some_and(|path| since.any(|copied| is_inside(path, &copied.to)))
}

/// The file or folder at `inner` in a checkout, or all of it.
fn in_checkout(checkout: &Path, inner: &Path) -> PathBuf {
    match inner.as_os_str().is_empty() {
        true => checkout.to_path_buf(),
        false => checkout.join(inner),
    }
}

fn is_hidden(path: &Path) -> bool {
    let name = path.file_name();
    name.is_some_and(|name| name.to_string_lossy().starts_with('.'))
}

impl Reader<'_> {
    /// The checkout `there` has the last commit of `from` now. `is_whole`: and
    /// so all that was done to that.
    pub(super) fn note_version(&mut self, when: When, from: PathBuf, there: &Path, is_whole: bool) {
        if is_whole {
            let is_from = |place: &Place| is_same(&place.checkout, &from);
            for run in &mut self.runs {
                if !run.has_passed() && run.place.as_ref().is_some_and(is_from) {
                    run.came.push((when.order(), there.to_path_buf()));
                }
            }
        }
        let new = Copied {
            when,
            from,
            checkout: there.to_path_buf(),
            to: there.to_path_buf(),
            is_sure: true,
            is_without: !is_whole,
            is_by_git: true,
            is_all: is_whole,
        };
        let copied = self.copied.iter();
        let after = copied
            .rev()
            .position(|other| other.when.order() <= when.order());
        let after = after.unwrap_or(self.copied.len());
        self.copied.insert(self.copied.len() - after, new);
    }

    /// When `there` got the last commit of another checkout the last time.
    pub(super) fn last_version(&self, there: &Path) -> Option<At> {
        let mut latest_first = self.copied.iter().rev();
        let is_version = |copied: &&Copied| copied.is_by_git && is_same(&copied.checkout, there);
        let last = latest_first.find(is_version)?;
        Some(last.when.order())
    }

    /// Whether something was copied to `checkout`.
    pub(super) fn has_copies(&self, checkout: &Path) -> bool {
        let mut copied = self.copied.iter();
        copied.any(|copied| is_same(&copied.checkout, checkout))
    }

    /// `cp files to`
    pub(super) fn note_copies(&mut self, when: When, files: &[PathBuf], to: &Path, is_sure: bool) {
        let there = self.place_at(to).checkout;
        let here = self.places.here().to_path_buf();
        let before = self.copied.len();
        let mut known = 0;
        for file in files {
            let own = self.place_at(file).checkout;
            let Ok(inner) = file.strip_prefix(&own) else {
                continue;
            };
            let same = in_checkout(&there, inner);
            let name = file.file_name().unwrap_or_default();
            // `cp .env ../fix/`, `cp -r node_modules ../fix/`
            let is_no_code = is_hidden(&same) || is_made_by_a_build(&same, &there);
            let is_there = is_same(&same, to) || is_same(&same, &to.join(name));
            if own != there && is_there {
                known += usize::from(own == here || is_no_code);
            }
            if own != there && is_there && !is_no_code {
                self.copied.push(Copied {
                    when,
                    from: own,
                    checkout: there.clone(),
                    to: same,
                    is_sure,
                    is_without: false,
                    is_by_git: false,
                    is_all: false,
                });
            }
        }
        let new = &mut self.copied[before..];
        if new.len() == files.len() && new.windows(2).all(|two| two[0].from == two[1].from) {
            new.iter_mut().for_each(|copied| copied.is_all = true);
        }
        // Not `/tmp` itself: every command there would name it.
        let is_one =
            |around: &Path| self.places.is_temporary(around) || !self.places.is_temporary(&there);
        let has_new = self.copied.len() > before && self.places.is_for_copies(&there);
        if has_new && there.parent().is_some_and(is_one) {
            self.branches.add(&there, None);
        }
        // What came with them is all that is new there: [`Self::bring_files`].
        if is_sure && known == files.len() && self.places.is_for_trying(&there) {
            let is_it = |change: &mut Change| {
                change.when.order() == when.order() && change.path.as_deref() == Some(to)
            };
            self.changes.pop_if(is_it);
        }
    }

    /// `git stash pop` in `place`: what was copied from there since `away` is
    /// without the changes that were put away then.
    pub(super) fn note_copies_without(&mut self, away: When, place: Option<&Place>) {
        let latest_first = self.copied.iter_mut().rev();
        let since = latest_first.take_while(|copied| copied.when.order() > away.order());
        for copied in since {
            let is_from = |place: &Place| is_same(&place.checkout, &copied.from);
            copied.is_without |= place.is_none_or(is_from);
        }
    }

    /// The copies of the work that nobody has to test: where files of it were
    /// copied to, and what is there is no worktree or clone.
    pub(super) fn copies(&self) -> HashSet<&Path> {
        self.came_to()
            .into_iter()
            .chain(self.places.copies())
            .filter(|checkout| self.places.is_for_copies(checkout))
            .collect()
    }

    /// See [`Asides`].
    pub(super) fn asides(&self) -> Asides {
        let copies = self.copies();
        // The last change or run in each checkout.
        let mut last: HashMap<&Path, At> = HashMap::new();
        let runs = self.runs.iter().map(|run| (&run.place, run.when));
        let is_renewal = |change: &&Change| {
            let there = change.place.as_ref();
            let renewed = there.and_then(|there| self.updates.renewed(&there.checkout));
            renewed.is_some_and(|renewed| renewed.contains(&change.when.order()))
        };
        let changes = self.changes.iter().filter(|change| !is_renewal(change));
        let changes = changes.map(|change| (&change.place, change.when));
        for (place, when) in runs.chain(changes) {
            if let Some(place) = place {
                let at = last.entry(&place.checkout).or_default();
                *at = when.order().max(*at);
            }
        }
        let of_subagents = self.record.checkouts.iter().map(PathBuf::as_path);
        let of_subagents: HashSet<&Path> = of_subagents.collect();
        // `git worktree add ../base main`, and a new test there, to see it fail
        // on that version.
        let has_code_here = self.changes.iter().chain(&self.turned).any(|change| {
            let place = change.place.as_ref();
            let path = change.path.as_deref();
            change.is_of_code()
                && !path.is_some_and(|path| is_test_path(&path.to_string_lossy()))
                && place.is_some_and(|place| place.checkout == self.places.here())
        });
        let is_only_for_tests = |checkout: &Path| {
            let own = self.changes.iter().chain(&self.turned).filter(|change| {
                let place = change.place.as_ref();
                let is_there = place.is_some_and(|place| place.checkout == checkout);
                is_there && change.kind == Kind::Own && !change.is_minor
            });
            let mut own = own.map(|change| change.path.as_deref()).peekable();
            let is_test = |path: Option<&Path>| {
                path.is_some_and(|path| is_test_path(&path.to_string_lossy()))
            };
            has_code_here
                && self.places.is_made(checkout)
                && !self.committed.contains(checkout)
                && own.peek().is_some()
                && own.all(is_test)
        };
        let mut asides = Asides::default();
        for (checkout, last) in last {
            let is_work = checkout == self.places.here()
                || of_subagents.contains(checkout)
                || self.delivered.contains(checkout);
            if is_work {
                continue;
            }
            let meant_for = self.meant_for.get(checkout);
            let (is_copy, is_temporary) = (
                copies.contains(checkout),
                self.places.is_temporary(checkout),
            );
            let dropped = self.dropped.get(checkout);
            let is_dropped = dropped.is_some_and(|dropped| dropped.order() > last);
            let is_to_look = meant_for == Some(&MeantFor::Look);
            let is_for_work = meant_for == Some(&MeantFor::Work) && !is_copy;
            let is_to_look = is_to_look || (!is_for_work && is_only_for_tests(checkout));
            if is_dropped || is_to_look || is_copy || (is_temporary && !is_for_work) {
                asides.all.insert(checkout.to_path_buf());
                if is_dropped || is_to_look || (is_copy && is_temporary) {
                    asides.only_tried.insert(checkout.to_path_buf());
                }
            }
        }
        // What came from an aside was not changed where it is now.
        let came = self.changes.iter().filter(|change| change.origin.is_some());
        let came: HashSet<At> = came.map(|change| change.when.order()).collect();
        let is_work = |checkout: &Path| {
            let is_one = checkout == self.places.here() || self.places.is_made(checkout);
            is_one && !asides.has(checkout)
        };
        let has_own_code = self.changes.iter().chain(&self.turned).any(|change| {
            let checkout = change.place.as_ref().map(|place| place.checkout.as_path());
            let checkout = checkout.filter(|checkout| is_work(checkout));
            change.is_of_code()
                && !came.contains(&change.when.order())
                && checkout.is_some_and(|own| !self.is_of_subagent(change.when.seq, own))
        });
        if has_own_code {
            let is_made =
                |aside: &&PathBuf| self.places.is_made(aside) || copies.contains(aside.as_path());
            let made = asides.all.iter().filter(is_made);
            asides.only_tried.extend(made.cloned());
            asides.not_changed_for_it.clone_from(&asides.all);
        }
        let gave = self.changes.iter().filter(|change| {
            let mut to = change.came.iter().map(|(_, to)| to);
            to.any(|to| !asides.has(to))
        });
        let gave = gave.filter_map(|change| Some(&change.place.as_ref()?.checkout));
        let gave: HashSet<PathBuf> = gave.filter(|from| asides.has(from)).cloned().collect();
        asides.only_tried.extend(gave.iter().cloned());
        asides.have_given = gave;
        asides
    }

    /// The checkouts that files were copied to.
    pub(super) fn copied_to(&self) -> HashSet<&Path> {
        let copied = self.copied.iter().filter(|copied| !copied.is_by_git);
        copied.map(|copied| copied.checkout.as_path()).collect()
    }

    /// The checkouts that changes came to.
    pub(super) fn came_to(&self) -> HashSet<&Path> {
        let came = self.changes.iter().filter(|change| change.origin.is_some());
        came.filter_map(|change| Some(change.place.as_ref()?.checkout.as_path()))
            .collect()
    }

    /// The checkouts among those that the work, in `checkouts`, came to or
    /// from that are there to try something in: git has no commit of what came.
    fn tried<'a>(
        &'a self,
        checkouts: &HashSet<PathBuf>,
        arrivals: &HashMap<PathBuf, Arrival>,
        asides: &'a Asides,
        given: &Given,
    ) -> HashMap<&'a Path, Tried<'a>> {
        let ran = |checkout: &Path| {
            let mut places = self.runs.iter().filter_map(|run| run.place.as_ref());
            places.any(|place| is_same(&place.checkout, checkout))
        };
        let is_sure = |checkout: &Path| {
            let arrival = arrivals.get(checkout);
            arrival.is_some_and(|arrival| arrival.sure.is_some())
        };
        let sure = || self.copied.iter().filter(|copied| copied.is_sure);
        let copied = sure().filter(|copied| !copied.is_by_git);
        let copied = copied.map(|copied| copied.checkout.as_path());
        let came_to = self.came_to().into_iter().filter(|to| is_sure(to));
        let with_files: HashSet<&Path> = came_to.chain(copied).collect();
        let by_git = sure().filter(|copied| copied.is_by_git);
        let by_git = by_git.map(|copied| copied.checkout.as_path());
        let updated = self.updates.can_have().map(|(there, _)| there);
        let by_git: HashSet<&Path> = by_git.chain(updated).collect();
        let gave = asides.have_given.iter().map(PathBuf::as_path);
        let gave: HashSet<&Path> = gave.collect();
        let mut tried: HashMap<&Path, Tried> = HashMap::new();
        for checkout in with_files.iter().chain(&by_git).chain(&gave).copied() {
            if checkouts.contains(checkout) {
                continue;
            }
            let has_files = with_files.contains(checkout);
            let is_backup = || self.places.is_loose(checkout) && !ran(checkout);
            // A worktree, only to try something.
            let is_left =
                || self.places.is_temporary(checkout) && !self.committed.contains(checkout);
            let is_copy = self.places.is_for_copies(checkout)
                || (has_files && self.places.is_made(checkout) && is_left())
                || is_backup();
            if is_copy || self.places.is_for_trying(checkout) {
                let one = Tried {
                    checkout,
                    is_new: !has_files,
                    is_copy,
                    is_aside: is_copy || asides.has(checkout),
                    has_given: gave.contains(checkout),
                    given: None,
                    gave: Vec::new(),
                    works: BTreeSet::new(),
                    same: Vec::new(),
                    others: Vec::new(),
                    went: Vec::new(),
                    put_back: Vec::new(),
                    is_by_git: self.places.is_made(checkout),
                    updated: None,
                    left: self.updates.left(checkout),
                    renewed: self.updates.renewed(checkout),
                    back: HashSet::new(),
                };
                tried.insert(checkout, one);
            }
        }
        if tried.is_empty() {
            return tried;
        }
        for (checkout, brought) in self.updates.can_have() {
            if let Some(there) = tried.get_mut(checkout) {
                there.updated = Some(brought);
                let works = brought.values().map(CanHave::of);
                there
                    .works
                    .extend(works.filter(|of| checkouts.contains(*of)));
            }
        }
        for copied in sure() {
            if let Some(there) = tried.get_mut(copied.checkout.as_path()) {
                match checkouts.contains(&copied.from) && !copied.is_without {
                    true => {
                        there.works.insert(&copied.from);
                        there.same.push(Same {
                            when: copied.when,
                            path: copied.to.clone(),
                            is_back: false,
                            is_by_git: copied.is_by_git,
                        });
                    }
                    // `cp -r /tmp/other/src /tmp/try/`
                    false => there.turn(copied.when.order(), Some(copied.to.clone())),
                }
            }
            // `cp -r /tmp/try/src .`
            let from = tried.get_mut(copied.from.as_path());
            if let Some(from) = from.filter(|_| checkouts.contains(&copied.checkout)) {
                if copied.is_all {
                    from.back.insert(copied.when.order());
                }
                if let Ok(inner) = copied.to.strip_prefix(&copied.checkout) {
                    from.works.insert(&copied.checkout);
                    from.same.push(Same {
                        // What the work had there is gone by then.
                        when: When {
                            part: copied.when.part + 1,
                            ..copied.when
                        },
                        path: in_checkout(from.checkout, inner),
                        is_back: true,
                        is_by_git: copied.is_by_git,
                    });
                }
            }
        }
        let changes = self.changes.iter().chain(&self.turned);
        for (nth, change) in changes.enumerate() {
            let at = change.when.order();
            // `cp /tmp/try/src/a.ts src/`
            if let Some(origin) = &change.origin {
                let from = self.place_of(&origin.path).checkout;
                if let Some(there) = tried.get_mut(from.as_path()) {
                    there.back.insert(at);
                }
            }
            let Some(place) = &change.place else {
                continue;
            };
            if matches!(change.kind, Kind::Merged { .. }) && !change.is_uncommitted() {
                tried.remove(place.checkout.as_path());
                continue;
            }
            if let Some(there) = tried.get_mut(place.checkout.as_path()) {
                if let Some(path) = change.restored.as_ref().filter(|_| change.is_put_back) {
                    there.put_back.push((at, path.clone()));
                    continue;
                }
                let came = change.came.iter();
                let back = came.filter(|(_, to)| checkouts.contains(to));
                let back: Vec<&(At, PathBuf)> = back.collect();
                let is_new = || {
                    let is_at = |same: &Same| same.when.order().cmp(&at);
                    there.same.binary_search_by(is_at).is_err()
                };
                let is_other =
                    change.makes_other_code(there.is_aside) || (change.is_of_folder() && is_new());
                // Once it came to the work, both have it, until it is undone
                // here.
                let last = back.iter().map(|(at, _)| *at).max();
                let is_own = change.origin.is_none();
                if is_own && last.is_some() && there.given.is_none_or(|given| at < given) {
                    there.given = Some(at);
                }
                let gave = last.zip(change.path.clone());
                let gave =
                    gave.filter(|_| change.is_uncommitted_at(there.checkout, &self.versions));
                there.gave.extend(gave);
                let turns = change.turns().map(When::order);
                let turns = turns.filter(|turn| is_other && last.is_none_or(|last| *turn > last));
                there.others.extend(turns.map(|at| Turn {
                    at,
                    path: change.is_about().map(Path::to_path_buf),
                    change: nth,
                    is_shown: change.by_tool && change.undoes.is_none(),
                    is_version: change.is_version(),
                    is_uncommitted: change.is_uncommitted_at(there.checkout, &self.versions),
                    is_put_back: false,
                }));
                there
                    .works
                    .extend(back.into_iter().map(|(_, to)| to.as_path()));
            }
        }
        // `git stash`, to see how the tests did before.
        for away in &self.put_away {
            let there = away.place.as_ref().map(|place| place.checkout.as_path());
            if let Some(there) = there.and_then(|there| tried.get_mut(there)) {
                there.put_back_all(away.when.order(), given);
            }
        }
        for (checkout, there) in &mut tried {
            for (came, path) in &there.gave {
                let mut put_back = there.put_back.iter();
                let back = put_back.find(|(at, of)| at > came && is_inside(path, of));
                let change = usize::MAX - there.went.len();
                there.went.extend(back.map(|(at, _)| Turn {
                    at: *at,
                    path: Some(path.clone()),
                    change,
                    is_shown: true,
                    ..Turn::default()
                }));
            }
            for came in given.to(checkout) {
                let change = usize::MAX - there.went.len();
                there.went.extend(came.turned.iter().map(|at| Turn {
                    at: *at,
                    path: came.path.clone(),
                    change,
                    is_shown: true,
                    ..Turn::default()
                }));
            }
        }
        tried
    }

    /// What was done to the work in `checkouts`: see [`Tried::differs`].
    fn done_to(&self, checkouts: &HashSet<PathBuf>) -> Vec<Turn> {
        let mut done = Vec::new();
        let kept = self.changes.iter().filter(|change| change.gone.is_empty());
        for (nth, change) in kept.chain(&self.turned).enumerate() {
            let is_merge = matches!(change.kind, Kind::Merged { .. });
            let is_other = is_merge || change.makes_other_code(true) || change.is_of_folder();
            let checkout = change.place.as_ref().map(|place| &place.checkout);
            let Some(checkout) = checkout.filter(|checkout| checkouts.contains(*checkout)) else {
                continue;
            };
            if !is_other || change.kind == Kind::Possible {
                continue;
            }
            let path = change.is_about();
            let inner = path.and_then(|path| path.strip_prefix(checkout).ok());
            done.extend(change.turns().map(|when| Turn {
                at: when.order(),
                path: inner.map(Path::to_path_buf),
                change: nth,
                is_shown: change.by_tool,
                is_put_back: change.is_put_back,
                ..Turn::default()
            }));
        }
        for away in &self.put_away {
            let place = away.place.as_ref();
            if place.is_some_and(|place| checkouts.contains(&place.checkout)) {
                done.push(Turn {
                    at: away.when.order(),
                    path: None,
                    change: usize::MAX - done.len(),
                    is_put_back: true,
                    ..Turn::default()
                });
            }
        }
        done.sort_by_key(|turn| turn.at);
        done
    }

    /// Marks the runs in a copy that has other code than the work, or that of
    /// the work before something was changed back, and leaves out the copies
    /// that no test passed in.
    pub(super) fn leave_out_copies(
        &mut self,
        checkouts: &HashSet<PathBuf>,
        arrivals: &HashMap<PathBuf, Arrival>,
        asides: &Asides,
        given: &Given,
    ) {
        let tried = self.tried(checkouts, arrivals, asides, given);
        if tried.is_empty() {
            return;
        }
        let work = self.done_to(checkouts);
        let changes = self.changes.iter().chain(&self.turned);
        let undone = Undone::of(&self.turned, &self.doubts, changes);
        let mut runs: HashMap<&Path, Vec<usize>> = HashMap::new();
        for (at, run) in self.runs.iter().enumerate() {
            let there = run.place.as_ref().map(|place| place.checkout.as_path());
            if let Some(there) = there.filter(|there| tried.contains_key(there)) {
                runs.entry(there).or_default().push(at);
            }
        }
        let mut own = self.changes.iter().filter(|change| {
            let place = change.place.as_ref();
            change.kind == Kind::Own && place.is_some_and(|own| checkouts.contains(&own.checkout))
        });
        let first = own.next().map(|change| change.when.order());
        let mut possible: HashMap<&Path, Vec<At>> = HashMap::new();
        for change in &self.changes {
            let place = change.place.as_ref();
            if let Some(place) = place.filter(|_| change.kind == Kind::Possible) {
                let there = possible.entry(&place.checkout).or_default();
                there.push(change.when.order());
            }
        }
        let passes = passes_by_checkout(&self.runs);
        let is_older = |run: &Ran, there: &Tried| {
            run.result == Some(RunResult::Failed)
                && there.works.iter().any(|of| {
                    let both = possible.get(of).zip(passes.get(of));
                    both.is_some_and(|(possible, passes)| there.is_older(run, of, possible, passes))
                })
        };
        let mut others = Vec::new();
        let mut same = Vec::new();
        let mut unseen = Vec::new();
        let mut marks = Vec::new();
        for (checkout, runs) in runs {
            let there = &tried[checkout];
            let works = &there.works;
            let at: Vec<At> = runs
                .iter()
                .map(|run| self.runs[*run].when.order())
                .collect();
            let copied = there.copied();
            let is_in = |inner: &Path, at: At| self.was_made_with(checkout, inner, at);
            let differs = there.differs(&at, &work, is_in);
            for (run, differs) in runs.into_iter().zip(differs) {
                let own = &self.runs[run];
                let ran = own.when.order();
                // What failed there came to the work, which only had more, and
                // was not changed since.
                let has_given = there.given.is_some_and(|given| given < ran);
                let is_for_work = |without: At| {
                    let came = there.back.iter().filter(|at| **at < ran).max();
                    has_given && !own.has_passed() && came.is_none_or(|came| without < *came)
                };
                // The version there is another one, but what was tested came to
                // the work, and so do the runs.
                let is_given = has_given && differs.is_only_version;
                let has_more = differs.has_more && !is_given;
                let lacks = differs.lacks.filter(|_| !own.has_passed());
                let is_without = differs.without.max(lacks);
                let is_without = is_without.is_some_and(|at| !is_for_work(at));
                if has_more || is_without || is_older(own, there) {
                    others.push(run);
                    let can_be_same = differs.can_be_same || differs.is_only_version;
                    let can_be_same = can_be_same && own.has_passed();
                    unseen.extend(can_be_same.then(|| {
                        let copies = || there.copies(ran, &copied, &work, &possible);
                        let there = InCopy {
                            checkout: differs.can_be_same.then(|| checkout.to_path_buf()),
                            can_have: differs.can_have.cloned(),
                            copied: differs.is_only_version.then(copies),
                        };
                        UnseenRun::on_a_copy(own, there)
                    }));
                    continue;
                }
                let is_on_same = there.has_given || there.has_all_before(own.when.order(), first);
                same.push(run);
                for of in works {
                    let place = Place {
                        folder: of.to_path_buf(),
                        checkout: of.to_path_buf(),
                    };
                    let when = |path: Option<&Path>| {
                        let path = path.and_then(|path| path.strip_prefix(of).ok());
                        let path = path.map(|path| checkout.join(path));
                        there.same_before(own.when.order(), path.as_deref())
                    };
                    let mark = undone.mark(own.has_passed(), &place, when);
                    marks.push((run, of.to_path_buf(), is_on_same, mark));
                }
            }
        }
        let copies = tried.values().filter(|there| there.is_copy);
        let copies: HashSet<PathBuf> = copies.map(|there| there.checkout.to_path_buf()).collect();
        let put_back = tried.into_values();
        let put_back = put_back.map(|there| (there.checkout.to_path_buf(), there.put_back));
        let put_back: HashMap<PathBuf, Vec<(At, PathBuf)>> = put_back.collect();
        for run in others {
            self.runs[run].is_on_other = true;
        }
        for run in same {
            self.runs[run].is_on_a_copy();
        }
        self.unseen.extend(unseen);
        for (run, of, is_on_same, mark) in marks {
            let run = &mut self.runs[run];
            run.is_on(mark);
            run.copy_of.push(of);
            run.is_on_same |= is_on_same;
        }
        let is_in_copy = |change: &Change| {
            let there = change.place.as_ref();
            there.is_some_and(|there| copies.contains(&there.checkout))
        };
        let passes = passes_by_checkout(&self.runs);
        let is_tested = |change: &Change| {
            let checkout = change.place.as_ref().map(|place| place.checkout.as_path());
            let there = checkout.and_then(|checkout| passes.get(checkout));
            there.into_iter().flatten().any(|run| {
                run.when.order() > change.when.order()
                    && gap(run, change, change.when, &self.runs, &self.places).is_none()
            })
        };
        // What came there, and was not taken from there to somewhere else.
        let gone: HashSet<(At, PathBuf)> = self
            .changes
            .iter()
            .filter(|change| is_in_copy(change) && change.came.is_empty() && !is_tested(change))
            .filter_map(|change| {
                let origin = change.origin.as_ref()?;
                Some((change.when.order(), origin.path.clone()))
            })
            .collect();
        let is_gone = |at: At, path: &Path| gone.contains(&(at, path.to_path_buf()));
        // What was put back there says nothing about the work.
        self.changes.retain(|change| {
            let there = change.place.as_ref().map(|there| &there.checkout);
            let Some((there, put_back)) = there.and_then(|there| put_back.get_key_value(there))
            else {
                return true;
            };
            let is_it = |(at, path): &(At, PathBuf)| {
                let own = change.path.as_deref();
                *at > change.when.order() && own.is_some_and(|own| is_inside(own, path))
            };
            let is_gone = || {
                change.came.is_empty()
                    && change.is_uncommitted_at(there, &self.versions)
                    && put_back.iter().any(is_it)
            };
            !change.is_put_back && !is_gone()
        });
        self.turned.retain(|change| !is_in_copy(change));
        self.changes.retain(|change| {
            let at = change.when.order();
            let is_there = |path: &Path| !is_gone(at, path);
            let origin = change.origin.as_ref();
            !is_in_copy(change) || origin.is_some_and(|origin| is_there(&origin.path))
        });
        for change in self.changes.iter_mut().chain(&mut self.turned) {
            if let Some(path) = change.path.clone().filter(|_| !change.came.is_empty()) {
                change.came.retain(|(at, _)| !is_gone(*at, &path));
            }
        }
    }
}
