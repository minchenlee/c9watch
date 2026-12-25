//! What was built before a run, for [`super::review_work`].
//!
//! Most runs take the files as they are. Two do not: one of what was built
//! before (`dotnet test --no-build`, `ctest`, `node --test dist`), and one in
//! a container that the command gives no folder of files (`docker compose run
//! app npm test`). They say something about a change only when the record
//! shows that all of what they run was built after it, in the same way
//! ([`super::Old`]).

use super::super::command_files::{placed, works_in};
use super::super::review_launchers::launched;
use super::super::review_runners::{name_parts, tool_name};
use super::super::review_runs::{EachRun, Went};
use super::super::shell::{is_assignment, Segment};
use super::super::shell_edits::Act;
use super::undone::{has_worked, is_skipped};
use super::When;
use std::cell::LazyCell;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// Something that the record shows was built.
pub(super) struct Build {
    when: When,
    /// The program with its arguments.
    words: Vec<String>,
    /// `None`: not known.
    folder: Option<PathBuf>,
    /// The parts of its command that ran only if it worked.
    before: Range<usize>,
    has_worked: bool,
}

/// A run of what was built before.
#[derive(Clone, Copy)]
pub(super) struct Later<'a> {
    pub words: &'a [String],
    pub folder: Option<&'a Path>,
    /// Its place among the parts of the command of `when`.
    pub at: usize,
    pub when: When,
}

/// What a command built, when it is not known that this failed. `start`: when
/// it was, and in which folder.
pub(super) fn builds(
    segments: &[Segment],
    acts: &[Act],
    runs: &[EachRun],
    (when, folder, home): (When, Option<&Path>, Option<&Path>),
    is_ok: Option<bool>,
) -> Vec<Build> {
    let placed = LazyCell::new(|| placed(segments, folder, home));
    let parts = segments.iter().enumerate();
    let parts = parts.filter(|(at, part)| is_build(part) && !is_skipped(segments, runs, *at));
    parts
        .filter_map(|(at, part)| {
            let run = runs.iter().find(|run| run.at == at);
            let has_failed = run.is_some_and(|run| !matches!(run.went, Went::Passed(_)));
            let after = segments[at..].iter().take_while(|part| part.op == "&&");
            (!has_failed).then(|| Build {
                when: When {
                    part: acts.partition_point(|act| act.at < at),
                    ..when
                },
                words: launched(&part.words).unwrap_or(&part.words).to_vec(),
                folder: works_in(&part.words, placed[at].folder.as_deref(), home),
                before: at + 1..at + 1 + after.count(),
                has_worked: run.is_some() || has_worked(segments, runs, at, is_ok) == Some(true),
            })
        })
        .collect()
}

/// When what `run` is about was last built.
pub(super) fn built(builds: &[Build], run: Later) -> Option<When> {
    let words = launched(run.words).unwrap_or(run.words);
    let tool = words.first().map(|program| tool_name(program));
    let build = last(builds, run, |build| match tool.as_deref() {
        Some("dotnet" | "hardhat" | "mvn" | "mvnw" | "swift" | "xcodebuild") => {
            build.folder.as_deref() == run.folder && is_of_same(&build.words, words)
        }
        _ => is_of_program(build, words, run.folder),
    });
    build.map(|build| build.when)
}

/// When the image that `run` starts was last built, and the folder whose files
/// it has.
pub(super) fn image(builds: &[Build], run: Later) -> Option<(When, PathBuf)> {
    // `docker compose run --build web npm test`
    if run.words.iter().any(|word| word == "--build") {
        let folder = run.folder?.to_path_buf();
        return Some((run.when, own_folder(folder, run.words)));
    }
    let is_known = |build: &Build| {
        let is_here = build.folder.as_deref() == run.folder;
        is_same_image(&build.words, run.words) && (is_here || !is_compose(run.words))
    };
    let build = last(builds, run, is_known)?;
    let folder = build.folder.clone()?;
    Some((build.when, own_folder(folder, run.words)))
}

