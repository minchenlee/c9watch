//! What git printed about the files that it changed, and `rm` about those
//! that were not there, for the review card ([`super::review_work`]).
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
    /// `git commit` made one.
    Committed,
    /// A git command did nothing, or stopped at a conflict.
    Failed,
}

/// The files that `command` was to take away, move, copy or put back and that
/// it did not, by what `rm`, `mv`, `cp` or git printed.
pub(crate) fn not_there(command: &str, text: &str) -> Vec<String> {
    static LINE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?xm)^(?:
            (?:\S*/)?(?:rm|mv|cp|unlink|trash):\ (?:cannot\ (?:[a-z]+\ )+)?
                ['‘]?(?<path>.+?)['’]?(?:\ for\ reading)?
                :\ (?:No\ such\ file\ or\ directory|Permission\ denied|Read-only\ file\ system)
            | (?:fatal|error):\ pathspec\ '(?<spec>.+)'\ did\ not\ match\ any\ file.*
            )\s*$",
        )
        .expect("a valid pattern")
    });
    let words = ["rm", "mv", "cp", "unlink", "trash", "git"];
    if !words.iter().any(|word| command.contains(word)) {
        return Vec::new();
    }
    let found = LINE.captures_iter(text);
    found
        .filter_map(|line| line.name("path").or(line.name("spec")))
        .map(|path| path.as_str().to_string())
        .collect()
}

/// The files that a command was to read and that were not there, by what the
/// programs of its output `text` print.
pub(crate) fn missing_files(text: &str) -> Vec<String> {
    static LINE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?xim)^\ *(?:
            [^\s:]+:\ (?:line\ \d+:\ |\d+:\ )?
                (?:(?:cannot|can't|could\ not)\ (?:open|access|stat|read|find)\ (?:file\ )?)?
                ['‘]?(?<path>[^\s'‘’:]+)['’]?(?:\ for\ reading)?
                (?::\ |\ \()no\ such\ file\ or\ directory\)?
            | (?:\S+\ )?no\ such\ file\ or\ directory:\ (?<named>\S+)
            )\s*$",
        )
        .expect("a valid pattern")
    });
    if !text.contains("o such file or directory") {
        return Vec::new();
    }
    let found = LINE.captures_iter(text);
    let paths = found.filter_map(|line| line.name("path").or(line.name("named")));
    paths.map(|path| path.as_str().to_string()).collect()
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
            (
                GitSaid::Committed,
                r"^\[(?:detached HEAD|\S+)(?: \(root-commit\))? [0-9a-f]{7,64}\] ",
            ),
            (
                GitSaid::Failed,
                r"^(?:fatal: |error: (?:pathspec|unable to|cannot|could not|Your local changes|you need to resolve)|Automatic merge failed; |merge: .+ - not something we can merge$)",
            ),
        ]
        .into_iter()
        .map(|(said, line)| (said, Regex::new(line).expect("a valid pattern")))
        .collect()
    });
    let words = [
        "stash",
        "merge",
        "pull",
        "rebase",
        "add",
        "commit",
        "checkout",
        "restore",
        "stage",
        "cherry-pick",
        "revert",
        "apply",
    ];
    if !command.contains("git") || !words.iter().any(|word| command.contains(word)) {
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
        for (command, output) in [
            (
                "git merge fix",
                "Auto-merging a\nCONFLICT (content): Merge conflict in a\nAutomatic merge failed; fix conflicts and then commit the result.",
            ),
            (
                "git cherry-pick fix && git stash",
                "CONFLICT (content): Merge conflict in a\nerror: could not apply 143bfd5... b",
            ),
            ("git merge fix", "merge: fix - not something we can merge"),
        ] {
            assert_eq!(git_said(command, output), [Failed], "{output}");
        }
        // A test of a git tool prints such lines too.
        assert_eq!(git_said("npm test", "No local changes to save"), []);
    }

    #[test]
    fn files_that_a_command_was_to_read() {
        for line in [
            "cat: .env: No such file or directory",
            "head: cannot open '.env' for reading: No such file or directory",
            "sed: can't read .env: No such file or directory",
            "/usr/bin/grep: .env: No such file or directory",
            "awk: cannot open .env (No such file or directory)",
            "bash: line 3: .env: No such file or directory",
            "zsh:1: no such file or directory: .env",
            "(eval):source:1: no such file or directory: .env",
        ] {
            let text = format!("$ go\n{line}\ndone\n");
            assert_eq!(missing_files(&text), [".env"], "{line}");
        }
        for line in [
            "Error: ENOENT: no such file or directory, open '.env'",
            "It says No such file or directory",
            "cat: .env: Permission denied",
        ] {
            assert_eq!(missing_files(line), Vec::<String>::new(), "{line}");
        }
    }

    #[test]
    fn files_that_were_not_there() {
        for line in [
            "rm: cannot remove 'test/a.test.ts': No such file or directory",
            // macOS
            "rm: test/a.test.ts: No such file or directory",
            "mv: cannot stat 'test/a.test.ts': No such file or directory",
            "fatal: pathspec 'test/a.test.ts' did not match any files",
        ] {
            let text = format!("removing\n{line}\ndone");
            assert_eq!(
                not_there("rm a || true", &text),
                ["test/a.test.ts"],
                "{line}"
            );
        }
        assert_eq!(not_there("rm a", "removed 'a'"), Vec::<String>::new());
        let other = "cat: a: No such file or directory";
        assert_eq!(not_there("cat a; rm b", other), Vec::<String>::new());
    }
}
