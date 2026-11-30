#!/usr/bin/env bash
# Compatibility against Excel's saved values, compared with main.
#   scripts/compat-diff.sh ci <PR number|commit>  CI's comparison (an annotation of the 호환성 측정 job)
#   scripts/compat-diff.sh local [--save]          this build vs. a saved baseline (needs /tmp/ironcalc, /tmp/poi)
# Prints the totals and only the files whose mismatch count changed.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
repo="card1001/cellx"
case "${1:-}" in
  ci)
    ref="${2:?PR 번호나 커밋}"
    if [[ "$ref" =~ ^[0-9]+$ ]] && [ ${#ref} -lt 7 ]; then sha=$(gh api "repos/$repo/pulls/$ref" --jq .head.sha); else sha=$(git -C "$root" rev-parse "$ref"); fi
    id=$(gh api "repos/$repo/commits/$sha/check-runs" --jq '.check_runs[] | select(.name == "호환성 측정") | .id' | head -1)
    [ -n "$id" ] || { echo "호환성 측정 작업이 없습니다 (Rust 변경 없음?)"; exit 0; }
    gh api "repos/$repo/check-runs/$id/annotations" --jq '.[] | select(.title == "호환성 비교") | .message'
    ;;
  local)
    bin="$root/target/debug/cellx"; base=/tmp/cellx-compat-baseline; work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
    "$bin" compat /tmp/ironcalc/xlsx/tests --timeout 60 --json "$work/compat.json" >/dev/null 2>&1
    "$bin" compat /tmp/poi/test-data/spreadsheet --timeout 60 --json "$work/compat-poi.json" >/dev/null 2>&1
    if [ "${2:-}" = "--save" ] || [ ! -f "$base/compat.json" ]; then mkdir -p "$base"; cp "$work"/compat*.json "$base/"; echo "기준값 저장: $base"; fi
    python3 "$root/scripts/compat_diff.py" "$base/compat.json" "$work/compat.json" IronCalc
    python3 "$root/scripts/compat_diff.py" "$base/compat-poi.json" "$work/compat-poi.json" POI
    ;;
  *) echo "사용법: $0 ci <PR|commit> | local [--save]"; exit 2 ;;
esac
