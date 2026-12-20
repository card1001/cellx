// The dashboard as SVG, for "save as picture" and printing: the same four-column
// grid as on screen, without the editing controls.
import { renderToStaticMarkup } from "react-dom/server";
import type { Chart, ChartData, DashboardFilter, DashboardItem, DashboardItemView } from "./api";
import { tr } from "./i18n";
import { ChartSvg } from "./components/Chart";

export type ExportItem = { span: number } & (
  | { view: Extract<DashboardItemView, { type: "card" }> }
  | { view: Extract<DashboardItemView, { type: "pivot" }> }
  | { view: Extract<DashboardItemView, { type: "chart" }>; chart?: Chart; data?: ChartData }
  | { view: Extract<DashboardItemView, { type: "missing" }> }
);

export function exportItem(item: DashboardItem, view: DashboardItemView, chart?: Chart, data?: ChartData): ExportItem {
  return { span: item.span, view, chart, data } as ExportItem;
}

const WIDTH = 1120;
const PAD = 16;
const GAP = 12;
const COL = (WIDTH - 2 * PAD - 3 * GAP) / 4;
const HEAD = 40;
const CHART_H = 240;
const ROW_H = 22;
const FONT = "'Malgun Gothic', '맑은 고딕', sans-serif";
/** One printed page's height for the A4 landscape printable area (277 × 190 mm). */
export const PAGE_HEIGHT = Math.floor((WIDTH * 190) / 277);

// eslint-disable-next-line no-control-regex
const CONTROL = /[\u0000-\u0008\u000b\u000c\u000e-\u001f￾￿]/g;
const esc = (s: string) => s.replace(CONTROL, "").replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

/** Estimated width of a character: East Asian characters are a full em. */
const charWidth = (ch: string, size: number) => (ch.charCodeAt(0) >= 0x2e80 ? size : size * 0.58);
const textWidth = (s: string, size: number) => [...s].reduce((w, ch) => w + charWidth(ch, size), 0);

export function fitText(s: string, width: number, size: number): string {
  if (textWidth(s, size) <= width) return s;
  let out = "";
  let used = size; // the ellipsis
  for (const ch of s) {
    used += charWidth(ch, size);
    if (used > width) break;
    out += ch;
  }
  return `${out}…`;
}

const text = (x: number, y: number, s: string, size: number, extra = "") =>
  `<text x="${x}" y="${y}" font-size="${size}" font-family="${FONT.replace(/"/g, "")}" ${extra}>${esc(s)}</text>`;

function itemHeight(item: ExportItem): number {
  const v = item.view;
  if (v.type === "chart") return 24 + 20 + CHART_H;
  if (v.type === "pivot") return 24 + 20 + Math.max(1, v.cells.length) * ROW_H;
  return 96;
}

function pivotSvg(cells: string[][], x: number, y: number, width: number): string {
  const cols = Math.max(0, ...cells.map((r) => r.length));
  if (!cols) return "";
  const want = Array.from({ length: cols }, (_, c) => Math.max(24, ...cells.map((r) => textWidth(r[c] ?? "", 12) + 16)));
  const total = want.reduce((a, b) => a + b, 0);
  const scale = total > width ? width / total : 1;
  let out = "";
  cells.forEach((row, r) => {
    let left = x;
    for (let c = 0; c < cols; c += 1) {
      const w = want[c] * scale;
      const value = row[c] ?? "";
      if (value) out += text(left + 8, y + r * ROW_H + 15, fitText(value, w - 10, 12), 12, `fill="#222"`);
      left += w;
    }
    out += `<line x1="${x}" x2="${Math.min(x + total, x + width)}" y1="${y + r * ROW_H + ROW_H - 1}" y2="${y + r * ROW_H + ROW_H - 1}" stroke="#eee"/>`;
  });
  return out;
}

function itemSvg(item: ExportItem, x: number, y: number, w: number, h: number, filtered: boolean): string {
  const v = item.view;
  let out = `<rect x="${x}" y="${y}" width="${w}" height="${h}" rx="8" fill="#fff" stroke="#e2e4e8"/>`;
  const inner = w - 24;
  if (v.type === "missing") return out + text(x + 12, y + 28, fitText(v.message, inner, 13), 13, `fill="#b91c1c"`);
  const label = v.type === "card" ? cardFilterNotice(v) : filtered ? tr("필터 미적용") : "";
  const title = label ? `${label} · ${v.title}` : v.title;
  out += text(x + 12, y + 26, fitText(title, inner, 13), 13, `fill="#6b7280"`);
  if (v.type === "card") return out + text(x + 12, y + 68, fitText(v.text, inner, 28), 28, `font-weight="600" fill="#111"`);
  if (v.type === "pivot") return out + pivotSvg(v.cells, x + 12, y + 36, inner);
  const it = item as Extract<ExportItem, { chart?: Chart }>;
  const c = it.chart;
  if (!c || !it.data) return out;
  const svg = renderToStaticMarkup(
    <ChartSvg
      kind={c.kind}
      data={it.data}
      width={inner}
      height={CHART_H}
      legend={c.legend}
      trendline={c.trendline}
      seriesKinds={c.series_kinds}
      secondaryAxisSeries={c.secondary_axis_series}
      secondaryAxisMin={c.secondary_axis_min}
      secondaryAxisMax={c.secondary_axis_max}
    />,
  );
  return out + svg.replace(/^<svg /, `<svg x="${x + 12}" y="${y + 36}" `);
}

