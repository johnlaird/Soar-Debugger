#!/usr/bin/env bash
# Builds docs/manual/user-manual.md into a PDF.
# Needs pandoc and a Chromium or Chrome program (set CHROME to its path if it
# is not on PATH as chromium, chromium-browser or google-chrome).
# Usage: scripts/manual-pdf.sh [output.pdf]   (default: user-manual.pdf)
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(realpath -m "${1:-user-manual.pdf}")"
chrome="${CHROME:-$(command -v chromium || command -v chromium-browser || command -v google-chrome || true)}"
[ -n "$chrome" ] || { echo "no Chromium or Chrome found; set CHROME" >&2; exit 1; }
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
pandoc -f gfm -t html5 -s --metadata title="Soar Debugger User Manual" \
  --css "$root/docs/manual/pdf/manual.css" --embed-resources \
  "$root/docs/manual/user-manual.md" -o "$tmp/manual.html"
# The manual has its own title; drop pandoc's.
python3 - "$tmp/manual.html" <<'PY'
import re, sys
p = sys.argv[1]
s = open(p, encoding="utf-8").read()
s = re.sub(r'<header id="title-block-header">.*?</header>', '', s, flags=re.S)
open(p, "w", encoding="utf-8").write(s)
PY
"$chrome" --headless --no-sandbox --disable-gpu --no-pdf-header-footer \
  --print-to-pdf="$out" "file://$tmp/manual.html" 2>/dev/null
echo "wrote $out"
