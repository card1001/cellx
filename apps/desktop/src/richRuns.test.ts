import { describe, expect, it } from "vitest";
import type { CellStyle, TextRun } from "./api";
import { hasLetters, styleRuns } from "./richEdit";
import { formatRuns, plainRuns, retype, runStyle, tidy, unquoted } from "./richRuns";
import { layoutRichText } from "./grid/richLayout";

const base = { name: "맑은 고딕", sz: 11, scheme: "minor", family: 2 };
const red: TextRun = { text: "빨강", font: { color: [5, 0], b: true }, color: "#ED7D31" };
const runs: TextRun[] = [{ text: "보통 " }, red, { text: " 끝" }];

describe("editing the parts of a text", () => {
  it("keeps the fonts of what stayed, and types in the font before", () => {
    expect(retype(runs, "보통 빨강 끝")).toBe(runs);
    expect(retype(runs, "보통 빨간강 끝").map((r) => r.text)).toEqual(["보통 ", "빨간강", " 끝"]);
    expect(retype(runs, "보통 빨강색 끝")[1]).toMatchObject({ text: "빨강색", font: red.font });
    expect(retype(runs, "보통  끝")).toEqual([{ text: "보통  끝" }]);
    expect(retype(runs, "새빨강 끝")[0].font).toBeUndefined();
    expect(retype(runs, "")).toEqual([]);
  });

  it("formats only the picked letters", () => {
    const out = formatRuns(runs, 1, 4, { i: true }, base);
    expect(out.map((r) => r.text)).toEqual(["보", "통 ", "빨", "강", " 끝"]);
    // The cell's font is spelled out in a new part; a part keeps what it had.
    expect(out[1].font).toEqual({ ...base, i: true });
    expect(out[2]).toEqual({ text: "빨", font: { ...red.font, i: true }, color: red.color });
    expect(out[3]).toEqual({ ...red, text: "강" });
    expect(formatRuns(runs, 0, 2, { name: "Arial" }, base)[0].font).toEqual({ name: "Arial", sz: 11 });
  });

  it("toggles as the ribbon does", () => {
    const on = styleRuns(runs, 0, 5, "font.b", "true", base)!;
    expect(on[0].font?.b).toBe(true);
    const off = styleRuns(on, 0, 5, "font.b", "false", base)!;
    expect(off.every((r) => !r.font?.b)).toBe(true);
    expect(styleRuns(runs, 3, 5, "font.color", "#00FF00", base)![1]).toMatchObject({ color: "#00FF00", font: { color: "#00FF00", b: true } });
    expect(styleRuns(runs, 0, 2, "alignment.horizontal", "left", base)).toBeNull();
  });

  it("sends the core only text and fonts, joined", () => {
    expect(plainRuns(runs)[1]).toEqual({ text: "빨강", font: red.font });
    expect(tidy([{ text: "a", font: { b: true } }, { text: "" }, { text: "b", font: { b: true } }])).toEqual([{ text: "ab", font: { b: true } }]);
    expect([unquoted("'12", [{ text: "12" }]), unquoted("'a", [{ text: "'a" }])]).toEqual(["12", "'a"]);
  });

  it("knows which entries are text", () => {
    expect(["가", "a1", "2026년"].every(hasLetters)).toBe(true);
    expect(["", "=A1", "12", "1,234.5", "TRUE"].some(hasLetters)).toBe(false);
  });
});

describe("layoutRichText", () => {
  // Every letter is half as wide as it is tall.
  const lay = (parts: TextRun[], style: CellStyle = {}, w = 400) => layoutRichText({ runs: parts, style, w, h: 100, z: 1, indent: 10, baseSize: 12, measure: (t, _s, px) => (t.length * px) / 2 });

  it("puts the parts one after the other, each in its font", () => {
    const l = lay([{ text: "ab" }, { text: "C", font: { sz: 24, u: true, u_kind: "double" }, color: "#FF0000" }, { text: "d" }]);
    expect(l.pieces.map((p) => [p.t, p.x, p.px])).toEqual([["ab", 3, 16], ["C", 19, 32], ["d", 35, 16]]);
    expect(new Set(l.pieces.map((p) => p.y)).size).toBe(1);
    expect(l.rules).toHaveLength(2);
    expect(l.pieces[1].style.color).toBe("#FF0000");
  });

  it("wraps at spaces across parts, and spills when it does not wrap", () => {
    const long: TextRun[] = [{ text: "aaaa bb" }, { text: "bb cc", font: { b: true } }];
    const wrapped = lay(long, { wrap: true }, 50);
    expect(wrapped.pieces.map((p) => p.t)).toEqual(["aaaa", "bb", "bb", "cc"]);
    expect(wrapped.pieces[1].y).toBe(wrapped.pieces[2].y);
    expect(lay(long, {}, 50).spills).toBe("left");
    const shrunk = lay(long, { shrink: true }, 50);
    expect(shrunk.x1 - shrunk.x0).toBeCloseTo(44);
  });

  it("raises a superscript from the common baseline", () => {
    const l = lay([{ text: "x" }, { text: "2", font: { vert_align: "superscript" } }]);
    expect(l.pieces[1].y).toBeLessThan(l.pieces[0].y);
    expect(l.pieces[1].px).toBeLessThan(l.pieces[0].px);
  });

  it("does not take the cell's bold for a part that says nothing of it", () => {
    expect(runStyle({ text: "a", font: { sz: 9 } }, { bold: true, color: "#0000FF", font: "굴림" })).toMatchObject({ bold: false, color: undefined, font: "굴림", size: 9 });
    expect(runStyle({ text: "a" }, { bold: true })).toEqual({ bold: true });
  });
});
