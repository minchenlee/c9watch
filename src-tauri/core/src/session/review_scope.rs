//! Which tests a run asks for, and whether a later run asked for them too,
//! for the review card ([`super::review_work`]).
//!
//! `npm test` fails and `npm test -- src/login.test.ts` passes: that is less
//! than what failed. `cd web && npm test` fails and `cd api && npm test`
//! passes: those are other tests. The words of the commands are all there is
//! to go by, and for Cargo the manifests on disk.
//!
//! That a run tested what an earlier one did ([`Relation::Covers`]) is said
//! only when it is the same command, or one that is documented to do more:
//! without the names or the filter, with more of the packages. All else must
//! be equal: the folder, the versions, the variables, and each option that a
//! result can depend on. If not, the words do not tell ([`Relation::Maybe`]).
//!
//! What an option says is in [`super::review_options`], what starts a run in
//! [`super::review_launchers`], and which files a name stands for in
//! [`super::review_names`].

use super::command_files::is_open;
use super::review::{absolute_path, is_inside, CheckKind};
use super::review_launchers::{
    folders_on_path, language_of as version_of, launch, split_version, TOOL,
};
use super::review_names::{beside_tests, can_share, holds, names_in, spelled, words_of};
use super::review_options::{
    manager_meaning, meaning, Meaning, Means, ENVIRONMENT, LISTED, PATH, RULE, TARGET,
};
use super::review_places::Manifest;
use super::review_runners::{
    is_interpreter, is_test_file, known_tool, manager_command, name_kind, name_parts, past_options,
    run_in, tool_name,
};
use super::shell::{is_assignment, Segment, SHELL_PROGRAMS};
use super::test_output::Runner;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
pub(super) use test_sets::TestSet;
pub(super) use usual_tests::Usual;

/// What one run asks for.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Scope {
    pub kind: CheckKind,
    runner: Runner,
    /// `cargo test`; for a script of a package, `script test:unit`.
    tool: Vec<String>,
    /// Files, folders and names of tests; none for all of them.
    names: Vec<String>,
    /// It was given its own folder: `pytest .`
    is_for_all_here: bool,
    /// What it runs without names.
    usual: Usual,
    /// What its options choose, by the kind of choice: `login` as a `name`
    /// for `-k login`. A test runs when each kind chooses it.
    only: BTreeMap<String, BTreeSet<String>>,
    packages: Packages,
    /// Its other options, with their values: those that leave tests out,
    /// those with which more run or fail, those with which less fails, those
    /// that a result can depend on, and those that make it another run. One
    /// that says nothing about that is in none of them.
    left_out: BTreeSet<String>,
    more: BTreeSet<String>,
    less: BTreeSet<String>,
    settings: BTreeSet<String>,
    other: BTreeSet<String>,
    /// What it runs with, by what that is the version of: `python`.
    with: BTreeMap<&'static str, String>,
    /// Its words name something that the record does not tell: `pytest
    /// $FILES`. That can be something else each time.
    is_open: bool,
    /// What it runs can be older than the files are. That of a container is
    /// not said here.
    pub old: Option<Old>,
    /// The language of the code that it is about. `None`: any.
    pub language: Option<&'static str>,
    /// Where it runs. `None`: not known.
    folder: Option<PathBuf>,
}

/// The packages of a workspace whose tests run.
#[derive(Debug, Clone, PartialEq)]
enum Packages {
    /// The one that the folder is in. `None`: it is not known which one, or
    /// whether that is all of them.
    Default(Option<String>),
    Named(BTreeSet<String>),
    All,
}

/// Why a run can have tested the code as it was before the last changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Old {
    /// It ran a program that can have been built before, or be a script that
    /// builds what it runs: `./unit_tests`.
    Program,
    /// It ran what was built before: `dotnet test --no-build`, `ctest`.
    Build,
    /// It ran in a container, and the command does not say that the files of
    /// the folder are in it: `docker run app npm test`.
    Container,
}

/// What a run says about one before it, from the least to the most.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Relation {
    /// It runs other tests.
    Other,
    /// It runs some of the same.
    Narrower,
    /// It is not known whether it runs the same, or in the same way.
    Maybe,
    /// It runs all of them, in the same way.
    Covers,
}

/// What a run tested of the code around a file, when that is not all.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Part {
    /// This package, and the file is in another one.
    Package(String),
    /// The packages of the workspace, and the file is in none of them.
    Packages,
    /// What a script or a target of this name runs: `test:unit`.
    Script(String),
    /// What was chosen, by a name or an option.
    Chosen,
}

/// The first word of [`Scope::tool`] for a script of a package.
const SCRIPT: &str = "script";

/// Runs the jobs of GitHub workflows on this machine: all, or one.
const ACT: &str = "act";

// ── Reading a command ───────────────────────────────────────────────

impl Scope {
    /// Of the run that `segment` is, in `folder`. `around`: what the
    /// commands around it say about it. `manifest`: see
    /// [`super::review_places::Places::manifest`].
    pub fn of(
        segment: &Segment,
        around: &[Meaning],
        folder: Option<PathBuf>,
        manifest: impl Fn(&Path) -> Manifest,
    ) -> Option<Self> {
        let words = words_of(segment);
        let found = run_in(&words)?;
        let launch = launch(&words)?;
        let mut scope = Self {
            kind: found.kind,
            runner: found.runner,
            tool: Vec::new(),
            names: Vec::new(),
            is_for_all_here: false,
            usual: Usual::default(),
            only: BTreeMap::new(),
            packages: Packages::Default(None),
            left_out: BTreeSet::new(),
            more: BTreeSet::new(),
            less: BTreeSet::new(),
            settings: BTreeSet::new(),
            other: BTreeSet::new(),
            with: BTreeMap::new(),
            is_open: false,
            old: None,
            language: None,
            folder,
        };
        let (program, args) = launch.program.split_first()?;
        let name = tool_name(program);
        if matches!(name.as_str(), "npm" | "pnpm" | "yarn" | "bun") {
            scope.read_script(&name, args)?;
        } else {
            scope.read_tool(&name, launch.program)?;
        }
        if launch.is_given_files {
            // `xargs -I{} pytest {}`
            scope.names.retain(|name| name != "{}");
        }
        for said in around.iter().chain(&launch.says) {
            scope.add_option(said.clone());
        }
        scope.old = scope.runs_what_is_built(launch.program);
        // `pytest $(git diff --name-only)`, or too many names to spell out.
        let is_any_open = scope.words().any(|word| is_open(word));
        let has_many = |name: &String| name.contains('{') && name.contains(',');
        scope.is_open = is_any_open || scope.names.iter().any(has_many);
        scope.language = language(scope.runner, &scope.tool[0]);
        scope.fill_in(manifest);
        Some(scope)
    }

    /// When it runs what was built before it, and does not build that itself,
    /// how sure that is. `words`: its program and the arguments.
    fn runs_what_is_built(&self, words: &[String]) -> Option<Old> {
        const OPTIONS: &[&str] = &[
            "--no-build",
            "--no-compile",
            "--no-rebuild",
            "--skip-build",
            "surefire:test",
            "test-without-building",
        ];
        let has = |options: &[&str]| words.iter().any(|word| options.contains(&word.as_str()));
        let extension = |path: &str| {
            let extension = Path::new(path).extension();
            extension.map(|extension| extension.to_string_lossy().to_string())
        };
        let (program, name) = (&words[0], tool_name(&words[0]));
        let is_known = is_interpreter(&name)
            || SHELL_PROGRAMS.contains(&name.as_str())
            || known_tool(&name, &words[1..]).is_some();
        let is_program = !is_known
            && program.contains('/')
            && matches!(
                extension(program).as_deref(),
                None | Some("test" | "out" | "exe" | "bin")
            );
        let folder = self.folder.as_deref().unwrap_or(Path::new(""));
        let own = Path::new(program);
        let own = own.strip_prefix(folder).unwrap_or(own);
        let script = self.tool.first().filter(|script| script.contains('/'));
        let mut names = self.names.iter().chain(script);
        // In a folder that CMake made, these run ctest and build nothing.
        let is_target = matches!(name.as_str(), "make" | "gmake" | "ninja" | "cmake")
            && self.tool.last().is_some_and(|target| target == "test")
            && is_of_builds(folder.file_name());
        if has(OPTIONS)
            || (self.runner == Runner::Ctest && !has(&["--build-and-test"]))
            || is_target
            || (is_program && own.iter().any(|part| is_of_builds(Some(part))))
            || (!is_program && names.any(|name| self.is_output(name)))
        {
            Some(Old::Build)
        } else {
            is_program.then_some(Old::Program)
        }
    }

