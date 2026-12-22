// 오차 막대: how they are drawn on a chart, and their settings in the chart dialog.
// The core works out the lengths (`errorbars.rs`).
import { useState } from "react";
import type { Chart, ChartData, ChartKind, DrawnErrorBars, ErrorAmount, ErrorBars, ErrorDirection } from "../api";
import { tr } from "../i18n";

/** The centre of point `i`'s bar and the values its two halves reach;
 *  `value` is where the point itself is. */
export function errorEnds(bar: DrawnErrorBars, i: number, value: number) {
  const c = bar.center ?? value;
  const [up, down] = [bar.plus[i], bar.minus[i]];
  return { c, plus: up == null ? null : c + up, minus: down == null ? null : c - down };
}

/** One bar with its caps: `cross` is its place across, the others are along it. */
export function errorBarNode(key: string, vertical: boolean, cross: number, center: number, ends: (number | null)[], cap: boolean, z: number) {
  const half = 4 * z;
  const d = ends
    .flatMap((end) => {
      if (end === null) return [];
      const line = vertical ? `M${cross},${center}V${end}` : `M${center},${cross}H${end}`;
      const tip = vertical ? `M${cross - half},${end}h${2 * half}` : `M${end},${cross - half}v${2 * half}`;
      return [cap ? line + tip : line];
    })
    .join("");
  return d ? <path key={key} className="error-bar" d={d} stroke="#404040" strokeWidth={z} fill="none" /> : null;
}

const KINDS: ChartKind[] = ["Column", "Bar", "Line", "Area", "Scatter", "Bubble"];

/** Kinds of series with error bars. */
export const hasErrorBars = (kind: ChartKind) => KINDS.includes(kind);

const AMOUNTS: [ErrorAmount, string][] = [
  ["Fixed", "고정 값"],
  ["Percent", "백분율"],
  ["StdDev", "표준 편차"],
  ["StdError", "표준 오차"],
  ["Custom", "사용자 지정"],
];

const DIRECTIONS: [ErrorDirection, string][] = [
  ["Both", "양쪽"],
  ["Plus", "양의 값"],
  ["Minus", "음의 값"],
];

/** Excel's starting amounts. */
const DEFAULT_VALUE: Record<ErrorAmount, number> = { Fixed: 1, Percent: 5, StdDev: 1, StdError: 0, Custom: 0 };

const fresh = (series: number, x: boolean): ErrorBars => ({ series, x, direction: "Both", no_cap: false, amount: "Fixed", value: 1, plus: "", minus: "" });

export function ErrorBarFields(props: { chart: Chart; data: ChartData | null; onChange(c: Chart): void }) {
  const { chart: c, data } = props;
  const [chosen, setChosen] = useState(0);
  const names = data?.series.map((s) => s.name) ?? [];
  const kindOf = (i: number) => c.series_kinds?.[i] ?? c.kind;
  if (!names.some((_, i) => hasErrorBars(kindOf(i)))) return null;
  const series = Math.min(chosen, names.length - 1);
  const kind = kindOf(series);
  const percent = c.grouping === "Percent" && kind === c.kind && ["Column", "Bar", "Line", "Area"].includes(kind);
  const all = c.error_bars ?? [];
  const axes = kind === "Scatter" || kind === "Bubble" ? [false, true] : [false];
  const find = (x: boolean) => all.find((b) => b.series === series && !!b.x === x);
  const set = (x: boolean, next: ErrorBars | null) => {
    const rest = all.filter((b) => !(b.series === series && !!b.x === x));
    props.onChange({ ...c, error_bars: next ? [...rest, next] : rest });
  };
  const applyToAll = () => {
    const mine = all.filter((b) => b.series === series);
    props.onChange({ ...c, error_bars: names.flatMap((_, i) => (hasErrorBars(kindOf(i)) ? mine.map((b) => ({ ...b, series: i })) : all.filter((b) => b.series === i))) });
  };
  return (
    <section className="chart-series-editor">
      <strong>{tr("오차 막대")}</strong>
      {names.length > 1 && (
        <label>
          {tr("오차 막대를 표시할 계열")}
          <select value={series} onChange={(e) => setChosen(Number(e.target.value))}>
            {names.map((name, i) => (
              <option key={i} value={i}>{name}</option>
            ))}
          </select>
        </label>
      )}
      {percent ? (
        <p>{tr("100% 기준 누적 계열에는 오차 막대를 지원하지 않습니다")}</p>
      ) : !hasErrorBars(kind) ? null : (
        axes.map((x) => {
          const bar = find(x);
          const name = tr(axes.length === 1 ? "오차 막대 표시" : x ? "X 오차 막대" : "Y 오차 막대");
          return (
            <div key={`${series}-${x}`}>
              <label className="check">
                <input type="checkbox" checked={!!bar} onChange={(e) => set(x, e.target.checked ? fresh(series, x) : null)} /> {name}
              </label>
              {bar && (
                <div className="cf-row">
                  <label>
                    {tr("오차 방향")}
                    <select value={bar.direction} onChange={(e) => set(x, { ...bar, direction: e.target.value as ErrorDirection })}>
                      {DIRECTIONS.map(([v, label]) => <option key={v} value={v}>{tr(label)}</option>)}
                    </select>
                  </label>
                  <label>
                    {tr("끝 스타일")}
                    <select value={bar.no_cap ? "none" : "cap"} onChange={(e) => set(x, { ...bar, no_cap: e.target.value === "none" })}>
                      <option value="cap">{tr("끝 모양 있음")}</option>
                      <option value="none">{tr("끝 모양 없음")}</option>
                    </select>
                  </label>
                  <label>
                    {tr("오차량")}
                    <select value={bar.amount} onChange={(e) => set(x, { ...bar, amount: e.target.value as ErrorAmount, value: DEFAULT_VALUE[e.target.value as ErrorAmount] })}>
                      {AMOUNTS.map(([v, label]) => <option key={v} value={v}>{tr(label)}</option>)}
                    </select>
                  </label>
                  {bar.amount === "Custom" ? (
                    (["plus", "minus"] as const).map((side) => (
                      <label key={side}>
                        {tr(side === "plus" ? "양의 오류 값 (범위)" : "음의 오류 값 (범위)")}
                        <input value={bar[side]} placeholder="D2:D9" onChange={(e) => set(x, { ...bar, [side]: e.target.value })} />
                      </label>
                    ))
                  ) : bar.amount !== "StdError" ? (
                    <label>
                      {tr(bar.amount === "StdDev" ? "표준 편차의 배수" : bar.amount === "Percent" ? "백분율(%)" : "오차 값")}
                      <input type="number" min={0} step="any" required value={bar.value} onChange={(e) => set(x, { ...bar, value: Number(e.target.value) })} />
                    </label>
                  ) : null}
                </div>
              )}
            </div>
          );
        })
      )}
      {names.length > 1 && !percent && all.some((b) => b.series === series) && (
        <button type="button" onClick={applyToAll}>{tr("모든 계열에 적용")}</button>
      )}
    </section>
  );
}
