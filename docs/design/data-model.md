# 설계: 데이터 모델 (Excel Power Pivot 대응)

상태: 1단계(모델 코어, `crates/cellx-core/src/model.rs`), 2단계(관계 대화 상자), 3단계(모델 피벗 코어, `objects.rs` `model_pivot_sources`), 4단계(피벗 대화 상자), 5단계(측정값 코어, `crates/cellx-core/src/measure.rs`), 6단계(측정값 대화 상자·피벗·카드 화면), 7단계(관련 표 조건 수식, `bridge.rs` `compile_with_model`) 구현됨, 나머지는 설계. 백로그 '확장'의 데이터 모델 항목과 그 하위 단계가 이 문서를 따릅니다.

## 1. 목표

- 데이터 시트 사이에 **관계**(다 쪽 표의 키 열 → 일 쪽 표의 고유 키 열)를 정해 두면, 피벗·지표 카드·수식이 **조인 단계를 만들지 않고** 여러 표를 함께 집계합니다.
  - 예: `sales`(1천만 행: 날짜, 고객ID, 상품ID, 금액) + `customers`(고객ID, 지역) + `products`(상품ID, 분류). 피벗 행에 `customers[지역]`, 열에 `products[분류]`, 값에 `sales[금액]` 합계.
- 지금은 같은 일을 하려면 데이터 정리의 조인 단계로 1천만 행짜리 새 데이터 시트를 만들어야 하고, 차원 표를 고치면 다시 실행해야 합니다. 데이터 모델은 조인을 질의할 때만 하므로 저장 공간이 늘지 않고 차원 표의 변경이 바로 반영됩니다.
- **측정값**: 이름 붙인 집계식(DAX의 작은 부분집합)을 한 번 정의해 피벗·카드·수식에서 다시 씁니다.
- 대용량 흐름(가져오기 → 정리 → 집계 → Excel로 내보내기) 중 '집계'를 강화하는 기능입니다. 결과는 지금처럼 xlsx에 값으로 내보냅니다.

## 2. 범위와 제외

### 범위 (이번 설계의 단계들)
- 관계: 단일 열 키, 일대다(다 → 일 방향 필터 전파), 활성 관계만. 별 모양·눈송이 모양(다 → 일 → 일 …) 경로.
- 관계 검증: 일 쪽 키 고유, 두 열의 형식 호환, 순환 없음, 두 표 사이 경로가 하나뿐(모호한 경로 금지).
- 모델 피벗: 행·열·필터 필드를 관계로 이어진 여러 표에서 고르고, 값은 열 집계(합계·개수·평균·최대·최소·고유 개수) 또는 측정값.
- 측정값(아래 5절): `SUM` `AVERAGE` `MIN` `MAX` `COUNT` `COUNTROWS` `DISTINCTCOUNT` `DISTINCTCOUNTNOBLANK` `DIVIDE`, 측정값끼리 사칙연산, `CALCULATE(식, 단순 열 조건…, ALL(…))`.
- 지표 카드: 측정값 카드, 관련 표 열로 거는 조건.
- 수식: 기존 데이터 시트 함수(`SUMIFS` 등)에서 조건 열이 관계로 이어진 다른 데이터 시트에 있어도 계산(지금은 '같은 데이터 시트' 오류).
- `.cellx` 프로젝트에 관계·측정값 저장.

### 제외 (이유)
- **xlsx 데이터 모델 쓰기**(`xl/model/item.data`): 4절. 모델 피벗은 지금의 데이터 시트 피벗처럼 xlsx에 값으로 저장합니다.
- **xlsx 데이터 모델 읽기**: 관계 목록(`x15:dataModel`)만 읽는 단계는 Excel이 만든 샘플 파일을 얻은 뒤로 미룹니다(4절, '나중'). 측정값·모델 안 데이터 읽기는 제외.
- `CUBEVALUE`·`CUBEMEMBER` 등 큐브 함수: 셀 수식에서 모델을 부르는 Excel 방식이지만, Excel 파일의 큐브 함수는 `item.data`를 읽지 못하면 어차피 계산할 수 없어 효과가 적습니다. CellX에서는 기존 `SUMIFS(표[열], 관련표[열], 조건)` 확장으로 같은 일을 합니다('나중').
- 양방향 필터, 다대다 관계, 여러 열 키, 비활성 관계와 `USERELATIONSHIP`: Excel UI의 기본 관계도 단일 열·단방향입니다. 여러 열 키는 데이터 정리에서 키 열을 합쳐 만듭니다.
- DAX 반복 함수(`SUMX` 등), `FILTER`, `RELATED`, `VALUES`, 변수(`VAR`), 시간 인텔리전스(`TOTALYTD`, `SAMEPERIODLASTYEAR` 등), DAX 계산 열: 범위가 커서 제외. 계산 열은 데이터 정리의 '계산 열'·'조건 열'로 만듭니다.
- 계층(hierarchy)·KPI·관점(perspective)·다이어그램 보기: 제외. 관계는 목록 대화 상자로 관리합니다(Excel '관계 관리' 대화 상자와 같은 모양).
- 일반 시트 범위·표를 모델에 넣기(Excel '데이터 모델에 추가'): 모델은 데이터 시트만 다룹니다. 일반 시트 표는 먼저 데이터 시트로 가져옵니다.

