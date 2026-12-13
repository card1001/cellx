# 설계: Excel Power Query 가져오기

상태: 1단계(DataMashup 읽기, `crates/cellx-core/src/powerquery/mashup.rs`), 2단계(M 구문 읽기, `powerquery/m.rs`), 3단계(M 단계 변환기, `powerquery/convert.rs`), 4단계(코어 적용, `powerquery/apply.rs`), 5단계(화면), 6단계(xlsx 다시 저장 시 보존, `powerquery/preserve.rs`) 구현됨, 나머지는 설계. 백로그 '확장'의 Power Query 가져오기 항목과 그 하위 단계가 이 문서를 따릅니다.

## 1. 목표

- Excel 사용자가 쌓아 둔 Power Query(쿼리 편집기에서 만든 '데이터 가져오기 및 변환' 단계)를 CellX의 데이터 정리 단계로 옮겨, 같은 정리 작업을 1천만 행 규모 데이터에서 DuckDB로 다시 실행할 수 있게 합니다.
- 대용량 흐름(가져오기 → 정리 → 집계 → Excel로 내보내기) 중 '정리'의 입구입니다. Excel에서 시작한 사용자가 레시피를 다시 만들지 않아도 됩니다.
- 바꿀 수 없는 단계가 있어도 **조용히 틀린 결과를 내지 않습니다**. 어느 단계부터 옮기지 못했는지, 그 M 코드와 이유를 보여 줍니다.

## 2. 범위와 제외

### 범위
- xlsx(xlsm)의 `customXml/itemN.xml` 안 `DataMashup`을 찾아 `Formulas/Section1.m`의 `shared` 쿼리를 모두 읽습니다.
- 메타데이터에서 쿼리마다 '시트에 로드'(`FillEnabled`)·대상 표 이름(`FillTarget`)·'데이터 모델에 로드'(`FillToDataModelEnabled`)를 읽습니다. 가져오기 대화 상자에서 어떤 쿼리를 옮길지 기본 선택에 씁니다.
- 원본: 같은 통합 문서의 표·이름 범위(`Excel.CurrentWorkbook`), CSV 파일(`Csv.Document(File.Contents(…))`), 다른 xlsx 파일(`Excel.Workbook(File.Contents(…))` + 시트·표 탐색), 다른 쿼리 참조. 데이터베이스 원본 중 `Sql.Database(s)`·`PostgreSQL.Database`·`MySQL.Database`는 CellX DB 연결로 가져옵니다(아래 '데이터베이스 원본'). `Odbc.`·`OleDb.`·`Oracle.Database` 등은 함수·인수만 기록해 대화 상자에 보여 줍니다.

### 데이터베이스 원본

- `powerquery::database::database_draft`가 M 코드에서 연결 초안(종류·서버·DB·쿼리)을 만듭니다. 서버·DB는 글자로 적힌 인수(또는 `Sql.Databases` 목록에서 고른 `[Name]`)만 쓰고, 매개변수면 연결을 만들지 않습니다. SQL Server의 `tcp:`·`srv,1433`·`.`·`(local)`은 CellX 주소 모양으로 바꿉니다.
- 쿼리는 옵션 레코드의 `[Query="…"]`, 없으면 탐색 레코드의 `[Schema, Item]`으로 만든 `SELECT * FROM …`입니다. CellX DB 연결의 읽기 전용 검사를 그대로 거칩니다.
- 사용자·비밀번호는 가져오기 대화 상자에서 받습니다. 결과는 `<쿼리>_src` 데이터 시트의 저장된 연결이 되고(새로 고침 가능, 비밀번호는 OS 자격 증명 저장소), 뒤 단계는 그 시트 위의 파이프라인입니다. 다시 가져오면 같은 시트의 연결을 바꿉니다.
- 확인하지 못한 것: Power Query가 만든 M 코드 실물(특히 MySQL의 탐색 레코드)과, DB 형식별 값이 CSV를 거치며 Power Query의 형식과 달라지는 경우. 탐색 레코드 모양은 문서 예시를 기억한 것입니다.
- 3절 표의 M 함수를 CellX `TransformStep`으로 바꿉니다.
- 바꾼 레시피를 `.cellx` 프로젝트의 저장된 파이프라인(`SavedPipeline`)으로 저장하고, 원래 M 코드를 함께 보관합니다(5단계).

