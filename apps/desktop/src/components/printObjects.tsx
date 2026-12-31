// Floating objects in print: like Excel, a page shows the slice of the sheet it
// covers, so an object crossing a page break continues on the next page. Each
// object is drawn once per job; every page clips that one drawing.
import type { ChartAnchor } from "../api";
import { ChartSvg, chartSettings } from "./Chart";
import type { PrintJob } from "./Print";
import { ShapeFigure, ShapeText } from "./Shape";
import { SlicerFace } from "./Slicer";
import { SparklineSvg } from "./Sparkline";

/** Room for strokes and arrowheads past an object, at the sheet's outer edges only. */
const BLEED = 8;
/** Sizes converted from a file may miss a cell boundary by a fraction of a pixel. */
const SLACK = 0.5;

type Range = { r0: number; c0: number; r1: number; c1: number };

/** The range widened so that every printed object is inside it, as Excel adds pages for them. */
export function extendToObjects(
  range: Range,
  anchors: ChartAnchor[],
  colWidth: (c: number) => number,
  rowHeight: (r: number) => number,
): Range {
  let { r1, c1 } = range;
  for (const a of anchors) {
    if (a.no_print) continue;
    let w = a.dx + a.width;
    let col = a.col;
    while (w > SLACK && col <= 16384) w -= colWidth(col++);
    let h = a.dy + a.height;
    let row = a.row;
    while (h > SLACK && row <= 1048576) h -= rowHeight(row++);
    r1 = Math.max(r1, row - 1);
    c1 = Math.max(c1, col - 1);
  }
  return { ...range, r1, c1 };
}

/** Where row or column `i` starts, measured from the start of `origin`; sizes are summed once. */
export function axis(origin: number, size: (i: number) => number): (i: number) => number {
  const after = [0];
  const before = [0];
  return (i) => {
    if (i >= origin) {
      while (after.length <= i - origin) after.push(after[after.length - 1] + size(origin + after.length - 1));
      return after[i - origin];
    }
    while (before.length <= origin - i) before.push(before[before.length - 1] - size(origin - before.length));
    return before[origin - i];
  };
}

/** A stretch of the sheet on one axis, and where it starts on the page. */
export interface Band {
  from: number;
  to: number;
  at: number;
  bleedStart: number;
  bleedEnd: number;
}

/** The band of rows or columns `a`..`b` put at `at`; `first`/`last` are the sheet's printed edges. */
export function band(pos: (i: number) => number, a: number, b: number, at: number, first: number, last: number | null): Band {
  return { from: pos(a), to: pos(b + 1), at, bleedStart: a === first ? BLEED : 0, bleedEnd: b === last ? BLEED : 0 };
}

/** Whether an object starting at `start` and `size` long shows in the band. */
export function inBand(b: Band, start: number, size: number): boolean {
  return b.to > b.from && start < b.to - SLACK && start + Math.max(size, 1) > b.from + SLACK;
}

interface Drawing {
  key: string;
  className: string;
  /** Position and size in sheet pixels, from the first printed cell. */
  x: number;
  y: number;
  w: number;
  h: number;
  fontSize?: number;
  node: React.ReactNode;
}

const cache = new WeakMap<PrintJob, Drawing[]>();

/** Every object of the job, bottom to top, each drawn once. */
export function drawings(job: PrintJob): Drawing[] {
  const hit = cache.get(job);
  if (hit) return hit;
  const x = axis(job.c0, job.colWidth);
  const y = axis(job.r0, job.rowHeight);
  const out: Drawing[] = [];
  const add = (key: string, className: string, a: ChartAnchor, draw: () => React.ReactNode, fontSize?: number) => {
    if (a.no_print) return;
    out.push({ key, className, x: x(a.col) + a.dx, y: y(a.row) + a.dy, w: a.width, h: a.height, fontSize, node: draw() });
  };
  for (const { picture, url, face } of job.pictures) add(`p${picture.id}`, "print-picture", picture.anchor, () => face ?? <img src={url} alt={picture.name} />);
  for (const s of job.sparklines ?? []) {
    const w = job.colWidth(s.col);
    const h = job.rowHeight(s.row);
    if (w > 0 && h > 0) {
      add(`k${s.row}:${s.col}`, "print-sparkline", { row: s.row, col: s.col, dx: 0, dy: 0, width: w, height: h }, () => <SparklineSvg s={s} w={w} h={h} />);
    }
  }
  for (const s of job.shapes ?? []) {
    add(`s${s.id}`, "print-shape", s.anchor, () => (
      <>
        <ShapeFigure shape={s} w={s.anchor.width} h={s.anchor.height} />
        <ShapeText shape={s} />
      </>
    ));
  }
  for (const { chart, data } of job.charts) {
    const a = chart.anchor;
    // Called, not mounted: ChartSvg has no state, so its work is done here once.
    add(`c${chart.id}`, "print-chart", a, () => ChartSvg({ ...chartSettings(chart), data, width: a.width, height: a.height }));
  }
  for (const v of job.slicers ?? []) {
    const s = v.slicer;
    add(`t${s.id}`, "slicer", s.anchor, () => <SlicerFace view={v} zoom={1} width={s.anchor.width} firstRow={v.firstRow} timelineAt={v.timelineAt} />, 11);
  }
  cache.set(job, out);
  return out;
}

/** The objects of one page: one clipped window per band of rows and of columns (titles, then the page's own). */
export function PageObjects(props: { job: PrintJob; rows: Band[]; cols: Band[] }) {
  const all = drawings(props.job);
  return (
    <>
      {props.rows.flatMap((r, i) =>
        props.cols.map((c, j) => {
          const here = all.filter((d) => inBand(c, d.x, d.w) && inBand(r, d.y, d.h));
          if (!here.length) return null;
          return (
            <div
              key={`${i}:${j}`}
              className="print-objects"
              style={{
                left: c.at - c.bleedStart,
                top: r.at - r.bleedStart,
                width: c.to - c.from + c.bleedStart + c.bleedEnd,
                height: r.to - r.from + r.bleedStart + r.bleedEnd,
              }}
            >
              <div style={{ position: "absolute", left: c.bleedStart, top: r.bleedStart }}>
                {here.map((d) => (
                  <div key={d.key} className={d.className} style={{ position: "absolute", left: d.x - c.from, top: d.y - r.from, width: d.w, height: d.h, fontSize: d.fontSize }}>
                    {d.node}
                  </div>
                ))}
              </div>
            </div>
          );
        }),
      )}
    </>
  );
}