## 3. Excel 대응과 근거

| 동작 | Excel | CellX 설계 | 근거 |
|---|---|---|---|
| 관계 모양 | 단일 열, 일대다, 일 쪽 키 고유 | 같음 | MS-XLSX `CT_ModelRelationship`: `fromTable`·`fromColumn`(외래 키 표), `toTable`·`toColumn`(기본 키 표) 네 속성뿐 — 이번에 Microsoft 문서에서 확인. 일 쪽 고유 조건은 Microsoft 지원 문서 '표 간 관계 만들기'의 알려진 동작(이번에 다시 열어 보지 못함) |
| 필터 방향 | 일 → 다 (단방향) | 같음 | 알려진 Power Pivot 동작, 직접 확인 못함 |
| 일 쪽에 없는 키 | 피벗에 '(비어 있음)'(영어 `(blank)`) 항목으로 모임 | 같음. 기존 피벗의 `(비어 있음)` 표시(`objects.rs` `key_text`)를 그대로 씀 | 알려진 동작, 직접 확인 못함 |
| 일 쪽 키 중복 | 관계를 만들 수 없음, 새로 고침 오류 | 관계 저장 거부, 새로 고친 뒤 중복이 생기면 그 관계를 쓰는 피벗·카드·수식이 오류 메시지 | 같은 지원 문서, 직접 확인 못함 |
| 측정값이 닿지 않는 필드로 나누기 | 경고와 함께 모든 행에 같은 총계 | **오류로 표시**(어느 관계가 필요한지 안내) | 같은 총계가 반복되면 틀린 숫자를 믿기 쉬움 — 의도적 차이 |
| 텍스트 키 비교 | VertiPaq은 대소문자를 구분하지 않는 것으로 알려짐 | **정확히 일치**(데이터 정리의 조인 단계와 같음) | Excel 동작을 직접 확인 못함. 대소문자 무시 조인은 1천만 행에서 느리고 고유성 판정도 달라짐 — 차이로 문서화 |
| `DISTINCTCOUNT` | 빈 값(BLANK)도 하나로 셈 | 같음(`count(DISTINCT x) + 빈 값이 있으면 1`) | Microsoft DAX 문서 DISTINCTCOUNTNOBLANK: "Unlike DISTINCTCOUNT, DISTINCTCOUNTNOBLANK does not count the BLANK value"와 예제(3 대 2) — 이번에 확인 |
| 피벗 값 필드 '고유 개수' | 데이터 모델 피벗에만 있음 | 모델 피벗의 값 필드에 추가, 의미는 `DISTINCTCOUNT` | 메뉴 위치는 알려진 동작. 암시적 측정값이 빈 값을 세는지는 직접 확인 못함 |
| `CALCULATE` 필터 | 같은 열에 걸린 피벗 필터를 덮어씀, `ALL`은 필터 제거 | 같음(5.3절) | DAX 문서의 알려진 의미, Excel에서 직접 확인 못함 |
| `DIVIDE(a,b)` | b가 0·빈 값이면 빈 값(또는 셋째 인수) | 같음 | DAX 문서의 알려진 의미 |
| 빈 결과 | 측정값이 빈 값인 행·열은 피벗에서 숨김 | 모든 값이 빈 행·열은 숨김 | 알려진 동작 |

### 현재 코드에서 확인한 것
- 데이터 시트는 DuckDB 표이고 행마다 `_rid`가 있습니다(`crates/cellx-core/src/data.rs`). 표마다 버전 번호(`DataStore::version`)가 있어 수식 결과 캐시가 바뀐 표를 알아봅니다(`workbook.rs`의 `compiled.tables` 버전 비교).
- 피벗(`objects.rs` `compute_pivot`·`pivot_query`, `extras.rs` `PivotDef`)은 원본이 시트 범위 또는 데이터 시트 하나이고, 한 번의 `GROUP BY GROUPING SETS` 질의로 칸·소계·총계를 만듭니다. 집계는 합계·개수·평균·최대·최소(고유 개수 없음). 필터·날짜 그룹은 `pivot_source`가 원본을 감싸는 하위 질의로 만듭니다.
- 데이터 시트 피벗은 xlsx에 Excel 피벗으로 쓰지 않고 값으로만 저장합니다(`pivotxml.rs` `pivot_parts`가 `PivotSource::Range`만 씀, `docs/features.md`).
- 지표 카드(`dashboard.rs` `Widget::Card`)는 표 하나, 열 하나, 집계 하나(고유 개수 포함), 같은 표의 열 조건 하나입니다.
- (7단계 전) 수식 브리지(`bridge.rs` `compile`)는 한 호출의 범위가 모두 같은 데이터 시트여야 하며, 다르면 '범위는 모두 같은 데이터 시트에 있어야 합니다' 오류였습니다(테스트 `mixed_tables_are_rejected`, 관계 없는 `compile`에서 그대로).
- `.cellx`는 ZIP 안에 `pivots.json`·`dashboards.json` 등을 두고, 나중에 생긴 항목은 없어도 열리게 읽습니다(`project.rs`). `FORMAT_VERSION`은 1이고 더 큰 버전은 열기를 거부합니다.
- 데이터 정리에는 조인 단계(`transform.rs` `TransformStep::Join`, 내부·왼쪽 조인)가 이미 있어 조인 SQL과 열 이름 충돌 처리의 선례가 있습니다.
- 데이터 시트 이름 바꾸기는 코어에서 찾지 못했습니다(`RENAME` 없음). 삭제(`drop_table`)는 있습니다.

