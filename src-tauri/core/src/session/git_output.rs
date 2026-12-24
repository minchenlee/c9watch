//! What git printed about the files that it changed, for the review card
//! ([`super::review_work`]).
//!
//! `git stash` can have had nothing to put away, `git stash pop` can have
//! stopped at a conflict, and `git pull` can have found nothing new. The
//! command is the same, and what it did shows only in its output. These are
//! the lines of git 2.43 in English; another language, `-q` or a pipe
//! leaves none, and then it is not known what the command did.

use regex::Regex;
use std::sync::LazyLock;

/// What a line says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitSaid {
    /// `git stash` put changes away.
    Saved,
    /// `git stash` found no change.
    NothingToSave,
    /// `git stash pop` brought them back, or `git stash drop` threw them
    /// away.
    Dropped,
    /// `git stash pop` did not get all of them back, and kept the entry.
    Kept,
    /// There is no stash entry.
    NoEntry,
    /// `git merge`, `git pull` or `git rebase` had nothing to do.
    UpToDate,
    /// `git merge` or `git pull` put the files at another commit as it is.
    FastForward,
}

/// What the output `text` of `command` says, in its order.
pub(crate) fn git_said(command: &str, text: &str) -> Vec<GitSaid> {
    static LINES: LazyLock<Vec<(GitSaid, Regex)>> = LazyLock::new(|| {
        [
            (GitSaid::Saved, r"^Saved working directory and index state "),
            (GitSaid::NothingToSave, r"^No local changes to save$"),
            (GitSaid::Dropped, r"^Dropped \S*stash@\{[0-9]+\} \("),
            (
                GitSaid::Kept,
                r"^The stash entry is kept in case you need it again\.$",
            ),
            (GitSaid::NoEntry, r"^No stash entries found\.$"),
            (
                GitSaid::UpToDate,
                r"^(?:Already up[ -]to[ -]date\.|Current branch .+ is up to date\.)$",
            ),
            (GitSaid::FastForward, r"^Fast-forward$"),
        ]
        .into_iter()
        .map(|(said, line)| (said, Regex::new(line).expect("a valid pattern")))
        .collect()
    });
    if !["stash", "merge", "pull", "rebase"]
        .iter()
        .any(|word| command.contains(word))
    {
        return Vec::new();
    }
    text.lines()
        .filter_map(|line| {
            let line = line.trim_end();
            let found = LINES.iter().find(|(_, pattern)| pattern.is_match(line));
            found.map(|(said, _)| *said)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Recorded with git 2.43.
    #[test]
    fn what_git_did() {
        use GitSaid::*;
        for (output, expected) in [
            (
                "Saved working directory and index state WIP on main: 1a2b3c4 first\n",
                &[Saved][..],
            ),
            (
                "Saved working directory and index state On main: before the fix",
                &[Saved],
            ),
            ("No local changes to save", &[NothingToSave]),
            (
                "On branch main\nChanges not staged for commit:\n\tmodified:   a.py\n\nno changes added to commit (use \"git add\" and/or \"git commit -a\")\nDropped refs/stash@{0} (8a7c1d2e3f)",
                &[Dropped],
            ),
            (
                "Auto-merging a.py\nCONFLICT (content): Merge conflict in a.py\nThe stash entry is kept in case you need it again.",
                &[Kept],
            ),
            ("No stash entries found.", &[NoEntry]),
            (
                "Saved working directory and index state WIP on main: 1a2b3c4 first\n1 failed, 3 passed in 0.02s\nDropped refs/stash@{0} (8a7c1d2e3f)",
                &[Saved, Dropped],
            ),
            ("1 failed, 3 passed in 0.02s", &[]),
        ] {
            assert_eq!(
                git_said("git stash && pytest; git stash pop", output),
                expected,
                "{output}"
            );
        }
        assert_eq!(
            git_said("git pull", "From ..\nAlready up to date."),
            [UpToDate]
        );
        assert_eq!(
            git_said(
                "git pull",
                "Updating 1a2b3c4..5d6e7f8\nFast-forward\n a | 1 +"
            ),
            [FastForward]
        );
        let merged = "Merge made by the 'ort' strategy.\n a | 1 +";
        assert_eq!(git_said("git merge fix", merged), []);
        // A test of a git tool prints such lines too.
        assert_eq!(git_said("npm test", "No local changes to save"), []);
    }
}
