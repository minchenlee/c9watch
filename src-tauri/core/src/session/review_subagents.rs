//! What the subagents of a session did, for its review card
//! ([`super::review`]).
//!
//! A subagent has a record of its own. The timeline of the main agent shows
//! that it was started and when it ended, not what it did. The card needs
//! that: tests that a subagent ran are tests that ran, and a file that it
//! changed after them is not tested.
//!
//! [`Record::join`] puts the commands, edits and other tool calls of the
//! subagents among those of the main agent, by the time they started, and
//! the card is built from all of them. [`Record::point_to_main`] then makes
//! what the card says about a subagent point to the event that shows it in
//! the timeline of the main agent: that is the timeline a person can open.
//!
//! # Another checkout
//!
//! A subagent can have a git worktree for itself. A test run there says
//! nothing of the files that the main agent's tests run on, and an edit
//! there does not change them. So no flag is raised because of when they
//! ran. What it wrote there is a part of the work all the same: the card says
//! that the tests passed only when they did on that too, there or where it
//! came to (`git merge worktree-agent-a1`). What it runs in the checkout of
//! the main agent (`cd ~/app && npm test`) counts like any other run there.
//!
//! # Subagents that are sessions
//!
//! A Codex subagent has a card of its own, with its commands and files. Its
//! parent's card takes only what it says about the tests.

use super::activity::{
    assemble_with_commands, command_line, ActivityDetail, ActivityEvent, ActivityStatus,
    CommandRecord, CommandTexts, RawActivity, ReviewFacts, SessionActivity,
};
use super::review::{absolute_path, git_root, millis, real_path, SessionReview};
use super::sanitize::truncate_chars;
use super::source::SessionProvider;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// What a subagent was asked to do is cut to this many characters.
const LABEL_MAX_CHARS: usize = 80;

/// What one subagent of a session did, from its own record.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SubagentActivity {
    /// The `callId` or the `childSessionKey` of the event that shows it in
    /// the timeline of the main agent. When another subagent started it, of
    /// the event that shows that one.
    pub shown_as: Option<String>,
    /// What it was asked to do, else its type.
    pub label: Option<String>,
    /// Its id, when it is a session with a card of its own.
    pub own_session: Option<String>,
    pub activity: RawActivity,
}

/// The record that a card is built from.
pub(super) struct Record {
    pub activity: SessionActivity,
    pub texts: CommandTexts,
    pub facts: ReviewFacts,
    /// `seq` of what subagents ran and edited in another checkout.
    pub elsewhere: HashSet<u32>,
    /// Those that a subagent had for itself.
    pub checkouts: Vec<PathBuf>,
    /// The folder that each command started in, by its `seq`.
    pub folders: HashMap<u32, PathBuf>,
    /// When each subagent ended whose own record is not there (milliseconds;
    /// `None`: not known). What it did is not known.
    pub unread: Vec<Option<i64>>,
    /// One of those had a worktree for itself.
    has_unread_worktree: bool,
    /// By `seq`: where the timeline of the main agent has it.
    in_main: Vec<InMain>,
    subagents: Vec<Subagent>,
}

/// Where the timeline of the main agent has an event.
#[derive(Clone, Copy)]
enum InMain {
    /// It is the one with this `seq`.
    Itself(u32),
    /// It has the subagent that did it: an index in [`Record::subagents`].
    By(usize),
}

/// A subagent, as the timeline of the main agent shows it.
struct Subagent {
    seq: u32,
    call_id: Option<String>,
    /// What it was asked to do, else its type.
    label: String,
}

/// What one agent did.
struct Agent {
    events: Vec<ActivityEvent>,
    texts: CommandTexts,
    /// `seq` of its events in another checkout.
    elsewhere: HashSet<u32>,
    /// The folder that each of its commands started in, by `seq`.
    folders: HashMap<u32, PathBuf>,
}

