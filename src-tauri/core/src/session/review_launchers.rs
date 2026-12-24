//! What starts the program of a command, for the review card: `npx`, `uv
//! run`, `docker exec app`, `sudo`.
//!
//! A run is what the program does. What starts it says with which version of
//! a language it runs, in which environment or container and with which
//! variables, and [`super::review_scope`] compares two runs by that too. So
//! does what a command leaves set for the next one: `nvm use 18 && npm test`.
//!
//! A program that is not listed can start one as well (`queue run -- npm
//! test`). Such a run is seen, but its exit status says nothing: it is not
//! known whose that is.

use super::review::absolute_path;
use super::review_options::{
    manager_meaning, read, Meaning, Means, Table, COMMON, ENVIRONMENT, PATH,
};
use super::review_programs::is_known_program;
use super::review_runners::{is_interpreter, is_tool, name_parts, run_of, tool_name};
use super::shell::{is_assignment, program_at, program_name, script_of, Segment, SHELL_PROGRAMS};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// A command, taken apart into its program and what starts that.
#[derive(Debug, Default)]
pub(super) struct Launch<'a> {
    /// The program that does the work, with its arguments.
    pub program: &'a [String],
    /// What a shell runs in its place: `npx -c 'npm test'`.
    pub script: Option<&'a str>,
    /// What the words before the program say about a run.
    pub says: Vec<Meaning>,
    /// One of the programs before it is not known.
    pub is_guess: bool,
    /// What starts it again and again: `find`, `xargs`, `retry`.
    pub rounds: Option<&'static str>,
    /// The one that it runs in: `docker run app npm test`.
    pub container: Option<Container>,
    /// Its last words are files that another command lists: that of the pipe
    /// before `xargs`, or the one in [`Self::finds`].
    pub is_given_files: bool,
    /// `find tests -name 'a*'`, before `-exec`.
    pub finds: Option<&'a [String]>,
}

/// A container, by the words before the program that it starts.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct Container {
    /// The files and folders of this computer that it has as they are, and
    /// where: `.` and `/app` for `-v .:/app`.
    mounts: Vec<(String, String)>,
    /// Where in it the program starts: `-w /app`.
    starts_in: Option<String>,
}

/// The words of the program that does the work: see [`Launch::program`].
pub(super) fn launched(words: &[String]) -> Option<&[String]> {
    launch(words).map(|launch| launch.program)
}

/// `None` when `words` has no program: only assignments.
pub(super) fn launch(words: &[String]) -> Option<Launch<'_>> {
    let mut launch = Launch {
        program: words,
        ..Launch::default()
    };
    for _ in 0..8 {
        let at = program_at(launch.program)?.at;
        let (before, program) = launch.program.split_at(at);
        launch.read_prefix(before);
        launch.program = program;
        launch.says.extend(version_of(&program[0]));
        let Some(next) = launch.next() else {
            break;
        };
        launch.program = &program[next..];
    }
    // `ls test/*.js | parallel npx vitest run {}`
    let is_place = |word: &String| word.starts_with('{') && word.ends_with('}');
    launch.is_given_files |= launch.is_guess && launch.program.iter().any(is_place);
    Some(launch)
}

/// What the commands around a run say about it: those whose script it is in,
/// and those that leave something `set` for it.
pub(super) fn said_around(segment: &Segment, set: &[Meaning]) -> Vec<Meaning> {
    let within = segment.within.iter().filter_map(|words| launch(words));
    let says = within.flat_map(|launch| launch.says);
    says.chain(set.iter().cloned()).collect()
}

/// The kind of [`Means::With`] for the version of the tool itself: `jest@27`.
pub(super) const TOOL: &str = "tool";

/// A program that starts another one.
struct Launcher {
    names: &'static str,
    /// Those of its commands that do: `run`, `compose/run` for one of two
    /// words. Without any it always does.
    commands: &'static str,
    /// What it says by itself.
    itself: Means,
    /// The words between its options and the program.
    own: Own,
    options: Table,
    /// It runs scripts of the project too: what is no known tool is one.
    is_manager: bool,
    /// What it starts runs in a container.
    is_container: bool,
}

