import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn(async (_cmd: string, args: { lists: string[][] }) => ({ built_in: [["일", "월"]], user: args.lists.filter((l) => l.length > 1) }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: (cmd: string, args: { lists: string[][] }) => invoke(cmd, args) }));

const store = new Map<string, string>();
vi.stubGlobal("localStorage", { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v) });

import { customLists, listLabel, loadLists, parseEntries, saveLists, storedLists } from "./customLists";

describe("사용자 지정 목록", () => {
  beforeEach(() => store.clear());

  it("splits typed entries at lines and commas", () => {
    expect(parseEntries(" 사원, 대리\n과장\n\n")).toEqual(["사원", "대리", "과장"]);
    expect(listLabel(["a".repeat(50)])).toHaveLength(41);
  });

  it("keeps what the core accepted and hands it over again", async () => {
    await saveLists([["사원", "대리"], ["혼자"]]);
    expect(storedLists()).toEqual([["사원", "대리"]]);
    await loadLists();
    expect(invoke).toHaveBeenLastCalledWith("set_custom_lists", { lists: [["사원", "대리"]] });
    expect(customLists().built_in).toEqual([["일", "월"]]);
  });

  it("ignores broken storage", () => {
    store.set("cellx.customLists", "{");
    expect(storedLists()).toEqual([]);
    store.set("cellx.customLists", '[["a","b"],3,["c",1]]');
    expect(storedLists()).toEqual([["a", "b"]]);
  });
});
