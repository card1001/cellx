# 설계: 통합 문서 비교·수식 감사

상태: 1~3단계 구현(#191: 설계, 코어 비교·감사 엔진과 CLI `cellx compare`·`cellx audit`; 3단계: 화면). 4단계(열 정렬·규칙 비교)부터 남음. 백로그 '확장'의 통합 문서 비교·감사 항목과 그 하위 단계가 이 문서를 따릅니다.

## 1. 목표

- **비교**: 두 xlsx(또는 열린 통합 문서와 파일)의 차이를 시트·셀 단위로 보여 줍니다. 값·수식·서식을 따로 세고, 행이 삽입·삭제된 경우 먼저 행을 맞춘 뒤 비교해 "아래 행 전부 바뀜"이 나오지 않게 합니다.
- **감사**: 한 통합 문서의 수식 문제를 찾습니다. 끊긴 참조(`#REF!`, 없는 시트), 다른 통합 문서 연결, 빈 셀을 읽는 수식, 채운 수식 사이에 상수로 덮인 셀, 위아래(또는 좌우)와 다른 수식.
- 수식 의존성은 계산 엔진의 것(`Model::cell_precedents`)을 그대로 씁니다. 바뀐 입력이 몇 개의 수식에 영향을 주는지(영향 범위)를 비교 결과에 붙입니다.

## 2. 범위와 제외

### 범위
- 시트 짝: 이름(대소문자 무시)으로 맞춤. 새 문서 순서, 없어진 시트는 끝.
- 행 맞춤: 행마다 내용 지문(열 번호 + 수식은 R1C1 상대형, 상수는 입력 그대로)을 만들고, 같은 위·아래를 떼어 낸 뒤 가운데를 LCS로 맞춥니다. 맞은 행 사이의 남은 행은 순서대로 짝지어 '바뀐 행'으로 보고, 나머지만 삽입·삭제입니다.
- 셀 차이 종류: 추가, 삭제, 값 변경(상수 변경 또는 같은 수식의 값 변경), 수식 변경, 수식→상수, 상수→수식, 서식만 변경. 서식은 표시 형식·글꼴·채우기·테두리·맞춤·따옴표 접두어 중 무엇이 바뀌었는지 적습니다.
- 감사 종류: 6절 표.
- CLI: `cellx compare <이전.xlsx> <새.xlsx> [--json 파일] [--limit N] [--no-format] [--no-align] [--fail-on-diff]`, `cellx audit <파일.xlsx> [--json 파일] [--limit N] [--no-blank]`.

### 제외 (이유)
- **열 삽입 정렬**: 실무 비교의 대부분은 행 추가입니다. 같은 방법을 열에 적용할 수 있지만 행·열 동시 맞춤은 모호해 다음 단계(백로그 하위 항목)로 둡니다.
- **다시 계산한 값 비교**: 파일에 저장된 값을 비교합니다(Spreadsheet Compare와 같음). 다시 계산하면 CellX와 Excel의 계산 차이가 섞입니다.
- **VBA·연결·이름 정의·차트·피벗 비교**: Spreadsheet Compare는 이름·매크로·연결도 비교합니다. 셀 비교가 먼저이고, 이름 정의 비교는 다음 단계로 둡니다.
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
- 큰 시트: 같은 위·아래를 떼어 낸 가운데가 400만 쌍(이전 행 수 × 새 행 수)을 넘으면 맞추지 않고 위치대로 비교하고 `aligned: false`로 알립니다(LCS 표 16 MB 상한).
- 상한: 목록은 `max_diffs`(기본 1만)까지, 개수는 끝까지 셉니다(`truncated`).
- 영향 범위: 새 문서에서 상수가 바뀐(추가·값 변경·수식→상수) 셀 최대 500개에 대해, 그 셀에 의존하는 수식 수(간접 포함, 1만에서 멈춤). 엔진의 `cell_dependents`는 계산 전 문서에서 부를 때마다 색인을 다시 만들므로, 모든 수식의 `cell_precedents`를 한 번 뒤집은 `audit::DependentIndex`를 씁니다.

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

- `compare.rs`: `CompareOptions { max_diffs, align_rows, formats, impact_cells }`, `CompareReport { sheets: Vec<SheetDiff>, counts: DiffCounts, truncated }`, `SheetDiff { name, status, old_index, new_index, inserted_rows, deleted_rows, aligned, row_runs, counts, cells }`(`row_runs`: 짝지은 행 구간 `[이전 행, 새 행, 길이]` — 나란히 보기가 맞춘 행을 같은 줄에 놓는 데 씀), `CellDiff { kind, col, cell, old, new: Option<CellSide { row, input, value }>, format, impact }`, `align_rows(&[u64], &[u64])`, `Workbook::compare_with`.
- `formula_audit.rs`: `AuditOptions { max_findings, blank_references }`, `AuditReport { formula_cells, distinct_formulas, counts, findings, truncated }`, `Finding { kind, sheet, sheet_name, row, col, cell, input, detail }`, `Workbook::audit_formulas`.
- JSON은 serde 직렬화 그대로(종류는 snake_case) — 화면(3단계)과 CLI `--json`이 같은 모양을 씁니다.
- 화면(3단계): Tauri `compare_commands.rs`의 `compare_workbooks(old_path, new_path?, formats, align_rows)`(새 쪽이 없으면 열린 통합 문서), `compare_cells(side, sheet, rows, cols)`(나란히 보기 창, 한 번에 4,000칸까지), `compare_close`, `audit_formulas(blank_references)`. 비교한 파일은 대화상자가 열린 동안 `CompareState`에 두어 창을 옮길 때 다시 열지 않습니다. 열린 통합 문서 쪽은 그때그때 읽으므로 비교 뒤에 고치면 나란히 보기가 어긋날 수 있습니다(다시 「비교」). 화면은 항상 서식까지 비교하고 「서식 차이 표시」는 목록에서만 거릅니다.

## 8. 단계별 PR

1. 설계(이 문서)
2. 코어: `relative_form`, 행 맞춤, 비교·감사, `DependentIndex`, CLI `cellx compare`·`cellx audit`, 테스트
3. 화면: '검토 → 통합 문서 비교…'(파일 고르기, 시트 목록·개수, 좌우 격자에 차이 색, 다음/이전 차이, 서식 차이 켜고 끄기), '수식 감사' 창(종류별 목록, 클릭하면 셀로 이동), Tauri 명령 `compare_workbooks`·`audit_formulas`, 기능 문서
4. 열 삽입 정렬, 이름 정의·데이터 유효성·조건부 서식 규칙 비교
5. 결과 내보내기(차이 보고서 xlsx: 시트별 목록과 색칠한 사본), 벤치마크(10만 행 비교 시간)

## 9. 확인한 것과 확인하지 못한 것

- 확인: 단위 테스트(행 삽입 뒤 수식 이동은 차이 아님, 수식→상수, 서식 부분, 시트 추가·삭제, 상한, 감사 규칙 7종, 외부 연결과 구조화 참조 구분).
- 확인하지 못함: Excel Spreadsheet Compare·Inquire 실제 출력과의 대조(Windows Office Professional Plus 필요). 실무 큰 파일(10만 행 이상)의 비교 시간.
