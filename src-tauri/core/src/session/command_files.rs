//! The files a shell command names, for the danger rules of the review
//! card ([`super::review_danger`]).
//!
//! A word of a command is a file, a pattern (`grep event.key`), a piece of
//! code (`node -e '…'`), a message... Only a file is touched, so the
//! arguments that are something else are left out, by what the common
//! programs do with them. What a command does to a file is read off its
//! redirections (`> file`) and its name (`tee`, `sed -i`).

use super::review::{git_root, without_dots};
use super::review_danger::Access;
use super::review_deletes::is_temporary;
use super::review_launchers::{launch, leaves_set};
use super::review_options::Meaning;
use super::shell::{is_assignment, program_name, Group, ProgramAt, RedirectKind, Segment};
use regex::{Captures, Regex};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// The files that `segment` names, and how each is touched.
pub(crate) fn files(segment: &Segment, program: ProgramAt) -> Vec<(String, Access)> {
    let mut files = files_and_patterns(segment, program);
    files.retain(|(path, _)| !path.contains(['*', '?']));
    files
}

/// [`files`], and the patterns for those of a folder: `~/.ssh/id_*`. When a
/// program takes all of `~/.ssh`, that is `~/.ssh/*`.
pub(super) fn files_and_patterns(segment: &Segment, program: ProgramAt) -> Vec<(String, Access)> {
    let mut out = Vec::new();
    for redirect in &segment.redirects {
        let access = match redirect.kind {
            RedirectKind::Write | RedirectKind::Append => Access::CommandWrite,
            RedirectKind::Read => Access::Command,
            RedirectKind::Text | RedirectKind::Dup => continue,
        };
        out.push((redirect.target.clone(), access));
    }
    let name = program_name(&segment.words[program.at]);
    let args = &segment.words[program.at + 1..];
    if only_names(&name, args) {
        return out;
    }
    let access = if name == "tee" || edits_in_place(&name, args) {
        Access::CommandWrite
    } else {
        Access::Command
    };
    let (is_copy, takes_folders) = takes_folders(&name, args);
    let args = file_args(&name, args);
    // `cp .env.example .env`: the copy holds what the example does.
    if matches!(name.as_str(), "cp" | "mv" | "ln" | "install")
        && args.iter().any(|arg| is_example(arg))
    {
        return out;
    }
    let sources = args.len() - usize::from(is_copy && !args.is_empty());
    for (at, arg) in args.into_iter().enumerate() {
        let path = arg
            .trim_start_matches('@')
            .trim_matches(|c| c == '"' || c == '\'');
        let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
        if path.is_empty()
            || path.chars().any(char::is_whitespace)
            || path.contains(['{', '`'])
            || path.contains("$(")
            || folder.contains(['*', '?'])
            || is_elsewhere(path)
        {
            continue;
        }
        let whole = path.trim_end_matches('/');
        let is_whole = takes_folders && at < sources && whole.ends_with(".ssh");
        let path = match is_whole {
            true => format!("{whole}/*"),
            false => path.to_string(),
        };
        out.push((path, access));
    }
    out
}

/// Whether the last argument of a program is where it copies the others to,
/// and whether it takes all that is in a folder.
fn takes_folders(program: &str, args: &[String]) -> (bool, bool) {
    let has = |letters: &[char], words: &[&str]| {
        args.iter().any(|arg| {
            let is_short = arg.starts_with('-') && !arg.starts_with("--");
            words.contains(&arg.as_str()) || (is_short && arg.contains(letters))
        })
    };
    let is_deep = || has(&['r', 'R', 'a'], &["--recursive", "--archive"]);
    match program {
        "cp" | "scp" | "rsync" => (true, is_deep()),
        "ditto" => (true, true),
        "zip" => (false, is_deep()),
        // `tar czf all.tgz ~/.ssh`
        "tar" => {
            let creates = args.first().is_some_and(|flags| flags.contains('c'));
            (false, creates || has(&['c'], &["--create"]))
        }
        _ => (false, false),
    }
}

