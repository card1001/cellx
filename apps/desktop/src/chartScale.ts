// Axes of charts: scales (fixed, logarithmic, reversed), their ticks and gridlines.
import type { AxisLook, GridLook } from "./api";

export interface Scale {
  min: number;
  max: number;
  /** Between the ticks; a logarithmic scale has one at every power instead. */
  step: number;
  /** The base of a logarithmic scale. */
  log?: number;
  reversed?: boolean;
}

/** An automatic scale with the fixed bounds and step of the formatting. */
export function fixedScale(auto: Scale, fixed: { min?: number; max?: number; step?: number } | undefined, stepFor: (span: number) => number): Scale {
  const min = fixed?.min ?? auto.min;
  const max = fixed?.max ?? auto.max;
  if (!fixed || !(max > min)) return auto;
  const own = fixed.min !== undefined || fixed.max !== undefined ? stepFor(max - min) : auto.step;
  // A step far too small for the bounds would draw thousands of lines.
  const step = fixed.step && (max - min) / fixed.step <= 100 ? fixed.step : own;
  return { min, max, step };
}

/** The scale of an axis. `lowest` is the smallest value above zero, which a
 *  logarithmic scale starts below. */
export function axisScale(auto: Scale, look: AxisLook | undefined, stepFor: (span: number) => number, lowest: number, highest: number): Scale {
  if (!look) return auto;
  const flags = look.reversed ? { reversed: true } : {};
  const base = look.log;
  if (!base) return { ...fixedScale(auto, look, stepFor), ...flags };
  const power = (v: number, round: (x: number) => number) => {
    const e = Math.log(v) / Math.log(base);
    // 1000 is 10^2.9999999999999996 to a computer.
    return Math.pow(base, Math.abs(e - Math.round(e)) < 1e-9 ? Math.round(e) : round(e));
  };
  const low = Number.isFinite(lowest) && lowest > 0 ? lowest : 1;
  const min = look.min && look.min > 0 ? look.min : power(low, Math.floor);
  let max = look.max && look.max > 0 ? look.max : power(Math.max(low, highest), Math.ceil);
  if (!(max > min)) max = min * base;
  return { min, max, step: 1, log: base, ...flags };
}

/** How far along the axis a value lies, 0 at the smallest. */
export function along(s: Scale, v: number): number {
  if (!s.log) return (v - s.min) / (s.max - s.min);
  // Nothing at or below zero has a place on a logarithmic axis.
  return v <= 0 ? 0 : Math.log(v / s.min) / Math.log(s.max / s.min);
}

export function ticksOf(s: Scale): number[] {
  const out: number[] = [];
  if (s.log) for (let v = s.min; v <= s.max * (1 + 1e-9) && out.length < 400; v *= s.log) out.push(v);
  else for (let v = s.min; v <= s.max + s.step / 2; v += s.step) out.push(v);
  return out;
}

/** Between the ticks: fifths of a step, or the whole multiples of a power. */
export function minorTicksOf(s: Scale): number[] {
  const parts = s.log ? Math.min(10, Math.floor(s.log)) : 5;
  return ticksOf(s).flatMap((t) =>
    Array.from({ length: Math.max(0, s.log ? parts - 2 : parts - 1) }, (_, i) => (s.log ? t * (i + 2) : t + (s.step * (i + 1)) / parts)).filter((v) => v < s.max),
  );
}

/** `stroke-dasharray` of a dash of the file format, in units of the line width. */
const DASHES: Record<string, number[]> = {
  dot: [1, 3],
  dash: [4, 3],
  lgDash: [8, 3],
  dashDot: [4, 3, 1, 3],
  lgDashDot: [8, 3, 1, 3],
  lgDashDotDot: [8, 3, 1, 3, 1, 3],
  sysDash: [3, 1],
  sysDot: [1, 1],
  sysDashDot: [3, 1, 1, 1],
  sysDashDotDot: [3, 1, 1, 1, 1, 1],
};

export function dashArray(dash: string | undefined, width: number): string | undefined {
  return dash && DASHES[dash] ? DASHES[dash].map((n) => +(n * width).toFixed(2)).join(" ") : undefined;
}

export interface GridLine {
  stroke: string;
  strokeWidth: number;
  strokeDasharray?: string;
}

/** How to draw gridlines, or null for none. `shown`: without any formatting. */
export function gridLine(look: GridLook | undefined, shown: boolean, automatic: string, zoom: number): GridLine | null {
  if (!(look ? look.show : shown)) return null;
  const strokeWidth = (look?.width ?? 1) * zoom;
  return { stroke: look?.color ?? automatic, strokeWidth, strokeDasharray: dashArray(look?.dash, strokeWidth) };
}

export const MAJOR_GRID = "#D9D9D9";
export const MINOR_GRID = "#F2F2F2";
