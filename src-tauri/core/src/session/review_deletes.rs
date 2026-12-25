//! What `rm -rf` takes away: what a tool makes again, what the session made
//! itself, or files of the person.
//!
//! Whose a folder outside the project is, the session shows. The first of
//! its commands that names the folder decides: `mkdir` makes it, `cd` and
//! `ls` show that it was there.

use super::activity::{ActivityDetail, ActivityStatus, FileOp};
use super::command_files::{placed, works_in, Placed};
use super::review::absolute_path;
use super::review_programs::is_known_program;
use super::review_rules::GIT_OPTIONS;
use super::review_runners::{commands_in, is_interpreter, tool_name};
use super::review_subagents::Record;
use super::shell::{is_assignment, program_at, skip_options, RedirectKind, SHELL_PROGRAMS};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// What `rm` with `args` deletes. `None`: it is not one that deletes folders
/// without asking.
pub(super) fn deleted_by(args: &[String]) -> Option<Vec<&str>> {
    let has = |letters: [char; 2], word: &str| {
        args.iter().any(|arg| {
            let is_short = arg.starts_with('-') && !arg.starts_with("--");
            arg == word || (is_short && arg.contains(letters))
        })
    };
    let is_forced = has(['r', 'R'], "--recursive") && has(['f', 'f'], "--force");
    let names = args.iter().filter(|arg| !arg.starts_with('-'));
    is_forced.then(|| names.map(|name| folder_of(name)).collect())
}

/// The folder at `dist/`, or of which `dist/*` is all.
pub(super) fn folder_of(name: &str) -> &str {
    let folder = name.strip_suffix("/*").unwrap_or(name);
    match folder.trim_end_matches('/') {
        "" => "/",
        "*" => ".",
        name => name,
    }
}

/// Whether nobody misses what is at `path`: it is temporary, or a tool makes
/// it again.
pub(super) fn is_made_again(path: &Path) -> bool {
    is_temporary(path) || is_rebuilt(path)
}

pub(super) fn is_temporary(path: &Path) -> bool {
    const FOLDERS: &[&str] = &[
        "/tmp",
        "/private/tmp",
        "/var/tmp",
        "/private/var/tmp",
        "/var/folders",
        "/private/var/folders",
    ];
    let mut folders = FOLDERS.iter().map(Path::new);
    folders.any(|folder| path != folder && path.starts_with(folder))
}

/// Whether a build, an install or a test run makes the folder at `path`
/// again.
fn is_rebuilt(path: &Path) -> bool {
    const NAMES: &[&str] = &[
        ".angular",
        ".build",
        ".cache",
        ".dart_tool",
        ".expo",
        ".gradle",
        ".mypy_cache",
        ".next",
        ".nox",
        ".nuxt",
        ".nyc_output",
        ".parcel-cache",
        ".pytest_cache",
        ".ruff_cache",
        ".svelte-kit",
        ".terraform",
        ".tox",
        ".turbo",
        ".venv",
        ".vite",
        "__pycache__",
        "build",
        "coverage",
        "dist",
        "htmlcov",
        "node_modules",
        "out",
        "playwright-report",
        "storybook-static",
        "target",
        "test-results",
        "tmp",
        "venv",
    ];
    // With copies of what can be fetched or made again.
    const CACHES: &[&str] = &[
        ".cache",
        ".npm",
        ".pnpm-store",
        "Caches",
        "DerivedData",
        "cargo-target",
        "node_modules",
    ];
    let names: Vec<&str> = path.iter().filter_map(|name| name.to_str()).collect();
    let Some((last, above)) = names.split_last() else {
        return false;
    };
    let has = |known: &[&str]| above.iter().any(|name| known.contains(name));
    // An old version of a tool: `~/.nvm/versions/node/v18.1.0`.
    let is_version = has(&["versions", "toolchains"])
        && above.iter().any(|name| name.starts_with('.'))
        && last.contains(|c: char| c.is_ascii_digit());
    NAMES.contains(last) || CACHES.contains(last) || has(CACHES) || is_version
}

