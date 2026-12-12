# 설계: 자동 보고서 (`cellx run`)

상태: 설계. 백로그 '확장'의 자동 보고서 항목과 그 하위 단계가 이 문서를 따릅니다.

## 1. 목표

- 매일·매주 손으로 하던 일 — DB·REST에서 새 데이터 받기 → 데이터 정리 다시 실행 → 피벗·수식 재계산 → Excel·CSV로 보내기 — 을 **창 없이 한 번에** 실행합니다.
  - 예: 매일 07:00에 `매출.cellx`를 열어 PostgreSQL `orders`를 증분으로 새로 고치고, 정리 파이프라인 '주문 정리'를 실행해 `orders_clean`을 만들고, 요약 시트의 피벗을 새로 고친 뒤 `보고서/매출_2026-12-07.xlsx`(일반 시트)와 `보고서/orders_clean.csv`를 씁니다. 실패하면 다음에 앱을 열 때와 웹후크로 알립니다.
- 같은 정의를 세 곳에서 씁니다: 앱의 '지금 실행', 앱이 켜져 있을 때의 앱 안 예약, OS 작업 스케줄러가 부르는 명령줄 `CellX run`.
- 제품 방향(대용량 데이터 흐름의 마지막 '내보내기'까지 자동화)에 맞춘 기능입니다. 계산 규칙은 새로 만들지 않고 기존 새로 고침·정리·재계산·내보내기 코드를 그대로 부릅니다.

## 2. 범위와 제외

### 범위 (이번 설계의 단계들)
- 프로젝트 안의 **보고서 정의**(`reports.json`): 새로 고칠 연결, 실행할 정리 파이프라인과 결과 표, 품질 규칙 처리, 출력 목록(통합 문서 xlsx, 데이터 시트 CSV·xlsx·Parquet, 일반 시트 CSV), 경로 틀(`{date}` 등), 덮어쓰기 방식, 실패 처리, 예약.
- 실행기: 단계 순서, 시간 제한·취소, 결과 파일을 임시 파일로 다 쓴 뒤 한꺼번에 바꾸기, 프로젝트 다시 저장, 소유자 파일(잠금), 실행 기록, 종료 코드.
- 명령줄: 개발용 `cellx run`과 배포되는 앱 실행 파일의 `run` 인수(창을 띄우지 않음). `--dry-run`(자격 증명·경로 점검만).
- 창 없이 실행할 때의 자격 증명: 앱과 같은 OS 자격 증명 저장소, 서버용 환경 변수(출처 고정), 대화형 입력 없음.
- 앱 안 예약(매일·매주, 시각 여러 개), 이 PC에서 켠 예약만 실행, 놓친 실행 처리, 연속 인증 실패 시 예약 멈춤.
- OS 작업 스케줄러 등록 안내: Windows 작업 스케줄러(`schtasks` 명령·XML), macOS `launchd` plist, Linux systemd 사용자 타이머·crontab 문구를 만들어 복사·저장.
- 실패 알림: 실행 기록, 다음 실행 때 앱 배너, OS 알림(앱 안 예약), 웹후크(Slack·Teams·일반 JSON).

### 제외 (이유)
- **앱이 OS 스케줄러에 직접 등록**: 권한(관리자·"로그온 여부와 관계없이 실행"의 Windows 암호 입력)과 서명·경로 문제가 커서 이번에는 문구 생성·복사까지만 합니다('사용자 확인 필요').
- **메일 알림**: SMTP 계정이나 외부 발송 서비스가 필요합니다('사용자 확인 필요'). 웹후크로 Slack·Teams·사내 메일 게이트웨이에 보낼 수 있습니다.
- **서버·클라우드 실행 서비스**: 이 설계는 사용자 PC(또는 사용자가 관리하는 서버)에서 실행 파일을 부르는 것까지입니다.
- **오래된 출력 파일 자동 삭제**(`최근 N개만`): 사용자 파일을 지우는 기능은 위험이 커서 넣지 않습니다.
- **PDF·인쇄, 지표 카드(대시보드) 이미지**: 화면 렌더러가 필요해 창 없는 실행과 맞지 않습니다.
- **명령줄로 비밀번호 넘기기**(`--password`): 프로세스 목록·셸 기록에 남으므로 받지 않습니다.
- 매시간·분 단위 예약: 연결마다 있는 기존 '자동 새로 고침 간격'(`refresh_minutes`)이 그 역할을 합니다. 보고서 예약은 매일·매주만.

## 3. Excel 대응과 근거

