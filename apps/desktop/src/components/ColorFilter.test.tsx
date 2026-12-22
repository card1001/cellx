import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import type { ColorKey, ColumnColors } from "../api";
import { ColorChoices, firstColor, SortByCells } from "./ColorFilter";
import { addPage, FindAllList } from "./FindAll";

const colors: ColumnColors = { fills: [null, "#FFFF00"], fonts: [null], more: false };
const choices = (c: ColumnColors, current: ColorKey | null = null) =>
  renderToStaticMarkup(<ColorChoices colors={c} current={current} onFilter={() => {}} onSort={() => {}} />);

describe("색 기준 필터", () => {
  it("offers the colours of the column and no fill, but not a group with one colour", () => {
    const html = choices(colors);
    expect(html).toContain("셀 색");
    expect(html).toContain("#FFFF00");
    expect(html).toContain("채우기 없음");
    expect(html).not.toContain("글꼴 색");
    expect(choices({ fills: [null], fonts: [null], more: false })).toContain("이 열에는 고를 색이 없습니다.");
  });

  it("marks the colour in use and says when the list is cut", () => {
    const html = choices({ fills: [null], fonts: [null, "#FF0000"], more: true }, { font: true, color: "#FF0000" });
    expect(html.match(/aria-pressed="true"/g)).toHaveLength(1);
    expect(html).toContain("자동");
    expect(html).toContain("처음 100개만");
  });

  it("starts the sort dialog with a real colour", () => {
    expect(firstColor(colors, false)).toBe("#FFFF00");
    expect(firstColor(colors, true)).toBeNull();
    const row = (color?: ColorKey) =>
      renderToStaticMarkup(
        <table>
          <tbody>
            <tr>
              <SortByCells value={{ col: 1, descending: false, color }} loadId="1" load={async () => colors} onChange={() => {}} />
            </tr>
          </tbody>
        </table>,
      );
    expect(row()).toContain("오름차순");
    expect(row({ font: false, color: "#FFFF00" })).toContain("위에 표시");
  });
});

describe("모두 찾기", () => {
  const item = (row: number) => ({ sheet: 0, row, col: 2, value: `v${row}`, formula: row === 1 ? "=A1" : null });
  const list = (total: number, rows: number[]) =>
    renderToStaticMarkup(<FindAllList found={{ total, items: rows.map(item) }} sheets={["Sheet1"]} busy={false} onGoTo={() => {}} onMore={() => {}} />);

  it("lists sheet, cell, value and formula with the whole count", () => {
    const html = list(1500, [1, 2]);
    for (const text of ["Sheet1", "B1", "v1", "=A1", "B2", "1,500", "더 보기"]) expect(html).toContain(text);
    expect(list(2, [1, 2])).not.toContain("더 보기");
    expect(list(0, [])).toContain("찾는 내용이 없습니다.");
  });

  it("adds a page after the ones shown and takes the newest count", () => {
    const page = addPage({ total: 3, items: [item(1)] }, { total: 4, items: [item(2)] });
    expect(page.total).toBe(4);
    expect(page.items.map((m) => m.row)).toEqual([1, 2]);
  });
});
