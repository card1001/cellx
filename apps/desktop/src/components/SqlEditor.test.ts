import { describe, expect, it } from "vitest";
import { formatElapsed, formatSeconds } from "./SqlEditor";

describe("sql editor times", () => {
  it("shows elapsed time while a query runs", () => {
    expect(formatElapsed(0)).toBe("0:00.0");
    expect(formatElapsed(3249)).toBe("0:03.2");
    expect(formatElapsed(61_000)).toBe("1:01.0");
  });
  it("shows how long a finished query took", () => {
    expect(formatSeconds(180)).toBe("0.18초");
    expect(formatSeconds(2400)).toBe("2.4초");
  });
});