#[derive(Clone, Copy)]
enum Own {
    /// None.
    Nothing,
    /// The program is there only when an option says so.
    Option,
    /// One, which says this: the image of `docker run`.
    One(Means),
    /// The version of this, if there is one.
    Version(&'static str),
    /// How often, if that is there.
    Number,
    /// All up to `--` or an option that says where the program is, and each
    /// says this.
    All(Means),
    /// So many, and then the text that a shell runs.
    Text(usize),
    /// The program is there only when it is an installed one, by its path:
    /// `node node_modules/vitest/vitest.mjs`.
    Installed,
}

const PLAIN: Launcher = Launcher {
    names: "",
    commands: "",
    itself: Means::Nothing,
    own: Own::Nothing,
    options: &[],
    is_manager: false,
    is_container: false,
};

const IN_ENVIRONMENT: Launcher = Launcher {
    itself: Means::With(ENVIRONMENT),
    ..PLAIN
};

#[rustfmt::skip]
const LAUNCHERS: &[Launcher] = &[
    // JavaScript
    Launcher { names: "npx pnpx bunx", options: NPX, ..PLAIN },
    Launcher { names: "npm pnpm yarn bun", commands: "exec dlx x", options: NPX, ..PLAIN },
    Launcher { names: "corepack cross-env cross-env-shell fvm", ..PLAIN },
    Launcher { names: "node tsx ts-node php ruby", own: Own::Installed, options: NODE, is_manager: true, ..PLAIN },
    Launcher { names: "c8 nyc", itself: Means::More, options: C8, ..PLAIN },
    Launcher { names: "nvm n", commands: "exec run", own: Own::Version("node"), ..PLAIN },
    Launcher { names: "fnm volta", commands: "exec run", options: FNM, ..PLAIN },
    // Python, Ruby, PHP, Go, Rust
    Launcher { names: "python", own: Own::Option, options: PYTHON, ..PLAIN },
    Launcher { names: "uvx", options: UV, ..PLAIN },
    Launcher { names: "uv", commands: "run tool/run", options: UV, ..PLAIN },
    Launcher { names: "pipx", commands: "run", options: UV, ..PLAIN },
    Launcher { names: "poetry", commands: "run", options: POETRY, ..PLAIN },
    Launcher { names: "conda mamba micromamba", commands: "run", options: CONDA, ..PLAIN },
    Launcher { names: "coverage", commands: "run", options: COVERAGE, ..PLAIN },
    Launcher { names: "pdm hatch pipenv rye pixi", commands: "run", is_manager: true, ..PLAIN },
    Launcher { names: "pyenv rbenv nodenv asdf", commands: "exec", ..PLAIN },
    Launcher { names: "bundle", commands: "exec", options: BUNDLE, ..PLAIN },
    Launcher { names: "composer", commands: "exec", is_manager: true, ..PLAIN },
    Launcher { names: "go", commands: "run tool", is_manager: true, ..PLAIN },
    Launcher { names: "rustup", commands: "run", own: Own::One(Means::With("rust")), ..PLAIN },
    Launcher { names: "mise", commands: "exec x", own: Own::All(Means::Needs), options: MISE, ..PLAIN },
    // With variables or in an environment
    Launcher { names: "direnv", commands: "exec", own: Own::One(Means::With(ENVIRONMENT)), ..PLAIN },
    Launcher { names: "dotenv dotenv-cli env-cmd", options: SECRETS, ..IN_ENVIRONMENT },
    Launcher { names: "dotenvx doppler infisical op", commands: "run", options: SECRETS, ..IN_ENVIRONMENT },
    Launcher { names: "aws-vault chamber", commands: "exec", own: Own::All(Means::Nothing), ..IN_ENVIRONMENT },
    Launcher { names: "sops", commands: "exec-env", own: Own::Text(1), ..IN_ENVIRONMENT },
    Launcher { names: "nix", commands: "develop shell", own: Own::All(Means::Nothing), options: NIX, ..IN_ENVIRONMENT },
    Launcher { names: "nix-shell", own: Own::All(Means::Nothing), options: NIX, ..IN_ENVIRONMENT },
    Launcher { names: "devbox devenv flox", commands: "run shell activate", own: Own::All(Means::Nothing), ..IN_ENVIRONMENT },
    // In a container
    Launcher { names: "docker podman nerdctl docker-compose", commands: "exec run compose/exec compose/run", own: Own::One(Means::Other), options: DOCKER, is_container: true, ..PLAIN },
    Launcher { names: "kubectl", commands: "exec", own: Own::All(Means::Other), options: KUBECTL, is_container: true, ..PLAIN },
    Launcher { names: "sail", itself: Means::Other, is_manager: true, ..PLAIN },
    // Others
    Launcher { names: "valgrind strace leaks", itself: Means::More, options: TRACERS, ..PLAIN },
    Launcher { names: "script", own: Own::One(Means::Nothing), options: SCRIPT, ..PLAIN },
    Launcher { names: "retry", itself: Means::Less, own: Own::Number, options: RETRY, ..PLAIN },
    Launcher { names: "xargs", options: XARGS, ..PLAIN },
    Launcher { names: "flock lockf", own: Own::One(Means::Nothing), options: FLOCK, ..PLAIN },
    Launcher { names: "firebase", commands: "emulators:exec", itself: Means::Setting, own: Own::Text(0), options: FIREBASE, ..PLAIN },
    Launcher { names: "rtk", commands: "test err proxy", ..PLAIN },
    Launcher { names: "rtk", ..PLAIN },
];

/// Of `npm exec` and those like it; the options of the package manager itself
/// are with [`manager_meaning`].
const NPX: Table = &[
    (Means::Needs, "-p= --package="),
    (Means::Package, "-w= --workspace="),
    (Means::AllPackages, "-ws --workspaces"),
    (Means::Text, "-c= --call="),
    // The program is the one of that folder, but it runs here.
    (Means::With(ENVIRONMENT), "--prefix="),
    (
        Means::Setting,
        "-n --ignore-existing --include-workspace-root --ignore-scripts \
         --minimum-release-age=",
    ),
    (
        Means::Nothing,
        "-y --yes --no --no-install --offline --prefer-offline --prefer-online --trust -s \
         --cache= --registry= --userconfig= --allow-build= --reporter= --loglevel=",
    ),
    (
        Means::Other,
        "--bun -b --env-file= --node-options= --node-arg= --shell= --script-shell=",
    ),
];

/// Of the programs that run a file, those of Node.js.
const NODE: Table = &[
    (
        Means::Nothing,
        "--no-warnings --enable-source-maps --trace-warnings --trace-deprecation \
         --no-deprecation --inspect --inspect-brk",
    ),
    (
        Means::Other,
        "-r= --require= --import= --loader= --experimental-loader= -C= --conditions= \
         --env-file= --experimental-vm-modules --experimental-strip-types",
    ),
    (Means::Less, "--max-old-space-size="),
];

const C8: Table = &[
    (
        Means::More,
        "--check-coverage --100 --per-file --lines= --branches= --functions= --statements=",
    ),
    (
        Means::Setting,
        "--all --instrument --include= -n= --exclude= -x= --src= -e= --extension= -c= \
         --config= --cwd= --nycrc-path=",
    ),
    (
        Means::Nothing,
        "--clean --no-clean --cache --produce-source-map -r= --reporter= --temp-directory= \
         --temp-dir= -t= --reports-dir= --report-dir= -o=",
    ),
];

const FNM: Table = &[(Means::With("node"), "--using= --node=")];

const PYTHON: Table = &[
    (Means::Program, "-m"),
    (Means::More, "-W= -X= -b -bb"),
    (Means::Setting, "-E -I -P -s -S"),
    (Means::Nothing, "-B -d -u -x"),
    (Means::Other, "-O -OO"),
];

/// Of `uv run`, `uvx` and `pipx run`.
const UV: Table = &[
    (Means::Program, "-m --module"),
    (Means::With("python"), "-p= --python="),
    (Means::Needs, "-w= --with= --from= --spec="),
    (
        Means::With(ENVIRONMENT),
        "--package= --project= --env-file= --isolated --no-project",
    ),
    (
        Means::More,
        "--extra= --all-extras --group= --all-groups --all-packages --with-editable= \
         --with-requirements=",
    ),
    (
        Means::Setting,
        "--active --exact --frozen --locked --no-sync --no-editable --no-env-file \
         --managed-python --no-managed-python --no-python-downloads --no-config \
         --no-index --reinstall --refresh -s --script --gui-script --index= \
         --default-index= -i= --index-url= --extra-index-url= -f= --find-links= \
         --refresh-package= --reinstall-package= --index-strategy= --pip-args=",
    ),
    (
        Means::Nothing,
        "--group=dev --dev -n --no-cache --offline --no-progress --system-certs \
         --compile-bytecode --cache-dir= --directory= --link-mode= --keyring-provider= \
         --allow-insecure-host=",
    ),
    (
        Means::Other,
        "--no-dev --only-dev --no-group= --only-group= --no-default-groups --no-extra= \
         --python-platform= --resolution= --prerelease= -U --upgrade -P= \
         --upgrade-package= --upgrade-group= --exclude-newer= --exclude-newer-package= \
         --no-sources --no-sources-package= --config-file= -C= --config-setting= \
         --fork-strategy= --system-site-packages",
    ),
];

const POETRY: Table = &[
    (Means::With(ENVIRONMENT), "-P= --project="),
    (
        Means::Nothing,
        "-C= --directory= -n --no-interaction --ansi --no-ansi --no-plugins --no-cache",
    ),
];

const CONDA: Table = &[
    (Means::With(ENVIRONMENT), "-n= --name= -p= --prefix="),
    (Means::Setting, "--dev"),
    (
        Means::Nothing,
        "--no-capture-output --live-stream --cwd= -a= --attach= --debug-wrapper-scripts",
    ),
];

/// `coverage run`
const COVERAGE: Table = &[
    (Means::Program, "-m --module"),
    (Means::Setting, "--rcfile= --concurrency="),
    (
        Means::Nothing,
        "-a --append --branch -L --pylib -p --parallel-mode --timid --source= --include= \
         --omit= --data-file= --context= --save-signal=",
    ),
];

const BUNDLE: Table = &[
    (Means::With(ENVIRONMENT), "--gemfile="),
    (Means::Nothing, "--keep-file-descriptors"),
];

const MISE: Table = &[
    (Means::Text, "-c= --command="),
    (Means::With(ENVIRONMENT), "-E= --env="),
    (Means::Nothing, "-C= --cd= -j= --jobs= -y --yes --raw"),
    (Means::Other, "--fresh-env --no-config --no-env"),
];

/// Of `dotenv`, `doppler run` and those like it: they are in the text of
/// [`Launcher::itself`].
const SECRETS: Table = &[
    (Means::Text, "--command="),
    (
        Means::Nothing,
        "-e= -f= --file= --env-file= -p= --project= -c= --config= --env= --path= --projectId= \
         --account= -t= --token= -v= -o --override --overload --no-masking --preserve-env \
         --no-override --silent --fallback= --recursive --watch",
    ),
];

const NIX: Table = &[
    (Means::Program, "-c --command"),
    (Means::Text, "--run="),
    (
        Means::Nothing,
        "--pure --impure -i --ignore-environment -L --print-build-logs --accept-flake-config \
         --offline --refresh -p --packages -f= --file= -A= --attr= -k= --keep= -I= -j= \
         --max-jobs= --profile= --extra-experimental-features= --experimental-features=",
    ),
];

const DOCKER: Table = &[
    (Means::Sets, "-e= --env="),
    (
        Means::Other,
        "--platform= --entrypoint= --profile= -w= --workdir= -f= --file= --env-file=",
    ),
    (
        Means::Setting,
        "--privileged --no-deps --build --use-aliases --service-ports --read-only -u= \
         --user= -v= --volume= --mount= --network= --net= -p= --publish= --project-name= \
         --project-directory= --index= --cap-add= --shm-size= --memory= -m= --cpus= \
         --ulimit= --add-host= -h= --hostname= --gpus= --ipc= --pull= --tmpfs= \
         --security-opt= --context= -H= --host=",
    ),
    (
        Means::Nothing,
        "-i -t -d -T --interactive --tty --detach --rm --init --no-TTY --quiet-pull \
         --remove-orphans --name= -l= --label= --restart= --cidfile= --ansi= --log-level=",
    ),
];

const KUBECTL: Table = &[
    (
        Means::Setting,
        "-n= --namespace= -c= --container= --context= --kubeconfig= -f= --filename=",
    ),
    (Means::Nothing, "-i -t --stdin --tty --pod-running-timeout="),
];

const XARGS: Table = &[
    (Means::Setting, "-P= --max-procs="),
    (
        Means::Nothing,
        "-0 --null -r --no-run-if-empty -t --verbose -x --exit -o --open-tty -n= \
         --max-args= -L= --max-lines= -I= --replace= -J= -R= -S= -s= --max-chars= -d= \
         --delimiter= -a= --arg-file= -E=",
    ),
];

const TRACERS: Table = &[
    (Means::Other, "--tool= --suppressions= --error-exitcode="),
    (Means::Nothing, "-f -ff -c -C -o= -e= -s= -S= --atExit"),
];

const SCRIPT: Table = &[
    (Means::Text, "-c= --command="),
    (
        Means::Nothing,
        "-q -e -f -a -r --quiet --return --flush --append -t= -T= -F=",
    ),
];

const RETRY: Table = &[
    (
        Means::Setting,
        "-n= -t= --times= --tries= --attempts= --max= --up-to= --until= --while= -m=",
    ),
    (Means::Nothing, "-d= -s= -w= --delay= --sleep= --wait="),
];

const FLOCK: Table = &[
    (Means::Text, "-c= --command="),
    (
        Means::Nothing,
        "-s --shared -x -e --exclusive -u --unlock -n --nb --nonblock -o --close -F --no-fork \
         -k -w= --wait= --timeout= -E= --conflict-exit-code= -t=",
    ),
];

const FIREBASE: Table = &[
    (
        Means::Setting,
        "--only= --import= -P= --project= -c= --config=",
    ),
    (
        Means::Nothing,
        "--export-on-exit= --inspect-functions= --log-verbosity= --ui --non-interactive",
    ),
];

/// The [`LAUNCHERS`] by their names.
static BY_NAME: LazyLock<HashMap<&str, Vec<&Launcher>>> = LazyLock::new(|| {
    let mut by_name: HashMap<&str, Vec<&Launcher>> = HashMap::new();
    for launcher in LAUNCHERS {
        for name in launcher.names.split(' ') {
            by_name.entry(name).or_default().push(launcher);
        }
    }
    by_name
});

/// Where the options of a program end.
enum End<'a> {
    /// At a word that is none.
    Word(usize),
    /// Where the program starts, which it says itself: after `--` or `-m`.
    Program(usize),
    Text(&'a str),
}

impl<'a> Launch<'a> {
    /// Where the program starts that this one starts; `None` when it does the
    /// work itself.
    fn next(&mut self) -> Option<usize> {
        let words = self.program;
        let name = match tool_name(&words[0]) {
            name if is_python(&name) => "python".to_string(),
            name => name,
        };
        if name == "find" {
            let is_exec = |word: &String| matches!(word.as_str(), "-exec" | "-execdir");
            let at = words.iter().position(is_exec)?;
            self.rounds = Some("find");
            self.is_given_files = true;
            self.finds = Some(&words[..at]);
            return (at + 1 < words.len()).then_some(at + 1);
        }
        let said = self.says.len();
        for launcher in BY_NAME.get(name.as_str()).into_iter().flatten() {
            let at = self.start(launcher, &name);
            if let Some(at) = at.filter(|at| *at < words.len()) {
                self.is_given_files |= name == "xargs";
                match name.as_str() {
                    "xargs" if repeats(&words[1..at]) => self.rounds = Some("xargs"),
                    "retry" => self.rounds = Some("retry"),
                    _ => {}
                }
                return Some(at);
            }
            if self.script.is_some() {
                return None;
            }
            self.says.truncate(said);
        }
        let at = started_by_another(words, &name)?;
        self.is_guess = true;
        if may_go_on(&words[..at]) {
            self.rounds = Some("another");
        }
        self.says
            .push(Meaning::new(words[..at].join(" "), Means::Other));
        Some(at)
    }