| Excel | CellX | 근거 |
| --- | --- | --- |
| 데이터 → 모두 새로 고침(`Workbook.RefreshAll`) | 실행의 '새로 고침' 단계(연결 목록 순서) | 기존 `refresh_data_connector` |
| 연결 속성 '파일을 열 때 데이터 새로 고침'·'N분마다 새로 고침' (`xl/connections.xml`의 `refreshOnLoad`·`interval`) | 연결의 `refresh_minutes`(기존), 보고서 예약(새) | ECMA-376 Part 1 §18.13 `connection` 요소 |
| 연결 속성 '암호 저장'(`savePassword`, 연결 문자열에 평문으로 남을 수 있음) | 비밀번호는 OS 자격 증명 저장소에만, 프로젝트에는 키(`credential_ref`)만 | 기존 `connector_commands.rs` |
| VBA `Application.OnTime`(Excel이 켜져 있을 때 정한 시각에 매크로 실행) | 앱 안 예약 | — |
| 작업 스케줄러 + VBA/PowerShell 자동화, Power Automate·Office Scripts(OneDrive 파일만) | OS 스케줄러 + `CellX run` | — |
| Power BI 예약 새로 고침: 실패 시 소유자에게 메일, 연속 실패하면 예약을 끔 | 실행 기록·배너·웹후크, 연속 인증 실패 시 앱 안 예약 멈춤 | Microsoft Power BI 문서(이 환경에서 다시 확인하지 못함) |
| 다른 이름으로 저장 → CSV UTF-8: 활성 시트 하나를 **표시 형식이 적용된 텍스트**로 | 일반 시트 CSV 출력: 시트 하나, 표시 값, UTF-8 BOM 기본 | Excel 동작(이 환경에서 다시 확인하지 못함) |
| 소유자 파일 `~$통합문서.xlsx`(다른 사람이 열고 있음 표시) | 프로젝트 소유자 파일 `~$이름.cellx`와 OS 파일 잠금 | — |

- Excel 자체에는 창 없는 실행 명령이 없습니다. 그래서 '같은 결과'의 기준은 **앱에서 같은 단계를 손으로 했을 때의 결과**이며, 실행기는 앱의 코드 경로를 그대로 부릅니다(4절 1단계에서 코드를 옮기는 이유).
- 통합 문서 출력은 지금의 'xlsx로 저장'과 같습니다: 데이터 시트 함수(브리지) 결과는 값으로 넣고, 피벗·모델 피벗은 결과 값으로 씁니다(`Workbook::save_xlsx`, 데이터 모델 설계 4절).

### 현재 코드에서 확인한 것
- **새로 고침 코드가 앱(Tauri) 크레이트 안에 있습니다.** 파일·REST·DB 새로 고침, 증분 새로 고침(`refresh_db_incrementally`), 열 구조 변경 감지(`SCHEMA_DRIFT`), 자격 증명(`keyring`, 서비스 `com.cellx.desktop.remote-connector`, 출처 고정 `StoredToken { origin, token }`)이 모두 `apps/desktop/src-tauri/src/connector_commands.rs`에 있어 명령줄에서 부를 수 없습니다 → 1단계에서 공용 크레이트로 옮깁니다.
- 정리 파이프라인(`SavedPipeline`)에는 **결과 표 이름이 없습니다**. 결과 표는 실행할 때 고르며, 증분 실행한 적이 있으면 `incremental_output_table`, 실행 기록이 있으면 `SavedTransformRun.output_table`에만 남습니다 → 보고서 정의가 (파이프라인, 결과 표, 증분 여부)를 직접 가집니다.
- 피벗은 `recalc()`로 다시 계산되지 않고 `refresh_pivots()`를 따로 불러야 합니다. 브리지(데이터 시트 함수)는 `recalc()`가 다시 계산합니다.
- 데이터 시트 내보내기(`DataStore::export_view`)는 CSV(인코딩 선택)·Parquet·xlsx(1,048,575행씩 시트 분할)를 쓰고, xlsx는 같은 폴더 임시 파일에 쓴 뒤 바꿉니다(`replace_export_file`, Windows에서는 백업 후 교체). **일반 시트를 CSV로 쓰는 기능은 없습니다.**
- `.cellx` 저장은 `이름.cellx-tmp`에 쓴 뒤 `rename`합니다. 열 때 `data.duckdb`를 임시 작업 폴더로 풀어 씁니다(`new_work_dir`, 실행 뒤 지우지 않음).
- 명령줄 `cellx`(`crates/cellx-cli`)는 개발·측정 도구이며 릴리스에 들어가지 않습니다. 앱 실행 파일은 첫 인수를 열 파일로 받습니다(`main.rs`), Windows 릴리스는 GUI 서브시스템(`windows_subsystem = "windows"`)이라 콘솔이 없습니다.
- 앱 안 자동 새로 고침은 화면(`App.tsx`)의 1분 타이머가 연결별 `refresh_minutes`를 보고 부릅니다.
- 자동 복구(`recovery.rs`)가 이미 `File::try_lock`으로 세션 잠금 파일을 씁니다 — 소유자 파일도 같은 방식으로 만듭니다.

## 4. 창 없이 실행할 때의 판단

