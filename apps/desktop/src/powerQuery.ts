// Helpers for 데이터 → Power Query 가져오기 (docs/design/power-query.md 5단계).
import type { PqAppliedView, PqDbLogin, PqQueryView, PqSourceView, PqStepView, PqStoppedView } from "./api";

/**
 * How far a query converts: every step, the first `steps` M steps, its source
 * cannot be read (an unknown source, or a database CellX cannot connect to),
 * or it needs the source's columns, which applying reads.
 */
export type PqStatus =
  | { kind: "all" }
  | { kind: "partial"; steps: number }
  | { kind: "source" }
  | { kind: "check" };

export function queryStatus(q: { source: PqSourceView; steps: PqStepView[]; stopped: PqStoppedView | null }): PqStatus {
  if ((q.source.kind === "database" && !q.source.database) || q.source.kind === "unsupported") return { kind: "source" };
  if (!q.stopped) return { kind: "all" };
  if (q.stopped.needs_columns) return { kind: "check" };
  return { kind: "partial", steps: q.steps.reduce((n, s) => n + s.names.length, 0) };
}

/** Status of an applied query, after the source's columns were known. */
export function appliedStatus(a: PqAppliedView): PqStatus | { kind: "failed" } {
  if (!a.sheet) return { kind: "failed" };
  if (a.complete) return { kind: "all" };
  return { kind: "partial", steps: a.steps.reduce((n, s) => n + s.names.length, 0) };
}

/** The selected queries and every query they use, in list order. */
export function withDependencies(queries: PqQueryView[], selected: ReadonlySet<string>): string[] {
  const byName = new Map(queries.map((q) => [q.name, q]));
  const all = new Set<string>();
  const visit = (name: string) => {
    if (all.has(name)) return;
    const q = byName.get(name);
    if (!q) return;
    all.add(name);
    q.uses.forEach(visit);
  };
  selected.forEach(visit);
  return queries.filter((q) => all.has(q.name)).map((q) => q.name);
}

/** File paths written in the M code of the queries that will be applied. */
export function neededFiles(queries: PqQueryView[], selected: ReadonlySet<string>): string[] {
  const names = new Set(withDependencies(queries, selected));
  const files: string[] = [];
  for (const q of queries) {
    const file = q.source.file;
    if (names.has(q.name) && file && !files.includes(file)) files.push(file);
  }
  return files;
}

/** The queries selected when the dialog opens. */
export function defaultSelection(queries: PqQueryView[]): Set<string> {
  return new Set(queries.filter((q) => q.selected).map((q) => q.name));
}

/** The database queries that will be applied and can become connections. */
export function neededDatabases(queries: PqQueryView[], selected: ReadonlySet<string>): PqQueryView[] {
  const names = new Set(withDependencies(queries, selected));
  return queries.filter((q) => names.has(q.name) && q.source.database);
}

/**
 * The logins to send, by query name: each needed database query with a user.
 * One left without a user takes the account of an earlier query on the same
 * server (engine and server as typed).
 */
export function databaseLogins(needed: PqQueryView[], logins: Record<string, PqDbLogin>): Record<string, PqDbLogin> {
  const out: Record<string, PqDbLogin> = {};
  const accounts = new Map<string, PqDbLogin>();
  for (const q of needed) {
    const login = logins[q.name];
    if (!login || !q.source.database) continue;
    const key = `${q.source.database.engine} ${login.server.trim().toLowerCase()}`;
    const account = login.user.trim() ? login : accounts.get(key);
    if (!account) continue;
    accounts.set(key, account);
    out[q.name] = { ...login, user: account.user, password: account.password, tls_off: account.tls_off };
  }
  return out;
}
