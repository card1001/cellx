// Calendar arithmetic of 시간 표시 막대: a level's periods are numbered
// (years, quarters, months or days since a fixed start), so a bar over many
// years only builds the tiles that are on screen.
import type { TimeLevel } from "./api";
import { formatLocaleDate, type Locale } from "./i18n";

const DAY = 86_400_000;

const parts = (iso: string) => iso.split("-").map(Number) as [number, number, number];
const utc = (y: number, m: number, d: number) => {
  const t = new Date(0);
  t.setUTCFullYear(y, m - 1, d);
  return t.getTime();
};
const isoOf = (ms: number) => new Date(ms).toISOString().slice(0, 10);

/** The number of the period that holds a day. */
export function periodIndex(level: TimeLevel, iso: string): number {
  const [y, m, d] = parts(iso);
  if (level === "Years") return y;
  if (level === "Quarters") return y * 4 + Math.floor((m - 1) / 3);
  if (level === "Months") return y * 12 + m - 1;
  return Math.round(utc(y, m, d) / DAY);
}

/** First and last day of a period. */
export function periodRange(level: TimeLevel, index: number): [string, string] {
  if (level === "Days") return [isoOf(index * DAY), isoOf(index * DAY)];
  const months = level === "Years" ? 12 : level === "Quarters" ? 3 : 1;
  const first = level === "Years" ? index * 12 : index * months;
  const at = (n: number) => utc(Math.floor(n / 12), (n % 12) + 1, 1);
  return [isoOf(at(first)), isoOf(at(first + months) - DAY)];
}

/** The periods a bar shows: whole years around the data and the selection. */
export function barPeriods(level: TimeLevel, dates: (string | null | undefined)[]): { first: number; count: number } {
  const known = dates.filter((d): d is string => !!d).sort();
  if (!known.length) return { first: 0, count: 0 };
  const first = periodIndex(level, `${known[0].slice(0, 4)}-01-01`);
  const last = periodIndex(level, `${known[known.length - 1].slice(0, 4)}-12-31`);
  return { first, count: last - first + 1 };
}

const date = (iso: string, locale: Locale, options: Intl.DateTimeFormatOptions) =>
  formatLocaleDate(utc(...parts(iso)), locale, { ...options, timeZone: "UTC" });

const year = (iso: string, locale: Locale) => date(iso, locale, { year: "numeric" });

/** What a tile says. */
export function tileLabel(level: TimeLevel, index: number, locale: Locale): string {
  const [from] = periodRange(level, index);
  if (level === "Years") return year(from, locale);
  if (level === "Quarters") return `Q${(index % 4) + 1}`;
  if (level === "Months") return date(from, locale, { month: "short" });
  return String(parts(from)[2]);
}

/** The heading above a tile: its year, or for days its month. */
export function groupLabel(level: TimeLevel, index: number, locale: Locale): string {
  const [from] = periodRange(level, index);
  if (level === "Years") return "";
  return level === "Days" ? date(from, locale, { year: "numeric", month: "short" }) : year(from, locale);
}

function fullLabel(level: TimeLevel, index: number, locale: Locale): string {
  const [from] = periodRange(level, index);
  if (level === "Years") return year(from, locale);
  if (level === "Quarters") return `${year(from, locale)} Q${(index % 4) + 1}`;
  return date(from, locale, level === "Months" ? { year: "numeric", month: "short" } : { year: "numeric", month: "short", day: "numeric" });
}

/** The selected period as text; whole periods by their names at this level. */
export function selectionText(level: TimeLevel, from: string, to: string, locale: Locale): string {
  const a = periodIndex(level, from);
  const b = periodIndex(level, to);
  if (periodRange(level, a)[0] !== from || periodRange(level, b)[1] !== to) return from === to ? from : `${from} ~ ${to}`;
  return a === b ? fullLabel(level, a, locale) : `${fullLabel(level, a, locale)} ~ ${fullLabel(level, b, locale)}`;
}

/** Dragging from one tile to another, or Shift+click (the union with what is selected). */
export function spanOf(level: TimeLevel, a: number, b: number, keep?: [string, string] | null): [string, string] {
  let from = periodRange(level, Math.min(a, b))[0];
  let to = periodRange(level, Math.max(a, b))[1];
  if (keep) {
    if (keep[0] < from) from = keep[0];
    if (keep[1] > to) to = keep[1];
  }
  return [from, to];
}
