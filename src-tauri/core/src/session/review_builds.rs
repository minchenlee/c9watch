//! What was built before a run, for [`super::review_work`].
//!
//! Most runs take the files as they are. Two do not: one of what was built
//! before (`dotnet test --no-build`), and one in a container that the command
//! gives no folder of files (`docker compose run app npm test`). They say
//! something about a change only when the record shows that all of what they
//! run was built after it, in the same way ([`super::Old`]).

use super::super::review_launchers::launched;
use super::super::review_runners::tool_name;
use super::super::review_runs::{EachRun, Went};
use super::super::shell::Segment;
use super::super::shell_edits::Act;
use super::undone::{has_worked, is_skipped};
use super::{Old, When};
use std::path::{Path, PathBuf};

/// Something that the record shows was built.
pub(super) struct Build {
    when: When,
    /// The program with its arguments.
    words: Vec<String>,
    /// `None`: not known.
    folder: Option<PathBuf>,
    /// Its place among the parts of its command, up to the last one that ran
    /// only if it worked.
    until: usize,
    has_worked: bool,
}

/// What a command built, when it is not known that this failed. `when`: the
/// one of the command.
pub(super) fn builds(
    segments: &[Segment],
    acts: &[Act],
    runs: &[EachRun],
    when: When,
    is_ok: Option<bool>,
) -> Vec<Build> {
    let parts = segments.iter().enumerate();
    let parts = parts.filter(|(at, part)| is_build(part) && !is_skipped(segments, runs, *at));
    parts
        .filter_map(|(at, part)| {
            let run = runs.iter().find(|run| run.at == at);
            let has_failed = run.is_some_and(|run| !matches!(run.went, Went::Passed(_)));
            let after = segments[at..].iter().take_while(|part| part.op == "&&");
            let act = acts.iter().find(|act| act.at == at);
            (!has_failed).then(|| Build {
                when: When {
                    part: acts.partition_point(|act| act.at < at),
                    ..when
                },
                words: launched(&part.words).unwrap_or(&part.words).to_vec(),
                folder: act.and_then(|act| act.folder.clone()),
                until: at + after.count(),
                has_worked: run.is_some() || has_worked(segments, at, is_ok) == Some(true),
            })
        })
        .collect()
}

/// When what a run is about was last built. `words`: those of the run, which
/// is the part `at` of the command of `when`.
pub(super) fn built(
    builds: &[Build],
    old: Old,
    words: &[String],
    folder: Option<&Path>,
    at: usize,
    when: When,
) -> Option<When> {
    let is_known = |build: &&Build| {
        // `docker build -t app . && docker run app npm test`
        let is_before = build.when.order().0 == when.order().0 && at <= build.until;
        is_before || (build.has_worked && when.follows(build.when) == Some(true))
    };
    let mut latest_first = builds.iter().rev().filter(is_known);
    let build = latest_first.find(|build| match old {
        Old::Build => build.folder.as_deref() == folder && is_of_same(&build.words, words),
        Old::Container => is_same_image(&build.words, words),
    })?;
    Some(build.when)
}

/// Whether what was `built` then can miss what was done `when`. In a command,
/// what is next after a build has the same place as this.
pub(super) fn can_miss(built: When, when: When) -> bool {
    when.is_after(built) || when.order() == built.order()
}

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
    let words = segment.words.iter();
    let mut words = words.map(String::as_str);
    words.any(|word| BUILDS.contains(&word) || word == "--build")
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
    let run = launched(run).unwrap_or(run);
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

/// Whether `build` builds the image that `run` starts, from the files of the
/// folder: `docker build -t app .` and `docker run app npm test`, `docker
/// compose build` and `docker compose run web npm test`.
fn is_same_image(build: &[String], run: &[String]) -> bool {
    let has = |words: &[String], word: &str| words.iter().any(|own| own == word);
    let is_compose = |words: &[String]| {
        let program = words.first().map(|program| tool_name(program));
        has(words, "compose") || program.is_some_and(|name| name.ends_with("-compose"))
    };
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
    is_compose(run) && is_new && names.all(|name| run.contains(name))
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
            let own = launched(&build).unwrap_or(&build);
            assert_eq!(is_of_same(own, &run), expected, "{build:?} {run:?}");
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
        ] {
            assert_eq!(
                is_same_image(&words(build), &words(run)),
                expected,
                "{build} {run}"
            );
        }
    }
}
