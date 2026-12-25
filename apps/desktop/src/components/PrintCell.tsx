/** Printing cells whose text or fill needs more than CSS text (rotation,
 * indents, justified text, patterns, diagonals), drawn as SVG from the same
 * layout as the grid. */
import type { CellStyle, TextRun } from "../api";
import { fontCss } from "../grid/Grid";
import { fitGeneral } from "../grid/general";
import { borderDash, borderWidth, diagonals } from "../grid/cellFill";
import { layoutCellText, needsLayout, type Measure } from "../grid/cellText";
import { layoutRichText } from "../grid/richLayout";

let canvas: CanvasRenderingContext2D | null | undefined;

/** The width of a text; an estimate where there is no canvas. */
export function measureIn(font: string, px: number): Measure {
  if (canvas === undefined) canvas = typeof document === "undefined" ? null : (document.createElement("canvas").getContext?.("2d") ?? null);
  const ctx = canvas;
  if (!ctx) return (t) => [...t].reduce((w, c) => w + (c === " " ? 0.33 : c > "\u1100" ? 0.95 : 0.56) * px, 0);
  return (t) => {
    ctx.font = font;
    return ctx.measureText(t).width;
  };
}

export function hasCellDrawing(st: CellStyle | undefined): boolean {
  return needsLayout(st) || !!st?.diagonal;
}

/** The layout of a cell's text on paper, at 100%. */
export function printLayout(p: { style: CellStyle; text: string; runs?: TextRun[]; numeric?: boolean; error?: boolean; merged?: boolean; general?: number; base: [string, number]; w: number; h: number }) {
  const { style: st, base, w, h } = p;
  const px = ((st.size ?? base[1]) * 4) / 3;
  const font = fontCss(st, base, 1);
  const [normal, normalPx] = [fontCss(undefined, base, 1), (base[1] * 4) / 3];
  const step = st.indent ? 3 * measureIn(normal, normalPx)(" ") : 0;
  const at = (style: CellStyle, height: number) => fontCss({ ...style, size: (height * 3) / 4 }, base, 1);
  const rich =
    p.text && p.runs
      ? layoutRichText({ runs: p.runs, style: st, w, h, z: 1, indent: step, merged: p.merged, baseSize: base[1], measure: (t, style, height) => measureIn(at(style, height), height)(t) })
      : null;
  const general = p.general;
  const l =
    p.text && !rich && needsLayout(st)
      ? layoutCellText({
          text: p.text,
          style: st,
          w,
          h,
          px,
          z: 1,
          indent: step,
          numeric: p.numeric,
          error: p.error,
          merged: p.merged,
          measure: measureIn(font, px),
          fit: general === undefined || st.shrink ? undefined : (room, measure) => fitGeneral(general, (t) => measure(t) <= room),
        })
      : null;
  return { rich, l, at };
}

export function PrintCellDrawing(props: { style: CellStyle; text: string; runs?: TextRun[]; numeric?: boolean; error?: boolean; merged?: boolean; general?: number; base: [string, number]; w: number; h: number; /** Room of the cells it is centered over. */ span?: number; /** Draws over neighbours: the drawing is `width` wide and the cell starts `offset` into it. */ over?: { offset: number; width: number } }) {
  const { style: st, base, w, h } = props;
  const width = props.span ?? w;
  const { rich, l, at } = printLayout({ ...props, w: width });
  const out = props.over?.width ?? width;
  const color = st.color ?? "#000000";
  return (
    <svg className="print-drawing" width={out} height={h} viewBox={`${0 - (props.over?.offset ?? 0)} 0 ${out} ${h}`}>
      {rich && (
        <g transform={`translate(${rich.cx} ${rich.cy}) rotate(${(rich.angle * 180) / Math.PI})`}>
          {rich.pieces.map((p, i) => (
            <text key={i} x={p.x} y={p.y} xmlSpace="preserve" fill={p.style.color ?? "#000000"} style={{ font: at(p.style, p.px) }}>
              {p.t}
            </text>
          ))}
          {rich.rules.map((r, i) => (
            <rect key={`r${i}`} x={r.x} y={r.y} width={r.w} height={r.h} fill={r.style.color ?? "#000000"} />
          ))}
        </g>
      )}
      {l && (
        <g fill={color} transform={`translate(${l.cx} ${l.cy}) rotate(${(l.angle * 180) / Math.PI})`} style={{ font: fontCss({ ...st, size: (l.px * 3) / 4 }, base, 1) }}>
          {l.pieces.map((p, i) => (
            <text key={i} x={p.x} y={p.y} xmlSpace="preserve">
              {p.t}
            </text>
          ))}
          {l.rules.map((r, i) => (
            <rect key={`r${i}`} x={r.x} y={r.y} width={r.w} height={r.h} />
          ))}
        </g>
      )}
      {st.diagonal &&
        diagonals(st, w, h).map(([x1, y1, x2, y2], i) => (
          <line key={`d${i}`} x1={x1} y1={y1} x2={x2} y2={y2} stroke={st.diagonal!.color} strokeWidth={borderWidth(st.diagonal!.style)} strokeDasharray={borderDash(st.diagonal!.style).join(" ") || undefined} />
        ))}
    </svg>
  );
}
