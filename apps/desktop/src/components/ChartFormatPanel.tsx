// 차트 서식 panel: every change is applied to the chart at once, as one step to undo.
import { useEffect, useRef, useState, type ReactNode } from "react";
import { api, type AxisLook, type Chart, type ChartData, type ChartFormat, type FormatSet, type GridLook, type SeriesFormat, type SeriesLook } from "../api";
import {
  hasAxisFormat, hasGap, hasLog, hasMajorGrid, hasMinorGrid, hasOverlap, hasPointFormat, hasReverse, hasScale, hasSeriesFormat, isLineKind, isPie, isXy,
  partFor, themeSwatches, withAxis, withGrid, withSeries, type AxisName, type FormatPart,
} from "../chartFormat";
import { seriesMarker, seriesPaint } from "../chartLook";
import { tr } from "../i18n";

/** The most points listed for choosing one. */
const LISTED = 300;

const DASHES = [["solid", "실선"], ["sysDot", "둥근 점선"], ["sysDash", "사각 점선"], ["dash", "파선"], ["dashDot", "파선-점선"], ["lgDash", "긴 파선"], ["lgDashDot", "긴 파선-점선"], ["lgDashDotDot", "긴 파선-점선-점선"]];
const SYMBOLS = [["none", "없음"], ["circle", "원"], ["square", "사각형"], ["diamond", "마름모"], ["triangle", "삼각형"], ["x", "X"], ["star", "별표"], ["plus", "더하기"], ["dash", "긴 막대"], ["dot", "짧은 막대"]];
const LEGEND = [["b", "아래쪽"], ["t", "위쪽"], ["r", "오른쪽"], ["l", "왼쪽"], ["tr", "오른쪽 위"]];
const STANDARD = ["#C00000", "#FF0000", "#FFC000", "#FFFF00", "#92D050", "#00B050", "#00B0F0", "#0070C0", "#002060", "#7030A0"];

export function Row(props: { label: string; children: ReactNode }) {
  return (
    <div className="cfmt-row">
      <span>{props.label}</span>
      {props.children}
    </div>
  );
}

/** A color with the theme's palette; theme colors are kept by name. */
export function ColorField(props: { label: string; value: string; theme?: string[]; none?: boolean; onPick(color: FormatSet<string>): void }) {
  const [open, setOpen] = useState(false);
  const pick = (c: FormatSet<string>) => {
    setOpen(false);
    props.onPick(c);
  };
  const none = props.value === "none";
  return (
    <div className="cfmt-color">
      <button type="button" className="cfmt-swatch" aria-label={props.label} aria-expanded={open} title={none ? tr("없음") : props.value} style={none ? undefined : { background: props.value }} onClick={() => setOpen(!open)}>
        {none ? "∅" : ""}
      </button>
      {open && (
        <div className="color-picker cfmt-palette">
          <div className="cp-title">{tr("테마 색")}</div>
          {themeSwatches(props.theme).map((row, i) => (
            <div className="cp-row" key={i}>
              {row.map((c) => (
                <button type="button" key={c.name} className="cp-swatch" style={{ background: c.color }} title={c.name} onClick={() => pick(c.name)} />
              ))}
            </div>
          ))}
          <div className="cp-title">{tr("표준 색")}</div>
          <div className="cp-row">
            {STANDARD.map((c) => (
              <button type="button" key={c} className="cp-swatch" style={{ background: c }} title={c} onClick={() => pick(c)} />
            ))}
          </div>
          <CustomColor value={none ? "#4472C4" : props.value} onPick={pick} />
          <button type="button" className="cp-none" onClick={() => pick("Auto")}>{tr("자동")}</button>
          {props.none && <button type="button" className="cp-none" onClick={() => pick("none")}>{tr("없음")}</button>}
        </div>
      )}
    </div>
  );
}

