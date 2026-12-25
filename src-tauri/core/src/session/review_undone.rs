//! What a session changed and then put back, for [`super::review_work`].
//!
//! Agents break the code to see a test fail, and put it back. They look how
//! the tests do without a fix, and do the fix again. What ran in between did
//! not run on the work as it is at the end, so a pass there is no pass of it.
//! A failure there is one, unless its tests passed on the work: it can have
//! come from what the session changed before. And what passed before the code
//! was changed back did not run after the last change ([`Work::settle_undone`]).
//!
//! That a file is again as it was is known in three ways:
//!
//! - A copy of it came back: `cp a.ts /tmp/a.ts`, …, `cp /tmp/a.ts a.ts`.
//! - git put it back, and got it from the session: `git add`, …, `git
//!   checkout -- a.ts`. What it had before the session is not known: there
//!   can have been changes that it did not have yet.
//! - An edit turned another one around, both by an edit tool, which shows the
//!   whole text that it changed.
//!
//! When something of that sort can have happened, but the record does not
//! show it (`sed -i s/b/a/` after `sed -i s/a/b/`, or after an edit tool made
//! `b` of `a`), what ran in between says nothing about the work
//! ([`super::Ran::is_on_part`]).

use super::super::review::{is_inside, is_same};
use super::super::review_rules::GIT_OPTIONS;
use super::super::review_runners::tool_name;
use super::super::review_runs::{EachRun, Went};
use super::super::shell::{
    is_assignment, program_name, skip_options, Redirect, RedirectKind, Segment, BOTH,
};
use super::super::shell_edits::From;
use super::super::test_choice::Chooses;
use super::{
    holds_tests, At, Change, Place, Ran, Reader, Relation, RunResult, TestChange, When, Work,
};
use std::collections::{HashMap, HashSet};
use std::iter;
use std::path::{Path, PathBuf};

/// Other versions of the files, which can come back.
#[derive(Default)]
pub(super) struct Versions {
    /// The copies of files, by where they are: of which file, and since when.
    copies: HashMap<PathBuf, (PathBuf, When)>,
    /// By checkout, the last one last.
    staged: HashMap<PathBuf, Vec<Staged>>,
    /// By checkout, the last commit.
    commits: HashMap<PathBuf, When>,
    /// The checkouts with more than one.
    many_commits: HashSet<PathBuf>,
    /// The patches, with the last time that one was written, put in or taken
    /// out.
    pub patches: HashMap<PathBuf, When>,
}

/// Something that can have put files back as they were: `git revert`, or `cp -r
/// /tmp/before/src .` when it is not known what is in that folder.
pub(super) struct CanUndo {
    pub when: When,
    pub place: Option<Place>,
    /// The files or folders; `None`: any.
    pub paths: Option<Vec<PathBuf>>,
}

impl CanUndo {
    /// Whether it can have undone what was done to the file of `change`.
    pub fn is_about(&self, change: &Change) -> bool {
        let place = self.place.as_ref();
        let path = change.path.as_deref();
        let has = |paths: &Vec<PathBuf>| {
            path.is_some_and(|path| paths.iter().any(|folder| is_inside(path, folder)))
        };
        place.is_none_or(|place| change.is_in(place)) && self.paths.as_ref().is_none_or(has)
    }
}

/// What went to git's index.
struct Staged {
    /// The files, or folders with all in them.
    paths: Vec<PathBuf>,
    when: When,
    /// As they were then. If not, it is not known what the index has of them.
    is_known: bool,
}

impl Versions {
    /// The file or folder at `path` changed, or what is at it.
    pub fn forget_copy(&mut self, path: &Path) {
        self.copies
            .retain(|copy, _| !is_inside(path, copy) && !is_inside(copy, path));
    }

    /// `cp from to`. Without `when` it is not known whether that worked.
    pub fn copied(&mut self, from: &Path, to: &Path, when: Option<When>) {
        // Of a copy, what that is a copy of.
        let of = self.copies.get(from).cloned();
        let of = of.or(when.map(|when| (from.to_path_buf(), when)));
        // `to` can be a folder.
        let inside = from.file_name().map(|name| to.join(name));
        // What is in a folder is copied again with it.
        let is_again = |copy: &Path, of: &Path, there: &Path| {
            let inner = copy.strip_prefix(there);
            is_inside(copy, there) && inner.is_ok_and(|inner| from.join(inner) == *of)
        };
        self.copies.retain(|copy, (of, _)| {
            let is_again = |there: &PathBuf| is_again(copy, of, there);
            !is_again(&to.to_path_buf()) && !inside.as_ref().is_some_and(is_again)
        });
        for copy in inside.into_iter().chain([to.to_path_buf()]) {
            match of.clone().filter(|_| when.is_some()) {
                Some(of) => self.copies.insert(copy, of),
                None => self.copies.remove(&copy),
            };
        }
    }

    /// The file that `cp from to` puts back, and since when the copy is there.
    pub fn of_copy(&self, from: &Path, to: &Path) -> Option<(PathBuf, When)> {
        if is_pattern(from) {
            return None;
        }
        let inside = from.file_name().map(|name| to.join(name));
        // Or it is in a folder that is a copy.
        from.ancestors().find_map(|copy| {
            let (of, since) = self.copies.get(copy)?;
            let inner = from.strip_prefix(copy).ok()?;
            let of: PathBuf = of.components().chain(inner.components()).collect();
            (of == to || Some(&of) == inside.as_ref()).then_some((of, *since))
        })
    }

