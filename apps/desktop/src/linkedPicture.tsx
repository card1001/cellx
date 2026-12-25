// 연결된 그림 (Excel's Linked Picture / Camera), 그림으로 붙여넣기 and 그림으로
// 복사: a range of cells with what lies over it, drawn as one SVG from the same
// layout as the grid and print. SVG stays sharp at any size and on paper, and
// becomes the PNG that is stored and copied.
import { useEffect, useRef, useState, type ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { api, type CellStyle, type CellView, type Picture, type SheetLayout } from "./api";
import { tr } from "./i18n";
import { fontCss, ICON_GLYPHS } from "./grid/Grid";
import { SheetSource, type Merge } from "./grid/sources";
import { layoutCellText } from "./grid/cellText";
import { borderDash, borderWidth, specialFillCss } from "./grid/cellFill";
import { ChartSvg, chartSettings } from "./components/Chart";
import { ShapeFigure } from "./components/Shape";
import { SparklineSvg } from "./components/Sparkline";
import { pictureUrl } from "./components/Picture";
import { measureIn, PrintCellDrawing } from "./components/PrintCell";
import { fittedText, rowOverflow } from "./components/printSpill";
import { axis } from "./components/printObjects";
import type { PrintJob } from "./components/Print";
import { svgToPng } from "./dashboardExport";

/** The most cells one picture shows (the core has the same limit). */
export const MAX_PICTURE_CELLS = 5000;
export const BROKEN_LINK = "#REF!";
/** How deep pictures of pictures are drawn. */
const MAX_DEPTH = 3;

export interface SourceRange {
  r0: number;
  c0: number;
  r1: number;
  c1: number;
}

export type Font = [string, number];

export interface RangeData {
  /** Size at 100%, in sheet pixels. */
  w: number;
  h: number;
  job: PrintJob;
  showGrid: boolean;
  /** Linked pictures lying over the range, by picture id. */
  nested: Map<number, RangeData | "cycle" | "broken">;
  /** The range grew past the limit and is cut. */
  cut: boolean;
  /** Changes when anything drawn changes. */
  sig: string;
}

/** The sheet and cells a picture's link names; null when broken or unknown. */
export function parseLink(link: string | null | undefined, sheets: string[]): { sheet: number; range: SourceRange } | null {
  const m = /^(?:'((?:[^']|'')+)'|([^'!]+))!\$?([A-Z]+)\$?(\d+)(?::\$?([A-Z]+)\$?(\d+))?$/.exec(link ?? "");
  if (!m) return null;
  const name = (m[1]?.replace(/''/g, "'") ?? m[2]).toLowerCase();
  const sheet = sheets.findIndex((s) => s.toLowerCase() === name);
  if (sheet < 0) return null;
  const col = (s: string) => [...s].reduce((n, c) => n * 26 + c.charCodeAt(0) - 64, 0);
  const [c0, r0] = [col(m[3]), +m[4]];
  const [c1, r1] = m[5] ? [col(m[5]), +m[6]] : [c0, r0];
  return { sheet, range: { r0, c0, r1, c1 } };
}

export const cellCount = (r: SourceRange) => (r.r1 - r.r0 + 1) * (r.c1 - r.c0 + 1);

/** The range cut to the cell limit, rows first. */
export function limitRange(r: SourceRange): SourceRange {
  const cols = Math.min(r.c1 - r.c0 + 1, MAX_PICTURE_CELLS);
  const rows = Math.min(r.r1 - r.r0 + 1, Math.floor(MAX_PICTURE_CELLS / cols));
  return { r0: r.r0, c0: r.c0, r1: r.r0 + rows - 1, c1: r.c0 + cols - 1 };
}