/// `sed -i`, `sed -Ei.bak`, `perl -pi`: it changes the files it reads.
pub(super) fn edits_in_place(program: &str, args: &[String]) -> bool {
    let others = match program {
        "sed" => "nErsuz",
        "perl" | "ruby" => "pnlaw0",
        _ => return false,
    };
    args.iter().any(|arg| {
        let flags = arg.strip_prefix('-').unwrap_or_default();
        let flags = flags.trim_start_matches(|flag| others.contains(flag));
        flags.starts_with('i') || flags.starts_with("-in-place")
    })
}

/// `host:path` is on another machine.
fn is_elsewhere(path: &str) -> bool {
    path.split_once(':')
        .is_some_and(|(host, _)| !host.contains('/') && !host.starts_with(['~', '.']))
}

/// `.env.example` and the like: made to be read.
pub(crate) fn is_example(path: &str) -> bool {
    [".example", ".sample", ".template", ".dist", ".defaults"]
        .iter()
        .any(|end| path.to_ascii_lowercase().ends_with(end))
}

/// Whether a program does not open the files its arguments name.
fn only_names(program: &str, args: &[String]) -> bool {
    match program {
        "echo" | "printf" | "ls" | "which" | "type" | "test" | "[" | "[[" | "mkdir" | "cd"
        | "pushd" | "stat" | "file" | "basename" | "dirname" | "realpath" | "readlink" | "exa"
        | "eza" | "tree" | "export" | "unset" | "declare" | "typeset" | "local" | "readonly"
        | "alias" | "chmod" | "chown" | "du" | "touch" | "wc" => true,
        // What it starts is a command of its own: see [`super::found_files`].
        "find" => true,
        "fd" => !args.iter().any(|arg| arg == "-x" || arg == "-X"),
        "git" => args
            .iter()
            .find(|arg| !arg.starts_with('-'))
            .is_some_and(|sub| {
                matches!(
                    sub.as_str(),
                    "check-ignore" | "ls-files" | "ls-tree" | "log" | "status" | "rm" | "grep"
                )
            }),
        _ => false,
    }
}

/// What `grep`, `rg`... look for with `args`. `None`: a file has it (`-f`).
pub(super) fn patterns<'a>(program: &str, args: &'a [String]) -> Option<Vec<&'a str>> {
    let mut patterns = Vec::new();
    let mut first = None;
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        let is_long = arg.starts_with("--");
        let is_option = arg.starts_with('-') && arg.len() > 1;
        match arg.split_once('=') {
            Some(("--regexp", pattern)) if is_long => patterns.push(pattern),
            Some(("--file", _)) if is_long => return None,
            _ if arg == "--file" || (is_option && !is_long && arg.ends_with('f')) => return None,
            // `-e`, `-ne`
            _ if arg == "--regexp" || (is_option && !is_long && arg.ends_with('e')) => {
                patterns.extend(args.next());
            }
            _ if takes_text(program, arg) => drop(args.next()),
            _ if is_option => {}
            _ => first = first.or(Some(arg)),
        }
    }
    if patterns.is_empty() {
        patterns.extend(first);
    }
    Some(patterns)
}