    /// Whether `name` is what was built, or in a folder of that: `dist`,
    /// `build/test/a.js`. For a tool that takes the files as they are, it can
    /// be the name of a test.
    fn is_output(&self, name: &str) -> bool {
        use Runner as R;
        let path = Path::new(name);
        let is_built = match path.extension().and_then(OsStr::to_str) {
            None => true,
            Some(extension) => {
                name.contains('/') && ["js", "mjs", "cjs", "xctest"].contains(&extension)
            }
        };
        let is_of_tool = matches!(
            self.runner,
            R::Tap | R::Mocha | R::Ava | R::Counted | R::Script
        );
        is_of_tool && is_built && is_of_builds(path.iter().next())
    }

    /// All that its command says about it.
    fn words(&self) -> impl Iterator<Item = &String> {
        let options = [
            &self.left_out,
            &self.more,
            &self.less,
            &self.settings,
            &self.other,
        ];
        let options = options.into_iter().flatten();
        let packages = match &self.packages {
            Packages::Named(names) => Some(names),
            _ => None,
        };
        let words = self.tool.iter().chain(&self.names).chain(options);
        words
            .chain(packages.into_iter().flatten())
            .chain(self.only.values().flatten())
            .chain(self.with.values())
    }

    /// The arguments of a package manager: a script of the package, or a tool
    /// that it installed.
    fn read_script(&mut self, manager: &str, args: &[String]) -> Option<()> {
        let at = manager_command(manager, args);
        let is_run = matches!(args.get(at)?.as_str(), "run" | "run-script");
        let script = match is_run {
            true => past_options(manager, args, at + 1),
            false => at,
        };
        let (name, rest) = args.get(script..)?.split_first()?;
        let is_tool = name_kind(name) != Some(CheckKind::Test)
            && matches!(known_tool(&tool_name(name), rest), Some(Some(_)));
        let tool = match name.as_str() {
            "test" if manager == "bun" && !is_run => vec!["bun".to_string(), name.clone()],
            "t" | "tst" => vec![SCRIPT.to_string(), "test".to_string()],
            _ if is_tool => vec![tool_name(name)],
            _ => vec![SCRIPT.to_string(), name.clone()],
        };
        let of_manager = |word: &str| Some(manager_meaning(manager, word));
        self.read(&args[..at], of_manager);
        self.read(&args[(at + 1).min(script)..script], of_manager);

        let runner = self.runner;
        let of_tool = |word: &str| {
            word.starts_with('-')
                .then(|| meaning(runner, &tool[0], word))
        };
        let of_either = |word: &str| {
            let of_tool = of_tool(word)?;
            let known = manager_meaning(manager, word);
            Some(match known.means {
                Means::Unknown => of_tool,
                _ => known,
            })
        };
        // In `npm test --workspace web -- -t login`, npm takes what is before
        // the dashes for itself.
        let own = match rest.iter().position(|word| word == "--") {
            _ if manager != "npm" => 0,
            dashes => dashes.unwrap_or(rest.len()),
        };
        let mut words = self.read(&rest[..own], of_either);
        words.extend(self.read(&rest[own..], of_tool));
        self.tool = tool;
        self.add_words(&words);
        Some(())
    }

    /// `words`: a program with its arguments.
    fn read_tool(&mut self, name: &str, words: &[String]) -> Option<()> {
        // The words up to the one that makes it a run of this kind.
        let is_run = |end: &usize| run_in(&words[..*end]).is_some_and(|run| run.kind == self.kind);
        let end = (1..=words.len()).find(is_run)?;
        let runner = self.runner;
        let of_tool = |word: &str| {
            let is_option = word.starts_with(['-', '+']);
            is_option.then(|| meaning(runner, name, word))
        };
        let mut words_before = self.read(&words[1..end], of_tool);
        // `make lint test`: the last one makes it a test run.
        let command = words_before.split_off(match is_by_target(name) {
            true => words_before.len().saturating_sub(1),
            false => 0,
        });
        let program = match name {
            "py.test" => "pytest",
            "gotestsum" => "go",
            "gmake" => "make",
            "mvnw" | "mvnd" => "mvn",
            "gradlew" => "gradle",
            _ if known_tool(name, &words[1..]).is_some() => name,
            // `bash scripts/test.sh` is `./scripts/test.sh`.
            _ if is_interpreter(name) || SHELL_PROGRAMS.contains(&name) => "",
            _ => words[0].trim_start_matches("./"),
        };
        let mut tool = vec![program];
        tool.extend((name == "gotestsum").then_some("test"));
        for word in command {
            // `:app:test` of Gradle, `web:test` of Nx
            let (project, word) = match (program, word.rsplit_once(':')) {
                ("gradle" | "nx", Some((project, task))) => (project, task),
                _ => ("", word),
            };
            self.add_package(&project.trim_matches(':').replace(':', "/"));
            tool.push(match (program, word) {
                ("cargo", "t") => "test",
                ("cargo", "b") => "build",
                ("cargo", "c") => "check",
                _ => word.trim_start_matches("./"),
            });
        }
        tool.retain(|word| !matches!(*word, "" | "run"));
        if tool.is_empty() {
            // `node --test`
            tool.push(name);
        }
        self.tool = tool.into_iter().map(str::to_string).collect();
        if name == ACT {
            // `act -j test`
            let is_option = |word: &&String| matches!(word.as_str(), "-j" | "--job");
            let job = words.iter().skip_while(|word| !is_option(word)).nth(1);
            self.tool.extend(job.cloned());
        }
        if runner == Runner::Script && is_test_file(&self.tool[0]) {
            // `python tests/test_login.py`
            self.add_name(&self.tool[0].clone());
        }
        self.add_words(&words_before);
        let rest = self.read(&words[end..], of_tool);
        self.add_words(&rest);
        Some(())
    }

