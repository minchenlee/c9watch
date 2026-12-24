use super::*;

/// The commands as `words op`, those of a substitution after a `$`.
fn read(command: &str) -> Vec<String> {
    segments(command)
        .iter()
        .map(|s| {
            let mark = if s.list == 0 { "" } else { "$" };
            format!("{mark}{} {}", s.words.join(" "), s.op)
                .trim_end()
                .to_string()
        })
        .collect()
}

/// The words of a command's redirections: `1>out`, `2>&1`.
fn redirects(segment: &Segment) -> Vec<String> {
    segment
        .redirects
        .iter()
        .map(|r| {
            let fd = if r.fd == BOTH {
                "&".to_string()
            } else {
                r.fd.to_string()
            };
            let op = match r.kind {
                RedirectKind::Read => "<",
                RedirectKind::Text => "<<",
                RedirectKind::Write => ">",
                RedirectKind::Append => ">>",
                RedirectKind::Dup => ">&",
            };
            format!("{fd}{op}{}", r.target)
        })
        .collect()
}

#[test]
fn operators_and_quotes() {
    assert_eq!(
        read("cd web && npm test || echo 'a && b' ; ls | wc -l &"),
        [
            "cd web &&",
            "npm test ||",
            "echo a && b ;",
            "ls |",
            "wc -l &"
        ]
    );
    assert_eq!(
        read(r#"git commit -m "rm -rf / ; \"x\"" --no-verify"#),
        [r#"git commit -m rm -rf / ; "x" --no-verify"#]
    );
    let one = segments(r#"grep -n "event.key" src/a.ts 'b c'"#);
    assert_eq!(one[0].words, ["grep", "-n", "event.key", "src/a.ts", "b c"]);
    assert_eq!(one[0].quoted, [false, false, true, false, true]);
    assert_eq!(read(r"\rm -rf a\ b"), ["rm -rf a b"]);
    assert_eq!(read(r"printf $'it\'s\n' ; ls"), ["printf it's\n ;", "ls"]);
}

#[test]
fn a_line_break_ends_a_command() {
    assert_eq!(
        read("cd pkg\ncargo test\necho finished"),
        ["cd pkg ;", "cargo test ;", "echo finished"]
    );
    assert_eq!(
        read("cargo test \\\n  --workspace \\\n  -q"),
        ["cargo test --workspace -q"]
    );
    assert_eq!(read("ls |\n  wc -l"), ["ls |", "wc -l"]);
    assert_eq!(read("a &&\n\n b"), ["a &&", "b"]);
    assert_eq!(read("cargo test\n"), ["cargo test ;"]);
    assert_eq!(read("\r\nnpm test\r\n"), ["npm test ;"]);
}

#[test]
fn comments_are_not_commands() {
    assert_eq!(
        read("# run the tests; rm -rf ~\nnpm test # not; this\nls a#b"),
        ["npm test ;", "ls a#b"]
    );
}

#[test]
fn heredoc_bodies_are_text() {
    assert_eq!(
        read("cat > notes.md <<'EOF'\nrun `npm test`; don't $(rm -rf ~)\nEOF\nls"),
        ["cat ;", "ls"]
    );
    assert_eq!(
        read("python3 - <<'PY' | tail -3\nprint(1 << 2)\nPY\necho done"),
        ["python3 - |", "tail -3 ;", "echo done"]
    );
    assert_eq!(read("cat <<-EOF\n\tx; y\n\tEOF\nls"), ["cat ;", "ls"]);
    // The way an agent writes a commit message.
    assert_eq!(
        read("git add -A && git commit -m \"$(cat <<'EOF'\nFix the test (don't skip)\n\n- npm test\nEOF\n)\" && git push"),
        [
            "git add -A &&",
            "$cat ;",
            "git commit -m $(cat <<'EOF'\nFix the test (don't skip)\n\n- npm test\nEOF\n) &&",
            "git push"
        ]
    );
    assert_eq!(
        read("git commit -m \"$(cat <<'EOF'\nIt's one\nEOF)\" && ls"),
        [
            "$cat ;",
            "git commit -m $(cat <<'EOF'\nIt's one\nEOF) &&",
            "ls"
        ]
    );
    // A shift, not a heredoc.
    assert_eq!(read("echo $((1 << 2))\nls"), ["echo $((1 << 2)) ;", "ls"]);
    assert_eq!(read("cat <<< 'a; b'\nls"), ["cat ;", "ls"]);
}

#[test]
fn substitutions_are_lists_of_their_own() {
    assert_eq!(
        read("X=$(git rev-parse HEAD | cut -c1-7) make build"),
        [
            "$git rev-parse HEAD |",
            "$cut -c1-7",
            "X=$(git rev-parse HEAD | cut -c1-7) make build"
        ]
    );
    assert_eq!(
        read("echo \"now `date; id` $(a \"$(b)\")\""),
        [
            "$date ;",
            "$id",
            "$b",
            "$a $(b)",
            "echo now `date; id` $(a \"$(b)\")"
        ]
    );
    assert_eq!(
        read("diff <(sort a) <(sort b)"),
        ["$sort a", "$sort b", "diff <(sort a) <(sort b)"]
    );
    assert_eq!(
        read("echo ${x:-$(y)} $((1+2))"),
        ["echo ${x:-$(y)} $((1+2))"]
    );
}

#[test]
fn groups_give_their_operator_to_the_last_command() {
    assert_eq!(
        read("(cd web && npm test) | tail -5"),
        ["cd web &&", "npm test |", "tail -5"]
    );
    let all = segments("{ npm test; npm run lint; } 2>&1 | tail -5; ls");
    assert_eq!(all[0].op, ";");
    assert_eq!(all[1].op, "|");
    assert_eq!(redirects(&all[0]), ["2>&1"]);
    assert_eq!(redirects(&all[1]), ["2>&1"]);
    assert!(all[2].redirects.is_empty());
    assert_eq!(all[2].op, ";");
    // The group's redirections come first: the command's own win.
    let all = segments("{ a > x; b; } > y 2>&1");
    assert_eq!(redirects(&all[0]), ["1>y", "2>&1", "1>x"]);
    assert_eq!(redirects(&all[1]), ["1>y", "2>&1"]);
}

#[test]
fn branches_and_loops() {
    let all = segments("if [ -f package.json ]; then\n  npm test\nelse echo none; fi\nls");
    let shown: Vec<(String, bool)> = all
        .iter()
        .map(|s| (s.words.join(" "), s.conditional))
        .collect();
    assert_eq!(
        shown,
        [
            ("[ -f package.json ]".to_string(), true),
            ("npm test".to_string(), true),
            ("echo none".to_string(), true),
            ("ls".to_string(), false),
        ]
    );
    let all = segments("for d in api web 'c d'; do (cd \"$d\" && npm test) || exit 1; done; ls");
    assert_eq!(all[1].words, ["npm", "test"]);
    assert_eq!(all[1].op, "||");
    assert_eq!(all[1].times, Some(3));
    let words = |all: &[&str]| all.iter().map(|word| word.to_string()).collect::<Vec<_>>();
    assert_eq!(
        all[1].each,
        [("d".to_string(), words(&["api", "web", "c d"]))]
    );
    assert!(all[1].conditional);
    assert_eq!(all[3].words, ["ls"]);
    assert_eq!((all[3].times, all[3].conditional), (Some(1), false));
    let all = segments("for f in tests/*.sh; do bash $f; done");
    assert_eq!(all[0].times, None);
    let all = segments("while read -r f; do rm \"$f\"; done < <(git ls-files)");
    assert_eq!(all[0].words, ["read", "-r", "f"]);
    assert_eq!(all[1].words, ["rm", "$f"]);
    assert_eq!(all[2].words, ["git", "ls-files"]);
    assert_eq!(all[2].list, 1);
    assert_eq!(all.len(), 3);
    assert_eq!(
        read("case \"$1\" in a|b) npm test;; *) ls ;; esac; pwd"),
        ["npm test ;", "ls ;", "pwd"]
    );
    // A definition runs nothing.
    let all = segments("run() {\n  npm test\n}\nls");
    assert_eq!(all[0].words, ["npm", "test"]);
    assert!(all[0].conditional);
    assert!(!all[1].conditional);
    // `[[ … ]]` holds no operators.
    assert_eq!(
        read("[[ -n $x && $y < 3 ]] && npm test"),
        ["[[ -n $x && $y < 3 ]] &&", "npm test"]
    );
    assert!(segments("! npm test")[0].negated);
}

#[test]
fn redirections_are_not_words() {
    let all = segments("npm test > /tmp/out.log 2>&1 < in; rm -rf dist 2>/dev/null; x &> y; a >>b");
    assert_eq!(all[0].words, ["npm", "test"]);
    assert_eq!(redirects(&all[0]), ["1>/tmp/out.log", "2>&1", "0<in"]);
    assert_eq!(all[1].words, ["rm", "-rf", "dist"]);
    assert_eq!(redirects(&all[1]), ["2>/dev/null"]);
    assert_eq!(redirects(&all[2]), ["&>y"]);
    assert_eq!(redirects(&all[3]), ["1>>b"]);
    assert_eq!(redirects(&segments("make |& tee log")[0]), ["2>&1"]);
    assert_eq!(redirects(&segments("make >& log")[0]), ["&>log"]);
    assert_eq!(segments("echo 2 > f")[0].words, ["echo", "2"]);
}

#[test]
fn scripts_are_read_in_place() {
    assert_eq!(
        read("bash -lc 'cd web && npm test' | tail -3"),
        ["cd web &&", "npm test |", "tail -3"]
    );
    assert_eq!(
        read("sudo bash -c \"echo x > /etc/hosts; id\" && ls"),
        ["echo x ;", "id &&", "ls"]
    );
    assert!(segments("sudo bash -c 'id'")[0].elevated);
    assert_eq!(read("eval \"npm test\"; ls"), ["npm test ;", "ls"]);
    assert_eq!(
        read("bash <<'EOF'\nset -e\nnpm test\nEOF\nls"),
        ["set -e ;", "npm test ;", "ls"]
    );
    // The script of another program is an argument.
    assert_eq!(
        read("docker run --rm alpine sh -c 'rm -rf /data'"),
        ["docker run --rm alpine sh -c rm -rf /data"]
    );
    assert_eq!(read("bash scripts/x.sh -c y"), ["bash scripts/x.sh -c y"]);
    let all = segments("bash -c 'npm test; ls' > out.log | wc -l");
    assert_eq!(redirects(&all[0]), ["1>out.log"]);
    assert_eq!(all[1].op, "|");
}

/// The command's own list as a tree: `( … )` a subshell, `{ … }` a group,
/// `[ … ]` a branch, a loop or a function.
fn shape(command: &str) -> String {
    fn write(segments: &[Segment], steps: &[Step]) -> String {
        let texts: Vec<String> = steps
            .iter()
            .map(|step| {
                let text = match &step.part {
                    Part::Command(index) => segments[*index].words.join(" "),
                    Part::Group(kind, inner) => {
                        let (open, close) = match kind {
                            Group::Brace | Group::Function => ('{', '}'),
                            Group::Subshell | Group::Shell => ('(', ')'),
                            Group::Branch => ('[', ']'),
                        };
                        format!("{open}{}{close}", write(segments, inner))
                    }
                };
                format!("{text}{}", step.op)
            })
            .collect();
        texts.join(" ")
    }
    let segments = segments(command);
    write(&segments, &steps(&segments, 0))
}

#[test]
fn groups_are_a_tree() {
    for (command, expected) in [
        ("a && b; c", "a&& b; c"),
        (
            "npm test || { echo no; exit 1; }",
            "npm test|| {echo no; exit 1}",
        ),
        ("(cd web && a) | tail -5 && b", "(cd web&& a)| tail -5&& b"),
        ("( (a; b) | c ) || d", "((a; b)| c)|| d"),
        ("bash -c 'a; b' | c; d", "(a; b)| c; d"),
        ("(bash -c 'a; b') && d", "((a; b))&& d"),
        ("eval 'a; b' && d", "{a; b}&& d"),
        ("if a; then b; else c; fi && d", "[a; b; c]&& d"),
        ("for i in 1 2; do (a; b) || c; done; d", "[(a; b)|| c]; d"),
        ("f() { a; b; }; c", "[a; b]; c"),
        ("f() ( a; b ); c", "[a; b]; c"),
        ("{ x=$(a; b); c; } | d", "{x=$(a; b); c}| d"),
        ("(a &) && b", "(a&)&& b"),
        ("( (a; b) &); c", "((a; b)); c"),
        ("{ a; b", "a; b"),
        ("set -e\na\nb\n", "set -e; a; b;"),
    ] {
        assert_eq!(shape(command), expected, "{command}");
    }
}

#[test]
fn shell_options() {
    let flags = |command: &str| {
        let all = segments(command);
        let last = all.last().unwrap();
        (last.pipefail, last.errexit)
    };
    assert_eq!(flags("npm test"), (false, false));
    assert_eq!(flags("set -euo pipefail\nnpm test"), (true, true));
    assert_eq!(flags("set -o pipefail; npm test"), (true, false));
    assert_eq!(flags("set -e; set +e; npm test"), (false, false));
    assert_eq!(flags("bash -eo pipefail -c 'npm test'"), (true, true));
    assert_eq!(flags("bash -lc 'npm test'"), (false, false));
    assert_eq!(flags("setopt pipefail; npm test"), (true, false));
    // Only from there on, and not outside a subshell.
    assert!(!segments("npm test | cat; set -o pipefail")[0].pipefail);
    assert_eq!(flags("(set -e; a); npm test"), (false, false));
    // `set` in a pipe is in a shell of its own, and may not run after `||`.
    assert_eq!(flags("set -e | cat; npm test"), (false, false));
    assert_eq!(flags("a || set -e; npm test"), (false, false));
    // After `&&` it runs only when what is before it worked: it holds to the
    // end of that list.
    assert_eq!(flags("a && set -e && npm test"), (false, true));
    assert_eq!(
        flags("a && set -eo pipefail && b; npm test"),
        (false, false)
    );
    assert_eq!(flags("set -e; a && set +e; npm test"), (false, true));
    assert_eq!(flags("set -e & npm test"), (false, false));
}

#[test]
fn a_script_that_runs_again_and_again_is_read_as_a_loop() {
    let segments = segments_of("xargs sh -c 'a; b'; c", &|words| {
        let text = script_of(&words[1..])?;
        Some(Script {
            text: Some(text),
            remote: false,
            once: false,
        })
    });
    let read: Vec<_> = segments
        .iter()
        .map(|s| (s.words.join(" "), s.times, s.conditional))
        .collect();
    assert_eq!(
        read,
        [
            ("a".to_string(), None, true),
            ("b".to_string(), None, true),
            ("c".to_string(), Some(1), false),
        ]
    );
}

#[test]
fn the_program_after_its_wrappers() {
    let program = |command: &str| {
        let all = segments(command);
        let found = program_at(&all[0].words).unwrap();
        (all[0].words[found.at].clone(), found.elevated)
    };
    assert_eq!(program("A=1 B=2 npm test"), ("npm".to_string(), false));
    assert_eq!(program("env -i A=1 npm test"), ("npm".to_string(), false));
    assert_eq!(program("env"), ("env".to_string(), false));
    assert_eq!(program("sudo -u root rm x"), ("rm".to_string(), true));
    assert_eq!(program("sudo -v"), ("sudo".to_string(), true));
    assert_eq!(
        program("timeout -k 5 300 nice -n 5 cargo test"),
        ("cargo".to_string(), false)
    );
    assert_eq!(program("command -v npm"), ("command".to_string(), false));
    assert_eq!(program("time -p npm test"), ("npm".to_string(), false));
    assert_eq!(program_at(&["A=1".to_string()]), None);
    assert!(is_assignment("FOO=a b"));
    assert!(!is_assignment("--x=y"));
    assert!(!is_assignment("a/b=c"));
}

#[test]
fn text_that_is_not_shell_gives_what_can_be_read() {
    for text in [
        "",
        "\n\n",
        "'",
        "\"",
        "$(",
        "`",
        "((",
        "a <<",
        "a <<EOF",
        "a <<EOF\nb",
        "case x in",
        "for",
        "if",
        "fi",
        "done | x",
        ") a",
        "a )",
        "}",
        "{",
        "\\",
        "a \\",
        "[[ a",
        "x() (",
        "${",
        "a > ",
        "a 2>&",
        "bash -c",
        "bash -c ''",
        "eval",
        "a | | b",
        "&& a",
        "function",
        "a=(b",
        "echo $'",
    ] {
        let _ = segments(text);
    }
    // Deep nesting ends.
    let deep = format!("{}x{}", "$(".repeat(60), ")".repeat(60));
    assert!(!segments(&deep).is_empty());
    let deep = format!("{}x{}", "(".repeat(60), ")".repeat(60));
    let _ = segments(&deep);
}
