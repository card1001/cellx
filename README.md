# CellX

**Excel 파일·화면·수식을 그대로 쓰면서, 일반 시트로는 다룰 수 없는 1천만~1억 행 데이터까지 다루는 데스크톱 스프레드시트입니다.**

xlsx를 열고 저장하는 Excel 호환 시트 위에 DuckDB 기반 **데이터 시트**를 붙였습니다. 평소 쓰던 `SUMIFS`, `COUNTIFS`, `XLOOKUP`이 데이터 시트의 1,000만 행에도 그대로 동작하고, 결과는 Excel에서 열 수 있는 xlsx로 저장됩니다.

![일반 시트: 데이터 시트를 참조하는 SUMIFS](docs/screenshot-sheet.png)

## 차별점

- **Excel 호환**: xlsx를 그대로 열고 저장합니다. 수식, 서식, 조건부 서식, 차트, 피벗, 표, 필터, 인쇄 설정까지 Excel 방식으로 다룹니다. 공개 테스트 파일 10만 개 남짓의 수식 셀에서 Excel 저장값과 99.5% 이상 일치합니다.
- **대용량 데이터 시트**: CSV·Parquet·xlsx·DB에서 가져온 데이터를 1억 행 규모까지 정렬·필터·집계합니다. 1,000만 행 `SUMIFS` 25 ms, 1억 행에서도 집계 0.35초 안입니다([측정 결과](docs/benchmarks.md)).
- **데이터베이스 연결**: PostgreSQL·MySQL/MariaDB·SQL Server 쿼리 결과를 데이터 시트로 가져오고, 자동·증분 새로 고침합니다.
- **데이터 정리**: 공백 제거, 바꾸기, 열 나누기·합치기, 빈 값 채우기, 중복 제거, 조인, 그룹 집계를 단계로 쌓아 새 데이터 시트를 만들고, 품질 검사 규칙으로 위반 행을 찾습니다.
- **집계 결과를 Excel로**: 데이터 시트를 읽는 수식의 결과는 값으로 xlsx에 저장되어 Excel에서 같은 값이 보입니다. 대시보드로 지표·차트·피벗을 한 화면에 모읍니다.
- **PC 안에서**: 데이터는 PC 밖으로 나가지 않습니다. 네트워크는 사용자가 설정한 DB·REST 연결에만 씁니다.

## 설치

공개된 설치 파일은 [GitHub Releases](https://github.com/card1001/cellx/releases)에서 받습니다(Windows `CellX_x.y.z_x64-setup.exe`, macOS `CellX_x.y.z_universal.dmg`). 아직 코드 서명이 없어 처음 실행할 때 Windows SmartScreen·macOS Gatekeeper 경고가 뜹니다. 소스에서 빌드하려면 [docs/building.md](docs/building.md)를 보세요.

## 현재 단계

**1단계(엔진 검증) + 프로토타입**입니다. 0.1.1 사전 릴리스의 [기능과 한계](docs/releases/v0.1.1.md), [프로젝트 도구](docs/project-tools.md)를 확인하세요.

- Excel 호환성(2026-12-03, CI): IronCalc 테스트 xlsx 수식 77,959개 중 99.55%, Apache POI 테스트 xlsx 수식 27,349개 중 99.80% 일치.
- 게이트 A(실무형 xlsx 수식 일치율 90% 이상): **통과**. Enron 스프레드시트 코퍼스의 실제 업무 파일 395개(수식 310,360개)에서 94.56% 일치. 남은 불일치는 3차원 참조·일부 이름 정의 등이고, 측정 방법과 분류는 [측정 결과](docs/benchmarks.md#게이트-a-실무형-xlsx-enron-스프레드시트-코퍼스-2026-12-03)에 있습니다.
- VBA(매크로)는 지원하지 않습니다. 그 밖의 한계는 [기능 문서의 「알려진 한계」](docs/features.md#알려진-한계)에 있습니다.

## 문서

- [기능](docs/features.md): 데이터 시트, DB 연결, 데이터 정리, 대시보드, Excel 호환 기능, 단축키, 보안 원칙, 알려진 한계
- [측정 결과](docs/benchmarks.md): 호환성·성능 측정과 측정 도구(`cellx`)
- [실사용 점검표](docs/field-test.md): 실제 PC와 업무 파일로 확인할 목록, 문제 적는 법
- [빌드와 릴리스](docs/building.md): Windows·macOS 빌드, CI, 릴리스, 코드 구조
- [원격 데이터 연결](docs/remote-connectors.md), [코드 서명](docs/code-signing.md), [개발 백로그](docs/backlog.md)

## 이름과 라이선스

"Excel"은 Microsoft의 상표입니다. CellX는 Microsoft와 관련이 없으며, Excel 파일 형식(xlsx)과 호환됩니다.

라이선스: MIT OR Apache-2.0
