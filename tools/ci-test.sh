#!/usr/bin/env bash
# Runs `cargo test` with the given arguments. In GitHub Actions each failure is also put on the
# run's page, where it can be read without signing in (the full log needs an account).
set -uo pipefail
log="$(mktemp)"
cargo test --profile perf --locked --no-fail-fast "$@" 2>&1 | tee "$log"
status=${PIPESTATUS[0]}
if [[ $status -ne 0 && -n "${GITHUB_ACTIONS:-}" ]]; then
  python3 - "$log" <<'PY'
import re, sys

log = open(sys.argv[1], encoding="utf-8", errors="replace").read()
found = re.findall(r"^---- (.+?) stdout ----\n(.*?)(?=^---- .+? stdout ----$|^failures:$|\Z)", log, re.S | re.M)
found += [("compile error", m) for m in re.findall(r"^error(?:\[E\d+\])?: .*?(?=\n\n|\Z)", log, re.S | re.M)]
print(f"{len(found)} failures")
# GitHub shows ten per step: several short ones go together
pages, page = [], ""
for name, text in found:
    entry = f"{name}\n{text.strip()[:1200]}\n\n"
    if page and len(page) + len(entry) > 3500:
        pages.append(page)
        page = ""
    page += entry
for page in (pages + [page])[:9]:
    print("::error title=Failed tests::" + page.replace("%", "%25").replace("\r", "").replace("\n", "%0A"))
PY
fi
exit "$status"
