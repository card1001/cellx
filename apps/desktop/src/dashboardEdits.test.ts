import { expect, it, vi } from "vitest";
import type { Dashboard } from "./api";
import { DashboardEdits } from "./dashboardEdits";

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => { resolve = done; });
  return { promise, resolve };
}

const original: Dashboard = { id: 7, name: "d", items: [] };
const add = (column: string) => (d: Dashboard): Dashboard => ({
  ...d, filters: [...(d.filters ?? []), { type: "values", column, values: ["a"] }],
});

it("serializes edits and coalesces pending filter changes against the latest state", async () => {
  const first = deferred<Dashboard>();
  const saveDashboard = vi.fn(async (d: Dashboard) => d).mockReturnValueOnce(first.promise);
  const publish = vi.fn();
  const edits = new DashboardEdits({ dashboards: async () => [original], saveDashboard }, publish);
  await edits.refresh();
  const saving = edits.edit(7, add("A"));
  edits.edit(7, add("B"));
  edits.edit(7, (d) => ({ ...d, name: "new" }));
  await edits.refresh();
  expect(saveDashboard).toHaveBeenCalledTimes(1);
  const latest = { ...add("B")(add("A")(original)), name: "new" };
  expect(publish).toHaveBeenLastCalledWith([latest]);
  first.resolve(add("A")(original));
  await saving;
  expect(saveDashboard).toHaveBeenCalledTimes(2);
  expect(saveDashboard).toHaveBeenLastCalledWith(latest);
  expect(publish).toHaveBeenLastCalledWith([latest]);
});

it("ignores a list response older than another request or a completed edit", async () => {
  const first = deferred<Dashboard[]>();
  const stale = deferred<Dashboard[]>();
  const dashboards = vi.fn(async () => [original]).mockReturnValueOnce(first.promise);
  const publish = vi.fn();
  const edits = new DashboardEdits({ dashboards, saveDashboard: async (d) => d }, publish);
  const slow = edits.refresh();
  await edits.refresh();
  first.resolve([]);
  await slow;
  expect(publish).toHaveBeenCalledTimes(1);
  dashboards.mockReturnValueOnce(stale.promise);
  const beforeEdit = edits.refresh();
  await edits.edit(7, add("A"));
  stale.resolve([original]);
  await beforeEdit;
  expect(publish).toHaveBeenLastCalledWith([add("A")(original)]);
});
