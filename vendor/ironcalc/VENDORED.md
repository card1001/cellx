# ironcalc (xlsx 읽기·쓰기) — CellX 패치

crates.io `ironcalc` 0.9.1의 라이브러리 부분만 가져왔습니다(실행 파일, 예제 실행, 테스트 파일 제외. 문서에 포함되는 예제 3개만 남김). 계산 엔진 패치는 `vendor/ironcalc_base/VENDORED.md`에 있습니다.

1. xlsx 열기: 셀마다 따로 적힌 수식(`E5*F5`, `E6*F6`, …)을 상대 위치로 본 모양이 같으면 A1→R1C1 변환을 한 번만 합니다(`import/worksheets.rs`의 `from_a1_to_rc_cached`). 「이 행」 구조적 참조처럼 위치에 따라 결과가 달라지는 수식은 재사용하지 않습니다. 환경 변수 `CELLX_CHECK_RC_CACHE`를 켜면 모든 수식을 실제로 변환해 재사용 결과와 비교합니다.
2. 데이터 표(`<f t="dataTable">`)가 있는 파일도 열기: 셀은 저장된 값으로 읽고, 데이터 표 정의는 CellX가 시트에서 읽어 다시 계산.
3. 새 오류(#SPILL!·#CALC! 등)를 rich value로 저장한 셀(`<c t="e" vm="N"><v>#VALUE!</v>`): `vm`을 `xl/metadata.xml` → `xl/richData/rdrichvalue.xml`의 `_error` 구조 `errorType`으로 따라가 실제 오류를 읽습니다(`import/rich_errors.rs`). 원본은 vm 1을 #CALC!, 2를 #SPILL!로 고정해 읽어, 같은 번호가 다른 오류인 파일(IronCalc `HLOOKUP_VLOOKUP_issue_1762.xlsx`는 둘 다 #VALUE!, `CHAR_issue_1663.xlsx`는 1이 #SPILL!)의 저장값이 틀렸습니다. 이 크레이트의 테스트는 CI에서 돌지 않으므로 `src/export/test.rs`를 빈 파일로 만들어 로컬에서 `cargo test -p ironcalc --lib rich_errors`로 확인합니다.
