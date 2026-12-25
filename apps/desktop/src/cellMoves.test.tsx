import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { TableView } from "./api";
import { moveChoices, selectionKind, startChoice, tableAround } from "./cellMoves";
import { MoveCellsDialog } from "./components/MoveCellsDialog";
import { setSheetGroup, withSheetGroup } from "./sheetGroup";

const range = (r0: number, c0: number, r1: number, c1: number) => ({ r0, c0, r1, c1 });
const size = { rows: 100, cols: 20 };

describe("셀 삽입·삭제", () => {
  afterEach(() => setSheetGroup([]));

  it("tells whole rows and columns from cells", () => {
    expect(selectionKind([range(2, 1, 3, 20)], size)).toBe("rows");
    expect(selectionKind([range(1, 2, 100, 2), range(1, 5, 100, 5)], size)).toBe("columns");
    expect(selectionKind([range(1, 2, 100, 2), range(1, 5, 9, 5)], size)).toBe("cells");
  });

  it("starts with the way Excel would guess", () => {
    expect(startChoice(range(1, 1, 5, 1))).toBe("horizontal");
    expect(startChoice(range(1, 1, 1, 1))).toBe("vertical");
    expect(startChoice(range(1, 1, 2, 5))).toBe("vertical");
  });

  it("offers whole rows and columns, but not for copied cells", () => {
    expect(moveChoices("delete").map(([how]) => how)).toEqual(["horizontal", "vertical", "rows", "columns"]);
    expect(moveChoices("cut").map(([how]) => how)).toEqual(["horizontal", "vertical"]);
    const html = renderToStaticMarkup(<MoveCellsDialog mode="delete" start="vertical" onOk={() => {}} onClose={() => {}} />);
    expect(html).toContain("셀을 위로 밀기");
    expect(html).not.toContain("셀을 아래로 밀기");
  });

  it("finds the table around a selection", () => {
    const table = { name: "표1", range: range(2, 2, 5, 4) } as TableView;
    expect(tableAround([table], range(3, 3, 5, 4))?.name).toBe("표1");
    expect(tableAround([table], range(3, 3, 6, 4))).toBeNull();
  });

  it("goes to every sheet of a group; copied cells and table rows do not", async () => {
    const own = vi.fn().mockResolvedValue({});
    const send = vi.fn().mockResolvedValue({ stats: {}, count: 0, range: null });
    const api = withSheetGroup({ moveCells: own, insertCopied: own, editTableLines: own }, send);
    setSheetGroup([0, 1]);
    await api.moveCells(0, [range(1, 1, 1, 1)], true, "vertical");
    expect(send).toHaveBeenCalledWith("group_edit", {
      sheets: [0, 1],
      active: 0,
      edit: { op: "move_cells", ranges: [range(1, 1, 1, 1)], insert: true, how: "vertical" },
    });
    send.mockClear();
    await Promise.resolve(api.insertCopied(0, 1, 1, true)).catch(() => {});
    await Promise.resolve(api.editTableLines(0, range(1, 1, 1, 1), true, "delete")).catch(() => {});
    expect(own).not.toHaveBeenCalled();
    expect(send).not.toHaveBeenCalled();
  });
});
