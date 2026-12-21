#!/usr/bin/env python3
"""Soak test for c9watch's background work (roadmap-next R3).

Runs `soak_host` (the app's poll loop without the window) against a fake
home where fake Claude Code and Codex agents start, work, wait and exit
all the time, and checks over hours that

- memory, open files, threads and child processes do not grow,
- `c9watch list` keeps showing exactly the live sessions with the right
  status,
- after a suspend (the host stopped while the agents keep changing, as
  after a laptop sleep), a moved or deleted record folder, and a harness
  upgrade, detection is right again without a restart,
- the files c9watch keeps (data folder, Codex cache) stay small.

Linux only (reads /proc). Sends nothing anywhere. Stdlib only.

    python3 scripts/soak/soak.py --host target/release/examples/soak_host \
        --cli target/release/c9watch --work /tmp/soak --minutes 120

See scripts/soak/README.md for what each number means.
"""
import argparse
import json
import os
import random
import shutil
import signal
import statistics
import subprocess
import sys
import threading
import time
import uuid
from datetime import datetime, timezone

CLAUDE_VERSION = [2, 1, 352]
WORDS = ("refactor session cache parser tokens stream retry upload test build index "
         "render timeline status detector provider adapter review diff commit branch").split()


def iso(t):
    return datetime.fromtimestamp(t, timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z"


def enc(path):
    return "".join(c if c.isalnum() and c.isascii() else "-" for c in path)


class Fixture:
    """The fake home and its agents. Every change is written down so the
    expected `c9watch list` is known at any time."""

    def __init__(self, work, rnd, projects):
        self.work = work
        self.home = os.path.join(work, "home")
        self.bin = os.path.join(work, "bin")    # first on PATH: the `claude` command
        self.fake = os.path.join(work, "fake")  # the long-lived agent processes
        self.rnd = rnd
        self.claude = {}  # sid -> dict(pid, proc, cwd, status, changed, path, parent)
        self.codex = {}   # sid -> dict(proc, cwd, path, changed)
        self.ended = {}   # sid -> when it ended
        self.ended_codex = set()
        self.agents_checked = set()
        self.version = list(CLAUDE_VERSION)
        self.projects = []
        for d in (self.home, self.bin, self.fake):
            os.makedirs(d, exist_ok=True)
        os.makedirs(os.path.join(self.home, ".claude", "sessions"), exist_ok=True)
        os.makedirs(os.path.join(self.home, ".claude", "projects"), exist_ok=True)
        os.makedirs(os.path.join(self.home, ".codex", "sessions"), exist_ok=True)
        for i in range(projects):
            p = os.path.join(self.home, "work", f"proj-{i:02d}")
            os.makedirs(p, exist_ok=True)
            if i % 2 == 0 and not os.path.isdir(os.path.join(p, ".git")):
                env = dict(os.environ, GIT_AUTHOR_NAME="s", GIT_AUTHOR_EMAIL="s@example.invalid",
                           GIT_COMMITTER_NAME="s", GIT_COMMITTER_EMAIL="s@example.invalid")
                with open(os.path.join(p, "README"), "w") as f:
                    f.write("soak\n")
                for cmd in (["git", "init", "-q", "-b", "main"], ["git", "add", "-A"],
                            ["git", "-c", "commit.gpgsign=false", "commit", "-q", "-m", "init"]):
                    subprocess.run(cmd, cwd=p, env=env, check=True)
            self.projects.append(p)
        # Live agents are copies of bash under the harness's process name,
        # blocked reading a pipe that is never written, so the process table
        # looks like the real thing. Not copies of sleep/tail: on a
        # multi-call coreutils (uutils, Ubuntu 25.10+) the binary picks its
        # program by its own file name and refuses `claude`.
        for name in ("claude", "codex"):
            shutil.copy(shutil.which("bash") or "/bin/bash", os.path.join(self.fake, name))
        self.write_shim()

    def agent(self, name, args, cwd, env):
        proc = subprocess.Popen([os.path.join(self.fake, name)] + args, cwd=cwd, env=env,
                                stdin=subprocess.PIPE, stdout=subprocess.DEVNULL,
                                start_new_session=True)
        if name not in self.agents_checked:
            # A fake agent that exits at once would make every check fail
            # for the wrong reason.
            time.sleep(0.2)
            if proc.poll() is not None:
                raise SystemExit(f"fake {name} exited at once ({proc.returncode})")
            self.agents_checked.add(name)
        return proc

    # ── the `claude` command ──────────────────────────────────────────
    def write_shim(self):
        """`claude --version` and `claude agents --json`, answered from the
        registry (~/.claude/sessions) like Claude Code does."""
        version = ".".join(map(str, self.version))
        shim = os.path.join(self.bin, "claude")
        with open(shim + ".tmp", "w") as f:
            f.write(f"""#!/usr/bin/env python3
import json, os, sys
if "--version" in sys.argv:
    print("{version} (Claude Code)"); sys.exit(0)
if sys.argv[1:2] == ["agents"]:
    d = os.path.join(os.environ["HOME"], ".claude", "sessions")
    rows = []
    for name in sorted(os.listdir(d)) if os.path.isdir(d) else []:
        try:
            r = json.load(open(os.path.join(d, name)))
        except Exception:
            continue
        rows.append({{k: r[k] for k in ("pid", "cwd", "kind", "startedAt", "sessionId", "status") if k in r}})
    print(json.dumps(rows)); sys.exit(0)
sys.exit(1)
""")
        os.chmod(shim + ".tmp", 0o755)
        os.replace(shim + ".tmp", shim)

    def upgrade(self):
        self.version[2] += 1
        self.write_shim()
        for s in self.claude.values():
            self.write_registry(s)

    # ── Claude Code ───────────────────────────────────────────────────
    def transcript(self, cwd, sid):
        return os.path.join(self.home, ".claude", "projects", enc(cwd), sid + ".jsonl")

    def write_registry(self, s):
        path = os.path.join(self.home, ".claude", "sessions", f"{s['pid']}.json")
        row = {"sessionId": s["sid"], "pid": s["pid"], "cwd": s["cwd"], "startedAt": s["started"],
               "version": ".".join(map(str, self.version)), "entrypoint": "cli",
               "kind": "interactive", "status": s["status"]}
        with open(path + ".tmp", "w") as f:
            json.dump(row, f)
        os.replace(path + ".tmp", path)

    def append(self, path, lines):
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "a") as f:
            for line in lines:
                f.write(json.dumps(line, separators=(",", ":")) + "\n")

    def claude_turn(self, s, kind):
        now = time.time()
        base = {"isSidechain": False, "sessionId": s["sid"], "cwd": s["cwd"],
                "version": ".".join(map(str, self.version)), "gitBranch": "main",
                "userType": "external", "entrypoint": "cli"}
        u = str(uuid.uuid4())
        text = " ".join(self.rnd.choice(WORDS) for _ in range(self.rnd.randint(5, 60)))
        if kind == "user":
            # Claude Code also writes each prompt to ~/.claude/history.jsonl:
            # History and the review queue read it.
            self.append(os.path.join(self.home, ".claude", "history.jsonl"),
                        [{"display": text[:80], "pastedContents": {}, "timestamp": int(now * 1000),
                          "project": s["cwd"], "sessionId": s["sid"]}])
            line = dict(base, parentUuid=s.get("last"), uuid=u, timestamp=iso(now), type="user",
                        message={"role": "user", "content": text})
        else:
            stop = "end_turn" if kind == "end" else "tool_use"
            content = [{"type": "text", "text": text}]
            if stop == "tool_use":
                # Commands and edited files are what a review card lists.
                if self.rnd.random() < 0.5:
                    tool = {"name": "Bash", "input": {"command": "cargo test " + text[:60]}}
                else:
                    f = os.path.join(s["cwd"], "src", f"{self.rnd.choice(WORDS)}-{self.rnd.randint(0, 40)}.rs")
                    tool = {"name": "Edit", "input": {"file_path": f, "old_string": text[:40],
                                                      "new_string": text[:60]}}
                content.append({"type": "tool_use", "id": "toolu_" + u.replace("-", "")[:22], **tool})
            line = dict(base, parentUuid=s.get("last"), uuid=u, timestamp=iso(now), type="assistant",
                        message={"model": "claude-opus-5-5", "id": "msg_" + u[:20], "type": "message",
                                 "role": "assistant", "content": content, "stop_reason": stop,
                                 "usage": {"input_tokens": 3, "output_tokens": 200,
                                           "cache_creation_input_tokens": 100,
                                           "cache_read_input_tokens": 9000}})
        s["last"] = u
        self.append(s["path"], [line])

    def start_claude(self):
        sid = str(uuid.uuid4())
        cwd = self.rnd.choice(self.projects)
        env = {"HOME": self.home, "PATH": "/usr/bin:/bin", "TERM": "xterm-256color"}
        parent = None
        # Every sixth one is started by another live session (`claude -p`).
        if self.claude and self.rnd.random() < 1 / 6:
            parent = self.rnd.choice(list(self.claude))
            env["CLAUDE_CODE_SESSION_ID"] = parent
        proc = self.agent("claude", ["-c", "read -r _"], cwd, env)
        s = {"sid": sid, "pid": proc.pid, "proc": proc, "cwd": cwd, "status": "busy",
             "started": int(time.time() * 1000), "changed": time.time(),
             "path": self.transcript(cwd, sid), "parent": parent}
        self.claude[sid] = s
        self.append(s["path"], [{"type": "permission-mode", "sessionId": sid}])
        self.claude_turn(s, "user")
        self.write_registry(s)

    def set_status(self, s, status):
        if status == "busy":
            self.claude_turn(s, "user")
            self.claude_turn(s, "tool")
        elif status == "idle":
            self.claude_turn(s, "end")
        s["status"] = status
        s["changed"] = time.time()
        self.write_registry(s)

    def end_claude(self, sid, hard=False):
        s = self.claude.pop(sid)
        self.ended[sid] = time.time()
        if hard:
            # SIGKILL: Claude Code never runs its exit path, so its registry
            # file stays behind with a dead pid.
            s["proc"].kill()
        else:
            s["proc"].terminate()
            try:
                os.remove(os.path.join(self.home, ".claude", "sessions", f"{s['pid']}.json"))
            except FileNotFoundError:
                pass
        s["proc"].wait()
        s["proc"].stdin.close()
        return s

    # ── Codex ─────────────────────────────────────────────────────────
    def start_codex(self):
        sid = str(uuid.uuid4())
        cwd = self.rnd.choice(self.projects)
        now = time.time()
        d = datetime.fromtimestamp(now, timezone.utc)
        path = os.path.join(self.home, ".codex", "sessions", d.strftime("%Y/%m/%d"),
                            f"rollout-{d.strftime('%Y-%m-%dT%H-%M-%S')}-{sid}.jsonl")
        self.append(path, [{"timestamp": iso(now), "type": "session_meta",
                            "payload": {"id": sid, "session_id": sid, "timestamp": iso(now), "cwd": cwd,
                                        "originator": "codex-tui", "cli_version": "0.171.0",
                                        "source": "cli", "model_provider": "openai"}}])
        self.codex_turn({"path": path, "cwd": cwd}, start=True)
        # Holds the rollout open, as Codex does.
        proc = self.agent("codex", ["-c", 'exec 3<"$1"; read -r _', "codex", path], cwd,
                          {"HOME": self.home, "PATH": "/usr/bin:/bin"})
        self.codex[sid] = {"sid": sid, "proc": proc, "cwd": cwd, "path": path, "changed": now}

    def codex_turn(self, s, start=False):
        now = time.time()
        tid = str(uuid.uuid4())
        lines = [{"timestamp": iso(now), "type": "event_msg",
                  "payload": {"type": "task_started", "turn_id": tid, "started_at": int(now),
                              "model_context_window": 475000}},
                 {"timestamp": iso(now), "type": "event_msg",
                  "payload": {"type": "user_message", "message": "run the tests"}},
                 {"timestamp": iso(now), "type": "response_item",
                  "payload": {"type": "message", "role": "assistant",
                              "content": [{"type": "output_text", "text": "Done."}]}},
                 {"timestamp": iso(now), "type": "event_msg",
                  "payload": {"type": "task_complete", "turn_id": tid, "last_agent_message": "Done."}}]
        self.append(s["path"], lines)
        if not start:
            s["changed"] = now

    def end_codex(self, sid):
        s = self.codex.pop(sid)
        self.ended[sid] = time.time()
        self.ended_codex.add(sid)
        s["proc"].terminate()
        s["proc"].wait()
        s["proc"].stdin.close()

    def stop_all(self):
        for sid in list(self.claude):
            self.end_claude(sid)
        for sid in list(self.codex):
            self.end_codex(sid)

    # ── expected `c9watch list` ───────────────────────────────────────
    def expected(self, settle):
        """Sessions whose last change is older than `settle` seconds:
        id -> expected status. Newer ones may still be in flight."""
        cutoff = time.time() - settle
        out = {}
        for sid, s in self.claude.items():
            if s["changed"] <= cutoff:
                out[sid] = {"busy": "Working", "idle": "WaitingForInput",
                            "waiting": "NeedsAttention"}[s["status"]]
        for sid, s in self.codex.items():
            if s["changed"] <= cutoff:
                out[sid] = None  # Codex status is inferred from the record; only presence is checked
        return out

    def fresh_ids(self, settle):
        now = time.time()
        cutoff = now - settle
        # A Codex session stays listed up to PROCESS_GRACE_MS (10 s) after
        # its last write, even with no process holding the rollout.
        codex_cutoff = now - max(settle, 12)
        return ({sid for sid, s in list(self.claude.items()) + list(self.codex.items())
                 if s["changed"] > cutoff}
                | {sid for sid, t in self.ended.items()
                   if t > (codex_cutoff if sid in self.ended_codex else cutoff)})