## 4. xlsx 데이터 모델(`xl/model`) 읽기·쓰기 가능 여부

### Excel이 저장하는 부분
- `xl/model/item.data`: 모델 전체(표 데이터, 관계, 측정값)를 담은 이진 파트. 형식은 Microsoft 공개 사양 **[MS-XLDM] Spreadsheet Data Model File Format**입니다. 이번에 사양 개요를 확인한 내용: Analysis Services 백업(.abf)과 같은 구조(머리글, 파일 스트림, 백업 로그, `VirtualDirectory` XML), 4096바이트 페이지, 전체를 Xpress 압축, 안에 열 데이터(`.idf`), 사전(`.dictionary`), 해시 색인(`.hidx`), 메타데이터 XML(`db.xml`, `.tbl.xml`, `.cub.xml` 등), 열 데이터의 여러 인코딩(XMHybridRLE, 허프만 등).
- `xl/workbook.xml`의 확장 `x15:dataModel`: 모델 표(`modelTables`)와 관계(`modelRelationships`의 `fromTable`·`fromColumn`·`toTable`·`toColumn`). MS-XLSX에 문서화된 일반 XML입니다(`CT_ModelRelationship` 확인).
- `xl/connections.xml`의 모델 연결(`ThisWorkbookDataModel`)과 모델 피벗의 피벗 캐시(OLAP 형식, `cacheHierarchies`)도 함께 생기는 것으로 알려져 있으나 샘플 파일로 확인하지 못했습니다.

### 판단
- **읽기 — 관계만**: `x15:dataModel`은 일반 XML이라 읽을 수 있습니다. 모델 표가 시트의 Excel 표에서 왔다면 그 표를 데이터 시트로 가져오고 관계를 다시 만들 수 있습니다. 다만 모델 표와 시트 표·외부 연결을 잇는 방식(연결 파트의 구조)을 실제 파일로 확인해야 하고, 호환성 코퍼스에는 그런 파일이 없습니다: **Apache POI 테스트 xlsx 353개 중 `xl/model` 파트나 `x15:dataModel`이 있는 파일 0개**(이번에 확인; `connections.xml`이 있는 5개는 웹 쿼리·ODBC·Access 연결). IronCalc 코퍼스는 확인하지 못했습니다. → Excel이 만든 샘플 파일을 얻을 때까지 '나중'.
- **읽기 — 측정값·모델 안 데이터**: `item.data`를 풀어야 합니다. 사양은 공개되어 있지만 Xpress 압축 절(2.7.5)의 본문과 실제 Excel 파일이 쓰는 변형(Xpress9로 알려짐)을 이번에 확인하지 못했고, VertiPaq 열 인코딩 여러 개를 구현해야 하는 큰 작업입니다. 외부 원본(DB·CSV)에서 온 모델 표는 데이터가 이 파트에만 있습니다. → 제외.
- **쓰기**: Excel이 열 수 있는 `item.data`를 만들려면 위 형식 전체(메타데이터, 열 인코딩, 압축, CRC)를 써야 합니다. `x15:dataModel`만 쓰고 `item.data`를 빼면 Excel이 어떻게 반응하는지(복구 안내, 무시) 확인하지 못했습니다. 1억 행 데이터를 xlsx 안에 넣는 것은 제품 방향(대용량은 `.cellx`, Excel에는 결과 값)과도 맞지 않습니다. → **쓰지 않음**. 모델 피벗·측정값 카드·수식 결과는 지금처럼 xlsx에 값으로 저장하고, xlsx로 저장할 때 '데이터 모델은 .cellx에만 저장됩니다'라고 안내합니다(데이터 시트 안내와 같은 자리).
- 이 판단은 사용자 확인 항목으로 백로그에 적었습니다(Excel에서 모델 피벗을 새로 고칠 수 없는 점).

