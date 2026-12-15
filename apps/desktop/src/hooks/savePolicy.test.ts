import { expect, it } from "vitest";
import { csvTarget, defaultPath, needsProject } from "./savePolicy";

it("keeps ordinary workbooks and switches to project save when assets appear", () => {
  const book = { path: "C:\\test.XLSX", tables: [] };
  expect(defaultPath(book)).toBe(book.path);
  expect(defaultPath({ ...book, project_only: ["Reports"] })).toBe("C:\\test.cellx");
  expect(needsProject({ ...book, path: "a.cellx" })).toBe(true);
  expect(defaultPath({ ...book, path: null, project_only: ["Dashboard"] })).toMatch(/\.cellx$/);
});
it("never exports sheet zero in place of a dashboard or data view", () => {
  const tab = { kind: "data", name: "orders" } as const;
  expect(csvTarget(tab, null, "orders")).toBe(tab);
  expect(csvTarget(tab, null, "customers")).toBeNull();
  expect(csvTarget(tab, 0, "orders")).toBeNull();
  const sheet = { kind: "sheet", index: 3 } as const;
  expect(csvTarget(sheet, null, null)).toBe(sheet);
  expect(csvTarget(sheet, 1, null)).toBeNull();
});