def proc_stats(pid):
    """RSS, open files, threads, CPU seconds and live/zombie children."""
    out = {}
    with open(f"/proc/{pid}/status") as f:
        for line in f:
            k, _, v = line.partition(":")
            if k in ("VmRSS", "VmHWM", "Threads"):
                out[k] = int(v.split()[0])
    kinds = {}
    for fd in os.listdir(f"/proc/{pid}/fd"):
        try:
            target = os.readlink(f"/proc/{pid}/fd/{fd}")
        except OSError:
            continue
        if "inotify" in target:
            kind = "inotify"
        elif ":" in target and not target.startswith("/"):
            kind = target.split(":")[0]
        else:
            kind = "procfs" if target.startswith("/proc/") else "file"
        kinds[kind] = kinds.get(kind, 0) + 1
    out["fds"] = sum(kinds.values())
    out["fdKinds"] = kinds
    # sysinfo keeps /proc/<pid>/stat open for each process it tracks
    # (Linux only), so that part follows the machine's process count.
    out["fdsNotProc"] = out["fds"] - kinds.get("procfs", 0)
    with open(f"/proc/{pid}/stat") as f:
        parts = f.read().rsplit(")", 1)[1].split()
    tick = os.sysconf("SC_CLK_TCK")
    out["cpu_s"] = (int(parts[11]) + int(parts[12])) / tick
    children = zombies = 0
    for p in os.listdir("/proc"):
        if not p.isdigit():
            continue
        try:
            with open(f"/proc/{p}/stat") as f:
                st = f.read().rsplit(")", 1)[1].split()
        except OSError:
            continue
        if int(st[1]) == pid:
            children += 1
            zombies += st[0] == "Z"
    out["children"] = children
    out["zombies"] = zombies
    return out


