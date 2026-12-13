# 설계: SQL 편집기

상태: 1~4단계 구현(코어 검사·미리 보기·저장, 편집기 화면, 파이프라인 SQL 단계 코어와 화면·레시피로 저장). 5단계(벤치마크) 남음. 백로그 '확장'의 SQL 편집기 항목과 그 하위 단계가 이 문서를 따릅니다.

## 1. 목표

- 데이터 시트 전체에 **DuckDB SQL을 직접** 쓰고, 결과를 미리 본 뒤 **새 데이터 시트**로 저장합니다.
  - 예: `sales`(1천만 행)와 `customers`를 조인하고 윈도 함수로 고객별 순위를 매긴 결과를 `top_customers`로 저장. 데이터 정리 단계로는 여러 단계와 중간 시트가 필요한 일을 SELECT 한 문장으로 합니다.
- 편집기는 SQL을 아는 사용자를 위한 '고급' 도구입니다. 표·열 이름 자동 완성, `Ctrl+Enter` 실행, 실행 중 경과 시간과 취소, 끝난 뒤 걸린 시간·행 수를 보여 줍니다.
- **읽기 전용**: 사용자 SQL은 데이터를 바꾸거나 파일·네트워크에 닿지 못합니다. 결과를 데이터 시트로 쓰는 일은 CellX가 감싼 `CREATE OR REPLACE TABLE … AS SELECT`만 합니다.
- 같은 SQL을 데이터 정리 파이프라인의 **'SQL 단계'** 로도 씁니다(아래 2절 판단). 그러면 저장·다시 실행·자동 보고서(`cellx run`)·의존 순서를 기존 파이프라인 코드가 그대로 처리합니다.

## 2. 범위와 제외

### 범위 (이번 설계의 단계들)
- 읽기 전용 검사 강화(4절): 단일 `SELECT`/`WITH … SELECT`/`VALUES`(DuckDB 파서가 SELECT로 읽는 문장)만, 테이블 함수 금지, `FROM` 대상은 **존재하는 데이터 시트 또는 같은 문장의 CTE 이름**만(파일 경로를 표 이름으로 쓰는 replacement scan 차단), 다른 카탈로그·스키마 금지, 매개변수(`?`·`$1`) 금지. `DQUERY`·AI 분석·SQL 편집기·SQL 단계가 같은 검사를 씁니다.
- 미리 보기: 결과의 처음 200행·열 이름·DuckDB 형식, 걸린 시간. 데이터 시트를 만들지 않습니다.
- 실행: 결과를 새 데이터 시트로(이름 검사, 기존 시트 덮어쓰기는 확인 후, **쿼리가 읽는 시트에는 덮어쓰기 금지**), 진행률·취소·경과 시간(기존 데이터 작업 `query` 종류), 끝난 뒤 행 수·걸린 시간.
- 편집기 화면: 지금의 SQL 패널(`App.tsx` `SqlPanel`)을 바꿉니다. 자동 완성(표·열·별칭·함수·키워드), `Ctrl+Enter`, 실행 기록(최근 20개), 오류 위치 표시(DuckDB 오류 메시지의 `LINE n:`), 미리 보기 격자.
- 파이프라인 'SQL 단계': `TransformStep::Sql`, 앞 단계 결과를 `input`이라는 이름으로 읽음, 다른 데이터 시트도 읽을 수 있음(조인 단계처럼 의존 표로 기록). 편집기의 '레시피로 저장'은 SQL 단계 하나짜리 파이프라인을 만듭니다.
- 벤치마크와 기능 문서.

### '정리 파이프라인의 SQL 단계'로 넣을지 — 넣음
- 넣는 이유
  - 편집기에서 만든 시트를 원본이 바뀐 뒤 **다시 만들 방법**이 필요합니다. 따로 '저장된 쿼리' 저장소를 만들면 저장(`project.rs`)·자동 보고서의 정리 단계와 의존 순서(`report.rs`의 `required_join_tables` 사용처)·데이터 정리 화면의 목록을 한 벌 더 만들어야 합니다. 파이프라인의 단계 하나로 넣으면 이것들을 그대로 씁니다.
  - 정리 단계로 표현하기 어려운 일(여러 표 조건 조인, `QUALIFY`, 복잡한 `CASE`, 문자열 함수)을 기존 레시피 중간에 끼울 수 있습니다. Power Query의 '사용자 지정 열'에 M 식을 쓰는 것과 같은 탈출구입니다.