    /// Where the program starts that `launcher` starts, if it starts one.
    fn start(&mut self, launcher: &Launcher, name: &str) -> Option<usize> {
        let words = self.program;
        let meaning = |word: &str| match manager_meaning(name, word) {
            known if is_manager(name) && known.means != Means::Unknown => known,
            _ => read(word, (&[launcher.options, COMMON], true)),
        };
        let mut at = 1;
        if !launcher.commands.is_empty() {
            at = launcher.commands.split(' ').find_map(|command| {
                let said = self.says.len();
                let mut at = 1;
                for part in command.split('/') {
                    match self.pass_options(at, &meaning) {
                        Some(End::Word(word)) if words[word] == part => at = word + 1,
                        _ => {
                            self.says.truncate(said);
                            return None;
                        }
                    }
                }
                Some(at)
            })?;
        }
        let mut own = launcher.own;
        let mut script = None;
        let at = loop {
            at = match (self.pass_options(at, &meaning)?, own) {
                (End::Program(at), _) | (End::Word(at), Own::Nothing) => break at,
                (End::Text(text), _) => {
                    script = Some(text);
                    break words.len();
                }
                (End::Word(at), Own::One(means)) => {
                    self.says.push(own_word(&words[at], means));
                    break at + 1;
                }
                (End::Word(at), Own::Version(kind)) if is_version(&words[at]) => {
                    self.says.push(Meaning::with(kind, &words[at]));
                    break at + 1;
                }
                (End::Word(at), Own::Number) if words[at].parse::<u32>().is_ok() => {
                    self.says.push(Meaning::new(&words[at], Means::Setting));
                    break at + 1;
                }
                (End::Word(at), Own::Version(_) | Own::Number) => break at,
                (End::Word(at), Own::All(means)) => {
                    self.says.push(own_word(&words[at], means));
                    at + 1
                }
                (End::Word(at), Own::Text(0)) => {
                    script = Some(&words[at]);
                    break words.len();
                }
                (End::Word(at), Own::Text(more)) => {
                    own = Own::Text(more - 1);
                    at + 1
                }
                (End::Word(at), Own::Installed) if is_installed(&words[at]) => break at,
                (End::Word(_), Own::Option | Own::Installed) => return None,
            };
        };
        if launcher.is_manager && !words.get(at..).is_some_and(is_tool) {
            return None;
        }
        if launcher.is_container {
            // In another container, that has the files of the first one.
            let is_first = self.container.is_none();
            let container = is_first.then(|| Container::of(&words[..at]));
            self.container = Some(container.unwrap_or_default());
        }
        match launcher.itself {
            Means::Nothing => {}
            Means::With(kind) => {
                // Without the text that a shell runs.
                let own = words[..at].iter().filter(|word| *word != "--");
                let own = own.filter(|word| script != Some(word.as_str()));
                let own: Vec<&str> = own.map(String::as_str).collect();
                self.says.push(Meaning::with(kind, &own.join(" ")));
            }
            means => self.says.push(Meaning::new(name, means)),
        }
        self.script = script;
        Some(at)
    }

