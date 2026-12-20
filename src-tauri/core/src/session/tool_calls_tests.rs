use super::*;

const T: &str = "2026-01-01T00:00:00.000Z";

fn row(message_type: MessageType, content: &str) -> ConversationMessage {
    ConversationMessage::text(T.into(), message_type, content.into())
}

fn use_(tool: &str, id: &str, input: serde_json::Value) -> ConversationMessage {
    let pretty = serde_json::to_string_pretty(&input).unwrap();
    row(MessageType::ToolUse, &format!("[{tool}] {id} - {pretty}"))
}

fn plain_use(content: &str) -> ConversationMessage {
    row(MessageType::ToolUse, content)
}

fn result(content: &str) -> ConversationMessage {
    row(MessageType::ToolResult, content)
}

fn result_of(id: &str, content: &str, is_error: bool) -> ConversationMessage {
    let mut message = result(content);
    message.tool_use_id = Some(id.into());
    message.is_error = is_error;
    message
}

fn say(content: &str) -> ConversationMessage {
    row(MessageType::Assistant, content)
}

/// Annotated, in the full form `view` prints.
fn annotated(mut messages: Vec<ConversationMessage>) -> Vec<ConversationMessage> {
    annotate(&mut messages);
    expand(&mut messages);
    messages
}

fn call(message: &ConversationMessage) -> &ToolCall {
    message.tool_call.as_ref().expect("tool call")
}

fn res(message: &ConversationMessage) -> &ToolResultFacts {
    message.tool_result.as_ref().expect("tool result")
}

fn input(message: &ConversationMessage) -> serde_json::Value {
    serde_json::from_str(call(message).input.as_ref().unwrap().get()).unwrap()
}

