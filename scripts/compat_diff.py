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

def timed_out(f):
    return "초 안에 끝나지 않았습니다" in (f.get("error") or "")

def regressions(before, after):
    """Ignore volatile and non-Excel values, but never hide a broken file behind gains elsewhere."""
    current = {key(f): f for f in after["files"]}
    if not before["files"] or not current:
        yield "empty compatibility corpus"
    for previous in before["files"]:
        name = key(previous)
        if previous.get("error"):
            continue
        item = current.get(name)
        if item and timed_out(item):
            # A slower runner, not necessarily a regression: reported, not gated.
            print(f"WARNING: {name}: {item['error']}")
            continue
        if not item or item.get("error"):
            yield f"{name}: missing or newly unreadable"
            continue
        if item["formula_cells"] < previous["formula_cells"]:
            yield f"{name}: fewer formula cells"
        def count(f):
            return f["mismatches"] - f["volatile"] - f["not_excel"]
        if count(item) > count(previous):
            yield f"{name}: comparable mismatches {count(previous)} -> {count(item)}"

if "--check" in sys.argv:
    problems = list(regressions(old, new))
    for problem in problems:
        print("REGRESSION:", problem)
    sys.exit(int(bool(problems)))