### 4.1 자격 증명
- **찾는 순서**: ① OS 자격 증명 저장소(앱과 같은 서비스 이름·키, 저장된 출처와 연결 주소의 출처가 같을 때만) ② 환경 변수 `CELLX_SECRET_<키>`와 `CELLX_SECRET_<키>_ORIGIN`(키는 `credential_ref`를 대문자로, 영숫자 밖은 `_`). 환경 변수도 **출처가 같아야** 씁니다 — 공유받은 프로젝트의 주소만 바꿔 토큰을 다른 곳으로 보내게 하는 것을 막는 기존 규칙과 같습니다.
- 대화형 입력은 하지 않습니다(작업 스케줄러에는 입력할 사람이 없음). 없으면 그 연결은 '자격 증명 없음'으로 실패하고 종료 코드 4, 안내: "앱에서 이 연결을 열어 비밀번호를 다시 저장하거나 환경 변수를 설정하세요".
- 토큰은 HTTPS(또는 이 PC의 localhost)로만, 다음 페이지가 다른 출처면 보내지 않음 — 기존 REST 규칙 그대로.
- 비밀번호·토큰·웹후크 주소는 프로젝트, 보고서 정의, 실행 기록, 로그, 명령줄 어디에도 쓰지 않습니다. 오류 문구에는 주소(비밀번호 없는 형태)만 넣습니다.
- 서버의 인증 거부(HTTP 401·403, DB 인증 오류)는 '인증 실패'로 따로 분류합니다. 앱 안 예약은 같은 보고서가 **인증 실패로 2번 연속** 끝나면 예약을 멈추고 알립니다(잘못된 비밀번호로 계속 접속해 DB 계정이 잠기는 것을 막음).
- OS별 주의(문서에 씀):
  - Windows: 작업을 같은 사용자로 등록해야 자격 증명 관리자를 읽습니다. '로그온 여부와 관계없이 실행'은 암호를 저장하는 방식이어야 하고, '암호 저장 안 함'(S4U)은 자격 증명 관리자를 못 씁니다(확인하지 못함, 9절).
  - macOS: 키체인 항목은 앱이 만들었으므로 **앱 실행 파일 자체**(`CellX.app/Contents/MacOS/CellX run …`)를 불러야 접근 허용 창이 뜨지 않습니다. 그래서 사용자용 명령은 별도 `cellx` 바이너리가 아니라 앱 실행 파일의 `run` 인수입니다. 서명되지 않은 빌드는 업데이트 뒤 허용을 다시 물을 수 있습니다.
  - Linux: Secret Service(D-Bus, 로그인 키링)는 cron에서 보통 쓸 수 없으므로 systemd 사용자 타이머(로그인 세션) 또는 환경 변수를 안내합니다. 환경 변수 파일은 권한 600을 권합니다.

### 4.2 덮어쓰기
- **출력 경로**: 상대 경로는 프로젝트 파일이 있는 폴더 기준. 틀: `{date}`(2026-12-07), `{time}`(0700), `{yyyy}` `{mm}` `{dd}` `{weekday}`(mon…), `{report}`, `{project}`. 실행 시작 시각(로컬 시간) 하나로 모든 출력에 같은 값을 씁니다.
- **덮어쓰기 방식**(출력마다): `replace`(기본, 기존 파일을 바꿈), `keep`(이미 있으면 그 출력 실패 — 날짜 틀과 함께 쓰는 용도), `number`(`이름 (2).xlsx`처럼 새 이름).
- **한꺼번에 바꾸기**: 모든 출력을 대상 폴더의 숨은 임시 파일(`.이름.cellx-run-<pid>-<n>.xlsx`)에 먼저 쓰고, 하나라도 실패하면 임시 파일을 지우고 **기존 파일은 하나도 바꾸지 않습니다**. 모두 성공하면 차례로 바꿉니다(`replace_export_file` 재사용). 바꾸는 도중의 실패(예: Excel이 그 파일을 열고 있음)는 1초 간격 3번 다시 시도한 뒤 '일부 실패'로 기록합니다 — 여러 파일을 원자적으로 바꾸는 방법은 OS에 없으므로 이 상태는 기록으로 알립니다.
- **거부하는 경로**: 프로젝트 파일 자신, 연결의 원본 파일, 확장자가 형식과 다른 경로(`.csv`에 xlsx 형식 등), 같은 실행의 두 출력이 같은 경로.
- **프로젝트 다시 저장**(`save_project`, 기본 켬): 새로 고친 데이터와 증분 기준점(DB 증분 키, 파이프라인 `last_incremental_source_rid`)을 남겨 다음 실행이 증분으로 동작하게 합니다. 저장은 기존 `.cellx-tmp` → `rename`.
- **동시 실행·앱과의 충돌**: 프로젝트 옆에 소유자 파일 `~$이름.cellx`(사용자·컴퓨터·프로세스·시각)를 만들고 `try_lock`으로 잡습니다. 앱도 프로젝트를 열 때 같은 파일을 잡습니다(3단계).
  - 다른 실행이 잡고 있으면: 바로 끝냄(종료 코드 3, 기록 '건너뜀').
  - 앱이 열고 있으면: 기본 `--if-open=readonly` — 프로젝트를 복사해 열어 실행하고 출력은 쓰되 **프로젝트는 저장하지 않습니다**(증분 기준점도 저장 안 됨, 기록에 이유). `--if-open=skip`은 종료 코드 3.
  - 잠금이 풀린 소유자 파일(프로세스가 죽음)은 무시하고 새로 씁니다.
  - 구현(2단계): 실행은 소유자 파일에 **배타 잠금**, 앱은 **공유 잠금**을 겁니다. 실행이 배타 잠금을 못 잡을 때 공유 잠금이 되면 '앱이 열고 있음', 공유 잠금도 안 되면 '다른 실행'으로 구분합니다(Windows에서는 잠긴 파일 내용을 읽을 수 없어 내용으로 구분하지 않음). 앱 쪽 잡기(`lock::hold_for_app`)는 3단계에서 앱에 붙입니다.
