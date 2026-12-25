//! The tests that were taken away after they failed, for
//! [`super::review_work`].
//!
//! When a test that failed is gone, it is no wonder that all others pass. It
//! can go with its file (`rm a.test.ts`), by an edit, or by a command that
//! writes the whole file (`cat > a.test.ts <<EOF`) and does not say what it
//! leaves out. So the tests of each file are kept while the record is read
//! ([`KnownTests`]), and those that a change took away have to be there at the
//! end ([`Work::taken`]).
//!
//! The record does not always show them: a file can be older than the session,
//! or `sed -i 10,20d` changed it. Then only the numbers of tests tell that none
//! is missing ([`Work::are_counted_again`]).
//!
//! A test that has another name now is not told from another test. So nothing
//! is taken for gone when there are as many new ones.
//!
//! A test can also be there and not run any more: the settings of the tool
//! leave it out, or a condition is before it ([`super::super::test_choice`]).
//! Then too the numbers have to tell.

use super::super::activity::Before;
use super::super::review::{is_inside, is_test_path, RunResult};
use super::super::review_runners::name_parts;
use super::super::skipped_tests::EditedLines;
use super::super::test_choice::{Chooses, Settings};
use super::{
    extension, is_code, At, Change, Edit, Kind, Place, Ran, Reader, Relation, Stands, When, Work,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsStr;
use std::ops::Bound;
use std::path::{Path, PathBuf};

/// What a change does to the tests in its files.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct TestChange {
    /// It added tests, or, with `false`, can have.
    pub adds: Option<bool>,
    /// What it took away, or can have.
    pub cut: Option<Cut>,
    /// It can change which tests run, though each of them is still there.
    pub chooses: bool,
    /// How many tests more there are with it, as far as their names tell.
    pub more: i64,
}

/// Tests that a change took out of files.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Cut {
    /// By the numbers of their names ([`EditedLines::tests`]).
    pub tests: Vec<u64>,
    /// There are no others. If not, the record does not show whether it took
    /// more.
    pub is_all: bool,
}

/// What was in a file or folder that is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Removed {
    /// By its name no tests of the project, or the session made it.
    Other,
    Tests,
    /// The file with the tests is there, and nothing in it.
    Emptied,
}

/// The tests in each file. The files in a folder are next to each other here.
#[derive(Default)]
pub(super) struct KnownTests(BTreeMap<PathBuf, InFile>);

#[derive(Default)]
struct InFile {
    /// Those that are known to be in it, and since when.
    tests: HashMap<u64, At>,
    /// There are no others.
    is_all: bool,
    /// The file is not there now. What was in it counts when it is written
    /// again.
    is_gone: bool,
}

/// The files that can hold tests, as the record named them.
#[derive(Default)]
pub(super) struct Named {
    /// Without what is before the first folder that it names.
    paths: HashSet<String>,
    /// `cat test/*.test.ts`: what is before the star and after it.
    patterns: HashSet<(String, String)>,
}

impl Named {
    /// Looks for them in the text of a command, or in what another tool was
    /// asked for.
    pub fn read(&mut self, text: &str) {
        // That is how Codex makes a file.
        if text.contains("*** Begin Patch") {
            return;
        }
        let is_of_path = |c: char| c.is_alphanumeric() || "/._-*".contains(c);
        for word in text.split(|c| !is_of_path(c)) {
            let name = word.rsplit('/').next().unwrap_or(word);
            if !name.contains('.') {
                continue;
            }
            if let Some((start, end)) = name.split_once('*') {
                let end = end.rsplit('*').next().unwrap_or(end);
                let pattern = (start.to_string(), end.to_string());
                self.patterns.insert(pattern);
            } else if EditedLines::can_hold_tests(word) {
                let parts = word.split('/');
                let parts = parts.filter(|part| !matches!(*part, "" | "." | ".."));
                self.paths.insert(parts.collect::<Vec<_>>().join("/"));
            }
        }
    }

    /// Whether one of them can be the file at `path`.
    fn holds(&self, path: &Path) -> bool {
        let parts = path.iter().rev().filter_map(OsStr::to_str);
        let mut end = String::new();
        for part in parts.filter(|part| *part != "/") {
            end = match end.is_empty() {
                true => part.to_string(),
                false => format!("{part}/{end}"),
            };
            if self.paths.contains(&end) {
                return true;
            }
        }
        let name = path.file_name().and_then(OsStr::to_str).unwrap_or_default();
        let mut patterns = self.patterns.iter();
        patterns
            .any(|(start, end)| name.starts_with(start.as_str()) && name.ends_with(end.as_str()))
    }
}

impl TestChange {
    /// The record does not show what it did.
    fn unknown() -> Self {
        Self {
            adds: Some(false),
            cut: Some(Cut::default()),
            ..Self::default()
        }
    }

    /// `chooses`: see [`Self::chooses`].
    pub fn choosing(mut self, chooses: bool) -> Self {
        self.chooses |= chooses;
        if chooses {
            self.adds = self.adds.max(Some(false));
        }
        self
    }

    pub fn and(mut self, other: Self) -> Self {
        self.adds = self.adds.max(other.adds);
        self.cut = match (self.cut, other.cut) {
            (Some(mut own), Some(other)) => {
                own.tests.extend(other.tests);
                own.is_all &= other.is_all;
                Some(own)
            }
            (own, other) => own.or(other),
        };
        self.chooses |= other.chooses;
        self.more += other.more;
        self
    }
}

