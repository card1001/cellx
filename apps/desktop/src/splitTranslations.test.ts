import { describe, expect, it } from "vitest";
import { DICTIONARIES, splitDictionaries } from "../splitTranslations";
import source from "./i18n.ts?raw";
import { LOCALES, translateText } from "./i18n";

describe("splitting the translations in a build", () => {
  const split = splitDictionaries(source);

  it("moves every dictionary whole", () => {
    expect(Object.values(DICTIONARIES)).toEqual(LOCALES.filter((l) => l !== "ko-KR"));
    for (const [name, locale] of Object.entries(DICTIONARIES)) {
      const entries = Object.entries(split.dictionaries[name]);
      expect(entries.length).toBeGreaterThan(2000);
      const wrong = entries.filter(([key, text]) => translateText(locale as "en-US", key) !== text);
      expect(wrong).toEqual([]);
    }
  });

  it("leaves none in the code", () => {
    expect(split.code).not.toContain("Object.assign(english");
    expect(split.code).toContain("const english: Record<string, string> = {};");
    expect(split.code.length).toBeLessThan(12_000);
  });

  it("refuses a translation it cannot move", () => {
    expect(() => splitDictionaries('Object.assign(english, { "가": other });')).toThrow();
    expect(() => splitDictionaries("Object.assign(english, more);")).toThrow();
  });
});
