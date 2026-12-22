/** 확인란 셀: where the box is drawn (and clicked), and how. */
import type { CellStyle } from "../api";

type Rect = { x: number; y: number; w: number; h: number };

/** The box of a checkbox cell: the size of the font, centered unless the cell
 * is aligned, at the cell's vertical alignment (bottom by default). */
export function checkboxRect(cell: Rect, style: CellStyle | undefined, baseSize: number, z: number): Rect {
  const font = (((style?.size ?? baseSize) * 4) / 3) * z;
  const side = Math.max(4, Math.min(Math.round(font * 0.9), cell.w - 2, cell.h - 2));
  const pad = 3 * z;
  const align = style?.align ?? "center";
  const x = align === "left" ? cell.x + pad : align === "right" ? cell.x + cell.w - pad - side : cell.x + (cell.w - side) / 2;
  const valign = style?.valign ?? "bottom";
  const gap = Math.min(2 * z, (cell.h - side) / 2);
  const y = valign === "top" ? cell.y + gap : valign === "center" ? cell.y + (cell.h - side) / 2 : cell.y + cell.h - side - gap;
  return { x: Math.round(x), y: Math.round(y), w: side, h: side };
}

/** An empty box, or a box filled with `color` and ticked in `bg`. */
export function drawCheckbox(ctx: CanvasRenderingContext2D, b: Rect, checked: boolean, color: string, bg: string) {
  ctx.save();
  ctx.setLineDash([]);
  ctx.lineWidth = Math.max(1, b.w / 12);
  ctx.strokeStyle = color;
  if (checked) {
    ctx.fillStyle = color;
    ctx.fillRect(b.x, b.y, b.w, b.h);
    ctx.strokeStyle = bg;
    ctx.lineWidth = Math.max(1.5, b.w / 7);
    ctx.beginPath();
    ctx.moveTo(b.x + b.w * 0.2, b.y + b.h * 0.52);
    ctx.lineTo(b.x + b.w * 0.42, b.y + b.h * 0.73);
    ctx.lineTo(b.x + b.w * 0.8, b.y + b.h * 0.28);
    ctx.stroke();
  } else {
    ctx.strokeRect(b.x + 0.5, b.y + 0.5, b.w - 1, b.h - 1);
  }
  ctx.restore();
}
