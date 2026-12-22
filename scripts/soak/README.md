# Soak tests: c9watch left running for days

Roadmap-next R3. Three tools, from fast to real:

| Tool | Runs | What it shows |
|---|---|---|
| `soak.py` + `examples/soak_host` | Linux, minutes to hours (CI: 4 min) | the app's background work under fake agents: memory, open files, threads, child processes, CPU, files c9watch keeps, and whether the session list stays right, also after a suspend |
| `tests/soak/window-soak.spec.ts` | Chromium, minutes to hours | the window (Svelte frontend) under a stream of changing session lists: JavaScript heap, DOM nodes, event listeners |
| `mac-watch.sh` + `mac-summary.py` | the real app on a Mac, days | the same numbers for the installed app, through real sleeps |

None of them sends anything anywhere. `soak.py` and `mac-watch.sh` only read
`/proc`, `ps`, `lsof` and the fake home.

## soak.py

`examples/soak_host.rs` is the app's background work without the window:
the poll loop of `src-tauri/src/polling.rs` (detect, enrich, away index,
review bases, live relations in the local index, notification
transitions), the local index import worker, the review queue the window
reads on a timer, and the socket that answers `c9watch list`. `soak.py`
starts it in a fake home and, about once a second, changes something the
way agents do:

- Claude Code sessions start (one in six started by another session),
  work (records appended, registry status busy / idle / waiting), and exit,
  15% of them by SIGKILL, which leaves a stale registry file behind;
- Codex sessions start (a process named `codex` holding the rollout open, as `codex`
  does), write turns, and exit.

Every `--sample-s` it reads the host's RSS, open files, threads, CPU time
and children from `/proc`, the size of the files c9watch keeps, and checks
two session lists against what the fixture knows is live: `c9watch list`
(a fresh detection on the long-lived detector) and the host's last poll
(what the app would show). A change younger than `--settle-s` is not
checked yet; against the poll's list, neither is a change made after
that poll started. It also records the longest wait between two polls,
which is how stale the app's list could get.

Every `--disrupt-s`, one disruption, in turn:

| Disruption | What happens | Then |
|---|---|---|
| `suspend` / `suspend_long` | the host is stopped (SIGSTOP) for 45 s / 5 min while sessions keep starting, exiting and changing status, then continued: a laptop sleep or App Nap as c9watch sees it | time to the first poll, and until both lists are right |
| `projects_moved` | `~/.claude/projects` is renamed away for 20 s and back | until both lists are right |
| `upgrade` | `claude --version` and the registry report a newer Claude Code | same |
| `mass_exit` | every agent exits at once | same |
| `transcript_deleted` | a live session's project folder is deleted, then the session writes again | same |

```sh
cd src-tauri
cargo build --release --features cli --no-default-features --bin c9watch
cargo build --release -p c9watch-core --features cli --example soak_host
python3 ../scripts/soak/soak.py --host target/release/examples/soak_host \
    --cli target/release/c9watch --work /tmp/soak --minutes 110 --poll-ms 100
```

`--poll-ms 100` polls about 9 times a second instead of the app's once per
3.5 s (and on file events), so 110 minutes run as many polls as the app
does in 2.5 days. `--review-window-s` shortens the review queue's 24 h
window so sessions leave it during the run. Results: `samples.jsonl` (one
line per sample or disruption) and `summary.json` in `--work`.

### Pass/fail (`--check`)

- `soak_host` never exits;
- every `c9watch list` answers and every poll's list can be read, at
  least one list is checked, and every disruption asked for ran;
- every checked session list is right (no missing, extra or wrong-status session);
- after each disruption, both lists are right within 15 s, and after a
  suspend the first poll comes within 5 s. 15 s, because a Codex session
  whose rollout was written in the last 10 s stays listed even when no
  process holds it (`PROCESS_GRACE_MS`): after every agent exits, Codex
  cards can stay up to about 10 s;
- no two polls are more than 10 s apart (a suspend aside);
- the poll loop's published list is never more than 10 s old when a sample
  reads it (a stopped loop finishes no polls, so the gap check alone misses it);
- open files other than `/proc` and threads end within 2 of their
  warm-up value; no zombie child seen in two samples in a row;
- with `--max-rss-growth-pct N`, RSS grows less than N% after warm-up (R3: 10).

`c9watch list` does its own detection when the socket does not answer, so
the poll's list is what proves `soak_host` itself is right. Memory is not
judged in the 4-minute CI run: a short run is mostly warm-up and data
growth; use `--max-rss-growth-pct` and the fresh-host comparison on long runs.

Warm-up is the first tenth of the run. On Linux, `sysinfo` keeps
`/proc/<pid>/stat` open for every process on the machine, so the open-file
count follows the machine's process count; `fdsNotProc` leaves those out.

### Limits

- A SIGSTOP is not a real sleep. On a Mac, `Instant` stops during sleep
  while the wall clock jumps; under SIGSTOP both keep going. Caches that
  expire by `Instant` are therefore trusted for up to their own TTL of
  awake time after a wake: the same staleness as without a sleep. A real
  sleep is on the Mac checklist below.
- Linux only. On macOS, process lookup, FSEvents and `lsof` differ.

## window-soak.spec.ts

The built frontend with the Classic visual harness's IPC mock
(`tests/visual/harness/ipc-mock.ts`), in Chromium (only Chromium reports
heap size; WKWebView runs the same app code). A `sessions-updated` event
every 250 ms, a new session every 2 s and the oldest extra one ending, and
a tab switch every 30 s. After each forced garbage collection it records
heap, DOM nodes and listeners; it fails when the heap grows more than
`C9_SOAK_MAX_HEAP_GROWTH` (default 0.1) after warm-up, or DOM nodes or
listeners keep growing.

```sh
C9_SOAK_MINUTES=60 npx playwright test -c tests/soak/playwright.config.ts
```

`C9_SOAK_CHROMIUM` points at another Chromium binary. Results:
`tests/soak/.cache/window-soak.json`.

## On a Mac: mac-watch.sh

```sh
sh scripts/soak/mac-watch.sh ~/c9watch-soak.csv     # leave it running; Ctrl-C to stop
python3 scripts/soak/mac-summary.py ~/c9watch-soak.csv
```

Every 5 minutes (`C9WATCH_WATCH_EVERY`): the app's RSS, CPU, open files
(`lsof`), threads, the summed RSS of WebKit content processes (the
window; Safari's tabs count too, so quit Safari or read it as an upper
bound), and whether the Mac slept. The summary compares the first hour
with the last against the R3 limits: memory < 10% growth over 24 h, no
growth in open files.
