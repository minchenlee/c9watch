//! The edits that shell commands make, for the review card
//! ([`super::review`]).
//!
//! An edit tool records the file it changed. `git merge`, `sed -i` and
//! `cat > src/app.ts` change files too, and the record has only the command.
//! Tests that passed before it may not pass after it, so the card does not
//! say then that the work is tested.
//!
//! Only commands that are made to change files count: a formatter, a build
//! or an install is left out, and so is `rm`.
//!
//! Agents also put their changes away (`git stash`), run the tests to see
//! which fail without them, and bring them back (`git stash pop`). Such a run
//! says nothing about the work.

use super::command_files::{files, folders};
use super::review::{absolute_path, real_path};
use super::review_danger::Access;
use super::review_rules::GIT_OPTIONS;
use super::review_runners::{commands_in, run_in};
use super::shell::{program_at, program_name, skip_options, Segment};
use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;

/// What a part of a command does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Act {
    /// Runs tests or a check.
    Run,
    /// Changes files of the project.
    Edit,
    /// `git stash`
    PutAway,
    /// `git stash pop`
    BringBack,
}

/// Where the commands of a session run.
#[derive(Clone, Copy)]
pub(crate) struct Tree<'a> {
    /// The session's folder, where a command starts.
    pub project: Option<&'a Path>,
    /// The repository it is in, else the folder.
    pub root: Option<&'a Path>,
    pub home: Option<&'a Path>,
    /// Whether tests can depend on the file at a path.
    pub counts: &'a dyn Fn(&Path) -> bool,
}

/// What `command` does, in the order of its text.
pub(crate) fn acts(command: &str, tree: Tree) -> Vec<Act> {
    let segments = commands_in(command);
    let folders = folders(&segments, tree.project, tree.home);
    let mut out = Vec::new();
    // `npm test | tee log`: a file with what a run prints is no edit.
    let mut in_run = false;
    for (segment, folder) in segments.iter().zip(&folders) {
        let folder = folder.as_deref();
        if run_in(&segment.words).is_some() {
            out.push(Act::Run);
            in_run = true;
        } else if let Some(act) = by_program(segment, folder, tree) {
            out.push(act);
        } else if !in_run && writes(command, segment, folder, tree) {
            out.push(Act::Edit);
        }
        in_run &= segment.op == "|";
    }
    out
}

/// What `git` and `patch` do.
fn by_program(segment: &Segment, folder: Option<&Path>, tree: Tree) -> Option<Act> {
    let program = program_at(&segment.words)?.at;
    let args = &segment.words[program + 1..];
    match program_name(&segment.words[program]).as_str() {
        "git" => {
            let at = skip_options(args, 0, GIT_OPTIONS);
            // Each `-C` starts from the one before it.
            let folder = args[..at.min(args.len())]
                .windows(2)
                .filter(|pair| pair[0] == "-C")
                .fold(folder.map(Path::to_path_buf), |folder, pair| {
                    Some(absolute_path(&pair[1], folder.as_deref(), tree.home))
                });
            let is_here = match (folder, tree.root) {
                (Some(folder), Some(root)) => {
                    folder.starts_with(root) || real_path(&folder).starts_with(real_path(root))
                }
                _ => true,
            };
            is_here.then(|| git(args.get(at)?, &args[at + 1..]))?
        }
        // `gh pr checkout 12`
        "gh" => args
            .iter()
            .any(|arg| arg == "checkout")
            .then_some(Act::Edit),
        "patch" => (!args.iter().any(|arg| arg == "--dry-run")).then_some(Act::Edit),
        _ => None,
    }
}

fn git(command: &str, args: &[String]) -> Option<Act> {
    let has = |flags: &[&str]| args.iter().any(|arg| flags.contains(&arg.as_str()));
    let names = args.iter().filter(|arg| !arg.starts_with('-'));
    let is_edit = match command {
        "stash" => {
            return match names.map(String::as_str).next() {
                None | Some("push" | "save") => Some(Act::PutAway),
                Some("pop" | "apply") => Some(Act::BringBack),
                _ => None,
            }
        }
        "merge" | "pull" | "rebase" | "cherry-pick" | "revert" | "am" => true,
        "apply" => !has(&["--check", "--stat", "--numstat", "--summary", "--cached"]),
        // A new branch from where it is changes no file.
        "checkout" | "switch" => {
            let is_new = has(&[
                "-b",
                "-B",
                "-c",
                "-C",
                "--create",
                "--force-create",
                "--orphan",
            ]);
            names.count() > usize::from(is_new)
        }
        "restore" => !has(&["--staged", "-S"]) || has(&["--worktree", "-W"]),
        "reset" => has(&["--hard", "--keep", "--merge"]),
        "rm" | "mv" => !has(&["--cached", "--dry-run", "-n"]),
        "clean" => !has(&["--dry-run", "-n"]),
        "submodule" => has(&["update"]),
        _ => false,
    };
    is_edit.then_some(Act::Edit)
}