impl KnownTests {
    /// Something wrote the whole file at `path`, with the tests `now` in it,
    /// if the record shows them. `can_replace`: there can have been a file
    /// that the record does not show.
    fn written(
        &mut self,
        path: &Path,
        at: At,
        now: Option<&[u64]>,
        can_replace: bool,
    ) -> TestChange {
        let tests = now.unwrap_or_default().iter();
        let file = InFile {
            tests: tests.map(|test| (*test, at)).collect(),
            is_all: now.is_some(),
            is_gone: false,
        };
        self.put(path, file, can_replace)
    }

    fn put(&mut self, path: &Path, mut file: InFile, can_replace: bool) -> TestChange {
        let before = self.0.remove(path);
        for (test, since) in &mut file.tests {
            let there = before.as_ref().filter(|before| !before.is_gone);
            if let Some(before) = there.and_then(|before| before.tests.get(test)) {
                *since = *before;
            }
        }
        let new: HashSet<u64> = file.tests.keys().copied().collect();
        let is_all = file.is_all;
        self.0.insert(path.to_path_buf(), file);
        let was_all = before.as_ref().map_or(!can_replace, |before| before.is_all);
        let before = before.unwrap_or_default();
        let old: HashSet<u64> = before.tests.keys().copied().collect();
        let adds = match new.difference(&old).next() {
            Some(_) => Some(true),
            None => (!is_all).then_some(false),
        };
        let cut = match is_all {
            true => cut(&old, &new, was_all),
            false => (!was_all || !old.is_empty()).then(Cut::default),
        };
        let more = match is_all && was_all {
            // They went with the file.
            true if before.is_gone => less(&new, &HashSet::new()),
            true => less(&new, &old),
            false => 0,
        };
        TestChange {
            adds,
            cut,
            more,
            ..TestChange::default()
        }
    }

    /// `cp from to`: the file at `from`, or all in the folder, is at `to` too.
    fn copied(&mut self, from: &Path, to: &Path, at: At, can_replace: bool) -> TestChange {
        let is_file = self.0.contains_key(from) || from.extension().is_some();
        let copy = |file: &InFile| InFile {
            tests: file.tests.keys().map(|test| (*test, at)).collect(),
            is_all: file.is_all,
            is_gone: false,
        };
        if is_file {
            let own = self.0.get(from).filter(|file| !file.is_gone);
            let own = own.map(copy).unwrap_or_default();
            return self.put(to, own, can_replace);
        }
        let since = (Bound::Included(from), Bound::Unbounded);
        let there = self.0.range::<Path, _>(since);
        let there = there.take_while(|(path, _)| is_inside(path, from));
        let there = there.filter(|(_, file)| !file.is_gone);
        let inside = there.filter_map(|(path, file)| {
            let inner = path.strip_prefix(from).ok()?;
            Some((to.join(inner), copy(file)))
        });
        let inside: Vec<(PathBuf, InFile)> = inside.collect();
        // It can have files that the record does not show.
        let others = TestChange {
            adds: Some(false),
            cut: can_replace.then(Cut::default),
            ..TestChange::default()
        };
        inside.into_iter().fold(others, |change, (path, file)| {
            change.and(self.put(&path, file, can_replace))
        })
    }

    /// An edit took the first of `tests` out of the file at `path`, and put
    /// the second in it. `None`: the record does not show it. `can_cut`: it can
    /// have taken out more.
    fn edited(
        &mut self,
        path: &Path,
        at: At,
        tests: Option<&(Vec<u64>, Vec<u64>)>,
        can_cut: bool,
    ) -> TestChange {
        let as_set = |tests: &[u64]| -> HashSet<u64> { tests.iter().copied().collect() };
        let shown = tests.map(|(gone, new)| (as_set(gone), as_set(new)));
        let is_known = shown.is_some() && !can_cut;
        let (gone, new) = shown.unwrap_or_default();
        let file = self.0.entry(path.to_path_buf()).or_default();
        if is_known {
            file.is_gone = false;
            file.tests.retain(|test, _| !gone.contains(test));
            for test in &new {
                file.tests.entry(*test).or_insert(at);
            }
        } else {
            *file = InFile::default();
        }
        TestChange {
            adds: match new.is_empty() {
                false => Some(true),
                true => (!is_known).then_some(false),
            },
            cut: cut(&gone, &new, is_known).filter(|_| is_known || can_cut),
            more: less(&new, &gone),
            ..TestChange::default()
        }
    }

    /// Something changed the file at `path`, or files in that folder, and the
    /// record does not show how.
    pub fn changed(&mut self, path: &Path) {
        for file in self.at(path) {
            *file = InFile::default();
        }
    }

    /// The file or folder at `path` was taken away. `can_have`: there can have
    /// been tests in it that the record does not show.
    fn removed(&mut self, path: &Path, can_have: bool) -> TestChange {
        let mut tests = Vec::new();
        let mut is_all = !can_have || self.0.contains_key(path);
        for file in self.at(path).into_iter().filter(|file| !file.is_gone) {
            file.is_gone = true;
            is_all &= file.is_all;
            tests.extend(file.tests.keys());
        }
        if !is_all && path.extension().is_some() {
            let file = self.0.entry(path.to_path_buf()).or_default();
            file.is_gone = true;
        }
        let has_any = !is_all || !tests.is_empty();
        TestChange {
            more: -i64::try_from(tests.len()).unwrap_or(i64::MAX),
            cut: has_any.then_some(Cut { tests, is_all }),
            ..TestChange::default()
        }
    }

    /// The file at `path`, or those in the folder.
    fn at(&mut self, path: &Path) -> Vec<&mut InFile> {
        // Most are files, and there can be many.
        if self.0.contains_key(path) {
            return self.0.get_mut(path).into_iter().collect();
        }
        let is_folder = path.extension().is_none();
        let since = (Bound::Included(path), Bound::Unbounded);
        let all = self.0.range_mut::<Path, _>(since).filter(|_| is_folder);
        let inside = all.take_while(|(file, _)| is_inside(file, path));
        inside.map(|(_, file)| file).collect()
    }