/** Reads all that the range shows. `chain`: the pictures being drawn around it. */
export async function loadRange(sheet: number, wanted: SourceRange, sheets: string[], font: Font, chain: number[] = []): Promise<RangeData> {
  const range = limitRange(wanted);
  const [layout, pictures, shapes, charts, sparklines] = await Promise.all([
    api.layout(sheet) as Promise<SheetLayout>,
    api.pictures(sheet),
    api.shapes(sheet),
    api.charts(sheet),
    api.sparklines(sheet),
  ]);
  const src = new SheetSource(sheet, layout, font);
  const merges: Merge[] = layout.merges.map(([r, c, h, w]) => ({ r, c, h, w }));
  // Cells beside the range may have text that runs into it, and a merge may start before it.
  const near = merges.filter((m) => m.r <= range.r1 && m.r + m.h > range.r0 && m.c <= range.c1 && m.c + m.w > range.c0);
  const r0 = Math.min(range.r0, ...near.map((m) => m.r));
  const c0 = Math.max(1, Math.min(range.c0 - 10, ...near.map((m) => m.c)));
  const viewport = await api.viewport(sheet, r0, c0, range.r1, range.c1 + 10);
  const colWidth = (c: number) => src.cols.size(c);
  const rowHeight = (r: number) => src.rows.size(r);
  const x = axis(range.c0, colWidth);
  const y = axis(range.r0, rowHeight);
  const [w, h] = [x(range.c1 + 1), y(range.r1 + 1)];
  const over = (a: { row: number; col: number; dx: number; dy: number; width: number; height: number }) => {
    const [ax, ay] = [x(a.col) + a.dx, y(a.row) + a.dy];
    return ax < w && ay < h && ax + a.width > 0 && ay + a.height > 0;
  };
  const chartData = await Promise.all(
    charts.filter((c) => over(c.anchor)).map((chart) => api.chartData(chart.id).then((data) => ({ chart, data })).catch(() => null)),
  );
  const shown = pictures.filter((p) => over(p.anchor));
  const nested: RangeData["nested"] = new Map();
  const images = await Promise.all(
    shown.map(async (picture) => {
      if (picture.link) {
        const to = parseLink(picture.link, sheets);
        const inner = !to
          ? ("broken" as const)
          : chain.includes(picture.id) || chain.length >= MAX_DEPTH
            ? ("cycle" as const)
            : await loadRange(to.sheet, to.range, sheets, font, [...chain, picture.id]);
        nested.set(picture.id, inner);
        return { picture, url: "" };
      }
      return { picture, url: await pictureUrl(picture.id).catch(() => "") };
    }),
  );
  const job: PrintJob = {
    title: "",
    file: "",
    ...range,
    colWidth,
    rowHeight,
    cells: new Map(viewport.cells.map((c) => [`${c.row}:${c.col}`, c])),
    merges,
    font,
    charts: chartData.filter((c): c is NonNullable<typeof c> => !!c),
    pictures: images,
    shapes: shapes.filter((s) => over(s.anchor)),
    sparklines: sparklines.filter((s) => s.row >= range.r0 && s.row <= range.r1 && s.col >= range.c0 && s.col <= range.c1),
  };
  const lines = (from: number, to: number, size: (i: number) => number) => Array.from({ length: to - from + 1 }, (_, i) => size(from + i));
  const sig = JSON.stringify([
    range,
    lines(range.r0, range.r1, rowHeight),
    lines(range.c0, range.c1, colWidth),
    viewport.cells,
    merges,
    layout.show_grid_lines,
    job.charts,
    images.map((i) => [i.picture.id, i.picture.anchor]),
    [...nested].map(([id, n]) => [id, typeof n === "string" ? n : n.sig]),
    job.shapes,
    job.sparklines,
  ]);
  return { w, h, job, showGrid: layout.show_grid_lines, nested, cut: cellCount(wanted) > MAX_PICTURE_CELLS, sig };
}

/** The clip and place of one cell's text. */
interface Box {
  x: number;
  y: number;
  w: number;
  h: number;
}