### 제외 (이유)
- **M 언어 실행기**: M을 직접 실행하지 않습니다. 정해진 함수 모양만 알아보고 나머지는 '바꿀 수 없음'으로 표시합니다. M 전체(지연 평가, 레코드·리스트 함수 수백 개, 오류 값)를 구현하는 것은 범위가 너무 크고, 바꾼 단계가 DuckDB에서 빨리 도는 것이 이 기능의 목적입니다.
- **xlsx로 Power Query 다시 쓰기**: CellX 레시피를 M으로 되돌려 `DataMashup`을 쓰는 일은 하지 않습니다. 가져온 xlsx를 다시 저장할 때는 원래 부분을 그대로 보존합니다(6단계, 5절 '다시 저장').
- 웹·SharePoint·폴더·OData·JSON 원본: 원본 '바꿀 수 없음'으로 표시. CellX에 해당 커넥터가 없습니다.
- 매개변수 쿼리, 사용자 정의 함수 쿼리(`(x) => …`), `Value.NativeQuery`: 바꿀 수 없음.
- 데이터 모델(`FillToDataModelEnabled`) 쪽 관계·측정값: `docs/design/data-model.md` 4절대로 읽지 않습니다.

## 3. M 함수 대응

변환은 `let` 단계를 위에서부터 하나씩 봅니다. 각 단계는 **바로 앞 단계**를 첫 인수로 받는 `Table.*` 호출이어야 합니다(앞의 앞 단계를 쓰는 갈래는 바꿀 수 없음). 열 목록이 필요한 함수는 원본 열을 알 때만 바꾸며, 바꾼 뒤 지금까지의 레시피를 `TransformPipeline::compile_with_schemas`로 검사해 없는 열·중복 이름 같은 오류를 그 단계의 '바꿀 수 없음' 이유로 보여 줍니다.

