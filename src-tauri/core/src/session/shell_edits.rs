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
use super::review_code::{replaced_by_code, Replaced};
use super::review_danger::Access;
use super::review_launchers::{launch, launched, said_around};
use super::review_lists::said_by_list;
use super::review_options::Meaning;
use super::review_programs::{changes, done_by, is_agent, is_known_program, Context};
use super::review_rules::GIT_OPTIONS;
use super::review_runners::{
    commands_in, is_interpreter, known_tool, name_parts, run_in, tool_name,
};
use super::review_sed::replaced_by_sed;
use super::review_work::is_code;
use super::sanitize::truncate_chars;
use super::shell::{program_at, program_name, skip_options, RedirectKind, Segment};
use super::skipped_tests::EditedLines;
use regex::Regex;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// A command is shown with this many characters.
const SHOWN_MAX_CHARS: usize = 60;

/// The options of `git checkout`, `git worktree add`, `git clone` and others
/// that take a value.
const WITH_VALUE: &[&str] = &[
    "-b",
    "-B",
    "-c",
    "-C",
    "--create",
    "--force-create",
    "--orphan",
    "--reason",
    "--branch",
    "--depth",
    "-o",
    "--origin",
    "--reference",
    "--config",
    "--onto",
];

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
    /// Of a run: the part with the values of the variables in it, where the
    /// command tells them.
    pub run: Option<Segment>,
    /// What the commands around a run say about it: `nvm use 18 && …`.
    pub around: Vec<Meaning>,
    /// Of a run in a container: the files and folders of this computer that it
    /// has as they are.
    pub mounted: Option<Vec<PathBuf>>,
    /// The texts that an edit puts in the place of others, when it tells.
    pub replaced: Vec<(String, String)>,
    /// Lines of the files that it edits or writes can be gone then, or made
    /// comments, and `replaced` does not show it. Of [`Does::MayEdit`]: it is
    /// likely that these are lines of tests.
    pub cuts: bool,
    /// All that is in the files that it writes, when it tells.
    pub written: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Does {
    /// Runs tests or a check.
    Run,
    /// Changes the files at these paths; when there are none, files that the
    /// command does not name.
    Edit(Vec<PathBuf>),
    /// Makes these files, or writes them whole.
    Write(Vec<PathBuf>),
    /// Leaves nothing in these files: `: > a.ts`.
    Empty(Vec<PathBuf>),
    /// Takes these files away; when there are none, files that the command
    /// does not name. `is_deep`: folders too, with all in them.
    Remove { paths: Vec<PathBuf>, is_deep: bool },
    /// `mv`: takes these files or folders away, and puts them at `to`.
    Move { paths: Vec<PathBuf>, to: PathBuf },
    /// `cp`: puts these files at `to` too.
    Copy { paths: Vec<PathBuf>, to: PathBuf },
    /// Can change files: what it does is not in the record.
    MayEdit,
    /// `git apply fix.patch`, `patch -p1 < fix.patch`, also with `-R`: changes
    /// the files that this one names.
    Patch(PathBuf),
    /// `git checkout main`, `git reset --hard`: files become what git has.
    FromGit,
    /// `git checkout -- src/a.ts`, `git restore .`: so do these files, and
    /// all in these folders; without any, all of the checkout.
    Restore { paths: Vec<PathBuf>, from: From },
    /// `git merge`: so too, unless there was nothing new.
    Merge,
    /// `git pull`, `git rebase`: the same.
    Update,
    /// `git add`: these files, and all in these folders, are in the index as
    /// they are now.
    Stage(Vec<PathBuf>),
    /// `git reset`: what the index has is no longer known.
    Unstage,
    /// `git commit`. `all`: with every change of a file that git has.
    Commit { all: bool },
    /// `git stash`: puts away the changes of these files, and of all in these
    /// folders; without any, all changes. `None`: some, and the command does
    /// not show which.
    PutAway(Option<Vec<PathBuf>>),
    /// `git stash pop`, `git stash apply`
    BringBack,
    /// `git stash drop`
    ThrowAway,
    /// `git worktree add`, `git clone`: the folder is that of a new checkout.
    NewCheckout {
        /// A folder of the one on this computer that it is made from.
        from: Option<PathBuf>,
        /// It has the last commit of that one.
        is_last: bool,
        is_clone: bool,
    },
    /// `git switch -c fix`: the checkout is on a new branch, with the files as
    /// they are.
    NewBranch,
    /// `git worktree remove`: takes the checkout in this folder away.
    DropCheckout(PathBuf),
    /// `git branch -D`: takes these branches away, with what only they have.
    DropBranches(Vec<String>),
    /// `git push`: what is committed in the checkout is somewhere else too.
    Push,
    /// `git clean -fd`: takes away the files that git does not have.
    Clean,
}

/// What a new checkout is there for, by the words of the command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MeantFor {
    /// To work on a new branch, which it names: `git worktree add -b fix
    /// ../fix`.
    Work,
    /// To look at a version of the code, with no branch to go on with: `git
    /// worktree add --detach ../base`, `git worktree add ../base HEAD~1`.
    Look,
    /// That is not known.
    Any,
}

/// Which version of a file git puts back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum From {
    /// That of the last `git add` or commit: `git checkout -- a.ts`.
    Index,
    /// That of the last commit: `git checkout HEAD -- a.ts`.
    Head,
    /// Another one: `git checkout main -- a.ts`.
    Other,
}