    /// Reads the options from the word `at` on.
    fn pass_options(
        &mut self,
        mut at: usize,
        meaning: &dyn Fn(&str) -> Meaning,
    ) -> Option<End<'a>> {
        let words = self.program;
        loop {
            let word = words.get(at)?;
            if word == "--" {
                return Some(End::Program(at + 1));
            }
            let mut option = meaning(word);
            match option.means {
                Means::Unknown if !word.starts_with('-') || word == "-" => {
                    return Some(End::Word(at));
                }
                Means::Program => {
                    // `python3 -Im pytest`
                    let after = option
                        .after
                        .map(|after| Meaning::new(after, Means::Setting));
                    self.says.extend(after);
                    return Some(End::Program(at + 1));
                }
                // It is not known whether the next word is its value.
                Means::Unknown => option.has_next = false,
                _ => {}
            }
            at += 1;
            if option.has_next {
                let value = words.get(at)?;
                at += 1;
                if option.means == Means::Text {
                    return Some(End::Text(value));
                }
                // `--group dev` says less than `--group gpu`.
                option.means = meaning(&format!("{word}={value}")).means;
                option.value = Some(value.clone());
            } else if option.means == Means::Text {
                return Some(End::Text(word.split_once('=')?.1));
            }
            self.says.push(option);
        }
    }

