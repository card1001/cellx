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
});
