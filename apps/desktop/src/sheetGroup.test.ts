import { afterEach, describe, expect, it, vi } from "vitest";
import { numberSheets } from "./components/Print";
import { clickTab, onSheetGroup, setSheetGroup, withGroup, withSheetGroup } from "./sheetGroup";

const commands = {
  setCell: vi.fn(async (_sheet: number, _row: number, _col: number, _input: string) => "one"),
  moveSheet: vi.fn(async (_from: number, _to: number) => "one"),
  setSheetHidden: vi.fn(async (_sheet: number, _hidden: boolean) => "one"),
  sortRange: vi.fn(async (_sheet: number) => "one"),
  addSomethingNew: vi.fn(async () => "one"),
  calculatedColumnOffer: vi.fn(async () => "offer"),
  cellDetail: vi.fn(async (_sheet: number) => "read"),
};
const send = vi.fn(async (_command: string, _args: Record<string, unknown>) => ({ stats: "stats", count: 3, range: null }));
const api = withSheetGroup(commands, send);

afterEach(() => {
  setSheetGroup([]);
  onSheetGroup(null);
  vi.clearAllMocks();
});

describe("commands with a sheet group", () => {
  it("run as they are without a group", async () => {
    setSheetGroup([1]);
    expect(await api.setCell(1, 1, 1, "x")).toBe("one");
    expect(await api.sortRange(1)).toBe("one");
    expect(send).not.toHaveBeenCalled();
  });

  it("send an edit to every grouped sheet", async () => {
    const edited = vi.fn();
    onSheetGroup({ refused: vi.fn(), edited });
    setSheetGroup([0, 2]);
    expect(await api.setCell(2, 4, 5, "x")).toBe("stats");
    expect(send).toHaveBeenCalledWith("group_edit", { sheets: [0, 2], active: 2, edit: { op: "set_cell", row: 4, col: 5, input: "x" } });
    expect(edited).toHaveBeenCalledWith([0, 2]);
    expect(commands.setCell).not.toHaveBeenCalled();
  });

  it("turn a tab position into the sheet to go before", async () => {
    setSheetGroup([0, 1]);
    await api.moveSheet(0, 2);
    expect(send).toHaveBeenCalledWith("group_tabs", { sheets: [0, 1], op: { op: "move", before: 3 } });
  });

  it("refuse what would change one sheet only, and keep reads", async () => {
    const refused = vi.fn();
    onSheetGroup({ refused, edited: vi.fn() });
    setSheetGroup([0, 1]);
    await expect(api.sortRange(0)).rejects.toBeTruthy();
    await expect(api.addSomethingNew()).rejects.toBeTruthy();
    expect(refused).toHaveBeenCalledTimes(2);
    expect(commands.sortRange).not.toHaveBeenCalled();
    expect(await api.calculatedColumnOffer()).toBeNull();
    expect(await api.cellDetail(0)).toBe("read");
    expect(await api.setSheetHidden(3, false)).toBe("one");
  });

  it("keeps the group an entry was typed in", async () => {
    await withGroup([0, 1], () => api.setCell(0, 1, 1, "x"));
    expect(send).toHaveBeenCalledTimes(1);
    await api.setCell(0, 1, 1, "x");
    expect(commands.setCell).toHaveBeenCalledTimes(1);
  });
});

describe("clicking sheet tabs", () => {
  const tabs = ["A", "B", "C", "D"];
  const click = (group: string[], active: string, clicked: string, keys: "ctrl" | "shift" | "" = "") =>
    clickTab(group, active, clicked, tabs, { ctrl: keys === "ctrl", shift: keys === "shift" });

  it("selects with Ctrl and Shift", () => {
    expect(click([], "A", "C", "ctrl")).toEqual({ group: ["A", "C"], active: "A" });
    expect(click([], "C", "A", "shift")).toEqual({ group: ["A", "B", "C"], active: "C" });
    expect(click(["A", "C"], "A", "A", "ctrl")).toEqual({ group: [], active: "C" });
    expect(click([], "A", "A", "ctrl")).toEqual({ group: [], active: "A" });
  });

  it("ends the group on a tab outside it", () => {
    expect(click(["A", "C"], "A", "C")).toEqual({ group: ["A", "C"], active: "C" });
    expect(click(["A", "C"], "A", "B")).toEqual({ group: [], active: "B" });
  });
});

describe("printing a sheet group", () => {
  it("numbers the pages through the sheets", () => {
    const job = { r0: 1, c0: 1, r1: 100, c1: 2, colWidth: () => 80, rowHeight: () => 20 } as never;
    const setup = { sheet: 0, landscape: false, fit: "None", gridlines: false, headings: false, title_rows: null, row_breaks: [], col_breaks: [], page_numbers: true } as never;
    const out = numberSheets([{ job, setup }, { job, setup }]);
    const each = out.sheets[0].pag.order.length;
    expect(out.pages).toBe(each * 2);
    expect(out.sheets[1].setup.first_page_number).toBe(each + 1);
  });
});