/// What `command` does, in the order of its text, when it starts in the
/// folder `start`.
pub(crate) fn acts(command: &str, start: Option<&Path>, home: Option<&Path>) -> Vec<Act> {
    let segments = commands_in(command);
    let functions = functions(command);
    let mut out = Vec::new();
    // `npm test | tee log`: a file with what a run prints is no edit.
    let mut in_run = false;
    let commands = placed(&segments, start, home);
    for (at, (as_written, command_at)) in segments.iter().zip(&commands).enumerate() {
        let segment = &command_at.segment;
        let is_here = !segment.remote;
        let folder = works_in(&segment.words, command_at.folder.as_deref(), home);
        let folder = folder.filter(|_| is_here);
        let mut add = |does: Does, folder: Option<PathBuf>| {
            let is_run = does == Does::Run;
            let around = match is_run {
                true => {
                    let mut around = said_around(as_written, &command_at.set);
                    around.extend(said_by_list(&commands, at));
                    around
                }
                false => Vec::new(),
            };
            let launch = is_run.then(|| launch(&segment.words)).flatten();
            let container = launch.and_then(|launch| launch.container);
            let started_in = command_at.folder.as_deref();
            let is_edit = matches!(does, Does::Edit(_));
            let written = match does {
                Does::Edit(_) | Does::Write(_) => printed(segment),
                _ => None,
            };
            let (replaced, cuts) = match &written {
                // `cat >> a.ts <<EOF`
                Some(added) if is_edit => (vec![(String::new(), added.clone())], false),
                _ if is_edit => replaced(segment),
                _ if does == Does::MayEdit => (Vec::new(), can_edit_tests(segment)),
                // It leaves what is in a file that is there.
                _ => (
                    Vec::new(),
                    program_in(segment).is_none_or(|(name, _)| name != "touch"),
                ),
            };
            out.push(Act {
                at,
                folder,
                text: match is_run {
                    true => shown_words(&as_written.words),
                    false => shown(as_written),
                },
                run: is_run.then(|| segment.clone()),
                does,
                around,
                mounted: container.map(|container| container.has(started_in, home)),
                replaced,
                cuts,
                written: written.filter(|_| !is_edit),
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
                input: input(segment),
            };
            for does in done(segment, &functions, &cx) {
                let folder = match does {
                    Does::NewCheckout { .. } => new_checkout(segment, &cx),
                    _ => folder.clone(),
                };
                add(does, folder);
            }
        }
        in_run &= segment.op == "|";
    }
    out
}

/// A part of a command as the card shows it in a sentence, with the files
/// that its output goes to: `cat > src/a.ts`.
fn shown(segment: &Segment) -> String {
    let files = segment.redirects.iter().filter(|to| to.fd != 2);
    let files = files.filter_map(|to| match to.kind {
        RedirectKind::Write => Some(format!("> {}", to.target)),
        RedirectKind::Append => Some(format!(">> {}", to.target)),
        _ => None,
    });
    let words: Vec<String> = segment.words.iter().cloned().chain(files).collect();
    shown_words(&words)
}

/// The words of a command as the card shows them in a sentence, where they are
/// between backticks.
pub(super) fn shown_words(words: &[String]) -> String {
    let text = words.join(" ").replace('`', "'");
    let text = text.trim_end();
    let shown = truncate_chars(text.lines().next().unwrap_or_default(), SHOWN_MAX_CHARS);
    match shown.len() == text.len() {
        true => shown,
        false => format!("{}…", shown.trim_end()),
    }
}

/// A whole command, which can have several lines, in a sentence.
pub(super) fn on_one_line(command: &str) -> String {
    let words: Vec<String> = command.split_whitespace().map(str::to_string).collect();
    shown_words(&words)
}

/// What `command`, which the code of another one starts, does besides its
/// runs.
pub(super) fn does(command: &str, cx: &Context) -> Vec<Does> {
    let acts = acts(command, cx.folder, cx.home).into_iter();
    acts.map(|act| act.does)
        .filter(|does| *does != Does::Run)
        .collect()
}

/// The text on the input of a command: `<<EOF`, `<<< text`.
fn input(segment: &Segment) -> Option<&str> {
    let texts = segment.redirects.iter();
    let texts = texts.filter(|from| from.kind == RedirectKind::Text && !from.target.is_empty());
    let text = texts.map(|from| from.target.as_str()).next_back();
    segment.input.as_deref().or(text)
}

/// The name of the program that a command starts, and its arguments.
fn program_in(segment: &Segment) -> Option<(String, &[String])> {
    let at = program_at(&segment.words)?.at;
    let (program, args) = launched(&segment.words[at..])?.split_first()?;
    Some((tool_name(program), args))
}

/// What a command prints, when it shows that: `cat <<EOF`, `echo text`.
fn printed(segment: &Segment) -> Option<String> {
    let (name, args) = program_in(segment)?;
    match name.as_str() {
        "cat" if args.iter().all(|arg| arg == "-") => input(segment).map(str::to_string),
        "tee" => input(segment).map(str::to_string),
        "echo" | "printf" => {
            let text = args.iter().filter(|arg| !arg.starts_with('-'));
            let text: Vec<&str> = text.map(String::as_str).collect();
            let text = text.join(" ").replace("\\n", "\n");
            // `echo "$text"`
            (!text.contains('$')).then_some(text)
        }
        _ => None,
    }
}

/// What an edit does to the text of its files: see [`Act::replaced`] and
/// [`Act::cuts`].
fn replaced(segment: &Segment) -> (Vec<(String, String)>, bool) {
    let Some((name, args)) = program_in(segment) else {
        return (Vec::new(), true);
    };
    let Replaced { texts, is_all } = match name.as_str() {
        name if edits_in_place(name, args) && name != "ruby" => replaced_by_sed(name, args),
        name if is_interpreter(name) => {
            let code = args.iter().map(String::as_str).chain(input(segment));
            replaced_by_code(&code.collect::<Vec<_>>().join("\n"))
        }
        name => Replaced {
            texts: Vec::new(),
            // The patch, the commit or the archive tells, and is not in the
            // command. All others change the settings of a package.
            is_all: !matches!(name, "git" | "patch" | "tar" | "truncate" | "unzip"),
        },
    };
    let is_comment = |text: &str| {
        let marks = ["//", "/*", "#", "--", "\"\"\"", "<!--"];
        marks.iter().any(|mark| text.trim_start().starts_with(mark))
    };
    // It makes a comment of the text, or puts nothing in the place of a pattern.
    let is_cut = texts.iter().any(|(old, new)| {
        let is_blank = new.trim().is_empty() && old.contains(".*");
        is_blank || (is_comment(new) && !is_comment(old))
    });
    (texts, is_cut || !is_all)
}

/// Whether a program can well have changed the tests, when it is not known what
/// it does: another agent, or one that is given a file with tests: `ed -s
/// a.test.ts`, `python3 patch.py a.test.ts`.
fn can_edit_tests(segment: &Segment) -> bool {
    let Some((name, args)) = program_in(segment) else {
        return false;
    };
    if is_agent(&name) {
        return true;
    }
    // Its name says that it runs them.
    let runs = |name: &str| {
        let parts = name_parts(name);
        let words = ["test", "tests", "spec", "specs", "run", "check"];
        parts.iter().any(|part| words.contains(&part.as_str())) && !changes(name)
    };
    let mut names = args.iter().filter(|arg| !arg.starts_with('-'));
    let script = is_interpreter(&name).then(|| names.next()).flatten();
    let script = script.map_or(name.clone(), |script| tool_name(script));
    let is_known = is_known_program(&name) || known_tool(&name, args).is_some();
    !is_known && !runs(&script) && names.any(|name| EditedLines::can_hold_tests(name))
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

/// The names of the shell functions that the text defines. When a call is
/// left, what it does is read where the function is written.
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
        _ if functions.contains(&words[0]) => Vec::new(),
        "git" => git(&words[1..], cx).into_iter().collect(),
        _ => done_by(words, cx),
    };
    // What it writes: `> file`, `tee file`, `sed -i … file`.
    let files = files(segment, program);
    let written = |is_one: &dyn Fn(&str) -> bool| {
        let written = files.iter();
        let written = written.filter(|(_, access)| *access == Access::CommandWrite);
        let written = written.map(|(path, _)| path.as_str());
        written.filter(|path| is_one(path)).collect::<Vec<_>>()
    };
    // The files of `sed -i` have names, if they are not `src/*.ts`.
    if edits_in_place(&program_name(&words[0]), &words[1..]) {
        let edited = written(&|_| true);
        let kept = kept_beside(&words[1..]).map(|end| {
            let copies = edited.iter().map(|name| (name, format!("{name}{end}")));
            let copies = copies.filter_map(|(name, copy)| cx.copy_of([*name].into_iter(), &copy));
            copies.collect::<Vec<_>>()
        });
        let Some(edited) = cx.edit_of(edited.into_iter()) else {
            return does;
        };
        return kept.into_iter().flatten().chain([edited]).collect();
    }
    // `patch -p1 < fix.patch`
    let mut read = segment.redirects.iter();
    let read = read.find(|from| from.kind == RedirectKind::Read);
    if let (Some(from), [Does::Edit(_)], "patch") = (read, does.as_slice(), &*words[0]) {
        return cx.patch_of(&from.target).into_iter().collect();
    }
    if let Some((from, to)) = printed_into(segment, words) {
        return cx.copy_of([from].into_iter(), to).into_iter().collect();
    }
    // `>> file` and `tee -a file` leave what is in it.
    let is_added = words[0] == "tee" && words.iter().any(|arg| arg == "-a" || arg == "--append");
    let is_kept = |path: &str| {
        let mut appends = segment.redirects.iter();
        is_added || appends.any(|to| to.kind == RedirectKind::Append && to.target == path)
    };
    let added = cx.edit_of(written(&is_kept).into_iter());
    let whole = written(&|path| !is_kept(path)).into_iter();
    let whole = match prints_nothing(words) {
        true => cx.empty_of(whole),
        false => cx.write_of(whole),
    };
    does.into_iter().chain(whole).chain(added).collect()
}

