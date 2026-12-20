#!/usr/bin/env bash
set -euo pipefail
script=$(cd -- "$(dirname -- "$0")" && pwd)/release.sh
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cd "$work"
mkdir -p bin apps/desktop/src-tauri docs/releases packages/windows packages/macos remote
printf '{"version":"0.1.2"}\n' > apps/desktop/src-tauri/tauri.conf.json
printf 'Release notes\n' > docs/releases/default.md
export PATH="$work/bin:$PATH" GITHUB_REPOSITORY=card1001/cellx
export TEST_SHA=0123456789012345678901234567890123456789

cat > bin/gh <<'MOCK'
#!/usr/bin/env bash
set -euo pipefail
case "$1 $2" in
  api\ */compare/*)
    jq -n --arg sha "$TEST_SHA" --arg status "${HISTORY:-ahead}" '{status:$status,merge_base_commit:{sha:$sha}}'
    ;;
  'api --method')
    [[ $3 == GET && $4 == repos/card1001/cellx/actions/workflows/ci.yml/runs ]]
    [[ " $* " == *' -f event=push -f branch=main '* && " $* " == *" -f head_sha=$TEST_SHA -F per_page=1 "* ]]
    if [[ ${RESULT:-success} == missing ]]; then echo '{"workflow_runs":[]}'; exit; fi
    jq -n --arg sha "${CI_SHA:-$TEST_SHA}" --arg event "${CI_EVENT:-push}" --arg branch "${CI_BRANCH:-main}" \
      --arg status "${CI_STATUS:-completed}" --arg conclusion "${RESULT:-success}" \
      '{workflow_runs:[{head_sha:$sha,head_branch:$branch,event:$event,status:$status,conclusion:$conclusion}]}'
    ;;
  'release view')
    [[ ${EXISTING:-0} == 1 ]] || exit 1
    echo '[검증 미완료] CellX v0.1.2 (초안: true)'
    ;;
  'release create')
    [[ " $* " == *' --verify-tag --draft --prerelease '* && " $* " == *'[검증 미완료] CellX v0.1.2'* ]]
    touch created
    for arg in "$@"; do
      case $arg in */local/*) cp -- "$arg" remote/ ;; esac
    done
    ;;
  'release download')
    [[ -f created && $6 == --dir ]]
    cp -- remote/* "$7/"
    case ${DAMAGE:-none} in
      manifest) printf 'broken\n' > "$7/SHA256SUMS.txt" ;;
      payload) printf 'broken\n' > "$7/CellX_0.1.2_x64-setup.exe" ;;
      absent) rm "$7/CellX_0.1.2_x64-setup.exe" ;;
    esac
    ;;
  'release edit')
    [[ $6 == --title && $7 == 'CellX v0.1.2' && $# == 7 ]]
    touch verified
    ;;
  *) exit 99 ;;
esac
MOCK
cat > bin/git <<'MOCK'
#!/usr/bin/env bash
set -euo pipefail
[[ $1 == ls-remote && $2 == --exit-code && $3 == origin && $# == 5 ]]
if [[ ${ANNOTATED:-0} == 1 ]]; then
  printf '%s\t%s\n' aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa "$4"
  printf '%s\t%s\n' "${TAG_SHA:-$TEST_SHA}" "$5"
else
  printf '%s\t%s\n' "${TAG_SHA:-$TEST_SHA}" "$4"
fi
MOCK
chmod +x bin/gh bin/git

reject() {
  local expected=$1
  shift
  if "$@" > rejected.log 2>&1 || ! grep -Fq -- "$expected" rejected.log; then
    cat rejected.log >&2
    echo "Expected rejection: $expected ($*)" >&2
    exit 1
  fi
}
check=(bash "$script" check v0.1.2 "$TEST_SHA")
draft=(bash "$script" draft v0.1.2 "$TEST_SHA" packages)
"${check[@]}"
HISTORY=identical "${check[@]}"
reject '앱 버전' bash "$script" check v0.1.3 "$TEST_SHA"
reject 'vX.Y.Z' bash "$script" check beta "$TEST_SHA"
reject 'main 이력' env HISTORY=diverged "${check[@]}"
for val in missing failure; do reject 'CI가 통과' env RESULT="$val" "${check[@]}"; done
reject 'CI가 통과' env CI_STATUS=in_progress "${check[@]}"
reject 'CI가 통과' env CI_EVENT=pull_request "${check[@]}"
reject 'CI가 통과' env CI_BRANCH=feature "${check[@]}"
reject 'CI가 통과' env CI_SHA=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa "${check[@]}"

printf 'installer\n' > packages/windows/CellX_0.1.2_x64-setup.exe
printf 'installer\n' > packages/macos/CellX_0.1.2_universal.dmg
for lang in en-US ja-JP ko-KR zh-CN zh-TW; do
  printf '%s\n' "$lang" > "packages/windows/CellX_0.1.2_x64_${lang}.msi"
done
reject '원격 태그' env TAG_SHA=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa "${draft[@]}"
[[ ! -e created ]]
mv packages/macos/*.dmg held.dmg
reject '정확히 7개' "${draft[@]}"
cp held.dmg packages/macos/wrong.dmg
reject '설치 파일 누락' "${draft[@]}"
rm packages/macos/wrong.dmg
cp held.dmg packages/macos/CellX_0.1.2_universal.dmg
[[ ! -e created ]]
reject '이미 있습니다' env EXISTING=1 "${draft[@]}"
[[ ! -e created ]]

"${draft[@]}" >/dev/null
[[ -e created && -e verified ]]
rm created verified remote/*
ANNOTATED=1 "${draft[@]}" >/dev/null
[[ -e created && -e verified ]]
for val in manifest payload absent; do
  rm -f created verified remote/*
  case $val in
    manifest) error='SHA-256 목록' ;;
    payload) error='FAILED' ;;
    absent) error='FAILED open or read' ;;
  esac
  reject "$error" env DAMAGE="$val" "${draft[@]}"
  [[ -e created && ! -e verified ]]
done
echo '릴리스 검증 테스트 통과 (CI, 태그, 기존 초안, 설치 파일, 다운로드 체크섬)'
