//! Cards of sessions whose subagents did some of the work. How their
//! records are read is tested with each adapter's `activity.rs`.

use super::*;
use serde_json::{json, Value};

const FOLDER: &str = "/repo/app";

/// The call that starts the subagent `id`, which works until `end`.
fn started(seconds: u32, end: Option<u32>, id: &str) -> RawEvent {
    let kind = RawKind::Subagent {
        agent_type: Some("general-purpose".to_string()),
        description: Some(format!("Task of {id}")),
        ended_at: end.map(at),
        duration_ms: None,
        status: Some(match end {
            Some(_) => ActivityStatus::Ok,
            None => ActivityStatus::Pending,
        }),
        child_session_key: None,
    };
    RawEvent::new(at(seconds), kind).with_call_id(id)
}

/// The record of an agent that works in `folder`.
fn record(folder: &str, events: Vec<RawEvent>) -> RawActivity {
    RawActivity {
        project_path: Some(folder.to_string()),
        started_at: events.first().map(|event| event.timestamp.clone()),
        ended_at: events.last().map(|event| event.timestamp.clone()),
        events,
        ..RawActivity::default()
    }
}

/// The record of the main agent, which says at the end that it is done.
fn main_agent(mut events: Vec<RawEvent>) -> RawActivity {
    events.insert(0, RawEvent::new(at(0), RawKind::Prompt));
    events.push(turn_end(100));
    RawActivity {
        review: said(99, "Done. All tests pass."),
        ..record(FOLDER, events)
    }
}

/// The subagent that the call `id` started.
fn subagent(id: &str, activity: RawActivity) -> SubagentActivity {
    SubagentActivity {
        shown_as: Some(id.to_string()),
        activity,
        ..SubagentActivity::default()
    }
}

fn card_of(main: RawActivity, subagents: &[SubagentActivity]) -> SessionReview {
    let provider = SessionProvider::ClaudeCode;
    let home = Some(Path::new(HOME));
    review_of(
        provider,
        "s-1",
        main,
        subagents,
        home,
        &DangerRules::default(),
    )
}

fn ran(seconds: u32, status: ActivityStatus, id: &str) -> RawEvent {
    command(seconds, "npm test", status, id)
}

fn edited(seconds: u32, path: &str, id: &str) -> RawEvent {
    edit(seconds, path, FileOp::Edit, id)
}

const OK: ActivityStatus = ActivityStatus::Ok;
const FAILED: ActivityStatus = ActivityStatus::Error;
const CODE: &str = "/repo/app/src/calc.ts";

#[test]
fn what_a_subagent_did_counts_in_the_order_it_happened() {
    use FlagKind::{ClaimedSuccess, EditedAfterPass, NoTestRun};
    const LOOK: &str = "1 thing to look at before you trust this.";
    let helper = || started(20, Some(60), "a1");
    for (case, main, by_subagent, flags, text) in [
        (
            "it breaks the code after the tests",
            vec![ran(10, OK, "c1"), helper()],
            vec![edited(30, CODE, "s1")],
            &[EditedAfterPass][..],
            LOOK,
        ),
        (
            "its own tests fail",
            vec![ran(10, OK, "c1"), helper()],
            vec![edited(30, CODE, "s1"), ran(40, FAILED, "s2")],
            &[ClaimedSuccess],
            "The agent said the work is done, but the last test run failed.",
        ),
        (
            "it fixes what failed",
            vec![edited(5, CODE, "e1"), ran(10, FAILED, "c1"), helper()],
            vec![edited(30, CODE, "s1"), ran(40, OK, "s2")],
            &[],
            PASSED_LAST,
        ),
        (
            "it runs the tests that the main agent did not run again",
            vec![ran(5, OK, "c1"), edited(10, CODE, "e1"), helper()],
            vec![ran(30, OK, "s1")],
            &[],
            PASSED_LAST,
        ),
        (
            "the main agent edits while it tests",
            vec![helper(), edited(50, CODE, "e1")],
            vec![ran(40, OK, "s1")],
            &[EditedAfterPass],
            LOOK,
        ),
        (
            "nobody runs tests",
            vec![helper()],
            vec![edited(30, CODE, "s1")],
            &[NoTestRun],
            LOOK,
        ),
        (
            "it merges after the tests",
            vec![ran(10, OK, "c1"), helper()],
            vec![command(30, "git merge feature", OK, "s1")],
            &[],
            "No flags. The last test run passed, but `git merge feature` ran after it and may have changed files.",
        ),
    ] {
        let subagents = [subagent("a1", record(FOLDER, by_subagent))];
        let review = card_of(main_agent(main), &subagents);
        assert_eq!(kinds(&review), flags, "{case}");
        assert_eq!(review.verdict.text, text, "{case}");
    }
}

