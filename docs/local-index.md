# Local index

The local index keeps a small record of your past sessions after the
harness deletes their transcripts. Claude Code deletes transcripts after 30
days by default; once a transcript is gone, History, Cost and the activity
summary have nothing to read. The index is a SQLite file that c9watch fills
from the harness folders while the transcripts still exist, so those three
can still show the session afterwards.

It keeps metadata, cost per day and the activity summary. It never keeps
what was said or run in a session.

## Where the file is

`<data dir>/com.minchenlee.c9watch/local-index.sqlite3`, where `<data dir>`
is the user data directory:

| System | Path |
|--------|------|
| macOS | `~/Library/Application Support/com.minchenlee.c9watch/local-index.sqlite3` |
| Linux | `$XDG_DATA_HOME/com.minchenlee.c9watch/local-index.sqlite3`, or `~/.local/share/com.minchenlee.c9watch/local-index.sqlite3` when `XDG_DATA_HOME` is not set |

The folder is the desktop app's data folder (the Tauri bundle identifier).
`c9watch index status` prints the path, and so does Settings › Integration ›
History index in the app.

Next to the database, SQLite keeps `local-index.sqlite3-wal` and
`local-index.sqlite3-shm` (the index uses WAL mode). A writer removes them
when it closes; a reader (`history`, `cost`, `activity`, `index status`)
can leave an empty `-wal` and a `-shm` behind. They are part of the
database: copy or delete the three together. When
c9watch creates the folder it makes it readable by you only (mode 0700); it
creates the database file with mode 0600, and SQLite gives the `-wal` and
`-shm` files the same mode. A folder that already exists keeps its mode.

## What is stored

Four tables (schema version 2; version 1 had no `relations` and none of the three `sessions` columns marked v2):

**`sessions`**, one row per session:

| Field | What it holds |
|-------|---------------|
| `provider`, `session_id` | The session's key (`claudeCode`, `codex`, `cursor`, `pi`) |
| `project`, `project_name` | The working directory and its last path part |
| `surface`, `agent_kind` | Where the session ran (for example `cli`) and whether it is a root session or a subagent |
| `parent_session_id` | The parent thread of a Codex subagent |
| `repo_root`, `worktree` (v2) | The main checkout of the git repository `project` is in, and the linked worktree's folder name. Kept so a gone session still groups with its repository. Empty outside a repository |
| `orchestrator_json` (v2) | The orchestration tool's id the session ran under, from its environment (for example Herdr Core's terminal or an Orca worktree): `{"tool", "kind", "id"}`. Never its name or any text |
| `title`, `title_source` | Empty: no title is stored today (see below) |
| `started_ms`, `last_activity_ms` | Earliest start and latest activity seen, in milliseconds |
| `first_indexed_ms`, `updated_ms` | When the row was first written and last changed |
| `source_path`, `source_size`, `source_mtime_ns` | The transcript file the row was read from, with its size and modification time |
| `source_gone_ms` | When an import first found that file gone; empty while it exists |
| `activity_schema`, `activity_json`, `activity_fingerprint` | The activity summary (Claude Code and Codex only), the summary format version, and the source version it was read from |

The activity summary holds the start and end time, the number of turns,
commands, file edits, subagents and waits, the total wait and active time,
the session's token counts and cost, and the paths of the files changed (at
most 500 paths per session; the full count is kept). It does not hold the
events, so no command text and no subagent description. An open wait
(`waitingSince`) is never stored.

`activity_schema` is the version of the stored summary (4 today). It is not
the `schema` that `c9watch activity` prints, which stays 1. A summary stored
with an older version is read again from its transcript at the next import.
Once the transcript is gone that cannot happen, so an older summary is shown
with only what it is known to hold. A version-1 summary has no cost `model`
(it was picked by an earlier rule). A version-1 Claude Code summary shows
`cacheWriteTokens: 0` with `cacheWriteTokensUnknown: true`: that build did
not record cache writes, and its `cost` includes them. A version-2 Claude
Code `cost` has the older prices: one-hour cache writes as five-minute ones,
and no advisor runs. A Codex summary up to version 3 can lack files that a
script changed, and counts a patch that did not apply as an edit. A stored
summary that cannot be read is logged and shown as unreadable, not as missing.

