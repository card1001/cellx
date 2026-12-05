import { describe, expect, it } from "vitest";
import type { ColumnInfo, ColumnKind } from "./api";
import { keyColumns, relationshipEnd } from "./relationships";

const col = (name: string, kind: ColumnKind): ColumnInfo => ({ name, sql_type: kind, kind });

describe("relationship dialog helpers", () => {
  const columns = [col("id", "Number"), col("name", "Text"), col("CID", "Number"), col("blob", "Other")];

  it("offers key columns of the same kind, the same name first", () => {
    expect(keyColumns(columns, col("cid", "Number")).map((c) => c.name)).toEqual(["CID", "id"]);
    expect(keyColumns(columns, col("region", "Text")).map((c) => c.name)).toEqual(["name"]);
    expect(keyColumns(columns, col("x", "Other"))).toEqual([]);
    expect(keyColumns(columns, undefined)).toEqual([]);
  });

  it("writes a column the way the model does", () => {
    expect(relationshipEnd("sales", "cid")).toBe("sales[cid]");
  });
});
