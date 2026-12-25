//! What programs do to the files of a project, by their names and
//! arguments, for [`super::shell_edits`].
//!
//! No list of commands that change files is ever complete. So this one is
//! turned around: a program that is not known to leave them alone can have
//! changed them ([`Does::MayEdit`]). Known are the programs that only read,
//! print or act on something else ([`LEAVES_FILES`]), clients of a service,
//! those of a package manager that change no file of the project, one that
//! the project builds, and a script whose name says that it only starts
//! something (`npm run dev`).
//!
//! `git` is in [`super::shell_edits`], and the code that a command gives to
//! an interpreter in [`super::review_code`].

use super::command_files::edits_in_place;
use super::review::{absolute_path, is_test_path};
use super::review_code::done_by_code;
use super::review_launchers::launched;
use super::review_names::spelled;
use super::review_rules::pattern;
use super::review_runners::{
    is_interpreter, known_tool, manager_command, name_parts, options_with_value, run_in, script_at,
    tool_name,
};
use super::review_scope::language_of;
use super::review_work::{is_code, is_made_by_a_build};
use super::shell::{skip_options, SHELL_PROGRAMS};
use super::shell_edits::Does;
use regex::Regex;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Where a program runs.
pub(super) struct Context<'a> {
    pub folder: Option<&'a Path>,
    pub home: Option<&'a Path>,
    /// What a heredoc gives it: code, for an interpreter.
    pub input: Option<&'a str>,
}

/// Whether it is known here what the program of this name does.
pub(super) fn is_known_program(name: &str) -> bool {
    static OTHERS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
        words(
            "
            . awk black convert cp curl cwebp fd ffmpeg find gawk gh gifsicle git install isort
            jj ln magick mv nix optipng patch perl pngquant pod prek pre-commit rimraf rm
            rsvg-convert rsync ruff rustfmt scp screencapture sed sips sort source stylua
            swiftformat tar taplo touch trash truncate unlink unzip wget yq
            ",
        )
    });
    let lists = [&LEAVES_FILES, &WRITES_WHEN_TOLD, &SERVICES, &OTHERS];
    is_agent(name) || lists.iter().any(|list| list.contains(name))
}

/// Whether the program of this name is another agent.
pub(super) fn is_agent(name: &str) -> bool {
    matches!(
        name,
        "aider" | "claude" | "codex" | "copilot" | "cursor-agent" | "gemini" | "opencode"
    )
}

/// What `words`, a program with its arguments, does to files, besides what
/// its redirections do. It is no test run or check, and not `git`.
pub(super) fn done_by(words: &[String], cx: &Context) -> Vec<Does> {
    let Some((program, args)) = words.split_first() else {
        return Vec::new();
    };
    let name = tool_name(program);
    let args = Args(args);
    // `java -version`, `go version`; `-v` means something else elsewhere.
    let asks = |arg: &String| matches!(arg.as_str(), "-h" | "-v" | "-V" | "version" | "help");
    if args.has(&["--help", "--version", "-version", "--dry-run"])
        || (args.0.len() == 1 && asks(&args.0[0]))
    {
        return Vec::new();
    }
    if name == "find" && args.finds_only_leftovers() {
        return Vec::new();
    }
    // `npx prettier -w .`, `find . -exec sed -i … {} +`, `docker exec app …`
    let started = launched(words).filter(|inner| inner.len() < words.len());
    if let Some(inner) = started {
        if run_in(inner).is_some() {
            return Vec::new();
        }
        return match name.as_str() {
            "find" => {
                let does = done_by(inner, cx).into_iter();
                does.map(|does| found(does, args)).collect()
            }
            "xargs" => {
                let mut inner = inner.to_vec();
                inner.push("$file".to_string());
                let does = done_by(&inner, cx).into_iter();
                does.map(|does| found(does, Args(&[]))).collect()
            }
            _ => done_by(inner, cx),
        };
    }
    if edits_in_place(&name, args.0) {
        return vec![Does::Edit(Vec::new())];
    }
    if is_given_code(&name, args) {
        return match code(args, cx) {
            Some(code) => done_by_code(&code, cx),
            None => vec![Does::MayEdit],
        };
    }
    done_by_program(program, &name, args, cx)
        .into_iter()
        .collect()
}

/// What a command does that gets the names of its files from another one:
/// from `find` with the arguments `args`, or from its input.
fn found(does: Does, args: Args) -> Does {
    match does {
        Does::Remove { .. } if args.finds_only_data() => Does::Edit(Vec::new()),
        Does::Remove { is_deep, .. } => Does::Remove {
            paths: Vec::new(),
            is_deep,
        },
        Does::Edit(_) | Does::Write(_) | Does::Empty(_) | Does::Move { .. } | Does::Copy { .. } => {
            Does::Edit(Vec::new())
        }
        does => does,
    }
}

/// How the options of interpreters say that code follows.
const CODE: &[&str] = &["-c", "-e", "-p", "-r", "--eval", "--print", "-ne", "-pe"];

/// Whether `name` is an interpreter that is given code, with an option or on
/// its input, and no file.
fn is_given_code(name: &str, args: Args) -> bool {
    match name {
        "bun" | "deno" => {
            let command = args.command(manager_command(name, args.0)).0;
            matches!(command, "" | "eval")
        }
        // `php -S localhost:8000`
        "php" if args.has_letter('S') => false,
        name => {
            let has_code = args.has(CODE) || args.has(&["-"]) || args.names().next().is_none();
            is_interpreter(name) && has_code
        }
    }
}

/// The code; `None` when it comes from another command: `-c "$(cat a.py)"`.
fn code(args: Args, cx: &Context) -> Option<String> {
    let is_there = args.has(CODE) || args.has(&["eval"]) || cx.input.is_some();
    let is_printed = args.0.iter().any(|arg| arg.starts_with("$("));
    (is_there && !is_printed).then(|| {
        let parts = args.0.iter().map(String::as_str).chain(cx.input);
        parts.collect::<Vec<_>>().join("\n")
    })
}