- 정한 규칙
  - 앞 단계 결과는 CTE `input`(소문자, 대소문자 구분 없음)으로 읽습니다. 같은 이름의 데이터 시트가 있으면 SQL 단계 안에서는 CTE가 가립니다(편집기가 경고).
  - 결과 열은 계획할 때 DuckDB로 알아냅니다(4.3). 레시피만으로는 모르므로 `compile_with_options`처럼 호출자가 넘겨 줍니다.
  - 증분 실행은 하지 않습니다(조인·집계처럼 행 단위가 아님). 증분 실행에서 SQL 단계가 있으면 지금 메시지에 'SQL 단계'를 더해 거부합니다.
  - SQL 단계 결과의 `_rid`는 `row_number() OVER ()`로 새로 매깁니다. 순서는 사용자 SQL의 `ORDER BY`를 따르고, 없으면 DuckDB의 삽입 순서 보존(`preserve_insertion_order`, 기본 켜짐)에 맡깁니다.

### 제외 (이유)
- **쓰기 SQL**(`INSERT`·`UPDATE`·`DELETE`·`CREATE`·`ALTER`·`COPY`·`EXPORT`·`ATTACH`·`SET`·`PRAGMA`·`INSTALL`·`LOAD`·`CALL`): 데이터 시트의 변경 기록(버전·캐시 무효화·_rid 순서)이 CellX 코드를 거쳐야 맞습니다. 셀 편집·정리 단계로 합니다.
- **파일·네트워크 읽기**(`read_csv`·`read_parquet`·`read_json`·`glob`·`FROM 'a.csv'`·`httpfs`): 가져오기 대화 상자(인코딩·로캘 처리)와 자격 증명이 있는 커넥터로 합니다. 확장 자동 설치·로드는 이미 꺼져 있습니다(`data.rs` `configure`).
- **원격 DB에 직접 SQL**: 이미 DB 커넥터(`cellx-connect`, 원격 DB의 읽기 전용 트랜잭션)가 있습니다. 편집기는 CellX 안의 데이터 시트만 다룹니다.
- **수식 셀 값을 매개변수로**: `DQUERY`가 이미 합니다. 편집기와 SQL 단계는 매개변수를 받지 않습니다(자동 보고서에서 같은 결과가 나와야 함).
- **여러 문장 한 번에 실행, 스크립트 변수**: 한 번에 한 SELECT. 여러 결과가 필요하면 SQL 단계를 여러 레시피로 나눕니다.
- **구문 강조·서식 정리·실행 계획(EXPLAIN) 보기**: 첫 버전은 자동 완성과 오류 위치까지. 구문 강조와 실행 계획 보기는 뒤에 추가했습니다(아래 6.4).
- **Power Query `Value.NativeQuery` 가져오기**: 원본 DB의 SQL이라 DuckDB 데이터 시트에 그대로 쓸 수 없습니다.
- **결과 시트의 '다시 실행' 연결(결과 시트에 SQL을 붙여 두기)**: 레시피로 저장하면 같은 일을 하므로 따로 두지 않습니다.

## 3. Excel 대응과 근거

Excel에는 통합 문서 안 데이터에 SQL을 직접 쓰는 기능이 없습니다. 가까운 기능과 그 동작을 따르는 부분:

