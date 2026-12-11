# 설계: 통합 문서 비교·수식 감사

상태: 모든 단계 구현(#191: 설계, 코어 비교·감사 엔진과 CLI `cellx compare`·`cellx audit`; #192: 화면; #193: 열 맞춤·규칙 비교; #194: 차이 보고서 내보내기·큰 시트 맞춤·벤치마크). 백로그 '확장'의 통합 문서 비교·감사 항목과 그 하위 단계가 이 문서를 따릅니다.

## 1. 목표

- **비교**: 두 xlsx(또는 열린 통합 문서와 파일)의 차이를 시트·셀 단위로 보여 줍니다. 값·수식·서식을 따로 세고, 행이 삽입·삭제된 경우 먼저 행을 맞춘 뒤 비교해 "아래 행 전부 바뀜"이 나오지 않게 합니다.
- **감사**: 한 통합 문서의 수식 문제를 찾습니다. 끊긴 참조(`#REF!`, 없는 시트), 다른 통합 문서 연결, 빈 셀을 읽는 수식, 채운 수식 사이에 상수로 덮인 셀, 위아래(또는 좌우)와 다른 수식.
- 수식 의존성은 계산 엔진의 것(`Model::cell_precedents`)을 그대로 씁니다. 바뀐 입력이 몇 개의 수식에 영향을 주는지(영향 범위)를 비교 결과에 붙입니다.

## 2. 범위와 제외

### 범위
- 시트 짝: 이름(대소문자 무시)으로 맞춤. 새 문서 순서, 없어진 시트는 끝.
- 열 맞춤(4단계): 행보다 먼저 열을 맞춥니다(5.1절). 행 지문에는 양쪽 모두 있는 열만, 맞춘 열의 순번으로 넣어 열이 끼어들어도 행 지문이 바뀌지 않습니다.
- 행 맞춤: 행마다 내용 지문(열 번호 + 수식은 R1C1 상대형, 상수는 입력 그대로)을 만들고, 같은 위·아래를 떼어 낸 뒤 가운데를 LCS로 맞춥니다. 맞은 행 사이의 남은 행은 순서대로 짝지어 '바뀐 행'으로 보고, 나머지만 삽입·삭제입니다.
- 셀 차이 종류: 추가, 삭제, 값 변경(상수 변경 또는 같은 수식의 값 변경), 수식 변경, 수식→상수, 상수→수식, 서식만 변경. 서식은 표시 형식·글꼴·채우기·테두리·맞춤·따옴표 접두어 중 무엇이 바뀌었는지 적습니다.
- 규칙 비교(4단계): 이름 정의(이름과 범위 시트로 짝), 시트별 데이터 유효성·조건부 서식 규칙(5.2절).
- 감사 종류: 6절 표.
- 내보내기(5단계): 차이 보고서 xlsx(요약·시트별 목록·규칙)와 새 문서를 색칠한 사본(5.3절).
- CLI: `cellx compare <이전.xlsx> <새.xlsx> [--json 파일] [--report 보고서.xlsx] [--marked 사본.xlsx] [--quiet] [--limit N] [--no-format] [--no-align] [--no-rules] [--fail-on-diff]`(`--no-align`은 행·열 맞춤을 함께 끔), `cellx audit <파일.xlsx> [--json 파일] [--limit N] [--no-blank]`.

### 제외 (이유)
- **다시 계산한 값 비교**: 파일에 저장된 값을 비교합니다(Spreadsheet Compare와 같음). 다시 계산하면 CellX와 Excel의 계산 차이가 섞입니다.
- **VBA·연결·차트·피벗 비교**: Spreadsheet Compare는 매크로·연결도 비교합니다. 이름 정의·데이터 유효성·조건부 서식은 4단계에서 넣었습니다.
- **암호 걸린 파일**: 여는 쪽(`open_xlsx`)이 지원하지 않습니다.

## 3. Excel 대응과 근거

| Excel | CellX |
|---|---|
| Spreadsheet Compare: Entered Values, Calculated Values, Formulas, Cell Formats, 행/열 삽입 감지 | `compare_workbooks`: 값 변경(상수·계산 값), 수식 변경, 수식↔상수, 서식, 행 삽입·삭제 |
| Inquire 'Workbook Analysis': 오류가 있는 수식, 다른 통합 문서 참조, 빈 셀 참조, 고유 수식 수 | `audit_formulas`: `ErrorValue`·`RefError`·`MissingSheet`, `ExternalLink`, `BlankReference`, `distinct_formulas` |
| 오류 검사 규칙 '영역의 다른 수식과 일치하지 않는 수식', '인접한 수식을 생략한 수식' | `InconsistentFormula`, `ConstantInFormulaRun` |
| Inquire 'Cell Relationship' | 바뀐 입력의 영향 범위(`impact`), 기존 '참조하는 셀 추적' |

근거: Microsoft 지원 문서 'Spreadsheet Compare의 기본 작업', 'Inquire로 할 수 있는 작업', 'Excel에서 수식 오류 검색'(오류 검사 규칙 목록). Excel로 실제 결과를 대조하지는 못했습니다(9절).

## 4. 수식의 상대형

`refs::relative_form(formula, row, col)`은 A1 참조를 그 셀 기준 R1C1로 바꿉니다(`=B2*2`를 C2에서 보면 `=RC[-1]*2`). 채우기로 복사된 수식은 같은 문자열이 되므로

- 비교: 행이 밀려 `=B4*2`가 `=B5*2`가 되어도 같은 수식입니다. 행 지문에도 이 형태를 써서 움직인 행이 맞춰집니다.
- 감사: 위아래가 같은 상대형인데 가운데만 다르면 일관되지 않은 수식입니다.

시트 이름·이름 정의·구조화 참조는 쓰인 그대로 두고, 문자열 밖의 ASCII 글자는 대문자로 맞춥니다.

## 5. 비교

- 값: 파일에 저장된 값(`Workbook::value`). 숫자는 상대 오차 1e-12 안이면 같다고 봅니다(저장 시 반올림).
- 셀 집합: `sheet_data`의 셀 전부(서식만 있는 빈 셀 포함). 행 지문은 내용이 있는 셀만 씁니다.
- 큰 시트: 같은 위·아래를 떼어 낸 가운데가 400만 쌍(이전 행 수 × 새 행 수, LCS 표 16 MB)을 넘으면 먼저 양쪽에 한 번씩만 나오는 행 지문을 닻으로 삼아(순서가 맞는 가장 긴 닻 줄, patience diff) 가운데를 나누고, 닻 사이 조각을 다시 같은 방법으로 맞춥니다(5단계, 깊이 32까지). 닻이 없는데도 너무 큰 조각만 위치대로 비교하고 `aligned: false`로 알립니다. 4단계까지는 10만 행 시트에서 행이 위·아래 끝이 아닌 곳에 끼면 가운데 전체가 위치 비교로 떨어져 그 아래 행이 모두 '바뀜'으로 나왔습니다.
- 상한: 목록은 `max_diffs`(기본 1만)까지, 개수는 끝까지 셉니다(`truncated`).
- 영향 범위: 새 문서에서 상수가 바뀐(추가·값 변경·수식→상수) 셀 최대 500개에 대해, 그 셀에 의존하는 수식 수(간접 포함, 1만에서 멈춤). 엔진의 `cell_dependents`는 계산 전 문서에서 부를 때마다 색인을 다시 만들므로, 모든 수식의 `cell_precedents`를 한 번 뒤집은 `audit::DependentIndex`를 씁니다.

### 5.1 열 맞춤

- 열 지문은 두 가지입니다: 위에서 아래로 이어 붙인 값의 해시(행 번호 없음)와, 서로 다른 값 해시 중 가장 작은 128개(bottom-k 스케치).
- 같은 위·아래 열을 떼어 낸 뒤 가운데를 LCS로 맞추는데, 두 열은 지문이 같거나 스케치로 어림한 Jaccard 유사도가 0.5 이상이면 같은 열로 봅니다. 행이 끼어들거나 몇 칸이 바뀌어도 열은 맞춰집니다(정확한 지문만 쓰면 행 하나만 끼어도 모든 열이 달라져 동시 맞춤이 안 됨).
- 짝이 없는 열 중 내용이 있는 것이 삽입·삭제된 열(`inserted_cols`·`deleted_cols`)이고, 짝지은 열은 `col_runs`(`[이전 열, 새 열, 길이]`)로 화면에 넘깁니다. 셀 차이의 `CellSide.col`은 그쪽 열, `CellDiff.col`·`cell`은 새 쪽(삭제면 이전 쪽) 열입니다.
- 한계: 값이 거의 같은 열(0/1 표시 열 여러 개)은 서로 바뀌어 맞을 수 있습니다(LCS 순서 유지로 줄어듦). 열이 끼어들어 상대 참조 거리(R1C1)가 바뀐 수식은 수식 변경으로 나옵니다(행 삽입과 같음).

### 5.2 규칙 비교

- 데이터 유효성은 설정(종류·연산자·수식·메시지 등 빈 값이 아닌 것)을 짧은 글로, 조건부 서식은 규칙과 서식 내용(`dxf_id` 대신 실제 서식)을 짧은 글로 바꿔 비교합니다. 파일마다 서식 번호가 달라도 같은 서식이면 같습니다.
- 짝짓기 순서: ① 범위와 규칙이 모두 같으면 차이 아님 ② 범위가 같으면 변경 ③ 규칙이 같고 범위만 다르면 변경(옮김) ④ 나머지는 추가·삭제. 범위는 대소문자를 무시합니다.
- 이름 정의는 범위 시트(없으면 통합 문서)별로 같은 이름끼리만 변경으로 짝짓고, 이름이 바뀐 것은 삭제와 추가입니다.
- 결과는 `CompareReport.rules`(`RuleDiff { kind, change, sheet, old, new }`), 개수는 `counts.rules`. 시트의 유효성·조건부 서식이 바뀌면 그 시트도 '바뀜'입니다. 새 시트·없어진 시트의 규칙은 따로 적지 않습니다.

### 5.3 차이 보고서 내보내기

- `compare_export::report_workbook(report, 이전 이름, 새 이름)` → 새 통합 문서:
  - '요약': 시트별 상태와 개수(셀 차이·종류 7가지·삽입/삭제 행·열), 합계, 규칙 차이 수, 목록 상한·맞추지 못한 시트 안내, 시트별 삽입·삭제 행·열 위치(`3-5, 9`), 색 구분.
  - 시트별 목록(같지 않은 시트마다 한 장, 이름은 원래 시트 이름을 Excel 규칙에 맞게 고치고 31자·중복 처리): 셀, 종류(종류 색), 이전 셀·입력·값, 새 셀·입력·값, 서식 부분, 영향 수식 수. 머리글 고정.
  - '규칙': 이름·유효성·조건부 서식 차이(종류, 변경, 시트, 이전/새 범위·규칙).
  - 수식은 글자로(따옴표 접두어) 적어 보고서에서 다시 계산되지 않습니다. 셀은 엔진 모델에 바로 써서(실행 취소 기록 없음) 1만 줄도 빠릅니다.
- `Workbook::mark_differences(report, notes)` → 비교한 새 문서(같은 파일을 다시 연 것)에 차이를 칠합니다: 셀마다 종류 색 채우기(원래 서식 위에), 바뀐 시트 탭 주황·새 시트 탭 초록, 메모에 이전 내용(`값: 이전 10`, 수식은 값과 함께; 이미 메모가 있으면 뒤에 덧붙임). 삭제된 셀은 행·열이 새 문서에 남아 있으면 그 자리에 빨강으로 칠하고, 행·열째 지워진 셀은 목록에만 있습니다(`unplaced`). 시트 이름·순서가 비교 결과와 다르면 거부합니다.
- 목록과 색칠은 `max_diffs`(CLI `--limit`)까지의 차이만 다룹니다. 개수는 전부입니다.
- 색: 추가 #C6EFCE, 삭제 #FFC7CE, 값 #FFEB9C, 수식 #BDD7EE, 수식→상수 #F8CBAD, 상수→수식 #DDEBF7, 서식 #E4DFEC(화면 대화상자와 같은 색 계열, 수식→상수만 주황으로 구별). 서식 차이 셀은 채우기로 덮이므로 무엇이 바뀌었는지는 메모·목록에서 봅니다.
- Spreadsheet Compare의 'Export Results'는 차이 목록 하나를 xlsx로 냅니다. 색칠한 사본은 CellX가 더한 것입니다. 비교 창의 「보고서 내보내기...」·「색칠한 사본 저장...」 단추가 같은 파일을 저장합니다(`compare_export`). 열린 통합 문서가 새 쪽이면 그 문서를 저장 위치에 xlsx로 쓰고 다시 읽어 칠하므로 열린 문서는 바뀌지 않습니다.

## 6. 감사 규칙

| 종류 | 조건 | `detail` |
|---|---|---|
| `ref_error` | 문자열 밖 수식에 `#REF!` | `#REF!` |
| `missing_sheet` | 없는 시트를 가리키는 참조(외부 연결 제외) | 시트 이름 |
| `error_value` | 수식 값이 오류(위 둘이 아닌 경우) | 오류 값 |
| `external_link` | `[1]Sheet!A1`·`'[Book.xlsx]S'!A1` 꼴(구조화 참조 `t[a]`·`[@a]`·`[[#This Row],…]` 제외) | 연결 |
| `blank_reference` | 한 칸 참조가 빈 셀(끊긴 참조가 없을 때) | 빈 셀 주소 |
| `constant_in_formula_run` | 숫자 상수인데 위아래(또는 좌우) 이웃이 같은 상대형 수식 | 이웃 수식 |
| `inconsistent_formula` | 수식인데 위아래(또는 좌우) 이웃이 같은 상대형이고 이 셀만 다름 | 이웃 수식 |

이웃 규칙은 바로 붙은 두 이웃만 봅니다(Excel 오류 검사와 같은 좁은 기준, 오탐을 줄임). 끝 행(합계 바로 위)이 덮인 경우는 찾지 못합니다.

## 7. 데이터 구조

- `compare.rs`: `CompareOptions { max_diffs, align_rows, align_cols, rules, formats, impact_cells }`, `CompareReport { sheets: Vec<SheetDiff>, rules: Vec<RuleDiff>, counts: DiffCounts, truncated }`, `SheetDiff { name, status, old_index, new_index, inserted_rows, deleted_rows, inserted_cols, deleted_cols, aligned, row_runs, col_runs, counts, cells }`(`row_runs`: 짝지은 행 구간 `[이전 행, 새 행, 길이]` — 나란히 보기가 맞춘 행을 같은 줄에 놓는 데 씀), `CellDiff { kind, col, cell, old, new: Option<CellSide { row, col, input, value }>, format, impact }`, `align_rows(&[u64], &[u64])`, `Workbook::compare_with`.
- `formula_audit.rs`: `AuditOptions { max_findings, blank_references }`, `AuditReport { formula_cells, distinct_formulas, counts, findings, truncated }`, `Finding { kind, sheet, sheet_name, row, col, cell, input, detail }`, `Workbook::audit_formulas`.
- JSON은 serde 직렬화 그대로(종류는 snake_case) — 화면(3단계)과 CLI `--json`이 같은 모양을 씁니다.
- 화면(3단계): Tauri `compare_commands.rs`의 `compare_workbooks(old_path, new_path?, formats, align_rows)`(새 쪽이 없으면 열린 통합 문서), `compare_cells(side, sheet, rows, cols)`(나란히 보기 창, 한 번에 4,000칸까지), `compare_close`, `audit_formulas(blank_references)`. 비교한 파일은 대화상자가 열린 동안 `CompareState`에 두어 창을 옮길 때 다시 열지 않습니다. 열린 통합 문서 쪽은 그때그때 읽으므로 비교 뒤에 고치면 나란히 보기가 어긋날 수 있습니다(다시 「비교」). 화면은 항상 서식까지 비교하고 「서식 차이 표시」는 목록에서만 거릅니다.

## 8. 단계별 PR

1. 설계(이 문서)
2. 코어: `relative_form`, 행 맞춤, 비교·감사, `DependentIndex`, CLI `cellx compare`·`cellx audit`, 테스트
3. 화면: '검토 → 통합 문서 비교…'(파일 고르기, 시트 목록·개수, 좌우 격자에 차이 색, 다음/이전 차이, 서식 차이 켜고 끄기), '수식 감사' 창(종류별 목록, 클릭하면 셀로 이동), Tauri 명령 `compare_workbooks`·`audit_formulas`, 기능 문서
4. 열 삽입 정렬, 이름 정의·데이터 유효성·조건부 서식 규칙 비교
5. 결과 내보내기(차이 보고서 xlsx: 시트별 목록과 색칠한 사본), 큰 시트 행 맞춤(유일 행 닻), 벤치마크(10만 행 비교 시간, `cellx bench-compare`, `docs/benchmarks.md`)

## 9. 확인한 것과 확인하지 못한 것

- 확인: 단위 테스트(행 삽입 뒤 수식 이동은 차이 아님, 수식→상수, 서식 부분, 시트 추가·삭제, 상한, 감사 규칙 7종, 외부 연결과 구조화 참조 구분, 열 삽입, 열 삭제와 행 삽입을 함께, 유효성·조건부 서식·이름의 변경·옮김·추가·삭제, 3,000행 닻 맞춤, 보고서 시트·목록·색·저장 후 다시 열기, 색칠한 사본의 색·탭·메모). 10만 행 비교 시간(`docs/benchmarks.md`).
- 확인하지 못함: Excel Spreadsheet Compare·Inquire 실제 출력과의 대조(Windows Office Professional Plus 필요). Spreadsheet Compare가 열 삽입과 규칙 변경을 어떤 단위로 보여 주는지. 실무 큰 파일(10만 행 이상)의 비교 시간(합성 시트로만 잼). 보고서·색칠한 사본을 Excel에서 연 모습(CellX로 다시 열어 확인).