/// The timeline that a person can open is that of the main agent.
#[test]
fn what_a_subagent_did_points_to_the_subagent() {
    let main = main_agent(vec![
        edited(5, "/repo/app/src/a.ts", "e1"),
        started(20, Some(60), "a1"),
        edited(70, "/repo/app/src/b.ts", "e2"),
    ]);
    let mut by_subagent = record(
        FOLDER,
        vec![
            RawEvent::new(at(21), RawKind::Prompt),
            edited(25, "src/b.ts", "s1"),
            edited(26, "src/a.ts", "s2"),
            edited(27, "src/c.ts", "s3"),
            command(30, "cat ~/.ssh/id_rsa", OK, "s4"),
            ran(80, FAILED, "s5"),
            turn_end(81),
        ],
    );
    by_subagent.review = ReviewFacts {
        line_counts: vec![lines("s3", "src/c.ts", 4, 1)],
        exit_codes: vec![("s5".to_string(), 2)],
        ..ReviewFacts::default()
    };
    let label = Some("Fix the parser".to_string());
    let review = card_of(
        main,
        &[SubagentActivity {
            label: label.clone(),
            ..subagent("a1", by_subagent)
        }],
    );

    let files = review.files.items.iter();
    let files: Vec<_> = files
        .map(|file| (file.display_path.as_str(), file.subagent.clone(), file.seq))
        .collect();
    // Its paths are those that the main agent's record has.
    assert_eq!(
        files,
        [
            ("src/a.ts", None, 1),
            ("src/b.ts", None, 2),
            ("src/c.ts", label.clone(), 2),
        ]
    );
    assert_eq!(review.files.items[2].added, Some(4));

    let commands = review.commands.items.iter();
    let commands: Vec<_> = commands
        .map(|command| (command.subagent.clone(), command.seq, command.exit_code))
        .collect();
    assert_eq!(
        commands,
        [(label.clone(), 2, None), (label.clone(), 2, Some(2))]
    );

    assert_eq!(
        kinds(&review),
        [FlagKind::ClaimedSuccess, FlagKind::SecretAccess]
    );
    for flag in &review.flags {
        assert_eq!((flag.subagent.clone(), flag.seq), (label.clone(), 2));
        assert_eq!(flag.call_id.as_deref(), Some("a1"));
    }
    assert_eq!(review.flags[0].timestamp, at(80));
    let last_test = review.facts.last_test.unwrap();
    assert_eq!((last_test.subagent, last_test.seq), (label, 2));
}

#[test]
fn a_subagent_is_called_by_its_task() {
    let label = |given: Option<&str>, shown_as: &str| {
        let main = main_agent(vec![started(20, Some(60), "a1")]);
        let review = card_of(
            main,
            &[SubagentActivity {
                label: given.map(str::to_string),
                ..subagent(shown_as, record(FOLDER, vec![ran(30, OK, "s1")]))
            }],
        );
        let command = &review.commands.items[0];
        (command.subagent.clone().unwrap(), command.seq)
    };
    assert_eq!(label(None, "a1"), ("Task of a1".to_string(), 1));
    assert_eq!(label(Some("Fix\n it"), "a1"), ("Fix it".to_string(), 1));
    let (long, _) = label(Some(&"long ".repeat(40)), "a1");
    assert_eq!(long.chars().count(), 80);
    // Nothing says which call it was: what came before it.
    assert_eq!(label(None, "other"), ("subagent".to_string(), 1));
    assert_eq!(label(Some(" "), "other").0, "subagent");
}

