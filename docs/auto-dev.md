# 자동 개발 절차

예약 작업이 새 세션에서 이 문서를 읽고 그대로 진행합니다. 상태는 저장소에 있습니다: `docs/backlog.md`, PR 기록, CI의 호환성 비교.

## 0. 준비 (새 세션)
- 저장소: `card1001/cellx`. 받아 둔 사본이 없으면 `git clone`하고, 있으면 `git checkout main && git pull`.
- 디스크가 부족하면 빌드 산출물만 지웁니다: `target/debug/incremental`, 오래된 `target/debug/deps` 바이너리, `target/release`, `target/vendored`.
- 시작 판단: `scripts/auto-dev-status.sh`(읽기 전용, 한 줄 출력)
  - `busy …`: 다른 실행이 개발 중(3시간 안에 커밋된 브랜치가 main에 머지되지 않음)이거나 열린 PR의 CI가 진행 중입니다. 1절 PR 점검을 한 번 한 뒤 기다립니다. 최대 25분 기다리고, 그래도 `busy`면 조용히 끝냅니다(다음 실행이 이어받음).
  - `gap <초>`: 마지막 실행이 끝난 지(main의 마지막 머지) 30분이 안 됐습니다. 남은 시간만큼 기다립니다.
  - `ready`: 개발을 시작합니다.
  - 기다릴 때는 `scripts/auto-dev-status.sh --wait 570`(Bash 시간 제한 600000)을 씁니다. 스크립트 안에서 기다리므로 확인 호출이 10분에 한 번뿐이라 사용량이 적습니다. 직접 `sleep`하며 자주 확인하지 않습니다.
- 개발을 시작하면 곧바로 작업 브랜치를 푸시합니다(첫 커밋: 백로그 항목 끝에 `(진행 중)` 표시). 다른 실행이 이 브랜치를 보고 기다립니다. PR에서 그 표시를 `[x]`와 PR 번호로 바꿉니다.
- 로컬 호환성 측정이 필요할 때만 코퍼스를 받습니다(`.github/workflows/ci.yml`의 compat 작업과 같은 sparse clone, `/tmp/ironcalc`, `/tmp/poi`). 보통은 CI의 비교로 충분합니다.

## 1. 열린 PR 점검
- `gh api repos/card1001/cellx/pulls`로 열린 PR을 봅니다. diff를 검토하고 고칠 수 있는 문제는 고칩니다.
- `i18n.ts` 충돌은 `python3 scripts/merge_i18n.py <branch> origin/main`으로 풉니다(main 파일 + 브랜치에만 있는 번역).
- 머지는 `scripts/ci-merge.sh <PR>`로 합니다(CI 대기 → 모두 통과하면 머지, 한 줄 출력).
- 판단이 필요한 문제나 Draft PR은 머지하지 않고 보고만 합니다.

## 2. 개발 거리 찾기
- `docs/backlog.md`에서 체크되지 않은 항목이 3개 미만이면 새 항목을 추가합니다.
- 찾는 곳
  - 호환성 불일치: 최근 PR의 `scripts/compat-diff.sh ci <PR>`, 또는 로컬 `cellx compat ... -v`
  - 최근 PR 본문과 문서의 '제한'
  - 벤치마크
  - TODO
  - 번역·테스트 누락
- 비용, 외부 계정, 큰 설계 판단이 필요한 것은 '사용자 확인 필요' 섹션에 적기만 합니다.

## 3. 개발
- 체크되지 않은 항목을 위에서부터 진행합니다. 한 번에 여러 항목을 할 수 있으면 여러 개를 진행합니다.
  - 서로 독립적인 항목은 항목별 브랜치·PR로 나눕니다.
  - 작고 관련된 항목은 한 PR로 묶어도 됩니다.
- 항목마다 테스트를 추가합니다.
  - 엔진(`vendor/ironcalc_base`): `scripts/test-vendored.sh [필터]`
  - 앱 코어: `cargo test -q -p cellx-core`
  - DB 연결: `cargo test -q -p cellx-connect`
  - 화면: `apps/desktop`에서 `npx tsc --noEmit -p .`와 `npx vitest run`
- 같은 PR에서 백로그 항목을 `[x]`와 PR 번호로 체크합니다.
- 토큰을 아끼는 습관
  - 파일 전체를 읽지 않고 `grep -n`으로 위치를 찾은 뒤 필요한 줄만 봅니다.
  - 명령 출력은 `tail`/`grep`으로 줄이고, 호환성은 `scripts/compat-diff.sh`의 요약만 봅니다.
  - 불일치 예시는 `CELLX_EXAMPLES`를 작게 둡니다.

## 4. PR과 머지
- 커밋 메시지 끝에 다음 두 줄을 붙입니다.
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`
  `Claude-Session: <이 세션 URL>`
- PR 본문 끝: `🤖 Generated with [Claude Code](https://claude.com/claude-code)`, 빈 줄, 세션 URL.
- 푸시는 `git -c push.negotiate=true push -u origin <branch>`로 합니다.
- `scripts/ci-merge.sh <PR>`로 머지합니다. 실패하면 고쳐서 다시 확인합니다.
- 여러 PR이면 하나씩 머지합니다. 충돌이 나면 main에 맞춰 고친 뒤 CI를 다시 확인합니다.
- 호환성 변화는 `scripts/compat-diff.sh ci <PR>`로 확인해 PR 본문과 보고에 적습니다.
- Excel 결과에 맞춘 규칙은 근거(POI·IronCalc 테스트 파일)를 적습니다. 직접 확인하지 못한 것은 확인하지 못했다고 적습니다.

## 5. 보고와 예약
- 사용자에게 한국어(존댓말)로 짧게 보고합니다(SendUserMessage). 내용: 머지한 PR, 호환성 변화, 확인이 필요한 것.
- 실행은 매시간 반복되는 예약 작업 'CellX 자동 개발 (반복)'(매시 37분 UTC)이 엽니다. 예약 간격은 1시간보다 짧게 할 수 없습니다.
- 개발이 끝나면 30분 뒤에 다음 개발을 시작합니다.
  - 끝난 시각 + 30분이 다음 예약(매시 37분)보다 10분 이상 앞서면, 이 세션에서 30분 기다린 뒤(`sleep 570`을 Bash 시간 제한 600000으로 세 번 남짓) 0절의 시작 판단부터 다시 합니다. 한 세션에서 이렇게 이어 하는 개발은 최대 3번입니다.
  - 그렇지 않으면 끝냅니다. 다음 예약 실행이 `gap`으로 남은 시간을 기다렸다가 시작합니다. 실행 중에는 예약 작업을 만들거나 바꾸지 않습니다(예약 실행 안에서는 사용자 승인이 필요해 거부됩니다).
- 개발 없이 끝난 실행(계속 `busy`, 할 일 없음)은 보고하지 않습니다.
- 반복 예약이 없거나 꺼져 있으면(`list_triggers`로 확인) 보고에 적어 사용자에게 알립니다.