    /// Something ran in `checkout` that can have changed the copies there.
    pub fn forget_copies_in(&mut self, checkout: &Path) {
        self.copies.retain(|copy, _| !is_inside(copy, checkout));
    }

    /// `git add paths`; without any, all of the checkout. `is_known`: see
    /// [`Staged`].
    pub fn stage(&mut self, checkout: &Path, paths: &[PathBuf], when: When, is_known: bool) {
        let mut paths = paths.to_vec();
        if paths.is_empty() {
            paths.push(checkout.to_path_buf());
        }
        let staged = self.staged.entry(checkout.to_path_buf()).or_default();
        staged.push(Staged {
            paths,
            when,
            is_known,
        });
    }

    /// What git has of the files of a checkout is no longer known; without
    /// one, of any.
    pub fn forget_git(&mut self, checkout: Option<&Path>) {
        match checkout {
            Some(checkout) => {
                self.staged.remove(checkout);
            }
            None => self.staged.clear(),
        }
    }

    pub fn last_commit(&self, checkout: &Path) -> Option<When> {
        self.commits.get(checkout).copied()
    }

    /// Without `when` it is not known whether there was a commit.
    pub fn commit(&mut self, checkout: &Path, when: Option<When>) {
        let before = match when {
            Some(when) => self.commits.insert(checkout.to_path_buf(), when),
            None => self.commits.remove(checkout),
        };
        if when.is_none() || before.is_some() {
            self.many_commits.insert(checkout.to_path_buf());
        }
    }

    /// Whether there is only one commit of the session in `checkout`.
    pub fn is_first_commit(&self, checkout: &Path) -> bool {
        self.commits.contains_key(checkout) && !self.many_commits.contains(checkout)
    }

    /// When git got what it has of the file at `path`, or of the folder as a
    /// whole. `None`: before the session, or that is not known.
    pub fn since(&self, checkout: &Path, path: &Path, from: From) -> Option<When> {
        match from {
            From::Index => self.since_commit(checkout, path, None),
            From::Head => self.since_commit(checkout, path, Some(self.last_commit(checkout)?)),
            From::Other => None,
        }
    }

    /// The same of what is in a `commit` of the session; without one, in the
    /// index.
    pub fn since_commit(&self, checkout: &Path, path: &Path, commit: Option<When>) -> Option<When> {
        let is_there = |when: When| commit.is_none_or(|commit| when.order() <= commit.order());
        let mut staged = self.staged.get(checkout)?.iter().rev();
        let holds = |paths: &[PathBuf]| paths.iter().any(|staged| is_inside(path, staged));
        let last = staged.find(|staged| is_there(staged.when) && holds(&staged.paths))?;
        last.is_known.then_some(last.when)
    }
}

/// `src/*`
fn is_pattern(path: &Path) -> bool {
    path.to_string_lossy().contains(['*', '?', '[', '{'])
}

/// Runs between two places of the record can have run on something else than
/// what is there at the end.
pub(super) struct Doubt {
    /// `None`: not known.
    checkout: Option<PathBuf>,
    /// The file or folder that can have been changed back. `None`: not known.
    path: Option<PathBuf>,
    /// Which files there it is about, if the record has all of them.
    files: Option<HashSet<PathBuf>>,
    from: When,
    to: When,
    /// What ran in between did not run on it if something changed the file
    /// then. If not, it is not known whether the file is as it was, and that
    /// is a change of its own: this is only about runs that did not pass.
    is_sure: bool,
}

/// When a file or folder was put back the last time, and what: that of then,
/// apart from the changes of which the record has the file.
pub(super) struct PutBack {
    when: At,
    since: At,
}

impl Doubt {
    /// Whether it is about what was in `place` at `when`.
    fn holds_at(&self, when: When, place: &Place) -> bool {
        let checkout = self.checkout.as_ref();
        checkout.is_none_or(|checkout| *checkout == place.checkout)
            && when.follows(self.from) != Some(false)
            && when.follows(self.to) != Some(true)
    }

    /// When this can have undone `change`, and what did it did not say so.
    fn can_have_undone(&self, change: &Change) -> Option<When> {
        let is_since = change.when.order() < self.to.order();
        let is_known = self.is_sure || self.from.order() > change.when.order();
        let own = self.checkout.as_ref();
        let place = change.place.as_ref();
        let is_there = own.is_none_or(|own| place.is_some_and(|place| place.checkout == *own));
        (is_since && !is_known && is_there && self.is_about(change)).then_some(self.to)
    }

    /// Whether `change` can have been changed back.
    fn is_about(&self, change: &Change) -> bool {
        let is_it = |path: &Path| change.is_about().is_none_or(|own| is_inside(own, path));
        self.path.as_deref().is_none_or(is_it) && change.when.order() >= self.from.order()
    }
}

/// What was changed back since, or can have been, for the runs before that.
pub(super) struct Undone<'a> {
    turned: &'a [Change],
    doubts: &'a [Doubt],
    /// The changes that brought tests.
    new_tests: Vec<&'a Change>,
}

/// What [`Undone`] says of one run: the fields of [`Ran`].
#[derive(Clone, Copy, Default)]
pub(super) struct Mark {
    is_on_undone: bool,
    is_on_part: bool,
    lost_tests: Option<bool>,
}

