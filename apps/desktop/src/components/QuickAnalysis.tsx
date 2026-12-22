// The 빠른 분석 button at the selection's corner and its panel (Ctrl+Q).
import { useEffect, useRef, useState } from "react";
import type { ChartKind, Range, SparkKind } from "../api";
import { tr } from "../i18n";
import { buttonPosition, suggestCharts, type Shape, type TotalDir, type TotalFn } from "../quickAnalysis";
import { CHART_KINDS } from "./Chart";
import { SPARK_KINDS } from "./Sparkline";

export type QuickTab = "format" | "chart" | "total" | "table" | "spark";
export type QuickFormat = "dataBar" | "colorScale" | "iconSet" | "greater" | "top10" | "clear";

const TABS: [QuickTab, string][] = [
  ["format", "서식"],
  ["chart", "차트"],
  ["total", "합계"],
  ["table", "표"],
  ["spark", "스파크라인"],
];
const FORMATS: [QuickFormat, string][] = [
  ["dataBar", "데이터 막대"],
  ["colorScale", "색조"],
  ["iconSet", "아이콘 집합"],
  ["greater", "보다 큼"],
  ["top10", "상위 10%"],
  ["clear", "서식 지우기"],
];
const TOTALS: [TotalFn, string][] = [
  ["sum", "합계"],
  ["average", "평균"],
  ["count", "개수"],
  ["percent", "총합계 비율"],
  ["running", "누계"],
];

interface Props {
  range: Range;
  geo: { cellRect(r: number, c: number): { x: number; y: number; w: number; h: number }; width: number; height: number };
  /** The tabs that can work on this selection; none hides everything. */
  tabs: QuickTab[];
  /** The corner button (a setting); Ctrl+Q works without it. */
  button: boolean;
  /** Changes with the selection, closing the panel. */
  selectionKey: unknown;
  inTable: boolean;
  shape(): Promise<Shape>;
  onFormat(f: QuickFormat): void;
  onChart(k: ChartKind): void;
  onTotal(fn: TotalFn, dir: TotalDir): void;
  onTable(): void;
  onPivot(): void;
  onSpark(k: SparkKind): void;
  /** Esc: back to the grid. */
  onClose(): void;
}

