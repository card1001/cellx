"""Rebuild apps/desktop/src/i18n.ts as main's file plus the translations only the branch has."""
import json, re, subprocess, sys
branch_ref, main_ref = sys.argv[1], sys.argv[2]
show = lambda ref: subprocess.run(["git", "show", f"{ref}:apps/desktop/src/i18n.ts"], capture_output=True, text=True, check=True).stdout
LANGS = ["english", "japanese", "simplifiedChinese", "traditionalChinese"]
entry = re.compile(r'^\s*("(?:[^"\\]|\\.)*")\s*:\s*("(?:[^"\\]|\\.)*")\s*,?\s*$')
def entries(text):
    out = {l: {} for l in LANGS}
    for m in re.finditer(r"Object\.assign\((\w+), \{\n(.*?)\n\}\);", text, re.S):
        lang = m.group(1)
        if lang not in out: continue
        for line in m.group(2).split("\n"):
            e = entry.match(line)
            if e: out[lang][json.loads(e.group(1))] = json.loads(e.group(2))
    return out
main_text, branch = show(main_ref), entries(show(branch_ref))
main = entries(main_text)
# Keys anywhere in main's file (base dictionaries included) count as present.
block = "// Translations merged from the branch.\n"
added = 0
for lang in LANGS:
    rows = [(k, v) for k, v in branch[lang].items() if k not in main[lang] and f'{json.dumps(k, ensure_ascii=False)}:' not in main_text.split(f"const {lang}")[1].split("};")[0]]
    added += len(rows)
    if rows:
        block += f"Object.assign({lang}, {{\n" + "".join(f"  {json.dumps(k, ensure_ascii=False)}:{json.dumps(v, ensure_ascii=False)},\n" for k, v in rows) + "});\n"
anchor = "// Importing Excel and OpenDocument worksheets.\n"
assert anchor in main_text
open("apps/desktop/src/i18n.ts", "w").write(main_text.replace(anchor, (block if added else "") + anchor, 1))
print("added", added)
