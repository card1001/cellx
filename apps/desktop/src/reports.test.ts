import { describe, expect, it } from "vitest";
import type { RunRecord, ScheduleStatus } from "./api";
import { addTime, defaultSchedule, defaultWebhook, emptyReport, needsAttention, newOutput, newReportId, normalizeTimes, scheduleState, toggleWeekday, togglePickedSheet, togglePipeline, withFormat, withRepeat, withWebhook } from "./reports";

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

describe("schedules", () => {
  it("edits days and times", () => {
    const daily = defaultSchedule();
    expect(daily).toEqual({ repeat: { kind: "daily" }, times: ["07:00"], catch_up: false });
    const weekly = withRepeat(daily, "weekly");
    expect(weekly.repeat).toEqual({ kind: "weekly", days: ["mon", "tue", "wed", "thu", "fri"] });
    expect(toggleWeekday(weekly, "sun").repeat).toEqual({ kind: "weekly", days: ["mon", "tue", "wed", "thu", "fri", "sun"] });
    expect(toggleWeekday(weekly, "mon").repeat).toEqual({ kind: "weekly", days: ["tue", "wed", "thu", "fri"] });
    expect(toggleWeekday(daily, "mon")).toBe(daily);
    expect(withRepeat(weekly, "daily").repeat).toEqual({ kind: "daily" });
    expect(normalizeTimes(["18:00", "07:00", "18:00", "", "7:0"])).toEqual(["07:00", "18:00", ""]);
    expect(addTime(daily).times).toEqual(["07:00", "08:00"]);
    expect(addTime({ ...daily, times: ["23:30", "00:30"] }).times).toEqual(["00:30", "01:30", "23:30"]);
    const full = { ...daily, times: Array.from({ length: 24 }, (_, h) => `${String(h).padStart(2, "0")}:00`) };
    expect(addTime(full)).toBe(full);
  });

  it("shows whether the schedule runs on this computer", () => {
    const spec = { ...emptyReport("daily", "Daily"), schedule: defaultSchedule() };
    const status = (patch: Partial<ScheduleStatus>): ScheduleStatus => ({ report_id: "daily", enabled: true, paused: null, next_run: null, auth_failures: 0, other_app: false, ...patch });
    expect(scheduleState(emptyReport("x", "X"), undefined)).toBe("none");
    expect(scheduleState(spec, undefined)).toBe("off");
    expect(scheduleState(spec, status({ enabled: false }))).toBe("off");
    expect(scheduleState(spec, status({}))).toBe("on");
    expect(scheduleState(spec, status({ paused: { kind: "credentials", message: "401" } }))).toBe("credentials");
    expect(scheduleState(spec, status({ paused: { kind: "changed" } }))).toBe("changed");
  });
});

describe("workbook output with data sheets", () => {
  it("leaves data sheets out until the option is turned on", () => {
    const o = newOutput("workbook", "");
    expect(o.kind).toBe("workbook");
    expect(o.kind === "workbook" && o.data_sheets).toBeFalsy();
    // Saved as the core reads it: `data_sheets` next to the picked sheets.
    const on = { ...o, data_sheets: true };
    expect(JSON.parse(JSON.stringify(on))).toMatchObject({ kind: "workbook", data_sheets: true });
  });
});