/// What `sed -i.bak` adds to the name of a file for the copy of it that it
/// leaves.
fn kept_beside(args: &[String]) -> Option<&str> {
    args.iter()
        .filter(|arg| arg.starts_with('-'))
        .find_map(|arg| {
            let end = match arg.strip_prefix("--in-place=") {
                Some(end) => end,
                None => arg.trim_start_matches('-').split_once('i')?.1,
            };
            end.starts_with(['.', '~', '_']).then_some(end)
        })
}

/// `cat a > b`: both files.
fn printed_into<'a>(segment: &'a Segment, words: &'a [String]) -> Option<(&'a str, &'a str)> {
    let mut into = segment.redirects.iter().filter(|to| to.fd == 1);
    let (into, more) = (into.next()?, into.next());
    match words {
        [cat, from] if cat == "cat" && !from.starts_with(['-', '<']) && more.is_none() => {
            let is_copy = into.kind == RedirectKind::Write && !from.starts_with("/dev/");
            is_copy.then_some((from.as_str(), into.target.as_str()))
        }
        _ => None,
    }
}

/// `: > file`, `echo -n > file`, `cat /dev/null > file`
fn prints_nothing(words: &[String]) -> bool {
    let Some((program, args)) = words.split_first() else {
        return true;
    };
    match program.as_str() {
        ":" | "true" => true,
        "echo" | "printf" => args.iter().all(|arg| arg.is_empty() || arg == "-n"),
        "cat" => args.len() == 1 && args[0] == "/dev/null",
        _ => false,
    }
}

/// What a git command with its arguments does.
fn git(args: &[String], cx: &Context) -> Option<Does> {
    let at = skip_options(args, 0, GIT_OPTIONS);
    let command = args.get(at)?.as_str();
    let args = &args[at + 1..];
    let has = |flags: &[&str]| args.iter().any(|arg| flags.contains(&arg.as_str()));
    // `-am` has the letter `a`; `-m` with a text has none.
    let has_letter = |letter: char| {
        let mut flags = args
            .iter()
            .filter(|arg| arg.starts_with('-') && !arg.starts_with("--"));
        flags.any(|flags| {
            flags
                .split(['m', 'F', 'C', 's'])
                .next()
                .is_some_and(|f| f.contains(letter))
        })
    };
    // `-` is the branch before this one.
    let names = || {
        args.iter()
            .filter(|arg| !arg.starts_with('-') || *arg == "-")
    };
    let edit = || Does::Edit(Vec::new());
    let does = match command {
        "stash" => return stash(args, cx),
        "commit" => Does::Commit {
            all: has(&["--all"]) || has_letter('a'),
        },
        "add" | "stage" => return staged(args, cx),
        "merge" => Does::Merge,
        "pull" | "rebase" => Does::Update,
        "clone" => {
            let from = cloned(args, cx);
            Does::NewCheckout {
                is_last: from.is_some() && has_all_of_it(args),
                from,
                is_clone: true,
            }
        }
        "worktree" => {
            let mut words = names().map(String::as_str);
            match words.next() {
                Some("add") => Does::NewCheckout {
                    from: cx.folder.map(Path::to_path_buf),
                    is_last: cx.folder.is_some() && has_last_commit(args),
                    is_clone: false,
                },
                Some("remove") => Does::DropCheckout(cx.files(words)?.pop()?),
                _ => return None,
            }
        }
        "am" | "cherry-pick" | "revert" => edit(),
        "apply" if has(&["--check", "--stat", "--numstat", "--summary", "--cached"]) => {
            return None
        }
        "apply" => {
            return names()
                .next()
                .map_or(Some(edit()), |patch| cx.patch_of(patch))
        }
        "rm" | "mv" if has(&["--dry-run", "-n"]) => return None,
        "rm" if has(&["--cached"]) => Does::Unstage,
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
            let from = |commit: Option<&String>| commit.map_or(From::Index, |name| version(name));
            if let Some(dashes) = args.iter().position(|arg| arg == "--") {
                let commit = args[..dashes].iter().find(|arg| !arg.starts_with('-'));
                return restored(&args[dashes + 1..], from(commit), cx);
            }
            // `git checkout .`, `git checkout main src/a.ts`
            let is_path = |name: &&String| *name == "." || is_code(Path::new(name));
            let files: Vec<String> = names().filter(is_path).cloned().collect();
            if !files.is_empty() && names().count() <= files.len() + 1 {
                let commit = names().find(|name| !is_path(name));
                return restored(&files, from(commit), cx);
            }
            match names().count() > usize::from(is_new) {
                true => Does::FromGit,
                false if is_new => Does::NewBranch,
                false => return None,
            }
        }
        "branch" if has(&["-m", "-M", "--move"]) => Does::NewBranch,
        "branch" if has(&["-D"]) => Does::DropBranches(names().cloned().collect()),
        "restore" => {
            let is_staged = has(&["--staged", "-S"]) || has_letter('S');
            if is_staged && !has(&["--worktree", "-W"]) && !has_letter('W') {
                return Some(Does::Unstage);
            }
            let source = args.iter().enumerate().find_map(|(at, arg)| {
                let next = || args.get(at + 1).map(String::as_str);
                match arg.as_str() {
                    "-s" | "--source" => next(),
                    arg => arg.strip_prefix("--source=").or(arg.strip_prefix("-s")),
                }
            });
            let from = match source {
                Some(name) => version(name),
                None if is_staged => From::Head,
                None => From::Index,
            };
            return restored(args, from, cx);
        }
        "reset" if has(&["--hard"]) => Does::Restore {
            paths: Vec::new(),
            from: names().next().map_or(From::Head, |name| version(name)),
        },
        "reset" if has(&["--keep", "--merge"]) => Does::FromGit,
        "reset" => Does::Unstage,
        "clean" => {
            let is_dry = |arg: &String| {
                arg == "--dry-run"
                    || (!arg.starts_with("--") && arg.starts_with('-') && arg.contains('n'))
            };
            (!args.iter().any(is_dry)).then_some(Does::Clean)?
        }
        "push" => (!has(&["--dry-run", "-n", "--delete", "-d"])).then_some(Does::Push)?,
        "submodule" => has(&["update", "add", "sync"]).then_some(Does::FromGit)?,
        "lfs" => has(&["pull", "checkout"]).then_some(Does::FromGit)?,
        _ if GIT_LEAVES_FILES.contains(&command) => return None,
        // A name that the person gave to something else.
        _ => Does::MayEdit,
    };
    Some(does)
}

