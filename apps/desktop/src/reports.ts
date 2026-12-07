// Helpers of the automatic-report dialog (docs/design/auto-report.md).
import type { ReportOutput, ReportSpec, ReportWebhook, RunRecord, SavedPipeline } from "./api";

/** An id for a new report: ASCII letters, digits, '-' and '_' only, not in `taken`. */
export function newReportId(name: string, taken: string[]): string {
  const base = name.trim().toLowerCase().replace(/[^a-z0-9_-]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 40) || "report";
  let id = base;
  for (let n = 2; taken.includes(id); n++) id = `${base}-${n}`;
  return id;
}

export function emptyReport(id: string, name: string): ReportSpec {
  return {
    id,
    name,
    refresh: { mode: "all" },
    on_refresh_error: "fail",
    pipelines: [],
    quality: "warn",
    refresh_pivots: true,
    outputs: [],
    save_project: true,
  };
}

/** The result table a pipeline last wrote, or its name as a first guess. */
export function defaultOutputTable(p: SavedPipeline): string {
  return p.incremental_output_table || `${p.name}`.replace(/[^\p{L}\p{N}_]+/gu, "_");
}

export function outputTarget(o: ReportOutput): string {
  switch (o.kind) {
    case "workbook":
      return "workbook";
    case "data_sheet":
      return o.table;
    case "sheet_csv":
      return o.sheet;
  }
}

/** A new output of the given kind with a path template. */
/** Adds or removes one sheet of a workbook output, keeping the workbook's sheet order. */
export function togglePickedSheet(picked: string[], sheet: string, order: string[]): string[] {
  if (picked.includes(sheet)) return picked.filter((s) => s !== sheet);
  const next = [...picked, sheet];
  // Names that no longer exist stay (validation reports them).
  return [...order.filter((s) => next.includes(s)), ...next.filter((s) => !order.includes(s))];
}

export function newOutput(kind: ReportOutput["kind"], target: string): ReportOutput {
  switch (kind) {
    case "workbook":
      return { kind, path: "{project}-{date}.xlsx", overwrite: "replace" };
    case "data_sheet":
      return { kind, table: target, path: `${target}-{date}.csv`, format: "csv", overwrite: "replace" };
    case "sheet_csv":
      return { kind, sheet: target, path: `${target}-{date}.csv`, overwrite: "replace" };
  }
}

/** Changes the file ending to match the data sheet format. */
export function withFormat(o: Extract<ReportOutput, { kind: "data_sheet" }>, format: "csv" | "xlsx" | "parquet"): ReportOutput {
  return { ...o, format, path: o.path.replace(/\.(csv|xlsx|parquet)$/i, "") + "." + format };
}

/** Turns a pipeline on or off in a report (kept in dependency-free written order). */
export function togglePipeline(spec: ReportSpec, p: SavedPipeline, on: boolean): ReportSpec {
  const rest = spec.pipelines.filter((x) => x.pipeline_id !== p.id);
  return { ...spec, pipelines: on ? [...rest, { pipeline_id: p.id, output_table: defaultOutputTable(p), incremental: false }] : rest };
}

/** The one-line summary of a run for the history list. */
export function runSummary(r: RunRecord): string {
  const failed = r.steps.filter((s) => s.status === "failed").length;
  const written = r.outputs.filter((o) => o.written).length;
  return `${r.started_at} · ${r.status}${failed ? ` · ${failed}` : ""} · ${written}/${r.outputs.length}`;
}

/** The last run failed (or only partly finished): the banner shows it. */
export function needsAttention(r: RunRecord | undefined): boolean {
  return !!r && !r.dry_run && (r.status === "failed" || r.status === "partial" || r.status === "missed");
}

/** A new failure-notice setting: Slack, failures only, the address kept
 *  in the OS credential store under a key made from the report id. */
export function defaultWebhook(reportId: string): ReportWebhook {
  return { kind: "slack", credential_ref: `webhook-${reportId}`, when: "failure" };
}

/** `report` with its webhook set (or removed when `webhook` is null);
 *  everything else in `notify` stays as it is. */
export function withWebhook(report: ReportSpec, webhook: ReportWebhook | null): ReportSpec {
  return { ...report, notify: { ...report.notify, webhook } };
}