/// The last of the `builds` before `run` that is one of these.
fn last<'a>(builds: &'a [Build], run: Later, is_one: impl Fn(&Build) -> bool) -> Option<&'a Build> {
    let is_known = |build: &&Build| {
        // `docker build -t app . && docker run app npm test`
        let is_same = build.when.order().0 == run.when.order().0;
        (is_same && build.before.contains(&run.at))
            || (build.has_worked && run.when.follows(build.when) == Some(true))
    };
    let mut latest_first = builds.iter().rev().filter(is_known);
    latest_first.find(|build| is_one(build))
}

/// Whether what was `built` then can miss what was done `when`. In a command,
/// what is next after a build has the same place as this.
pub(super) fn can_miss(built: When, when: When) -> bool {
    when.is_after(built) || when.order() == built.order()
}

// ── Tests and programs ──────────────────────────────────────────────

/// The words by which a tool builds what its tests run.
const BUILDS: &[&str] = &[
    "--build-tests",
    "build-for-testing",
    "build",
    "compile",
    "test-compile",
];

/// Whether a command builds something that a later one can run.
fn is_build(segment: &Segment) -> bool {
    let words = &segment.words;
    let has = |word: &str| words.iter().any(|own| own == word);
    let own = launched(words).unwrap_or(words);
    has("--build")
        || BUILDS.iter().any(|word| has(word))
        || output(own).is_some()
        || builds_programs(own, "")
}

/// Whether `build` builds the tests that `run` runs, by the words of both:
/// `dotnet build -c Release` and `dotnet test --no-build -c Release`.
fn is_of_same(build: &[String], run: &[String]) -> bool {
    /// What decides which build it is.
    const OF_BUILD: &[&str] = &[
        "--arch",
        "--configuration",
        "--framework",
        "--package-path",
        "--runtime",
        "--scratch-path",
        "-c",
        "-configuration",
        "-derivedDataPath",
        "-destination",
        "-f",
        "-project",
        "-r",
        "-scheme",
        "-workspace",
    ];
    let (Some((tool, build)), Some((of_run, run))) = (build.split_first(), run.split_first())
    else {
        return false;
    };
    let builds_tests = |name: &str| {
        let has = |word: &str| build.iter().any(|arg| arg == word);
        match name {
            "dotnet" => has("build"),
            "hardhat" => has("compile"),
            "mvn" | "mvnw" => has("test-compile"),
            "swift" => has("--build-tests"),
            "xcodebuild" => has("build-for-testing"),
            _ => false,
        }
    };
    let options = |args: &[String]| {
        let own = args.iter().enumerate().filter_map(|(at, arg)| {
            let has_value = OF_BUILD.contains(&arg.as_str());
            // `-p:Version=2`
            let is_own = has_value || (arg.starts_with(['-', '/']) && arg.contains(':'));
            let value = args.get(at + 1).filter(|_| has_value);
            is_own.then(|| (arg.clone(), value.cloned()))
        });
        let mut own: Vec<_> = own.collect();
        own.sort();
        own
    };
    let mut names = build
        .iter()
        .filter(|arg| !arg.starts_with('-') && !BUILDS.contains(&arg.as_str()));
    tool_name(tool) == tool_name(of_run)
        && builds_tests(&tool_name(tool))
        && names.all(|name| run.contains(name))
        && options(build) == options(run)
}