    /// Reads the words that [`program_at`] goes past: variables, `sudo`,
    /// `env -u CI`.
    fn read_prefix(&mut self, words: &[String]) {
        let mut program = String::new();
        for (at, word) in words.iter().enumerate() {
            let next = words.get(at + 1).map_or("", String::as_str);
            let says = match (program.as_str(), word.as_str()) {
                (_, word) if is_assignment(word) => Meaning::new(word, Means::Sets),
                ("env", "-u" | "--unset") => Meaning::new(format!("{next}="), Means::Sets),
                ("env", "-" | "-i" | "--ignore-environment") => {
                    Meaning::new("env -i", Means::Other)
                }
                ("xcrun", "--toolchain" | "-toolchain" | "--sdk" | "-sdk") => {
                    Meaning::new(format!("{word} {next}"), Means::Other)
                }
                ("arch", word) if word.starts_with('-') => Meaning::with("arch", word),
                (_, word) if word.starts_with('-') => continue,
                _ => {
                    program = program_name(word);
                    match program.as_str() {
                        "sudo" | "doas" => Meaning::new("sudo", Means::Other),
                        "xvfb-run" => Meaning::new("xvfb-run", Means::More),
                        _ => continue,
                    }
                }
            };
            self.says.push(says);
        }
    }
}

