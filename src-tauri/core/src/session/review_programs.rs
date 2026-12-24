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
//! `git` is in [`super::shell_edits`].

use super::command_files::edits_in_place;
use super::review::absolute_path;
use super::review_runners::{
    is_interpreter, known_tool, launched, manager_command, name_parts, run_in, tool_name,
};
use super::review_work::is_made_by_a_build;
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
    /// The text of the whole command: it has the code that a heredoc gives
    /// to an interpreter.
    pub text: &'a str,
}

/// What `words`, a program with its arguments, does to files, besides what
/// its redirections do. It is no test run or check, and not `git`.
pub(super) fn done_by(words: &[String], cx: &Context) -> Option<Does> {
    let (program, args) = words.split_first()?;
    let name = tool_name(program);
    let args = Args(args);
    // `java -version`, `go version`; `-v` means something else elsewhere.
    let asks = |arg: &String| matches!(arg.as_str(), "-h" | "-v" | "-V" | "version" | "help");
    if args.has(&["--help", "--version", "-version", "--dry-run"])
        || (args.0.len() == 1 && asks(&args.0[0]))
    {
        return None;
    }
    if name == "find" && args.finds_only_leftovers() {
        return None;
    }
    // `npx prettier -w .`, `find . -exec sed -i … {} +`, `docker exec app …`
    let started = launched(words).filter(|inner| inner.len() < words.len());
    if let Some(inner) = started {
        if run_in(inner).is_some() {
            return None;
        }
        return match (done_by(inner, cx)?, name.as_str()) {
            // It gets the files from somewhere else.
            (
                Does::Edit(_) | Does::Write(_) | Does::Remove { .. } | Does::Move { .. },
                "xargs" | "find",
            ) => Some(Does::Edit(Vec::new())),
            (does, _) => Some(does),
        };
    }
    if LEAVES_FILES.contains(name.as_str()) {
        return None;
    }
    let may_edit = |can: bool| can.then_some(Does::MayEdit);
    let unnamed = |can: bool| can.then_some(Does::Edit(Vec::new()));
    match name.as_str() {
        "gh" => match args.command(0) {
            ("repo", "clone") => Some(Does::NewCheckout),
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
        "rm" | "unlink" | "rimraf" | "trash" => cx.remove(&name, args.0),
        "mv" => cx.rename(args.0),
        "touch" | "truncate" => cx.write(args.names()),
        "cp" | "ln" | "install" => {
            let to = args.value(&["-t", "--target-directory"]);
            cx.write(to.or(args.names().next_back()).into_iter())
        }
        "rsync" | "scp" => {
            let to = args.names().next_back()?;
            let is_remote = to
                .split_once(':')
                .is_some_and(|(host, _)| !host.contains('/'));
            let changes = !is_remote && !args.has_letter('n');
            changes.then(|| cx.write([to].into_iter()))?
        }
        "sort" => cx.write(args.value(&["-o", "--output"]).into_iter()),
        "curl" => match args.value(&["-o", "--output"]) {
            Some(to) => cx.write([to].into_iter()),
            None => may_edit(args.has(&["--remote-name"]) || args.has_letter('O')),
        },
        "wget" => match args.value(&["-O", "--output-document"]) {
            Some(to) => cx.write([to].into_iter()),
            None => may_edit(!args.has_letter('O') && !args.has(&["--spider"])),
        },
        "tar" | "unzip" => {
            let extracts = match name.as_str() {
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
        "sed" | "perl" | "ruby" if edits_in_place(&name, args.0) => unnamed(true),
        "sed" => None,
        "awk" | "gawk" => unnamed(args.has(&["inplace"])),
        "yq" => unnamed(args.has(&["-i", "--inplace"])),
        "find" => unnamed(args.has(&["-delete"])),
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
        "npm" | "pnpm" | "yarn" | "bun" | "deno" => package_manager(&name, args, cx),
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
        // Another agent: `claude -p '…'`.
        "claude" | "codex" | "gemini" | "opencode" | "cursor-agent" => {
            may_edit(!args.starts_with_one_of("mcp config doctor update login logout auth plugin"))
        }

        name if is_interpreter(name) => interpreter(name, args, cx),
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

    /// `args`: those of `program`, which is `rm` or one like it.
    pub fn remove(&self, program: &str, args: &[String]) -> Option<Does> {
        let args = Args(args);
        let is_deep = matches!(program, "rimraf" | "trash")
            || args.has(&["--recursive"])
            || ['r', 'R'].iter().any(|flag| args.has_letter(*flag));
        Some(match self.files(args.names().map(String::as_str))? {
            paths if paths.is_empty() => Does::Edit(paths),
            paths => Does::Remove { paths, is_deep },
        })
    }

    /// `args`: those of `mv`.
    pub fn rename(&self, args: &[String]) -> Option<Does> {
        let args = Args(args);
        let folder = args.value(&["-t", "--target-directory"]);
        let to = folder.or(args.names().next_back())?;
        let from = args.names().filter(|name| *name != to);
        let paths = self.files(from.map(String::as_str))?;
        let to = self.files([to.as_str()].into_iter())?.pop();
        Some(match to {
            Some(to) if !paths.is_empty() => Does::Move { paths, to },
            _ => Does::Edit(Vec::new()),
        })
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
        let paths = paths.iter();
        let absolute = paths.map(|path| absolute_path(path, self.folder, self.home));
        Some(absolute.collect())
    }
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
        let names = self.0.windows(2).filter(|pair| {
            matches!(
                pair[0].as_str(),
                "-name" | "-iname" | "-path" | "-wholename"
            )
        });
        let mut names = names
            .map(|pair| Path::new(pair[1].trim_end_matches("/*")))
            .peekable();
        names.peek().is_some() && names.all(|name| is_made_by_a_build(name, Path::new("")))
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

fn package_manager(name: &str, args: Args, cx: &Context) -> Option<Does> {
    let (command, script) = args.command(manager_command(name, args.0));
    let can_edit = match command {
        // `yarn` installs; `bun -e '…'` runs code.
        "" if name == "yarn" => true,
        "" | "eval" => return code(cx),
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

fn interpreter(name: &str, args: Args, cx: &Context) -> Option<Does> {
    // The code is in the command: with `-c`, or on standard input.
    let has_code = args.has(&[
        "-", "-c", "-e", "-p", "-r", "--eval", "--print", "-ne", "-pe",
    ]) || args.names().next().is_none();
    if has_code && !(name == "php" && args.has_letter('S')) {
        return code(cx);
    }
    let options = ["-r", "--require", "--import", "--loader", "-W", "-X"];
    let at = skip_options(args.0, 0, &options);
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

/// What the code in a command does.
fn code(cx: &Context) -> Option<Does> {
    /// Calls that write, move or remove a file.
    static WRITES: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r#"(?mx)
            (?:^|[^.\w]|\b(?:io|codecs|gzip|bz2|lzma|tarfile|aiofiles|fs)\.)
                open\s*\([^\n]*?,\s*(?:mode\s*=\s*)?["'][wax][bt+]*["']
            | \.open\s*\(\s*(?:mode\s*=\s*)?["'][wax]
            | \bwrite_(?:text|bytes)\s*\(
            | \b(?:write|append)File(?:Sync)?\s*\(
            | \bwriteTextFile(?:Sync)?\s*\(
            | \b(?:createWriteStream|file_put_contents|to_csv|savefig)\s*\(
            | \b(?:Bun|File|IO|FileUtils)\.(?:write|delete|rename|cp|mv|rm|binwrite)
            | \bshutil\.(?:copy\w*|move|rmtree)\s*\(
            | \bos\.(?:remove|unlink|renames?|replace|rmdir|removedirs|truncate)\s*\(
            | \bPath\s*\([^\n]*\)\.(?:rename|replace|touch)\s*\(
            | \.unlink\s*\(
            | \b(?:rm|unlink|rename|copyFile|cp|truncate)Sync\s*\(
            | \bfs(?:p|\.promises)?\.(?:rm|unlink|rename|copyFile|cp|truncate)\s*\("#,
        )
    });
    /// Those among them that name the file.
    static NAMED: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r#"(?x)
            \bopen\s*\(\s*r?["']([^"'\n]+)["']\s*,\s*(?:mode\s*=\s*)?["'][wax]
            | \bPath\s*\(\s*r?["']([^"'\n]+)["']\s*\)\.
                (?:write_(?:text|bytes)|unlink|touch|open\s*\(\s*["'][wax])
            | \b(?:write|append)File(?:Sync)?\s*\(\s*["'`]([^"'`\n]+)["'`]"#,
        )
    });
    /// Code that runs another program.
    static STARTS: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?x)
            \bsubprocess\b | \bchild_process\b | \bsystem\s*\( | \bexec(?:File)?Sync\b
            | \bspawn(?:Sync)?\s*\( | \bos\.(?:popen|exec|spawn) | \bBun\.\$ | \bDeno\.Command\b",
        )
    });
    // An archive in memory: `tarfile.open(fileobj=buffer, mode='w')`.
    let is_file = |call: &regex::Match| !call.as_str().contains("fileobj");
    let writes = WRITES.find_iter(cx.text).filter(is_file).count();
    if writes == 0 {
        return STARTS.is_match(cx.text).then_some(Does::MayEdit);
    }
    let named: Vec<&str> = NAMED
        .captures_iter(cx.text)
        .filter_map(|groups| groups.iter().skip(1).flatten().next())
        .map(|path| path.as_str())
        .collect();
    if named.len() < writes {
        return Some(Does::Edit(Vec::new()));
    }
    // It reads the file before it writes it, or removes it.
    let is_change =
        cx.text.contains("unlink") || named.iter().any(|path| cx.text.matches(path).count() > 1);
    match is_change {
        true => cx.edit_of(named.into_iter()),
        false => cx.write_of(named.into_iter()),
    }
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
fn changes(name: &str) -> bool {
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

fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("a valid pattern")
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
        . : [ [[ ack ag alias apk apt apt-get ar arch as asdf at atq base64 basename bat bc bg
        bind bindkey break brew builtin cal cat cc cd chgrp chmod chown cksum clang clang++
        clear cloc cmake cmp code codesign column comm command compgen complete conda continue
        convert crontab cursor cut cwebp cypress date declare defaults delta df diff difft dig
        dir direnv dirname dirs disown dlv dnf du echo egrep ensurepip env exa exec exit expand
        export expr eza false fc ffmpeg ffprobe fg fgrep file fmt fnm fold free fuser fzf g++
        gcc gdb gem getopts ggrep gifsicle gitleaks gojq gopls gosec govulncheck gpg grep gron
        groups grype gzip hash head help hexdump history host hostname htop http.server
        hyperfine id identify ifconfig iostat ip javac jobs join journalctl jq json.tool kill
        killall last launchctl ld ldd less let lighthouse lipo ll lldb local look ls lscpu lsof
        magick mamba man mapfile md5 md5sum mdls micromamba mkdir mkfifo mktemp more nc netstat
        ninja nl nm nproc nslookup nvm objdump od open optipng osascript osv-scanner otool pa11y
        paste pbcopy pbpaste pgrep ping pip pip3 pipx pkill playwright plutil pngquant popd
        printenv printf ps pstree pushd pwd py_compile pyenv rbenv read readarray readelf
        readlink readonly realpath reset return rev rg rmdir rustc rustup say scc screencapture
        sdiff security seq set setopt sha1sum sha256sum shasum shift shopt shuf simctl size
        sleep snap snyk source ss stat strings stty subl sw_vers swiftc syft sysctl
        system_profiler systemctl tac tail tee test timeit timeout tmux tokei top tput tr trap
        tree trivy true trufflehog tty type typeset ulimit umask unalias uname uniq unset
        unsetopt uptime venv virtualenv vm_stat vmstat volta w wait wc whereis which who whoami
        wl-copy wl-paste xargs xclip xcode-select xcodebuild xdg-open xmllint xsel xxd yes yum
        zcat zed zgrep zip zstyle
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
            "export A=1; [ -f a ] && echo yes",
            "sed -n '1,20p' src/a.ts",
            "awk '{print $1}' a.txt",
            "sort a.txt | uniq -c",
            "tar tzf a.tgz && tar czf /dev/null src && unzip -l a.zip",
            "chmod +x scripts/run.sh",
            "kill %1; pkill -f vite",
            "jq .name package.json",
            // What programs leave behind.
            "find . -name __pycache__ -exec rm -rf {} +",
            "find . -name '*.pyc' -delete",
            // Services.
            "docker compose up -d && docker logs web",
            "docker exec web ls",
            "kubectl get pods",
            "aws s3 ls",
            "psql -c 'delete from users'",
            "gh pr create --title x --body y",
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
            "cargo add serde",
            "go generate ./...",
            "go mod tidy",
            "npm install left-pad",
            "yarn",
            "poetry lock",
            "terraform fmt",
            "claude -p 'Fix the tests'",
            "docker cp web:/app/a.ts src/a.ts",
            "aws s3 sync s3://a/b src",
            "supabase gen types",
            // What the code starts is not known.
            "python3 -c 'import subprocess; subprocess.run([\"make\"])'",
        ] {
            assert_eq!(does(command), [Does::MayEdit], "{command}");
        }
    }

    fn paths(paths: &[&str]) -> Vec<PathBuf> {
        let paths = paths.iter();
        paths
            .map(|path| Path::new("/work/app").join(path))
            .collect()
    }

    #[test]
    fn commands_that_write_files() {
        for (command, written) in [
            ("touch src/a.ts", "src/a.ts"),
            ("cp /tmp/a.ts src/a.ts", "src/a.ts"),
            ("cp -t src /tmp/a.ts", "src"),
            ("cd src && cp ../b.ts b.ts", "src/b.ts"),
            ("curl -o src/a.json https://a.test", "src/a.json"),
            ("sort -o a.txt a.txt", "a.txt"),
            ("tar xzf a.tgz -C vendor", "vendor"),
            ("rsync -a /tmp/x/ src/", "src"),
            ("cat > src/a.ts <<'EOF'\nlet a = 1;\nEOF", "src/a.ts"),
            ("echo x | tee src/a.ts", "src/a.ts"),
            ("python3 -c \"open('a.py', 'w').write('x')\"", "a.py"),
            (
                "python3 - <<'EOF'\nfrom pathlib import Path\nPath('a.py').write_text('x')\nEOF",
                "a.py",
            ),
            ("node -e \"fs.writeFileSync('a.js', '')\"", "a.js"),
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
        for (command, files, to) in [
            ("mv src/a.ts src/b.ts", &["src/a.ts"][..], "src/b.ts"),
            ("mv -f a.ts b.ts lib/", &["a.ts", "b.ts"], "lib"),
            ("mv -t lib a.ts b.ts", &["a.ts", "b.ts"], "lib"),
            ("git mv a.ts b.ts", &["a.ts"], "b.ts"),
        ] {
            let (paths, to) = (paths(files), Path::new("/work/app").join(to));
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
            (
                "python3 -c \"import pathlib; pathlib.Path('a.py').unlink()\"",
                &["a.py"],
            ),
            // Which ones is not known.
            ("sed -i 's/a/b/' src/*.ts", &[]),
            ("grep -rl foo src | xargs sed -i 's/foo/bar/'", &[]),
            ("find src -name '*.ts' -exec sed -i 's/a/b/' {} +", &[]),
            ("find src -name '*.orig.ts' -delete", &[]),
            ("rm \"$file\"", &[]),
            ("mv \"$file\" src/a.ts", &[]),
            ("echo x > \"$file\"", &[]),
            ("patch -p1 < fix.patch", &[]),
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