## 5. 측정값

### 5.1 문법 (DAX 부분집합)
```
측정값   := 식
식       := 항 (('+'|'-') 항)*
항       := 인자 (('*'|'/') 인자)*
인자     := 숫자 | '[' 측정값 이름 ']' | 함수 | '(' 식 ')' | '-' 인자
함수     := SUM(표[열]) | AVERAGE(표[열]) | MIN(표[열]) | MAX(표[열])
          | COUNT(표[열]) | COUNTROWS(표) | DISTINCTCOUNT(표[열]) | DISTINCTCOUNTNOBLANK(표[열])
          | DIVIDE(식, 식 [, 식])
          | CALCULATE(식, 필터 [, 필터]*)
필터     := 표[열] 비교 상수 | 표[열] IN { 상수, … } | ALL(표) | ALL(표[열])
비교     := = | <> | < | <= | > | >=
상수     := 숫자 | "텍스트" | TRUE | FALSE | DATE(y,m,d) | BLANK()
```
- 표 이름에 공백 등이 있으면 DAX처럼 `'표 이름'[열]`. 함수 이름은 대소문자 무시. 측정값 이름은 모델 전체에서 고유(DAX와 같음)하고 열 이름과도 겹치지 않게 합니다.
- 측정값은 '홈 표'를 가집니다(Excel과 같음, 표시용). 다른 측정값을 참조할 수 있고 순환은 저장할 때 거부합니다.
- `COUNT`는 빈 값이 아닌 칸 수(DAX 최근 의미와 같이 숫자·날짜·텍스트 모두 셈 — 직접 확인 못함), `SUM`·`AVERAGE`·`MIN`·`MAX`는 숫자로 바꿀 수 있는 값만(지금 피벗의 `TRY_CAST(... AS DOUBLE)`과 같음). 행이 없으면 빈 값.

### 5.2 SQL로 바꾸기
- 측정값은 **집계 항목들**(예: `SUM(sales[금액])`)과 그 위의 **산술식**으로 나뉩니다. 집계 항목은 SQL 집계로, 산술식은 집계가 끝난 뒤 Rust에서 칸마다 계산합니다(`DIVIDE`의 0·빈 값 규칙, 빈 값 + 숫자 = 숫자 등 DAX 빈 값 규칙 포함).
- 집계 항목마다 '기준 표'(집계하는 열의 표)가 있습니다. 같은 기준 표·같은 CALCULATE 필터를 가진 집계 항목은 한 질의로 묶습니다.

### 5.3 CALCULATE의 필터 문맥
- 문맥 = 피벗 행·열 항목, 피벗 필터, 카드 조건(모두 `표[열]` 값 조건).
- `CALCULATE`의 열 조건은 문맥에서 **같은 열**의 조건을 지우고 새 조건을 넣습니다. `ALL(표[열])`은 그 열의 조건을 지우고, `ALL(표)`는 그 표 열의 조건을 모두 지웁니다. 기준 표에 `ALL`을 쓰면 기준 표에서 닿는 모든 표(DAX의 확장 표)의 조건을 지웁니다.
- 피벗의 행 필드 조건이 지워지면 그 집계 항목은 그 필드로 묶지 않고 계산한 뒤 모든 행에 같은 값을 놓습니다(예: `DIVIDE([매출], CALCULATE([매출], ALL(customers)))` = 전체 대비 비율). 구현은 집계 항목별로 'GROUPING SETS에서 뺄 필드'를 정해 따로 질의하고 결과를 남은 키로 펼칩니다.

