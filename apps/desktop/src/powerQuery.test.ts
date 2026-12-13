import { describe, expect, it } from "vitest";
import type { PqAppliedView, PqQueryView } from "./api";
import { appliedStatus, defaultSelection, neededFiles, queryStatus, withDependencies, databaseLogins, neededDatabases } from "./powerQuery";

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

describe("database queries", () => {
  const draft = { engine: "sqlserver" as const, server: "srv", database: "db", query: "SELECT 1" };
  const db = (name: string) => q(name, { source: { kind: "database", detail: "Sql.Database(srv, db)", file: null, database: draft } });
  const login = (user: string, password = "") => ({ id: user, server: "srv", database: "db", user, password, tls_off: false });

  it("can be imported once it has a draft", () => {
    expect(queryStatus(db("A"))).toEqual({ kind: "all" });
    expect(neededDatabases([db("A"), db("B")], new Set(["B"])).map((x) => x.name)).toEqual(["B"]);
  });

  it("shares the account of an earlier query on the same server", () => {
    const out = databaseLogins([db("A"), db("B"), db("C")], { A: login("kim", "pw"), B: login(""), C: { ...login(""), server: "other" } });
    expect(Object.keys(out)).toEqual(["A", "B"]);
    expect(out.B).toMatchObject({ user: "kim", password: "pw" });
  });
});