/// What an option of a program takes, when that is not a file it opens.
fn takes_text(program: &str, option: &str) -> bool {
    // `tar --exclude .env`: the ones that it leaves out.
    if matches!(
        option,
        "--exclude" | "--exclude-dir" | "--exclude-from" | "--ignore-path" | "--ignore-pattern"
    ) {
        return true;
    }
    let options: &[&str] = match program {
        "grep" | "egrep" | "fgrep" | "zgrep" | "ggrep" => {
            &["-e", "--regexp", "-A", "-B", "-C", "-m", "--include"]
        }
        "rg" | "ag" | "ack" => &[
            "-e",
            "--regexp",
            "-A",
            "-B",
            "-C",
            "-m",
            "-g",
            "--glob",
            "--iglob",
            "-t",
            "--type",
            "-T",
            "--type-not",
            "-r",
            "--replace",
            "-j",
        ],
        "sed" => &["-e", "--expression"],
        "awk" | "gawk" | "mawk" => &["-F", "-v"],
        "jq" | "yq" | "gojq" => &["--arg", "--argjson", "--indent"],
        "find" | "fd" => &[
            "-name",
            "-iname",
            "-path",
            "-ipath",
            "-wholename",
            "-regex",
            "-iregex",
            "-type",
            "-E",
            "-e",
            "-x",
        ],
        "git" => &["-S", "-G", "-m", "--message", "--grep", "--author", "-c"],
        "gh" => &[
            "-t", "--title", "-b", "--body", "-q", "--jq", "--json", "-f", "-F", "-H",
        ],
        "tar" | "bsdtar" | "gtar" => &["-X"],
        "diff" => &["-x", "-X"],
        // A key to log in with, not a file to send.
        "ssh" | "scp" | "sftp" => &["-i", "-F", "-o"],
        "rsync" => &[
            "-e",
            "--rsh",
            "-f",
            "--filter",
            "--include",
            "--include-from",
        ],
        "curl" => &[
            "-H",
            "--header",
            "-A",
            "--user-agent",
            "-u",
            "--user",
            "-X",
            "--request",
            "-w",
            "--write-out",
            "--key",
            "--cert",
            "-E",
            "--cacert",
            "--capath",
            "--proxy-cacert",
            "--netrc-file",
        ],
        "wget" => &[
            "--certificate",
            "--private-key",
            "--ca-certificate",
            "--header",
        ],
        "node" | "deno" | "bun" | "ruby" | "perl" | "tsx" | "ts-node" => &[
            "-e",
            "--eval",
            "-p",
            "--print",
            "-r",
            "--require",
            "--import",
        ],
        "php" => &["-r"],
        name if name.starts_with("python") => &["-c", "-m", "-W", "-X"],
        _ => return false,
    };
    options.contains(&option)
}

/// The arguments that can be files.
fn file_args<'a>(program: &str, args: &'a [String]) -> Vec<&'a str> {
    // `grep <pattern> <files>`, `sed <script> <files>`...
    let mut text_first = matches!(
        program,
        "grep"
            | "egrep"
            | "fgrep"
            | "zgrep"
            | "ggrep"
            | "rg"
            | "ag"
            | "ack"
            | "sed"
            | "awk"
            | "gawk"
            | "mawk"
            | "jq"
            | "yq"
            | "gojq"
    );
    let is_code = matches!(program, "perl" | "ruby" | "node" | "php");
    let mut out = Vec::new();
    let mut args = args.iter().map(String::as_str).peekable();
    while let Some(arg) = args.next() {
        if arg.is_empty() || arg == "-" {
            continue;
        }
        // `zip -r all.zip . -x .env '*.key'`: all up to the next option.
        if program == "zip" && matches!(arg, "-x" | "--exclude" | "-i" | "--include") {
            while args.next_if(|name| !name.starts_with('-')).is_some() {}
            continue;
        }
        if !arg.starts_with('-') {
            if std::mem::take(&mut text_first) {
                continue;
            }
            // `of=/dev/disk2`, not `a=b` text.
            out.push(match arg.split_once('=') {
                Some((key, value))
                    if key.len() <= 12
                        && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') =>
                {
                    value
                }
                _ => arg,
            });
            continue;
        }
        // `-pe 's/…/…/'`, `-ne`
        let is_cluster = is_code && !arg.starts_with("--") && arg.ends_with('e');
        if takes_text(program, arg) || is_cluster {
            if matches!(arg, "-e" | "--regexp" | "--expression") {
                text_first = false;
            }
            args.next();
            if matches!(arg, "--arg" | "--argjson") {
                args.next();
            }
            continue;
        }
        if matches!(arg, "-f" | "--file" | "--from-file") {
            text_first = false;
        }
        match arg.split_once('=') {
            Some((option, value)) if !takes_text(program, option) => out.push(value),
            _ => {}
        }
    }
    out
}

// ── Folders ─────────────────────────────────────────────────────────

/// A command of a text, as it runs.
pub(crate) struct Placed {
    /// With the values of the variables that the text itself sets.
    pub segment: Segment,
    /// The folder it starts in, as far as the text tells (`cd web && …`).
    /// `None`: not known (`cd "$1"`).
    pub folder: Option<PathBuf>,
    /// What the commands before it leave set for it (`nvm use 18 && …`).
    pub set: Vec<Meaning>,
}