/// [`done_by`] for the program `program` itself, whose name is `name`.
fn done_by_program(program: &str, name: &str, args: Args, cx: &Context) -> Option<Does> {
    let may_edit = |can: bool| can.then_some(Does::MayEdit);
    let unnamed = |can: bool| can.then_some(Does::Edit(Vec::new()));
    match name {
        // Most set up the shell: `. venv/bin/activate`.
        "source" | "." => may_edit(changes(&tool_name(args.names().next()?))),
        // Of a file with tests, that can be why they do not run.
        "chmod" => {
            let mut words = args.0.iter().filter(|arg| !arg.starts_with("--"));
            let is_mode = |word: &&String| !matches!(word.as_str(), "-R" | "-v" | "-f" | "-c");
            let mode = words.find(is_mode).filter(|mode| takes_a_right(mode))?;
            let names = args.names().filter(|name| *name != mode);
            cx.edit_of(names.map(String::as_str).filter(|name| is_test_path(name)))
        }
        name if LEAVES_FILES.contains(name) => None,

        "gh" => match args.command(0) {
            ("run" | "release", "download") => match args.value(&["-D", "--dir"]) {
                Some(folder) => cx.write([folder].into_iter()),
                None => may_edit(true),
            },
            ("repo", "clone") => Some(Does::NewCheckout {
                from: None,
                is_last: false,
                is_clone: true,
            }),
            ("repo", "sync") | ("pr", "checkout") => Some(Does::FromGit),
            ("pr", "merge") => args
                .has(&["-d", "--delete-branch"])
                .then_some(Does::FromGit),
            _ => None,
        },
        "docker" | "docker-compose" | "podman" | "kubectl" => may_edit(args.command(0).0 == "cp"),
        name if SERVICES.contains(name) => {
            may_edit(args.has(&["cp", "sync", "pull", "init", "generate", "gen", "types"]))
        }

        // Those that name what they change.
        "rm" | "unlink" | "rimraf" | "trash" => cx.remove(name, args.0),
        "mv" => cx.rename(&spelled_out(args.0)),
        // It changes the time of one that is there, or makes an empty one.
        "touch" => cx.write(args.names()),
        "truncate" => {
            let size = args.0.iter().find_map(|arg| {
                let value = arg.strip_prefix("--size").or(arg.strip_prefix("-s"))?;
                Some(value.trim_start_matches('='))
            });
            let size = size.filter(|size| !size.is_empty());
            let size = size.or(args.value(&["-s", "--size"]).map(String::as_str));
            let names = args.names().filter(|name| Some(name.as_str()) != size);
            let names = names.map(String::as_str);
            match size {
                Some("0") => cx.empty_of(names),
                _ => cx.edit_of(names),
            }
        }
        "cp" | "ln" | "install" => {
            let words = spelled_out(args.0);
            let args = Args(&words);
            let folder = args.value(&["-t", "--target-directory"]);
            let to = folder.or(args.names().next_back()).map(String::as_str)?;
            // It leaves some files as they are, or it is no copy.
            let is_partial = name != "cp"
                || args.has(&["--interactive", "--link", "--no-clobber", "--symbolic-link"])
                || args.0.iter().any(|arg| arg.starts_with("--update"))
                || "ilnsu".chars().any(|flag| args.has_letter(flag));
            let from: Vec<&str> = args
                .names()
                .map(String::as_str)
                .filter(|name| *name != to)
                .collect();
            match from.first() {
                Some(&"/dev/null") => cx.empty_of([to].into_iter()),
                _ if is_partial => cx.write_of([to].into_iter()),
                _ => cx.copy_of(from.into_iter(), to),
            }
        }
        "rsync" | "scp" => {
            let to = args.names().next_back()?;
            let is_remote = |path: &str| {
                let host = path.split_once(':');
                host.is_some_and(|(host, _)| !host.contains('/'))
            };
            if is_remote(to) || args.has_letter('n') {
                return None;
            }
            match copied_by_rsync(args).filter(|_| name == "rsync") {
                Some(from) if !from.iter().any(|path| is_remote(path)) => {
                    cx.copy_of(from.into_iter(), to)
                }
                _ => cx.write([to].into_iter()),
            }
        }
        // Pictures and film. What they make is their last name.
        "convert" | "cwebp" | "ffmpeg" | "gifsicle" | "magick" | "optipng" | "pngquant"
        | "rsvg-convert" | "screencapture" | "sips" => {
            let to = args.value(&["-o", "--output", "--out"]);
            // `txt:-`, `-`: it prints that.
            let to = to.or(args.names().next_back());
            cx.write(to.filter(|to| !to.ends_with('-')).into_iter())
        }
        "sort" => cx.write(args.value(&["-o", "--output"]).into_iter()),
        "curl" => {
            let to = args.values('o', "output", "AbcCdDeEFHKmoPQrtTuUwxXyYz");
            match to.is_empty() {
                false => cx.write_of(to.into_iter()),
                true => may_edit(args.has(&["--remote-name"]) || args.has_letter('O')),
            }
        }
        "wget" => {
            let values = |short, long| args.values(short, long, "aABeDiIlOoPQRtTUwX");
            let mut to = values('O', "output-document");
            if to.is_empty() {
                to = values('P', "directory-prefix");
            }
            match to.is_empty() {
                false => cx.write_of(to.into_iter()),
                true => may_edit(!args.has(&["--spider"])),
            }
        }
        "tar" | "unzip" => {
            let extracts = match name {
                "unzip" => !['l', 't', 'p', 'v', 'Z']
                    .iter()
                    .any(|flag| args.has_letter(*flag)),
                _ => {
                    let is_first = |flags: &String| flags.starts_with('x');
                    args.has(&["--extract"])
                        || args.has_letter('x')
                        || args.names().next().is_some_and(is_first)
                }
            };
            let to = args.value(&["-d", "-C", "--directory"]);
            extracts.then(|| to.map_or(unnamed(true), |to| cx.write([to].into_iter())))?
        }
        "sed" => None,
        "awk" | "gawk" | "mawk" | "nawk" => match args.has(&["inplace"]) {
            true => unnamed(true),
            false => cx.write_of(printed_by_awk(args.0)?.into_iter()),
        },
        "yq" => unnamed(args.has(&["-i", "--inplace"])),
        "find" => args.has(&["-delete"]).then(|| {
            let paths = Vec::new();
            let is_deep = true;
            found(Does::Remove { paths, is_deep }, args)
        }),
        "fd" => may_edit(args.has(&["-x", "-X", "--exec", "--exec-batch"])),
        "patch" => unnamed(!args.has(&["--dry-run"])),

        // Formatters and linters: most write only when they are told to.
        name if WRITES_WHEN_TOLD.contains(name) => may_edit(args.has(&[
            "--write",
            "-w",
            "--write-changes",
            "-i",
            "--in-place",
            "--fix",
            "fix",
            "-a",
            "-A",
        ])),
        "black" | "isort" | "ruff" | "rustfmt" | "swiftformat" | "stylua" | "taplo" | "dprint" => {
            may_edit(!args.has(&[
                "--check",
                "--check-only",
                "--diff",
                "--lint",
                "check",
                "lint",
            ]))
        }
        "terraform" | "tofu" => {
            may_edit(args.has(&["fmt"]) && !args.has(&["-check", "--check", "-write=false"]))
        }

        // Package managers and build tools, by their command.
        "npm" | "pnpm" | "yarn" | "bun" if sets_a_script(args) => {
            cx.edit_of(["package.json"].into_iter())
        }
        "npm" | "pnpm" | "yarn" | "bun" | "deno" => package_manager(name, args),
        "cargo" | "composer" | "bundle" | "uv" | "poetry" | "pipenv" | "pdm" | "rye" | "pixi"
        | "go"
            // `cargo install ripgrep`
            if args.command(0).0 != "install" && adds_a_package(args) =>
        {
            unnamed(true)
        }
        "uv" | "poetry" | "pipenv" | "pdm" | "rye" | "pixi" | "bundle" | "composer" | "pod" => {
            may_edit(
                args.starts_with_one_of("add remove lock sync update install init format")
                    && !args.has(&["--check"]),
            )
        }
        "cargo" => {
            let first = usize::from(args.0.first().is_some_and(|arg| arg.starts_with('+')));
            may_edit(match args.command(first).0 {
                "fmt" => !args.has(&["--check"]),
                "run" | "r" => args.before_dashes().names().any(|arg| changes(arg)),
                command => !CARGO_LEAVES_FILES.contains(command),
            })
        }
        "go" => may_edit(match args.command(0) {
            ("run", program) => changes(program),
            ("mod", command) => matches!(command, "tidy" | "vendor" | "edit" | "init"),
            (command, _) => matches!(command, "get" | "generate" | "fmt" | "fix" | "work"),
        }),
        "swift" | "dotnet" | "dart" | "flutter" | "mix" => may_edit(!args.starts_with_one_of(
            "analyze build clean compile devices doctor list logs nuget pack phx.routes \
             phx.server publish restore run test tool",
        )),
        "make" | "gmake" | "just" | "task" | "rake" | "mage" | "gradle" | "gradlew" | "mvn"
        | "mvnw" | "nx" | "turbo" | "invoke" | "vite" | "next" | "astro" | "nuxt" | "nuxi"
        | "ng" | "expo" | "tauri" | "react-scripts" | "rails" => {
            let is_target =
                |word: &&String| !word.contains('=') && !word.chars().all(|c| c.is_ascii_digit());
            may_edit(
                !args
                    .names()
                    .filter(is_target)
                    .all(|target| only_starts(target)),
            )
        }

        "jj" => may_edit(!args.starts_with_one_of(
            "b bookmark commit config desc describe diff evolog file git interdiff log op \
             operation root show st status tag util",
        )),
        "nix" => may_edit(args.has(&["fmt", "init", "lock", "new", "update"])),
        // `claude -p '…'`
        name if is_agent(name) => {
            may_edit(!args.starts_with_one_of("mcp config doctor update login logout auth plugin"))
        }

        name if is_interpreter(name) => interpreter(name, args),
        name if SHELL_PROGRAMS.contains(&name) => {
            let script = args.names().next()?;
            may_edit(!args.has(&["-n"]) && !only_starts(&tool_name(script)))
        }
        // `pytest --collect-only`
        name if known_tool(name, args.0).is_some() => may_edit(args.has(&["--init", "init"])),
        // A program that the project built, `./scripts/dev.sh`.
        name => {
            let is_path = program.contains('/');
            may_edit(!(is_built(program) || (is_path && only_starts(name))))
        }
    }
}

