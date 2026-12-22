import { describe, expect, it } from "vitest";
import { checkboxRect } from "./checkbox";

const cell = { x: 100, y: 40, w: 80, h: 20 };

describe("checkboxRect", () => {
  it("centers the box in the cell and stays inside it", () => {
    const b = checkboxRect(cell, undefined, 11, 1);
    expect(Math.abs(b.x + b.w / 2 - 140)).toBeLessThanOrEqual(0.5);
    expect(b.y).toBeGreaterThanOrEqual(cell.y);
    expect(b.y + b.h).toBeLessThanOrEqual(cell.y + cell.h);
  });

  it("follows the alignment and shrinks in a small cell", () => {
    expect(checkboxRect(cell, { align: "left" }, 11, 1).x).toBe(103);
    const right = checkboxRect(cell, { align: "right" }, 11, 1);
    expect(right.x + right.w).toBe(177);
    expect(checkboxRect({ ...cell, w: 10 }, undefined, 11, 1).w).toBe(8);
  });
});
