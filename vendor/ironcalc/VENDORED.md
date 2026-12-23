# ironcalc (xlsx 읽기·쓰기) — CellX 패치

crates.io `ironcalc` 0.9.1의 라이브러리 부분만 가져왔습니다(실행 파일, 예제 실행, 통합 테스트(`tests/`) 제외. 문서에 포함되는 예제 3개만 남김). 단위 테스트 `src/export/test/`는 GitHub v0.9.1 태그에서 가져왔습니다(crates.io 패키지에는 빠져 있어 `cargo test -p ironcalc`가 컴파일되지 않았음). 계산 엔진 패치는 `vendor/ironcalc_base/VENDORED.md`에 있습니다.

1. xlsx 열기: 셀마다 따로 적힌 수식(`E5*F5`, `E6*F6`, …)을 상대 위치로 본 모양이 같으면 A1→R1C1 변환을 한 번만 합니다(`import/worksheets.rs`의 `from_a1_to_rc_cached`). 「이 행」 구조적 참조처럼 위치에 따라 결과가 달라지는 수식은 재사용하지 않습니다. 환경 변수 `CELLX_CHECK_RC_CACHE`를 켜면 모든 수식을 실제로 변환해 재사용 결과와 비교합니다.
2. 데이터 표(`<f t="dataTable">`)가 있는 파일도 열기: 셀은 저장된 값으로 읽고, 데이터 표 정의는 CellX가 시트에서 읽어 다시 계산.
3. 새 오류(#SPILL!·#CALC! 등)를 rich value로 저장한 셀(`<c t="e" vm="N"><v>#VALUE!</v>`): `vm`을 `xl/metadata.xml` → `xl/richData/rdrichvalue.xml`의 `_error` 구조 `errorType`으로 따라가 실제 오류를 읽습니다(`import/rich_errors.rs`). 원본은 vm 1을 #CALC!, 2를 #SPILL!로 고정해 읽어, 같은 번호가 다른 오류인 파일(IronCalc `HLOOKUP_VLOOKUP_issue_1762.xlsx`는 둘 다 #VALUE!, `CHAR_issue_1663.xlsx`는 1이 #SPILL!)의 저장값이 틀렸습니다. 테스트: `cargo test -p ironcalc --lib rich_errors`.
4. 동적·CSE 배열 수식이 Excel 한도 8,192자를 넘으면 수식 없이 값으로 저장(`export/worksheets.rs`의 `value_of_long_array`): 데이터 시트의 GROUPBY·DQUERY 결과는 배열 상수 수식으로 저장되는데, 이보다 길면 Excel이 파일을 열지 못함.


## 테스트
`cargo test -p ironcalc --lib`(CI의 'IronCalc(내장 사본) 테스트' 작업에서도 실행). 통합 테스트(`xlsx/tests/*.rs`)는 build.rs가 만드는 생성 테스트가 필요해 가져오지 않았고, 그 xlsx 파일들은 CI 호환성 측정이 엽니다.