| M (쿼리 편집기 메뉴) | CellX 단계 | 차이·조건 |
|---|---|---|
| `Excel.CurrentWorkbook(){[Name=…]}[Content]` | 원본: 통합 문서 표 | |
| `Csv.Document(File.Contents(p), [Delimiter, Encoding])` (+ `Table.PromoteHeaders`) | 원본: CSV 파일. 머리글을 올리면 첫 행이 열 이름, 아니면 모든 행이 데이터이고 열 이름 `Column1…` | `Delimiter`가 텍스트면 그 구분자로 고정, 없으면 자동 감지. 열 너비 목록(고정 너비)·열 이름 목록·표 형식 `Columns`는 원본으로 읽지 않음. 열 개수 `Columns`·`QuoteStyle`은 아직 쓰지 않음 |
| `Excel.Workbook(File.Contents(p))` + `{[Item, Kind]}[Data]` | 원본: xlsx 파일의 시트·표 | |
| 다른 쿼리 이름 | 원본: 그 쿼리가 된 데이터 시트 | 가져오기 순서는 참조 순서(4단계) |
| `Table.SelectRows(t, each …)` (행 필터) | 필터 | 조건: 열과 텍스트·숫자·논리값 비교, `= null`·`<> null`, `and`·`or`·`not`, `Text.Contains`·`StartsWith`·`EndsWith`(기본 대소문자 구분, `Comparer.OrdinalIgnoreCase`면 무시). 날짜 값 `#date(y, m, d)`·`#datetime(y, m, d, h, mi, s)`는 ISO 텍스트(`2024-01-15`)로 넘겨 DuckDB가 날짜 열과 비교할 때 날짜로 읽음. 열이 아직 텍스트면 CellX는 텍스트 순서로 비교하고 Power Query는 오류(형식을 바꾼 뒤 비교하는 쿼리 편집기 기본 흐름에서는 같음). `#duration`·`#time`은 안 됨 |
| 위 + `not List.IsEmpty(List.RemoveMatchingItems(Record.FieldValues(_), {"", null}))` (빈 행 제거) | 빈 행 제거 | CellX는 공백만 있는 텍스트도 빈 값으로 봄 |
| `Table.TransformColumnTypes` (형식 변경) | 형식 바꾸기(바꿀 수 없는 값은 빈 값) | text·number(Decimal·Currency·Percentage 포함 → DOUBLE)·Int64 → BIGINT·Int32 → INTEGER·logical·date·datetime. `type any`는 아무것도 하지 않음. time·datetimezone·duration은 바꿀 수 없음. 문화권 인수는 무시. Power Query에서 변환 오류 칸은 오류 값이 되고 시트에 빈 칸으로 로드되므로 빈 값(NULL)으로 맞춤. Int64.Type이 소수를 반올림하는 방식(짝수 반올림으로 알려짐)과 DuckDB 형 변환(0.5는 멀어지는 쪽)은 다를 수 있음, 확인 못함 |
| `Table.RenameColumns` | 열 이름 바꾸기 | |
| `Table.SelectColumns` / `Table.RemoveColumns` / `Table.ReorderColumns` | 열 고르기 | 제거·순서는 열 목록 필요. 일부 열만 나열한 순서 바꾸기는 안 됨 |
| `Table.Sort` | 정렬 | Power Query는 오름차순에서 null이 앞, CellX는 항상 뒤(NULLS LAST). 확인 못함 |
| `Table.FirstN(t, n)` | 행 제한 | 조건을 쓴 FirstN은 안 됨 |
| `Table.Distinct(t[, 열])` | 중복 제거 | 열 없으면 모든 열(열 목록 필요) |
| `Table.Group(t, 키, {{이름, each 집계, 형식}})` | 그룹 집계 | `List.Sum`·`Average`·`Median`·`Min`·`Max`·`NonNullCount`, `Table.RowCount(_)`·`List.Count([열])` → 행 수, `List.Count(List.Distinct([열]))` → 고유 개수(Power Query는 null도 하나로 세고 CellX는 세지 않음). `GroupKind.Local`·'모든 행'은 안 됨 |
| `Table.NestedJoin` + 바로 다음 `Table.ExpandTableColumn` (쿼리 병합) | 조인 + 열 고르기 + 이름 바꾸기 | 열 하나 키, 왼쪽 외부·내부만. 두 쪽 열 목록 필요. 조인 결과 중 확장한 열만 남기고 새 이름으로. Power Query는 null 키끼리도 맞추는 것으로 알려졌고 SQL 조인은 맞추지 않음, 확인 못함 |
| `Table.Combine({앞 단계, 쿼리…})` (쿼리 추가) | 행 덧붙이기(UNION ALL) | CellX는 열 구조가 같아야 함. Power Query는 없는 열을 null로 채움 |
| `Table.Unpivot` / `Table.UnpivotOtherColumns` | 열 피벗 해제 | null 값 행은 빠짐(Power Query와 같음). 다른 열 피벗 해제는 열 목록 필요 |
| `Table.Pivot(t, {값…}, 열, 값 열[, 집계])` | 열 피벗 | 값은 고정 목록이나 `List.Distinct(표[피벗 열])`. `List.Distinct`는 적용할 때 앞 단계까지의 결과에서 텍스트로 바꾼 고유 값(처음 나온 순서, null 제외)을 계산해 고정 목록으로 저장(7단계). 그래서 저장된 파이프라인을 새로 고쳐도 새 값의 열은 생기지 않음(다시 가져와야 함). 미리 보기(가져오기 대화 상자)에서는 '적용할 때 확인'. 숫자 열을 피벗할 때 쿼리 편집기가 만드는 `Table.Pivot(Table.TransformColumnTypes(앞 단계, {{열, type text}}, 문화권), List.Distinct(같은 식[열]), …)`도 형식 바꾸기 + 피벗으로 바꿈. null 피벗 값의 Power Query 동작은 확인 못함. 집계가 없으면 Power Query는 중복에서 오류, CellX는 최댓값 |
| `Table.FillDown` / `Table.FillUp` | 아래로·위로 채우기 | |
| `Table.ReplaceValue(…, Replacer.ReplaceText, 열)` | 텍스트 바꾸기 | |
| `Table.ReplaceValue(t, null, 값, Replacer.ReplaceValue, 열)` | 빈 값 채우기 | 그 밖의 값 전체 바꾸기는 안 됨 |
| `Table.TransformColumns` 의 `Text.Trim`·`Upper`·`Lower`·`Proper`·`Start`·`End`·`BeforeDelimiter`·`AfterDelimiter` | 공백 제거·대/소문자·텍스트 추출 | 구분자는 첫 번째·마지막(`{0, RelativePosition.FromEnd}`)만. `Text.Clean` 등은 안 됨 |
| `Table.AddColumn(t, 이름, each [a] * [b])` (사용자 지정 열) | 계산 열 | 열·숫자 두 개의 사칙연산 하나. `Number.Round(…, n, RoundingMode.AwayFromZero)`만 반올림으로 바꿈(기본 `Number.Round`는 짝수 반올림이라 CellX와 다름) |
| `Table.AddColumn(t, 이름, each [a] & " " & [b])` (텍스트 결합) | 열 결합(null 건너뛰지 않음) | 서로 다른 열 두 개 이상, 열 사이마다 같은 텍스트(없어도 됨). 앞뒤에 붙는 텍스트·`Text.From` 같은 함수는 안 됨. Power Query처럼 하나라도 null이면 null. 숫자 열은 Power Query는 오류, CellX는 텍스트로 바꿔 이음 |
| `Table.AddColumn(t, 이름, each if … then … else …)` (조건 열) | 조건 열 | 값은 텍스트·숫자·논리값, 마지막 `else null`은 기본값 없음 |
| `Table.AddColumn(t, 이름, each Date.Year([d]))` 등 | 날짜 부분 | Year·QuarterOfYear·Month·Day, `Time.Hour`. `Date.DayOfWeek`는 0부터 세서 안 됨(Excel WEEKDAY와 다름) |
| `Table.AddColumn(t, 이름, each Text.Start([c], n))` 등 | 텍스트 추출(새 열) | |
| `Table.SplitColumn(t, c, Splitter.SplitTextByDelimiter(d), {이름…} 또는 n)` | 열 분할 | n이면 이름은 `c.1`…`c.n`(쿼리 편집기 기본). `QuoteStyle.Csv`는 안 됨 |
| `Table.CombineColumns(t, 열, Combiner.CombineTextByDelimiter(d), 이름)` (열 병합) | 열 결합 + 열 고르기 | 원래 열을 빼고 첫 열 자리에 둠. null은 건너뜀(Power Query 동작은 확인 못함) |
| `Table.Buffer` | (없음) | 결과에 영향 없음 |
| `Table.AddIndexColumn(t, 이름[, 시작, 증가])` | 인덱스 열 | 원본 행 순서(`_rid`) 기준 번호. 정렬 뒤에 두면 Power Query는 정렬된 순서로 매기지만 CellX는 원본 순서(윈도 단계와 같음) — 확인 못함 |
| `Table.Skip(t, n)` | 행 건너뛰기 | 조건을 쓴 Skip은 안 됨 |
| `Table.DuplicateColumn(t, 열, 새 이름)` | 열 복제 | |
| `Table.TransformColumnNames(t, Text.Upper/Lower/Trim)` | 열 이름 바꾸기(열마다) | 열 목록 필요. 다른 변환 함수는 안 됨 |
| 그 밖의 모든 함수(`Table.RemoveRowsWithErrors`, `Table.ExpandRecordColumn`, …) | 바꿀 수 없음 | |