impl Record {
    /// The record of the main agent, with what its subagents did.
    pub fn join(
        provider: SessionProvider,
        session_id: &str,
        mut main: RawActivity,
        subagents: &[SubagentActivity],
    ) -> Self {
        let facts = std::mem::take(&mut main.review);
        let (mut activity, texts) = assemble_with_commands(provider, session_id, main);
        let main = Agent {
            folders: started_in(&activity, &facts),
            events: std::mem::take(&mut activity.events),
            texts,
            elsewhere: HashSet::new(),
        };
        let unread = unread(&main.events, subagents);
        let ends = unread.iter().map(|(_, end)| *end).collect();
        let had_worktree = |call: &Option<String>| {
            call.as_ref()
                .is_some_and(|call| facts.own_worktrees.contains(call))
        };
        let mut record = Self {
            has_unread_worktree: unread.iter().any(|(call, _)| had_worktree(call)),
            unread: ends,
            activity,
            texts: CommandTexts::new(),
            facts,
            elsewhere: HashSet::new(),
            checkouts: Vec::new(),
            folders: HashMap::new(),
            in_main: Vec::new(),
            subagents: Vec::new(),
        };
        // One that another started comes after it: its record can begin with
        // a copy of what that one did.
        let mut subagents: Vec<&SubagentActivity> = subagents.iter().collect();
        subagents.sort_by_key(|subagent| time_of(&subagent.activity.started_at));
        let mut seen = call_ids(&main.events);
        let mut agents = vec![main];
        for subagent in subagents {
            let shown = Subagent::of(&agents[0].events, subagent);
            record.subagents.push(shown);
            let agent = record.agent(subagent, &seen);
            seen.extend(call_ids(&agent.events));
            agents.push(agent);
            record.go_on_until(subagent, &agents[0].events);
        }
        record.put_in_order(agents);
        record
    }

    /// The session goes on for as long as `subagent` works, also when the
    /// main agent only waits for it. `main`: the events of the main agent.
    fn go_on_until(&mut self, subagent: &SubagentActivity, main: &[ActivityEvent]) {
        let summary = &mut self.activity.summary;
        let ended_at = &subagent.activity.ended_at;
        let is_open = main.iter().any(|event| {
            is_shown_by(event, subagent)
                && matches!(&event.detail, ActivityDetail::Subagent { status, .. }
                    if *status == Some(ActivityStatus::Pending))
        });
        if is_open && time_of(ended_at) > time_of(&summary.waiting_since) {
            summary.waiting_since = None;
        }
        if time_of(ended_at) > time_of(&summary.ended_at) {
            summary.ended_at = ended_at.clone();
        }
    }

    /// What `subagent` did that is not in `seen`, the call ids of the agents
    /// before it. Its facts are added to those of the record.
    fn agent(&mut self, subagent: &SubagentActivity, seen: &HashSet<String>) -> Agent {
        let mut raw = subagent.activity.clone();
        let own = std::mem::take(&mut raw.review);
        let folder = raw.project_path.clone();
        let started = time_of(&raw.started_at);
        let place = Place::of(
            self.activity.project_path.as_deref(),
            folder_at(&self.facts, started),
            folder.as_deref(),
        );
        self.checkouts.extend(place.apart.as_deref().map(real_path));
        let (activity, texts) = assemble_with_commands(self.activity.provider, "", raw);
        let folders = started_in(&activity, &own);

        let facts = &mut self.facts;
        let is_new = |id: &str| !seen.contains(id);
        let commands = own.commands.into_iter().filter(|(id, _)| is_new(id));
        facts.commands.extend(commands);
        let edits_ended = own.edits_ended.into_iter().filter(|(id, _)| is_new(id));
        facts.edits_ended.extend(edits_ended);
        let runs = own.runs.into_iter().filter(|(id, _)| is_new(id));
        facts.runs.extend(runs);
        let exit_codes = own.exit_codes.into_iter().filter(|(id, _)| is_new(id));
        facts.exit_codes.extend(exit_codes);
        // In a worktree of its own the records still have the branch of the
        // main agent.
        if place.apart.is_none() {
            let branches = own.branches.into_iter().filter(|(id, _)| is_new(id));
            facts.branches.extend(branches);
        }
        let is_own = |id: &Option<String>| id.as_deref().is_none_or(is_new);
        for mut count in own.line_counts {
            if is_own(&count.call_id) {
                count.path = place.path_for_main(count.path);
                facts.line_counts.push(count);
            }
        }

        let mut events = activity.events;
        events.retain(|event| {
            let is_done_by_it = matches!(
                event.detail,
                ActivityDetail::FileEdit { .. }
                    | ActivityDetail::Command { .. }
                    | ActivityDetail::ToolCall { .. }
            );
            is_done_by_it && is_own(&event.call_id)
        });
        let mut elsewhere = HashSet::new();
        for event in &mut events {
            let is_elsewhere = match &mut event.detail {
                ActivityDetail::FileEdit {
                    path, from_path, ..
                } => {
                    *path = place.path_for_main(std::mem::take(path));
                    *from_path = from_path.take().map(|path| place.path_for_main(path));
                    place.is_elsewhere(path)
                }
                _ => place.apart.is_some(),
            };
            if is_elsewhere {
                elsewhere.insert(event.seq);
            }
        }
        Agent {
            events,
            texts,
            elsewhere,
            folders,
        }
    }