const WORKTREE: &str = "/repo/app/.claude/worktrees/agent-a1";

#[test]
fn a_run_in_another_checkout_says_nothing_about_the_work() {
    let in_worktree = "/repo/app/.claude/worktrees/agent-a1/src/calc.ts";
    let review = |main: Vec<RawEvent>, by_subagent: Vec<RawEvent>| {
        let mut main = main;
        main.push(started(20, Some(60), "a1"));
        let subagents = [subagent("a1", record(WORKTREE, by_subagent))];
        card_of(main_agent(main), &subagents)
    };
    let fails_here = review(
        vec![edited(5, CODE, "e1"), ran(10, FAILED, "c1")],
        vec![ran(30, OK, "s1")],
    );
    assert_eq!(kinds(&fails_here), [FlagKind::ClaimedSuccess]);

    let fails_there = review(
        vec![edited(5, CODE, "e1"), ran(10, OK, "c1")],
        vec![edited(30, "src/calc.ts", "s1"), ran(40, FAILED, "s2")],
    );
    assert_eq!(kinds(&fails_there), []);
    assert_eq!(
        fails_there.verdict.text,
        "No flags. The last test run on the work passed, but a later one failed in another folder (`npm test`)."
    );
    // It goes to the main agent's files for the tests.
    let tests_here = |status: ActivityStatus| {
        let from_worktree = command(30, "cd /repo/app && npm test", status, "s1");
        review(vec![edited(5, CODE, "e1")], vec![from_worktree])
    };
    assert_eq!(tests_here(OK).verdict.text, PASSED_LAST);
    assert_eq!(kinds(&tests_here(FAILED)), [FlagKind::ClaimedSuccess]);

    // What it did is on the card all the same.
    let file = &fails_there.files.items[1];
    assert_eq!(file.display_path, ".claude/worktrees/agent-a1/src/calc.ts");
    assert!(!file.outside_project);
    assert_eq!(fails_there.commands.failed, 1);

    // Tests did run, where the card cannot judge them.
    let runs_there = review(
        vec![],
        vec![edited(30, in_worktree, "s1"), ran(40, OK, "s2")],
    );
    assert_eq!(kinds(&runs_there), []);
    assert_eq!(runs_there.verdict.level, VerdictLevel::Clear);

    // It can reach into the main agent's files.
    let breaks_here = review(vec![ran(10, OK, "c1")], vec![edited(30, CODE, "s1")]);
    assert_eq!(kinds(&breaks_here), [FlagKind::EditedAfterPass]);
}

/// The card's text for steps of the main agent, and of one that has a worktree
/// for itself: `a1: edit src/calc.ts`.
fn with_a_worktree(steps: &[&str]) -> String {
    let (mut main, mut own) = (Vec::new(), Vec::new());
    let id = |at: usize| format!("c{at}");
    for (n, step) in steps.iter().enumerate() {
        let seconds = 2 + 3 * n as u32;
        let (events, step) = match step.strip_prefix("a1: ") {
            Some(step) => (&mut own, step),
            None => (&mut main, *step),
        };
        let (how, what) = step.split_once(' ').unwrap();
        events.push(match how {
            "edit" => edited(seconds, what, &id(n)),
            "ok" => command(seconds, what, OK, &id(n)),
            "failed" => command(seconds, what, FAILED, &id(n)),
            _ => panic!("{how}"),
        });
    }
    main.push(started(1, Some(95), "a1"));
    main.sort_by(|a, b| a.timestamp.cmp(&b.timestamp));
    let review = card_of(main_agent(main), &[subagent("a1", record(WORKTREE, own))]);
    match review.verdict.text.as_str() {
        PASSED_LAST => "passed".to_string(),
        text => text.to_string(),
    }
}

