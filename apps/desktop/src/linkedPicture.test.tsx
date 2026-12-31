import { afterEach, describe, expect, it, vi } from "vitest";
import { api, type Picture } from "./api";
import { limitRange, loadRange, parseLink, rangeSvg } from "./linkedPicture";

const layout = {
  default_row_height: 20,
  default_col_width: 80,
  rows: [],
  hidden_rows: [2],
  cols: [],
  hidden_cols: [],
  merges: [],
  frozen_rows: 0,
  frozen_cols: 0,
  show_grid_lines: true,
};

/** A linked picture on `Sheet1` that shows the cells it lies on. */
const self: Picture = {
  id: 1,
  sheet: 0,
  name: "그림 1",
  mime: "image/png",
  anchor: { row: 1, col: 2, dx: 0, dy: 0, width: 80, height: 20 },
  ratio: 4,
  link: "Sheet1!$A$1:$B$3",
};

describe("linked pictures", () => {
  afterEach(() => vi.restoreAllMocks());

  it("reads the link and its sheet", () => {
    expect(parseLink("'내 ''자료'!$B$2:$AA$4", ["Sheet1", "내 '자료"])).toEqual({ sheet: 1, range: { r0: 2, c0: 2, r1: 4, c1: 27 } });
    expect(parseLink("Sheet1!$C$3", ["Sheet1"])?.range).toEqual({ r0: 3, c0: 3, r1: 3, c1: 3 });
    expect(parseLink("#REF!", ["Sheet1"])).toBeNull();
    expect(parseLink("Gone!$A$1", ["Sheet1"])).toBeNull();
  });

  it("cuts a range past the limit", () => {
    expect(limitRange({ r0: 1, c0: 1, r1: 10000, c1: 10 })).toEqual({ r0: 1, c0: 1, r1: 500, c1: 10 });
  });

  it("draws the cells and stops at a picture of itself", async () => {
    vi.spyOn(api, "layout").mockResolvedValue(layout as never);
    vi.spyOn(api, "pictures").mockResolvedValue([self]);
    vi.spyOn(api, "shapes").mockResolvedValue([]);
    vi.spyOn(api, "charts").mockResolvedValue([]);
    vi.spyOn(api, "sparklines").mockResolvedValue([]);
    vi.spyOn(api, "viewport").mockResolvedValue({
      cells: [
        { row: 1, col: 1, text: "보임", numeric: false, error: false, bridge: false, style: { fill: "#ff0000", border_top: { style: "thin", color: "#000000" } } },
        { row: 2, col: 1, text: "숨김", numeric: false, error: false, bridge: false },
      ],
    });
    const data = await loadRange(0, { r0: 1, c0: 1, r1: 3, c1: 2 }, ["Sheet1"], ["Calibri", 11]);
    // Row 2 is hidden.
    expect([data.w, data.h]).toEqual([160, 40]);
    const inner = data.nested.get(1);
    expect(typeof inner === "object" && inner.nested.get(1)).toBe("cycle");
    const svg = rangeSvg(data);
    expect(svg).toContain("보임");
    expect(svg).toContain('fill="#ff0000"');
    expect(svg).not.toContain("숨김");
  });
});