    /// The files in which each test is, and since when.
    fn by_test(&self) -> HashMap<u64, Vec<(At, &Path)>> {
        let mut found: HashMap<u64, Vec<(At, &Path)>> = HashMap::new();
        for (path, file) in self.0.iter().filter(|(_, file)| !file.is_gone) {
            for (test, at) in &file.tests {
                found.entry(*test).or_default().push((*at, path));
            }
        }
        found
    }
}

/// How many more `some` are than `others`.
fn less(some: &HashSet<u64>, others: &HashSet<u64>) -> i64 {
    let count = |tests: &HashSet<u64>| i64::try_from(tests.len()).unwrap_or(i64::MAX);
    count(some) - count(others)
}

/// What is missing when there were the tests `old`, and are `new` now.
/// `is_all`: there were no others.
fn cut(old: &HashSet<u64>, new: &HashSet<u64>, is_all: bool) -> Option<Cut> {
    let gone: Vec<u64> = old.difference(new).copied().collect();
    // With as many new ones, they can have other names now.
    let is_less = gone.len() > new.difference(old).count();
    let tests = if is_less { gone } else { Vec::new() };
    (is_less || !is_all).then_some(Cut { tests, is_all })
}

impl Reader<'_> {
    /// What was at `path`, which is gone, and what that does to the tests.
    /// `is_deep`: it can be a folder.
    pub(super) fn take_away(&mut self, path: &Path, is_deep: bool) -> (Removed, TestChange) {
        let checkout = self.place_of(path).checkout;
        let inner = path.strip_prefix(&checkout).unwrap_or(path);
        let holds = holds_tests(inner);
        let is_made = self.made.contains(path);
        let removed = match holds {
            Some(true) if !is_made => Removed::Tests,
            _ => Removed::Other,
        };
        // `rm -r src/login`, `rm *login*`
        let can_hold = match path.extension() {
            _ if can_stand_for_tests(inner) => true,
            None if holds == Some(false) => is_deep && can_hold_tests(inner),
            _ => can_hold_tests(inner),
        };
        let gone = self.known.removed(path, can_hold && !is_made);
        // The tests in a file are known by their names.
        let chooses = Chooses::of(&inner.to_string_lossy());
        let is_read = matches!(
            chooses,
            Some(Chooses::Settings(_) | Chooses::Selection(_) | Chooses::Data)
        );
        (
            removed,
            gone.choosing(is_read && !is_made && holds != Some(true)),
        )
    }

    /// Whether a command that says `text` can have changed which tests run by
    /// what it did to the file at `path`. `shown`: whether what the record
    /// shows of the change can.
    pub(super) fn can_choose(&self, path: &Path, text: &str, shown: Option<bool>) -> bool {
        let checkout = self.place_of(path).checkout;
        let inner = path.strip_prefix(&checkout).unwrap_or(path);
        let chooses = Chooses::of(&inner.to_string_lossy());
        chooses.is_some_and(|chooses| shown.unwrap_or_else(|| chooses.is_in(text)))
    }

    /// A command wrote the file at `path` whole, with the text `now`, if the
    /// record shows it. Whether other tests can run since.
    pub(super) fn can_choose_anew(&self, path: &Path, now: Option<&str>) -> bool {
        let checkout = self.place_of(path).checkout;
        let inner = path.strip_prefix(&checkout).unwrap_or(path);
        let inner = inner.to_string_lossy();
        let is_seen = || self.is_seen(path);
        match Chooses::of(&inner) {
            Some(Chooses::Settings(_) | Chooses::Selection(_)) => {
                let mut lines = EditedLines::of(&inner);
                lines.replace("", now.unwrap_or_default());
                now.is_none() || lines.chooses() || is_seen()
            }
            Some(Chooses::Data) => is_seen(),
            _ => false,
        }
    }

    /// The file or folder at `from` is now at `to`, or in that folder. What was
    /// at `from`, and what that does to the tests in both places. `by_git`: it
    /// writes over no file.
    pub(super) fn move_tests(
        &mut self,
        when: When,
        from: &Path,
        to: &Path,
        by_git: bool,
    ) -> (Removed, TestChange, TestChange) {
        let to = moved_to(from, to);
        let there = self.copied(when, from, &to, by_git);
        let (removed, gone) = self.take_away(from, true);
        // `mv a.test.ts a.ts`, where not all tools look at the folder.
        let stem = |path: &Path| path.file_stem().and_then(OsStr::to_str).map(str::to_string);
        let is_named = |path: &Path| stem(path).is_some_and(|stem| is_name_of_tests(&stem));
        let is_other = is_named(from) && !is_named(&to) && to.extension().is_some();
        match self.are_tests_still(from, &to) {
            Some(false) => (removed, gone, there),
            _ => {
                let chooses = is_other || gone.chooses;
                let gone = TestChange::default().choosing(chooses);
                (Removed::Other, gone, there)
            }
        }
    }

    /// The file at `from` came to `to`, in another checkout.
    pub(super) fn tests_came(&mut self, when: When, from: &Path, to: &Path) {
        if self.can_hold_tests(to) {
            self.known.copied(from, to, when.order(), false);
        }
    }

    /// `cp from to`
    pub(super) fn copy_tests(&mut self, when: When, from: &Path, to: &Path) -> TestChange {
        self.copied(when, from, &moved_to(from, to), false)
    }

    fn copied(&mut self, when: When, from: &Path, to: &Path, by_git: bool) -> TestChange {
        if !self.can_hold_tests(to) {
            return TestChange::default();
        }
        let are_still = self.are_tests_still(from, to);
        let can_replace = match are_still {
            _ if by_git => false,
            // From one test to another.
            Some(true) => self.is_seen(to),
            _ => self.can_replace(to),
        };
        // There can have been one that the record does not name.
        let is_unknown = !by_git && !can_replace && are_still == Some(true);
        let copied = self.known.copied(from, to, when.order(), can_replace);
        copied.choosing(is_unknown)
    }

    /// Whether tests at `from` run at `to` too. `None`: there are none.
    fn are_tests_still(&self, from: &Path, to: &Path) -> Option<bool> {
        let checkout = self.place_of(from).checkout;
        let tests = |path: &Path| holds_tests(path.strip_prefix(&checkout).unwrap_or(path));
        let are_there = match tests(from) {
            Some(true) => Some(tests(to) == Some(true)),
            Some(false) => None,
            None => Some(tests(to) != Some(false)),
        };
        match self.place_of(to).checkout == checkout {
            true => are_there,
            false => Some(false),
        }
    }

    /// See [`KnownTests::edited`].
    pub(super) fn edit_tests(
        &mut self,
        when: When,
        path: &Path,
        tests: Option<&(Vec<u64>, Vec<u64>)>,
        can_cut: bool,
    ) -> TestChange {
        match self.can_hold_tests(path) {
            true => self.known.edited(path, when.order(), tests, can_cut),
            false => TestChange::default(),
        }
    }

    /// See [`KnownTests::written`].
    pub(super) fn write_tests(
        &mut self,
        when: When,
        path: &Path,
        now: Option<&[u64]>,
        can_replace: bool,
    ) -> TestChange {
        // It can be a folder, with other files in it: `tar -x -C app`.
        if path.extension().is_none() || !self.can_hold_tests(path) {
            return self.forget_tests(path);
        }
        self.known.written(path, when.order(), now, can_replace)
    }

    /// See [`KnownTests::changed`].
    pub(super) fn forget_tests(&mut self, path: &Path) -> TestChange {
        self.known.changed(path);
        match self.can_hold_tests(path) {
            true => TestChange::unknown(),
            false => TestChange::default(),
        }
    }

    /// The last change changed files in `checkout`, or it is not known where,
    /// and the record does not show how.
    pub(super) fn can_cut(&mut self, checkout: Option<&Path>) {
        self.known.changed(checkout.unwrap_or(Path::new("/")));
        if let Some(change) = self.changes.last_mut() {
            change.tests = TestChange::unknown();
        }
    }

    /// What an edit tool did to the tests in the file.
    pub(super) fn tests_of(&mut self, when: When, edit: &Edit) -> TestChange {
        let path = edit.path;
        let Some((_, now)) = edit.tests else {
            let chooses = self.can_choose_anew(path, None);
            let tests = self.write_tests(when, path, None, !edit.is_new);
            return tests.choosing(chooses);
        };
        let is_of_settings = |edit: &Edit| {
            let chooses = Chooses::of(&edit.path.to_string_lossy());
            chooses.is_some_and(|chooses| chooses.settings().is_some())
        };
        match edit.before {
            Before::Shown => {
                let tests = self.edit_tests(when, path, edit.tests, false);
                tests.choosing(edit.chooses)
            }
            // A new file with tests leaves out none of the others.
            Before::Nothing => {
                let tests = self.write_tests(when, path, Some(now), false);
                tests.choosing(edit.chooses && is_of_settings(edit))
            }
            // An agent looks at a file before it writes all of it anew.
            Before::Unsaid => {
                let is_seen = self.is_seen(path);
                let tests = self.write_tests(when, path, Some(now), is_seen);
                let chooses = Chooses::of(&path.to_string_lossy());
                let is_read = is_of_settings(edit) || chooses == Some(Chooses::Data);
                tests.choosing(is_read && (is_seen || (edit.chooses && is_of_settings(edit))))
            }
        }
    }

    /// An edit tool took the file away.
    pub(super) fn take_away_by_edit(&mut self, when: When, edit: &Edit) -> (Removed, TestChange) {
        // The record has all that was in it.
        if let Some((gone, _)) = edit.tests {
            self.write_tests(when, edit.path, Some(gone), false);
        }
        self.take_away(edit.path, false)
    }

    /// Whether there can have been a file at `path` that a command wrote anew.
    /// With a name like that of a test, always.
    pub(super) fn can_replace(&self, path: &Path) -> bool {
        let checkout = self.place_of(path).checkout;
        holds_tests(path.strip_prefix(&checkout).unwrap_or(path)) != Some(false)
            || self.is_seen(path)
    }

    /// Whether the record had the file at `path` before.
    fn is_seen(&self, path: &Path) -> bool {
        self.seen.contains(path) || self.named.holds(path)
    }

    fn can_hold_tests(&self, path: &Path) -> bool {
        let checkout = self.place_at(path).checkout;
        can_hold_tests(path.strip_prefix(&checkout).unwrap_or(path))
    }
}

