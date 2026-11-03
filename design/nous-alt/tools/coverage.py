#!/usr/bin/env python3
"""Coverage gate: every id/selector the CURRENT app renders or its self-test uses must be either drawn by the prototype
(seen as data-appid / selector in at least one state) or listed in removed-ids.json with a reason.
Usage: python3 tools/coverage.py <test-output.txt>   (the output of test.js, which ends with a COVERAGE {...} line)"""
import json, re, sys
app = json.load(open('app-ids.json')); rem = json.load(open('removed-ids.json'))
out = open(sys.argv[1]).read()
m = re.search(r'^COVERAGE (\{.*\})$', out, re.M)
if not m: sys.exit('no COVERAGE line in output')
cov = json.loads(m.group(1)); seen = set(cov['appids']); sels = set(cov['selectors'])
miss = []; drawn = 0; removed = 0
for i in app['static_ids']:
    if i in seen: drawn += 1
    elif i in rem['removed_ids']: removed += 1
    else: miss.append('id ' + i)
for p in app['dynamic_prefixes']:
    if any(x.startswith(p) for x in seen): drawn += 1
    elif p in rem['removed_ids']: removed += 1
    else: miss.append('prefix ' + p)
for s in app['selftest_selectors']:
    if s in sels: drawn += 1
    elif s in rem['removed_selectors']: removed += 1
    else: miss.append('selector ' + s)
total = len(app['static_ids']) + len(app['dynamic_prefixes']) + len(app['selftest_selectors'])
print(f'COVERAGE: {drawn} drawn + {removed} deliberately removed of {total}; unaccounted: {len(miss)}')
for x in miss: print('  MISSING', x)
sys.exit(1 if miss else 0)
