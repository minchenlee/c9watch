//! Input an agent's transcript records as a user turn although another
//! agent sent it. The tools that pass messages between agents type the
//! text into the recipient's input, wrapped in a block that names the
//! sender:
//!
//! - Herdr Core (`hc send`): `<hc from="t7 review">…</hc>`. The address
//!   comes first, the terminal's name after it when it has one.
//! - Claude Code agent teams: `<teammate-message teammate_id="…">…</teammate-message>`.
//! - Claude Code cross-session messages:
//!   `<cross-session-message from-name="…" from-session="…">…</cross-session-message>`.
//!
//! Claude Code may wrap pasted input in `<pasted_content id="…">`.
//!
//! Two tools mark the text without a block. Both formats are read from the
//! tool's source and were not checked against a real record:
//!
//! - T3 Code puts a note before the text:
//!   `[T3 Code: the agent in T3 thread "<id>" sent this message, not the user.]`
//!   (also for a scheduled task, and for its tools in general).
//! - Orca starts a worker with a brief that begins
//!   `You are working inside Orca, a multi-agent IDE.` and holds the task
//!   after `=== TASK ===`.
//!
//! A turn counts as an agent's only when it is nothing but such blocks: a
//! person who quotes a block in their own message is still the author.

use regex::Regex;
use serde::Serialize;
use std::sync::LazyLock;

/// The tool that delivered an agent message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AgentMessageSource {
    HerdrCore,
    Teammate,
    CrossSession,
    T3Code,
    Orca,
}

/// One agent message of a user turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentMessagePart {
    /// The sender as the record names it: a terminal or teammate name,
    /// else an address or ID.
    pub from: String,
    /// Herdr Core only: the sender's terminal address (`t7`, `box/t7`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    pub source: AgentMessageSource,
    /// The message text, without the wrapper.
    pub body: String,
}

const BLOCKS: [(&str, AgentMessageSource); 3] = [
    ("hc", AgentMessageSource::HerdrCore),
    ("teammate-message", AgentMessageSource::Teammate),
    ("cross-session-message", AgentMessageSource::CrossSession),
];

static ATTRIBUTE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?:^|\s)([\w-]+)="([^"]*)""#).expect("regex"));
static ADDRESS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[^\s/]+/)?t\d+[a-z]*$").expect("regex"));
/// Bounded: a long run of unclosed tags must not make the match slow.
static PASTE_TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"</?pasted_content(?:\s[^<>]{0,200})?>").expect("regex"));
static OPEN_TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^<([a-z-]+)(\s[^>]*)?>").expect("regex"));
static T3_AGENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\[T3 Code: the agent in T3 thread "([^"]+)"(?: on linked environment "[^"]+")? sent this message, not the user\.\]"#)
        .expect("regex")
});
static T3_SCHEDULED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\[T3 Code: scheduled task "([^"]+)" sent this prompt, not the user typing in this chat\.\]"#)
        .expect("regex")
});
static T3_TOOLS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\[T3 Code: this message came through T3 Code's tools, not from the user typing in this chat\.\]")
        .expect("regex")
});
static ORCA_COORDINATOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^Your coordinator's Orca session ID is: (\S+)$").expect("regex")
});

const ORCA_LEAD: &str =
    "Please carry out this task from my Orca coordinator by following the brief I pasted below.";
const ORCA_BRIEF: &str = "You are working inside Orca, a multi-agent IDE.";
const ORCA_TASK: &str = "=== TASK ===";