function cellText(job: PrintJob, cell: CellView, at: Box, clip: Box, key: string, span: number, merged: boolean): ReactNode {
  const st: CellStyle = cell.style ?? {};
  if ((st.bar && !st.bar.show_value) || (st.icon && !st.icon.show_value)) return null;
  const color = st.color ?? "#000000";
  let body: ReactNode;
  if (cell.checkbox !== undefined) {
    const side = Math.max(8, Math.min(13, at.h - 4));
    const [bx, by] = [(at.w - side) / 2, (at.h - side) / 2];
    body = (
      <g stroke={color} fill="none">
        <rect x={bx} y={by} width={side} height={side} />
        {cell.checkbox && <path d={`M${bx + 2} ${by + side / 2}l${side / 4} ${side / 4}l${side / 2} ${-side / 2}`} strokeWidth={1.5} />}
      </g>
    );
  } else if (cell.runs) {
    body = <PrintCellDrawing style={{ ...st, diagonal: undefined }} text={cell.text} runs={cell.runs} numeric={cell.numeric} error={cell.error} general={cell.general} base={job.font} w={at.w} h={at.h} span={span > at.w ? span : undefined} merged={merged} />;
  } else {
    if (!cell.text) return null;
    const px = ((st.size ?? job.font[1]) * 4) / 3;
    const font = fontCss(st, job.font, 1);
    const normal = measureIn(fontCss(undefined, job.font, 1), (job.font[1] * 4) / 3);
    const l = layoutCellText({
      text: merged ? cell.text : fittedText(job, cell, span),
      style: st,
      w: span,
      h: at.h,
      px,
      z: 1,
      indent: st.indent ? 3 * normal(" ") : 0,
      numeric: cell.numeric,
      error: cell.error,
      merged,
      measure: measureIn(font, px),
    });
    body = (
      <g fill={color} transform={`translate(${l.cx} ${l.cy}) rotate(${(l.angle * 180) / Math.PI})`} style={{ font: fontCss({ ...st, size: (l.px * 3) / 4 }, job.font, 1) }}>
        {l.pieces.map((p, i) => (
          <text key={i} x={p.x} y={p.y} xmlSpace="preserve">
            {p.t}
          </text>
        ))}
        {l.rules.map((r, i) => (
          <rect key={`r${i}`} x={r.x} y={r.y} width={r.w} height={r.h} />
        ))}
      </g>
    );
  }
  // A viewport in the cell's own coordinates that shows only `clip`.
  return (
    <svg key={key} x={clip.x} y={clip.y} width={clip.w} height={clip.h} viewBox={`${clip.x - at.x} ${clip.y - at.y} ${clip.w} ${clip.h}`} overflow="hidden">
      {body}
    </svg>
  );
}

let ids = 0;

function specialFill(st: CellStyle, b: Box, key: string): ReactNode {
  const css = specialFillCss(st, b.w, b.h);
  const url = css && /url\("([^"]+)"\)/.exec(css)?.[1];
  if (!url) return null;
  if (st.gradient) return <image key={key} href={url} x={b.x} y={b.y} width={b.w} height={b.h} preserveAspectRatio="none" />;
  const size = /width="(\d+)" height="(\d+)"/.exec(decodeURIComponent(url));
  if (!size) return null;
  const id = `lp-pattern-${++ids}`;
  return (
    <g key={key}>
      <pattern id={id} width={+size[1]} height={+size[2]} patternUnits="userSpaceOnUse">
        <image href={url} width={+size[1]} height={+size[2]} />
      </pattern>
      <rect x={b.x} y={b.y} width={b.w} height={b.h} fill={`url(#${id})`} />
    </g>
  );
}