/** Any other color; taken when the button is pressed, not while it is chosen. */
function CustomColor(props: { value: string; onPick(color: string): void }) {
  const [color, setColor] = useState(/^#[0-9a-f]{6}$/i.test(props.value) ? props.value.toLowerCase() : "#4472c4");
  return (
    <div className="cfmt-custom">
      <input type="color" aria-label={tr("다른 색")} value={color} onChange={(e) => setColor(e.target.value)} />
      <button type="button" onClick={() => props.onPick(color.toUpperCase())}>{tr("다른 색 적용")}</button>
    </div>
  );
}

/** A number taken on Enter or when the field is left; empty: automatic. */
export function NumberField(props: { label: string; value: number | undefined; min?: number; max?: number; onSet(v: FormatSet<number>): void }) {
  const shown = props.value === undefined ? "" : String(+props.value.toFixed(6));
  const [text, setText] = useState(shown);
  useEffect(() => setText(shown), [shown]);
  const take = () => {
    if (text === shown) return;
    if (text.trim() === "") return props.onSet("Auto");
    const n = Number(text);
    if (!Number.isFinite(n) || n < (props.min ?? -Infinity) || n > (props.max ?? Infinity)) setText(shown);
    else props.onSet(n);
  };
  return (
    <input
      type="number"
      step="any"
      aria-label={props.label}
      placeholder={tr("자동")}
      min={props.min}
      max={props.max}
      value={text}
      onChange={(e) => setText(e.target.value)}
      onBlur={take}
      onKeyDown={(e) => e.key === "Enter" && take()}
    />
  );
}

export function Choice(props: { label: string; value: string; list: string[][]; onSet(v: string): void }) {
  return (
    <select aria-label={props.label} value={props.value} onChange={(e) => props.onSet(e.target.value)}>
      {props.list.map(([value, name]) => <option key={value} value={value}>{tr(name)}</option>)}
    </select>
  );
}

const points = (px: number | undefined) => (px === undefined ? undefined : px * 0.75);

function SeriesFields(props: { chart: Chart; data: ChartData; part: Extract<FormatPart, { type: "series" }>; set(f: SeriesFormat): void }) {
  const { chart, data, part, set } = props;
  const kind = chart.series_kinds?.[part.series] ?? chart.kind;
  const line = isLineKind(kind);
  const whole = data.look?.series[part.series];
  const own = part.point === undefined ? undefined : whole?.points?.[part.point];
  const look: SeriesLook = { ...whole, ...own };
  const paint = seriesPaint(data, part.series, kind, part.point ?? (isPie(kind) ? 0 : undefined));
  const marker = line ? seriesMarker(data, part.series, kind, part.point ?? -1) : null;
  const theme = data.theme;
  return (
    <>
      {!line && <Row label={tr("채우기 색")}><ColorField label={tr("채우기 색")} value={paint.color} theme={theme} none onPick={(fill) => set({ fill })} /></Row>}
      {kind !== "Scatter" && (
        <>
          <Row label={line ? tr("선 색") : tr("테두리 색")}>
            <ColorField label={line ? tr("선 색") : tr("테두리 색")} value={line ? paint.color : (paint.outline ?? "none")} theme={theme} none onPick={(c) => set({ line: c })} />
          </Row>
          <Row label={tr("선 두께(pt)")}><NumberField label={tr("선 두께(pt)")} value={points(look.line_width)} min={0} max={1584} onSet={(width) => set({ width })} /></Row>
          <Row label={tr("선 종류")}><Choice label={tr("선 종류")} value={look.dash ?? "solid"} list={DASHES} onSet={(dash) => set({ dash })} /></Row>
        </>
      )}
      {line && (
        <>
          <Row label={tr("표식 모양")}>
            <Choice label={tr("표식 모양")} value={marker?.symbol ?? "none"} list={kind === "Scatter" ? SYMBOLS.slice(1) : SYMBOLS} onSet={(symbol) => set({ symbol })} />
          </Row>
          {marker && (
            <>
              <Row label={tr("표식 크기(pt)")}><NumberField label={tr("표식 크기(pt)")} value={marker.size} min={2} max={72} onSet={(v) => set({ size: v === "Auto" ? v : Math.round(v) })} /></Row>
              <Row label={tr("표식 색")}><ColorField label={tr("표식 색")} value={marker.color} theme={theme} onPick={(fill) => set({ fill })} /></Row>
            </>
          )}
        </>
      )}
    </>
  );
}

function AxisFields(props: { chart: Chart; data: ChartData; axis: AxisName; format: ChartFormat | null | undefined; onFormat(f: ChartFormat): void }) {
  const { chart, data, axis, format: f, onFormat } = props;
  const look: AxisLook = (axis === "value" ? data.look?.value_axis : data.look?.x_axis) ?? {};
  const [code, setCode] = useState(look.format ?? "");
  useEffect(() => setCode(look.format ?? ""), [look.format]);
  const takeCode = () => code !== (look.format ?? "") && onFormat(withAxis(f, axis, { format: code.trim() || "Auto" }));
  const grid = (which: "major_grid" | "minor_grid", name: string, shown: boolean) => {
    const g: GridLook = look[which] ?? { show: shown };
    return (
      <fieldset>
        <label className="check">
          <input type="checkbox" checked={g.show} onChange={(e) => onFormat(withGrid(f, axis, which, { show: e.target.checked }))} /> {name}
        </label>
        {g.show && (
          <div className="cfmt-line">
            <ColorField label={`${name} ${tr("선 색")}`} value={g.color ?? (which === "major_grid" ? "#D9D9D9" : "#F2F2F2")} theme={data.theme} onPick={(color) => onFormat(withGrid(f, axis, which, { show: true, color }))} />
            <NumberField label={`${name} ${tr("선 두께(pt)")}`} value={points(g.width)} min={0} max={1584} onSet={(width) => onFormat(withGrid(f, axis, which, { show: true, width }))} />
            <Choice label={`${name} ${tr("선 종류")}`} value={g.dash ?? "solid"} list={DASHES} onSet={(dash) => onFormat(withGrid(f, axis, which, { show: true, dash }))} />
          </div>
        )}
      </fieldset>
    );
  };
  return (
    <>
      <label className="check">
        <input type="checkbox" checked={!look.hidden} onChange={(e) => onFormat(withAxis(f, axis, { hidden: !e.target.checked }))} /> {tr("축 표시")}
      </label>
      {hasScale(chart.kind, axis) && (
        <>
          <Row label={tr("최솟값")}><NumberField label={tr("최솟값")} value={look.min} onSet={(min) => onFormat(withAxis(f, axis, { min }))} /></Row>
          <Row label={tr("최댓값")}><NumberField label={tr("최댓값")} value={look.max} onSet={(max) => onFormat(withAxis(f, axis, { max }))} /></Row>
          {!look.log && <Row label={tr("주 단위")}><NumberField label={tr("주 단위")} value={look.step} min={Number.MIN_VALUE} onSet={(step) => onFormat(withAxis(f, axis, { step }))} /></Row>}
          <Row label={tr("표시 형식")}>
            <input aria-label={tr("표시 형식")} placeholder="#,##0" list="cfmt-codes" maxLength={255} value={code} onChange={(e) => setCode(e.target.value)} onBlur={takeCode} onKeyDown={(e) => e.key === "Enter" && takeCode()} />
          </Row>
        </>
      )}
      {hasLog(chart.kind, axis) && (
        <div className="cfmt-row">
          <label className="check">
            <input type="checkbox" checked={!!look.log} onChange={(e) => onFormat(withAxis(f, axis, e.target.checked ? { log: 10 } : { log: "Auto" }))} /> {tr("로그 눈금")}
          </label>
          {look.log !== undefined && <NumberField label={tr("로그 기준")} value={look.log} min={2} max={1000} onSet={(log) => onFormat(withAxis(f, axis, { log }))} />}
        </div>
      )}
      {hasReverse(chart.kind) && (
        <label className="check">
          <input type="checkbox" checked={!!look.reversed} onChange={(e) => onFormat(withAxis(f, axis, { reversed: e.target.checked }))} /> {hasScale(chart.kind, axis) ? tr("값을 거꾸로") : tr("항목을 거꾸로")}
        </label>
      )}
      {chart.kind === "Bar" && axis === "category" && <p className="muted">{tr("가로 막대형은 이미 첫 항목을 맨 위에 그리므로, 거꾸로 하면 값 축만 위로 옮겨집니다.")}</p>}
      {hasMajorGrid(chart.kind, axis) && grid("major_grid", tr("주 눈금선"), axis === "value")}
      {hasMinorGrid(chart.kind, axis) && grid("minor_grid", tr("보조 눈금선"), false)}
    </>
  );
}

export function ChartFormatPanel(props: { chart: Chart; part: FormatPart | null; version: number; onPart(p: FormatPart): void; onChange(c: Chart): void; onEdit(c: Chart): void; onClose(): void }) {
  const { chart } = props;
  const [data, setData] = useState<ChartData | null>(null);
  // The latest settings: a second change can come before the first is back.
  const format = useRef(chart.format);
  useEffect(() => {
    format.current = chart.format;
    let live = true;
    api.chartData(chart.id).then((d) => live && setData(d)).catch(() => live && setData(null));
    return () => {
      live = false;
    };
  }, [chart, props.version]);
  const onFormat = (f: ChartFormat) => {
    format.current = f;
    props.onChange({ ...chart, format: f });
  };
  const part = partFor(chart, props.part);
  const series = data?.series ?? [];
  const choices: [string, string, FormatPart][] = [
    ...(hasSeriesFormat(chart.kind) ? series.map((s, i): [string, string, FormatPart] => [`series:${i}`, `${tr("계열")}: ${s.name}`, { type: "series", series: i }]) : []),
    ...(["category", "value"] as const).filter((a) => hasAxisFormat(chart.kind, a)).map((a): [string, string, FormatPart] => [`axis:${a}`, a === "value" ? tr("값 축") : isXy(chart.kind) ? tr("X 축") : tr("항목 축"), { type: "axis", axis: a }]),
    ...(chart.legend ? [["legend", tr("범례"), { type: "legend" }] as [string, string, FormatPart]] : []),
  ];
  const key = part.type === "series" ? `series:${part.series}` : part.type === "axis" ? `axis:${part.axis}` : "legend";
  const names = data?.categories ?? [];
  return (
    <div
      className="float-panel cfmt-panel"
      role="dialog"
      aria-label={tr("차트 서식")}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "Escape") props.onClose();
      }}
    >
      <div className="cfmt-title">
        <b>{tr("차트 서식")}</b>
        <span>
          <button type="button" onClick={() => props.onEdit(chart)}>{tr("차트 편집...")}</button>
          <button type="button" aria-label={tr("닫기")} onClick={props.onClose}>×</button>
        </span>
      </div>
      {data && (
        <div className="cfmt-body">
          <select aria-label={tr("서식을 바꿀 부분")} value={key} onChange={(e) => props.onPart(choices.find((c) => c[0] === e.target.value)![2])}>
            {choices.map(([k, name]) => <option key={k} value={k}>{name}</option>)}
          </select>
          {part.type === "series" && series[part.series] && (
            <>
              {hasPointFormat(chart.kind) && (
                <Row label={tr("요소")}>
                  <select aria-label={tr("요소")} value={part.point ?? ""} onChange={(e) => props.onPart({ type: "series", series: part.series, point: e.target.value === "" ? undefined : Number(e.target.value) })}>
                    <option value="">{tr("계열 전체")}</option>
                    {names.slice(0, LISTED).map((n, i) => <option key={i} value={i}>{n || i + 1}</option>)}
                    {part.point !== undefined && part.point >= LISTED && <option value={part.point}>{names[part.point] || part.point + 1}</option>}
                  </select>
                </Row>
              )}
              <SeriesFields chart={chart} data={data} part={part} set={(change) => onFormat(withSeries(format.current, part.series, part.point, change))} />
              {hasGap(chart) && <Row label={tr("간격 너비(%)")}><NumberField label={tr("간격 너비(%)")} value={data.look?.gap_width} min={0} max={500} onSet={(v) => onFormat({ ...format.current, gap_width: v })} /></Row>}
              {hasOverlap(chart) && <Row label={tr("계열 겹치기(%)")}><NumberField label={tr("계열 겹치기(%)")} value={data.look?.overlap} min={-100} max={100} onSet={(v) => onFormat({ ...format.current, overlap: v })} /></Row>}
            </>
          )}
          {part.type === "axis" && <AxisFields key={part.axis} chart={chart} data={data} axis={part.axis} format={format.current} onFormat={onFormat} />}
          {part.type === "legend" && (
            <Row label={tr("범례 위치")}>
              <Choice label={tr("범례 위치")} value={data.look?.legend_position ?? "b"} list={LEGEND} onSet={(p) => onFormat({ ...format.current, legend_position: p })} />
            </Row>
          )}
          <datalist id="cfmt-codes">
            {["#,##0", "0.0", "0%", "0.0%", "₩#,##0", "$#,##0", '#,##0,"K"'].map((c) => <option key={c} value={c} />)}
          </datalist>
        </div>
      )}
    </div>
  );
}
