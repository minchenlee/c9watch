//! What git brings to a worktree or a clone that the session made, for
//! [`super::copies`].
//!
//! `git clone . /tmp/try` gets the last commit of the project, and `git pull`
//! there the next one: what the tests say there is about the project again.
//! After `git reset --hard origin/main` it can be. The record does not show
//! on which branch the project is, unless the session put it there.

use super::super::review::is_same;
use super::super::shell_edits::{branch_after, cloned_name, is_pull, new_version};
use super::{At, Change, Kind, Moves, Place, Ran, Reader, When};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// What git made a checkout from.
struct Made {
    when: When,
    /// The checkout of the same repository.
    of: PathBuf,
    /// By way of a server, which has only what was pushed: `git clone
    /// https://git.test/me/app`.
    is_by_server: bool,
    /// Of the branch that the other one was on: not `git clone -b main .`.
    is_same_branch: bool,
    /// The last commit of the session in the other one by then.
    head: Option<When>,
}

/// What a checkout can have: all that was committed in the one at `of` until
/// then. The start of the record: nothing that the session committed.
#[derive(Debug, Clone)]
pub(super) struct CanHave {
    of: PathBuf,
    until: At,
    /// What was there before has not all of it.
    pub is_new: bool,
}

/// What came to the checkouts from other ones, or can have come.
pub(super) struct Given {
    came: HashMap<PathBuf, Vec<Came>>,
    moves: Moves,
}

pub(super) struct Came {
    at: At,
    from: PathBuf,
    /// The file there. `None`: not known.
    pub path: Option<PathBuf>,
    /// When it was put back there: `git checkout -- src`. Then when it was
    /// there again, and so on.
    pub turned: Vec<At>,
}

/// What git did to the checkouts of the session.
#[derive(Default)]
pub(super) struct Updates {
    made: HashMap<PathBuf, Made>,
    /// When each was put on another branch last, or on another commit, and the
    /// name of the branch.
    switched: HashMap<PathBuf, (At, Option<String>)>,
    /// When the commits of each were pushed last.
    pushed: HashMap<PathBuf, At>,
    /// When git can have brought what was committed in another one.
    can_have: HashMap<PathBuf, BTreeMap<At, CanHave>>,
    /// When each was made in a folder that had another one before.
    renewed: HashMap<PathBuf, BTreeSet<At>>,
    /// When git put each on a version that has nothing new of the one that it
    /// was made from: `git checkout HEAD~1`.
    left: HashMap<PathBuf, BTreeSet<At>>,
}

impl CanHave {
    /// Whether what was done to `place` at `when` can be in it.
    pub fn has(&self, when: When, place: &Place) -> bool {
        when.order() < self.until && is_same(&place.checkout, &self.of)
    }

    pub fn of(&self) -> &Path {
        &self.of
    }

    pub fn until(&self) -> At {
        self.until
    }
}

impl Change {
    /// Whether git put the checkout on another version: `git pull`, `git
    /// checkout HEAD~1`.
    pub(super) fn is_version(&self) -> bool {
        self.kind == Kind::FromGit && self.path.is_none() && !self.sets_up
    }
}

impl Came {
    /// The file, if that is known and it came before `at`.
    pub fn path_before(&self, at: At) -> Option<&Path> {
        self.path.as_deref().filter(|_| self.at < at)
    }

    /// When it was gone for good.
    fn back(&self) -> Option<At> {
        self.turned
            .last()
            .copied()
            .filter(|_| self.turned.len() % 2 == 1)
    }
}

impl Given {
    /// What came to `checkout`.
    pub(super) fn to(&self, checkout: &Path) -> &[Came] {
        self.came.get(checkout).map_or(&[], Vec::as_slice)
    }
}

impl Updates {
    /// The git command `words` put `checkout` on another branch or commit.
    pub fn switch(&mut self, checkout: &Path, when: When, words: &[String]) {
        let branch = branch_after(words).map(str::to_string);
        self.switched
            .insert(checkout.to_path_buf(), (when.order(), branch));
    }

    pub fn push(&mut self, checkout: PathBuf, when: When) {
        self.pushed.insert(checkout, when.order());
    }

    pub fn is_pushed(&self, checkout: &Path) -> bool {
        self.pushed.contains_key(checkout)
    }

    /// git can have brought `can_have` to `checkout`.
    fn bring(&mut self, checkout: &Path, when: When, can_have: CanHave) {
        let of_checkout = self.can_have.entry(checkout.to_path_buf());
        of_checkout.or_default().insert(when.order(), can_have);
    }

    /// Whether `checkout` was put on another branch or commit after `at`.
    fn is_switched(&self, checkout: &Path, at: At) -> bool {
        let switched = self.switched.get(checkout);
        switched.is_some_and(|(when, _)| *when > at)
    }

