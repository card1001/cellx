import { useLayoutEffect, useState } from "react";
import type { Locale } from "../i18n";

const labels = {
  "ko-KR": ["테마", "시스템", "밝게", "어둡게"],
  "en-US": ["Theme", "System", "Light", "Dark"],
  "ja-JP": ["テーマ", "システム", "ライト", "ダーク"],
  "zh-CN": ["主题", "系统", "浅色", "深色"],
  "zh-TW": ["主題", "系統", "淺色", "深色"],
};
const choices = ["system", "light", "dark"];
export function themeFor(choice: string, dark: boolean) {
  return choice === "dark" || (choice !== "light" && dark) ? "dark" : "light";
}

export function ThemePicker({ locale }: { locale: Locale }) {
  const [choice, setChoice] = useState(() => {
    try {
      const saved = localStorage.getItem("cellx.theme") ?? "";
      if (choices.includes(saved)) return saved;
    } catch { /* Storage is optional. */ }
    return "system";
  });
  useLayoutEffect(() => {
    const system = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      document.documentElement.dataset.theme = themeFor(choice, system.matches);
      window.dispatchEvent(new Event("cellx-theme"));
    };
    apply();
    system.addEventListener("change", apply);
    return () => system.removeEventListener("change", apply);
  }, [choice]);
  return <label className="language-picker">
    <select aria-label={labels[locale][0]} title={labels[locale][0]} value={choice} onChange={(e) => {
      setChoice(e.target.value);
      try { localStorage.setItem("cellx.theme", e.target.value); } catch { /* Session only. */ }
    }}>
      {choices.map((c, i) => <option key={c} value={c}>{labels[locale][i + 1]}</option>)}
    </select>
  </label>;
}
