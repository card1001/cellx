// Number formats as offered by Korean Excel's Home tab and Format Cells dialog.
import { getActiveLocale, type Locale } from "./i18n";

export interface FormatChoice {
  label: string;
  code: string;
  sample: string;
}

export const FORMAT_CHOICES: FormatChoice[] = [
  { label: "일반", code: "general", sample: "1234.5" },
  { label: "숫자", code: "#,##0.00", sample: "1,234.50" },
  { label: "통화", code: "₩#,##0", sample: "₩1,235" },
  { label: "회계", code: '_-₩* #,##0_-;-₩* #,##0_-;_-₩* "-"_-;_-@_-', sample: "₩ 1,235" },
  { label: "간단한 날짜", code: "yyyy-mm-dd", sample: "2026-11-21" },
  { label: "자세한 날짜", code: 'yyyy"년" m"월" d"일"', sample: "2026년 11월 21일" },
  { label: "시간", code: "h:mm:ss", sample: "13:30:55" },
  { label: "백분율", code: "0.00%", sample: "12.50%" },
  { label: "분수", code: "# ?/?", sample: "1234 1/2" },
  { label: "지수", code: "0.00E+00", sample: "1.23E+03" },
  { label: "텍스트", code: "@", sample: "1234.5" },
];

/** The long date as each language writes it. */
const LONG_DATES: Record<Locale, { code: string; sample: string }> = {
  "ko-KR": { code: 'yyyy"년" m"월" d"일"', sample: "2026년 11월 21일" },
  "en-US": { code: "mmmm d, yyyy", sample: "November 21, 2026" },
  "ja-JP": { code: 'yyyy"年"m"月"d"日"', sample: "2026年11月21日" },
  "zh-CN": { code: 'yyyy"年"m"月"d"日"', sample: "2026年11月21日" },
  "zh-TW": { code: 'yyyy"年"m"月"d"日"', sample: "2026年11月21日" },
};

/** The offered formats in the screen's language. */
export const formatChoices = (locale: Locale = getActiveLocale()): FormatChoice[] =>
  FORMAT_CHOICES.map((f) => (f.label === "자세한 날짜" ? { ...f, ...LONG_DATES[locale] } : f));

export function formatLabel(code: string): string {
  const c = code.trim();
  if (!c || c.toLowerCase() === "general") return "일반";
  if (Object.values(LONG_DATES).some((d) => d.code === c)) return "자세한 날짜";
  return FORMAT_CHOICES.find((f) => f.code === c)?.label ?? "사용자 지정";
}

function adjustDecimals(code: string, increase: boolean): string {
  // Quoted literals can contain both decimal patterns and section separators.
  return code.replace(/(?:"[^"]*"|[^";])+/g, (section) => {
    const mask = section.replace(/"[^"]*"/g, (text) => " ".repeat(text.length));
    const match = increase ? /0\.0*/.exec(mask) ?? /0/.exec(mask) : /0\.0+/.exec(mask);
    if (!match) return section;
    const [pattern] = match;
    const replacement = increase
      ? pattern === "0" ? "0.0" : pattern + "0"
      : pattern === "0.0" ? "0" : pattern.slice(0, -1);
    return section.slice(0, match.index) + replacement + section.slice(match.index + pattern.length);
  });
}

/** Excel's "자릿수 늘림": one more decimal place in every numeric section. */
export function increaseDecimals(code: string): string {
  if (!code || code.toLowerCase() === "general") return "0.0";
  return adjustDecimals(code, true);
}

/** Excel's "자릿수 줄임". */
export function decreaseDecimals(code: string): string {
  if (!code || code.toLowerCase() === "general") return "0";
  return adjustDecimals(code, false);
}
