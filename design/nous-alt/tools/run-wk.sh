#!/bin/bash
# Runs test.js inside WKWebView (the engine the app uses) at desktop and phone widths, then the id-coverage gate.
set -u
cd "$(dirname "$0")/.."
./build.sh >/dev/null
python3 tools/extract-app-ids.py >/dev/null
[ -x tools/wk ] || swiftc -O tools/wkwebview-runner.swift -o tools/wk 2>/dev/null
python3 - <<'PY'
import json
open('test.full.js','w').write("(async()=>{window.APP="+open('app-ids.json').read()+";return await ("+open('test.js').read()+")})()")
PY
rc=0
for sz in "1440 900" "820 1100" "390 844"; do
  tools/wk index.html test.full.js $sz > /tmp/wk-out.txt 2>&1
  echo "== WKWebView $sz: $(grep -c '^PASS' /tmp/wk-out.txt) PASS, $(grep -c -E '^(FAIL|EXCEPTION|ERROR|TIMEOUT)' /tmp/wk-out.txt) not passing"
  grep -E '^(FAIL|EXCEPTION|ERROR|TIMEOUT)' /tmp/wk-out.txt | cut -c1-300
  python3 tools/coverage.py /tmp/wk-out.txt || rc=1
done
rm -f test.full.js
exit $rc