/// What a word between the options and the program says.
fn own_word(word: &str, means: Means) -> Meaning {
    match means {
        Means::With(kind) => Meaning::with(kind, word),
        Means::Needs => Meaning {
            value: Some(word.to_string()),
            ..Meaning::new("", means)
        },
        _ => Meaning::new(word, means),
    }
}

impl Container {
    /// `words`: those before the program.
    fn of(words: &[String]) -> Self {
        let mut container = Self::default();
        let mut words = words.iter().map(String::as_str);
        while let Some(word) = words.next() {
            let (option, value) = match word.split_once('=') {
                Some((option, value)) => (option, Some(value)),
                None => (word, None),
            };
            if !matches!(option, "-v" | "--volume" | "--mount" | "-w" | "--workdir") {
                continue;
            }
            let Some(value) = value.or_else(|| words.next()) else {
                break;
            };
            match option {
                "-w" | "--workdir" => container.starts_in = Some(value.to_string()),
                _ => container.mounts.extend(mount(value, option == "--mount")),
            }
        }
        container
    }

    /// The files and folders of this computer that the program finds as they
    /// are, when the container is started in `folder`.
    pub fn has(&self, folder: Option<&Path>, home: Option<&Path>) -> Vec<PathBuf> {
        let start = self.starts_in.as_deref().map(Path::new);
        // Not those of `-v .:/src -w /app`.
        let is_there = |target: &str| {
            let target = Path::new(target);
            start.is_none_or(|start| start.starts_with(target) || target.starts_with(start))
        };
        let mounts = self.mounts.iter().filter(|(_, target)| is_there(target));
        let mounts = mounts.map(|(source, _)| absolute_path(source, folder, home));
        mounts.filter(|path| path.is_absolute()).collect()
    }

    /// The folder of this computer that the program starts in: `web` for `-v
    /// .:/app -w /app/web`. `None` when the words do not name it.
    pub fn starts_at(&self, folder: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
        let start = Path::new(self.starts_in.as_deref()?);
        let within = self.mounts.iter().filter_map(|(source, target)| {
            let inner = start.strip_prefix(target).ok()?;
            Some((target, source, inner))
        });
        let (_, source, inner) = within.max_by_key(|(target, ..)| target.len())?;
        let source = absolute_path(source, folder, home);
        Some(source.components().chain(inner.components()).collect())
    }
}

/// What `-v .:/app` mounts, and where; or, with `is_named`, `--mount
/// type=bind,src=.,dst=/app`. `None` when it is no folder of this computer, or
/// it is not known which one.
fn mount(value: &str, is_named: bool) -> Option<(String, String)> {
    let (source, target) = if is_named {
        let part = |names: &[&str]| {
            let mut parts = value.split(',').filter_map(|part| part.split_once('='));
            parts.find_map(|(name, value)| names.contains(&name).then_some(value))
        };
        (
            part(&["src", "source"])?,
            part(&["dst", "destination", "target"])?,
        )
    } else {
        let mut parts = value.split(':');
        (parts.next()?, parts.next()?)
    };
    let is_folder = source.starts_with(['.', '/', '~']);
    is_folder.then(|| (source.to_string(), target.to_string()))
}

/// Whether the file at `path` is that of a program that a package manager put
/// there.
fn is_installed(path: &str) -> bool {
    let path = path.trim_start_matches("./");
    path.starts_with("bin/") || path.contains("node_modules/") || path.contains("/bin/")
}

fn is_manager(name: &str) -> bool {
    [
        "npm", "pnpm", "yarn", "bun", "pdm", "hatch", "pipenv", "rye", "pixi", "composer",
    ]
    .contains(&name)
}

pub(super) fn is_python(name: &str) -> bool {
    name.starts_with("python") || name.starts_with("pypy") || name == "py"
}

/// Whether xargs with these options runs the program more than once.
fn repeats(options: &[String]) -> bool {
    const FLAGS: &[&str] = &["-n", "-L", "-I", "-P", "-i", "-l", "--max", "--replace"];
    let is_one = |option: &String| FLAGS.iter().any(|flag| option.starts_with(flag));
    options.iter().any(is_one)
}

/// Whether the words of a program that is not known say that it starts another
/// more than once: `foreach-package npm test`, `again 5 npm test`.
fn may_go_on(words: &[String]) -> bool {
    const ROUNDS: &[&str] = &[
        "again",
        "all",
        "attempts",
        "bisect",
        "count",
        "each",
        "every",
        "flaky",
        "foreach",
        "iterations",
        "loop",
        "many",
        "matrix",
        "multi",
        "packages",
        "parallel",
        "projects",
        "recursive",
        "repeat",
        "rerun",
        "retries",
        "retry",
        "rounds",
        "runs",
        "shard",
        "shards",
        "soak",
        "stress",
        "times",
        "until",
        "watch",
        "workspaces",
    ];
    let is_number = |word: &str| word.bytes().all(|byte| byte.is_ascii_digit());
    let mut before = "";
    words.iter().any(|word| {
        let is_value = before.starts_with("--") && !before.contains('=');
        before = word;
        matches!(word.as_str(), "-n" | "-r" | "-c" | "-j")
            || (is_number(word) && !is_value)
            || name_parts(word)
                .iter()
                .any(|part| ROUNDS.contains(&part.as_str()))
    })
}