### 바꿀 수 없는 단계의 표시
- **첫 번째로 바꾸지 못한 단계에서 멈춥니다.** 뒤 단계는 그 단계의 결과에 기대므로, 건너뛰고 나머지를 적용하면 조용히 틀린 결과가 됩니다(예: 인덱스 열을 추가하지 못했는데 그 열로 필터).
- `ConvertedQuery`는 바꾼 단계(`steps`, M 단계 이름·코드·CellX 단계), 멈춘 단계(`stopped`: 이름·M 코드·이유), 뒤에 남은 단계 이름(`skipped`)을 가집니다.
- 가져오기 대화 상자(5단계)는 쿼리마다 '모두 바뀜 / n단계까지 바뀜 / 원본을 읽을 수 없음'을 보여 주고, 멈춘 단계의 M 코드와 이유를 펼쳐 볼 수 있게 합니다. 사용자는 바뀐 앞부분만 가져와 데이터 정리 화면에서 이어서 만들 수 있습니다.
- 바뀐 레시피의 단계에는 원래 M 단계 이름을 메모로 남깁니다(5단계에서 `SavedPipeline`에 `source_m`·단계 이름 필드 추가).

## 4. DataMashup 형식과 근거

| 항목 | 내용 | 근거 |
|---|---|---|
| 위치 | `customXml/itemN.xml` 중 루트가 `DataMashup`(이름 공간 `http://schemas.microsoft.com/DataMashup`)인 부분, 본문은 base64 | MS-QDEFF 2.1(기억에 따름). 이번에 문서를 다시 열어 보지 못함 |
| 문자 인코딩 | UTF-16 LE(BOM)로 저장되는 것으로 알려짐. UTF-8·UTF-16 BE도 읽음 | 알려진 동작, Excel 파일로 확인 못함 |
| 이진 구조 | 버전(u32, 0) · 패키지 길이+OPC ZIP · 권한 길이+XML · 메타데이터 길이+(버전, XML 길이, XML, 내용 길이, 내용 ZIP) · 권한 바인딩 길이+바이트, 정수는 리틀 엔디언 | MS-QDEFF 2.2~2.5(기억에 따름), 확인 못함 |
| 쿼리 코드 | 패키지 ZIP의 `Formulas/Section1.m`, `section Section1;` 뒤 `shared 이름 = 식;` | 같음 |
| 로드 설정 | 메타데이터 XML의 `Item`(`ItemType` Formula, `ItemPath` `Section1/이름`, 공백은 `%20`) 아래 `Entry Type="FillEnabled" Value="l1"` 등. 값 앞 글자는 형식(`l` 숫자, `s` 텍스트) | 같음 |

