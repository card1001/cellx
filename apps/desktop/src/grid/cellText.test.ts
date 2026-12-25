import { describe, expect, it } from "vitest";
import type { CellStyle } from "../api";
import { colorAt, diagonals, gradientLine, pathRects, specialFillCss } from "./cellFill";
import { justifiedParts, layoutCellText, needsLayout, type TextInput } from "./cellText";

// Every letter is 10 wide at a height of 20.
const lay = (style: CellStyle, text = "abcd", more: Partial<TextInput> = {}) =>
  layoutCellText({ text, style, w: 200, h: 100, px: 20, z: 1, indent: 12, measure: (t) => t.length * 10, ...more });

describe("layoutCellText", () => {
  it("is only used for formats that need it", () => {
    expect(needsLayout(undefined)).toBe(false);
    expect(needsLayout({ bold: true, align: "center", valign: "top", underline: true, wrap: true })).toBe(false);
    for (const st of [{ rotation: 45 }, { indent: 1 }, { shrink: true }, { align: "fill" }, { valign: "justify" }, { vert_align: "subscript" }, { underline_kind: "double" }, { reading_order: 2 }] as CellStyle[]) expect(needsLayout(st)).toBe(true);
  });

  it("indents from the side the text is on", () => {
    expect(lay({ align: "left", indent: 2 }).pieces[0].x).toBe(3 + 24);
    expect(lay({ align: "right", indent: 2 }).x1).toBe(200 - 3 - 24);
  });

  it("shrinks long text, numbers too, but not wrapped text", () => {
    const l = lay({ shrink: true }, "a".repeat(40));
    expect(l.px).toBeCloseTo((20 * 194) / 400);
    expect(l.x1 - l.x0).toBeCloseTo(194);
    expect(lay({ shrink: true }, "1234567890123456789012", { numeric: true }).pieces[0].t).toContain("1234");
    expect(lay({ shrink: true }).px).toBe(20);
    expect(lay({ shrink: true, wrap: true }, "a".repeat(40)).px).toBe(20);
  });

  it("shows #### for a number that does not fit", () => {
    expect(lay({ indent: 1, align: "right" }, "123456", { numeric: true, w: 50 }).pieces[0].t).toBe("###");
  });

  it("turns text inside its bounding box", () => {
    const up = lay({ rotation: 90 });
    expect(up.angle).toBeCloseTo(-Math.PI / 2);
    // 40 long and one line (25) wide, at the bottom left.
    expect([up.x0, up.x1].map(Math.round)).toEqual([3, 28]);
    expect(up.cy).toBeCloseTo(100 - 1.8 - 20);
    expect(lay({ rotation: 180 }).angle).toBeCloseTo(Math.PI / 2);
    expect(lay({ rotation: 45, align: "center", valign: "center" })).toMatchObject({ cx: 100, cy: 50 });
  });

  it("stacks letters one under the other", () => {
    const l = lay({ rotation: 255, valign: "top" });
    expect(l.pieces.map((p) => p.t)).toEqual(["a", "b", "c", "d"]);
    expect(l.pieces[1].y - l.pieces[0].y).toBe(25);
    expect(new Set(l.pieces.map((p) => p.x)).size).toBe(1);
  });

  it("repeats text to fill the cell", () => {
    expect(lay({ align: "fill" }).pieces[0].t).toBe("abcd".repeat(4));
  });

  it("spreads justified and distributed lines", () => {
    const l = lay({ align: "justify" }, "ab cd ef gh ij kl mn");
    expect(l.pieces[0].x).toBe(3);
    const first = l.pieces.filter((p) => p.y === l.pieces[0].y);
    expect(first[first.length - 1].x + 20).toBeCloseTo(197);
    expect(l.pieces[l.pieces.length - 1]).toMatchObject({ t: "mn", x: 3 });
    const one = lay({ align: "distributed" }, "가나다");
    expect(one.pieces.map((p) => p.t)).toEqual(["가", "나", "다"]);
    expect(one.pieces[2].x + 10).toBeCloseTo(197);
    expect(justifiedParts("abc", true)).toEqual(["abc"]);
    const tall = lay({ valign: "distributed" }, "a\nb\nc");
    expect(tall.pieces[2].y - tall.pieces[1].y).toBeCloseTo(tall.pieces[1].y - tall.pieces[0].y);
    expect(tall.pieces[2].y).toBeGreaterThan(80);
  });

  it("draws underline kinds, and an underline with a strikethrough", () => {
    expect(lay({ underline: true, strike: true }).rules).toHaveLength(2);
    expect(lay({ underline: true, underline_kind: "double" }).rules).toHaveLength(2);
    const [plain] = lay({ underline: true, indent: 1 }).rules;
    const [accounting] = lay({ underline: true, underline_kind: "singleAccounting" }).rules;
    expect(accounting.y).toBeGreaterThan(plain.y);
  });

  it("raises superscript and lowers subscript, smaller", () => {
    const base = lay({ indent: 0, shrink: true }).pieces[0].y;
    const up = lay({ vert_align: "superscript" });
    expect(up.px).toBeLessThan(20);
    expect(up.pieces[0].y).toBeLessThan(base);
    expect(lay({ vert_align: "subscript" }).pieces[0].y).toBeGreaterThan(base);
  });

  it("starts right to left text on the right", () => {
    expect(lay({ reading_order: 2 }).x1).toBe(197);
  });
});

describe("fills", () => {
  it("runs a gradient from edge to edge", () => {
    expect(gradientLine(0, 100, 20)).toEqual([0, 10, 100, 10]);
    expect(gradientLine(90, 100, 20)).toEqual([50, 0, 50, 20]);
    expect(colorAt([[0, "#000000"], [1, "#ffffff"]], 0.5)).toBe("#808080");
    expect(colorAt([[0.2, "#000000"], [1, "#ffffff"]], 0)).toBe("#000000");
    const rects = pathRects([0.5, 0.5, 0.5, 0.5], 100, 20);
    expect(rects[0]).toMatchObject({ x: 0, w: 100, at: 1 });
    expect(rects[rects.length - 1]).toMatchObject({ x: 50, w: 0, at: 0 });
  });

  it("prints patterns as a small image over the background", () => {
    const css = specialFillCss({ fill: "#FFFF00", pattern: { name: "darkUp", color: "#FF0000" } }, 100, 20)!;
    expect(css).toMatch(/^url\("data:image\/svg\+xml,.*#FFFF00$/);
    expect(decodeURIComponent(css)).toContain('fill="#FF0000"');
    expect(specialFillCss({ fill: "#FFFF00" }, 100, 20)).toBeUndefined();
  });

  it("draws each diagonal in its direction", () => {
    const diagonal = { style: "thin", color: "#000000" };
    expect(diagonals({ diagonal, diagonal_up: true }, 10, 5)).toEqual([[0, 5, 10, 0]]);
    expect(diagonals({ diagonal, diagonal_up: true, diagonal_down: true }, 10, 5)).toHaveLength(2);
  });
});
