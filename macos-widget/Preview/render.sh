#!/bin/sh
# Typecheck the widget sources and render offscreen previews.
# Needs only the Command Line Tools (swiftc), not Xcode.
set -eu
root="$(cd "$(dirname "$0")/../.." && pwd)"
out="${1:?usage: render.sh <output-dir>}"
widget="$root/macos-widget/Widget"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# The full extension, WidgetKit wrapper included, must typecheck.
swiftc -typecheck -parse-as-library -target arm64-apple-macos14.0 \
  "$widget/Snapshot.swift" "$widget/Theme.swift" "$widget/WidgetContent.swift" \
  "$widget/C9WatchWidget.swift"

swiftc -O -parse-as-library -target arm64-apple-macos14.0 -o "$work/render" \
  "$widget/Snapshot.swift" "$widget/Theme.swift" "$widget/WidgetContent.swift" \
  "$root/macos-widget/Preview/render.swift"
"$work/render" "$root/static/fonts" "$root/macos-widget/Fixtures/widget.json" "$out"