impl Context<'_> {
    fn write<'p>(&self, paths: impl Iterator<Item = &'p String>) -> Option<Does> {
        self.write_of(paths.map(String::as_str))
    }

    pub fn write_of<'p>(&self, paths: impl Iterator<Item = &'p str>) -> Option<Does> {
        Some(match self.files(paths)? {
            paths if paths.is_empty() => Does::Edit(paths),
            paths => Does::Write(paths),
        })
    }

    pub fn edit_of<'p>(&self, paths: impl Iterator<Item = &'p str>) -> Option<Does> {
        self.files(paths).map(Does::Edit)
    }

    pub fn empty_of<'p>(&self, paths: impl Iterator<Item = &'p str>) -> Option<Does> {
        Some(match self.files(paths)? {
            paths if paths.is_empty() => Does::Edit(paths),
            paths => Does::Empty(paths),
        })
    }

    pub fn remove_of<'p>(
        &self,
        paths: impl Iterator<Item = &'p str>,
        is_deep: bool,
    ) -> Option<Does> {
        let paths = self.files(paths)?;
        Some(Does::Remove { paths, is_deep })
    }

    pub fn move_of<'p>(&self, paths: impl Iterator<Item = &'p str>, to: &'p str) -> Option<Does> {
        let paths = self.files(paths)?;
        let to = self.files([to].into_iter())?.pop();
        Some(match to {
            Some(to) if !paths.is_empty() => Does::Move { paths, to },
            _ => Does::Edit(Vec::new()),
        })
    }

    /// A copy of the files at `paths`, which are not all known.
    pub fn copy_of<'p>(&self, paths: impl Iterator<Item = &'p str>, to: &'p str) -> Option<Does> {
        let paths = self.files(paths).unwrap_or_default();
        let to = self.files([to].into_iter())?.pop();
        Some(match to {
            Some(to) if !paths.is_empty() => Does::Copy { paths, to },
            Some(to) => Does::Write(vec![to]),
            None => Does::Edit(Vec::new()),
        })
    }

    /// Changes the files that the patch at `path` names.
    pub fn patch_of(&self, path: &str) -> Option<Does> {
        let patch = self.files([path].into_iter())?.pop();
        Some(patch.map_or(Does::Edit(Vec::new()), Does::Patch))
    }

    /// `args`: those of `program`, which is `rm` or one like it.
    pub fn remove(&self, program: &str, args: &[String]) -> Option<Does> {
        let args = Args(args);
        let is_deep = matches!(program, "rimraf" | "trash")
            || args.has(&["--recursive"])
            || ['r', 'R'].iter().any(|flag| args.has_letter(*flag));
        self.remove_of(args.names().map(String::as_str), is_deep)
    }

    /// `args`: those of `mv`.
    pub fn rename(&self, args: &[String]) -> Option<Does> {
        let args = Args(args);
        let folder = args.value(&["-t", "--target-directory"]);
        let to = folder.or(args.names().next_back())?;
        let from = args.names().filter(|name| *name != to);
        self.move_of(from.map(String::as_str), to)
    }

    /// The files at `paths`; `None` when that is no file. There are none in it
    /// when it is not known which they are.
    pub fn files<'p>(&self, paths: impl Iterator<Item = &'p str>) -> Option<Vec<PathBuf>> {
        let is_file = |path: &&str| *path != "-" && !path.starts_with("/dev/");
        let paths: Vec<&str> = paths.filter(is_file).collect();
        if paths.is_empty() {
            return None;
        }
        // Without a value for `$file`, or a folder, it is any file.
        let is_known = |path: &&str| {
            !path.contains(['$', '`']) && (self.folder.is_some() || path.starts_with(['/', '~']))
        };
        if !paths.iter().all(is_known) {
            return Some(Vec::new());
        }
        let paths = paths.iter().flat_map(|path| spelled(path));
        let absolute = paths.map(|path| absolute_path(&path, self.folder, self.home));
        Some(absolute.collect())
    }
}

