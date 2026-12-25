# ironcalc_base 0.9.1 (CellX 포크)

원본: https://github.com/ironcalc/IronCalc (MIT OR Apache-2.0), crates.io `ironcalc_base` 0.9.1.
`Cargo.toml`의 `[patch.crates-io]`로 이 사본을 씁니다.

CellX에서 바꾼 부분:

1. 한국어 Excel 기본값: 기본 글꼴 맑은 고딕 11pt, 기본 열 너비 72px(8.38자), 기본 행 높이 22px(16.5pt).
   열 너비 변환을 OOXML 규칙(픽셀 = 글자 수 × 8 + 5)으로, 행 높이 변환을 96dpi 기준(pt × 4/3)으로 변경.
2. `update_range_style`에 `font.name` 경로 추가 (글꼴 이름 변경).
3. `UserModel::get_model_mut` 추가 — 데이터 엔진 결과를 실행 취소 기록 없이 쓰기 위해.
4. `Clipboard`에 `csv()`, `sheet()`, `range()`, `data()` 접근자 추가.
5. `UserModel::undo_depth` 추가 — CellX의 실행 취소 기록(데이터 엔진 수식)을 IronCalc 기록과 맞추기 위해.
6. `supported_function_names()` 추가 — 수식 자동완성 목록.
7. `ClipboardCell`의 `text()`, `style()` 접근자 추가와 공개 — 선택하여 붙여넣기(값만, 서식만, 행/열 바꿈).
8. 이름 정의의 첫 글자에 한글 등 유니코드 문자 허용(Excel과 같음) — `is_valid_a1_identifier`.
9. `Parser::set_tables`, `Model::refresh_parser_tables` — 불러온 뒤에 만든 표의 구조적 참조(`표1[금액]`) 해석.
10. 행 정보(`Worksheet::rows`)를 행 번호 순으로 유지하고 이진 탐색 — 행 숨기기·높이·스타일 조회가 행마다 전체를 훑어 필터·윤곽에서 O(n²)이던 문제.
11. `Styles::get_style` 공개 — 정렬·중복 제거에서 서식을 인덱스로 비교하고 필요할 때만 다시 씀.
12. 증분 재계산: `dependencies` 모듈(수식→참조 셀 역방향 인덱스), `Model::evaluate_changed`·`invalidate_dependencies`, `UserModel::content_changes_since`·`content_changes_on_top`.
13. 조회 캐시: `functions/lookup_cache` — 한 번의 계산 안에서 VLOOKUP·HLOOKUP·MATCH 범위를 한 번만 읽고 정확히 일치 해시 인덱스 사용.
14. 행 삽입·삭제: `row_insert` — 셀을 그대로 옮기고 참조는 해석된 수식에서 조정(#REF!가 되는 수식만 문자열 경로). 행 삭제 실행 취소 때 #REF!가 된 수식 복원(`Diff::DeleteRows::refs`).
15. 숫자 반올림(`to_excel_precision`, `to_precision`): 자릿수가 정밀도보다 적은 정수는 문자열 왕복 없이 그대로 반환(결과 동일).
16. 협업용 전송 대기열을 끌 수 있게 함(`UserModel::set_send_queue_enabled`). 실행 취소·다시 실행은 변경 목록을 복사하지 않고 옮김.
17. 행·열 숨김(`SetRowHidden`, `SetColumnHidden`)은 증분 재계산 대상, SUBTOTAL은 휘발성.
18. `Diff::SetCells`·`UserModel::set_cells`: 셀을 통째로(내용·서식·해석된 수식) 바꾸는 실행 취소 가능한 변경 — 정렬·중복 제거.
19. 열 삽입·삭제도 패치 14와 같은 방식(`row_insert`의 `columns`), 열 삭제 실행 취소 때 #REF! 수식 복원(`Diff::DeleteColumns::refs`).
20. 수식 분석: `audit` 모듈 — `Model::cell_precedents`(참조되는 셀), `cell_dependents`(참조하는 셀), `formula_steps`(수식 계산: IF·IFERROR·IFNA는 선택된 분기만 계산).
21. 구조적 참조 유지: `Node::ReferenceKind`·`RangeKind`의 `structured` 필드(`StructuredRef`)로 `표1[금액]`·`표1[@금액]`을 쓴 그대로 표시·저장(R1C1 내부 문자열 포함, xlsx에는 `[#This Row]` 표기). `[#This Row]`는 행 기준 상대 참조로 해석해 열 전체가 수식 하나를 공유. 렉서가 `@` 표기와 표 안의 이름 없는 `[@열]`을 읽음. 표 이름·열 이름은 대소문자 무시. `Model::restructure` — 표가 커지거나 이름이 바뀌거나 범위로 변환될 때 수식을 다시 해석.
22. 동적 배열 증분 재계산: 넘치는 배열이 있어도 `evaluate_changed`가 부분 계산. 다시 계산하는 배열은 먼저(전체 계산이 찾은 순서로), 그 넘친 범위를 읽는 수식도 함께 계산. 범위 크기가 바뀌거나, 수정이 다른 배열의 범위 안이거나, #SPILL!·초기화된 배열이 있으면 전체 계산. 부분 계산에서 다시 계산하지 않는 배열의 넘친 셀은 저장된 값으로 읽음.
23. 병렬 전체 계산(`parallel.rs`): 의존 관계로 이어진 수식 묶음을 스레드마다 모델 사본에서 계산해 값을 합치고, 입력을 알 수 없는 수식·동적 수식이 있는 묶음은 마지막에 계산. 지난 전체 계산이 250 ms 이상일 때만(`set_parallel_threshold_ms`), 스레드 수는 `set_evaluation_threads`. 묶음 나누기는 의존 인덱스에 보관. `StaticResult`에 `Clone`.
24. Excel 호환성(1900 날짜 체계): 일련번호 0은 1900-01-00, 60은 실재하지 않는 1900-02-29(`convert_to_serial_number`, `from_excel_date`, `formatter::dates::excel_date_parts`). DAY·MONTH·YEAR·WEEKDAY·WEEKNUM·ISOWEEKNUM·EOMONTH·WORKDAY·NETWORKDAYS·YEARFRAC·DATEDIF·TEXT가 이 달력을 따름. 1904 날짜 체계(`WorkbookSettings::date1904`, xlsx `workbookPr date1904` 읽기·쓰기, 스레드별 오프셋 `set_date1904`), 음수 날짜 표시. 바뀐 IronCalc 단위 테스트는 Excel 값으로 갱신.
25. Excel 호환성(함수): TIME 인수 32767 제한, HOUR·MINUTE·SECOND 범위, TEXT 시간 반올림·`ss.0` 소수 초·`mm:ss`의 분, 생략 인수(#N/A·기본값), 주말 코드, DATE 일·월 한계, COUPPCD/COUPNCD(만기일에서 바로 계산)·COUPDAYS(basis 1), ACCRINT·AMORLINC 경계, RATE guess(0 포함), IRR 정밀도, BASE·DECIMAL, NUMBERVALUE, AND·OR 오류 전파, SUBTOTAL 6·110·111, BINOM.INV, SKEW.P, WRAPCOLS·WRAPROWS, TEXTAFTER·TEXTBEFORE 빈 구분자, ENCODEURL 길이, CONVERT 섭씨, BESSELJ·BESSELY(Numerical Recipes 근사, Excel과 같은 값), 숫자→텍스트 변환 15자리·지수 표기(`excel_number_to_text`).
26. 배열: 단일 인수 함수(CHAR, CODE, NOT, IS 계열, ENCODEURL)를 범위·배열에 원소별로 적용(`Model::lift_unary`), `@F(범위)`는 행·열이 만나면 그 셀에 적용. CONCAT·TEXTJOIN이 함수가 돌려준 배열을 받음. 동적 배열 표시가 없는 수식의 배열 결과는 왼쪽 위 값. `@` 아래 연산식에 괄호 유지.
27. 이름 정의: 상수·수식 이름(`ParsedDefinedName::Formula`), 시트 범위 이름 `Data!이름`, 삭제된 참조 `Sheet2!#REF!`.
28. 이름 정의 보강: 상수·수식 이름을 새로 만들 수 있음(시트 없는 맨 참조만 거부), 이름이 자기 자신을 참조하면 #CIRC!, `'Q1 Sales'!이름`처럼 따옴표 시트의 이름, 시트 이름을 바꾸면 `시트!이름`도 따라 바뀜. `Sheet2!#REF!`는 시트 이름을 유지(`WrongReferenceKind`, 행·열 `i32::MIN`).
29. 다른 통합 문서 참조 `[1]Sheet1!A1`는 존재하지 않는 시트 참조로 읽어 #REF!(수식 텍스트는 유지). FORMULATEXT에 범위를 주면 셀마다 수식 텍스트 배열.
30. 테스트: CellX 기본값(글꼴 11pt, 행 높이, 열 너비 변환)과 구조적 참조 표기에 맞춰 기존 테스트 기대값 갱신, `test_cellx_excel_compat` 추가. CI에서 이 사본의 단위 테스트를 실행.
31. 배열 전파: 스칼라 인수만 받는 함수(약 280개, IF·IFERROR·WORKDAY 등 제외)에 범위나 배열을 주면 원소마다 계산(`Model::broadcast_scalar_call`, Excel처럼 한 행·한 열은 반복, 모자란 칸은 #N/A). 원래 배열만 전파하고 범위는 수식 행과 교차하던 ROUND 등도 포함. 정적 분석에서 인수가 모두 스칼라면 이 경로를 타지 않음. 열 전체 범위는 사용 영역만 읽고 빈 칸 결과는 한 번만 계산(`evaluate_range_clipped`). AVERAGEA 배열, N 원소별, LARGE·SMALL 오류 전파, SHEETS(참조), 다른 시트의 CELL("address").
32. 이름 정의: 상대 참조가 있는 이름(`Sheet1!$A1`)은 쓰는 셀 기준(A1에서 센 거리)으로 계산. 의존 인덱스가 이름 뒤의 참조(셀·범위·수식 이름)를 따라가 증분 재계산 대상이 됨(`collect_with_names`).
33. 다른 통합 문서 시트 이름 `[1]Sheet1`은 따옴표 없이 씀(`quote_name`).
34. 일반 서식 숫자는 유효숫자 15자리까지만 표시(12345678.123456이 12345678.123455999로 보이던 문제). 화면에서는 CellX 격자가 열 너비에 맞춰 다시 맞춤.
35. 셀 입력에서 시각("13:30", "6:05:10", "1:30 PM")과 날짜+시각("2025-05-04 13:30")을 엑셀처럼 숫자로 읽고 h:mm, h:mm:ss, h:mm AM/PM, yyyy-mm-dd h:mm 서식을 붙임(`parse_date_time_input`). 이전에는 텍스트로 남았음.
36. 역분포 함수(T·F·χ²·감마·베타·정규·로그정규 INV) 14곳을 `guarded_inverse`로 감쌈: statrs가 극단값(T.INV(1E-300,1) 등)에서 내부 unwrap으로 panic하면 프로그램 전체가 멈추던 문제를 #NUM!으로 바꿈. t분포 역함수는 자유도 1·2를 정확한 식으로 계산하고 실패하면 CDF 이분법(`t_inverse`, `invert_cdf`). 엑셀처럼 자유도 1에서 p=0은 #DIV/0!, T.INV.2T는 1<p<2도 계산(음수), T.INV.2T(p)는 -T.INV(p/2)로 계산해 작은 p에서도 정밀도 유지.
37. 분산·표준편차(VAR·VAR.P·VAR.S·VARA·VARPA·STDEV 계열 12개, DEVSQ, DVAR·DVARP·DSTDEV·DSTDEVP): x와 x²를 더해 빼던 계산을 Welford 방식으로 바꿈. 1000000001~1000000004처럼 큰 값이 서로 가까우면 결과가 0이 되던 문제(IronCalc issue 1790).
38. 구조적 참조의 지정자 두 개: `표[[#Headers],[#Data],[열]]`, `표[[#Data],[#Totals]]` (`TableSpecifier::HeadersData`, `DataTotals`). `표[[#Totals]]`처럼 지정자만 있는 이중 괄호의 바깥 `]`를 읽지 않아 #ERROR!가 되던 문제도 고침(issue 1735).
39. VALUE·VALUETOTEXT: 범위·배열 인수는 칸마다 결과를 펼침(`functions/text/common.rs`의 `broadcast_text`). VALUETOTEXT의 두 번째 인수 format(0 간단, 1 엄격: 문자열을 따옴표로 감싸고 안의 따옴표는 두 번, 그 밖의 값은 #VALUE!)을 받음.
40. ISFORMULA: 여러 칸 범위는 칸마다 TRUE/FALSE를 펼침(이전에는 한 행·한 열이면 첫 칸만, 그 밖에는 #VALUE!). 근거는 IronCalc IS_family_array.xlsx(Excel이 저장한 `ISFORMULA(A2:A16)`의 칸별 값). 정적 분석도 인수 모양을 따름(`scalar_arguments`).
41. TEXTJOIN·FIND·SUBSTITUTE를 Excel 저장값에 맞춤(IronCalc TEXTJOIN_check_issue_1852, FIND_SEARCH_issue_1881, SUBSTITUTE_issue_1889): TEXTJOIN은 구분자 범위·배열을 차례로 쓰고(첫 인수 서명 Vector, 파일에서 읽을 때 `@`를 붙이지 않음), ignore_empty를 비우면 TRUE, 빈 인수 자리는 빈 문자열, 빈 칸 무시면 수식의 ""도 건너뜀, 32,767자를 넘으면 #CALC!. FIND의 찾을 문자열이 ""이면 시작 위치를 돌려주고 글자 수+1까지 받음(SEARCH는 글자 수까지), 위치는 바이트가 아니라 글자로 셈. SUBSTITUTE의 instance_num이 논리값이면 #VALUE!.
42. SUMPRODUCT: 인수가 모두 셀·한 칸 범위·상수이고 1×1이면 텍스트 값은 0이 아니라 #VALUE!(POI FormulaEvalTestData_Copy J1328의 Excel 저장값, POI `Sumproduct.java`).
43. 합집합 참조 보완: AREAS·INDEX의 영역 번호, 합집합과 교집합, 다른 시트끼리의 합집합은 #VALUE!, 합집합으로 정의한 이름(`parse_union_name`; 이전에는 첫 참조만 저장·계산), PRODUCT의 합집합·배열, LARGE·SMALL·PERCENTILE·QUARTILE·MODE의 배열 안 오류 전달. 근거는 IronCalc UNION_INTERSECTION.xlsx·AGGREGATE.xlsx의 저장값.
44. 괄호 없는 합집합: 셀에 `=A1,B1`·`=A1:B2,D6:E7`처럼 저장된 합집합을 첫 참조만 읽지 않고 `(A1,B1)`로 읽음(`Parser::parse`의 맨 위 수준). 셀에 단독이면 Excel처럼 #VALUE!. 다시 쓸 때는 `=(A1,B1)`로 저장. xlsx에서 읽은 이름 정의(`multi`=`Names!$A$1:$B$2,Names!$D$6:$E$7`)도 이 경로로 합집합이 됨(이전에는 파일을 열면 첫 참조만). INDEX에 행·열 번호(1 이상 숫자)가 둘 다 있으면 한 칸이라 파일을 읽을 때 `@`를 붙이지 않음(`static_analysis_index`). 근거는 IronCalc UNION_INTERSECTION.xlsx(Names 시트 E23·C25·H22·E12·G12·B13·B15·B18, Examples 시트 J24 FORMULATEXT의 저장값).
45. 정수 거듭제곱 결과가 i128 범위에 있으면 정수 연산을 끝낸 뒤 한 번만 반올림합니다. AVERAGE 등 일반 통계 함수는 배열 안의 논리값을 건너뛰며, 직접 전달한 TRUE/FALSE와 AVERAGEA는 기존 변환 규칙을 따릅니다.
46. FORECAST.ETS·FORECAST.ETS.CONFINT·FORECAST.ETS.SEASONALITY·FORECAST.ETS.STAT 구현(`ets.rs`; 이전에는 #N/IMPL!). 교과서 방식의 가법 지수 평활(AAA, 계절 없으면 AAN)이며 초기값·매개변수 최적화·계절 길이 찾기·오차 분산은 Excel이 공개하지 않아 자체 방식입니다. **Excel과 값이 같지 않습니다.** 인수·오류 조건은 Microsoft 문서를 따름. 같은 이력을 쓰는 수식은 최근 계산 결과를 함께 씀.
47. 확인란 셀 서식: `Style`/`CellXfs`에 `checkbox` 필드, 스타일 경로 `checkbox`, xlsx의 `xl/featurePropertyBag/featurePropertyBag.xml`과 `xf`의 `xfComplement` 읽기·쓰기(`ironcalc`의 import/export). `Style`의 bitcode 형식이 바뀌므로 이전 바이너리(`.ic`)는 읽지 못합니다(CellX는 저장에 쓰지 않음).
48. 자동 채우기 목록: `UserModel::set_fill_lists`로 준 목록(요일·월·사용자 지정)의 항목은 하나만 있어도 다음 항목으로 이어 채우고, 두 개 이상이면 간격을 유지하며 목록을 돌아감(`detect_list_progression`). 목록이 비어 있으면(기본값) 원래 동작.
49. `stats` 모듈: 데이터 분석(분석 도구)이 쓰는 t·F·정규 분포 꼬리 확률과 역함수를 공개(워크시트 함수와 같은 statrs 계산).
50. GROUPBY·PIVOTBY 추가(`grouping.rs`: 그룹 순서·합계·머리글 배치, 데이터 시트의 SQL 집계도 같은 코드를 씀. `functions/groupby.rs`: 셀 범위 집계). 함수 이름만 쓰는 인수(eta 축약, `functions/eta.rs`)를 BYROW·BYCOL·MAP·REDUCE·SCAN·MAKEARRAY에서도 받고, xlsx에는 `_xleta.SUM`으로 씀(XlsxWriter 문서와 Excel for Mac 16.114가 저장한 파일의 보고 기준). PERCENTOF는 xlsx에 `_xlfn.PERCENTOF`로 씀(이전에는 접두사가 없었음). 수식 계산 단계(`audit`)는 함수 인수를 값으로 계산하지 않음.
51. 셀 서식 필드 추가: `Alignment`(text_rotation, indent, relative_indent, shrink_to_fit, reading_order, justify_last_line), `Font`(u_kind, vert_align, charset, effects; 크기 `sz`는 f64), `Fill`(pattern, bg_color, gradient), `BorderStyle`(Hair, Dashed, DashDot, DashDotDot; `Display`는 스키마 이름), `DxfFont`·`Dxf`·`Style`·`CellXfs`의 protection, `CellXfs::pivot_button`. 스타일 경로 `alignment.*`, `font.u`(종류 이름도 받음), `font.vert_align`, `fill.pattern`, `fill.pattern_color`, `fill.gradient`, `border.diagonal_up`·`border.diagonal_down`, `protection.*` 추가. 글꼴 이름을 바꾸면 scheme·family·charset을 지움. 행 높이에 '직접 정한 높이인지'를 실행 취소와 함께 유지(`set_rows_height_as`, `Diff::SetRowHeight`의 old_custom·new_custom). bitcode 형식이 바뀜(47번과 같음).
52. 서식 있는 텍스트(셀 안 글자마다 다른 글꼴): `Workbook::rich_strings`(공유 문자열 번호 → `TextRun` 목록)와 `rich_text.rs`. 셀은 공유 문자열 번호만 가지므로 셀을 통째로 옮기는 동작(정렬, 행·열 삽입, 시트 복제, 실행 취소)은 그대로 유지하고, 텍스트로 다시 쓰는 동작(채우기, 붙여넣기, 행·열 이동)은 쓴 뒤 번호를 되돌림(`keep_rich_text`, `Diff::SetStringIndex`). 같은 글자의 일반 텍스트와는 번호를 공유하지 않아 새로 입력한 값에는 서식이 붙지 않음. `UserModel::set_rich_text`, `Model::rich_text`, `ClipboardCell::rich`.
53. 파일에 쓰는 함수 이름(`functions/mod.rs`의 `to_xlsx_string`, `stringify.rs`의 `excel_function_name`): 옛 함수 CEILING·ISO.CEILING·ECMA.CEILING·GAMMALN에 붙이던 `_xlfn.`을 빼고, 새 함수 DAYS·FORECAST.LINEAR·GAMMA.DIST·GAUSS·IMSECH와 엔진이 계산하지 못하는 WEBSERVICE·IMAGE 등에는 붙임(접두사가 틀리면 Excel에서 #NAME?).
54. 서식 읽기·바꾸기 속도: `style_parts.rs`(셀의 표시 형식·글꼴·테두리만 복사 없이 읽음), `Styles::get_style_index`(글꼴·채우기·테두리를 한 번씩만 비교), `restyle_range`(범위의 서식마다 한 번만 계산), `Diff::SetCellStyle`·`ApplyNamedStyle`가 같은 서식을 `Arc`로 함께 씀(실행 취소 메모리).
55. 조건부 서식 규칙에 `AboveAverage`·`BelowAverage`의 `std_dev`·`equal`, `IconRating`의 `reverse` 필드 추가(`cf_types.rs`, `conditional_formatting.rs`).