    pub fn renew(&mut self, checkout: &Path, when: When) {
        let of_checkout = self.renewed.entry(checkout.to_path_buf());
        of_checkout.or_default().insert(when.order());
    }

    /// See [`Self::left`].
    pub fn left(&self, checkout: &Path) -> Option<&BTreeSet<At>> {
        self.left.get(checkout)
    }

    /// See [`Self::renewed`].
    pub fn renewed(&self, checkout: &Path) -> Option<&BTreeSet<At>> {
        self.renewed.get(checkout)
    }

    fn leave(&mut self, checkout: &Path, when: When) {
        let of_checkout = self.left.entry(checkout.to_path_buf());
        of_checkout.or_default().insert(when.order());
    }

    /// Whether git put `checkout` on another version between these, and that
    /// has nothing new of the one that it was made from.
    pub fn has_left(&self, checkout: &Path, since: At, until: At) -> bool {
        let left = self.left.get(checkout);
        left.is_some_and(|left| left.range(since..until).next().is_some())
    }

    /// By checkout, what git can have brought there, and when.
    pub fn can_have(&self) -> impl Iterator<Item = (&Path, &BTreeMap<At, CanHave>)> {
        let all = self.can_have.iter();
        all.map(|(checkout, brought)| (checkout.as_path(), brought))
    }
}

