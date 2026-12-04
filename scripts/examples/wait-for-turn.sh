#!/bin/sh
# Wait until a coding-agent session finishes its turn, then say what it did.
#
# Usage: wait-for-turn.sh <session> [timeout-seconds]
#   <session>  a session key from `c9watch list` (for example codex:019a...),
#              a session ID, or a unique prefix of either.
#
# Uses only what docs/cli-contract.md promises: the `wait` event line
# (schema 1), its exit codes, and the `activity` summary (schema 1).
# Needs c9watch and jq.

session="${1:?usage: wait-for-turn.sh <session> [timeout-seconds]}"
timeout="${2:-1800}"

event=$(c9watch wait "$session" --until done --timeout "$timeout")
code=$?
case $code in
  0) ;;
  2) echo "no single live session matches '$session'" >&2; exit 2 ;;
  124) echo "'$session' is still working after ${timeout}s" >&2; exit 124 ;;
  *) echo "c9watch wait failed (exit $code)" >&2; exit "$code" ;;
esac

schema=$(printf '%s\n' "$event" | jq -r '.schema')
if [ "$schema" != 1 ]; then
  echo "unknown event schema '$schema'; this script reads schema 1" >&2
  exit 1
fi

# `done` is met by a status change away from Working, by `stopped`, or at once
# (a `started` event) when the session was not working.
key=$(printf '%s\n' "$event" | jq -r '.sessionKey')
what=$(printf '%s\n' "$event" | jq -r '
  if .event == "stopped" then "ended"
  else "is \(.status)" end')
echo "$key $what"

# What it changed and ran. Only Claude Code and Codex have an activity record.
case "$key" in
  claudeCode:* | codex:*)
    summary=$(c9watch activity "$key" --compact 2>/dev/null) || summary=""
    if [ -n "$summary" ] && [ "$(printf '%s\n' "$summary" | jq -r '.schema')" = 1 ]; then
      printf '%s\n' "$summary" | jq -r '.summary |
        "\(.filesChanged | length) files changed, \(.commands) commands, \(.turns) turns"'
    else
      echo "no activity record for $key"
    fi
    ;;
esac
