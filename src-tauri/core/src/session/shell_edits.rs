//! What shell commands do to the files of a checkout, for the review card
//! ([`super::review_work`]).
//!
//! An edit tool records the file it changed. `git merge`, `sed -i` and `rm`
//! change files too, and the record has only the command. Tests that passed
//! before it may not pass after it. What the programs do is in
//! [`super::review_programs`].
//!
//! Agents also put their changes away (`git stash`), run the tests to see
//! which fail without them, and bring them back (`git stash pop`).

use super::command_files::{edits_in_place, files, placed, works_in};
use super::review_danger::Access;
use super::review_programs::{done_by, Context};
use super::review_rules::GIT_OPTIONS;
use super::review_runners::{commands_in, launched, name_parts, run_in, tool_name};
use super::sanitize::truncate_chars;
use super::shell::{program_at, program_name, skip_options, Segment};
use regex::Regex;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// A command is shown with this many characters.
const SHOWN_MAX_CHARS: usize = 60;

/// Something that a part of a command does.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Act {
    /// The index of the part in [`commands_in`].
    pub at: usize,
    /// Where. `None`: not known.
    pub folder: Option<PathBuf>,
    pub does: Does,
    /// The part, as text.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Does {
    /// Runs tests or a check.
    Run,
    /// Changes the files at these paths; when there are none, files that the
    /// command does not name.
    Edit(Vec<PathBuf>),
    /// Makes these files, writes them whole or adds to them.
    Write(Vec<PathBuf>),
    /// Takes these files away. `is_deep`: folders too, with all in them.
    Remove { paths: Vec<PathBuf>, is_deep: bool },
    /// `mv`: takes these files or folders away, and puts them at `to`.
    Move { paths: Vec<PathBuf>, to: PathBuf },
    /// Can change files: what it does is not in the record.
    MayEdit,
    /// `git checkout main`, `git reset --hard`: files become what git has.
    FromGit,
    /// `git merge`: so too, unless there was nothing new.
    Merge,
    /// `git pull`, `git rebase`: the same.
    Update,
    /// `git commit`
    Commit,
    /// `git stash`. `all`: not only some of the changes.
    PutAway { all: bool },
    /// `git stash pop`, `git stash apply`
    BringBack,
    /// `git stash drop`
    ThrowAway,
    /// `git worktree add`, `git clone`: the folder is that of a new
    /// checkout.
    NewCheckout,
}

/// What `command` does, in the order of its text, when it starts in the
/// folder `start`.
pub(crate) fn acts(command: &str, start: Option<&Path>, home: Option<&Path>) -> Vec<Act> {
    let segments = commands_in(command);
    let functions = functions(command);
    let mut out = Vec::new();
    // `npm test | tee log`: a file with what a run prints is no edit.
    let mut in_run = false;
    let commands = segments.iter().zip(placed(&segments, start, home));
    for (at, (as_written, command_at)) in commands.enumerate() {
        let segment = &command_at.segment;
        let is_here = !segment.remote;
        let folder = works_in(&segment.words, command_at.folder.as_deref(), home);
        let folder = folder.filter(|_| is_here);
        let mut add = |does: Does, folder: Option<PathBuf>| {
            let text = as_written.words.join(" ");
            let line = text.lines().next().unwrap_or_default();
            out.push(Act {
                at,
                folder,
                does,
                text: truncate_chars(line, SHOWN_MAX_CHARS),
            });
        };
        if run_in(&as_written.words).is_some() {
            if rewrites(&as_written.words) {
                add(Does::MayEdit, folder.clone());
            }
            add(Does::Run, folder);
            in_run = true;
        } else if !in_run && is_here {
            let cx = Context {
                folder: folder.as_deref(),
                home,
                text: command,
            };
            for does in done(segment, &functions, &cx) {
                let folder = match does {
                    Does::NewCheckout => new_checkout(segment, &cx),
                    _ => folder.clone(),
                };
                add(does, folder);
            }
        }
        in_run &= segment.op == "|";
    }
    out
}

/// Whether a run also rewrites the code that it checks: `eslint --fix`,
/// `npm run lint:fix`.
fn rewrites(words: &[String]) -> bool {
    let args = launched(words).map_or(&[][..], |words| &words[1..]);
    args.iter().any(|arg| {
        let option = arg.split('=').next().unwrap_or(arg);
        matches!(option, "--fix" | "--write" | "--apply")
            || option.starts_with("--fix-")
            || (!arg.starts_with('-') && name_parts(arg).iter().any(|part| part == "fix"))
    })
}

