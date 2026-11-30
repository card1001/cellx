"""Compares two compat JSON reports: totals, then the files whose mismatch count changed.
   python3 scripts/compat_diff.py OLD.json NEW.json [label]"""
import json, sys

old, new = (json.load(open(p)) for p in sys.argv[1:3])
label = sys.argv[3] if len(sys.argv) > 3 else ("POI" if "poi" in sys.argv[2] else "IronCalc")
key = lambda f: f["file"].split("/tests/")[-1].split("/spreadsheet/")[-1]
files = lambda d: {key(f): f["mismatches"] for f in d["files"]}
fail = lambda d: sum(1 for f in d["files"] if f.get("error"))
print(f"{label}: 수식 {new['formula_cells']}개, 불일치 {old['mismatches']} → {new['mismatches']}, 열기 실패 {fail(old)} → {fail(new)}")
a, b = files(old), files(new)
for k in sorted(set(a) | set(b)):
    if a.get(k) != b.get(k):
        print(f"  {k}: {a.get(k)} → {b.get(k)}")