    /// Puts what the agents did (the main agent, then the subagents) in one
    /// timeline: by the time they started, but never out of the order of one
    /// agent.
    fn put_in_order(&mut self, agents: Vec<Agent>) {
        let mut order: Vec<(i64, usize, usize)> = Vec::new();
        for (agent, Agent { events, .. }) in agents.iter().enumerate() {
            let mut last = i64::MIN;
            for (index, event) in events.iter().enumerate() {
                last = last.max(started(event).unwrap_or(last));
                order.push((last, agent, index));
            }
        }
        order.sort_unstable();

        for (seq, (_, at, index)) in (0..).zip(order) {
            let agent = &agents[at];
            let event = &agent.events[index];
            let text = agent.texts.get(&event.seq);
            self.texts.extend(text.map(|text| (seq, text.clone())));
            if agent.elsewhere.contains(&event.seq) {
                self.elsewhere.insert(seq);
            }
            let folder = agent.folders.get(&event.seq);
            self.folders
                .extend(folder.map(|folder| (seq, folder.clone())));
            self.in_main.push(match at.checked_sub(1) {
                Some(subagent) => InMain::By(subagent),
                None => InMain::Itself(event.seq),
            });
            self.activity.events.push(ActivityEvent {
                seq,
                ..event.clone()
            });
        }
    }

    /// What tests that ran at the time of `timestamp` say nothing about: what
    /// a subagent did whose record is not there, after them or in a worktree
    /// of its own.
    pub fn unread_after(&self, timestamp: &str) -> Option<&'static str> {
        let at = millis(timestamp);
        let is_after = |end: &Option<i64>| end.zip(at).is_none_or(|(end, at)| end > at);
        if self.unread.iter().any(is_after) {
            return Some("a subagent whose record is not there worked after it");
        }
        self.has_unread_worktree
            .then_some("a subagent whose record is not there worked in a worktree of its own")
    }

    /// The number of the subagent that did the event `seq`; `None`: the
    /// main agent.
    pub fn agent_of(&self, seq: u32) -> Option<usize> {
        match self.in_main.get(usize::try_from(seq).ok()?)? {
            InMain::Itself(_) => None,
            InMain::By(at) => Some(*at),
        }
    }

    fn subagent(&self, seq: u32) -> Option<&Subagent> {
        self.subagents.get(self.agent_of(seq)?)
    }

    /// When `event` started and ended (milliseconds), as far as the records
    /// say.
    pub fn span(&self, event: &ActivityEvent) -> (i64, i64) {
        let start = started(event).unwrap_or(i64::MIN);
        let duration = match &event.detail {
            ActivityDetail::Command { duration_ms, .. }
            | ActivityDetail::ToolCall { duration_ms, .. } => *duration_ms,
            _ => None,
        };
        let duration = duration.and_then(|duration| i64::try_from(duration).ok());
        let id = event.call_id.as_deref();
        let edit = id.and_then(|id| millis(self.facts.edits_ended.get(id)?));
        let end = edit.or_else(|| start.checked_add(duration?));
        (start, end.unwrap_or(start).max(start))
    }

    /// What the subagent that did the event `seq` was asked to do; `None`:
    /// the main agent did it.
    pub fn done_by(&self, seq: u32) -> Option<String> {
        self.subagent(seq).map(|subagent| subagent.label.clone())
    }

    /// The call id, in the timeline of the main agent, of what shows the
    /// event `seq`.
    pub fn call_id(&self, seq: u32) -> Option<String> {
        match self.subagent(seq) {
            Some(subagent) => subagent.call_id.clone(),
            None => {
                let at = usize::try_from(seq).ok()?;
                self.activity.events.get(at)?.call_id.clone()
            }
        }
    }

    /// Makes each `seq` of `review`, built from this record, that of the
    /// timeline of the main agent.
    pub fn point_to_main(&self, review: &mut SessionReview) {
        let point = |seq: &mut u32| {
            let at = usize::try_from(*seq).unwrap_or(usize::MAX);
            *seq = match self.in_main.get(at) {
                Some(InMain::Itself(seq)) => *seq,
                Some(InMain::By(at)) => self.subagents[*at].seq,
                None => *seq,
            };
        };
        for file in &mut review.files.items {
            point(&mut file.seq);
            point(&mut file.last_seq);
        }
        for flag in review.flags.iter_mut().chain(&mut review.notes) {
            point(&mut flag.seq);
        }
        for command in &mut review.commands.items {
            point(&mut command.seq);
        }
        let facts = &mut review.facts;
        for run in facts.last_test.iter_mut().chain(&mut facts.last_check) {
            point(&mut run.seq);
        }
    }
}