### 5.4 구현(5단계)에서 정한 것
- 코어 API: `Workbook::save_measure(옛 이름, Measure)`(이름·식·참조·순환 검사, 이름 바꾸기는 피벗 값과 카드도 고침, 다른 측정값이 참조하면 거부), `delete_measure`(참조되면 거부), `measure_preview(식)`(필터 없는 전체 값, 대화 상자 미리 보기용). 파서는 `parse_measure`이고 오류에 글자 위치가 있습니다(`MeasureParseError.position`). 식 앞의 `=`는 허용합니다.
- 피벗: `PivotValue.measure`(측정값 이름, `field`도 같은 이름 — 제목과 GETPIVOTDATA가 측정값 이름을 씀). 값에 측정값이 하나라도 있으면 그 피벗의 값 전체를 측정값 경로로 계산합니다(열 집계는 집계 항목 하나). 이 경로에서만 모든 값이 빈 행·열을 숨깁니다(측정값 없는 모델 피벗은 3단계 동작 그대로). 측정값은 데이터 모델 피벗에서만 받습니다.
- 질의: 집계 항목마다 문맥(행·열 필드, 피벗 필터)에 CALCULATE 단계를 바깥부터 적용해 남은 행·열 필드, 남은 필터, 더한 조건을 정하고, (기준 표, 남은 필드, 남은 필터, 더한 조건)이 같은 항목을 한 질의로 묶습니다. 질의마다 남은 필드의 필요한 부분집합(칸·행 합계·열 합계·총합계 각각과 남은 필드의 교집합)만 `GROUPING SETS`로 묶습니다.
- 한 CALCULATE 안에서는 먼저 조건 열과 `ALL`이 문맥 조건을 지우고, 그다음 조건들을 모두 더합니다(같은 열 조건 두 개는 둘 다 걸림, 즉 교집합). 안쪽 CALCULATE가 바깥 조건을 다시 덮어씁니다. `ALL(표)`는 어느 표든 그 표에서 관계로 닿는 표(확장 표)의 조건을 모두 지웁니다.
- 행·열 항목: 그 필드로 묶인 질의의 결과에서 모읍니다. 모든 값이 그 필드 조건을 지웠으면(예: `CALCULATE([매출], ALL(customers))`만 있는 피벗) 필드 표와 관계의 다 쪽 표에서 필드 값을 모읍니다(다 쪽의 불일치 키는 '(비어 있음)'). 차이: DAX는 `[매출] + 0`처럼 항상 빈 값이 아닌 측정값이면 기준 표에 행이 없는 항목도 보이지만, CellX는 기준 표에 있는 항목만 보입니다.
- 빈 값 규칙(Rust에서 칸마다): 빈+빈=빈, 빈+x=x, x−빈=x, 빈−x=−x, 빈×x=빈, 빈/x=빈, x/빈=x/0, `-빈`=빈. `DIVIDE(a,b[,c])`는 b가 0이거나 빈 값이면 c(없으면 빈 값). `/`로 0이나 빈 값으로 나누면 DAX는 무한대·NaN이지만 칸에는 `#DIV/0!`로 씁니다(Excel이 무한대를 어떻게 보이는지 확인 못함). 집계 행이 없으면 빈 값이고, 개수 함수(COUNT·COUNTROWS·DISTINCTCOUNT·DISTINCTCOUNTNOBLANK)의 0도 빈 값입니다.
- 조건 비교: 빈 값은 열 형식의 0 값(숫자 0, 텍스트 `""`, FALSE, 날짜 1899-12-30)으로 비교합니다(`COALESCE(열, 0값)`). 그래서 `t[x] < 5`는 빈 값 행을 포함하고 `t[x] = BLANK()`는 0인 행도 포함합니다(DAX의 알려진 비교 규칙, 직접 확인 못함). 텍스트 열과 숫자처럼 형식이 다른 비교는 저장할 때 오류입니다. 텍스트 비교는 정확히 일치(DAX는 대소문자 무시 — 관계 키와 같은 이유의 차이).
- 측정값 카드: `Widget::Card.measure`. 조건 열은 카드 표의 열 또는 `표[열]`이고 피벗 필터와 같은 '값 목록' 조건입니다. 표시 자릿수는 카드의 `decimals`(측정값의 `decimals`는 아직 쓰지 않음). 측정값 카드가 있으면 `.cellx` `format_version` 2.
- 측정값의 표에서 닿지 않는 행·열·필터 필드나 CALCULATE 조건의 표는 피벗 전체 오류입니다(조건이 `ALL`로 지워진 필드는 닿지 않아도 됨).

## 6. 데이터 구조