def dir_bytes(path):
    total = 0
    for root, _, files in os.walk(path):
        for name in files:
            try:
                total += os.path.getsize(os.path.join(root, name))
            except OSError:
                pass
    return total


def kept_files(home):
    """Sizes of what c9watch itself writes: its data folder and the Codex
    archive cache. Never the agents' own records."""
    data = os.path.join(home, ".local", "share", "com.minchenlee.c9watch")
    out = {"dataDirBytes": dir_bytes(data), "dataFiles": {}}
    if os.path.isdir(data):
        for name in os.listdir(data):
            p = os.path.join(data, name)
            if os.path.isfile(p):
                out["dataFiles"][name] = os.path.getsize(p)
    out["codexCacheBytes"] = sum(
        os.path.getsize(os.path.join(home, ".codex", n))
        for n in os.listdir(os.path.join(home, ".codex")) if n.startswith("c9watch-"))
    return out


class Host:
    def __init__(self, binary, fx, poll_ms, import_s, log, review_s, review_window_s):
        env = {"HOME": fx.home, "PATH": f"{fx.bin}:/usr/bin:/bin", "C9WATCH_HOST_LOG": "1",
               "C9WATCH_SOAK_POLL_MS": str(poll_ms), "C9WATCH_SOAK_IMPORT_S": str(import_s),
               "LANG": "C.UTF-8", "C9WATCH_SOAK_STATE": os.path.join(fx.work, "poll-state.json"),
               "C9WATCH_SOAK_REVIEW_S": str(review_s), "C9WATCH_SOAK_REVIEW_WINDOW_S": str(review_window_s)}
        self.state = env["C9WATCH_SOAK_STATE"]
        self.proc = subprocess.Popen([binary], env=env, stdout=subprocess.PIPE,
                                     stderr=open(log, "w"), text=True, start_new_session=True)
        self.polls = 0
        self.max_gap = 0.0
        self.last_poll = time.time()
        threading.Thread(target=self._read, daemon=True).start()
        deadline = time.time() + 30
        while self.polls == 0 and time.time() < deadline:
            time.sleep(0.1)

    def _read(self):
        for line in self.proc.stdout:
            if line.startswith("poll "):
                now = time.time()
                self.polls += 1
                self.max_gap = max(self.max_gap, now - self.last_poll)
                self.last_poll = now

    def take_max_gap(self):
        """The longest time between two polls since the last call: how stale
        the app's list could get."""
        gap, self.max_gap = self.max_gap, 0.0
        return round(gap, 2)

    def stop(self):
        self.proc.send_signal(signal.SIGTERM)
        try:
            self.proc.wait(10)
        except subprocess.TimeoutExpired:
            self.proc.kill()