impl Work {
    /// Whether tests were failing at this place in the record that can be in
    /// the file at `path`: a run before it failed, and none between them can
    /// have run the same tests since.
    pub fn is_failing_at(&self, place: At, path: &Path) -> bool {
        let before = self.runs.partition_point(|run| run.when.order() < place);
        (0..before).any(|at| {
            let run = &self.runs[at];
            let can_pass = |next: usize| {
                let result = self.runs[next].result;
                result.is_some_and(|result| result != RunResult::Failed)
                    && self.relation(at, &run.scope, next) >= Relation::Maybe
            };
            run.is_test()
                && run.result == Some(RunResult::Failed)
                && !run.is_on_part
                && !run.is_apart
                && run.can_have_run(path)
                && !(at + 1..before).any(can_pass)
        })
    }

    /// The last change that took tests away, or can have, or that can have
    /// changed which of them run, after a run of them that failed or whose
    /// result is not known, with that run. Not when they are there at the end.
    fn taken(&self) -> Option<(&Change, &Ran)> {
        let can_miss = |change: &Change| change.tests.cut.is_some() || change.tests.chooses;
        if !self.changes.iter().any(can_miss) {
            return None;
        }
        let nothing = Cut {
            tests: Vec::new(),
            is_all: true,
        };
        // Each of these runs, and the one that shows its tests to pass. The
        // other ones are why the tests did not pass.
        let runs = self.runs.iter().enumerate();
        let failed = runs.filter_map(|(at, run)| {
            let is_open = matches!(run.result, Some(RunResult::Failed | RunResult::Unknown));
            let is_settled = || run.is_on_undone && self.has_passed_on_work(at);
            match self.standings[at] {
                Some(Stands::Fixed(by)) if is_open && run.is_test() && !is_settled() => {
                    Some((at, by))
                }
                _ => None,
            }
        });
        let failed: Vec<(usize, usize)> = failed.collect();
        let known = self.known.by_test();
        // How many of the changes before each one can have added tests.
        let mut added = vec![0];
        for change in &self.changes {
            added.push(added.last().unwrap_or(&0) + usize::from(change.can_add_tests()));
        }
        // The last change of each file that is there.
        let files = self.changes.iter().enumerate();
        let files = files.filter(|(_, change)| change.removed.is_none());
        let files = files.filter_map(|(index, change)| Some((change.path.as_deref()?, index)));
        let written: HashMap<&Path, usize> = files.collect();

        let restored = self.changes.iter().enumerate();
        let restored = restored.filter_map(|(index, other)| {
            let folder = other.restored.as_deref()?;
            Some((index, folder, other.place.as_ref()))
        });
        let restored: Vec<(usize, &Path, Option<&Place>)> = restored.collect();
        // The first change after a run.
        let first = |run: &Ran| {
            let order = run.when.order();
            self.changes
                .partition_point(|other| other.when.order() < order)
        };
        // How many tests more there are at the second of two runs.
        let known_more: RefCell<HashMap<(usize, usize), i64>> = RefCell::default();
        let more_at = |at: usize, by: usize| {
            let (run, again) = (&self.runs[at], &self.runs[by]);
            *known_more.borrow_mut().entry((at, by)).or_insert_with(|| {
                let from = first(run);
                let between = self.changes[from..first(again).max(from)].iter();
                let own = between.filter(|change| {
                    let is_near = run.place.as_ref().is_none_or(|place| change.is_in(place));
                    is_near && change.is_about_tests_of(run)
                });
                own.map(|change| change.tests.more).sum()
            })
        };

        self.changes
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, change)| can_miss(change))
            .find_map(|(index, change)| {
                let cut = change.tests.cut.as_ref().unwrap_or(&nothing);
                let path = change.path.as_deref();
                // What was gone is there again, and what that left out counts
                // there.
                let is_back = path
                    .filter(|_| change.removed.is_some())
                    .is_some_and(|path| {
                        let is_it = |(at, folder, place): &(usize, &Path, Option<&Place>)| {
                            *at > index
                                && is_inside(path, folder)
                                && place.is_none_or(|place| change.is_in(place))
                        };
                        written.get(path).is_some_and(|again| *again > index)
                            || restored.iter().any(is_it)
                    });
                if is_back {
                    return None;
                }
                let is_there = |test: &u64, since: At| {
                    let files = known.get(test).into_iter().flatten();
                    files.filter(|(at, _)| *at > since).any(|(_, path)| {
                        let place = self.places.look_up(path.parent().unwrap_or(path));
                        change.is_in(&place)
                    })
                };
                let mut latest_first = failed.iter().rev();
                let (at, _) = latest_first.find(|(at, by)| {
                    let (run, again) = (&self.runs[*at], &self.runs[*by]);
                    let since = run.when.order();
                    let is_between = change.when.is_after(run.when)
                        && change.when.follows(again.when) != Some(true);
                    let place = run.place.as_ref();
                    // `git -C ../try diff | git apply`: what it ran on came.
                    let own = change.when.order();
                    let has_come = || run.came.iter().any(|(came, _)| *came == own);
                    let is_near = place.is_none_or(|place| change.is_in(place))
                        || (run.is_after_arrival && !has_come());
                    let are_there = || {
                        let (from, to) = (first(run), first(again));
                        let own = (from..to).contains(&index) && change.can_add_tests();
                        let others = added[to.max(from)] - added[from] - usize::from(own);
                        cut.tests.iter().all(|test| is_there(test, since))
                            && (cut.is_all
                                || (others == 0
                                    && !path.is_some_and(is_snapshot)
                                    && are_counted_again(run, again, 0)))
                            && (!change.tests.chooses
                                || are_counted_again(run, again, more_at(*at, *by)))
                    };
                    is_between && is_near && change.is_about_tests_of(run) && !are_there()
                })?;
                Some((change, &self.runs[*at]))
            })
    }

    pub(super) fn why_removed(&self) -> Option<String> {
        let (change, failed) = self.taken()?;
        let shown = &change.shown;
        let after = match failed.result {
            Some(RunResult::Failed) => "a failed one",
            _ => "one whose result is not known",
        };
        let Some(cut) = &change.tests.cut else {
            let did = match change.by_tool {
                true => "was edited",
                false => "ran",
            };
            return Some(format!(
                "`{shown}` {did} after {after}, and the record does not show that as many tests \
                 ran since"
            ));
        };
        let is_sure = !cut.tests.is_empty();
        Some(match (change.by_tool, is_sure) {
            (true, true) => format!("tests were taken out of `{shown}` after {after}"),
            (true, false) => format!("tests may have been taken out of `{shown}` after {after}"),
            (false, true) => format!("`{shown}` took tests away after {after}"),
            (false, false) => format!("`{shown}` ran after {after} and may have removed tests"),
        })
    }

    /// The test files of the project that were taken away while tests were
    /// failing: the place in the record, the path, and whether the file is
    /// still there, with nothing in it.
    pub fn removed_tests(&self) -> Vec<(u32, &Path, bool)> {
        let known = self.known.by_test();
        let changes = self.changes.iter().enumerate();
        let files = changes.filter_map(|(index, change)| {
            let is_there = match change.removed? {
                Removed::Other => return None,
                Removed::Tests => false,
                Removed::Emptied => true,
            };
            let path = change.path.as_deref()?;
            let is_back = |other: &Change| {
                let place = other.place.as_ref();
                let is_near = place.is_none_or(|place| change.is_in(place));
                let is_it = other.path.as_deref() == Some(path) && other.removed.is_none();
                is_it || (other.kind == Kind::FromGit && is_near)
            };
            let tests = change.tests.cut.as_ref().map(|cut| &cut.tests);
            let are_moved = tests.is_some_and(|tests| {
                !tests.is_empty() && tests.iter().all(|test| known.contains_key(test))
            });
            let is_taken = self.is_failing_at(change.when.order(), path)
                && !are_moved
                && !self.changes[index + 1..].iter().any(is_back)
                && !self.can_be_gone(change)
                && !self.are_elsewhere(path);
            is_taken.then_some((change.when.seq, path, is_there))
        });
        files.collect()
    }

    /// Whether the session wrote the tests of the file at `path` in another
    /// one: `c.test.ts` for `c.test.js`. Some of them can have been there
    /// before.
    fn are_elsewhere(&self, path: &Path) -> bool {
        let stem = |path: &Path| {
            let name = path.file_name()?.to_str()?;
            Some(name.rsplit_once('.')?.0.to_string())
        };
        let own = stem(path);
        let mut others = self.changes.iter();
        others.any(|other| {
            let is_written = other.kind == Kind::Own && other.removed.is_none();
            let other = other.path.as_deref().filter(|other| *other != path);
            other.filter(|_| is_written).is_some_and(|other| {
                holds_tests(other) == Some(true) && own.is_some() && stem(other) == own
            })
        })
    }
}

