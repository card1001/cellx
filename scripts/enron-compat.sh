#!/usr/bin/env bash
# Gate A measurement on real-world workbooks: a random sample of the Enron
# spreadsheet corpus (github.com/SheetJS/enron_xls, .xls from 2000-2001 e-mail),
# converted to xlsx with LibreOffice, with Excel's saved values restored from the
# original .xls (scripts/xls_restore_values.py), then `cellx compat`.
# usage: scripts/enron-compat.sh [sample size=400] [seed=20261203] [work dir=/tmp/enron_x]
# needs: git, soffice (LibreOffice), python3 with xlrd 2.x, a release build of cellx.
set -euo pipefail
n=${1:-400}; seed=${2:-20261203}; w=${3:-/tmp/enron_x}
root=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$w/in" "$w/out"
if [ ! -d "$w/repo" ]; then
  git clone -q --depth 1 --filter=blob:none --no-checkout https://github.com/SheetJS/enron_xls "$w/repo"
fi
cd "$w/repo"; git config gc.auto 0
git ls-tree -r --name-only HEAD | grep -i '\.xls$' |
  python3 -c "import sys,random;l=[x.strip() for x in sys.stdin];random.seed($seed);print('\n'.join(random.sample(l,$n)))" > "$w/sample.txt"
git sparse-checkout init --no-cone >/dev/null 2>&1 || true
sed 's/^/\//' "$w/sample.txt" > .git/info/sparse-checkout
git checkout -q HEAD
i=0
while read -r p; do
  i=$((i+1))
  case "$(file -b "$p")" in *"Composite Document"*|*CDFV2*) cp "$p" "$w/in/e$(printf %03d $i).xls";; esac
done < "$w/sample.txt"
cd "$w"
# soffice sometimes stops part way through a long list: convert what is missing until done
for _ in 1 2 3; do
  todo=$(for f in in/*.xls; do b=$(basename "$f" .xls); [ -f "out/$b.xlsx" ] || echo "$f"; done)
  [ -z "$todo" ] && break
  # shellcheck disable=SC2086
  soffice --headless --calc --convert-to 'xlsx:Calc MS Excel 2007 XML' --outdir out $todo > /dev/null 2>&1 || true
done
python3 "$root/scripts/xls_restore_values.py" in out restored
"$root/target/release/cellx" compat restored --json "$w/enron.json" --timeout 60 | tr '\r' '\n' | grep -v '^\['