impl<'a> Undone<'a> {
    pub(super) fn of(
        turned: &'a [Change],
        doubts: &'a [Doubt],
        changes: impl Iterator<Item = &'a Change>,
    ) -> Self {
        let new_tests = changes.filter(|change| change.tests.adds.is_some());
        Self {
            turned,
            doubts,
            new_tests: new_tests.collect(),
        }
    }

    /// Whether a run had something else than what is there at the end. It ran
    /// on the files of `place` as they were at the time that `when` says for a
    /// file or folder, or for all of it.
    pub(super) fn mark(
        &self,
        has_passed: bool,
        place: &Place,
        when: impl Fn(Option<&Path>) -> Option<When>,
    ) -> Mark {
        let mut mark = Mark::default();
        for change in self.turned.iter().filter(|change| change.is_in(place)) {
            let Some(when) = when(change.is_about()) else {
                continue;
            };
            match change.differs_from_the_end(when) {
                Some(true) => {
                    mark.is_on_undone = true;
                    let lost = match change.is_gone() {
                        true => change.tests.adds,
                        // What it took away was there again.
                        false => change.tests.cut.as_ref().map(|cut| !cut.tests.is_empty()),
                    };
                    mark.lost_tests = mark.lost_tests.max(lost);
                }
                Some(false) => {}
                None => mark.is_on_part = true,
            }
        }
        let doubts = self.doubts.iter();
        for doubt in doubts.filter(|doubt| doubt.is_sure || !has_passed) {
            let when = when(doubt.path.as_deref());
            let Some(when) = when.filter(|when| doubt.holds_at(*when, place)) else {
                continue;
            };
            // A pass on code that is known to be another says no more than that.
            mark.is_on_part |= !(has_passed && mark.is_on_undone);
            let can_be_lost = |change: &&Change| {
                change.is_in(place)
                    && doubt.is_about(change)
                    && when.follows(change.when) != Some(false)
            };
            if mark.lost_tests.is_none() && self.new_tests.iter().any(can_be_lost) {
                mark.lost_tests = Some(false);
            }
        }
        mark
    }
}

impl Ran {
    fn mark(&self) -> Mark {
        Mark {
            is_on_undone: self.is_on_undone,
            is_on_part: self.is_on_part,
            lost_tests: self.lost_tests,
        }
    }

    /// It ran on a copy of the work. What was put back there later is still as
    /// it was in the work.
    pub(super) fn is_on_a_copy(&mut self) {
        Mark {
            is_on_undone: self.is_on_undone,
            is_on_part: self.is_on_part,
            lost_tests: self.lost_tests,
        } = self.before;
    }

    pub(super) fn is_on(&mut self, mark: Mark) {
        self.is_on_undone |= mark.is_on_undone;
        self.is_on_part |= mark.is_on_part;
        self.lost_tests = self.lost_tests.max(mark.lost_tests);
    }
}

impl Change {
    /// When it was made, and each time that it was undone or done again.
    pub(super) fn turns(&self) -> impl Iterator<Item = When> + '_ {
        let gone = self.gone.iter();
        let turns = gone.flat_map(|(from, to)| [Some(*from), *to]);
        iter::once(self.when).chain(turns.flatten())
    }

    /// The file or folder that it is about, when that is known.
    pub(super) fn is_about(&self) -> Option<&Path> {
        self.path.as_deref().or(self.restored.as_deref())
    }

    /// Whether it held at the place `at` of the record, which is after it.
    fn held_at(&self, at: (u32, usize)) -> bool {
        let mut gone = self.gone.iter();
        !gone.any(|(from, to)| from.order() <= at && to.is_none_or(|to| to.order() > at))
    }

    /// Whether it was undone, and not done again.
    pub(super) fn is_gone(&self) -> bool {
        self.gone.last().is_some_and(|(_, to)| to.is_none())
    }

    /// When it was last undone, or done again.
    pub(super) fn turned(&self) -> When {
        let last = self.gone.last();
        last.map_or(self.when, |(from, to)| to.unwrap_or(*from))
    }

    /// From `when` on it holds, or not.
    pub(super) fn turn(&mut self, holds: bool, when: When, by_edit: bool) {
        if holds != self.is_gone() {
            return;
        }
        match self.gone.last_mut() {
            Some((_, to @ None)) => *to = Some(when),
            _ => self.gone.push((when, None)),
        }
        self.is_turned_by_edit = by_edit;
    }

    /// Whether it held while `run` ran and does not at the end, or the other
    /// way round. `None`: that is not known.
    pub(super) fn differs_from_the_end(&self, run: When) -> Option<bool> {
        if !run.follows(self.when)? {
            return Some(false);
        }
        for (from, to) in &self.gone {
            let is_back = match to {
                Some(to) => run.follows(*to)?,
                None => false,
            };
            if run.follows(*from)? && !is_back {
                return Some(!self.is_gone());
            }
        }
        Some(self.is_gone())
    }
}