/// The names of the shell functions that the text defines. What they do is
/// read where they are written.
fn functions(command: &str) -> Vec<String> {
    static FUNCTION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)(?:^|[;{&])\s*(?:function\s+([\w-]+)|([\w-]+)\s*\(\s*\))")
            .expect("a valid pattern")
    });
    let names = FUNCTION.captures_iter(command);
    names
        .filter_map(|groups| groups.get(1).or(groups.get(2)))
        .map(|name| name.as_str().to_string())
        .collect()
}

/// What one simple command does that is no run.
fn done(segment: &Segment, functions: &[String], cx: &Context) -> Vec<Does> {
    let Some(program) = program_at(&segment.words) else {
        return Vec::new();
    };
    let words = &segment.words[program.at..];
    let does = match tool_name(&words[0]).as_str() {
        _ if functions.contains(&words[0]) => None,
        "git" => git(&words[1..], cx),
        _ => done_by(words, cx),
    };
    // What it writes: `> file`, `tee file`, `sed -i … file`.
    let files = files(segment, program);
    let written = files
        .iter()
        .filter(|(_, access)| *access == Access::CommandWrite)
        .map(|(path, _)| path.as_str());
    // The files of `sed -i` have names, if they are not `src/*.ts`.
    if edits_in_place(&program_name(&words[0]), &words[1..]) {
        return cx.edit_of(written).or(does).into_iter().collect();
    }
    does.into_iter().chain(cx.write_of(written)).collect()
}

/// What a git command with its arguments does.
fn git(args: &[String], cx: &Context) -> Option<Does> {
    let at = skip_options(args, 0, GIT_OPTIONS);
    let command = args.get(at)?.as_str();
    let args = &args[at + 1..];
    let has = |flags: &[&str]| args.iter().any(|arg| flags.contains(&arg.as_str()));
    // `-` is the branch before this one.
    let names = || {
        args.iter()
            .filter(|arg| !arg.starts_with('-') || *arg == "-")
    };
    let edit = || Does::Edit(Vec::new());
    let does = match command {
        "stash" => return stash(args),
        "commit" => Does::Commit,
        "merge" => Does::Merge,
        "pull" | "rebase" => Does::Update,
        "clone" => Does::NewCheckout,
        "worktree" if names().next().is_some_and(|name| name == "add") => Does::NewCheckout,
        "worktree" => return None,
        "am" | "cherry-pick" | "revert" => edit(),
        "apply" if has(&["--check", "--stat", "--numstat", "--summary", "--cached"]) => {
            return None
        }
        "apply" => edit(),
        "rm" | "mv" if has(&["--cached", "--dry-run", "-n"]) => return None,
        "rm" => return cx.remove(command, args),
        "mv" => return cx.rename(args),
        "bisect" | "sparse-checkout" | "filter-branch" | "filter-repo" => Does::FromGit,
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
            // A new branch from where it is changes no file.
            let changes = names().count() > usize::from(is_new);
            changes.then_some(Does::FromGit)?
        }
        "restore" if has(&["--staged", "-S"]) && !has(&["--worktree", "-W"]) => return None,
        "restore" => Does::FromGit,
        "reset" => has(&["--hard", "--keep", "--merge"]).then_some(Does::FromGit)?,
        "clean" => (!has(&["--dry-run", "-n"])).then_some(Does::FromGit)?,
        "submodule" => has(&["update", "add", "sync"]).then_some(Does::FromGit)?,
        "lfs" => has(&["pull", "checkout"]).then_some(Does::FromGit)?,
        _ if GIT_LEAVES_FILES.contains(&command) => return None,
        // A name that the person gave to something else.
        _ => Does::MayEdit,
    };
    Some(does)
}

/// What `git stash` with its arguments does.
fn stash(args: &[String]) -> Option<Does> {
    let options = ["-m", "--message"];
    let at = skip_options(args, 0, &options);
    match args.get(at).map(String::as_str) {
        None | Some("push" | "save") => {
            let is_push = args.get(at).is_some_and(|word| word == "push");
            let after = skip_options(args, at + 1, &options);
            let is_part = args.iter().any(|arg| {
                let part = ["-k", "--keep-index", "-p", "--patch", "-S", "--staged"];
                part.contains(&arg.as_str()) || arg.starts_with("--pathspec")
            });
            let names_files = is_push && after < args.len();
            Some(Does::PutAway {
                all: !is_part && !names_files,
            })
        }
        Some("pop" | "apply" | "branch") => Some(Does::BringBack),
        Some("drop" | "clear") => Some(Does::ThrowAway),
        _ => None,
    }
}

