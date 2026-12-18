#!/usr/bin/env python3
"""Reads the CURRENT app source and writes app-ids.json: every element id the app renders, the dynamic id prefixes,
and the selectors the UI self-test drives. Run from design/nous-alt: python3 tools/extract-app-ids.py [app-repo-root]"""
import json, os, re, sys, pathlib
root = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else '../..').resolve()
ui = (root / 'crates/pp-app/src/ui.rs').read_text()
main = (root / 'crates/pp-app/src/main.rs').read_text()
prod = ui.split('#[cfg(test)]')[0]
st = main[main.index('fn selftest_js'):main.index('fn board_task_ids')]
static = sorted(set(re.findall(r'id:\s*"([^"{]+)"', prod)))
dyn = sorted(set(re.findall(r'id:\s*"([a-z\-]+-)\{', prod)))
sel = sorted(set(re.findall(r"querySelector(?:All)?\('([^']+)'\)", st)))
out = {'source': os.path.relpath(root), 'static_ids': static, 'dynamic_prefixes': dyn, 'selftest_selectors': sel}
pathlib.Path('app-ids.json').write_text(json.dumps(out, indent=1))
print(len(static), 'static ids,', len(dyn), 'dynamic prefixes,', len(sel), 'selftest selectors')
