import { describe, expect, it } from "vitest";
import { csvTarget, defaultSavePath, needsProject, projectFeatureLabel, saveTarget } from "./savePolicy";

describe("save and save on close", () => {
  const book = { path: "C:\\a.b\\sales.XLSX", tables: [], needs_project: false };
  it("keeps direct save for plain workbooks", () => {
    expect(saveTarget(book)).toBe(book.path);
    expect(defaultSavePath(null)).toBe("통합 문서1.xlsx");
  });
  it("asks for a project after an import even when the UI flag is stale", () => {
    const imported = { ...book, tables: [{ name: "orders", rows: 2, columns: [] }] };
    expect(saveTarget(imported)).toBeNull();
    expect(defaultSavePath(imported)).toBe("C:\\a.b\\sales.cellx");
  });
  it("protects project settings even without tables", () => {
    const project = { ...book, needs_project: true };
    expect(saveTarget(project)).toBeNull();
    expect(saveTarget({ ...project, path: "saved.CELLX" })).toBe("saved.CELLX");
    expect(defaultSavePath({ ...project, path: null })).toBe("통합 문서1.cellx");
  });
  it("treats listed project-only features and an open project as a project", () => {
    expect(saveTarget({ ...book, project_only: ["Reports"] })).toBeNull();
    expect(defaultSavePath({ ...book, project_only: ["Reports"] })).toBe("C:\\a.b\\sales.cellx");
    // Saving an open project as xlsx must stay an export, keeping the project path.
    expect(needsProject({ ...book, path: "a.cellx" })).toBe(true);
    expect(needsProject(book)).toBe(false);
  });
  it("labels every feature the backend can report", () => {
    for (const id of ["Data", "Formulas", "Dashboard", "Data Model", "Connections", "Pipelines", "Reports", "Project settings"]) {
      expect(projectFeatureLabel(id)).not.toBe(id);
    }
  });
});

describe("CSV export target", () => {
  it("never exports sheet one in place of a dashboard or data view", () => {
    const tab = { kind: "data", name: "orders" } as const;
    expect(csvTarget(tab, null, "orders")).toBe(tab);
    expect(csvTarget(tab, null, "customers")).toBeNull();
    expect(csvTarget(tab, 0, "orders")).toBeNull();
    const sheet = { kind: "sheet", index: 3 } as const;
    expect(csvTarget(sheet, null, null)).toBe(sheet);
    expect(csvTarget(sheet, 1, null)).toBeNull();
  });
});
