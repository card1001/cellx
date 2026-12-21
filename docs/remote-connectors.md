# 원격 데이터 연결

## REST API

HTTP GET 엔드포인트가 돌려주는 JSON 컬렉션을 데이터 시트로 가져옵니다.

- 주소: HTTP와 HTTPS만 씁니다. 주소에 자격 증명을 넣으면 거부합니다.
- 인증: Bearer 토큰(선택). 토큰은 OS 자격 증명 저장소(keyring 연동)에 보관하고, `.cellx` 프로젝트에는 자격 증명 키만 씁니다.
- 응답: JSON 배열, 또는 `data.items`, `results`, `items`처럼 점으로 이은 경로로 고른 배열.
- 행: 배열의 항목은 모두 객체여야 합니다. 열은 모든 객체의 열을 합친 것이고, 안에 든 배열과 객체는 JSON 텍스트로 남깁니다.
- 페이지: RFC 8288 `Link: <...>; rel="next"` 헤더와 흔히 쓰는 JSON 다음 주소 필드(`next`, `next_url`, `links.next`, `pagination.next`, `meta.next`)를 따라갑니다. 상대 주소는 현재 페이지를 기준으로 풉니다. 불투명한 커서 값은 추측하거나 쿼리 매개변수로 바꾸지 않습니다.
- 보안: 저장한 Bearer 토큰은 출처(origin)가 다른 다음 페이지 주소로 보내지 않습니다. 그런 응답은 자격 증명을 몰래 넘기는 대신 거부합니다.
- 새로 고침: 같은 엔드포인트와 페이지 연쇄를 다시 요청합니다. 열 구성이 바뀌면 명시적으로 확인을 받습니다.
- 한도: 페이지당 제한 시간 30초, 리디렉션 5번, 응답 본문 합계 50 MiB, 행 합계 250,000개, 100페이지. 오프셋·커서 매개변수 만들기, 임의 요청 헤더, OAuth 갱신 토큰 흐름, POST·GraphQL 요청은 지원하지 않습니다.

엔드포인트와 JSON 경로는 프로젝트 메타데이터에 저장합니다. 토큰 자체는 프로젝트에 저장하지 않습니다. 프로젝트를 공유해도 자격 증명은 넘어가지 않으므로 PC마다 자격 증명을 따로 설정해야 합니다.

## PostgreSQL

- 주소: `postgres://user@host:5432/database?sslmode=require`. 주소에 넣은 비밀번호는 거부합니다. 비밀번호는 따로 입력해 `postgres://user@host:port`에 묶어 OS 자격 증명 저장소에 보관하고, 그 주소로만 보냅니다.
- TLS: `sslmode=require`(기본)는 서버 인증서를 운영체제가 신뢰하는 인증서로 검증하므로, PC에 설치한 회사 CA도 됩니다. `sslmode=disable`도 쓸 수 있지만, 그때는 비밀번호를 `localhost`에만 보냅니다.
- 쿼리: 읽기 전용 문장 하나(`SELECT`, `WITH`, `VALUES`, `TABLE`). `BEGIN READ ONLY` 안에서 문장 제한 시간 30분으로 실행하므로, 쓰기를 하는 함수도 실패합니다.
- 전송: 서버가 결과를 CSV로 쓰면(`COPY (query) TO STDOUT`) 최대 4 GB의 임시 파일로 흘려 받은 뒤, 다른 CSV처럼 가져옵니다.
- 테스트: `CELLX_TEST_POSTGRES`(와 `CELLX_TEST_POSTGRES_PASSWORD`)를 설정하면 `cargo test -p cellx-connect`가 실제 서버에 연결해 테스트합니다. CI는 PostgreSQL 16을 서비스로 띄웁니다.

## MySQL과 MariaDB

- 주소: `mysql://user@host:3306/database?sslmode=require`(`mariadb://`도 됨). 비밀번호, TLS, 비밀번호를 묶는 출처는 PostgreSQL과 같습니다.
- 쿼리: 같은 한 문장 검사에 더해 `SELECT … INTO OUTFILE` / `INTO DUMPFILE`을 거부합니다. 읽기 전용 트랜잭션도 서버에 파일을 쓰는 것은 막지 못하기 때문입니다.
- `START TRANSACTION READ ONLY` 안에서 실행하고, 제한 시간은 `MAX_EXECUTION_TIME`(MySQL) 또는 `max_statement_time`(MariaDB)으로 겁니다. 행을 텍스트 프로토콜로 읽으므로 값은 서버가 보낸 텍스트로 오고, 형식은 CSV 가져오기가 정합니다.
- 테스트: `CELLX_TEST_MYSQL`과 `CELLX_TEST_MYSQL_PASSWORD`. CI는 MySQL 8.4를 서비스로 띄웁니다.

## SQL Server

- 주소: `sqlserver://user@host:1433/database?sslmode=require`(`mssql://`도 됨). SQL Server 인증을 씁니다. 비밀번호, TLS, 출처는 위와 같습니다.
- 명명된 인스턴스: `sqlserver://user@host\\SQLEXPRESS/database`. 서버의 SQL Browser(UDP 1434)에 인스턴스의 TCP 포트를 물으므로, 그 서비스가 실행 중이고 닿을 수 있어야 합니다. 주소에 포트가 있으면 묻지 않고 그 포트를 씁니다. 저장한 비밀번호는 `user@host\\INSTANCE`에 묶입니다.
- SQL Server에는 읽기 전용 트랜잭션이 없습니다. 쿼리(SELECT/WITH 한 문장)는 항상 롤백하는 트랜잭션 안에서 실행하므로 `SELECT … INTO`도 아무것도 남기지 않고, 연결은 읽기 전용 애플리케이션 의도(ApplicationIntent)를 요청합니다. **읽기만 할 수 있는 로그인을 쓰세요.** 그것이 실제 보호 장치입니다.
- 값: 숫자는 그대로, 날짜·시각은 ISO 형식, `bit`는 TRUE/FALSE, 이진 값은 16진수로 가져옵니다.
- 테스트: `CELLX_TEST_SQLSERVER`와 `CELLX_TEST_SQLSERVER_PASSWORD`. CI는 SQL Server 2022를 서비스로 띄웁니다.

## 취소

데이터베이스 가져오기와 새로 고침은 연결 패널에서 취소할 수 있습니다. PostgreSQL에는 취소 요청을, MySQL/MariaDB에는 두 번째 연결에서 `KILL QUERY`를 보내고, SQL Server는 연결을 끊어 요청을 끝내고 롤백합니다. 데이터 시트는 그대로 남습니다.

## 아직 없는 것

SQL Server의 Windows 인증.