/// The branch that a git command makes: `git switch -c fix`, `git worktree add
/// ../app-fix`. `None`: it makes none, or that is not known.
pub(super) fn new_branch(words: &[String]) -> Option<&str> {
    let (command, args) = of_git(words)?;
    let named = named_branch(args);
    let mut names = args.iter().filter(|arg| !arg.starts_with('-'));
    let name = match command.as_str() {
        "checkout" | "switch" => named?,
        "branch" => names.next_back()?,
        // Without a name, it is that of the folder.
        "worktree" if named.is_some() => named?,
        "worktree" if names.next()? == "add" && !is_detached(args) => {
            let folder = names.next()?.trim_end_matches('/');
            return match names.next() {
                None => folder.rsplit('/').next(),
                Some(name) => Some(name.as_str()).filter(|name| !is_commit(name)),
            };
        }
        _ => return None,
    };
    Some(name)
}

/// `git checkout HEAD~1`: whether the checkout is only at that commit then, and
/// on no branch.
pub(super) fn looks_at_a_commit(words: &[String]) -> bool {
    let Some((command, args)) = of_git(words) else {
        return false;
    };
    let mut names = args.iter().filter(|arg| !arg.starts_with('-'));
    matches!(command.as_str(), "checkout" | "switch")
        && named_branch(args).is_none()
        && names
            .next()
            .is_some_and(|name| is_detached(args) || is_commit(name))
}

/// The branch that a checkout is on after the git command `words`, if that says
/// it: `git switch main`.
pub(super) fn branch_after(words: &[String]) -> Option<&str> {
    let (command, args) = of_git(words)?;
    let is_switch = matches!(command.as_str(), "checkout" | "switch") && !is_detached(args);
    let name = names_of(args).into_iter().next();
    new_branch(words).or(name.filter(|name| is_switch && !is_commit(name)))
}

/// What a git command can bring a checkout from another one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct NewVersion<'a> {
    /// The branch, if the command says one.
    pub branch: Option<&'a str>,
    /// As the repository has it that this one is a clone of: `origin/main`.
    pub is_remote: bool,
    /// The checkout is on that branch then.
    pub is_on_it: bool,
}

/// What the git command `words` can bring a checkout that was committed
/// somewhere else since: `git pull`, `git reset --hard origin/main`, `git
/// worktree add --detach /tmp/base main`. Not `git checkout HEAD~1`, which is
/// older.
pub(super) fn new_version(words: &[String]) -> Option<NewVersion<'_>> {
    let (command, args) = match of_git(words)? {
        // `gh repo clone me/app`
        (repo, args) if repo == "repo" => args.split_first()?,
        git => git,
    };
    let command = command.as_str();
    let names = names_of(args);
    let name = |at: usize| names.get(at).copied();
    let name = match command {
        "pull" => name(1),
        "checkout" | "switch" | "rebase" | "reset" => Some(name(0)?),
        "worktree" => Some(name(2)?),
        "clone" => branch_to_clone(args),
        _ => return None,
    };
    let is_older = |name: &str| {
        let is_head = name.ends_with("HEAD") && name != "FETCH_HEAD";
        is_head || name.contains(['~', '^']) || is_tag(name)
    };
    if name.is_some_and(is_older) {
        return None;
    }
    let remote = name.and_then(|name| name.split_once('/'));
    let remote = remote.filter(|(remote, _)| matches!(*remote, "origin" | "upstream"));
    let own = name.filter(|name| *name != "FETCH_HEAD" && !is_commit(name));
    let is_new = named_branch(args).is_some();
    Some(NewVersion {
        branch: remote.map(|(_, name)| name).or(own),
        is_remote: remote.is_some() || command == "pull" || name == Some("FETCH_HEAD"),
        is_on_it: matches!(command, "checkout" | "switch" | "worktree")
            && own.is_some()
            && !(is_new || is_detached(args)),
    })
}

/// `git pull`, of the branch that the checkout is on.
pub(super) fn is_pull(words: &[String]) -> bool {
    let is_one = |arg: &String| arg.starts_with('-') || arg == "origin";
    of_git(words).is_some_and(|(command, args)| command == "pull" && args.iter().all(is_one))
}

/// The command that the words of a git command name, and its arguments.
fn of_git(words: &[String]) -> Option<(&String, &[String])> {
    let at = program_at(words)?.at + 1;
    let at = skip_options(words, at, GIT_OPTIONS);
    words.get(at..)?.split_first()
}