| 동작 | Excel·Microsoft 도구 | CellX 설계 | 근거 |
|---|---|---|---|
| SQL 결과를 표로 | Power Query '데이터 가져오기 → 데이터베이스 → 고급 옵션 → SQL 문'(원본 DB에서 실행), 옛 Microsoft Query(`MSQuery`) | 데이터 시트 대상으로 실행해 새 데이터 시트로 | 알려진 Excel UI 동작, 이번에 직접 확인 못함 |
| 기본은 읽기만 | Power Query의 네이티브 쿼리는 첫 실행 때 승인을 묻고, 데이터를 바꾸는 문장은 권장하지 않음 | 쓰기·파일 접근 문장은 검사에서 거부(승인 대화 상자 없음) | 같음, 직접 확인 못함. CellX 기존 원칙(`docs/features.md` '보안 원칙')을 따름 |
| 저장해 다시 실행 | 쿼리는 통합 문서에 저장되고 '새로 고침'으로 다시 실행 | SQL 단계 레시피로 저장, 데이터 정리 '실행'·자동 보고서로 다시 실행 | 기존 파이프라인 동작 |
| 사용자 지정 단계 | Power Query '사용자 지정 열'(M 식), 고급 편집기 | 파이프라인 중간의 SQL 단계(앞 단계 결과 = `input`) | 설계 판단 |
| 자동 완성 | Power Query 고급 편집기의 IntelliSense(함수·단계 이름) | 표·열·별칭·DuckDB 함수·키워드 | 알려진 동작, 직접 확인 못함 |
| 실행 시간·취소 | Power Query 새로 고침의 '취소'와 진행 표시(행 수) | 경과 시간·진행률·취소(DuckDB `interrupt`), 끝난 뒤 걸린 시간·행 수 | 기존 데이터 작업(`data_jobs.rs`) |

### 현재 코드에서 확인한 것 (설계 당시, 1단계에서 `sql_guard`로 고침)
- `DataStore::validate_user_select`(`data.rs`): `;`로 여러 문장 거부 → `json_serialize_sql`로 SELECT만 통과 → JSON에 `TABLE_FUNCTION`이 있으면 거부. `DQUERY`(`bridge.rs`), SQL 패널(`Workbook::create_table_from_query`), AI의 SQL 미리 보기(`ai_commands.rs`)가 씁니다.
  - 빈틈: `FROM '/경로/a.csv'`·`FROM 'a.parquet'`처럼 따옴표 이름을 쓰면 DuckDB의 replacement scan이 파일을 읽는데, JSON에서는 `BASE_TABLE`로 보여 지금 검사를 통과할 수 있습니다(4.1에서 막음. 실제 직렬화 모양은 1단계 테스트로 확인 — 이번 설계 중 DuckDB를 직접 돌려 보지 못함).
  - `;` 검사가 문자열 안의 `;`(`WHERE note = 'a;b'`)까지 거부합니다. 파서의 문장 수로 바꿉니다.
- `DataStore::create_table_from_sql`: `CREATE OR REPLACE TABLE t AS SELECT row_number() OVER () AS _rid, * FROM (sql)`, `monitored`(진행률·취소)로 감쌈, 버전 갱신(`touch`).
- 화면: `SqlPanel`(`App.tsx` 4273행)은 `textarea` + 결과 시트 이름 + '실행'뿐이고 미리 보기·자동 완성·시간 표시가 없습니다. 실행은 `query_to_table` → `data_jobs::run(…, "query", …)`이라 진행률·취소(`cancel_data_job`)·시작 시각은 이미 있습니다.
- 확장 자동 설치·로드 끔(`autoinstall_known_extensions`·`autoload_known_extensions = false`). `enable_external_access = false`는 데이터베이스 전체 설정이라 쓸 수 없습니다 — 가져오기·내보내기(`read_csv`·`COPY`·`ATTACH`)가 같은 데이터베이스에서 돌기 때문입니다.
- 파이프라인 계획(`DataStore::plan_transform`)은 열 피벗 해제의 형식 확인을 위해 앞 단계까지의 계획으로 `LIMIT 0` 탐침을 돌립니다. SQL 단계의 결과 열도 같은 방식으로 알아냅니다.
- 자동 보고서의 의존 순서(`report.rs`)와 증분 실행의 덮어쓰기 금지(`data.rs`)는 `TransformPipeline::required_join_tables`를 씁니다.

## 4. 읽기 전용 보장