### 6.1 코어 (`crates/cellx-core/src/model.rs`, 새 모듈)
```rust
/// 데이터 시트 사이의 관계와 측정값. Workbook이 하나 가짐.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct DataModel {
    pub relationships: Vec<Relationship>,
    pub measures: Vec<Measure>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Relationship {
    pub id: u32,
    /// 다 쪽 (Excel fromTable·fromColumn).
    pub from_table: String,
    pub from_column: String,
    /// 일 쪽, 고유 키 (Excel toTable·toColumn).
    pub to_table: String,
    pub to_column: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Measure {
    pub name: String,
    pub table: String,          // 홈 표
    pub expression: String,     // 사용자가 쓴 식 그대로, 열 때 다시 파싱
    #[serde(default)]
    pub decimals: Option<u8>,   // 표시 자릿수
}

/// 검증 결과: 저장은 하되 쓸 때 오류로 보여 줌 (표가 지워지거나 키가 중복된 관계).
pub enum RelationshipState { Ok, MissingTable(String), MissingColumn(String), DuplicateKeys { examples: Vec<String> }, TypeMismatch, Ambiguous, Cycle }
```
- `Workbook`에 `model: DataModel`과 `model_version: u64`(관계·측정값이 바뀔 때마다 증가)를 둡니다.
- 일 쪽 키 고유성은 `SELECT count(*) = count(DISTINCT k)`로 검사하고 (표, 열, 표 버전)으로 캐시합니다. 일 쪽 표의 빈 키(NULL)는 조인에서 맞지 않으므로 고유성 검사에서 뺍니다.
- 형식 호환: 같은 `ColumnKind`(숫자끼리는 정수·실수 섞임 허용). 텍스트 ↔ 숫자는 거부(Excel도 형식이 같아야 함).
- 구현(1단계)에서 정한 것: `RelationshipState`는 이름 붙은 필드를 가진 변형(`{"state":"missing_table","table":…}` 모양으로 직렬화)입니다. 순환·모호 경로는 관계를 id 순서로 하나씩 그래프에 넣으며 판정하고, 거부된 관계(손으로 고친 프로젝트에서만 생김)는 조인에 쓰지 않습니다. 관계를 추가할 때는 구조(순환·모호)를 먼저, 데이터(표·열·형식·고유)를 나중에 검사합니다 — 같은 두 표 사이의 두 번째 관계는 열 형식과 상관없이 '경로가 둘 이상'입니다. 표가 지워지거나 바뀐 관계는 저장된 채 상태만 바뀌고, 그 관계를 지나는 조인은 관계 이름과 상태로 오류가 납니다. 고유성 결과는 (표, 열)과 표 버전으로 캐시하므로 교체·셀 편집 뒤에는 다시 검사합니다.
- 경로 찾기: 관계를 다 → 일 방향 그래프로 보고 기준 표에서 필요한 표마다 경로가 정확히 하나인지 확인합니다. 결과는 `LEFT JOIN` 사슬(`FROM sales s LEFT JOIN customers c ON s.고객ID = c.고객ID …`). 일 쪽 키가 고유하므로 다 쪽 행 수가 늘지 않아 합계가 정확합니다.

### 6.2 피벗 (`extras.rs`)
```rust
pub enum PivotSource {
    Range { range: String },
    Table { name: String },
    /// 데이터 모델: 필드는 "표[열]".
    Model,
}
pub struct PivotValue {
    pub field: String,            // Model이면 "표[열]"
    pub agg: Aggregate,           // Aggregate::CountDistinct 추가
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measure: Option<String>,  // Some이면 field·agg 대신 측정값
}
```
- 행·열·필터·날짜 그룹 필드도 `"표[열]"` 문자열입니다(기존 `String` 필드 그대로, 해석만 다름).
- `compute_pivot`의 Model 분기: 값(집계 항목)을 기준 표·CALCULATE 필터별로 묶어 질의마다 `FROM 기준표 LEFT JOIN …` + 필터 `WHERE` + 기존과 같은 `GROUPING SETS`. 결과를 기존 `PivotGrid` 조립 코드(키 문자열로 칸을 찾는 `HashMap`)에 합칩니다. 행 키는 모든 질의의 합집합.
- GETPIVOTDATA는 기존 CellX 피벗 배치(`cellx_layout`)를 그대로 쓰며 필드 이름은 열 이름(겹치면 `표[열]`)으로 찾습니다.
- 구현(3단계)에서 정한 것:
  - 필드 문자열은 저장할 때 데이터 시트의 철자로 바꿉니다(`sales[AMOUNT]` → `sales[amount]`). 표 이름에 문자·숫자·`_` 밖의 글자가 있으면 `'표'[열]`로 씁니다(`extras.rs` `model_field`·`parse_model_field`, `''`·`]]` 이스케이프는 DAX와 같음).
  - 기준 표마다 질의 하나: `(SELECT 필드 AS "표[열]" … FROM 기준표 LEFT JOIN … WHERE 필터) AS _pivot_source` 위에 기존 `GROUPING SETS` 질의를 그대로 돌리고, 결과를 값 위치별로 한 격자에 합칩니다. 행·열 항목은 모든 질의의 합집합이고, 한 기준 표에만 있는 항목의 다른 값 칸은 비웁니다.
  - 값이 없는 피벗(행·열만, 개수)은 필드의 표, 그다음 관계의 다 쪽 표 순서로 모든 필드 표에 닿는 첫 표의 행 수를 셉니다.
  - 행·열·필터·날짜 그룹 필드의 표는 **모든** 값의 기준 표에서 닿아야 하고, 아니면 피벗 전체가 오류입니다(관계 이름과 '닿지 않습니다' 안내).
  - 필터는 키 불일치 행에서 빈 문자열 값으로 걸립니다(기존 피벗의 `(비어 있음)` 필터와 같음). 필터 목록(`pivot_field_values`)은 그 열의 표에 있는 값만 보여 주므로 불일치 항목 `''`는 목록에 없을 수 있습니다.
  - 값 '고유 개수'(`Aggregate::CountDistinct`)는 `COUNT(DISTINCT x) + (빈 값이 있으면 1)`이고 데이터 모델 피벗에서만 받습니다(범위·데이터 시트 피벗은 오류, Excel도 데이터 모델 피벗에만 있음).
  - 제목은 열 이름만 쓰고, 다른 표의 같은 이름 열이 피벗에 함께 있으면 `표[열]`(`PivotDef::field_label`). GETPIVOTDATA도 같은 이름으로 찾습니다.

