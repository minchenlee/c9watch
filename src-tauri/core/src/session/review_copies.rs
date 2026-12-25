//! Copies of the work in which the session only tried something, for
//! [`super::review_work`].
//!
//! `cp -r . /tmp/try && cd /tmp/try && sed -i s/+/-/ src/add.ts && npm test`:
//! an agent breaks a copy on purpose, to see that the tests find it. What the
//! tests say there is about the work as long as both have the same code, and
//! no longer. Nobody has to test a copy, so one in which no test passed is left
//! out, and so is a backup.
//!
//! When what was done in the copy comes back, the session worked there.

use super::super::review::{is_inside, is_same};
use super::arrivals::Arrival;
use super::undone::Undone;
use super::{
    gap, is_code, is_made_by_a_build, is_of_settings, passes_by_checkout, At, Change, Kind, Place,
    Reader, When,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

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
}

/// `cp -r src ../try/`, or the way back. What is at `path` in the copy is then
/// what the checkout `work` has there.
struct Same<'a> {
    when: When,
    work: &'a Path,
    path: PathBuf,
}

/// Something that made the code of a checkout another one, or that undid it.
struct Turn {
    at: At,
    /// The file or folder; `None`: not known.
    path: Option<PathBuf>,
    /// Which change it is. The next turn of the same one undoes this one.
    change: usize,
}

/// A checkout that the work came to and that is there to try something in.
struct Tried<'a> {
    checkout: &'a Path,
    /// It is no worktree or clone, only a copy.
    is_copy: bool,
    /// What was copied, in the order of the record.
    same: Vec<Same<'a>>,
    /// What was done there and did not come back.
    others: Vec<(At, Option<PathBuf>)>,
    /// When something that was done there came back.
    back: HashSet<At>,
}

impl Tried<'_> {
    fn is_whole(&self, same: &Same) -> bool {
        is_same(&same.path, self.checkout)
    }

    /// For each of the `runs` there, whether the code was not that of the work.
    /// `work`: what was done to that, with paths from its folder. Both are in
    /// the order of the record.
    fn are_on_other(&self, runs: &[At], work: &[Turn]) -> Vec<bool> {
        enum Step<'a> {
            Turn(Option<PathBuf>, (bool, usize)),
            Same(&'a Same<'a>),
            Run,
        }
        let Some(end) = runs.last() else {
            return Vec::new();
        };
        let first = self.same.first().map(|same| same.when.order());
        let after = |at: At| work.partition_point(|turn| turn.at <= at);
        let start = first.map_or(work.len(), after);
        let since = work[start..after(*end).max(start)].iter();
        let of_work = since.filter(|turn| !self.back.contains(&turn.at));
        let of_work = of_work.map(|turn| {
            let path = turn.path.as_ref().map(|path| self.checkout.join(path));
            (turn.at, Step::Turn(path, (true, turn.change)))
        });
        let others = self.others.iter().enumerate();
        let others = others.map(|(nth, (at, path))| (*at, Step::Turn(path.clone(), (false, nth))));
        let same = self.same.iter();
        let same = same.map(|same| (same.when.order(), Step::Same(same)));
        let runs = runs.iter().map(|run| (*run, Step::Run));
        // A command that copies what it made: in this order.
        let steps = of_work.chain(others).chain(same).chain(runs);
        let mut steps: Vec<(At, Step)> = steps.collect();
        steps.sort_by_key(|(at, _)| *at);

        // What only one of both has.
        let mut other: HashSet<(Option<PathBuf>, (bool, usize))> = HashSet::new();
        let mut are_on_other = Vec::new();
        for (_, step) in steps {
            match step {
                Step::Turn(path, change) => {
                    let turn = (path, change);
                    if !other.remove(&turn) {
                        other.insert(turn);
                    }
                }
                Step::Same(same) if self.is_whole(same) => other.clear(),
                Step::Same(same) => other.retain(|(path, _)| {
                    let path = path.as_deref();
                    !path.is_some_and(|path| is_inside(path, &same.path))
                }),
                Step::Run => are_on_other.push(!other.is_empty()),
            }
        }
        are_on_other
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
    /// work can go on, with an install or `git pull`: that counts only in a
    /// copy.
    fn makes_other_code(&self, is_copy: bool) -> bool {
        let is_one = match self.kind {
            Kind::Own => true,
            Kind::FromGit | Kind::Possible => is_copy,
            Kind::Merged { .. } => false,
        };
        let is_other = |path: &Path| {
            let is_gone = || self.removed.is_some() && !is_hidden(path);
            is_code(path) || is_of_settings(path) || self.is_minor || is_gone()
        };
        is_one && self.path.as_deref().is_none_or(is_other)
    }

    /// Whether a command wrote a folder, and it is not known which files.
    fn is_of_folder(&self) -> bool {
        let path = self.path.as_deref();
        let is_one = |path: &Path| path.extension().is_none() && !is_hidden(path);
        self.kind == Kind::Own && self.removed.is_none() && path.is_some_and(is_one)
    }
}

