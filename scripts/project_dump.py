"""CI helper: print every AICut project under a folder (the .aicut files: SQLite, key 'data' = the project JSON)
as one JSON array, ASCII-escaped so PowerShell reads it whatever the console code page is."""
import json
import os
import sqlite3
import sys

out = []
for root, _dirs, files in os.walk(sys.argv[1]):
    for f in files:
        if f.lower().endswith(".aicut"):
            path = os.path.join(root, f)
            try:
                row = sqlite3.connect(path).execute("select value from project where key = 'data'").fetchone()
                out.append(json.loads(row[0]))
            except Exception as e:  # noqa: BLE001 - diagnostics only
                print(f"{path}: {e}", file=sys.stderr)
print(json.dumps(out, ensure_ascii=True))