**`cost_days`**, one row per session, day and model, the same rows `cost`
shows: `date`, `model`, `timestamp` (the earliest usage of the day), `cost`
(USD), `cost_available`, and the token counts `input_tokens`,
`cached_input_tokens`, `output_tokens`, `reasoning_output_tokens`,
`total_tokens`, and `counting` (below). Pi has one row per session and day
(with the day's main model), Claude Code and Codex one per session, day and
model. Cursor has no cost data. An import compares each day of a session, live against stored,
by its total tokens over all models. The side with more tokens is kept
whole: the live rows replace the stored ones when the live day has at least
as many tokens, else the stored rows stay. The two sides are never mixed,
so a day whose model changed is not counted twice. A stored day that is not
in the live data at all is kept. A stored day is removed only by retention
or by clearing. So a Codex thread written to two rollout files keeps its
cost when one file is deleted, also when both files have the same date.
This is not exact: the kept day is the larger of the two, not their union.
When a day lost one file and gained new usage in the other, it shows
whichever side has more tokens.

`counting` is the rule the row was counted by. Claude Code rows written
before schema version 3 are rule 1: they counted a message once per
transcript line and left out subagents, so they are often too high. Rule 2
counts each message once and adds subagents. A rule-1 row is never compared
with live data: it is dropped as soon as its session has live rows. Only a
session whose records are gone everywhere else keeps its rule-1 rows, since
nothing is left to count again.

**`relations`** (v2), one row per pair of sessions and kind of link:
`parent_provider`, `parent_session`, `child_provider`, `child_session`,
`kind` (`launched`, `teammate`, `thread` or `message`), `via` (the field
it came from, such as `launchedBy` or `messagePeers`), `inferred` (matched,
not recorded), `messages` (for `message`: how many both ways, the most seen)
and `first_seen_ms`, `last_seen_ms`. The app writes them while the sessions
are live, from what detection sees, so History can still show who started
or messaged whom after the orchestration tool forgot it. Only keys are
stored, never a message. A `message` row has one row per pair: the smaller
key is the parent. Retention removes a relation once neither session is in
`sessions` and it was last seen before the cutoff; clearing removes all.

**`meta`**: `retention_days`, `last_prune_ms`, `last_import_ms`, and the
clock state pruning goes by (see [When it is filled](#when-it-is-filled)):
`clock_anchor_ms`, the trusted time, and `clock_candidate_first_ms`,
`clock_candidate_last_ms` and `clock_candidate_passes`, a new clock being
watched (its first and last time and how many imports saw it).

### What is never stored

- prompts, History's `display` and `firstPrompt`, or any part of a prompt;
- messages, assistant text, reasoning, tool input or output;
- command text, subagent descriptions, activity events;
- titles of any kind (see below);
- the session name `cost` shows for a Claude Code session without a title,
  which is the start of its first prompt.

No title is stored: not Claude Code's AI title, Codex thread names or
Cursor chat names, and not Claude Code's `custom-title` either. Claude Code
writes `custom-title` for titles you typed, but also for a name a model
generated (its rename command without a name) and for the start of your
first prompt (forking a session without a name), and the record does not
say which. The import does not read it. c9watch's own fallback file
`~/.claude/session-monitor-titles.json` is not read by the import. A title
an earlier build stored is never shown. The first time c9watch opens the
index for writing (the next import, `index update`, or a Settings change),
it sets every stored title to empty, the rows of deleted transcripts
included. The text itself leaves the files once the last connection to
the index has closed, which copies the changed pages into the database
file and removes the `-wal` file (SQLite overwrites the old bytes).

A History row whose transcript was deleted therefore shows no title: the
row shows "Prompt not kept" in place of the prompt, with its project and
time, and its detail view is headed with the project name. In `cost` its
`sessionName` is empty (the app's Cost tab then shows the start of the
session id).

The code enforces this at the write API: its inputs have no field for any
of the above, and a title is accepted only from a source the title policy
allows (`title_source_is_storable` in
`src-tauri/core/src/session/local_index/mod.rs`, which allows none today).
The test `history_survives_transcript_cleanup` scans the database, `-wal`
and `-shm` files for planted prompt, command and `custom-title` text after
an import.

## When it is filled

Only an import writes the index. There are two ways to run one:

- **The desktop app** runs an import in the background: the first 90
  seconds after launch, then every 3 hours (every 10 minutes while
  activity summaries are still left to read, or after a pass was skipped
  because the index was busy). Each pass reads the session metadata and
  cost, then activity summaries for at most 20 seconds. A pass never runs
  while a clear or a retention change runs. If the file at the index path
  cannot be written (it is not a c9watch index, cannot be read, or was
  written by a newer c9watch), the app logs that once per run, tries again
  only every 3 hours, and leaves the file as it is.
- **`c9watch index update`** runs the same import once, with no time limit,
  and prints what it changed.

`c9watch history`, `cost` and `activity`, and the app's History and Cost
tabs, only read the index. They never create or write it. So the CLI alone
never fills it: run `c9watch index update` (for example from a scheduled
job) if you do not use the app.

An import:

1. Reads the sessions History and Cost show today (Claude Code, Codex,
   Cursor, Pi) with the same loaders, and writes their metadata and cost
   rows. OpenCode has no History or Cost in c9watch and is not indexed.
   Times read from the records are capped at the current time when the
   clock is trusted (see step 3), and left as they are otherwise. A Claude
   Code session that only the cost cache still knows (its transcript was
   deleted before an import saw it) is recorded with the path its
   transcript had, `~/.claude/projects/<encoded project>/<id>.jsonl`.
   The transcript is not read for a title.
2. Marks a session gone when its transcript file no longer exists, and
   present again when it is back. A transcript that is a symbolic link
   counts as gone when the file it points to is gone. If a harness folder
   exists but cannot be read, none of its sessions is marked gone.
3. Removes sessions older than the retention (see below), by a clock it
   trusts and at a limited pace. The index keeps a trusted time apart from
   the time of the last import.
   - An import whose clock is not earlier than the trusted time and at most
     30 days after it prunes as of the earlier of its clock and the trusted
     time plus 2 days, and moves the trusted time there. However far the
     clock jumped, one import moves pruning by at most 2 days.
   - Any other import (the clock is earlier than the trusted time, or more
     than 30 days after it) removes nothing, reports `pruneSkipped: true`,
     and does not date anything back to its clock.
   - An import that did not prune at its own clock (held back by the 2
     days, or skipped) records that clock as a candidate. When later
     imports agree with it for at least 7 days by that clock and over at
     least 5 imports, the candidate becomes the trusted time. A clock that
     goes back and forth never prunes by its wrong side. An index from an
     earlier build, which has no trusted time yet, also waits those 7 days
     and 5 imports.

   These guards measure the machine's clock, the only clock c9watch has.
   They cannot tell real time from a clock that is wrong in a steady way:
   a wrong clock that stays the same kind of wrong for 7 days and 5
   imports is believed. What they bound is how fast pruning can follow the
   clock. A correct clock catches up as long as imports are at most 30
   days apart. Imports that are always more than 30 days apart never prune
   (nothing is lost; the index only grows). If you use only the CLI, run
   `c9watch index update` at least once a month, better once a week.
4. Reads the activity summary of each Claude Code and Codex session whose
   transcript changed since it was last read, oldest first. A transcript
   modified in the last 10 minutes is left for a later pass, so a session
   that is still running is read once it is quiet. A transcript that cannot
   be read is tried again on the next pass.

Besides the index, an import writes the files that History and Cost already
write when they load: the Claude Code cost cache (`~/.claude/cost-cache.json`, with
`cost-cache.resume.json` beside it)
when a transcript changed, and the Codex archive cache
(`~/.codex/c9watch-archive-cache.json`, with its listing file
`~/.codex/c9watch-archive-cache.listing.json`) when a rollout changed. It adds no
new content to them. The cost cache is written to a temporary file next to
it and renamed into place, so no reader sees half a file. The cache keeps
its file mode (a new one is readable by you only), a symbolic link at that
path stays a link and its target is replaced, and temporary files a crash
left behind are removed by the next write once they are an hour old.

## How History, Cost and Activity use it

Live data comes first. A session from the index is shown only when all
three hold:

- the session is not in the live data: no History row, no cost record,
  or, for activity, no transcript with that ID in the harness folder. A
  transcript that exists but cannot be read gives the usual error, not
  the stored summary. Codex IDs match in any letter case;
- an import has marked it gone;
- its transcript file does not exist now (a symbolic link whose target is
  gone counts as not existing, as it does for the import).

Cost has more rules, per day, for a session that still has live cost
records. It also gets its stored days whose date none of its live records
has (for example the days of one deleted rollout of a Codex thread). A
date both have is taken whole from the side with more tokens: the live
records, unless the stored day is larger (part of that day was in a file
since deleted). Stored Claude Code days counted by the older rule are not
used for such a session. The two sides are never mixed, so no day is counted twice.
This relies on the live data and the index putting a usage on the same
date: every loader dates a record by the UTC date of its timestamp, and a
test pins that. If a loader ever dated records differently, a session
could get its old stored days beside the same usage under new dates.

Such a row carries `sourceGone: true` (the JSON field is left out
otherwise). In the app, History shows it with a "Transcript removed" badge;
opening it shows the kept metadata and activity summary instead of a
conversation. When no summary was kept, it says so ("No activity summary
was kept for this session."). When the index or the stored summary could
not be read, it says that instead ("The activity summary could not be
read.").

The index also holds Claude Code sessions that only Cost knew (sessions with
no line in `~/.claude/history.jsonl`, which History does not list, and
sessions that only the cost cache still remembers). Once their transcript
is gone, they appear in History as well, and their cost stays in Cost when
the cost cache is rebuilt.

`activity` needs the full session key (`claudeCode:<id>` or `codex:<id>`)
or the full bare ID for a gone session: a short prefix is resolved against
the live transcripts only.

## What survives a transcript cleanup

Survives:

- the History row: id, project, time and kinds, with no title;
- cost per session, day and model, in `cost`, `cost --session` and the
  Cost tab;
- the activity summary (counts, times, files changed, cost), with an empty
  event list.

Does not survive:

- the conversation: there is nothing to open, and `view` has nothing to
  show;
- full-text search: `c9watch search` and History's search read the
  transcripts when you search;
- activity events (the timeline);
- the first prompt and every title, typed or generated;
- sessions deleted before any import saw them (except Claude Code sessions
  the cost cache still remembered at the first import: their metadata and
  cost are kept, with no activity summary);
- the activity summary of a session deleted before an import read it: a
  session whose transcript was still changing within 10 minutes of the
  last pass, or was deleted between passes, keeps its History row and cost
  but has no summary (or the summary of an earlier version);
- nothing shows from the index until the next import has run after the
  deletion: in between, the session is missing from History.

A day that still has a cost record in the live data takes its cost from
there (the Claude Code cost cache keeps records of deleted transcripts
until the cache is rebuilt), unless the stored day has more tokens: then
the stored rows of that day are shown instead, marked as from the index.
As in the import, one side is shown whole, never both.

## Per harness: when its own files are deleted

What c9watch shows for each harness once a session's source files are
gone, without the index (the live loaders) and with it. Whether and when
each harness deletes its own files was not looked into here; the roadmap
states a 30-day default for Claude Code, which was not checked either.
Paths are under `src-tauri/core/src/session/`.

**Claude Code** (`~/.claude/projects/<project>/<id>.jsonl`)

- Its own retention: not looked into.
- History: the row is dropped as soon as the transcript is missing
  (`filter_and_enrich` in `history.rs`). With the index: kept, marked
  gone.
- Cost: the cost cache `~/.claude/cost-cache.json` keeps the records of a
  deleted transcript, since only new or changed transcripts are read
  (`session_records_in` in `cost.rs`). They go when the cache is rebuilt
  (its version changed). With the index: kept after that too.
- Search: reads the transcripts when you search (`deep_search_under` in
  `history.rs`). Gone at once, with or without the index.
- Activity: reads the transcript (`extract` in `claude_activity.rs`), so
  it is an error. With the index: the stored summary, with no events.

**Codex** (`~/.codex/sessions/`)

- Its own retention: not looked into. Codex can replace a rollout it has not
  written for seven days by a compressed copy (`.jsonl.zst`) and turn it back
  when the thread is resumed. c9watch reads both, so the session is not gone
  (`rollout_file.rs`).
- History and Cost: both come from the archive cache
  `~/.codex/c9watch-archive-cache.json` (`codex_history_entries` in
  `history.rs`, `codex_cost_records` in `cost.rs`). The cache drops a
  rollout that is no longer on disk at its next refresh (`refresh_cache`
  in `codex_archive.rs`). With the index: kept.
- Search: reads the message text kept in that same cache
  (`search_rollout` in `codex_archive.rs`). Gone at the next refresh,
  with or without the index.
- Activity: reads the rollout (`extract` in `codex_activity.rs`), so it is
  an error. With the index: the stored summary, with no events.

**Cursor** (`~/.cursor/projects/`)

- Its own retention: not looked into.
- History: lists the transcripts on disk (`cursor_history_entries` in
  `cursor.rs`), so the row is gone. With the index: kept, marked gone.
- Cost: c9watch has no Cursor cost data.
- Search: reads the transcripts (`search_cursor_transcripts` in
  `cursor.rs`). Gone, with or without the index.
- Activity: not supported (`session_activity_in` in `activity.rs`), with
  or without the index.

**Pi** (`~/.pi/agent/sessions/`)

- Its own retention: not looked into.
- History and Cost: read from the transcripts at every load
  (`pi_history_entries` and `pi_cost_records` in `pi.rs`), so both are
  gone. With the index: kept.
- Search: reads the transcripts (`pi_deep_search` in `pi.rs`). Gone, with
  or without the index.
- Activity: not supported (`session_activity_in` in `activity.rs`).

**OpenCode**

- Its own retention: not looked into.
- c9watch has no OpenCode History, Cost or search, and no activity
  (`session_activity_in` in `activity.rs`). OpenCode sessions are not
  indexed.

## Retention

Sessions are kept for 365 days by default, counted from their last
activity (else their start, else when they were first indexed). Change it
in Settings › Integration › History index: 90 days, 1 year, 2 years or
Forever. Forever never removes anything. The CLI has no retention command.

Every import whose clock is trusted (see [When it is filled](#when-it-is-filled))
prunes: it deletes the sessions (and their cost rows) whose last activity
is older than the retention. Changing the retention in
Settings prunes at once, so when the new setting would remove sessions
now, Settings first asks "Remove {n} sessions older than {period}?", adds
"{m} of them have no transcript and cannot be restored." when some of them
are gone, and changes nothing until you choose Remove. A change that
removes nothing (a longer retention, or no session that old) is saved
without asking. The change removes exactly the sessions you were shown,
or nothing. Settings sends a digest of the sessions in its question, and
the change goes ahead only if the sessions it would remove now have the
same digest. If an update added or removed old sessions in between, even
with the counts unchanged, nothing is changed (the retention neither) and
Settings asks again with the new counts. Pruning goes by age only: a session whose
transcript still exists is removed from the index all the same (it is
still shown from the transcript), and an import with a trusted clock does
not add sessions that are already older than the retention.

## Clearing

- In the app: Settings › Integration › History index › Clear index. It
  asks "Remove all {n} sessions from the index?", with "{m} of them have no
  transcript and cannot be restored." when some are gone, and clears only
  after you choose Clear. The button is off while the index holds no
  session. If the file cannot be read as an index, Settings says "The
  index file could not be read. c9watch left it untouched." with its path,
  and offers no clear: c9watch never deletes or replaces a file it cannot
  identify.
- From the CLI: `c9watch index clear --yes`. Without `--yes` it refuses and
  changes nothing.

Clearing deletes every session and cost row and keeps the retention
setting. Deleted rows are overwritten (SQLite `secure_delete`), and the
file is compacted afterwards, when no other connection has the index open
(another c9watch process reading or importing). While one has, earlier
copies of the rows stay in the `-wal` file and in unused pages until a
later checkpoint, which any later write or a second clear runs once the
other connection has closed. Clearing does not touch the harness folders,
the transcripts, or the caches c9watch keeps there
(`~/.claude/cost-cache.json`, `~/.codex/c9watch-archive-cache.json`). The
next import adds back every session whose transcript still exists.

To remove the index completely, quit the app and delete the three files
(`local-index.sqlite3`, `-wal`, `-shm`). The app's next pass or `index update`
creates a new one.

## Versions

The index is not a cache: c9watch never deletes or rebuilds it. A newer
c9watch upgrades the schema in place, only by adding to it. A file written
by a newer c9watch than the one running is opened read-only: it is still
read, nothing is written to it, and `index status` reports `readOnly:
true`. A file at that path that is not a c9watch index (another database,
or not a database) is an error and is left as it is.

## Local only

The index stays on your computer. It is not sent anywhere (c9watch has no
telemetry), and the app's remote access server does not serve it: remote
clients get no History, Cost, activity or index status.
