#!/bin/bash
# Lifecycle check: SIGTERM leaves no hermes server; SIGKILL leftover is reaped on next start.
cd "$(dirname "$0")"
PF="$HOME/Library/Application Support/PatchParliament/hermes-serve.pid"
servers() { pgrep -f 'hermes.*serve.*--isolated' | tr '\n' ' '; }
./target/debug/pp-app >/dev/null 2>&1 & APP=$!
sleep 15
echo "running: app=$APP servers=[$(servers)] pidfile=$(head -1 "$PF" 2>/dev/null)"
kill -TERM $APP; sleep 3
echo "after SIGTERM: servers=[$(servers)] pidfile_exists=$([ -f "$PF" ] && echo yes || echo no)"
./target/debug/pp-app >/dev/null 2>&1 & APP=$!
sleep 15; kill -9 $APP; sleep 1
echo "after SIGKILL: servers=[$(servers)]"
./target/debug/pp-app --smoke | tail -1; sleep 2
echo "after next start: servers=[$(servers)]"
