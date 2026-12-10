// Helpers for 데이터 → Power Query 가져오기 (docs/design/power-query.md 5단계).
import type { PqAppliedView, PqQueryView, PqSourceView, PqStepView, PqStoppedView } from "./api";

/**
 * How far a query converts: every step, the first `steps` M steps, its source
 * cannot be read (a database or an unknown source), or it needs the source's
 * columns, which applying reads.
 */
export type PqStatus =
  | { kind: "all" }
  | { kind: "partial"; steps: number }
  | { kind: "source" }
  | { kind: "check" };

export function queryStatus(q: { source: PqSourceView; steps: PqStepView[]; stopped: PqStoppedView | null }): PqStatus {
  if (q.source.kind === "database" || q.source.kind === "unsupported") return { kind: "source" };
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
