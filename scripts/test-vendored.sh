#!/usr/bin/env bash
# Runs the vendored IronCalc tests (they need their own workspace) and prints
# the summary and the failures only. The debug-only failure
# test_to_from_bytes::errors (a bitcode message that differs in debug builds)
# is known and ignored.
#   scripts/test-vendored.sh [test filter]
set -uo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
cp -r "$root/vendor/ironcalc_base" "$work/icb"
printf '\n[workspace]\n' >> "$work/icb/Cargo.toml"
out=$(cd "$work/icb" && CARGO_TARGET_DIR="$root/target/vendored" cargo test -q --lib -- "${1:-}" 2>&1)
rm -rf "$work"
failures=$(grep -E "^    [a-z_:0-9]+$" <<<"$out" | grep -v "test_to_from_bytes::errors" || true)
grep -E "^test result" <<<"$out" | tail -1
grep -E "^error(\[|:)" -A5 <<<"$out" | head -30
if [ -n "$failures" ]; then echo "실패: $failures"; grep -E "panicked|left:|right:" <<<"$out" | grep -v "test_to_from_bytes\|invalid packing\|bitcode error" | head -20; exit 1; fi
echo "IronCalc 테스트: 새 실패 없음"