impl Reader<'_> {
    /// `cp from to`. `is_sure`: it ran, and worked.
    pub(super) fn copy(
        &mut self,
        when: When,
        paths: &[PathBuf],
        to: &Path,
        is_sure: bool,
        shown: &str,
    ) {
        let back = |from: &&PathBuf| self.versions.of_copy(from, to).is_some();
        let (back, new): (Vec<&PathBuf>, Vec<&PathBuf>) = paths.iter().partition(back);
        for from in back {
            if let Some((file, since)) = self.versions.of_copy(from, to) {
                self.bring_copy(when, from, (&file, since), is_sure, shown);
            }
        }
        if !new.is_empty() {
            let mut tests = TestChange::default();
            for from in &new {
                tests = tests.and(self.copy_tests(when, from, to));
            }
            // When `to` is a folder, the other copies in it are as they were.
            self.keep_copies(|reader| {
                reader.write_file(when, to.to_path_buf(), shown.to_string(), tests)
            });
            self.can_undo_by_copy(when, &new, to);
        }
        for from in new {
            self.versions.copied(from, to, is_sure.then_some(when));
        }
    }

    /// Does `what`, after which all copies are still known.
    pub(super) fn keep_copies(&mut self, what: impl FnOnce(&mut Self)) {
        let copies = std::mem::take(&mut self.versions.copies);
        what(self);
        self.versions.copies = copies;
    }

    /// `cp files to`, or `mv`, of which it is not known what is in the files.
    pub(super) fn can_undo_by_copy(&mut self, when: When, files: &[&PathBuf], to: &Path) {
        let there = |file: &&PathBuf| {
            let is_one = file.extension().is_some() && !is_pattern(file);
            let name = file.file_name().filter(|_| is_one);
            let inside = name.map(|name| to.join(name));
            // All in the folder, for another folder.
            let is_all = !is_one || to.extension().is_some();
            inside.into_iter().chain(is_all.then(|| to.to_path_buf()))
        };
        self.undoing.push(CanUndo {
            when,
            place: Some(self.place_at(to)),
            paths: Some(files.iter().flat_map(there).collect()),
        });
    }

    /// What is at `from`, a copy `of` a file or folder that is there since
    /// that time, is put in its place.
    pub(super) fn bring_copy(
        &mut self,
        when: When,
        from: &Path,
        of: (&Path, When),
        is_sure: bool,
        shown: &str,
    ) {
        let (file, since) = of;
        if is_sure {
            self.put_back(when, file, since, &HashMap::new(), Some(from));
        } else {
            self.doubt(when, file, Some(since));
            let tests = self.forget_tests(file);
            self.write_file(when, file.to_path_buf(), shown.to_string(), tests);
        }
    }

    /// `git checkout -- path`. `is_sure`: it ran, and worked.
    pub(super) fn restore(
        &mut self,
        when: When,
        path: PathBuf,
        from: From,
        is_sure: bool,
        shown: &str,
    ) {
        let checkout = self.place_at(&path).checkout;
        let since = |path: &Path| self.versions.since(&checkout, path, from);
        let inside = self.changes.iter().filter_map(Change::is_about);
        let inside = inside.filter(|own| is_inside(own, &path) && *own != path);
        let inside: HashSet<&Path> = inside.collect();
        let inside = inside
            .into_iter()
            .map(|own| Some((own.to_path_buf(), since(own)?)));
        let inside: Option<HashMap<PathBuf, When>> = inside.collect();
        let since = since(&path);
        let is_known = is_sure && since.is_some() && inside.is_some();
        if let (true, Some(since), Some(inside)) = (is_known, since, inside) {
            self.put_back(when, &path, since, &inside, None);
        } else {
            self.doubt(when, &path, since);
            self.change_from_git(when, path.clone(), from, shown.to_string());
        }
        // `git reset --hard main`: that is the last commit now.
        if from == From::Other && path == checkout {
            self.versions.commit(&checkout, None);
        }
        // git puts the version of a commit in the index too.
        if from != From::Index {
            let is_known = is_known && from == From::Head;
            self.versions.stage(&checkout, &[path], when, is_known);
        }
    }

    /// Whether other tests can run when the file or folder at `path` of
    /// `checkout` is as git had it: it is one of tests or settings, or the
    /// session changed one in it.
    pub(super) fn can_bring_other_tests(&self, path: &Path, checkout: &Path) -> bool {
        let inner = |path: &Path| path.strip_prefix(checkout).unwrap_or(path).to_path_buf();
        let is_one = |path: &Path| {
            let chooses = Chooses::of(&inner(path).to_string_lossy());
            chooses.is_some_and(|chooses| chooses != Chooses::Modules)
        };
        let is_inside = |change: &&Change| {
            let own = change.path.as_deref();
            own.is_some_and(|own| is_inside(own, path) && is_one(own))
        };
        path != checkout && (is_one(path) || holds_tests(&inner(path)) == Some(true))
            || self.changes.iter().any(|change| is_inside(&change))
    }

    /// The file at `path`, or all in the folder, is again as it was at
    /// `since`. `inside`: when some of the files in the folder were as they
    /// are now, if that was not then. `from`: the copy that it was put back
    /// from. What was changed in that came with it before, and does again.
    fn put_back(
        &mut self,
        when: When,
        path: &Path,
        since: When,
        inside: &HashMap<PathBuf, When>,
        from: Option<&Path>,
    ) {
        self.restored = self.restored.max(when.end);
        self.versions.forget_copy(path);
        self.known.changed(path);
        self.doubt_unnamed(when, path, since);
        let since_of = |own: &Path| inside.get(own).unwrap_or(&since).order();
        // What can have been put back since then does not matter any more.
        self.doubts.retain_mut(|doubt| {
            let is_later = |own: &Path| since_of(own) < doubt.to.order();
            let is_over = |own: &Path| {
                let mut others = inside.keys().filter(|other| is_inside(other, own));
                is_inside(own, path) && is_later(own) && others.all(|other| is_later(other))
            };
            if doubt.is_sure || doubt.path.as_deref().is_some_and(is_over) {
                return doubt.is_sure;
            }
            let files = doubt.files.as_mut();
            files.is_none_or(|files| {
                files.retain(|own| !is_over(own));
                !files.is_empty()
            })
        });
        let is_before = |change: &Change, own: &Path| change.when.order() < since_of(own);
        let known = self.changes.iter().filter_map(|change| {
            let own = change.path.as_deref()?;
            let is_one = is_inside(own, path) && own != path && is_before(change, own);
            is_one.then(|| own.to_path_buf())
        });
        let known: HashSet<PathBuf> = known.collect();
        let is_from = |change: &Change| {
            let origin = change.origin.as_ref().map(|origin| &origin.path);
            origin
                .zip(from)
                .is_some_and(|(origin, from)| is_inside(origin, from))
        };
        let again = from.filter(|_| self.changes.iter().any(is_from));
        let again = again.map_or_else(HashSet::new, |from| self.still_at(from));
        let is_again = |change: &Change| {
            let origin = change.origin.as_ref();
            origin.is_some_and(|origin| again.contains(&(change.when.order(), origin.path.clone())))
        };
        // git leaves a file that it does not have.
        let made = &self.made;
        let is_left = |own: &Path| own != path && made.contains(own) && !known.contains(own);
        for change in &mut self.changes {
            let own = change.is_about().filter(|own| is_inside(own, path));
            if let Some(own) = own.filter(|own| !is_left(own)) {
                let held = is_before(change, own) && change.held_at(since_of(own));
                change.turn(held || is_again(change), when, false);
            }
        }
    }

    /// The file or folder at `path` is again as it was at `since`. Until
    /// `when`, something of which the record does not have the files can have
    /// changed it.
    fn doubt_unnamed(&mut self, when: When, path: &Path, since: When) {
        let place = self.place_at(path);
        let is_one = |change: &&Change| {
            let own = change.is_about();
            let is_around = |own: &Path| is_inside(path, own) && !is_same(own, path);
            own.is_none_or(is_around) && change.is_in(&place)
        };
        let unnamed = self.changes.iter().filter(is_one);
        let unnamed: Vec<When> = unnamed.map(|change| change.when).collect();
        let first = |from: At| unnamed.iter().find(|change| change.order() >= from);
        let since = since.order();
        let last = self.put_back.get(path);
        // What was put back then was still there at `since`.
        let is_kept = |last: &&PutBack| {
            last.when < since && first(last.when).is_none_or(|first| first.order() > since)
        };
        let since = last.filter(is_kept).map_or(since, |last| last.since);
        let last = last.filter(|last| last.since == since);
        if let Some(from) = first(last.map_or(since, |last| last.when)) {
            self.doubts.push(Doubt {
                checkout: Some(place.checkout),
                path: Some(path.to_path_buf()),
                files: None,
                from: *from,
                to: when,
                is_sure: true,
            });
        }
        let when = when.order();
        self.put_back
            .insert(path.to_path_buf(), PutBack { when, since });
    }

    /// What is at `path` can be again as it was at `since`; without that, as
    /// it was at the start.
    fn doubt(&mut self, when: When, path: &Path, since: Option<When>) {
        let place = self.place_at(path);
        let is_since = |change: &&Change| {
            let is_about_it = match change.is_about() {
                Some(own) => is_inside(own, path),
                None => change.is_in(&place),
            };
            is_about_it && since.is_none_or(|since| change.when.order() > since.order())
        };
        let mut since = self.changes.iter().filter(is_since).peekable();
        if let Some(first) = since.peek() {
            let from = first.when;
            // git changes no other files than those that something changed.
            let files = since.filter(|change| change.restored.is_none());
            let files = files.map(|change| change.path.clone()).collect();
            self.doubts.push(Doubt {
                checkout: Some(place.checkout),
                path: Some(path.to_path_buf()),
                files,
                from,
                to: when,
                is_sure: false,
            });
        }
    }

    /// An edit of the file at `path` that makes the second of the texts
    /// `sides` of the first. Whether it turns another one around, or does one
    /// again that was undone.
    pub(super) fn turns_around(&mut self, when: When, path: &Path, sides: (u64, u64)) -> bool {
        let (old, new) = sides;
        let doubts = &self.doubts;
        let undone = |change: &Change| {
            let mut doubts = doubts.iter();
            doubts.find_map(|doubt| doubt.can_have_undone(change))
        };
        let is_file = |own: Option<&Path>| own.is_some_and(|own| is_same(own, path));
        let mut latest_first = self.changes.iter_mut().rev();
        let is_turned = latest_first.any(|change| {
            let is_opposite = change.sides == Some((new, old));
            let is_one = is_opposite || change.sides == Some(sides);
            if !is_one || !is_file(change.path.as_deref()) {
                return false;
            }
            match (is_opposite, change.is_gone()) {
                (true, true) => return false,
                (true, false) | (false, true) => {}
                // `git checkout -- a.ts`, and then the same edit works again.
                (false, false) => match undone(change) {
                    Some(undone) => change.turn(false, undone, false),
                    None => return false,
                },
            }
            change.turn(!is_opposite, when, true);
            true
        });
        if is_turned {
            self.restored = self.restored.max(when.end);
        }
        is_turned
    }

    /// Something put the second of `parts` ([`EditedLines::parts`]) in the
    /// place of the first in the file at `path`. When another thing did the
    /// opposite before it, the file can be again as it was: when that was done.
    /// So it can when another one did the same, and that can have been undone.
    ///
    /// [`EditedLines::parts`]: super::EditedLines::parts
    pub(super) fn may_turn_around(
        &mut self,
        when: When,
        path: &Path,
        parts: Option<(u64, u64)>,
    ) -> Option<When> {
        let (old, new) = parts?;
        let is_file = |own: Option<&Path>| own.is_some_and(|own| is_same(own, path));
        let mut latest_first = self.changes.iter().rev();
        let undone = |change: &Change| {
            let mut doubts = self.doubts.iter();
            doubts.find_map(|doubt| doubt.can_have_undone(change))
        };
        let (change, from) = latest_first.find_map(|change| {
            let is_opposite = change.parts == Some((new, old));
            let is_one = is_opposite || change.parts == Some((old, new));
            if !is_one || !is_file(change.path.as_deref()) {
                return None;
            }
            match is_opposite {
                true => Some((change, change.when)),
                false => Some((change, undone(change)?)),
            }
        })?;
        self.doubts.push(Doubt {
            checkout: change.place.as_ref().map(|place| place.checkout.clone()),
            path: Some(path.to_path_buf()),
            files: None,
            from,
            to: when,
            is_sure: false,
        });
        Some(from)
    }

    /// The patch at `path` was put in or taken out. When that is not the
    /// first thing that was done with it, it can undo the last one: `git diff
    /// > fix.patch && git checkout -- src`, …, `git apply fix.patch`.
    pub(super) fn patched(&mut self, when: When, path: PathBuf, place: Option<&Place>) {
        if let Some(from) = self.versions.patches.insert(path, when) {
            self.doubts.push(Doubt {
                checkout: place.map(|place| place.checkout.clone()),
                path: None,
                files: None,
                from,
                to: when,
                is_sure: false,
            });
        }
    }

    /// Where the file or folder at `path` is.
    pub(super) fn place_at(&self, path: &Path) -> Place {
        match path.extension().is_some() {
            true => self.place_of(path),
            false => self.places.look_up(path),
        }
    }

    /// Marks the runs that did not run on what is there at the end, and takes
    /// the changes that are gone from the others.
    pub(super) fn leave_out_what_is_undone(&mut self) {
        let turned = self.changes.iter();
        self.turned = turned
            .filter(|change| !change.gone.is_empty())
            .cloned()
            .collect();
        let undone = Undone::of(&self.turned, &self.doubts, self.changes.iter());
        for run in &mut self.runs {
            if let Some(place) = &run.place {
                let mark = undone.mark(run.has_passed(), place, |_| Some(run.when));
                run.before = run.mark();
                run.is_on(mark);
            }
        }
        self.changes.retain(|change| !change.is_gone());
        self.turned.sort_by_key(|change| change.turned().order());
    }
}