/// What a git command names, without the values of its options.
fn names_of(args: &[String]) -> Vec<&str> {
    let mut names = Vec::new();
    let mut at = skip_options(args, 0, WITH_VALUE);
    while let Some(name) = args.get(at) {
        names.push(name.as_str());
        at = skip_options(args, at + 1, WITH_VALUE);
    }
    names
}

/// The new branch that an option of a git command names: `-b fix`.
fn named_branch(args: &[String]) -> Option<&String> {
    let is_new = |arg: &String| {
        let options = ["-b", "-B", "-c", "-C", "--create", "--force-create"];
        options.contains(&arg.as_str())
    };
    args.iter().position(is_new).and_then(|at| args.get(at + 1))
}

fn is_detached(args: &[String]) -> bool {
    args.iter().any(|arg| arg == "--detach" || arg == "-d")
}

/// Whether `name` stands for a commit, and is no branch of this repository, or
/// not one that it says: `HEAD~1`, `origin/main`, `1a2b3c4`, `v1.2.0`, `$BASE`,
/// `-`.
fn is_commit(name: &str) -> bool {
    let is_hash = name.len() >= 7 && name.chars().all(|c| c.is_ascii_hexdigit());
    let around = name.split('/').next().unwrap_or_default();
    is_hash
        || name == "-"
        || is_tag(name)
        || name.contains(['~', '^', '@', '$', '`'])
        || name.starts_with("HEAD")
        || (matches!(around, "origin" | "upstream" | "refs") && around != name)
}

/// `v1.2.0`
fn is_tag(name: &str) -> bool {
    let number = name.strip_prefix('v').unwrap_or(name);
    number.contains('.') && number.chars().all(|c| c.is_ascii_digit() || c == '.')
}

/// The commit or branch that `git worktree add` with its arguments names for
/// the new checkout.
fn named_version(args: &[String]) -> Option<&str> {
    // `add`, and the folder.
    names_of(args).get(2).copied()
}

/// Whether what `git worktree add` with its arguments makes has the last
/// commit of the checkout that it is run in.
fn has_last_commit(args: &[String]) -> bool {
    let is_head = named_version(args).is_none_or(|name| version(name) == From::Head);
    is_head && !args.iter().any(|arg| arg == "--orphan")
}

/// The checkout on this computer that `git clone` with its arguments gets:
/// `git clone . /tmp/try`.
fn cloned(args: &[String], cx: &Context) -> Option<PathBuf> {
    let source = names_of(args).into_iter().next()?;
    let is_path = source.starts_with(['.', '/', '~']) && !source.ends_with(".git");
    let files = is_path.then(|| cx.files([source].into_iter()))??;
    files.into_iter().next()
}

/// Whether what `git clone` with its arguments makes has the last commit of
/// the checkout that it gets.
fn has_all_of_it(args: &[String]) -> bool {
    let is_none = |arg: &String| arg.starts_with("--revision") || arg == "--no-checkout";
    branch_to_clone(args).is_none() && !args.iter().any(is_none)
}

/// The branch that `git clone` with its arguments gets, or the tag.
fn branch_to_clone(args: &[String]) -> Option<&str> {
    args.iter().enumerate().find_map(|(at, arg)| {
        let next = || args.get(at + 1).map(String::as_str);
        match arg.as_str() {
            "-b" | "--branch" => next(),
            arg => arg.strip_prefix("--branch="),
        }
    })
}

/// The name of the repository that `git clone` gets, as its address has it.
pub(super) fn cloned_name(words: &[String]) -> Option<&str> {
    let command = words.iter().position(|word| word == "clone")?;
    let source = names_of(words.get(command + 1..)?).into_iter().next()?;
    let name = source.trim_end_matches('/').rsplit(['/', ':']).next()?;
    Some(name.trim_end_matches(".git"))
}

/// What the checkout that `words` makes is there for, or the one in which they
/// make a branch.
pub(super) fn meant_for(words: &[String]) -> MeantFor {
    let Some((command, args)) = of_git(words) else {
        return MeantFor::Any;
    };
    if named_branch(args).is_some() && command != "clone" {
        return MeantFor::Work;
    }
    let is_to_look = || is_detached(args) || named_version(args).is_some_and(is_commit);
    match command.as_str() {
        "worktree" if is_to_look() => MeantFor::Look,
        _ => MeantFor::Any,
    }
}

/// Which version the commit `name` stands for.
fn version(name: &str) -> From {
    match name {
        "HEAD" | "@" => From::Head,
        _ => From::Other,
    }
}

/// What `git add` with its arguments does.
fn staged(args: &[String], cx: &Context) -> Option<Does> {
    // Only some of the changes in a file, or none.
    let is_part = |arg: &String| {
        let words = [
            "--patch",
            "--interactive",
            "--edit",
            "--intent-to-add",
            "--dry-run",
        ];
        let is_cluster = arg.starts_with('-') && !arg.starts_with("--");
        words.contains(&arg.as_str()) || (is_cluster && arg.contains(['p', 'i', 'e', 'N', 'n']))
    };
    if args.iter().any(is_part) {
        return None;
    }
    let names: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|arg| !arg.starts_with('-'))
        .collect();
    if names.is_empty() {
        let is_all = |arg: &String| matches!(arg.as_str(), "-A" | "--all" | "-u" | "--update");
        return args.iter().any(is_all).then(|| Does::Stage(Vec::new()));
    }
    // Of those that it does not know, nothing is.
    let is_known = |path: &&str| !path.contains(['*', '?', '[', ':']);
    let paths = cx.files(names.into_iter().filter(is_known))?;
    (!paths.is_empty()).then_some(Does::Stage(paths))
}

/// The paths in `args`, which has these options with a value. `None`: there
/// are none, or the command does not show which files they stand for.
fn paths_in(args: &[String], options: &[&str], cx: &Context) -> Option<Vec<PathBuf>> {
    let mut paths = Vec::new();
    let mut at = skip_options(args, 0, options);
    while let Some(path) = args.get(at) {
        paths.push(path.as_str());
        at = skip_options(args, at + 1, options);
    }
    // `git checkout -- 'src/*.ts'`
    let is_known = |path: &&str| !path.contains(['*', '?', '[', ':']);
    let is_known = !paths.is_empty() && paths.iter().all(is_known);
    let files = is_known.then(|| cx.files(paths.into_iter())).flatten();
    files.filter(|files| !files.is_empty())
}

/// What git does that puts the files at the paths in `args` back.
fn restored(args: &[String], from: From, cx: &Context) -> Option<Does> {
    let paths = paths_in(args, &["-s", "--source"], cx);
    Some(paths.map_or(Does::FromGit, |paths| Does::Restore { paths, from }))
}

