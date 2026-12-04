# Captured Codex hook events (2026-12-04)

Real hook payloads from Codex CLI 0.174.0 on macOS, recorded as `docs/hook-capture-guide.md` describes and then sanitized. Read `capture-notes.json` first: it has the launch flags, the sanitization rules, a timeline with arrival offsets for every file, and what the capture showed (several points differ from what the synthetic set assumes).

There is no `manifest.json` yet, so the replay test does not read this folder. Add one with `"origin": "captured"` and `expectedStatus` per line to make these replay cases.
