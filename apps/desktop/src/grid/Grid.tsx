// Canvas grid with Excel's look and mouse behaviour. It draws only what is visible
// (any sheet size), and supports frozen panes, merged cells, borders, fonts, wrapping,
// zoom, the fill handle, and the coloured reference boxes of the formula being edited.
//
// The grid owns scrolling and the in-progress mouse gestures that need pixel state
// (column resize, fill-handle drag). Selection and editing live in the app, which
// receives the gestures through callbacks.
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import type { CellStyle } from "../api";
import { REF_COLORS } from "../formula";
import { MAX_SCROLL_PX, type Pos, type Range } from "./model";
import { mainRange, rangesOf, type Selection } from "./selection";
import type { CellData, GridSource, Merge } from "./sources";
import { fitGeneral } from "./general";
import { checkboxRect, drawCheckbox } from "./checkbox";
import { borderDash, borderWidth, drawDiagonals, drawSpecialFill, hasSpecialFill } from "./cellFill";
import { drawRichLayout, layoutRichText } from "./richLayout";
import { layoutOverflow, spillColumns } from "./spill";
import { drawPagePreview, pageLineAt, type PageDrag, type PageLine, type PagePreview } from "./pageBreakView";
import { tr } from "../i18n";
import { drawLayout, layoutCellText, needsLayout, wrapLines } from "./cellText";

/** Fitted General texts, by value, font and room. */
const generalCache = new Map<string, string | null>();

export type { Selection } from "./selection";

export interface RefBox {
  range: Range;
  color: number;
}

export type Hit = {
  area: "corner" | "colHeader" | "rowHeader" | "cell";
  r: number;
  c: number;
  /** The press was on a checkbox. */
  box?: boolean;
};

export interface CellRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

interface Props {
  source: GridSource;
  selection: Selection;
  zoom: number;
  /** Cell to keep in view (active cell or the moving point-mode reference). */
  scrollTarget: Pos;
  refBoxes?: RefBox[];
  copyRange?: Range | Range[] | null;
  /** 서식 복사 is on: the cells show the brush pointer. */
  painting?: boolean;
  /** Renders the cell editor / key catcher over this cell. */
  editorAt: Pos;
  renderEditor(rect: CellRect, font: string): ReactNode;
  onCellDown(hit: Hit, e: React.MouseEvent): void;
  onCellDrag(hit: Hit): void;
  onCellUp(): void;
  onDoubleClick(hit: Hit): void;
  onContextMenu(hit: Hit, x: number, y: number): void;
  onAutoFill?(source: Range, target: Range): void;
  onColumnResize?(c: number, width: number, done: boolean): void;
  onRowResize?(r: number, height: number, done: boolean): void;
  onAutoFitColumn?(c: number): void;
  onZoom?(z: number): void;
  /** Rows that fit on screen, for PageUp/PageDown. */
  onPageSize?(rows: number): void;
  /** Mouse over a cell (memo tooltips), or null when it leaves the grid. */
  onHover?(hit: Hit | null): void;
  /** Floating objects (charts) drawn over the cells; positions relative to the cell area. */
  renderOverlay?(geo: OverlayGeometry): ReactNode;
  /** AutoFilter buttons in a header row; `active` columns show the filtered icon. */
  filterButtons?: { row: number; c0: number; c1: number; active: number[] } | null;
  onFilterButton?(col: number, x: number, y: number): void;
  /** In-cell list arrow (data validation) next to this cell. */
  listButton?: Pos | null;
  onListButton?(x: number, y: number): void;
  /** Outline levels (그룹) of rows and columns: index → level. */
  outline?: { rows: Map<number, number>; cols: Map<number, number>; maxRow: number; maxCol: number } | null;
  onOutlineToggle?(rows: boolean, index: number, level: number, collapse: boolean): void;
  onOutlineLevel?(rows: boolean, level: number): void;
  /** Page breaks to draw: the first row / column of each new page. */
  pageBreaks?: { rows: number[]; cols: number[]; manualRows: number[]; manualCols: number[] } | null;
  /** 페이지 나누기 미리 보기, in place of the lines above. */
  pagePreview?: PagePreview | null;
  onPageDrag?(drag: PageDrag): void;
}

export interface OverlayGeometry {
  /** A cell's rectangle relative to the top-left of the cell area. */
  cellRect(r: number, c: number): CellRect;
  zoom: number;
  width: number;
  height: number;
  /** The cells on screen: the scrolled area and the frozen rows and columns. */
  panes?: { r0: number; c0: number; r1: number; c1: number }[];
}

const BRUSH_CURSOR = `url("data:image/svg+xml,${encodeURIComponent(
  '<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24"><path d="M5 1v18M1 10h8" stroke="#000" stroke-width="1.5" fill="none"/><path d="M14 4h6v6h-2v4h-2v-4h-2z" fill="#e8b04b" stroke="#000"/></svg>',
)}") 5 10, copy`;

export const ICON_GLYPHS: Record<string, string> = {
  ArrowUp: "⬆",
  ArrowRight: "➡",
  ArrowDown: "⬇",
  ArrowAngleUp: "⬈",
  ArrowAngleDown: "⬊",
  Circle: "●",
  TriangleUp: "▲",
  TriangleDown: "▼",
  TriangleUpFilled: "▲",
  TriangleDownFilled: "▼",
  FlatRectangle: "▬",
  Rhombus: "◆",
  Flag: "⚑",
  Check: "✔",
  Cross: "✖",
  Exclamation: "❗",
  Star: "★",
  Heart: "♥",
  ThumbsUp: "▲",
  ThumbsDown: "▼",
};


export const UI_FONT = '"맑은 고딕", "Malgun Gothic", "Apple SD Gothic Neo", "Noto Sans KR", sans-serif';

export function fontCss(style: CellStyle | undefined, base: [string, number], zoom: number): string {
  const family = style?.font ?? base[0];
  const pt = style?.size ?? base[1];
  const px = ((pt * 4) / 3) * zoom;
  return `${style?.italic ? "italic " : ""}${style?.bold ? "bold " : ""}${px.toFixed(2)}px "${family}", ${UI_FONT}`;
}