### 6.3 지표 카드 (`dashboard.rs`)
- `Widget::Card`에 `#[serde(default)] measure: Option<String>`을 더하고, `CardFilter.column`은 `"표[열]"`도 받습니다(관계로 이어진 표). 측정값이 있으면 `table`·`column`·`aggregate`는 무시합니다.

### 6.4 수식 브리지 (`bridge.rs`)
- `compile`에서 범위가 여러 데이터 시트에 걸치면 오류 대신 모델에 묻습니다: 값 범위(합계·평균 대상)의 표가 기준 표, 조건 범위의 표는 기준 표에서 다 → 일 경로로 닿아야 합니다. `COUNTIFS`처럼 값 범위가 없으면 조건 표들 중 나머지 모두에 닿는 표를 기준으로 하고 없으면 오류.
- `CompiledCall.tables`에 조인한 모든 표를 넣어 기존 버전 캐시가 그대로 동작하게 하고, 캐시 키에 `model_version`을 더합니다.
- `XLOOKUP`은 바꾸지 않습니다(관계 없이도 다른 표를 찾는 함수).
- 구현(7단계)에서 정한 것:
  - `bridge::JoinPlanner`(관계 경로 판정·조인 계획)를 `compile_with_model`에 넘깁니다. 워크북은 `model::ModelJoins`(관계 목록과 일 쪽 키 캐시를 빌림)를 쓰고, 예전 `compile`은 `NoJoins`로 '같은 데이터 시트' 오류를 그대로 냅니다. `Workbook::model_join`과 같은 `plan_join`을 써서 관계 상태 검사(키 중복 등)와 오류 문구가 피벗과 같습니다.
  - 한 표만 쓰는 호출은 SQL이 예전과 똑같습니다. 여러 표면 쓰는 열마다 `_c{n}` 이름을 붙인 하위 질의 `(SELECT t0."amount" AS "_c0", t1."region" AS "_c1" FROM … LEFT JOIN …) AS _m` 위에 기존 조건 SQL(`criteria.rs`)을 그대로 씁니다. 같은 열은 한 번만 고릅니다.
  - 기준 표: 값 범위가 있으면 그 표(`SUMIF`는 셋째 인수, 없으면 조건 열), `COUNTIF(S)`는 조건 표들 중 나머지 모두에 닿는 첫 표. 그런 표가 없으면 첫 조건 표에서 조인을 시도한 오류(어느 표가 닿지 않는지)를 보여 줍니다. 일 쪽 표 두 개만 조건으로 쓰는 `COUNTIFS`(공통 다 쪽 표가 호출에 없음)는 오류입니다 — 다 쪽 표의 열을 조건에 하나 넣으면 됩니다.
  - 불일치 키 행의 관련 표 열은 NULL이라 빈 칸 규칙(`""`, `"<>x"`가 빈 칸 포함)을 따릅니다. Excel에는 대응 기능이 없어(Excel은 `CUBEVALUE`로 모델을 부름) 비교 근거 없음.
  - 결과 캐시 키는 SQL·파라미터·`tables`의 각 표 버전·`model_version`입니다. 관계 추가·삭제는 `recalc`를 불러 이미 입력된 수식을 바로 다시 계산하고, 화면은 관계 대화 상자가 바뀐 뒤 시트를 다시 읽습니다.

### 6.5 프로젝트 파일 (`project.rs`)
- `model.json`에 `DataModel`을 저장하고, 없으면 빈 모델로 엽니다(예전 프로젝트).
- 예전 CellX(0.1.0)가 `PivotSource::Model`이나 새 필드를 만나면 `pivots.json`을 읽지 못해 프로젝트 전체가 열리지 않습니다. 그래서 **모델 피벗이나 측정값 카드가 있을 때만** `format_version`을 2로 쓰고(예전 앱은 '지원하지 않는 프로젝트 형식' 안내), 그 밖에는 1을 유지합니다. 새 앱은 1·2 모두 엽니다. 3단계에서 모델 피벗 규칙을 구현했습니다(`project.rs` `format_version_for`, 관계만 있는 프로젝트는 1 — 예전 앱은 `model.json`을 무시함). 측정값 카드는 5~6단계에서 같은 규칙에 더합니다.

### 6.6 화면 (`apps/desktop`)
- 데이터 탭 '관계' 대화 상자: 관계 목록(표·열 → 관련 표·열, 상태), 추가·삭제, 같은 이름 열 추천(일 쪽 고유한 열만).
- '측정값' 대화 상자: 홈 표, 이름, 식, 자릿수, 미리 보기 값, 오류 위치.
- 피벗 대화 상자: 원본에 '데이터 모델' 추가, 필드 목록을 표별로 묶고 측정값을 따로 표시, 값 집계에 '고유 개수'.
- 카드 편집: 측정값 선택, 조건 열 목록에 관련 표 열.
- 모든 문구는 `tr()`(번역 누락 검사 테스트 대상).

