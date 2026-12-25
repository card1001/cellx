import type { CellStyle } from "./api";
import { ICON_GLYPHS } from "./grid/Grid";

/** Whether conditional formatting shows its bar or icon in place of the value. */
export const hidesValue = (st: CellStyle | undefined) =>
  !!((st?.bar && !st.bar.show_value) || (st?.icon && !st.icon.show_value));

/**
 * The data bar and icons of a cell as SVG, for print and linked pictures; the
 * grid draws the same on its canvas. `id` must be unique in the document.
 */
export function CfMarks(props: { style: CellStyle; x: number; y: number; w: number; h: number; id: string; family: string }) {
  const { x, y, w, h, id } = props;
  const { bar: b, icon: ic } = props.style;
  const negative = !!b && b.value < b.axis;
  const color = b && (negative ? b.negative : b.color);
  const inner = w - 4;
  return (
    <>
      {b && (
        <g>
          {b.gradient && (
            <linearGradient id={id} x1={negative ? 1 : 0} x2={negative ? 0 : 1} y1={0} y2={0}>
              <stop offset={0} stopColor={color} />
              <stop offset={1} stopColor="#ffffff" />
            </linearGradient>
          )}
          <rect x={x + 2 + Math.min(b.axis, b.value) * inner} y={y + 2} width={Math.max(Math.abs(b.value - b.axis), 0.002) * inner} height={Math.max(0, h - 5)} fill={b.gradient ? `url(#${id})` : color} stroke={b.gradient ? color : undefined} />
        </g>
      )}
      {ic && (
        <g style={{ font: `11px ${props.family}` }}>
          {Array.from({ length: Math.max(1, ic.max) }, (_, i) => (
            <text key={i} x={x + 2 + i * 12} y={y + h / 2} dominantBaseline="central" fill={ic.max > 1 && i >= ic.count ? "#d4d4d8" : ic.color}>
              {ICON_GLYPHS[ic.name] ?? "●"}
            </text>
          ))}
        </g>
      )}
    </>
  );
}