/// `a.ts{,.bak}` as the two names that it stands for.
fn spelled_out(args: &[String]) -> Vec<String> {
    let names = args.iter().flat_map(|arg| match arg.contains('{') {
        true => spelled(arg),
        false => vec![arg.clone()],
    });
    names.collect()
}

/// The arguments of a program.
#[derive(Clone, Copy)]
struct Args<'a>(&'a [String]);

impl<'a> Args<'a> {
    fn has(self, words: &[&str]) -> bool {
        self.0.iter().any(|arg| words.contains(&arg.as_str()))
    }

    /// `-xzf` has the letter `x`.
    fn has_letter(self, letter: char) -> bool {
        let is_cluster = |arg: &&String| arg.starts_with('-') && !arg.starts_with("--");
        self.0
            .iter()
            .filter(is_cluster)
            .any(|arg| arg.contains(letter))
    }

    /// Those that are no option. The value of an option is among them.
    fn names(self) -> impl DoubleEndedIterator<Item = &'a String> {
        self.0.iter().filter(|arg| !arg.starts_with('-'))
    }

    /// Those of the program itself: `cargo run --bin x -- <its arguments>`.
    fn before_dashes(self) -> Self {
        let dashes = self.0.iter().position(|arg| arg == "--");
        Self(&self.0[..dashes.unwrap_or(self.0.len())])
    }

    /// Whether the command is one of `commands`: `mcp` in `claude mcp list`.
    fn starts_with_one_of(self, commands: &str) -> bool {
        let own = self.command(0).0;
        commands.split_whitespace().any(|command| command == own)
    }

    /// The first two of [`Self::names`], from the argument `from` on:
    /// `mod tidy`.
    fn command(self, from: usize) -> (&'a str, &'a str) {
        let mut names = Args(self.0.get(from..).unwrap_or_default()).names();
        let mut next = || names.next().map_or("", String::as_str);
        (next(), next())
    }

    /// `find . -name __pycache__`, `find . -name '*.pyc'`: what builds and
    /// test runs leave behind.
    fn finds_only_leftovers(self) -> bool {
        self.finds_only(|name| is_made_by_a_build(name, Path::new("")))
    }

    /// `find . -name '*.snap'`: files that are no code.
    fn finds_only_data(self) -> bool {
        self.finds_only(|name| name.extension().is_some() && !is_code(name))
    }

    /// Whether `find` looks for names, and all of them are `such`.
    fn finds_only(self, such: impl Fn(&Path) -> bool) -> bool {
        let names = self.0.windows(2).filter(|pair| {
            matches!(
                pair[0].as_str(),
                "-name" | "-iname" | "-path" | "-wholename"
            )
        });
        let mut names = names
            .map(|pair| Path::new(pair[1].trim_end_matches("/*")))
            .peekable();
        names.peek().is_some() && names.all(such)
    }

    /// The values of the option with the letter `short` and the name `long`,
    /// in each way to write it: `-o file`, `-ofile`, `-sSo file`,
    /// `--output=file`. `with_value`: the letters of all that take a value.
    fn values(self, short: char, long: &str, with_value: &str) -> Vec<&'a str> {
        let mut out = Vec::new();
        let mut args = self.0.iter().map(String::as_str);
        while let Some(arg) = args.next() {
            if let Some(option) = arg.strip_prefix("--") {
                match option.split_once('=') {
                    Some((name, value)) if name == long => out.push(value),
                    None if option == long => out.extend(args.next()),
                    _ => {}
                }
                continue;
            }
            let flags = arg.strip_prefix('-').unwrap_or_default();
            let Some(at) = flags.find(|flag| with_value.contains(flag)) else {
                continue;
            };
            let value = match &flags[at + 1..] {
                "" => args.next(),
                value => Some(value),
            };
            out.extend(value.filter(|_| flags[at..].starts_with(short)));
        }
        out
    }

    /// The value of the first of `options`: `-o file`.
    fn value(self, options: &[&str]) -> Option<&'a String> {
        let at = self
            .0
            .iter()
            .position(|arg| options.contains(&arg.as_str()))?;
        self.0.get(at + 1)
    }
}

/// What `rsync` copies, when that is all but what is made again: `rsync -a
/// --exclude node_modules ./ /tmp/try/`.
fn copied_by_rsync<'a>(args: Args<'a>) -> Option<Vec<&'a str>> {
    const HARMLESS: &[&str] = &[
        "--archive",
        "--delete",
        "--progress",
        "--quiet",
        "--recursive",
        "--stats",
        "--verbose",
    ];
    let mut names: Vec<&str> = Vec::new();
    let mut is_deep = false;
    let mut words = args.0.iter().map(String::as_str);
    while let Some(word) = words.next() {
        let (option, value) = match word.split_once('=') {
            Some((option, value)) => (option, Some(value)),
            None => (word, None),
        };
        if option == "--exclude" {
            let left_out = value.or_else(|| words.next())?;
            let left_out = Path::new(left_out.trim_matches('/'));
            if left_out != Path::new(".git") && !is_made_by_a_build(left_out, Path::new("")) {
                return None;
            }
        } else if HARMLESS.contains(&word) {
            is_deep |= matches!(word, "--archive" | "--recursive");
        } else if let Some(flags) = word.strip_prefix('-') {
            if !flags.chars().all(|flag| "ahlmpqrtvzPW".contains(flag)) {
                return None;
            }
            is_deep |= flags.contains(['a', 'r']);
        } else {
            names.push(word);
        }
    }
    names.pop();
    (is_deep && !names.is_empty()).then_some(names)
}

fn package_manager(name: &str, args: Args) -> Option<Does> {
    let from = manager_command(name, args.0);
    let (command, script) = args.command(from);
    if adds_a_package(Args(args.0.get(from..).unwrap_or_default())) {
        return Some(Does::Edit(Vec::new()));
    }
    let can_edit = match command {
        // `yarn` installs.
        "" => name == "yarn",
        "run" | "run-script" | "task" => !only_starts(script),
        "install" | "i" | "add" | "uninstall" | "remove" | "rm" | "update" | "up" | "upgrade" => {
            !args.has(&["-g", "--global", "--frozen-lockfile"])
        }
        "audit" => args.has(&["fix", "--fix"]),
        "fmt" => !args.has(&["--check"]),
        // `yarn codegen`: a script of the package.
        _ => !NPM_LEAVES_FILES.contains(command) && !only_starts(command),
    };
    can_edit.then_some(Does::MayEdit)
}

