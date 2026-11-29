import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api, type Page, type Sort, type TableInfo } from "../api";
import { DataSource } from "./sources";

vi.mock("../api", () => ({
  api: {
    dataPage: vi.fn(),
    dataPageAfterRid: vi.fn(),
  },
}));

const info: TableInfo = {
  name: "items",
  rows: 1024,
  columns: [{ name: "value", kind: "Text", sql_type: "VARCHAR" }],
};
const sort: Sort = { column: "value", descending: false };

function page(value: string): Page {
  return {
    columns: ["value"],
    row_ids: [10],
    rows: [[{ t: "Text", v: value }]],
    total: 1024,
  };
}



// Requests a test does not script (the constructor's first page, a reload's
// refetch) still get a page: an undefined response would throw in applyPage
// after the test has finished and fail the run depending on timing.
beforeEach(() => {
  vi.mocked(api.dataPage).mockResolvedValue(page("default"));
  vi.mocked(api.dataPageAfterRid).mockResolvedValue(page("default"));
});

afterEach(() => vi.clearAllMocks());

describe("DataSource sorted page-view paging", () => {
  it("uses the saved sorted-page path for sequential navigation", async () => {
    vi.mocked(api.dataPage).mockResolvedValueOnce(page("first")).mockResolvedValueOnce(page("second"));
    const source = new DataSource(info, ["Arial", 10]);
    source.setView(sort, []);
    await vi.waitFor(() => expect(source.cell(1, 1)?.text).toBe("first"));
    source.request(257, 1, 512);
    await vi.waitFor(() => expect(api.dataPage).toHaveBeenCalledTimes(2));
    expect(api.dataPage).toHaveBeenNthCalledWith(1, "items", 0, 256, sort, []);
    expect(api.dataPage).toHaveBeenNthCalledWith(2, "items", 256, 256, sort, []);
    await vi.waitFor(() => expect(source.cell(257, 1)?.text).toBe("second"));
  });


  it("keeps deep sorted navigation on the saved page-view API", async () => {
    vi.mocked(api.dataPage).mockResolvedValueOnce(page("deep"));
    const source = new DataSource({ ...info, rows: 10_000_000 }, ["Arial", 10]);
    source.setView(sort, []);
    await vi.waitFor(() => expect(api.dataPage).toHaveBeenCalledTimes(1));
    vi.mocked(api.dataPage).mockResolvedValueOnce(page("deep"));
    const deepPage = 20_000;
    const offset = deepPage * 256;
    source.request(offset + 1, 1, offset + 256);
    await vi.waitFor(() => expect(api.dataPage).toHaveBeenCalledTimes(2));
    expect(api.dataPage).toHaveBeenLastCalledWith("items", offset, 256, sort, []);
  });

  it("rejects an in-flight sorted response after the view changes", async () => {
    let resolveOld!: (value: Page) => void;
    let resolveNew!: (value: Page) => void;
    const oldRequest = new Promise<Page>((resolve) => { resolveOld = resolve; });
    const newRequest = new Promise<Page>((resolve) => { resolveNew = resolve; });
    vi.mocked(api.dataPage).mockReturnValueOnce(oldRequest).mockReturnValueOnce(newRequest);
    const source = new DataSource(info, ["Arial", 10]);
    source.setView(sort, []);
    source.setView({ column: "value", descending: true }, []);
    resolveOld(page("stale"));
    await Promise.resolve();
    expect(source.cell(1, 1)).toBeUndefined();
    resolveNew(page("current"));
    await vi.waitFor(() => expect(source.cell(1, 1)?.text).toBe("current"));
  });

  it("restarts sorted paging at offset zero on reload", async () => {
    vi.mocked(api.dataPage).mockResolvedValueOnce(page("before reload")).mockResolvedValueOnce(page("after reload"));
    const source = new DataSource(info, ["Arial", 10]);
    source.setView(sort, []);
    await vi.waitFor(() => expect(source.cell(1, 1)?.text).toBe("before reload"));
    source.reload();
    await vi.waitFor(() => expect(api.dataPage).toHaveBeenCalledTimes(2));
    expect(api.dataPage).toHaveBeenNthCalledWith(2, "items", 0, 256, sort, []);
    await vi.waitFor(() => expect(source.cell(1, 1)?.text).toBe("after reload"));
  });
});


describe("DataSource unsorted cursor checkpoints", () => {
  it("retains forward checkpoints after old pages are evicted", async () => {
    vi.mocked(api.dataPageAfterRid).mockImplementation(async (_table, _afterRid, _limit, _filters) => {
      const index = vi.mocked(api.dataPageAfterRid).mock.calls.length - 1;
      return page(`row-${index}`);
    });
    const source = new DataSource({ ...info, rows: 20_000 }, ["Arial", 10]);
    source.setView(null, []);
    await vi.waitFor(() => expect(source.cell(1, 1)?.text).toBe("row-0"));

    for (let pageIndex = 1; pageIndex <= 64; pageIndex++) {
      source.request(pageIndex * 256 + 1, 1, pageIndex * 256 + 256);
      await vi.waitFor(() => expect(source.cell(pageIndex * 256 + 1, 1)?.text).toBe(`row-${pageIndex}`));
    }

    expect(source.getDiagnosticsSnapshot().cachedPages).toBe(64);
    expect(source.cell(1, 1)).toBeUndefined();

    source.request(65 * 256 + 1, 1, 66 * 256);
    await vi.waitFor(() => expect(api.dataPageAfterRid).toHaveBeenCalledTimes(66));
    expect(api.dataPageAfterRid).toHaveBeenLastCalledWith("items", 10, 256, []);
  });
});

describe("DataSource page-cache accounting", () => {
  it("tracks retained bytes and resets accounting on reload", async () => {
    const firstPage = page("payload");
    vi.mocked(api.dataPage).mockResolvedValueOnce(firstPage);
    const source = new DataSource(info, ["Arial", 10]);
    source.setView(sort, []);
    await vi.waitFor(() => expect(source.cell(1, 1)?.text).toBe("payload"));
    expect(source.getDiagnosticsSnapshot()).toMatchObject({ cachedPages: 1, cachedBytes: expect.any(Number), maxCachedBytes: 64 * 1024 * 1024 });
    source.reload();
    expect(source.getDiagnosticsSnapshot()).toMatchObject({ cachedPages: 0, cachedBytes: 0 });
  });
});
