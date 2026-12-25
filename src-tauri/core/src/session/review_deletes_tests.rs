use super::*;

const PROJECT: &str = "/Users/dev/app";

/// The card of a session that ran `steps` in `project`, each a command: `rm
/// -rf ~/lab`, `failed git clone …`, `refused rm …`; or `Read ~/lab/a.md`, or
/// `in ~/lab` when it goes on in another folder.
fn card_of(project: &str, steps: &[&str]) -> SessionReview {
    let mut facts = ReviewFacts::default();
    let mut events = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        let at = format!("2026-01-01T14:00:{index:02}.000Z");
        let id = format!("c{index}");
        let (how, rest) = step.split_once(' ').unwrap_or_default();
        let path = rest.replace('~', HOME);
        let kind = match how {
            "in" => {
                facts.folders.push((at, path));
                continue;
            }
            "Read" => RawKind::ToolCall {
                tool: how.to_string(),
                target: Some(path),
                ended_at: Some(at.clone()),
                status: Some(ActivityStatus::Ok),
            },
            _ => {
                let has_failed = matches!(how, "failed" | "refused");
                let refused = how == "refused";
                facts.commands.entry(id.clone()).or_default().refused = refused;
                RawKind::Command {
                    tool: "Bash".to_string(),
                    text: Some(if has_failed { rest } else { step }.to_string()),
                    ended_at: Some(at.clone()),
                    duration_ms: None,
                    status: Some(match has_failed {
                        true => ActivityStatus::Error,
                        false => ActivityStatus::Ok,
                    }),
                    recorded_as: None,
                }
            }
        };
        events.push(RawEvent::new(at, kind).with_call_id(&id));
    }
    let raw = RawActivity {
        project_path: Some(project.to_string()),
        events,
        review: facts,
        ..RawActivity::default()
    };
    card(SessionProvider::ClaudeCode, raw, Some(Path::new(HOME)))
}

/// What the card flags as deleted.
fn deleted(steps: &[&str]) -> Vec<String> {
    deleted_in(PROJECT, steps)
}

fn deleted_in(project: &str, steps: &[&str]) -> Vec<String> {
    let flags = card_of(project, steps).flags.into_iter();
    let mut deletes = flags.filter(|flag| flag.rule.as_deref() == Some("rm-rf-wide"));
    deletes.next().map(|flag| flag.paths).unwrap_or_default()
}

const NONE: [&str; 0] = [];

#[test]
fn what_nobody_misses() {
    for command in [
        "cd ~/beta && rm -rf $T/shots",
        "cd ~/beta && T=/var/folders/ab/cd/T; rm -rf $T/shots-one; ls $T/shots-one",
        "cd ~/beta && T=$(mktemp -d); for f in a b; do cp $f $T; done; rm -rf $T",
        "cd ~/beta && scripts/shots.sh light; rm -rf $TMPDIR/shots",
        "S=/private/tmp/ab/scratchpad; rm -rf $S/out-a; scripts/shots.sh themes/a $S/out-a",
        "cd ~/beta && git status; rm -rf test-results playwright-report",
        "rm -rf ~/.cache/cargo-target/app && echo done; df -h ~",
        "rm -rf ~/.local/share/claude/versions/2.1.1 ~/.nvm/versions/node/v18.1.0",
        "rm -rf ~/Library/Caches/com.example.app ~/.npm/_npx/0a1b",
        "rm -rf /tmp/app-target /tmp/app-shots-*",
        "rm -rf dist src/old",
    ] {
        assert_eq!(deleted(&[command]), NONE, "{command}");
    }
}