def list_sessions(cli, fx):
    env = {"HOME": fx.home, "PATH": f"{fx.bin}:/usr/bin:/bin", "LANG": "C.UTF-8"}
    t = time.time()
    r = subprocess.run([cli, "list", "--compact"], env=env, capture_output=True, text=True, timeout=60)
    took = time.time() - t
    if r.returncode != 0:
        return None, took, (r.stderr or "")[-300:]
    data = json.loads(r.stdout)
    return {s.get("id") or s.get("sessionId"): s for s in data["sessions"]}, took, None


def poll_sessions(host):
    """The session list of the host's last poll: what the app would show."""
    try:
        with open(host.state) as f:
            state = json.load(f)
    except (OSError, ValueError):
        return None, None
    return {s["id"]: s for s in state["sessions"]}, state["startedMs"] / 1000


def compare(found, fx, settle):
    """Mistakes in one `c9watch list` against the fixture."""
    expected = fx.expected(settle)
    fresh = fx.fresh_ids(settle)
    missing = [sid for sid in expected if sid not in found]
    extra = [sid for sid in found if sid not in expected and sid not in fresh]
    wrong = []
    for sid, want in expected.items():
        if want and sid in found and found[sid].get("status") != want:
            wrong.append((sid, want, found[sid].get("status")))
    return {"expected": len(expected), "missing": missing, "extra": extra, "wrong": wrong}


