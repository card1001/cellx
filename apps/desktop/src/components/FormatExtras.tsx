/** 셀 서식 대화 상자의 맞춤(방향·들여쓰기·텍스트 조정), 글꼴(밑줄 종류·위/아래
 * 첨자), 테두리(선 스타일·대각선), 채우기(무늬·그라데이션), and the changes
 * they ask for. */
import { useState } from "react";
import type { CurrentStyle } from "../api";
import { PATTERNS, specialFillCss } from "../grid/cellFill";
import { degreesOf, STACKED } from "../grid/cellText";
import { tr } from "../i18n";
import { ColorPicker } from "./ColorPicker";

export interface GradientChoice {
  /** Degrees, or "center" for one that starts in the middle. */
  kind: number | "center";
  from: string;
  to: string;
}

/** The changes made in the dialog; what is not here stays as it is. */
export interface ExtraFormat {
  align?: string;
  valign?: string;
  indent?: number;
  shrink?: boolean;
  /** `textRotation` as in the file. */
  rotation?: number;
  readingOrder?: number;
  justifyLast?: boolean;
  /** none, single, double, singleAccounting or doubleAccounting. */
  underlineKind?: string;
  vertAlign?: string;
  fill?: string | null;
  /** none, solid or a pattern. */
  pattern?: string;
  patternColor?: string | null;
  gradient?: GradientChoice;
  border?: string;
  borderStyle?: string;
  borderColor?: string;
  diagonalUp?: boolean;
  diagonalDown?: boolean;
}

const hAligns = ["general", "left", "center", "right", "fill", "justify", "centerContinuous", "distributed"] as const;
const hAlignLabel = (a: string) =>
  ({
    general: tr("일반"),
    left: tr("왼쪽(들여쓰기)"),
    center: tr("가운데"),
    right: tr("오른쪽(들여쓰기)"),
    fill: tr("채우기"),
    justify: tr("양쪽 맞춤"),
    centerContinuous: tr("선택 영역의 가운데로"),
    distributed: tr("균등 분할(들여쓰기)"),
  })[a] ?? a;
const vAligns = ["top", "center", "bottom", "justify", "distributed"] as const;
const vAlignLabel = (a: string) => ({ top: tr("위쪽"), center: tr("가운데"), bottom: tr("아래쪽"), justify: tr("양쪽 맞춤"), distributed: tr("균등 분할") })[a] ?? a;

const LINE_STYLES = ["thin", "hair", "dotted", "dashed", "dashdot", "dashdotdot", "medium", "mediumdashed", "mediumdashdot", "mediumdashdotdot", "slantdashdot", "thick", "double"] as const;
const lineLabel = (s: string) =>
  ({
    thin: tr("얇은 실선"),
    hair: tr("머리카락 선"),
    dotted: tr("점선"),
    dashed: tr("파선"),
    dashdot: tr("파선-점선"),
    dashdotdot: tr("파선-점-점선"),
    medium: tr("보통 실선"),
    mediumdashed: tr("보통 파선"),
    mediumdashdot: tr("보통 파선-점선"),
    mediumdashdotdot: tr("보통 파선-점-점선"),
    slantdashdot: tr("기울어진 파선-점선"),
    thick: tr("굵은 실선"),
    double: tr("이중 실선"),
  })[s] ?? s;

const patternLabel = (p: string) =>
  ({
    none: tr("없음"),
    solid: tr("단색"),
    gray0625: tr("6.25% 회색"),
    gray125: tr("12.5% 회색"),
    lightGray: tr("25% 회색"),
    mediumGray: tr("50% 회색"),
    darkGray: tr("75% 회색"),
    darkHorizontal: tr("가로 줄무늬"),
    darkVertical: tr("세로 줄무늬"),
    darkDown: tr("역방향 대각선 줄무늬"),
    darkUp: tr("대각선 줄무늬"),
    darkGrid: tr("대각선 격자무늬"),
    darkTrellis: tr("굵은 대각선 격자무늬"),
    lightHorizontal: tr("가는 가로 줄무늬"),
    lightVertical: tr("가는 세로 줄무늬"),
    lightDown: tr("가는 역방향 대각선 줄무늬"),
    lightUp: tr("가는 대각선 줄무늬"),
    lightGrid: tr("가는 가로 격자무늬"),
    lightTrellis: tr("가는 대각선 격자무늬"),
  })[p] ?? p;