/// What a command does with a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Use {
    /// It makes it, and fails when it is there.
    Creates,
    /// It makes it, or writes to one that is there.
    Writes,
    Reads,
    Deletes,
}

/// What a session did with the folders that it deletes.
pub(super) struct Traces<'a> {
    record: &'a Record,
    home: Option<&'a Path>,
    /// What each part of a command names, by its `seq`, once that was asked.
    commands: HashMap<u32, Vec<Paths>>,
    /// The file that a tool call names, too.
    files: HashMap<u32, Option<PathBuf>>,
}

impl<'a> Traces<'a> {
    pub fn of(record: &'a Record, home: Option<&'a Path>) -> Self {
        Self {
            record,
            home,
            commands: HashMap::new(),
            files: HashMap::new(),
        }
    }

    /// Whether the command with this `seq` deletes at `path` what the session
    /// made, or makes there again.
    pub fn is_its_own(&mut self, path: &str, seq: u32) -> bool {
        let (record, home) = (self.record, self.home);
        let project = record.activity.project_path.as_deref().map(Path::new);
        let Some(folder) = Folder::of(path, project, home) else {
            return false;
        };
        // Whether what is there now is of the session, once that is known.
        let mut is_own = None;
        for event in &record.activity.events {
            let at = event.seq;
            let mut see = |used: Use| match used {
                Use::Creates | Use::Deletes => is_own = Some(true),
                Use::Writes => is_own = is_own.or(Some(!folder.is_first)),
                Use::Reads => is_own = is_own.or(Some(false)),
            };
            match &event.detail {
                ActivityDetail::Command {
                    command, status, ..
                } => {
                    let text = record.texts.get(&at).or(command.as_ref());
                    let is_read = self.commands.contains_key(&at);
                    let text = text.filter(|text| is_read || folder.can_be_in(text));
                    let id = event.call_id.as_deref();
                    let facts = id.and_then(|id| record.facts.commands.get(id));
                    let is_refused = facts.is_some_and(|facts| facts.refused);
                    let Some(text) = text.filter(|_| !is_refused) else {
                        continue;
                    };
                    let parts = self.commands.entry(at).or_insert_with(|| {
                        let start = record.folders.get(&at).map(PathBuf::as_path);
                        let parts = placed(&commands_in(text), start, home).into_iter();
                        parts.filter_map(|part| Paths::of(&part, home)).collect()
                    });
                    for (index, part) in parts.iter().enumerate() {
                        match folder.used_by(part) {
                            Some(Use::Deletes) if at == seq => {
                                let mut later = parts[index + 1..].iter();
                                let mut is_filled = || later.any(|part| folder.is_filled_by(part));
                                return is_own.unwrap_or_else(|| !folder.is_first && is_filled());
                            }
                            // It can have failed because the folder was there.
                            Some(Use::Creates) if *status == Some(ActivityStatus::Error) => {
                                if text.contains("mkdir") {
                                    see(Use::Writes);
                                }
                            }
                            Some(used) => see(used),
                            None => {}
                        }
                    }
                }
                ActivityDetail::FileEdit {
                    op: FileOp::Edit,
                    path,
                    ..
                }
                | ActivityDetail::ToolCall {
                    target: Some(path), ..
                } => {
                    let file = self.files.entry(at).or_insert_with(|| {
                        let is_known = path.starts_with(['/', '~']);
                        is_known.then(|| absolute_path(path, None, home))
                    });
                    if file.as_ref().is_some_and(|file| is_in(file, &folder.path)) {
                        see(Use::Reads);
                    }
                }
                _ => {}
            }
            if at == seq {
                break;
            }
        }
        is_own == Some(true)
    }
}

/// A folder that is deleted.
struct Folder {
    path: PathBuf,
    /// It is in the home folder itself: `~/Documents`.
    is_first: bool,
}

