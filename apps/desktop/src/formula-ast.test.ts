import { describe, expect, it } from "vitest";
import { parseFormulaAst, tokenizeFormula } from "./formula-ast";

describe("formula tokenizer", () => {
  it("keeps escaped quotes inside a string", () => {
    const tokens = tokenizeFormula('=IF(A1="say ""yes""",SUM(B1:B4),0)');
    expect(tokens.filter((t) => t.kind === "string").map((t) => t.value)).toEqual(['"say ""yes"""']);
  });
  it("recognizes structured and sheet-qualified references", () => {
    const tokens = tokenizeFormula("=SUM(Sales[Net], 'North Zone'!$B$4)");
    expect(tokens.filter((t) => t.kind === "reference").map((t) => t.value)).toEqual(["Sales[Net]", "'North Zone'!$B$4"]);
  });
});

describe("formula AST", () => {
  it("uses Excel-like operator precedence", () => {
    const parsed = parseFormulaAst("=1+2*3");
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) return;
    expect(parsed.ast.type).toBe("binary");
    if (parsed.ast.type !== "binary") return;
    expect(parsed.ast.operator).toBe("+");
    expect(parsed.ast.right.type).toBe("binary");
  });
  it("builds nested function calls and ranges", () => {
    const parsed = parseFormulaAst("=ROUND(SUM(A1:A3),2)");
    expect(parsed.ok).toBe(true);
    if (!parsed.ok || parsed.ast.type !== "call") return;
    expect(parsed.ast.name).toBe("ROUND");
    expect(parsed.ast.args[0].type).toBe("call");
  });
  it("reports unterminated strings and parentheses with source offsets", () => {
    const string = parseFormulaAst('="unfinished');
    expect(string.ok).toBe(false);
    if (!string.ok) expect(string.error.offset).toBe(1);
    const paren = parseFormulaAst("=SUM(A1");
    expect(paren.ok).toBe(false);
  });
  it("accepts unary, exponent and percentage expressions", () => {
    expect(parseFormulaAst("=-2^2+50%").ok).toBe(true);
  });
});

describe("formula AST compatibility cases", () => {
  it("recognizes boolean literals and omitted function arguments", () => {
    const parsed = parseFormulaAst("=IF(A1=TRUE,,0)");
    expect(parsed.ok).toBe(true);
    if (!parsed.ok || parsed.ast.type !== "call") return;
    expect(parsed.ast.args[0].type).toBe("binary");
    expect(parsed.ast.args[1].type).toBe("omitted");
    expect(parsed.ast.args[2].type).toBe("number");
  });
  it("keeps source offsets relative to the original formula", () => {
    const tokens = tokenizeFormula("=A1 + B2");
    expect(tokens[0]).toMatchObject({ value: "A1", start: 1, end: 3 });
    expect(tokens[2]).toMatchObject({ value: "B2", start: 6, end: 8 });
  });
});