    /// Reads the options in `words` with `meaning`, which gives `None` for a
    /// word that is no option. Returns those.
    fn read<'a>(
        &mut self,
        words: &'a [String],
        meaning: impl Fn(&str) -> Option<Meaning>,
    ) -> Vec<&'a str> {
        let is_number = |word: &str| word.parse::<f64>().is_ok();
        let mut others = Vec::new();
        let words = words.iter().map(String::as_str);
        let mut words = words.filter(|word| *word != "--").peekable();
        while let Some(word) = words.next() {
            let Some(mut option) = meaning(word) else {
                others.push(word);
                continue;
            };
            let value = words.next_if(|next| {
                if option.has_next {
                    // `-Xswiftc -warnings-as-errors`
                    !next.starts_with('-') || is_number(next) || word.starts_with("-X")
                } else {
                    // `--coverage false`, `--color always`, `--bail 1`
                    let is_idle = matches!(option.means, Means::Nothing | Means::Setting);
                    let is_switch = matches!(*next, "true" | "false");
                    let is_value = is_number(next) || SWITCHES.contains(next);
                    option.value.is_none() && (is_switch || (is_idle && is_value))
                }
            });
            if let Some(value) = value {
                // `-p no:django` is another option than `-p`.
                let of_value = meaning(&format!("{word}={value}"));
                let of_value = of_value.filter(|of_value| of_value.means != Means::Unknown);
                if let Some(of_value) = of_value.filter(|_| option.has_next) {
                    option.means = of_value.means;
                }
                // It can be a test as well.
                if option.means == Means::Unknown && value.contains(['/', '.', ':']) {
                    others.push(value);
                }
                option.value = Some(value.to_string());
            }
            self.add_option(option);
        }
        others
    }

    fn add_option(&mut self, option: Meaning) {
        self.settings.extend(option.after);
        let (name, value) = (option.option, option.value.unwrap_or_default());
        let value = match name.as_str() {
            // Which simulator it is says nothing.
            "-destination" => {
                let mut parts = value.split(',');
                let platform = parts.find(|part| part.starts_with("platform="));
                platform.unwrap_or_default().to_string()
            }
            _ => value,
        };
        let text = format!("{name} {value}").trim_end().to_string();
        match option.means {
            Means::Nothing => {}
            // `--coverage=false`
            Means::More | Means::LeavesOut | Means::Less if value == "false" => {}
            Means::Only(PATH) => self.add_name(&value),
            Means::Only(kind) => {
                // `--test login` and `--lib`, but `login` for `-k login`
                let value = if kind == TARGET { text } else { value };
                let chosen = self.only.entry(kind.to_string()).or_default();
                chosen.extend(spelled(&value));
            }
            Means::Package => self.add_package(&value),
            Means::AllPackages => {
                if !matches!(self.packages, Packages::Named(_)) {
                    self.packages = Packages::All;
                }
            }
            Means::LeavesOut => {
                self.left_out.insert(text);
            }
            Means::More => {
                self.more.insert(text);
            }
            Means::Less => {
                self.less.insert(text);
            }
            Means::Setting => {
                self.settings.insert(text);
            }
            Means::With(kind) => self.add_version(kind, value),
            Means::Needs => self.add_need(&value),
            Means::Sets if value.is_empty() => self.add_variable(&name),
            Means::Sets => self.add_variable(&value),
            Means::Other | Means::Unknown | Means::Program | Means::Text => {
                self.other.insert(text);
            }
        }
    }

    fn add_version(&mut self, of: &'static str, value: String) {
        let is_folder = matches!(of, ENVIRONMENT | PATH);
        if !(is_folder && self.is_own_environment(&value)) {
            // `v18` is `18`.
            let value = match value.strip_prefix('v') {
                Some(number) if number.starts_with(|c: char| c.is_ascii_digit()) => number,
                _ => &value,
            };
            self.with.insert(of, value.to_string());
        }
    }

    /// Whether the environment at `path` is the one of the project: `.venv`
    /// in the folder of the run or in one around it.
    fn is_own_environment(&self, path: &str) -> bool {
        let Some(folder) = self.folder.as_deref() else {
            return false;
        };
        let path = absolute_path(path, Some(folder), None);
        let (Some(name), Some(parent)) = (path.file_name(), path.parent()) else {
            return false;
        };
        let mut usual = [".venv", "venv", ".env", "env"].iter();
        usual.any(|usual| name == *usual) && folder.starts_with(parent)
    }

    /// Whether all in `PYTHONPATH=src:.` is in the folder of the run.
    fn is_own_path(&self, value: &str) -> bool {
        value.split(':').all(|part| {
            let is_inside = || {
                let folder = self.folder.as_deref();
                folder.is_some_and(|folder| Path::new(part).starts_with(folder))
            };
            let is_from_here = part.strip_prefix("$PWD").is_some_and(|rest| {
                rest.is_empty() || (rest.starts_with('/') && !rest.contains(".."))
            });
            let is_name = !part.starts_with(['/', '~', '$']) && !part.contains("..");
            part == "$PYTHONPATH" || is_from_here || is_name || is_inside()
        })
    }

    /// A package that it runs with: `node@18`, `vitest`, `django==5.0`.
    fn add_need(&mut self, package: &str) {
        let (name, version) = split_version(package);
        let tool = self.tool[0].as_str();
        // `npx -p @playwright/test playwright test`
        let is_tool = last_part(name) == tool || name.trim_start_matches('@').starts_with(tool);
        let of = version_of(name).or(is_tool.then_some(TOOL));
        match (of, version) {
            (Some(of), Some(version)) => self.add_version(of, version.to_string()),
            (Some(_), None) => {}
            (None, Some(_)) => {
                self.other.insert(package.to_string());
            }
            (None, None) => {
                self.more.insert(package.to_string());
            }
        }
    }

    /// `web`, `./packages/web...`, `core,app`, `!api`
    fn add_package(&mut self, names: &str) {
        for name in names.split(',') {
            let is_out = name.starts_with('!');
            let name = name.trim_matches(['!', '{', '}', '^', '.', ':', '/']);
            if name.is_empty() {
                continue;
            }
            if is_out {
                self.left_out.insert(format!("!{name}"));
            } else if let Packages::Named(names) = &mut self.packages {
                names.insert(name.to_string());
            } else {
                self.packages = Packages::Named(BTreeSet::from([name.to_string()]));
            }
        }
    }

    /// The words that are no options.
    fn add_words(&mut self, words: &[&str]) {
        let program = self.tool[0].clone();
        let is_command = |name: &str| self.tool.iter().any(|word| word == name);
        let is_of_many = is_command("run-many") || is_command("affected");
        for &word in words {
            let is_setting = matches!(self.runner, Runner::Dotnet | Runner::DotnetBuild)
                && word.starts_with('/')
                && word.contains(':');
            if says_nothing(self.runner, word) {
                continue;
            } else if is_assignment(word) {
                self.add_variable(word);
            } else if is_setting || (program == "nx" && is_of_many) {
                self.other.insert(word.to_string());
            } else if program == "nx" {
                self.add_package(word);
            } else if is_by_target(&program) && (program != "just" || name_kind(word).is_some()) {
                self.more.insert(word.to_string());
            } else {
                // `./scripts/test.sh staging`: that can be anything.
                let is_script = self.runner == Runner::Script && program != SCRIPT;
                if is_script && !word.contains(['/', '.', ':']) {
                    self.other.insert(word.to_string());
                }
                self.add_name(word);
            }
        }
    }

    /// `NAME=value`, for the program or its Makefile.
    fn add_variable(&mut self, word: &str) {
        let (name, value) = word.split_once('=').unwrap_or((word, ""));
        let name = name.trim_end_matches('+');
        let of = match name {
            "PATH" => PATH,
            "VIRTUAL_ENV" | "UV_PROJECT_ENVIRONMENT" | "CONDA_DEFAULT_ENV" => ENVIRONMENT,
            "UV_PYTHON" | "PYENV_VERSION" => "python",
            "NODE_VERSION" => "node",
            "RBENV_VERSION" => "ruby",
            "RUSTUP_TOOLCHAIN" => "rust",
            "GOTOOLCHAIN" => "go",
            "JAVA_HOME" => "java",
            "DEVELOPER_DIR" => "xcode",
            _ => "",
        };
        if !of.is_empty() {
            let version = match of {
                PATH => folders_on_path(value),
                _ => value.to_string(),
            };
            if !version.is_empty() {
                self.add_version(of, version);
            }
            return;
        }
        let has_only = |options: &str| {
            let mut words = value.split_ascii_whitespace();
            let is_listed = |option: &str| {
                let name = option.split('=').next().unwrap_or(option);
                options.split_ascii_whitespace().any(|own| own == name)
            };
            words.all(is_listed)
        };
        match (name, value) {
            ("CI", "" | "0" | "false") => return,
            // A tool can be stricter then.
            ("CI", _) => {
                self.more.insert(CI.to_string());
                return;
            }
            ("NODE_OPTIONS", _) if has_only(IDLE_NODE_OPTIONS) => return,
            ("NODE_OPTIONS", _) if has_only(LENIENT_NODE_OPTIONS) => {
                self.less.insert(word.to_string());
                return;
            }
            // What fails without them can pass.
            ("RUST_TEST_THREADS", "1") | ("NODE_ENV", "test") => {
                self.less.insert(word.to_string());
                return;
            }
            _ => {}
        }
        let is_in = |names: &str| {
            let mut names = names.split_ascii_whitespace();
            names.any(|known| match known.strip_suffix('*') {
                Some(start) => name.starts_with(start),
                None => name == known,
            })
        };
        if is_in(IDLE_VARIABLES) || (name == "PYTHONPATH" && self.is_own_path(value)) {
            return;
        }
        if is_in(SETTING_VARIABLES) {
            self.settings.insert(word.to_string());
            return;
        }
        // `make test TEST=login`
        let is_target = self.tool.first().is_some_and(|tool| is_by_target(tool));
        let mut parts = name_parts(name).into_iter();
        if is_target
            && self.runner == Runner::Script
            && parts.any(|part| CHOOSING_VARIABLES.contains(&part.as_str()))
        {
            let chosen = self.only.entry(name.to_string()).or_default();
            chosen.insert(word.to_string());
        } else {
            self.other.insert(word.to_string());
        }
    }

    /// A file, a folder or the name of a test.
    fn add_name(&mut self, word: &str) {
        let name = word.trim_start_matches("./").trim_end_matches('/');
        let mut names = match self.runner {
            _ if self.is_go() => spelled(if name.is_empty() { "." } else { name }),
            Runner::Unittest => spelled(name),
            _ => names_in(name.trim_end_matches("...")),
        };
        if self.runner == Runner::Unittest {
            // `python -m unittest tests.test_login`
            for name in &mut names {
                *name = name.trim_end_matches(".py").replace('.', "/");
            }
        }
        for name in names {
            let is_solution = name.ends_with(".sln") || name.ends_with(".slnx");
            let is_here = name == "." && !self.is_go();
            self.is_for_all_here |= is_here;
            let is_all = matches!(name.as_str(), "" | "all") || is_here;
            if !is_all && !is_solution && !self.names.contains(&name) {
                self.names.push(name);
            }
        }
    }

    /// What runs when the command does not say which tests or packages.
    fn fill_in(&mut self, manifest: impl Fn(&Path) -> Manifest) {
        use Runner as R;
        let is_default = matches!(self.packages, Packages::Default(_));
        if matches!(self.runner, R::CargoTest | R::Nextest | R::CargoBuild) {
            let folder = self.folder.as_deref();
            match folder.map_or(Manifest::Unknown, manifest) {
                Manifest::Alone => self.packages = Packages::All,
                Manifest::Workspace if is_default => self.packages = Packages::All,
                Manifest::Package(name) if is_default => {
                    self.packages = Packages::Default(Some(name));
                }
                _ => {}
            }
        }
        let is_of_many = self.runner == R::Nx && self.tool.iter().any(|word| word == "run-many");
        if is_default && (is_of_many || matches!(self.runner, R::Maven | R::Gradle | R::Turbo)) {
            self.packages = Packages::All;
        }
        if self.names.is_empty() && self.is_go() {
            let is_deep = self.runner == R::Golangci;
            self.names
                .push(if is_deep { "..." } else { "." }.to_string());
        }
    }

    /// Whether its names are Go packages: `./web/...`.
    fn is_go(&self) -> bool {
        matches!(self.runner, Runner::Go | Runner::GoBuild | Runner::Golangci)
    }
}