impl Work {
    /// Decides which of the runs on code that was changed back since say
    /// something about the work: a failure of tests that never passed on it,
    /// and a pass that no other one stands for.
    pub(super) fn settle_undone(mut self) -> Self {
        let undone = (0..self.runs.len()).filter(|at| self.runs[*at].is_on_undone);
        let (mut left_out, kept): (Vec<_>, Vec<_>) =
            undone.partition(|at| self.has_passed_on_work(*at) || self.has_passed_elsewhere(*at));
        let older = (0..self.runs.len()).filter(|at| !self.runs[*at].is_on_undone);
        let older: Vec<usize> = older.filter(|at| self.has_passed_elsewhere(*at)).collect();
        for at in &older {
            self.runs[*at].is_on_older = true;
        }
        left_out.extend(older);
        for at in left_out {
            let run = &mut self.runs[at];
            run.is_on_part = true;
            if run.has_tested() {
                let ran = run.result.map(|result| (run.command, result));
                let both = ran.into_iter().chain(self.tests_elsewhere);
                self.tests_elsewhere = both.max_by_key(|(command, _)| *command);
            }
            self.in_part.insert(run.command);
        }
        for run in kept {
            let run = &mut self.runs[run];
            run.is_on_undone &= run.is_on_part || run.has_passed();
        }
        self
    }