#[test]
fn parses_the_tool_use_shapes() {
    let m = annotated(vec![
        use_("Bash", "toolu_1", serde_json::json!({ "command": "ls" })),
        use_("web_search", "unknown", serde_json::json!({})),
        plain_use(r#"read {"path":"a.ts"}"#),
        plain_use("view"),
        plain_use("[apply_patch] c1 - *** Begin Patch\n"),
        plain_use("Read src/index.ts"),
        plain_use(""),
    ]);
    assert_eq!(call(&m[0]).name, "Bash");
    assert_eq!(call(&m[0]).call_id.as_deref(), Some("toolu_1"));
    assert_eq!(input(&m[0]), serde_json::json!({ "command": "ls" }));
    assert_eq!(call(&m[0]).kind, ToolKind::Command);
    assert_eq!(call(&m[0]).command.as_deref(), Some("ls"));
    assert_eq!(
        call(&m[1]).call_id,
        None,
        "Codex writes unknown without an id"
    );
    assert_eq!(call(&m[2]).name, "read", "Pi and OpenCode");
    assert_eq!(input(&m[2]), serde_json::json!({ "path": "a.ts" }));
    assert_eq!(call(&m[3]).name, "view", "Copilot: the name only");
    assert_eq!(input(&m[3]), serde_json::Value::Null);
    assert_eq!(
        input(&m[4]),
        serde_json::json!("*** Begin Patch\n"),
        "text input stays text"
    );
    assert_eq!(input(&m[5]), serde_json::json!("src/index.ts"));
    assert_eq!(call(&m[6]).name, "");
    assert_eq!(input(&m[6]), serde_json::Value::Null);
}

#[test]
fn an_own_id_wins_over_the_text() {
    let mut message = use_("Bash", "text_id", serde_json::json!({ "command": "ls" }));
    message.tool_use_id = Some("own".into());
    let m = annotated(vec![message]);
    assert_eq!(call(&m[0]).call_id.as_deref(), Some("own"));
}

#[test]
fn json_input_keeps_its_key_order() {
    let m = annotated(vec![plain_use(
        "[mcp__github__create_pull_request] m - {\"title\": \"OAuth\", \"draft\": true}",
    )]);
    let text = serde_json::to_string(&m[0].tool_call).unwrap();
    let title = text.find("\"title\"").unwrap();
    let draft = text.find("\"draft\"").unwrap();
    assert!(title < draft, "{text}");
    assert_eq!(call(&m[0]).kind, ToolKind::Mcp);
    assert_eq!(
        call(&m[0]).mcp,
        Some(McpTool {
            server: "github".into(),
            tool: "create_pull_request".into()
        })
    );
}

#[test]
fn parses_results_with_the_id_beside_the_text_or_in_it() {
    let m = annotated(vec![
        result_of("t1", "done", true),
        result("[Result] call_1: ok"),
        result("[Error] call_6: permission denied"),
        result("plain"),
        result_of("t", "[Result] x: y", false),
    ]);
    assert_eq!(res(&m[0]).call_id.as_deref(), Some("t1"));
    assert!(res(&m[0]).is_error);
    assert_eq!(res(&m[0]).output, None, "the content is the output");
    assert_eq!(res(&m[1]).call_id.as_deref(), Some("call_1"));
    assert_eq!(res(&m[1]).output.as_deref(), Some("ok"));
    assert!(!res(&m[1]).is_error);
    assert_eq!(res(&m[2]).output.as_deref(), Some("permission denied"));
    assert!(res(&m[2]).is_error);
    assert_eq!(res(&m[3]).call_id, None);
    assert_eq!(res(&m[4]).output, None, "an id beside the text wins");
    assert!(
        m.iter().all(|r| res(r).pair_key.is_none()),
        "no calls to pair with"
    );
}

#[test]
fn pairs_results_by_id_then_in_order_within_a_run() {
    let m = annotated(vec![
        say("go"),
        use_("Read", "a", serde_json::json!({ "file_path": "/p/a.ts" })),
        use_("Read", "b", serde_json::json!({ "file_path": "/p/b.ts" })),
        result_of("b", "B", false),
        result_of("a", "A", false),
        say("next"),
        use_("Bash", "c", serde_json::json!({ "command": "ls" })),
        result("no id"),
        result("orphan"),
        say("end"),
    ]);
    let key = |i: usize| call(&m[i]).pair_key.clone();
    assert_eq!(res(&m[4]).pair_key, Some(key(1)));
    assert_eq!(res(&m[3]).pair_key, Some(key(2)));
    assert_eq!(
        res(&m[7]).pair_key,
        Some(key(6)),
        "a result without an id goes to the first open call of its run"
    );
    assert_eq!(res(&m[8]).pair_key, None, "an orphan");
    assert!(call(&m[1]).answered && call(&m[2]).answered && call(&m[6]).answered);
}

#[test]
fn a_result_without_an_id_prefers_a_call_without_one() {
    let m = annotated(vec![
        use_("Read", "a", serde_json::json!({ "file_path": "x" })),
        plain_use("read {\"path\":\"y\"}"),
        result("Y"),
        result("[Result] a: X"),
    ]);
    assert_eq!(res(&m[2]).pair_key, Some(call(&m[1]).pair_key.clone()));
    assert_eq!(res(&m[3]).pair_key, Some(call(&m[0]).pair_key.clone()));
}

#[test]
fn a_run_ends_at_any_other_row() {
    let m = annotated(vec![plain_use("read a"), say("between"), result("A")]);
    assert!(!call(&m[0]).answered);
    assert_eq!(res(&m[2]).pair_key, None);
}

#[test]
fn a_pi_failure_marks_its_call_failed() {
    let m = annotated(vec![
        plain_use(r#"write {"path":"/p/a.ts","content":"x"}"#),
        result("write failed: permission denied"),
    ]);
    assert!(call(&m[0]).failed);
    assert_eq!(call(&m[0]).paths, ["/p/a.ts"]);
    assert_eq!(res(&m[1]).output, None);
}

#[test]
fn an_error_result_marks_its_call_failed() {
    let m = annotated(vec![
        use_("Bash", "x", serde_json::json!({ "command": "npm test" })),
        result_of("x", "boom", true),
        use_("Bash", "y", serde_json::json!({ "command": "true" })),
        result_of("y", "", false),
    ]);
    assert!(call(&m[0]).failed);
    assert!(!call(&m[2]).failed);
}

#[test]
fn codex_commands_array_commands_json_output_and_exit_codes() {
    let m = annotated(vec![
        use_(
            "shell",
            "c",
            serde_json::json!({ "command": ["bash", "-lc", "cargo test"] }),
        ),
        result(r#"[Result] c: {"output":"failed","metadata":{"exit_code":101}}"#),
        use_("exec_command", "d", serde_json::json!({ "cmd": "ls" })),
        result("[Result] d: Process exited with code 0\nOutput:\na"),
        use_(
            "exec_command",
            "e",
            serde_json::json!({ "cmd": ["git", "status"] }),
        ),
        result("[Result] e: Exit code: 2\nWall time: 1s"),
    ]);
    assert_eq!(call(&m[0]).command.as_deref(), Some("cargo test"));
    assert!(call(&m[0]).failed);
    assert_eq!(call(&m[0]).exit_code, Some(101));
    assert_eq!(
        res(&m[1]).output.as_deref(),
        Some("failed"),
        "the envelope unwrapped"
    );
    assert_eq!(call(&m[2]).command.as_deref(), Some("ls"));
    assert!(!call(&m[2]).failed);
    assert_eq!(call(&m[2]).exit_code, Some(0));
    assert_eq!(
        res(&m[3]).output.as_deref(),
        Some("Process exited with code 0\nOutput:\na")
    );
    assert_eq!(call(&m[4]).command.as_deref(), Some("git status"));
    assert!(call(&m[4]).failed);
    assert_eq!(call(&m[4]).exit_code, Some(2));
}

#[test]
fn an_exit_code_counts_only_for_commands() {
    let m = annotated(vec![
        use_(
            "Read",
            "r",
            serde_json::json!({ "file_path": "/p/notes.md" }),
        ),
        result_of("r", "Exit code 1 is what the doc says", false),
    ]);
    assert!(!call(&m[0]).failed);
    assert_eq!(call(&m[0]).exit_code, None);
}

#[test]
fn changed_paths_of_edits_writes_and_patches() {
    let m = annotated(vec![
        use_(
            "Edit",
            "e",
            serde_json::json!({ "file_path": "/p/a.ts", "old_string": "a", "new_string": "b" }),
        ),
        use_("Write", "w", serde_json::json!({ "path": "/p/new.ts", "content": "x" })),
        plain_use("[apply_patch] c - *** Begin Patch\n*** Update File: src/x.rs\n@@\n-old\n+new\n*** Add File: src/y.rs\n+y\n*** Update File: src/x.rs\n*** End Patch"),
        use_(
            "apply_patch",
            "p",
            serde_json::json!({ "input": "--- a/z.rs\n+++ b/z.rs\n@@\n-a\n+b\n--- /dev/null\n+++ /dev/null" }),
        ),
        use_("Read", "r", serde_json::json!({ "file_path": "/p/a.ts" })),
    ]);
    assert_eq!(call(&m[0]).paths, ["/p/a.ts"]);
    assert_eq!(call(&m[0]).kind, ToolKind::Edit);
    assert_eq!(call(&m[1]).paths, ["/p/new.ts"]);
    assert_eq!(call(&m[1]).kind, ToolKind::Write);
    assert_eq!(call(&m[2]).paths, ["src/x.rs", "src/y.rs"]);
    assert_eq!(call(&m[2]).kind, ToolKind::Patch);
    assert_eq!(call(&m[3]).paths, ["z.rs"]);
    assert!(call(&m[4]).paths.is_empty(), "a read changes nothing");
}

#[test]
fn kinds_by_tool_name() {
    for (tool, kind) in [
        ("Bash", ToolKind::Command),
        ("write_stdin", ToolKind::Command),
        ("MultiEdit", ToolKind::Edit),
        ("create_file", ToolKind::Write),
        ("patch", ToolKind::Patch),
        ("NotebookRead", ToolKind::Read),
        ("Glob", ToolKind::Search),
        ("list_dir", ToolKind::Search),
        ("TodoWrite", ToolKind::Plan),
        ("update_plan", ToolKind::Plan),
        ("Task", ToolKind::Agent),
        ("spawn_agent", ToolKind::Agent),
        ("WebFetch", ToolKind::Fetch),
        ("web_search", ToolKind::WebSearch),
        ("mcp__notion__search", ToolKind::Mcp),
        ("Mystery", ToolKind::Other),
        ("", ToolKind::Other),
    ] {
        assert_eq!(tool_kind(tool), kind, "{tool}");
    }
}

#[test]
fn serializes_as_the_view_schema_says() {
    let m = annotated(vec![
        use_("Bash", "b", serde_json::json!({ "command": "false" })),
        result_of("b", "Exit code 1", true),
    ]);
    let json = serde_json::to_value(&m).unwrap();
    assert_eq!(
        json[0]["toolCall"],
        serde_json::json!({
            "name": "Bash",
            "callId": "b",
            "input": { "command": "false" },
            "inputOffset": 11,
            "inputJson": true,
            "kind": "command",
            "command": "false",
            "pairKey": "0",
            "answered": true,
            "failed": true,
            "exitCode": 1
        })
    );
    assert_eq!(
        json[1]["toolResult"],
        serde_json::json!({ "callId": "b", "pairKey": "0", "isError": true })
    );
}

/// Rows the app's tests lay out (`scripts/test-tool-calls.mjs`), as the core
/// gives them to the app (compact): `core/tests/fixtures/tool-rows.json`. `UPDATE_GOLDEN=1`
/// writes the file again.
#[test]
fn the_rows_the_app_tests_lay_out() {
    let pretty = |v: serde_json::Value| serde_json::to_string_pretty(&v).unwrap();
    let bracket = |tool: &str, id: &str, input: &str| -> ConversationMessage {
        row(MessageType::ToolUse, &format!("[{tool}] {id} - {input}"))
    };
    use serde_json::json as j;
    let cases: Vec<(&str, Vec<ConversationMessage>)> = vec![
        (
            "pairing",
            vec![
                say("go"),
                use_("Read", "a", j!({ "file_path": "/p/a.ts" })),
                use_("Read", "b", j!({ "file_path": "/p/b.ts" })),
                result_of("b", "B", false),
                result_of("a", "A", false),
                say("next"),
                use_("Bash", "c", j!({ "command": "ls" })),
                result("no id"),
                result("orphan"),
                say("end"),
            ],
        ),
        (
            "piFailure",
            vec![
                plain_use(r#"write {"path":"/p/a.ts","content":"x"}"#),
                result("write failed: permission denied"),
            ],
        ),
        (
            "run",
            vec![
                use_("Edit", "e", j!({ "file_path": "/p/a.ts", "old_string": "a", "new_string": "b" })),
                result_of("e", "ok", false),
                use_("Write", "w", j!({ "file_path": "/p/a.ts", "content": "x" })),
                use_("Bash", "x", j!({ "command": "npm test" })),
                result_of("x", "boom", true),
            ],
        ),
        ("byFacts", vec![use_("Bash", "f", j!({ "command": "x" }))]),
        (
            "command",
            vec![
                bracket("Bash", "b", &pretty(j!({ "command": "cd /p && npm run check", "description": "Type-check" }))),
                result_of("b", "x\nerror TS2304", true),
            ],
        ),
        (
            "codex",
            vec![
                use_("shell", "c", j!({ "command": ["bash", "-lc", "cargo test"] })),
                result(r#"[Result] c: {"output":"failed","metadata":{"exit_code":101}}"#),
                say("then"),
                use_("exec_command", "d", j!({ "cmd": "ls" })),
                result("[Result] d: Process exited with code 0\nOutput:\na"),
            ],
        ),
        (
            "edit",
            vec![
                use_("Edit", "e", j!({ "file_path": "/p/src/a.ts", "old_string": "one\ntwo\nthree", "new_string": "one\n2\nthree\nfour" })),
                result_of("e", "updated", false),
            ],
        ),
        (
            "writes",
            vec![
                use_("MultiEdit", "m", j!({ "file_path": "/p/a", "edits": [{ "old_string": "a", "new_string": "b" }, { "old_string": "c", "new_string": "d" }] })),
                use_("Write", "w", j!({ "file_path": "/p/new.ts", "content": "a\nb\n" })),
                plain_use("[apply_patch] c - *** Begin Patch\n*** Update File: src/x.rs\n@@\n-old\n+new\n ctx\n*** Add File: src/y.rs\n+y\n*** End Patch"),
            ],
        ),
        (
            "read",
            vec![
                use_("Read", "r", j!({ "file_path": "/p/a.ts", "offset": 10, "limit": 20 })),
                result_of("r", "1\n2\n3", false),
                say("then"),
                use_("Grep", "g", j!({ "pattern": "env", "path": "/p/src" })),
                result("Found 1 file\n/p/src/env.ts"),
            ],
        ),
        (
            "others",
            vec![
                bracket("TodoWrite", "t", r#"{"todos":[{"content":"A","status":"completed"},{"content":"B","status":"in_progress"},{"content":"C","status":"pending"}]}"#),
                use_("update_plan", "u", j!({ "plan": [{ "step": "X", "status": "completed" }] })),
                bracket("Task", "a", r#"{"description":"Find config","subagent_type":"Explore","prompt":"Look"}"#),
                bracket("mcp__github__create_pull_request", "m", r#"{"title":"OAuth","draft":true}"#),
                bracket("Mystery", "x", r#"{"a":1,"b":"two"}"#),
                plain_use("Read src/index.ts"),
                plain_use("view"),
                use_("Edit", "e", j!({ "file_path": "/p/src/a.ts" })),
                use_("Bash", "b", j!({ "command": "cd /p && ls -la" })),
            ],
        ),
        ("lone", vec![result("edit: done\nmore")]),
    ];
    // Serialized as they are, not through `Value`: inputs keep their key order.
    let out: std::collections::BTreeMap<&str, Vec<ConversationMessage>> = cases
        .into_iter()
        .map(|(name, messages)| {
            let mut messages = annotated(messages);
            compact(&mut messages);
            (name, messages)
        })
        .collect();
    let text = format!("{}\n", serde_json::to_string_pretty(&out).unwrap());
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tool-rows.json");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, &text).unwrap();
    }
    let want = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        want == text,
        "{} is out of date: run with UPDATE_GOLDEN=1",
        path.display()
    );
}

/// The demo and visual-test conversations carry, by hand, what the core
/// reads from their rows (`scripts/test-tool-rows-data.mjs` writes them to
/// `core/tests/fixtures/demo-tool-rows.json`). Each field must be what the
/// core reads; pair keys are compared as the call row they point to.
#[test]
fn demo_rows_carry_what_the_core_reads() {
    use serde_json::Value;
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/demo-tool-rows.json");
    let file: serde_json::Map<String, Value> =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    const FIELDS: [&str; 3] = ["toolCall", "toolResult", "sentBy"];
    // Where the content holds the input or output: the demo rows give them as is.
    const OFFSETS: [&str; 3] = ["inputOffset", "inputJson", "outputOffset"];

    // Each row's fields, with every pair key replaced by its call row's index.
    fn fields(rows: &[Value]) -> Vec<Value> {
        let call_at: std::collections::HashMap<String, usize> = rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| Some((r["toolCall"]["pairKey"].as_str()?.to_owned(), i)))
            .collect();
        rows.iter()
            .map(|row| {
                let mut out = serde_json::Map::new();
                for field in FIELDS {
                    let Some(mut value) = row.get(field).cloned() else {
                        continue;
                    };
                    if let Some(map) = value.as_object_mut() {
                        for key in OFFSETS {
                            map.remove(key);
                        }
                    }
                    if let Some(key) = value.get("pairKey").and_then(Value::as_str) {
                        let at = call_at.get(key).map_or(Value::Null, |i| Value::from(*i));
                        value["pairKey"] = at;
                    }
                    out.insert(field.into(), value);
                }
                Value::Object(out)
            })
            .collect()
    }

    assert!(file.len() > 5, "the file lists the conversations");
    for (name, rows) in &file {
        let rows = rows.as_array().unwrap();
        let mut messages: Vec<ConversationMessage> = rows
            .iter()
            .map(|row| {
                let message_type: MessageType =
                    serde_json::from_value(row["messageType"].clone()).unwrap();
                let mut m = ConversationMessage::text(
                    T.into(),
                    message_type,
                    row["content"].as_str().unwrap_or("").into(),
                );
                m.tool_use_id = row["toolUseId"].as_str().map(str::to_owned);
                m.is_error = row["isError"].as_bool().unwrap_or(false);
                m
            })
            .collect();
        crate::session::conversation::annotate(&mut messages);
        let read: Vec<Value> =
            serde_json::from_str(&serde_json::to_string(&messages).unwrap()).unwrap();
        let (want, got) = (fields(&read), fields(rows));
        for (i, (want, got)) in want.iter().zip(&got).enumerate() {
            assert_eq!(got, want, "{name} row {i}: {}", rows[i]["content"]);
        }
    }
}

#[test]
fn offsets_find_the_input_and_output_in_the_content() {
    let m = annotated(vec![
        plain_use("[Bash] é - {\"command\": \"ls\"}"),
        plain_use("  read {\"path\":\"a\"}"),
        plain_use("Read src/a.ts"),
        plain_use("Read src/a.ts   "),
        result("[Result] é: done ✓"),
    ]);
    // UTF-16 offsets: `é` is one code unit.
    assert_eq!(call(&m[0]).input_offset, Some(11));
    assert!(call(&m[0]).input_json);
    assert_eq!(call(&m[1]).input_offset, Some(7));
    assert_eq!(call(&m[2]).input_offset, Some(5));
    assert!(!call(&m[2]).input_json);
    assert_eq!(
        call(&m[3]).input_offset,
        None,
        "trailing space: the text is not the content's end"
    );
    assert_eq!(res(&m[4]).output_offset, Some(12));
}

#[test]
fn compact_sends_nothing_twice() {
    let mut codex_use = use_(
        "shell",
        "c",
        serde_json::json!({ "command": ["bash", "-lc", "cargo test"] }),
    );
    codex_use.tool_use_id = None;
    let mut m = annotated(vec![
        use_("Bash", "b", serde_json::json!({ "command": "ls" })),
        result_of("b", "out", false),
        codex_use,
        result(r#"[Result] c: {"output":"failed","metadata":{"exit_code":101}}"#),
        plain_use("Read src/a.ts   "),
    ]);
    m[0].tool_use_id = Some("b".into());
    let before = serde_json::to_string(&m).unwrap().len();
    compact(&mut m);
    assert!(serde_json::to_string(&m).unwrap().len() < before);
    let bash = call(&m[0]);
    assert!(bash.input.is_none() && bash.command.is_none() && bash.call_id.is_none());
    assert_eq!(bash.input_offset, Some(11));
    assert_eq!(res(&m[1]).call_id, None, "toolUseId has it");
    let shell = call(&m[2]);
    assert_eq!(
        shell.command.as_deref(),
        Some("cargo test"),
        "not the input as is"
    );
    assert_eq!(shell.call_id.as_deref(), Some("c"));
    assert_eq!(
        res(&m[3]).output.as_deref(),
        Some("failed"),
        "unwrapped: not in the content as is"
    );
    assert!(call(&m[4]).input.is_some(), "no offset: the input stays");
}

#[test]
fn annotate_copies_no_result_text_and_expand_gives_it_back() {
    let mut m = vec![
        plain_use("[shell] é - {\"command\": \"x\"}"),
        result("[Result] é: done ✓ 😀 end"),
    ];
    annotate(&mut m);
    assert_eq!(res(&m[1]).output, None, "only the offset, no copy");
    assert_eq!(res(&m[1]).output_offset, Some(12));
    expand(&mut m);
    assert_eq!(res(&m[1]).output.as_deref(), Some("done ✓ 😀 end"));
    assert_eq!(utf16_tail("a😀b", 3), "b", "a surrogate pair is two units");
    assert_eq!(utf16_tail("ab", 9), "");
}