export function QuickAnalysis(p: Props) {
  const [openFor, setOpenFor] = useState<{ key: unknown } | null>(null);
  const [tab, setTab] = useState<QuickTab>("format");
  const [charts, setCharts] = useState<ChartKind[] | null>(null);
  const [allCharts, setAllCharts] = useState(false);
  const [dragging, setDragging] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const allowed = p.tabs.length > 0;
  const open = allowed && openFor !== null && openFor.key === p.selectionKey;
  const current = p.tabs.includes(tab) ? tab : p.tabs[0];
  const show = () => {
    setAllCharts(false);
    setOpenFor({ key: p.selectionKey });
  };

  // Ctrl+Q, never Cmd+Q: that quits the app on a Mac.
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (!allowed || !e.ctrlKey || e.metaKey || e.altKey || e.shiftKey || e.code !== "KeyQ" || e.defaultPrevented) return;
      e.preventDefault();
      show();
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  });

  // Hidden while the mouse drags a selection, the fill handle or a header border.
  useEffect(() => {
    const down = (e: MouseEvent) => {
      if (e.button !== 0 || root.current?.contains(e.target as Node)) return;
      setOpenFor(null);
      setDragging(true);
    };
    const up = () => setDragging(false);
    window.addEventListener("mousedown", down, true);
    window.addEventListener("mouseup", up, true);
    return () => {
      window.removeEventListener("mousedown", down, true);
      window.removeEventListener("mouseup", up, true);
    };
  }, []);

  useEffect(() => {
    if (open) root.current?.querySelector<HTMLButtonElement>('[aria-selected="true"]')?.focus();
  }, [open]);

  // The data is sampled only once the chart tab is looked at.
  useEffect(() => {
    if (!open || current !== "chart") return;
    let live = true;
    setCharts(null);
    p.shape()
      .then((s) => live && setCharts(suggestCharts(s)))
      .catch(() => live && setCharts([]));
    return () => {
      live = false;
    };
  }, [open, current, p.selectionKey]);

  if (!allowed || dragging || (!open && !p.button)) return null;
  const a = p.geo.cellRect(p.range.r0, p.range.c0);
  const b = p.geo.cellRect(p.range.r1, p.range.c1);
  const sel = { x: a.x, y: a.y, w: b.x + b.w - a.x, h: b.y + b.h - a.y };
  const at = buttonPosition(sel, p.geo) ?? (open ? { x: 0, y: 0 } : null);
  if (!at) return null;

  // The command decides where the focus goes: the grid, or its own dialog.
  const run = (f: () => void) => () => {
    setOpenFor(null);
    f();
  };
  const item = (key: string, label: string, onClick: () => void, disabled = false, icon?: string) => (
    <button key={key} type="button" disabled={disabled} onClick={onClick}>
      {icon && <span className="ic">{icon}</span>}
      {tr(label)}
    </button>
  );
  const chartButton = (k: ChartKind) => {
    const c = CHART_KINDS.find((x) => x.kind === k)!;
    return item(k, c.label, run(() => p.onChart(k)), false, c.icon);
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      setOpenFor(null);
      p.onClose();
      return;
    }
    const step = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
    if (!step) return;
    e.preventDefault();
    const all = Array.from(root.current!.querySelectorAll<HTMLButtonElement>(".quick-panel button:not(:disabled)"));
    all[(all.indexOf(document.activeElement as HTMLButtonElement) + step + all.length) % all.length]?.focus();
  };

  // The panel hangs from the button and stays inside the grid.
  const left = Math.max(0, Math.min(at.x, p.geo.width - 372));
  const top = at.y + 26 + 132 <= p.geo.height ? at.y + 26 : Math.max(0, at.y - 136);

  return (
    <div ref={root}>
      {p.button && (
        <button
          type="button"
          className="quick-button"
          style={{ left: at.x, top: at.y }}
          title={tr("빠른 분석 (Ctrl+Q)")}
          aria-label={tr("빠른 분석 (Ctrl+Q)")}
          aria-expanded={open}
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => (open ? setOpenFor(null) : show())}
        >
          ⚡
        </button>
      )}
      {open && (
        <div className="quick-panel" role="dialog" aria-label={tr("빠른 분석")} style={{ left, top }} onKeyDown={onKeyDown}>
          <div className="quick-tabs" role="tablist">
            {TABS.filter(([id]) => p.tabs.includes(id)).map(([id, label]) => (
              <button key={id} type="button" role="tab" aria-selected={current === id} onClick={() => setTab(id)}>
                {tr(label)}
              </button>
            ))}
          </div>
          {current === "format" && <div className="quick-items">{FORMATS.map(([f, label]) => item(f, label, run(() => p.onFormat(f))))}</div>}
          {current === "chart" && (
            <div className="quick-items">
              {allCharts
                ? CHART_KINDS.map((c) => chartButton(c.kind))
                : (charts ?? []).map(chartButton)}
              {!allCharts && charts !== null && item("more", "기타", () => setAllCharts(true))}
            </div>
          )}
          {current === "total" &&
            (["below", "right"] as const).map((dir) => (
              <div key={dir} className="quick-items quick-totals">
                <span>{tr(dir === "below" ? "아래쪽" : "오른쪽")}</span>
                {TOTALS.map(([fn, label]) => item(fn, label, run(() => p.onTotal(fn, dir))))}
              </div>
            ))}
          {current === "table" && (
            <div className="quick-items">
              {item("table", "표", run(p.onTable), p.inTable)}
              {item("pivot", "피벗 테이블", run(p.onPivot))}
            </div>
          )}
          {current === "spark" && <div className="quick-items">{SPARK_KINDS.map((k) => item(k.kind, k.label, run(() => p.onSpark(k.kind)), false, k.icon))}</div>}
        </div>
      )}
    </div>
  );
}
