import { describe, expect, it } from "vitest";
import * as TypeScript from "typescript";
import { DEFAULT_LOCALE, formatLocaleDate, formatLocaleNumber, formatLocaleTime, hasOwnTranslation, normalizeLocale, translate, translateText } from "./i18n";

describe("locale selection", () => {
  it("starts in Korean until the user picks a language", () => {
    expect(DEFAULT_LOCALE).toBe("ko-KR");
  });

  it("maps common browser locales to supported locales", () => {
    expect(normalizeLocale("ko")).toBe("ko-KR");
    expect(normalizeLocale("ja-JP")).toBe("ja-JP");
    expect(normalizeLocale("zh-Hant-TW")).toBe("zh-TW");
    expect(normalizeLocale("zh-SG")).toBe("zh-CN");
    expect(normalizeLocale("fr-FR")).toBe("en-US");
    expect(normalizeLocale(null)).toBe("en-US");
  });

  it("provides translated common application strings", () => {
    expect(translate("ko-KR", "language")).toBe("언어");
    expect(translate("en-US", "cancel")).toBe("Cancel");
    expect(translate("ja-JP", "settings")).toBe("設定");
    expect(translate("zh-CN", "enter")).toBe("输入");
    expect(translate("zh-TW", "insertFunction")).toBe("插入函數");
  });

  it("translates common spreadsheet UI labels in each locale", () => {
    expect(translateText("ko-KR", "파일")).toBe("파일");
    expect(translateText("en-US", "파일")).toBe("File");
    expect(translateText("ja-JP", "파일")).toBe("ファイル");
    expect(translateText("zh-CN", "파일")).toBe("文件");
    expect(translateText("zh-TW", "파일")).toBe("檔案");
  });

  it("translates dynamic messages by their stable prefix", () => {
    expect(translateText("en-US", "저장했습니다: report.xlsx")).toBe("Saved: report.xlsx");
    expect(translateText("ja-JP", "저장했습니다: report.xlsx")).toBe("保存しました: report.xlsx");
    expect(translateText("zh-CN", "내보냈습니다: data.csv")).toBe("已导出： data.csv");
  });

  it("translates CSV import guidance in all supported locales", () => {
    const source = "데이터 시트 이름 (수식에서 이름[열]로 참조합니다)\nCSV 파일은 UTF-8 인코딩이어야 합니다. 날짜 형식은 현재 UI 언어를 따릅니다.";
    expect(translateText("en-US", source)).toContain("UTF-8");
    expect(translateText("ja-JP", source)).toContain("UTF-8");
    expect(translateText("zh-CN", source)).toContain("UTF-8");
    expect(translateText("zh-TW", source)).toContain("UTF-8");
  });

  it("translates additional command labels in all supported locales", () => {
    expect(translateText("en-US", "찾기...")).toBe("Find...");
    expect(translateText("ja-JP", "찾기...")).toBe("検索...");
    expect(translateText("zh-CN", "찾기...")).toBe("查找...");
    expect(translateText("zh-TW", "찾기...")).toBe("尋找...");
    expect(translateText("ja-JP", "선택하여 붙여넣기...")).toBe("形式を選択して貼り付け...");
    expect(translateText("zh-TW", "첫 행 고정")).toBe("凍結頂端列");
  });

  it("falls back to the source text for untranslated labels", () => {
    expect(translateText("en-US", "A user-defined label")).toBe("A user-defined label");
    expect(translateText("ja-JP", "A user-defined label")).toBe("A user-defined label");
  });
});

describe("locale formatting", () => {
  it("formats numbers using the selected locale", () => {
    expect(formatLocaleNumber(1234.5, "en-US")).toBe("1,234.5");
    expect(formatLocaleNumber(1234.5, "zh-CN")).toBe("1,234.5");
  });

  it("formats dates using the selected locale", () => {
    const date = new Date("2026-11-27T00:00:00Z");
    expect(formatLocaleDate(date, "ja-JP", { timeZone: "UTC", year: "numeric", month: "2-digit", day: "2-digit" })).toBe("2026/11/27");
    expect(formatLocaleDate(date, "zh-CN", { timeZone: "UTC", year: "numeric", month: "2-digit", day: "2-digit" })).toBe("2026/11/27");
    expect(formatLocaleDate(date, "zh-TW", { timeZone: "UTC", year: "numeric", month: "2-digit", day: "2-digit" })).toBe("2026/11/27");
  });

  it("formats date and time using the selected locale", () => {
    const date = new Date("2026-11-27T13:05:00Z");
    expect(formatLocaleDate(date, "en-US", { timeZone: "UTC", year: "numeric", month: "2-digit", day: "2-digit" })).toBe("11/27/2026");
    expect(formatLocaleTime(date, "en-US", { timeZone: "UTC", hour: "2-digit", minute: "2-digit", hour12: false })).toBe("13:05");
  });
});


