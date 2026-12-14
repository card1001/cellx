# 개발 백로그

자동 개발은 위에서부터 체크되지 않은 항목을 하나 골라 PR로 진행합니다. 끝나면 `[x]`와 PR 번호를 적습니다.
비용이 드는 일(인증서 구매 등), 외부 계정·로그인이 필요한 일, 설계 판단이 필요한 일은 건너뛰고 사용자에게 묻습니다.
`(opus)` 표시 항목은 Opus 하위 작업이 개발하고, 나머지는 Sonnet이 개발합니다(`docs/auto-dev.md`의 '모델 나누기'). 백로그 작성과 표시는 Opus가 합니다.

## 제품 방향 (2026-12-03 사용자 결정)
- 중심: **Excel 호환 + 대용량 데이터**. Excel 파일·화면·수식은 그대로 쓰면서, 일반 시트로는 다룰 수 없는 1천만~1억 행 데이터(데이터 시트, DB 연결, 데이터 정리)를 다루는 도구. Excel의 모든 기능을 대체하는 것보다 이 조합을 우선합니다.
- 우선순위 (2026-12-12 사용자 결정): 앞으로는 **신규 기능·실사용 쪽을 우선**합니다. 대략 신규 기능 6~7 : 호환성 2~3 : 안정화·성능 나머지. 호환성은 드문 함수 정밀도보다 실무 파일에서 흔한 패턴(3차원 참조·이름 정의 등)을 먼저 보고, 새 기능마다 CI 호환성 비교로 회귀를 확인합니다. 새 항목을 찾을 때도 신규 기능 후보(대시보드 시트 탭·PDF/이미지 내보내기, 자동 보고서의 데이터 시트 탭, xlsx 데이터 모델 관계 읽기 등)와 `docs/field-test.md` 실사용 피드백을 먼저 봅니다.
- 순서: A(README 정리) → B(게이트 A 판정) → C(첫 릴리스와 실사용 피드백). 새 항목을 찾을 때도 대용량 데이터 흐름(가져오기 → 정리 → 집계 → Excel로 내보내기)의 불편과 성능을 우선합니다.