## 7. 단계별 PR

| 단계 | 내용 | 표시 | 의존 |
|---|---|---|---|
| 1 | 모델 코어: `model.rs` 구조, 관계 검증(고유·형식·순환·모호 경로), 조인 경로·SQL 생성, `model.json` 저장·열기, 데이터 시트 삭제·교체 뒤 상태 표시, 단위 테스트 | (opus) | — |
| 2 | 관계 관리 대화 상자와 같은 이름 열 추천, Tauri 명령, 기능 문서 | 없음 | 1 |
| 3 | 모델 피벗: `PivotSource::Model`, `표[열]` 필드, 기준 표별 질의와 병합, 고유 개수(`DISTINCTCOUNT` 의미), 키 불일치 '(비어 있음)', 닿지 않는 필드 오류, 필터·날짜 그룹·정렬·상위 N 유지, `format_version` 2 규칙 | (opus) | 1 |
| 4 | 피벗 대화 상자의 데이터 모델 원본(표별 필드 목록, 고유 개수), 기능 문서 | 없음 | 3 |
| 5 | 측정값: 파서, 집계 항목/산술식 분리, DAX 빈 값 규칙, `CALCULATE` 필터 덮어쓰기·`ALL`, 피벗 값과 카드에서 평가 | (opus) | 3 |
| 6 | 측정값 대화 상자, 피벗·카드에서 측정값 고르기, 카드의 관련 표 조건, 기능 문서 | 없음 | 5 |
| 7 | 수식: `SUMIFS` 등의 조건 열이 관련 표에 있으면 관계로 계산, 캐시 키에 모델 버전 | (opus) | 1 |
| 8 | 벤치마크: `cellx bench-scale`에 모델 피벗·관련 표 `SUMIFS` 추가, `docs/benchmarks.md`에 기록 | 없음 | 3, 7 |

- 7은 3과 독립이라 1 다음 아무 때나 해도 됩니다.
- '나중'(조건이 생기면): xlsx `x15:dataModel` 관계 읽기(Excel 샘플 파일 필요), `CUBEVALUE`·`CUBEMEMBER`(모델 읽기가 생긴 뒤에만 의미가 큼).

## 8. 성능 목표

기준(`docs/benchmarks.md`, 릴리스 빌드): 1천만 행 `SUMIFS` 조건 1개 25~117 ms, `GROUP BY` 136 ms, 1억 행 `SUMIFS` 198 ms.

| 작업 (사실 표 1천만 행, 차원 표 10만 행 2개) | 목표 |
|---|---|
| 관계 만들기(일 쪽 고유성 검사, 10만 행 / 1천만 행) | 50 ms / 1초 |
| 모델 피벗: 행 필드 2개(서로 다른 차원 표), 열 필드 1개, 값 2개 | 1초 |
| 같은 피벗, 사실 표 1억 행 | 5초(계획서의 '집계 5초') |
| 측정값 카드(CALCULATE 필터 1개) | 300 ms |
| 관련 표 조건의 `SUMIFS` | 같은 조건의 단일 표 `SUMIFS`의 3배 이내 |
| 메모리 | 조인 결과를 만들어 두지 않음(질의할 때만). DuckDB 해시 조인의 차원 표 크기만큼 |

- 측정은 8단계에서 `cellx bench-scale`로 하고 CI VM 기준 2배 넘게 벗어나면 원인을 백로그에 적습니다.
- 질의 수: 피벗 하나에 (기준 표 × CALCULATE 필터 조합) 수만큼. 보통 1~3개.

## 9. 확인하지 못한 것
- Excel 데스크톱에서의 실제 동작(키 불일치의 '(blank)' 위치, 텍스트 키 대소문자, 암시적 '고유 개수'의 빈 값 처리, `COUNT`의 텍스트 처리): 이 환경에 Excel이 없음.
- `item.data`의 실제 압축 방식(Xpress9인지)과 MS-XLDM 2.7.5 본문, `x15:dataModel`만 있고 `item.data`가 없는 파일에 대한 Excel의 반응.
- 모델 표와 시트 표·연결을 잇는 `connections.xml` 구조, 모델 피벗 캐시(OLAP)를 지금 CellX가 읽을 때의 동작: 샘플 파일 없음.
- IronCalc 테스트 코퍼스에 데이터 모델 파일이 있는지.

## 참고
- [MS-XLDM] Spreadsheet Data Model File Format (Microsoft Open Specifications)
- [MS-XLSX] 2.6.130 CT_ModelRelationship
- DAX 문서: DISTINCTCOUNT, DISTINCTCOUNTNOBLANK, CALCULATE, ALL, DIVIDE
