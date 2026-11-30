# 개발 백로그

자동 개발은 위에서부터 체크되지 않은 항목을 하나 골라 PR로 진행합니다. 끝나면 `[x]`와 PR 번호를 적습니다.
비용이 드는 일(인증서 구매 등), 외부 계정·로그인이 필요한 일, 설계 판단이 필요한 일은 건너뛰고 사용자에게 묻습니다.

## 우선순위 높음
- [x] 번역 누락 자동 검사: JSX에 `tr()` 없이 남은 한국어 텍스트를 찾아 실패하는 테스트, 기존 누락 정리 (#55)
- [x] DB 쿼리 취소: 데이터베이스 연결 가져오기·새로 고침 중 취소 버튼 (PostgreSQL cancel, MySQL KILL QUERY, SQL Server attention) (#58)
- [x] TEXT 함수 서식 코드 보완: 통화 `[$£-809]`, 리터럴 안의 `[h]`, 조건 섹션 `[>10]`, `;;;` 텍스트 섹션 (Apache POI NumberFormat*Tests 기준) (#59)
- [x] 분수 서식 `# ?/?`, `#,,`(백만 단위)의 음수 부호, `[h]` 뒤의 `h`·`ss`가 경과 시간을 이어받는 규칙 (POI NumberFormatTests·ElapsedFormatTests 잔여) (#61)
- [x] 함수 오차: POI FormulaEvalTestData 불일치 52개 → 5개 (#56, #57, #62, #63, #64, #65). 남은 5개(SUMIF 범위 조건, SUMPRODUCT 한 칸 텍스트, `T(@범위)` 3개)는 예전 Excel이 저장한 값으로 보여 현재 Excel 동작 확인 전에는 맞추지 않습니다.

## 보통
- [x] 피벗 필터·정렬·상위 N을 xlsx 피벗 정의(pivotTable XML)에 기록하고 다시 읽기 (#66)
- [x] 피벗 날짜 그룹(연·분기·월)을 xlsx 피벗 캐시의 fieldGroup으로 기록하고 다시 읽기 (#67)
- [x] DB 연결 증분 새로 고침: 키 열(예: id, 수정 시각)보다 큰 행만 가져와 덧붙이기 (#68)
- [x] Strict OOXML(`SampleSS.strict.xlsx` 등) 읽기 (#69)
- [x] 큰 구조화 참조 파일 성능: POI `StructuredRefs-lots-with-lookups.xlsx`가 30초를 넘김 → 불러올 때 조건부 서식이 수식을 하나씩 다시 계산하던 문제, 약 6분 → 1초(디버그 빌드) (#70)

## 새로 찾은 항목 (호환성 측정 기준)
- [x] 지수 서식: 소문자 `e+`/`e-`, 공학 표기(`##0.0E+0`), 지수 앞뒤의 리터럴, `%`·쉼표가 섞인 지수 서식 (POI NumberFormatApproxTests 248개 불일치) (#71)
- [ ] 손상·비표준 xlsx 관용 읽기: 매크로 시트(`Module`) 관계 누락, 셀 참조 `B`·`A0`, `name` 속성 누락, 너무 큰 숫자 (POI 열기 실패 중 복구 가능한 것)
- [ ] COUNTIFS·SUMIFS·FLOOR·CELL 불일치 (POI 코퍼스 남은 함수 오차)

## 나중
- [ ] 대시보드를 시트 탭으로 열기, PDF·이미지로 내보내기
- [ ] 3D 참조 의존성: 항상 재계산 대신 시트 범위를 의존성에 기록
