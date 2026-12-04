import { describe, expect, it } from "vitest";
import { selectionAfterSteps } from "./transformSteps";

describe("selection after transform steps", () => {
  it("replaces unpivoted columns with the name and value columns", () => {
    expect(selectionAfterSteps(["region", "Jan", "Feb", "code"], [
      { type: "unpivot_columns", columns: ["jan", "Feb"], name_column: "month", value_column: "amount", keep_nulls: false },
    ])).toEqual(["region", "code", "month", "amount"]);
  });

  it("follows split, merge, date part and window outputs", () => {
    expect(selectionAfterSteps(["place", "date"], [
      { type: "split_column", column: "place", delimiter: "|", output_columns: ["city", "district"], trim: true },
      { type: "merge_columns", columns: ["city", "district"], as_name: "label", separator: " ", skip_nulls: true },
      { type: "date_part", column: "date", part: "year_month", as_name: "month" },
      { type: "window", function: "row_number", column: null, partition_by: [], order_by: [{ column: "date", descending: false }], offset: 0, as_name: "MONTH" },
    ])).toEqual(["city", "district", "date", "label", "month"]);
  });

  it("keeps a value column that reuses an unpivoted column's name", () => {
    expect(selectionAfterSteps(["id", "amount"], [
      { type: "unpivot_columns", columns: ["amount"], name_column: "k", value_column: "amount", keep_nulls: true },
    ])).toEqual(["id", "k", "amount"]);
  });

  it("adds a joined table's columns, renaming clashes with the table suffix", () => {
    const tables: Record<string, string[]> = { regions: ["code", "name", "manager"] };
    expect(selectionAfterSteps(["code", "amount"], [
      { type: "join", table: "regions", left_column: "code", right_column: "code", kind: "left", suffix: "regions" },
    ], { sourceColumns: ["code", "name", "amount"], tableColumns: (table) => tables[table] }))
      // "name" clashes with an unselected source column, so it is renamed too.
      .toEqual(["code", "amount", "code_regions", "name_regions", "manager"]);
  });

  it("names joined columns before later steps change them", () => {
    expect(selectionAfterSteps(["id"], [
      { type: "join", table: "t", left_column: "id", right_column: "id", kind: "left", suffix: "" },
      { type: "split_column", column: "full", delimiter: " ", output_columns: ["first", "last"], trim: true },
    ], { tableColumns: () => ["_rid", "id", "full"] })).toEqual(["id", "id_t", "first", "last"]);
  });
});
