#!/usr/bin/env bash
# Traceability check for docs/display-ui.md
#
# For every requirement ID (FR-x / NFR-x) in the requirements table it checks:
#   - at least one "Implements: <ID>" tag in the code (firmware/src/, ui/src/)
#   - at least one "Verifies: <ID>" unit test (ui/src/) or manual/inspection row (M../I..)
# The ui crate lives at the repo root, next to firmware/.
# and that no tag points to an ID that isn't in the requirements table.
#
# Usage (from the firmware folder):  ./scripts/check-traceability.sh
# Exit code 0 = all good, 1 = something is missing.

set -u
cd "$(dirname "$0")/.." || exit 1

DOC="docs/display-ui.md"
CODE_DIRS="src ../ui/src"
TEST_DIRS="../ui/src"

# Count lines matching a regex (0 if none). `|| true` because grep exits 1 on no match.
count() { grep -rhE "$1" "${@:2}" 2>/dev/null | wc -l | tr -d ' ' || true; }

# Requirement IDs = first column of the requirements table: lines like "| FR-1 | ..."
reqs=$(grep -oE '^\| (FR|NFR)-[0-9]+ \|' "$DOC" | grep -oE '(FR|NFR)-[0-9]+' | sort -u -V)
if [ -z "$reqs" ]; then
    echo "No requirements found in $DOC"
    exit 1
fi

fail=0
printf "%-6s  %5s  %5s  %6s  %s\n" "REQ" "IMPL" "UNIT" "MANUAL" "STATUS"
for r in $reqs; do
    # "$r" not preceded by a letter (FR-1 vs NFR-1) and not followed by a digit (FR-1 vs FR-10)
    id="(^|[^A-Z])${r}([^0-9]|$)"
    impl=$(count "Implements:.*${id}" $CODE_DIRS)
    unit=$(count "Verifies:.*${id}" $TEST_DIRS)
    manual=$(grep -E "^\| [MI][0-9]+ \|" "$DOC" | grep -cE "${id}" || true)

    status=""
    if [ "$impl" -eq 0 ]; then status="MISSING IMPLEMENTATION "; fail=1; fi
    if [ $((unit + manual)) -eq 0 ]; then status="${status}MISSING TEST"; fail=1; fi
    status="${status:-ok}"
    printf "%-6s  %5s  %5s  %6s  %s\n" "$r" "$impl" "$unit" "$manual" "$status"
done

# Tags that reference an ID which doesn't exist in the requirements table
used=$(grep -rhoE "(Implements|Verifies):.*" $CODE_DIRS | grep -oE '(FR|NFR)-[0-9]+' | sort -u)
for u in $used; do
    if ! echo "$reqs" | grep -qx "$u"; then
        echo "UNKNOWN ID in code tags: $u (not in the requirements table of $DOC)"
        fail=1
    fi
done

echo
if [ "$fail" -eq 0 ]; then
    echo "Traceability OK: every requirement is implemented and verified."
else
    echo "Traceability FAILED: see the rows above."
fi
exit "$fail"