/// Whether `build` builds the program or the files that `run` runs, in the
/// folder of the build or below: `cmake --build build` for `ctest --test-dir
/// build` and for `./build/unit_tests`, `npm run build` for `node --test
/// dist`, `gcc -o login_test login_test.c` for `./login_test`.
fn is_of_program(build: &Build, run: &[String], folder: Option<&Path>) -> bool {
    let (Some((program, args)), Some(folder), Some(of_build)) =
        (run.split_first(), folder, build.folder.as_deref())
    else {
        return false;
    };
    // `ctest` runs what is in its folder.
    let is_path = |word: &&String| word.contains('/') && !word.starts_with('-');
    let path = std::iter::once(program).chain(args).find(is_path);
    let path = match tool_name(program).as_str() {
        "ctest" | "make" | "gmake" | "ninja" | "cmake" => folder.to_path_buf(),
        _ => folder.join(path.map_or("", |path| path.trim_start_matches("./"))),
    };
    if let Some(output) = output(&build.words) {
        return of_build.join(output.trim_start_matches("./")) == path;
    }
    let name = path.file_name().map(|name| name.to_string_lossy());
    path.starts_with(of_build)
        && builds_programs(&build.words, name.as_deref().unwrap_or_default())
        && are_of_one_kind(&build.words, run, &path)
}

/// The program that a compiler makes: `gcc -o login_test login_test.c`.
fn output(words: &[String]) -> Option<&str> {
    const OF_C: &[&str] = &["c++", "cc", "clang", "clang++", "g++", "gcc"];
    let (tool, args) = words.split_first()?;
    let tool = tool_name(tool);
    let is_of_c = OF_C.contains(&tool.as_str());
    if !is_of_c && !matches!(tool.as_str(), "go" | "rustc" | "swiftc") {
        return None;
    }
    let at = args.iter().position(|arg| arg == "-o");
    let named = at.and_then(|at| args.get(at + 1)).map(String::as_str);
    named.or(is_of_c.then_some("a.out"))
}

/// Whether this builds all the programs that there are in its folder, or the
/// one with this `name`: `make`, `cmake --build build`, `tsc`, `npm run build`,
/// `make login_test`.
fn builds_programs(words: &[String], name: &str) -> bool {
    /// Parts of the names of targets and scripts that build all of it.
    const ALL: &[&str] = &[
        "all", "build", "check", "ci", "cjs", "compile", "debug", "dev", "esm", "js", "lib",
        "prod", "release", "src", "test", "tests", "ts", "tsc",
    ];
    /// The options whose value is the next word, of these tools.
    const WITH_VALUE: &[&str] = &[
        "-C",
        "-I",
        "-f",
        "-j",
        "-k",
        "-l",
        "--config",
        "--directory",
        "--dir",
        "--file",
        "--filter",
        "--parallel",
        "--prefix",
        "--preset",
        "--workspace",
        "-w",
    ];
    let Some((tool, args)) = words.split_first() else {
        return false;
    };
    let has = |word: &str| args.iter().any(|arg| arg == word);
    let is_all = |target: &str| {
        let parts = name_parts(target);
        target == name || parts.iter().all(|part| ALL.contains(&part.as_str()))
    };
    let says_build = |target: &str| {
        let parts = name_parts(target);
        let is_build = |part: &String| matches!(part.as_str(), "build" | "compile" | "tsc");
        is_all(target) && parts.iter().any(is_build)
    };
    let mut targets = Vec::new();
    let mut own = args.iter().map(String::as_str);
    while let Some(arg) = own.next() {
        if WITH_VALUE.contains(&arg) {
            own.next();
        } else if !arg.starts_with('-') && !is_assignment(arg) && arg.parse::<u32>().is_err() {
            targets.push(arg);
        }
    }
    let is_script = |targets: &[&str]| targets.first().is_some_and(|target| says_build(target));
    match tool_name(tool).as_str() {
        "make" | "gmake" | "ninja" | "scons" => targets.iter().all(|target| is_all(target)),
        "cmake" => {
            // `cmake --build build --target login_test`
            let after = args
                .iter()
                .skip_while(|arg| !matches!(arg.as_str(), "--target" | "-t"));
            let mut named = after.skip(1).take_while(|arg| !arg.starts_with('-'));
            has("--build") && named.all(|target| is_all(target))
        }
        "meson" => targets.first() == Some(&"compile") && targets.len() == 1,
        "tsc" | "tsgo" | "vue-tsc" => !has("--noEmit"),
        "cargo" => has("build") || has("--no-run"),
        "go" => has("test") && has("-c"),
        "swift" | "zig" | "dotnet" | "bazel" | "bazelisk" => targets.first() == Some(&"build"),
        "npm" | "pnpm" | "yarn" | "bun" | "just" | "task" | "rake" | "turbo" | "nx" | "mage" => {
            is_script(targets.strip_prefix(&["run"]).unwrap_or(&targets))
        }
        // `./build.sh`, `bash scripts/build.sh`
        "sh" | "bash" | "zsh" => targets.len() == 1 && is_script(&[stem(targets[0])]),
        _ => tool.contains('/') && is_script(&[stem(tool)]),
    }
}

