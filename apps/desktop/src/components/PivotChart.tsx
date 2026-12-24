// 피벗 차트: the chart kinds a pivot table can feed, and the category axis with
// a level for each row field.
import type { TextStyle } from "./ChartText";
import type { ChartData, ChartKind } from "../api";
import { tr } from "../i18n";

/** Kinds Excel draws from a pivot table; the core refuses the others. */
export const PIVOT_CHART_KINDS: ChartKind[] = ["Column", "Bar", "Line", "Pie", "Doughnut", "Area", "Radar"];

/** The kinds a chart can change to. */
export function kindsFor<T extends { kind: ChartKind }>(kinds: T[], chart: { pivot?: number | null }): T[] {
  return chart.pivot == null ? kinds : kinds.filter((k) => PIVOT_CHART_KINDS.includes(k.kind));
}

/** Runs of equal labels of a level, within the groups of the levels above it. */
export function levelGroups(levels: string[][], level: number): { from: number; to: number; text: string }[] {
  const out: { from: number; to: number; text: string }[] = [];
  const n = levels[level]?.length ?? 0;
  for (let i = 0; i < n; i += 1) {
    const last = out[out.length - 1];
    if (last && levels.slice(0, level + 1).every((l) => l[i] === l[i - 1])) last.to = i;
    else out.push({ from: i, to: i, text: levels[level][i] });
  }
  return out;
}

/** The levels of a horizontal category axis: null when the chart has one. */
export function axisLevels(data: ChartData): string[][] | null {
  const levels = data.pivot?.levels ?? [];
  return levels.length > 1 && levels.every((l) => l.length === data.categories.length) ? levels : null;
}

/** Labels of the innermost level next to the axis, and below them the outer
 *  fields' groups, each under its own points. */
export function levelNodes(p: { levels: string[][]; x: number; y: number; band: number; every: number; lineHeight: number; text: TextStyle; zoom: number }): React.ReactNode[] {
  const { levels, band, zoom: z } = p;
  const fs = p.text.fontSize;
  const out: React.ReactNode[] = [];
  const text = (key: string, x: number, y: number, s: string) => (
    <text key={key} x={x} y={y} textAnchor="middle" {...p.text}>
      {s}
    </text>
  );
  const inner = levels.length - 1;
  levels[inner].forEach((s, i) => {
    if (i % p.every === 0) out.push(text(`c${i}`, p.x + band * (i + 0.5), p.y + (3 * z + fs), s));
  });
  for (let k = inner - 1; k >= 0; k -= 1) {
    const top = p.y + (3 * z + fs) + (inner - k - 1) * p.lineHeight + 4 * z;
    let free = -Infinity;
    levelGroups(levels, k).forEach((g, j) => {
      const [x0, x1] = [p.x + band * g.from, p.x + band * (g.to + 1)];
      out.push(<line key={`gl${k}-${j}`} className="chart-level" x1={x0} x2={x0} y1={p.y} y2={top + p.lineHeight} stroke="#BFBFBF" strokeWidth={z} />);
      // Cut to its group; where even that is too narrow, some are left out.
      const room = Math.floor((x1 - x0) / (fs * 0.8));
      const s = room >= g.text.length ? g.text : room >= 2 ? `${g.text.slice(0, room - 1)}…` : g.text.slice(0, 1);
      const [mid, half] = [(x0 + x1) / 2, (s.length * fs * 0.8) / 2];
      if (!s || mid - half < free) return;
      free = mid + half;
      out.push(text(`g${k}-${j}`, mid, top + fs, s));
    });
    const end = p.x + band * levels[k].length;
    out.push(<line key={`ge${k}`} x1={end} x2={end} y1={p.y} y2={top + p.lineHeight} stroke="#BFBFBF" strokeWidth={z} />);
  }
  return out;
}

/** In the chart dialog, in the place of the data range. */
export function PivotChartSource(props: { range: string }) {
  return (
    <p className="muted">
      {tr("피벗 차트: 데이터는 피벗 테이블의 행, 열, 값에서 오며 피벗 테이블이 바뀌면 함께 바뀝니다.")} ({props.range})
    </p>
  );
}