/// Whether the words of a tool are what it runs, one after the other: `make
/// lint test`.
fn is_by_target(tool: &str) -> bool {
    [
        "make",
        "gmake",
        "ninja",
        "meson",
        "just",
        "task",
        "rake",
        "mage",
        "gulp",
        "grunt",
        "mvn",
        "mvnw",
        "gradle",
        "gradlew",
        "turbo",
        "xcodebuild",
        "concurrently",
        "npm-run-all",
        "npm-run-all2",
        "run-s",
        "run-p",
    ]
    .contains(&tool)
}

/// A word that does not say which tests run: `run` in `vitest run`.
fn says_nothing(runner: Runner, word: &str) -> bool {
    use Runner as R;
    word == "run"
        || match runner {
            R::Maven | R::Gradle => matches!(word, "clean" | "cleanTest"),
            R::Xcode | R::XcodeBuild => matches!(word, "clean" | "build"),
            R::Ruff => word == "check",
            R::Unittest => word == "discover",
            _ => false,
        }
}

/// Values of options that need none.
const SWITCHES: &[&str] = &["always", "never", "auto", "yes", "no", "on", "off"];

/// A run where `CI` is set, in [`Scope::more`].
const CI: &str = "CI";

/// Variables that the result does not depend on: how it is shown, and where
/// tools keep what they built or downloaded. With `*`, all that start so.
const IDLE_VARIABLES: &str = "\
    FORCE_COLOR NO_COLOR CLICOLOR* COLORTERM VERBOSE V Q RUST_BACKTRACE RUSTC_WRAPPER SCCACHE_* \
    CARGO_TARGET_DIR CARGO_TERM_* CARGO_INCREMENTAL CARGO_BUILD_JOBS CARGO_NET_* \
    NODE_NO_WARNINGS NPM_CONFIG_CACHE npm_config_cache NPM_CONFIG_LOGLEVEL npm_config_loglevel \
    NPM_CONFIG_UPDATE_NOTIFIER npm_config_update_notifier NPM_CONFIG_YES npm_config_yes \
    NPM_CONFIG_FUND npm_config_fund NPM_CONFIG_AUDIT npm_config_audit HUSKY VITE_CJS_* \
    PLAYWRIGHT_HTML_OPEN DO_NOT_TRACK TURBO_TELEMETRY_DISABLED NEXT_TELEMETRY_DISABLED \
    PYTHONUNBUFFERED PYTHONDONTWRITEBYTECODE UV_CACHE_DIR UV_NO_PROGRESS PIP_CACHE_DIR \
    PIP_DISABLE_PIP_VERSION_CHECK PIP_NO_INPUT GOCACHE GOMODCACHE DOTNET_CLI_TELEMETRY_OPTOUT \
    DOTNET_NOLOGO CLANG_MODULE_CACHE_PATH SWIFTPM_MODULECACHE_OVERRIDE \
    COMPILER_INDEX_STORE_ENABLE";

/// Variables that it can depend on, and that do not say which tests run.
const SETTING_VARIABLES: &str = "\
    TERM COLUMNS LINES HOME USER SHELL PWD TMPDIR TEMP TMP DISPLAY EDITOR DEBUG J JOBS LOG_LEVEL \
    XDG_* RUST_LOG RUST_TEST_THREADS CARGO_HOME RUSTUP_HOME NPM_CONFIG_* npm_config_* YARN_* \
    PNPM_HOME VOLTA_HOME BUN_INSTALL NVM_DIR DENO_DIR COREPACK_* ELECTRON_* PUPPETEER_* \
    PLAYWRIGHT_BROWSERS_PATH NX_DAEMON PYTHONPATH PYENV_ROOT UV_* PIP_* RBENV_ROOT GOTMPDIR \
    GOPATH GOPROXY GOROOT GRADLE_OPTS GRADLE_USER_HOME MAVEN_OPTS ANDROID_HOME ANDROID_SDK_ROOT \
    DOTNET_* CODE_SIGN* DEVELOPMENT_TEAM ONLY_ACTIVE_ARCH";

/// The options in `NODE_OPTIONS` that say nothing about the tests.
const IDLE_NODE_OPTIONS: &str = "\
    --no-warnings --disable-warning --no-deprecation --trace-warnings --trace-deprecation \
    --trace-uncaught --enable-source-maps --stack-trace-limit --inspect --inspect-brk";

/// And those that a run which failed can need.
const LENIENT_NODE_OPTIONS: &str = "\
    --max-old-space-size --max_old_space_size --max-semi-space-size --experimental-vm-modules \
    --experimental-strip-types --no-warnings --enable-source-maps";

/// Parts of the name of a variable that a Makefile chooses the tests by.
const CHOOSING_VARIABLES: &[&str] = &[
    "test", "tests", "t", "spec", "suite", "file", "files", "filter", "only", "run", "match",
    "pattern", "grep", "name", "k", "pkg", "package", "packages", "module",
];

// ── Comparing two runs ──────────────────────────────────────────────

impl Scope {
    /// What this run, which came later, says about `failed`.
    pub fn rerun_of(&self, failed: &Self) -> Relation {
        let relation = self.by_its_tests(failed);
        match relation {
            Relation::Covers if !self.is_as_strict_as(failed) => Relation::Maybe,
            relation => relation,
        }
    }

    /// Whether a test that failed in `failed` cannot pass here for how it
    /// runs.
    fn is_as_strict_as(&self, failed: &Self) -> bool {
        self.with == failed.with
            && self.settings == failed.settings
            && self.other == failed.other
            && failed.more.is_subset(&self.more)
            && self.less.is_subset(&failed.less)
            && !self.is_open
            && !failed.is_open
    }

