import { describe, expect, it } from "vitest";
import { defaultSavePath, saveTarget } from "./savePolicy";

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
});
