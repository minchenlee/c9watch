#!/usr/bin/env python3
"""Summary of a `mac-watch.sh` CSV: growth after the first hour, against
the R3 limits (memory < 10% over 24 h, no growth in open files).

    python3 scripts/soak/mac-summary.py ~/c9watch-soak.csv
"""
import csv
import statistics
import sys
from datetime import datetime


def main(path):
    rows = [r for r in csv.DictReader(open(path)) if r["pid"]]
    if len(rows) < 6:
        sys.exit("not enough lines yet")
    t = lambda r: datetime.strptime(r["time"], "%Y-%m-%dT%H:%M:%SZ")
    start = t(rows[0])
    hours = lambda r: (t(r) - start).total_seconds() / 3600
    pids = {r["pid"] for r in rows}
    # Warm-up: the first hour. End: the last hour.
    warm = [r for r in rows if 0.5 <= hours(r) <= 1.5] or rows[: len(rows) // 10 + 3]
    end = [r for r in rows if hours(r) >= hours(rows[-1]) - 1] or rows[-3:]
    med = lambda rs, k: statistics.median(float(r[k]) for r in rs)
    print(f"{len(rows)} lines over {hours(rows[-1]):.1f} h, "
          f"{sum(r['slept'] == '1' for r in rows)} sleeps, app restarted: {len(pids) > 1}")
    for key, label in (("rss_kib", "app memory (KiB)"), ("webkit_rss_kib", "window memory (KiB)"),
                       ("open_files", "open files"), ("threads", "threads"), ("cpu_pct", "CPU %")):
        a, b = med(warm, key), med(end, key)
        growth = 100 * (b / a - 1) if a else 0
        print(f"{label:22} first hour {a:10.0f}   last hour {b:10.0f}   {growth:+6.1f}%")
    rss = 100 * (med(end, "rss_kib") / med(warm, "rss_kib") - 1)
    files = med(end, "open_files") - med(warm, "open_files")
    print()
    print("memory < 10% growth:", "PASS" if rss < 10 else "FAIL", f"({rss:+.1f}%)")
    print("open files no growth:", "PASS" if files <= 2 else "FAIL", f"({files:+.0f})")


if __name__ == "__main__":
    main(sys.argv[1])
