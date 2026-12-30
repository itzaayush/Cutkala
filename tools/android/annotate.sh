#!/usr/bin/env bash
# The errors in a build's log as annotations, which can be read without signing in to GitHub.
set -uo pipefail
log=${1:?log}
found=$(grep -nE '^(error|e: |FAILURE|\* What went wrong)|error:|undefined symbol|ld.lld' "$log" | head -8 | cut -d: -f1)
for line in $found; do
  text=$(sed -n "${line},$((line + 8))p" "$log" | cut -c1-300 | sed 's/%/%25/g' | awk '{ printf "%s%%0A", $0 }')
  echo "::error::$text"
done
text=$(tail -15 "$log" | cut -c1-300 | sed 's/%/%25/g' | awk '{ printf "%s%%0A", $0 }')
echo "::error title=End of the log::$text"