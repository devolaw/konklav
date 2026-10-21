#!/bin/bash
# Helper for the manual "card triggers a continuation" test. Writes ONE unassigned card to your Kanban board
# (nothing will execute it) and later completes + archives it.
#
#   1. In the app: pick the throwaway room, set Board = default, click Arm.
#   2. Click the "Link line" in the observer panel (it selects all), press Cmd+C.
#   3. ./scripts-test-card.sh create            # reads the link line from your clipboard, prints the card id
#   4. ./scripts-test-card.sh done <card-id>    # completes the card -> the app should react
#   5. ./scripts-test-card.sh archive <card-id> # clean up afterwards
set -euo pipefail
BOARD="${PP_BOARD:-default}"
case "${1:-}" in
  create)
    LINE="$(pbpaste | tr -d '\r' | grep -m1 '^Patch-Parliament-Link: {' || true)"
    if [ -z "$LINE" ]; then
      echo "Clipboard does not contain a 'Patch-Parliament-Link: {...}' line. Arm the room with a board first, click the Link line, Cmd+C." >&2
      exit 1
    fi
    echo "using: $LINE" >&2
    printf 'Manual Patch Parliament test card (unassigned; safe to archive).\n\n%s\n' "$LINE" |
      hermes kanban --board "$BOARD" create "PP manual test card (safe to archive)" --body-file - --json |
      python3 -c "import sys,json; d=json.load(sys.stdin); print(d.get('id') or d)"
    ;;
  done)
    [ -n "${2:-}" ] || { echo "usage: $0 done <card-id>" >&2; exit 2; }
    hermes kanban --board "$BOARD" complete "$2" --result "Manual test: the check passed (synthetic result)."
    ;;
  archive)
    [ -n "${2:-}" ] || { echo "usage: $0 archive <card-id>" >&2; exit 2; }
    hermes kanban --board "$BOARD" archive "$2"
    ;;
  *)
    sed -n '2,12p' "$0"; exit 2 ;;
esac