### 4.1 검사 (`crates/cellx-core/src/sql_guard.rs`, 새 모듈)
순서대로, 하나라도 걸리면 `CellxError::UnsafeSql(이유)`.
1. 끝의 `;`와 공백을 뗌. 빈 문장이면 오류.
2. 문장 수: `json_serialize_sql` 결과의 `statements` 배열 길이가 1이어야 함(1단계 확인: `SELECT 1; SELECT 2`는 두 원소로 나옴. `extract_statements`는 쓰지 않음). 문자열 안의 `;`는 허용.
3. `json_serialize_sql(?)`: `error: true`면 그 메시지(SELECT가 아닌 문장은 여기서 걸림). `WITH`·`WITH RECURSIVE`·`VALUES`·`FROM t`·`UNION`·`QUALIFY`·`SELECT … PIVOT (…)`은 통과. `PIVOT t ON …` 문장 꼴은 DuckDB 2.0.1이 직렬화하지 못해("Only SELECT statements can be serialized") 거부됩니다.
4. JSON 전체를 돌며
   - `TABLE_FUNCTION` → 거부(지금과 같음). `SHOW_REF`(`DESCRIBE`·`SUMMARIZE`·`SHOW`) → 거부.
   - `BASE_TABLE`: `catalog_name`이 비어 있고 `schema_name`이 비었거나 `main`이며(`qualified_name.path`도 두 단계 이하), `table_name`이 **보이는 CTE 이름**(그 CTE를 정의한 쿼리 안, CTE 본문에서는 자기와 앞의 CTE만)이거나 **존재하는 데이터 시트**(대소문자 무시, `canonical_table`, `_cellx_` 내부 표 제외)여야 함. 아니면 "데이터 시트 '…'가 없습니다"(파일 경로처럼 보이면 "파일은 데이터 → 가져오기로 여세요"). 이것이 replacement scan을 막습니다.
   - `PARAMETER` 식 → 거부("매개변수는 쓸 수 없습니다", `DQUERY`는 셀 참조로 값을 넣음).
   - `FUNCTION`의 `function_name`이 금지 목록에 있으면 거부: `getenv`, `current_setting`, `read_*`로 시작하는 이름, `query`, `query_table`. 목록은 DuckDB를 올릴 때 다시 봅니다(1단계에 `duckdb_functions()`에서 이름에 `read`·`file`·`env`·`setting`이 들어가는 스칼라 함수를 찾는 테스트를 두어, 새 함수가 생기면 테스트가 깨지게 함).
5. 결과: `SqlAnalysis { tables: Vec<String> /* 실제 데이터 시트 이름, CTE 제외, 나온 순서 */, ctes: Vec<String> }`.

- 검사 비용은 파싱 한 번(수 ms)이라 `DQUERY` 캐시 앞에서도 그대로 둡니다.
- 실행은 검사한 문장을 그대로 감싸기만 합니다: 미리 보기 `SELECT * FROM (sql) AS _q LIMIT 200`, 저장 `create_table_from_sql`. 검사와 실행 사이에 문장을 바꾸지 않으므로 검사가 본 것이 실행됩니다.
- 실행할 때는 `SELECT * FROM (\n<sql>\n) AS _q`로 감쌉니다(줄바꿈은 끝 `--` 주석이 닫는 괄호를 먹지 않게). 결과에 데이터 시트의 내부 행 번호 `_rid`가 섞이면(`SELECT * FROM sales`) `EXCLUDE (_rid)`로 뺍니다(`DataStore::prepare_user_select`).
- 2차 방어(1단계 확인): DuckDB 2.0.1은 `BEGIN TRANSACTION READ ONLY`를 지원하고, 그 안의 `INSERT`는 "Cannot write to database … read-only mode"로 거부됩니다(`read_only_transactions_refuse_writes` 테스트). 미리 보기(`preview_user_select`, AI SQL 미리 보기 포함)는 그 안에서 실행하고 끝나면 `ROLLBACK`합니다. 결과 시트 저장은 쓰기이므로 검사만으로 보장합니다.

### 4.2 결과 시트 쓰기 규칙 (`Workbook::run_sql_to_table`)
- 이름은 `is_valid_table_name`. 쿼리가 읽는 데이터 시트(`SqlAnalysis::tables`)와 같은 이름이면 거부(실행 중 원본을 바꾸는 일과, 실패하면 원본을 잃는 일을 막음 — 파이프라인 규칙과 같음).
- 이미 있는 다른 데이터 시트면 `replace: true`일 때만 바꿉니다. 화면은 확인 대화 상자를 띄웁니다. 그 시트를 쓰는 수식·피벗·관계는 기존 데이터 시트 교체와 같이 처리합니다(`reclassify_bridges`·`recalc`, 모델 관계 상태).
- 실행은 `monitored` 작업. 취소되면 `CREATE OR REPLACE`가 끝나지 않았으므로 기존 시트가 그대로입니다(1단계 테스트로 확인).
- 돌려주는 값: `SqlRun { table: TableInfo, elapsed_ms, rows }`.