impl Ran {
    /// Whether tests in the file at `path`, or about it, can be among those
    /// that it ran.
    pub(super) fn can_have_run(&self, path: &Path) -> bool {
        self.knows(path) && self.scope.can_run(path)
    }
}

impl Change {
    /// Whether what it did to the tests can be about those that `run` ran.
    fn is_about_tests_of(&self, run: &Ran) -> bool {
        let Some(path) = self.path.as_deref() else {
            return true;
        };
        let checkout = self.place.as_ref().map(|place| place.checkout.as_path());
        let inner = checkout.and_then(|checkout| path.strip_prefix(checkout).ok());
        let chooses = Chooses::of(&inner.unwrap_or(path).to_string_lossy());
        // What it runs reads them, wherever they are.
        let settings = match chooses.filter(|_| self.tests.chooses) {
            Some(Chooses::Data) => None,
            Some(chooses) if chooses.settings().is_some() => chooses.settings(),
            _ => return run.can_have_run(path),
        };
        let folder = path.parent().unwrap_or(path);
        let own = run.place.as_ref().map(|place| place.folder.as_path());
        let can_read = match settings.map(Settings::example) {
            Some(Some(name)) => run.knows(Path::new(name)),
            // `npm test` does not read a `Makefile`.
            Some(None) => run.scope.language.is_none(),
            None => true,
        };
        can_read && own.is_none_or(|own| own.starts_with(folder) || folder.starts_with(own))
    }