    /// [`Self::rerun_of`], by which tests run.
    fn by_its_tests(&self, failed: &Self) -> Relation {
        if self.language.is_some() && failed.language.is_some() && self.language != failed.language
        {
            return Relation::Other;
        }
        if self.kind != failed.kind {
            return self.rerun_of_check(failed);
        }
        let is_same_tool = self.tool == failed.tool || self.goes_on_after(failed);
        if self.folder.is_some() && self.folder == failed.folder {
            return if is_same_tool {
                self.compared_to(failed)
            } else {
                self.other_tool_than(failed)
            };
        }
        match (&self.folder, &failed.folder) {
            // `cd api && npm test` does not run what is in `web`.
            (Some(own), Some(other))
                if self.language.is_some()
                    && !own.starts_with(other)
                    && !other.starts_with(own) =>
            {
                Relation::Other
            }
            _ => Relation::Maybe,
        }
    }

    /// Tests that pass, after a check that failed: `cargo test` builds what
    /// `cargo build` does.
    fn rerun_of_check(&self, failed: &Self) -> Relation {
        let is_build = matches!(
            failed.runner,
            Runner::CargoBuild | Runner::GoBuild | Runner::DotnetBuild | Runner::XcodeBuild
        ) || (failed.runner == Runner::Build && failed.tool[0] == "swift");
        let is_lint = failed
            .tool
            .iter()
            .any(|word| matches!(word.as_str(), "clippy" | "vet" | "staticcheck"));
        let mut own = self.clone();
        if failed.runner == Runner::CargoBuild {
            // `cargo test login` builds all tests.
            own.names.clear();
        }
        if self.kind == CheckKind::Test
            && is_build
            && !is_lint
            && self.tool[0] == failed.tool[0]
            && self.folder.is_some()
            && self.folder == failed.folder
            && own.chooses_all_of(failed)
        {
            Relation::Covers
        } else {
            Relation::Other
        }
    }

    /// Whether its tool does all that the one of `earlier` does: `mvn verify`
    /// runs the tests that `mvn test` runs.
    fn goes_on_after(&self, earlier: &Self) -> bool {
        const STEPS: &[(&str, &[&str])] = &[
            (
                "mvn",
                &[
                    "compile",
                    "test-compile",
                    "test",
                    "package",
                    "integration-test",
                    "verify",
                    "install",
                ],
            ),
            ("gradle", &["test", "check", "build"]),
            ("cargo", &["check", "build"]),
            ("cargo", &["check", "clippy"]),
        ];
        let ([tool, own], [other, before]) = (&self.tool[..], &earlier.tool[..]) else {
            return false;
        };
        // `testDebugUnitTest` is a part of `test`.
        let is_variant = before.starts_with("test") && before.ends_with("UnitTest");
        if tool == "gradle" && tool == other && own == "test" && is_variant {
            return true;
        }
        let step = |steps: &[&str], word: &String| steps.iter().position(|step| step == word);
        tool == other
            && STEPS.iter().any(|(name, steps)| {
                name == tool && step(steps, before).is_some_and(|at| step(steps, own) > Some(at))
            })
    }

    /// With the same tool in the same folder.
    fn compared_to(&self, failed: &Self) -> Relation {
        if self.chooses_all_of(failed) && self.leaves_nothing_out_of(failed) {
            Relation::Covers
        } else if self.is_open || failed.is_open {
            Relation::Maybe
        } else if self.is_part_of(failed) {
            Relation::Narrower
        } else if self.is_apart_from(failed) {
            Relation::Other
        } else {
            Relation::Maybe
        }
    }

    /// Whether a project cannot make this run, which by its words chooses all
    /// that `failed` does, leave out some of it.
    fn leaves_nothing_out_of(&self, failed: &Self) -> bool {
        let marks = failed.only.keys();
        let mut marks = marks.filter(|kind| MARKS.contains(&kind.as_str()));
        // `npm test --workspaces` does not run the tests of the root.
        let is_without_root =
            self.is_without_its_root().is_some() && matches!(failed.packages, Packages::Default(_));
        // Mocha runs what is in `test` itself, and not in the folders there.
        let is_flat = self.runner == Runner::Mocha && !self.more.contains("--recursive");
        let is_in = |inner: &String| {
            let folder = inner.rsplit_once('/').map(|(folder, _)| folder);
            let is_it = |name: &String| name == inner || Some(name.as_str()) == folder;
            self.names
                .iter()
                .any(|name| name.contains('*') || is_it(name))
        };
        marks.all(|kind| self.only.contains_key(kind))
            && !is_without_root
            && (!is_flat || failed.names.iter().all(is_in))
            && failed.told().iter().all(|name| self.finds(name))
            // `pytest .`, and then `pytest`, which looks only in `tests`.
            && (!failed.told().is_empty() || self.told().is_empty())
    }

    /// Whether it surely runs only some of what `failed` does.
    fn is_part_of(&self, failed: &Self) -> bool {
        let mut more = self.more.iter().filter(|more| *more != CI);
        if !failed.chooses_all_of(self)
            || !more.all(|more| failed.more.contains(more))
            || !self.other.is_subset(&failed.other)
        {
            return false;
        }
        // `pytest tests`, and `cargo test` without its manifest, can be all.
        let is_usual = |name: &String| !self.is_go() && beside_tests(name) == Path::new("");
        let at_most = Self {
            names: match self.names.iter().all(is_usual) {
                true => Vec::new(),
                false => self.names.clone(),
            },
            packages: match &self.packages {
                Packages::Default(None) => Packages::All,
                packages => packages.clone(),
            },
            ..self.clone()
        };
        !at_most.chooses_all_of(failed)
    }

    /// Whether the tests that `other`, of the same tool in the same folder,
    /// chooses are in this run too.
    fn chooses_all_of(&self, other: &Self) -> bool {
        self.left_out.is_subset(&other.left_out)
            && self.packages.hold(&other.packages)
            // The rules of a check are in place of its usual ones.
            && self.only.contains_key(RULE) == other.only.contains_key(RULE)
            && self.only.iter().all(|(kind, own)| {
                other.only.get(kind).is_some_and(|others| {
                    let is_held =
                        |inner: &String| own.iter().any(|value| option_holds(kind, value, inner));
                    others.iter().all(is_held)
                })
            })
            && (self.names.is_empty()
                || !other.told().is_empty()
                    && other
                        .told()
                        .iter()
                        .all(|inner| self.names.iter().any(|name| self.holds(name, inner))))
    }

    /// Whether the name of a file, folder or test, given to this run, holds
    /// another.
    fn holds(&self, name: &str, inner: &str) -> bool {
        use Runner as R;
        if self.is_go() {
            // `./web/...` is all that is in `web`, and `./web` one package.
            let Some(folder) = name.strip_suffix("...") else {
                return name == inner;
            };
            let (folder, inner) = (folder.trim_end_matches('/'), inner.trim_end_matches("..."));
            return Path::new(inner).starts_with(folder);
        }
        // These run all whose name has it somewhere.
        let is_part = matches!(
            self.runner,
            R::CargoTest | R::Nextest | R::Vitest | R::Jest | R::Bun | R::Playwright
        );
        holds(name, inner) || (is_part && inner.contains(name))
    }

    /// Whether the two choose in the same way, and choose others. `pytest -k
    /// login` can run what is in `tests/login.py`.
    fn is_apart_from(&self, other: &Self) -> bool {
        // The names of tests are not all that decides: `login` and
        // `login_fails`.
        let has_paths = self.runner == Runner::Pytest || self.is_go();
        let are_alike = |a: &str, b: &str| a.contains(b) || b.contains(a);
        self.packages.are_apart_from(&other.packages)
            || are_apart(&self.names, &other.names, |a, b| {
                self.holds(a, b)
                    || self.holds(b, a)
                    || can_share(a, b)
                    || (!has_paths && are_alike(a, b))
            })
            || self.only.iter().any(|(kind, own)| {
                let others = other.only.get(kind);
                others.is_some_and(|others| {
                    are_apart(own, others, |a, b| match kind.as_str() {
                        TARGET => option_holds(kind, a, b) || option_holds(kind, b, a),
                        _ => are_alike(a, b),
                    })
                })
            })
    }

