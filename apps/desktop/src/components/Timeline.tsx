// 시간 표시 막대: the body of a timeline object. Its frame (position, size,
// caption, clear button) is the slicer's.
import { useEffect, useRef, useState } from "react";
import type { Timeline, TimelineView, TimeLevel } from "../api";
import { getActiveLocale, tr } from "../i18n";
import { barPeriods, groupLabel, periodIndex, periodRange, selectionText, spanOf, tileLabel } from "../timeline";

export const TIME_LEVELS: [TimeLevel, string][] = [
  ["Years", "년"],
  ["Quarters", "분기"],
  ["Months", "월"],
  ["Days", "일"],
];

/** How far the printed strip is moved, in pixels; `target` is where the selection or data starts. */
export function stillOffset(at: number | undefined, target: number, count: number, tile: number, width: number): number {
  // The frame's border and the body's padding leave 14px less than the object for the strip.
  const bar = width - 14;
  const wanted = at !== undefined ? at * tile : target + tile > bar ? target : 0;
  return Math.max(0, Math.min(wanted, count * tile - bar));
}

export function TimelineBody(props: {
  options: Timeline;
  view: TimelineView;
  zoom: number;
  /** Width of the object on screen. */
  width: number;
  /** On paper: no scrolling, the strip starts `at` periods in (or where the screen would open). */
  still?: { at?: number };
  onScrolled?(periods: number): void;
  onPeriod(period: [string, string] | null): void;
  onLevel(level: TimeLevel): void;
}) {
  const { view, options, zoom } = props;
  const { level } = options;
  const locale = getActiveLocale();
  const tile = 40 * zoom;
  const bar = useRef<HTMLDivElement>(null);
  const [scroll, setScroll] = useState(0);
  const [drag, setDrag] = useState<{ anchor: number; end: number } | null>(null);
  const selection: [string, string] | null = view.from && view.to ? [view.from, view.to] : null;
  const { first, count } = barPeriods(level, [view.min, view.max, view.from, view.to]);

  // Bring the selection (or else the data's start) into view.
  const target = view.from ?? view.min;
  useEffect(() => {
    if (props.still || !bar.current || !target) return;
    const left = (periodIndex(level, target) - first) * tile;
    const now = bar.current.scrollLeft;
    if (left < now || left + tile > now + props.width) {
      bar.current.scrollLeft = left;
      setScroll(left);
    }
    props.onScrolled?.(bar.current.scrollLeft / tile);
    // Only when what is shown changes, not on every scroll.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [level, target, first, tile]);

  useEffect(() => {
    if (!drag) return;
    const up = () => {
      setDrag(null);
      props.onPeriod(spanOf(level, drag.anchor, drag.end));
    };
    window.addEventListener("mouseup", up);
    return () => window.removeEventListener("mouseup", up);
  });

  const offset = props.still ? stillOffset(props.still.at, target ? (periodIndex(level, target) - first) * tile : 0, count, tile, props.width) : scroll;
  const from = Math.max(0, Math.floor(offset / tile) - 2);
  const to = Math.min(count, Math.ceil((offset + props.width) / tile) + 2);
  const shown = drag ? spanOf(level, drag.anchor, drag.end) : selection;
  const tiles = [];
  for (let i = from; i < to; i++) {
    const index = first + i;
    const [a, b] = periodRange(level, index);
    const state = !shown ? "all" : a >= shown[0] && b <= shown[1] ? "on" : b >= shown[0] && a <= shown[1] ? "part" : "";
    const group = groupLabel(level, index, locale);
    const heading = group && (i === from || group !== groupLabel(level, index - 1, locale)) ? group : "";
    tiles.push(
      <div key={index} className="timeline-slot" style={{ left: i * tile, width: tile }}>
        <span className="timeline-group">{heading}</span>
        <button
          type="button"
          className={`timeline-tile ${state}`}
          aria-pressed={state === "on"}
          title={selectionText(level, a, b, locale)}
          onMouseDown={(e) => {
            if (e.button !== 0) return;
            e.stopPropagation();
            e.preventDefault();
            if (e.shiftKey && selection) props.onPeriod(spanOf(level, index, index, selection));
            else setDrag({ anchor: index, end: index });
          }}
          onMouseEnter={() => setDrag((d) => d && { ...d, end: index })}
          // The keyboard: mouse clicks are taken by mousedown above.
          onClick={(e) => {
            if (e.detail === 0) props.onPeriod(spanOf(level, index, index, e.shiftKey ? selection : null));
          }}
        >
          {tileLabel(level, index, locale)}
        </button>
      </div>,
    );
  }

  return (
    <div className="timeline-body">
      <div className="timeline-info">
        <span>{options.selection_label ? (shown ? selectionText(level, shown[0], shown[1], locale) : tr("모든 기간")) : ""}</span>
        {options.level_picker && (
          <select
            aria-label={tr("시간 수준")}
            value={level}
            onMouseDown={(e) => e.stopPropagation()}
            onChange={(e) => props.onLevel(e.target.value as TimeLevel)}
          >
            {TIME_LEVELS.map(([v, label]) => (
              <option key={v} value={v}>
                {tr(label)}
              </option>
            ))}
          </select>
        )}
      </div>
      <div
        ref={bar}
        className={`timeline-bar ${options.scrollbar ? "" : "no-scrollbar"}`}
        style={props.still ? { overflow: "hidden" } : undefined}
        onScroll={(e) => {
          setScroll(e.currentTarget.scrollLeft);
          props.onScrolled?.(e.currentTarget.scrollLeft / tile);
        }}
        onWheel={(e) => {
          if (bar.current && !e.deltaX) bar.current.scrollLeft += e.deltaY;
        }}
      >
        {count ? <div style={{ position: "relative", left: props.still ? -offset : undefined, width: count * tile, height: "100%" }}>{tiles}</div> : <div className="hint">{tr("날짜가 없습니다")}</div>}
      </div>
    </div>
  );
}
