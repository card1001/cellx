#!/usr/bin/env bash
# Runs the end-to-end tests against a debug build of the app.
#   apps/desktop/e2e/run.sh [names of *.e2e.mjs files, without the ending]
# Build first: (cd apps/desktop && pnpm tauri build --debug --no-bundle). See docs/building.md.
set -euo pipefail
cd "$(dirname "$0")"
files=()
for n in "$@"; do files+=("$n.e2e.mjs"); done
[ ${#files[@]} -gt 0 ] || files=(*.e2e.mjs)
# One app at a time: two under one virtual screen take the keyboard focus from each other.
run=(node --test --test-concurrency=1 --test-timeout=1200000 "${files[@]}")
if [ "$(uname)" = Linux ] && [ -z "${CELLX_E2E_DISPLAY:-}" ]; then
  # A software-drawn screen of its own, with a window manager to press the close button through.
  export WEBKIT_DISABLE_DMABUF_RENDERER=1 WEBKIT_DISABLE_COMPOSITING_MODE=1 LIBGL_ALWAYS_SOFTWARE=1 NO_AT_BRIDGE=1
  exec xvfb-run -a -s "-screen 0 1440x900x24" dbus-run-session -- bash -c 'openbox >/dev/null 2>&1 & for i in $(seq 50); do wmctrl -m >/dev/null 2>&1 && break; sleep 0.1; done; "$@"; s=$?; kill %1; exit $s' _ "${run[@]}"
fi
exec "${run[@]}"
