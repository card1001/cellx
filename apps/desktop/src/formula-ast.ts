/**
 * Formula tokenizer and Pratt parser used by the editor for structural
 * inspection. This deliberately does not evaluate formulas: calculation
 * remains the responsibility of IronCalc and the data-sheet bridge.
 */
export type FormulaTokenKind =
  | "number" | "string" | "boolean" | "error" | "identifier" | "reference"
  | "operator" | "left-paren" | "right-paren" | "separator" | "eof";

export interface FormulaToken {
  kind: FormulaTokenKind;
  value: string;
  start: number;
  end: number;
}

export type FormulaAst =
  | { type: "number" | "string" | "boolean" | "error" | "identifier" | "reference"; value: string; start: number; end: number }
  | { type: "omitted"; start: number; end: number }
  | { type: "unary"; operator: string; operand: FormulaAst; start: number; end: number }
  | { type: "binary"; operator: string; left: FormulaAst; right: FormulaAst; start: number; end: number }
  | { type: "call"; name: string; args: FormulaAst[]; start: number; end: number }
  | { type: "group"; expression: FormulaAst; start: number; end: number };

export interface FormulaParseError {
  message: string;
  offset: number;
}

export type FormulaParseResult =
  | { ok: true; ast: FormulaAst; tokens: FormulaToken[] }
  | { ok: false; error: FormulaParseError; tokens: FormulaToken[] };

const OPERATORS = ["<=", ">=", "<>", "+", "-", "*", "/", "^", "&", "=", "<", ">", ":", "%"];

function isLetter(ch: string): boolean {
  return /[A-Za-z_\\]/.test(ch);
}
function isWord(ch: string): boolean {
  return /[A-Za-z0-9_.\\]/.test(ch);
}

/** Tokenizes Excel-like formula text while respecting escaped string quotes. */
export function tokenizeFormula(input: string): FormulaToken[] {
  const text = input.startsWith("=") ? input.slice(1) : input;
  const offset = input.startsWith("=") ? 1 : 0;
  const out: FormulaToken[] = [];
  let i = 0;
  const push = (kind: FormulaTokenKind, start: number, end: number) =>
    out.push({ kind, value: input.slice(start + offset, end + offset), start: start + offset, end: end + offset });

  while (i < text.length) {
    const ch = text[i];
    if (/\s/.test(ch)) { i++; continue; }
    const start = i;
    if (ch === '"') {
      i++;
      let closed = false;
      while (i < text.length) {
        if (text[i] === '"') {
          if (text[i + 1] === '"') { i += 2; continue; }
          i++; closed = true; break;
        }
        i++;
      }
      if (!closed) throw { message: "닫히지 않은 문자열입니다.", offset: start + offset } satisfies FormulaParseError;
      push("string", start, i);
      continue;
    }
    if (ch === "#") {
      const m = /^#(?:NULL!|DIV\/0!|VALUE!|REF!|NAME\?|NUM!|N\/A|GETTING_DATA|SPILL!|CALC!)/i.exec(text.slice(i));
      if (!m) throw { message: "잘못된 오류 값입니다.", offset: start + offset } satisfies FormulaParseError;
      i += m[0].length;
      push("error", start, i);
      continue;
    }
    if (ch === "[") {
      let depth = 0;
      while (i < text.length) {
        if (text[i] === "[") depth++;
        if (text[i] === "]") depth--;
        i++;
        if (depth === 0) break;
      }
      if (depth !== 0) throw { message: "구조화 참조의 대괄호가 닫히지 않았습니다.", offset: start + offset } satisfies FormulaParseError;
      push("reference", start, i);
      continue;
    }
    if (ch === "'") {
      i++;
      let closed = false;
      while (i < text.length) {
        if (text[i] === "'") {
          if (text[i + 1] === "'") { i += 2; continue; }
          i++; closed = true; break;
        }
        i++;
      }
      if (!closed) throw { message: "시트 이름의 따옴표가 닫히지 않았습니다.", offset: start + offset } satisfies FormulaParseError;
      if (text[i] === "!") {
        i++;
        while (i < text.length && /[A-Za-z0-9_$:.]/.test(text[i])) i++;
      }
      push("reference", start, i);
      continue;
    }
    if (/[0-9.]/.test(ch) && (/[0-9]/.test(ch) || /[0-9]/.test(text[i + 1] ?? ""))) {
      const m = /^(?:\d+(?:\.\d*)?|\.\d+)(?:[Ee][+-]?\d+)?/.exec(text.slice(i));
      if (!m) throw { message: "잘못된 숫자입니다.", offset: start + offset } satisfies FormulaParseError;
      i += m[0].length;
      push("number", start, i);
      continue;
    }
    if (isLetter(ch) || ch === "$") {
      i++;
      while (i < text.length && (isWord(text[i]) || text[i] === "$")) i++;
      if (text[i] === "[") {
        let depth = 0;
        while (i < text.length) {
          if (text[i] === "[") depth++;
          if (text[i] === "]") depth--;
          i++;
          if (depth === 0) break;
        }
        if (depth !== 0) throw { message: "구조화 참조의 대괄호가 닫히지 않았습니다.", offset: start + offset } satisfies FormulaParseError;
        push("reference", start, i);
      } else if (text[i] === "!") {
        i++;
        while (i < text.length && /[A-Za-z0-9_$:.]/.test(text[i])) i++;
        push("reference", start, i);
      } else {
        const word = text.slice(start, i);
        const upper = word.toUpperCase();
        const kind = upper === "TRUE" || upper === "FALSE"
          ? "boolean"
          : text[i] === "("
            ? "identifier"
            : /^(?:\$?[A-Za-z]{1,3}\$?\d+|\$?[A-Za-z]{1,3}|\$?\d+)$/.test(word)
              ? "reference"
              : "identifier";
        push(kind, start, i);
      }
      continue;
    }
    if (ch === "(") { i++; push("left-paren", start, i); continue; }
    if (ch === ")") { i++; push("right-paren", start, i); continue; }
    if (ch === "," || ch === ";") { i++; push("separator", start, i); continue; }
    const op = OPERATORS.find((candidate) => text.startsWith(candidate, i));
    if (op) { i += op.length; push("operator", start, i); continue; }
    throw { message: `지원하지 않는 문자입니다: ${ch}`, offset: start + offset } satisfies FormulaParseError;
  }
  out.push({ kind: "eof", value: "", start: input.length, end: input.length });
  return out;
}

