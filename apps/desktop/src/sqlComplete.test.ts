import { describe, expect, it } from "vitest";
import { complete, errorLine, lineRange, pushHistory, quoteName, statementNames, tokenize, type CompletionSource } from "./sqlComplete";

const source: CompletionSource = {
  tables: [
    { name: "sales", columns: [{ name: "_rid" }, { name: "region", sql_type: "VARCHAR" }, { name: "amount", sql_type: "DOUBLE" }, { name: "customer_id", sql_type: "BIGINT" }] },
    { name: "customers", columns: [{ name: "customer_id", sql_type: "BIGINT" }, { name: "고객명", sql_type: "VARCHAR" }, { name: "order", sql_type: "VARCHAR" }] },
    { name: "월별 매출", columns: [{ name: "월", sql_type: "VARCHAR" }] },
  ],
  functions: ["sum", "strftime", "string_agg", "count", "coalesce"],
};

/** Completion with the cursor at `|`. */
const at = (text: string, src = source) => complete(text.replace("|", ""), text.indexOf("|"), src);
const labels = (text: string, src = source) => at(text, src)?.items.map((i) => i.label) ?? [];

describe("sql completion", () => {
  it("offers data sheets after FROM and JOIN, quoting names that need it", () => {
    const c = at("SELECT * FROM |");
    expect(c?.context).toBe("table");
    expect(c?.items.map((i) => i.insert)).toEqual(["sales", "customers", '"월별 매출"']);
    expect(labels("SELECT * FROM sales s JOIN cu|")).toEqual(["customers"]);
    expect(labels("SELECT * FROM sales, c|")).toEqual(["customers"]);
  });

  it("puts the pipeline input and CTE names first after FROM", () => {
    expect(labels("WITH top AS (SELECT 1) SELECT * FROM |", { ...source, leading: [{ name: "input", columns: [{ name: "x" }] }] }).slice(0, 3)).toEqual(["top", "input", "sales"]);
  });

  it("offers a table's or alias's columns after a dot", () => {
    const c = at("SELECT s.| FROM sales s JOIN customers AS c ON s.customer_id = c.customer_id");
    expect(c?.context).toBe("member");
    expect(c?.items.map((i) => i.label)).toEqual(["region", "amount", "customer_id"]);
    expect(c?.items[0].detail).toBe("VARCHAR");
    expect(labels("SELECT c.고| FROM sales s JOIN customers AS c ON true")).toEqual(["고객명"]);
    expect(at("SELECT c.o| FROM customers c")?.items[0].insert).toBe('"order"');
    expect(labels('SELECT "월별 매출".| FROM "월별 매출"')).toEqual(["월"]);
    expect(labels("SELECT sales.am| FROM sales")).toEqual(["amount"]);
    expect(at("SELECT x.| FROM sales")).toBeNull();
  });

  it("offers the statement's columns, then keywords and functions", () => {
    const c = at("SELECT |\nFROM sales s JOIN customers c ON true");
    expect(c?.context).toBe("general");
    const items = c!.items.map((i) => i.label);
    expect(items.slice(0, 5)).toEqual(["region", "amount", "customer_id", "고객명", "order"]);
    expect(c!.items.find((i) => i.label === "customer_id")?.detail).toBe("sales, customers");
    expect(items).not.toContain("_rid");
    expect(labels("SELECT su| FROM sales")).toEqual(["sum"]);
    expect(at("SELECT su| FROM sales")?.items[0].insert).toBe("sum(");
    expect(labels("SELECT row_| FROM sales")).toEqual(["row_number"]);
    expect(labels("SELECT * FROM sales GR|")).toEqual(["GROUP"]);
    expect(labels("SELECT re| FROM sales")).toEqual(["region"]);
  });

  it("replaces the whole word around the cursor, case-insensitively", () => {
    const c = at("SELECT RE|gion FROM sales");
    expect(c).toMatchObject({ from: 7, to: 13, prefix: "RE" });
    expect(c?.items.map((i) => i.label)).toContain("region");
  });

  it("suggests nothing inside strings, comments and quoted names", () => {
    expect(at("SELECT 'sa|' FROM sales")).toBeNull();
    expect(at("SELECT 1 -- FROM sa|")).toBeNull();
    expect(at("SELECT /* FROM sa| */ 1")).toBeNull();
    expect(at('SELECT "reg| FROM sales')).toBeNull();
    expect(at("SELECT 12|")).toBeNull();
  });

  it("reads tables, aliases and CTE names from a statement", () => {
    const names = statementNames(tokenize("WITH a AS (SELECT 1), b AS (SELECT 2) SELECT * FROM sales AS s, customers c LEFT JOIN \"월별 매출\" m ON true WHERE x IN (SELECT 1 FROM a)"));
    expect(names.ctes).toEqual(["a", "b"]);
    expect(names.referenced).toEqual(["sales", "customers", "월별 매출", "a"]);
    expect(names.aliases.get("s")).toBe("sales");
    expect(names.aliases.get("c")).toBe("customers");
    expect(names.aliases.get("m")).toBe("월별 매출");
    expect(names.aliases.has("where")).toBe(false);
  });

  it("tokenizes doubled quotes inside strings and names", () => {
    expect(tokenize(`'it''s' "a""b"`).filter((t) => t.kind !== "space").map((t) => [t.kind, t.open])).toEqual([["string", false], ["quoted", false]]);
  });

  it("quotes names only when needed", () => {
    expect(quoteName("amount")).toBe("amount");
    expect(quoteName("고객명")).toBe("고객명");
    expect(quoteName("order")).toBe('"order"');
    expect(quoteName("1st")).toBe('"1st"');
    expect(quoteName('a"b')).toBe('"a""b"');
  });
});

describe("sql editor helpers", () => {
  it("finds the line a DuckDB error points at", () => {
    expect(errorLine('Parser Error: syntax error at or near "FORM"\n\nLINE 2: FORM sales\n        ^')).toBe(2);
    expect(errorLine("Binder Error: column not found")).toBeNull();
    expect(lineRange("a\nbc\nd", 2)).toEqual([2, 4]);
    expect(lineRange("a", 3)).toBeNull();
  });

  it("keeps the 20 most recent distinct statements, newest first", () => {
    let h: string[] = [];
    for (let i = 0; i < 25; i++) h = pushHistory(h, `SELECT ${i}`);
    expect(h.length).toBe(20);
    expect(h[0]).toBe("SELECT 24");
    h = pushHistory(h, " SELECT 10 ");
    expect(h[0]).toBe("SELECT 10");
    expect(h.filter((x) => x === "SELECT 10").length).toBe(1);
    expect(pushHistory(h, "  ")).toBe(h);
  });
});
