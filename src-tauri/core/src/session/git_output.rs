//! What git printed about the files that it changed, and `rm` about those
//! that were not there, for the review card ([`super::review_work`]).
//!
//! `git stash` can have had nothing to put away, `git stash pop` can have
//! stopped at a conflict, `git pull` can have found nothing new, and `git
//! checkout` can have refused. The command is the same, and what it did shows
//! only in its output. These are the lines of git 2.43 in English; another
//! language, `-q` or a pipe leaves none, and then it is not known what the
//! command did.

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
    /// It found nothing to put in one.
    NothingToCommit,
    /// `git checkout` found the files as they were to be.
    Unchanged,
    /// git refused to do what the command says, and changed nothing.
    Refused,
    /// It can have stopped halfway, as at a conflict.
    Failed,
}

/// The lines of [`GitSaid::Refused`].
const REFUSED: &str = r"(?x)^(?:
    fatal:\ (?:
        pathspec\ '
        | bad\ (?:revision\ '|source,)
        | ambiguous\ argument\ '
        | invalid\ (?:reference:|upstream)\ .
        | could\ not\ (?:resolve\ \S+$|open\ '.+'\ for\ reading|read\ (?:Username|Password)\ for\ .)
        | Failed\ to\ resolve\ '
        | '.+'\ is\ already\ (?:checked\ out|used\ by\ worktree)\ at\ '
        | a\ branch\ named\ '
        | There\ is\ no\ merge\ (?:to\ abort|in\ progress)
        | [Nn]o\ rebase\ in\ progress
        | Resolve\ operation\ not\ in\ progress
        | (?:cherry-pick|revert)\ failed$
        | Exiting\ because\ of\ (?:an\ unresolved\ conflict|unfinished\ merge)
        | cannot\ switch\ branch\ while\ .
        | clean\.requireForce\ .
        | not\ a\ git\ repository
        | '.+'\ does\ not\ appear\ to\ be\ a\ git\ repository
        | repository\ '.+'\ not\ found
        | unable\ to\ (?:access\ '|fork$)
        | Could\ not\ read\ from\ remote\ repository
        | Authentication\ failed\ for\ '
        | couldn't\ find\ remote\ ref\ .
        | Not\ possible\ to\ fast-forward
        | Need\ to\ specify\ how\ to\ reconcile\ .
        | refusing\ to\ merge\ unrelated\ histories
    )
    | error:\ (?:
        pathspec\ '
        | Your\ local\ changes\ to\ the\ following\ files\ would\ be\ overwritten\ .
        | The\ following\ untracked\ working\ tree\ files\ would\ be\ .
        | you\ need\ to\ resolve\ your\ current\ index\ first
        | \S+\ is\ not\ possible\ because\ you\ have\ unmerged\ files
        | cannot\ (?:rebase|pull\ with\ rebase|run\ ssh):\ .
        | no\ cherry-pick\ or\ revert\ in\ progress
        | can't\ open\ patch\ '
        | No\ valid\ patches\ in\ input
        | corrupt\ patch\ at\ .
        | .+:\ patch\ does\ not\ apply$
    )
    | merge:\ .+\ -\ not\ something\ we\ can\ merge$
    | There\ is\ no\ tracking\ information\ for\ the\ current\ branch\.$
    | Aborting$
)";

/// The files that `command` was to edit, take away, move, copy or put back and
/// that it did not, by what `sed`, `rm`, `mv`, `cp`, perl or git printed.
pub(crate) fn not_there(command: &str, text: &str) -> Vec<String> {
    static LINE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?xm)^(?:
            (?:\S*/)?(?:rm|mv|cp|unlink|trash|g?sed):\ (?:cannot\ (?:[a-z]+\ )+|can't\ read\ )?
                ['‘]?(?<path>.+?)['’]?(?:\ for\ reading)?
                :\ (?:No\ such\ file\ or\ directory|Permission\ denied|Read-only\ file\ system)
            | Can't\ open\ (?<opened>.+?):\ (?:No\ such\ file\ or\ directory|Permission\ denied)\.?
            | (?:fatal|error):\ pathspec\ '(?<spec>.+)'\ did\ not\ match\ any\ file.*
            )\s*$",
        )
        .expect("a valid pattern")
    });
    let words = ["rm", "mv", "cp", "unlink", "trash", "git", "sed", "perl"];
    if !words.iter().any(|word| command.contains(word)) {
        return Vec::new();
    }
    let found = LINE.captures_iter(text);
    found
        .filter_map(|line| {
            let named = line.name("path").or(line.name("opened"));
            named.or(line.name("spec"))
        })
        .map(|path| path.as_str().to_string())
        .collect()
}

