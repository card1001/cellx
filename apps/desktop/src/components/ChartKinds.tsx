// Radar, histogram and waterfall charts (and the settings of bubble and box charts): the drawing the basic renderer in
// Chart.tsx does not share, and their settings in the chart dialog.
import { useState } from "react";
import type { Chart, ChartData, WaterfallColors } from "../api";
import { tr } from "../i18n";
import { niceScale } from "./Chart";
import { noteText } from "./Chart3";
import { seriesPaint } from "../chartLook";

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
  label(key: string, x: number, y: number, v: number): void;
}): React.ReactNode[] {
  const { data, box, zoom: z, fontSize: fs, font } = p;
  const n = data.categories.length;
  if (!n) return [];
  const values = data.series.flatMap((s) => s.values).filter((v): v is number => v !== null);
  // Not Math.min(...values): a long series is too many arguments.
  const [lo, hi] = values.reduce(([a, b], v) => [Math.min(a, v), Math.max(b, v)], [0, 0]);
  const scale = niceScale(lo, hi);
  const cx = box.x + box.w / 2;
  const cy = box.y + box.h / 2;
  const longest = data.categories.reduce((a, c) => Math.max(a, c.length), 0);
  const side = Math.min(box.w * 0.25, longest * fs * 0.8 + 8 * z);
  const r = Math.max(10, Math.min(box.w / 2 - side, box.h / 2 - fs * 1.6));
  const at = (i: number, dist: number): [number, number] => {
    const a = -Math.PI / 2 + (i / n) * Math.PI * 2;
    return [cx + dist * Math.cos(a), cy + dist * Math.sin(a)];
  };
  const dist = (v: number) => ((v - scale.min) / (scale.max - scale.min)) * r;
  const out: React.ReactNode[] = [];
  // Rings and spokes; with very many categories they would only be a smudge.
  const every = Math.max(1, Math.ceil((n * fs * 1.4) / (2 * Math.PI * r)));
  const spokes = data.categories.map((_, i) => i).filter((i) => i % every === 0);
  const ticks: number[] = [];
  for (let v = scale.min; v <= scale.max + scale.step / 2; v += scale.step) ticks.push(v);
  ticks.forEach((t, k) => {
    out.push(<path key={`ring${k}`} className="radar-ring" d={`M${spokes.map((i) => at(i, dist(t)).join(",")).join("L")}Z`} fill="none" stroke="#D9D9D9" strokeWidth={z} />);
  });
  spokes.forEach((i) => {
    const [x, y] = at(i, r);
    out.push(<line key={`spoke${i}`} x1={cx} y1={cy} x2={x} y2={y} stroke="#D9D9D9" strokeWidth={z} />);
    const [tx, ty] = at(i, r + fs);
    const anchor = Math.abs(tx - cx) < fs * 0.3 ? "middle" : tx > cx ? "start" : "end";
    out.push(
      <text key={`c${i}`} x={tx} y={ty + fs * 0.35} textAnchor={anchor} fontSize={fs} fill="#595959" fontFamily={font}>
        {data.categories[i]}
      </text>,
    );
  });
  data.series.forEach((s, si) => {
    const { color, width } = seriesPaint(data, si, "Radar");
    const whole = s.values.length === n && s.values.every((v) => v !== null);
    let d = "";
    let pen = false;
    s.values.forEach((v, i) => {
      if (v === null) {
        pen = false;
        return;
      }
      const [x, y] = at(i, dist(v));
      d += `${pen ? "L" : "M"}${x},${y}`;
      pen = true;
      p.label(`dl${si}-${i}`, x, y - 5 * z, v);
    });
    // The last point joins the first unless a blank lies between them.
    if (whole) d += "Z";
    else if (n > 1 && s.values[0] != null && s.values[n - 1] != null) d += `L${at(0, dist(s.values[0]!)).join(",")}`;
    if (d) out.push(<path key={`r${si}`} className="radar-series" d={d} fill="none" stroke={color} strokeWidth={(width ?? 2.25) * z} strokeLinejoin="round" />);
  });
  ticks.forEach((t, k) =>
    out.push(
      <text key={`t${k}`} x={cx - 4 * z} y={cy - dist(t) + fs * 0.35} textAnchor="end" fontSize={fs} fill="#595959" fontFamily={font}>
        {p.fmt(t)}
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
