import { describe, expect, it } from "vitest";
import { groupModelFields, parseModelField } from "./pivotModel";

describe("data model pivot fields", () => {
  it("parses plain and quoted names", () => {
    expect(parseModelField("sales[amount]")).toEqual({ table: "sales", column: "amount" });
    expect(parseModelField("'it''s x'[a]]b]")).toEqual({ table: "it's x", column: "a]b" });
    expect(parseModelField("amount")).toBeNull();
    expect(parseModelField("sales[]")).toBeNull();
  });

  it("groups fields by table", () => {
    expect(groupModelFields(["sales[cid]", "customers[cid]", "sales[amount]"])).toEqual([
      { table: "sales", fields: [{ field: "sales[cid]", label: "cid" }, { field: "sales[amount]", label: "amount" }] },
      { table: "customers", fields: [{ field: "customers[cid]", label: "cid" }] },
    ]);
  });
});