    /// Whether the tests of the run `at`, on code that was changed back since,
    /// passed on the work too, or can have, and the session had changed
    /// nothing else in between.
    pub(super) fn has_passed_on_work(&self, at: usize) -> bool {
        let run = &self.runs[at];
        let is_one = |other: usize| {
            let pass = &self.runs[other];
            let (first, second) = if other < at { (pass, run) } else { (run, pass) };
            pass.has_passed()
                && pass.is_on_work()
                && !self.has_changed_between(Some(first), second)
                && self.relation(at, &run.scope, other) >= Relation::Maybe
        };
        // The nearest ones first.
        let mut others = (0..at).rev().chain(at + 1..self.runs.len());
        run.result.is_none() || (run.lost_tests.is_none() && others.any(is_one))
    }

    /// Whether the tests of the run `at`, which failed, passed in a copy or a
    /// worktree, and what they passed on there came here after it failed: a fix
    /// is made and tested in a copy, and the tests fail without it.
    fn has_passed_elsewhere(&self, at: usize) -> bool {
        let run = &self.runs[at];
        let own = run.place.as_ref().map(|place| &place.checkout);
        let is_one = run.result == Some(RunResult::Failed) && run.lost_tests.is_none();
        let Some(own) = own.filter(|_| is_one && !run.is_on_part && !run.is_on_other) else {
            return false;
        };
        let has_come = |(when, to): &(At, PathBuf)| *when > run.when.order() && to == own;
        let mut others = self.runs[..at].iter().rev().chain(&self.runs[at + 1..]);
        others.any(|pass| {
            let is_it = pass.has_passed() && pass.came.iter().any(has_come);
            let there = pass.place.as_ref().filter(|_| is_it);
            there.is_some_and(|there| {
                let moved = pass.scope.moved(&there.checkout, own);
                // A worktree can lack what was not committed.
                let had_all = Some(pass).filter(|pass| pass.copy_of.contains(own));
                pass.is_on_work()
                    && moved.rerun_of(&run.scope) == Relation::Covers
                    && !pass.has_fewer_than(run)
                    && !self.has_changed_between(had_all, run)
            })
        })
    }
}