/// git's commands that change no file of the checkout.
const GIT_LEAVES_FILES: &[&str] = &[
    "add",
    "annotate",
    "archive",
    "blame",
    "branch",
    "bugreport",
    "bundle",
    "cat-file",
    "check-ignore",
    "cherry",
    "column",
    "commit-graph",
    "commit-tree",
    "config",
    "count-objects",
    "credential",
    "describe",
    "diff",
    "diff-index",
    "diff-tree",
    "difftool",
    "fetch",
    "for-each-ref",
    "for-each-repo",
    "format-patch",
    "fsck",
    "gc",
    "get-tar-commit-id",
    "grep",
    "hash-object",
    "help",
    "init",
    "instaweb",
    "interpret-trailers",
    "log",
    "ls-files",
    "ls-remote",
    "ls-tree",
    "maintenance",
    "merge-base",
    "merge-tree",
    "mktag",
    "mktree",
    "multi-pack-index",
    "name-rev",
    "notes",
    "pack-objects",
    "pack-refs",
    "patch-id",
    "prune",
    "push",
    "range-diff",
    "reflog",
    "remote",
    "repack",
    "replace",
    "request-pull",
    "rerere",
    "rev-list",
    "rev-parse",
    "send-email",
    "shortlog",
    "show",
    "show-branch",
    "show-index",
    "show-ref",
    "stage",
    "status",
    "stripspace",
    "symbolic-ref",
    "tag",
    "unpack-objects",
    "update-index",
    "update-ref",
    "var",
    "verify-commit",
    "verify-pack",
    "verify-tag",
    "version",
    "whatchanged",
    "write-tree",
];

/// The folder of the checkout that `git worktree add` or `git clone` makes.
fn new_checkout(segment: &Segment, cx: &Context) -> Option<PathBuf> {
    let words = &segment.words;
    let command = words
        .iter()
        .position(|word| matches!(word.as_str(), "clone" | "add"))?;
    let with_value = [
        "-b",
        "-B",
        "--reason",
        "--branch",
        "--depth",
        "-o",
        "--origin",
        "--reference",
        "-c",
        "--config",
    ];
    let at = skip_options(words, command + 1, &with_value);
    let first = words.get(at)?;
    let path = if words[command] == "clone" {
        let after = skip_options(words, at + 1, &with_value);
        match words.get(after) {
            Some(folder) => folder.clone(),
            // The name of the repository.
            None => {
                let name = first.trim_end_matches('/').rsplit(['/', ':']).next()?;
                name.trim_end_matches(".git").to_string()
            }
        }
    } else {
        first.clone()
    };
    cx.files([path.as_str()].into_iter())?.into_iter().next()
}

#[cfg(test)]
mod tests {
    use super::super::review::absolute_path;
    use super::*;

    /// What `command` does in `/work/app`: each act with its folder.
    fn acts_of(command: &str) -> Vec<(Does, Option<PathBuf>)> {
        let (here, home) = (Path::new("/work/app"), Path::new("/home/me"));
        let acts = acts(command, Some(here), Some(home));
        let folder = |at: PathBuf| absolute_path(&at.to_string_lossy(), None, None);
        acts.into_iter()
            .map(|act| (act.does, act.folder.map(folder)))
            .collect()
    }

    fn does(command: &str) -> Vec<Does> {
        acts_of(command).into_iter().map(|(does, _)| does).collect()
    }