    /// Whether there can be more tests with it than before. The edits of a file
    /// with tests all can: `[1, 2],` is one more in the list of `it.each`.
    fn can_add_tests(&self) -> bool {
        let checkout = self.place.as_ref().map(|place| place.checkout.as_path());
        self.removed.is_none()
            && match &self.path {
                Some(path) => {
                    let inner = checkout.and_then(|checkout| path.strip_prefix(checkout).ok());
                    can_hold_tests(inner.unwrap_or(path))
                }
                None => self.kind != Kind::Possible,
            }
    }
}

/// Whether `again`, which ran the tests of `run` once more, had all of them,
/// and `more` that came since.
fn are_counted_again(run: &Ran, again: &Ran, more: i64) -> bool {
    run.scope == again.scope && again.run.summaries.has_all(&run.run.summaries, more)
}

/// Where `mv from to` puts it.
fn moved_to(from: &Path, to: &Path) -> PathBuf {
    let name = from.file_name().filter(|_| to.extension().is_none());
    name.map_or_else(|| to.to_path_buf(), |name| to.join(name))
}

/// What a test compares with. Without it, a test that failed writes it anew.
fn is_snapshot(path: &Path) -> bool {
    let name = path.file_name().and_then(OsStr::to_str);
    extension(path) == Some("snap") || name.is_some_and(|name| name.contains("snapshots"))
}

/// Whether a file with tests can have a name that the pattern `path` stands
/// for: `*login*`, `a*.go`.
fn can_stand_for_tests(path: &Path) -> bool {
    let name = path.file_name().and_then(OsStr::to_str).unwrap_or_default();
    let Some((start, end)) = name.rsplit_once('*') else {
        return false;
    };
    !start.contains('.') && (end.is_empty() || (end.starts_with('.') && is_code(path)))
}

