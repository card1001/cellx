import { describe, expect, it } from "vitest";
import type { RunRecord } from "./api";
import { defaultWebhook, emptyReport, needsAttention, newOutput, newReportId, togglePickedSheet, togglePipeline, withFormat, withWebhook } from "./reports";

const record = (status: RunRecord["status"], dry = false): RunRecord => ({
  run_id: "1", report_id: "a", report_name: "A", trigger: "manual", dry_run: dry, started_at: "2026-12-06 09:00", status, exit_code: 0,
  steps: [], outputs: [], project_saved: false, problems: [],
});

describe("report helpers", () => {
  it("makes unique ASCII ids", () => {
    expect(newReportId("월간 보고서", [])).toBe("report");
    expect(newReportId("Sales Report!", [])).toBe("sales-report");
    expect(newReportId("Sales", ["sales", "sales-2"])).toBe("sales-3");
  });

  it("adds and removes pipelines", () => {
    const p = { id: "p1", name: "정리 1", pipeline: { source_table: "t", steps: [] } };
    const on = togglePipeline(emptyReport("a", "A"), p, true);
    expect(on.pipelines).toEqual([{ pipeline_id: "p1", output_table: "정리_1", incremental: false }]);
    expect(togglePipeline(on, p, false).pipelines).toEqual([]);
  });

  it("keeps the file ending in step with the format", () => {
    const o = newOutput("data_sheet", "sales");
    if (o.kind !== "data_sheet") throw new Error("kind");
    expect(withFormat(o, "parquet")).toMatchObject({ format: "parquet", path: "sales-{date}.parquet" });
  });

  it("flags failed real runs only", () => {
    expect(needsAttention(record("failed"))).toBe(true);
    expect(needsAttention(record("failed", true))).toBe(false);
    expect(needsAttention(record("succeeded"))).toBe(false);
    expect(needsAttention(undefined)).toBe(false);
  });

  it("sets and clears the webhook without touching other settings", () => {
    const base = emptyReport("daily", "매일");
    const w = defaultWebhook("daily");
    expect(w).toEqual({ kind: "slack", credential_ref: "webhook-daily", when: "failure" });
    const on = withWebhook(base, { ...w, kind: "teams" });
    expect(on.notify?.webhook).toMatchObject({ kind: "teams", when: "failure" });
    expect(on.outputs).toBe(base.outputs);
    expect(withWebhook(on, null).notify?.webhook).toBeNull();
  });
});

describe("togglePickedSheet", () => {
  it("keeps the workbook's order and unknown names", () => {
    expect(togglePickedSheet(["C", "옛 시트"], "A", ["A", "B", "C"])).toEqual(["A", "C", "옛 시트"]);
    expect(togglePickedSheet(["A", "C"], "A", ["A", "B", "C"])).toEqual(["C"]);
  });
});