- **Excel이 만든 실제 파일로 확인하지 못했습니다.** 호환성 코퍼스(POI 353개)에서 `DataMashup`이 든 파일을 찾지 못했고, 테스트는 위 구조대로 직접 만든 파일입니다. 그래서 읽기는 관대하게 했습니다: 메타데이터가 없거나 깨져도 쿼리는 읽고, `customXml/item*.xml`을 모두 살펴 `DataMashup`이 든 것을 고릅니다. 실제 파일을 얻으면 테스트 자료로 넣어야 합니다(백로그 '사용자 확인 필요').
- 쿼리 편집기가 만드는 M 코드 모양(`#"Changed Type" = Table.TransformColumnTypes(Source,{{"A", type text}})`, 빈 행 제거 식, `JoinKind.LeftOuter` 등)은 알려진 생성 코드를 기준으로 했고 이번에 Excel에서 직접 만들어 보지 못했습니다.

## 5. 구조

- `powerquery::mashup` — `read_mashup_from_xlsx(bytes) -> Option<Mashup>`: 쿼리 목록(이름·M 코드·구문 트리)과 로드 설정.
- `powerquery::m` — M 구문 읽기. 쿼리 편집기가 쓰는 부분(`let`, `each`, `if`, 함수 호출, 레코드·리스트, `[열]`·`{[Name=…]}` 접근, `type`, 연산자, 주석, `#"…"` 이름, `#(lf)` 이스케이프)만 다룹니다. 구문을 읽지 못한 쿼리는 코드와 오류를 남기고, 다른 쿼리는 계속 읽습니다.
- `powerquery::convert` — `convert_query(query, &ConvertContext) -> ConvertedQuery`. `ConvertContext`는 원본 열 목록과 다른 쿼리(데이터 시트)의 열 목록. 쿼리 이름 → 데이터 시트 이름은 `data_sheet_name`(문자·숫자·`_` 외는 `_`, 숫자로 시작하면 `q_`, 64바이트).
- `powerquery::apply` — `Workbook::apply_power_queries(mashup, 선택한 쿼리, &ApplyOptions) -> Vec<AppliedQuery>`(4단계).
  - 순서: `query_order`가 선택한 쿼리와 그 쿼리가 쓰는 쿼리(원본·병합·덧붙이기의 이름, 쿼리 안 `let` 단계 이름은 제외)를 참조 순서로 늘어놓습니다. 선택하지 않았지만 필요해서 들어간 쿼리는 `dependency`로 표시합니다. 순환이면 무엇도 바꾸지 않고 `A → B → A` 오류.
  - 원본 데이터 시트 `<쿼리 시트>_src`(`source_sheet_name`): 통합 문서 표(머리글 행으로 열 이름, 요약 행 제외)·이름 범위(머리글 없음, 열 이름 `Column1…`, 바로 뒤 `Table.PromoteHeaders`는 원본에 합침)는 열린 시트의 값을 읽어 가져옵니다(날짜 서식 숫자는 날짜). CSV는 기존 가져오기(인코딩은 `Encoding` 코드 페이지로, 구분자는 `Delimiter`가 있으면 그것으로 고정하고 없으면 자동 감지, 머리글 행은 `Table.PromoteHeaders`가 있을 때만). 머리글을 올리지 않은 CSV는 DuckDB 이름(`column0…`)을 `Column1…`로 바꾸는 단계를 마지막 열부터 레시피 앞에 붙입니다(이름은 대소문자를 구분하지 않아 앞에서부터 바꾸면 겹침). 다른 xlsx의 시트는 시트 가져오기(머리글을 올리지 않으면 열 이름을 `Column1…`로 바꾸는 단계를 레시피 앞에 붙임), 표(`Kind="Table"`)·이름 범위(`Kind="DefinedName"`)는 그 파일을 IronCalc로 열어 `Excel.CurrentWorkbook`과 같은 규칙으로 읽습니다(표는 표 머리글, 이름 범위는 `Column1…`; `Kind`에 맞는 것만 찾음). xlsx가 아닌 파일(xls·ods)의 표·이름 범위는 IronCalc가 열지 못해 오류입니다. 다른 쿼리를 원본으로 쓰면 그 쿼리의 데이터 시트를 그대로 읽습니다.
  - 파일 경로: M 코드의 경로(보통 다른 PC의 `C:\…`)는 `ApplyOptions::file_paths`로 지금 위치를 줄 수 있고, 없으면 적힌 경로를 씁니다. 파일이 없으면 그 쿼리만 오류.
  - 원본 열 목록으로 다시 변환한 레시피를 실행해 쿼리 이름의 데이터 시트(`data_sheet_name`, 있으면 바꿈)를 만들고 `SavedPipeline`(id `pq-<시트>`, 이름은 쿼리 이름)을 돌려줍니다. 프로젝트에 넣는 일은 화면(5단계)이 합니다.
  - 일부만 바뀐 쿼리도 바뀐 앞부분으로 데이터 시트를 만들지만, 그 쿼리(또는 실패한 쿼리)를 쓰는 쿼리는 적용하지 않고 이유를 남깁니다. 다른 결과 위에서 뒤 단계를 돌리면 조용히 틀린 결과가 되기 때문입니다.
  - 4-1에서 머리글을 올리지 않은 CSV, 다른 xlsx의 표·이름 범위, `Csv.Document`의 구분자 지정을 더했습니다. 데이터베이스 원본은 연결 정보가 없으면 오류로 알려 줍니다.
  - 근거와 확인하지 못한 것: `Column1…` 이름과 표 [Data]가 표 머리글을 쓴다는 것은 Excel이 만든 M 코드(바로 뒤 `Table.PromoteHeaders`·`Table.RenameColumns`의 열 이름)에서 읽은 규칙입니다. `Delimiter`가 없을 때 Power Query 기본값(문서상 쉼표로 기억)은 확인하지 못해 기존 자동 감지를 그대로 둡니다. 시트 범위 이름(sheet-scoped)이 `Excel.Workbook` 목록에 어떤 `Item`으로 나오는지, `Columns` 개수보다 열이 많거나 적은 줄의 처리, `QuoteStyle.None`(따옴표 안 줄바꿈을 행 끝으로 봄)은 Excel에서 확인하지 못했습니다.

