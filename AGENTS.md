# 에이전트 작업 규칙

Claude Code, Codex 같은 코딩 에이전트가 이 저장소에서 일할 때 따르는 규칙입니다. Paseo로 띄운 에이전트와 터미널에서 직접 연 세션 모두 이 파일을 읽습니다(Claude Code는 `CLAUDE.md`가 이 파일을 불러옴). 목표는 결과는 그대로 두고 읽는 출력과 파일을 줄여 토큰을 아끼는 것입니다.

## 긴 명령은 요약만 보기

테스트·빌드·검사는 `scripts/quiet.sh`로 실행합니다. 전체 출력은 `target/agent-logs/<이름>.log`에 남고, 화면에는 요약(성공 시 `test result:` 같은 줄, 실패 시 오류 줄과 마지막 30줄)과 로그 경로만 나옵니다. 종료 코드는 원래 명령의 것입니다.

| 할 일 | 명령 (저장소 루트) |
| --- | --- |
| 앱 코어·CLI 테스트 | `bash scripts/quiet.sh test-core cargo test -q -p cellx-core -p cellx-cli` |
| DB 연결 테스트 | `bash scripts/quiet.sh test-connect cargo test -q -p cellx-connect` |
| 자동 실행 테스트 | `bash scripts/quiet.sh test-run cargo test -q -p cellx-run` |
| 데스크톱 앱 검사 | `bash scripts/quiet.sh check-tauri cargo check -p cellx-desktop --all-targets` |
| 계산 엔진(vendor) 테스트 | `bash scripts/quiet.sh test-vendored bash scripts/test-vendored.sh [필터]` |
| 화면 테스트 | `cd apps/desktop && bash ../../scripts/quiet.sh test-desktop pnpm test` |
| 화면 타입 검사·빌드 | `cd apps/desktop && bash ../../scripts/quiet.sh build-desktop pnpm build` |

- 실패하면 요약을 먼저 보고, 더 필요할 때만 로그에서 `grep -n`으로 찾아 해당 줄 근처만 읽습니다. 로그 전체를 출력하지 않습니다.
- 호환성 비교는 `scripts/compat-diff.sh`의 요약만 봅니다. 불일치 예시는 `CELLX_EXAMPLES`를 작게 둡니다.
- 같은 명령을 결과 확인만을 위해 다시 돌리지 않습니다. 남은 로그를 읽습니다.

## context-mode가 있으면

- 20줄이 넘는 출력에서 개수·합계·검색 결과를 얻을 때는 `ctx_execute`로 실행하고 답만 출력합니다(로그 분석, 큰 JSON, 테스트 결과 집계 등).
- 큰 파일은 `ctx_execute`의 `file` 매개변수로 넘겨 필요한 부분만 출력하거나, 이미 색인된 내용은 `ctx_search`로 찾습니다.
- Claude Code와 Codex 모두 context-mode 훅을 쓸 수 있습니다. 다만 Codex 훅은 `Bash`, `apply_patch`, context-mode 도구에만 걸리고 훅이 설치되지 않은 환경도 있으므로, 훅에 기대지 말고 위 규칙을 직접 지킵니다.

## 큰 파일은 필요한 부분만 읽기

파일 전체를 읽지 말고 `grep -n`으로 위치를 찾은 뒤 앞뒤 몇십 줄만 읽습니다. 특히 다음 파일은 통째로 읽지 않습니다.

| 파일 | 크기 | 읽는 법 |
| --- | --- | --- |
| `apps/desktop/src/i18n.ts` | 약 220 KB | 번역 키로 `grep -n` |
| `apps/desktop/src/App.tsx` | 약 5,600줄 | 함수·컴포넌트 이름으로 `grep -n` |
| `docs/backlog.md` | 약 230줄 | 할 일만: `grep -n '^- \[ \]' docs/backlog.md` |
| `docs/features.md`, `docs/benchmarks.md` | 250~300줄 | 제목 목록(`grep -n '^##'`)을 본 뒤 해당 절만 |
| `Cargo.lock`, `apps/desktop/pnpm-lock.yaml`, `vendor/` | 큼 | 특정 패키지 이름으로만 검색 |

## 빌드 시간

- Rust 빌드는 `docs/building.md`의 안내를 따릅니다. 첫 빌드는 DuckDB C++ 컴파일로 10~30분 걸리므로, 확인에 필요한 크레이트의 테스트·검사만 돌리고 전체 릴리스 빌드는 필요할 때만 합니다.

## 브랜치·커밋·PR

Paseo 밖에서 작업할 때도 같은 규칙을 씁니다(`paseo.json`의 `metadataGeneration`과 같음).

- 브랜치: 영문 소문자 `<type>/<짧은-설명>` (type: feat, fix, chore, docs, refactor, test)
- 커밋 메시지: 한글. 첫 줄은 무엇을 왜 바꿨는지 한 문장
- PR: 한글. 본문에 변경 요약, 실행한 테스트와 결과, 실행하지 못한 테스트와 그 사유