    #[test]
    fn what_git_does_to_the_files() {
        use Does::*;
        for (expected, commands) in [
            (
                Some(Merge),
                &["git merge feature", "git -c a=b merge x"][..],
            ),
            (Some(Update), &["git pull --rebase", "git rebase main"]),
            (
                Some(FromGit),
                &[
                    "git checkout main",
                    "git checkout -",
                    "git checkout -b fix origin/main",
                    "git checkout -- src/a.ts",
                    "git switch main",
                    "git restore src/a.ts",
                    "git restore --staged --worktree src/a.ts",
                    "git reset --hard HEAD~1",
                    "git clean -fd",
                    "git submodule update --init",
                    "gh pr checkout 12",
                    "gh pr merge 12 --squash --delete-branch",
                ],
            ),
            (
                Some(Edit(Vec::new())),
                &[
                    "git cherry-pick abc123",
                    "git revert HEAD",
                    "git apply fix.patch",
                ],
            ),
            (Some(Commit), &["git add -A && git commit -m 'git merge x'"]),
            (
                Some(PutAway { all: true }),
                &[
                    "git stash",
                    "git stash -u",
                    "git stash push -m 'a b'",
                    "git stash save a",
                ],
            ),
            (
                Some(PutAway { all: false }),
                &[
                    "git stash -k",
                    "git stash push -m a -- src/a.ts",
                    "git stash push src/a.ts",
                ],
            ),
            (
                Some(BringBack),
                &["git stash pop", "git stash apply stash@{1}"],
            ),
            (Some(ThrowAway), &["git stash drop"]),
            // An alias of the person.
            (Some(MayEdit), &["git sync"]),
            (
                None,
                &[
                    "git status && git fetch && git log --oneline -3",
                    "git push --force-with-lease",
                    "git checkout -b fix",
                    "git switch -c fix",
                    "git restore --staged src/a.ts",
                    "git reset HEAD~1",
                    "git clean -n",
                    "git stash list",
                    "git stash show -p",
                    "git apply --check fix.patch",
                    "git rm --cached .env",
                    "git worktree remove ../base",
                    "gh pr merge 12 --squash",
                    "gh pr view 12",
                ],
            ),
        ] {
            for command in commands {
                assert_eq!(does(command), Vec::from_iter(expected.clone()), "{command}");
            }
        }
    }

    #[test]
    fn where_a_command_does_it() {
        use Does::*;
        for (command, expected, folder) in [
            ("git merge a", Merge, Some("/work/app")),
            ("git -C ../lib merge a", Merge, Some("/work/lib")),
            ("cd web && npm test", Run, Some("/work/app/web")),
            ("(cd ~/lib; ./gen.sh)", MayEdit, Some("/home/me/lib")),
            ("cd \"$DIR\" && git pull", Update, None),
            // The container has the same code.
            ("docker compose exec web npm test", Run, Some("/work/app")),
            (
                "git worktree add ../base main",
                NewCheckout,
                Some("/work/base"),
            ),
            (
                "git worktree add -b fix ../fix",
                NewCheckout,
                Some("/work/fix"),
            ),
            (
                "git clone --depth 1 https://git.test/me/lib.git",
                NewCheckout,
                Some("/work/app/lib"),
            ),
            ("git clone me:lib /tmp/lib", NewCheckout, Some("/tmp/lib")),
            ("gh repo clone me/lib", NewCheckout, Some("/work/app/lib")),
        ] {
            let folder = folder.map(PathBuf::from);
            assert_eq!(acts_of(command), [(expected, folder)], "{command}");
        }
        // On another machine.
        assert_eq!(acts_of("ssh host 'cd app && git pull && ./gen.sh'"), []);
    }

    #[test]
    fn acts_come_in_the_order_of_the_text() {
        use Does::*;
        let file = || vec![PathBuf::from("/work/app/src/a.ts")];
        for (command, expected) in [
            ("npm test", vec![Run]),
            (
                "npm run build && npm test && git merge a",
                vec![Run, Run, Merge],
            ),
            (
                "sed -i 's/a/b/' src/a.ts && npm test",
                vec![Edit(file()), Run],
            ),
            (
                "echo x > src/a.ts; echo y | tee -a src/a.ts",
                vec![Write(file()), Write(file())],
            ),
            (
                "git stash -q && npm test; git stash pop",
                vec![PutAway { all: true }, Run, BringBack],
            ),
            // A linter that is told to fix what it finds.
            ("npx eslint . --fix && npm test", vec![MayEdit, Run, Run]),
            ("npm run lint:fix", vec![MayEdit, Run]),
            // What a run prints is no part of the work, wherever it goes.
            ("npm test | tee src/a.ts; tail -3 src/a.ts", vec![Run]),
            ("npm test > src/a.ts 2>&1", vec![Run]),
            // What a function does is read where it is written.
            ("t() { npm test; }; t; t", vec![Run]),
        ] {
            assert_eq!(does(command), expected, "{command}");
        }
    }

    #[test]
    fn an_act_is_shown_by_its_own_part() {
        let text = |command: &str| {
            let acts = acts(command, None, None);
            acts.last().map(|act| act.text.clone())
        };
        let shown = text("npm test && git merge a && git push");
        assert_eq!(shown.as_deref(), Some("git merge a"));
        let shown = text(&format!(
            "python3 -c 'import os\nos.remove(\"{}\")'",
            "a".repeat(90)
        ));
        assert_eq!(shown.as_deref(), Some("python3 -c import os"));
        let shown = text(&format!("./gen.sh {}", "a".repeat(90))).unwrap();
        assert_eq!(shown.chars().count(), SHOWN_MAX_CHARS);
    }
}