### 4.3 SQL 단계의 결과 열
- `plan_transform`이 SQL 단계 앞까지 계획(`prefix plan`)한 뒤 `WITH input AS (SELECT * EXCLUDE (_rid) FROM (<prefix sql>)) <user sql>`을 `DESCRIBE`(또는 `LIMIT 0` 준비)해 열 이름을 얻고, `compile_with_options`에 `sql_columns: HashMap<단계 번호, Vec<String>>`로 넘깁니다(열 피벗 해제의 `text_unpivots`와 같은 방식).
- 앞 단계 계획의 매개변수(`TransformPlan::parameters`)는 그대로 이어 붙입니다. 사용자 SQL에는 매개변수가 없으므로(4.1) 번호가 겹치지 않습니다.
- 결과 열 이름이 겹치면(`SELECT a, a`) DuckDB가 감싼 하위 질의에서 `a_1`처럼 바꿉니다(3단계 확인, 편집기의 '데이터 시트로 저장'과 같은 결과). 탐침 결과에는 `ensure_unique_columns`를 한 번 더 겁니다. `_rid` 열을 내보내면 거부합니다(CellX 내부 열).

## 5. 자동 완성

- 화면에서만 계산합니다(키 입력마다 백엔드 호출 없음). 재료는 이미 화면에 있는 `TableInfo[]`(표·열·형식)와, 편집기를 열 때 한 번 받는 DuckDB 함수 이름 목록(`sql_functions` 명령: `SELECT DISTINCT function_name FROM duckdb_functions() WHERE function_type IN ('scalar','aggregate','macro')`, 4.1 금지 목록 제외).
- 순수 모듈 `apps/desktop/src/sqlComplete.ts`(vitest로 시험):
  - 커서 앞 텍스트를 간단히 토큰으로 나눔(문자열·주석·따옴표 이름은 한 토큰, 그 안에서는 제안 안 함).
  - `FROM`·`JOIN` 바로 뒤 → 데이터 시트 이름(파이프라인 SQL 단계에서는 `input` 먼저).
  - `이름.` 뒤 → 그 표 또는 별칭(`FROM sales s`, `JOIN customers AS c`)의 열.
  - 그 밖 → 문장의 `FROM`·`JOIN`에 나온 표들의 열(앞), 함수, 키워드 순. 접두어 일치(대소문자 무시), 한글 이름도 같음.
  - 넣는 텍스트: 이름이 `[A-Za-z_가-힣][A-Za-z0-9_가-힣]*` 꼴이고 키워드가 아니면 그대로, 아니면 `"…"`(안의 `"`는 `""`).
- 화면: `textarea` 위에 겹친 목록(↑↓·Enter·Tab·Esc), `Ctrl+Space`로 직접 열기. 편집기 라이브러리(CodeMirror 등)는 들이지 않습니다 — 의존성과 번들 크기를 늘리지 않고, 위 규칙이면 충분합니다.

## 6. 데이터 구조

### 6.1 코어
```rust
// crates/cellx-core/src/sql_guard.rs
pub struct SqlAnalysis {
    /// 실제 데이터 시트 이름(canonical), CTE 제외, 처음 나온 순서, 중복 없음.
    pub tables: Vec<String>,
    pub ctes: Vec<String>,
}
impl DataStore {
    /// 4.1 검사. 기존 `validate_user_select`는 이것을 부르는 얇은 함수로 남김.
    pub fn analyze_user_select(&self, sql: &str) -> Result<SqlAnalysis>;
    /// 처음 `limit`행 미리 보기(시트를 만들지 않음).
    pub fn preview_user_select(&mut self, sql: &str, limit: usize) -> Result<SqlPreview>;
}
pub struct SqlPreview {
    pub columns: Vec<ColumnInfo>,   // 이름 + DuckDB 형식 + ColumnKind
    pub rows: Vec<Vec<Scalar>>,
    pub truncated: bool,            // limit보다 많음(전체 행 수는 세지 않음)
    pub elapsed_ms: u64,
}
// workbook.rs
impl Workbook {
    pub fn preview_sql(&mut self, sql: &str, limit: usize) -> Result<SqlPreview>;
    /// 4.2 규칙. 기존 `create_table_from_query`는 replace=true로 이것을 부름.
    pub fn run_sql_to_table(&mut self, sql: &str, table: &str, replace: bool) -> Result<SqlRun>;
}
pub struct SqlRun { pub table: TableInfo, pub elapsed_ms: u64 }
```

