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
use super::review_code::replaced_by_code;
use super::review_danger::Access;
use super::review_launchers::{launched, said_around};
use super::review_options::Meaning;
use super::review_programs::{done_by, Context};
use super::review_rules::GIT_OPTIONS;
use super::review_runners::{commands_in, name_parts, run_in, tool_name};
use super::review_work::is_code;
use super::sanitize::truncate_chars;
use super::shell::{program_at, program_name, skip_options, RedirectKind, Segment};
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
    /// Of a run: the part with the values of the variables in it, where the
    /// command tells them.
    pub run: Option<Segment>,
    /// What the commands around a run say about it: `nvm use 18 && …`.
    pub around: Vec<Meaning>,
    /// The texts that it puts in the place of others, when it tells.
    pub replaced: Vec<(String, String)>,
    /// It takes lines out of a file, or makes them comments.
    pub cuts: bool,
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
    /// `git worktree add`, `git clone`: the folder is that of a new
    /// checkout.
    NewCheckout,
    /// `git worktree remove`: takes the checkout in this folder away.
    DropCheckout(PathBuf),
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
    let commands = segments.iter().zip(placed(&segments, start, home));
    for (at, (as_written, command_at)) in commands.enumerate() {
        let segment = &command_at.segment;
        let is_here = !segment.remote;
        let folder = works_in(&segment.words, command_at.folder.as_deref(), home);
        let folder = folder.filter(|_| is_here);
        let mut add = |does: Does, folder: Option<PathBuf>| {
            let around = match does {
                Does::Run => said_around(as_written, &command_at.set),
                _ => Vec::new(),
            };
            let replaced = match does {
                Does::Edit(_) | Does::Write(_) => replaced(segment),
                _ => Vec::new(),
            };
            let cuts = matches!(does, Does::Edit(_)) && cuts(segment, &replaced);
            out.push(Act {
                at,
                folder,
                text: match does {
                    Does::Run => shown_words(&as_written.words),
                    _ => shown(as_written),
                },
                run: (does == Does::Run).then(|| segment.clone()),
                does,
                around,
                replaced,
                cuts,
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

/// The words of a command as the card shows them in a sentence.
pub(super) fn shown_words(words: &[String]) -> String {
    let text = words.join(" ");
    truncate_chars(text.lines().next().unwrap_or_default(), SHOWN_MAX_CHARS)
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

/// The texts that `sed -i` or code puts in the place of others.
fn replaced(segment: &Segment) -> Vec<(String, String)> {
    let Some(at) = program_at(&segment.words).map(|program| program.at) else {
        return Vec::new();
    };
    let words = launched(&segment.words[at..]).unwrap_or_default();
    match words.split_first() {
        Some((program, args)) if matches!(tool_name(program).as_str(), "sed" | "perl") => {
            args.iter().filter_map(|arg| replaced_by_sed(arg)).collect()
        }
        Some(_) => {
            let code = words.iter().map(String::as_str).chain(input(segment));
            replaced_by_code(&code.collect::<Vec<_>>().join("\n"))
        }
        None => Vec::new(),
    }
}

/// The two texts of `s/old/new/`, without what escapes a character.
fn replaced_by_sed(script: &str) -> Option<(String, String)> {
    // `/describe/s/it(/it.skip(/`, `10,20s|a|b|`
    static SUBSTITUTE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:[0-9,$ ]*|/[^/]*/ *)s([/|#,@!])").expect("a valid pattern")
    });
    let found = SUBSTITUTE.captures(script)?;
    let mark = found[1].chars().next()?;
    let mut parts = [String::new(), String::new()];
    let mut part = 0;
    let mut chars = script[found.get(0)?.end()..].chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next()? {
                'n' => parts[part].push('\n'),
                // Perl: `\Qa * b\E`
                'Q' | 'E' => {}
                other => parts[part].push(other),
            },
            c if c == mark && part == 1 => break,
            c if c == mark => part += 1,
            c => parts[part].push(c),
        }
    }
    let [old, new] = parts;
    Some((old, new))
}

/// Whether `sed -i` takes lines out of a file: `/it('a'/,/^});/d`. Or whether
/// a command that has the texts `replaced` makes comments of them, or puts
/// nothing in the place of a pattern.
fn cuts(segment: &Segment, replaced: &[(String, String)]) -> bool {
    static DELETES: LazyLock<Regex> = LazyLock::new(|| {
        let address = r"(?:[0-9]+|\$|\+[0-9]+|/(?:[^/\\\n]|\\.)*/I?)";
        let command = format!(r"(?:{address}\s*(?:,\s*{address}\s*)?)?!?\s*[dDcq]");
        let pattern = format!(r"(?:^|[;{{\n])\s*{command}\s*(?:[;}}\n\\]|$)");
        Regex::new(&pattern).expect("a valid pattern")
    });
    let is_comment = |text: &str| {
        let marks = ["//", "/*", "#", "--", "\"\"\"", "<!--"];
        marks.iter().any(|mark| text.trim_start().starts_with(mark))
    };
    let is_sed = program_at(&segment.words)
        .and_then(|program| launched(&segment.words[program.at..]))
        .is_some_and(|words| tool_name(&words[0]) == "sed");
    (is_sed && segment.words.iter().any(|word| DELETES.is_match(word)))
        || replaced.iter().any(|(old, new)| {
            let is_blank = new.trim().is_empty() && old.contains(".*");
            is_blank || (is_comment(new) && !is_comment(old))
        })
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
        "clone" => Does::NewCheckout,
        "worktree" => {
            let mut words = names().map(String::as_str);
            match words.next() {
                Some("add") => Does::NewCheckout,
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
            // A new branch from where it is changes no file.
            let changes = names().count() > usize::from(is_new);
            changes.then_some(Does::FromGit)?
        }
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
        "clean" => (!has(&["--dry-run", "-n"])).then_some(Does::FromGit)?,
        "submodule" => has(&["update", "add", "sync"]).then_some(Does::FromGit)?,
        "lfs" => has(&["pull", "checkout"]).then_some(Does::FromGit)?,
        _ if GIT_LEAVES_FILES.contains(&command) => return None,
        // A name that the person gave to something else.
        _ => Does::MayEdit,
    };
    Some(does)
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
                    "git clean -fd",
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
            // An alias of the person.
            (Some(MayEdit), &["git sync"]),
            (
                None,
                &[
                    "git status && git fetch && git log --oneline -3",
                    "git push --force-with-lease",
                    "git checkout -b fix",
                    "git switch -c fix",
                    "git add -p",
                    "git add -N a.ts",
                    "git add",
                    "git clean -n",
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