def converge(cli, fx, host, limit):
    """Seconds until both `c9watch list` and the host's last poll (what the
    app shows) are right after a disruption, or None."""
    t0 = time.time()
    converge.last = None
    while time.time() - t0 < limit:
        found, _, _ = list_sessions(cli, fx)
        polled, poll_at = poll_sessions(host)
        if found is not None and polled is not None and poll_at > t0:
            ok = True
            for which, got in (("list", found), ("poll", polled)):
                c = compare(got, fx, 0)
                if c["missing"] or c["extra"] or c["wrong"]:
                    ok = False
                    converge.last = {"in": which, "missing": c["missing"][:3], "extra": [
                        (sid, got[sid].get("provider"), got[sid].get("status")) for sid in c["extra"][:3]],
                        "wrong": c["wrong"][:3], "after": round(time.time() - t0, 2)}
            if ok:
                return round(time.time() - t0, 2)
        time.sleep(0.25)
    return None


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--host", required=True, help="soak_host binary")
    ap.add_argument("--cli", required=True, help="c9watch CLI binary")
    ap.add_argument("--work", required=True, help="empty folder for the fake home and results")
    ap.add_argument("--minutes", type=float, default=60)
    ap.add_argument("--poll-ms", type=int, default=250,
                    help="host poll interval; the app polls every 3500 ms, so 250 runs 14x the polls")
    ap.add_argument("--import-s", type=int, default=600, help="local index pass interval")
    ap.add_argument("--review-s", type=int, default=60,
                    help="review queue interval (the app: 300 s, 60 s with the tab open)")
    ap.add_argument("--review-window-s", type=int, default=1800,
                    help="review queue window (the app: 24 h); short, so sessions leave it during the run")
    ap.add_argument("--max-live", type=int, default=24)
    ap.add_argument("--sample-s", type=float, default=15)
    ap.add_argument("--disrupt-s", type=float, default=600,
                    help="time between two disruptions (suspend, folder moved, upgrade, ...)")
    ap.add_argument("--settle-s", type=float, default=6,
                    help="a change younger than this is not checked yet")
    ap.add_argument("--disruptions", default="suspend,projects_moved,upgrade,mass_exit,transcript_deleted,suspend_long",
                    help="comma-separated, run in turn")
    ap.add_argument("--suspend-s", type=float, default=45, help="length of `suspend`")
    ap.add_argument("--suspend-long-s", type=float, default=300, help="length of `suspend_long`")
    ap.add_argument("--check", action="store_true",
                    help="exit 1 when a limit in README.md is broken (for CI)")
    ap.add_argument("--max-rss-growth-pct", type=float, default=None,
                    help="with --check: also fail when memory grew more than this after warm-up")
    ap.add_argument("--no-fresh-compare", action="store_true",
                    help="skip the last step: a fresh host on the same home, to tell a leak from more data")
    ap.add_argument("--seed", type=int, default=20261221)
    args = ap.parse_args()

    rnd = random.Random(args.seed)
    os.makedirs(args.work, exist_ok=True)
    fx = Fixture(args.work, rnd, projects=12)
    out = open(os.path.join(args.work, "samples.jsonl"), "w")
    host = Host(args.host, fx, args.poll_ms, args.import_s, os.path.join(args.work, "host.log"),
                args.review_s, args.review_window_s)
    if host.polls == 0:
        sys.exit("soak_host did not poll; see host.log")

    def record(kind, **fields):
        fields.update(kind=kind, t=round(time.time() - t0, 1), polls=host.polls)
        out.write(json.dumps(fields) + "\n")
        out.flush()

    t0 = time.time()
    end = t0 + args.minutes * 60
    next_sample = t0
    next_disrupt = t0 + args.disrupt_s
    disruptions = [d for d in args.disruptions.split(",") if d]
    di = 0
    started = ended = 0
    try:
        while time.time() < end:
            if host.proc.poll() is not None:
                record("host_exited", code=host.proc.returncode)
                break
            # Churn: about one change a second, like a busy day with agents.
            r = rnd.random()
            if len(fx.claude) < args.max_live and r < 0.10:
                fx.start_claude(); started += 1
            elif fx.claude and r < 0.17:
                fx.end_claude(rnd.choice(list(fx.claude)), hard=rnd.random() < 0.15); ended += 1
            elif len(fx.codex) < 4 and r < 0.19:
                fx.start_codex(); started += 1
            elif fx.codex and r < 0.21:
                fx.end_codex(rnd.choice(list(fx.codex))); ended += 1
            elif fx.codex and r < 0.30:
                fx.codex_turn(fx.codex[rnd.choice(list(fx.codex))])
            elif fx.claude:
                s = fx.claude[rnd.choice(list(fx.claude))]
                fx.set_status(s, rnd.choice(["busy", "busy", "idle", "waiting"]))
            # Dead registry files are left behind by hard kills; Claude Code
            # sweeps them on its next start, so do the same now and then.
            if rnd.random() < 0.01:
                live = {f"{s['pid']}.json" for s in fx.claude.values()}
                d = os.path.join(fx.home, ".claude", "sessions")
                for name in os.listdir(d):
                    if name.endswith(".json") and name not in live:
                        os.remove(os.path.join(d, name))

            now = time.time()
            if now >= next_sample:
                next_sample = now + args.sample_s
                found, took, err = list_sessions(args.cli, fx)
                stats = proc_stats(host.proc.pid)
                stats["pollGapMaxSeconds"] = host.take_max_gap()
                stats.update(kept_files(fx.home))
                if found is None:
                    record("sample", error=err, listSeconds=round(took, 3), **stats)
                else:
                    c = compare(found, fx, args.settle_s)
                    polled, poll_at = poll_sessions(host)
                    # The poll's list is as old as the poll: changes after it
                    # started are not checked against it.
                    pc = (compare(polled, fx, args.settle_s + max(0, time.time() - poll_at))
                          if polled is not None else None)
                    stats["pollAgeSeconds"] = round(time.time() - poll_at, 2) if poll_at else None
                    stats["pollMistakes"] = (len(pc["missing"]) + len(pc["extra"]) + len(pc["wrong"])) if pc else None
                    stats["pollMissing"] = pc["missing"][:3] if pc else None
                    stats["pollExtra"] = pc["extra"][:3] if pc else None
                    stats["pollWrong"] = pc["wrong"][:3] if pc else None
                    record("sample", listSeconds=round(took, 3), live=len(found),
                           expected=c["expected"], missing=len(c["missing"]), extra=len(c["extra"]),
                           wrong=len(c["wrong"]), wrongDetail=c["wrong"][:3],
                           missingIds=c["missing"][:3], extraIds=c["extra"][:3], **stats)

            if now >= next_disrupt:
                kind = disruptions[di % len(disruptions)]
                di += 1
                detail = {}
                if kind in ("suspend", "suspend_long"):
                    # Like a laptop sleep or App Nap: c9watch stops while the
                    # agents keep going (they ran before the lid closed and
                    # write the moment it opens).
                    secs = args.suspend_s if kind == "suspend" else args.suspend_long_s
                    os.kill(host.proc.pid, signal.SIGSTOP)
                    stop_until = time.time() + secs
                    while time.time() < stop_until:
                        r = rnd.random()
                        if fx.claude and r < 0.3:
                            fx.end_claude(rnd.choice(list(fx.claude)), hard=rnd.random() < 0.3)
                        elif len(fx.claude) < args.max_live and r < 0.6:
                            fx.start_claude()
                        elif fx.claude:
                            fx.set_status(fx.claude[rnd.choice(list(fx.claude))],
                                          rnd.choice(["busy", "idle", "waiting"]))
                        time.sleep(1)
                    before = host.polls
                    resumed = time.time()
                    os.kill(host.proc.pid, signal.SIGCONT)
                    while host.polls <= before + 1 and time.time() - resumed < 60:
                        time.sleep(0.05)
                    detail["firstPollSeconds"] = round(time.time() - resumed, 2)
                    host.take_max_gap()  # the suspend itself is not a slow poll
                    detail["suspendedSeconds"] = secs
                elif kind == "projects_moved":
                    p = os.path.join(fx.home, ".claude", "projects")
                    os.rename(p, p + ".moved")
                    time.sleep(20)
                    os.rename(p + ".moved", p)
                elif kind == "upgrade":
                    fx.upgrade()
                    detail["version"] = ".".join(map(str, fx.version))
                elif kind == "mass_exit":
                    detail["ended"] = len(fx.claude) + len(fx.codex)
                    fx.stop_all()
                elif kind == "transcript_deleted":
                    # A live session's transcript folder is removed, then
                    # the session writes again (Claude Code recreates it).
                    if not fx.claude:
                        fx.start_claude()
                        time.sleep(args.settle_s)
                    if fx.claude:
                        s = fx.claude[rnd.choice(list(fx.claude))]
                        shutil.rmtree(os.path.dirname(s["path"]), ignore_errors=True)
                        time.sleep(5)
                        for other in fx.claude.values():
                            if os.path.dirname(other["path"]) == os.path.dirname(s["path"]):
                                fx.set_status(other, "busy")
                took = converge(args.cli, fx, host, 60)
                if took is None or took > 1:
                    detail["lastWrong"] = converge.last
                record("disruption", what=kind, convergeSeconds=took, **detail)
                next_disrupt = time.time() + args.disrupt_s

            time.sleep(1)
        # Leak or data? The fake home now holds every session the run made,
        # and a long-lived host is expected to use more memory for them. A
        # host started fresh on the same home, with the same agents live,
        # shows how much: what the long-lived one holds beyond it is kept
        # across polls, a leak.
        if host.proc.poll() is None and not args.no_fresh_compare:
            end_rss = proc_stats(host.proc.pid)["VmRSS"]
            host.stop()
            fresh = Host(args.host, fx, args.poll_ms, args.import_s, os.path.join(args.work, "host-fresh.log"),
                         args.review_s, args.review_window_s)
            settle_until = time.time() + max(100, 2 * args.review_s + 10)
            while time.time() < settle_until and fresh.proc.poll() is None:
                time.sleep(1)
            fresh_rss = proc_stats(fresh.proc.pid)["VmRSS"] if fresh.proc.poll() is None else None
            record("fresh_compare", endRss=end_rss, freshRss=fresh_rss, freshPolls=fresh.polls)
            host = fresh
    finally:
        record("end", started=started, ended=ended)
        host.stop()
        fx.stop_all()
        out.close()
    summary = summarize(os.path.join(args.work, "samples.jsonl"), args.poll_ms,
                        [d for d in args.disruptions.split(",") if d])
    with open(os.path.join(args.work, "summary.json"), "w") as f:
        json.dump(summary, f, indent=1)
    print(json.dumps(summary, indent=1))
    if args.check:
        problems = check(summary, args.max_rss_growth_pct)
        for p in problems:
            print("FAIL:", p)
        sys.exit(1 if problems else 0)


