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

use super::super::review::is_inside;
use super::super::review_runs::{EachRun, Went};
use super::super::shell::{is_assignment, program_name, Redirect, RedirectKind, Segment, BOTH};
use super::super::shell_edits::From;
use super::super::test_choice::Chooses;
use super::{holds_tests, Change, Place, Ran, Reader, Relation, TestChange, When, Work};
use std::collections::{HashMap, HashSet};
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
        for copy in inside.into_iter().chain([to.to_path_buf()]) {
            match of.clone().filter(|_| when.is_some()) {
                Some(of) => self.copies.insert(copy, of),
                None => self.copies.remove(&copy),
            };
        }
    }

    /// The file that `cp from to` puts back, and since when the copy is there.
    pub fn of_copy(&self, from: &Path, to: &Path) -> Option<(PathBuf, When)> {
        let (of, since) = self.copies.get(from)?;
        let inside = from.file_name().map(|name| to.join(name));
        (of == to || Some(of) == inside.as_ref()).then(|| (of.clone(), *since))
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
        let commit = self.commits.get(checkout);
        let is_there = |when: When| match from {
            From::Index => true,
            From::Head => commit.is_some_and(|commit| when.order() <= commit.order()),
            From::Other => false,
        };
        let mut staged = self.staged.get(checkout)?.iter().rev();
        let holds = |paths: &[PathBuf]| paths.iter().any(|staged| is_inside(path, staged));
        let last = staged.find(|staged| is_there(staged.when) && holds(&staged.paths))?;
        last.is_known.then_some(last.when)
    }
}

/// Runs between two places of the record can have run on something else than
/// what is there at the end.
pub(super) struct Doubt {
    /// `None`: not known.
    checkout: Option<PathBuf>,
    /// The file or folder that can have been changed back. `None`: not known.
    path: Option<PathBuf>,
    from: When,
    to: When,
    /// What ran in between did not run on it if something changed the file
    /// then. If not, it is not known whether the file is as it was, and that
    /// is a change of its own: this is only about runs that did not pass.
    is_sure: bool,
}

impl Doubt {
    /// Whether it is about the run `run` in `place`.
    fn holds_for(&self, run: &Ran, place: &Place) -> bool {
        let checkout = self.checkout.as_ref();
        checkout.is_none_or(|checkout| *checkout == place.checkout)
            && (self.is_sure || !run.has_passed())
            && run.when.follows(self.from) != Some(false)
            && run.when.follows(self.to) != Some(true)
    }

    /// Whether `change` can have been changed back.
    fn is_about(&self, change: &Change) -> bool {
        let is_it = |path: &Path| change.is_about().is_none_or(|own| is_inside(own, path));
        self.path.as_deref().is_none_or(is_it) && change.when.order() >= self.from.order()
    }
}