/// What `git stash` with its arguments does.
fn stash(args: &[String], cx: &Context) -> Option<Does> {
    let options = ["-m", "--message"];
    let at = skip_options(args, 0, &options);
    match args.get(at).map(String::as_str) {
        None | Some("push" | "save") => {
            let is_part = args.iter().any(|arg| {
                let part = ["-k", "--keep-index", "-p", "--patch", "-S", "--staged"];
                part.contains(&arg.as_str()) || arg.starts_with("--pathspec")
            });
            let is_push = args.get(at).is_some_and(|word| word == "push");
            let names_files = is_push && skip_options(args, at + 1, &options) < args.len();
            Some(Does::PutAway(match (is_part, names_files) {
                (true, _) => None,
                (false, true) => paths_in(&args[at + 1..], &options, cx),
                (false, false) => Some(Vec::new()),
            }))
        }
        Some("pop" | "apply") => {
            let mut names = args[at + 1..].iter().filter(|arg| !arg.starts_with('-'));
            let is_last = names.all(|name| name == "0" || name == "stash@{0}");
            Some(if is_last {
                Does::BringBack
            } else {
                Does::FromGit
            })
        }
        Some("branch") => Some(Does::BringBack),
        Some("drop" | "clear") => Some(Does::ThrowAway),
        _ => None,
    }
}