function cells(data: RangeData): ReactNode {
  const { job } = data;
  const x = axis(job.c0, job.colWidth);
  const y = axis(job.r0, job.rowHeight);
  const span = (a: number, b: number) => Array.from({ length: b - a + 1 }, (_, i) => a + i);
  const rows = span(job.r0, job.r1).filter((r) => job.rowHeight(r) > 0);
  const cols = span(job.c0, job.c1).filter((c) => job.colWidth(c) > 0);
  const merged = new Map<string, Merge>();
  for (const m of job.merges) {
    if (m.r > job.r1 || m.c > job.c1 || m.r + m.h <= job.r0 || m.c + m.w <= job.c0) continue;
    for (let r = m.r; r < m.r + m.h; r++) for (let c = m.c; c < m.c + m.w; c++) merged.set(`${r}:${c}`, m);
  }
  const fills: ReactNode[] = [];
  const texts: ReactNode[] = [];
  const borders: ReactNode[] = [];
  const done = new Set<Merge>();
  for (const r of rows) {
    const overflow = rowOverflow(job, r, [{ a: job.c0, b: job.c1, cols }]);
    for (const c of cols) {
      const m = merged.get(`${r}:${c}`);
      if (m && done.has(m)) continue;
      if (m) done.add(m);
      const [ar, ac] = m ? [m.r, m.c] : [r, c];
      const cell = job.cells.get(`${ar}:${ac}`);
      const st = cell?.style;
      const box: Box = {
        x: x(ac),
        y: y(ar),
        w: x(m ? m.c + m.w : c + 1) - x(ac),
        h: y(m ? m.r + m.h : r + 1) - y(ar),
      };
      const key = `${ar}:${ac}`;
      const spills = overflow.anchors.get(c) ?? [];
      if (st?.fill || m) fills.push(<rect key={key} x={box.x} y={box.y} width={box.w - (st?.fill ? 0 : 1)} height={box.h - (st?.fill ? 0 : 1)} fill={st?.fill ?? "#ffffff"} />);
      if (st && (st.gradient || st.pattern)) fills.push(specialFill(st, box, `p${key}`));
      if (st?.bar) {
        const b = st.bar;
        const inner = box.w - 4;
        const from = box.x + 2 + Math.min(b.axis, b.value) * inner;
        const width = Math.max(Math.abs(b.value - b.axis), 0.002) * inner;
        const negative = b.value < b.axis;
        const color = negative ? b.negative : b.color;
        const id = `lp-bar-${++ids}`;
        fills.push(
          <g key={`b${key}`}>
            {b.gradient && (
              <linearGradient id={id} x1={negative ? 1 : 0} x2={negative ? 0 : 1} y1={0} y2={0}>
                <stop offset={0} stopColor={color} />
                <stop offset={1} stopColor="#ffffff" />
              </linearGradient>
            )}
            <rect x={from} y={box.y + 2} width={width} height={Math.max(0, box.h - 5)} fill={b.gradient ? `url(#${id})` : color} stroke={b.gradient ? color : undefined} />
          </g>,
        );
      }
      if (st?.icon) {
        const ic = st.icon;
        fills.push(
          <g key={`i${key}`} style={{ font: `11px ${fontCss(undefined, job.font, 1).replace(/^.*?px /, "")}` }}>
            {Array.from({ length: Math.max(1, ic.max > 1 ? ic.max : 1) }, (_, i) => (
              <text key={i} x={box.x + 2 + i * 12} y={box.y + box.h / 2} dominantBaseline="central" fill={ic.max > 1 && i >= ic.count ? "#d4d4d8" : ic.color}>
                {ICON_GLYPHS[ic.name] ?? "●"}
              </text>
            ))}
          </g>,
        );
      }
      if (cell && !overflow.sources.has(c)) {
        let room = box.w;
        if (!m && st?.align === "centerContinuous" && cell.text) {
          for (let next = c + 1; next <= job.c1; next++) {
            const n = job.cells.get(`${r}:${next}`);
            if (n?.text || n?.style?.align !== "centerContinuous") break;
            room += job.colWidth(next);
          }
        }
        texts.push(cellText(job, cell, box, { ...box, w: room }, `t${key}`, room, !!m));
      }
      for (const s of spills) {
        const at = { x: x(s.c), y: box.y, w: job.colWidth(s.c), h: box.h };
        const clip = { x: x(s.cols[0]), y: box.y, w: s.cols.reduce((n, i) => n + job.colWidth(i), 0), h: box.h };
        // The text covers the grid lines it runs over.
        fills.push(<rect key={`s${s.r}:${s.c}`} x={clip.x} y={clip.y} width={clip.w - 1} height={clip.h - 1} fill="#ffffff" />);
        const own = s.cell.style?.fill;
        if (own && s.cols.includes(s.c)) fills.push(<rect key={`f${s.r}:${s.c}`} x={at.x} y={at.y} width={at.w} height={at.h} fill={own} />);
        // The text is placed by its own cell and runs as far as the clip.
        texts.push(cellText(job, s.cell, at, clip, `o${s.r}:${s.c}`, at.w, false));
      }
      if (!st) continue;
      const side = (b: { style: string; color: string } | undefined, x0: number, y0: number, x1: number, y1: number, name: string) => {
        if (!b) return;
        const width = borderWidth(b.style);
        borders.push(<line key={`${name}${key}`} x1={x0} y1={y0} x2={x1} y2={y1} stroke={b.color} strokeWidth={width} strokeDasharray={borderDash(b.style).join(" ") || undefined} />);
        if (b.style === "double") borders.push(<line key={`${name}d${key}`} x1={x0} y1={y0} x2={x1} y2={y1} stroke="#ffffff" strokeWidth={1} />);
      };
      side(st.border_top, box.x, box.y, box.x + box.w, box.y, "bt");
      side(st.border_bottom, box.x, box.y + box.h, box.x + box.w, box.y + box.h, "bb");
      side(st.border_left, box.x, box.y, box.x, box.y + box.h, "bl");
      side(st.border_right, box.x + box.w, box.y, box.x + box.w, box.y + box.h, "br");
      if (st.diagonal) {
        const d = { stroke: st.diagonal.color, strokeWidth: borderWidth(st.diagonal.style), strokeDasharray: borderDash(st.diagonal.style).join(" ") || undefined };
        if (st.diagonal_down) borders.push(<line key={`dd${key}`} x1={box.x} y1={box.y} x2={box.x + box.w} y2={box.y + box.h} {...d} />);
        if (st.diagonal_up) borders.push(<line key={`du${key}`} x1={box.x} y1={box.y + box.h} x2={box.x + box.w} y2={box.y} {...d} />);
      }
    }
  }
  return (
    <>
      {data.showGrid && (
        <path
          stroke="#d4d4d4"
          fill="none"
          d={[...rows.map((r) => `M0 ${y(r + 1) - 0.5}H${data.w}`), ...cols.map((c) => `M${x(c + 1) - 0.5} 0V${data.h}`)].join("")}
        />
      )}
      {fills}
      {texts}
      {borders}
    </>
  );
}

