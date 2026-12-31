# ironcalc (xlsx 읽기·쓰기) — CellX 패치

crates.io `ironcalc` 0.9.1의 라이브러리 부분만 가져왔습니다(실행 파일, 예제 실행, 통합 테스트(`tests/`) 제외. 문서에 포함되는 예제 3개만 남김). 단위 테스트 `src/export/test/`는 GitHub v0.9.1 태그에서 가져왔습니다(crates.io 패키지에는 빠져 있어 `cargo test -p ironcalc`가 컴파일되지 않았음). 계산 엔진 패치는 `vendor/ironcalc_base/VENDORED.md`에 있습니다.

1. xlsx 열기: 셀마다 따로 적힌 수식(`E5*F5`, `E6*F6`, …)을 상대 위치로 본 모양이 같으면 A1→R1C1 변환을 한 번만 합니다(`import/worksheets.rs`의 `from_a1_to_rc_cached`). 「이 행」 구조적 참조처럼 위치에 따라 결과가 달라지는 수식은 재사용하지 않습니다. 환경 변수 `CELLX_CHECK_RC_CACHE`를 켜면 모든 수식을 실제로 변환해 재사용 결과와 비교합니다.
2. 데이터 표(`<f t="dataTable">`)가 있는 파일도 열기: 셀은 저장된 값으로 읽고, 데이터 표 정의는 CellX가 시트에서 읽어 다시 계산.
3. 새 오류(#SPILL!·#CALC! 등)를 rich value로 저장한 셀(`<c t="e" vm="N"><v>#VALUE!</v>`): `vm`을 `xl/metadata.xml` → `xl/richData/rdrichvalue.xml`의 `_error` 구조 `errorType`으로 따라가 실제 오류를 읽습니다(`import/rich_errors.rs`). 원본은 vm 1을 #CALC!, 2를 #SPILL!로 고정해 읽어, 같은 번호가 다른 오류인 파일(IronCalc `HLOOKUP_VLOOKUP_issue_1762.xlsx`는 둘 다 #VALUE!, `CHAR_issue_1663.xlsx`는 1이 #SPILL!)의 저장값이 틀렸습니다. 테스트: `cargo test -p ironcalc --lib rich_errors`.
4. 동적·CSE 배열 수식이 Excel 한도 8,192자를 넘으면 수식 없이 값으로 저장(`export/worksheets.rs`의 `value_of_long_array`): 데이터 시트의 GROUPBY·DQUERY 결과는 배열 상수 수식으로 저장되는데, 이보다 길면 Excel이 파일을 열지 못함.

5. 셀 서식 보존(`import/styles.rs`, `import/font_props.rs`, `export/font_xml.rs`, `export/styles_util.rs`; 모델 필드는 `vendor/ironcalc_base/VENDORED.md` 51번). 원본이 버리거나 잘못 읽고 쓰던 것:
   - `alignment`의 textRotation·indent·relativeIndent·shrinkToFit·readingOrder·justifyLastLine, dxf의 fill·centerContinuous·distributed 맞춤.
   - `border`의 diagonalUp·diagonalDown(속성 이름을 `diagonal_up`으로 찾았고 쓰지 않음), dashed·dotted·dashDot·dashDotDot·hair·slantDashDot·medium 파선 계열(모두 thin으로 읽음)과 `none`(thin으로 읽음). 저장할 때 `mediumdashed`처럼 소문자로 써 스키마에 없는 값이 되던 것도 고침.
   - `fill`의 무늬 종류와 두 색, 그라데이션(선형·경로). patternType이 없거나 none인 셀 채우기의 색을 단색으로 읽던 것도 고침.
   - `font`의 밑줄 종류, vertAlign, charset, outline·shadow·condense·extend, 소수 크기(10.5가 11이 됨), `<b val="0"/>`(굵게로 읽음). scheme·family가 없는 글꼴에 minor·2를 붙이던 것도 고침(scheme이 있으면 Excel이 테마 글꼴로 바꿔 보임).
   - `xf`의 protection(locked·hidden)·applyProtection·pivotButton, `cellStyleXfs`의 protection.
   - `dxf`의 위 항목들과 글꼴 이름·크기·protection, 자식 순서(numFmt가 border 뒤에 있어 스키마 순서와 달랐음).
   - 아직 버리는 것: `tableStyles`(사용자 지정 표 스타일)와 그 dxf의 vertical·horizontal 테두리, `cellStyle`의 hidden·customBuiltin·iLevel, `colors`의 mruColors(indexedColors는 실제 색으로 바꿔 저장), 알 수 없는 `extLst`, 전경색이 자동인 단색 채우기.

6. 서식 있는 텍스트: 공유 문자열과 인라인 문자열의 `<r>`을 읽고(`import/shared_strings.rs`, `import/sheet_data.rs`) `<r><rPr>`로 저장(`export/shared_strings.rs`, `export/font_xml.rs`). 인라인 문자열은 공유 문자열로 저장됩니다. 후리가나(`<rPh>`)의 글자를 셀 값에 붙여 읽던 것과, 앞뒤 빈칸이 있는 텍스트를 `xml:space="preserve"` 없이 저장하던 것도 고침. 아직 버리는 것: 후리가나 자체(`rPh`·`phoneticPr`), 파일이 indexedColors를 바꾼 경우 글자 색의 indexed 번호(기본 색표로 읽음).

7. xlsx 저장 속도(`export/mod.rs`): 압축 수준을 6에서 5로 낮춤.

7. 메모 읽기(`import/worksheets.rs`): 절대 경로로 적은 메모 파트(`/xl/comments/comment1.xml`, openpyxl의 표기)를 찾지 못해 파일 전체가 열리지 않던 것, 빈 `<t/>`에서 멈추던 것, 만든 이를 버리던 것을 고침. 메모 파트가 없으면 메모만 빠지고 파일은 열립니다.
8. 저장(`export/mod.rs`의 `save_xlsx_to_writer_with`): 활성 시트를 정하고, 압축하기 전에 시트 XML을 고칠 수 있는 자리를 추가. 틀 고정 읽기에 `frozenSplit` 포함.
9. 조건부 서식: 아이콘 집합의 `reverse`와 평균 규칙의 `stdDev`·`equalAverage`를 읽고 쓰고 계산(버려서 뜻이 바뀌었음). 여러 집합의 아이콘을 섞은 규칙을 화살표로 바꿔 쓰던 것을 x14 확장으로 저장. 표준 규칙에 쓸 수 없는 3Stars·3Triangles·5Boxes도 확장으로 저장(Excel이 파일을 복구하려 함). 숫자 기준에 셀 참조를 쓴 것을 0으로 읽던 것 수정.

## 테스트
`cargo test -p ironcalc --lib`(CI의 'IronCalc(내장 사본) 테스트' 작업에서도 실행). 통합 테스트(`xlsx/tests/*.rs`)는 build.rs가 만드는 생성 테스트가 필요해 가져오지 않았고, 그 xlsx 파일들은 CI 호환성 측정이 엽니다.