def check(summary, max_rss_growth_pct):
    """The limits a run must stay within (README.md, "Pass/fail")."""
    if "error" in summary:
        return [summary["error"]]
    problems = []
    if summary["listErrors"]:
        problems.append(f"`c9watch list` failed {summary['listErrors']} times")
    if summary["listChecks"] == 0:
        problems.append("no session list was checked")
    if summary["pollUnread"]:
        problems.append(f"the poll's list could not be read {summary['pollUnread']} times")
    missing = [d for d in summary["disruptionsAsked"] if d not in {x["what"] for x in summary["disruptions"]}]
    if missing:
        problems.append(f"disruptions that never ran: {', '.join(missing)} (run longer)")
    if summary["hostExited"]:
        problems.append("soak_host exited")
    if summary["listChecksWithMistakes"] or summary["pollChecksWithMistakes"]:
        problems.append(f"wrong session lists: {summary['listChecksWithMistakes']} via `c9watch list`, "
                        f"{summary['pollChecksWithMistakes']} in the poll loop")
    for d in summary["disruptions"]:
        # 15 s: Codex keeps a session whose rollout was written in the last
        # 10 s even when no process holds it (agent_liveness PROCESS_GRACE_MS).
        if d.get("convergeSeconds") is None or d["convergeSeconds"] > 15:
            problems.append(f"after {d['what']}: not right within 15 s ({d.get('convergeSeconds')})")
        if d.get("firstPollSeconds") is not None and d["firstPollSeconds"] > 5:
            problems.append(f"after {d['what']}: first poll took {d['firstPollSeconds']} s")
    if not summary["disruptions"]:
        problems.append("no disruption ran (run longer than --disrupt-s)")
    for k in ("fdsNotProc", "threads"):
        if summary[k]["end"] > summary[k]["afterWarmup"] + 2:
            problems.append(f"{k} grew: {summary[k]['afterWarmup']} -> {summary[k]['end']}")
    # A poll loop that stopped publishing leaves an old list behind; the gap
    # check only sees polls that finished, so check the list's age too.
    if (summary["pollAgeMaxSeconds"] or 0) > 10:
        problems.append(f"the poll's list was {summary['pollAgeMaxSeconds']} s old when read")
    if summary["pollGapMaxSeconds"] > 10:
        problems.append(f"a poll waited {summary['pollGapMaxSeconds']} s for the one before it")
    if summary["zombiesKept"]:
        problems.append("zombie children left behind")
    if max_rss_growth_pct is not None and summary["rssKiB"]["growthPct"] > max_rss_growth_pct:
        problems.append(f"memory grew {summary['rssKiB']['growthPct']}% (limit {max_rss_growth_pct}%)")
    return problems


