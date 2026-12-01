#!/usr/bin/env bash
# Tells an automatic development run whether it may start (read-only).
#   scripts/auto-dev-status.sh   prints one line and exits
#     0  ready              start developing
#     1  busy <reason>      another run is developing or an open PR's CI is running
#     2  gap <seconds>      the last run finished less than 30 minutes ago
#   scripts/auto-dev-status.sh --wait <s>   waits inside the script (busy: checks
#     every 60 s, gap: sleeps it out) for up to s seconds, then prints as above
# Another run counts as developing when a branch committed in the last 3 hours
# is not yet merged into main (runs push their branch right after starting).
# The last run's end is the latest merge into main.
set -euo pipefail
if [ "${1:-}" = --wait ]; then
  deadline=$(( $(date +%s) + ${2:-540} ))
  while :; do
    out=$("$0") && { echo "$out"; exit 0; } || code=$?
    rest=$(( deadline - $(date +%s) ))
    [ "$rest" -le 0 ] && { echo "$out"; exit "$code"; }
    s=60; [ "$code" = 2 ] && s=$(awk '{print $2}' <<<"$out")
    [ "$s" -gt "$rest" ] && s=$rest
    sleep "$s"
  done
fi
repo="card1001/cellx"; gap=$((30 * 60)); window=$((3 * 3600))
cd "$(git rev-parse --show-toplevel)"
git fetch -q --prune origin
now=$(date +%s)

for sha in $(gh api "repos/$repo/pulls?state=open" --jq '.[].head.sha'); do
  n=$(gh api "repos/$repo/commits/$sha/check-runs" --jq '[.check_runs[] | select(.status != "completed")] | length')
  [ "$n" != 0 ] && { echo "busy CI running on ${sha:0:7}"; exit 1; }
done

while read -r t name; do
  [ $((now - t)) -ge "$window" ] && break
  [ "$name" = origin/main ] || [ "$name" = origin ] && continue
  git merge-base --is-ancestor "$name" origin/main || { echo "busy unmerged $name"; exit 1; }
done < <(git for-each-ref --sort=-committerdate refs/remotes/origin --format='%(committerdate:unix) %(refname:short)')

end=$(git log -1 --merges --format=%ct origin/main)
left=$((end + gap - now))
[ "$left" -gt 0 ] && { echo "gap $left"; exit 2; }
echo ready
