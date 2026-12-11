import { describe, expect, it } from "vitest";
import type { TransformStep } from "./api";
import { AGGREGATE_FUNCTIONS, describeStep, fitsForm, FORM_ORDER, LIST_KINDS, moveStep, selectionAfterSteps, sqlSummary, transformPreviewAsSql } from "./transformSteps";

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

describe("step list", () => {
  const filter = { type: "filter", predicate: { op: "compare", column: "amount", operator: "greater_than", value: { type: "number", value: 100 } } } satisfies TransformStep;
  const group = { type: "group_by", columns: ["region"], aggregates: [{ function: "sum", column: "amount", as_name: "total" }] } satisfies TransformStep;

  it("offers distinct count and median next to the other group aggregates", () => {
    const functions = AGGREGATE_FUNCTIONS.map(([value]) => value);
    expect(functions).toEqual(["sum", "count", "count_distinct", "average", "median", "min", "max"]);
    expect(new Set(AGGREGATE_FUNCTIONS.map(([, label]) => label)).size).toBe(functions.length);
    const median = { ...group, aggregates: [{ function: "median", column: "amount", as_name: "middle" }] } satisfies TransformStep;
    expect(fitsForm([filter, median])).toBe(true);
  });

  it("knows which pipelines the form can hold", () => {
    expect(fitsForm([])).toBe(true);
    expect(fitsForm([filter, group])).toBe(true);
    // A filter after the grouping, a repeated step, or a step the form has no fields for.
    expect(fitsForm([group, filter])).toBe(false);
    expect(fitsForm([filter, filter])).toBe(false);
    expect(fitsForm([{ type: "rename_column", from: "a", to: "b" }])).toBe(false);
    expect(fitsForm([group, { type: "select_columns", columns: ["region"] }])).toBe(false);
  });

  it("puts a type change before the filter so the filter sees the new type", () => {
    const cast: TransformStep = { type: "cast_column", column: "amount", target: "double", invalid_to_null: true };
    expect(fitsForm([cast, filter, group])).toBe(true);
    expect(fitsForm([filter, cast])).toBe(false);
    expect(describeStep(cast)).toBe("형식 바꾸기: amount → 실수");
  });

  it("changes letter case right after trimming", () => {
    const trim: TransformStep = { type: "trim_column", column: "email" };
    const letterCase: TransformStep = { type: "change_case", column: "email", case: "lower" };
    expect(fitsForm([trim, letterCase])).toBe(true);
    expect(fitsForm([letterCase, trim])).toBe(false);
    expect(describeStep(letterCase)).toBe("대/소문자: email → 소문자");
    expect(describeStep({ type: "change_case", column: "name", case: "proper" })).toBe("대/소문자: name → 단어 첫 글자만 대문자");
  });

  it("describes text filters", () => {
    const step: TransformStep = {
      type: "filter",
      predicate: { op: "text_match", column: "memo", mode: "not_contains", text: "카드", case_sensitive: false },
    };
    expect(describeStep(step)).toBe('필터: memo 포함하지 않음 "카드"');
  });

  it("describes and moves steps", () => {
    expect(describeStep(filter)).toBe("필터: amount > 100");
    expect(describeStep(group)).toBe("그룹 및 집계: region → total");
    expect(describeStep({ type: "limit", rows: 10 })).toBe("행 제한: 10");
    expect(moveStep(["a", "b", "c"], 2, -1)).toEqual(["a", "c", "b"]);
    expect(moveStep(["a", "b", "c"], 0, -1)).toEqual(["a", "b", "c"]);
  });
});

describe("fill down", () => {
  it("comes before the filter in the form and shows its direction", () => {
    const fill: TransformStep = { type: "fill_down", columns: ["region", "team"], up: false };
    const filter: TransformStep = { type: "filter", predicate: { op: "is_null", column: "n", negated: true } };
    expect(fitsForm([fill, filter])).toBe(true);
    expect(fitsForm([filter, fill])).toBe(false);
    expect(describeStep(fill)).toBe("아래로·위로 채우기: region, team ↓");
    expect(describeStep({ ...fill, up: true } as TransformStep)).toBe("아래로·위로 채우기: region, team ↑");
  });
});

describe("remove blank rows", () => {
  it("comes before fill down in the form and names the checked columns", () => {
    const blank: TransformStep = { type: "remove_blank_rows", columns: [] };
    const fill: TransformStep = { type: "fill_down", columns: ["region"], up: false };
    expect(fitsForm([blank, fill])).toBe(true);
    expect(fitsForm([fill, blank])).toBe(false);
    expect(describeStep(blank)).toBe("빈 행 제거: 모든 열");
    expect(describeStep({ type: "remove_blank_rows", columns: ["region", "amount"] })).toBe("빈 행 제거: region, amount");
  });
});

describe("percent of total", () => {
  it("fits the form after a grouping, unlike other window functions", () => {
    const group: TransformStep = { type: "group_by", columns: ["region"], aggregates: [{ function: "sum", column: "amount", as_name: "total" }] };
    const share: TransformStep = { type: "window", function: "percent_of_total", column: "total", partition_by: [], order_by: [], offset: 0, as_name: "share" };
    expect(fitsForm([group, share])).toBe(true);
    expect(fitsForm([group, { ...share, function: "running_sum" } as TransformStep])).toBe(false);
    expect(fitsForm([share, group])).toBe(false);
    expect(describeStep(share)).toBe("윈도 함수: 전체 대비 비율 total → share");
    expect(describeStep({ ...share, partition_by: ["region"] } as TransformStep)).toBe("윈도 함수: 전체 대비 비율 total / region → share");
  });
});

describe("SQL step", () => {
  it("describes the statement on one line, cut short", () => {
    expect(describeStep({ type: "sql", sql: "SELECT region,\n  SUM(amount) AS total\nFROM input\nGROUP BY 1", tables: [] }))
      .toBe("SQL: SELECT region, SUM(amount) AS total FROM input GROUP BY 1");
    expect(sqlSummary("SELECT " + "x, ".repeat(40) + "y FROM input", 20)).toBe("SELECT x, x, x, x, …");
  });

  it("is added only from the step list", () => {
    expect(LIST_KINDS).toContain("sql");
    expect(FORM_ORDER).not.toContain("sql");
    expect(fitsForm([{ type: "sql", sql: "SELECT * FROM input", tables: [] }])).toBe(false);
  });

  it("shows a pipeline preview in the SQL editor grid with guessed kinds", () => {
    const preview = transformPreviewAsSql({
      columns: ["region", "total", "flag"],
      rows: [
        [{ t: "Text", v: "Seoul" }, { t: "Empty" }, { t: "Bool", v: true }],
        [{ t: "Text", v: "Busan" }, { t: "Number", v: 3 }, { t: "Empty" }],
      ],
      truncated: true,
    }, 12);
    expect(preview.columns.map((c) => c.kind)).toEqual(["Text", "Number", "Bool"]);
    expect(preview.truncated).toBe(true);
    expect(preview.elapsed_ms).toBe(12);
  });
});
