#!/bin/bash
# Lifecycle checks in a THROWAWAY data dir (never the real one). Liveness is judged from the pid file, so a
# real app instance running on this machine cannot disturb the result.
#  1. SIGTERM leaves no hermes server; pidfile cleared
#  2. SIGKILL leftover is reaped by the next owner
#  3. Single instance: a second GUI launch exits at once, the first keeps running with its server
#  4. A second diagnostic process (--smoke) is read-only (Unverified) and does not kill the owner's server
#  5. After the owner exits, the next process becomes ProcessLock; --status reports truthfully
cd "$(dirname "$0")"
BIN=./target/debug/pp-app
export PP_DATA_DIR="$(mktemp -d)/pp"
PF="$PP_DATA_DIR/hermes-serve.pid"
alive() { [ -n "$1" ] && kill -0 "$1" 2>/dev/null; }
# the server gets SIGTERM and may need a moment under load: a leak is still a failure after 10 s
gone_within() { for _ in $(seq 1 20); do alive "$1" || return 0; sleep 0.5; done; return 1; }
srv() { head -1 "$PF" 2>/dev/null; }
fail=0; check() { if [ "$2" = "ok" ]; then echo "PASS $1"; else echo "FAIL $1"; fail=1; fi; }
ok() { [ $? = 0 ] && echo ok || echo no; }

$BIN >/dev/null 2>&1 & APP=$!
sleep 16; S=$(srv)
alive "$S" && [ -f "$PF" ]; check "owner running with server + pidfile" $(ok)
$BIN --status | grep -q "RUNNING (pid $APP)"; check "--status reports the running app" $(ok)
$BIN --status | grep -q "child of the running app"; check "--status reports the server as the app's child" $(ok)
kill -TERM $APP; gone_within "$S"; sleep 0.5
! alive "$S" && [ ! -f "$PF" ]; check "SIGTERM: no server, pidfile cleared" $(ok)
$BIN --status | grep -q "NOT running"; check "--status reports not running after exit" $(ok)

$BIN >/dev/null 2>&1 & APP=$!
sleep 16; S=$(srv); kill -9 $APP; sleep 1
alive "$S"; check "SIGKILL leaves a server behind (precondition)" $(ok)
$BIN --status | grep -q "STILL ALIVE while the app is not running"; check "--status flags the leftover server" $(ok)
$BIN --smoke | grep -q "ownership=ProcessLock"; check "next owner starts as ProcessLock" $(ok)
sleep 2
! alive "$S"; check "SIGKILL leftover reaped" $(ok)

$BIN >/dev/null 2>&1 & A=$!
sleep 16; AS=$(srv)
OUT=$($BIN 2>&1); RC=$?
[ $RC = 0 ] && echo "$OUT" | grep -q "already running"; check "second GUI launch exits at once with 'already running'" $(ok)
alive "$A"; check "first instance still running after the second launch" $(ok)
alive "$AS" && [ "$(srv)" = "$AS" ]; check "first instance's server untouched by the second launch" $(ok)
echo "$OUT" | grep -q "asked it to show its window"; check "second launch reached the first (raise-window request)" $(ok)
$BIN --smoke | grep -q "ownership=Unverified"; check "diagnostic process is Unverified while owner runs" $(ok)
alive "$AS"; check "diagnostic process did NOT kill the owner's server" $(ok)
kill -TERM $A; gone_within "$AS"
! alive "$AS"; check "no server left after owner exits" $(ok)
$BIN --smoke | grep -q "ownership=ProcessLock"; check "after owner exits, next process owns" $(ok)
rm -rf "$(dirname "$PP_DATA_DIR")"
exit $fail