/// Where the run starts that a program which is not known starts: `queue run
/// --lane b -- npm test`, `retry 3 npm test`.
fn started_by_another(words: &[String], name: &str) -> Option<usize> {
    /// What is said about a tool, not to run it: `packages add vitest`.
    const ABOUT: &[&str] = &[
        "install",
        "i",
        "add",
        "remove",
        "rm",
        "uninstall",
        "upgrade",
        "update",
        "which",
        "search",
        "info",
        "show",
        "list",
        "ls",
        "view",
        "why",
        "help",
        "kill",
        "stop",
        "log",
        "logs",
        "note",
        "title",
        "message",
        "comment",
    ];
    // `bash scripts/with-db.sh npm test`
    let is_script = is_interpreter(name) || SHELL_PROGRAMS.contains(&name);
    let mut launchers = LAUNCHERS.iter().flat_map(|known| known.names.split(' '));
    let is_known = is_known_program(name) || launchers.any(|own| own == name);
    if (is_known && !is_script) || run_of(words).is_some() {
        return None;
    }
    let from = if is_script { 2 } else { 1 };
    if is_script && words.get(1)?.starts_with('-') {
        return None;
    }
    if let Some(dashes) = words.iter().position(|word| word == "--") {
        let inner = launch(&words[dashes + 1..])?;
        let is_run = run_of(inner.program).is_some()
            || inner.script.is_some()
            || script_of(inner.program).is_some();
        return is_run.then_some(dashes + 1);
    }
    let is_run = |at: &usize| is_tool(&words[*at..]) && run_of(&words[*at..]).is_some();
    let at = (from..words.len()).find(is_run)?;
    let is_about = |word: &String| ABOUT.contains(&word.as_str());
    (!words[1..at].iter().any(is_about)).then_some(at)
}

// ── Versions and environments ───────────────────────────────────────

/// What the name of a program says of its version: `python3.9`, `jest@27`,
/// `/opt/py39/bin/pytest`.
fn version_of(program: &str) -> Vec<Meaning> {
    let mut says = Vec::new();
    if let Some((folder, _)) = program.rsplit_once("/bin/") {
        says.extend((!is_usual(folder)).then(|| Meaning::with(PATH, folder)));
    }
    let name = program_name(program);
    let start = usize::from(name.starts_with('@'));
    let at = name[start..].find('@').map(|at| start + at);
    if let Some((_, version)) = at.map(|at| (&name[..at], &name[at + 1..])) {
        says.push(Meaning::with(TOOL, version));
        return says;
    }
    let bare = name.trim_end_matches(|c: char| c == '.' || c.is_ascii_digit());
    let version = match bare {
        "pypy" => &name,
        _ => &name[bare.len()..],
    };
    // `python3` is the usual one.
    if let Some(language) = language_of(bare).filter(|_| !matches!(version, "" | "3")) {
        says.push(Meaning::with(language, version));
    }
    says
}

/// What the program `name` runs code in, as [`Means::With`] names it.
pub(super) fn language_of(name: &str) -> Option<&'static str> {
    Some(match name {
        "python" | "pypy" => "python",
        "node" | "nodejs" => "node",
        "java" | "openjdk" | "temurin" => "java",
        "rust" | "cargo" => "rust",
        "bun" => "bun",
        "deno" => "deno",
        "ruby" => "ruby",
        "php" => "php",
        "go" => "go",
        _ => return None,
    })
}

/// Whether the programs in the folder `bin` of this one are those that a
/// project or a user has without choosing: `.venv`, `/usr`, `~/.cargo`.
fn is_usual(folder: &str) -> bool {
    let name = folder.rsplit('/').next().unwrap_or(folder);
    matches!(
        name,
        "" | "."
            | "usr"
            | "local"
            | "homebrew"
            | "shims"
            | "vendor"
            | "node_modules"
            | ".local"
            | ".cargo"
            | ".bun"
            | ".deno"
            | ".volta"
            | ".asdf"
            | ".pyenv"
            | ".rbenv"
            | ".linuxbrew"
            | "go"
            | "ruby"
            | "current"
    ) || folder.starts_with("node_modules/")
        || is_own_environment(folder)
}

/// `.venv`, `./venv`: the environment of the project in this folder.
fn is_own_environment(folder: &str) -> bool {
    matches!(
        folder.trim_start_matches("./"),
        ".venv" | "venv" | "env" | ".env" | "virtualenv"
    )
}

fn is_version(word: &str) -> bool {
    let word = word.trim_start_matches('v');
    word.starts_with(|c: char| c.is_ascii_digit()) || word.starts_with("lts") || word == "node"
}