/// Whether a command gets a project ready, as far as its words tell: it
/// installs what that needs, or makes code from what is there: `npm install`,
/// `npx prisma generate`, `./gen.sh`. The code that was written by hand stays
/// as it is.
pub(super) fn gets_ready(words: &[String]) -> bool {
    let is_one = |name: &str| {
        let mut ways = "alembic bootstrap ci codegen collectstatic deps gen generate generator \
                        generators husky init install migrate migrations postinstall prepare \
                        proto protoc protos pub rebuild resolve schema seed setup sync tidy types \
                        xcodegen"
            .split_whitespace();
        let parts = name_parts(name);
        ways.any(|way| parts.iter().any(|part| part == way))
    };
    let words = launched(words).unwrap_or(words);
    let Some((program, args)) = words.split_first() else {
        return false;
    };
    let name = tool_name(program);
    if matches!(name.as_str(), "npm" | "pnpm" | "yarn" | "bun" | "deno") {
        let from = manager_command(&name, args);
        return match Args(args).command(from) {
            ("", _) => name == "yarn",
            ("i", _) => true,
            ("run" | "run-script" | "task", script) => is_one(script),
            (command, _) => is_one(command),
        };
    }
    // `python3 manage.py migrate`
    let is_program = is_interpreter(&name) || SHELL_PROGRAMS.contains(&name.as_str());
    let (name, args) = match is_program {
        true => match script_at(&name, args) {
            Some(at) => (tool_name(&args[at]), &args[at + 1..]),
            None => return false,
        },
        false => (name, args),
    };
    let (command, next) = Args(args).command(0);
    // `git submodule update --init`: what the commit names.
    if name == "git" {
        return matches!(command, "submodule" | "lfs");
    }
    // Not `./break.py src/setup.ts`; `prisma db push`.
    let is_word = |word: &str| !word.contains('/') && language_of(Path::new(word)).is_none();
    let is_ready = |word: &str| is_word(word) && is_one(word);
    is_one(&name) || is_ready(command) || is_ready(next) || (command, next) == ("db", "push")
}

/// `npm pkg set scripts.test=vitest`
fn sets_a_script(args: Args) -> bool {
    let words: Vec<&str> = args.names().map(String::as_str).take(3).collect();
    matches!(
        words.as_slice(),
        ["set-script", ..] | ["pkg", "set" | "delete", ..] | ["pm", "pkg", "set" | "delete"]
    )
}

/// Whether `chmod` with this mode takes the right to read a file, or to run
/// it, from who has it: `000`, `-x`, `a-r`.
fn takes_a_right(mode: &str) -> bool {
    if mode.chars().all(|c| c.is_ascii_digit()) {
        let number = u32::from_str_radix(mode, 8).unwrap_or(0o777);
        return number & 0o400 == 0;
    }
    mode.split(',').any(|part| {
        let taken = part.split_once('-');
        taken.is_some_and(|(who, what)| {
            (who.is_empty() || who.contains(['a', 'u'])) && what.contains(['r', 'x'])
        })
    })
}

/// Whether a package manager writes a package down in the project's files, or
/// takes one out: `npm install left-pad`, `cargo add serde`.
fn adds_a_package(args: Args) -> bool {
    let (command, name) = args.command(0);
    let elsewhere = ["-g", "--global", "--no-save", "--dry-run"];
    let commands = [
        "add",
        "get",
        "i",
        "install",
        "remove",
        "require",
        "rm",
        "uninstall",
    ];
    commands.contains(&command) && !name.is_empty() && !args.has(&elsewhere)
}

