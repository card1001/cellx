import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import type { CurrentStyle } from "../api";
import { clampIndent, extraOps, rotationOf } from "./FormatExtras";
import { PrintCellDrawing } from "./PrintCell";

const style: CurrentStyle = { bold: false, italic: false, underline: false, strike: false, font: "맑은 고딕", size: 11, align: "general", valign: "bottom", wrap: false, num_fmt: "general", merged: false };

it("asks for only what changed", () => {
  expect(extraOps({}, style)).toEqual([]);
  expect(extraOps({ rotation: rotationOf(-30), indent: clampIndent(2.4), align: "left" }, style)).toEqual([
    ["alignment.horizontal", "left"],
    ["alignment.indent", "2"],
    ["alignment.text_rotation", "120"],
  ]);
});

it("keeps the pattern when only the background color changes", () => {
  const s = { ...style, pattern: { name: "darkUp", color: "#FF0000", bg: "#FFFFFF" } };
  expect(extraOps({ fill: "#00FF00" }, s)).toEqual([
    ["fill.fg_color", "#00FF00"],
    ["fill.pattern", "darkUp"],
    ["fill.pattern_color", "#FF0000"],
  ]);
  expect(extraOps({ fill: "#00FF00" }, style)).toEqual([["fill.fg_color", "#00FF00"]]);
  expect(extraOps({ fill: null, pattern: "none" }, s)).toEqual([["fill.fg_color", ""], ["fill.pattern", "none"]]);
  expect(extraOps({ gradient: { kind: "center", from: "#FFFFFF", to: "#000000" } }, s)).toEqual([["fill.gradient", "path 0.5 0.5 0.5 0.5;0 #FFFFFF;1 #000000"]]);
});

it("draws both diagonals with one line, and redraws them in a new style", () => {
  const s = { ...style, diagonal: { style: "thin", color: "#FF0000" }, diagonal_up: true };
  expect(extraOps({ diagonalDown: true, borderStyle: "dashed" }, s)).toEqual([
    ["border.diagonal_up", "dashed #FF0000"],
    ["border.diagonal_down", "dashed #FF0000"],
  ]);
  expect(extraOps({ diagonalUp: false }, s)).toEqual([["border.diagonal_up", ""]]);
});

it("prints rotated text and diagonals as a drawing", () => {
  const html = renderToStaticMarkup(<PrintCellDrawing style={{ rotation: 90, diagonal: { style: "dashed", color: "#00FF00" }, diagonal_down: true }} text="세로 글" base={["맑은 고딕", 11]} w={80} h={120} />);
  expect(html).toContain("rotate(-90)");
  expect(html).toContain("세로 글</text>");
  expect(html).toContain('stroke="#00FF00"');
});