/// The name of the script at `path`: `build` of `scripts/build.sh`.
fn stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.split('.').next().unwrap_or(name)
}

/// Whether nothing says that the one is a debug build and the other a release
/// build, or that they are of other presets. `path`: of what runs.
fn are_of_one_kind(build: &[String], run: &[String], path: &Path) -> bool {
    const KINDS: &[&str] = &["debug", "minsizerel", "release", "relwithdebinfo"];
    let preset = |words: &[String]| {
        let at = words.iter().position(|word| word == "--preset")?;
        words.get(at + 1).cloned()
    };
    let kinds = |words: &mut dyn Iterator<Item = String>| -> Vec<String> {
        let words = words.map(|word| word.trim_start_matches('-').to_lowercase());
        words
            .filter(|word| KINDS.contains(&word.as_str()))
            .collect()
    };
    let mut of_build = kinds(&mut build.iter().cloned());
    let parts = path.iter().map(|part| part.to_string_lossy().to_string());
    let of_run = kinds(&mut parts.chain(run.iter().cloned()));
    // Without a word it is a debug build.
    let is_debug = |tool: &String| matches!(tool_name(tool).as_str(), "cargo" | "swift");
    if of_build.is_empty() && build.first().is_some_and(is_debug) {
        of_build.push("debug".to_string());
    }
    let are_other = !of_build.is_empty()
        && !of_run.is_empty()
        && !of_build.iter().any(|kind| of_run.contains(kind));
    !are_other && preset(build) == preset(run)
}

// ── Images ──────────────────────────────────────────────────────────

fn is_compose(words: &[String]) -> bool {
    let mut words = words.iter();
    words.any(|word| word == "compose" || tool_name(word).ends_with("-compose"))
}

/// The commands of `docker compose` that build a service or start one.
const COMPOSE: &[&str] = &["build", "exec", "run", "up"];

/// Whether `build` builds the image that `run` starts, from the files of the
/// folder: `docker build -t app .` and `docker run app npm test`, `docker
/// compose build` and `docker compose run web npm test`.
fn is_same_image(build: &[String], run: &[String]) -> bool {
    let has = |words: &[String], word: &str| words.iter().any(|own| own == word);
    if !is_compose(build) {
        let mut tags =
            build
                .iter()
                .enumerate()
                .filter_map(|(at, word)| match word.split_once('=') {
                    Some(("--tag", tag)) => Some(tag),
                    _ if matches!(word.as_str(), "-t" | "--tag") => {
                        build.get(at + 1).map(String::as_str)
                    }
                    _ => None,
                });
        return has(build, ".")
            && !is_compose(run)
            && has(run, "run")
            && tags.any(|tag| has(run, tag));
    }
    // One that is there already goes on with the image that it has.
    let is_new = has(run, "run") || (has(build, "up") && has(build, "--build"));
    let command = build
        .iter()
        .position(|word| matches!(word.as_str(), "build" | "up"));
    let names = command.map_or(&[][..], |at| &build[at + 1..]);
    let mut names = names.iter().filter(|word| !word.starts_with('-'));
    is_compose(run)
        && is_new
        && of_project(build) == of_project(run)
        && names.all(|name| run.contains(name))
}