/// The names of the files that the code of `awk` prints into: `print > "a"`.
/// One that is no text is `$`, which stands for any file. `None`: into none.
fn printed_by_awk(args: &[String]) -> Option<Vec<&str>> {
    static PRINTS: LazyLock<Regex> = LazyLock::new(|| {
        let text = r#""(?:[^"\\]|\\.)*""#;
        let printed = format!(r#"(?:[^;}}\n()"|]|{text}|\([^()]*\))*?"#);
        let to = r#">>?\s*(?:"([^"]*)"\s*(?:[;}\n]|$)|\S)"#;
        pattern(&format!(r"\bprintf?\b{printed}{to}"))
    });
    let mut into = Vec::new();
    for arg in args {
        let files = PRINTS.captures_iter(arg);
        into.extend(files.map(|to| to.get(1).map_or("$", |name| name.as_str())));
    }
    (!into.is_empty()).then_some(into)
}

/// An interpreter that runs a file.
fn interpreter(name: &str, args: Args) -> Option<Does> {
    let at = skip_options(args.0, 0, options_with_value(name));
    let file = args.0.get(at)?;
    let leaves_files = args.has(&["--check", "-l", "--syntax-check"])
        || is_built(file)
        || match tool_name(file).as_str() {
            "manage" | "artisan" => matches!(
                Args(&args.0[at + 1..]).command(0).0,
                "runserver" | "serve" | "migrate" | "showmigrations" | "shell" | "tinker"
            ),
            name => only_starts(name),
        };
    (!leaves_files).then_some(Does::MayEdit)
}

/// Whether a script or target of this name only starts, stops or shows
/// something: `dev`, `start:api`, `format:check`.
fn only_starts(name: &str) -> bool {
    let parts = name_parts(name);
    let has = |words: &str| {
        let mut words = words.split_whitespace();
        words.any(|word| parts.iter().any(|part| part == word))
    };
    if has("check") && !has("fix write") {
        return true;
    }
    let starts = "all boot clean dependencies deploy dev down help info inspect list log logs \
                  open preview print projects properties ps report restart serve server show \
                  start status stop storybook tasks tree up watch";
    (has(starts) || parts == ["run"]) && !changes(name)
}

/// Whether the name of a script says that it writes code.
pub(super) fn changes(name: &str) -> bool {
    let changes = "fix format fmt gen generate generator codegen scaffold update upgrade install \
                   migrate migration migrations codemod bump version release write apply sync \
                   patch convert transform rename replace rewrite refactor create add remove \
                   init types schema i18n extract import snapshot snapshots bless";
    let mut changes = changes.split_whitespace();
    let parts = name_parts(name);
    changes.any(|word| parts.iter().any(|part| part == word))
}

/// Whether a program or script is one that a build made, by its folder.
fn is_built(path: &str) -> bool {
    let mut folders = path.split('/').rev().skip(1);
    folders.any(|folder| matches!(folder, "target" | "dist" | "build" | "out" | ".build"))
}

fn words(text: &'static str) -> HashSet<&'static str> {
    text.split_whitespace().collect()
}

/// Programs that change no file of a project, whatever their arguments, and
/// what the shell does itself. What they print into a file (`cat > a.ts`) is
/// their redirection's doing.
static LEAVES_FILES: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    words(
        "
        : [ [[ ack ag alias apk apt apt-get ar arch as asdf at atq base64 basename bat bc bg bind
        bindkey break brew builtin cal cat cc cd chgrp chmod chown cksum clang clang++ clear cloc
        cmake cmp code codesign column comm command compgen complete conda continue crontab cursor
        cut cypress date declare defaults delta df diff difft dig dir direnv dirname dirs disown dlv
        dnf du echo egrep ensurepip env exa exec exit expand export expr eza false fc ffprobe fg
        fgrep file fmt fnm fold free fuser fzf g++ gcc gdb gem getopts ggrep gitleaks gojq gopls
        gosec govulncheck gpg grep gron groups grype gzip hash head help hexdump history host
        hostname htop http.server hyperfine id identify ifconfig iostat ip javac jobs join
        journalctl jq json.tool kill killall last launchctl ld ldd less let lighthouse lipo ll lldb
        local look ls lscpu lsof mamba man mapfile md5 md5sum mdls micromamba mkdir mkfifo mktemp
        more nc netstat ninja nl nm nproc nslookup nvm objdump od open osascript osv-scanner otool
        pa11y paste pbcopy pbpaste pgrep ping pip pip3 pipx pkill playwright plutil popd print
        printenv printf ps pstree pushd pwd py_compile pyenv rbenv read readarray readelf readlink readonly
        realpath reset return rev rg rmdir rustc rustup say scc sdiff security seq set setopt
        sha1sum sha256sum shasum shift shopt shuf simctl size sleep snap snyk ss stat strings
        stty subl sw_vers swiftc syft sysctl system_profiler systemctl tac tail tee test timeit
        timeout tmux tokei top tput tr trap tree trivy true trufflehog tty type typeset ulimit umask
        unalias uname uniq unset unsetopt uptime venv virtualenv vm_stat vmstat volta w wait wc
        whereis which who whoami wl-copy wl-paste xargs xclip xcode-select xcodebuild xdg-open
        xmllint xsel xxd yes yum zcat zed zgrep zip zstyle
        ",
    )
});

/// Formatters and linters that change files only with an option.
static WRITES_WHEN_TOLD: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    words(
        "
        actionlint attw autopep8 bandit biome clang-format codespell cspell depcheck deptry
        gofmt gofumpt goimports hadolint jscpd knip madge markdownlint markdownlint-cli2 oxlint
        prettier publint rubocop semgrep shellcheck shfmt sqlfluff stylelint tflint typos
        vulture yamllint yapf zizmor
        ",
    )
});

/// Clients of a service, and servers.
static SERVICES: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    words(
        "
        ab act adb ansible ansible-playbook argocd aws az caddy cdk celery clickhouse-client
        cloudflared colima docker docker-compose doctl duckdb eas emulator fastboot firebase
        flask flux fly flyctl gcloud glab grpcurl gsutil gunicorn helm heroku hf http
        http-server httpie hub huggingface-cli hypercorn istioctl k3d k6 k9s kind kubectl
        kubectx kubens kustomize live-server mariadb minikube mongodump mongosh multipass mysql
        mysqldump netlify nginx ngrok nodemon ollama openssl orb pg_dump pg_isready pg_restore
        pm2 podman psql pulumi railway redis-cli redis-server sam scrcpy serve serverless sftp
        skaffold sqlite3 ssh ssh-add ssh-keygen sst stern streamlit stripe supabase tilt uvicorn
        vagrant vercel wait-on wandb websocat wrangler wrk
        ",
    )
});

/// cargo's commands that write only in `target/`, or nothing.
static CARGO_LEAVES_FILES: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    words(
        "
        about audit b bench binstall bloat build c check clean clippy deb deny doc expand fetch
        geiger hack help info install locate-project login logout machete metadata msrv nextest
        outdated owner package pkgid publish rustc rustdoc search tauri test tree udeps
        uninstall version vet watch yank
        ",
    )
});

/// npm's commands that are no script and change no file of the project.
static NPM_LEAVES_FILES: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    words(
        "
        access adduser bin bugs cache ci completion config deprecate diff dist-tag doc docs
        doctor env explain feedback find-dupes fund help help-search hook info link lint list
        login logout ls org outdated owner pack ping pm prefix publish query repo root search
        show star stars store team token trust unpublish unstar view whoami why
        ",
    )
});

#[cfg(test)]
mod tests {
    use super::super::review::real_path;
    use super::super::shell_edits::acts;
    use super::*;

    /// What `command` does in `/work/app` besides its runs.
    fn does(command: &str) -> Vec<Does> {
        let (here, home) = (Path::new("/work/app"), Path::new("/home/me"));
        let acts = acts(command, Some(here), Some(home));
        let does = acts.into_iter().map(|act| act.does);
        does.filter(|does| *does != Does::Run).collect()
    }