- 화면(5단계) — `apps/desktop`의 `powerquery_commands.rs`(`power_queries`·`apply_power_queries`)와 `PowerQueryDialog.tsx`.
  - xlsx를 열 때 `read_mashup_from_xlsx`로 쿼리를 읽어 두고, 쿼리가 있으면 알림 띠에서 대화 상자를 엽니다.
  - `.cellx` 프로젝트로 저장하면 쿼리를 `power_query.json`(`SavedMashup`: 원래 부분 이름, Section1.m 텍스트, 쿼리별 로드 설정)에 함께 보관하고, 프로젝트를 열 때 M 텍스트를 다시 읽어 같은 목록을 보여 줍니다(5-1). 쿼리가 없으면 이 항목을 쓰지 않고, 읽을 수 없는 항목은 가져오기를 보여 주지 않을 뿐 프로젝트는 열립니다. 이전 버전 CellX는 이 항목을 무시하므로 형식 버전은 그대로입니다.
  - 대화 상자는 쿼리마다 Excel 로드 설정(시트 표·데이터 모델·연결만)을 보이고, 시트나 데이터 모델에 로드되는 쿼리를 기본으로 고릅니다(로드 설정이 없으면 모두). 참조되어 함께 들어가는 쿼리, 쿼리가 읽는 파일 경로(지금 위치로 바꿀 수 있음)를 보여 줍니다.
  - 목록의 변환 상태는 원본 열 없이 바꾼 결과입니다. 열 목록이 필요해서 멈춘 단계는 '가져올 때 원본 열로 확인'으로 표시하고, 가져온 뒤 결과 화면에서 실제 상태(모두 바뀜 / n단계까지 / 가져오지 못함)와 멈춘 단계의 M 코드·이유를 보여 줍니다.
  - 가져온 레시피는 프로젝트의 저장된 파이프라인에 넣고(같은 id는 바꿈), `SavedPipeline::power_query`(`PowerQueryOrigin`: 쿼리 이름, 원래 M 코드, 레시피 단계마다 M 단계 이름, 멈춘 단계)를 함께 저장합니다. 데이터 정리 화면에서 레시피를 고쳐 저장해도 이 정보는 남습니다.

