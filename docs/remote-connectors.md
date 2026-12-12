# Remote data connectors

## REST API (initial connector)

CellX can import a JSON collection returned by an HTTP GET endpoint into a data sheet.

- URL: HTTP or HTTPS only. Credentials embedded in the URL are rejected.
- Authentication: optional Bearer token. The token is stored in the operating-system credential store through the native keyring integration; only a credential key is written to the `.cellx` project.
- Response: a JSON array, or an array selected by a dot-separated path such as `data.items`, `results`, or `items`.
- Rows: each array item must be an object. Columns are unioned across objects; nested arrays and objects are preserved as JSON text.
- Pagination: follows RFC 8288 `Link: <...>; rel="next"` headers and common JSON next-URL fields (`next`, `next_url`, `links.next`, `pagination.next`, `meta.next`). Relative URLs are resolved against the current page. Opaque cursor values are not guessed or converted into query parameters.
- Security: a saved Bearer token is never sent to a next-page URL on a different origin. Such a response is rejected instead of silently forwarding credentials.
- Refresh: the same endpoint and pagination chain are requested again. A changed column schema requires explicit confirmation.
- Limits: 30-second timeout per page, 5 redirect hops, 50 MiB aggregate response body, 250,000 aggregate rows, and 100 pages. Offset/cursor parameter synthesis, arbitrary request headers, OAuth refresh-token flows, and POST/GraphQL requests are not included.

The endpoint and JSON path are stored in the project metadata. The token itself is not stored in the project. Sharing a project does not transfer the credential; each machine must configure its own credential.

## PostgreSQL

- Address: `postgres://user@host:5432/database?sslmode=require`. A password in the address is refused; it is entered separately and kept in the OS credential store, tied to `postgres://user@host:port`, and sent only there.
- TLS: `sslmode=require` (default) checks the server certificate against the certificates the operating system trusts, so a company CA installed on the machine works. `sslmode=disable` is allowed, but a password is then sent only to `localhost`.
- Query: one read-only statement (`SELECT`, `WITH`, `VALUES`, `TABLE`). It runs inside `BEGIN READ ONLY` with a 30-minute statement timeout, so even a function that writes fails.
- Transfer: the server writes the result as CSV (`COPY (query) TO STDOUT`), streamed to a temporary file of at most 4 GB, then imported like any CSV.
- Tests: `cargo test -p cellx-connect` runs against a real server when `CELLX_TEST_POSTGRES` (and `CELLX_TEST_POSTGRES_PASSWORD`) are set; CI starts PostgreSQL 16 as a service.

## MySQL and MariaDB

- Address: `mysql://user@host:3306/database?sslmode=require` (`mariadb://` also works). Passwords, TLS and the origin they are tied to work as for PostgreSQL.
- Query: the same one-statement check, plus `SELECT … INTO OUTFILE` / `INTO DUMPFILE` is refused, since a read-only transaction does not stop it from writing a file on the server.
- It runs inside `START TRANSACTION READ ONLY`, with `MAX_EXECUTION_TIME` (MySQL) or `max_statement_time` (MariaDB) as the timeout. Rows are read over the text protocol, so values arrive as the server's text and are typed by the CSV import.
- Tests: `CELLX_TEST_MYSQL` and `CELLX_TEST_MYSQL_PASSWORD`; CI starts MySQL 8.4 as a service.

## SQL Server

- Address: `sqlserver://user@host:1433/database?sslmode=require` (`mssql://` also works); SQL Server authentication. Passwords, TLS and their origin work as above.
- Named instances: `sqlserver://user@host\\SQLEXPRESS/database`. SQL Browser (UDP 1434) on the server is asked for the instance's TCP port, so that service must be running and reachable; a port in the address is used instead of asking. A saved password belongs to `user@host\\INSTANCE`.
- SQL Server has no read-only transaction. The query (one SELECT/WITH statement) runs inside a transaction that is always rolled back, so `SELECT … INTO` leaves nothing; the connection asks for read-only application intent. **Use a login that can only read**: that is the real guard.
- Values: numbers as they are, dates and times in ISO form, `bit` as TRUE/FALSE, binary as hex.
- Tests: `CELLX_TEST_SQLSERVER` and `CELLX_TEST_SQLSERVER_PASSWORD`; CI starts SQL Server 2022 as a service.

## Cancelling

A database import or refresh can be cancelled from the connection panel. PostgreSQL gets a cancel request, MySQL/MariaDB a `KILL QUERY` from a second connection, and SQL Server's connection is dropped, which ends the request and rolls back. The data sheet stays as it was.

## Not yet

Windows authentication for SQL Server.
