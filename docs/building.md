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

## 릴리스

```bash
node scripts/bump-version.mjs 0.2.0      # Cargo.toml·Cargo.lock·tauri.conf.json·package.json 버전을 한 번에
git commit -am "v0.2.0" && git tag v0.2.0
git push && git push origin v0.2.0
```

릴리스 노트는 `docs/releases/<태그>.md`(예: `docs/releases/v0.1.0.md`)에 미리 써 둡니다. 없으면 `docs/releases/default.md`의 설치 안내만 들어갑니다. 태그를 푸시하면 `.github/workflows/release.yml`이 태그와 앱 버전이 같은지 확인하고, 엔진 테스트 후 설치 파일을 빌드해 **GitHub Release 초안**에 올립니다. 초안을 확인하고 「Publish」를 누르면 공개됩니다(0.x 버전은 사전 릴리스로 표시).

| 파일 | 용도 |
| --- | --- |
| `CellX_x.y.z_x64-setup.exe` | Windows 권장. 관리자 권한 없이 사용자 계정에 설치, 한국어 설치 화면 |
| `CellX_x.y.z_x64_ko-KR.msi` | Windows 관리자·그룹 정책 배포용 |
| `CellX_x.y.z_universal.dmg` | macOS (Apple Silicon·Intel 공용) |
| `SHA256SUMS.txt` | 설치 파일 체크섬 |

WebView2가 없는 PC(오래된 Windows 10)에서는 설치 중에 자동으로 받아 설치합니다(인터넷 필요). 앱 버전은 파일 탭 → 정보에 표시됩니다.

**코드 서명**: 저장소 비밀값에 인증서를 넣으면 릴리스 워크플로가 자동으로 서명합니다(Windows: PFX 또는 Azure Key Vault, macOS: Developer ID + 공증). 비밀값이 없으면 서명 없이 빌드합니다. 인증서 종류, 비용, 설정 방법은 [code-signing.md](code-signing.md)에 정리했습니다. 서명된 파일도 SmartScreen 평판이 쌓일 때까지는 경고가 뜰 수 있습니다.

## 구조

```
crates/cellx-core     엔진: IronCalc(계산) + DuckDB(데이터) + 수식→SQL 변환기
crates/cellx-cli      `cellx` 명령: 호환성·성능 측정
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