/// The commands of a text that starts in the folder `start`.
pub(crate) fn placed(
    segments: &[Segment],
    start: Option<&Path>,
    home: Option<&Path>,
) -> Vec<Placed> {
    let mut names = Names {
        start,
        home,
        values: HashMap::new(),
    };
    let first = Shell {
        folder: start.map(Path::to_path_buf),
        ..Shell::default()
    };
    // Of each list, with how it was where its last `&&` list began.
    let mut lists: HashMap<usize, (Shell, Shell)> = HashMap::new();
    let mut groups = Vec::new();
    segments
        .iter()
        .map(|segment| {
            // `$( … )` starts in the folder of the command it is part of.
            let outer = lists
                .get(&0)
                .map_or_else(|| first.clone(), |of| of.0.clone());
            let new = || (outer.clone(), outer.clone());
            let (mut shell, began) = lists.entry(segment.list).or_insert_with(new).clone();
            for kind in &segment.opens {
                groups.push((*kind, shell.clone()));
            }
            for (name, _) in &segment.each {
                names.values.insert(name.clone(), None);
            }
            let (here, set) = (shell.folder.clone(), shell.set.clone());
            let filled_in = names.fill_in(segment, here.as_deref());
            // In a pipe, `cd` changes the folder of its part only.
            if segment.op != "|" {
                shell.go(&segment.words, &names);
                shell.set.extend(leaves_set(&filled_in.words));
                names.set(&segment.words, here.as_deref());
            }
            for _ in 0..segment.closes {
                if let Some((Group::Subshell | Group::Shell, before)) = groups.pop() {
                    shell = before;
                }
            }
            // What ran in the background was in a shell of its own.
            if segment.op == "&" && segment.closes == 0 {
                shell = began.clone();
            }
            let began = match segment.op {
                "&&" | "||" | "|" => began,
                _ => shell.clone(),
            };
            lists.insert(segment.list, (shell, began));
            Placed {
                segment: filled_in,
                folder: here,
                set,
            }
        })
        .collect()
}

/// What the commands of a shell leave for those after them.
#[derive(Clone, Default)]
struct Shell {
    /// The folder it is in.
    folder: Option<PathBuf>,
    /// The one before it, for `cd -`.
    before: Option<PathBuf>,
    /// Those that `popd` goes back to.
    pushed: Vec<Option<PathBuf>>,
    /// See [`Placed::set`].
    set: Vec<Meaning>,
}

impl Shell {
    /// Follows `cd <folder>`, `pushd <folder>` and `popd`.
    fn go(&mut self, words: &[String], names: &Names) {
        let Some((program, args)) = words.split_first() else {
            return;
        };
        let to = match program.as_str() {
            "popd" => match self.pushed.pop() {
                Some(folder) => folder,
                None => return,
            },
            "cd" | "pushd" => {
                let to = args.iter().find(|arg| !arg.starts_with('-') || *arg == "-");
                match to.map(String::as_str) {
                    None => names.home.map(Path::to_path_buf),
                    Some("-") => self.before.clone(),
                    Some(to) => names.folder(to, self.folder.as_deref()),
                }
            }
            _ => return,
        };
        if program == "pushd" {
            self.pushed.push(self.folder.clone());
        }
        self.before = std::mem::replace(&mut self.folder, to);
    }
}

/// The variables that a command sets for itself, where their values are
/// known.
struct Names<'a> {
    /// Where the command starts.
    start: Option<&'a Path>,
    home: Option<&'a Path>,
    values: HashMap<String, Option<String>>,
}

