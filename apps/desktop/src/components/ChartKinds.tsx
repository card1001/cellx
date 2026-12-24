// Radar, histogram and waterfall charts (and the settings of bubble and box charts): the drawing the basic renderer in
// Chart.tsx does not share, and their settings in the chart dialog.
import { useState } from "react";
import type { Chart, ChartData, WaterfallColors } from "../api";
import { tr } from "../i18n";
import { niceScale } from "./Chart";
import { noteText } from "./Chart3";
import { textStyle, type LabelSpot } from "./ChartText";
import { axisFormat, seriesMarker, seriesPaint } from "../chartLook";
import { along, axisScale, dashArray, gridLine, MAJOR_GRID, MINOR_GRID, minorTicksOf, ticksOf } from "../chartScale";
import { lineNodes, markerNode } from "./ChartMarks";

/** Office accents, as the core's default. */
export const WATERFALL_COLORS: WaterfallColors = { up: "#4472C4", down: "#ED7D31", total: "#A5A5A5" };

export const waterfallColor = (c: WaterfallColors, value: number, total: boolean) => (total ? c.total : value < 0 ? c.down : c.up);

/** Series and value scale of a radar: spokes for the categories, clockwise from the top. */
export function radarNodes(p: {
  data: ChartData;
  /** The area to draw in. */
  box: { x: number; y: number; w: number; h: number };
  zoom: number;
  fontSize: number;
  font: string;
  fmt(v: number): string;
  label(key: string, x: number, y: number, v: number, fill?: string, anchor?: "start" | "middle" | "end", spot?: LabelSpot): void;
  plotNode(box: { x: number; y: number; w: number; h: number }): React.ReactNode;
  part(series: number, point?: number): string;
}): React.ReactNode[] {
  const { data, box, zoom: z } = p;
  // Room for the names of the categories.
  const fs = textStyle(data.look?.x_axis.text, z).fontSize;
  const n = data.categories.length;
  if (!n) return [];
  const values = data.series.flatMap((s) => s.values).filter((v): v is number => v !== null);
  // Not Math.min(...values): a long series is too many arguments.
  const [lo, hi] = values.reduce(([a, b], v) => [Math.min(a, v), Math.max(b, v)], [0, 0]);
  const look = data.look?.value_axis;
  const scale = axisScale(niceScale(lo, hi), look && { ...look, log: undefined, reversed: undefined }, (span) => niceScale(0, span).step, 0, hi);
  const fmt = axisFormat(look?.format) ?? p.fmt;
  const cx = box.x + box.w / 2;
  const cy = box.y + box.h / 2;
  const longest = data.categories.reduce((a, c) => Math.max(a, c.length), 0);
  const side = Math.min(box.w * 0.25, longest * fs * 0.8 + 8 * z);
  const r = Math.max(10, Math.min(box.w / 2 - side, box.h / 2 - fs * 1.6));
  const at = (i: number, dist: number): [number, number] => {
    const a = -Math.PI / 2 + (i / n) * Math.PI * 2;
    return [cx + dist * Math.cos(a), cy + dist * Math.sin(a)];
  };
  // Fixed bounds can leave out part of the data; it stays inside the rings.
  const dist = (v: number) => (look?.min === undefined && look?.max === undefined ? along(scale, v) : Math.min(1, Math.max(0, along(scale, v)))) * r;
  const [valueText, catText] = [textStyle(look?.text, z), textStyle(data.look?.x_axis.text, z)];
  const out: React.ReactNode[] = [p.plotNode({ x: cx - r, y: cy - r, w: 2 * r, h: 2 * r })];
  // Rings and spokes; with very many categories they would only be a smudge.
  const every = Math.max(1, Math.ceil((n * fs * 1.4) / (2 * Math.PI * r)));
  const spokes = data.categories.map((_, i) => i).filter((i) => i % every === 0);
  const ticks = ticksOf(scale);
  const rings = (values: number[], line: ReturnType<typeof gridLine>, name: string) =>
    line && values.forEach((t, k) => out.push(<path key={`${name}${k}`} className="radar-ring" d={`M${spokes.map((i) => at(i, dist(t)).join(",")).join("L")}Z`} fill="none" {...line} data-part={`grid:value:${name === "ring" ? "major" : "minor"}`} />));
  rings(minorTicksOf(scale), gridLine(look?.minor_grid, false, MINOR_GRID, z), "minor");
  rings(ticks, gridLine(look?.major_grid, true, MAJOR_GRID, z), "ring");
  spokes.forEach((i) => {
    const [x, y] = at(i, r);
    out.push(<line key={`spoke${i}`} x1={cx} y1={cy} x2={x} y2={y} stroke="#D9D9D9" strokeWidth={z} />);
    const [tx, ty] = at(i, r + fs);
    const anchor = Math.abs(tx - cx) < fs * 0.3 ? "middle" : tx > cx ? "start" : "end";
    out.push(
      <text key={`c${i}`} x={tx} y={ty + fs * 0.35} textAnchor={anchor} {...catText} data-part="axis:category">
        {data.categories[i]}
      </text>,
    );
  });
  data.series.forEach((s, si) => {
    const points = s.values.map((v, i) => (v === null ? null : at(i, dist(v))));
    const whole = s.values.length === n && s.values.every((v) => v !== null);
    let d = "";
    points.forEach((q, i) => {
      if (!q) return;
      d += `${points[i - 1] ? "L" : "M"}${q[0]},${q[1]}`;
      p.label(`dl${si}-${i}`, q[0], q[1] - 5 * z, s.values[i]!, undefined, "middle", { series: si, point: i });
    });
    // The last point joins the first unless a blank lies between them.
    const joined = n > 1 && s.values[0] != null && s.values[n - 1] != null;
    if (whole) d += "Z";
    else if (joined) d += `L${points[0]!.join(",")}`;
    const paint = seriesPaint(data, si, "Radar");
    const width = (paint.width ?? 2.25) * z;
    if (Object.keys(data.look?.series[si]?.points ?? {}).length) {
      // Points with a line of their own: the segments are drawn one by one.
      const of = (i?: number) => (i === undefined ? undefined : i % n);
      out.push(...lineNodes({ key: `r${si}`, points: joined ? [...points, points[0]] : points, paint: (i) => seriesPaint(data, si, "Radar", of(i)), zoom: z, part: (i) => p.part(si, of(i)) }));
    } else if (d) out.push(<path key={`r${si}`} className="radar-series" d={d} fill="none" stroke={paint.color} strokeWidth={width} strokeDasharray={dashArray(paint.dash, width)} strokeLinejoin="round" data-part={p.part(si)} />);
    points.forEach((q, i) => {
      const m = q && seriesMarker(data, si, "Radar", i);
      if (m) out.push(markerNode({ ...m, key: `mk${si}-${i}`, x: q[0], y: q[1], zoom: z, part: p.part(si, i) }));
    });
  });
  if (!look?.hidden) ticks.forEach((t, k) =>
    out.push(
      <text key={`t${k}`} x={cx - 4 * z} y={cy - dist(t) + fs * 0.35} textAnchor="end" {...valueText} data-part="axis:value">
        {fmt(t)}
      </text>,
    ),
  );
  return out;
}