impl Subagent {
    /// How `main`, the timeline of the main agent, shows `subagent`.
    fn of(main: &[ActivityEvent], subagent: &SubagentActivity) -> Self {
        let event = main.iter().find(|event| is_shown_by(event, subagent));
        let label = match (&subagent.label, event.map(|event| &event.detail)) {
            (Some(label), _) => Some(command_line(label).0),
            (
                None,
                Some(ActivityDetail::Subagent {
                    description,
                    agent_type,
                    ..
                }),
            ) => description.clone().or_else(|| agent_type.clone()),
            _ => None,
        };
        let label = label.filter(|label| !label.is_empty());
        let label = label.unwrap_or_else(|| "subagent".to_string());
        // When nothing says which call it was: the moment it started.
        let started = time_of(&subagent.activity.started_at);
        let before = || {
            let mut events = main.iter().rev();
            events.find(|event| millis(&event.timestamp) <= started)
        };
        Self {
            seq: event.or_else(before).map_or(0, |event| event.seq),
            call_id: event.and_then(|event| event.call_id.clone()),
            label: truncate_chars(&label, LABEL_MAX_CHARS),
        }
    }
}

fn time_of(timestamp: &Option<String>) -> Option<i64> {
    timestamp.as_deref().and_then(millis)
}

fn call_ids(events: &[ActivityEvent]) -> HashSet<String> {
    let ids = events.iter().filter_map(|event| event.call_id.clone());
    ids.collect()
}

/// When `event` started. The record of a command that ran is written at its
/// end.
fn started(event: &ActivityEvent) -> Option<i64> {
    let at = millis(&event.timestamp)?;
    match &event.detail {
        ActivityDetail::Command {
            recorded_as: Some(CommandRecord::Execution),
            duration_ms: Some(duration),
            ..
        } => Some(at - i64::try_from(*duration).unwrap_or(0)),
        _ => Some(at),
    }
}

/// The folder that each command of `activity`, of the agent with these
/// `facts`, started in, by its `seq`.
fn started_in(activity: &SessionActivity, facts: &ReviewFacts) -> HashMap<u32, PathBuf> {
    let project = activity.project_path.as_deref();
    let mut folders = HashMap::new();
    for event in &activity.events {
        if !matches!(event.detail, ActivityDetail::Command { .. }) {
            continue;
        }
        let of_agent = folder_at(facts, started(event)).or(project);
        let of_agent = Path::new(of_agent.unwrap_or_default());
        let id = event.call_id.as_deref();
        let own = id.and_then(|id| facts.commands.get(id)?.folder.as_deref());
        let folder = own.map_or(of_agent.to_path_buf(), |own| of_agent.join(own));
        folders.insert(event.seq, folder);
    }
    folders
}

