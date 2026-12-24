//! Tests that can have run although the card knows of no run.
//!
//! No list of test tools is ever complete. So the card does not say that no
//! test ran, and gives no pass over a failure, when tests can have run: in a
//! command whose program is not known and whose words speak of tests
//! (`please test`, `docker compose run app test`), in one whose output shows
//! the result of tests (`make`, a hook of `git commit`), in a subagent
//! without a record, or through a tool of its own (an Xcode or browser
//! server).

use super::activity::{ActivityDetail, ActivityStatus};
use super::review::CheckKind;
use super::review_launchers::launch;
use super::review_programs::is_known_program;
use super::review_rules::GIT_OPTIONS;
use super::review_runners::{
    check_kind, commands_in, is_interpreter, known_tool, name_kind, run_at, tool_name,
};
use super::review_subagents::Record;
use super::shell::{is_assignment, skip_options, Segment};
use super::test_output::{may_be_result, said_at_end, By, Said};
use std::collections::HashMap;

/// Programs that run others in a container, and build one.
const CONTAINERS: &[&str] = &[
    "docker",
    "podman",
    "nerdctl",
    "docker-compose",
    "podman-compose",
];

/// Where tests can have run.
#[derive(Debug, PartialEq)]
pub(super) enum Unseen<'a> {
    /// In the command with this text.
    Command(&'a str),
    /// Where the record shows no command.
    Elsewhere,
}

/// Whether tests can have run that the card does not know of, for a session
/// without a known run.
pub(super) fn unseen_run(record: &Record) -> Option<Unseen<'_>> {
    if let Some((text, _)) = unseen_commands(record).last() {
        return Some(Unseen::Command(text));
    }
    let is_elsewhere = |detail: &ActivityDetail| match detail {
        ActivityDetail::Command { command, .. } => command.is_none(),
        ActivityDetail::ToolCall { tool, .. } => {
            let tool = tool.replace("__", " ");
            let is_named = |word: &str| tool.to_ascii_lowercase().contains(word);
            check_kind(&tool).is_some() || ["test", "build", "lint"].into_iter().any(is_named)
        }
        _ => false,
    };
    let mut events = record.activity.events.iter();
    let is_elsewhere = !record.unread.is_empty() || events.any(|event| is_elsewhere(&event.detail));
    is_elsewhere.then_some(Unseen::Elsewhere)
}

/// The last command that can have run tests, failed, and did not succeed
/// after that.
pub(super) fn unseen_failure(record: &Record) -> Option<&str> {
    let mut last: HashMap<&str, (usize, bool)> = HashMap::new();
    for (at, (text, has_failed)) in unseen_commands(record).enumerate() {
        last.insert(text, (at, has_failed));
    }
    let failed = last.into_iter().filter(|(_, (_, has_failed))| *has_failed);
    failed.max_by_key(|(_, (at, _))| *at).map(|(text, _)| text)
}

/// The commands that are no known run and can have run tests, with whether
/// each failed.
fn unseen_commands(record: &Record) -> impl Iterator<Item = (&str, bool)> {
    record.activity.events.iter().filter_map(move |event| {
        let ActivityDetail::Command {
            command, status, ..
        } = &event.detail
        else {
            return None;
        };
        let text = record.texts.get(&event.seq).or(command.as_ref())?;
        let id = event.call_id.as_deref();
        let facts = id.and_then(|id| record.facts.commands.get(id));
        if facts.is_some_and(|facts| facts.refused) {
            return None;
        }
        let can_be = facts.is_some_and(|facts| facts.shows_tests) || may_run_tests(text);
        let exit_code = record
            .facts
            .exit_codes
            .iter()
            .find(|(of, _)| Some(of.as_str()) == id);
        // The shell found no such program.
        let is_started = !matches!(exit_code, Some((_, 126 | 127)));
        let has_failed = *status == Some(ActivityStatus::Error);
        (can_be && is_started).then_some((text.as_str(), has_failed))
    })
}

/// Whether a command that is no known run may run tests, by its words.
fn may_run_tests(command: &str) -> bool {
    let lower = command.to_ascii_lowercase();
    if !["test", "spec", "e2e", "act"]
        .iter()
        .any(|word| lower.contains(word))
    {
        return false;
    }
    let segments = commands_in(command);
    // What the known run of a command says is known.
    !segments.iter().any(|segment| run_at(segment).is_some())
        && segments.iter().any(speaks_of_tests)
}

