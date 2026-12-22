#!/bin/sh
# Records the running c9watch app's memory, CPU, open files and threads on
# a Mac, every few minutes, for as long as you leave it running (days).
# Reads `ps`, `lsof` and `pmset` only: it changes nothing and sends nothing.
#
#   sh scripts/soak/mac-watch.sh ~/c9watch-soak.csv      # stop with Ctrl-C
#   python3 scripts/soak/mac-summary.py ~/c9watch-soak.csv
#
# Columns: time, app pid, app RSS (KiB), app CPU %, open files, threads,
# RSS of each WebKit content process (the window; KiB, summed), and
# whether the Mac slept since the last line.
out=${1:-c9watch-soak.csv}
every=${C9WATCH_WATCH_EVERY:-300}
[ -f "$out" ] || echo "time,pid,rss_kib,cpu_pct,open_files,threads,webkit_rss_kib,slept" > "$out"
last=$(date +%s)
while :; do
  pid=$(pgrep -x c9watch | head -1)
  now=$(date +%s)
  # A gap much longer than the interval means the Mac was asleep.
  slept=0
  [ $((now - last)) -gt $((every * 2)) ] && slept=1
  last=$now
  if [ -n "$pid" ]; then
    set -- $(ps -o rss=,%cpu= -p "$pid")
    rss=$1 cpu=$2
    files=$(lsof -n -p "$pid" 2>/dev/null | tail -n +2 | wc -l | tr -d ' ')
    threads=$(ps -M -p "$pid" 2>/dev/null | tail -n +2 | wc -l | tr -d ' ')
    # WebKit runs the window in separate processes started by launchd.
    # Safari's tabs use the same process name: quit Safari while this runs,
    # or read this column as an upper bound.
    webkit=$(ps -axo rss=,command= | awk '/com.apple.WebKit.WebContent/ && !/awk/ {s+=$1} END {print s+0}')
    echo "$(date -u +%Y-%m-%dT%H:%M:%SZ),$pid,$rss,$cpu,$files,$threads,$webkit,$slept" >> "$out"
  else
    echo "$(date -u +%Y-%m-%dT%H:%M:%SZ),,,,,,,$slept" >> "$out"
  fi
  sleep "$every"
done