/// The folder that an agent worked in at `time`.
fn folder_at(agent: &ReviewFacts, time: Option<i64>) -> Option<&str> {
    let folders = &agent.folders;
    let mut latest_first = folders.iter().rev();
    let then = latest_first.find(|(since, _)| millis(since) <= time);
    then.or(folders.first()).map(|(_, folder)| folder.as_str())
}

/// Whether `event`, of the main agent, shows `subagent`.
fn is_shown_by(event: &ActivityEvent, subagent: &SubagentActivity) -> bool {
    let Some(shown_as) = subagent.shown_as.as_ref() else {
        return false;
    };
    event.call_id.as_ref() == Some(shown_as)
        || matches!(&event.detail, ActivityDetail::Subagent { child_session_key, .. }
            if child_session_key.as_ref() == Some(shown_as))
}

/// The call and the end of the subagents that `main` shows and that are not
/// among `subagents`. One that could not be started did nothing.
fn unread(
    main: &[ActivityEvent],
    subagents: &[SubagentActivity],
) -> Vec<(Option<String>, Option<i64>)> {
    let shown = main.iter().filter_map(|event| match &event.detail {
        ActivityDetail::Subagent {
            ended_at, status, ..
        } if *status != Some(ActivityStatus::Error) => Some((event, ended_at)),
        _ => None,
    });
    shown
        .filter(|(event, _)| !subagents.iter().any(|sub| is_shown_by(event, sub)))
        .map(|(event, ended_at)| (event.call_id.clone(), time_of(ended_at)))
        .collect()
}

/// Where a subagent works, as the main agent sees it.
struct Place<'a> {
    /// The folder of the session: paths are shown from there.
    project: Option<&'a Path>,
    /// The subagent's folder, when it is another one.
    folder: Option<&'a Path>,
    /// Its checkout, when that is not the one the main agent worked in when
    /// it started the subagent.
    apart: Option<PathBuf>,
}

impl<'a> Place<'a> {
    /// `main`: the folder of the main agent when the subagent started.
    fn of(project: Option<&'a str>, main: Option<&str>, folder: Option<&'a str>) -> Self {
        let main = main.or(project).map(Path::new);
        let folder = folder.map(Path::new);
        let apart = match (main, folder) {
            (Some(main), Some(folder)) if main != folder => {
                let own = checkout(folder);
                let is_same = match (&own, checkout(main)) {
                    (Some(own), Some(main)) => *own == main,
                    (None, None) => folder.starts_with(main) || main.starts_with(folder),
                    _ => false,
                };
                (!is_same).then(|| own.unwrap_or_else(|| folder.to_path_buf()))
            }
            _ => None,
        };
        let project = project.map(Path::new);
        Self {
            project,
            folder: folder.filter(|folder| Some(*folder) != project),
            apart,
        }
    }

    /// `path` as the main agent's record would have it: a relative path is
    /// one in the agent's folder.
    fn path_for_main(&self, path: String) -> String {
        let folder = match self.folder {
            Some(folder) if !path.starts_with(['/', '~']) => folder,
            _ => return path,
        };
        let path = folder.join(path);
        let in_project = self
            .project
            .and_then(|project| path.strip_prefix(project).ok());
        in_project.unwrap_or(&path).to_string_lossy().into_owned()
    }

    /// Whether the file at `path`, as [`Self::path_for_main`] gives it, is in
    /// a checkout that is not the main agent's.
    fn is_elsewhere(&self, path: &str) -> bool {
        self.apart.as_deref().is_some_and(|apart| {
            let path = absolute_path(path, self.project, None);
            path.starts_with(apart) || path.starts_with(real_path(apart))
        })
    }
}

/// The git checkout that `folder` is in.
fn checkout(folder: &Path) -> Option<PathBuf> {
    // Claude Code makes them in the repository, and removes them later: git
    // then finds the repository around them.
    let parts: Vec<_> = folder.components().collect();
    let made = parts
        .windows(2)
        .position(|pair| pair[0].as_os_str() == ".claude" && pair[1].as_os_str() == "worktrees");
    match made {
        Some(at) if parts.len() > at + 2 => Some(parts[..at + 3].iter().collect()),
        _ => git_root(folder),
    }
}
