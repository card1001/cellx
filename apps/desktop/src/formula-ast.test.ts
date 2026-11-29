import { describe, expect, it } from "vitest";
import { parseFormulaAst, tokenizeFormula, type FormulaAst } from "./formula-ast";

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

describe("formula AST follows Excel precedence", () => {
  const shape = (ast: FormulaAst): string => {
    switch (ast.type) {
      case "binary": return `(${shape(ast.left)}${ast.operator}${shape(ast.right)})`;
      case "unary": return ast.operator === "postfix%" ? `(${shape(ast.operand)}%)` : `(${ast.operator}${shape(ast.operand)})`;
      case "group": return shape(ast.expression);
      case "call": return `${ast.name}(${ast.args.map(shape).join(",")})`;
      case "omitted": return "_";
      default: return ast.value;
    }
  };
  const parse = (text: string) => {
    const parsed = parseFormulaAst(text);
    if (!parsed.ok) throw new Error(parsed.error.message);
    return shape(parsed.ast);
  };
  it("binds negation tighter than ^, so =-2^2 is 4", () => {
    expect(parse("=-2^2")).toBe("((-2)^2)");
  });
  it("evaluates ^ from left to right", () => {
    expect(parse("=2^3^2")).toBe("((2^3)^2)");
  });
  it("binds % tighter than ^ and the range operator tightest", () => {
    expect(parse("=2^50%")).toBe("(2^(50%))");
    expect(parse("=-A1:A3")).toBe("(-(A1:A3))");
  });
  it("reads error literals", () => {
    expect(parse("=IFERROR(#N/A,#div/0!)")).toBe("IFERROR(#N/A,#DIV/0!)");
  });
});