/// git's commands that change no file of the checkout.
const GIT_LEAVES_FILES: &[&str] = &[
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
    let names = names_of(&words[command + 1..]);
    let path = match words[command].as_str() {
        "clone" => names.get(1).copied().or_else(|| cloned_name(words))?,
        _ => names.first()?,
    };
    cx.files([path].into_iter())?.into_iter().next()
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
        let restore = |path: &str, from: From| Restore {
            paths: vec![PathBuf::from(path)],
            from,
        };
        let stage = |paths: &[&str]| Stage(paths.iter().map(PathBuf::from).collect());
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
                    "git checkout -- 'src/*.ts'",
                    "git switch main",
                    "git restore \"$file\"",
                    "git reset --keep HEAD~1",
                    "git submodule update --init",
                    // Not the last one.
                    "git stash apply stash@{1}",
                    "gh pr checkout 12",
                    "gh pr merge 12 --squash --delete-branch",
                ],
            ),
            (
                Some(restore("/work/app/src/a.ts", From::Index)),
                &[
                    "git checkout -- src/a.ts",
                    "git checkout src/a.ts",
                    "git restore src/a.ts",
                    "cd src && git checkout -- a.ts",
                ],
            ),
            (
                Some(restore("/work/app/src/a.ts", From::Head)),
                &[
                    "git checkout HEAD -- src/a.ts",
                    "git checkout HEAD src/a.ts",
                    "git restore --source=HEAD src/a.ts",
                    "git restore -SW src/a.ts",
                    "git restore --staged --worktree src/a.ts",
                ],
            ),
            (
                Some(restore("/work/app/src/a.ts", From::Other)),
                &[
                    "git checkout main -- src/a.ts",
                    "git checkout HEAD~1 src/a.ts",
                    "git restore --source=main src/a.ts",
                    "git restore -s main --staged --worktree src/a.ts",
                ],
            ),
            (
                Some(restore("/work/app", From::Index)),
                &["git restore .", "git checkout -- .", "git checkout ."],
            ),
            (
                Some(Edit(Vec::new())),
                &[
                    "git cherry-pick abc123",
                    "git revert HEAD",
                    "git diff main | git apply",
                    "git apply \"$patch\"",
                ],
            ),
            (
                Some(Patch(PathBuf::from("/work/app/a.patch"))),
                &[
                    "git apply a.patch",
                    "git apply -R a.patch",
                    "patch -p1 < a.patch",
                ],
            ),
            (
                Some(Restore {
                    paths: Vec::new(),
                    from: From::Head,
                }),
                &[
                    "git reset --hard",
                    "git reset --hard HEAD",
                    "git reset -q --hard HEAD",
                ],
            ),
            (
                Some(Restore {
                    paths: Vec::new(),
                    from: From::Other,
                }),
                &["git reset --hard HEAD~1", "git reset --hard origin/main"],
            ),
            (
                Some(Commit { all: false }),
                &[
                    "git commit -m 'git merge x'",
                    "git commit -qm all",
                    "git commit --amend --no-edit",
                ],
            ),
            (
                Some(Commit { all: true }),
                &["git commit -am x", "git commit -a", "git commit --all -m x"],
            ),
            (
                Some(stage(&[])),
                &["git add -A", "git add --all", "git add -u"],
            ),
            (Some(stage(&["/work/app"])), &["git add .", "git add -A ."]),
            (
                Some(stage(&["/work/app/a.ts", "/work/app/src"])),
                &[
                    "git add a.ts src",
                    "git add -f a.ts src/",
                    "git add a.ts src '*.md'",
                ],
            ),
            (
                Some(Unstage),
                &[
                    "git reset",
                    "git reset HEAD~1",
                    "git restore --staged src/a.ts",
                    "git rm --cached .env",
                ],
            ),
            (
                Some(PutAway(Some(Vec::new()))),
                &[
                    "git stash",
                    "git stash -u",
                    "git stash push -m 'a b'",
                    "git stash save a",
                ],
            ),
            (
                Some(PutAway(Some(vec!["/work/app/src/a.ts".into()]))),
                &["git stash push -m a -- src/a.ts", "git stash push src/a.ts"],
            ),
            (
                Some(PutAway(None)),
                &[
                    "git stash -k",
                    "git stash push --keep-index src/a.ts",
                    "git stash push -- 'src/*.ts'",
                ],
            ),
            (
                Some(BringBack),
                &["git stash pop", "git stash apply --index stash@{0}"],
            ),
            (Some(ThrowAway), &["git stash drop"]),
            (
                Some(DropCheckout(PathBuf::from("/work/base"))),
                &["git worktree remove --force ../base"],
            ),
            (
                Some(NewBranch),
                &[
                    "git checkout -b fix",
                    "git switch -c fix",
                    "git branch -m fix",
                ],
            ),
            (Some(FromGit), &["git checkout -b fix origin/main"]),
            (
                Some(Push),
                &["git push", "git push --force-with-lease -u origin fix"],
            ),
            (Some(Clean), &["git clean -fd", "git clean -fdx src"]),
            // An alias of the person.
            (Some(MayEdit), &["git sync"]),
            (
                None,
                &[
                    "git status && git fetch && git log --oneline -3",
                    "git push --dry-run",
                    "git push origin --delete fix",
                    "git branch fix",
                    "git add -p",
                    "git add -N a.ts",
                    "git add",
                    "git clean -n",
                    "git clean -fdn",
                    "git stash list",
                    "git stash show -p",
                    "git apply --check fix.patch",
                    "git worktree prune",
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
        // Of the last commit in that folder, or of another version.
        let worktree = |from: &str, is_last: bool| NewCheckout {
            from: Some(PathBuf::from(from)),
            is_last,
            is_clone: false,
        };
        let clone = |from: Option<&str>, is_last: bool| NewCheckout {
            from: from.map(PathBuf::from),
            is_last,
            is_clone: true,
        };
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
                worktree("/work/app", false),
                Some("/work/base"),
            ),
            (
                "git worktree add -b fix ../fix origin/main",
                worktree("/work/app", false),
                Some("/work/fix"),
            ),
            (
                "git worktree add -b fix ../fix",
                worktree("/work/app", true),
                Some("/work/fix"),
            ),
            (
                "git -C ../lib worktree add --detach /work/base HEAD",
                worktree("/work/lib", true),
                Some("/work/base"),
            ),
            (
                "git clone --depth 1 https://git.test/me/lib.git",
                clone(None, false),
                Some("/work/app/lib"),
            ),
            (
                "git clone me:lib /tmp/lib",
                clone(None, false),
                Some("/tmp/lib"),
            ),
            (
                "git clone -q . /tmp/lib",
                clone(Some("/work/app"), true),
                Some("/tmp/lib"),
            ),
            (
                "git clone -b fix . /tmp/lib",
                clone(Some("/work/app"), false),
                Some("/tmp/lib"),
            ),
            (
                "gh repo clone me/lib",
                clone(None, false),
                Some("/work/app/lib"),
            ),
        ] {
            // `/tmp` is a link on macOS.
            let folder = folder.map(|folder| absolute_path(folder, None, None));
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
                vec![Write(file()), Edit(file())],
            ),
            // `sed -i.bak` keeps a copy.
            (
                "sed -i.bak 's/a/b/' src/a.ts",
                vec![
                    Copy {
                        paths: file(),
                        to: PathBuf::from("/work/app/src/a.ts.bak"),
                    },
                    Edit(file()),
                ],
            ),
            // Code is read where it is, not in the text of another command.
            (
                "python3 - <<'EOF'\nprint(1)\nEOF\nnode -e \"fs.unlinkSync('src/a.ts')\"",
                vec![Remove {
                    paths: file(),
                    is_deep: false,
                }],
            ),
            (
                "git stash -q && npm test; git stash pop",
                vec![PutAway(Some(Vec::new())), Run, BringBack],
            ),
            // A linter that is told to fix what it finds.
            ("npx eslint . --fix && npm test", vec![MayEdit, Run, Run]),
            ("npm run lint:fix", vec![MayEdit, Run]),
            // What a run prints is no part of the work, wherever it goes.
            ("npm test | tee src/a.ts; tail -3 src/a.ts", vec![Run]),
            ("npm test > src/a.ts 2>&1", vec![Run]),
            // What a function does, it does where it is called.
            ("t() { npm test; }; t; git pull; t", vec![Run, Update, Run]),
        ] {
            assert_eq!(does(command), expected, "{command}");
        }
    }

    #[test]
    fn what_a_command_replaces() {
        let replaced = |command: &str| {
            let acts = acts(command, None, None).into_iter();
            acts.flat_map(|act| act.replaced).collect::<Vec<_>>()
        };
        let pair = |old: &str, new: &str| vec![(old.to_string(), new.to_string())];
        for (command, expected) in [
            ("sed -i 's/it(/it.skip(/' a.test.ts", pair("it(", "it.skip(")),
            ("sed -i '' -e 's|a\\.b|c/d|g' a.ts", pair("a.b", "c/d")),
            ("sed -i '/login/s/it(/it.skip(/' a.test.ts", pair("it(", "it.skip(")),
            ("perl -pi -e 's/a/b/' a.ts", pair("a", "b")),
            ("sed -i '3d' a.ts", Vec::new()),
            (
                "python3 - <<'EOF'\ns = open('a.py').read()\nopen('a.py', 'w').write(s.replace('a', 'b'))\nEOF",
                pair("a", "b"),
            ),
        ] {
            assert_eq!(replaced(command), expected, "{command}");
        }
    }

    #[test]
    fn the_branch_that_a_command_makes() {
        for (command, expected) in [
            ("git checkout -b fix", Some("fix")),
            (
                "git -C ../app switch -c feat/fix origin/main",
                Some("feat/fix"),
            ),
            ("git branch -m old fix", Some("fix")),
            ("git worktree add -b fix ../app-fix main", Some("fix")),
            ("git worktree add ../app-fix -b fix", Some("fix")),
            ("git worktree add ../app-fix", Some("app-fix")),
            ("git worktree add ../app-fix fix", Some("fix")),
            // It has the version of another one.
            ("git worktree add ../base HEAD", None),
            ("git worktree add ../base HEAD~2", None),
            ("git worktree add ../base origin/main", None),
            ("git worktree add ../base 1a2b3c4d", None),
            ("git worktree add --detach ../base", None),
            ("git worktree remove ../base", None),
            ("git checkout fix", None),
            ("git merge fix", None),
        ] {
            let words: Vec<String> = command.split(' ').map(str::to_string).collect();
            assert_eq!(new_branch(&words), expected, "{command}");
        }
    }

    #[test]
    fn what_a_checkout_is_meant_for() {
        use MeantFor::*;
        for (command, expected) in [
            ("git worktree add -b fix ../fix", Work),
            ("git worktree add /tmp/fix -b fix origin/main", Work),
            ("git switch -c fix", Work),
            ("git checkout -b fix main", Work),
            ("git worktree add --detach ../base", Look),
            ("git worktree add --detach ../base HEAD", Look),
            ("git worktree add ../base HEAD~1", Look),
            ("git worktree add ../base main", Any),
            ("git worktree add -f ../base origin/develop", Look),
            ("git worktree add ../base v1.2.0", Look),
            ("git worktree add ../fix", Any),
            ("git worktree add ../fix feat/login", Any),
            ("git worktree add ../fix origin-fix", Any),
            ("git clone me:lib /tmp/lib", Any),
            ("git clone -b fix me:lib /tmp/lib", Any),
            ("gh repo clone me/lib", Any),
        ] {
            let words: Vec<String> = command.split(' ').map(str::to_string).collect();
            assert_eq!(meant_for(&words), expected, "{command}");
        }
    }

    #[test]
    fn what_a_checkout_can_have_then() {
        let words =
            |command: &str| -> Vec<String> { command.split(' ').map(str::to_string).collect() };
        for (command, expected) in [
            // The branch, whether it is that of the server, and whether the
            // checkout is on it.
            ("git pull", Some((None, true, false))),
            ("git pull origin fix", Some((Some("fix"), true, false))),
            (
                "git reset --hard origin/main",
                Some((Some("main"), true, false)),
            ),
            (
                "git -C ../x checkout main",
                Some((Some("main"), false, true)),
            ),
            ("git switch --detach fix", Some((Some("fix"), false, false))),
            ("git checkout FETCH_HEAD", Some((None, true, false))),
            ("git checkout 1a2b3c4d", Some((None, false, false))),
            ("git rebase main", Some((Some("main"), false, false))),
            (
                "git worktree add ../x fix",
                Some((Some("fix"), false, true)),
            ),
            (
                "git worktree add -b fix ../x origin/main",
                Some((Some("main"), true, false)),
            ),
            (
                "git worktree add --detach ../x main",
                Some((Some("main"), false, false)),
            ),
            ("git clone me:app /tmp/x", Some((None, false, false))),
            (
                "git clone -b fix me:app /tmp/x",
                Some((Some("fix"), false, false)),
            ),
            ("gh repo clone me/app", Some((None, false, false))),
            // It has the last commit, or an older one.
            ("git worktree add ../x", None),
            ("git worktree add ../x HEAD", None),
            ("git reset --hard", None),
            ("git reset --hard HEAD~1", None),
            ("git checkout v1.2.0", None),
            ("git merge fix", None),
            ("git status", None),
        ] {
            let words = words(command);
            let version = new_version(&words);
            let version = version.map(|new| (new.branch, new.is_remote, new.is_on_it));
            assert_eq!(version, expected, "{command}");
        }
        for (command, expected) in [
            ("git checkout fix", Some("fix")),
            ("git checkout -b fix main", Some("fix")),
            ("git switch -c fix", Some("fix")),
            ("git worktree add ../x", Some("x")),
            ("git status", None),
        ] {
            assert_eq!(branch_after(&words(command)), expected, "{command}");
        }
        for (command, expected) in [
            ("git clone --depth 1 . /tmp/x", Some(".")),
            ("git clone -b fix --depth 1 me:app /tmp/x", Some("app")),
            ("gh repo clone me/app /tmp/x", Some("app")),
            ("git status", None),
        ] {
            assert_eq!(cloned_name(&words(command)), expected, "{command}");
        }
        for (command, expected) in [
            ("git pull", true),
            ("git pull --ff-only origin", true),
            ("git pull origin fix", false),
            ("git fetch", false),
        ] {
            assert_eq!(is_pull(&words(command)), expected, "{command}");
        }
        for (command, expected) in [
            ("git checkout HEAD~1", true),
            ("git checkout 1a2b3c4d", true),
            ("git switch --detach v1.2.0", true),
            ("git checkout main", false),
            ("git checkout -b fix HEAD~1", false),
            ("git status", false),
        ] {
            assert_eq!(looks_at_a_commit(&words(command)), expected, "{command}");
        }
    }

    /// Whether lines can be gone that the command does not show.
    #[test]
    fn commands_that_can_take_tests_away() {
        let cuts = |command: &str| {
            let acts = acts(command, Some(Path::new("/app")), None);
            acts.iter().any(|act| act.does != Does::Run && act.cuts)
        };
        for command in [
            "sed -i 10,20d a.test.ts",
            "sed -i \"/it('a'/,/^});/d\" a.test.ts",
            "sed -i 's/^it(/\\/\\/ it(/' a.test.ts",
            "perl -0pi -e 's/it\\(.*//s' a.test.ts",
            "truncate -s 40 a.test.ts",
            "git apply fix.patch",
            "git cherry-pick a1b2c3",
            "unzip -o a.zip",
            "tar -xf a.tar",
            "cat > a.test.ts <<'EOF'\nit('a', go);\nEOF",
            // Other agents and editors.
            "claude -p 'mend the test'",
            "codex exec 'mend the test'",
            "ed -s a.test.ts < edits",
            "ex -sc '3d|x' a.test.ts",
            "dd if=b.ts of=a.test.ts",
            "python3 patch.py a.test.ts",
        ] {
            assert!(cuts(command), "{command}");
        }
        for command in [
            "sed -i 's/toBe(3)/toBe(4)/' a.test.ts",
            "cat >> a.test.ts <<'EOF'\nit('a', go);\nEOF",
            "touch a.test.ts",
            "npm install left-pad",
            "./gen.sh",
            "python3 scripts/seed.py",
            "npx prettier --write a.test.ts",
            "npx eslint --fix a.test.ts",
            "black tests/test_a.py",
            "./run-tests.sh a.test.ts",
        ] {
            assert!(!cuts(command), "{command}");
        }
    }

    #[test]
    fn what_a_command_writes() {
        let written = |command: &str| {
            let acts = acts(command, Some(Path::new("/app")), None).into_iter();
            acts.map(|act| act.written).collect::<Vec<_>>()
        };
        let text = |text: &str| vec![Some(text.to_string())];
        for (command, expected) in [
            (
                "cat > a.ts <<'EOF'\nlet a;\nlet b;\nEOF",
                text("let a;\nlet b;\n"),
            ),
            (
                "tee a.ts <<'EOF' > /dev/null\nlet a;\nEOF",
                text("let a;\n"),
            ),
            ("echo 'let a;' > a.ts", text("let a;")),
            // Another command knows it, or it is not all that is in the file.
            ("echo \"$text\" > a.ts", vec![None]),
            ("curl -s https://a.example/a.ts > a.ts", vec![None]),
            ("cat >> a.ts <<'EOF'\nlet a;\nEOF", vec![None]),
        ] {
            assert_eq!(written(command), expected, "{command}");
        }
    }

    #[test]
    fn an_act_is_shown_by_its_own_part() {
        let text = |command: &str| {
            let acts = acts(command, None, None);
            acts.last().map(|act| act.text.clone())
        };
        let shown = text("npm test && git merge a && git status");
        assert_eq!(shown.as_deref(), Some("git merge a"));
        let shown = text(&format!(
            "python3 -c 'import os\nos.remove(\"{}\")'",
            "a".repeat(90)
        ));
        assert_eq!(shown.as_deref(), Some("python3 -c import os…"));
        let shown = text(&format!("./gen.sh {}", "a".repeat(90))).unwrap();
        assert_eq!(shown.chars().count(), SHOWN_MAX_CHARS + 1);
        assert!(shown.ends_with("a…"), "{shown}");
    }
}
