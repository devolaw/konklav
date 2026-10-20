#!/bin/bash
# Lifecycle checks in a THROWAWAY data dir (never the real one):
#  1. SIGTERM leaves no hermes server; pidfile cleared
#  2. SIGKILL leftover is reaped by the next owner
#  3. A second process while one runs: ownership=Unverified, does NOT kill the owner's server
#  4. After the owner exits, the next process becomes ProcessLock
cd "$(dirname "$0")"
export PP_DATA_DIR="$(mktemp -d)/pp"
PF="$PP_DATA_DIR/hermes-serve.pid"
servers() { pgrep -f 'hermes.*serve.*--isolated' | tr '\n' ' '; }
fail=0; check() { if [ "$2" = "ok" ]; then echo "PASS $1"; else echo "FAIL $1"; fail=1; fi; }

./target/debug/pp-app >/dev/null 2>&1 & APP=$!
sleep 16
[ -n "$(servers)" ] && [ -f "$PF" ]; check "owner running with server + pidfile" $([ $? = 0 ] && echo ok || echo no)
kill -TERM $APP; sleep 3
[ -z "$(servers)" ] && [ ! -f "$PF" ]; check "SIGTERM: no server, pidfile cleared" $([ $? = 0 ] && echo ok || echo no)

./target/debug/pp-app >/dev/null 2>&1 & APP=$!
sleep 16; kill -9 $APP; sleep 1
[ -n "$(servers)" ]; check "SIGKILL leaves a server behind (precondition)" $([ $? = 0 ] && echo ok || echo no)
./target/debug/pp-app --smoke | grep -q "ownership=ProcessLock"; check "next owner starts as ProcessLock" $([ $? = 0 ] && echo ok || echo no)
sleep 2
[ -z "$(servers)" ]; check "SIGKILL leftover reaped" $([ $? = 0 ] && echo ok || echo no)

./target/debug/pp-app >/dev/null 2>&1 & A=$!
sleep 16
AS=$(head -1 "$PF")
./target/debug/pp-app --smoke | grep -q "ownership=Unverified"; check "second process is Unverified while owner runs" $([ $? = 0 ] && echo ok || echo no)
kill -0 "$AS" 2>/dev/null; check "second process did NOT kill the owner's server" $([ $? = 0 ] && echo ok || echo no)
kill -TERM $A; sleep 3
[ -z "$(servers)" ]; check "no server left after owner exits" $([ $? = 0 ] && echo ok || echo no)
./target/debug/pp-app --smoke | grep -q "ownership=ProcessLock"; check "after owner exits, next process owns" $([ $? = 0 ] && echo ok || echo no)
rm -rf "$(dirname "$PP_DATA_DIR")"
exit $fail