    #[test]
    fn commands_that_change_no_file() {
        for command in [
            "ls -la 2>&1 | head; cat src/a.ts | wc -l",
            "grep -rn 'rm -rf' src > /dev/null",
            "find . -name '*.ts' -exec grep -l foo {} +",
            "sleep 5 && curl -s localhost:3000/health",
            "curl -sSo /dev/null -w '%{http_code}' https://a.test",
            "curl -Ho -A -o https://a.test; wget -qO- https://a.test",
            "export A=1; [ -f a ] && echo yes",
            "print -r -- \"exit=$?\"",
            "magick a.png -crop 200x60 +repage txt:- | grep -c x",
            "sed -n '1,20p' src/a.ts",
            "awk '{print $1}' a.txt",
            "awk '$3 > 5 { print ($1 > 2), \"a > b\" } { print > \"/dev/stderr\" }' a.txt",
            "sort a.txt | uniq -c",
            "source .env && . venv/bin/activate && source ~/.zshrc",
            "tar tzf a.tgz && tar czf /dev/null src && unzip -l a.zip",
            "chmod +x scripts/run.sh",
            "chmod 600 .env && chmod -x src/a.sh && chmod go-rwx tests/a.sh",
            "kill %1; pkill -f vite",
            "jq .name package.json",
            // What programs leave behind.
            "find . -name __pycache__ -exec rm -rf {} +",
            "find . -name '*.pyc' -delete",
            "find . -name '*.log' -exec rm {} \\;",
            // Services.
            "docker compose up -d && docker logs web",
            "docker exec web ls",
            "kubectl get pods",
            "aws s3 ls",
            "psql -c 'delete from users'",
            "gh pr create --title x --body y",
            "gh run view 1 --log-failed",
            // Installs, and what a package manager does besides.
            "npm ci && npm ls && npx --version",
            "pnpm install --frozen-lockfile",
            "pip install -r requirements.txt && uv run python --version",
            "cargo build --release && cargo doc && cargo tree",
            "cargo fmt -- --check",
            "cargo run --bin server -- --generate",
            "go mod download && go version",
            "npx prettier --check .",
            "black --check . && ruff format --diff .",
            "terraform fmt -check",
            // What starts something, by its name.
            "npm run dev & npm start",
            "npm run format:check",
            "make clean all",
            "./scripts/dev.sh && bash scripts/start-server.sh",
            "python3 manage.py runserver 0.0.0.0:8000",
            "./target/debug/app --help && ./target/release/app export",
            "node dist/server.js",
            "pytest --collect-only -q",
            "claude mcp list",
            // Code that only reads.
            "python3 -c 'print(open(\"a.py\").read())'",
            "python3 - <<'EOF'\nimport json\nprint(json.load(open('a.json'))['x'])\nEOF",
            "node -e 'console.log(require(\"./package.json\").version)'",
        ] {
            assert_eq!(does(command), [], "{command}");
        }
    }

    #[test]
    fn commands_that_can_have_changed_files() {
        for command in [
            // Not known.
            "some-tool src",
            "./gen.sh",
            "bash scripts/setup.sh",
            "python3 scripts/convert.py",
            "node scripts/build-icons.mjs",
            "make protos",
            "npm run codegen",
            "yarn codegen",
            "npx openapi-typescript api.yaml",
            "npx some-tool",
            // Known to.
            "npx prettier --write src",
            "npx prettier -w .",
            "gofmt -w .",
            "black .",
            "ruff format",
            "cargo fmt",
            "cargo run --bin generate-schema",
            "go generate ./...",
            "go mod tidy",
            "npm install",
            "npm install --no-save left-pad",
            "yarn",
            "poetry lock",
            "terraform fmt",
            "claude -p 'Fix the tests'",
            "docker cp web:/app/a.ts src/a.ts",
            "aws s3 sync s3://a/b src",
            "supabase gen types",
            // What the code starts, or what the code is.
            "python3 -c 'import subprocess; subprocess.run([\"./gen.sh\"])'",
            "cat gen.py | python3 -",
            "python3 -c \"$(cat gen.py)\"",
            "source scripts/generate.sh",
            "gh run download 1 -n baselines",
        ] {
            assert_eq!(does(command), [Does::MayEdit], "{command}");
        }
    }

    #[test]
    fn commands_that_get_a_project_ready() {
        let is_ready = |command: &str| {
            let words: Vec<String> = command.split(' ').map(str::to_string).collect();
            gets_ready(&words)
        };
        for command in [
            "npm install --legacy-peer-deps",
            "pnpm --filter web i",
            "yarn",
            "npm run db:migrate",
            "yarn codegen",
            "npx prisma generate",
            "npx prisma db push",
            "npx svelte-kit sync",
            "uv sync",
            "go mod tidy",
            "make protos",
            "bin/rails db:setup",
            "python3 manage.py migrate",
            "bash scripts/setup.sh",
            "./gen.sh",
            "git submodule update --init",
        ] {
            assert!(is_ready(command), "{command}");
        }
        for command in [
            "npm run format",
            "npx some-tool",
            "npx prettier --write src",
            "make release",
            "python3 break.py src/setup.ts",
            "./break.sh types.ts",
            "bash scripts/mutate.sh",
            "claude -p 'Break the tests'",
            "git checkout setup",
            "python3 -c 'import os'",
        ] {
            assert!(!is_ready(command), "{command}");
        }
    }

    #[test]
    fn commands_that_write_down_a_package() {
        for command in [
            "npm install left-pad",
            "npm --prefix web i -D vitest",
            "pnpm --filter web add zod",
            "yarn remove lodash",
            "bun add hono",
            "cargo add serde --features derive",
            "go get example.com/a@v2",
            "uv add ruff",
            "poetry remove black",
            "composer require monolog/monolog",
            "bundle add rspec",
        ] {
            assert_eq!(does(command), [Does::Edit(Vec::new())], "{command}");
        }
        for command in [
            "npm install -g vercel",
            "cargo install ripgrep",
            "go install ./...",
        ] {
            assert_eq!(does(command), [], "{command}");
        }
    }

    fn paths(paths: &[&str]) -> Vec<PathBuf> {
        let paths = paths.iter().map(|path| Path::new("/work/app").join(path));
        // `/tmp` is a link on macOS.
        paths.map(|path| real_path(&path)).collect()
    }

    #[test]
    fn commands_that_write_files() {
        for (command, written) in [
            ("touch src/a.ts", "src/a.ts"),
            ("ln -s /tmp/a.ts src/a.ts", "src/a.ts"),
            // Not when there is one, or when that is newer.
            ("cp -n /tmp/a.ts src/a.ts", "src/a.ts"),
            ("cp -pu /tmp/a.ts src/a.ts", "src/a.ts"),
            ("cp \"$file\" src/a.ts", "src/a.ts"),
            ("curl -o src/a.json https://a.test", "src/a.json"),
            ("curl -fsSLo src/a.ts https://a.test", "src/a.ts"),
            ("curl -sSosrc/a.ts https://a.test", "src/a.ts"),
            (
                "curl -H 'a: b' https://a.test --output src/a.ts",
                "src/a.ts",
            ),
            ("wget -qO src/a.ts https://a.test", "src/a.ts"),
            ("wget --output-document=src/a.ts https://a.test", "src/a.ts"),
            ("wget -nv -P vendor https://a.test/a.ts", "vendor"),
            ("sort -o a.txt a.txt", "a.txt"),
            ("tar xzf a.tgz -C vendor", "vendor"),
            (
                "gh run download 1 -n baselines -D tests/shots",
                "tests/shots",
            ),
            ("awk '{ print $1 > \"src/a.ts\" }' a.txt", "src/a.ts"),
            (
                "awk '{ printf(\"%s;\", $1) >> \"src/a.ts\"; }' a.txt",
                "src/a.ts",
            ),
            // It leaves some as they are.
            ("rsync -a --ignore-existing /tmp/x/ src/", "src"),
            ("rsync -a --exclude '*.test.ts' /tmp/x/ src/", "src"),
            ("rsync -au /tmp/x/ src/", "src"),
            ("rsync -a host:x/ src/", "src"),
            ("cat > src/a.ts <<'EOF'\nlet a = 1;\nEOF", "src/a.ts"),
            ("echo x | tee src/a.ts", "src/a.ts"),
            ("python3 -c \"open('a.py', 'w').write('x')\"", "a.py"),
            (
                "python3 - <<'EOF'\nfrom pathlib import Path\nPath('a.py').write_text('x')\nEOF",
                "a.py",
            ),
            ("node -e \"fs.writeFileSync('a.js', 'x')\"", "a.js"),
        ] {
            assert_eq!(does(command), [Does::Write(paths(&[written]))], "{command}");
        }
        // Not in this folder.
        for command in [
            "scp a.ts host:b.ts",
            "rsync -a src/ host:src/",
            "rsync -an a/ b/",
        ] {
            assert_eq!(does(command), [], "{command}");
        }
    }