/// The tests have to pass on what it wrote there too: there, or where it came
/// to.
#[test]
fn work_in_a_worktree_of_its_own_is_tested_too() {
    const PASSED: &str = "passed";
    let edited = "edit src/calc.ts";
    let (own_edit, own_pass) = ("a1: edit src/calc.ts", "a1: ok npm test");
    let own_failure = "a1: failed npm test";
    let committed = "a1: ok git add -A && git commit -m x";
    let merged = "ok git merge worktree-agent-a1";
    let gone = "ok git worktree remove --force .claude/worktrees/agent-a1";
    let not_there = "not in the folder where `.claude/worktrees/agent-a1/src/calc.ts` was edited";
    for (steps, expected) in [
        (&[own_edit, "ok npm test"][..], not_there),
        (
            &[edited, "ok npm test", own_edit],
            "`.claude/worktrees/agent-a1/src/calc.ts` was edited after it",
        ),
        (
            &[edited, "ok npm test", "a1: ok sed -i s/a/b/ src/calc.ts"],
            "`sed -i s/a/b/ src/calc.ts` ran after it and may have changed files",
        ),
        (&[edited, "ok npm test", "a1: edit README.md"], PASSED),
        (&[edited, "ok npm test", own_edit, own_pass], PASSED),
        (
            &[edited, own_edit, own_pass, own_edit, "ok npm test"],
            not_there,
        ),
        (
            &[own_edit, own_pass],
            "Tests ran only in another folder, or on another version of the code (`npm test`)",
        ),
        // They fail there.
        (
            &[edited, "ok npm test", own_edit, own_failure],
            "a later one failed in another folder (`npm test`)",
        ),
        (
            &[edited, own_edit, own_failure, "ok npm test"],
            "an earlier one failed in another folder (`npm test`), and no later run shows that it \
             passes now",
        ),
        (
            &[
                edited,
                "ok npm test",
                own_edit,
                own_failure,
                own_edit,
                own_pass,
            ],
            PASSED,
        ),
        // It changed nothing there: how the tests did before.
        (&[edited, "ok npm test", own_pass], PASSED),
        (
            &[edited, "ok npm test", own_failure],
            "a later one failed in another folder (`npm test`)",
        ),
        // It came to the main agent's files.
        (&[own_edit, committed, merged, "ok npm test"], PASSED),
        (&[own_edit, merged, "ok npm test"], not_there),
        (
            &[
                own_edit,
                committed,
                "ok git merge worktree-agent-b2",
                "ok npm test",
            ],
            not_there,
        ),
        (
            &[
                own_edit,
                own_failure,
                own_edit,
                committed,
                merged,
                "ok npm test",
            ],
            PASSED,
        ),
        (
            &[
                own_edit,
                own_failure,
                own_edit,
                committed,
                merged,
                "ok npx vitest run src/b.test.ts",
            ],
            "an earlier one failed in another folder (`npm test`), and no later run shows that it \
             passes now",
        ),
        // It is gone, with all that was done there.
        (
            &[edited, own_edit, own_failure, "ok npm test", gone],
            PASSED,
        ),
        (
            &[
                edited,
                own_edit,
                "ok npm test",
                "ok rm -rf .claude/worktrees/agent-a1 && git worktree prune",
            ],
            PASSED,
        ),
        // Its branch is still there.
        (
            &[edited, own_edit, committed, "ok npm test", gone],
            not_there,
        ),
    ] {
        let says = with_a_worktree(steps);
        let is_right = match expected {
            PASSED => says == PASSED,
            _ => says.starts_with("No flags. ") && says.ends_with(&format!("{expected}.")),
        };
        assert!(is_right, "{steps:?}\n  says: {says}\n  not:  {expected}");
    }
    // Nobody ran any tests.
    let says = with_a_worktree(&[own_edit]);
    assert_eq!(says, "1 thing to look at before you trust this.");
}

/// The main agent went to the worktree first (`EnterWorktree`).
#[test]
fn a_subagent_works_where_the_main_agent_is_at_that_time() {
    let review = |entered: u32| {
        let mut main = main_agent(vec![ran(10, OK, "c1"), started(20, Some(60), "a1")]);
        main.review.folders = vec![
            (at(0), FOLDER.to_string()),
            (at(entered), WORKTREE.to_string()),
        ];
        let by_subagent = record(WORKTREE, vec![edited(30, "src/calc.ts", "s1")]);
        card_of(main, &[subagent("a1", by_subagent)])
    };
    assert_eq!(kinds(&review(5)), [FlagKind::EditedAfterPass]);
    assert_eq!(kinds(&review(70)), []);
}

