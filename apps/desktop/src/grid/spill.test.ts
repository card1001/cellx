import { expect, it } from "vitest";
import { layoutOverflow, spillColumns } from "./spill";

const at = (align: "left" | "right" | "center", needed: number, filled: number[] = []) =>
  spillColumns({ c: 5, align, needed, width: () => 100, isEmpty: (c) => !filled.includes(c), count: 16384 });

it("goes over the empty cells on the side its alignment leaves open", () => {
  expect(at("left", 90)).toEqual({ from: 5, to: 5 });
  expect(at("left", 250)).toEqual({ from: 5, to: 7 });
  expect(at("right", 250)).toEqual({ from: 3, to: 5 });
  expect(at("left", 250, [6])).toEqual({ from: 5, to: 5 });
});

it("gives centered text the same room on both sides", () => {
  expect(at("center", 300)).toEqual({ from: 4, to: 6 });
  expect(at("center", 500, [6])).toEqual({ from: 3, to: 5 });
});

it("takes a laid out text's side from the layout", () => {
  expect(layoutOverflow({ angle: 0, spills: "left", x0: 3, x1: 180 }, {}, 100, 3)).toEqual({ side: "left", needed: 183 });
  expect(layoutOverflow({ angle: -0.8, spills: null, x0: 3, x1: 140 }, { rotation: 45 }, 100, 3)).toEqual({ side: "left", needed: 143 });
  expect(layoutOverflow({ angle: 0, spills: null, x0: 3, x1: 40 }, {}, 100, 3)).toBeNull();
});