/// Whether the part `at` of a command runs in the background: `a && b &`. How
/// the command ended says nothing about it.
pub(super) fn is_in_background(segments: &[Segment], at: usize) -> bool {
    // How deep in the groups each part ends, from where this one is, and the
    // depth at which `&` is about it too.
    let (mut depth, mut own) = (0, 0);
    for (nth, part) in segments[at..].iter().enumerate() {
        let opens = if nth > 0 { part.opens.len() } else { 0 };
        depth += opens as i64 - part.closes as i64;
        if depth > own {
            continue;
        }
        match part.op {
            _ if part.background => return true,
            "&" => return true,
            "&&" | "||" | "|" => {}
            _ => own = depth - 1,
        }
    }
    false
}

/// Whether the part `at` of a command worked, by how that ended (`is_ok`): it
/// is the last one, or `&&` follows it and each one after it. Or by what one of
/// the `runs` printed that waited for it.
pub(super) fn has_worked(
    segments: &[Segment],
    runs: &[EachRun],
    at: usize,
    is_ok: Option<bool>,
) -> Option<bool> {
    if has_led_to_a_run(segments, runs, at) {
        return Some(true);
    }
    let after = &segments[at..segments.len() - 1];
    // `b` of `a || b` ran only when `a` failed.
    let is_instead = || waited_for(segments, at).any(|before| segments[before].op == "||");
    let is_known = match is_ok {
        _ if is_in_background(segments, at) => false,
        Some(true) => after.iter().all(|part| part.op == "&&") && !is_instead(),
        _ => after.is_empty(),
    };
    is_ok.filter(|_| is_known)
}

/// Whether one of the `runs` that waited for the part `at` to work ran, as its
/// output shows: `npm test` of `cp -r . ../try && cd ../try && npm test`.
fn has_led_to_a_run(segments: &[Segment], runs: &[EachRun], at: usize) -> bool {
    let part = &segments[at];
    if part.op != "&&" || part.negated || part.conditional {
        return false;
    }
    let mut after = runs.iter();
    after.any(|run| {
        let has_printed = run.at > at && run.went.has_printed();
        let waited: Vec<usize> = match has_printed {
            true => waited_for(segments, run.at).collect(),
            false => Vec::new(),
        };
        let mut since = waited.iter().take_while(|before| **before >= at);
        // `npm test` of `a && b || npm test` ran because one of them failed.
        waited.contains(&at) && since.all(|before| segments[*before].op != "||")
    })
}

/// The parts of a command that the part `at` waits for, the nearest first: `cd
/// app` and `make` of `cd app && make && ./a.sh`. Not what is before a `;`, nor
/// what is in a group of its own there, but for the last one of it.
fn waited_for(segments: &[Segment], at: usize) -> impl Iterator<Item = usize> + '_ {
    // Whether a `;` came, at the depth of the group that it is in, and how
    // deep in another group a part is.
    let (mut is_free, mut inner) = (false, 0);
    (0..at).rev().filter(move |at| {
        let opens = segments[at + 1].opens.len();
        is_free &= opens <= inner;
        inner = inner.saturating_sub(opens);
        let part = &segments[*at];
        let is_one = inner == 0 && !is_free;
        inner += part.closes;
        let waits = matches!(part.op, "&&" | "||" | "|");
        is_free |= is_one && !waits;
        is_one && waits
    })
}

/// Whether the run `at` passed, by itself: it is not known what `npm test |
/// tail` gives to the `&&` after it.
fn has_passed(segments: &[Segment], runs: &[EachRun], at: usize) -> Option<bool> {
    let is_piped = at > 0 && segments[at - 1].op == "|";
    let run = runs.iter().find(|run| run.at == at && !is_piped)?;
    match run.went {
        Went::Passed(_) => Some(true),
        Went::Failed(_) | Went::NotRun { failed: true } => Some(false),
        _ => None,
    }
}

/// Whether the part `at` of a command did not run, for what came of one of
/// the `runs` before it: `npm test && git commit`.
pub(super) fn is_skipped(segments: &[Segment], runs: &[EachRun], at: usize) -> bool {
    for before in (0..at).rev() {
        let has_passed = has_passed(segments, runs, before);
        match segments[before].op {
            "&&" if has_passed == Some(false) => return true,
            "&&" | "|" => {}
            "||" => return has_passed == Some(true),
            _ => return false,
        }
    }
    false
}