impl Folder {
    /// `None` when it holds the project or the home folder.
    fn of(path: &str, project: Option<&Path>, home: Option<&Path>) -> Option<Self> {
        // `~/shots-*`: files of the folder.
        let fixed = path.split(['*', '?', '[']).next().unwrap_or(path);
        let end = if fixed == path {
            path.len()
        } else {
            fixed.rfind('/')?
        };
        let path = absolute_path(&path[..end], None, home);
        let mut inner = [project, home].into_iter().flatten();
        if inner.any(|inner| absolute_path(&inner.to_string_lossy(), None, None).starts_with(&path))
        {
            return None;
        }
        Some(Self {
            is_first: home.is_some_and(|home| path.parent() == Some(home)),
            path,
        })
    }

    /// Whether `text` can name it, or the folder that it is in.
    fn can_be_in(&self, text: &str) -> bool {
        let folders = self.path.ancestors().take(2);
        let mut names = folders.filter_map(|folder| folder.file_name()?.to_str());
        names.any(|name| text.contains(name))
    }

    /// Whether a command with these paths, after the folder was deleted, puts
    /// something there.
    fn is_filled_by(&self, paths: &Paths) -> bool {
        // They can also look whether it is gone.
        const LOOKS: &[&str] = &[
            "ls", "test", "[", "[[", "du", "echo", "printf", "stat", "rm", "find", "tree",
        ];
        let mut all = [&paths.new, &paths.written, &paths.copied, &paths.others].into_iter();
        !LOOKS.contains(&paths.program.as_str()) && all.any(|paths| self.holds_one_of(paths))
    }

    fn holds_one_of(&self, paths: &[PathBuf]) -> bool {
        paths.iter().any(|path| is_in(path, &self.path))
    }

    /// What a command with these paths does with it.
    fn used_by(&self, paths: &Paths) -> Option<Use> {
        // It, or a folder that it is in.
        let is_one_of = |paths: &[PathBuf]| paths.iter().any(|path| is_in(&self.path, path));
        if matches!(paths.program.as_str(), "rm" | "rmdir" | "trash" | "rimraf") {
            return is_one_of(&paths.others).then_some(Use::Deletes);
        }
        if is_one_of(&paths.new) {
            return Some(Use::Creates);
        }
        if is_one_of(&paths.written) {
            return Some(Use::Writes);
        }
        // `mkdir -p ~/reports/new` does not say whether `~/reports` was there.
        let mut unclear = [&paths.new, &paths.written, &paths.copied].into_iter();
        let is_unclear = unclear.any(|paths| self.holds_one_of(paths));
        (!is_unclear && self.holds_one_of(&paths.others)).then_some(Use::Reads)
    }
}

/// Whether `path` is that of the folder at `folder` or of something in it.
/// [`Path::starts_with`] takes ten times as long, and this is asked for each
/// deleted folder and each command.
fn is_in(path: &Path, folder: &Path) -> bool {
    let path = path.as_os_str().as_encoded_bytes();
    let folder = folder.as_os_str().as_encoded_bytes();
    let rest = path.strip_prefix(folder);
    rest.is_some_and(|rest| matches!(rest.first(), None | Some(b'/')) || folder == b"/")
}

/// The paths that a command names.
struct Paths {
    program: String,
    /// It makes them, and fails when they are there.
    new: Vec<PathBuf>,
    /// It makes them, or writes to them.
    written: Vec<PathBuf>,
    /// Something is copied or moved there.
    copied: Vec<PathBuf>,
    others: Vec<PathBuf>,
}