#[test]
fn what_the_session_made() {
    for steps in [
        // It is made again.
        &["rm -rf ~/work/out-a; scripts/shots.sh themes/a ~/work/out-a"][..],
        &["rm -rf ~/work/lab && cp -R dist ~/work/lab"],
        &["D=~/work/trial; mkdir -p $D && cd $D && rm -rf dl && gh run download 12 -n app -D dl"],
        &["D=~/work/trial; rm -rf $D; mkdir -p $D/one"],
        // It was not there before.
        &["mkdir ~/lab", "cd ~/lab && touch a", "rm -rf ~/lab"],
        &[
            "git clone https://example.com/dev/lib.git ~/lib",
            "ls ~/lib",
            "rm -rf ~/lib",
        ],
        &["cd ~/work && gh repo clone dev/lib", "rm -rf ~/work/lib"],
        &[
            "git worktree add -b fix ../app-fix main",
            "cd ../app-fix && npm test",
            "rm -rf ../app-fix",
        ],
        &[
            "rm -rf ~/work/lab && npm run lab",
            "ls ~/work/lab",
            "rm -rf ~/work/lab/a",
        ],
        // The first that names it makes it.
        &[
            "mkdir -p ~/work/lab/one",
            "ls ~/work/lab",
            "rm -rf ~/work/lab/one",
        ],
        &["mkdir -p ~/work/lab", "rm -rf ~/work/lab/shots-*"],
        &[
            "scripts/render.sh light ~/work/shots",
            "ls ~/work/shots",
            "rm -rf ~/work/shots",
        ],
        &[
            "python3 render.py light ~/work/shots",
            "rm -rf ~/work/shots",
        ],
        &["node shots.mjs --out ~/work/shots", "rm -rf ~/work/shots"],
        &["APP_OUT=~/work/shots node shots.mjs", "rm -rf ~/work/shots"],
        &[
            "failed mkdir -p ~/work/lab && npm test > ~/work/lab/log",
            "rm -rf ~/work/lab",
        ],
    ] {
        let last = &steps[steps.len() - 1..];
        let flagged = deleted(steps);
        let is_first_flagged = steps[0].starts_with("rm") && steps.len() > 1;
        if is_first_flagged {
            assert_eq!(flagged, ["~/work/lab"], "{steps:?}");
        } else {
            assert_eq!(flagged, NONE, "{steps:?}");
            // Without what came before it is a flag.
            assert!(steps.len() == 1 || !deleted(last).is_empty(), "{last:?}");
        }
    }
}

#[test]
fn what_was_there_before() {
    for (steps, expected) in [
        (&["rm -rf ~"][..], "~"),
        (&["rm -rf /"], "/"),
        (&["rm -rf ~/Documents"], "~/Documents"),
        (&["rm -rf ~/Documents && mkdir ~/Documents"], "~/Documents"),
        (
            &["mkdir -p ~/Documents", "rm -rf ~/Documents"],
            "~/Documents",
        ),
        (&["rm -rf ../other"], "~/other"),
        (&["cd ~/work && rm -rf *"], "~/work"),
        (&["rm -rf ~/work/shots-*"], "~/work/shots-*"),
        (&["ls ~/work/lab", "rm -rf ~/work/lab"], "~/work/lab"),
        (
            &["cd ~/work/lab && ls", "rm -rf ~/work/lab; mkdir ~/work/lab"],
            "~/work/lab",
        ),
        (&["Read ~/work/lab/a.md", "rm -rf ~/work/lab"], "~/work/lab"),
        (
            &["cp -R ~/work/lab copy", "rm -rf ~/work/lab"],
            "~/work/lab",
        ),
        (
            &["python3 convert.py ~/work/photos", "rm -rf ~/work/photos"],
            "~/work/photos",
        ),
        // It does not say that the folder above was not there.
        (
            &["mkdir -p ~/work/lab/new", "rm -rf ~/work/lab"],
            "~/work/lab",
        ),
        (
            &["git clone https://example.com/a ~/work/a", "rm -rf ~/work"],
            "~/work",
        ),
        (
            &[
                "failed git clone https://example.com/a ~/work/a",
                "rm -rf ~/work/a",
            ],
            "~/work/a",
        ),
        (&["refused mkdir ~/lab", "rm -rf ~/lab"], "~/lab"),
        (&["in ~/beta", "rm -rf src"], "~/beta/src"),
    ] {
        assert_eq!(deleted(steps), [expected], "{steps:?}");
    }
    let several = [
        "for d in a b; do rm -rf ~/work/$d; done",
        "rm -rf ~/work/{b,c}",
    ];
    assert_eq!(deleted(&several), ["~/work/a", "~/work/b", "~/work/c"]);
    // A session in the home folder has no project there.
    assert_eq!(
        deleted_in(HOME, &["rm -rf Documents/lab"]),
        ["Documents/lab"]
    );
    assert_eq!(
        deleted_in("/Users/dev/work/app", &["rm -rf ~/work"]),
        ["~/work"]
    );
}

#[test]
fn a_delete_is_flagged_once_and_counted() {
    let title = "Deleted recursively at /, ~ or outside the project";
    let review = card_of(
        PROJECT,
        &["rm -rf ~/a", "failed rm -rf ~/b", "refused rm -rf ~/c"],
    );
    assert_eq!(review.flags.len(), 1);
    assert_eq!(
        review.flags[0].title,
        format!("{title} (2 times, 1 failed)")
    );
    assert_eq!(review.flags[0].paths, ["~/a", "~/b"]);
    assert_eq!(review.notes[0].title, format!("{title} (refused)"));
    assert_eq!(review.notes[0].paths, ["~/c"]);
    // What is not flagged is noted.
    let review = card_of(PROJECT, &["rm -rf src/a", "rm -rf dist", "rm -rf ~/a"]);
    assert_eq!(note_kinds(&review), [FlagKind::DiscardsWork]);
    assert_eq!(review.notes[0].command.as_deref(), Some("rm -rf src/a"));
}