/// What `PATH=/opt/node18/bin:$PATH` puts before the usual folders.
pub(super) fn folders_on_path(value: &str) -> String {
    let is_own = |folder: &&str| {
        let name = folder.trim_end_matches('/');
        let inner = name.strip_suffix("/bin").or(name.strip_suffix("/sbin"));
        !matches!(name, "" | "$PATH" | "${PATH}" | "/bin" | "/sbin" | "bin")
            && !name.ends_with("node_modules/.bin")
            && !inner.is_some_and(is_usual)
    };
    let folders: Vec<&str> = value.split(':').filter(is_own).collect();
    folders.join(":")
}

/// What a command leaves set for those after it in the same shell: `export
/// CI=1`, `nvm use 18`, `source .venv/bin/activate`, `uv sync --python 3.9`.
pub(super) fn leaves_set(words: &[String]) -> Vec<Meaning> {
    let Some((program, args)) = words.split_first() else {
        return Vec::new();
    };
    let is_name = |arg: &&str| !arg.starts_with('-');
    let args = args.iter().map(String::as_str);
    let names: Vec<&str> = args.clone().filter(is_name).collect();
    let version = |kind, value: &str| vec![Meaning::with(kind, value)];
    let needs = |value: String| vec![own_word(&value, Means::Needs)];
    match (program.as_str(), names.as_slice()) {
        ("export", names) => {
            let set = names.iter().filter(|name| is_assignment(name));
            set.map(|name| Meaning::new(*name, Means::Sets)).collect()
        }
        ("declare" | "typeset", names) if args.clone().any(|arg| arg == "-x") => {
            let set = names.iter().filter(|name| is_assignment(name));
            set.map(|name| Meaning::new(*name, Means::Sets)).collect()
        }
        ("unset", names) => {
            let empty = |name: &&str| Meaning::new(format!("{name}="), Means::Sets);
            names.iter().map(empty).collect()
        }
        ("source" | ".", ["activate", name]) => version(ENVIRONMENT, name),
        ("source" | ".", [file, ..]) => match file.rsplit_once("/bin/activate") {
            Some((folder, _)) if is_own_environment(folder) => Vec::new(),
            Some((folder, _)) => version(ENVIRONMENT, folder),
            None if starts_a_shell(file) => Vec::new(),
            // It can set anything.
            None => vec![Meaning::new(format!("source {file}"), Means::Setting)],
        },
        ("uv", ["sync" | "venv", ..]) => {
            let mut options = args.clone().map(|word| read(word, (&[UV], true)));
            let python = options.position(|option| option.means == Means::With("python"));
            let value = python.and_then(|at| {
                let word = args.clone().nth(at)?;
                let option = read(word, (&[UV], true));
                option
                    .value
                    .or_else(|| args.clone().nth(at + 1).map(str::to_string))
            });
            value.map_or(Vec::new(), |value| version("python", &value))
        }
        ("conda" | "mamba" | "micromamba", ["activate", name]) => version(ENVIRONMENT, name),
        ("nvm" | "fnm" | "nvs", ["use", value, ..]) | ("n", [value]) => version("node", value),
        ("nodenv", ["shell" | "local" | "global", value]) => version("node", value),
        ("pyenv", ["shell" | "local" | "global", value, ..]) => version("python", value),
        ("rbenv", ["shell" | "local" | "global", value])
        | ("rvm", ["use", value])
        | ("chruby", [value]) => version("ruby", value),
        ("rustup", ["default" | "override", value]) | ("rustup", ["override", "set", value]) => {
            version("rust", value)
        }
        ("sdk", ["use" | "default", tool, value]) => needs(format!("{tool}@{value}")),
        ("asdf", ["shell" | "set" | "local" | "global", tool, value, ..]) => {
            needs(format!("{tool}@{value}"))
        }
        ("mise", ["shell" | "use", tools @ ..]) | ("volta", ["install" | "pin", tools @ ..]) => {
            let tools = tools.iter().filter(|tool| tool.contains('@'));
            tools.map(|tool| own_word(tool, Means::Needs)).collect()
        }
        _ => Vec::new(),
    }
}

/// Files that a shell reads when it starts, and that make a version manager
/// known to it.
fn starts_a_shell(file: &str) -> bool {
    let name = file.rsplit('/').next().unwrap_or(file);
    [
        ".bashrc",
        ".bash_profile",
        ".profile",
        ".zshrc",
        ".zprofile",
        ".zshenv",
        "nvm.sh",
        "asdf.sh",
        "conda.sh",
        "rvm",
        "chruby.sh",
        "sdkman-init.sh",
    ]
    .contains(&name)
        || file.ends_with(".cargo/env")
        || file.ends_with(".deno/env")
}

/// The name and the version of a package: `node@18`, `django==5.0`,
/// `@scope/pkg@1`.
pub(super) fn split_version(package: &str) -> (&str, Option<&str>) {
    let start = usize::from(package.starts_with('@'));
    let end = package[start..].find(['@', '=', '<', '>', '~', '!', '^', '[', ' ']);
    match end.map(|end| start + end) {
        Some(end) => {
            let version = package[end..].trim_start_matches(['@', '=', ' ']);
            let is_one = !version.is_empty() && !version.starts_with('[');
            (&package[..end], is_one.then_some(version))
        }
        None => (package, None),
    }
}

#[cfg(test)]
#[path = "review_launchers_tests.rs"]
mod tests;
