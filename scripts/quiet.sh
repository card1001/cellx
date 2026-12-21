#!/usr/bin/env bash
# Runs a long command with its full output saved to a log and prints only a summary,
# so agents (Claude, Codex) and Paseo scripts do not read thousands of lines.
#   scripts/quiet.sh <name> <command> [args...]
#     success: summary lines (test result, built in, ...) and the log path
#     failure: error lines, the last 30 lines and the log path; exits with the command's code
# Full log: target/agent-logs/<name>.log (target/ is ignored by git).
set -u

if [ $# -lt 2 ]; then
  echo "usage: $0 <name> <command> [args...]" >&2
  exit 2
fi

name=${1//[^A-Za-z0-9._-]/_}
shift
root=$(cd "$(dirname "$0")/.." && pwd)
dir="$root/target/agent-logs"
mkdir -p "$dir"
log="$dir/$name.log"
rel=${log#"$root"/}

export NO_COLOR=1 CARGO_TERM_COLOR=never FORCE_COLOR=0
start=$(date +%s)
"$@" >"$log" 2>&1
code=$?
secs=$(($(date +%s) - start))

ok_pattern='test result:|Test Files|^ *Tests  |built in|Finished |Compiling .* errors?|warning: `[^`]+` \(.*\) generated'
err_pattern='error(\[E[0-9]+\])?:|error TS[0-9]+|FAILED|FAIL |panicked|AssertionError|Error:'

if [ "$code" -eq 0 ]; then
  grep -aE "$ok_pattern" "$log" | tail -n 15
  echo "ok $name (${secs}s) - log: $rel"
else
  grep -aE "$err_pattern" "$log" | head -n 40
  echo "--- last 30 lines ---"
  tail -n 30 "$log"
  echo "FAILED $name (exit $code, ${secs}s) - log: $rel"
fi
exit "$code"