- `powerquery::preserve` — xlsx 다시 저장 시 보존(6단계).
  - 확인: IronCalc의 xlsx 쓰기(`vendor/ironcalc/src/export`)는 `customXml`·`xl/connections.xml`·`queryTable`을 쓰지 않아, 고치기 전에는 Power Query가 든 xlsx를 CellX로 열었다 저장하면 쿼리·연결·쿼리 표 연결이 모두 사라졌습니다.
  - 열 때 `read_power_query_parts`가 `DataMashup`이 든 `customXml/item*.xml`(관계로 이어진 `itemProps`와 함께), `xl/connections.xml`(통합 문서 관계로 찾고 없으면 기본 위치), 표 관계로 이어진 `queryTable`(그 표의 이름·`connectionId`·열마다 `id`·`name`·`uniqueName`·`queryTableFieldId`)을 바이트 그대로 읽어 `Workbook`에 둡니다.
  - 저장할 때 `ooxml::add_extras_with`가 이 부분들을 다시 넣습니다: `customXml/itemN.xml`(+`itemPropsN.xml`과 그 관계, 이미 있는 이름은 피함)·`xl/connections.xml`과 통합 문서 관계·`[Content_Types]` 항목. 표는 이름이 같고 CellX가 쓰는 열(`id`·이름)이 읽은 때와 모두 같을 때만 `tableType="queryTable"`·`connectionId`·열의 `uniqueName`·`queryTableFieldId`를 붙이고 `xl/queryTables/queryTableN.xml`을 표 관계로 잇습니다.
  - `.cellx` 프로젝트는 통합 문서를 xlsx로 담고 열 때 같은 읽기를 거치므로, 프로젝트로 저장했다 다시 xlsx로 저장해도 남습니다.
  - 제한:
    - CellX에서 쿼리를 적용·수정해도 `DataMashup`은 원래 M 코드 그대로입니다(위 '제외'). Excel에서 새로 고치면 원래 쿼리가 다시 실행됩니다.
    - 표 이름을 바꾸거나 열을 더하거나 빼거나 표의 열 이름이 바뀐 표, 지운 표는 쿼리 표 연결을 잃고 보통 표로 저장됩니다(쿼리 표 필드가 열 `id`를 가리켜 맞지 않으면 Excel이 파일을 고치려 하기 때문). 쿼리와 연결은 남아 Excel에서는 '연결만' 쿼리처럼 보입니다. 시트 구조가 바뀌어 표 위치가 달라지는 것은 표의 `ref`를 CellX가 새로 쓰므로 문제가 없습니다.
    - 표가 아닌 옛 외부 데이터 범위(시트에 바로 붙은 `queryTable`, 이름 `ExternalData_n`만 있는 것), 데이터 모델(`xl/model/item.data`), 연결을 쓰는 피벗 캐시, `xl/connections.xml` 안 연결의 다른 참조는 따로 보존하지 않습니다.
    - Excel이 만든 실제 파일과 Excel에서 다시 열어 보기는 확인하지 못했습니다. 테스트는 CellX가 저장한 파일에 Excel 모양대로 부분을 넣어 만든 파일입니다.