type TabProps = { style: CurrentStyle; value: ExtraFormat; onChange(change: ExtraFormat): void };

export const clampIndent = (n: number) => Math.min(250, Math.max(0, Math.round(Number.isFinite(n) ? n : 0)));
/** `textRotation` of an angle from -90 to 90. */
export const rotationOf = (degrees: number) => {
  const d = Math.min(90, Math.max(-90, Math.round(Number.isFinite(degrees) ? degrees : 0)));
  return d < 0 ? 90 - d : d;
};

export function AlignmentTab({ style: s, value: v, onChange }: TabProps & { value: ExtraFormat & { wrap?: boolean }; onChange(change: ExtraFormat & { wrap?: boolean }): void }) {
  const rotation = v.rotation ?? s.rotation ?? 0;
  const align = v.align ?? s.align;
  const wrap = v.wrap ?? s.wrap;
  const hasIndent = align === "left" || align === "right" || align === "distributed";
  return (
    <div className="fmt-form">
      <label>
        {tr("가로")}
        <select value={align} onChange={(e) => onChange({ align: e.target.value })}>
          {hAligns.map((a) => (
            <option key={a} value={a}>
              {hAlignLabel(a)}
            </option>
          ))}
        </select>
      </label>
      <label>
        {tr("들여쓰기")}
        <input type="number" min={0} max={250} value={v.indent ?? (hasIndent ? (s.indent ?? 0) : 0)} onChange={(e) => onChange({ indent: clampIndent(Number(e.target.value)), ...(hasIndent ? {} : { align: "left" }) })} />
      </label>
      <label>
        {tr("세로")}
        <select value={v.valign ?? s.valign} onChange={(e) => onChange({ valign: e.target.value })}>
          {vAligns.map((a) => (
            <option key={a} value={a}>
              {vAlignLabel(a)}
            </option>
          ))}
        </select>
      </label>
      <label>
        {tr("방향(도)")}
        <input type="number" min={-90} max={90} disabled={rotation === STACKED} value={rotation === STACKED ? 0 : degreesOf(rotation)} onChange={(e) => onChange({ rotation: rotationOf(Number(e.target.value)) })} />
      </label>
      <label className="check">
        <input type="checkbox" checked={rotation === STACKED} onChange={(e) => onChange({ rotation: e.target.checked ? STACKED : 0 })} />
        {tr("세로 쓰기")}
      </label>
      <label className="check">
        <input type="checkbox" checked={wrap} onChange={(e) => onChange({ wrap: e.target.checked })} />
        {tr("자동 줄 바꿈")}
      </label>
      <label className="check">
        <input type="checkbox" disabled={wrap} checked={!wrap && (v.shrink ?? s.shrink ?? false)} onChange={(e) => onChange({ shrink: e.target.checked })} />
        {tr("셀에 맞춤")}
      </label>
      <label className="check">
        <input type="checkbox" disabled={align !== "distributed"} checked={align === "distributed" && (v.justifyLast ?? s.justify_last ?? false)} onChange={(e) => onChange({ justifyLast: e.target.checked })} />
        {tr("양쪽 끝 맞춤")}
      </label>
      <label>
        {tr("텍스트 방향")}
        <select value={v.readingOrder ?? s.reading_order ?? 0} onChange={(e) => onChange({ readingOrder: Number(e.target.value) })}>
          <option value={0}>{tr("텍스트 내용대로")}</option>
          <option value={1}>{tr("왼쪽에서 오른쪽")}</option>
          <option value={2}>{tr("오른쪽에서 왼쪽")}</option>
        </select>
      </label>
    </div>
  );
}

