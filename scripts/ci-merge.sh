#!/usr/bin/env bash
# Waits for the CI checks of a pull request and merges it when all pass.
# Prints one line: the outcome. Exit 0 merged, 1 failed checks, 2 timeout.
#   scripts/ci-merge.sh <PR number> [timeout minutes, default 40]
set -euo pipefail
pr="$1"; limit="${2:-40}"
repo="card1001/cellx"
sha=$(gh api "repos/$repo/pulls/$pr" --jq .head.sha)
deadline=$(( $(date +%s) + limit * 60 ))
while :; do
  checks=$(gh api "repos/$repo/commits/$sha/check-runs" --jq '[.check_runs[] | select(.conclusion != "skipped") | "\(.name)=\(.conclusion // .status)"] | join(", ")')
  if [ -n "$checks" ] && ! grep -qE "=(in_progress|queued|pending|waiting)" <<<"$checks"; then break; fi
  if [ "$(date +%s)" -ge "$deadline" ]; then echo "PR #$pr: CI 대기 시간 초과 ($checks)"; exit 2; fi
  sleep 30
done
failed=$(tr ',' '\n' <<<"$checks" | grep -vE "=(success|neutral)$" | sed 's/^ //' || true)
if [ -n "$failed" ]; then echo "PR #$pr: CI 실패 — $(tr '\n' ';' <<<"$failed")"; exit 1; fi
merged=$(gh api -X PUT "repos/$repo/pulls/$pr/merge" -f merge_method=merge -f sha="$sha" --jq .merged)
echo "PR #$pr: CI 통과, 머지=$merged"