    /// With another tool in the same folder.
    fn other_tool_than(&self, failed: &Self) -> Relation {
        let is_all = self
            .names
            .iter()
            .all(|name| beside_tests(name) == Path::new(""))
            && self.only.is_empty()
            && self.left_out.is_empty()
            && !matches!(self.packages, Packages::Named(_));
        let has_all_of = |scope: &Self, other: &Self| {
            other.more.is_subset(&scope.more) && other.other.is_subset(&scope.other)
        };
        match (self.suite(), failed.suite()) {
            // `npx vitest run src/a.test.ts` runs some of what `npm test`
            // does. The other way round it is not known: the script can
            // start something else.
            (None, Some(Suite::All))
                if !is_all && self.is_of_units() && has_all_of(failed, self) =>
            {
                Relation::Narrower
            }
            // `test:e2e` and `test:unit`
            (Some(Suite::Named(own)), Some(Suite::Named(other))) if own != other => Relation::Other,
            (None, None) if !self.is_kin_of(failed) => Relation::Other,
            // `cargo test login`, after `cargo nextest run`.
            (None, None) if failed.runner == Runner::Nextest => {
                self.compared_to(failed).min(Relation::Maybe)
            }
            _ => Relation::Maybe,
        }
    }

    /// Whether two known tools can run the same tests.
    fn is_kin_of(&self, other: &Self) -> bool {
        use Runner as R;
        let families: [&[R]; 4] = [
            &[R::Pytest, R::Unittest, R::Tox],
            &[R::CargoTest, R::Nextest],
            &[R::Swift, R::Xcode],
            &[R::Gradle, R::Maven, R::Turbo, R::Nx],
        ];
        self.runner == other.runner
            || families
                .iter()
                .any(|kin| kin.contains(&self.runner) && kin.contains(&other.runner))
    }

    /// The tool whose tests it runs. `None`: a script or a target can start
    /// any.
    pub fn known_tool(&self) -> Option<Runner> {
        Some(self.runner).filter(|runner| runner.has_own_tests())
    }

    /// Whether it starts the same script or target.
    pub fn is_same_script(&self, other: &Self) -> bool {
        self.known_tool().is_none() && self.tool == other.tool
    }

    /// Whether it starts the same script or target with the same words: `act -j
    /// lint` is not `act -j test`.
    pub fn is_same_check(&self, other: &Self) -> bool {
        self.is_same_script(other)
            && self.names == other.names
            && self.only == other.only
            && self.left_out == other.left_out
            && self.more == other.more
            && self.less == other.less
            && self.settings == other.settings
            && self.other == other.other
    }

    /// Whether it starts a script that runs all tests, by its name: `npm test`.
    pub fn is_script_for_all(&self) -> bool {
        self.known_tool().is_none() && self.named_parts().iter().all(|part| part == "unit")
    }

    /// Whether it runs, by its words, all tests of the folder that `other` ran
    /// in: nothing in them chooses some.
    pub fn is_for_all_around(&self, other: &Self) -> bool {
        let is_whole = self.names.is_empty()
            && self.only.is_empty()
            && self.left_out.is_empty()
            && self.named_parts().is_empty()
            && matches!(self.packages, Packages::All | Packages::Default(None));
        let folders = self.folder.as_deref().zip(other.folder.as_deref());
        is_whole && folders.is_some_and(|(own, other)| other.starts_with(own))
    }

    /// Whether all that `other` runs is among what it runs: it does as much or
    /// more with the same tool, and chooses no fewer. How strict the two are is not said.
    pub fn has_all_of(&self, other: &Self) -> bool {
        self.by_its_tests(other) == Relation::Covers
    }

    /// Whether it was given the file at `path`, or a folder around it.
    pub fn names_all_of(&self, path: &Path) -> bool {
        let mut names = self.names.iter();
        names.any(|name| self.is_all_of(name, Some(path)))
    }

    /// What a script or target runs, by its name; `None` for a tool.
    fn suite(&self) -> Option<Suite> {
        if !matches!(self.runner, Runner::Script | Runner::Yarn | Runner::Build) {
            return None;
        }
        let name = self.tool.last()?;
        if name == ACT {
            return Some(Suite::All);
        }
        let name = name.rsplit('/').next().unwrap_or(name);
        let mut parts = name_parts(name.split('.').next().unwrap_or(name));
        parts.retain(|part| {
            !matches!(
                part.as_str(),
                "test" | "tests" | "run" | "all" | "js" | "ts" | "coverage"
            )
        });
        Some(if parts.is_empty() {
            Suite::All
        } else {
            Suite::Named(parts)
        })
    }

    /// Whether it runs tests that `npm test` is there to run.
    fn is_of_units(&self) -> bool {
        use Runner as R;
        match self.suite() {
            Some(Suite::All) => false,
            Some(Suite::Named(parts)) => self.kind == CheckKind::Test && parts == ["unit"],
            None => {
                // `npm test` does not run what these do, or not in the same way.
                let others = [R::Playwright, R::Cypress, R::Bun, R::Deno];
                self.kind == CheckKind::Test && !others.contains(&self.runner)
            }
        }
    }

    /// The same run in the checkout `to` in place of `from`.
    pub fn moved(&self, from: &Path, to: &Path) -> Self {
        let folder = self.folder.as_deref().map(|folder| {
            let inner = folder.strip_prefix(from).ok();
            inner.map_or_else(|| folder.to_path_buf(), |inner| to.join(inner))
        });
        Self {
            folder,
            ..self.clone()
        }
    }

    /// The run once for each of its names and packages.
    pub fn parts(&self) -> Vec<Self> {
        let mut parts = vec![self.clone()];
        if self.names.len() > 1 {
            let names = self.names.iter();
            let one = |name: &String| Self {
                names: vec![name.clone()],
                ..self.clone()
            };
            parts = names.map(one).collect();
        }
        match &self.packages {
            Packages::Named(packages) if packages.len() > 1 => {
                let packages = packages.iter();
                let of = |package: &String| {
                    let packages = Packages::Named(BTreeSet::from([package.clone()]));
                    let parts = parts.iter().cloned();
                    parts
                        .map(|part| Self {
                            packages: packages.clone(),
                            ..part
                        })
                        .collect::<Vec<Self>>()
                };
                packages.flat_map(of).collect()
            }
            _ => parts,
        }
    }
}

impl Packages {
    fn hold(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::All, _) => true,
            (Self::Named(own), Self::Named(others)) => others.is_subset(own),
            (Self::Named(own), Self::Default(Some(other))) => own.contains(other),
            (Self::Default(Some(own)), Self::Named(others)) => {
                others.iter().all(|other| other == own)
            }
            // They are of one folder.
            (Self::Default(_), Self::Default(_)) => true,
            _ => false,
        }
    }

    fn are_apart_from(&self, other: &Self) -> bool {
        let names = |packages: &Self| match packages {
            Self::Named(names) => names.clone(),
            Self::Default(Some(name)) => BTreeSet::from([name.clone()]),
            _ => BTreeSet::new(),
        };
        are_apart(&names(self), &names(other), |a, b| {
            last_part(a) == last_part(b)
        })
    }
}

/// Whether both have some, and none of the one is `alike` to one of the
/// other.
fn are_apart<'a>(
    own: impl IntoIterator<Item = &'a String>,
    others: impl IntoIterator<Item = &'a String> + Copy,
    alike: impl Fn(&str, &str) -> bool,
) -> bool {
    let mut has_both = false;
    for name in own {
        for other in others {
            has_both = true;
            if alike(name, other) {
                return false;
            }
        }
    }
    has_both
}

/// Whether `value` of an option of this kind chooses what `inner` does.
fn option_holds(kind: &str, value: &str, inner: &str) -> bool {
    let is_of = |option: &str| inner.split(' ').next() == Some(option);
    value == inner
        || kind == TARGET
            && match value {
                // The tests in the library and the programs are among them.
                "--tests" => !is_of("--doc") && !is_of("--examples") && !is_of("--example"),
                "--bins" => is_of("--bin"),
                "--examples" => is_of("--example"),
                _ => false,
            }
}

/// The name of a package without its group: `web` of `@app/web`.
fn last_part(package: &str) -> &str {
    package.rsplit(['/', ':']).next().unwrap_or(package)
}

// ── What a run is about ─────────────────────────────────────────────

impl Scope {
    /// Whether it can test code in the language of the file at `path`.
    /// `tools`: those that a script started, as far as their summaries tell.
    pub fn knows(&self, path: &Path, tools: &[Runner]) -> bool {
        let Some(own) = language_about(path) else {
            return true;
        };
        let of_tools = tools.iter().map(|tool| language_by_summary(*tool));
        match of_tools.collect::<Option<Vec<_>>>() {
            Some(shown) if !shown.is_empty() => shown.contains(&own),
            _ => self.language.is_none_or(|language| language == own),
        }
    }

