#!/usr/bin/env bash
# Linux / GNU time. Independent processes isolate peak RSS for each phase.
set -euo pipefail
cd "$(dirname "$0")/.."
rows=${1:-10000000}
[[ $rows =~ ^[1-9][0-9]{0,8}$ ]] && ((rows <= 100000000)) || exit 2
bin=${CELLX_FILE_CHECK:-}
if [[ -z $bin ]]; then
  cargo build --locked --release -p cellx-core --example file_check
  bin="${CARGO_TARGET_DIR:-target}/release/examples/file_check"
fi
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
export TMPDIR=$tmp
for phase in create open; do
  /usr/bin/time -f "$phase elapsed_s=%e peak_rss_kib=%M" "$bin" "$phase" "$tmp/bench.cellx" "$rows"
done