/// What says which project of compose a command is about: `-f`, `-p` and
/// those like them, before the command.
fn of_project(words: &[String]) -> Vec<(&str, &str)> {
    let mut words = words.iter().map(String::as_str);
    let mut own = Vec::new();
    while let Some(word) = words.next().filter(|word| !COMPOSE.contains(word)) {
        let (option, value) = match word.split_once('=') {
            Some((option, value)) => (option, Some(value)),
            None => (word, None),
        };
        let option = match option {
            "-f" | "--file" => "--file",
            "-p" | "--project-name" => "--project-name",
            "--profile" | "--project-directory" | "--env-file" => option,
            _ => continue,
        };
        let value = value.or_else(|| words.next()).unwrap_or_default();
        own.push((option, value.trim_start_matches("./")));
    }
    own
}

/// The folder whose files are in the image of a service that `run` starts:
/// `web`, when that is a folder with an image of its own.
fn own_folder(folder: PathBuf, run: &[String]) -> PathBuf {
    if !is_compose(run) {
        return folder;
    }
    let mut names = run.iter().filter(|word| !word.starts_with(['-', '.', '/']));
    let own = names.find(|name| folder.join(name).join("Dockerfile").is_file());
    own.map_or(folder.clone(), |name| folder.join(name))
}

#[cfg(test)]
mod tests {
    use super::super::super::review_runners::commands_in;
    use super::*;

    fn words(command: &str) -> Vec<String> {
        commands_in(command).remove(0).words
    }

    #[test]
    fn a_build_of_the_tests_that_run() {
        for (build, run, expected) in [
            ("dotnet build", "dotnet test --no-build", true),
            (
                "dotnet build App.sln -v q",
                "dotnet test App.sln --no-build",
                false,
            ),
            (
                "dotnet build App.sln",
                "dotnet test App.sln --no-build",
                true,
            ),
            (
                "dotnet build -c Release",
                "dotnet test --no-build -c Release",
                true,
            ),
            // Another build than the one that runs.
            ("dotnet build -c Release", "dotnet test --no-build", false),
            ("dotnet build", "dotnet test --no-build -c Release", false),
            (
                "dotnet build src/App",
                "dotnet test tests/App.Tests --no-build",
                false,
            ),
            ("npm run build", "dotnet test --no-build", false),
            ("swift build --build-tests", "swift test --skip-build", true),
            ("swift build", "swift test --skip-build", false),
            ("mvn test-compile", "mvn surefire:test", true),
            ("mvn compile", "mvn surefire:test", false),
            ("npx hardhat compile", "npx hardhat test --no-compile", true),
            (
                "xcodebuild build-for-testing -scheme App",
                "xcodebuild test-without-building -scheme App",
                true,
            ),
            (
                "xcodebuild build-for-testing -scheme Core",
                "xcodebuild test-without-building -scheme App",
                false,
            ),
        ] {
            let (build, run) = (words(build), words(run));
            let own = |words| launched(words).unwrap_or(words).to_vec();
            let is_same = is_of_same(&own(&build), &own(&run));
            assert_eq!(is_same, expected, "{build:?} {run:?}");
        }
    }

