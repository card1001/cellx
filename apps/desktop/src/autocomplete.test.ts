import { describe, expect, it } from "vitest";
import { accepted, complete, isTyping, suggest } from "./autocomplete";
import { corrections, DEFAULT_LIST, loadTyping, withEntry } from "./autocorrect";

const column = ["Apple", "Apricot", "Seoul Station", "서울특별시", "12 Main St"];

describe("cell AutoComplete", () => {
  it("suggests only the one entry that starts with what is typed", () => {
    expect(suggest(column, "ap")).toBeNull();
    expect(suggest(column, "app")).toBe("Apple");
    expect(suggest(column, "apple")).toBe("Apple");
    expect(suggest(column, "Apple")).toBeNull();
    expect(suggest(column, "x")).toBeNull();
  });

  it("leaves formulas, numbers and dates alone", () => {
    for (const typed of ["", "=Se", "12", "1,200", "2024-01-", "Se\n"]) expect(suggest(column, typed)).toBeNull();
    expect(suggest(column, "12 M")).toBe("12 Main St");
  });

  it("adds the rest of the entry and writes the entry in its own case", () => {
    const s = complete(column, "seo", false);
    expect(s.text).toBe("seoul Station");
    expect(accepted(s)).toBe("Seoul Station");
    // Once the text changes, the suggestion is gone.
    expect(accepted({ ...s, text: "seo" })).toBe("seo");
    expect(complete(column, "zz", false)).toEqual({ text: "zz", complete: undefined });
  });

  it("never changes the editor while an IME composes, or after a letter it composes", () => {
    for (const [typed, composing] of [["서", true], ["서", false], ["서ㅇ", false], ["seo", true]] as const) {
      const s = complete([...column, "서ㅇ!"].slice(0, typed === "서ㅇ" ? 6 : 5), typed, composing);
      expect(s.text).toBe(typed);
      expect(s.complete?.shown).toBe(typed);
    }
    expect(accepted(complete(column, "서울", true))).toBe("서울특별시");
    // A space ends the syllable: the rest can be added.
    expect(complete(["서울 특별시"], "서울 ", false).text).toBe("서울 특별시");
  });

  it("takes only typing at the end as a reason to suggest", () => {
    expect(isTyping("se", "seo", 3, "insertText")).toBe(true);
    expect(isTyping("ㅅ", "서", 1, "insertCompositionText")).toBe(true);
    expect(isTyping("seo", "seo", 3, "deleteContentBackward")).toBe(false);
    expect(isTyping("seoul", "seo", 3, "deleteContentBackward")).toBe(false);
    expect(isTyping("se", "sxe", 2, "insertText")).toBe(false);
    expect(isTyping("", "seo", 3, "insertFromPaste")).toBe(false);
  });
});

describe("AutoCorrect settings", () => {
  it("edits the replace list", () => {
    expect(loadTyping().list).toEqual(DEFAULT_LIST);
    expect(withEntry([["a", "b"]], "A", "c")).toEqual([["A", "c"]]);
    expect(withEntry([["a", "b"]], "a", "")).toEqual([]);
  });

  it("asks the core for nothing when every switch is off", () => {
    const off = { ...loadTyping(), replace: false, two_caps: false, links: false };
    expect(corrections(off)).toBeNull();
    expect(corrections({ ...off, links: true })).toEqual({ replace: false, list: DEFAULT_LIST, two_caps: false, links: true });
  });
});