impl Names<'_> {
    /// Keeps `repo=$PWD` and `export DIR=web`.
    fn set(&mut self, words: &[String], here: Option<&Path>) {
        let from = usize::from(words.first().is_some_and(|word| {
            matches!(
                word.as_str(),
                "export" | "declare" | "local" | "typeset" | "readonly"
            )
        }));
        let words = &words[from..];
        // `NAME=value program` sets it for that program alone.
        if words.iter().all(|word| is_assignment(word)) {
            for (name, value) in words.iter().filter_map(|word| word.split_once('=')) {
                let value = self.expand(value, here);
                self.values.insert(name.to_string(), value);
            }
        }
    }

    /// `segment` with the values of what its words name, where they are
    /// known. In a loop over several words those are `{a,b}`.
    fn fill_in(&self, segment: &Segment, here: Option<&Path>) -> Segment {
        let each = &segment.each;
        let mut segment = segment.clone();
        let targets = segment.redirects.iter_mut().map(|to| &mut to.target);
        for text in segment.words.iter_mut().chain(targets) {
            if text.contains(['$', '`']) {
                let filled_in = self.expand_in(text, here, each);
                *text = filled_in.unwrap_or(std::mem::take(text));
            }
        }
        segment
    }

    /// `text` with the values of what it names; `None` when one of them is
    /// not known, but for a name in a temporary folder: `/tmp/try-$$`.
    fn expand(&self, text: &str, here: Option<&Path>) -> Option<String> {
        self.expand_in(text, here, &[])
    }

    /// [`Self::expand`], in loops with these variables.
    fn expand_in(
        &self,
        text: &str,
        here: Option<&Path>,
        each: &[(String, Vec<String>)],
    ) -> Option<String> {
        static NAME: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"(?x)
                \$(?<name>[A-Za-z_][A-Za-z_0-9]*)
                | \$\{(?<braced>[A-Za-z_][A-Za-z_0-9]*)(?::?-[^{}]*)?\}
                | (?:\$\(|`)\s* (?:
                    (?<here>pwd(?:\ -P)?)
                    | (?<top>git\ rev-parse\ --show-toplevel)
                    | (?<temp>mktemp\ (?:-d|--directory)[^)`]*)
                )\s*(?:2>\s*/dev/null\s*)?(?:\)|`)
                | (?<open>\$\([^()]*\)|`[^`]*`|\$\{[^{}]*\}|\$[$!?\#@*0-9])",
            )
            .expect("a valid pattern")
        });
        if !text.contains(['$', '`']) {
            return Some(text.to_string());
        }
        let path = |path: Option<&Path>| Some(path?.to_string_lossy().into_owned());
        let value = |found: &Captures| {
            let name = found.name("name").or(found.name("braced"));
            match name.map(|name| name.as_str()) {
                Some("PWD") => path(here),
                Some("HOME") => path(self.home),
                Some(name) if each.iter().any(|(of, _)| of == name) => one_of(name, each),
                Some("TMPDIR") if !self.values.contains_key("TMPDIR") => Some("/tmp".to_string()),
                Some(name) => self.values.get(name)?.clone(),
                None if found.name("here").is_some() => path(here),
                // Its name is random, and it holds no project.
                None if found.name("temp").is_some() => Some("/tmp/mktemp-d".to_string()),
                None if found.name("top").is_some() => {
                    path(git_root(here?).as_deref().or(self.start))
                }
                None => None,
            }
        };
        let mut out = String::new();
        let mut from = 0;
        for found in NAME.captures_iter(text) {
            let whole = found.get(0)?;
            out.push_str(&text[from..whole.start()]);
            from = whole.end();
            // Only the name of what is there is not known.
            let is_name = || is_temporary(Path::new(&format!("{out}_")));
            let as_name = |c: char| if c.is_ascii_alphanumeric() { c } else { '_' };
            let named = || Some(whole.as_str().chars().map(as_name).collect());
            let value = value(&found).or_else(|| is_name().then(named).flatten())?;
            out.push_str(&value);
        }
        out.push_str(&text[from..]);
        (!out.contains(['$', '`'])).then_some(out)
    }

    /// The folder that `text` names, from `here`.
    fn folder(&self, text: &str, here: Option<&Path>) -> Option<PathBuf> {
        let text = self.expand(text, here)?;
        if text.contains(['*', '?', '{']) {
            return None;
        }
        let folder = match text.strip_prefix('~') {
            Some(rest) => self.home?.join(rest.trim_start_matches('/')),
            None if text.starts_with('/') => PathBuf::from(text),
            None => here?.join(text),
        };
        Some(without_dots(&folder))
    }
}