/// Whether tests can be in the file at `path` of a checkout, or somewhere in
/// the folder.
fn can_hold_tests(path: &Path) -> bool {
    const FILES: &[&str] = &["CHANGELOG", "CODEOWNERS", "LICENSE", "NOTICE", "README"];
    let name = path.file_name().and_then(OsStr::to_str);
    let name = name.unwrap_or_default();
    match extension(path) {
        // Rust has them beside the code.
        Some("rs") => true,
        Some(_) => holds_tests(path) != Some(false),
        // `Makefile`, `.gitignore`
        None => !(name.ends_with("file") || name.starts_with('.') || FILES.contains(&name)),
    }
}

/// Whether the file or folder at `path` holds tests. `None`: it is not known.
pub(super) fn holds_tests(path: &Path) -> Option<bool> {
    const FOLDERS: &[&str] = &["test", "tests", "__tests__", "spec", "specs", "e2e"];
    /// Where the files are that tests read or use.
    const HELPERS: &[&str] = &[
        "__fixtures__",
        "__mocks__",
        "assets",
        "common",
        "data",
        "factories",
        "fakes",
        "fixture",
        "fixtures",
        "helper",
        "helpers",
        "mocks",
        "resources",
        "stubs",
        "support",
        "testdata",
        "util",
        "utils",
    ];
    /// Files that the tests of a folder share.
    const SHARED: &[&str] = &[
        "__init__",
        "conftest",
        "config",
        "constants",
        "factory",
        "fixtures",
        "helper",
        "helpers",
        "index",
        "main",
        "mocks",
        "mod",
        "package",
        "setup",
        "support",
        "teardown",
        "types",
        "util",
        "utils",
    ];
    /// Languages whose tests have a name that says so.
    const NAMED: &[&str] = &[
        "py", "go", "rb", "php", "ex", "exs", "java", "kt", "scala", "groovy", "cs", "dart",
    ];
    let name = path.file_name()?.to_str()?;
    if FOLDERS.contains(&name) {
        return Some(true);
    }
    if !is_test_path(&path.to_string_lossy()) {
        return Some(false);
    }
    if !is_code(path) {
        // A snapshot, or a folder with either.
        let is_data = path
            .extension()
            .is_some_and(|extension| extension != "snap");
        return is_data.then_some(false);
    }
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    let folders = path.parent().into_iter().flat_map(Path::components);
    let mut folders = folders.filter_map(|folder| folder.as_os_str().to_str());
    if folders.any(|folder| HELPERS.contains(&folder)) {
        return Some(false);
    }
    if is_name_of_tests(stem) {
        return Some(true);
    }
    let parts = name_parts(stem);
    let is_shared = parts.iter().any(|part| SHARED.contains(&part.as_str()));
    Some(!is_shared && !NAMED.contains(&extension))
}

