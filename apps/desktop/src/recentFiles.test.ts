import { describe, expect, it } from "vitest";
import { clearRecent, EMPTY_RECENT, forget, parseRecent, remember, setLimit, splitPath, togglePin } from "./recentFiles";

const paths = (r: { files: { path: string }[] }) => r.files.map((f) => f.path);

describe("recent files", () => {
  it("lists the latest first, once, up to the limit, keeping pinned files", () => {
    let r = setLimit(EMPTY_RECENT, 2);
    r = remember(remember(r, "a"), "b");
    r = togglePin(r, "a");
    r = remember(remember(remember(r, "c"), "d"), "c");
    expect(paths(r)).toEqual(["a", "c", "d"]);
    expect(paths(remember(r, "a"))).toEqual(["a", "c", "d"]);
    expect(remember(r, "a").files[0].pinned).toBe(true);
    expect(paths(forget(r, "c"))).toEqual(["a", "d"]);
    expect(paths(clearRecent(r))).toEqual([]);
  });

  it("is off and empty with a limit of 0", () => {
    const off = setLimit(togglePin(remember(EMPTY_RECENT, "a"), "a"), 0);
    expect(off.files).toEqual([]);
    expect(remember(off, "b").files).toEqual([]);
  });

  it("survives broken settings", () => {
    expect(parseRecent("{")).toEqual(EMPTY_RECENT);
    expect(parseRecent('{"limit":999,"files":[{"path":1},{"path":"x"}]}')).toEqual({ limit: 50, files: [{ path: "x", pinned: false }] });
  });

  it("splits paths of both kinds", () => {
    expect(splitPath("C:\\문서\\a.xlsx")).toEqual(["a.xlsx", "C:\\문서"]);
    expect(splitPath("/home/u/b.cellx")).toEqual(["b.cellx", "/home/u"]);
  });
});