export function Grid(props: Props) {
  const { source, selection, zoom: z } = props;
  const scrollRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [size, setSize] = useState({ w: 800, h: 600 });
  const [scroll, setScroll] = useState({ top: 0, left: 0 });
  const [, setTick] = useState(0);
  const [fillTarget, setFillTarget] = useState<Range | null>(null);
  const [dash, setDash] = useState(0);
  const gesture = useRef<
    | null
    | { kind: "select" }
    | { kind: "fill"; source: Range }
    | { kind: "colResize"; c: number; startX: number; startW: number }
    | { kind: "rowResize"; r: number; startY: number; startH: number }
    | { kind: "page"; line: PageLine }
  >(null);
  const [pageDrag, setPageDrag] = useState<PageDrag | null>(null);

  const rows = source.rows;
  const cols = source.cols;
  const fr = Math.min(source.frozenRows, rows.count);
  const fc = Math.min(source.frozenCols, cols.count);
  const hz = Math.max(0.75, Math.min(z, 1.5));
  const ol = props.outline;
  const OL = Math.round(14 * hz);
  const gutterW = ol && ol.maxRow > 0 ? OL * (ol.maxRow + 1) + 4 : 0;
  const gutterH = ol && ol.maxCol > 0 ? OL * (ol.maxCol + 1) + 4 : 0;
  const headH = Math.round(20 * hz);
  const numW = Math.round(Math.max(34, String(rows.count).length * 7 + 14) * hz);
  const HEADER_H = gutterH + headH;
  const rowHeaderW = gutterW + numW;

  // Unzoomed geometry of frozen panes and the scrolling region.
  const frozenH = rows.offset(fr + 1);
  const frozenW = cols.offset(fc + 1);
  const scrollTotalH = rows.total() - frozenH;
  const scrollTotalW = cols.total() - frozenW;
  const viewH = Math.max(0, size.h - HEADER_H - frozenH * z);
  const viewW = Math.max(0, size.w - rowHeaderW - frozenW * z);
  const bodyH = viewH / z;
  const bodyW = viewW / z;

  // Very tall sheets are compressed so the scroll area stays within browser limits.
  const scrollAreaH = Math.min(scrollTotalH * z, MAX_SCROLL_PX);
  const yRatio =
    scrollTotalH * z > MAX_SCROLL_PX && scrollAreaH > viewH ? (scrollTotalH * z - viewH) / (scrollAreaH - viewH) : 1;
  const scrollY = (scroll.top * yRatio) / z;
  const scrollX = scroll.left / z;
  const topForScrollY = (y: number) => (y * z) / yRatio;

  const rowY = useCallback(
    (r: number) => (r <= fr ? HEADER_H + rows.offset(r) * z : HEADER_H + (rows.offset(r) - scrollY) * z),
    [fr, HEADER_H, rows, z, scrollY],
  );
  const colX = useCallback(
    (c: number) => (c <= fc ? rowHeaderW + cols.offset(c) * z : rowHeaderW + (cols.offset(c) - scrollX) * z),
    [fc, rowHeaderW, cols, z, scrollX],
  );

  const firstRow = Math.max(fr + 1, rows.indexAt(frozenH + scrollY));
  const lastRow = Math.min(rows.count, rows.indexAt(frozenH + scrollY + bodyH) + 1);
  const firstCol = Math.max(fc + 1, cols.indexAt(frozenW + scrollX));
  const lastCol = Math.min(cols.count, cols.indexAt(frozenW + scrollX + bodyW) + 1);

  useEffect(() => {
    const redraw = () => setTick((t) => t + 1);
    window.addEventListener("cellx-theme", redraw);
    return () => window.removeEventListener("cellx-theme", redraw);
  }, []);
  useEffect(() => source.subscribe(() => setTick((t) => t + 1)), [source]);

  useEffect(() => {
    if (fr) source.request(1, fc ? 1 : firstCol, fr, lastCol);
    if (fc) source.request(firstRow, 1, lastRow, fc);
    source.request(firstRow, firstCol, lastRow, lastCol);
    source.grow?.(lastRow, lastCol);
  }, [source, firstRow, firstCol, lastRow, lastCol, fr, fc]);

  const pageSize = Math.max(1, Math.floor(bodyH / rows.defaultSize) - 1);
  const onPageSize = props.onPageSize;
  useEffect(() => {
    onPageSize?.(pageSize);
  }, [pageSize, onPageSize]);

  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setSize({ w: el.clientWidth, h: el.clientHeight }));
    ro.observe(el);
    setSize({ w: el.clientWidth, h: el.clientHeight });
    return () => ro.disconnect();
  }, []);

  // Marching ants around the copied range.
  useEffect(() => {
    if (!props.copyRange) return;
    const id = setInterval(() => setDash((d) => (d + 1) % 8), 120);
    return () => clearInterval(id);
  }, [props.copyRange]);

  const setScrollTo = useCallback((top: number, left: number) => {
    const el = scrollRef.current;
    if (!el) return;
    el.scrollTop = top;
    el.scrollLeft = left;
    setScroll({ top: el.scrollTop, left: el.scrollLeft });
  }, []);

  // Keep the target cell visible.
  const target = props.scrollTarget;
  useEffect(() => {
    let y = scrollY;
    let x = scrollX;
    if (target.r > fr) {
      const top = rows.offset(target.r) - frozenH;
      const bottom = top + rows.size(target.r);
      if (top < y) y = top;
      else if (bottom > y + bodyH) y = bottom - bodyH;
    }
    if (target.c > fc) {
      const left = cols.offset(target.c) - frozenW;
      const right = left + cols.size(target.c);
      if (left < x) x = left;
      else if (right > x + bodyW) x = right - bodyW;
    }
    if (Math.abs(y - scrollY) > 0.5 || Math.abs(x - scrollX) > 0.5)
      setScrollTo(topForScrollY(Math.max(0, y)), Math.max(0, x) * z);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [target.r, target.c]);

  // ------------------------------------------------------------------ geometry helpers
  const cellRect = useCallback(
    (r: number, c: number, m?: Merge): CellRect => {
      const r1 = m ? m.r + m.h - 1 : r;
      const c1 = m ? m.c + m.w - 1 : c;
      const x = colX(m ? m.c : c);
      const y = rowY(m ? m.r : r);
      return { x, y, w: colX(c1) + cols.size(c1) * z - x, h: rowY(r1) + rows.size(r1) * z - y };
    },
    [colX, rowY, cols, rows, z],
  );

  const rangeRect = (rg: Range): CellRect => {
    const a = cellRect(rg.r0, rg.c0);
    const b = cellRect(rg.r1, rg.c1);
    return { x: a.x, y: a.y, w: b.x + b.w - a.x, h: b.y + b.h - a.y };
  };

  const filterButtonRect = (r: number, c: number): CellRect | null => {
    const rc = cellRect(r, c);
    const size = Math.min(17 * z, rc.h - 2, rc.w - 2);
    if (size < 6) return null;
    return { x: rc.x + rc.w - size - 1, y: rc.y + rc.h - size - 1, w: size, h: size };
  };
  const listButtonRect = (p: Pos): CellRect | null => {
    const rc = cellRect(p.r, p.c, source.mergeAt(p.r, p.c));
    const size = Math.min(17 * z, rc.h);
    return { x: rc.x + rc.w + 1, y: rc.y + rc.h - size, w: size, h: size };
  };
  const inside = (b: CellRect | null, x: number, y: number) => !!b && x >= b.x && x <= b.x + b.w && y >= b.y && y <= b.y + b.h;

  /** A selection grown to cover any merged cell it touches (Excel behaviour). */
  const expandForMerges = (rg: Range): Range => {
    const out = { ...rg };
    if ((out.r1 - out.r0) * (out.c1 - out.c0) > 40_000) return out;
    for (let pass = 0; pass < 3; pass++) {
      for (let r = out.r0; r <= out.r1; r++) {
        for (const c of [out.c0, out.c1]) {
          const m = source.mergeAt(r, c);
          if (m) {
            out.r0 = Math.min(out.r0, m.r);
            out.c0 = Math.min(out.c0, m.c);
            out.r1 = Math.max(out.r1, m.r + m.h - 1);
            out.c1 = Math.max(out.c1, m.c + m.w - 1);
          }
        }
      }
      for (let c = out.c0; c <= out.c1; c++) {
        for (const r of [out.r0, out.r1]) {
          const m = source.mergeAt(r, c);
          if (m) {
            out.r0 = Math.min(out.r0, m.r);
            out.c0 = Math.min(out.c0, m.c);
            out.r1 = Math.max(out.r1, m.r + m.h - 1);
            out.c1 = Math.max(out.c1, m.c + m.w - 1);
          }
        }
      }
    }
    return out;
  };

  // ------------------------------------------------------------------ drawing
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const dpr = window.devicePixelRatio || 1;
    canvas.width = Math.floor(size.w * dpr);
    canvas.height = Math.floor(size.h * dpr);
    canvas.style.width = `${size.w}px`;
    canvas.style.height = `${size.h}px`;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

    const dark = document.documentElement.dataset.theme === "dark";
    const ACCENT = dark ? "#a5b4fc" : "#4f46e5";
    const bg = dark ? "#191c23" : "#ffffff";
    const gridLine = dark ? "#373e4b" : "#d4d4d4";
    const headerBg = dark ? "#252a34" : "#f3f3f3";
    const headerSel = dark ? "#35436a" : "#e1e1e9";
    const headerText = dark ? "#e3e8f2" : "#444444";
    const textColor = dark ? "#f1f5f9" : "#000000";
    const allRanges = rangesOf(selection);
    const multi = allRanges.length > 1;
    const sel = expandForMerges(mainRange(selection));
    const selectedRanges = multi ? [...allRanges, sel] : [sel];
    const baseFont = source.font;

    ctx.fillStyle = bg;
    ctx.fillRect(0, 0, size.w, size.h);

    const list = (a: number, b: number) => {
      const out: number[] = [];
      for (let i = a; i <= b; i++) out.push(i);
      return out;
    };
    const scrollRows = list(firstRow, lastRow);
    const scrollCols = list(firstCol, lastCol);
    const frozenRows = list(1, fr);
    const frozenCols = list(1, fc);

    const bodyX0 = rowHeaderW + frozenW * z;
    const bodyY0 = HEADER_H + frozenH * z;
    const regions: { rs: number[]; cs: number[]; clip: [number, number, number, number] }[] = [];
    if (fr && fc) regions.push({ rs: frozenRows, cs: frozenCols, clip: [rowHeaderW, HEADER_H, frozenW * z, frozenH * z] });
    if (fr) regions.push({ rs: frozenRows, cs: scrollCols, clip: [bodyX0, HEADER_H, size.w - bodyX0, frozenH * z] });
    if (fc) regions.push({ rs: scrollRows, cs: frozenCols, clip: [rowHeaderW, bodyY0, frozenW * z, size.h - bodyY0] });
    regions.push({ rs: scrollRows, cs: scrollCols, clip: [bodyX0, bodyY0, size.w - bodyX0, size.h - bodyY0] });

    const isEmpty = (r: number, c: number) => !source.cell(r, c)?.text && !source.mergeAt(r, c);

    for (const reg of regions) {
      ctx.save();
      ctx.beginPath();
      ctx.rect(...reg.clip);
      ctx.clip();

      if (source.showGrid) {
        ctx.strokeStyle = gridLine;
        ctx.lineWidth = 1;
        ctx.beginPath();
        for (const r of reg.rs) {
          if (rows.size(r) === 0) continue;
          const y = Math.round(rowY(r) + rows.size(r) * z) - 0.5;
          ctx.moveTo(reg.clip[0], y);
          ctx.lineTo(reg.clip[0] + reg.clip[2], y);
        }
        for (const c of reg.cs) {
          if (cols.size(c) === 0) continue;
          const x = Math.round(colX(c) + cols.size(c) * z) - 0.5;
          ctx.moveTo(x, reg.clip[1]);
          ctx.lineTo(x, reg.clip[1] + reg.clip[3]);
        }
        ctx.stroke();
      }

      // Fills and merged-cell backgrounds hide grid lines, as in Excel.
      const seenMerges = new Set<Merge>();
      const items: { r: number; c: number; rect: CellRect; cell: CellData | undefined; merge?: Merge }[] = [];
      for (const r of reg.rs) {
        if (rows.size(r) === 0) continue;
        for (const c of reg.cs) {
          if (cols.size(c) === 0) continue;
          const m = source.mergeAt(r, c);
          if (m) {
            if (seenMerges.has(m)) continue;
            seenMerges.add(m);
            const rect = cellRect(m.r, m.c, m);
            const cell = source.cell(m.r, m.c);
            ctx.fillStyle = cell?.style?.fill ?? (cell?.style?.color ? "#ffffff" : bg);
            ctx.fillRect(rect.x, rect.y, rect.w - 1, rect.h - 1);
            if (cell?.style && hasSpecialFill(cell.style)) drawSpecialFill(ctx, cell.style, rect.x, rect.y, rect.w - 1, rect.h - 1);
            items.push({ r: m.r, c: m.c, rect, cell, merge: m });
            continue;
          }
          const cell = source.cell(r, c);
          const rect = cellRect(r, c);
          if (cell?.style?.fill) {
            ctx.fillStyle = cell.style.fill;
            ctx.fillRect(rect.x - 0.5, rect.y - 0.5, rect.w, rect.h);
            if (hasSpecialFill(cell.style)) drawSpecialFill(ctx, cell.style, rect.x - 0.5, rect.y - 0.5, rect.w, rect.h);
          }
          if (cell) items.push({ r, c, rect, cell });
        }
      }

      // Conditional formatting: data bars and icons.
      for (const it of items) {
        const st = it.cell?.style;
        if (!st?.bar && !st?.icon) continue;
        const { rect } = it;
        if (st.bar) {
          const b = st.bar;
          const inner = rect.w - 4 * z;
          const a = Math.min(b.axis, b.value);
          const e = Math.max(b.axis, b.value);
          const x = rect.x + 2 * z + a * inner;
          const w = Math.max(e - a, 0.002) * inner;
          const neg = b.value < b.axis;
          const color = neg ? b.negative : b.color;
          if (b.gradient) {
            const g = ctx.createLinearGradient(x, 0, x + w, 0);
            g.addColorStop(neg ? 1 : 0, color);
            g.addColorStop(neg ? 0 : 1, "#ffffff");
            ctx.fillStyle = g;
          } else ctx.fillStyle = color;
          ctx.fillRect(x, rect.y + 2 * z, w, rect.h - 5 * z);
          if (b.gradient) {
            ctx.strokeStyle = color;
            ctx.lineWidth = 1;
            ctx.strokeRect(x + 0.5, rect.y + 2 * z + 0.5, w - 1, rect.h - 5 * z - 1);
          }
        }
        if (st.icon) {
          const ic = st.icon;
          const glyph = ICON_GLYPHS[ic.name] ?? "●";
          ctx.font = `${Math.round(11 * z)}px ${UI_FONT}`;
          ctx.textAlign = "left";
          ctx.textBaseline = "middle";
          let x = rect.x + 2 * z;
          const y = rect.y + rect.h / 2;
          const n = ic.max > 1 ? ic.max : 1;
          for (let i = 0; i < n; i++) {
            ctx.fillStyle = ic.max > 1 && i >= ic.count ? "#d4d4d8" : ic.color;
            ctx.fillText(glyph, x, y);
            x += 12 * z;
          }
          ctx.textBaseline = "alphabetic";
        }
      }

      // Text.
      ctx.textBaseline = "alphabetic";
      // Text goes on over the empty cells beside its own; their background
      // hides the grid lines. Returns where it may be drawn.
      const spill = (it: (typeof items)[number], align: string, needed: number): [number, number] => {
        const { rect } = it;
        const { from, to } = spillColumns({
          c: it.c,
          align: align === "right" || align === "center" ? align : "left",
          needed,
          width: (c) => cols.size(c) * z,
          isEmpty: (c) => isEmpty(it.r, c),
          count: cols.count,
        });
        let [clipX, clipW] = [rect.x, rect.w];
        for (let c = from; c <= to; c++) {
          if (c === it.c) continue;
          if (c < it.c) clipX -= cols.size(c) * z;
          clipW += cols.size(c) * z;
        }
        if (clipW > rect.w) {
          ctx.fillStyle = bg;
          ctx.fillRect(clipX, rect.y, clipW - 1, rect.h - 1);
          const st = it.cell?.style;
          if (st?.fill) {
            ctx.fillStyle = st.fill;
            ctx.fillRect(rect.x, rect.y, rect.w - 1, rect.h - 1);
            if (hasSpecialFill(st)) drawSpecialFill(ctx, st, rect.x, rect.y, rect.w - 1, rect.h - 1);
          }
        }
        return [clipX, clipW];
      };
      const bridgeMark = (rect: CellRect) => {
        // A small mark: this value is computed by the data engine.
        ctx.fillStyle = ACCENT;
        ctx.beginPath();
        ctx.moveTo(rect.x + rect.w - 1, rect.y);
        ctx.lineTo(rect.x + rect.w - 1 - 5 * z, rect.y);
        ctx.lineTo(rect.x + rect.w - 1, rect.y + 5 * z);
        ctx.closePath();
        ctx.fill();
      };
      // One indent step is three spaces of the default font (ECMA-376 §18.8.1).
      let indentStep = 0;
      const indentWidth = () => {
        if (!indentStep) {
          ctx.font = fontCss(undefined, baseFont, z);
          indentStep = 3 * ctx.measureText(" ").width;
        }
        return indentStep;
      };
      /** Rotated, indented, shrunk, justified… text (see `cellText.ts`). */
      const drawFormatted = (it: (typeof items)[number], cell: CellData, st: CellStyle) => {
        const { rect } = it;
        let w = rect.w;
        if (st.align === "centerContinuous" && !it.merge) {
          // Centered over the empty cells after it that ask for the same.
          for (let c = it.c + 1; c <= cols.count && !source.cell(it.r, c)?.text && source.cell(it.r, c)?.style?.align === "centerContinuous"; c++) {
            const cw = cols.size(c) * z;
            if (!st.fill && !source.cell(it.r, c)?.style?.fill) {
              ctx.fillStyle = bg;
              ctx.fillRect(rect.x + w - 1, rect.y, 1, rect.h - 1);
            }
            w += cw;
          }
        }
        const step = st.indent ? indentWidth() : 0;
        const at = (style: CellStyle, px: number) => fontCss({ ...style, size: (px * 3) / 4 / z }, baseFont, z);
        const rich = cell.runs
          ? layoutRichText({
              runs: cell.runs,
              style: st,
              w,
              h: rect.h,
              z,
              indent: step,
              merged: !!it.merge,
              baseSize: baseFont[1],
              measure: (t, style, px) => {
                ctx.font = at(style, px);
                return ctx.measureText(t).width;
              },
            })
          : null;
        ctx.font = fontCss(st, baseFont, z);
        const px = (((st.size ?? baseFont[1]) * 4) / 3) * z;
        const general = cell.general;
        const plain = rich ? null : layoutCellText({
          text: cell.text,
          style: st,
          w,
          h: rect.h,
          px,
          z,
          indent: step,
          numeric: cell.numeric,
          error: cell.error,
          merged: !!it.merge,
          measure: (t) => ctx.measureText(t).width,
          fit: general === undefined || st.shrink ? undefined : (room, measure) => fitGeneral(general, (t) => measure(t) <= room),
        });
        const l = (rich ?? plain)!;
        let [clipX, clipW] = [rect.x, w];
        // Text at an angle and long text go on over empty neighbours.
        const over = layoutOverflow(l, st, w, 3 * z);
        if (over && !it.merge && w === rect.w) [clipX, clipW] = spill(it, over.side, over.needed);
        ctx.save();
        ctx.beginPath();
        ctx.rect(clipX, rect.y, clipW, rect.h);
        ctx.clip();
        ctx.fillStyle = st.color ?? (st.fill ? "#000000" : textColor);
        if (rich) drawRichLayout(ctx, rich, rect.x, rect.y, st.fill ? "#000000" : textColor, at);
        else if (plain) drawLayout(ctx, plain, st, rect.x, rect.y, (px) => at(st, px));
        ctx.restore();
      };
      for (const it of items) {
        const cell = it.cell;
        if (!cell?.text) continue;
        if ((cell.style?.bar && !cell.style.bar.show_value) || (cell.style?.icon && !cell.style.icon.show_value)) continue;
        const st = cell.style;
        if (cell.checkbox !== undefined) {
          const color = st?.color ?? (st?.fill ? "#000000" : textColor);
          drawCheckbox(ctx, checkboxRect(it.rect, st, baseFont[1], z), cell.checkbox, color, st?.fill ?? bg);
          continue;
        }
        if (cell.runs || (st && needsLayout(st))) {
          drawFormatted(it, cell, st ?? {});
          if (cell.bridge) bridgeMark(it.rect);
          continue;
        }
        ctx.font = fontCss(st, baseFont, z);
        const fontPx = (((st?.size ?? baseFont[1]) * 4) / 3) * z;
        const pad = 3 * z;
        const { rect } = it;
        let align = st?.align ?? (cell.numeric ? "right" : cell.error ? "center" : "left");
        let text = cell.text;
        let clipX = rect.x;
        let clipW = rect.w;
        // A General number takes the digits the column has room for, as in Excel.
        if (cell.general !== undefined && !st?.wrap && !it.merge) {
          const room = rect.w - 2 * pad;
          const key = `${cell.general}|${ctx.font}|${Math.round(room)}`;
          let fitted = generalCache.get(key);
          if (fitted === undefined) {
            fitted = fitGeneral(cell.general, (t) => ctx.measureText(t).width <= room);
            if (generalCache.size > 20000) generalCache.clear();
            generalCache.set(key, fitted);
          }
          if (fitted !== null) text = fitted;
        }
        const measured = ctx.measureText(text).width;
        if (cell.numeric && !st?.wrap && !it.merge && measured > rect.w - 2 * pad) {
          // Numbers never spill: Excel shows #### when they do not fit.
          const hw = ctx.measureText("#").width || 1;
          text = "#".repeat(Math.max(1, Math.floor((rect.w - 2 * pad) / hw)));
          align = "center";
        } else if (!st?.wrap && !it.merge && measured > rect.w - 2 * pad) {
          [clipX, clipW] = spill(it, align, measured + 2 * pad);
        }
        ctx.save();
        ctx.beginPath();
        ctx.rect(clipX, rect.y, clipW, rect.h);
        ctx.clip();
        ctx.fillStyle = st?.color ?? (st?.fill ? "#000000" : textColor);
        const lines = st?.wrap ? wrapLines((t) => ctx.measureText(t).width, text, rect.w - 2 * pad) : [text];
        const lineH = fontPx * 1.25;
        const blockH = lines.length * lineH;
        const valign = st?.valign ?? "bottom";
        let y0 =
          valign === "top"
            ? rect.y + pad + fontPx * 0.95
            : valign === "center"
              ? rect.y + (rect.h - blockH) / 2 + fontPx * 0.95
              : rect.y + rect.h - blockH + fontPx * 0.95 - pad * 0.6;
        for (const line of lines) {
          let tx: number;
          if (align === "right") {
            ctx.textAlign = "right";
            tx = it.merge || clipW <= rect.w ? rect.x + rect.w - pad : rect.x + rect.w - pad;
          } else if (align === "center") {
            ctx.textAlign = "center";
            tx = rect.x + rect.w / 2;
          } else {
            ctx.textAlign = "left";
            tx = rect.x + pad;
          }
          ctx.fillText(line, tx, y0);
          if (st?.underline || st?.strike) {
            const w = ctx.measureText(line).width;
            const lx = align === "right" ? tx - w : align === "center" ? tx - w / 2 : tx;
            ctx.fillRect(lx, st.underline ? y0 + 1.5 * z : y0 - fontPx * 0.32, w, Math.max(1, z));
          }
          y0 += lineH;
        }
        ctx.restore();
        if (cell.bridge) bridgeMark(rect);
      }

      // Borders.
      for (const it of items) {
        const st = it.cell?.style;
        if (!st) continue;
        const { x, y, w, h } = it.rect;
        const side = (b: { style: string; color: string } | undefined, x0: number, y0: number, x1: number, y1: number) => {
          if (!b) return;
          const bw = borderWidth(b.style);
          ctx.strokeStyle = b.color;
          ctx.lineWidth = bw;
          ctx.setLineDash(borderDash(b.style));
          const off = bw % 2 ? 0.5 : 0;
          ctx.beginPath();
          ctx.moveTo(Math.round(x0) - off, Math.round(y0) - off);
          ctx.lineTo(Math.round(x1) - off, Math.round(y1) - off);
          ctx.stroke();
          if (b.style === "double") {
            ctx.strokeStyle = bg;
            ctx.lineWidth = 1;
            ctx.beginPath();
            ctx.moveTo(Math.round(x0) - 0.5, Math.round(y0) - 0.5);
            ctx.lineTo(Math.round(x1) - 0.5, Math.round(y1) - 0.5);
            ctx.stroke();
          }
          ctx.setLineDash([]);
        };
        if (st.diagonal) drawDiagonals(ctx, st, x, y, w, h);
        side(st.border_top, x, y, x + w, y);
        side(st.border_bottom, x, y + h, x + w, y + h);
        side(st.border_left, x, y, x, y + h);
        side(st.border_right, x + w, y, x + w, y + h);
      }

      // Comment markers: a speech bubble in the corner, purple, grey once resolved.
      const threads = source.threads?.() ?? [];
      if (threads.length && reg.rs.length && reg.cs.length) {
        const [ra, rb] = [reg.rs[0], reg.rs[reg.rs.length - 1]];
        const [ca, cb] = [reg.cs[0], reg.cs[reg.cs.length - 1]];
        for (const t of threads) {
          if (t.row < ra || t.row > rb || t.col < ca || t.col > cb) continue;
          const rect = cellRect(t.row, t.col, source.mergeAt(t.row, t.col));
          const x = rect.x + rect.w - 1;
          ctx.fillStyle = t.resolved ? "#9ca3af" : "#7c3aed";
          ctx.beginPath();
          ctx.moveTo(x - 9 * z, rect.y + z);
          ctx.lineTo(x, rect.y + z);
          ctx.lineTo(x, rect.y + 10 * z);
          ctx.lineTo(x - 3 * z, rect.y + 7 * z);
          ctx.lineTo(x - 9 * z, rect.y + 7 * z);
          ctx.closePath();
          ctx.fill();
        }
      }

      // Memo markers: a red triangle in the top-right corner, as in Excel.
      const memos = source.memos?.() ?? [];
      if (memos.length && reg.rs.length && reg.cs.length) {
        const [ra, rb] = [reg.rs[0], reg.rs[reg.rs.length - 1]];
        const [ca, cb] = [reg.cs[0], reg.cs[reg.cs.length - 1]];
        ctx.fillStyle = "#e11d48";
        for (const m of memos) {
          if (m.row < ra || m.row > rb || m.col < ca || m.col > cb) continue;
          const rect = cellRect(m.row, m.col, source.mergeAt(m.row, m.col));
          ctx.beginPath();
          ctx.moveTo(rect.x + rect.w - 1, rect.y);
          ctx.lineTo(rect.x + rect.w - 1 - 6 * z, rect.y);
          ctx.lineTo(rect.x + rect.w - 1, rect.y + 6 * z);
          ctx.closePath();
          ctx.fill();
        }
      }
      if (props.pagePreview) {
        drawPagePreview(ctx, props.pagePreview, reg, { pos: rowY, size: (i) => rows.size(i), zoom: z }, { pos: colX, size: (i) => cols.size(i), zoom: z }, (n) => tr("%d페이지").replace("%d", String(n)), (px) => `bold ${px.toFixed(1)}px ${UI_FONT}`);
      }
      ctx.restore();
    }

    // Overlays, clipped to the cell area.
    ctx.save();
    ctx.beginPath();
    ctx.rect(rowHeaderW, HEADER_H, size.w - rowHeaderW, size.h - HEADER_H);
    ctx.clip();

    for (const box of props.refBoxes ?? []) {
      const rr = rangeRect(box.range);
      const color = REF_COLORS[box.color % REF_COLORS.length];
      ctx.fillStyle = color + "1a";
      ctx.fillRect(rr.x, rr.y, rr.w, rr.h);
      ctx.strokeStyle = color;
      ctx.lineWidth = 2;
      ctx.strokeRect(rr.x + 1, rr.y + 1, rr.w - 2, rr.h - 2);
      ctx.fillStyle = color;
      for (const [cx, cy] of [
        [rr.x, rr.y],
        [rr.x + rr.w, rr.y],
        [rr.x, rr.y + rr.h],
        [rr.x + rr.w, rr.y + rr.h],
      ]) {
        ctx.fillRect(cx - 2.5, cy - 2.5, 5, 5);
      }
    }

    // Selection: tinted range with the active cell left clear, thick outline, fill handle.
    const sr = rangeRect(sel);
    const activeMerge = source.mergeAt(selection.focus.r, selection.focus.c);
    const ar = cellRect(selection.focus.r, selection.focus.c, activeMerge);
    if (multi) {
      // Several ranges (Ctrl+click): one tint however they overlap, thin outlines, no fill handle.
      const shown = allRanges
        .filter((r) => (r.r1 >= firstRow || r.r0 <= fr) && r.r0 <= lastRow && (r.c1 >= firstCol || r.c0 <= fc) && r.c0 <= lastCol)
        .map((r) => rangeRect(expandForMerges(r)));
      ctx.save();
      ctx.beginPath();
      ctx.rect(0, 0, size.w, size.h);
      ctx.rect(ar.x, ar.y, ar.w, ar.h);
      ctx.clip("evenodd");
      ctx.fillStyle = "rgba(79, 70, 229, 0.12)";
      ctx.beginPath();
      for (const b of shown) ctx.rect(b.x, b.y, b.w, b.h);
      ctx.fill();
      ctx.restore();
      ctx.strokeStyle = ACCENT;
      ctx.lineWidth = 1;
      for (const b of shown) ctx.strokeRect(b.x - 0.5, b.y - 0.5, b.w, b.h);
      ctx.strokeRect(ar.x + 0.5, ar.y + 0.5, ar.w - 2, ar.h - 2);
    } else {
      if (sel.r0 !== sel.r1 || sel.c0 !== sel.c1) {
        ctx.fillStyle = "rgba(79, 70, 229, 0.12)";
        ctx.beginPath();
        ctx.rect(sr.x, sr.y, sr.w, sr.h);
        ctx.rect(ar.x, ar.y, ar.w, ar.h);
        ctx.fill("evenodd");
      }
      ctx.strokeStyle = ACCENT;
      ctx.lineWidth = 2;
      ctx.strokeRect(sr.x, sr.y, sr.w - 1, sr.h - 1);
    }
    if (props.onAutoFill && !multi) {
      const hx = sr.x + sr.w - 1;
      const hy = sr.y + sr.h - 1;
      ctx.fillStyle = "#ffffff";
      ctx.fillRect(hx - 4, hy - 4, 8, 8);
      ctx.fillStyle = ACCENT;
      ctx.fillRect(hx - 3, hy - 3, 6, 6);
    }

    if (fillTarget) {
      const t = rangeRect(fillTarget);
      ctx.strokeStyle = "#555";
      ctx.lineWidth = 1;
      ctx.setLineDash([3, 3]);
      ctx.strokeRect(t.x + 0.5, t.y + 0.5, t.w - 1, t.h - 1);
      ctx.setLineDash([]);
    }

    for (const range of props.copyRange ? [props.copyRange].flat() : []) {
      const cr = rangeRect(range);
      ctx.strokeStyle = ACCENT;
      ctx.lineWidth = 2;
      ctx.setLineDash([5, 3]);
      ctx.lineDashOffset = -dash;
      ctx.strokeRect(cr.x + 1, cr.y + 1, cr.w - 2, cr.h - 2);
      ctx.setLineDash([]);
      ctx.lineDashOffset = 0;
    }

    // Page breaks: dashed (automatic) or solid (manual), like Excel after printing.
    if (pageDrag) {
      const rowAxis = pageDrag.line.axis === "row";
      const at = Math.round(rowAxis ? rowY(pageDrag.to) : colX(pageDrag.to)) - 0.5;
      ctx.strokeStyle = "#111827";
      ctx.lineWidth = 2;
      ctx.beginPath();
      ctx.moveTo(rowAxis ? rowHeaderW : at, rowAxis ? at : HEADER_H);
      ctx.lineTo(rowAxis ? size.w : at, rowAxis ? at : size.h);
      ctx.stroke();
    }
    const pb = props.pagePreview ? null : props.pageBreaks;
    if (pb) {
      ctx.lineWidth = Math.max(1, 1.5 * z);
      for (const r of pb.rows) {
        const y = Math.round(rowY(r)) - 0.5;
        if (y < HEADER_H || y > size.h) continue;
        const manual = pb.manualRows.includes(r);
        ctx.strokeStyle = manual ? "#1d4ed8" : "#6b7280";
        ctx.setLineDash(manual ? [] : [6, 4]);
        ctx.beginPath();
        ctx.moveTo(rowHeaderW, y);
        ctx.lineTo(size.w, y);
        ctx.stroke();
      }
      for (const c of pb.cols) {
        const x = Math.round(colX(c)) - 0.5;
        if (x < rowHeaderW || x > size.w) continue;
        const manual = pb.manualCols.includes(c);
        ctx.strokeStyle = manual ? "#1d4ed8" : "#6b7280";
        ctx.setLineDash(manual ? [] : [6, 4]);
        ctx.beginPath();
        ctx.moveTo(x, HEADER_H);
        ctx.lineTo(x, size.h);
        ctx.stroke();
      }
      ctx.setLineDash([]);
    }

    // AutoFilter buttons and the validation list arrow, drawn over the cells like Excel's.
    const drawButton = (x: number, y: number, size: number, active: boolean) => {
      ctx.fillStyle = active ? "#e0e7ff" : "#ffffff";
      ctx.fillRect(x, y, size, size);
      ctx.strokeStyle = active ? ACCENT : "#a1a1aa";
      ctx.lineWidth = 1;
      ctx.strokeRect(x + 0.5, y + 0.5, size - 1, size - 1);
      ctx.fillStyle = active ? ACCENT : "#52525b";
      const cx = x + size / 2;
      const cy = y + size / 2;
      if (active) {
        // A funnel: this column is filtered.
        ctx.beginPath();
        ctx.moveTo(cx - size * 0.3, cy - size * 0.28);
        ctx.lineTo(cx + size * 0.3, cy - size * 0.28);
        ctx.lineTo(cx + size * 0.06, cy + 0.02 * size);
        ctx.lineTo(cx + size * 0.06, cy + size * 0.3);
        ctx.lineTo(cx - size * 0.06, cy + size * 0.22);
        ctx.lineTo(cx - size * 0.06, cy + 0.02 * size);
        ctx.closePath();
        ctx.fill();
      } else {
        ctx.beginPath();
        ctx.moveTo(cx - size * 0.22, cy - size * 0.1);
        ctx.lineTo(cx + size * 0.22, cy - size * 0.1);
        ctx.lineTo(cx, cy + size * 0.16);
        ctx.closePath();
        ctx.fill();
      }
    };
    const fb = props.filterButtons;
    if (fb) {
      for (let c = fb.c0; c <= fb.c1; c++) {
        if (cols.size(c) === 0 || rows.size(fb.row) === 0) continue;
        const b = filterButtonRect(fb.row, c);
        if (b) drawButton(b.x, b.y, b.w, fb.active.includes(c));
      }
    }
    if (props.listButton) {
      const b = listButtonRect(props.listButton);
      if (b) drawButton(b.x, b.y, b.w, false);
    }
    ctx.restore();

    // Column headers.
    ctx.font = `${Math.round(11 * hz)}px ${UI_FONT}`;
    ctx.textBaseline = "middle";
    ctx.fillStyle = headerBg;
    ctx.fillRect(0, 0, size.w, HEADER_H);
    const headerCols = [...frozenCols, ...scrollCols];
    for (const c of headerCols) {
      if (cols.size(c) === 0) continue;
      const x = colX(c);
      const w = cols.size(c) * z;
      const inSel = selectedRanges.some((s) => c >= s.c0 && c <= s.c1);
      ctx.save();
      ctx.beginPath();
      const clipX = c <= fc ? rowHeaderW : bodyX0;
      ctx.rect(Math.max(x, clipX), 0, Math.max(0, x + w - Math.max(x, clipX)), HEADER_H);
      ctx.clip();
      if (inSel) {
        ctx.fillStyle = headerSel;
        ctx.fillRect(x, gutterH, w, headH);
        ctx.fillStyle = ACCENT;
        ctx.fillRect(x, HEADER_H - 2, w, 2);
      }
      ctx.fillStyle = inSel ? ACCENT : headerText;
      const sub = source.colSubHeader?.(c);
      if (sub) {
        ctx.textAlign = "left";
        const label = source.colHeader(c);
        ctx.fillText(label, x + 6, gutterH + headH / 2 + 1);
        const lw = ctx.measureText(label).width;
        ctx.fillStyle = "#9aa0a6";
        ctx.fillText(sub, x + 12 + lw, gutterH + headH / 2 + 1);
      } else {
        ctx.textAlign = "center";
        ctx.fillText(source.colHeader(c), x + w / 2, gutterH + headH / 2 + 1);
      }
      ctx.restore();
    }
    // Row headers.
    ctx.fillStyle = headerBg;
    ctx.fillRect(0, HEADER_H, rowHeaderW, size.h);
    const headerRows = [...frozenRows, ...scrollRows];
    ctx.textAlign = "center";
    for (const r of headerRows) {
      if (rows.size(r) === 0) continue;
      const y = rowY(r);
      const h = rows.size(r) * z;
      const inSel = selectedRanges.some((s) => r >= s.r0 && r <= s.r1);
      ctx.save();
      ctx.beginPath();
      const clipY = r <= fr ? HEADER_H : bodyY0;
      ctx.rect(0, Math.max(y, clipY), rowHeaderW, Math.max(0, y + h - Math.max(y, clipY)));
      ctx.clip();
      if (inSel) {
        ctx.fillStyle = headerSel;
        ctx.fillRect(gutterW, y, numW, h);
        ctx.fillStyle = ACCENT;
        ctx.fillRect(rowHeaderW - 2, y, 2, h);
      }
      ctx.fillStyle = inSel ? ACCENT : headerText;
      ctx.fillText(source.rowHeader(r), gutterW + numW / 2, y + h / 2 + 1);
      ctx.restore();
    }
    // Header separators.
    ctx.strokeStyle = dark ? gridLine : "#c6c6c6";
    ctx.lineWidth = 1;
    ctx.beginPath();
    for (const c of headerCols) {
      const x = Math.round(colX(c) + cols.size(c) * z) - 0.5;
      if (x < rowHeaderW || (c > fc && x < bodyX0)) continue;
      ctx.moveTo(x, gutterH);
      ctx.lineTo(x, HEADER_H);
    }
    for (const r of headerRows) {
      const y = Math.round(rowY(r) + rows.size(r) * z) - 0.5;
      if (y < HEADER_H || (r > fr && y < bodyY0)) continue;
      ctx.moveTo(gutterW, y);
      ctx.lineTo(rowHeaderW, y);
    }
    ctx.moveTo(0, HEADER_H - 0.5);
    ctx.lineTo(size.w, HEADER_H - 0.5);
    ctx.moveTo(rowHeaderW - 0.5, 0);
    ctx.lineTo(rowHeaderW - 0.5, size.h);
    ctx.stroke();
    // Frozen pane dividers.
    ctx.strokeStyle = "#8f8f8f";
    ctx.beginPath();
    if (fr) {
      ctx.moveTo(rowHeaderW, bodyY0 - 0.5);
      ctx.lineTo(size.w, bodyY0 - 0.5);
    }
    if (fc) {
      ctx.moveTo(bodyX0 - 0.5, HEADER_H);
      ctx.lineTo(bodyX0 - 0.5, size.h);
    }
    ctx.stroke();
    // Select-all corner with Excel's triangle.
    ctx.fillStyle = headerBg;
    ctx.fillRect(0, 0, rowHeaderW - 1, HEADER_H - 1);
    ctx.fillStyle = "#b5b5b5";
    ctx.beginPath();
    ctx.moveTo(rowHeaderW - 4, HEADER_H - 4);
    ctx.lineTo(rowHeaderW - 4, HEADER_H - 13 * hz);
    ctx.lineTo(rowHeaderW - 4 - 9 * hz, HEADER_H - 4);
    ctx.closePath();
    ctx.fill();

    // Outline (윤곽) gutters: level buttons, group brackets and +/- buttons.
    if (ol && (ol.maxRow > 0 || ol.maxCol > 0)) {
      const btn = (x: number, y: number, label: string) => {
        const b = OL - 3;
        ctx.fillStyle = "#ffffff";
        ctx.fillRect(x, y, b, b);
        ctx.strokeStyle = "#8a8a8a";
        ctx.lineWidth = 1;
        ctx.strokeRect(x + 0.5, y + 0.5, b - 1, b - 1);
        ctx.fillStyle = "#3f3f46";
        ctx.font = `${Math.round(10 * hz)}px ${UI_FONT}`;
        ctx.textAlign = "center";
        ctx.textBaseline = "middle";
        ctx.fillText(label, x + b / 2, y + b / 2 + 0.5);
      };
      ctx.fillStyle = "#f7f7f8";
      if (gutterW) ctx.fillRect(0, HEADER_H, gutterW, size.h - HEADER_H);
      if (gutterH) ctx.fillRect(rowHeaderW, 0, size.w - rowHeaderW, gutterH);
      const drawAxis = (isRows: boolean) => {
        const levels = isRows ? ol.rows : ol.cols;
        const max = isRows ? ol.maxRow : ol.maxCol;
        if (max <= 0) return;
        const axis = isRows ? rows : cols;
        const visible = isRows ? [...frozenRows, ...scrollRows] : [...frozenCols, ...scrollCols];
        const pos = (i: number) => (isRows ? rowY(i) : colX(i));
        const lv = (i: number) => levels.get(i) ?? 0;
        // Level buttons 1 … max+1 in the header band.
        for (let L = 1; L <= max + 1; L++) {
          const a = (L - 1) * OL + 2;
          if (isRows) btn(a, gutterH + (headH - OL) / 2 + 2, String(L));
          else btn(gutterW + (numW - OL) / 2, a, String(L));
        }
        ctx.save();
        ctx.beginPath();
        if (isRows) ctx.rect(0, HEADER_H, gutterW, size.h - HEADER_H);
        else ctx.rect(rowHeaderW, 0, size.w - rowHeaderW, gutterH);
        ctx.clip();
        if (visible.length === 0) {
          ctx.restore();
          return;
        }
        const first = visible[0];
        const last = visible[visible.length - 1];
        for (let L = 1; L <= max; L++) {
          const lane = (L - 1) * OL + OL / 2;
          let i = first;
          while (i <= last + 1) {
            if (lv(i) < L) {
              i++;
              continue;
            }
            let a = i;
            while (a > 1 && lv(a - 1) >= L) a--;
            let b = i;
            while (lv(b + 1) >= L) b++;
            const collapsed = (() => {
              for (let k = a; k <= b; k++) if (axis.size(k) > 0) return false;
              return true;
            })();
            ctx.strokeStyle = "#6b6b6b";
            ctx.lineWidth = 1;
            if (!collapsed) {
              const start = pos(a) + 2;
              const end = pos(b) + axis.size(b) * z;
              ctx.beginPath();
              if (isRows) {
                ctx.moveTo(lane + 0.5, start);
                ctx.lineTo(lane + 0.5, end);
                ctx.moveTo(lane + 0.5, start);
                ctx.lineTo(lane + 4, start);
              } else {
                ctx.moveTo(start, lane + 0.5);
                ctx.lineTo(end, lane + 0.5);
                ctx.moveTo(start, lane + 0.5);
                ctx.lineTo(start, lane + 4);
              }
              ctx.stroke();
            }
            // The button sits on the summary line after the group.
            const sumIdx = b + 1;
            if (sumIdx <= axis.count && axis.size(sumIdx) > 0) {
              const p = pos(sumIdx) + (axis.size(sumIdx) * z - (OL - 3)) / 2;
              if (isRows) btn(lane - (OL - 3) / 2, p, collapsed ? "+" : "−");
              else btn(p, lane - (OL - 3) / 2, collapsed ? "+" : "−");
            }
            i = b + 2;
          }
        }
        ctx.restore();
      };
      drawAxis(true);
      drawAxis(false);
    }
  });

  // ------------------------------------------------------------------ hit testing
  const hit = (clientX: number, clientY: number): Hit & { x: number; y: number } => {
    const rect = scrollRef.current!.getBoundingClientRect();
    const x = clientX - rect.left;
    const y = clientY - rect.top;
    const bodyX0 = rowHeaderW + frozenW * z;
    const bodyY0 = HEADER_H + frozenH * z;
    const c = x < bodyX0 ? cols.indexAt(Math.max(0, (x - rowHeaderW) / z)) : cols.indexAt(frozenW + scrollX + (x - bodyX0) / z);
    const r = y < bodyY0 ? rows.indexAt(Math.max(0, (y - HEADER_H) / z)) : rows.indexAt(frozenH + scrollY + (y - bodyY0) / z);
    const area = y < HEADER_H ? (x < rowHeaderW ? "corner" : "colHeader") : x < rowHeaderW ? "rowHeader" : "cell";
    return { area, r: Math.min(Math.max(1, r), rows.count), c: Math.min(Math.max(1, c), cols.count), x, y };
  };

  const colBorderAt = (x: number): number | null => {
    const cands = [...Array.from({ length: fc }, (_, i) => i + 1)];
    for (let c = Math.max(fc + 1, firstCol - 1); c <= lastCol; c++) cands.push(c);
    for (const c of cands) if (Math.abs(x - (colX(c) + cols.size(c) * z)) <= 3) return c;
    return null;
  };
  const rowBorderAt = (y: number): number | null => {
    const cands = [...Array.from({ length: fr }, (_, i) => i + 1)];
    for (let r = Math.max(fr + 1, firstRow - 1); r <= lastRow; r++) cands.push(r);
    for (const r of cands) if (Math.abs(y - (rowY(r) + rows.size(r) * z)) <= 3) return r;
    return null;
  };

  const pageLine = (h: Hit & { x: number; y: number }): PageLine | null => {
    if (!props.pagePreview || !props.onPageDrag || h.area !== "cell") return null;
    const bodyX0 = rowHeaderW + frozenW * z;
    const bodyY0 = HEADER_H + frozenH * z;
    return pageLineAt(
      props.pagePreview,
      h.x,
      h.y,
      { pos: rowY, size: (i) => rows.size(i), zoom: z },
      { pos: colX, size: (i) => cols.size(i), zoom: z },
      (y, b) => b <= fr + 1 || y >= bodyY0,
      (x, b) => b <= fc + 1 || x >= bodyX0,
    );
  };
  /** The row or column boundary nearest the pointer. */
  const pageTarget = (line: PageLine, h: Hit & { x: number; y: number }): PageDrag => {
    if (line.axis === "row") return { line, to: h.y > rowY(h.r) + (rows.size(h.r) * z) / 2 ? h.r + 1 : h.r };
    return { line, to: h.x > colX(h.c) + (cols.size(h.c) * z) / 2 ? h.c + 1 : h.c };
  };

  const onFillHandle = (x: number, y: number) => {
    if (!props.onAutoFill || rangesOf(selection).length > 1) return false;
    const sr = rangeRect(expandForMerges(mainRange(selection)));
    return Math.abs(x - (sr.x + sr.w - 1)) <= 5 && Math.abs(y - (sr.y + sr.h - 1)) <= 5;
  };

  /** The checkbox cell (its merge's first cell) whose box is at the point. */
  const checkboxAt = (h: Hit & { x: number; y: number }): { r: number; c: number } | null => {
    if (h.area !== "cell") return null;
    const m = source.mergeAt(h.r, h.c);
    const r = m?.r ?? h.r;
    const c = m?.c ?? h.c;
    const cell = source.cell(r, c);
    if (cell?.checkbox === undefined) return null;
    return inside(checkboxRect(cellRect(r, c, m), cell.style, source.font[1], z), h.x, h.y) ? { r, c } : null;
  };

  /** Clicks on outline buttons; true when handled. */
  const outlineClick = (x: number, y: number): boolean => {
    if (!ol) return false;
    const levelAt = (v: number) => Math.floor(v / OL) + 1;
    const toggle = (isRows: boolean, index: number, L: number) => {
      const levels = isRows ? ol.rows : ol.cols;
      const axis = isRows ? rows : cols;
      // A button on line `index` belongs to the group ending just before it.
      const end = index - 1;
      if ((levels.get(end) ?? 0) < L || (levels.get(index) ?? 0) >= L) return;
      let a = end;
      while (a > 1 && (levels.get(a - 1) ?? 0) >= L) a--;
      let collapsed = true;
      for (let k = a; k <= end; k++) if (axis.size(k) > 0) collapsed = false;
      props.onOutlineToggle?.(isRows, end, L, !collapsed);
    };
    if (gutterW && x < gutterW) {
      if (y >= gutterH && y < HEADER_H) props.onOutlineLevel?.(true, levelAt(x));
      else if (y >= HEADER_H) {
        const L = levelAt(x);
        if (L <= ol.maxRow) {
          const bodyY0 = HEADER_H + frozenH * z;
          const r = y < bodyY0 ? rows.indexAt(Math.max(0, (y - HEADER_H) / z)) : rows.indexAt(frozenH + scrollY + (y - bodyY0) / z);
          toggle(true, r, L);
        }
      }
      return true;
    }
    if (gutterH && y < gutterH) {
      if (x >= gutterW && x < rowHeaderW) props.onOutlineLevel?.(false, levelAt(y));
      else if (x >= rowHeaderW) {
        const L = levelAt(y);
        if (L <= ol.maxCol) {
          const bodyX0 = rowHeaderW + frozenW * z;
          const c = x < bodyX0 ? cols.indexAt(Math.max(0, (x - rowHeaderW) / z)) : cols.indexAt(frozenW + scrollX + (x - bodyX0) / z);
          toggle(false, c, L);
        }
      }
      return true;
    }
    return false;
  };

  const onMouseDown = (e: React.MouseEvent) => {
    const h = hit(e.clientX, e.clientY);
    if (e.button === 0 && outlineClick(h.x, h.y)) {
      e.preventDefault();
      return;
    }
    if (e.button === 2) {
      props.onContextMenu(h, e.clientX, e.clientY);
      return;
    }
    if (e.button !== 0) return;
    if (h.area === "colHeader" && props.onColumnResize) {
      const c = colBorderAt(h.x);
      if (c !== null) {
        e.preventDefault();
        if (e.detail === 2) {
          props.onAutoFitColumn?.(c);
          return;
        }
        gesture.current = { kind: "colResize", c, startX: e.clientX, startW: cols.size(c) };
        return;
      }
    }
    if (h.area === "rowHeader" && props.onRowResize) {
      const r = rowBorderAt(h.y);
      if (r !== null) {
        e.preventDefault();
        gesture.current = { kind: "rowResize", r, startY: e.clientY, startH: rows.size(r) };
        return;
      }
    }
    if (h.area === "cell" && props.listButton && inside(listButtonRect(props.listButton), h.x, h.y)) {
      e.preventDefault();
      const b = listButtonRect(props.listButton)!;
      const host = scrollRef.current!.getBoundingClientRect();
      props.onListButton?.(host.left + b.x, host.top + b.y + b.h);
      return;
    }
    const fbs = props.filterButtons;
    if (h.area === "cell" && fbs && h.r === fbs.row && h.c >= fbs.c0 && h.c <= fbs.c1 && inside(filterButtonRect(h.r, h.c), h.x, h.y)) {
      e.preventDefault();
      const b = filterButtonRect(h.r, h.c)!;
      const host = scrollRef.current!.getBoundingClientRect();
      props.onFilterButton?.(h.c, host.left + b.x, host.top + b.y + b.h + 1);
      return;
    }
    if (h.area === "cell" && !props.painting && onFillHandle(h.x, h.y)) {
      e.preventDefault();
      gesture.current = { kind: "fill", source: expandForMerges(mainRange(selection)) };
      return;
    }
    const line = pageLine(h);
    if (line) {
      e.preventDefault();
      gesture.current = { kind: "page", line };
      return;
    }
    e.preventDefault(); // keep focus in the cell editor
    gesture.current = { kind: "select" };
    const box = checkboxAt(h);
    props.onCellDown(box ? { ...h, ...box, box: true } : h, e);
  };

  const onMouseMove = (e: React.MouseEvent) => {
    const g = gesture.current;
    const el = scrollRef.current;
    const h = hit(e.clientX, e.clientY);
    if (!g) {
      props.onHover?.(h.area === "cell" ? h : null);
      if (!el) return;
      let cursor = "cell";
      if (h.area === "colHeader") cursor = props.onColumnResize && colBorderAt(h.x) !== null ? "col-resize" : "s-resize";
      else if (h.area === "rowHeader") cursor = props.onRowResize && rowBorderAt(h.y) !== null ? "row-resize" : "e-resize";
      else if (h.area === "cell" && props.painting) cursor = BRUSH_CURSOR;
      else if (h.area === "cell" && onFillHandle(h.x, h.y)) cursor = "crosshair";
      else if (pageLine(h)) cursor = pageLine(h)!.axis === "row" ? "row-resize" : "col-resize";
      else if (h.area === "cell" && source.cell(h.r, h.c)?.link) cursor = "pointer";
      else if (
        h.area === "cell" &&
        ((props.filterButtons && h.r === props.filterButtons.row && inside(filterButtonRect(h.r, h.c), h.x, h.y)) ||
          (props.listButton && inside(listButtonRect(props.listButton), h.x, h.y)))
      )
        cursor = "default";
      el.style.cursor = cursor;
      return;
    }
    if (g.kind === "select") props.onCellDrag(h);
    else if (g.kind === "page") setPageDrag(pageTarget(g.line, h));
    else if (g.kind === "colResize") props.onColumnResize?.(g.c, Math.max(0, g.startW + (e.clientX - g.startX) / z), false);
    else if (g.kind === "rowResize") props.onRowResize?.(g.r, Math.max(0, g.startH + (e.clientY - g.startY) / z), false);
    else if (g.kind === "fill") {
      const s = g.source;
      const dr = h.r > s.r1 ? h.r - s.r1 : h.r < s.r0 ? h.r - s.r0 : 0;
      const dc = h.c > s.c1 ? h.c - s.c1 : h.c < s.c0 ? h.c - s.c0 : 0;
      let t: Range | null = null;
      if (Math.abs(dr) >= Math.abs(dc) && dr !== 0) t = dr > 0 ? { ...s, r1: h.r } : { ...s, r0: h.r };
      else if (dc !== 0) t = dc > 0 ? { ...s, c1: h.c } : { ...s, c0: h.c };
      setFillTarget(t);
    }
  };

  const fillTargetRef = useRef<Range | null>(null);
  fillTargetRef.current = fillTarget;
  const pageDragRef = useRef<PageDrag | null>(null);
  pageDragRef.current = pageDrag;
  const propsRef = useRef(props);
  propsRef.current = props;
  useEffect(() => {
    const up = (e: MouseEvent) => {
      const g = gesture.current;
      gesture.current = null;
      if (!g) return;
      const p = propsRef.current;
      const zz = p.zoom;
      if (g.kind === "select") p.onCellUp();
      else if (g.kind === "colResize") p.onColumnResize?.(g.c, Math.max(0, g.startW + (e.clientX - g.startX) / zz), true);
      else if (g.kind === "rowResize") p.onRowResize?.(g.r, Math.max(0, g.startH + (e.clientY - g.startY) / zz), true);
      else if (g.kind === "page") {
        const d = pageDragRef.current;
        setPageDrag(null);
        if (d) p.onPageDrag?.(d);
      } else if (g.kind === "fill") {
        const t = fillTargetRef.current;
        setFillTarget(null);
        if (t) p.onAutoFill?.(g.source, t);
      }
    };
    window.addEventListener("mouseup", up);
    return () => window.removeEventListener("mouseup", up);
  }, []);

  // Wheel: three rows per notch; Ctrl+wheel zooms (Excel).
  const wheelRef = useRef<(e: WheelEvent) => void>(() => {});
  wheelRef.current = (e: WheelEvent) => {
    if (e.ctrlKey || e.metaKey) {
      e.preventDefault();
      props.onZoom?.(Math.min(4, Math.max(0.1, Math.round((z + (e.deltaY < 0 ? 0.1 : -0.1)) * 10) / 10)));
      return;
    }
    if (Math.abs(e.deltaY) < Math.abs(e.deltaX)) return;
    e.preventDefault();
    const step = Math.sign(e.deltaY) * Math.max(3, Math.round(Math.abs(e.deltaY) / 40) * 3);
    const curRow = rows.indexAt(frozenH + scrollY);
    const nextRow = Math.min(Math.max(fr + 1, curRow + step), rows.count);
    setScrollTo(topForScrollY(rows.offset(nextRow) - frozenH), scroll.left);
  };
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const h = (e: WheelEvent) => wheelRef.current(e);
    el.addEventListener("wheel", h, { passive: false });
    return () => el.removeEventListener("wheel", h);
  }, []);

  const em = source.mergeAt(props.editorAt.r, props.editorAt.c);
  const editorRect = cellRect(props.editorAt.r, props.editorAt.c, em);
  const editorFont = fontCss(source.cell(props.editorAt.r, props.editorAt.c)?.style, source.font, z);

  return (
    <div className="grid-wrap">
      <canvas ref={canvasRef} className="grid-canvas" />
      <div
        ref={scrollRef}
        className="grid-scroll"
        onScroll={(e) => setScroll({ top: e.currentTarget.scrollTop, left: e.currentTarget.scrollLeft })}
        onMouseDown={onMouseDown}
        onMouseMove={onMouseMove}
        onMouseLeave={() => props.onHover?.(null)}
        onContextMenu={(e) => e.preventDefault()}
        onDoubleClick={(e) => {
          const h = hit(e.clientX, e.clientY);
          // Two presses on a checkbox are two clicks of it, not an edit.
          if (h.area === "cell" && !onFillHandle(h.x, h.y) && !checkboxAt(h)) props.onDoubleClick(h);
        }}
      >
        <div style={{ width: rowHeaderW + frozenW * z + scrollTotalW * z, height: HEADER_H + frozenH * z + scrollAreaH }} />
      </div>
      {props.renderOverlay && (
        <div className="grid-overlay" style={{ left: rowHeaderW, top: HEADER_H }}>
          {props.renderOverlay({
            cellRect: (r, c) => {
              const rc = cellRect(r, c);
              return { x: rc.x - rowHeaderW, y: rc.y - HEADER_H, w: rc.w, h: rc.h };
            },
            zoom: z,
            width: size.w - rowHeaderW,
            height: size.h - HEADER_H,
            panes: [
              { r0: firstRow, c0: firstCol, r1: lastRow, c1: lastCol },
              ...(fr ? [{ r0: 1, c0: firstCol, r1: fr, c1: lastCol }] : []),
              ...(fc ? [{ r0: firstRow, c0: 1, r1: lastRow, c1: fc }] : []),
              ...(fr && fc ? [{ r0: 1, c0: 1, r1: fr, c1: fc }] : []),
            ],
          })}
        </div>
      )}
      {props.renderEditor(editorRect, editorFont)}
    </div>
  );
}
