# 개발 백로그

자동 개발은 위에서부터 체크되지 않은 항목을 하나 골라 PR로 진행합니다. 끝나면 `[x]`와 PR 번호를 적습니다.
비용이 드는 일(인증서 구매 등), 외부 계정·로그인이 필요한 일, 설계 판단이 필요한 일은 건너뛰고 사용자에게 묻습니다.

## 우선순위 높음
- [x] 번역 누락 자동 검사: JSX에 `tr()` 없이 남은 한국어 텍스트를 찾아 실패하는 테스트, 기존 누락 정리 (#55)
- [x] DB 쿼리 취소: 데이터베이스 연결 가져오기·새로 고침 중 취소 버튼 (PostgreSQL cancel, MySQL KILL QUERY, SQL Server attention) (#58)
- [x] TEXT 함수 서식 코드 보완: 통화 `[$£-809]`, 리터럴 안의 `[h]`, 조건 섹션 `[>10]`, `;;;` 텍스트 섹션 (Apache POI NumberFormat*Tests 기준) (#59)
- [x] 분수 서식 `# ?/?`, `#,,`(백만 단위)의 음수 부호, `[h]` 뒤의 `h`·`ss`가 경과 시간을 이어받는 규칙 (POI NumberFormatTests·ElapsedFormatTests 잔여) (#61)
- [ ] 함수 오차: POI FormulaEvalTestData의 나머지 불일치 18개 — MODE 직접 인수, OFFSET 빈 높이·너비, `&` 비교 우선순위(`"its "&2<3`), LOOKUP 문자열, MAXA/MINA, SUMIF 범위 조건, SUMPRODUCT 텍스트, T(@범위), ADDRESS 통합 문서 이름 (`AND("1",1)` #57, `AVEDEV` 빈 범위 #56, 통계 함수 직접 인수·LEFT/RIGHT·SUMX 계열 #62 완료)

## 보통
- [ ] 피벗 필터·날짜 그룹·정렬 옵션을 xlsx 피벗 정의(pivotTable XML)에 기록
- [ ] DB 연결 증분 새로 고침: 키 열(예: id, 수정 시각)보다 큰 행만 가져와 덧붙이기
- [ ] Strict OOXML(`SampleSS.strict.xlsx` 등) 읽기
- [ ] 큰 구조화 참조 파일 성능: POI `StructuredRefs-lots-with-lookups.xlsx`가 30초를 넘김

## 나중
- [ ] 대시보드를 시트 탭으로 열기, PDF·이미지로 내보내기
- [ ] 3D 참조 의존성: 항상 재계산 대신 시트 범위를 의존성에 기록