/// Whether `text` has the value of a variable, or what another command
/// prints. A `$` alone can end a pattern: `-run 'TestLogin$'`.
pub(super) fn is_open(text: &str) -> bool {
    let mut after = text.split('$').skip(1);
    text.contains('`')
        || after.any(|rest| {
            let first = rest.chars().next();
            first.is_some_and(|c| c.is_ascii_alphanumeric() || "_{(@*".contains(c))
        })
}

/// The words that the variable `name` of a loop goes through, as `{a,b}`.
fn one_of(name: &str, each: &[(String, Vec<String>)]) -> Option<String> {
    let (_, words) = each.iter().rfind(|(of, _)| of == name)?;
    let is_plain = |word: &String| !word.contains(['{', '}', ',', ' ', '$', '`', '*', '?', '~']);
    match words.as_slice() {
        [word] => Some(word.clone()),
        words if words.iter().all(is_plain) => Some(format!("{{{}}}", words.join(","))),
        _ => None,
    }
}

/// The folder that a command which starts in `start` works in: `npm
/// --prefix web test`, `make -C api test`, `docker run -v .:/app -w /app/web
/// node npm test`.
pub(crate) fn works_in(
    words: &[String],
    start: Option<&Path>,
    home: Option<&Path>,
) -> Option<PathBuf> {
    let names = Names {
        start,
        home,
        values: HashMap::new(),
    };
    let container = launch(words).and_then(|launch| launch.container);
    let in_it = container.and_then(|container| container.starts_at(start, home));
    let mut folder = in_it.or_else(|| start.map(Path::to_path_buf));
    // Of `npx vitest`, those of both.
    let mut options: Vec<&str> = Vec::new();
    let mut words = words.iter().map(String::as_str);
    while let Some(word) = words.next() {
        if word == "--" {
            break;
        }
        if !word.starts_with('-') {
            options.extend(folder_options(&program_name(word)).unwrap_or_default());
            continue;
        }
        let (option, value) = match (word.split_once('='), word.strip_prefix("-C")) {
            (Some((option, value)), _) => (option, Some(value)),
            // `make -Capi test`
            (None, Some(folder)) if !folder.is_empty() => ("-C", Some(folder)),
            _ => (word, None),
        };
        if !options.contains(&option) {
            continue;
        }
        let Some(value) = value.or_else(|| words.next()) else {
            break;
        };
        // `cmake --build --preset dev`
        if value.starts_with('-') {
            continue;
        }
        folder = names.folder(value, folder.as_deref());
        // `--manifest-path api/Cargo.toml`
        let is_file = Path::new(value).extension().is_some_and(|extension| {
            ["toml", "xml", "json", "gradle", "kts", "js", "ts"]
                .iter()
                .any(|known| extension == *known)
        });
        if is_file {
            folder = folder.and_then(|file| Some(file.parent()?.to_path_buf()));
        }
    }
    folder
}

