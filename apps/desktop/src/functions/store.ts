// 함수 설명(언어별로 필요할 때 읽음), 최근 사용한 함수, 도움말 켜기/끄기.
import { useEffect, useState } from "react";
import type { Locale } from "../i18n";

export interface Texts {
  fn: Record<string, string>;
  /** 인수 이름(끝 숫자 제외) 또는 `함수.인수`. */
  arg: Record<string, string>;
}

const LOADERS: Record<Locale, () => Promise<{ default: string }>> = {
  "ko-KR": () => import("./text/ko.txt?raw"),
  "en-US": () => import("./text/en.txt?raw"),
  "ja-JP": () => import("./text/ja.txt?raw"),
  "zh-CN": () => import("./text/zh-CN.txt?raw"),
  "zh-TW": () => import("./text/zh-TW.txt?raw"),
};

export function parseTexts(raw: string): Texts {
  const out: Texts = { fn: {}, arg: {} };
  for (const line of raw.split(/\r?\n/)) {
    const bar = line.indexOf("|");
    if (bar < 1) continue;
    const key = line.slice(0, bar);
    if (key.startsWith("@")) out.arg[key.slice(1)] = line.slice(bar + 1);
    else out.fn[key] = line.slice(bar + 1);
  }
  return out;
}

const cache = new Map<Locale, Promise<Texts>>();
export function loadTexts(locale: Locale): Promise<Texts> {
  let p = cache.get(locale);
  if (!p) cache.set(locale, (p = LOADERS[locale]().then((m) => parseTexts(m.default))));
  return p;
}

const EMPTY: Texts = { fn: {}, arg: {} };
export function useTexts(locale: Locale): Texts {
  const [texts, setTexts] = useState<Texts>(EMPTY);
  useEffect(() => {
    let gone = false;
    void loadTexts(locale).then((t) => {
      if (!gone) setTexts(t);
    });
    return () => {
      gone = true;
    };
  }, [locale]);
  return texts;
}

export function argDescription(texts: Texts, fn: string, arg: string): string {
  const base = arg.replace(/\d+$/, "");
  return texts.arg[`${fn}.${base}`] ?? texts.arg[arg] ?? texts.arg[base] ?? "";
}

const RECENT = "cellx.recentFunctions";
const TIP = "cellx.functionTip";

export function recentFunctions(): string[] {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(RECENT) ?? "[]");
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];
  } catch {
    return [];
  }
}

export function rememberFunction(name: string): void {
  try {
    localStorage.setItem(RECENT, JSON.stringify([name, ...recentFunctions().filter((n) => n !== name)].slice(0, 10)));
  } catch {
    /* 이번 실행에서만 */
  }
}

export function functionTipEnabled(): boolean {
  try {
    return localStorage.getItem(TIP) !== "off";
  } catch {
    return true;
  }
}

export function saveFunctionTip(on: boolean): void {
  try {
    localStorage.setItem(TIP, on ? "on" : "off");
  } catch {
    /* 이번 실행에서만 */
  }
}
