# Remote data connectors

## REST API (initial connector)

CellX can import a JSON collection returned by an HTTP GET endpoint into a data sheet.

- URL: HTTP or HTTPS only. Credentials embedded in the URL are rejected.
- Authentication: optional Bearer token. The token is stored in the operating-system credential store through the native keyring integration; only a credential key is written to the `.cellx` project.
- Response: a JSON array, or an array selected by a dot-separated path such as `data.items`, `results`, or `items`.
- Rows: each array item must be an object. Columns are unioned across objects; nested arrays and objects are preserved as JSON text.
- Refresh: the same endpoint is requested again. A changed column schema requires explicit confirmation.
- Limits: 30-second request timeout, 5 redirect hops, 50 MiB response body, and 250,000 rows per response. This first iteration does not yet implement cursor/offset pagination, arbitrary request headers, OAuth refresh-token flows, or POST/GraphQL requests.

The endpoint and JSON path are stored in the project metadata. The token itself is not stored in the project. Sharing a project does not transfer the credential; each machine must configure its own credential.

## Planned database connectors

PostgreSQL, MySQL, and SQL Server drivers are not included in this initial REST connector change. They require separate connection-pool, query streaming, TLS/certificate, cancellation, type-mapping, and OS credential-store work. Do not treat a REST API connector as database connectivity.
