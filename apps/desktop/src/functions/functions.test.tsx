import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { FunctionArgs, pickInto } from "../components/FunctionArgs";
import { searchFunctions } from "../components/InsertFunction";
import { CATALOG, lookupFunction, signatureParts } from "./catalog";
import { buildCall, callAt, nameBeforeCaret } from "./context";
import { argDescription, parseTexts } from "./store";
import ko from "./text/ko.txt?raw";
import en from "./text/en.txt?raw";
import ja from "./text/ja.txt?raw";
import zhCN from "./text/zh-CN.txt?raw";
import zhTW from "./text/zh-TW.txt?raw";

/** `|`가 캐럿인 수식에서 (함수, 인수 번호, 인수 글). */
function at(marked: string) {
  const caret = marked.indexOf("|");
  const text = marked.slice(0, caret) + marked.slice(caret + 1);
  const found = callAt(text, caret);
  if (!found) return null;
  const a = found.call.args[found.arg];
  return [found.call.name, found.arg, text.slice(a.start, a.end)];
}

describe("수식 속 함수와 인수", () => {
  it("follows nested functions and the caret", () => {
    expect(at("=SUM(1,IF(A1>0,|2,3),4)")).toEqual(["IF", 1, "2"]);
    expect(at("=SUM(1,IF(A1>0,2,3),|4)")).toEqual(["SUM", 2, "4"]);
    expect(at("=SUM(|")).toEqual(["SUM", 0, ""]);
    expect(at("=SUM(1)|")).toBeNull();
    expect(at("=1+|2")).toBeNull();
    expect(at("SUM(|1)")).toBeNull();
  });
  it("skips strings, array constants, quoted sheet names, references and plain parentheses", () => {
    expect(at('=IF(A1="a,)(",|1)')).toEqual(["IF", 1, "1"]);
    expect(at("=SUM({1,2;3,4},|5)")).toEqual(["SUM", 1, "5"]);
    expect(at("=SUM('a,b)(''c'!A1,|2)")).toEqual(["SUM", 1, "2"]);
    expect(at("=SUM(표[[#This Row],[a'],b]],|2)")).toEqual(["SUM", 1, "2"]);
    expect(at("=SUM((A1,B2)|,3)")).toEqual(["SUM", 0, "(A1,B2)"]);
  });
  it("finds the name Ctrl+A follows", () => {
    expect(nameBeforeCaret("=vlookup(", 9)).toEqual({ name: "VLOOKUP", start: 1, end: 9 });
    expect(nameBeforeCaret("=1+SUM", 6)).toEqual({ name: "SUM", start: 3, end: 6 });
    expect(nameBeforeCaret("=SUM()", 5)).toEqual({ name: "SUM", start: 1, end: 6 });
    expect(nameBeforeCaret("=SUM(1,", 7)).toBeNull();
  });
  it("drops trailing empty optional arguments only", () => {
    expect(buildCall("IF", ["A1", "", ""], 2)).toBe("IF(A1,)");
    expect(buildCall("OFFSET", ["A1", "1", "", "2", ""], 3)).toBe("OFFSET(A1,1,,2)");
    expect(buildCall("NOW", [], 0)).toBe("NOW()");
  });
});

describe("함수 목록", () => {
  it("writes optional and repeated arguments", () => {
    const line = (name: string, current = 0) => signatureParts(lookupFunction(name)!, current).map((p) => p.text).join(", ");
    expect(line("VLOOKUP")).toBe("lookup_value, table_array, col_index_num, [range_lookup]");
    expect(line("SUM")).toBe("number1, [number2], …");
    expect(line("sumifs", 3)).toBe("sum_range, criteria_range1, criteria1, [criteria_range2], [criteria2], …");
    expect(line("SUM", 30)).toBe("number1, [number2], [number3], …, [number29], [number30], [number31], …");
  });
  it("describes the same functions and arguments in every language", () => {
    const keys = (raw: string) => raw.trim().split("\n").map((l) => l.slice(0, l.indexOf("|")));
    for (const raw of [en, ja, zhCN, zhTW]) expect(keys(raw)).toEqual(keys(ko));
    const texts = parseTexts(ko);
    const names = new Set([...CATALOG.values()].flatMap((f) => f.args.flatMap((a) => [a.name, a.name.replace(/\d+$/, "")])));
    expect(Object.keys(texts.fn).filter((n) => !CATALOG.has(n))).toEqual([]);
    expect(Object.keys(texts.arg).filter((k) => !names.has(k.split(".").pop()!))).toEqual([]);
    expect(Object.keys(texts.fn).length).toBeGreaterThanOrEqual(150);
    expect(argDescription(texts, "SUMIFS", "sum_range")).toBe("더할 범위");
    expect(argDescription(texts, "SUM", "number2")).not.toBe("");
  });
  it("searches by name and by words of the description", () => {
    const all = [...CATALOG.values()];
    const texts = parseTexts(ko);
    expect(searchFunctions(all, texts, "sum")[0].name).toBe("SUM");
    expect(searchFunctions(all, texts, "중복 값").map((f) => f.name)).toContain("UNIQUE");
  });
});

describe("함수 인수 창", () => {
  it("puts a picked range into a field", () => {
    const a1 = { r: 1, c: 1 };
    const first = pickInto("", 0, 0, null, a1, a1, null);
    expect(first.value).toBe("A1");
    expect(pickInto(first.value, 2, 2, first.point, a1, { r: 3, c: 1 }, null).value).toBe("A1:A3");
    expect(pickInto("1+", 2, 2, null, a1, a1, "Sheet 2").value).toBe("1+'Sheet 2'!A1");
    expect(pickInto("abc", 3, 3, null, a1, a1, null).value).toBe("A1");
    expect(pickInto("SUM(B2)", 4, 6, null, a1, a1, null).value).toBe("SUM(A1)");
  });

  it("shows a field per argument with the required ones marked", () => {
    const html = renderToStaticMarkup(
      <FunctionArgs
        locale="ko-KR"
        target={{ spec: lookupFunction("VLOOKUP")!, before: "=", after: "", values: ["A1"] }}
        preview={async () => ({ kind: "skipped" })}
        onDone={() => {}}
      />,
    );
    expect(html.match(/<input/g)).toHaveLength(4);
    expect(html.match(/class="required"/g)).toHaveLength(3);
    expect(html).toContain("[range_lookup]");
  });
});