## 6. 단계

1. DataMashup 읽기(쿼리 목록·로드 설정) — 구현됨
2. M 구문 읽기 — 구현됨
3. M 단계 변환기(3절 표, 멈춤 규칙) — 구현됨
4. 코어 적용: 참조 순서 정렬, 원본 데이터 시트 만들기(통합 문서 표·CSV·xlsx), 열 목록으로 다시 변환, 실행, 저장된 파이프라인 저장. 순환 참조 쿼리는 오류 — 구현됨
5. 화면: xlsx를 열 때 쿼리가 있으면 알림, '데이터 → Power Query 가져오기' 대화 상자(쿼리 목록·로드 설정 기본 선택·바뀐/멈춘 단계와 M 코드), 저장된 파이프라인에 원래 M 코드·단계 이름 보관 — 구현됨
6. xlsx 다시 저장 시 `customXml` DataMashup 부분과 연결 정보(`xl/connections.xml`, 쿼리 표의 `queryTable`) 보존 여부 확인·구현 — 구현됨
7. 데이터에 기대는 단계: `Table.Pivot`의 `List.Distinct(t[열])` 값 목록을 적용할 때 데이터에서 계산 — 구현됨. 변환기는 값이 없으면 `NEEDS_DATA`로 멈추고 `pending_pivot`(단계 이름·열)을 남기며, 적용(`apply_power_query`)이 앞 단계까지의 레시피로 `DataEngine::distinct_values`를 계산해 `ConvertContext::pivot_values`에 넣고 다시 변환
8. 변환 함수 추가: `Table.AddIndexColumn`(행 번호), `Table.Skip`, `Table.DuplicateColumn`, `#date` 비교, `&` 텍스트 결합 열, `Table.TransformColumnNames`(`Text.Trim`·대소문자) — 구현됨