/// The options of a program that name the folder it works in.
fn folder_options(program: &str) -> Option<&'static [&'static str]> {
    Some(match program {
        "npm" | "npx" | "pnpx" => &["--prefix", "-C"],
        "pnpm" => &["-C", "--dir", "--prefix"],
        "yarn" | "bun" | "bunx" | "turbo" | "deno" | "conda" | "mamba" => &["--cwd"],
        "cargo" | "cross" => &["--manifest-path", "-C"],
        "make" | "gmake" => &["-C", "--directory"],
        "ninja" | "go" | "git" | "meson" => &["-C"],
        "env" => &["-C", "--chdir"],
        "uv" => &["--directory"],
        "poetry" => &["-C", "--directory"],
        // It runs a program in the folder of the project.
        "pdm" => &["-p", "--project", "--working-dir"],
        "composer" => &["-d", "--working-dir"],
        "mise" => &["-C", "--cd"],
        "vitest" => &["--root", "-r"],
        "jest" => &["--rootDir"],
        "tsc" | "vue-tsc" => &["-p", "--project"],
        "svelte-check" => &["--workspace"],
        "swift" => &["--package-path"],
        "mvn" | "mvnw" | "mvnd" => &["-f", "--file"],
        "gradle" | "gradlew" => &["-p", "--project-dir"],
        "ctest" => &["--test-dir"],
        "cmake" => &["--build"],
        "just" => &["-d", "--working-directory"],
        "task" => &["-d", "--dir"],
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::shell::{program_at, segments};

    fn named(command: &str) -> Vec<String> {
        segments(command)
            .iter()
            .flat_map(|segment| files(segment, program_at(&segment.words).unwrap()))
            .map(|(path, access)| match access {
                Access::CommandWrite => format!(">{path}"),
                _ => path,
            })
            .collect()
    }

    #[test]
    fn files_are_told_from_patterns_code_and_text() {
        for (command, expected) in [
            ("cat server.key", vec!["server.key"]),
            ("grep -n KEY .env", vec![".env"]),
            ("grep -rn event.key src", vec!["src"]),
            ("grep -e event.key -e other src/a.ts", vec!["src/a.ts"]),
            ("rg -t ts event.key src", vec!["src"]),
            ("jq .data.key config.json", vec!["config.json"]),
            ("jq --arg id x.key .items config.json", vec!["config.json"]),
            ("sed -n s/a.key/b/p notes", vec!["notes"]),
            ("sed -i '' 's/A=1/A=2/' .env", vec![">.env"]),
            ("awk -F= '{print $1}' .env", vec![".env"]),
            ("node -e event.key", vec![]),
            ("perl -pi -e 's/a/b/' .env", vec![">.env"]),
            ("perl -ne 'print if /i/' .env", vec![".env"]),
            ("python3 -c event.key", vec![]),
            ("find . -name server.key", vec![]),
            ("git log -S event.key", vec![]),
            ("git commit -m event.key", vec!["commit"]),
            ("git add .env", vec!["add", ".env"]),
            ("ssh -i ~/.ssh/id_rsa box ls", vec!["box", "ls"]),
            ("scp -i ~/.ssh/id_rsa out.tgz box:/tmp", vec!["out.tgz"]),
            (
                "curl --cacert ca.pem -d @data.json url",
                vec!["data.json", "url"],
            ),
            ("echo x >> ~/.zshrc", vec![">~/.zshrc"]),
            ("psql < dump.sql", vec!["dump.sql"]),
            (
                "cat <<'EOF' > notes.txt\nserver.key\nEOF",
                vec![">notes.txt"],
            ),
            ("cp .env.example .env", vec![]),
            ("cp .env .env.bak", vec![".env", ".env.bak"]),
            ("export KEY=server.key", vec![]),
            ("dd if=x.img of=/dev/disk4", vec!["x.img", "/dev/disk4"]),
            ("chmod 600 ~/.ssh/id_rsa; wc -l .env", vec![]),
            ("find ~/.aws -name credentials", vec![]),
            ("find ~/.aws -exec cat {} +", vec![]),
            // Left out.
            (
                "tar -czf a.tgz --exclude=.env --exclude ~/.ssh src",
                vec!["a.tgz", "src"],
            ),
            ("rsync -a --exclude .env src out", vec!["src", "out"]),
            (
                "zip -r a.zip src -x .env '*.key' -q .env",
                vec!["a.zip", "src", ".env"],
            ),
            ("diff -r -x .env a b", vec!["a", "b"]),
        ] {
            assert_eq!(named(command), expected, "{command}");
        }
    }

    #[test]
    fn what_a_search_looks_for() {
        for (command, expected) in [
            ("grep -rn PORT .env", Some(vec!["PORT"])),
            ("grep -ne PORT -e HOST .env", Some(vec!["PORT", "HOST"])),
            ("grep -A 3 --regexp=PORT .env", Some(vec!["PORT"])),
            ("rg -t ts PORT src", Some(vec!["PORT"])),
            ("grep -f names.txt .env", None),
            ("grep --file=names.txt .env", None),
        ] {
            let words = segments(command).remove(0).words;
            assert_eq!(patterns(&words[0], &words[1..]), expected, "{command}");
        }
    }

    #[test]
    fn a_command_runs_where_cd_went() {
        let folders_of = |command: &str| -> Vec<String> {
            let home = Path::new("/home/dev");
            placed(&segments(command), Some(Path::new("/p")), Some(home))
                .into_iter()
                .map(|command| command.folder)
                .map(|folder| folder.map_or("?".to_string(), |f| f.display().to_string()))
                .collect()
        };
        assert_eq!(folders_of("ls; cd web && ls"), ["/p", "/p", "/p/web"]);
        assert_eq!(folders_of("(cd web && ls); ls"), ["/p", "/p/web", "/p"]);
        assert_eq!(folders_of("cd ~/x && ls"), ["/p", "/home/dev/x"]);
        assert_eq!(folders_of("cd && ls"), ["/p", "/home/dev"]);
        assert_eq!(folders_of("cd \"$DIR\" && ls\nls"), ["/p", "?", "?"]);
        assert_eq!(folders_of("cd /a\ncd b\nls"), ["/p", "/a", "/a/b"]);
        assert_eq!(
            folders_of("pushd web; ls; popd; ls"),
            ["/p", "/p/web", "/p/web", "/p"]
        );
        assert_eq!(folders_of("cd web; cd -; ls"), ["/p", "/p/web", "/p"]);
        // In the background it is a shell of its own.
        assert_eq!(
            folders_of("cd a && ls & cd b && ls"),
            ["/p", "/p/a", "/p", "/p/b"]
        );
        // What the text says of a variable is known.
        assert_eq!(folders_of("d=web; cd $d && ls"), ["/p", "/p", "/p/web"]);
        assert_eq!(
            folders_of("export R=$PWD\ncd web\ncd \"${R}/api\"\nls"),
            ["/p", "/p", "/p/web", "/p/api"]
        );
        assert_eq!(folders_of("cd $HOME/x; ls"), ["/p", "/home/dev/x"]);
        let top = folders_of("cd web\ncd \"$(git rev-parse --show-toplevel)\"\nls");
        assert_eq!(top.last().unwrap(), "/p");
        let temp = folders_of("d=$(mktemp -d)\ncd $d\nls");
        assert_eq!(temp.last().unwrap(), "/tmp/mktemp-d");
        for (cd, expected) in [
            ("cd ${TMPDIR:-/tmp}/a", "/tmp/a"),
            ("d=/x; cd ${d:-/y}/a", "/x/a"),
            ("cd ${NONE:-/y}/a", "?"),
            // It is a name in there, whichever.
            ("cd /tmp/a-$$/b", "/tmp/a-__/b"),
            ("d=$TMPDIR/$RANDOM; cd \"$d\"", "/tmp/_RANDOM"),
            ("cd /tmp/$(date +%s)", "/tmp/__date___s_"),
            ("cd /tmp$NONE", "?"),
            ("cd /tmp/$(basename $(pwd))", "?"),
            ("cd /x/$$", "?"),
        ] {
            let folders = folders_of(&format!("{cd}\nls"));
            assert_eq!(folders.last().unwrap(), expected, "{cd}");
        }
        assert_eq!(folders_of("cd packages/*\nls"), ["/p", "?"]);
    }

    #[test]
    fn a_run_works_in_the_folder_that_its_options_name() {
        for (command, expected) in [
            ("npm test", "/p"),
            ("npm --prefix web test", "/p/web"),
            ("npm run test --prefix=web", "/p/web"),
            ("pnpm -C /tmp/base test", "/tmp/base"),
            ("yarn --cwd ../other test", "/other"),
            ("cargo test --manifest-path api/Cargo.toml", "/p/api"),
            ("make -C api test", "/p/api"),
            ("uv run --directory api pytest", "/p/api"),
            ("env -C web npm test", "/p/web"),
            ("go -C api test ./...", "/p/api"),
            ("npx vitest run --root web", "/p/web"),
            ("npm test -- --prefix x", "/p"),
            ("npm --prefix $DIR test", "?"),
            ("make -Capi test", "/p/api"),
            ("deno task --cwd web test", "/p/web"),
            ("mise -C web run test", "/p/web"),
            ("cmake --build --preset dev", "/p"),
            // In a container, that of this computer.
            ("docker run -v .:/app -w /app/web node npm test", "/p/web"),
            ("docker run -w /app/web app npm test", "/p"),
        ] {
            let segment = &segments(command)[0];
            let folder = works_in(&segment.words, Some(Path::new("/p")), None);
            let folder = folder.map_or("?".to_string(), |f| f.display().to_string());
            assert_eq!(folder, expected, "{command}");
        }
    }
}
