import { expect, it } from "vitest";
import { errorText } from "./api";
import { withLocale } from "./i18n";

it("translates the core's Korean details after the kind of error", () => {
  const e = "Calculation engine error: 시간 표시줄에는 날짜나 숫자만 있어야 합니다: A2";
  expect(withLocale("en-US", () => errorText(e))).toBe("Calculation engine error: The timeline may hold only dates or numbers: A2");
  expect(withLocale("en-US", () => errorText("Calculation engine error: 기록은 10000개까지 예측할 수 있습니다"))).toBe(
    "Calculation engine error: A forecast can use up to 10000 records",
  );
  expect(withLocale("en-US", () => errorText("Calculation engine error: 예측 종료가 올바르지 않습니다 (예: 2026-12-31 또는 숫자)"))).toBe(
    "Calculation engine error: The forecast end is not valid (for example: 2026-12-31 or a number)",
  );
  expect(withLocale("ko-KR", () => errorText("계산 엔진 오류: 시트를 찾을 수 없습니다: 가"))).toBe("계산 엔진 오류: 시트를 찾을 수 없습니다: 가");
  // Codes the screen tests for, and what has no translation, stay.
  expect(withLocale("ja-JP", () => errorText("PASSWORD_REQUIRED"))).toBe("PASSWORD_REQUIRED");
  expect(withLocale("en-US", () => errorText("Error: 모르는 말"))).toBe("Error: 모르는 말");
});

it("every dialog shows the core's errors through errorText", () => {
  const raw = Object.entries(import.meta.glob("./components/*.tsx", { query: "?raw", import: "default", eager: true }) as Record<string, string>)
    .flatMap(([file, code]) => code.split("\n").filter((l) => /set(Error|Failed)\(.*\bString\((e|err|error|cause)\)/.test(l)).map((l) => `${file}: ${l.trim()}`));
  expect(raw).toEqual([]);
});
