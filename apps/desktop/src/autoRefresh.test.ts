import { describe, expect, it } from "vitest";
import type { SavedConnector } from "./api";
import { dueConnectors } from "./autoRefresh";

const connector = (id: string, refresh_minutes?: number | null) => ({ id, refresh_minutes }) as SavedConnector;
const ids = (list: SavedConnector[]) => list.map((c) => c.id);
const minute = 60_000;
const opened = 1_000_000;

describe("due connectors", () => {
  it("waits until the interval has passed since the project was opened", () => {
    const list = [connector("a", 5)];
    expect(ids(dueConnectors(list, new Map(), opened, opened + 5 * minute - 1))).toEqual([]);
    expect(ids(dueConnectors(list, new Map(), opened, opened + 5 * minute))).toEqual(["a"]);
  });

  it("leaves out connectors without an interval", () => {
    const list = [connector("none"), connector("null", null), connector("zero", 0), connector("a", 1)];
    expect(ids(dueConnectors(list, new Map(), opened, opened + 60 * minute))).toEqual(["a"]);
  });

  it("counts from the last attempt when there is one", () => {
    const list = [connector("a", 5), connector("b", 5)];
    const attempts = new Map([["a", opened + 5 * minute]]);
    expect(ids(dueConnectors(list, attempts, opened, opened + 10 * minute - 1))).toEqual(["b"]);
    expect(ids(dueConnectors(list, attempts, opened, opened + 10 * minute))).toEqual(["a", "b"]);
  });
});