### 6.2 파이프라인 (`transform.rs`)
```rust
pub enum TransformStep {
    // …
    /// 사용자 SELECT. 앞 단계 결과는 CTE `input`. `tables`는 저장할 때 검사(4.1)가 찾은
    /// 다른 데이터 시트(의존 순서·덮어쓰기 금지용); 계획할 때 다시 검사해 다르면 새 값으로 씀.
    Sql { sql: String, #[serde(default)] tables: Vec<String> },
}
```
- `required_join_tables`가 `Sql`의 `tables`도 돌려줍니다(자동 보고서 의존 순서, 결과 덮어쓰기 금지가 그대로 동작).
- `compile_with_options`에 `sql_columns` 인수 추가(기존 호출은 빈 맵). 값이 없으면 "SQL 단계의 열을 알 수 없습니다"(계획은 `plan_transform`으로만).
- 프로젝트 파일 형식: 다른 새 단계(`AddIndex` 등)를 더할 때처럼 `pipelines.json`에 단계가 하나 늘 뿐, `format_version`은 그대로입니다. 이전 CellX가 이 레시피를 읽지 못하는 동작은 다른 새 단계와 같습니다(1단계에서 지금 동작을 확인해 기능 문서에 적음).

### 6.3 Tauri 명령 (`commands.rs`)
- `sql_preview(sql) -> SqlPreview` — 데이터 작업(`data_jobs::run`, 종류 `query`)으로 돌려 취소·경과 시간을 씀.
- `sql_to_table(sql, name, replace) -> SqlRun` — 기존 `query_to_table`을 대신(화면 호출을 옮긴 뒤 지움).
- `sql_functions() -> Vec<String>`.
- `analyze_sql(sql) -> SqlAnalysis` — 저장 전 검사와 SQL 단계의 `tables` 채우기.

### 6.4 화면 (`apps/desktop`)
- `components/SqlEditor.tsx`: 지금 `SqlPanel` 자리(옆 패널, '데이터 시트' 목록·사용법·정리·AI 패널은 아래에 그대로). 위에서부터 SQL 입력(자동 완성), 버튼 '미리 보기(Ctrl+Enter)'·'데이터 시트로 저장'·'레시피로 저장', 상태 줄(실행 중 `0:03.2` 경과 + '취소', 끝나면 `200행 미리 보기 · 0.18초` 또는 `top_customers 12,345행 · 2.4초`), 오류(메시지와 `LINE n` 줄 강조), 미리 보기 표(최대 200행, 가로 스크롤).
- 실행 기록: 최근 20개 SQL을 브라우저 저장소(`localStorage`, try/catch)에 — 개인 편의용이고 프로젝트 파일에는 넣지 않습니다(다시 쓸 SQL은 레시피로 저장).
- 데이터 정리 화면: 단계 추가 목록에 'SQL', 단계 편집기는 같은 `SqlEditor`(자동 완성에 `input`과 앞 단계 결과 열).
- 모든 문구는 `tr()`(번역 누락 검사 테스트 대상).
- 구문 강조: `textarea`(글자는 투명) 뒤에 같은 글꼴의 `<pre>`를 겹치고 `sqlComplete.ts`의 `tokenize`로 칠합니다(`sqlHighlight.ts`). 줄마다 블록으로 나눠(`contain: content`) 바뀐 줄만 다시 배치합니다. 10만 자 문장의 키 입력은 배포 빌드·Linux Chromium에서 강조 없이 약 15ms, 강조하면 약 25~50ms입니다.

## 7. 단계별 PR

