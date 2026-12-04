# Captured Codex hook events (2026-12-04)

Real hook payloads from Codex CLI 0.174.0 on macOS, recorded as `docs/hook-capture-guide.md` describes and then sanitized. Read `capture-notes.json` first: it has the launch flags, the sanitization rules, a timeline with arrival offsets for every file, and what the capture showed (several points differ from what the synthetic set assumes).

`manifest.json` (added after the capture) makes these replay cases: `"origin": "captured"`, `harnessVersion` 0.174.0, and the expected status after each line, taken from the timelines in `capture-notes.json`. Lines whose status is not asserted are listed in `notAsserted` with the reason. The `status` field in `capture-notes.json` predates the manifest; the notes and the `.jsonl` files are the records and are not edited.