- 실행이 만든 임시 작업 폴더(`data.duckdb`)는 끝날 때 지웁니다.

### 4.3 실패 처리
- 단계 순서: ① 연결 새로 고침 ② 정리 파이프라인 ③ 품질 규칙 ④ 피벗 새로 고침 + 재계산 ⑤ 출력을 임시 파일로 ⑥ 프로젝트 저장 ⑦ 출력 바꾸기 ⑧ 기록·알림. ⑥이 실패하면 ⑦을 하지 않습니다(출력과 프로젝트가 어긋나지 않게).
- 새로 고침 실패: 기본 `on_refresh_error = fail` — 오래된 데이터로 보고서를 내지 않고 멈춥니다. `continue`면 이전 데이터로 계속하고 상태는 '경고'.
- 열 구조 변경(`SCHEMA_DRIFT`): 창 없이 실행할 때는 **절대 자동으로 받아들이지 않습니다**(정리 단계·피벗이 깨질 수 있음). 실패로 기록하고 앱에서 확인하도록 안내.
- 정리 파이프라인 실패·품질 규칙: 파이프라인 실패는 항상 멈춤. 품질 규칙은 `quality = ignore | warn | fail`(기본 warn, 위반 행 수만 기록).
- 재계산 오류값(`#REF!` 등)은 실패로 보지 않습니다(손으로 할 때와 같음). 피벗 새로 고침 오류는 실패.
- 시간 제한: `--timeout`(기본 2시간). 넘으면 DB 질의 취소(`cellx_connect::Cancel`)와 DuckDB 중단(`interrupt_handle`)을 걸고 종료 코드 5.
- **종료 코드**: 0 성공(경고 포함), 1 단계 실패, 2 인수·보고서 정의·프로젝트 열기 오류, 3 바쁨(다른 실행·앱이 열고 있고 skip), 4 자격 증명 없음·인증 실패, 5 시간 초과·취소. 작업 스케줄러의 '마지막 실행 결과'·`systemctl status`에서 보입니다.

## 5. 예약과 알림

### 5.1 앱 안 예약
- 보고서 정의의 `schedule`: `daily` 또는 `weekly`(요일 여러 개), 시각 여러 개(`"07:00"`), PC의 로컬 시간.
- **이 PC에서 켠 예약만 실행**: 프로젝트 파일에 예약이 들어 있어도, 공유받은 프로젝트를 열었다고 파일을 덮어쓰거나 웹후크를 부르면 안 됩니다. 켠 예약은 앱 설정(`앱 데이터/schedules.json`: 프로젝트 경로, 보고서 id, 정의 해시)에 따로 두고, 정의가 다른 곳에서 바뀌면(해시 불일치) 다시 확인을 받습니다.
- 앱이 켜져 있는 동안 30초마다 확인합니다. 지금 열린 프로젝트의 보고서는 **앱 안에서**(열린 통합 문서에 손으로 한 것처럼, 결과는 '저장 안 한 변경'), 다른 프로젝트의 보고서는 자기 실행 파일을 `run --trigger app-schedule`로 띄워 실행합니다.
- 놓친 실행(앱이 꺼져 있었거나 PC가 잠들어 있었음): 기본은 건너뛰고 기록에 '놓침'. `catch_up`이 켜져 있으면 앱을 켰을 때 그날 가장 최근 놓친 것 한 번만 실행.
- 서머타임: 없는 시각(02:30이 건너뛰어진 날)은 그다음 유효한 시각에, 두 번 있는 시각은 한 번만. 한국 표준시에는 해당 없음.
- 6단계 구현 메모: 시각 계산·놓친 실행·`schedules.json`·인증 실패 정지는 `cellx-run`의 `schedule.rs`(시간대를 인수로 받아 서머타임을 `chrono-tz`로 시험), 타이머·실행·알림은 앱의 `schedule_commands.rs`. '정한 시각에 시작'은 2분 안(`GRACE_MS`), 그보다 늦게 발견한 시각은 놓침. 놓친 시각은 보고서마다 한 줄(`missed`, 최근 31일까지 세고 5개까지 적음). 앱의 대화 상자에서 정의를 고치면 켜 둔 예약의 해시를 따라 바꾸고(이 PC의 사람이 고친 것), 다른 곳에서 바뀐 정의는 `paused: changed`로 멈춥니다. 인증 실패 정지는 종료 코드 4가 연속 2번(건너뜀 3은 세지 않음, 다른 결과는 0으로). 앱 창이 여럿이면 `schedules.lock`을 잡은 하나만 실행합니다. OS 알림은 실패·부분 성공·정지 때만(놓침은 기록과 배너만).
- 앱 안 예약과 OS 작업 스케줄러를 같은 보고서에 같이 켜면, 열린 프로젝트는 앱 안 실행이 소유자 파일을 잡지 않으므로 두 번 돌 수 있습니다(위 '두 번 돌지 않음'은 동시에 시작한 경우만). 하나만 켜도록 안내합니다.
- 창을 닫으면 앱이 끝나므로 예약도 멈춥니다. 앱이 꺼져 있어도 돌리려면 OS 스케줄러(5.2)를 씁니다. 두 방식을 같이 켜도 소유자 파일 때문에 같은 시각에 두 번 돌지 않습니다.