describe("translation coverage", () => {
  // Every tr("…") label in the UI has a translation, so a new label cannot
  // ship in Korean to the other languages. Formula examples and the font
  // preview sample are shown as they are.
  const untranslatable = (key: string) => key.startsWith("=") || key === "가나다 AaBbCc 123";
  // Every source file, as text (Vite reads them at test time).
  const sources = import.meta.glob(["./**/*.ts", "./**/*.tsx", "!./**/*.test.ts", "!./**/*.test.tsx", "!./i18n.ts"], {
    query: "?raw",
    import: "default",
    eager: true,
  }) as Record<string, string>;
  const keys = new Set<string>();
  for (const text of Object.values(sources)) {
    for (const m of text.matchAll(/\btr\(\s*"((?:[^"\\]|\\.)*)"/g)) keys.add(JSON.parse(`"${m[1]}"`));
  }

  it.each(["en-US", "ja-JP", "zh-CN", "zh-TW"] as const)("has every UI label in %s", (locale) => {
    expect(keys.size).toBeGreaterThan(400);
    const missing = [...keys].filter((k) => /[가-힣]/.test(k) && !untranslatable(k) && translateText(locale, k) === k);
    expect(missing).toEqual([]);
  });
  // Japanese and Chinese fall back to English: a label missing from their
  // own dictionary shows in English, so it must be there too.
  it.each(["ja-JP", "zh-CN", "zh-TW"] as const)("has every UI label in %s's own dictionary", (locale) => {
    const missing = [...keys].filter((k) => /[가-힣]/.test(k) && !untranslatable(k) && !hasOwnTranslation(locale, k));
    expect(missing).toEqual([]);
  });
  it("rejects untranslated Korean text in JSX content and user-facing attributes", () => {
    const ts = TypeScript;
    const missing: string[] = [];
    const korean = /[가-힣]/;
    const userFacingAttributes = new Set(["title", "placeholder", "aria-label", "alt", "label", "data-tooltip"]);

    const inspectDisplayExpression = (expression: import("typescript").Expression, source: import("typescript").SourceFile, file: string) => {
      // Only inspect expressions that directly produce displayed text. Do not
      // inspect callbacks, state keys, command identifiers or function arguments.
      if (ts.isCallExpression(expression) && ts.isIdentifier(expression.expression)
        && (expression.expression.text === "tr" || expression.expression.text === "translateText")) return;
      const values: string[] = [];
      if (ts.isStringLiteral(expression) || ts.isNoSubstitutionTemplateLiteral(expression)) {
        values.push(expression.text);
      } else if (ts.isTemplateExpression(expression)) {
        values.push(expression.head.text, ...expression.templateSpans.map((span) => span.literal.text));
      } else if (ts.isConditionalExpression(expression)) {
        inspectDisplayExpression(expression.whenTrue, source, file);
        inspectDisplayExpression(expression.whenFalse, source, file);
        return;
      } else if (ts.isBinaryExpression(expression) && expression.operatorToken.kind === ts.SyntaxKind.PlusToken) {
        inspectDisplayExpression(expression.left, source, file);
        inspectDisplayExpression(expression.right, source, file);
        return;
      }
      for (const value of values) {
        if (korean.test(value) && !untranslatable(value)) {
          const { line } = source.getLineAndCharacterOfPosition(expression.getStart(source));
          missing.push(file + ":" + (line + 1) + ": " + value.trim());
        }
      }
    };

    for (const [file, text] of Object.entries(sources)) {
      if (!file.endsWith(".tsx")) continue;
      const source = ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
      const visit = (node: import("typescript").Node): void => {
        if (ts.isJsxText(node)) {
          const value = node.getText(source).replace(/\s+/g, " ").trim();
          if (korean.test(value) && !untranslatable(value)) {
            const { line } = source.getLineAndCharacterOfPosition(node.getStart(source));
            missing.push(file + ":" + (line + 1) + ": " + value);
          }
        } else if (ts.isJsxAttribute(node) && userFacingAttributes.has(node.name.getText(source)) && node.initializer) {
          if (ts.isStringLiteral(node.initializer)) {
            inspectDisplayExpression(node.initializer, source, file);
          } else if (ts.isJsxExpression(node.initializer) && node.initializer.expression) {
            inspectDisplayExpression(node.initializer.expression, source, file);
          }
        } else if (ts.isJsxExpression(node) && node.expression && !ts.isJsxAttribute(node.parent)
          && (ts.isJsxElement(node.parent) || ts.isJsxFragment(node.parent))) {
          inspectDisplayExpression(node.expression, source, file);
        }
        ts.forEachChild(node, visit);
      };
      visit(source);
    }

    expect(missing, "Untranslated Korean JSX literals:\n" + missing.join("\n")).toEqual([]);
  });
});