// Excel's order, loosest first: comparison, &, + -, * /, ^, then % (postfix),
// negation (prefix) and the range operator. Every binary operator, ^ included,
// is left-associative, so =2^3^2 is 64 and =-2^2 is 4.
const PRECEDENCE: Record<string, number> = {
  "=": 1, "<>": 1, "<": 1, ">": 1, "<=": 1, ">=": 1,
  "&": 2, "+": 3, "-": 3, "*": 4, "/": 4, "^": 5, ":": 7,
};
const NEGATION = 6;

class Parser {
  private index = 0;
  constructor(private readonly tokens: FormulaToken[]) {}
  private get current(): FormulaToken { return this.tokens[this.index]; }
  private take(): FormulaToken { return this.tokens[this.index++]; }
  private is(kind: FormulaTokenKind): boolean { return this.current.kind === kind; }
  private fail(message: string): never { throw { message, offset: this.current.start } satisfies FormulaParseError; }

  parse(): FormulaAst {
    const ast = this.expression(0);
    if (!this.is("eof")) this.fail("수식 끝에 예상하지 못한 토큰이 있습니다.");
    return ast;
  }

  private expression(min: number): FormulaAst {
    let left = this.prefix();
    while (this.is("operator")) {
      if (this.current.value === "%") {
        const op = this.take();
        left = { type: "unary", operator: "postfix%", operand: left, start: left.start, end: op.end };
        continue;
      }
      const op = this.current.value;
      const precedence = PRECEDENCE[op];
      if (precedence === undefined || precedence < min) break;
      this.take();
      const right = this.expression(precedence + 1);
      left = { type: "binary", operator: op, left, right, start: left.start, end: right.end };
    }
    return left;
  }

  private prefix(): FormulaAst {
    const token = this.take();
    if (token.kind === "operator" && (token.value === "+" || token.value === "-")) {
      const operand = this.expression(NEGATION + 1);
      return { type: "unary", operator: token.value, operand, start: token.start, end: operand.end };
    }
    if (token.kind === "number") return { type: "number", value: token.value, start: token.start, end: token.end };
    if (token.kind === "string") return { type: "string", value: token.value, start: token.start, end: token.end };
    if (token.kind === "error") return { type: "error", value: token.value.toUpperCase(), start: token.start, end: token.end };
    if (token.kind === "boolean") return { type: "boolean", value: token.value.toUpperCase(), start: token.start, end: token.end };
    if (token.kind === "reference") return { type: "reference", value: token.value, start: token.start, end: token.end };
    if (token.kind === "identifier") {
      if (!this.is("left-paren")) return { type: "identifier", value: token.value, start: token.start, end: token.end };
      this.take();
      const args: FormulaAst[] = [];
      if (!this.is("right-paren")) {
        while (true) {
          if (this.is("separator")) {
            args.push({ type: "omitted", start: this.current.start, end: this.current.start });
            this.take();
            if (this.is("right-paren")) {
              args.push({ type: "omitted", start: this.current.start, end: this.current.start });
              break;
            }
            continue;
          }
          args.push(this.expression(0));
          if (!this.is("separator")) break;
          this.take();
          if (this.is("right-paren")) {
            args.push({ type: "omitted", start: this.current.start, end: this.current.start });
            break;
          }
        }
      }
      if (!this.is("right-paren")) this.fail("함수 인수 또는 괄호가 닫히지 않았습니다.");
      const close = this.take();
      return { type: "call", name: token.value.toUpperCase(), args, start: token.start, end: close.end };
    }
    if (token.kind === "left-paren") {
      const expression = this.expression(0);
      if (!this.is("right-paren")) this.fail("닫는 괄호가 없습니다.");
      const close = this.take();
      return { type: "group", expression, start: token.start, end: close.end };
    }
    throw { message: "수식에서 값이 필요한 위치입니다.", offset: token.start } satisfies FormulaParseError;
  }
}

/** Parses a formula into a source-positioned AST. It never evaluates the formula. */
export function parseFormulaAst(input: string): FormulaParseResult {
  let tokens: FormulaToken[] = [];
  try {
    tokens = tokenizeFormula(input);
    return { ok: true, ast: new Parser(tokens).parse(), tokens };
  } catch (error) {
    const e = error as FormulaParseError;
    return { ok: false, error: { message: e.message ?? "수식을 해석할 수 없습니다.", offset: e.offset ?? 0 }, tokens };
  }
}
