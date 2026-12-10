import { describe, expect, it } from "vitest";
import type { PqAppliedView, PqQueryView } from "./api";
import { appliedStatus, defaultSelection, neededFiles, queryStatus, withDependencies } from "./powerQuery";

const q = (name: string, patch: Partial<PqQueryView> = {}): PqQueryView => ({
  name,
  code: "",
  load_to_sheet: false,
  target_table: null,
  load_to_data_model: false,
  selected: false,
  sheet: name,
  uses: [],
  source: { kind: "workbook_table", detail: "T", file: null },
  steps: [],
  stopped: null,
  skipped: [],
  ...patch,
});

describe("Power Query import helpers", () => {
  const list = [
    q("Raw", { source: { kind: "csv", detail: "C:\\a.csv", file: "C:\\a.csv" } }),
    q("Lookup", { source: { kind: "excel", detail: "C:\\b.xlsx [S]", file: "C:\\b.xlsx" } }),
    q("Final", { selected: true, uses: ["Raw", "Lookup"], source: { kind: "query", detail: "Raw", file: null } }),
    q("Other", { source: { kind: "csv", detail: "C:\\a.csv", file: "C:\\a.csv" } }),
  ];

  it("selects loaded queries and brings the queries they use", () => {
    const selected = defaultSelection(list);
    expect([...selected]).toEqual(["Final"]);
    expect(withDependencies(list, selected)).toEqual(["Raw", "Lookup", "Final"]);
    expect(neededFiles(list, selected)).toEqual(["C:\\a.csv", "C:\\b.xlsx"]);
    expect(neededFiles(list, new Set(["Other", "Raw"]))).toEqual(["C:\\a.csv"]);
  });

  it("describes how far a query converts", () => {
    const step = { names: ["Kept", "Expanded"], code: "", transforms: 1 };
    expect(queryStatus(q("A"))).toEqual({ kind: "all" });
    expect(queryStatus(q("A", { steps: [step], stopped: { name: "Odd", code: "", reason: "", needs_columns: false } }))).toEqual({ kind: "partial", steps: 2 });
    expect(queryStatus(q("A", { stopped: { name: "R", code: "", reason: "", needs_columns: true } }))).toEqual({ kind: "check" });
    expect(queryStatus(q("A", { source: { kind: "database", detail: "Sql.Database(s, d)", file: null } }))).toEqual({ kind: "source" });
    const applied: PqAppliedView = { name: "A", dependency: false, complete: false, sheet: null, source_sheet: null, rows: null, pipeline_id: null, error: "x", steps: [], stopped: null, skipped: [] };
    expect(appliedStatus(applied)).toEqual({ kind: "failed" });
    expect(appliedStatus({ ...applied, sheet: "A", steps: [step] })).toEqual({ kind: "partial", steps: 2 });
    expect(appliedStatus({ ...applied, sheet: "A", complete: true })).toEqual({ kind: "all" });
  });
});