def summarize(path, poll_ms, disruptions_asked=()):
    rows = [json.loads(l) for l in open(path)]
    samples = [r for r in rows if r["kind"] == "sample" and "VmRSS" in r]
    if len(samples) < 8:
        return {"error": "too few samples"}
    n = len(samples)
    # Warm-up: the first tenth (caches fill, the first index pass runs).
    warm = samples[n // 10: n // 10 + max(3, n // 10)]
    last = samples[-max(3, n // 10):]
    med = lambda xs, k: statistics.median(x[k] for x in xs)
    checked = [s for s in samples if "expected" in s]
    mistakes = sum(1 for s in checked if s["missing"] or s["extra"] or s["wrong"])
    poll_mistakes = sum(1 for s in checked if s.get("pollMistakes"))
    polls = max(r["polls"] for r in rows if r["kind"] != "fresh_compare")
    dis = [r for r in rows if r["kind"] == "disruption"]
    fresh = next((r for r in rows if r["kind"] == "fresh_compare"), None)
    return {
        "minutes": round(rows[-1]["t"] / 60, 1),
        "polls": polls,
        "appDaysOfPolls": round(polls * 3.5 / 86400, 2),
        "rssKiB": {"afterWarmup": med(warm, "VmRSS"), "end": med(last, "VmRSS"),
                   "growthPct": round(100 * (med(last, "VmRSS") / med(warm, "VmRSS") - 1), 1),
                   "peak": max(s["VmHWM"] for s in samples)},
        "freshHostRssKiB": fresh and fresh["freshRss"],
        "longLivedOverFreshPct": (round(100 * (fresh["endRss"] / fresh["freshRss"] - 1), 1)
                                  if fresh and fresh["freshRss"] else None),
        "fds": {"afterWarmup": med(warm, "fds"), "end": med(last, "fds"), "max": max(s["fds"] for s in samples)},
        "fdsNotProc": {"afterWarmup": med(warm, "fdsNotProc"), "end": med(last, "fdsNotProc"),
                       "max": max(s["fdsNotProc"] for s in samples)},
        "threads": {"afterWarmup": med(warm, "Threads"), "end": med(last, "Threads"),
                    "max": max(s["Threads"] for s in samples)},
        "pollGapMaxSeconds": max(s.get("pollGapMaxSeconds", 0) for s in samples[1:]),
        "childrenMax": max(s["children"] for s in samples),
        "zombiesMax": max(s["zombies"] for s in samples),
        # A child that just exited is a zombie until it is reaped: only one
        # seen in two samples in a row was left behind.
        "zombiesKept": sum(1 for a, b in zip(samples, samples[1:]) if a["zombies"] and b["zombies"]),
        "cpuPctOfCore": round(100 * (samples[-1]["cpu_s"] - samples[0]["cpu_s"]) /
                              max(1, samples[-1]["t"] - samples[0]["t"]), 1),
        "keptBytes": {"dataDirAfterWarmup": warm[-1]["dataDirBytes"], "dataDirEnd": samples[-1]["dataDirBytes"],
                      "dataFilesEnd": samples[-1].get("dataFiles"),
                      "codexCacheAfterWarmup": warm[-1]["codexCacheBytes"],
                      "codexCacheEnd": samples[-1]["codexCacheBytes"]},
        "listChecks": len(checked),
        "listErrors": sum(1 for r in rows if r["kind"] == "sample" and "error" in r),
        "pollUnread": sum(1 for s in checked if s.get("pollMistakes") is None),
        "pollAgeMaxSeconds": max((s.get("pollAgeSeconds") or 0 for s in checked), default=None),
        "disruptionsAsked": list(disruptions_asked),
        "listChecksWithMistakes": mistakes,
        "pollChecksWithMistakes": poll_mistakes,
        "listSecondsMedian": round(med(checked, "listSeconds"), 3) if checked else None,
        "disruptions": [{k: d[k] for k in ("what", "convergeSeconds", "firstPollSeconds") if k in d}
                        for d in dis],
        "hostExited": any(r["kind"] == "host_exited" for r in rows),
    }


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--summarize":
        print(json.dumps(summarize(sys.argv[2], 0), indent=1))
    else:
        main()