## 우선순위 높음
- [x] 번역 누락 자동 검사: JSX에 `tr()` 없이 남은 한국어 텍스트를 찾아 실패하는 테스트, 기존 누락 정리 (#55)
- [x] DB 쿼리 취소: 데이터베이스 연결 가져오기·새로 고침 중 취소 버튼 (PostgreSQL cancel, MySQL KILL QUERY, SQL Server attention) (#58)
- [x] TEXT 함수 서식 코드 보완: 통화 `[$£-809]`, 리터럴 안의 `[h]`, 조건 섹션 `[>10]`, `;;;` 텍스트 섹션 (Apache POI NumberFormat*Tests 기준) (#59)
- [x] 분수 서식 `# ?/?`, `#,,`(백만 단위)의 음수 부호, `[h]` 뒤의 `h`·`ss`가 경과 시간을 이어받는 규칙 (POI NumberFormatTests·ElapsedFormatTests 잔여) (#61)
- [x] 함수 오차: POI FormulaEvalTestData 불일치 52개 → 5개 (#56, #57, #62, #63, #64, #65). 남은 5개(SUMIF 범위 조건, SUMPRODUCT 한 칸 텍스트, `T(@범위)` 3개)는 예전 Excel이 저장한 값으로 보여 현재 Excel 동작 확인 전에는 맞추지 않습니다.
- [x] 외부 통합 문서 참조(`[1]Sheet1!A1`, `'[1]My Sheet'!A1:B2`, `'[a.xlsx]Sheet0'!A1`)를 파일에 저장된 외부 링크 캐시(`externalLink`의 `sheetDataSet`)로 계산 (2026-12-03 사용자 결정: Excel처럼 저장된 마지막 값 사용, 원본 파일은 직접 읽지 않음). 캐시가 있는 시트에서 캐시에 없는 칸은 빈 칸(POI bug67784: `=[1]Sheet1!A1`이 Excel 0 — 처음 적은 '#REF!' 대신 Excel 근거를 따름), 값이 없는 시트(`refreshError`)·없는 시트·없는 통합 문서는 #REF!. 범위는 배열로 읽음. 저장할 때 캐시는 그대로 유지 (#122)
- [x] 외부 통합 문서의 이름(`[1]!NR_Global_B2`, `[1]Defines!NR_To_A1`)을 링크의 `definedNames`(`refersTo`)와 캐시로 계산하기. 지금은 #ERROR!(구문 오류). POI ref-56737·ref2-56737 셀 6개. 캐시가 없는 파일(link-external-workbook-b: 빈 `externalBook`, 52575_main: LibreOffice가 링크 부분 없이 `['file:///…']Tabelle1!A1`로 저장)은 Excel 값을 얻을 방법이 없어 대상 아님 (#123)
- [x] A. README 정리: 첫 문단을 'Excel 호환 + 대용량 데이터' 중심 소개(차별점, 데이터 시트·DB 연결·데이터 정리)로 바꾸고 한 화면 분량(소개·차별점·설치·현재 단계·문서 링크)으로 줄이기. 기능 목록은 `docs/features.md`, 측정 결과는 `docs/benchmarks.md`로 옮기고, README에 거의 없는 DB 연결(PostgreSQL·MySQL·SQL Server)·데이터 정리·대시보드 기능도 기능 문서에 적기. '현재 단계' 문장과 호환성 수치를 지금 값으로 갱신 (#124). 실무형 파일 측정 후 '현재 단계'는 B에서 다시 갱신
- [x] B. 게이트 A 판정: **통과** — Enron 스프레드시트 코퍼스(SheetJS/enron_xls) 무작위 400개 중 xls 395개를 LibreOffice로 xlsx로 바꾸고 Excel 저장값을 원본 xls에서 되돌려 측정, 수식 310,360개 중 94.56% 일치(`scripts/enron-compat.sh`, `docs/benchmarks.md`). 성능 재측정도 같은 문서에. HOUR 밀리초 반올림도 함께 고침 (#125)
- [x] C. 첫 릴리스: `scripts/bump-version.mjs 0.1.0`, 태그로 GitHub Release 초안(서명 없음, 사전 릴리스)까지 만들고 '공개'는 사용자에게 맡김. 릴리스 노트(주요 기능, 알려진 한계, 서명 없는 설치 파일 경고 안내)와 사용자용 실사용 점검표(`docs/field-test.md`: 실제 업무 xlsx 열기·저장, 대용량 CSV·DB 가져오기, 성능 체감, 발견한 문제 적는 법) 작성. 실제 PC 점검은 사용자 몫 — 피드백이 오면 백로그로. 릴리스 노트(`docs/releases/v0.1.0.md`)와 노트를 초안에 넣는 워크플로는 완료(2026-12-03 사용자 요청), 태그 푸시는 자동 개발 세션에서 막혀 있어(403) 사용자가 함. 이후 사용자가 `v0.1.0` 태그를 올려 설치 파일이 붙은 초안이 만들어짐(2026-12-04 확인), 실사용 점검표 작성. 초안 공개와 실제 PC 점검은 사용자 몫 (#150)

- [x] 데이터 시트를 xlsx 파일로 내보내기(대용량 흐름의 마지막 단계 '집계 → Excel로 내보내기'): 지금은 CSV·Parquet만 있음. 현재 필터·정렬을 반영하고, 1,048,576행을 넘으면 시트를 나눠 쓰며, 행을 스트림으로 써서 메모리를 일정하게 유지. 1,000만 행 내보내기 시간을 `docs/benchmarks.md`에 기록 (#131)

- [x] 데이터 정리 단계 보강(대용량 흐름의 '정리 → 집계'): 열 피벗 해제(월별 열처럼 옆으로 펼친 열을 이름·값 행으로, Power Query 'Unpivot columns'), 날짜 부분 열(연-월·연도·분기·월·일·요일·ISO 주차·시)을 그룹 집계 앞에 둘 수 있게 (#133)
- [x] 데이터 정리 화면의 단계 순서·반복: 지금은 단계마다 한 번씩 정해진 순서로만 쌓임(예: 필터를 집계 뒤에 둘 수 없음, 열 바꾸기 두 번 불가). 단계 목록에서 추가·삭제·순서 바꾸기 (#136)
- [x] 데이터 정리 화면에서 조인한 표의 열이 마지막 '열 고르기' 단계에서 빠짐: 조인 결과 열(이름이 겹치면 `열_표`)을 선택 목록에 넣기 (#134)
- [x] 인쇄 미리 보기·인쇄에 머리글·바닥글 여백 반영 (#132에서 보존만 함) (#135)
- [x] 데이터 정리 '형식 바꾸기'를 화면에서: 지금은 코어에만 있고 폼·단계 목록에서 고를 수 없음. 또 `CAST`라 1천만 행 중 `N/A` 한 칸만 있어도 실행 전체가 실패 — '바꿀 수 없는 값은 빈 값(NULL)으로'(`TRY_CAST`) 선택지 추가 (#137)
- [x] 데이터 정리 필터에 텍스트 조건: 포함·포함하지 않음·시작·끝(대소문자 무시 기본). 지금은 같음·크기 비교와 빈 값만 있어 `*카드*` 같은 부분 일치 정리가 안 됨 (#137)
- [x] 데이터 정리 '대/소문자' 단계: 대문자·소문자·단어 첫 글자 대문자(Excel UPPER·LOWER·PROPER, Power Query '서식'). 코드·이메일 열을 맞춘 뒤 조인·중복 제거할 때 필요 (#138)
- [x] 데이터 정리 '조건 열'(Power Query '조건 열', Excel IF): 열 값 조건(같음·크기 비교·텍스트 포함·빈 값)에 따라 정한 값을 넣는 새 열, 조건 여러 개는 위에서부터 첫 일치, 나머지는 기본값. 금액 구간·코드 분류를 그룹 집계 앞에 만들 때 필요 (#139)
- [x] 데이터 정리 '텍스트 추출': 앞·뒤 n글자, 구분자 앞·뒤(Excel LEFT·RIGHT·TEXTBEFORE·TEXTAFTER, Power Query '추출')로 열 값을 바꾸거나 새 열로. 이메일 도메인·코드 접두사로 집계할 때 필요 (#140)
- [x] 데이터 정리 '아래로·위로 채우기'(Power Query '채우기'): 빈 값(NULL)을 행 순서상 바로 위(또는 아래) 값으로. Excel 보고서에서 병합 셀·그룹 머리글이 첫 행에만 있는 표를 가져온 뒤 그룹 집계 앞에 필요 (#141)
- [x] 데이터 정리 '계산 열'(Power Query '사용자 지정 열'·'표준', Excel 산술 수식): 열과 열 또는 열과 숫자의 더하기·빼기·곱하기·나누기, 결과 반올림 자릿수(선택)로 새 열. 0으로 나누기·빈 값은 빈 값(NULL), 숫자 텍스트는 숫자로 읽기. `금액 = 단가 × 수량` 같은 열을 만든 뒤 집계할 때 필요 (#142)
- [x] 데이터 정리 그룹 집계에 고유 개수·중앙값 추가(Excel 피벗 '고유 개수', MEDIAN, Power Query '고유 행 수'·'중앙값'). 지금은 합계·개수·평균·최대·최소뿐 (#143)
- [x] 데이터 정리 '열 피벗'(Power Query '피벗 열', Excel 피벗의 열 레이블): 한 열의 값(예: 월)을 새 열 이름으로, 다른 열 값을 집계(합계·개수·평균·중앙값·최소·최대·고유 개수)해 가로로 펼친 표. '열 피벗 해제'의 반대로, 1천만 행을 집계한 교차표를 Excel로 내보낼 때 필요 (#145)
- [x] 데이터 정리 '빈 행 제거'(Power Query '빈 행 제거'): 모든 열(또는 고른 열)이 빈 값·공백뿐인 행 빼기. Excel 보고서·CSV를 가져오면 구분용 빈 줄이 섞여 집계 개수가 틀어짐 (#146)
- [x] 데이터 정리 '전체 대비 비율'(Excel 피벗 '값 표시 형식: 총합계/상위 합계 대비 %'): 집계 결과 열을 전체 합계 또는 그룹(파티션) 합계로 나눈 비율 열. 지금 윈도 함수는 누계·이동 평균만 있음 (#149)

## 확장 (2026-12-04 사용자 결정: 5개 모두 진행)
각 항목은 먼저 Opus가 설계 문서(`docs/design/<이름>.md`: 목표, 범위·제외, Excel 대응과 근거, 데이터 구조, 단계별 PR 나누기, 성능 목표)를 PR로 올리고, 그 단계들을 이 섹션의 하위 항목으로 나눠 넣습니다. 패턴을 따르는 단계는 표시 없이(Sonnet), 설계·엔진 판단이 필요한 단계는 `(opus)`로 표시합니다. 첫 릴리스(C) 다음, 위에서부터 진행합니다. 하위 항목이 생긴 상위 항목은 하위 항목을 위에서부터 진행하고, 하위 항목이 모두 끝나면 상위 항목을 체크합니다.
- [x] 데이터 모델(Excel Power Pivot 대응): 데이터 시트 사이의 관계(일대다 키)를 정하고, 피벗·지표 카드·수식에서 여러 표를 조인 없이 함께 집계. 아래 단계로 진행(설계 `docs/design/data-model.md`)
  - [x] (opus) 설계: 범위(단일 열·단방향 관계, 측정값은 SUM·AVERAGE·MIN·MAX·COUNT·COUNTROWS·DISTINCTCOUNT·DIVIDE·산술·CALCULATE 단순 열 조건과 ALL), xlsx 데이터 모델은 쓰지 않고 결과 값만 저장, 관계 읽기는 샘플 파일 확보 뒤로 (#152)
  - [x] (opus) 1. 모델 코어: `model.rs`(관계·측정값 구조), 관계 검증(일 쪽 키 고유·형식·순환·모호 경로), 조인 경로와 LEFT JOIN SQL, `.cellx`의 `model.json` 저장·열기, 데이터 시트 삭제·교체 뒤 관계 상태 (#153)
  - [x] 2. 관계 관리 대화 상자(데이터 탭 '관계': 목록·추가·삭제·상태, 같은 이름 열 추천), 기능 문서 (#154)
  - [x] (opus) 3. 모델 피벗: `PivotSource::Model`, `표[열]` 필드, 기준 표별 GROUPING SETS 질의와 병합, 값 '고유 개수'(DISTINCTCOUNT 의미, 빈 값도 셈), 키 불일치 '(비어 있음)', 닿지 않는 필드는 오류, 필터·날짜 그룹·정렬·상위 N 유지, 모델을 쓰는 프로젝트만 `format_version` 2 (#155)
  - [x] 4. 피벗 대화 상자의 '데이터 모델' 원본(표별 필드 목록, 고유 개수), 기능 문서. 화면의 `PivotSource` 타입에 `Model`, 집계에 `CountDistinct` 추가. 필터 값 목록에 키 불일치 '(비어 있음)'(빈 값) 항목도 보이기(지금 `pivot_field_values`는 열의 표에 있는 값만) (#156)
  - [x] (opus) 5. 측정값: DAX 부분집합 파서, 집계 항목·산술식 분리, DAX 빈 값 규칙, CALCULATE 필터 덮어쓰기·ALL, 피벗 값·카드에서 평가 (#157)
  - [x] 6. 측정값 대화 상자, 피벗·카드에서 측정값 고르기, 카드 조건에 관련 표 열, 기능 문서 (#158)
  - [x] (opus) 7. 수식: `SUMIFS` 등 데이터 시트 함수의 조건 열이 관계로 이어진 다른 데이터 시트에 있으면 조인해 계산(이전에는 '같은 데이터 시트' 오류), 캐시 키에 모델 버전 (#159)
  - [x] 8. 벤치마크: `cellx bench-scale`에 모델 피벗·관련 표 `SUMIFS` 추가, `docs/benchmarks.md`에 기록(목표는 설계 8절) (#160)
- [x] (opus) 자동 보고서: 창 없이 `.cellx` 프로젝트 실행(명령줄 `cellx run`): DB·REST 새로 고침 → 데이터 정리 실행 → 재계산 → xlsx·CSV 내보내기. 앱 안 예약(매일·매주 시각)과 OS 작업 스케줄러 등록 안내, 실행 기록·실패 알림. 아래 단계로 진행(설계 `docs/design/auto-report.md`)
  - [x] (opus) 설계: 보고서 정의는 프로젝트의 `reports.json`, 실행기는 새 크레이트 `cellx-run`(새로 고침·자격 증명 코드를 앱에서 옮김), 사용자용 명령은 앱 실행 파일의 `run` 인수(macOS 키체인 때문), 자격 증명은 OS 저장소 → 출처 고정 환경 변수 순서·대화형 입력 없음, 출력은 임시 파일에 다 쓴 뒤 한꺼번에 바꾸기, 열 구조 변경은 자동 수락 안 함, 소유자 파일 `~$이름.cellx`, 종료 코드 0~5, 공유받은 프로젝트의 예약은 이 PC에서 켜야 실행 (#161)
  - [x] #163 (opus) 1. 새로 고침·자격 증명 코드를 `crates/cellx-run`으로 옮기기: `connector_commands.rs`의 파일·REST·DB 새로 고침, 증분, `SCHEMA_DRIFT`, `keyring` 접근·출처 고정을 앱 상태와 분리(Tauri 명령은 포장만, 동작 변화 없음), 환경 변수 자격 증명(`CELLX_SECRET_<키>`·`_ORIGIN`)과 인증 실패 분류 추가
  - [x] #164 (opus) 2. 보고서 정의와 실행기: `report.rs`(정의·검증·경로 틀·파이프라인 의존 순서·해시), `reports.json`과 `ProjectAssets`, 실행 단계(새로 고침 → 정리 → 품질 → 피벗·재계산 → 임시 출력 → 저장 → 바꾸기), 소유자 파일 잠금, 실행 기록(`runs/<id>.jsonl`), 시간 제한·취소, 종료 코드. 실패 시 기존 출력이 그대로인지 테스트
  - [x] 2-1. 통합 문서 출력의 시트 고르기(`ReportOutput::Workbook`의 `sheets`): 지금은 검증에서 '아직 지원하지 않음'으로 막음. 고른 시트만 남긴 xlsx를 쓰되 다른 시트를 참조하는 수식은 값으로 바꿀지 정해야 함 — 값으로 바꾸기로 함 (#173)
  - [x] #165 3. `run` 명령: `cellx-cli`의 `run`, 앱 실행 파일의 `run` 인수(창 없음, Windows 부모 콘솔, `--log`), `--dry-run`·`--json`·`--if-open`, 앱이 프로젝트를 열 때 소유자 파일 잡기, CLI 통합 테스트, 기능 문서
  - [x] #162 4. 일반 시트 CSV 출력: 시트 하나를 표시 값으로(Excel 'CSV UTF-8'), UTF-8 BOM 기본·인코딩 선택, 화면 '내보내기'에 'CSV(현재 시트)'
  - [x] #167 5. 자동 보고서 대화 상자(데이터 탭): 목록·단계·출력(경로 틀 미리 보기·덮어쓰기)·실패 처리·'지금 실행'(저장된 파일로 실행기 호출, 앱이 열고 있으므로 저장 안 함)·점검 실행·실행 기록, 기능 문서
  - [x] 5-1. 프로젝트를 열 때 마지막 실행이 실패였으면 배너(화면 위쪽, 닫기·자동 보고서 열기 버튼; 프로젝트를 열 때 한 번 확인)
  - [x] #171 5-2. '지금 실행'을 저장 없이도(열린 `Workbook` 단계 함수) 돌리기, 실행 중 진행률·단계 표시
  - [x] #174 (opus) 6. 앱 안 예약: 매일·매주 시각 계산(서머타임·놓친 실행), 이 PC에서 켠 예약만(`schedules.json`, 정의 해시), 열린 프로젝트는 앱 안·다른 프로젝트는 자식 프로세스, 연속 인증 실패 2번이면 멈춤, OS 알림
  - [x] #166 7. (문구 생성·테스트 완료, 대화 상자 버튼은 5번에서) OS 작업 스케줄러 등록 안내: `schtasks` 명령·작업 XML, launchd plist, systemd 사용자 타이머, crontab 문구 생성·복사·저장, '등록 점검'(`--dry-run`), OS별 자격 증명 주의 문서
  - [x] 7-1. 대화 상자의 '작업 스케줄러에 등록…' 버튼: `os_task::plan` 문구 보기·복사·파일 저장, '등록 점검'(`--dry-run`). 7번은 문구 생성만 했고, 버튼은 5번(#167)에서도 붙이지 않았음 (#174에서 확인) (#175)
  - [x] 8. 웹후크 실패 알림 실행기 쪽: `cellx-run`의 `webhook.rs`(Slack·Teams·일반 JSON 본문, 실패만/항상, HTTPS만·10초·1번 재시도, 주소는 OS 저장소·`CELLX_SECRET_<키>`, 실패는 기록의 `notify_error`에만) (#169)
  - [x] #170 8-1. 자동 보고서 대화 상자의 웹후크 설정(종류·조건·주소 저장)과 '시험 보내기' 버튼(`webhook::send_test`는 준비됨, Tauri 명령·화면 필요)
  - [x] 9. 벤치마크: `cellx bench-scale`에 프로젝트 저장·열기·보고서 실행 측정(#172), 1천만 행 릴리스 측정 기록(저장 비중 48%, 별도 항목 없음) (#173)
- [x] (opus) Excel Power Query 가져오기: xlsx 안의 Power Query(`customXml`의 DataMashup, M 코드)를 읽어 CellX 데이터 정리 단계로 바꾸기. 대응하는 M 함수(Table.SelectRows·TransformColumnTypes·Group·NestedJoin·Unpivot 등) 목록과 바꿀 수 없는 단계의 표시 방법은 설계에서 정함 — 설계 `docs/design/power-query.md`
  - [x] 1. DataMashup 읽기: `customXml`의 base64 이진 패키지에서 `Formulas/Section1.m`·로드 설정 읽기 (#176)
  - [x] 2. M 구문 읽기: section·let·each·if·호출·레코드·리스트·필드 접근 (#176)
  - [x] 3. M 단계 변환기: 설계 3절 함수 표를 `TransformStep`으로, 첫 번째로 바꾸지 못한 단계에서 멈추고 M 코드·이유 표시 (#176)
  - [x] 4. 코어 적용: 쿼리 참조 순서 정렬(순환은 오류), 원본(통합 문서 표·CSV·xlsx 파일)을 데이터 시트로 가져온 뒤 그 열 목록으로 다시 변환·실행해 쿼리 이름의 데이터 시트와 저장된 파이프라인 만들기 (설계 5·6절) (#178)
    - [x] 4-1. 남은 원본: 머리글을 올리지 않은 CSV(`Column1…` 이름), 다른 xlsx의 표·이름 범위(`Kind="Table"`·`"DefinedName"`), `Csv.Document`의 구분자 지정(지금은 자동 감지) (#179)
  - [x] 5. 화면: xlsx에 쿼리가 있으면 알림, '데이터 → Power Query 가져오기' 대화 상자(쿼리 목록, 로드 설정으로 기본 선택, 바뀐 단계·멈춘 단계의 M 코드와 이유), 저장된 파이프라인에 원래 M 코드·단계 이름 보관 (4단계 다음) (#180)
    - [x] 5-1. `.cellx` 프로젝트로 저장한 뒤 다시 열어도 Power Query 쿼리 목록을 가져올 수 있게 보관(지금은 xlsx를 열 때만 읽음) (#181)
  - [x] 6. xlsx 다시 저장 시 `customXml` DataMashup 부분과 `xl/connections.xml`·`queryTable` 보존 여부 확인·구현 (#182)
  - [x] 7. `Table.Pivot`의 값 목록이 `List.Distinct(t[열])`일 때 적용 시점에 데이터에서 계산 (4단계 다음) (#183)
  - [x] 8. 변환 함수 추가: `Table.AddIndexColumn`·`Table.Skip`·`Table.DuplicateColumn`·`Table.TransformColumnNames`(Upper·Lower·Trim), `#date`·`#datetime` 비교 값, `&` 텍스트 결합 열(설계 3절 끝) (#183)
- [x] (opus) SQL 편집기: 데이터 시트 전체에 DuckDB SQL을 직접 쓰고 결과를 새 데이터 시트로(읽기 전용 쿼리만, 열 자동 완성, 실행 취소·시간 표시). 데이터 정리 파이프라인의 'SQL 단계'로도 넣을지 설계에서 정함. 아래 단계로 진행(설계 `docs/design/sql-editor.md`)
  - [x] (opus) 설계: SQL 단계로도 넣음(앞 단계 결과는 CTE `input`, 증분 실행 제외), 읽기 전용은 DuckDB 파서 검사로 보장(단일 SELECT·테이블 함수 금지·`FROM`은 데이터 시트와 CTE만으로 replacement scan 차단·매개변수와 금지 함수 거부), 쿼리가 읽는 시트에는 덮어쓰기 금지, 자동 완성은 화면에서만(편집기 라이브러리 없음), 실행 기록은 프로젝트 밖 (#184)
  - [x] (opus) 1. 코어: `sql_guard.rs`(설계 4.1 검사·`SqlAnalysis`, 문자열 안 `;` 허용, 금지 함수 감시 테스트), `validate_user_select`를 그 위로 옮겨 `DQUERY`·AI·SQL 패널도 강화, `preview_user_select`, `run_sql_to_table`(덮어쓰기 규칙·취소 시 기존 시트 유지·걸린 시간), `READ ONLY` 트랜잭션 가능 여부 확인, `json_serialize_sql` 실제 모양으로 설계 9절 고치기 (#185)
  - [x] 2. SQL 편집기 화면: `SqlEditor.tsx`(미리 보기 200행·데이터 시트로 저장·덮어쓰기 확인·경과 시간·취소·오류 줄), Tauri 명령 `sql_preview`·`sql_to_table`·`sql_functions`, `sqlComplete.ts` 자동 완성(표·열·별칭·함수·키워드)과 vitest, 실행 기록(최근 20개), 기능 문서 (#186)
  - [x] (opus) 3. 파이프라인 SQL 단계 코어: `TransformStep::Sql`, `input` CTE, 결과 열 탐침(설계 4.3), `required_join_tables`에 SQL이 읽는 시트, 증분 거부, 자동 보고서 의존 순서 테스트 (#187)
  - [x] 4. 데이터 정리 화면의 'SQL' 단계(같은 편집기, `input`·앞 단계 열 자동 완성), 편집기의 '레시피로 저장', 기능 문서 (#188)
  - [x] 5. 벤치마크: `cellx bench-scale`에 검사·미리 보기·조인+윈도 결과 저장·SQL 단계 실행 추가, `docs/benchmarks.md`에 기록(목표는 설계 8절) (#189)
- [x] (opus) 통합 문서 비교·감사: 두 xlsx의 값·수식·서식 차이(시트·셀 단위, 행 삽입 정렬), 수식 감사(끊긴 참조·#REF!·상수로 덮인 수식·일관되지 않은 수식 열), 기존 수식 의존성 그래프 활용. Excel Spreadsheet Compare·Inquire 대응 — 설계 `docs/design/workbook-compare.md`
  - [x] 1. 설계: 시트는 이름으로 짝, 행 지문(수식은 R1C1 상대형) LCS 행 맞춤·남은 행은 '바뀐 행'으로 짝, 저장된 값 비교(다시 계산 안 함), 감사 규칙 7종, 영향 범위는 엔진 `cell_precedents`를 한 번 뒤집은 색인 (#191)
  - [x] 2. 코어와 CLI: `refs::relative_form`, `compare.rs`(`align_rows`·`compare_workbooks`·셀 차이 7종·서식 부분·영향 범위), `formula_audit.rs`(`audit_formulas`), `audit::DependentIndex`, `cellx compare`·`cellx audit`(`--json`) (#191)
  - [x] 3. 화면: '검토 → 통합 문서 비교…'(파일 고르기, 시트별 개수, 좌우 격자 차이 색, 다음/이전 차이, 서식 차이 켜고 끄기), '수식 감사' 창(종류별 목록, 클릭하면 셀로 이동), Tauri 명령, 기능 문서 (설계 8절) (#192)
  - [x] 4. 열 삽입 정렬(열 지문 스케치 유사도로 LCS, 행과 동시 맞춤), 이름 정의·데이터 유효성·조건부 서식 규칙 비교(옮긴 규칙은 변경 하나, 조건부 서식은 서식 내용으로) (#193)
  - [x] 5. 차이 보고서 xlsx 내보내기(시트별 목록·색칠한 사본), 벤치마크(10만 행 비교 시간) (#194)

## 보통
- [x] 피벗 필터·정렬·상위 N을 xlsx 피벗 정의(pivotTable XML)에 기록하고 다시 읽기 (#66)
- [x] 피벗 날짜 그룹(연·분기·월)을 xlsx 피벗 캐시의 fieldGroup으로 기록하고 다시 읽기 (#67)
- [x] DB 연결 증분 새로 고침: 키 열(예: id, 수정 시각)보다 큰 행만 가져와 덧붙이기 (#68)
- [x] Strict OOXML(`SampleSS.strict.xlsx` 등) 읽기 (#69)
- [x] 큰 구조화 참조 파일 성능: POI `StructuredRefs-lots-with-lookups.xlsx`가 30초를 넘김 → 불러올 때 조건부 서식이 수식을 하나씩 다시 계산하던 문제, 약 6분 → 1초(디버그 빌드) (#70)
- [x] 표 열에 이미 값이 있을 때 수식을 넣으면 Excel의 자동 고침 옵션처럼 '이 열의 모든 셀을 이 수식으로 덮어쓰기'를 제안 (README '알려진 한계', Microsoft 지원 문서 'Excel 표에서 계산된 열 사용') (#118)
- [x] 병합이 많은 파일 열기: POI `57893-many-merges.xlsx`(병합 5만 개) 열기가 디버그 빌드 2초 — 병합 읽기·검사 비용 확인 → 겹침 검사가 앞서 읽은 병합 전부와 비교(제곱 시간)하던 문제, 2.0초 → 0.1초(디버그 빌드) (#129)
- [x] 사용자 지정 보기에 인쇄 설정(인쇄 영역·반복 행/열·용지 방향) 저장하기 (README '알려진 한계'). Excel과 같은 `Z_<GUID>_.wvu.PrintArea`·`PrintTitles`·`Rows`·`Cols` 숨은 이름으로 쓰고 읽음 — Excel에서 만든 보기의 숨긴 행·열도 이제 읽음 (#130)
- [x] 페이지 여백·용지 크기·배율을 xlsx에서 읽고 그대로 저장: 지금은 저장할 때 `pageMargins`를 기본값, `paperSize`를 9(A4)로 덮어써 실무 파일의 인쇄 설정이 바뀜 (`ooxml::page_xml_parts`, docs/features.md '알려진 한계'). 사용자 지정 보기의 인쇄 설정도 같은 값을 씀 (PR #132)


## 새로 찾은 항목 (Enron 실무 파일, 게이트 A 측정)
`scripts/enron-compat.sh`로 다시 잴 수 있습니다. 파일 이름은 그 스크립트의 표본 번호입니다.
- [x] 3차원 참조 `SUM(PGG:EGAS_Ele!C7:C7)`(시트 범위)가 #VALUE! — 원인은 LibreOffice가 쓴 `ETSx:'Corp&Other'!C7`(끝 시트만 따옴표) 읽기. e014 71.7% → 100% (#126)
- [x] 범위 끝이 이름인 이름 정의 `DelPoint = Deals!$C$2:EndofDPoint`(참조:이름)가 #NAME? — 범위 연산자가 이름·시트 붙은 참조·여러 칸 범위를 양쪽에 받고 순서와 상관없이 둘을 감싸는 범위가 됨. e374 51.8% → 71.9%, e237 51.2% → 70.7% (#126)
- [x] 이름(`breakpoint`, `cycle`)을 쓰는 OFFSET·MOD 수식이 #NAME? — 조사: 이름은 맞게 읽음. OFFSET이 가리키는 칸이 VBA 함수 `xffvol(...)`이라 #NAME?이 번진 것(계산 불가, '사용자 확인 필요' 참고) (#126)
- [x] 예전 수식의 암시적 교차: `IF(REF_DT<=LastDay,…)`(REF_DT는 열 전체 이름 `'GRMS Detail'!$A$1:$A$9671`)가 수식의 행과 교차하지 않아 SUMIF가 0 — 원인은 절대 참조(`$A$9671`)로 끝나는 이름을 범위로 알아보지 못한 것. e336 93.3% → 99.97%, 전체 재계산 14.5초 → 0.65초 (#127)
- [x] `VLOOKUP(G11,DDENA_USERS,2,FALSE())`가 Excel #N/A인데 CellX 0 — 정확히 찾기(VLOOKUP·HLOOKUP)가 빈 칸을 0·FALSE로 찾았음. e189 83.5% → 100% (#126)
- [x] `LOOKUP($K$15,CurveFetch!$D$8:$D$1000,CurveFetch!$F$8:$F$1000)`가 0 — 이진 탐색(LOOKUP·근사 VLOOKUP·MATCH)이 빈 칸을 건너뜀. e280 87.3% → 89.8%, e112 87.6% → 90.2% (#126)
- [x] 표시 형식 `[$-409]#,##0.00_)`(기호 없는 로캘)와 `[$USD-409]`(여러 글자 기호)가 #VALUE!로 보임 (#126)

## 새로 찾은 항목 (호환성 측정 기준)
- [x] 지수 서식: 소문자 `e+`/`e-`, 공학 표기(`##0.0E+0`), 지수 앞뒤의 리터럴, `%`·쉼표가 섞인 지수 서식 (POI NumberFormatApproxTests 248개 불일치) (#71)
- [x] 손상·비표준 xlsx 관용 읽기: 역슬래시·대소문자가 다른 파트 이름, 스타일 파트 없음, 관계 없는 매크로 시트, 셀 참조 `B`·`A0`, 이름 없는 셀 스타일 → POI 열기 실패 30개 → 23개 (#73). 남은 것은 깨진 zip·XML 엔터티 폭탄 등 열지 않는 것이 맞는 파일
- [x] COUNTIFS·SUMIFS 배열 조건(`{"bar","baz"}`), CELL("width") (#74). FLOOR 인수 3개·`[0]!이름` 같은 Excel이 아예 받지 않는 수식은 맞추지 않음

- [x] 수식의 이름: 역슬래시로 시작하는 이름·표 이름(`\\_Prime.1[Name]`), 이 통합 문서를 가리키는 `[0]!이름` (#75)
- [x] 표 이름만 쓴 참조(`VLOOKUP(x,Gender_lookup,2,0)`, `표1[]`)가 #NAME?이던 문제 — 표의 데이터 범위로 계산, SHEET(참조) (#76). 원인은 열 이름 공백이 아니라 표 이름 단독 참조였음

- [x] General 서식의 아주 작은 수(0.000000001), TEXT(TRUE)가 텍스트, 빈 칸이 있는 MDETERM·MINVERSE는 #VALUE!, 삭제된 셀을 가리키는 이름(`Sheet1!#REF!`)은 #REF! (#77)
- [x] 참조 연산자: 교집합(공백, `(C2:D3 D3:E4)`)과 합집합(`(B1,B2,B3)`, RANK 등의 인수) (POI Intersection-52111, 61063) (#80). 합집합은 함수 인수로 쓰일 때 값 목록으로 계산(셀에 단독으로 쓰면 Excel은 #VALUE!, CellX는 값이 펼쳐짐)
- [x] 반복 계산: 통합 문서의 반복 계산 설정(`calcPr iterate`)이 켜진 파일의 순환 참조를 Excel처럼 반복해 계산 (POI 57535) (#81). 리본 '반복 계산' 토글(Excel 기본값 100회·0.001). 횟수·최대 변화를 바꾸는 화면은 없음
- [x] WORKDAY·WORKDAY.INTL의 휴일 범위가 수식 행과 교차(암시적 교집합)되던 문제 (#78). `T(범위)`는 예전 Excel 의미(첫 칸)라 남겨 둠
- [x] GETPIVOTDATA: CellX 피벗과 xlsx에서 읽은 피벗에서 값 찾기 (POI 54436) (#83). 행 필드가 여럿인 Excel 피벗(압축 형식)은 총합계만, 값 필드가 여럿이면서 열 필드가 있는 Excel 피벗은 찾지 못함
- [x] GETPIVOTDATA 보완: Excel 피벗은 파일의 행·열 항목(rowItems·colItems)으로 찾음 — 행 필드 여럿(압축·개요·테이블 형식), 부분합, 값 필드 여럿 + 열 필드, 날짜 항목을 날짜 값으로 (#84). 연·분기·월로 묶은 날짜 그룹 항목은 그룹 이름("Jan", "Qtr1")으로만 찾음
- [x] IronCalc 테스트 파일 불일치 405개 분류 (#91): NOW·TODAY·난수 243개, LibreOffice가 계산한 기대값 79개, openpyxl이 0으로 저장한 2개를 빼면 비교할 만한 것은 83개. 가장 큰 CORREL·PEARSON·RSQ·SLOPE·INTERCEPT·STEYX·FORECAST의 큰 값 정밀도(1e9 근처 값이 #DIV/0!) 22개는 평균을 뺀 합으로 계산해 고침(#91). 나머지는 아래 항목으로
- [x] 셀에 단독으로 쓴 합집합 참조(`=(A1,B1)`)와 합집합의 산술(`=(A1,B1)+1`)은 Excel처럼 #VALUE! (#86). 함수 인수(`SUM((A1,B1))`)는 그대로 값 목록
- [x] 반복 계산 옵션 화면: 리본 '반복 계산'이 대화 상자를 열어 사용 여부·최대 반복 횟수(1~32767)·최대 변화를 바꾸고 xlsx `calcPr`(`iterateCount`, `iterateDelta`)로 저장 (#87)
- [x] SUMIFS·AVERAGEIFS·COUNTIFS·MINIFS·MAXIFS의 범위 모양이 다르면 #VALUE!(이전에는 합계 범위만큼만 읽어 조용히 다른 값), SUMIF·AVERAGEIF의 합계 범위는 왼쪽 위 칸부터 조건 범위 모양으로 읽기(`SUMIF(A1:A3,">1",B1)`은 B1:B3), 조건 범위·합계 범위에 셀 하나(`COUNTIF(A2,">1")`) (#89). AVERAGEIF의 배열 조건은 펼치지 않고 첫 값만 보임(정적 분석의 기존 제한)
- [x] COUNTIF 등 조건의 비교 연산자를 오류·논리값에 쓰기(`"<=TRUE"`, `">#N/A"`): 논리값끼리(FALSE<TRUE), 오류끼리 오류 코드 순으로 비교 (#89). 근거는 Apache POI의 COUNTIF 구현(BooleanMatcher·ErrorMatcher)이며 Excel에서 직접 확인하지는 못함
- [x] GETPIVOTDATA: 연·분기·월로 묶은 날짜 그룹 항목을 그룹 번호(월 1~12, 분기 1~4, 연도)와 날짜 값으로 찾기 — Excel 피벗은 파일의 그룹 항목 순서로(언어와 무관), CellX 피벗은 "2026-Q1"·"2026-03" 같은 이름으로 (#90). 12보다 큰 수는 날짜로 봄. Excel이 그룹 번호·날짜를 받는지는 직접 확인하지 못함
- [x] GETPIVOTDATA: 일·시간·분·초 단위 날짜 그룹, 며칠씩 묶은 그룹, 숫자 구간 그룹(`rangePr` `groupBy="range"`, "10-19") 항목을 날짜·시각·숫자 값으로 찾기 (#92). Excel 피벗만(CellX 피벗에는 이 그룹이 없음). Excel이 값으로 받는지는 직접 확인하지 못함
- [x] AVERAGEIF·COUNTIF·SUMIFS·COUNTIFS·AVERAGEIFS·MAXIFS·MINIFS의 배열 조건(`AVERAGEIF(A1:A5,{">1","<3"})`)을 셀에 바로 써도 조건마다 결과를 펼침(이전에는 첫 값만, `SUM(...)` 안에서는 이미 맞았음) (#94). 배열 조건이 둘 이상이면 첫 배열만 펼침. 범위 조건(`COUNTIF(A1:A5,C1:C5)`)은 그대로

- [x] UPPER·LOWER·PROPER: Excel처럼 글자 하나를 글자 하나로만 바꾸기(`UPPER("straße")`는 "STRAßE", 합자 "ﬁ"·"ŉ"은 그대로, "İ"의 소문자는 "i", 단어 끝 Σ는 ς, PROPER의 첫 글자는 제목 글자가 아닌 대문자 "Ǆ") (IronCalc UPPER_LOWER_issue_1823) (#93)
- [x] 거듭제곱 넘침(`=10^400`, `POWER(10,400)`)은 #DIV/0!가 아니라 #NUM!, 음수 지수로 넘치면(`0.1^-400`, `0^-1`) 그대로 #DIV/0! (IronCalc POWER_issue_1828) (#93)
- [x] VALUE·셀 입력의 "2-Feb-2026"·"Feb-2-2026"처럼 달 이름이 있는 날짜는 언어 설정과 무관하게 달 이름을 달로 읽기 (IronCalc T_VALUE_VALUETOTEXT, #95). 나머지 2개(`10-12-1999`→36504, `2/3/2023`→44987)는 일·월 순서 지역에서 만든 파일이라 en-US 기준 CellX 값(월·일 순서)을 유지
- [x] NPV의 할인율이 -1이면 Excel처럼 #DIV/0!(값이 텍스트·빈 칸뿐이어도), 값 안의 오류는 먼저 그대로 (IronCalc NPV_issue_1838 11개) (#96)
- [x] HLOOKUP·VLOOKUP의 행·열 번호가 1보다 작으면 #VALUE!(표 밖은 그대로 #REF!), xlsx의 rich value 오류(`vm`)를 파일의 metadata·richData로 읽기(이전에는 vm 1=#CALC!, 2=#SPILL!로 고정해 Excel 저장값을 잘못 읽음) (IronCalc HLOOKUP_VLOOKUP_issue_1762 6개, CHAR_issue_1663 2개) (#104)
- [x] 극 근처 삼각함수: Excel은 인수를 64비트 가수 π(x87 확장 정밀도, π보다 5.0e-20 큼)로 줄이므로 SIN·COS·TAN·COT·CSC·SEC를 그 π로 줄여 계산(`TAN(PI()/2)`=16324552277619072, `SIN(PI())`=1.22514845490862E-16), T.INV.2T의 p가 1에 가까울 때 중심 확률로 뉴턴 보정 (IronCalc TRIGONOMETRIC·TAN·T_DIST 11개) (#103)
- [x] XLOOKUP의 돌려줄 배열이 찾는 열보다 넓으면(`XLOOKUP(B2,B5:B14,C5:D14)`) 찾은 행 전체를 펼침(세로로 찾을 때는 행 수만, 가로로 찾을 때는 열 수만 같으면 됨, 이전에는 #VALUE!) (POI xlookup.xlsx) (#106)
- [x] 이름에 역슬래시(`HSI\10_1\1460_1___val`)가 있는 정의되지 않은 이름은 #NAME?(지금은 수식을 못 읽어 #ERROR!) (POI 46535.xlsx 3개) (#107)
- [x] SWITCH의 비교 값이 범위·배열이면(`SWITCH(A1:A3,1,"a","b")`) 값마다 결과를 펼침(이전에는 결과 하나), 오류 값은 그 자리에 그대로, 결과가 범위면 같은 자리의 값 (vendor `switch.rs`의 TODO) (#105). Excel 365에서 직접 확인하지 못함(IF·CHOOSE와 같은 스칼라 인수 펼치기 규칙)
- [x] `vendor/ironcalc`(xlsx 읽기·쓰기) 단위 테스트를 CI에서 돌리기: `src/export/mod.rs`의 `mod test;` 파일이 빠져 `cargo test -p ironcalc`가 컴파일되지 않음(#104의 rich value 테스트는 로컬에서 빈 파일을 만들어 확인) → GitHub v0.9.1의 `src/export/test/` 3개 파일(59개 테스트)을 가져와 CI에서 실행 (#108)
- [x] (opus) ISFORMULA에 여러 칸 범위를 주면(`ISFORMULA(A1:A2)`) 칸마다 TRUE/FALSE를 펼침(이전에는 #VALUE!·첫 칸 하나). 근거: IronCalc IS_family_array.xlsx에 Excel이 저장한 `ISFORMULA(A2:A16)`의 칸별 값(수식 칸만 TRUE). 예전 수식은 그대로 암시적 교집합 (#196)
- [x] 차트에서 숨긴 행·열의 데이터 빼기: Excel 기본값(`plotVisOnly` 1, 숨겨진 셀 데이터 표시 끔)처럼 숨긴 행·열의 항목·계열을 그리지 않고, xlsx의 `plotVisOnly`를 읽고 쓰기 (README '알려진 한계') (#116)
- [x] 표를 범위로 변환한 뒤 실행 취소하면 수식의 구조화 참조(`표1[열]`)도 되돌리기 (README '알려진 한계') (#117)
- [x] VALUE·VALUETOTEXT에 범위·배열을 주면(`VALUE(A1:A3)`) 칸마다 펼치기(이전 VALUE는 #VALUE!·#N/IMPL!, VALUETOTEXT는 #N/IMPL!), VALUETOTEXT의 두 번째 인수(1이면 문자열을 따옴표로 감쌈)를 받기(이전에는 인수 2개면 #ERROR!) (#109). Excel 365에서 직접 확인하지 못함(다른 텍스트 함수와 같은 스칼라 인수 펼치기 규칙)
- [x] 전체 열·행·시트 선택에서 내용 지우기(Delete)·모두 지우기: 칸이 있는 부분(저장된 셀의 행·열 범위)만 돌고 되돌리기용 값도 그 부분만 저장(이전에는 1,048,576행을 모두 돌아 시트 전체는 사실상 멈춤), 모두 지우기는 열·행 서식도 지움(서식 지우기와 같음) (#111)
- [x] CONCATENATE에 범위·배열을 주면(`CONCATENATE(A1:A3,"!")`) 셀마다 이어 붙인 배열로 펼치기(`&`와 같음), 예전 xlsx 수식(동적 배열 아님)은 그대로 암시적 교집합 (vendor 테스트 test_fn_concatenate의 FIXME) (#100)
- [x] CHISQ.INV(CHISQ.DIST(7,TRUE),TRUE)가 7이 아니라 6.999999999 — CHISQ.INV·CHISQ.INV.RT·CHIINV 결과를 뉴턴 단계로 다듬기(오른쪽 꼬리는 SF로) (vendor 테스트 test_fn_chisq의 FIXME) (#101)
- [x] SMALL·LARGE의 소수 k(`LARGE(r,1.2)`는 2번째, `SMALL(r,1.9)`는 1번째)와 논리값·텍스트 셀 k (IronCalc SMALL_LARGE_issue_1815 19개): 1 ≤ k ≤ 개수를 먼저 확인하고 LARGE는 k를 올림, SMALL은 내림 (#102)
- [x] 인수 개수가 틀린 수식은 Excel처럼 입력을 받지 않기: 셀·수식 입력줄에서 `=FLOOR(1.2,1,2)`처럼 인수가 많거나 적으면 값을 넣지 않고 '이 함수에 대해 너무 많은(적은) 인수를 입력했습니다.' 메시지를 띄운 채 편집 상태 유지 (2026-12-02 사용자 결정: Excel과 동일하게). 파일에서 읽은 그런 수식(LibreOffice 등이 저장)은 지금처럼 #ERROR! — Excel이 그런 파일을 열 때의 동작은 확인하지 못함. 엔진의 #ERROR! 결과와 IronCalc 인수 개수 테스트는 그대로 (#112). 판정은 엔진의 인수 검사를 빈 통합 문서에서 시험 실행, 코퍼스 수식 105,466개 중 오탐 0
- [x] 구문이 틀린 수식(`=1+`, `=1**2`, `=SUM(1))`)도 Excel처럼 입력을 받지 않기: '이 수식에 문제가 있습니다.' 메시지와 편집 상태 유지(인수 개수 검사(#112)와 같은 경로). 닫는 괄호는 빠진 만큼 모두 보완(`=SUM(1,ABS(2` → `=SUM(1,ABS(2))`, 이전에는 하나만), 완전한 식 뒤에 남은 글자(`=SUM(1))`)는 버리지 않고 오류로 봄(입력할 때만, 파일에서 읽은 수식은 그대로). 외부 통합 문서 참조(`[Book1.xlsx]Sheet1!A1`)처럼 `[`가 있는 수식은 못 읽어도 막지 않음 — 코퍼스의 Excel 수식 105,304개 중 못 읽는 12개가 모두 외부 참조. `+`·`-`로 시작하는 입력(`+1+`)은 막지 않음(전화번호 등) (#113)
- [x] 3D 참조 의존성: `SUM(Sheet1:Sheet3!A1)` 같은 수식을 항상 재계산하지 않고, 범위 안 시트마다 같은 칸을 의존성에 기록(범위 밖 시트·칸을 고치면 다시 계산하지 않음). 시트를 추가·삭제·이동하면 수식을 다시 읽으므로 의존성도 다시 만듦. 없는 시트 이름이 있으면 예전처럼 항상 재계산 (#114)
- [x] T에 범위를 주면(`T(H12:J12)`) 수식 행·열과 교차하지 않고 왼쪽 위 칸의 값으로 판단(T는 값이 아니라 참조를 받음, 이전에는 행이 안 맞으면 #VALUE!, 동적 수식에서는 늘 ""), 파일에서 읽은 SUMIF의 조건이 범위면(`SUMIF(AA7:AA13,C10:D10,C7)`) COUNTIF처럼 암시적 교집합(행이 안 맞으면 조건이 #VALUE!이고 #VALUE! 칸과 맞음, 이전에는 조건마다 펼친 첫 값). 다른 함수의 배열 인수 안(`SUMPRODUCT(SUMIF(...))`)과 직접 입력한 수식은 그대로 펼침 (POI FormulaEvalTestData_Copy 4개, T는 POI `T.java`의 왼쪽 위 칸 규칙 — 파일의 세 경우는 왼쪽 위 칸이 모두 텍스트가 아니라 이 규칙과 '늘 ""'을 구분하지 못함, Excel 365 동적 수식에서 직접 확인하지 못함) (#115)

## 새로 찾은 항목 (2026-12-11, IronCalc·POI 호환성 측정과 #194)
- [x] TEXTJOIN을 Excel 저장값에 맞추기 (IronCalc TEXTJOIN_check_issue_1852 불일치 5개): 빈 인수 자리(`TEXTJOIN("-",FALSE,"a",,"b")`)는 빈 문자열로 넣어 "a--b", ignore_empty를 비우면(`TEXTJOIN("-",,…)`) TRUE, 빈 칸 무시(TRUE)면 수식이 돌려준 ""도 건너뜀, 결과가 32,767자를 넘으면 #CALC!, 구분자에 범위·배열(`TEXTJOIN(D1:D2,…)`)을 주면 차례로 돌려 씀("a,b;c,d", 파일에서 읽을 때 `@`를 붙이지 않음) (#197)
- [x] FIND의 찾을 문자열이 ""이면 시작 위치를 돌려줌(`FIND("","abc",4)`=4, `FIND("","")`=1, 시작 위치가 글자 수+1을 넘으면 #VALUE!). SEARCH는 같은 파일에서 글자 수까지만 받음(`SEARCH("","")`·`SEARCH("","abc",4)`는 #VALUE!). 위치 검사를 바이트가 아니라 글자 수로 (IronCalc FIND_SEARCH_issue_1881 9개) (#197)
- [x] SUBSTITUTE의 instance_num에 논리값(`SUBSTITUTE("a-b-c","-","+",TRUE)`, TRUE·FALSE가 든 칸)을 주면 #VALUE! (IronCalc SUBSTITUTE_issue_1889 3개) (#197)
- [x] SUMPRODUCT의 인수가 모두 한 칸 범위·셀·상수(`SUMPRODUCT(G1330:G1330,I1330:I1330)`)면 값으로 곱하고 텍스트("4")가 있으면 #VALUE! (POI FormulaEvalTestData_Copy J1328, Excel 저장값 #VALUE!, POI `Sumproduct.java`의 한 칸 처리). 여러 칸 범위의 텍스트는 지금처럼 0. 한 칸 곱에서 빈 칸·논리값은 근거가 없어 그대로(0·무시) (#198)
- [x] 일본어·중국어(간체·번체) 화면에서 영어로 대신 보이던 `tr()` 라벨 140개 번역(ja 137, zh-CN 131, zh-TW 134: 리본·테두리·인쇄·보호·차트·데이터 파이프라인 등). `i18n.test.ts`에 ja-JP·zh-CN·zh-TW는 영어 대체가 아니라 자기 사전에 있어야 통과하는 검사를 추가(`hasOwnTranslation`). Excel 용어는 각 언어판 Excel의 이름을 기억에 따라 썼고 원어민 검토는 하지 못함 (#199)
- [x] 통합 문서 비교 창에서 차이 보고서 xlsx·색칠한 사본 내보내기: 비교 창의 「보고서 내보내기...」·「색칠한 사본 저장...」(Tauri `compare_export`, CLI `--report`·`--marked`와 같은 파일). 새 쪽이 열린 통합 문서면 저장 위치에 xlsx로 쓴 뒤 다시 읽어 칠함(열린 문서는 그대로) (#200)

## 새로 찾은 항목 (2026-12-12, 기능 문서 '알려진 한계'·IronCalc 호환성 측정)
측정: main 26c9555 릴리스 빌드, IronCalc 저장소 HEAD(2026-12-11) — 수식 82,927개 중 불일치 3,555개. 불일치의 대부분은 2026-12월 IronCalc에 새로 들어온 테스트 파일입니다.
- [x] 데이터 시트 함수(`SUMIFS` 등)의 인수에 표를 읽지 않는 일반 식 쓰기: `">="&DATE(2025,1,1)`, `"<"&EOMONTH(B1,0)+1`, `B1-30`, `TEXT(B1,"yyyy-mm")`처럼 날짜 조건으로 집계하는 흔한 수식이 지금은 '지원하지 않는 인수'로 #VALUE!(받는 것은 문자열·숫자·셀·`&`와 UPPER·LEFT 등 텍스트 함수 몇 개). 표 열을 읽지 않는 인수는 계산 엔진에 맡겨 값으로 바꿔 SQL 파라미터로 넘기기 (`docs/features.md` '알려진 한계') (#202)
- [x] AGGREGATE 함수 구현: 지금은 없는 함수라 #NAME?. 함수 1~19(AVERAGE~QUARTILE.EXC), 옵션 0~7(숨긴 행·오류 값·중첩 SUBTOTAL/AGGREGATE 무시), 참조 형식(1~13)과 배열 형식(14~19, k 인수) (IronCalc `AGGREGATE.xlsx` 불일치 2,921개 — 파일 안 함수마다 Excel이 저장한 값 표가 있음) (#203). AGGREGATE 칸은 모두 일치, 같은 파일의 남은 119개는 비교용 일반 함수 쪽(아래 합집합 항목의 PRODUCT, 오류가 든 배열)
- [x] 넘침 결과를 #NUM! 오류로: `EXP(1000)`, `FACT(171)`, `SINH(1000)`, `SUMSQ(1e200)`, `PRODUCT(1e200,1e200)`, 넘치는 `SUM`·`AVERAGE`·`SUMPRODUCT`가 화면에는 #NUM!이지만 `ISERROR`가 FALSE·`IFERROR`가 그대로(무한대 값이 오류로 처리되지 않음) (IronCalc `OVERFLOW_issue_1850.xlsx` 27개). 같은 PR로 묶을 작은 것: `ISODD`·`ISEVEN`의 큰 수(`ISEVEN(1e20)`·`ISEVEN(2^63)`이 Excel TRUE, CellX FALSE — `ISODD_ISEVEN_issue_1876.xlsx` 14개), `VLOOKUP(,D1:E6,2,FALSE)`(빈 찾을 값이 0과 맞음, Excel 2 — `HLOOKUP_VLOOKUP_issue_1912.xlsx` 1개) (#204)
- [x] (opus) LINEST·LOGEST·TREND·GROWTH를 Excel 저장값에 맞추기: known_y가 행이면 known_x의 행이 변수, 2차원이면 같은 모양의 한 변수(그 밖은 #REF!), TREND·GROWTH의 new_x도 같은 배치(한 변수면 new_x 모양 그대로). 맞춤은 평균을 뺀 뒤 1 열 반사를 먼저 하고 열 피벗 Householder QR — 남은 노름이 자기 노름의 5.5e-7 이하인 열은 공선으로 계수·표준오차 0, 자유도에서 뺌(Excel 기준은 `LINEST_cubic.xlsx` Sheet4에서 3.96e-7~7.75e-7 사이로만 확인), 상수 X 열은 계수 0이지만 변수로 셈, 맨 앞 값이 0이면 +노름으로 반사(이 둘은 Sheet3·5의 통계값으로 확인). 데이터의 빈 칸·텍스트는 #VALUE!, 논리값 인수는 "TRUE"/"FALSE" 텍스트·숫자·빈 칸(FALSE)·범위(첫 칸)·생략(기본값)을 받고 배열이면 원소마다 결과의 왼쪽 위 값. 세 파일 233개 중 231개 일치, 남은 2개는 `^`(아래 '나중') (IronCalc `LINEST_cubic.xlsx`·`LINEST_LOGEST_issue_1599.xlsx`·`TREND_GROWTH_issue_1803.xlsx`) (#206)
- [x] 합집합 참조 보완: `AREAS((A4:A13,C4:C13))`=2(지금 1), `INDEX((A4:A13,C4:C13),3,1,2)`의 영역 번호(지금 #REF!), 합집합과 교집합(`SUM((A4:A13,C4:C13) A7:F7)`, 지금 #ERROR!), 다른 시트끼리의 합집합은 #VALUE!, 합집합으로 정의한 이름을 셀에 단독으로 쓰면 #VALUE! (IronCalc `UNION_INTERSECTION.xlsx` 13개), `PRODUCT((B15:B16,B18:B19))`가 #N/IMPL!(`AGGREGATE.xlsx` PRODUCT_6 시트 약 25개). 같은 파일의 작은 것: 오류가 든 배열·합집합을 받은 LARGE·SMALL·PERCENTILE·QUARTILE·MODE.SNGL(`LARGE(B15:B24/(B15:B24>5),2)`)이 그 오류 대신 #VALUE! — 완료(#207). 남음: 셀에 괄호 없이 저장된 `=A1,B1`(Excel은 #VALUE!)은 여전히 첫 참조만 읽음
- [x] SQL Server 명명된 인스턴스(`sqlserver://user@host\SQLEXPRESS/db`): SQL Browser(UDP 1434)에 물어 포트를 찾아 연결 (`docs/features.md` '명명된 인스턴스는 아직 없습니다'). 테스트는 가짜 SQL Browser 응답(UDP)으로 CI의 SQL Server 포트를 알려 주는 방식. Windows 인증(SSPI)은 대상 아님 (#209)
- [x] SQL 편집기 「실행 계획」: DuckDB `EXPLAIN`(선택하면 `EXPLAIN ANALYZE`) 결과를 패널에 글자로 보여 주기 — 1억 행에서 느린 쿼리의 원인(전체 스캔, 조인 순서)을 찾는 용도 (`docs/features.md` '실행 계획 보기는 아직 없습니다') (#210)
- 확인만 함(항목 아님): IronCalc 템플릿 3개(`gantt_project_tracker`·`weekly_timesheet`·`invoice`, 약 250개)와 `DynamicArrays`의 1개는 TODAY·RANDARRAY에 따른 값

## 새로 찾은 항목 (2026-12-12 오후, 신규 기능 우선 — 제품 방향의 후보·`docs/features.md`·CI 호환성·벤치마크)
측정: main 1cf4d4e(#207)의 CI 호환성 — IronCalc 수식 82,927개 중 불일치 359개(대부분 TODAY에 따른 날짜 값과 아래 '나중'의 XIRR·BESSELJ), POI 27,349개 중 54개(TODAY 21개 등). 호환성 쪽은 남은 것이 적어 신규 기능을 먼저 적었습니다. '나중'에 있던 두 신규 기능(데이터 시트 탭 넣기, 대시보드 탭·내보내기)은 조사로 막힌 것이 아니라 범위에서 뺐던 것이라, 제품 방향(2026-12-12)에 따라 범위를 정해 옮겼습니다.
- [x] 폴더에서 가져오기: 폴더 하나와 파일 패턴(`*.csv`, `매출_*.xlsx`)을 고르면 맞는 파일을 모두 한 데이터 시트로 합치고(`import_combined`처럼 열 이름으로 맞추고 `source_file` 열 추가), 연결로 저장해 새로 고칠 때 폴더를 다시 읽어 새로 생긴 파일까지 넣기 — 월별 파일이 쌓이는 실무 흐름과 자동 보고서용(Power Query '폴더에서'). 지금은 여러 파일을 한 번 합칠 수만 있고 새로 고침은 파일 하나(`local_file`)만 됨(`crates/cellx-run/src/refresh.rs`). 새 연결 종류 `local_folder`(경로·패턴·인코딩·xlsx 시트), 파일 이름 순서, 맞는 파일이 없거나 열 구성이 크게 바뀌면 `local_file`처럼 바뀐 구조 확인. 테스트: 임시 폴더에 파일을 추가한 뒤 새로 고침 행 수 (#211)
- [x] (opus) 데이터 시트를 통합 문서 xlsx에 탭으로 넣기: 「xlsx로 저장」의 선택(기본 꺼짐)과 자동 보고서 통합 문서 출력의 선택으로, 일반 시트(IronCalc 저장)와 데이터 시트(`data/xlsx_export.rs` 스트림 쓰기)를 한 파일로. 방법 후보: IronCalc가 쓴 zip에 데이터 시트의 `worksheets/sheetN.xml`을 스트림으로 덧붙이고 `workbook.xml`·`workbook.xml.rels`·`[Content_Types].xml`을 고치며, 스트림 쪽 스타일 번호(`s="3"` 등)를 IronCalc `styles.xml`에 추가한 서식으로 다시 매기기. 1,048,575행을 넘으면 내보내기처럼 `이름 (2)`…로 나눔. 데이터 시트를 참조하는 수식은 지금처럼 값으로 저장(탭은 값만). 메모리는 행 수와 무관해야 함(1천만 행 기준 측정). '나중'에서 옮김(`docs/design/auto-report.md` 2절 제외 항목, `docs/field-test.md` 2절 '데이터 시트 자체는 xlsx에 들어가지 않습니다') (#212)
- [x] 대시보드 인쇄·PDF·그림 내보내기: 대시보드 창에 「인쇄」(인쇄 미리 보기와 같은 시스템 인쇄 창 — PDF는 「PDF로 저장」, `Print.tsx`의 안내와 같음, `@media print`로 대시보드 격자만 가로 방향으로)와 「그림으로 저장」(PNG: 지표 카드·차트 SVG(`ChartSvg`)·피벗 표를 격자 배치대로 한 SVG/캔버스에 그려 저장 대화 상자로). '나중'에서 옮김 (#213)
- [x] 대시보드를 하단 시트 탭으로 열기: 지금은 전체 화면 덮개(`dashboard-overlay`)라 시트와 오가기 불편함. 하단 탭에 대시보드 표시(데이터 시트의 `DB`처럼 구분 표시)로 넣고 탭을 누르면 격자 대신 대시보드를 보여 줌. 탭 순서·이름은 `.cellx`에만 저장(xlsx에는 시트로 쓰지 않음), 탭 오른쪽 클릭으로 이름 바꾸기·삭제. '나중'에서 옮김 (#214)
- [x] SQL 편집기 구문 강조: 키워드·문자열·숫자·주석·식별자에 색(밝은·어두운 테마). `textarea` 뒤에 같은 글꼴의 `<pre>`를 겹치고 `sqlComplete.ts`의 `tokenize`를 그대로 써서 칠함(새 의존성 없이). 데이터 정리의 SQL 단계 편집기에도 적용. 10만 자 문장에서 입력 지연 확인 (`docs/features.md` '구문 강조, 실행 계획 보기는 아직 없습니다') — 완료(#216). 앱에 어두운 테마가 없어 밝은 테마 색만 넣음. 10만 자 키 입력은 배포 빌드·Linux Chromium에서 약 15ms → 25~50ms(Windows WebView2에서는 재지 않음, 한글 IME 조합도 직접 확인하지 못함)
- [x] 셀에 괄호 없이 저장된 합집합을 Excel처럼: `=A1,B1`, `=A1:B2,D6:E7`, `=A1:A5,A6:A10 A4:A8`이 Excel #VALUE!인데 CellX는 첫 참조만 읽음(#207 PR 본문 '제한'). 같은 파일의 `SUM((A1:A5,A6:A10 A4:A8))`=16·`SUM((A1:A5,A6:A10) A4:A8)`=12(교집합이 합집합보다 먼저)와 `multi B2:D7`(이름 합집합과 교집합)=#VALUE!도 확인. IronCalc `UNION_INTERSECTION.xlsx` 불일치 7개(#207 뒤) — 7개가 정확히 어느 칸인지는 로컬 측정으로 확인하지 못했음 — 완료(#215). 7개는 Names 시트 E23(`=A1,B1`)·E12(`=multi`)·G12·B13·B15·B18(파일에서 읽은 이름 `multi`가 첫 참조만)과 Examples J24(FORMULATEXT의 `@INDEX`). 파일 불일치 0
- [x] 데이터 모델 1억 행 피벗 측정: `docs/benchmarks.md` '사실 표 1억 행 피벗(목표 5초)은 아직 재지 않았습니다'. `bench-scale`은 CSV를 만들어 가져오므로 1억 행이면 러너 디스크·60분 제한에 걸릴 수 있어, 사실 표를 DuckDB 안에서 바로 만드는 모델 측정만 따로 돌리는 선택(`--only model` 등)을 넣고 벤치마크 워크플로를 `rows=100000000`으로 실행해 결과를 문서에 적기. 목표를 넘으면 원인(조인 순서·그룹 수)을 적고 항목을 새로 만듦 (#218)

## 새로 찾은 항목 (2026-12-13, 신규 기능 우선 — `docs/features.md` '알려진 한계'·설계 문서·#211 PR 본문·코드 확인)
위 섹션의 남은 항목은 1억 행 측정 하나뿐이라 새로 적었습니다. 모두 문서나 코드에서 지금 안 되는 것을 확인한 항목입니다.
- [x] Power Query 데이터베이스 원본을 CellX DB 연결로 가져오기: 지금은 `Sql.Database`·`PostgreSQL.Database`·`MySQL.Database` 원본이 함수 이름과 인수만 기록되고 적용하면 '데이터베이스 원본은 CellX DB 연결로 따로 가져와야 합니다'로 멈춤(`powerquery/apply.rs`, `docs/design/power-query.md` 2절). 서버·DB 인수와 탐색 레코드(`{[Schema="dbo",Item="Sales"]}[Data]`)로 연결 주소와 `SELECT * FROM 스키마.표`를, 옵션 레코드의 `[Query="…"]`(지금은 텍스트 인수만 모아 빠짐)는 그 쿼리를 쓰는 연결 초안을 만들고, 가져오기 대화 상자에서 비밀번호를 받아 연결을 만든 뒤 뒤 단계(필터·그룹 등)를 그 데이터 시트 위의 파이프라인으로 적용. 서버 문자열 `host:port`·`srv\인스턴스`·`srv,1433`을 각 커넥터 주소로 바꾸고, 쿼리는 기존 커넥터의 읽기 전용 검사를 그대로 거침. 그 밖의 함수(`Odbc.`·`OleDb.`·`Oracle.Database` 등)는 지금처럼 기록만. 테스트: M 코드 → 연결 초안 변환, CI의 PostgreSQL로 적용 (PR #219)
- [x] 폴더 연결에 '하위 폴더 포함' 선택: 지금은 고른 폴더 바로 아래 파일만 읽음(`crates/cellx-core/src/folder.rs` `folder_files`, #211 '제한'). Power Query '폴더에서'(`Folder.Files`)는 하위 폴더까지 읽으므로(월별·지점별 하위 폴더에 파일이 쌓이는 흐름), 연결 설정에 선택(기본 꺼짐, 기존 연결 그대로)을 넣고 켜면 `source_file`에 폴더 기준 상대 경로(`2026/11/매출.csv`), 정렬은 상대 경로 순서, 숨김 폴더는 빼고 1,000개 한도는 전체에 적용. 자동 보고서 출력이 패턴에 걸리는 검사도 하위 폴더를 봄. 테스트: 임시 폴더 아래 하위 폴더에 파일을 추가한 뒤 새로 고침 행 수 (#220)
- [x] (opus) 데이터 시트 함수에 `SUMPRODUCT`와 열 식: 지금 `SUMPRODUCT(orders[qty],orders[price])`·`SUMPRODUCT((orders[region]="서울")*orders[amount])`·`SUM(orders[qty]*orders[price])`는 변환하지 못해 #VALUE!(`bridge.rs` 지원 함수 목록, `docs/features.md` '알려진 한계'). 같은 데이터 시트의 열끼리 사칙연산·비교·`--`를 SQL 식으로 바꿔 한 번의 집계로 실행. Excel 규칙: SUMPRODUCT 범위 안 텍스트·빈 칸은 0, 비교 결과는 TRUE/FALSE라 곱하거나 `--`해야 수가 됨, 모양이 다른 범위는 #VALUE!(다른 데이터 시트의 열은 행 맞춤이 없어 오류). 근거는 지금 일반 시트 SUMPRODUCT 구현(#198)과 POI `Sumproduct.java`. 관계로 이어진 표의 열을 식에 쓰는 것은 이번 범위 밖 (#221)
- [x] (opus) 피벗 테이블 슬라이서: 지금 슬라이서는 표에만 만들 수 있음(`docs/features.md` '알려진 한계', `slicers.rs`). xlsx를 읽을 때도 `tableSlicerCache`만 보므로(`ooxml.rs`) 피벗에 연결된 Excel 슬라이서는 읽지 않음 — 실사용 점검표(`docs/field-test.md` 1절)가 '피벗 테이블·슬라이서'를 확인 항목으로 둠. 피벗 필드 슬라이서를 만들고 누르면 그 피벗의 필드 필터(#66)를 바꿈, 데이터 시트·데이터 모델 피벗도 같은 방식(정의는 `.cellx`), 시트 범위 피벗은 xlsx에 Excel 2010 피벗 슬라이서(`slicerCacheDefinition`의 `pivotTables`·`tabular` 항목)로 쓰고 읽기. 한 슬라이서를 여러 피벗에 잇는 것(보고서 연결)은 형식만 읽고 화면은 피벗 하나부터. Excel에서 직접 열어 보지 못하므로 openpyxl·문서 구조로 확인한 범위를 PR에 적기 (#222)
- [x] 페이지 설정 보존과 사용자 지정 여백: xlsx를 저장할 때 `printOptions`를 눈금선·머리글만으로 다시 써 '페이지 가운데 맞춤'(`horizontalCentered`·`verticalCentered`)이 없어지고, `fitToWidth="2"`처럼 1이 아닌 '자동 맞춤' 쪽수는 한 쪽(또는 너비 한 쪽) 맞춤으로 바뀌며, 첫 페이지 번호(`firstPageNumber`·`useFirstPageNumber`), 페이지 순서(`pageOrder`), 첫 페이지·홀짝 다른 머리글/바닥글(`differentFirst`·`differentOddEven`, `firstHeader`·`evenHeader`)도 빠짐(`ooxml.rs` `page_xml_parts`·`parse_page`). 이 값을 읽고 그대로 쓰고, 인쇄 미리 보기·인쇄에 가운데 맞춤·N×M 쪽 맞춤·첫 페이지 번호를 반영. 함께 인쇄 창의 여백에 '사용자 지정…'(위·아래·왼쪽·오른쪽·머리글·바닥글, cm, 가운데 맞춤 선택) — 지금은 보통·넓게·좁게만(`docs/features.md` '알려진 한계'). 테스트: 이 속성이 든 xlsx 열기·저장 왕복 (#225)
- [x] 데이터 정리 SQL 단계 편집기의 「실행 계획」: SQL 편집기에는 있지만 SQL 단계 편집기에는 없음(`docs/features.md` 'SQL 편집기', #210). 앞 단계와 이 SQL까지 컴파일한 파이프라인 SQL(미리 보기와 같은 것)에 `EXPLAIN`(선택하면 `EXPLAIN ANALYZE`)을 걸어 같은 패널에 보여 주기 — 1천만 행 파이프라인에서 어느 단계가 느린지 찾는 용도. 같은 읽기 전용 검사, vitest와 코어 테스트 (#223)

## 새로 찾은 항목 (2026-12-13 오후, 신규 기능 우선 — `docs/features.md` '알려진 한계'·#214·#216·#221·#222 PR 본문·코드 확인)
위 섹션의 남은 항목은 진행 중인 페이지 설정 하나뿐이라 새로 적었습니다. 모두 문서·PR 본문이나 코드에서 지금 안 되는 것을 확인한 항목입니다.
- [x] 서식 복사(Format Painter): 홈 탭에 붓 단추. 한 번 누르면 다음 선택 한 번에, 두 번 누르면 Esc나 다시 누를 때까지 계속 적용(Excel과 같음). 옮기는 것은 「선택하여 붙여넣기 → 서식」과 같은 범위(표시 형식·글꼴·채우기·테두리·맞춤·조건부 서식·병합)이고, 원본보다 큰 영역에는 원본 모양을 되풀이해 칠함. 행·열 머리글 전체를 고른 경우는 행 높이·열 너비도. 적용은 실행 취소 한 번으로 되돌림. 지금 앱에는 이 단추가 없음(`Ribbon.tsx`·`i18n.ts`에 해당 라벨 없음, `docs/features.md`에도 없음). 단축키 없음, vitest로 칠하기·되풀이·실행 취소 확인 (#226)
- [x] 데이터 시트 함수에 통계 집계와 고유 개수: `MEDIAN`·`STDEV.S`·`STDEV.P`·`VAR.S`·`VAR.P`·`PERCENTILE.INC`·`QUARTILE.INC`(DuckDB `median`·`stddev_samp`·`quantile_cont` 등), `COUNTA(UNIQUE(orders[customer]))`·`ROWS(UNIQUE(…))`(고유 개수, `COUNT(DISTINCT …)`)를 받기 — 지금 지원 함수는 SUM~XLOOKUP·SUMPRODUCT뿐(`bridge.rs` 34행)이라 1천만 행 데이터에서 흔한 중앙값·고유 고객 수가 #VALUE!. 같은 PR로 `AVERAGE`·`MIN`·`MAX`·`COUNT`의 인수에도 #221의 열 식을 받기(`AVERAGE(orders[amount]*2)`, `docs/features.md` '알려진 한계'). Excel 규칙: 범위 안 텍스트·빈 칸·논리값은 무시, 값이 모자라면 `STDEV.S`·`VAR.S`는 #DIV/0!, PERCENTILE의 k가 0~1 밖이면 #NUM!, `UNIQUE`는 대소문자를 구분하지 않음(`"a"`와 `"A"`는 같은 값). 일반 시트의 같은 수식과 결과를 비교하는 코어 테스트 (#227)
- [ ] 데이터 시트 열 식의 텍스트 → 숫자 변환을 Excel처럼: 지금은 DuckDB `TRY_CAST(trim(x) AS DOUBLE)`이라 Excel이 산술에서 숫자로 읽는 `"1,000"`·`"50%"`·`"$5"`·`"2026-01-05"`(날짜 일련번호)가 #VALUE!(#221 '확인하지 못한 것', `docs/features.md` '알려진 한계'). 계산 엔진의 텍스트 → 숫자 규칙(일반 시트의 `="1,000"*1`)과 같은 결과가 나오도록 SQL 매크로나 미리 정한 패턴으로 바꾸고, 일반 시트 결과와 표로 비교하는 테스트. SUMPRODUCT의 범위 인수 안 텍스트는 지금처럼 0
- [ ] 어두운 테마: 보기 탭(또는 설정)에 '시스템 따라·밝게·어둡게'. `styles.css`의 하드코딩 색을 `:root` 변수로 옮기고 어두운 값을 정의(지금 변수는 12개뿐), 격자 캔버스의 눈금선·머리글·선택 색, 대화 상자, SQL 구문 강조의 어두운 색(#216 '앱에 어두운 테마가 없어 밝은 테마 색만')까지. 셀 채우기·글꼴 색은 문서 색이라 그대로 두고, 자동(검정) 글꼴 색도 Excel처럼 그대로. 선택은 앱 설정에 저장(파일에는 쓰지 않음). vitest로 테마 전환과 변수 적용 확인
- [ ] (opus) 슬라이서 보고서 연결: 슬라이서 하나를 같은 원본의 여러 피벗 테이블에 연결하고(슬라이서 오른쪽 클릭 → 「보고서 연결...」에서 피벗 고르기), 누르면 연결된 피벗의 필드 필터를 함께 바꿈. 지금은 피벗 하나에만 연결되고 xlsx의 여러 피벗 연결은 첫 피벗만 거름(`docs/features.md` '알려진 한계', #222). xlsx는 `slicerCacheDefinition`의 `pivotTables`에 여러 피벗을 적어 읽고 쓰며(같은 피벗 캐시를 쓰는 피벗만 연결 가능 — Excel 규칙), 데이터 시트·데이터 모델 피벗은 `.cellx` 정의에 연결 목록. 피벗 캐시 공유·xlsx 구조가 여러 모듈에 걸쳐 (opus)
- [ ] 사용자 지정 보기에 확대/축소와 틀 고정: 지금은 창 크기·확대/축소·틀 고정을 저장하지 않음(`docs/features.md` '알려진 한계', `book.rs`의 `customSheetView` 쓰기). Excel `customSheetView`의 `scale` 속성과 `<pane>` 자식(틀 고정 `xSplit`·`ySplit`·`topLeftCell`·`state="frozen"`)으로 읽고 쓰며, 보기를 표시하면 확대/축소·틀 고정을 바꿈. 창 크기는 CellX에 창 안 통합 문서 창이 없어 대상 아님. 같은 `customSheetView`를 다루는 '페이지 설정 보존' 항목(진행 중)이 머지된 뒤 진행
- [ ] 대시보드 탭을 끌어서 옮기기: 지금 대시보드 탭은 오른쪽 클릭 메뉴로만 옮기고 시트·데이터 시트 탭 뒤에만 놓임(#214 '제한'). 시트 탭처럼 끌어서 대시보드끼리 순서를 바꾸고, 시트 탭 사이에 놓을 수 있게(순서는 `.cellx`에만 저장, xlsx 시트 순서에는 영향 없음). vitest로 순서 저장 확인
- [ ] (opus) 배열 인수의 논리값: 계산 엔진의 `AVERAGE(A1:A6>0)`은 TRUE/FALSE를 수로 세어 0.67인데, Excel 함수 문서는 배열·참조 인수의 논리값을 무시한다고 적음(→ #DIV/0!, 데이터 시트의 열 식은 이렇게 동작). `MIN`·`MAX`·`COUNT`·`MEDIAN` 등도 확인하고, IronCalc·POI 테스트 파일에서 근거를 찾아 맞추기(수식 엔진 전반)

## 사용자 확인 필요
- Power Query가 든 Excel 샘플 파일: `docs/design/power-query.md` 4절의 DataMashup 이진 구조·UTF-16 인코딩·메타데이터 모양은 명세를 기억에 따라 구현했고 Excel이 만든 파일로 확인하지 못했습니다(호환성 코퍼스에 없음). 쿼리 몇 개(필터·형식 변경·그룹·병합·피벗 해제)가 든 xlsx를 주시면 테스트 자료로 넣어 확인하겠습니다.
- 데이터 모델의 xlsx 저장(`docs/design/data-model.md` 4절): 관계·측정값·모델 피벗은 `.cellx`에만 저장하고 xlsx에는 결과 값만 씁니다. Excel이 여는 `xl/model/item.data`(MS-XLDM 이진 형식)를 쓰려면 큰 작업이 필요하고 1억 행을 xlsx에 넣는 것은 제품 방향과도 맞지 않아 하지 않기로 설계했습니다. 그래서 Excel에서는 모델 피벗을 새로 고칠 수 없습니다 — 이대로 괜찮은지 확인이 필요합니다.
- 데이터 모델이 있는 Excel 샘플 파일: Excel의 데이터 모델(관계 1개 이상, 측정값, 모델 피벗, 가능하면 `CUBEVALUE` 수식)이 든 xlsx를 주시면 관계 읽기('나중')를 진행할 수 있습니다. 호환성 코퍼스(POI 353개)에는 그런 파일이 없습니다.
- VBA 사용자 함수(`xffvol`, `gencost`, `INDGENCOST` 등, Enron 표본 약 1,400셀과 그것을 읽는 셀): 지금은 Excel처럼 #NAME?. 열 때 저장된 값을 그대로 두고 그 칸만 다시 계산하지 않는 선택지(LibreOffice와 비슷)가 있으나, 입력을 바꿔도 값이 안 바뀌어 틀린 값을 믿게 될 수 있어 판단이 필요합니다.

- 자동 보고서의 메일 알림(`docs/design/auto-report.md` 2절): SMTP 계정이나 외부 발송 서비스가 필요해 설계에서 뺐고 웹후크(Slack·Teams·일반 JSON)만 넣었습니다. 메일이 꼭 필요하면 쓸 계정·서비스를 정해 주세요.
- 자동 보고서의 OS 작업 스케줄러 등록 방식(설계 5.2절): 앱이 등록 문구(Windows `schtasks`·XML, macOS launchd, Linux systemd·crontab)를 만들어 복사·저장하게만 하고, 앱이 직접 등록하지는 않기로 설계했습니다(관리자 권한·Windows 암호 입력·서명 문제). 직접 등록까지 원하시는지 확인이 필요합니다.
- 서버(창 없는 Linux 등)에서 실행할 때 자격 증명을 환경 변수(`CELLX_SECRET_<키>`, 출처 고정)로 받기로 했습니다. crontab·서비스 파일에 평문으로 남게 되므로 이 방식이 괜찮은지 확인이 필요합니다.

## 나중
- [ ] (opus) 정수 지수 거듭제곱 `^`의 끝자리를 Excel에 맞추기: CellX는 `powf`라 `1000004^3`이 1.0000120000480001e18(정확히 반올림한 값은 1.000012000048e18). `LINEST_cubic.xlsx` Sheet4 m=1000000의 두 칸(F13·H13)이 이 차이로 2.6e-8 어긋나고, 같은 거듭제곱을 값으로 넣으면 Excel과 맞음(`test_cellx_linest_excel.rs`). Excel `^`가 정수 지수를 곱셈으로 계산하는지 근거를 찾지 못했고, 모든 수식의 `^`에 영향을 주므로 근거 없이 바꾸지 않음
- [ ] (opus) 반복 계산 결과를 Excel에 맞추기: POI 57535(`iterate="1"`, 기본 100회·0.001)에서 Excel E5=1.33333326, CellX 1.3333333326. 2026-12-11 조사: E5=0.1*(E4+E6), E6=E4+E5를 0에서 차례로 반복하면 Excel 값은 정확히 8번째, CellX 값은 10번째 반복 값. 최대 변화 0.001 규칙이면 5번째에서 멈춰야 하므로(변화 0.00066), 저장값은 편집하며 여러 번 다시 계산한 횟수(다시 계산할 때마다 한 번 이상 반복)에 달린 것으로 보임 — 파일만으로는 재현할 수 없어 보류. Excel의 반복 순서·종료 규칙 문서 근거를 찾으면 다시 봄
- [ ] (opus) BESSELJ(10,1)·BESSELJ(10,7)(±10, 4개): Excel J1(10)=0.04347224965(실제 0.04347274617). 2026-12-11 조사: Excel은 Numerical Recipes `bessj`와 같은 구조 — n<x면 J0·J1에서 위로 점화(Excel의 J7(10)이 Excel J0(10)·J1(10)에서 점화한 값과 끝자리까지 같음), n≥x면 따로 계산(J10(10)은 맞음). x<8의 J0·J1은 NR 유리 근사와 끝자리까지 같음. x≥8에서는 J0도 NR과 6e-11 다르고(상수 π/4·2/π를 정밀값으로 바꿔도 안 맞음), A&S 9.4.3/9.4.6 근사·한켈 점근 전개(항 수 0~7)·작은 x 근사를 x=10에 쓴 값 모두 Excel J1과 다름. x≥8의 J1 근사식 근거를 찾기 전에는 보류(J1을 맞추면 J7도 점화로 따라옴)
- [ ] (opus) xlsx 데이터 모델의 관계 읽기: `workbook.xml`의 `x15:dataModel`(`modelRelationships`)과 모델 표의 원본(시트 표)을 읽어 데이터 시트와 관계로 만들기. Excel이 만든 샘플 파일이 없어 연결 파트 구조를 확인할 수 없음('사용자 확인 필요' 참고). 측정값·모델 안 데이터(`item.data`)는 대상 아님(`docs/design/data-model.md` 4절)
- [ ] (opus) `CUBEVALUE`·`CUBEMEMBER` 일부: 모델 읽기가 생기기 전에는 Excel 파일의 큐브 함수를 계산할 수 없어 효과가 적음. CellX 안에서는 관련 표 조건의 `SUMIFS`(데이터 모델 7단계)로 대신함
- [ ] (opus) XIRR 수렴 정밀도: Excel 값과 1e-8 정도 차이 (IronCalc XIRR·XNPV 15개), IRR이 0 근처에서 다른 근 (IRR 2개). 조사 결과: CellX 값이 정확한 근(40자리 계산)에 더 가깝고 Excel 값은 근에서 최대 1e-8 떨어져 있음. 뉴턴(해석·수치 미분)·할선법 여러 종료 조건으로 Excel 값을 재현하지 못함 — Excel 알고리즘 근거를 찾기 전에는 보류
