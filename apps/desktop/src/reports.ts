// Helpers of the automatic-report dialog (docs/design/auto-report.md).
import type { ReportOutput, ReportSchedule, ReportSpec, ReportWebhook, ReportWeekday, RunRecord, SavedPipeline, ScheduleStatus } from "./api";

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

// 예약 (docs/design/auto-report.md 5.1)
export const WEEKDAYS: ReportWeekday[] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

/** A new schedule: every day at 07:00. */
export function defaultSchedule(): ReportSchedule {
  return { repeat: { kind: "daily" }, times: ["07:00"], catch_up: false };
}

/** Daily, or weekly on weekdays (Monday to Friday) as a first guess. */
export function withRepeat(s: ReportSchedule, kind: "daily" | "weekly"): ReportSchedule {
  if (kind === s.repeat.kind) return s;
  return { ...s, repeat: kind === "daily" ? { kind } : { kind, days: ["mon", "tue", "wed", "thu", "fri"] } };
}

/** Adds or removes a weekday, keeping Monday-to-Sunday order. */
export function toggleWeekday(s: ReportSchedule, day: ReportWeekday): ReportSchedule {
  if (s.repeat.kind !== "weekly") return s;
  const has = s.repeat.days.includes(day);
  const days = WEEKDAYS.filter((d) => (d === day ? !has : s.repeat.kind === "weekly" && s.repeat.days.includes(d)));
  return { ...s, repeat: { kind: "weekly", days } };
}

/** Times sorted, each once (an empty entry stays at the end while it is typed). */
export function normalizeTimes(times: string[]): string[] {
  const valid = [...new Set(times.filter((t) => /^\d{2}:\d{2}$/.test(t)))].sort();
  return times.some((t) => t === "") ? [...valid, ""] : valid;
}

/** Adds a time an hour after the last one (or 07:00), at most 24. */
export function addTime(s: ReportSchedule): ReportSchedule {
  if (s.times.length >= 24) return s;
  const last = [...s.times].filter((t) => /^\d{2}:\d{2}$/.test(t)).sort().pop();
  let hour = last ? (Number(last.slice(0, 2)) + 1) % 24 : 7;
  const minute = last ? last.slice(3) : "00";
  let t = `${String(hour).padStart(2, "0")}:${minute}`;
  for (let n = 0; s.times.includes(t) && n < 24; n++) {
    hour = (hour + 1) % 24;
    t = `${String(hour).padStart(2, "0")}:${minute}`;
  }
  return { ...s, times: normalizeTimes([...s.times, t]) };
}

/** How the dialog shows a report's schedule on this computer. */
export type ScheduleState = "none" | "off" | "on" | "credentials" | "changed" | "removed";

export function scheduleState(spec: ReportSpec, status: ScheduleStatus | undefined): ScheduleState {
  if (!status?.enabled) return spec.schedule ? "off" : "none";
  if (status.paused) return status.paused.kind;
  return "on";
}