### 5.2 OS 작업 스케줄러 등록 안내
보고서 대화 상자의 '작업 스케줄러에 등록…'이 그 PC의 실행 파일 경로·프로젝트 경로·예약으로 문구를 만들어 복사·파일 저장만 합니다.
- Windows: `schtasks /Create /TN "CellX\매출 보고서" /SC WEEKLY /D MON,TUE,WED,THU,FRI /ST 07:00 /TR "\"C:\Program Files\CellX\CellX.exe\" run \"D:\보고서\매출.cellx\" --trigger os-schedule"`. '놓친 작업은 가능한 한 빨리 실행'(`StartWhenAvailable`)은 `schtasks` 인수가 없어 XML(`/XML 파일`)로도 냅니다.
- macOS: `~/Library/LaunchAgents/com.card1001.cellx.report.<id>.plist`(`ProgramArguments`, `StartCalendarInterval`; 잠자기 중 놓친 실행은 깨어날 때 한 번 실행), `launchctl bootstrap gui/$(id -u) …` 안내.
- Linux: systemd 사용자 서비스·타이머(`OnCalendar=Mon..Fri 07:00`, `Persistent=true`)와 crontab 한 줄(놓친 실행 없음, 키링 주의).
- '등록 점검' 버튼: 같은 명령에 `--dry-run`을 붙여 실행해 자격 증명·출력 폴더 쓰기 권한·파이프라인 참조를 미리 확인합니다.

### 5.3 실행 기록과 알림
- 기록: 앱 데이터 폴더(`com.card1001.cellx`, `CELLX_DATA_DIR`로 바꿀 수 있음)의 `runs/<프로젝트 키>/<보고서 id>.jsonl`(한 줄에 한 실행). 프로젝트 키는 프로젝트 전체 경로의 SHA-256 앞 16자리입니다 — 보고서 id는 프로젝트 안에서만 고유해 두 프로젝트의 `daily`가 섞이지 않게 2단계에서 정했습니다(프로젝트를 옮기면 기록이 이어지지 않음). 실패해도, 프로젝트를 저장하지 못해도 남습니다(`--dry-run`은 남기지 않음). 보고서마다 최근 200개만 유지.
- 기록에 넣는 것: 실행 id, 보고서 id·이름, 프로젝트 경로, 실행 계기(`manual`·`app-schedule`·`os-schedule`·`cli`), 시작·끝 시각, 상태(`succeeded`·`warning`·`failed`·`partial`·`skipped`·`missed`), 단계별(종류, 대상, 상태, 행 수, 걸린 시간, 오류 문구), 출력별(경로, 크기), 프로젝트 저장 여부와 이유. **데이터 값은 넣지 않습니다.**
- 알림: ① 앱을 켜거나 그 프로젝트를 열 때 마지막 실행이 실패면 배너 ② 앱 안 예약의 실패는 OS 알림(`tauri-plugin-notification`) ③ 웹후크(보고서별, 실패만 또는 항상): Slack(`{"text":…}`)·Teams(메시지 카드)·일반 JSON. 주소는 OS 자격 증명 저장소에 출처를 고정해 두고, 본문에는 보고서 이름·상태·실패 단계·오류 문구·컴퓨터 이름만. HTTPS만, 10초 제한, 한 번 다시 시도. 웹후크 실패는 실행 상태를 바꾸지 않고 기록에만.
- `--log <파일>`: 사람이 읽는 단계별 로그. Windows GUI 실행 파일은 콘솔이 없으므로 부모 콘솔이 있으면 붙고(`AttachConsole`), 없으면 표준 출력 대신 이 로그와 기록만 씁니다. `--json`은 끝날 때 기록 한 줄을 표준 출력에.

## 6. 데이터 구조