impl Paths {
    fn of(command: &Placed, home: Option<&Path>) -> Option<Self> {
        let words = &command.segment.words;
        let at = program_at(words)?.at;
        let program = tool_name(&words[at]);
        let args = &words[at + 1..];
        let names = names_in(args);

        let (mut new, mut written, mut copied) = (Vec::new(), Vec::new(), Vec::new());
        match (program.as_str(), names.as_slice()) {
            ("mkdir", names) => {
                let has_parents = args.iter().any(|arg| {
                    let is_short = arg.starts_with('-') && !arg.starts_with("--");
                    arg == "--parents" || (is_short && arg.contains('p'))
                });
                let made = if has_parents { &mut written } else { &mut new };
                made.extend(names);
            }
            ("git", _) => {
                let at = skip_options(args, 0, GIT_OPTIONS).min(args.len());
                match names_in(&args[at..]).as_slice() {
                    ["clone", url] => new.push(repository_name(url)),
                    ["clone", .., url] if url.contains("://") => new.push(repository_name(url)),
                    ["clone", .., to] => new.push(to),
                    ["worktree", "add", names @ ..] => new.extend(names),
                    _ => {}
                }
            }
            ("gh", ["repo", "clone", url]) => new.push(repository_name(url)),
            ("gh", ["repo", "clone", _, to, ..]) => new.push(to),
            ("cp" | "mv" | "ditto" | "rsync" | "install" | "ln", [.., to]) => copied.push(*to),
            (name, names) => {
                // `render.py light ~/shots`: what a script writes is last.
                let is_run_by = is_interpreter(name) || SHELL_PROGRAMS.contains(&name);
                let is_script = words[at].contains('/') && !is_known_program(name);
                match names {
                    [_, _, .., to] if is_run_by => written.push(*to),
                    [_, .., to] if is_script => written.push(*to),
                    _ => {}
                }
            }
        }
        written.extend(outputs(&program, args));
        let set = words[..at].iter().filter(|word| is_assignment(word));
        let set = set.filter_map(|word| word.split_once('='));
        let set = set.filter(|(name, _)| {
            let mut parts = ["OUT", "DEST", "TARGET", "BUILD", "CACHE", "TMP", "TEMP"].iter();
            parts.any(|part| name.contains(part))
        });
        written.extend(set.map(|(_, value)| value));
        let redirects = command.segment.redirects.iter();
        let redirects =
            redirects.filter(|to| matches!(to.kind, RedirectKind::Write | RedirectKind::Append));
        written.extend(redirects.map(|to| to.target.as_str()));

        let values = args.iter().filter(|arg| arg.starts_with('-'));
        let values = values.filter_map(|arg| Some(arg.split_once('=')?.1));
        let others: Vec<&str> = names
            .into_iter()
            .chain(values)
            .filter(|name| {
                ![&new, &written, &copied]
                    .iter()
                    .any(|known| known.contains(name))
            })
            .collect();

        let folder = works_in(words, command.folder.as_deref(), home);
        let path = |word: &&str| {
            let is_known = !word.contains(['$', '`', '\n', '{', '*'])
                && (folder.is_some() || word.starts_with(['/', '~']));
            is_known.then(|| absolute_path(word, folder.as_deref(), home))
        };
        let paths = |words: &[&str]| words.iter().filter_map(path).collect();
        Some(Self {
            new: paths(&new),
            written: paths(&written),
            copied: paths(&copied),
            others: paths(&others),
            program,
        })
    }
}

fn names_in(args: &[String]) -> Vec<&str> {
    let names = args.iter().filter(|arg| !arg.starts_with('-'));
    names.map(String::as_str).collect()
}

/// The values of the options that say where a program writes.
fn outputs<'a>(program: &str, args: &'a [String]) -> Vec<&'a str> {
    let own: &[&str] = match program {
        "gh" => &["-D", "--dir"],
        "cmake" => &["-B"],
        "unzip" => &["-d"],
        _ => &[],
    };
    let is_output = |option: &str| {
        own.contains(&option)
            || matches!(
                option,
                "-o" | "--out"
                    | "--output"
                    | "--outdir"
                    | "--outDir"
                    | "--out-dir"
                    | "--output-dir"
                    | "--output-path"
                    | "--dest"
                    | "--destination"
                    | "--target-dir"
                    | "--basetemp"
                    | "--build-path"
                    | "--scratch-path"
                    | "--user-data-dir"
                    | "-derivedDataPath"
            )
    };
    let after = args.windows(2).filter(|pair| is_output(&pair[0]));
    let joined = args.iter().filter_map(|arg| arg.split_once('='));
    let joined = joined.filter(|(option, _)| is_output(option));
    let after = after.map(|pair| pair[1].as_str());
    after.chain(joined.map(|(_, value)| value)).collect()
}

/// The folder that `git clone` makes of `https://host/dev/app.git`.
fn repository_name(url: &str) -> &str {
    let name = url.trim_end_matches('/').rsplit(['/', ':']).next();
    name.unwrap_or(url).trim_end_matches(".git")
}