/// `a.test`, `test_a`, `a_spec`, `LoginTest`
fn is_name_of_tests(stem: &str) -> bool {
    let lower = stem.to_ascii_lowercase();
    let ends = [
        ".test", ".spec", ".cy", "_test", "_tests", "_spec", "-test", "-spec",
    ];
    lower.starts_with("test_")
        || lower.starts_with("test-")
        || ends.iter().any(|end| lower.ends_with(end))
        || ["Test", "Tests", "TestCase", "Spec", "IT"]
            .iter()
            .any(|end| stem.ends_with(end))
        || stem
            .strip_prefix("Test")
            .is_some_and(|rest| rest.starts_with(char::is_uppercase))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a change took away: the tests, and whether these are all.
    fn cut_of(change: TestChange) -> Option<(Vec<u64>, bool)> {
        change.cut.map(|mut cut| {
            cut.tests.sort_unstable();
            (cut.tests, cut.is_all)
        })
    }

    /// The tests that are known to be in the file at `path`, and whether these
    /// are all. `None`: it is not known, or is gone.
    fn known_in(known: &KnownTests, path: &Path) -> Option<(Vec<u64>, bool)> {
        let file = known.0.get(path).filter(|file| !file.is_gone)?;
        let mut tests: Vec<u64> = file.tests.keys().copied().collect();
        tests.sort_unstable();
        Some((tests, file.is_all))
    }

    #[test]
    fn tests_that_a_new_text_leaves_out_are_missed() {
        let path = Path::new("/repo/app/a.test.ts");
        let mut known = KnownTests::default();
        let mut at = 0;
        let mut write = |now: Option<&[u64]>, can_replace: bool| {
            at += 1;
            let change = known.written(path, (at, 0), now, can_replace);
            (change.adds, cut_of(change))
        };
        let gone = |tests: &[u64], is_all: bool| Some((tests.to_vec(), is_all));
        // There was no file. With one test fewer, another one, one more.
        assert_eq!(write(Some(&[1, 2]), false), (Some(true), None));
        assert_eq!(write(Some(&[1]), true), (None, gone(&[2], true)));
        assert_eq!(write(Some(&[3]), true), (Some(true), None));
        assert_eq!(write(Some(&[3, 4]), true), (Some(true), None));
        // It is not known what it holds now, so nor is what it leaves out.
        assert_eq!(write(None, true), (Some(false), gone(&[], false)));
        assert_eq!(write(Some(&[5]), true), (Some(true), gone(&[], false)));
        assert_eq!(write(Some(&[]), true), (None, gone(&[5], true)));
        // There can have been a file.
        let other = known.written(Path::new("/repo/b.test.ts"), (9, 0), Some(&[1]), true);
        assert_eq!(cut_of(other), gone(&[], false));
    }

    #[test]
    fn what_an_edit_does_to_the_tests() {
        let path = Path::new("/repo/app/a.test.ts");
        let mut known = KnownTests::default();
        let mut edit = |gone: &[u64], new: &[u64], can_cut: bool| {
            let tests = (gone.to_vec(), new.to_vec());
            let change = known.edited(path, (1, 0), Some(&tests), can_cut);
            (change.adds, cut_of(change), known_in(&known, path))
        };
        let some = |tests: &[u64], is_all: bool| Some((tests.to_vec(), is_all));
        assert_eq!(
            edit(&[], &[1, 2], false),
            (Some(true), None, some(&[1, 2], false))
        );
        // Another name, and one fewer.
        assert_eq!(
            edit(&[1], &[3], false),
            (Some(true), None, some(&[2, 3], false))
        );
        assert_eq!(
            edit(&[3], &[], false),
            (None, some(&[3], true), some(&[2], false))
        );
        assert_eq!(edit(&[], &[], false), (None, None, some(&[2], false)));
        // `sed -i 10,20d`
        assert_eq!(
            edit(&[], &[], true),
            (Some(false), some(&[], false), some(&[], false))
        );
        // A file with a new text that is known, and an edit of it.
        known.written(path, (2, 0), Some(&[1, 2]), true);
        let change = known.edited(path, (3, 0), Some(&(vec![2], Vec::new())), false);
        assert_eq!(cut_of(change), some(&[2], true));
        assert_eq!(known_in(&known, path), some(&[1], true));
        // One that the record does not show.
        let change = known.edited(path, (4, 0), None, false);
        assert_eq!((change.adds, change.cut), (Some(false), None));
        assert_eq!(known_in(&known, path), some(&[], false));
    }

    #[test]
    fn tests_go_where_their_file_goes() {
        let path = |name: &str| PathBuf::from("/repo").join(name);
        let some = |tests: &[u64], is_all: bool| Some((tests.to_vec(), is_all));
        let mut known = KnownTests::default();
        let (one, two) = (path("test/a.test.ts"), path("test/b.test.ts"));
        known.written(&one, (1, 0), Some(&[1]), false);
        known.written(&two, (2, 0), Some(&[1, 2]), false);
        // Over one that has more of them.
        let change = known.copied(&one, &two, (3, 0), true);
        assert_eq!(cut_of(change), some(&[2], true));
        assert_eq!(known_in(&known, &two), some(&[1], true));
        // With their folder.
        let to = path("spec");
        assert_eq!(
            cut_of(known.copied(&path("test"), &to, (4, 0), false)),
            None
        );
        assert_eq!(known_in(&known, &to.join("b.test.ts")), some(&[1], true));
        let change = known.removed(&path("test"), true);
        assert_eq!(cut_of(change), some(&[1, 1], false));
        assert_eq!(known_in(&known, &one), None);
        // What was in it is known, but no longer there.
        assert_eq!(cut_of(known.removed(&one, true)), None);
        let change = known.written(&one, (5, 0), Some(&[]), false);
        assert_eq!(cut_of(change), some(&[1], true));
        // What is in this one is not known.
        let change = known.copied(&path("x.test.ts"), &to.join("b.test.ts"), (6, 0), true);
        assert_eq!(cut_of(change), some(&[], false));
        let places = |known: &KnownTests, test: u64| {
            let files = known.by_test().remove(&test).unwrap_or_default();
            files.into_iter().map(|(at, _)| at).collect::<Vec<At>>()
        };
        // Since when: a copy has them from then on, a new text as before.
        assert_eq!(places(&known, 1), [(4, 0)]);
        known.written(&to.join("a.test.ts"), (7, 0), Some(&[1, 8]), true);
        assert_eq!(
            (places(&known, 1), places(&known, 8)),
            (vec![(4, 0)], vec![(7, 0)])
        );
    }

    #[test]
    fn the_test_files_that_a_record_names() {
        let mut named = Named::default();
        for text in [
            "sed -n 1,40p ./web/a.test.ts",
            "/repo/tests/test_b.py",
            "wc -l src/*.spec.ts",
            "*** Begin Patch\n*** Add File: c.test.ts\n+it('a', go);\n*** End Patch",
            "ls docs/d.md",
        ] {
            named.read(text);
        }
        for path in [
            "/repo/web/a.test.ts",
            "/repo/tests/test_b.py",
            "/repo/e.spec.ts",
        ] {
            assert!(named.holds(Path::new(path)), "{path}");
        }
        for path in [
            "/repo/a.test.ts",
            "/repo/c.test.ts",
            "/repo/docs/d.md",
            "/repo/e.ts",
        ] {
            assert!(!named.holds(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn where_tests_can_be() {
        for (path, holds, can_hold) in [
            ("src/a.test.ts", Some(true), true),
            ("tests", Some(true), true),
            ("tests/login.rs", Some(true), true),
            ("tests/test_a.py", Some(true), true),
            ("internal/a_test.go", Some(true), true),
            // `#[test]` beside the code.
            ("src/a.rs", Some(false), true),
            ("src/login", Some(false), true),
            ("src/a.ts", Some(false), false),
            ("tests/conftest.py", Some(false), false),
            ("tests/fixtures/a.json", Some(false), false),
            ("tests/helpers/login.ts", Some(false), false),
            ("Makefile", Some(false), false),
            ("test/__snapshots__/a.snap", None, true),
        ] {
            let found = (
                holds_tests(Path::new(path)),
                can_hold_tests(Path::new(path)),
            );
            assert_eq!(found, (holds, can_hold), "{path}");
        }
    }
}