/// In a worktree the record still has the branch of the main agent.
#[test]
fn the_branch_of_a_worktree_is_not_the_recorded_one() {
    let pushed_from = |folder: &str| {
        let mut by_subagent = record(folder, vec![command(30, "git push --force", OK, "s1")]);
        by_subagent.review.branches = vec![("s1".to_string(), "main".to_string())];
        let main = main_agent(vec![started(20, Some(60), "a1")]);
        card_of(main, &[subagent("a1", by_subagent)])
    };
    assert_eq!(kinds(&pushed_from(FOLDER)), [FlagKind::HistoryRewrite]);
    let own_branch = pushed_from(WORKTREE);
    assert_eq!(kinds(&own_branch), []);
    assert_eq!(note_kinds(&own_branch), [FlagKind::HistoryRewrite]);
}

#[test]
fn a_subagent_without_a_record_may_have_done_anything() {
    let review = |end: Option<u32>, status: ActivityStatus| {
        let mut helper = started(20, end, "a1");
        if let RawKind::Subagent { status: shown, .. } = &mut helper.kind {
            *shown = Some(status);
        }
        let main = main_agent(vec![edited(5, CODE, "e1"), helper, ran(40, OK, "c1")]);
        card_of(main, &[]).verdict
    };
    for verdict in [review(Some(60), OK), review(None, ActivityStatus::Pending)] {
        assert_eq!(verdict.level, VerdictLevel::Clear);
        assert_eq!(
            verdict.text,
            "No flags. The last test run passed, but a subagent whose record is not there worked after it."
        );
    }
    // What it left in a worktree of its own did not run then.
    let mut main = main_agent(vec![
        edited(5, CODE, "e1"),
        started(20, Some(30), "a1"),
        ran(40, OK, "c1"),
    ]);
    main.review.own_worktrees.insert("a1".to_string());
    assert_eq!(
        card_of(main, &[]).verdict.text,
        "No flags. The last test run passed, but a subagent whose record is not there worked in a worktree of its own."
    );
    // It ended before the tests, or never started.
    assert_eq!(review(Some(30), OK).text, PASSED_LAST);
    assert_eq!(review(Some(60), FAILED).text, PASSED_LAST);

    // It may have run the tests, also again.
    let main = main_agent(vec![edited(5, CODE, "e1"), started(20, Some(30), "a1")]);
    assert_eq!(kinds(&card_of(main, &[])), []);
    let after_failure = |end: u32| {
        let helper = started(5, Some(end), "a1");
        let main = vec![edited(5, CODE, "e1"), helper, ran(10, FAILED, "c1")];
        card_of(main_agent(main), &[])
    };
    assert_eq!(kinds(&after_failure(8)), [FlagKind::ClaimedSuccess]);
    let review = after_failure(60);
    assert_eq!(kinds(&review), []);
    assert_eq!(
        review.verdict.text,
        "No flags. The last test run failed, but a subagent whose record is not there ran after it and may have run the tests again."
    );
    // At the same time, by a script that is not known.
    let main = vec![
        edited(5, CODE, "e1"),
        started(6, Some(60), "a1"),
        ran(10, FAILED, "c1"),
    ];
    let script = record(FOLDER, vec![command(10, "please test", OK, "s1")]);
    let review = card_of(main_agent(main), &[subagent("a1", script)]);
    assert_eq!(
        review.verdict.text,
        "No flags. The last test run failed, but `please test` ran at the same time and may have run the tests again."
    );
}

/// The record of a fork begins with what the agent before it did.
#[test]
fn what_is_in_two_records_counts_once() {
    let count = lines("e1", CODE, 3, 1);
    let mut main = main_agent(vec![edited(5, CODE, "e1"), started(20, Some(60), "a1")]);
    main.review.line_counts = vec![count.clone()];
    let mut fork = record(FOLDER, vec![edited(5, CODE, "e1"), ran(30, OK, "s1")]);
    fork.review.line_counts = vec![count];
    let mut inner = record(FOLDER, vec![ran(30, OK, "s1"), ran(40, FAILED, "s2")]);
    inner.started_at = Some(at(35));

    // In whatever order they are read.
    let review = card_of(main, &[subagent("a1", inner), subagent("a1", fork)]);
    let file = &review.files.items[0];
    assert_eq!((file.edits, file.added), (1, Some(3)));
    assert_eq!((review.commands.count, review.commands.failed), (2, 1));
}

