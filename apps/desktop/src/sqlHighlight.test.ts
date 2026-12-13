import { describe, expect, it } from "vitest";
import { highlightLines } from "./sqlHighlight";

const span = (kind: string, text: string) => `<span class="sql-hl-${kind}">${text}</span>`;

describe("highlightLines", () => {
  it("colours keywords, names, numbers and strings", () => {
    expect(highlightLines(`select "a b", x from t where y = 'z' and n > 1.5`)).toEqual([
      `${span("keyword", "select")} ${span("name", '"a b"')}, ${span("name", "x")} ${span("keyword", "from")} ${span("name", "t")} ` +
        `${span("keyword", "where")} ${span("name", "y")} = ${span("string", "'z'")} ${span("keyword", "and")} ${span("name", "n")} &gt; ${span("number", "1.5")}`,
    ]);
  });

  it("colours a comment or string on each of its lines", () => {
    expect(highlightLines("/* a\nb */ 'c\nd'")).toEqual([
      span("comment", "/* a"),
      `${span("comment", "b */")} ${span("string", "'c")}`,
      span("string", "d'"),
    ]);
  });

  it("keeps empty lines and escapes markup", () => {
    expect(highlightLines("<b>&\n\n")).toEqual([`&lt;${span("name", "b")}&gt;&amp;`, "", ""]);
    expect(highlightLines("")).toEqual([""]);
  });
});
