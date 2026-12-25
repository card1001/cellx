// 엔진이 지원하는 함수의 이름·인수·분류. 원본은 catalog.txt 하나이고, Rust 테스트가
// 엔진의 함수 목록·인수 수와 맞는지 검사한다(crates/cellx-core/src/funcargs.rs).
import raw from "./catalog.txt?raw";

export interface Arg {
  name: string;
  optional: boolean;
}

export interface FunctionSpec {
  name: string;
  category: string;
  args: Arg[];
  /** 끝에서 되풀이되는 인수 묶음의 크기(0: 없음). */
  repeat: number;
}

export function parseCatalog(text: string): Map<string, FunctionSpec> {
  const out = new Map<string, FunctionSpec>();
  let category = "";
  for (const line of text.split(/\r?\n/)) {
    if (!line || line.startsWith("#")) continue;
    if (line.startsWith("[")) {
      category = line.slice(1, -1);
      continue;
    }
    const space = line.indexOf(" ");
    const name = space < 0 ? line : line.slice(0, space);
    const args: Arg[] = [];
    let repeat = 0;
    let depth = 0;
    let group = 0;
    for (const part of space < 0 ? [] : line.slice(space + 1).split(",")) {
      if (part.startsWith("[")) {
        depth++;
        group = 0;
      }
      group++;
      args.push({ name: part.replace(/[[\]…]/g, ""), optional: depth > 0 });
      if (part.endsWith("…")) repeat = part.endsWith("]…") ? group : 1;
      if (part.replace(/…$/, "").endsWith("]")) depth--;
    }
    out.set(name, { name, category, args, repeat });
  }
  return out;
}

export const CATALOG = parseCatalog(raw);

export const CATEGORIES: [string, string][] = [
  ["financial", "재무"],
  ["logical", "논리"],
  ["text", "텍스트"],
  ["date", "날짜 및 시간"],
  ["lookup", "찾기/참조"],
  ["math", "수학/삼각"],
  ["statistical", "통계"],
  ["engineering", "공학"],
  ["information", "정보"],
  ["database", "데이터베이스"],
  ["data", "데이터 시트"],
];

export const lookupFunction = (name: string): FunctionSpec | undefined =>
  CATALOG.get(name.toUpperCase().replace(/^_XLFN\./, "").replace(/^_XLWS\./, ""));

/** `number2` + 3 → `number5`. */
const bump = (name: string, by: number) => name.replace(/\d+$/, (d) => String(Number(d) + by));

/** 인수 `count`개를 담을 만큼 되풀이 묶음을 펼친 인수 목록. */
export function expandArgs(spec: FunctionSpec, count: number): Arg[] {
  const out = [...spec.args];
  if (!spec.repeat) return out;
  const group = spec.args.slice(-spec.repeat);
  for (let k = 1; out.length < count; k++) out.push(...group.map((a) => ({ name: bump(a.name, k), optional: true })));
  return out;
}

/** 도움말 한 줄의 인수들: 선택 인수는 대괄호, 되풀이는 끝의 '…'. */
export function signatureParts(spec: FunctionSpec, current: number): { text: string; index: number | null }[] {
  const args = expandArgs(spec, current + 1);
  const parts: { text: string; index: number | null }[] = args.map((a, i) => ({
    text: a.optional ? `[${a.name}]` : a.name,
    index: i,
  }));
  if (spec.repeat) parts.push({ text: "…", index: null });
  // 아주 긴 되풀이는 현재 인수 앞을 줄여 보인다.
  if (current > 8 && spec.repeat) return [...parts.slice(0, 3), { text: "…", index: null }, ...parts.slice(current - 2)];
  return parts;
}