/// The value of attribute `name`, trimmed; `None` when missing or empty.
fn attribute(attributes: &str, name: &str) -> Option<String> {
    ATTRIBUTE
        .captures_iter(attributes)
        .find(|caps| &caps[1] == name)
        .map(|caps| caps[2].trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn sender(source: AgentMessageSource, attributes: &str) -> Option<(String, Option<String>)> {
    match source {
        AgentMessageSource::HerdrCore => {
            let from = attribute(attributes, "from")?;
            let mut words = from.split_whitespace();
            let address = words.next()?.to_owned();
            if !ADDRESS.is_match(&address) {
                return None;
            }
            let name = words.collect::<Vec<_>>().join(" ");
            let from = if name.is_empty() {
                address.clone()
            } else {
                name
            };
            Some((from, Some(address)))
        }
        AgentMessageSource::Teammate => Some((attribute(attributes, "teammate_id")?, None)),
        _ => attribute(attributes, "from-name")
            .or_else(|| attribute(attributes, "from"))
            .or_else(|| attribute(attributes, "from-session"))
            .map(|from| (from, None)),
    }
}

fn part(from: String, source: AgentMessageSource, body: &str) -> AgentMessagePart {
    AgentMessagePart {
        from,
        address: None,
        source,
        body: body.trim().to_owned(),
    }
}

/// A turn T3 Code or Orca marked as an agent's, which has no block around it.
fn marked_turn(content: &str) -> Option<Vec<AgentMessagePart>> {
    let text = content.trim();
    let notes: [(&Regex, fn(&str) -> String); 3] = [
        (&T3_AGENT, |id| id.to_owned()),
        (&T3_SCHEDULED, |id| format!("scheduled task {id}")),
        (&T3_TOOLS, |_| "T3 Code".to_owned()),
    ];
    for (pattern, from) in notes {
        if let Some(caps) = pattern.captures(text) {
            let id = caps.get(1).map_or("", |m| m.as_str());
            let rest = &text[caps[0].len()..];
            return Some(vec![part(from(id), AgentMessageSource::T3Code, rest)]);
        }
    }
    let brief = text.strip_prefix(ORCA_LEAD).unwrap_or(text);
    if !brief.contains(ORCA_BRIEF) {
        return None;
    }
    let brief = PASTE_TAG.replace_all(brief, "");
    let brief = brief.trim();
    // Orca's own brief always holds the task marker: a person who only
    // starts with the sentence wrote the turn.
    if !brief.starts_with(ORCA_BRIEF) || !brief.contains(ORCA_TASK) {
        return None;
    }
    let from = ORCA_COORDINATOR
        .captures(brief)
        .map_or_else(|| "Orca coordinator".to_owned(), |caps| caps[1].to_owned());
    let task = brief.find(ORCA_TASK).map_or(0, |at| at + ORCA_TASK.len());
    Some(vec![part(from, AgentMessageSource::Orca, &brief[task..])])
}

/// The agent messages a user turn consists of, or `None` when a person
/// wrote it (or any part of it).
pub fn parse(content: &str) -> Option<Vec<AgentMessagePart>> {
    if content.is_empty() {
        return None;
    }
    if let Some(marked) = marked_turn(content) {
        return Some(marked);
    }
    if !content.contains('<') {
        return None;
    }
    // Unwrap pasted input: the block is what was pasted.
    let unwrapped = PASTE_TAG.replace_all(content, "");
    let mut rest = unwrapped.trim();
    let mut parts = Vec::new();
    while !rest.is_empty() {
        let caps = OPEN_TAG.captures(rest)?;
        let (_, source) = BLOCKS.iter().find(|(tag, _)| *tag == &caps[1])?;
        let open_len = caps[0].len();
        let close = format!("</{}>", &caps[1]);
        let end = open_len + rest[open_len..].find(&close)?;
        let (from, address) = sender(*source, caps.get(2).map_or("", |m| m.as_str()))?;
        parts.push(AgentMessagePart {
            from,
            address,
            source: *source,
            body: rest[open_len..end].trim().to_owned(),
        });
        rest = rest[end + close.len()..].trim();
    }
    (!parts.is_empty()).then_some(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(content: &str) -> AgentMessagePart {
        let parts = parse(content).expect("agent message");
        assert_eq!(parts.len(), 1, "{parts:?}");
        parts.into_iter().next().unwrap()
    }

    #[test]
    fn herdr_core_block_names_address_and_terminal() {
        let p = one(r#"<hc from="t7 review">The token leaks.</hc>"#);
        assert_eq!(p.from, "review");
        assert_eq!(p.address.as_deref(), Some("t7"));
        assert_eq!(p.source, AgentMessageSource::HerdrCore);
        assert_eq!(p.body, "The token leaks.");
        let p = one(r#"<hc from="box/t2">Frozen.</hc>"#);
        assert_eq!(p.from, "box/t2");
        assert_eq!(p.address.as_deref(), Some("box/t2"));
    }

    #[test]
    fn herdr_core_block_without_an_address_is_a_persons() {
        assert!(parse(r#"<hc from="review">x</hc>"#).is_none());
        assert!(parse(r#"<hc>x</hc>"#).is_none());
    }

    #[test]
    fn pasted_blocks_are_unwrapped_and_read_in_order() {
        let content = "\n\n<pasted_content id=\"1\">\n<hc from=\"t8 tests\">12 of 12 pass.</hc>\n</pasted_content id=\"1\">\n\n\n<pasted_content id=\"2\">\n<hc from=\"box/t2 deploy\">Frozen until 18:00.</hc>\n</pasted_content id=\"2\">\n";
        let parts = parse(content).unwrap();
        let from: Vec<&str> = parts.iter().map(|p| p.from.as_str()).collect();
        assert_eq!(from, ["tests", "deploy"]);
        assert_eq!(parts[1].address.as_deref(), Some("box/t2"));
    }

    #[test]
    fn teammate_and_cross_session_messages() {
        let p = one(
            r#"<teammate-message teammate_id="docs-writer" color="blue" summary="README updated">Done.</teammate-message>"#,
        );
        assert_eq!(p.from, "docs-writer");
        assert_eq!(p.source, AgentMessageSource::Teammate);
        let p = one(
            r#"<cross-session-message from-session="abc" from-name="planner">Hi</cross-session-message>"#,
        );
        assert_eq!(p.from, "planner");
        let p = one(r#"<cross-session-message from-session="abc">Hi</cross-session-message>"#);
        assert_eq!(p.from, "abc");
        assert_eq!(p.source, AgentMessageSource::CrossSession);
    }

    #[test]
    fn a_person_quoting_a_block_is_still_the_author() {
        assert!(
            parse(r#"Also add GitHub. The reviewer wrote `<hc from="t7 review">` above."#)
                .is_none()
        );
        assert!(parse(r#"<hc from="t7 review">x</hc> and my own words"#).is_none());
        assert!(parse(r#"<hc from="t7 review">never closed"#).is_none());
        assert!(parse(r#"<b>bold</b>"#).is_none());
        assert!(parse("plain text").is_none());
        assert!(parse("").is_none());
    }

    #[test]
    fn t3_code_notes() {
        let p = one("[T3 Code: the agent in T3 thread \"th_1\" sent this message, not the user.]\nRun the tests.");
        assert_eq!(
            (p.from.as_str(), p.body.as_str()),
            ("th_1", "Run the tests.")
        );
        assert_eq!(p.source, AgentMessageSource::T3Code);
        let p = one("[T3 Code: the agent in T3 thread \"th_2\" on linked environment \"box\" sent this message, not the user.] Go");
        assert_eq!(p.from, "th_2");
        let p = one("[T3 Code: scheduled task \"nightly\" sent this prompt, not the user typing in this chat.] Check CI");
        assert_eq!(p.from, "scheduled task nightly");
        let p = one("[T3 Code: this message came through T3 Code's tools, not from the user typing in this chat.] x");
        assert_eq!(p.from, "T3 Code");
    }

    #[test]
    fn orca_brief() {
        let brief = format!(
            "{ORCA_LEAD}\n<pasted_content id=\"1\">\n{ORCA_BRIEF}\nYour coordinator's Orca session ID is: orca_42\n{ORCA_TASK}\nFix the login bug.\n</pasted_content id=\"1\">"
        );
        let p = one(&brief);
        assert_eq!(p.from, "orca_42");
        assert_eq!(p.source, AgentMessageSource::Orca);
        assert_eq!(p.body, "Fix the login bug.");
        let p = one(&format!("{ORCA_BRIEF}\n{ORCA_TASK}\nDo it."));
        assert_eq!(p.from, "Orca coordinator");
        // A person who only starts with the sentence wrote the turn.
        assert!(parse(&format!("{ORCA_BRIEF} What does that mean?")).is_none());
    }

    /// The cases the app's TypeScript reader was tested with, before it
    /// moved here.
    #[test]
    fn the_cases_the_app_was_tested_with() {
        let p = one(
            "<hc from=\"t2b lead\">[msg 081006f7 · from lead · kind request]\nplease review</hc>",
        );
        assert_eq!(
            p,
            AgentMessagePart {
                from: "lead".into(),
                address: Some("t2b".into()),
                source: AgentMessageSource::HerdrCore,
                body: "[msg 081006f7 · from lead · kind request]\nplease review".into(),
            }
        );
        assert_eq!(one(r#"<hc from="t14j">done</hc>"#).from, "t14j");
        let two = parse(r#"<hc from="t1 a">x</hc><hc from="t1 a">y</hc>"#).unwrap();
        assert_eq!(two.len(), 2);
        assert_eq!(
            one(r#"<cross-session-message from="x" from-session="local_abc" hop-chain="h" from-name="other">hey</cross-session-message>"#).from,
            "other"
        );
        for content in [
            "",
            "Add OAuth2 login",
            r#"the tag looks like <hc from="tN name">text</hc>"#,
            r#"see this: <hc from="t7 review">done</hc>"#,
            r#"<hc from="t7 review">done</hc> and then do the rest"#,
            "<teammate-message>no sender</teammate-message>",
            "<system-reminder>x</system-reminder>",
            r#"<hcx from="t7 a">x</hcx>"#,
            r#"what is [T3 Code: the agent in T3 thread "x" sent this message, not the user.]?"#,
            r#"I read "You are working inside Orca, a multi-agent IDE." somewhere"#,
        ] {
            assert!(parse(content).is_none(), "{content}");
        }
        let p = one("[T3 Code: the agent in T3 thread \"thr_parent\" sent this message, not the user.]\n\nplease review");
        assert_eq!(
            (p.from.as_str(), p.body.as_str()),
            ("thr_parent", "please review")
        );
        let brief = "Please carry out this task from my Orca coordinator by following the brief I pasted below.\n\n<pasted_content id=\"1\">\nYou are working inside Orca, a multi-agent IDE. You are a dispatched worker.\nYour coordinator receives mail you send with no recipient.\nYour task ID is: task_9\n\n=== CLI COMMANDS ===\n…\n\n=== TASK ===\nfix the tests\n</pasted_content id=\"1\">";
        let p = one(brief);
        assert_eq!(
            (p.from.as_str(), p.body.as_str()),
            ("Orca coordinator", "fix the tests")
        );
        let chat = "You are working inside Orca, a multi-agent IDE. You are a dispatched worker.\nYour coordinator's Orca session ID is: orca_session_id:abc\nYour task ID is: t\n\n=== TASK ===\ngo";
        assert_eq!(one(chat).from, "orca_session_id:abc");
    }

    #[test]
    fn unclosed_paste_tags_stay_fast() {
        let started = std::time::Instant::now();
        assert!(parse(&"<pasted_content ".repeat(40_000)).is_none());
        assert!(started.elapsed() < std::time::Duration::from_millis(500));
    }
}
