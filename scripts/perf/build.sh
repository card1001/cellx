#!/usr/bin/env bash
# 커밋들을 차례로 빌드해 비교할 실행 파일과 화면을 모은다 (GitHub Actions용: 첫 빌드가 길다).
#   scripts/perf/build.sh <결과 폴더> <커밋>...
# 결과: <결과 폴더>/<커밋>/perf, <결과 폴더>/<커밋>/dist. 측정 코드는 지금 것을 모든 커밋에 쓴다.
set -euo pipefail
out="$1"; shift
root="$(cd "$(dirname "$0")/../.." && pwd)"
mkdir -p "$out"; out="$(cd "$out" && pwd)"
# One target folder: DuckDB and the other crates are built once.
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target}"
for ref in "$@"; do
  tree="$out/$ref/tree"
  mkdir -p "$out/$ref"
  git -C "$root" worktree add --detach "$tree" "$ref"
  rm -rf "$tree/crates/cellx-core/examples/perf"
  cp -r "$root/crates/cellx-core/examples/perf" "$tree/crates/cellx-core/examples/perf"
  echo "::group::core $ref"
  (cd "$tree" && cargo build --release -p cellx-core --example perf)
  cp "$CARGO_TARGET_DIR/release/examples/perf" "$out/$ref/perf"
  echo "::endgroup::"
  echo "::group::ui $ref"
  (cd "$tree/apps/desktop" && pnpm install --frozen-lockfile && pnpm exec vite build)
  mv "$tree/apps/desktop/dist" "$out/$ref/dist"
  echo "::endgroup::"
  git -C "$root" worktree remove --force "$tree"
done