impl Reader<'_> {
    /// The git command `words` made the checkout `there`. `from`: from which
    /// one on this computer, if so; `is_last`: with the last commit of that.
    pub(super) fn note_checkout(
        &mut self,
        when: When,
        there: &Path,
        (from, is_last): (Option<&Path>, bool),
        words: &[String],
    ) {
        let of = match from {
            Some(from) => self.places.look_up(from).checkout,
            // Of the project, as it has its name.
            None => {
                let here = self.places.here();
                let name = here.file_name().and_then(OsStr::to_str);
                if name.is_none() || cloned_name(words) != name {
                    self.updates.leave(there, when);
                    return;
                }
                here.to_path_buf()
            }
        };
        let made = Made {
            when,
            of: of.clone(),
            is_by_server: from.is_none(),
            is_same_branch: is_last,
            head: self.versions.last_commit(&of),
        };
        self.updates.made.insert(there.to_path_buf(), made);
        if is_last {
            if self.has_committed_all(&of) {
                self.note_version(when, of, there, true);
            }
        } else {
            let can_have = self.can_have(there, words);
            if can_have.as_ref().is_none_or(|can_have| !can_have.is_new) {
                self.updates.leave(there, when);
            }
            if let Some(can_have) = can_have {
                self.updates.bring(there, when, can_have);
            }
        }
    }

    /// Whether the checkout `there` was made with what was done at `at` to the
    /// file at `inner` in the one that git made it from.
    pub(super) fn was_made_with(&self, there: &Path, inner: &Path, at: At) -> bool {
        let made = self.updates.made.get(there);
        let since = made.and_then(|made| {
            let path = made.of.join(inner);
            let versions = &self.versions;
            versions.since_commit(&made.of, &path, Some(made.head?))
        });
        since.is_some_and(|since| at < since.order())
    }

    /// Whether all that was done to the checkout `of` is in its last commit,
    /// and that is one of the session.
    fn has_committed_all(&self, of: &Path) -> bool {
        let mut latest_first = self.changes.iter().rev();
        self.versions.last_commit(of).is_some()
            && !latest_first.any(|change| {
                let place = change.place.as_ref();
                place.is_none_or(|place| place.checkout == of)
                    && !(change.is_minor || change.sets_up || change.is_gone())
                    && !(change.is_put_back || change.is_committed(of, &self.versions))
            })
    }

    /// The git command `words` can have brought another version to the checkout
    /// `there`. It is the last commit of the one that git made it from after
    /// `git pull` in a clone, as long as both are on the branch that they were
    /// on then, and nothing else was done there. A server can have made it of
    /// another branch.
    pub(super) fn note_update(&mut self, when: When, there: Option<&Path>, words: &[String]) {
        let Some(there) = there else {
            return;
        };
        let Some(made) = self.updates.made.get(there) else {
            self.updates.leave(there, when);
            return;
        };
        let can_be_last = made.is_same_branch && !made.is_by_server;
        let (of, made) = (made.of.clone(), made.when);
        let latest_first = || self.changes.iter().rev();
        let is_back = |change: &&Change| change.is_put_back && change.is_about() == Some(there);
        let put_back = latest_first()
            .find(is_back)
            .map(|change| change.when.order());
        let has_own = || {
            latest_first().any(|change| {
                let place = change.place.as_ref();
                let is_before = put_back.is_some_and(|back| change.when.order() < back);
                let is_gone = change.is_gone()
                    || (is_before && change.is_uncommitted_at(there, &self.versions));
                place.is_none_or(|place| is_same(&place.checkout, there))
                    && change.when.order() > made.order()
                    && !(change.kind == Kind::FromGit || change.sets_up || is_gone)
            })
        };
        let Some(can_have) = self.can_have(there, words) else {
            self.updates.leave(there, when);
            return;
        };
        let is_switched = |checkout: &Path| self.updates.is_switched(checkout, made.order());
        let is_last = self.clones.contains(there)
            && can_be_last
            && is_pull(words)
            && !(is_switched(there) || is_switched(&of) || has_own())
            && self.has_committed_all(&of);
        let known = self.last_version(there);
        if is_last {
            if known.is_none() {
                self.note_version(made, of.clone(), there, false);
            }
            self.note_version(when, of, there, true);
        } else {
            let is_new = can_have.until > known.unwrap_or(made.order());
            let can_have = CanHave { is_new, ..can_have };
            self.updates.bring(there, when, can_have);
            if !is_new {
                self.updates.leave(there, when);
            }
        }
    }

    pub(super) fn given(&self) -> Given {
        let all = || self.changes.iter().chain(&self.turned);
        let mut came: HashMap<PathBuf, Vec<Came>> = HashMap::new();
        for change in all() {
            if let Some((origin, place)) = change.origin.as_ref().zip(change.place.as_ref()) {
                let of_checkout = came.entry(place.checkout.clone()).or_default();
                of_checkout.push(Came {
                    at: change.when.order(),
                    from: self.place_of(&origin.path).checkout,
                    path: change.path.clone(),
                    turned: change.turns().skip(1).map(When::order).collect(),
                });
            }
        }
        for (there, brought) in &self.updates.can_have {
            let of_checkout = came.entry(there.clone()).or_default();
            of_checkout.extend(brought.iter().map(|(at, brought)| Came {
                at: *at,
                from: brought.of.clone(),
                path: None,
                turned: Vec::new(),
            }));
        }
        Given {
            came,
            moves: Moves::of(all()),
        }
    }

    /// Whether `passed` shows that what failed when `failed` ran in the same
    /// checkout, none of the work, was mended. Not when that got another
    /// version, or came from the work and was only put back there, or changed
    /// there while the work still has it.
    pub(super) fn is_mended(&self, given: &Given, failed: &Ran, passed: &Ran) -> bool {
        let Some(there) = failed.place.as_ref().map(|place| &place.checkout) else {
            return true;
        };
        let (since, until) = (failed.when.order(), passed.when.order());
        let has_changed = |checkout: &Path, since: At, until: Option<At>| {
            Moves::has(&given.moves.changed, checkout, since, until)
        };
        let came = given.to(there).iter();
        let mut came =
            came.filter(|came| came.at < since && came.back().is_none_or(|back| since < back));
        let is_left = came.any(|came| {
            came.back().is_some_and(|back| back < until)
                || (has_changed(there, since, Some(until))
                    && !has_changed(there, came.at, Some(since))
                    && !has_changed(&came.from, came.at, None))
        });
        !is_left && !self.updates.has_left(there, since, until)
    }

    /// What the git command `words` can have brought to `there` from the
    /// checkout that it was made from. `None`: not the last commit of that.
    fn can_have(&self, there: &Path, words: &[String]) -> Option<CanHave> {
        let version = new_version(words)?;
        let made = self.updates.made.get(there)?;
        let last = self.versions.last_commit(&made.of).map(When::order);
        let until = last.unwrap_or_default();
        let is_clone = self.clones.contains(there);
        let switched = self.updates.switched.get(&made.of);
        let switched = switched.filter(|(at, _)| *at < until);
        let branch = switched.and_then(|(_, branch)| branch.as_deref());
        // The session put the other one on another branch.
        let is_other = |branch: &str| version.branch.is_some_and(|name| name != branch);
        // No two worktrees can be on one branch.
        let is_only_there =
            version.is_on_it && !is_clone && !self.updates.is_switched(&made.of, until);
        let is_by_server = made.is_by_server || (version.is_remote && !is_clone);
        let pushed = self.updates.pushed.get(&made.of);
        let is_missing =
            is_by_server && last.is_some() && pushed.is_none_or(|pushed| *pushed < until);
        let is_none = branch.is_some_and(is_other) || is_only_there || is_missing;
        (!is_none).then(|| CanHave {
            of: made.of.clone(),
            until,
            is_new: last.is_some(),
        })
    }
}