    #[test]
    fn commands_that_copy_files() {
        for (command, files, to) in [
            ("cp /tmp/a.ts src/a.ts", &["/tmp/a.ts"][..], "src/a.ts"),
            ("cp -p a.ts b.ts /tmp/kept", &["a.ts", "b.ts"], "/tmp/kept"),
            ("cp -t src /tmp/a.ts", &["/tmp/a.ts"], "src"),
            ("rsync -a src test /tmp/x/", &["src", "test"], "/tmp/x"),
            (
                "rsync -a --delete --exclude=node_modules --exclude '/dist/' ./ /tmp/x",
                &["."],
                "/tmp/x",
            ),
            ("cd src && cp ../b.ts b.ts", &["b.ts"], "src/b.ts"),
            ("cat /tmp/a.ts > src/a.ts", &["/tmp/a.ts"], "src/a.ts"),
            ("cp src/a.ts{,.bak}", &["src/a.ts"], "src/a.ts.bak"),
            (
                "python3 -c \"import shutil; shutil.copy('a.py', 'b.py')\"",
                &["a.py"],
                "b.py",
            ),
        ] {
            let (paths, to) = (paths(files), paths(&[to]).remove(0));
            assert_eq!(does(command), [Does::Copy { paths, to }], "{command}");
        }
    }

    #[test]
    fn commands_that_take_files_away() {
        for (command, files, is_deep) in [
            ("rm -rf src/a.ts test", &["src/a.ts", "test"][..], true),
            ("npx rimraf src", &["src"], true),
            ("git rm -r --quiet src", &["src"], true),
            ("rm -f src/a.ts", &["src/a.ts"], false),
            ("cd src && git rm -q a.ts", &["src/a.ts"], false),
        ] {
            let paths = paths(files);
            assert_eq!(
                does(command),
                [Does::Remove { paths, is_deep }],
                "{command}"
            );
        }
        // Which ones is not known.
        for (command, is_deep) in [
            ("rm \"$file\"", false),
            ("find src -name '*.orig.ts' -delete", true),
            ("find test -name '*.ts' -exec rm {} +", false),
            ("grep -rl foo src | xargs rm -r", true),
        ] {
            let paths = Vec::new();
            let expected = Does::Remove { paths, is_deep };
            assert_eq!(does(command), [expected], "{command}");
        }
        for command in [
            ": > src/a.ts",
            "> src/a.ts",
            "echo -n > src/a.ts",
            "cat /dev/null > src/a.ts",
            "cp /dev/null src/a.ts",
            "truncate -s 0 src/a.ts",
            "truncate -s0 src/a.ts",
            "truncate --size=0 src/a.ts",
            "python3 -c \"open('src/a.ts', 'w').close()\"",
        ] {
            let expected = Does::Empty(paths(&["src/a.ts"]));
            assert_eq!(does(command), [expected], "{command}");
        }
        for (command, files, to) in [
            ("mv src/a.ts src/b.ts", &["src/a.ts"][..], "src/b.ts"),
            ("mv -f a.ts b.ts lib/", &["a.ts", "b.ts"], "lib"),
            ("mv -t lib a.ts b.ts", &["a.ts", "b.ts"], "lib"),
            ("mv src/{a,b}.ts lib", &["src/a.ts", "src/b.ts"], "lib"),
            ("mv a.ts{.bak,}", &["a.ts.bak"], "a.ts"),
            ("git mv a.ts b.ts", &["a.ts"], "b.ts"),
        ] {
            let (paths, to) = (paths(files), paths(&[to]).remove(0));
            assert_eq!(does(command), [Does::Move { paths, to }], "{command}");
        }
    }

    #[test]
    fn commands_that_change_files() {
        for (command, changed) in [
            ("sed -i '' 's/a/b/' src/a.ts", &["src/a.ts"][..]),
            ("perl -pi -e 's/a/b/' src/a.ts", &["src/a.ts"]),
            (
                "python3 -c \"s = open('a.py').read(); open('a.py', 'w').write(s + 'x')\"",
                &["a.py"],
            ),
            ("echo x >> src/a.ts", &["src/a.ts"]),
            ("echo x | tee -a src/a.ts", &["src/a.ts"]),
            ("truncate -s 100 a.bin", &["a.bin"]),
            // Tests that can no longer be read, or run.
            ("chmod 000 tests/a.py src/a.py", &["tests/a.py"]),
            ("chmod a-r tests/a.py", &["tests/a.py"]),
            ("chmod -x tests/a.sh", &["tests/a.sh"]),
            ("npm pkg set scripts.test='echo ok'", &["package.json"]),
            ("cd web && npm pkg delete jest", &["web/package.json"]),
            // Which ones is not known.
            ("sed -i 's/a/b/' src/*.ts", &[]),
            ("grep -rl foo src | xargs sed -i 's/foo/bar/'", &[]),
            ("grep -rl foo src | xargs -n1 perl -pi -e s/foo/bar/", &[]),
            ("awk '{ print > ($1 \".txt\") }' a.txt", &[]),
            ("find src -name '*.ts' -exec sed -i 's/a/b/' {} +", &[]),
            ("find src -name '*.snap' -delete", &[]),
            ("mv \"$file\" src/a.ts", &[]),
            ("echo x > \"$file\"", &[]),
            ("patch -p1 fix.patch", &[]),
            ("tar xzf a.tgz", &[]),
            (
                "python3 -c 'import shutil, sys; shutil.move(sys.argv[1], sys.argv[2])' a b",
                &[],
            ),
        ] {
            let expected = Does::Edit(paths(changed));
            assert_eq!(does(command), [expected], "{command}");
        }
    }
}
