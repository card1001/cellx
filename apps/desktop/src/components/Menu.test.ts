import { expect, it } from "vitest";
import { panelLeft } from "./Menu";

it("keeps a ribbon panel inside the window", () => {
  expect(panelLeft(100, 260, 1280)).toBe(100);
  // 셀 스타일: 620 wide under a button near the right edge.
  expect(panelLeft(1020, 636, 1280)).toBe(640);
  // Wider than the window: its left edge shows.
  expect(panelLeft(500, 900, 800)).toBe(4);
});
