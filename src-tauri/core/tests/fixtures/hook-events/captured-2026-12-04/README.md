# Captured Codex hook events (2026-12-04)

Real hook payloads from Codex CLI 0.174.0 on macOS, recorded as `docs/hook-capture-guide.md` describes and then sanitized. Read `capture-notes.json` first: it has the launch flags, the sanitization rules, a timeline with arrival offsets for every file, and what the capture showed (several points differ from what the synthetic set assumes).

There is no `manifest.json` yet, so the replay test does not read this folder. Add one with `"origin": "captured"` and `expectedStatus` per line to make these replay cases.

## Added later by c9watch (not part of the owner's capture)

The text above is the owner's, as committed with the capture; it predates `manifest.json`, as does the `status` field in `capture-notes.json`. The `.jsonl` files and `capture-notes.json` are the records and are not edited.

`manifest.json` was added afterwards and makes these files replay cases: `"origin": "captured"`, `harnessVersion` 0.174.0, and the expected status after each line, taken from the timelines in `capture-notes.json`. Lines not asserted are listed in `notAsserted`, and lines where c9watch is known to show something else in `knownMismatch`, each with the reason.