/** Pictures, sparklines, shapes and charts over the range, as the sheet stacks them. */
function objects(data: RangeData): ReactNode {
  const { job } = data;
  const x = axis(job.c0, job.colWidth);
  const y = axis(job.r0, job.rowHeight);
  const at = (a: { row: number; col: number; dx: number; dy: number }) => `translate(${x(a.col) + a.dx} ${y(a.row) + a.dy})`;
  return (
    <>
      {job.pictures.map(({ picture: p, url }) => {
        const inner = data.nested.get(p.id);
        const { width, height } = p.anchor;
        return (
          <g key={`p${p.id}`} transform={at(p.anchor)}>
            {inner === undefined ? <image href={url} width={width} height={height} preserveAspectRatio="none" /> : <PictureFace data={inner} width={width} height={height} />}
          </g>
        );
      })}
      {(job.sparklines ?? []).map((s) => (
        <g key={`k${s.row}:${s.col}`} transform={`translate(${x(s.col)} ${y(s.row)})`}>
          <SparklineSvg s={s} w={job.colWidth(s.col)} h={job.rowHeight(s.row)} />
        </g>
      ))}
      {(job.shapes ?? []).map((s) => {
        const { width, height } = s.anchor;
        const pad = s.kind === "line" || s.kind === "arrow" ? 6 : 0;
        const lines = s.text && !pad ? s.text.split("\n") : [];
        const px = (s.font_size * 4) / 3;
        const top = s.valign === "ctr" ? (height - lines.length * px * 1.25) / 2 : s.valign === "b" ? height - lines.length * px * 1.25 - 4 : 4;
        const [tx, anchor] = s.align === "ctr" ? [width / 2, "middle" as const] : s.align === "r" ? [width - 7, "end" as const] : [7, "start" as const];
        return (
          <g key={`s${s.id}`} transform={at(s.anchor)}>
            <g transform={`translate(${-pad} ${-pad})`}>
              <ShapeFigure shape={s} w={width} h={height} />
            </g>
            <g fill={s.text_color} style={{ font: fontCss({ size: s.font_size, bold: s.bold }, job.font, 1) }}>
              {lines.map((line, i) => (
                <text key={i} x={tx} y={top + i * px * 1.25 + px} textAnchor={anchor}>
                  {line}
                </text>
              ))}
            </g>
          </g>
        );
      })}
      {job.charts.map(({ chart, data: series }) => {
        const { width, height } = chart.anchor;
        return (
          <g key={`c${chart.id}`} transform={at(chart.anchor)}>
            <rect width={width} height={height} fill="#ffffff" stroke="#d4d4d8" />
            {ChartSvg({ ...chartSettings(chart), data: series, width, height })}
          </g>
        );
      })}
    </>
  );
}

