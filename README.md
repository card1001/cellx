# CellX

[![CI](https://github.com/card1001/cellx/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/card1001/cellx/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/card1001/cellx?include_prereleases&label=release)](https://github.com/card1001/cellx/releases)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](#라이선스)

**Excel 파일·화면·수식을 그대로 쓰면서, 일반 시트로는 다룰 수 없는 1,000만~1억 행 데이터까지 다루는 데스크톱 스프레드시트입니다.** ([English](#english))

xlsx를 열고 저장하는 Excel 호환 시트 위에 DuckDB 기반 **데이터 시트**를 붙였습니다. 평소 쓰던 `SUMIFS`, `COUNTIFS`, `XLOOKUP`이 데이터 시트의 1,000만 행에도 그대로 동작하고, 결과는 Excel에서 열 수 있는 xlsx로 내보낼 수 있습니다.

![일반 시트: 데이터 시트를 참조하는 SUMIFS](docs/screenshot-sheet.png)

> [!WARNING]
> **사전 릴리스(0.x)입니다.** 업무 파일은 원본을 백업하고 복사본으로 사용하세요. VBA(매크로)는 지원하지 않습니다.

## 30초 맛보기

1. [Releases](https://github.com/card1001/cellx/releases)에서 설치 파일을 받아 설치합니다([설치](#설치)).
2. 데이터 탭 → 「데이터 가져오기」로 CSV·Parquet·xlsx 파일을 엽니다. 아래쪽 시트 탭에 `DB` 표시가 붙은 데이터 시트가 생깁니다.
3. 일반 시트에서 데이터 시트의 열을 `표[열]`로 참조합니다. 데이터 시트 이름이 `orders`라면 다음과 같습니다.

```
=SUMIFS(orders[amount], orders[region], "서울")
=ROUND(SUMIFS(orders[amount], orders[region], B1), 0)
```

데이터 시트를 읽는 부분은 DuckDB가 SQL로 계산하고, 계산 엔진은 결과 값만 받습니다. `B1`처럼 수식 안의 셀 참조가 바뀌면 다시 계산하며, 데이터 엔진이 계산한 셀은 오른쪽 위에 남색 표시가 붙습니다. 지원 함수는 [기능 문서](docs/features.md#일반-시트-수식으로-데이터-시트-집계)에 있습니다.

## 주요 기능

| 기능 | 하는 일 |
| --- | --- |
| [데이터 시트](docs/features.md#데이터-시트) | CSV·TSV·Parquet·Excel·ODS 파일을 가져와 1억 행 규모까지 정렬·필터·집계하고, CSV·xlsx·Parquet로 내보냅니다. |
| [데이터 시트 수식](docs/features.md#일반-시트-수식으로-데이터-시트-집계) | `SUMIFS`·`COUNTIFS`·`AVERAGEIFS`·`XLOOKUP`·`SUMPRODUCT` 등이 `표[열]`로 데이터 시트를 계산합니다. |
| [SQL 편집기](docs/features.md#데이터-시트) | 데이터 시트에 DuckDB `SELECT`를 직접 쓰고, 결과를 새 데이터 시트로 저장합니다. |
| [파일·폴더 연결](docs/features.md#파일폴더-연결) | 파일 하나, 또는 폴더에서 패턴에 맞는 파일을 모두 데이터 시트로 가져오고 새로 고칩니다. |
| [DB·REST 연결](docs/features.md#데이터베이스-연결) | PostgreSQL·MySQL/MariaDB·SQL Server 쿼리와 REST API(JSON) 결과를 가져옵니다. DB는 자동·증분 새로 고침도 됩니다. |
| [데이터 정리](docs/features.md#데이터-정리-변환-파이프라인) | 공백 제거, 바꾸기, 열 나누기·합치기, 빈 값 채우기, 중복 제거, 조인, 그룹 집계를 단계로 쌓아 새 데이터 시트를 만들고, 품질 검사 규칙으로 위반 행을 찾습니다. |
| [데이터 모델](docs/features.md#데이터-모델-관계) | 데이터 시트 사이의 관계와 측정값(DAX 일부)으로 여러 표를 엮어 집계합니다(Excel Power Pivot에 해당). |
| [대시보드](docs/features.md#대시보드) | 데이터 시트의 지표 카드와 통합 문서의 차트·피벗 테이블을 한 화면에 모읍니다. |
| [자동 보고서](docs/features.md#자동-보고서-창-없이-실행-run-명령) | `CellX run`으로 창 없이 새로 고침 → 데이터 정리 → 품질 검사 → 재계산 → xlsx·CSV 내보내기를 실행합니다. 작업 스케줄러·cron에서 부릅니다. |
| [통합 문서 비교](docs/design/workbook-compare.md) | 두 xlsx의 값·수식·서식 차이를 비교하고, 끊긴 참조 같은 수식 문제를 찾습니다. |
| [AI 분석](docs/features.md#ai-분석-이-pc에서만) | 이 PC의 AI 서버(Ollama·LM Studio)에 데이터 시트를 질문하고 SQL을 만들게 합니다. |
| [Excel 호환 일반 시트](docs/features.md#excel-호환-일반-시트) | 수식, 서식, 조건부 서식, 차트, 피벗, 표, 필터, 인쇄 설정을 Excel 방식으로 다룹니다. |

## 저장 방식

| 파일 | 담는 내용 |
| --- | --- |
| `.xlsx` | 일반 시트(수식, 서식, 차트, 피벗 등). Excel과 주고받는 통합 문서입니다. |
| `.cellx` 프로젝트 | 일반 시트에 더해 데이터 시트, 연결, 데이터 정리 단계, 데이터 모델, 대시보드, 자동 보고서까지 담습니다. |

- 데이터 시트·연결·대시보드처럼 프로젝트에만 남는 내용이 있으면 저장할 때 `.cellx`를 제안합니다.
- 프로젝트를 `.xlsx`로 저장하면 **내보내기**입니다. 데이터 시트를 읽는 수식은 현재 계산 결과로 고정되어(`=ROUND(184520000,0)`) Excel에서도 같은 값이 보이지만, 데이터가 바뀌어도 Excel에서는 다시 계산되지 않습니다. 고르면 데이터 시트도 값만 시트 탭으로 넣습니다.
- 내보내기 대화 상자에 xlsx에 보존되지 않는 항목이 표시됩니다. 원래 수식과 데이터 시트는 `.cellx`에 그대로 남습니다.

## 설치

설치 파일은 [GitHub Releases](https://github.com/card1001/cellx/releases)에서 받습니다. 버전별 변경 사항과 한계는 각 릴리스 설명과 [릴리스 노트](docs/releases/)에 있습니다.

| 파일 | 용도 |
| --- | --- |
| `CellX_x.y.z_x64-setup.exe` | Windows 권장. 관리자 권한 없이 사용자 계정에 설치하고, 설치 화면의 언어를 고를 수 있습니다. |
| `CellX_x.y.z_x64_<언어>.msi` | Windows 관리자·그룹 정책 배포용(`ko-KR`, `en-US`, `ja-JP`, `zh-CN`, `zh-TW`) |
| `CellX_x.y.z_universal.dmg` | macOS(Apple Silicon·Intel 공용) |
| `SHA256SUMS.txt` | 설치 파일 체크섬 |

- **지원 환경**: Windows x64, macOS(Apple Silicon·Intel). Linux용 설치 파일은 아직 없습니다.
- **WebView2**: Windows 11에는 기본으로 들어 있습니다. 없는 PC(오래된 Windows 10)는 설치 중에 자동으로 받아 설치합니다(인터넷 필요).
- **서명 경고**: 아직 코드 서명이 없어 처음 실행할 때 운영체제 경고가 뜹니다. Windows의 「Windows의 PC 보호」 창에서는 **추가 정보 → 실행**을, macOS에서는 처음 한 번 Control-클릭 → **열기**를 누르세요.
- **파일 확인**: 받은 파일의 SHA-256을 `SHA256SUMS.txt`와 비교합니다(Windows `certutil -hashfile 파일 SHA256`, macOS `shasum -a 256 파일`).
- **메모리**: 1억 행 측정에서 최대 메모리는 약 4 GB였습니다([검증 현황](#검증-현황)).
- **화면 언어**: 한국어, English, 日本語, 简体中文, 繁體中文 중에서 제목 표시줄에서 고릅니다. 앱 버전은 파일 탭 → 정보에 있습니다.

소스에서 빌드하려면 [docs/building.md](docs/building.md)를 보세요.

## 검증 현황

| 항목 | 결과 | 측정 조건 |
| --- | --- | --- |
| Excel 호환성: 라이브러리 테스트 파일 | IronCalc 저장소 xlsx의 수식 77,959개 중 99.55%, Apache POI 테스트 xlsx의 수식 27,349개 중 99.80%가 Excel 저장값과 일치 | CI, 2026-12-03 ([자세히](docs/benchmarks.md#최신-호환성)) |
| Excel 호환성: 실무 파일 | Enron 스프레드시트 코퍼스 395개 파일의 수식 310,360개 중 94.56% 일치 | 2026-12-03 ([자세히](docs/benchmarks.md#게이트-a-실무형-xlsx-enron-스프레드시트-코퍼스)) |
| 1,000만 행 `SUMIFS`(조건 1개) | DuckDB 파일 25 ms, CSV에서 가져온 표 65~117 ms | Linux 2 vCPU VM |
| 1억 행 | `SUM`·`SUMIFS`·`COUNTIFS`·`AVERAGEIFS` 0.16~0.33초, 정렬 첫 화면 0.7초, 최대 메모리 약 4 GB | 같은 환경, 합성 주문 데이터 10개 열 |

- 라이브러리 테스트 파일은 실무 파일보다 결과가 좋게 나올 수 있어 실무 파일로 따로 쟀습니다. 실무 파일 측정에서 찾은 주요 불일치(3차원 참조, 이름으로 끝나는 범위 등)는 이후 고쳤고, 일치율은 아직 다시 재지 않았습니다.
- 측정 방법, 재현 명령과 그 밖의 측정값은 [측정 결과](docs/benchmarks.md)에 있습니다.

## 맞지 않는 경우

다음이 꼭 필요하다면 아직 CellX로 옮기기 어렵습니다.

- **VBA(매크로), 추가 기능 함수, DDE 링크**: 계산하지 않습니다.
- **Excel에서 계속 다시 계산되는 데이터 시트 수식**: xlsx로 내보내면 현재 계산 결과로 고정됩니다([저장 방식](#저장-방식)).
- **데이터 시트 열에 씌우는 함수**: `YEAR(orders[date])`, `LEFT(orders[x],2)`, `IF(...)` 등 40개만 됩니다(`docs/features.md`의 '데이터 시트 열 함수'). 목록에 없는 함수는 #VALUE!와 그 이유를 표시하므로 SQL 편집기나 데이터 정리로 계산합니다.
- **xlsx 차트의 세부 서식 편집**: 화면에서는 기본 모양으로 보이고(파일에는 남음), 차트 내용을 바꾸면 세부 서식이 없어집니다.
- **Linux 설치 파일**: 아직 없습니다.

전체 목록은 [알려진 한계](docs/features.md#알려진-한계)에 있습니다.

## 데이터와 보안

- 데이터는 PC 밖으로 나가지 않습니다. 네트워크를 쓰는 것은 사용자가 직접 설정한 데이터베이스 연결·REST API 커넥터뿐이고, AI 분석은 이 PC의 AI 서버(localhost)에만 연결합니다.
- 연결 비밀번호와 토큰은 OS 자격 증명 저장소에 보관하고, 프로젝트 파일에는 쓰지 않습니다.
- 사용자 SQL(`DQUERY`, SQL 편집기, AI가 만든 SQL)은 단일 `SELECT`만 허용합니다.

자세한 내용은 [보안 원칙](docs/features.md#보안-원칙)에 있습니다.

## 문서

**사용**

- [기능](docs/features.md): 데이터 시트, 연결, 데이터 정리, 데이터 모델, 대시보드, 자동 보고서, AI 분석, Excel 호환 기능, 앱 사용법, 보안 원칙, 알려진 한계
- [원격 데이터 연결](docs/remote-connectors.md): REST API, PostgreSQL, MySQL/MariaDB, SQL Server의 주소 형식·보안·한도
- [릴리스 노트](docs/releases/): 버전별 변경 사항과 한계
- [실사용 점검표](docs/field-test.md): 실제 PC와 업무 파일로 확인할 목록, 문제 적는 법

**개발**

- [빌드와 릴리스](docs/building.md): Windows·macOS 빌드, CI, 릴리스 절차, 코드 구조, 예제 프로젝트
- [측정 결과](docs/benchmarks.md): 호환성·성능 측정과 측정 도구(`cellx`)
- [프로젝트 관리 도구](docs/project-tools.md): `.cellx` 사본·복원·비교·계보·템플릿 명령(소스 빌드 필요)
- [코드 서명](docs/code-signing.md): 인증서 종류, 비용, 릴리스 워크플로 설정
- [앱 화면 구조](docs/architecture/app-shell-boundaries.md)(영문)
- 설계: [데이터 모델](docs/design/data-model.md), [Power Query 가져오기](docs/design/power-query.md), [SQL 편집기](docs/design/sql-editor.md), [자동 보고서](docs/design/auto-report.md), [통합 문서 비교](docs/design/workbook-compare.md)
- [개발 백로그](docs/backlog.md)

## 라이선스

[MIT](LICENSE-MIT) 또는 [Apache-2.0](LICENSE-APACHE) 중 하나를 골라 쓸 수 있습니다.

함께 배포하는 주요 오픈 소스는 다음과 같습니다. 그 밖의 의존성은 [`Cargo.lock`](Cargo.lock)과 [`apps/desktop/pnpm-lock.yaml`](apps/desktop/pnpm-lock.yaml)에 있고 각자의 라이선스를 따릅니다.

- [IronCalc](https://github.com/ironcalc/IronCalc)(MIT OR Apache-2.0): 계산 엔진. CellX에 맞게 고친 사본을 `vendor/`에 둡니다. 고친 부분은 [ironcalc_base](vendor/ironcalc_base/VENDORED.md)와 [ironcalc](vendor/ironcalc/VENDORED.md), 제3자 고지는 [THIRD-PARTY-NOTICES](vendor/ironcalc_base/THIRD-PARTY-NOTICES.md)에 있습니다.
- [DuckDB](https://duckdb.org)(MIT): 데이터 엔진.
- [SCOWL](https://wordlist.aspell.net/) en_US hunspell 사전 2020.12.07(SCOWL 고지 유지 허가, 접사 파일은 BSD 계열): 맞춤법 검사. [고지](apps/desktop/src-tauri/dictionaries/en_US/LICENSE.txt)와 [가져온 곳](apps/desktop/src-tauri/dictionaries/en_US/NOTICE.md). 한국어 사전은 라이선스(GPL·CC BY-SA) 때문에 함께 배포하지 않으며 직접 불러와 씁니다.

"Excel"은 Microsoft의 상표입니다. CellX는 Microsoft와 관련이 없으며, Excel 파일 형식(xlsx)과 호환됩니다.

## English

**CellX** is a desktop spreadsheet for Windows and macOS. It opens and saves Excel workbooks (`.xlsx`) and adds DuckDB-backed **data sheets** for 10 to 100 million rows. Familiar formulas such as `SUMIFS`, `COUNTIFS` and `XLOOKUP` work on data sheets through structured references, for example `=SUMIFS(orders[amount], orders[region], "Seoul")`: the data engine runs them as SQL and the sheet receives only the result.

- **Pre-release (0.x)**: back up your files and work on copies. VBA is not supported.
- **Download**: [GitHub Releases](https://github.com/card1001/cellx/releases). The app is available in Korean, English, Japanese, Simplified Chinese and Traditional Chinese.
- **Projects**: data sheets, connections and dashboards are saved in `.cellx` projects. Exporting to `.xlsx` turns data-sheet formulas into their current values.
- **Privacy**: data stays on your PC. The network is used only for the database and REST connections you set up, and AI analysis connects only to an AI server on your PC.
- **Documentation** is in Korean: [features](docs/features.md), [benchmarks](docs/benchmarks.md), [building](docs/building.md).
- **License**: MIT OR Apache-2.0.
