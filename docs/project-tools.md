# 프로젝트 관리 도구

저장소 루트에서 `cargo build --release -p cellx-cli`로 빌드한 뒤 아래 예시의 `cellx`를 해당 실행 파일 경로로 바꿉니다. Windows에서는 `target/release/cellx.exe`입니다.

| 명령 | 결과 |
|---|---|
| `cellx project import-model source.xlsx model.cellx` | x15 관계에 참여한 같은 이름의 워크시트 표를 별도 프로젝트로 복사. 외부 데이터 모델·측정값·원본 일반 시트는 제외 |
| `cellx project preflight sales.cellx` | XLSX로 보존되지 않는 항목과 값으로 변환되는 수식 수를 JSON으로 표시 |
| `cellx project snapshot sales.cellx sales-v1.cellx` | 프로젝트를 새 파일에 복사하고 재열기 검증 |
| `cellx project restore sales-v1.cellx restored.cellx` | 버전을 새 경로로 복원하고 기존 파일은 유지 |
| `cellx project diff sales.cellx jan feb` | 같은 구조의 표 두 개를 순서와 내부 행 ID를 제외하고 비교. 중복을 포함한 삭제·추가 행 수 출력 |
| `cellx project lineage sales.cellx > sales.dot` | 저장된 연결·변환·실행 이력·피벗·대시보드·보고서의 참조 관계를 Graphviz DOT로 출력 |
| `dot -Tsvg sales.dot -o sales.svg` | Graphviz가 설치돼 있으면 관계도 생성 |
| `cellx project profile sales.cellx clean` | 파이프라인 ID clean의 각 단계까지 쿼리를 다시 실행해 누적 시간과 실행 계획 표시 |
| `cellx project template sales.cellx clean clean.json` | 파이프라인 변환 정의만 파일로 저장 |
| `cellx project apply other.cellx clean.json clean2 result.cellx` | 대상 표에 맞는지 계획을 검증하고 새 ID로 등록한 프로젝트를 별도 저장 |

계보는 정적 참조와 과거 성공 기록을 함께 표시합니다. 개별 수식이나 동적 SQL을 모두 추적하지는 않습니다. 프로파일은 단계 수만큼 실행하므로 대용량 작업에서는 시간이 오래 걸립니다. 템플릿에는 SQL과 필터의 실제 문자열이 남을 수 있으므로 공유 전에 확인하세요. 신뢰하는 프로젝트와 템플릿을 사용하세요.