/** What a linked picture shows, filling `width` × `height`. */
export function PictureFace(props: { data: RangeData | "cycle" | "broken"; width: number | string; height: number | string }) {
  const { data, width, height } = props;
  if (typeof data === "string") {
    return (
      <svg xmlns="http://www.w3.org/2000/svg" className="linked-face" width={width} height={height}>
        <rect width="100%" height="100%" fill={data === "broken" ? "#ffffff" : "#f4f4f5"} stroke="#a1a1aa" />
        {data === "broken" && (
          <text x="50%" y="50%" textAnchor="middle" dominantBaseline="central" fill="#b91c1c" style={{ font: "bold 14px sans-serif" }}>
            #REF!
          </text>
        )}
      </svg>
    );
  }
  return (
    <svg xmlns="http://www.w3.org/2000/svg" className="linked-face" width={width} height={height} viewBox={`0 0 ${data.w || 1} ${data.h || 1}`} preserveAspectRatio="none" overflow="hidden">
      <rect width={data.w} height={data.h} fill="#ffffff" />
      {cells(data)}
      {objects(data)}
      {data.cut && (
        <text x={4} y={data.h - 4} fill="#b45309" style={{ font: "11px sans-serif" }}>
          {tr("그림으로 보일 수 있는 범위는 5000칸까지입니다")}
        </text>
      )}
    </svg>
  );
}

/** The face as an SVG document. */
export function rangeSvg(data: RangeData): string {
  return renderToStaticMarkup(<PictureFace data={data} width={data.w} height={data.h} />);
}

export interface Shot {
  /** PNG data URL. */
  png: string;
  /** Size at 100%. */
  width: number;
  height: number;
}

export async function shoot(data: RangeData): Promise<Shot> {
  const [width, height] = [Math.max(1, Math.round(data.w)), Math.max(1, Math.round(data.h))];
  return { png: await svgToPng({ svg: rangeSvg(data), width, height }), width, height };
}

export async function copyPng(png: string): Promise<void> {
  const bytes = Uint8Array.from(atob(png.slice(png.indexOf(",") + 1)), (c) => c.charCodeAt(0));
  await navigator.clipboard.write([new ClipboardItem({ "image/png": new Blob([bytes], { type: "image/png" }) })]);
}

/** The live contents of the linked pictures; an entry changes only when what it shows does. */
export function useLinkedPictures(pictures: Picture[], sheets: string[], font: Font | undefined, version: unknown) {
  const [faces, setFaces] = useState(new Map<number, RangeData | "broken">());
  const known = useRef(faces);
  const sheetKey = sheets.join("\n");
  useEffect(() => {
    let alive = true;
    const linked = pictures.filter((p) => p.link);
    if (!linked.length || !font) return;
    void Promise.all(
      linked.map(async (p) => {
        const to = parseLink(p.link, sheets);
        const data = to ? await loadRange(to.sheet, to.range, sheets, font, [p.id]).catch(() => null) : ("broken" as const);
        return [p.id, data] as const;
      }),
    ).then((loaded) => {
      if (!alive) return;
      const next = new Map<number, RangeData | "broken">();
      let changed = loaded.length !== known.current.size;
      for (const [id, data] of loaded) {
        const old = known.current.get(id);
        const same = old !== undefined && (data === null || (typeof data === "string" ? old === data : typeof old !== "string" && old.sig === data.sig));
        const keep = same ? old : data;
        if (!same) changed = true;
        if (keep !== null) next.set(id, keep);
      }
      if (changed) {
        known.current = next;
        setFaces(next);
      }
    });
    return () => {
      alive = false;
    };
    // The sheet names stand for `sheets`, a new array on every book update.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pictures, sheetKey, font?.[0], font?.[1], version]);
  return faces;
}

/**
 * Before saving: the stored image of every linked picture is what it shows now,
 * for programs that do not draw the link. Returns how many are broken.
 */
export async function refreshPictureSnapshots(sheets: string[], font: Font): Promise<number> {
  let broken = 0;
  for (const p of await api.linkedPictures()) {
    const to = parseLink(p.link, sheets);
    if (!to) {
      broken++;
      continue;
    }
    const data = await loadRange(to.sheet, to.range, sheets, font, [p.id]);
    await api.setPictureSnapshot(p.id, (await shoot(data)).png);
  }
  return broken;
}
