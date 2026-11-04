#!/bin/sh
# Inlines the Courier Prime subset into src.html -> index.html (fully offline, single file).
cd "$(dirname "$0")" && python3 - <<'PY'
s=open('src.html').read().replace('/*FONTS*/',open('fonts.css').read()).replace('<!--ICONS-->',open('icons.svg').read())
open('index.html','w').write(s)
print(len(s),'bytes')
PY
