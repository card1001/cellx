// Names kept in tables are not seen by the check of tr("…") calls: each has its translations.
import { expect, it } from "vitest";
import { CF_STYLES, COLOR_SCALES, DATA_BARS, HIGHLIGHT, ICON_SETS } from "./cf";
import { CHART_KINDS } from "./components/Chart";
import { PROTECT_LABELS, TABLE_STYLES } from "./components/DataDialogs";
import { FORMAT_TABS } from "./components/Dialogs";
import { SPARK_KINDS } from "./components/Sparkline";
import { FORMAT_CHOICES } from "./formats";
import { hasOwnTranslation } from "./i18n";

const labels = [
  ...[CF_STYLES, COLOR_SCALES, DATA_BARS, ICON_SETS, CHART_KINDS, SPARK_KINDS, FORMAT_CHOICES].flatMap((list) => list.map((x) => x.label)),
  ...Object.values(HIGHLIGHT).flatMap((h) => [h.title, h.prompt]),
  ...PROTECT_LABELS.map(([, label]) => label),
  ...FORMAT_TABS,
  ...["준비", "참조", "편집", "입력", "사용자 지정"],
  ...["셀 값", "사이", "사이 아님", "고유 값", "중복 값", "상위", "하위", "개", "데이터 막대", "색조", "아이콘 집합", "별점", "수식"],
];

it.each(["en-US", "ja-JP", "zh-CN", "zh-TW"] as const)("labels in tables are translated: %s", (locale) => {
  const missing = labels.filter((l) => !hasOwnTranslation(locale, l));
  // Table styles are a name and a number.
  missing.push(...TABLE_STYLES.map((s) => s.label).filter((l) => !hasOwnTranslation(locale, l)));
  expect([...new Set(missing)].join("\n")).toBe("");
});
