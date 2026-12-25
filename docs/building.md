# 빌드와 릴리스

Rust 빌드는 저장소 루트에서 `cargo build --workspace`처럼 항상 `--workspace`로 하세요. `-p`로 크레이트 하나만 빌드하면 DuckDB의 기능 조합이 달라져 처음부터 다시 컴파일합니다(수 분). 계산 엔진 IronCalc는 Excel 기본값(맑은 고딕 11pt 등)과 편집 기능에 맞춰 일부 고친 사본을 `vendor/ironcalc_base`에 두고 씁니다. 고친 내용은 `vendor/ironcalc_base/VENDORED.md`에 있습니다.

## Windows

1. [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) — "C++를 사용한 데스크톱 개발" 워크로드
2. [Rust](https://rustup.rs) (stable), [Node.js 22](https://nodejs.org), `npm i -g pnpm`
3. WebView2 런타임 (Windows 11에는 기본 설치)

```powershell
cd apps\desktop
pnpm install
pnpm tauri dev      # 개발 실행
pnpm tauri build    # 설치 파일: target\release\bundle\msi, nsis
```

## macOS

Xcode Command Line Tools(`xcode-select --install`), Rust, Node.js 22, pnpm을 설치한 뒤 같은 명령을 씁니다. 결과물은 `target/release/bundle/dmg`에 생깁니다.

> 첫 빌드는 DuckDB C++ 소스를 컴파일하므로 10~30분 걸립니다. 이후에는 빠릅니다.

## CI

GitHub Actions(`.github/workflows/ci.yml`)가 push마다 엔진 테스트, 화면 테스트, 호환성 측정을 돌리고, `main`에서는 Windows(msi, exe)와 macOS(dmg) 설치 파일을 만들어 아티팩트로 올립니다.

### 실제 앱 E2E 테스트

`apps/desktop/e2e`의 시나리오는 디버그로 빌드한 앱을 tauri-driver와 WebKitWebDriver로 띄워 키보드와 마우스로 조작합니다(Linux만). `.github/workflows/e2e.yml`이 main에 앱 변경이 들어올 때, `test/` 브랜치에 푸시할 때, 직접 실행할 때 돌립니다. PR의 필수 검사가 아닙니다. 스크린샷과 로그는 산출물 `e2e-linux`에 14일 동안 남고, 화면 배치·번역에서 어긋난 곳은 로그의 `FINDING` 줄에 나옵니다(테스트를 실패시키지는 않음).

```bash
cargo install tauri-driver --locked        # webkit2gtk-driver, xvfb, openbox, wmctrl도 필요
(cd apps/desktop && pnpm build) && cargo build -p cellx-desktop --features tauri/custom-protocol
bash apps/desktop/e2e/run.sh               # 일부만: run.sh basics cells
```

## 릴리스

```bash
node scripts/bump-version.mjs 0.2.0      # Cargo.toml·Cargo.lock·tauri.conf.json·package.json 버전을 한 번에
git commit -am "v0.2.0"             # 버전 변경을 PR로 올려 main에 병합
# main 푸시 CI가 통과한 정확한 커밋에만 태그를 붙입니다.
git fetch origin main
git tag v0.2.0 "$VERIFIED_MAIN_SHA"   # 통과한 커밋 SHA를 변수에 먼저 설정
git push origin v0.2.0
```

릴리스 노트는 `docs/releases/<태그>.md`(예: `docs/releases/v0.1.0.md`)에 미리 써 둡니다. 없으면 `docs/releases/default.md`의 설치 안내만 들어갑니다. 태그를 푸시하면 `.github/workflows/release.yml`이 태그와 앱 버전, 태그 커밋의 `main` 이력, 해당 커밋의 `main` 푸시 CI 성공을 확인합니다. 통과하면 설치 파일 7개와 `SHA256SUMS.txt`를 릴리스 초안에 올리고, 모두 다시 내려받아 빌드 직후의 체크섬과 비교합니다.

워크플로가 성공한 초안만 확인하고 「Publish」를 누르세요(0.x는 사전 릴리스). CI가 진행 중이라 작업이 실패한 경우 CI 통과 후 릴리스 워크플로를 다시 실행하세요. 업로드 후 검증에 실패한 초안은 `[검증 미완료]` 제목으로 남습니다. 공개하지 말고 원인을 확인한 뒤, 해당 미공개 초안만 제거하고 다시 실행하세요. 같은 태그의 릴리스나 초안이 남아 있으면 재실행은 업로드 전에 멈추고 남은 항목의 이름을 알려 줍니다. 태그나 기존 공개 릴리스는 삭제하지 마세요.

릴리스가 올리는 설치 파일(setup.exe, 언어별 msi 5개, dmg, `SHA256SUMS.txt`)과 사용자 설치 안내는 [README의 설치](../README.md#설치)에 있습니다. 올릴 파일 목록은 `scripts/release.sh`가 검사합니다.

**코드 서명**: 저장소 비밀값에 인증서를 넣으면 릴리스 워크플로가 자동으로 서명합니다(Windows: PFX 또는 Azure Key Vault, macOS: Developer ID + 공증). 비밀값이 없으면 서명 없이 빌드합니다. 인증서 종류, 비용, 설정 방법은 [code-signing.md](code-signing.md)에 정리했습니다. 서명된 파일도 SmartScreen 평판이 쌓일 때까지는 경고가 뜰 수 있습니다.

## 구조

```
crates/cellx-core     엔진: IronCalc(계산) + DuckDB(데이터) + 수식→SQL 변환기
crates/cellx-connect  DB 연결: PostgreSQL·MySQL/MariaDB·SQL Server 쿼리 결과를 CSV로 받아 데이터 시트로 가져옴
crates/cellx-run      창 없이 연결 새로 고침·자동 보고서 실행 (`CellX run`)
crates/cellx-cli      `cellx` 명령: 호환성·성능 측정, 프로젝트 관리(`cellx project`), 예제 데이터
apps/desktop          Tauri 2 데스크톱 앱 (React + Canvas 그리드)
```

| 부품 | 역할 |
| --- | --- |
| 계산 엔진 | [IronCalc](https://github.com/ironcalc/IronCalc) (MIT/Apache-2.0). 셀, 수식, xlsx 입출력 |
| 데이터 엔진 | [DuckDB](https://duckdb.org) (MIT). 데이터 시트 저장·조회·집계 |
| 수식→SQL 변환기 | `crates/cellx-core/src/bridge.rs`. 데이터 시트를 참조하는 함수 호출을 SQL로 실행하고 결과를 수식에 넣음 |
| 화면 | Canvas 가상 그리드. 화면에 보이는 셀만 그림 |

## 예제 프로젝트

```bash
cargo run -p cellx-cli -- gen-data --rows 1000000 -o orders.csv
cargo run -p cellx-cli -- make-demo orders.csv -o demo.cellx
# 앱에서 demo.cellx를 열거나, 실행 인수로 넘깁니다
```
