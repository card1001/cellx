import { describe, expect, it } from "vitest";
import { decreaseDecimals, formatChoices, formatLabel, increaseDecimals } from "./formats";

describe("decimal buttons", () => {
  it("adds and removes decimal places", () => {
    expect(increaseDecimals("general")).toBe("0.0");
    expect(increaseDecimals("#,##0")).toBe("#,##0.0");
    expect(increaseDecimals("0.00%")).toBe("0.000%");
    expect(decreaseDecimals("0.00%")).toBe("0.0%");
    expect(decreaseDecimals("#,##0.0")).toBe("#,##0");
    expect(decreaseDecimals("#,##0")).toBe("#,##0");
  });
  it("keeps decimal-looking text in quotes unchanged in each section", () => {
    const code = '"v0.0" 0.00;-"v0.0" 0.00';
    expect.soft(increaseDecimals(code)).toBe('"v0.0" 0.000;-"v0.0" 0.000');
    expect.soft(decreaseDecimals(code)).toBe('"v0.0" 0.0;-"v0.0" 0.0');
    expect(increaseDecimals('0 "version; 0.0"')).toBe('0.0 "version; 0.0"');
  });
  it("names known formats", () => {
    expect(formatLabel("general")).toBe("일반");
    expect(formatLabel("yyyy-mm-dd")).toBe("간단한 날짜");
    expect(formatLabel("0.000")).toBe("사용자 지정");
  });
});

it("offers the long date of the screen's language, whose sample is what its code shows", () => {
  const long = (locale: Parameters<typeof formatChoices>[0]) => formatChoices(locale).find((f) => f.label === "자세한 날짜")!;
  expect(long("ko-KR").sample).toBe("2026년 11월 21일");
  expect(long("en-US")).toMatchObject({ code: "mmmm d, yyyy", sample: "November 21, 2026" });
  expect(long("ja-JP").sample).toBe("2026年11月21日");
  for (const locale of ["ko-KR", "en-US", "ja-JP", "zh-CN", "zh-TW"] as const) expect(formatLabel(long(locale).code)).toBe("자세한 날짜");
});