/// Whether a command writes a file that counts.
fn writes(command: &str, segment: &Segment, folder: Option<&Path>, tree: Tree) -> bool {
    let Some(program) = program_at(&segment.words) else {
        return false;
    };
    let counts = |path: &str| {
        let path = absolute_path(path, folder, tree.home);
        !path.starts_with("/dev") && (tree.counts)(&path)
    };
    let args = &segment.words[program.at + 1..];
    let is_written = match program_name(&segment.words[program.at]).as_str() {
        "cp" | "mv" => args.last().is_some_and(|to| counts(to)),
        "python" | "python3" | "node" | "deno" | "bun" | "ruby" | "perl" | "php" => {
            has_code(args) && CODE_THAT_WRITES.is_match(command)
        }
        _ => false,
    };
    is_written
        || files(segment, program)
            .iter()
            .any(|(path, access)| *access == Access::CommandWrite && counts(path))
}

/// Whether an interpreter gets its code from the command (`-c '…'`, a
/// heredoc) and not from a file.
fn has_code(args: &[String]) -> bool {
    args.iter()
        .any(|arg| matches!(arg.as_str(), "-" | "-c" | "-e" | "--eval" | "eval"))
        || args.iter().all(|arg| arg.starts_with('-'))
}

/// `Path("a.py").write_text(…)`, `open(p, "w")`, `fs.writeFileSync(…)`.
static CODE_THAT_WRITES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"\bwrite_(?:text|bytes)\s*\(|\bopen\s*\([^()\n]*,\s*(?:mode\s*=\s*)?["'][wax]|\b(?:write|append)File(?:Sync)?\s*\(|\bwriteTextFile(?:Sync)?\s*\(|\bBun\.write\s*\(|\bFile\.write\s*\(|\bfile_put_contents\s*\("#,
    )
    .expect("a valid pattern")
});

#[cfg(test)]
mod tests {
    use super::*;

    fn acts_of(command: &str) -> Vec<Act> {
        let tree = Tree {
            project: Some(Path::new("/work/app")),
            root: Some(Path::new("/work/app")),
            home: Some(Path::new("/home/me")),
            counts: &|path| path.starts_with("/work/app") && !path.ends_with("notes.md"),
        };
        acts(command, tree)
    }

    #[test]
    fn commands_that_are_made_to_change_files() {
        for command in [
            "git merge feature",
            "git -C /work/app pull --rebase",
            "git -C /work -C app merge feature",
            "git checkout main",
            "git checkout -b fix origin/main",
            "git checkout -- src/app.ts",
            "git switch main",
            "git restore src/app.ts",
            "git reset --hard HEAD~1",
            "git cherry-pick abc123",
            "git apply fix.patch",
            "gh pr checkout 12",
            "patch -p1 < fix.patch",
            "sed -i '' 's/a/b/' src/app.ts",
            "sed -Ei.bak 's/a/b/' src/app.ts",
            "perl -pi -e 's/a/b/' src/app.ts",
            "cat > src/app.ts <<'EOF'\nlet a = 1;\nEOF",
            "echo 'let b = 2;' >> src/app.ts",
            "echo x | tee src/app.ts",
            "cd src && cp /tmp/app.ts app.ts",
            "python3 - <<'EOF'\nfrom pathlib import Path\nPath('a.py').write_text('x')\nEOF",
            "python3 -c \"open('a.py', 'w').write('x')\"",
            "node -e \"fs.writeFileSync('a.js', '')\"",
        ] {
            assert_eq!(acts_of(command), [Act::Edit], "{command}");
        }
    }

    #[test]
    fn commands_that_change_no_file_that_counts() {
        for command in [
            "git add -A && git commit -m 'git merge feature'",
            "git push --force-with-lease",
            "git fetch && git log --oneline -3",
            "git checkout -b fix",
            "git switch -c fix",
            "git restore --staged src/app.ts",
            "git reset HEAD~1",
            "git stash list",
            "git apply --check fix.patch",
            "git -C /work/other merge feature",
            "git -C /work/app -C ../other merge feature",
            "cd /work/other && git merge feature",
            "cat src/app.ts > /tmp/app.ts",
            "gh pr view 12 > /dev/null",
            "echo done > notes.md",
            "sed -n '1,20p' src/app.ts",
            "cp src/app.ts /tmp/app.ts",
            "rm scratch.ts",
            "cargo fmt",
            "python3 -c \"print(open('a.py').read())\"",
            "python3 scripts/write_text.py",
            "ls -la 2>&1",
        ] {
            assert_eq!(acts_of(command), [], "{command}");
        }
    }

    #[test]
    fn acts_come_in_the_order_of_the_text() {
        use Act::{BringBack, Edit, PutAway, Run};
        for (command, expected) in [
            ("npm test", &[Run][..]),
            ("npm test 2>&1 | tee src/out && git commit -am x", &[Run]),
            ("npm test > out.log; tail -3 out.log", &[Run]),
            ("npm test && git merge feature", &[Run, Edit]),
            ("sed -i 's/a/b/' src/a.ts && npm test", &[Edit, Run]),
            (
                "git stash -q && npm test; git stash pop",
                &[PutAway, Run, BringBack],
            ),
            ("git stash push -m wip src/a.ts", &[PutAway]),
            ("git stash apply stash@{0}", &[BringBack]),
        ] {
            assert_eq!(acts_of(command), expected, "{command}");
        }
    }
}
