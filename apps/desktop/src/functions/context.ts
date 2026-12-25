// 수식 글에서 함수 호출과 인수의 위치를 찾는다. 문자열, 따옴표 친 시트 이름, 배열 상수,
// 구조적 참조 안의 쉼표·괄호는 인수를 나누지 않는다.

export interface Call {
  /** 대문자 함수 이름. */
  name: string;
  nameStart: number;
  /** `(`의 위치. */
  open: number;
  /** `)`의 위치, 아직 닫지 않았으면 글의 끝. */
  close: number;
  closed: boolean;
  args: { start: number; end: number }[];
}

const NAME = /[\p{L}\p{N}_.]/u;

export function parseCalls(text: string): Call[] {
  if (!text.startsWith("=")) return [];
  const calls: Call[] = [];
  /** null: 함수가 아닌 괄호와 배열 상수. */
  const stack: ({ call: Call; from: number } | null)[] = [];
  const n = text.length;
  for (let i = 1; i < n; i++) {
    const ch = text[i];
    if (ch === '"' || ch === "'") {
      for (i++; i < n; i++) {
        if (text[i] !== ch) continue;
        if (text[i + 1] === ch) i++;
        else break;
      }
    } else if (ch === "[") {
      for (let depth = 0; i < n; i++) {
        if (text[i] === "'") i++;
        else if (text[i] === "[") depth++;
        else if (text[i] === "]" && --depth === 0) break;
      }
    } else if (ch === "(") {
      let s = i;
      while (s > 1 && NAME.test(text[s - 1])) s--;
      const name = text.slice(s, i);
      if (/^[\p{L}_]/u.test(name)) {
        const call: Call = { name: name.toUpperCase(), nameStart: s, open: i, close: n, closed: false, args: [] };
        calls.push(call);
        stack.push({ call, from: i + 1 });
      } else stack.push(null);
    } else if (ch === "{") {
      stack.push(null);
    } else if (ch === "}") {
      stack.pop();
    } else if (ch === ",") {
      const top = stack[stack.length - 1];
      if (top) {
        top.call.args.push({ start: top.from, end: i });
        top.from = i + 1;
      }
    } else if (ch === ")") {
      const top = stack.pop();
      if (top) {
        top.call.args.push({ start: top.from, end: i });
        top.call.close = i;
        top.call.closed = true;
      }
    }
  }
  for (const frame of stack) if (frame) frame.call.args.push({ start: frame.from, end: n });
  return calls;
}

/** 캐럿을 괄호 안에 둔 가장 안쪽 함수와 현재 인수. */
export function callAt(text: string, caret: number): { call: Call; arg: number } | null {
  let found: Call | null = null;
  for (const c of parseCalls(text)) if (caret > c.open && caret <= c.close) found = c;
  if (!found) return null;
  const arg = found.args.findIndex((a) => caret <= a.end);
  return { call: found, arg: arg < 0 ? found.args.length - 1 : arg };
}

/** Ctrl+A: 캐럿 바로 앞이 `NAME` 또는 `NAME(`이면 그 이름의 범위. */
export function nameBeforeCaret(text: string, caret: number): { name: string; start: number; end: number } | null {
  if (!text.startsWith("=")) return null;
  const m = /([\p{L}_][\p{L}\p{N}_.]*)(\(\)?)?$/u.exec(text.slice(0, caret));
  if (!m) return null;
  const start = caret - m[0].length;
  if (!/[=(,+\-*/^&<>:;\s]/.test(text[start - 1] ?? "")) return null;
  // `NAME(|)`처럼 이미 닫힌 빈 괄호는 함께 바꾼다.
  let end = caret;
  if (m[2] === "(" && text[caret] === ")") end++;
  return { name: m[1].toUpperCase(), start, end };
}

/** 인수 글들로 호출을 만든다. 뒤의 빈 선택 인수는 버린다. */
export function buildCall(name: string, values: string[], required: number): string {
  let n = values.length;
  while (n > required && !values[n - 1].trim()) n--;
  return `${name}(${values.slice(0, n).join(",")})`;
}