/// Whether the part `at` of a command ran and worked, by its place in the
/// text and what came of the `runs` before it. `is_ok`: how the command
/// ended, when that is known. A part that does not work says so, if its
/// errors are not thrown away: see [`super::super::git_output`].
pub(super) fn is_sure(
    segments: &[Segment],
    runs: &[EachRun],
    at: usize,
    is_ok: Option<bool>,
) -> bool {
    let part = &segments[at];
    let is_quiet = |to: &Redirect| matches!(to.fd, 2 | BOTH) && to.kind != RedirectKind::Dup;
    if part.conditional || part.background || part.negated {
        return false;
    }
    if has_led_to_a_run(segments, runs, at) {
        return true;
    }
    if part.redirects.iter().any(is_quiet) {
        return false;
    }
    if let Some(has_worked) = has_worked(segments, runs, at, is_ok) {
        return has_worked && has_run(segments, runs, at, is_ok);
    }
    let is_piped = at > 0 && segments[at - 1].op == "|";
    let can_end = segments[..=at].iter().any(|part| part.errexit);
    // One that does not work says why not.
    !can_end && !is_piped && is_ok.is_some() && has_run(segments, runs, at, is_ok)
}

/// Whether the part `at` of a command ran, whatever came of it.
pub(super) fn has_run(
    segments: &[Segment],
    runs: &[EachRun],
    at: usize,
    is_ok: Option<bool>,
) -> bool {
    if segments[at].conditional {
        return false;
    }
    let has_ended_well = is_ok == Some(true);
    let before = &segments[..at];
    let can_end = |part: &Segment| {
        let mut words = part.words.iter().map(String::as_str);
        let is_end = matches!(words.next(), Some("exit" | "return" | "exec"));
        // `cd app || exit 1; ./gen.sh`
        let is_failure = words.next().is_some_and(|code| code != "0");
        (part.errexit && !has_ended_well) || (is_end && !(is_failure && has_ended_well))
    };
    // It is not known how far one came that did not end.
    let is_open = is_ok.is_none() && !before.iter().all(works);
    if is_open || before.iter().any(can_end) {
        return false;
    }
    // Then all that it waits for worked too.
    let has_worked = has_worked(segments, runs, at, is_ok) == Some(true);
    waited_for(segments, at).all(|at| {
        let part = &segments[at];
        let has_passed = has_passed(segments, runs, at);
        match part.op {
            "&&" => has_worked || works(part) || has_passed == Some(true),
            "||" => has_passed == Some(false),
            _ => true,
        }
    })
}

/// The command of a part that is git's: `pull` of `git -C app pull`, and what
/// is after it.
fn git_command(part: &Segment) -> Option<(&str, &[String])> {
    let at = part.words.iter().position(|word| !is_assignment(word))?;
    let is_git = tool_name(&part.words[at]) == "git";
    let at = skip_options(&part.words, at + 1, GIT_OPTIONS);
    let command = part.words.get(at).filter(|_| is_git)?;
    Some((command, &part.words[at + 1..]))
}

/// Whether the part `at` of a command is one of git's that did nothing, when
/// all that git says in the output is that it refused.
pub(super) fn is_refused(segments: &[Segment], runs: &[EachRun], at: usize) -> bool {
    let part = &segments[at];
    let Some((command, args)) = git_command(part) else {
        return false;
    };
    let is_one = match command {
        // They can have done a part of it.
        "am" => false,
        "cherry-pick" | "revert" => {
            let names = args.iter().filter(|arg| !arg.starts_with('-'));
            names.count() < 2 && !args.iter().any(|arg| arg.contains(".."))
        }
        _ => true,
    };
    // What the others print is not git's, or was done before this one.
    let is_silent = |other: usize| {
        let part = &segments[other];
        let is_waited_for = || other < at && segments[other..at].iter().all(|part| part.op == "&&");
        let is_fetch = || git_command(part).is_some_and(|(command, _)| command == "fetch");
        let is_shown = || {
            let name = part.words.first().map(|word| tool_name(word));
            let shows = ["cat", "head", "tail", "tee"];
            other > at
                && segments[other - 1].op == "|"
                && name.is_some_and(|name| shows.contains(&name.as_str()))
        };
        let mut started = runs.iter().filter(|run| run.at == other);
        let is_not_started = started.any(|run| matches!(run.went, Went::NotRun { .. }));
        is_not_started || works(part) || is_shown() || (is_waited_for() && is_fetch())
    };
    let mut others = (0..segments.len()).filter(|other| *other != at);
    is_one && part.times == Some(1) && !part.conditional && others.all(is_silent)
}

/// Whether the part `at` of a command can change files also when git says that
/// it is on that branch already: `git checkout -f main`.
pub(super) fn is_forced(part: &Segment) -> bool {
    let options = ["-f", "--force", "--discard-changes"];
    let mut words = part.words.iter();
    words.any(|word| options.contains(&word.as_str()))
}

/// Whether a command that `&&` follows can be taken to work.
pub(super) fn works(part: &Segment) -> bool {
    let program = part.words.iter().find(|word| !is_assignment(word));
    program.is_none_or(|program| {
        let programs = "cd pushd popd mkdir echo printf export set true : cp source . chmod";
        programs
            .split(' ')
            .any(|name| name == program_name(program))
    })
}