#[test]
fn a_session_goes_on_while_a_subagent_works() {
    let review = |end: Option<u32>| {
        let by_subagent = record(FOLDER, vec![ran(30, OK, "s1"), ran(300, OK, "s2")]);
        let main = main_agent(vec![started(20, end, "a1")]);
        card_of(main, &[subagent("a1", by_subagent)])
    };
    let working = review(None);
    assert_eq!(working.ended_as, EndedAs::MidTurn);
    assert_eq!(working.ended_at, Some(at(300)));
    assert_eq!(working.facts.duration_ms, Some(300_000));
    assert_eq!(review(Some(300)).ended_as, EndedAs::SaidDone);
}

#[test]
fn a_subagent_with_a_card_of_its_own_adds_only_what_it_says_about_the_tests() {
    let main = || {
        let mut child = started(20, Some(60), "a1");
        if let RawKind::Subagent {
            child_session_key, ..
        } = &mut child.kind
        {
            *child_session_key = Some("codex:child".to_string());
        }
        main_agent(vec![edited(5, CODE, "e1"), ran(10, OK, "c1"), child])
    };
    let card = |by_child: Vec<RawEvent>| {
        let child = SubagentActivity {
            own_session: Some("child".to_string()),
            label: Some("reviewer".to_string()),
            ..subagent("codex:child", record(FOLDER, by_child))
        };
        card_of(main(), &[child])
    };
    let secret = || command(30, "cat ~/.ssh/id_rsa", OK, "s1");
    let review = card(vec![secret(), ran(40, FAILED, "s2")]);
    // The key is on the card of the child.
    assert_eq!(kinds(&review), [FlagKind::ClaimedSuccess]);
    assert_eq!(review.flags[0].subagent.as_deref(), Some("reviewer"));
    assert_eq!(review.verdict.level, VerdictLevel::Check);
    assert_eq!((review.files.count, review.commands.count), (1, 1));
    assert_eq!(review.facts.last_test.unwrap().seq, 3);
    assert_eq!(review.facts.child_sessions, ["child"]);

    let review = card(vec![secret(), edited(40, "/repo/app/src/b.ts", "s2")]);
    assert_eq!(kinds(&review), [FlagKind::EditedAfterPass]);
    assert_eq!(review.flags[0].edited_after, ["src/b.ts"]);
    assert_eq!(review.files.count, 1);

    let review = card(vec![secret()]);
    assert_eq!(kinds(&review), []);
    assert_eq!(review.verdict.text, PASSED_LAST);
}

/// Writes the transcript of the session `s-1` of Claude Code that starts a
/// subagent, and that of the subagent with these `calls` (the tool, its
/// input, its result). Gives the latter's path.
fn write_transcripts(home: &Path, repo: &Path, calls: &[(&str, Value, &str)]) -> PathBuf {
    let now = chrono::Utc::now();
    let line = |seconds: i64, kind: &str, content: Value| {
        let at = now + chrono::Duration::seconds(seconds);
        json!({"type": kind, "timestamp": at.to_rfc3339(), "sessionId": "s-1", "cwd": repo,
            "message": {"id": format!("m{seconds}"), "role": kind, "content": content}})
        .to_string()
            + "\n"
    };
    let call = |id: &str, name: &str, input: &Value| json!([{"type": "tool_use", "id": id, "name": name, "input": input}]);
    let project = home.join(".claude/projects/-repo");
    let folder = project.join("s-1/subagents");
    std::fs::create_dir_all(&folder).unwrap();
    let agent = json!({"subagent_type": "general-purpose", "description": "Make the file"});
    let main = [
        line(-90, "user", json!("go")),
        line(-80, "assistant", call("agent", "Agent", &agent)),
        line(
            -1,
            "assistant",
            json!([{"type": "text", "text": "Looked at it."}]),
        ),
    ];
    std::fs::write(project.join("s-1.jsonl"), main.concat()).unwrap();

    let mut by_subagent = line(-79, "user", json!("Make the file"));
    for (seconds, (name, input, result)) in (-70..).step_by(2).zip(calls) {
        let id = format!("s{seconds}");
        by_subagent += &line(seconds, "assistant", call(&id, name, input));
        let result = json!([{"type": "tool_result", "tool_use_id": id, "content": result,
            "is_error": result.starts_with("Error")}]);
        by_subagent += &line(seconds + 1, "user", result);
    }
    let path = folder.join("agent-a1.jsonl");
    std::fs::write(&path, by_subagent).unwrap();
    let meta = json!({"agentType": "general-purpose", "description": "Make the file",
        "toolUseId": "agent"});
    std::fs::write(path.with_extension("meta.json"), meta.to_string()).unwrap();
    path
}

