#!/usr/bin/env bash
set -euo pipefail

die() { echo "::error::$*" >&2; exit 1; }

mode=${1:?명령 필요 (check 또는 draft)}
tag=${2:?태그 필요}
sha=${3:?커밋 SHA 필요}
[[ $tag =~ ^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]] || die "vX.Y.Z 형식의 태그가 필요합니다: $tag"
[[ $sha =~ ^[a-f0-9]{40}$ ]] || die '잘못된 커밋 SHA입니다.'
repo=${GITHUB_REPOSITORY:?저장소 필요}
version=${tag#v}

case $mode in
  check)
    app=$(jq -er '.version' apps/desktop/src-tauri/tauri.conf.json)
    [[ $version == "$app" ]] || die "태그 $tag 와 앱 버전 $app 이 다릅니다."
    gh api "repos/$repo/compare/$sha...main" |
      jq -e --arg sha "$sha" '(.merge_base_commit.sha == $sha) and (.status == "ahead" or .status == "identical")' >/dev/null ||
      die '태그 커밋이 현재 main 이력에 없습니다.'
    gh api --method GET "repos/$repo/actions/workflows/ci.yml/runs" \
      -f event=push -f branch=main -f head_sha="$sha" -F per_page=1 |
      jq -e --arg sha "$sha" '.workflow_runs[0] |
        .head_sha == $sha and .head_branch == "main" and .event == "push" and
        .status == "completed" and .conclusion == "success"' >/dev/null ||
      die '이 커밋의 main 푸시 CI가 통과해야 합니다. CI 통과 후 릴리스 작업을 다시 실행하세요.'
    ;;
  draft)
    packages=${4:?설치 파일 디렉터리 필요}
    work=$(mktemp -d)
    trap 'rm -rf -- "$work"' EXIT
    mkdir "$work/local" "$work/download"
    notes="docs/releases/$tag.md"
    [[ -f $notes ]] || notes=docs/releases/default.md
    mapfile -d '' -t files < <(find "$packages" -type f \( -name '*.exe' -o -name '*.msi' -o -name '*.dmg' \) -print0)
    expected=("CellX_${version}_x64-setup.exe" "CellX_${version}_universal.dmg")
    for lang in en-US ja-JP ko-KR zh-CN zh-TW; do
      expected+=("CellX_${version}_x64_${lang}.msi")
    done
    [[ ${#files[@]} == ${#expected[@]} ]] || die '설치 파일이 정확히 7개여야 합니다.'
    for file in "${files[@]}"; do
      target="$work/local/${file##*/}"
      [[ ! -e $target && -s $file ]] || die "빈 파일 또는 파일명 중복: ${file##*/}"
      cp -- "$file" "$target"
    done
    for name in "${expected[@]}"; do
      [[ -f $work/local/$name ]] || die "설치 파일 누락: $name"
    done
    (cd "$work/local" && sha256sum -- "${expected[@]}" > SHA256SUMS.txt)

    # 경량 태그와 주석 태그를 모두 확인하고 이동된 태그에는 업로드하지 않습니다.
    refs=$(git ls-remote --exit-code origin "refs/tags/$tag" "refs/tags/$tag^{}")
    actual=$(awk 'NR == 1 { direct=$1 } /\^\{\}$/ { peeled=$1 } END { print (peeled ? peeled : direct) }' <<< "$refs")
    [[ $actual == "$sha" ]] || die '원격 태그가 더 이상 이 커밋을 가리키지 않습니다.'

    # 재실행이 두 번째 초안을 만들거나 기존 릴리스에 섞이지 않게 합니다(초안도 찾습니다).
    if existing=$(gh release view "$tag" --repo "$repo" --json isDraft,name --jq '"\(.name) (초안: \(.isDraft))"' 2>/dev/null); then
      die "$tag 릴리스가 이미 있습니다: $existing. 검증에 실패한 미공개 초안이면 GitHub에서 그 초안만 삭제한 뒤 이 작업을 다시 실행하세요. 공개 릴리스와 태그는 삭제하지 마세요."
    fi

    flags=()
    [[ $tag != v0.* ]] || flags+=(--prerelease)
    gh release create "$tag" --repo "$repo" --verify-tag --draft "${flags[@]}" \
      --title "[검증 미완료] CellX $tag" --notes-file "$notes" "$work/local/"*
    gh release download "$tag" --repo "$repo" --dir "$work/download"
    cmp "$work/local/SHA256SUMS.txt" "$work/download/SHA256SUMS.txt" || die '업로드된 SHA-256 목록이 다릅니다.'
    (cd "$work/download" && sha256sum --check --strict "$work/local/SHA256SUMS.txt")
    gh release edit "$tag" --repo "$repo" --title "CellX $tag"
    echo "설치 파일 7개와 SHA-256 목록 검증 완료. $tag 릴리스는 초안으로 남겨 둡니다."
    ;;
  *) die "알 수 없는 명령: $mode" ;;
esac