| 단계 | 내용 | 표시 | 의존 |
|---|---|---|---|
| 1 | 코어: `sql_guard.rs`(4.1 검사·`SqlAnalysis`, 문자열 안 `;` 허용, replacement scan·다른 카탈로그·매개변수·금지 함수 거부, 금지 함수 감시 테스트), `validate_user_select`를 그 위로 옮김(`DQUERY`·AI·SQL 패널이 함께 강화), `preview_user_select`, `run_sql_to_table`(4.2 덮어쓰기 규칙·취소 시 기존 시트 유지·걸린 시간), `READ ONLY` 트랜잭션 가능 여부 확인 | (opus) | — |
| 2 | SQL 편집기 화면: `SqlEditor.tsx`(미리 보기·저장·덮어쓰기 확인·경과 시간·취소·오류 줄), Tauri 명령(`sql_preview`·`sql_to_table`·`sql_functions`), `sqlComplete.ts` 자동 완성과 vitest, 실행 기록, 기능 문서 | 없음 | 1 |
| 3 | 파이프라인 SQL 단계 코어: `TransformStep::Sql`, `input` CTE, 결과 열 탐침(4.3), `required_join_tables`, 증분 거부, 자동 보고서 의존 순서 테스트, Power Query 가져오기 쪽 영향 없음 확인 | (opus) | 1 |
| 4 | 화면: 데이터 정리의 'SQL' 단계(같은 편집기, `input`·앞 단계 열 자동 완성), 편집기의 '레시피로 저장', 기능 문서 | 없음 | 2, 3 |
| 5 | 벤치마크: `cellx bench-scale`에 검사·미리 보기·조인+윈도 결과 저장·SQL 단계 실행 추가, `docs/benchmarks.md`에 기록(목표는 8절) | 없음 | 1, 3 |

- 2와 3은 1 다음 서로 독립입니다.
- '나중'(조건이 생기면): SQL 서식 정리.

## 8. 성능 목표

기준(`docs/benchmarks.md`, 릴리스 빌드): 1천만 행 `DQUERY` 지역별 GROUP BY 23~221 ms, `GROUP BY` 136 ms.

| 작업 (1천만 행 `orders`, 차원 표 10만 행) | 목표 |
|---|---|
| 읽기 전용 검사(파싱·JSON 검사), 20줄 SQL | 10 ms |
| 미리 보기: 필터 1개, 처음 200행 | 100 ms |
| 미리 보기: 지역별 GROUP BY | `DQUERY` GROUP BY와 같은 수준(250 ms 이내) |
| 저장: 조인 + 윈도 함수(`row_number() OVER (PARTITION BY …)`) 결과 1천만 행 | 5초(설계서들의 '집계 5초') |
| 저장: `SELECT *` 1천만 행 복사 | 3초 |
| 취소 요청 후 멈출 때까지 | 1초 |
| 자동 완성 목록(표 50개·열 2,000개) | 키 입력당 5 ms(화면, 백엔드 호출 없음) |
| SQL 단계 결과 열 탐침 | 20 ms(`LIMIT 0`) |

- 측정은 5단계에서 `cellx bench-scale`로 하고, CI VM 기준 2배 넘게 벗어나면 원인을 백로그에 적습니다.
- 미리 보기는 `LIMIT 200`을 바깥에 씌울 뿐이라 `ORDER BY`가 있는 쿼리는 정렬 전체 비용이 듭니다(DuckDB top-N 최적화가 적용되면 빠름). 목표는 정렬 없는 쿼리 기준입니다.

## 9. 확인한 것과 확인하지 못한 것