    /// Whether the tests in the file at `path` can be among those that it ran.
    pub fn can_run(&self, path: &Path) -> bool {
        use Runner as R;
        let Some(folder) = self.folder.as_deref().filter(|_| !self.is_open) else {
            return true;
        };
        // `python3 -m unittest discover -s /work/app/tests`
        let is_outside = |word: &String| {
            let mut parts = word.split(['=', ' ', ':']);
            word.contains("..") || parts.any(|part| part.starts_with('/'))
        };
        let names_another = self.words().any(is_outside);
        if self.language.is_some() && !self.is_around(path) && !names_another {
            return false;
        }
        // Of these, a name is that of a file or a folder, or a part of one.
        let is_part = matches!(self.runner, R::Vitest | R::Jest | R::Bun | R::Playwright);
        let is_path = is_part || self.is_go() || matches!(self.runner, R::Pytest | R::Mocha);
        // `jest 'src/(a|b)'`
        let is_plain = |name: &str| !name.contains(['(', '|', '[', '^', '$', '+', '\\']);
        let inner = path.strip_prefix(folder).unwrap_or(path).to_string_lossy();
        let is_in = |name: &String| {
            if !is_plain(name) || name.contains("..") {
                return true;
            }
            if self.is_go() {
                return self.is_all_of(name, Some(path));
            }
            let own = match Path::new(name).is_absolute() {
                true => path.to_string_lossy(),
                false => inner.clone(),
            };
            can_share(name, &own) || (is_part && own.contains(name.as_str()))
        };
        !is_path || self.names.is_empty() || self.names.iter().any(is_in)
    }

    /// Whether the file at `path` is in the folder that it tests.
    pub fn is_around(&self, path: &Path) -> bool {
        /// Folders of tests and of what is built: the code is beside them.
        const BESIDE: &[&str] = &[
            "test",
            "tests",
            "__tests__",
            "spec",
            "e2e",
            "integration",
            "build",
            "_build",
            ".build",
            "out",
            "target",
        ];
        let Some(mut folder) = self.folder.as_deref() else {
            return false;
        };
        while let (Some(name), Some(parent)) = (folder.file_name(), folder.parent()) {
            if !BESIDE.iter().any(|beside| name == *beside) {
                break;
            }
            folder = parent;
        }
        is_inside(path, folder)
    }

    /// When it does not run all tests that can be about the file at `path`,
    /// what it does run. `package`: the Cargo package that the file is in.
    /// Without a path, of any file.
    pub fn part_for(&self, path: Option<&Path>, package: Option<&str>) -> Option<Part> {
        // `eslint --quiet` checks all files, and `tox -e py312` runs all tests
        // in one environment.
        let is_own_target = path.is_some_and(|path| self.has_target(path));
        let is_all = |kind: &String| kind == ENVIRONMENT || (kind == TARGET && is_own_target);
        let is_chosen = self.only.contains_key(LISTED)
            || self.kind == CheckKind::Test
                && !(self.only.keys().all(is_all) && self.left_out.is_empty());
        let mut names = self.names.iter();
        // Tests where its tool does not look.
        let is_missed = path.is_some_and(|path| {
            let path = path.to_string_lossy();
            is_test_file(&path) && !self.finds(&path)
        });
        if is_chosen
            || is_missed
            || !(self.names.is_empty() || names.any(|name| self.is_all_of(name, path)))
        {
            return Some(Part::Chosen);
        }
        if let Some(script) = self.script_for_some(path) {
            return Some(Part::Script(script));
        }
        match &self.packages {
            Packages::Named(names) if self.is_for_other_packages(path, package) => {
                let only = names.iter().next().filter(|_| names.len() == 1);
                let only = only.filter(|_| package.is_some());
                Some(only.map_or(Part::Chosen, |name| Part::Package(name.clone())))
            }
            Packages::Default(Some(own)) if package.is_some_and(|package| package != own) => {
                Some(Part::Package(own.clone()))
            }
            _ => None,
        }
    }

    /// Its script or target, when that is by its name for some of the tests,
    /// and not for those of the file at `path`: `npm run test:unit`, and `make
    /// test-api` for a file that is not in `api`.
    fn script_for_some(&self, path: Option<&Path>) -> Option<String> {
        let parts = self.named_parts();
        if self.kind != CheckKind::Test || parts.is_empty() {
            return None;
        }
        let folder = self.folder.as_deref().unwrap_or(Path::new(""));
        let inner = path.map(|path| path.strip_prefix(folder).unwrap_or(path));
        let own = inner.map_or_else(Vec::new, |path| name_parts(&path.to_string_lossy()));
        if parts.iter().all(|part| own.contains(part)) {
            return None;
        }
        let script = self.tool.iter().skip_while(|word| *word == SCRIPT);
        Some(script.cloned().collect::<Vec<_>>().join(" "))
    }

    /// The parts of the name of its script, target or task that say which
    /// tests it runs: `unit` of `test:unit`. None for all.
    fn named_parts(&self) -> Vec<String> {
        let suite = match self.runner {
            // Android has its unit tests in one task for each variant.
            Runner::Gradle => self.tool.last().map(|task| {
                let is_all = matches!(task.as_str(), "test" | "check" | "build" | "allTests")
                    || (task.starts_with("test") && task.ends_with("UnitTest"));
                match is_all {
                    true => Suite::All,
                    false => Suite::Named(name_parts(task)),
                }
            }),
            _ => self.suite(),
        };
        let mut parts = match suite {
            Some(Suite::Named(parts)) => parts,
            _ => Vec::new(),
        };
        // `./check.sh` that runs tests.
        let is_any = |part: &str| {
            let is_check = matches!(part, "check" | "checks" | "validate" | "verify");
            WAYS.contains(&part) || (is_check && self.kind == CheckKind::Test)
        };
        parts.retain(|part| !is_any(part));
        parts
    }

    /// Whether it runs the tests of packages that it names, or of the one that
    /// it is in, and not of all.
    pub fn is_for_a_package(&self) -> bool {
        matches!(
            self.packages,
            Packages::Named(_) | Packages::Default(Some(_))
        )
    }

    /// Whether it runs the tests of packages that it names, and the file at
    /// `path` is in none of them. `package`: the Cargo package of that.
    pub fn is_for_other_packages(&self, path: Option<&Path>, package: Option<&str>) -> bool {
        let Packages::Named(names) = &self.packages else {
            return false;
        };
        let folder = self.folder.as_deref().unwrap_or(Path::new(""));
        let is_there = |name: &String| {
            let last = last_part(name);
            package == Some(name)
                || path.is_some_and(|path| {
                    let inner = path.strip_prefix(folder).unwrap_or(path);
                    path.starts_with(folder.join(name))
                        || (package.is_none() && inner.iter().any(|part| part == last))
                })
        };
        !names.iter().any(is_there)
    }

    /// When it runs the tests of a folder around the file at `path`, and not
    /// those in the folders below it, that folder: the one with `tests` for
    /// `pytest tests`.
    pub fn tests_beside(&self, path: &Path) -> Option<PathBuf> {
        // `npx vitest run test` runs all files with that in their path.
        if self.is_go() || matches!(self.runner, Runner::Vitest | Runner::Jest) {
            return None;
        }
        let own = self.folder.as_deref().unwrap_or(Path::new(""));
        if self.told().is_empty() {
            // `cd tests && pytest`
            let beside = beside_tests(own.to_str()?);
            return (own != beside).then(|| beside.to_path_buf());
        }
        let names = self.told().iter();
        let around = names.filter(|name| self.is_all_of(name, Some(path)));
        let around = around.map(|name| (Path::new(name), beside_tests(name)));
        // `pytest api` runs all that are in there.
        let around: Option<Vec<PathBuf>> = around
            .map(|(name, beside)| (name != beside).then(|| own.join(beside)))
            .collect();
        around?
            .into_iter()
            .max_by_key(|folder| folder.components().count())
    }

    /// The folder of a workspace, when all its packages run and the one that
    /// is this folder itself does not: `npm test --workspaces`.
    pub fn is_without_its_root(&self) -> Option<&Path> {
        let is_without = self.language == Some("JavaScript")
            && self.packages == Packages::All
            && !self.more.contains("--include-workspace-root");
        self.folder.as_deref().filter(|_| is_without)
    }