/** The most points listed for choosing totals. */
const LISTED = 300;

/** Settings of the chart dialog that only some kinds have. */
export function ChartKindFields(props: { chart: Chart; saved: Chart; data: ChartData | null; onChange(c: Chart): void }) {
  const { chart: c, data } = props;
  const bins = c.bins ?? "Auto";
  const mode = bins === "Auto" ? "Auto" : "Width" in bins ? "Width" : "Count";
  const value = bins === "Auto" ? "" : "Width" in bins ? bins.Width : bins.Count;
  const [text, setText] = useState(String(value));
  if (c.kind === "Histogram") {
    const setBins = (m: string, t: string) => {
      setText(t);
      props.onChange({ ...c, bins: m === "Width" ? { Width: Number(t) } : m === "Count" ? { Count: Math.trunc(Number(t)) } : "Auto" });
    };
    return (
      <div className="cf-row">
        <label>
          {tr("구간")}
          <select value={mode} onChange={(e) => setBins(e.target.value, e.target.value === "Count" ? "10" : e.target.value === "Width" ? "1" : "")}>
            <option value="Auto">{tr("자동(스콧 규칙)")}</option>
            <option value="Width">{tr("구간 너비")}</option>
            <option value="Count">{tr("구간 수")}</option>
          </select>
        </label>
        {mode !== "Auto" && (
          <label>
            {mode === "Width" ? tr("구간 너비") : tr("구간 수")}
            <input
              type="number"
              required
              min={mode === "Count" ? 1 : undefined}
              max={mode === "Count" ? 1000 : undefined}
              step={mode === "Count" ? 1 : "any"}
              value={text}
              onChange={(e) => setBins(mode, e.target.value)}
            />
          </label>
        )}
      </div>
    );
  }
  if (c.kind === "Bubble") return <p className="muted">{tr("열(또는 행)을 x, y, 거품 크기 순서로 읽습니다. 크기가 음수이거나 빈 점은 그리지 않습니다.")}</p>;
  if (c.kind === "BoxPlot") {
    return (
      <label>
        {tr("사분위수 계산")}
        <select value={c.quartile_inclusive ? "inc" : "exc"} onChange={(e) => props.onChange({ ...c, quartile_inclusive: e.target.value === "inc" })}>
          <option value="exc">{tr("중앙값 제외(Excel 기본)")}</option>
          <option value="inc">{tr("중앙값 포함")}</option>
        </select>
      </label>
    );
  }
  if (c.kind.startsWith("Stock")) {
    const order = c.kind === "StockHlc" ? tr("고가, 저가, 종가")
      : c.kind === "StockOhlc" ? tr("시가, 고가, 저가, 종가")
      : c.kind === "StockVhlc" ? tr("거래량, 고가, 저가, 종가")
      : tr("거래량, 시가, 고가, 저가, 종가");
    const note = c.kind === props.saved.kind ? noteText(data?.note) : null;
    return (
      <>
        <p className="muted">{`${tr("날짜 열 뒤에 다음 순서의 값 열이 있어야 합니다:")} ${order}`}</p>
        {note && <p className="muted">⚠ {note}</p>}
      </>
    );
  }
  if (c.kind === "Funnel") return <p className="muted">{tr("첫 값 계열만 그립니다. 0과 빈 값은 막대 없이 자리만 두고, 음수는 그리지 않습니다.")}</p>;
  if (c.kind === "Treemap") return <p className="muted">{tr("마지막 열(행)이 값이고 그 앞의 3개까지가 이름표입니다. 0보다 큰 값만 그립니다. 트리맵은 .cellx에만 저장되고 xlsx에는 저장되지 않습니다.")}</p>;
  if (c.kind !== "Waterfall") return null;
  const colors = c.waterfall_colors ?? WATERFALL_COLORS;
  const totals = new Set(c.totals ?? []);
  const toggle = (position: number, on: boolean) => {
    const next = new Set(totals);
    if (on) next.add(position);
    else next.delete(position);
    props.onChange({ ...c, totals: [...next].sort((a, b) => a - b) });
  };
  // The list holds the points of the saved chart; a histogram's are bins.
  const listed = data && props.saved.kind !== "Histogram" && props.saved.kind !== "BoxPlot" && c.range === props.saved.range && c.series_in_rows === props.saved.series_in_rows;
  const first = data?.first_point ?? 0;
  return (
    <section className="chart-series-editor">
      <strong>{tr("폭포 차트 색")}</strong>
      <div className="cf-row">
        {([["up", "증가"], ["down", "감소"], ["total", "총계"]] as const).map(([key, name]) => (
          <label key={key}>
            {tr(name)}
            <input type="color" value={colors[key]} onChange={(e) => props.onChange({ ...c, waterfall_colors: { ...colors, [key]: e.target.value } })} />
          </label>
        ))}
      </div>
      <strong>{tr("합계로 표시할 항목")}</strong>
      {listed ? (
        <div className="pivot-filter-values">
          {data.categories.slice(0, LISTED).map((name, i) => (
            <label className="check" key={i}>
              <input type="checkbox" checked={totals.has(first + i)} onChange={(e) => toggle(first + i, e.target.checked)} /> {name || i + 1}
            </label>
          ))}
        </div>
      ) : (
        <p className="muted">{tr("확인을 누른 뒤 차트 편집을 다시 열면 합계 항목을 고를 수 있습니다.")}</p>
      )}
      {listed && data.categories.length > LISTED && <p className="muted">{tr("앞의 300개 항목만 표시합니다.")}</p>}
    </section>
  );
}