export function FontExtras({ style: s, value: v, onChange }: TabProps) {
  const vertAlign = v.vertAlign ?? s.vert_align ?? "baseline";
  return (
    <>
      <label>
        {tr("밑줄")}
        <select value={v.underlineKind ?? (s.underline ? (s.underline_kind ?? "single") : "none")} onChange={(e) => onChange({ underlineKind: e.target.value })}>
          <option value="none">{tr("없음")}</option>
          <option value="single">{tr("실선")}</option>
          <option value="double">{tr("이중 실선")}</option>
          <option value="singleAccounting">{tr("실선(회계용)")}</option>
          <option value="doubleAccounting">{tr("이중 실선(회계용)")}</option>
        </select>
      </label>
      {(["superscript", "subscript"] as const).map((k) => (
        <label className="check" key={k}>
          <input type="checkbox" checked={vertAlign === k} onChange={(e) => onChange({ vertAlign: e.target.checked ? k : "baseline" })} />
          {k === "superscript" ? tr("위 첨자") : tr("아래 첨자")}
        </label>
      ))}
    </>
  );
}

export function BorderTab({ style: s, value: v, onChange }: TabProps) {
  return (
    <div className="fmt-form">
      {(["None", "Outer", "All", "Inner"] as const).map((k) => (
        <label className="check" key={k}>
          <input type="radio" name="border" checked={v.border === k} onChange={() => onChange({ border: k, ...(k === "None" ? { diagonalUp: false, diagonalDown: false } : {}) })} />
          {{ None: tr("없음"), Outer: tr("윤곽선"), All: tr("모든 테두리"), Inner: tr("안쪽") }[k]}
        </label>
      ))}
      <label className="check">
        <input type="checkbox" checked={v.diagonalUp ?? s.diagonal_up ?? false} onChange={(e) => onChange({ diagonalUp: e.target.checked })} />
        {tr("대각선 ／")}
      </label>
      <label className="check">
        <input type="checkbox" checked={v.diagonalDown ?? s.diagonal_down ?? false} onChange={(e) => onChange({ diagonalDown: e.target.checked })} />
        {tr("대각선 ＼")}
      </label>
      <label>
        {tr("선 스타일")}
        <select value={v.borderStyle ?? s.diagonal?.style ?? "thin"} onChange={(e) => onChange({ borderStyle: e.target.value })}>
          {LINE_STYLES.map((l) => (
            <option key={l} value={l}>
              {lineLabel(l)}
            </option>
          ))}
        </select>
      </label>
      <div>
        {tr("선 색")} <span className="fmt-swatch" style={{ background: v.borderColor ?? s.diagonal?.color ?? "#000000" }} />
        <ColorPicker noneLabel={tr("자동")} onPick={(c) => onChange({ borderColor: c ?? "#000000" })} />
      </div>
    </div>
  );
}

export function FillTab({ style: s, value: v, onChange }: TabProps) {
  const [which, setWhich] = useState<"color" | "pattern" | "gradient">(s.gradient ? "gradient" : "color");
  const pattern = v.pattern ?? s.pattern?.name ?? "solid";
  const real = PATTERNS.includes(pattern);
  const g: GradientChoice = v.gradient ?? {
    kind: s.gradient?.path ? "center" : (s.gradient?.degree ?? 90),
    from: s.gradient?.stops[0]?.[1] ?? "#FFFFFF",
    to: s.gradient?.stops[s.gradient.stops.length - 1]?.[1] ?? "#4472C4",
  };
  const preview = v.gradient
    ? specialFillCss({ gradient: gradientView(g) }, 120, 28)
    : real
      ? specialFillCss({ fill: v.fill ?? s.pattern?.bg ?? "#FFFFFF", pattern: { name: pattern, color: v.patternColor ?? s.pattern?.color ?? "#000000" } }, 120, 28)
      : (v.fill ?? undefined);
  return (
    <div className="fmt-form">
      <div className="row">
        {(["color", "pattern", "gradient"] as const).map((k) => (
          <label className="check" key={k}>
            <input type="radio" name="fill-kind" checked={which === k} onChange={() => setWhich(k)} />
            {{ color: tr("배경색"), pattern: tr("무늬"), gradient: tr("그라데이션") }[k]}
          </label>
        ))}
        <span className="fmt-preview" style={{ background: preview }} aria-label={tr("미리 보기")} />
      </div>
      {which === "color" && <ColorPicker noneLabel={tr("채우기 없음")} onPick={(c) => onChange({ fill: c, gradient: undefined, ...(c === null ? { pattern: "none" } : {}) })} />}
      {which === "pattern" && (
        <>
          <label>
            {tr("무늬 스타일")}
            <select value={pattern} onChange={(e) => onChange({ pattern: e.target.value, gradient: undefined })}>
              {["none", "solid", ...PATTERNS].map((p) => (
                <option key={p} value={p}>
                  {patternLabel(p)}
                </option>
              ))}
            </select>
          </label>
          <div>
            {tr("무늬 색")}
            <ColorPicker noneLabel={tr("자동")} onPick={(c) => onChange({ patternColor: c, gradient: undefined, ...(real ? {} : { pattern: "lightGray" }) })} />
          </div>
        </>
      )}
      {which === "gradient" && (
        <>
          <label>
            {tr("음영 스타일")}
            <select value={String(g.kind)} onChange={(e) => onChange({ gradient: { ...g, kind: e.target.value === "center" ? "center" : Number(e.target.value) } })}>
              {[...new Set([90, 0, 45, 135, ...(typeof g.kind === "number" ? [g.kind] : [])])].map((d) => (
                <option key={d} value={d}>
                  {{ 90: tr("가로"), 0: tr("세로"), 45: tr("대각선 아래로"), 135: tr("대각선 위로") }[d] ?? `${d}°`}
                </option>
              ))}
              <option value="center">{tr("가운데에서")}</option>
            </select>
          </label>
          {(["from", "to"] as const).map((k) => (
            <div key={k}>
              {k === "from" ? tr("색 1") : tr("색 2")} <span className="fmt-swatch" style={{ background: g[k] }} />
              <ColorPicker noneLabel={tr("흰색")} onPick={(c) => onChange({ gradient: { ...g, [k]: c ?? "#FFFFFF" } })} />
            </div>
          ))}
        </>
      )}
    </div>
  );
}