/// Whether the file that `change` was about was `copied` over since.
pub(super) fn is_written_over(change: &Change, copied: &[Copied]) -> bool {
    let latest_first = copied.iter().rev();
    let since = latest_first.take_while(|copied| copied.when.order() > change.when.order());
    let mut since = since.filter(|copied| copied.is_sure);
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
    /// `cp files to`
    pub(super) fn note_copies(&mut self, when: When, files: &[PathBuf], to: &Path, is_sure: bool) {
        let there = self.place_at(to).checkout;
        let here = self.places.here().to_path_buf();
        let mut of_work = 0;
        for file in files {
            let own = self.place_at(file).checkout;
            let Ok(inner) = file.strip_prefix(&own) else {
                continue;
            };
            let same = in_checkout(&there, inner);
            let name = file.file_name().unwrap_or_default();
            // `cp .env ../fix/`, `cp -r node_modules ../fix/`
            let is_of_work = !is_hidden(&same) && !is_made_by_a_build(&same, &there);
            let is_there = is_same(&same, to) || is_same(&same, &to.join(name));
            if own != there && is_there && is_of_work {
                of_work += usize::from(own == here);
                self.copied.push(Copied {
                    when,
                    from: own,
                    checkout: there.clone(),
                    to: same,
                    is_sure,
                    is_without: false,
                });
            }
        }
        // What came with them is all that is new there: [`Self::bring_files`].
        if is_sure && of_work == files.len() && self.places.is_for_trying(&there) {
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

    /// The checkouts that changes came to.
    pub(super) fn came_to(&self) -> HashSet<&Path> {
        let came = self.changes.iter().filter(|change| change.origin.is_some());
        came.filter_map(|change| Some(change.place.as_ref()?.checkout.as_path()))
            .collect()
    }

    /// The checkouts among those that the work, in `checkouts`, came to that
    /// are there to try something in: git has no commit of what came.
    fn tried(
        &self,
        checkouts: &HashSet<PathBuf>,
        arrivals: &HashMap<PathBuf, Arrival>,
    ) -> HashMap<&Path, Tried<'_>> {
        let ran = |checkout: &Path| {
            let mut places = self.runs.iter().filter_map(|run| run.place.as_ref());
            places.any(|place| is_same(&place.checkout, checkout))
        };
        let is_sure = |checkout: &Path| {
            let arrival = arrivals.get(checkout);
            arrival.is_some_and(|arrival| arrival.sure.is_some())
        };
        let sure = || self.copied.iter().filter(|copied| copied.is_sure);
        let copied = sure().map(|copied| copied.checkout.as_path());
        let copied = copied.filter(|checkout| !checkouts.contains(*checkout));
        let came_to = self.came_to().into_iter().filter(|to| is_sure(to));
        let mut tried: HashMap<&Path, Tried> = HashMap::new();
        for checkout in came_to.chain(copied) {
            let is_backup = || self.places.is_loose(checkout) && !ran(checkout);
            // A worktree, only to try something.
            let is_left =
                || self.places.is_temporary(checkout) && !self.committed.contains(checkout);
            let is_copy = self.places.is_for_copies(checkout)
                || (self.places.is_made(checkout) && is_left())
                || is_backup();
            if is_copy || self.places.is_for_trying(checkout) {
                let one = Tried {
                    checkout,
                    is_copy,
                    same: Vec::new(),
                    others: Vec::new(),
                    back: HashSet::new(),
                };
                tried.insert(checkout, one);
            }
        }
        if tried.is_empty() {
            return tried;
        }
        for copied in sure() {
            if let Some(there) = tried.get_mut(copied.checkout.as_path()) {
                match checkouts.contains(&copied.from) && !copied.is_without {
                    true => there.same.push(Same {
                        when: copied.when,
                        work: &copied.from,
                        path: copied.to.clone(),
                    }),
                    // `cp -r /tmp/other/src /tmp/try/`
                    false => {
                        let other = (copied.when.order(), Some(copied.to.clone()));
                        there.others.push(other);
                    }
                }
            }
            // `cp -r /tmp/try/src .`
            let from = tried.get_mut(copied.from.as_path());
            if let Some(from) = from.filter(|_| checkouts.contains(&copied.checkout)) {
                if let Ok(inner) = copied.to.strip_prefix(&copied.checkout) {
                    from.same.push(Same {
                        // What the work had there is gone by then.
                        when: When {
                            part: copied.when.part + 1,
                            ..copied.when
                        },
                        work: &copied.checkout,
                        path: in_checkout(from.checkout, inner),
                    });
                }
            }
        }
        for change in &self.changes {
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
            let has_come_back = || change.came.iter().any(|(_, to)| checkouts.contains(to));
            if let Some(there) = tried.get_mut(place.checkout.as_path()) {
                let is_new = || {
                    let is_at = |same: &Same| same.when.order().cmp(&at);
                    there.same.binary_search_by(is_at).is_err()
                };
                let is_other =
                    change.makes_other_code(there.is_copy) || (change.is_of_folder() && is_new());
                if is_other && !has_come_back() {
                    there.others.push((at, change.path.clone()));
                }
            }
        }
        // `git stash`, to see how the tests did before.
        for away in &self.put_away {
            let there = away.place.as_ref().map(|place| place.checkout.as_path());
            if let Some(there) = there.and_then(|there| tried.get_mut(there)) {
                there.others.push((away.when.order(), None));
            }
        }
        tried
    }

    /// What was done to the work in `checkouts`: see [`Tried::are_on_other`].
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
            let path = change.path.as_deref();
            let inner = path.and_then(|path| path.strip_prefix(checkout).ok());
            done.extend(change.turns().map(|when| Turn {
                at: when.order(),
                path: inner.map(Path::to_path_buf),
                change: nth,
            }));
        }
        for away in &self.put_away {
            let place = away.place.as_ref();
            if place.is_some_and(|place| checkouts.contains(&place.checkout)) {
                done.push(Turn {
                    at: away.when.order(),
                    path: None,
                    change: usize::MAX - done.len(),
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
    ) {
        let tried = self.tried(checkouts, arrivals);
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
        let mut others = Vec::new();
        let mut marks = Vec::new();
        for (checkout, runs) in runs {
            let there = &tried[checkout];
            let works: HashSet<&Path> = there.same.iter().map(|same| same.work).collect();
            let at: Vec<At> = runs
                .iter()
                .map(|run| self.runs[*run].when.order())
                .collect();
            let are_on_other = there.are_on_other(&at, &work);
            for (run, is_on_other) in runs.into_iter().zip(are_on_other) {
                if is_on_other {
                    others.push(run);
                    continue;
                }
                let own = &self.runs[run];
                for of in &works {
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
                    marks.push((run, of.to_path_buf(), mark));
                }
            }
        }
        let copies = tried.values().filter(|there| there.is_copy);
        let copies: HashSet<PathBuf> = copies.map(|there| there.checkout.to_path_buf()).collect();
        for run in others {
            self.runs[run].is_on_other = true;
        }
        for (run, of, mark) in marks {
            self.runs[run].is_on(mark);
            self.runs[run].copy_of = Some(of);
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