/// The scripts that a command was to start and that are not there, by what a
/// package manager or Python printed.
pub(crate) fn no_script(text: &str) -> Vec<String> {
    static LINE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?xm)^\ *(?:
            npm\ (?:error|ERR!)\ Missing\ script:\ "(?<npm>[^"]+)"
            | ERR_PNPM_NO_SCRIPT\ +Missing\ script:\ (?<pnpm>\S+)
            | error\ Command\ "(?<yarn>[^"]+)"\ not\ found\.
            | Usage\ Error:\ Couldn't\ find\ a\ script\ named\ "(?<berry>[^"]+)"\.
            | error:\ Script\ not\ found\ "(?<bun>[^"]+)"
            | \S*[Pp]ython[\d.]*:\ can't\ open\ file\ '(?<python>.+)':\ .*
            )\s*$"#,
        )
        .expect("a valid pattern")
    });
    if !["script", "not found", "can't open file"]
        .iter()
        .any(|words| text.contains(words))
    {
        return Vec::new();
    }
    let names = ["npm", "pnpm", "yarn", "berry", "bun", "python"];
    let found = LINE.captures_iter(text);
    let found = found.filter_map(|line| names.iter().find_map(|name| line.name(name)));
    found.map(|name| name.as_str().to_string()).collect()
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
                GitSaid::NothingToCommit,
                r"^(?:nothing to commit, |nothing added to commit but |no changes added to commit )",
            ),
            (
                GitSaid::Unchanged,
                r"^(?:Already on '(?<branch>.+)'|Updated 0 paths from .+)$",
            ),
            // It has changed files before that.
            (
                GitSaid::Failed,
                r"^(?:Rebasing \(|hint: Could not execute the todo command)",
            ),
            (GitSaid::Refused, REFUSED),
            (
                GitSaid::Failed,
                r"^(?:fatal: |error: (?:unable to|cannot|could not)|Automatic merge failed; )",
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
        "switch",
        "restore",
        "reset",
        "clean",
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
            let (said, pattern) = LINES.iter().find(|(_, pattern)| pattern.is_match(line))?;
            // Another git command, of a script, can be on another branch.
            let named = pattern.captures(line);
            let named = named.as_ref().and_then(|line| line.name("branch"));
            let is_of_it = named.is_none_or(|branch| command.contains(branch.as_str()));
            is_of_it.then_some(*said)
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
        for output in [
            "On branch main\nnothing to commit, working tree clean",
            "On branch main\nUntracked files:\n\tb\n\nnothing added to commit but untracked files present (use \"git add\" to track)",
            "On branch main\nChanges not staged for commit:\n\tmodified:   a\n\nno changes added to commit (use \"git add\" and/or \"git commit -a\")",
        ] {
            let said = git_said("git commit -qm x", output);
            assert_eq!(said, [NothingToCommit], "{output}");
        }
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
                &[NothingToCommit, Dropped],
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
            (
                "git rebase main",
                "Rebasing (1/2)\rerror: The following untracked working tree files would be overwritten by merge:",
            ),
        ] {
            assert_eq!(git_said(command, output), [Failed], "{output}");
        }
        // A test of a git tool prints such lines too.
        assert_eq!(git_said("npm test", "No local changes to save"), []);
    }

    /// Each of these left the files as they were. Recorded with git 2.43.
    #[test]
    fn what_git_did_not_do() {
        for output in [
            "error: pathspec 'nope' did not match any file(s) known to git",
            "fatal: invalid reference: nope",
            "fatal: 'fix' is already used by worktree at '/repo/fix'",
            "fatal: ambiguous argument 'nope': unknown revision or path not in the working tree.\nUse '--' to separate paths from revisions, like this:",
            "fatal: could not resolve nope",
            "fatal: bad revision 'nope'",
            "fatal: invalid upstream 'nope'",
            "merge: nope - not something we can merge",
            "fatal: There is no merge to abort (MERGE_HEAD missing).",
            "fatal: No rebase in progress?",
            "error: no cherry-pick or revert in progress",
            "error: cannot rebase: You have unstaged changes.\nerror: Please commit or stash them.",
            "error: cannot pull with rebase: You have unstaged changes.",
            "error: you need to resolve your current index first\nsrc/a.ts: needs merge",
            "fatal: cannot switch branch while merging\nConsider \"git merge --quit\" or \"git worktree add\".",
            "error: can't open patch 'p.diff': No such file or directory",
            "error: patch failed: src/a.ts:1\nerror: src/a.ts: patch does not apply",
            "error: No valid patches in input (allow with \"--allow-empty\")",
            "fatal: not a git repository (or any of the parent directories): .git",
            "fatal: unable to access 'https://example.org/app.git/': Could not resolve host: example.org",
            "fatal: couldn't find remote ref nobranch",
            "hint: Diverging branches can't be fast-forwarded, you need to either:\nfatal: Not possible to fast-forward, aborting.",
            "fatal: Need to specify how to reconcile divergent branches.",
            "fatal: refusing to merge unrelated histories",
            "There is no tracking information for the current branch.\nPlease specify which branch you want to merge with.",
        ] {
            let said = git_said("git pull", output);
            let is_refused = !said.is_empty() && said.iter().all(|said| *said == GitSaid::Refused);
            assert!(is_refused, "{output}: {said:?}");
        }
        let overwritten = "error: Your local changes to the following files would be overwritten by merge:\n\tsrc/a.ts\nPlease commit your changes or stash them before you merge.\nAborting\nUpdating 407bfb1..204a72f";
        assert_eq!(git_said("git pull", overwritten), [GitSaid::Refused; 2]);
        let failed = "error: The following untracked working tree files would be overwritten by merge:\n\tsrc/n.ts\nAborting\nfatal: cherry-pick failed";
        assert_eq!(
            git_said("git cherry-pick fix", failed),
            [GitSaid::Refused; 3]
        );
        // Those that it was on, or had, already.
        let same = "Already on 'main'\nYour branch is up to date with 'origin/main'.";
        assert_eq!(git_said("git checkout main", same), [GitSaid::Unchanged]);
        assert_eq!(git_said("git checkout fix && ./deploy.sh", same), []);
        let none = "Updated 0 paths from the index";
        assert_eq!(git_said("git checkout a.ts", none), [GitSaid::Unchanged]);
        assert_eq!(
            git_said("git checkout a.ts", "Updated 1 path from the index"),
            []
        );
    }

    #[test]
    fn scripts_that_are_not_there() {
        for (output, name) in [
            ("npm error Missing script: \"tst\"\nnpm error", "tst"),
            ("npm ERR! Missing script: \"tst\"", "tst"),
            (" ERR_PNPM_NO_SCRIPT  Missing script: tst", "tst"),
            ("error Command \"tst\" not found.", "tst"),
            ("Usage Error: Couldn't find a script named \"tst\".", "tst"),
            ("error: Script not found \"tst\"", "tst"),
            (
                "python3: can't open file '/repo/app/gen.py': [Errno 2] No such file or directory",
                "/repo/app/gen.py",
            ),
        ] {
            assert_eq!(no_script(output), [name], "{output}");
        }
        assert_eq!(no_script("the script was not found"), Vec::<String>::new());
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
            "sed: can't read test/a.test.ts: No such file or directory",
            // macOS
            "sed: test/a.test.ts: No such file or directory",
            "Can't open test/a.test.ts: No such file or directory.",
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