/** Items placed as the CSS grid does: in order, a new row when one does not fit. */
export function gridRows(items: ExportItem[]): { height: number; cells: { item: ExportItem; col: number; span: number }[] }[] {
  const rows: ReturnType<typeof gridRows> = [];
  let col = 4;
  for (const item of items) {
    const span = Math.min(4, Math.max(1, item.span));
    if (col + span > 4) {
      rows.push({ height: 0, cells: [] });
      col = 0;
    }
    const row = rows[rows.length - 1];
    row.cells.push({ item, col, span });
    row.height = Math.max(row.height, itemHeight(item));
    col += span;
  }
  return rows;
}

export type SvgPage = { svg: string; width: number; height: number };

export function isActiveFilter(filter: DashboardFilter): boolean {
  return filter.type === "values" ? filter.values.length > 0 : filter.from != null || filter.to != null;
}

export function cardFilterNotice(view: Extract<DashboardItemView, { type: "card" }>): string {
  return [
    view.unapplied_filters?.length && `${tr("필터 미적용")} (${view.unapplied_filters.join(", ")})`,
    view.mismatched_filters?.length && `${tr("필터 미적용 (열 형식이 맞지 않음)")} · ${view.mismatched_filters.join(", ")}`,
    view.partial_filters?.length && `${tr("필터 일부 적용")} (${view.partial_filters.join(", ")})`,
  ].filter(Boolean).join(" / ");
}

export function filterSummary(filter: DashboardFilter): string {
  const selection = filter.type === "values"
    ? filter.values.map((v) => v || tr("(빈 값)")).join(", ")
    : filter.from || filter.to ? `${filter.from ?? ""} ~ ${filter.to ?? ""}` : "";
  return `${filter.column} · ${selection || tr("전체")}`;
}

/**
 * The dashboard as one SVG, or — with `pageHeight` — as pages that break between
 * grid rows. A row taller than a page gets a page of its own (printing shrinks it).
 */
export function dashboardSvg(name: string, items: ExportItem[], pageHeight = Infinity, filters: DashboardFilter[] = []): SvgPage[] {
  const pages: SvgPage[] = [];
  let body = text(PAD, 28, fitText(name, WIDTH - 2 * PAD, 18), 18, `font-weight="600" fill="#111"`);
  let y = HEAD;
  const active = filters.filter(isActiveFilter);
  const summary = active.length
    ? text(PAD, 46, fitText(active.map(filterSummary).join("   |   "), WIDTH - 2 * PAD, 13), 13, `fill="#4b5563"`)
    : "";
  if (summary) {
    body += summary;
    y += 20;
  }
  let filled = false;
  const flush = () => {
    const height = Number.isFinite(pageHeight) ? Math.max(pageHeight, y + PAD - GAP) : y + (filled ? PAD - GAP : 0);
    pages.push({
      width: WIDTH,
      height,
      svg: `<svg xmlns="http://www.w3.org/2000/svg" width="${WIDTH}" height="${height}" viewBox="0 0 ${WIDTH} ${height}"><rect width="${WIDTH}" height="${height}" fill="#fff"/>${body}</svg>`,
    });
    body = summary;
    y = summary ? HEAD + 20 : PAD;
    filled = false;
  };
  for (const row of gridRows(items)) {
    if (filled && y + row.height + PAD > pageHeight) flush();
    for (const { item, col, span } of row.cells) {
      body += itemSvg(item, PAD + col * (COL + GAP), y, span * COL + (span - 1) * GAP, row.height, !!summary);
    }
    y += row.height + GAP;
    filled = true;
  }
  flush();
  return pages;
}

/** Draws the SVG on a canvas and returns a PNG data URL, at twice the size where the canvas allows. */
export function svgToPng(page: SvgPage): Promise<string> {
  return new Promise((resolve, reject) => {
    const image = new Image();
    image.onload = () => {
      const scale = Math.min(2, 16000 / page.height);
      const canvas = document.createElement("canvas");
      canvas.width = Math.round(page.width * scale);
      canvas.height = Math.round(page.height * scale);
      const context = canvas.getContext("2d");
      if (!context) return reject(new Error("canvas"));
      context.drawImage(image, 0, 0, canvas.width, canvas.height);
      resolve(canvas.toDataURL("image/png"));
    };
    image.onerror = () => reject(new Error("svg"));
    // A data URL, not a blob: the app's content security policy allows only that.
    image.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(page.svg)}`;
  });
}