    /// Each in `/app`; `web: make` for one in `/app/web`.
    #[test]
    fn a_build_of_the_program_that_runs() {
        let of = |command: &str| {
            let (folder, command) = command.split_once(": ").unwrap_or(("", command));
            let words = words(command);
            let folder = works_in(&words, Some(&Path::new("/app").join(folder)), None);
            (launched(&words).unwrap_or(&words).to_vec(), folder)
        };
        let is_built = |build: &str, run: &str| {
            let ((words, folder), (run, run_in)) = (of(build), of(run));
            let when = When {
                seq: 1,
                part: 0,
                start: 0,
                end: 1,
                agent: None,
            };
            let build = Build {
                when,
                words,
                folder,
                before: 0..0,
                has_worked: true,
            };
            is_of_program(&build, &run, run_in.as_deref())
        };
        for (build, run) in [
            ("make", "./unit_tests"),
            ("make unit_tests", "./unit_tests"),
            ("make -j 4", "./build/unit_tests"),
            ("cmake --build build", "ctest --test-dir build"),
            ("cmake --build build", "./build/unit_tests"),
            (
                "cmake --build build --target unit_tests",
                "./build/unit_tests",
            ),
            ("cmake --build --preset dev", "ctest --preset dev"),
            ("ninja -C build", "ctest --test-dir build"),
            ("meson compile -C build", "./build/unit_tests"),
            ("gcc -o login_test login_test.c", "./login_test"),
            ("g++ a.cc", "./a.out"),
            ("npm run build", "node --test dist"),
            ("npm run build:test", "node --test dist/test/a.test.js"),
            ("npx tsc -p .", "node --test build/a.test.js"),
            ("cargo build", "./target/debug/app-tests"),
            ("cargo test --no-run", "./target/debug/deps/app-1a2b"),
            ("go test -c -o a.test", "./a.test"),
            ("./scripts/build.sh", "./out/unit_tests"),
        ] {
            assert!(is_built(build, run), "{build} > {run}");
        }
        for (build, run) in [
            ("make lint", "./unit_tests"),
            ("make other_tests", "./unit_tests"),
            ("web: make", "./api/unit_tests"),
            ("cmake -B build", "ctest --test-dir build"),
            ("cmake --build other", "ctest --test-dir build"),
            ("cmake --build build --target app", "./build/unit_tests"),
            ("cmake --build --preset dev", "ctest --preset release"),
            ("gcc -o cart_test cart_test.c", "./login_test"),
            ("npm run lint", "node --test dist"),
            ("npx tsc --noEmit", "node --test dist"),
            ("cargo build", "./target/release/app-tests"),
            ("cargo build --release", "./target/debug/app-tests"),
            ("cargo check", "./target/debug/app-tests"),
        ] {
            assert!(!is_built(build, run), "{build} > {run}");
        }
    }

    #[test]
    fn a_build_of_the_image_that_runs() {
        for (build, run, expected) in [
            (
                "docker build -t app .",
                "docker run --rm app npm test",
                true,
            ),
            ("docker build --tag=app .", "docker run app npm test", true),
            (
                "docker build -t app ./web",
                "docker run app npm test",
                false,
            ),
            ("docker build -t web .", "docker run app npm test", false),
            ("docker build .", "docker run app npm test", false),
            ("docker build -t app .", "docker exec app npm test", false),
            (
                "docker compose build",
                "docker compose run --rm web npm test",
                true,
            ),
            (
                "docker compose build web",
                "docker compose run web npm test",
                true,
            ),
            (
                "docker compose build db",
                "docker compose run web npm test",
                false,
            ),
            (
                "docker compose build",
                "docker compose exec web npm test",
                false,
            ),
            (
                "docker compose up -d --build",
                "docker compose exec web npm test",
                true,
            ),
            (
                "docker compose up -d --build db",
                "docker compose exec web npm test",
                false,
            ),
            (
                "docker compose up -d",
                "docker compose exec web npm test",
                false,
            ),
            (
                "docker-compose build",
                "docker-compose run web npm test",
                true,
            ),
            (
                "docker build -t app .",
                "docker compose run app npm test",
                false,
            ),
            // Of one project.
            (
                "docker compose -f a.yml build",
                "docker compose --file=./a.yml run web npm test",
                true,
            ),
            (
                "docker compose -f a.yml build",
                "docker compose -f b.yml run web npm test",
                false,
            ),
            (
                "docker compose -p a build",
                "docker compose run web npm test",
                false,
            ),
        ] {
            assert_eq!(
                is_same_image(&words(build), &words(run)),
                expected,
                "{build} {run}"
            );
        }
    }
}