### 6.1 보고서 정의 (`crates/cellx-core/src/report.rs`, 새 모듈 — 직렬화·검증만, 네트워크 없음)
```rust
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ReportSpec {
    pub id: String,                       // 프로젝트 안에서 고유, 기록 파일 이름
    pub name: String,
    #[serde(default)]
    pub refresh: RefreshPlan,             // 기본 All
    #[serde(default)]
    pub on_refresh_error: OnError,        // Fail(기본) | Continue
    #[serde(default)]
    pub pipelines: Vec<PipelineRun>,      // 적힌 순서가 아니라 의존 순서로 실행
    #[serde(default)]
    pub quality: QualityPolicy,           // Ignore | Warn(기본) | Fail
    #[serde(default = "yes")]
    pub refresh_pivots: bool,
    pub outputs: Vec<ReportOutput>,
    #[serde(default = "yes")]
    pub save_project: bool,
    #[serde(default)]
    pub schedule: Option<Schedule>,
    #[serde(default)]
    pub notify: Notify,                   // 웹후크 종류·조건, 주소 자체는 OS 저장소(webhook_ref)
}

pub enum RefreshPlan { All, None, Only { connectors: Vec<String> } }   // 연결 id

pub struct PipelineRun {
    pub pipeline_id: String,
    pub output_table: String,
    #[serde(default)]
    pub incremental: bool,   // 기준점이 없거나 원본이 바뀌었으면 기존 규칙대로 전체 다시 만듦
}

#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReportOutput {
    /// 일반 시트를 xlsx로 (지금의 'xlsx로 저장'과 같음). sheets가 있으면 그 시트만.
    /// data_sheets가 true면 모든 데이터 시트를 값만 탭으로 덧붙임(기본 false).
    Workbook { path: String, #[serde(default)] sheets: Option<Vec<String>>, #[serde(default)] overwrite: Overwrite, #[serde(default)] data_sheets: bool },
    /// 데이터 시트 전체(필터 없음, _rid 순서).
    DataSheet { table: String, path: String, format: DataFormat /* Csv | Xlsx | Parquet */,
                #[serde(default)] encoding: Option<String>, #[serde(default)] overwrite: Overwrite },
    /// 일반 시트 하나를 표시 값 CSV로 (Excel 'CSV UTF-8').
    SheetCsv { sheet: String, path: String, #[serde(default)] encoding: Option<String>, #[serde(default)] overwrite: Overwrite },
}

pub enum Overwrite { Replace /* 기본 */, Keep, Number }

pub struct Schedule {
    pub repeat: Repeat,          // Daily | Weekly { days: Vec<Weekday> }
    pub times: Vec<String>,      // "HH:MM", 로컬 시간, 1~24개
    #[serde(default)]
    pub catch_up: bool,
}
```
- `validate(&self, wb, pipelines, connectors) -> Vec<SpecProblem>`: 없는 연결·파이프라인·표·시트, 결과 표 이름 규칙(`is_valid_table_name`), 파이프라인 순환(A의 결과가 B의 원본이고 B의 결과가 A의 원본), 같은 결과 표를 두 파이프라인이 씀, 경로 규칙(4.2), 시각 형식. 문제는 저장은 하되 실행 전에 종료 코드 2로 막습니다(데이터 모델 관계 상태와 같은 방식).
- `expand_path(template, now, report, project_dir) -> PathBuf`: 틀 치환. 알 수 없는 `{…}`는 오류.
- `spec_hash()`: 예약 활성화 확인용(정렬된 JSON의 SHA-256).
- 파이프라인 의존 순서: `source_table`이 다른 `PipelineRun`의 `output_table`이면 그 뒤에. 위상 정렬, 동률은 적힌 순서.
- 보고서 정의를 만들 때 화면은 파이프라인별 결과 표 기본값을 마지막 성공 실행(`SavedTransformRun.output_table`)에서 채웁니다.

### 6.2 프로젝트 파일 (`project.rs`)
- `reports.json`: `Vec<ReportSpec>`. 없으면 빈 목록. 예전 CellX는 모르는 항목을 무시하고 열리므로 `format_version`은 올리지 않습니다(다만 예전 CellX로 저장하면 보고서 정의가 빠짐 — 파이프라인·연결이 생길 때와 같은 처리).
- 저장·열기 함수가 늘어나는 것(`save_project_with_execution_history` 등)을 멈추고 `ProjectAssets { pipelines, connectors, transform_runs, reports }` 하나로 묶은 `save_project_assets`·`open_project_assets`를 둡니다. 기존 함수는 이것을 부르는 얇은 함수로 남깁니다.