### 1단계에서 DuckDB 2.0.1(`duckdb` 크레이트, bundled)로 확인
- `json_serialize_sql` 모양: `{"error": false, "statements": [{"node": {…}}]}`. 질의 노드는 `type`이 `SELECT_NODE`·`SET_OPERATION_NODE`(`children`)·`RECURSIVE_CTE_NODE`(`left`·`right`)이고, 모든 노드에 `cte_map: {"map": [{"key": 이름, "value": {"query_node": …, "aliases": […], "materialized": …}}]}`가 있습니다(없으면 `{"map": []}`).
- 표 참조(`class` 없음, `type`으로 구분): `BASE_TABLE`(`catalog_name`·`schema_name`·`table_name`, 빈 값은 `""`, 그리고 `qualified_name: {"path": […]}`), `JOIN`(`left`·`right`), `SUBQUERY`(`subquery.node`), `EXPRESSION_LIST`(`VALUES`), `EMPTY`(FROM 없음), `TABLE_FUNCTION`, `SHOW_REF`(`DESCRIBE`·`SUMMARIZE`는 안에 `query`, `SHOW TABLES`는 `table_name: "\"tables\""`).
- replacement scan: `FROM 'a.csv'`·`FROM "a.csv"`·`FROM 'https://…'`는 모두 `BASE_TABLE`이고 `table_name`이 그 문자열입니다(그래서 4.1이 데이터 시트 이름만 허용).
- `FROM db.main.t`는 `catalog_name: "db"`, `schema_name: "main"`, `path: ["db","main","t"]`. `FROM main.sales`는 `schema_name: "main"`.
- 식(`class`가 있음): 매개변수 `?`·`$1`은 `class: "PARAMETER"`, `type: "VALUE_PARAMETER"`(문장에 `named_param_map`도 붙음). 함수는 `class: "FUNCTION"`, `function_name`, `arguments: [{"expression": …}]`. 하위 질의는 `class: "SUBQUERY"`, `subquery.node`.
- `PIVOT t ON …` 문장은 직렬화 오류(위 4.1 3). `TABLESAMPLE`은 `BASE_TABLE`의 `sample`.
- `BEGIN TRANSACTION READ ONLY` 지원(4.1).
- 함수 감시(`forbidden_function_watch`): 이름에 `read`·`file`·`env`·`setting`·`glob`·`query`가 든 스칼라·매크로 함수는 `current_setting`(금지), `current_query`·`current_query_id`·`parse_filename`(무해로 검토)뿐입니다. `getenv`는 이 빌드에 없지만(CLI 전용) 금지 목록에 둡니다. `read_*`·`glob`·`query`·`query_table`·`parquet_file_metadata`·`duckdb_settings` 등은 테이블 함수라 `TABLE_FUNCTION`으로 걸립니다.

### 3단계에서 확인
- SQL 단계는 사용자 문장을 `WITH input AS (SELECT <앞 단계 열> FROM (<앞 단계>)) SELECT * FROM (\n<문장>\n)`으로 감싸고 `row_number() OVER ()`로 `_rid`를 새로 매깁니다. 30만 행을 `ORDER BY n DESC`로 낸 결과의 `_rid`가 그 순서와 모두 맞았습니다(`sql_step_numbers_rows_in_the_statement_order`).
- 검사(4.1)는 `input`을 바깥 CTE로 둔 채 합니다(`analyze_json_in_scope`). 그래서 `input`이라는 데이터 시트가 있어도 단계 안에서는 CTE가 가리고, `tables`에 들지 않습니다.
- 결과 덮어쓰기 금지는 저장된 `tables`(자동 보고서 검사·순서)와, 실행할 때 다시 검사한 목록(`execute_transform`) 둘 다로 합니다.
- Power Query 가져오기는 `Sql` 단계를 만들지 않고 `compile_with_schemas`(SQL 열 맵 없음)를 그대로 씁니다. 영향 없음(기존 `powerquery` 테스트 통과).
- 알려진 제약: 끝의 `;` 뒤에 주석이 오면(`SELECT 1; -- x`) 감싼 문장이 깨져 실행 오류가 납니다(1단계 `run_sql_to_table`과 같음).

### 확인하지 못한 것
- Excel·Power Query 쪽 동작(네이티브 쿼리 승인, 고급 편집기 자동 완성): 이 환경에 Excel이 없어 알려진 동작으로만 적었습니다.
- 결과 시트 저장의 성능(8절 목표)은 5단계 벤치마크에서 잽니다.

## 참고
- DuckDB 문서: `json_serialize_sql`, Replacement Scans, `enable_external_access`, `duckdb_functions()`, `preserve_insertion_order`
- Microsoft 지원 문서: '네이티브 데이터베이스 쿼리'(Power Query), Microsoft Query
- 기존 설계: `docs/design/data-model.md`(형식), `docs/design/power-query.md`(파이프라인 단계로 바꾸기)