    /// Whether the targets that it names include the file at `path`, which is
    /// a program of its own to Cargo: `--test login` and `tests/login.rs`.
    fn has_target(&self, path: &Path) -> bool {
        let is_in_tests = |path: &Path| {
            let folder = path.parent().and_then(Path::file_name);
            folder.is_some_and(|folder| folder == "tests")
        };
        // `tests/login/main.rs`
        let own = match path.file_name().is_some_and(|name| name == "main.rs") {
            true => path.parent().unwrap_or(path),
            false => path,
        };
        let is_rust = path.extension().is_some_and(|extension| extension == "rs");
        let (Some(name), Some(targets)) = (own.file_stem(), self.only.get(TARGET)) else {
            return false;
        };
        let target = format!("--test {}", name.to_string_lossy());
        let mut targets = targets.iter();
        is_rust && is_in_tests(own) && targets.any(|named| option_holds(TARGET, named, &target))
    }

    /// Whether the tests that `name` stands for are all that are about the
    /// file at `path`: those of its folder or of one around it, or of the
    /// file itself.
    fn is_all_of(&self, name: &str, path: Option<&Path>) -> bool {
        // They are names of tests.
        if matches!(self.runner, Runner::CargoTest | Runner::Nextest) {
            return false;
        }
        let of_go = |name: &str| name.strip_suffix("...").map(str::to_string);
        let (folder, is_deep) = match of_go(name).filter(|_| self.is_go()) {
            Some(folder) => (PathBuf::from(folder), true),
            None if self.is_go() => (PathBuf::from(name), false),
            None => {
                // The code is beside `dist` as it is beside `test`.
                let inner = name.split_once('/').map_or("", |(_, inner)| inner);
                let name = if self.is_output(name) { inner } else { name };
                (beside_tests(name).to_path_buf(), true)
            }
        };
        let Some(path) = path else {
            return is_deep && folder == Path::new("");
        };
        let around = self.folder.as_deref().unwrap_or(Path::new("")).join(folder);
        match is_deep {
            true => path.starts_with(around),
            false => path.parent() == Some(&around),
        }
    }
}

/// The same as [`language_of`], and also for the files that a package manager or
/// a tool of one language reads: `Cargo.toml` is about Rust.
pub(super) fn language_about(path: &Path) -> Option<&'static str> {
    const FILES: &[(&str, &[&str])] = &[
        (
            "JavaScript",
            &[
                "bun.lock",
                "bun.lockb",
                "deno.json",
                "deno.jsonc",
                "deno.lock",
                "jsconfig.json",
                "npm-shrinkwrap.json",
                "package-lock.json",
                "package.json",
                "pnpm-lock.yaml",
                "pnpm-workspace.yaml",
                "tsconfig.json",
                "yarn.lock",
            ],
        ),
        (
            "Python",
            &[
                "Pipfile",
                "Pipfile.lock",
                "pdm.lock",
                "poetry.lock",
                "pyproject.toml",
                "pytest.ini",
                "requirements.txt",
                "setup.cfg",
                "tox.ini",
                "uv.lock",
            ],
        ),
        ("Rust", &["Cargo.lock", "Cargo.toml"]),
        ("Go", &["go.mod", "go.sum", "go.work"]),
        ("Swift", &["Package.resolved"]),
        ("Ruby", &["Gemfile", "Gemfile.lock"]),
        ("PHP", &["composer.json", "composer.lock"]),
        ("Dart", &["pubspec.lock", "pubspec.yaml"]),
    ];
    language_of(path).or_else(|| {
        let name = path.file_name()?.to_str()?;
        let mut files = FILES.iter();
        let by_name = files.find(|(_, names)| names.contains(&name));
        by_name.map(|(language, _)| *language)
    })
}

/// Whether a folder of this name has what was built: `dist`, `.build`,
/// `cmake-build-debug`.
fn is_of_builds(name: Option<&OsStr>) -> bool {
    const PARTS: &[&str] = &["bazel", "build", "builddir", "dist", "obj", "out", "target"];
    let name = name.map(OsStr::to_string_lossy).unwrap_or_default();
    let parts = name_parts(&name);
    parts.iter().any(|part| PARTS.contains(&part.as_str()))
}

/// Kinds of tests that often run only when a command asks for them: slow
/// ones, by their mark.
const MARKS: &[&str] = &[
    "mark",
    "tag",
    "group",
    "suite",
    "covers",
    "configuration",
    "pattern",
    ENVIRONMENT,
];

/// Parts of the name of a script that say how the tests run, or with what.
const WAYS: &[&str] = &[
    "ci",
    "cov",
    "cover",
    "full",
    "headless",
    "local",
    "once",
    "parallel",
    "project",
    "quiet",
    "script",
    "scripts",
    "silent",
    "single",
    "suite",
    "suites",
    "verbose",
    // With what, or in which language: see [`Scope::knows`].
    "ava",
    "bun",
    "cargo",
    "deno",
    "docker",
    "go",
    "golang",
    "gradle",
    "java",
    "javascript",
    "jest",
    "karma",
    "kotlin",
    "maven",
    "mocha",
    "nextest",
    "node",
    "npm",
    "php",
    "playwright",
    "pnpm",
    "py",
    "pytest",
    "python",
    "rb",
    "rs",
    "ruby",
    "rust",
    "swift",
    "tap",
    "typescript",
    "vitest",
    "yarn",
];

/// The tests that a script runs, by its name.
#[derive(Debug, PartialEq)]
enum Suite {
    /// `test`, `test:run`, `run-tests.sh`
    All,
    /// `test:e2e`, `lint`: the other parts of its name.
    Named(Vec<String>),
}

/// The language of the code that a run is about; `None` when that can be
/// any: `make test`, `./ci.sh`.
fn language(runner: Runner, tool: &str) -> Option<&'static str> {
    use Runner as R;
    Some(match runner {
        R::CargoTest | R::Nextest | R::CargoBuild => "Rust",
        R::Vitest | R::Jest | R::Mocha | R::Tap | R::Ava | R::Playwright | R::Cypress => {
            "JavaScript"
        }
        R::Bun | R::Deno | R::Yarn | R::Tsc | R::Eslint | R::SvelteCheck | R::Biome => "JavaScript",
        R::Pytest | R::Unittest | R::Ruff | R::Mypy | R::Pyright | R::Flake8 => "Python",
        R::Go | R::GoBuild | R::Golangci => "Go",
        R::Swift | R::Xcode | R::XcodeBuild => "Swift",
        R::Rspec | R::Minitest => "Ruby",
        R::Phpunit => "PHP",
        R::Dotnet | R::DotnetBuild => ".NET",
        R::Dart => "Dart",
        R::Zig => "Zig",
        R::Script | R::Build if tool == SCRIPT => "JavaScript",
        R::Script if matches!(tool, "pylint" | "ty" | "pyrefly") => "Python",
        R::Build if tool == "swift" => "Swift",
        R::Build => "JavaScript",
        _ => return None,
    })
}

/// The same for the tool that printed a summary. `None` also when other
/// programs say it in the same words: `All tests passed!`.
fn language_by_summary(tool: Runner) -> Option<&'static str> {
    use Runner as R;
    match tool {
        R::Dart | R::Zig | R::Build => None,
        _ => language(tool, ""),
    }
}

/// The language of the file at `path`, as [`language`] names it; `None`
/// when tests in any language can depend on it.
pub(super) fn language_of(path: &Path) -> Option<&'static str> {
    Some(match path.extension()?.to_str()? {
        "rs" => "Rust",
        "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" | "svelte" | "vue" => {
            "JavaScript"
        }
        "py" | "pyi" => "Python",
        "go" => "Go",
        "swift" => "Swift",
        "rb" => "Ruby",
        "php" => "PHP",
        "cs" => ".NET",
        "dart" => "Dart",
        "zig" => "Zig",
        _ => return None,
    })
}

#[path = "review_test_sets.rs"]
mod test_sets;
#[path = "review_usual_tests.rs"]
mod usual_tests;

#[cfg(test)]
#[path = "review_scope_tests.rs"]
mod tests;