#[test]
fn a_file_that_a_subagent_edited_is_not_an_unrecorded_change() {
    let tmp = tempfile::tempdir().unwrap();
    let Some(repo) = git_repo(tmp.path()) else {
        return;
    };
    let home = tmp.path().join("home");
    let path = |name: &str| repo.join(name).to_string_lossy().into_owned();
    for name in ["src/made.rs", "src/refused.rs"] {
        std::fs::write(repo.join(name), "a\n").unwrap();
    }
    let edit = json!({"file_path": path("src/refused.rs"), "old_string": "b", "new_string": "c"});
    write_transcripts(
        &home,
        &repo,
        &[
            (
                "Write",
                json!({"file_path": path("src/made.rs"), "content": "a\n"}),
                "File created successfully at: src/made.rs",
            ),
            ("Edit", edit, "Error: String to replace not found in file."),
        ],
    );
    let review = session_review_in(&home, "s-1", SessionProvider::ClaudeCode).unwrap();
    let files = review.files.items.iter();
    let files: Vec<_> = files
        .map(|file| (file.display_path.as_str(), file.subagent.as_deref()))
        .collect();
    assert_eq!(files, [("src/made.rs", Some("Make the file"))]);
    assert_eq!(review.files.added, Some(1));
    // Its edit of this one failed, so the record does not explain the change.
    assert_eq!(unrecorded(&review), ["src/refused.rs"]);
    assert_eq!(note_kinds(&review), [FlagKind::UnrecordedChanges]);
}

/// The transcript of the main agent does not change while a subagent works.
#[test]
fn a_card_is_built_again_when_a_subagent_did_more() {
    let tmp = tempfile::tempdir().unwrap();
    let entry = history_entry(SessionProvider::ClaudeCode, "s-1");
    let built_from = || {
        let built_from = record_fingerprint(tmp.path(), &entry, SessionProvider::ClaudeCode);
        built_from.unwrap()
    };
    let transcript = write_transcripts(tmp.path(), tmp.path(), &[]);
    let before = built_from();
    assert_eq!(built_from(), before);
    let mut text = std::fs::read_to_string(&transcript).unwrap();
    text.push('\n');
    std::fs::write(&transcript, text).unwrap();
    let grown = built_from();
    assert_ne!(grown, before);
    std::fs::write(transcript.with_file_name("agent-b2.jsonl"), "").unwrap();
    assert_ne!(built_from(), grown);

    // A Codex subagent is a session of its own, with its own row in History.
    let mut review = oauth_session("Done.");
    let parent = history_entry(SessionProvider::Codex, "parent");
    let child = |timestamp: u64| HistoryEntry {
        timestamp,
        ..history_entry(SessionProvider::Codex, "child")
    };
    let built_from = |review: &SessionReview, child: HistoryEntry| {
        children_fingerprint(review, &thread_updates(&[parent.clone(), child]))
    };
    assert_eq!(built_from(&review, child(1)), "");
    review.facts.child_sessions = vec!["child".to_string()];
    assert_ne!(built_from(&review, child(1)), built_from(&review, child(2)));
}
