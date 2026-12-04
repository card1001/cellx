# 개발 백로그

자동 개발은 위에서부터 체크되지 않은 항목을 하나 골라 PR로 진행합니다. 끝나면 `[x]`와 PR 번호를 적습니다.
비용이 드는 일(인증서 구매 등), 외부 계정·로그인이 필요한 일, 설계 판단이 필요한 일은 건너뛰고 사용자에게 묻습니다.

## 제품 방향 (2026-12-03 사용자 결정)
- 중심: **Excel 호환 + 대용량 데이터**. Excel 파일·화면·수식은 그대로 쓰면서, 일반 시트로는 다룰 수 없는 1천만~1억 행 데이터(데이터 시트, DB 연결, 데이터 정리)를 다루는 도구. Excel의 모든 기능을 대체하는 것보다 이 조합을 우선합니다.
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
- [ ] C. 첫 릴리스: `scripts/bump-version.mjs 0.1.0`, 태그로 GitHub Release 초안(서명 없음, 사전 릴리스)까지 만들고 '공개'는 사용자에게 맡김. 릴리스 노트(주요 기능, 알려진 한계, 서명 없는 설치 파일 경고 안내)와 사용자용 실사용 점검표(`docs/field-test.md`: 실제 업무 xlsx 열기·저장, 대용량 CSV·DB 가져오기, 성능 체감, 발견한 문제 적는 법) 작성. 실제 PC 점검은 사용자 몫 — 피드백이 오면 백로그로. 릴리스 노트(`docs/releases/v0.1.0.md`)와 노트를 초안에 넣는 워크플로는 완료(2026-12-03 사용자 요청), 태그 푸시는 자동 개발 세션에서 막혀 있어(403) 사용자가 함

- [x] 데이터 시트를 xlsx 파일로 내보내기(대용량 흐름의 마지막 단계 '집계 → Excel로 내보내기'): 지금은 CSV·Parquet만 있음. 현재 필터·정렬을 반영하고, 1,048,576행을 넘으면 시트를 나눠 쓰며, 행을 스트림으로 써서 메모리를 일정하게 유지. 1,000만 행 내보내기 시간을 `docs/benchmarks.md`에 기록 (#131)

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
- [ ] BESSELJ(10,1)·BESSELJ(10,7)(±10, 4개): Excel J1(10)=0.04347224965(실제 0.04347274617, Numerical Recipes 근사 0.04347274634). J0와 x=32는 맞음. 계수 오타 하나로는 설명되지 않아 Excel 근사식 근거가 더 필요
- [x] SWITCH의 비교 값이 범위·배열이면(`SWITCH(A1:A3,1,"a","b")`) 값마다 결과를 펼침(이전에는 결과 하나), 오류 값은 그 자리에 그대로, 결과가 범위면 같은 자리의 값 (vendor `switch.rs`의 TODO) (#105). Excel 365에서 직접 확인하지 못함(IF·CHOOSE와 같은 스칼라 인수 펼치기 규칙)
- [x] `vendor/ironcalc`(xlsx 읽기·쓰기) 단위 테스트를 CI에서 돌리기: `src/export/mod.rs`의 `mod test;` 파일이 빠져 `cargo test -p ironcalc`가 컴파일되지 않음(#104의 rich value 테스트는 로컬에서 빈 파일을 만들어 확인) → GitHub v0.9.1의 `src/export/test/` 3개 파일(59개 테스트)을 가져와 CI에서 실행 (#108)
- [ ] ISFORMULA에 여러 칸 범위를 주면(`ISFORMULA(A1:A2)`) 지금은 #VALUE!·FALSE 하나 — Excel 365가 칸마다 펼치는지 근거 확인 후 맞추기 (vendor `information/mod.rs`의 FIXME)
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

## 사용자 확인 필요
- VBA 사용자 함수(`xffvol`, `gencost`, `INDGENCOST` 등, Enron 표본 약 1,400셀과 그것을 읽는 셀): 지금은 Excel처럼 #NAME?. 열 때 저장된 값을 그대로 두고 그 칸만 다시 계산하지 않는 선택지(LibreOffice와 비슷)가 있으나, 입력을 바꿔도 값이 안 바뀌어 틀린 값을 믿게 될 수 있어 판단이 필요합니다.

## 나중
- [ ] XIRR 수렴 정밀도: Excel 값과 1e-8 정도 차이 (IronCalc XIRR·XNPV 15개), IRR이 0 근처에서 다른 근 (IRR 2개). 조사 결과: CellX 값이 정확한 근(40자리 계산)에 더 가깝고 Excel 값은 근에서 최대 1e-8 떨어져 있음. 뉴턴(해석·수치 미분)·할선법 여러 종료 조건으로 Excel 값을 재현하지 못함 — Excel 알고리즘 근거를 찾기 전에는 보류
- [ ] 대시보드를 시트 탭으로 열기, PDF·이미지로 내보내기