impl Change {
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
                self.bring_copy(when, &file, since, is_sure, shown);
            }
        }
        if !new.is_empty() {
            let mut tests = TestChange::default();
            for from in &new {
                tests = tests.and(self.copy_tests(when, from, to));
            }
            // When `to` is a folder, the other copies in it are as they were.
            let copies = std::mem::take(&mut self.versions.copies);
            self.write_file(when, to.to_path_buf(), shown.to_string(), tests);
            self.versions.copies = copies;
        }
        for from in new {
            self.versions.copied(from, to, is_sure.then_some(when));
        }
    }

    /// The copy of `file` that is there since `since` is put in its place.
    pub(super) fn bring_copy(
        &mut self,
        when: When,
        file: &Path,
        since: When,
        is_sure: bool,
        shown: &str,
    ) {
        if is_sure {
            self.put_back(when, file, since, &HashMap::new());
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
            self.put_back(when, &path, since, &inside);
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
    /// are now, if that was not then.
    fn put_back(&mut self, when: When, path: &Path, since: When, inside: &HashMap<PathBuf, When>) {
        self.restored = self.restored.max(when.end);
        self.versions.forget_copy(path);
        self.known.changed(path);
        let place = self.place_at(path);
        let since = |change: &Change| {
            let own = change.is_about().and_then(|own| inside.get(own));
            own.unwrap_or(&since).order()
        };
        let is_before = |change: &Change| change.when.order() < since(change);
        let before = self.changes.iter().filter(|change| is_before(change));
        let known = before.filter_map(|change| change.path.as_deref());
        let known = known.filter(|own| is_inside(own, path) && *own != path);
        let known: HashSet<PathBuf> = known.map(Path::to_path_buf).collect();
        // git leaves a file that it does not have.
        let made = &self.made;
        let is_left = |own: &Path| own != path && made.contains(own) && !known.contains(own);
        let mut unnamed = None;
        for change in &mut self.changes {
            let own = change.is_about();
            if own.is_some_and(|own| is_inside(own, path)) {
                if !own.is_some_and(is_left) {
                    let held = is_before(change) && change.held_at(since(change));
                    change.turn(held, when, false);
                }
            } else if !is_before(change)
                && own.is_none_or(|own| is_inside(path, own))
                && change.is_in(&place)
            {
                // It can have changed this file too.
                unnamed.get_or_insert(change.when);
            }
        }
        if let Some(from) = unnamed {
            self.doubts.push(Doubt {
                checkout: Some(place.checkout),
                path: Some(path.to_path_buf()),
                from,
                to: when,
                is_sure: true,
            });
        }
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
        let first = self.changes.iter().find(is_since).map(|change| change.when);
        if let Some(from) = first {
            self.doubts.push(Doubt {
                checkout: Some(place.checkout),
                path: Some(path.to_path_buf()),
                from,
                to: when,
                is_sure: false,
            });
        }
    }

    /// An edit of the file at `path` that makes the second of the texts
    /// `sides` of the first. Whether it turns another one around, or does one
    /// again that was turned around.
    pub(super) fn turns_around(&mut self, when: When, path: &Path, sides: (u64, u64)) -> bool {
        let (old, new) = sides;
        let opposite = (new, old);
        // Paths are slow to compare, and there can be many changes.
        let is_like_it = |change: &&mut Change| {
            let is_one = change.sides == Some(sides) || change.sides == Some(opposite);
            is_one && change.path.as_deref() == Some(path)
        };
        let of_file = self.changes.iter_mut().rev().filter(is_like_it);
        let mut found = of_file.filter_map(|change| match change.sides? {
            other if other == opposite && !change.is_gone() => Some((change, false)),
            other if other == sides && change.is_gone() => Some((change, true)),
            _ => None,
        });
        let Some((change, holds)) = found.next() else {
            return false;
        };
        change.turn(holds, when, true);
        self.restored = self.restored.max(when.end);
        true
    }

    /// Something put the second of `parts` ([`EditedLines::parts`]) in the
    /// place of the first in the file at `path`. When another thing did the
    /// opposite before it, the file can be again as it was: when that was done.
    ///
    /// [`EditedLines::parts`]: super::EditedLines::parts
    pub(super) fn may_turn_around(
        &mut self,
        when: When,
        path: &Path,
        parts: Option<(u64, u64)>,
    ) -> Option<When> {
        let (old, new) = parts?;
        let mut of_file = self.changes.iter().rev();
        let is_it = |change: &&Change| {
            change.parts == Some((new, old)) && change.path.as_deref() == Some(path)
        };
        let change = of_file.find(is_it)?;
        let from = change.when;
        self.doubts.push(Doubt {
            checkout: change.place.as_ref().map(|place| place.checkout.clone()),
            path: Some(path.to_path_buf()),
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
        let new_tests = self.changes.iter();
        let new_tests = new_tests.filter(|change| change.tests.adds.is_some());
        let new_tests: Vec<&Change> = new_tests.collect();
        for run in &mut self.runs {
            let Some(place) = run.place.clone() else {
                continue;
            };
            for change in self.turned.iter().filter(|change| change.is_in(&place)) {
                match change.differs_from_the_end(run.when) {
                    Some(true) => {
                        run.is_on_undone = true;
                        let lost = match change.is_gone() {
                            true => change.tests.adds,
                            // What it took away was there again.
                            false => change.tests.cut.as_ref().map(|cut| !cut.tests.is_empty()),
                        };
                        run.lost_tests = run.lost_tests.max(lost);
                    }
                    Some(false) => {}
                    None => run.is_on_part = true,
                }
            }
            for doubt in &self.doubts {
                if !doubt.holds_for(run, &place) {
                    continue;
                }
                run.is_on_part = true;
                let can_be_lost = |change: &&Change| {
                    change.is_in(&place)
                        && doubt.is_about(change)
                        && run.when.follows(change.when) != Some(false)
                };
                if run.lost_tests.is_none() && new_tests.iter().any(can_be_lost) {
                    run.lost_tests = Some(false);
                }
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
        let (left_out, kept): (Vec<_>, Vec<_>) =
            undone.partition(|at| self.has_passed_on_work(*at));
        for at in left_out {
            let run = &mut self.runs[at];
            run.is_on_part = true;
            if run.has_tested() {
                self.tests_elsewhere = self.tests_elsewhere.max(Some(run.command));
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
                && !self.has_changed_between(first, second)
                && self.relation(at, &run.scope, other) >= Relation::Maybe
        };
        // The nearest ones first.
        let mut others = (0..at).rev().chain(at + 1..self.runs.len());
        run.result.is_none() || (run.lost_tests.is_none() && others.any(is_one))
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
/// is the last one, or `&&` follows it and each one after it.
pub(super) fn has_worked(segments: &[Segment], at: usize, is_ok: Option<bool>) -> Option<bool> {
    let after = &segments[at..segments.len() - 1];
    let is_known = match is_ok {
        _ if is_in_background(segments, at) => false,
        Some(true) => after.iter().all(|part| part.op == "&&"),
        _ => after.is_empty(),
    };
    is_ok.filter(|_| is_known)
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
    if part.conditional || part.background || part.negated || part.redirects.iter().any(is_quiet) {
        return false;
    }
    if let Some(has_worked) = has_worked(segments, at, is_ok) {
        return has_worked;
    }
    let before = &segments[..at];
    let can_end = |part: &Segment| {
        let first = part.words.first().map(String::as_str);
        part.errexit || matches!(first, Some("exit" | "return" | "exec"))
    };
    if before.iter().any(can_end) || is_ok.is_none() || part.errexit {
        return false;
    }
    // `cd app && cp a.ts /tmp/a.ts; …`: what it waits for works, or says why
    // not.
    for (at, part) in before.iter().enumerate().rev() {
        let has_passed = has_passed(segments, runs, at);
        match part.op {
            "&&" if works(part) || has_passed == Some(true) => {}
            "||" if has_passed == Some(false) => {}
            "||" | "|" | "&&" => return false,
            _ => return true,
        }
    }
    true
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