fn speaks_of_tests(segment: &Segment) -> bool {
    let is_about = |word: &str| {
        name_kind(word) == Some(CheckKind::Test)
            || (word.contains(' ') && check_kind(word) == Some(CheckKind::Test))
    };
    let has =
        |args: &[String], words: &[&str]| args.iter().any(|arg| words.contains(&arg.as_str()));
    let is_container = |word: &String| CONTAINERS.contains(&tool_name(word).as_str());
    // What the image starts gets the rest: `docker compose run app test`.
    if let Some(at) = segment.words.iter().position(is_container) {
        // Names, folders and the like: `docker run -d --name test-db postgres`.
        const VALUES: &[&str] = &[
            "--name",
            "-n",
            "--network",
            "--net",
            "-v",
            "--volume",
            "--mount",
            "-e",
            "--env",
            "--env-file",
            "-p",
            "--publish",
            "-f",
            "--file",
            "-t",
            "--tag",
            "-w",
            "--workdir",
            "-u",
            "--user",
            "-l",
            "--label",
            "--hostname",
            "--project-name",
            "--cache-from",
        ];
        let args = &segment.words[at + 1..];
        let is_value = |at: usize| at > 0 && VALUES.contains(&args[at - 1].as_str());
        let mut words = args.iter().enumerate().filter(|(at, _)| !is_value(*at));
        return has(args, &["run", "exec", "build", "up", "bake"])
            && words.any(|(_, word)| !word.starts_with('-') && is_about(word));
    }
    let Some(launch) = launch(&segment.words) else {
        return false;
    };
    let Some((program, args)) = launch.program.split_first() else {
        return false;
    };
    if has(args, &["--help", "--version", "--list", "--dry-run", "-h"]) {
        return false;
    }
    let name = tool_name(program);
    // Runs the workflows of GitHub here.
    if name == "gh" {
        return args.first().is_some_and(|command| command == "act");
    }
    if is_known_program(&name) || known_tool(&name, args).is_some() {
        return false;
    }
    if is_interpreter(&name) {
        // `python run.py tests`; code is judged by what it prints.
        let mut words = args.iter().skip_while(|arg| arg.starts_with('-'));
        let is_code = args
            .first()
            .is_some_and(|arg| arg.starts_with('-') && arg != "-m");
        return !is_code && words.next().is_some() && words.any(|word| is_about(word));
    }
    let is_named = name.contains("test") && !name.contains("latest");
    let mut words = args
        .iter()
        .filter(|arg| !arg.starts_with('-') && !is_assignment(arg));
    is_named || words.any(|word| is_about(word))
}

/// Whether the output of `command`, which is no known run, shows that tests
/// ran all the same.
pub(crate) fn shows_tests(command: &str, output: &str) -> bool {
    if !may_be_result(output) {
        return false;
    }
    // Those that read a log or ask a service show what another run printed.
    let starts_others = |segment: &Segment| {
        let Some((program, args)) = segment.words.split_first() else {
            return false;
        };
        let name = tool_name(program);
        if name == "git" {
            // Its hooks can run tests.
            let command = args.get(skip_options(args, 0, GIT_OPTIONS));
            let hooked = [
                "commit",
                "push",
                "merge",
                "rebase",
                "am",
                "cherry-pick",
                "revert",
            ];
            return command.is_some_and(|command| hooked.contains(&command.as_str()));
        }
        CONTAINERS.contains(&name.as_str()) || !is_known_program(&name)
    };
    let segments = commands_in(command);
    !segments.iter().any(|segment| run_at(segment).is_some())
        && segments.iter().any(starts_others)
        && match said_at_end(output) {
            Some(Said::Failed { by, .. }) => by == By::Tests,
            Some(Said::Passed(line)) => line.is_some(),
            Some(Said::Unclear(_) | Said::PartFailed(_)) => true,
            _ => false,
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_can_run_tests_with_a_tool_that_is_not_known() {
        for command in [
            "apptester run",
            "gh act",
            "gh act -j build",
            "please test",
            "./waf test",
            "dagger call test",
            "parallel ::: 'npm test'",
            "docker build --target test .",
            "docker compose run --rm app test",
            "docker compose run --rm test",
            "docker compose up --exit-code-from tests",
            "podman run --rm app:test",
            "python run.py tests",
            "node scripts/run.mjs test",
            "cd api && mytool verify-specs",
        ] {
            assert!(may_run_tests(command), "{command}");
        }
        for command in [
            // Seen as what they are.
            "npm test",
            "pytest -q",
            // No tests.
            "apptester --help",
            "docker run -d --name test-db postgres",
            "docker ps --filter name=test",
            "docker compose logs test",
            "gh pr view 12",
            "gh workflow run test.yml",
            "git commit -m 'Add a test'",
            "git checkout test",
            "grep -rn test src",
            "cat test/a.test.ts",
            "ls test",
            "test -f package.json",
            "python -c \"print('test')\"",
            "python - <<'EOF'\nprint('test')\nEOF",
            "mkdir -p test/fixtures",
            "npm install vitest@latest",
            "psql test",
        ] {
            assert!(!may_run_tests(command), "{command}");
        }
    }

    #[test]
    fn the_output_of_a_command_can_show_tests() {
        let pytest = "building\n============ 5 passed in 0.10s ============\n";
        let vitest = " Test Files  1 failed (1)\n      Tests  1 failed | 4 passed (5)\n";
        for command in [
            "make",
            "make all",
            "./x.sh",
            "npm run all",
            "git commit -m 'Fix it'",
            "git -C web push origin HEAD",
            "python tools/release.py | tail -5",
            "python - <<'EOF'\nimport subprocess\nsubprocess.run(['pytest'])\nEOF",
            "docker compose up",
        ] {
            assert!(shows_tests(command, pytest), "{command}");
            assert!(shows_tests(command, vitest), "{command}");
            assert!(!shows_tests(command, "done\n"), "{command}");
            assert!(!shows_tests(command, "Found 0 errors.\n"), "{command}");
        }
        for command in [
            "npm test",
            "cat out.log",
            "tail -5 out.log",
            "grep -h passed logs/*.log",
            "gh run view 12 --log",
            "git log -3",
            "git show HEAD:docs/results.md",
        ] {
            assert!(!shows_tests(command, pytest), "{command}");
        }
    }
}
