# Synthetic Pi records (not from a real session)

**Synthetic-from-source.** `bash-execution-and-entries.jsonl` was written by
hand. No Pi session recorded it. The record shapes were taken from the Pi 1.3.0
package:

- `recordBashResult` in `agent-session.js` writes a `message` entry with the
  role `bashExecution` for a `!command`, often as the last record of a turn.
- Extension messages use the role `custom`.
- The session manager also writes the entry types `compaction`,
  `branch_summary`, `custom_message`, `label`, `session_info`, `usage` and
  `context_edit`.

The roadmap M2 test
`session::health_replay::pi_bash_execution_and_entry_types_are_known` appends
these lines to a copy of the Pi corpus record. Real records live under
`tests/corpus/`; these are kept out of it on purpose.