### 6.3 실행기 (`crates/cellx-run`, 새 크레이트)
- 통합 문서 출력의 `data_sheets`(기본 꺼짐, 보고서 창의 '데이터 시트도 탭으로 넣기'): IronCalc가 쓴 xlsx의 부분은 그대로 복사하고, 데이터 시트마다 `xl/worksheets/sheetN.xml`을 행을 흘려 써서 덧붙인 뒤 `workbook.xml`·`workbook.xml.rels`·`[Content_Types].xml`에 탭을 더하고, `styles.xml`에 날짜·날짜 시간·굵은 머리글 서식을 더해 그 번호로 씁니다(`data/xlsx_export.rs`). 데이터 시트는 이름순, 필터·정렬 없이 행 순서대로, 값만 들어가며 1,048,575행마다 `이름 (2)`…로 나뉩니다. 일반 시트와 이름이 겹치면 다음 번호를 씁니다. 스트림 쓰기의 메모리는 행 수와 무관합니다(#212, `docs/benchmarks.md`).
- 2-1단계 구현 메모: 통합 문서 출력의 `sheets`는 xlsx 바이트로 만든 사본에서 나머지 시트를 지워 씁니다(`cellx-core`의 `sheet_pick`). 빠진 시트를 참조하는 수식은 값으로 바꿉니다(Excel처럼 외부 링크를 만들지 않음). 앱 안 실행(열린 `Workbook`에 단계 함수 부르기)은 5단계에서 `runner`의 단계를 나눠 붙입니다.
```text
cellx-run
├── credentials.rs   OS 저장소 + 환경 변수, 출처 고정 (connector_commands.rs에서 옮김)
├── refresh.rs       파일·REST·DB 새로 고침, 증분, SCHEMA_DRIFT (옮김; Tauri 명령은 얇은 포장만)
├── runner.rs        run(project, report, options) -> RunRecord
├── lock.rs          소유자 파일 ~$이름.cellx
├── history.rs       runs/<id>.jsonl 읽기·쓰기·자르기
├── schedule.rs      다음 실행 시각, 놓친 실행 (chrono Local)
├── webhook.rs       Slack·Teams·JSON
└── os_task.rs       schtasks·XML·launchd·systemd·crontab 문구
```
- 의존: `cellx-core`, `cellx-connect`, `reqwest`, `keyring`, `tokio`. 앱(`apps/desktop/src-tauri`)과 `cellx-cli`가 이 크레이트를 씁니다. `cellx-core`에는 네트워크 의존을 넣지 않습니다.
```rust
pub struct RunOptions {
    pub report: Option<String>,        // 이름 또는 id; 보고서가 하나면 생략 가능
    pub save: Option<bool>,            // --no-save
    pub out_dir: Option<PathBuf>,      // 상대 출력 경로의 기준을 바꿈
    pub if_open: IfOpen,               // ReadOnly(기본) | Skip
    pub dry_run: bool,
    pub timeout: Duration,
    pub trigger: Trigger,
    pub cancel: Arc<AtomicBool>,
}
pub struct RunRecord { /* 5.3의 필드, Serialize */ pub exit_code: i32, .. }
pub enum StepError { Credential(String), Auth(String), SchemaDrift(String), Failed(String), Timeout }
```
- 앱 안 실행은 같은 `runner`의 단계 함수를 열린 `Workbook`에 대해 부르고(파일 열기·저장·잠금 단계만 빠짐), 출력·기록 코드는 공유합니다.

### 6.4 명령줄
```text
CellX run <프로젝트.cellx> [--report 이름] [--no-save] [--out-dir 폴더]
          [--if-open readonly|skip] [--timeout 2h] [--dry-run] [--json] [--log 파일]
          [--trigger cli|os-schedule|app-schedule]
cellx run …    (개발용 cellx-cli, 같은 인수)
```
- 앱 `main.rs`는 첫 인수가 `run`이면 Tauri를 시작하지 않고 `cellx_run::cli_main`으로 갑니다(`run`이라는 이름의 파일을 열려면 `./run`).

### 6.5 화면 (`apps/desktop`)
- 데이터 탭 '자동 보고서' 대화 상자: 보고서 목록, 단계(연결·파이프라인·품질·피벗 체크), 출력 표(종류·대상·경로 틀·미리 보기 경로·덮어쓰기), 실패 처리, '지금 실행'(진행률·취소), 실행 기록(최근 실행, 단계별 오류 펼치기), 예약(매일/매주·요일·시각, '이 PC에서 켜기'), '작업 스케줄러에 등록…', 웹후크.
- `api.ts`에 `ReportSpec`·`RunRecord` 타입과 명령.

## 7. 단계별 PR
1. (opus) **새로 고침·자격 증명 코드를 `crates/cellx-run`으로 옮기기**: `connector_commands.rs`의 파일·REST·DB 새로 고침, 증분, `SCHEMA_DRIFT`, `keyring` 접근과 출처 고정을 앱 상태(`AppState`)와 분리된 함수(`&mut Workbook`·`&mut SavedConnector`를 받음)로 옮기고 Tauri 명령은 포장만. 동작 변화 없음, 기존 테스트 이동. 환경 변수 자격 증명(출처 고정)과 인증 실패 분류 추가.
2. (opus) **보고서 정의와 실행기**: `report.rs`(정의·검증·경로 틀·의존 순서·해시), `reports.json`과 `ProjectAssets`, `runner.rs`(단계 순서, 품질 정책, 피벗 새로 고침, 임시 출력 후 한꺼번에 바꾸기, 프로젝트 저장, 작업 폴더 정리, 시간 제한·취소), `lock.rs`, `history.rs`, 종료 코드. 테스트: 로컬 파일 연결과 localhost REST 서버로 전체 실행, 실패 시 기존 출력이 그대로인지, 증분 기준점이 저장되는지, 잠금 충돌.
3. **`run` 명령**: `cellx-cli`의 `run` 하위 명령, 앱 실행 파일의 `run` 인수(창 없음, Windows 부모 콘솔 붙기, `--log`), `--dry-run`·`--json`, 앱이 프로젝트를 열 때 소유자 파일 잡기. CLI 통합 테스트(데모 프로젝트), 기능 문서.
4. **일반 시트 CSV 출력**: 시트 하나를 표시 값(서식 적용 텍스트)으로, UTF-8 BOM 기본·인코딩 선택, 병합 셀은 왼쪽 위 값, 수식은 값. 화면의 '내보내기'에도 'CSV(현재 시트)' 추가.
5. **보고서 대화 상자**: 6.5의 목록·단계·출력·실패 처리·'지금 실행'(앱 안 실행)·실행 기록, 프로젝트 열 때 마지막 실패 배너, 기능 문서.
6. (opus) **앱 안 예약**: `schedule.rs`(다음 시각, 요일, 서머타임, 놓친 실행), 이 PC 활성화(`schedules.json`, 정의 해시 확인), 30초 타이머, 열린 프로젝트는 앱 안·다른 프로젝트는 자식 프로세스, 연속 인증 실패 시 멈춤, OS 알림.
7. **OS 작업 스케줄러 등록 안내**: `os_task.rs` 문구 생성(Windows 명령·XML, launchd plist, systemd 타이머, crontab, 경로 따옴표 처리), 복사·저장, '등록 점검'(`--dry-run`), OS별 자격 증명 주의를 담은 문서.
8. **웹후크 실패 알림**: Slack·Teams·일반 JSON, 주소는 OS 저장소(출처 고정), 실패만/항상, 다시 시도 1번, 대화 상자 설정과 '시험 보내기'.
9. **벤치마크**: `cellx bench-scale`에 `run`(1천만 행 프로젝트: 파일 연결 새로 고침 → 정리 1단계 → 피벗 → xlsx·CSV 출력 → 저장) 추가, `docs/benchmarks.md`에 기록(목표는 8절).

## 8. 성능 목표
- 실행기 자체의 비용(프로젝트 열기·잠금·기록·작업 폴더 정리, 단계 제외): 작은 프로젝트에서 0.5초 이하, `--dry-run`은 네트워크 없이 1초 이하.
- 1천만 행 프로젝트의 전체 실행 시간 ≤ 같은 단계를 앱에서 손으로 했을 때의 합 × 1.1 + 프로젝트 저장 시간. 단계별 기준은 기존 측정(CSV 가져오기 3.8초, CSV 내보내기 5.8초, 데이터 시트 xlsx 내보내기 19.8초, `docs/benchmarks.md`).
- 프로젝트 열기·저장(데이터 파일 압축 풀기·압축)은 아직 잰 적이 없습니다. 9단계에서 1천만 행 프로젝트로 재서 기록하고, 저장이 실행 시간의 절반을 넘으면 압축 수준·저장 생략(`save_project: false` 권장 조건)을 따로 항목으로 올립니다.
- 메모리: 출력은 기존 스트림 쓰기를 그대로 쓰므로 행 수와 무관, 실행 최대 메모리 ≤ 앱에서 같은 단계를 할 때.
- 앱 안 예약: 정한 시각에서 1분 안에 시작, 기다리는 동안 CPU 사용 없음(30초 타이머 한 개).

## 9. 확인하지 못한 것
- Windows 작업 스케줄러에서 '로그온 여부와 관계없이 실행'(암호 저장)·S4U 각각으로 자격 증명 관리자 항목을 읽을 수 있는지. 문서상 S4U는 못 읽는 것으로 알고 있으나 직접 확인하지 못했습니다.
- macOS에서 `launchd` 사용자 에이전트가 앱 실행 파일을 `run`으로 부를 때 키체인 허용 창 없이 읽히는지(같은 서명이면 묻지 않는 것으로 알고 있음), 서명 없는 빌드에서의 동작.
- Linux systemd 사용자 타이머에서 Secret Service 키링이 잠금 해제된 상태인지(로그인 상태·배포판마다 다름).
- Windows GUI 서브시스템 실행 파일의 `AttachConsole` 출력이 작업 스케줄러·PowerShell에서 기대대로 보이는지.
- Excel 'CSV UTF-8' 저장의 세부(병합 셀, 숨긴 행·열, 표시 형식 중 색·`_` 공백 처리), Power BI 예약 새로 고침의 연속 실패 처리 — 이 환경에서 Microsoft 문서·Excel로 다시 확인하지 못했습니다. 4단계에서 확인할 수 있는 만큼 근거를 적습니다.

## 참고
- 기존 코드: `apps/desktop/src-tauri/src/connector_commands.rs`(새로 고침·자격 증명), `transform_jobs.rs`(정리 실행·증분 기준점), `crates/cellx-core/src/project.rs`(`.cellx`), `crates/cellx-core/src/data.rs` `export_view`·`data/xlsx_export.rs`(내보내기), `objects.rs` `refresh_pivots`, `recovery.rs`(파일 잠금).
- ECMA-376 Part 1 §18.13 (Connections: `refreshOnLoad`, `interval`, `savePassword`).
