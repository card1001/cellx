# 자동 개발 절차

예약 작업이 새 세션에서 이 문서를 읽고 그대로 진행합니다. 상태는 저장소에 있습니다: `docs/backlog.md`, PR 기록, CI의 호환성 비교.

## 모델 나누기 (2026-12-04 사용자 결정, 사용량 절약)
- 예약 실행은 **Sonnet**으로 돕니다. 시작 판단, PR 점검, 표시 없는 항목의 개발, 머지, 보고는 Sonnet이 직접 합니다.
- 다음은 **Opus 하위 작업**(Agent 도구, `model: "opus"`, `subagent_type: "general-purpose"`)에 맡기고, Sonnet은 결과(PR 머지 여부)를 확인해 보고합니다.
  - 2절 개발 거리 찾기(백로그 작성·`(opus)` 표시) 전부
  - 백로그에 `(opus)` 표시가 있는 항목의 개발
  - Sonnet이 고친 PR의 CI가 두 번 고쳐도 실패할 때: 그 PR을 이어서 고치게 함
- 하위 작업은 이 세션의 대화를 보지 못하므로 지시문에 다음을 적습니다: 저장소 위치(`/home/claude/cellx`, main 최신), 따를 절(`docs/auto-dev.md`의 2절 또는 3~4절), 항목 원문, 이미 푸시한 브랜치 이름, 끝에 한국어로 짧게 보고할 것(PR 번호·머지 여부·호환성 변화·확인하지 못한 것).
- `(opus)` 표시 기준(백로그를 쓰는 Opus가 붙임): Excel 근거를 찾아야 하는 수치 정밀도·동작 문제, 수식 파서·계산 엔진 전반에 걸친 수정, 여러 모듈에 걸친 설계. 정해진 패턴을 따르는 기능 추가·문서·테스트는 표시하지 않습니다.
- Opus도 근거를 찾지 못한 항목은 '나중'으로 옮기고 이유를 적습니다(같은 조사를 되풀이하지 않게).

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
- `docs/backlog.md`의 '나중'·'사용자 확인 필요'를 뺀 체크되지 않은 항목(`grep -n '^- \[ \]\|^## ' docs/backlog.md`로 확인)이 3개 미만이면 새 항목을 추가합니다. 이 절은 Opus 하위 작업이 합니다(위 '모델 나누기'). 백로그 변경은 `docs/backlog-<날짜>` 브랜치의 PR로 올리고 `scripts/ci-merge.sh`로 머지합니다.
- 찾는 곳
  - 호환성 불일치: 최근 PR의 `scripts/compat-diff.sh ci <PR>`, 또는 로컬 `cellx compat ... -v`
  - 최근 PR 본문과 문서의 '제한'
  - 벤치마크
  - TODO
  - 번역·테스트 누락
- 비용, 외부 계정, 큰 설계 판단이 필요한 것은 '사용자 확인 필요' 섹션에 적기만 합니다.

## 3. 개발
- 체크되지 않은 항목을 위에서부터 진행합니다. `(opus)` 표시 항목은 작업 브랜치를 푸시한 뒤 Opus 하위 작업에 맡깁니다. 한 번에 여러 항목을 할 수 있으면 여러 개를 진행합니다.
  - 서로 독립적인 항목은 항목별 브랜치·PR로 나눕니다.
  - 작고 관련된 항목은 한 PR로 묶어도 됩니다.
- 항목마다 테스트를 추가합니다. 테스트는 `scripts/quiet.sh`로 돌려 요약만 봅니다(전체 로그는 `target/agent-logs/`).
  - 엔진(`vendor/ironcalc_base`): `bash scripts/quiet.sh test-vendored bash scripts/test-vendored.sh [필터]`
  - 앱 코어: `bash scripts/quiet.sh test-core cargo test -q -p cellx-core`
  - DB 연결: `bash scripts/quiet.sh test-connect cargo test -q -p cellx-connect`
  - 화면: `apps/desktop`에서 `bash ../../scripts/quiet.sh tsc npx tsc --noEmit -p .`와 `bash ../../scripts/quiet.sh vitest npx vitest run`
- 같은 PR에서 백로그 항목을 `[x]`와 PR 번호로 체크합니다.
- 토큰을 아끼는 습관: 저장소 루트의 `AGENTS.md`(Claude는 `CLAUDE.md`로 불러옴)를 따릅니다. 요점은 다음과 같습니다.
  - 파일 전체를 읽지 않고 `grep -n`으로 위치를 찾은 뒤 필요한 줄만 봅니다. `i18n.ts`, `App.tsx`, 잠금 파일은 통째로 읽지 않습니다.
  - 백로그는 할 일만 봅니다: `grep -n '^- \[ \]' docs/backlog.md`. 설계 문서는 제목 목록을 본 뒤 해당 절만 읽습니다.
  - 실패한 테스트는 다시 돌리지 말고 남은 로그에서 `grep -n`으로 찾습니다. 호환성은 `scripts/compat-diff.sh`의 요약만 봅니다.
  - context-mode가 있으면 20줄이 넘는 출력의 집계·검색은 `ctx_execute`로 하고 답만 출력합니다.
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
- 아직 릴리스하지 않습니다(2026-12-04 사용자 결정). 사용자가 다시 요청하기 전에는 태그를 만들거나 올리지 않고, Release를 만들거나 공개하지 않으며, 새 태그·공개를 제안하지 않습니다.
- 사용자에게 한국어(존댓말)로 짧게 보고합니다(SendUserMessage). 내용: 머지한 PR, 호환성 변화, 확인이 필요한 것.
- 실행은 3시간마다 반복되는 예약 작업 'CellX 자동 개발 (반복)'(0·3·6…21시 37분 UTC)이 엽니다. 사용량 절약을 위해 개발과 머지가 끝나면 같은 세션에서 이어 하지 않고 끝냅니다. 실행 중에는 예약 작업을 만들거나 바꾸지 않습니다(예약 실행 안에서는 사용자 승인이 필요해 거부됩니다).
- 개발 없이 끝난 실행(계속 `busy`, 할 일 없음)은 보고하지 않습니다.
- 반복 예약이 없거나 꺼져 있으면(`list_triggers`로 확인) 보고에 적어 사용자에게 알립니다.
