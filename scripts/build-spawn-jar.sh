#!/usr/bin/env bash
# Builds tools/spawn-debugger/SoarJavaDebugger.jar, the stand-in for the Soar
# Java Debugger's jar that lets Agent::SpawnDebugger start the Soar Debugger.
# Needs a JDK (javac and jar). Built for Java 8, so any Java runs it.
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
dir="$here/tools/spawn-debugger"
build="$(mktemp -d)"
trap 'rm -rf "$build"' EXIT
javac --release 8 -Xlint:-options -d "$build/classes" "$dir/src/SoarJavaDebugger.java"
printf 'Main-Class: SoarJavaDebugger\n' > "$build/manifest.txt"
# Fixed timestamps keep the jar the same from build to build (--date needs
# JDK 17 or later; older ones still build it).
find "$build/classes" -exec touch -t 202601010000 {} +
date_opt=()
if jar --help 2>&1 | grep -q -- '--date'; then
  date_opt=(--date=2026-01-01T00:00:00Z)
fi
(cd "$build/classes" && jar --create --file "$dir/SoarJavaDebugger.jar" --manifest "$build/manifest.txt" "${date_opt[@]}" .)
echo "built $dir/SoarJavaDebugger.jar"
