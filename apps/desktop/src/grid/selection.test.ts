import { describe, expect, it } from "vitest";
import { addToSelection, copyLayout, extendSelection, isAddClick, isSelected, lineSpans, mainRange, rangesOf, type Selection, selectionOf, stepInSelection } from "./selection";

const p = (r: number, c: number) => ({ r, c });
const rg = (r0: number, c0: number, r1: number, c1: number) => ({ r0, c0, r1, c1 });
const one: Selection = { anchor: p(1, 1), focus: p(3, 2) };

describe("several ranges", () => {
  it("keeps the active range last", () => {
    const s = addToSelection(addToSelection(one, p(5, 5), p(5, 5)), p(9, 4), p(8, 3));
    expect(rangesOf(s)).toEqual([rg(1, 1, 3, 2), rg(5, 5, 5, 5), rg(8, 3, 9, 4)]);
    expect(mainRange(s)).toEqual(rg(8, 3, 9, 4));
    expect(isSelected(s, p(2, 2))).toBe(true);
    expect(isSelected(s, p(4, 2))).toBe(false);
  });

  it("extends only the active range", () => {
    const s = extendSelection(addToSelection(one, p(5, 5), p(5, 5)), p(7, 5));
    expect(rangesOf(s)).toEqual([rg(1, 1, 3, 2), rg(5, 5, 7, 5)]);
    expect(extendSelection(one, p(9, 9))).toEqual({ anchor: p(1, 1), focus: p(9, 9) });
  });

  it("walks one range without losing it", () => {
    let s = stepInSelection(one, one.focus, "down")!;
    expect(s.focus).toEqual(p(1, 1));
    expect(rangesOf(s)).toEqual([rg(1, 1, 3, 2)]);
    expect(mainRange(s)).toEqual(rg(1, 1, 3, 2));
    s = stepInSelection(s, s.focus, "right")!;
    expect(s.focus).toEqual(p(1, 2));
    // Shift+arrow starts again from the active cell.
    expect(rangesOf(extendSelection(s, p(2, 2)))).toEqual([rg(1, 2, 2, 2)]);
    expect(stepInSelection({ anchor: p(1, 1), focus: p(1, 1) }, p(1, 1), "down")).toBeNull();
  });

  it("walks from range to range and back", () => {
    const s = addToSelection({ anchor: p(1, 1), focus: p(2, 1) }, p(5, 5), p(5, 5));
    const seen: string[] = [];
    let cur = s;
    for (let i = 0; i < 4; i++) {
      cur = stepInSelection(cur, cur.focus, "down")!;
      seen.push(`${cur.focus.r},${cur.focus.c}`);
      expect(rangesOf(cur)).toHaveLength(2);
    }
    expect(seen).toEqual(["1,1", "2,1", "5,5", "1,1"]);
    expect(stepInSelection(cur, cur.focus, "up")!.focus).toEqual(p(5, 5));
  });

  it("starts at the first of the given ranges", () => {
    const s = selectionOf([rg(2, 2, 4, 3), rg(9, 1, 9, 1)]);
    expect(s.focus).toEqual(p(2, 2));
    expect(rangesOf(s)).toEqual([rg(2, 2, 4, 3), rg(9, 1, 9, 1)]);
    expect(mainRange(selectionOf([rg(2, 2, 4, 3)]))).toEqual(rg(2, 2, 4, 3));
    expect(rangesOf(selectionOf([rg(5, 5, 5, 5)]))).toEqual([rg(5, 5, 5, 5)]);
  });

  it("copies ranges that line up", () => {
    expect(copyLayout([rg(1, 3, 2, 3), rg(1, 1, 2, 1)])).toEqual({ ranges: [rg(1, 1, 2, 1), rg(1, 3, 2, 3)], sideBySide: true });
    expect(copyLayout([rg(4, 1, 5, 2), rg(1, 1, 1, 2)])?.sideBySide).toBe(false);
    expect(copyLayout([rg(1, 1, 2, 1), rg(2, 3, 3, 3)])).toBeNull();
    expect(copyLayout([rg(1, 1, 2, 2), rg(1, 2, 2, 3)])).toBeNull();
  });

  it("joins rows and columns", () => {
    expect(lineSpans([rg(5, 1, 6, 9), rg(1, 1, 2, 9), rg(3, 1, 3, 9)], true)).toEqual([[1, 3], [5, 6]]);
    expect(lineSpans([rg(1, 4, 9, 4), rg(1, 2, 9, 2)], false)).toEqual([[2, 2], [4, 4]]);
  });

  it("uses Cmd on a Mac and Ctrl elsewhere", () => {
    expect(isAddClick({ ctrlKey: true, metaKey: false }, false)).toBe(true);
    expect(isAddClick({ ctrlKey: true, metaKey: false }, true)).toBe(false);
    expect(isAddClick({ ctrlKey: false, metaKey: true }, true)).toBe(true);
  });
});