const gradientView = (g: GradientChoice): NonNullable<CurrentStyle["gradient"]> => ({
  path: g.kind === "center",
  degree: g.kind === "center" ? 0 : g.kind,
  inner: g.kind === "center" ? [0.5, 0.5, 0.5, 0.5] : undefined,
  stops: [
    [0, g.from],
    [1, g.to],
  ],
});

/** The style changes (`Workbook::set_style` paths) for what the dialog
 * changed, in an order that works. */
export function extraOps(v: ExtraFormat, s: CurrentStyle): [string, string][] {
  const ops: [string, string][] = [];
  const set = (path: string, value: string | number | boolean | undefined) => value !== undefined && ops.push([path, String(value)]);
  set("alignment.horizontal", v.align);
  set("alignment.indent", v.indent);
  set("alignment.vertical", v.valign);
  set("alignment.shrink_to_fit", v.shrink);
  set("alignment.justify_last_line", v.justifyLast);
  set("alignment.reading_order", v.readingOrder);
  set("alignment.text_rotation", v.rotation);
  set("font.u", v.underlineKind);
  set("font.vert_align", v.vertAlign);
  if (v.gradient) {
    const g = v.gradient;
    set("fill.gradient", `${g.kind === "center" ? "path 0.5 0.5 0.5 0.5" : `linear ${g.kind}`};0 ${g.from};1 ${g.to}`);
  } else if (v.fill !== undefined || v.pattern !== undefined || v.patternColor !== undefined) {
    // A new color replaces the whole fill, so the pattern goes on again.
    const pattern = v.pattern ?? s.pattern?.name;
    if (v.fill !== undefined) set("fill.fg_color", v.fill ?? "");
    if (pattern !== undefined) set("fill.pattern", pattern);
    if (pattern !== undefined && PATTERNS.includes(pattern)) {
      if (v.patternColor !== undefined) set("fill.pattern_color", v.patternColor ?? "");
      else if (v.fill !== undefined && s.pattern) set("fill.pattern_color", s.pattern.color);
    }
  }
  const line = `${v.borderStyle ?? s.diagonal?.style ?? "thin"} ${v.borderColor ?? s.diagonal?.color ?? "#000000"}`;
  // Changing only the line redraws the diagonals there are.
  const restyled = (v.borderStyle !== undefined || v.borderColor !== undefined) && v.border === undefined;
  for (const [k, now, path] of [
    [v.diagonalUp, s.diagonal_up, "border.diagonal_up"],
    [v.diagonalDown, s.diagonal_down, "border.diagonal_down"],
  ] as const) {
    if (k !== undefined || (restyled && now)) set(path, (k ?? now) ? line : "");
  }
  return ops;
}
