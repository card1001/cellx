// 슬라이서: a panel of buttons that filters a table by one column.
// Click shows one value, Ctrl+click adds or removes values, ✕ clears the filter.
import { tr } from "../i18n";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { api, type PivotDef, type Slicer, type SlicerView, type TimeLevel } from "../api";
import type { OverlayGeometry } from "../grid/Grid";
import { normalizeAnchor } from "./Chart";
import { Modal } from "./Dialogs";
import { TIME_LEVELS, TimelineBody } from "./Timeline";

export function SlicerLayer(props: {
  slicers: SlicerView[];
  geo: OverlayGeometry;
  selected: number | null;
  onSelect(id: number | null): void;
  onChange(s: Slicer): void;
  onPick(id: number, values: string[] | null): void;
  onPeriod(id: number, period: [string, string] | null): void;
  onContextMenu(s: Slicer, x: number, y: number): void;
}) {
  const [live, setLive] = useState<Slicer | null>(null);
  const drag = useRef<{ mode: string; x: number; y: number; start: Slicer } | null>(null);
  const { geo } = props;
  const z = geo.zoom;

  useEffect(() => {
    const move = (e: MouseEvent) => {
      const d = drag.current;
      if (!d) return;
      const dx = (e.clientX - d.x) / z;
      const dy = (e.clientY - d.y) / z;
      const a = { ...d.start.anchor };
      if (d.mode === "move") {
        a.dx += dx;
        a.dy += dy;
      } else {
        a.width = Math.max(60, a.width + dx);
        a.height = Math.max(60, a.height + dy);
      }
      setLive({ ...d.start, anchor: a });
    };
    const up = () => {
      const d = drag.current;
      drag.current = null;
      setLive((cur) => {
        if (d && cur && JSON.stringify(cur.anchor) !== JSON.stringify(d.start.anchor)) {
          const n = normalizeAnchor(cur, geo);
          props.onChange({ ...n, anchor: { ...n.anchor, width: Math.round(n.anchor.width), height: Math.round(n.anchor.height) } });
        }
        return null;
      });
    };
    window.addEventListener("mousemove", move);
    window.addEventListener("mouseup", up);
    return () => {
      window.removeEventListener("mousemove", move);
      window.removeEventListener("mouseup", up);
    };
  });

  const begin = (s: Slicer, mode: string, e: React.MouseEvent) => {
    if (e.button !== 0) return;
    e.stopPropagation();
    e.preventDefault();
    props.onSelect(s.id);
    drag.current = { mode, x: e.clientX, y: e.clientY, start: s };
  };

  return (
    <>
      {props.slicers.map((v) => {
        const s = live && live.id === v.slicer.id ? live : v.slicer;
        const base = geo.cellRect(s.anchor.row, s.anchor.col);
        const x = base.x + s.anchor.dx * z;
        const y = base.y + s.anchor.dy * z;
        const w = s.anchor.width * z;
        const h = s.anchor.height * z;
        if (x > geo.width || y > geo.height || x + w < 0 || y + h < 0) return null;
        const sel = props.selected === s.id;
        const pick = (text: string, e: React.MouseEvent) => {
          e.stopPropagation();
          props.onSelect(s.id);
          const chosen = v.items.filter((i) => i.selected).map((i) => i.text);
          let next: string[];
          if (e.ctrlKey || e.metaKey) next = chosen.includes(text) && v.filtered ? chosen.filter((t) => t !== text) : v.filtered ? [...chosen, text] : [text];
          else next = [text];
          props.onPick(s.id, next.length === 0 || next.length === v.items.length ? null : next);
        };
        return (
          <div
            key={s.id}
            className={`slicer ${sel ? "selected" : ""}`}
            style={{ left: x, top: y, width: w, height: h, fontSize: 11 * z }}
            onMouseDown={(e) => e.stopPropagation()}
            onWheel={(e) => e.stopPropagation()}
            onContextMenu={(e) => {
              e.preventDefault();
              e.stopPropagation();
              props.onSelect(s.id);
              props.onContextMenu(s, e.clientX, e.clientY);
            }}
          >
            <SlicerFace
              view={{ ...v, slicer: s }}
              zoom={z}
              width={w}
              onHeadDown={(e) => begin(s, "move", e)}
              onClear={() => (s.timeline ? props.onPeriod(s.id, null) : props.onPick(s.id, null))}
              onPick={pick}
              onPeriod={(p) => {
                props.onSelect(s.id);
                props.onPeriod(s.id, p);
              }}
              onLevel={(level) => props.onChange({ ...s, timeline: { ...s.timeline!, level } })}
            />
            {sel && <span className="slicer-resize" onMouseDown={(e) => begin(s, "resize", e)} />}
          </div>
        );
      })}
    </>
  );
}

/** How far each slicer's buttons are scrolled, in rows: screen zoom and paper share it. */
const scrolled = new Map<string, number>();
const scrollKey = (s: Slicer) => `${s.sheet}:${s.id}:${s.name}`;

/** The first row of buttons that prints: one scrolled more than a little past is left out. */
export function firstShownRow(rows: number): number {
  return Math.max(0, Math.ceil(rows - 0.1));
}

/** How many periods each timeline is scrolled along, per time level. */
const timelines = new Map<string, number>();
const timelineKey = (s: Slicer) => `${scrollKey(s)}:${s.timeline?.level}`;

/** Where the timeline was last scrolled to; undefined if it has not been on screen. */
export function timelineScroll(s: Slicer): number | undefined {
  return timelines.get(timelineKey(s));
}

export function slicerFirstRow(s: Slicer): number {
  return firstShownRow(scrolled.get(scrollKey(s)) ?? 0);
}

/** Height of one row of buttons with its gap; 0 when they are all in one row. */
function rowPitch(el: HTMLElement, columns: number): number {
  const next = el.children[columns] as HTMLElement | undefined;
  return next ? next.offsetTop - (el.children[0] as HTMLElement).offsetTop : 0;
}

/** The buttons on screen, which keep their scroll position while off view. */
function SlicerItems(props: { slicer: Slicer; zoom: number; children: React.ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  const { slicer, zoom } = props;
  useLayoutEffect(() => {
    const el = ref.current;
    if (el) el.scrollTop = (scrolled.get(scrollKey(slicer)) ?? 0) * rowPitch(el, slicer.columns);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [zoom, slicer.columns]);
  return (
    <div
      ref={ref}
      className="slicer-items"
      style={{ gridTemplateColumns: `repeat(${slicer.columns}, 1fr)` }}
      onScroll={(e) => {
        const pitch = rowPitch(e.currentTarget, slicer.columns);
        scrolled.set(scrollKey(slicer), pitch ? e.currentTarget.scrollTop / pitch : 0);
      }}
    >
      {props.children}
    </div>
  );
}

/**
 * What is inside a slicer's or timeline's frame, on screen and on paper.
 * Without the handlers it is the printed face, from `firstRow` of its buttons.
 */
export function SlicerFace(props: {
  view: SlicerView;
  zoom: number;
  width: number;
  firstRow?: number;
  /** For print: the timeline's scroll position in periods. */
  timelineAt?: number;
  onHeadDown?(e: React.MouseEvent): void;
  onClear?(): void;
  onPick?(text: string, e: React.MouseEvent): void;
  onPeriod?(period: [string, string] | null): void;
  onLevel?(level: TimeLevel): void;
}) {
  const v = props.view;
  const s = v.slicer;
  const bare = s.timeline?.header === false;
  const screen = !!props.onPick;
  const items = (screen ? v.items : v.items.slice((props.firstRow ?? 0) * s.columns)).map((i) => (
    <button
      key={i.text}
      type="button"
      aria-pressed={i.selected}
      className={`slicer-item ${i.selected ? "on" : ""} ${i.available ? "" : "empty"}`}
      onMouseDown={(e) => e.stopPropagation()}
      onClick={(e) => props.onPick?.(i.text, e)}
    >
      {i.text || tr("(비어 있음)")}
    </button>
  ));
  return (
    <>
      <div className={`slicer-head ${bare ? "bare" : ""}`} onMouseDown={props.onHeadDown}>
        <span>{bare ? "" : s.caption}</span>
        <button
          type="button"
          className="slicer-clear"
          title={tr("필터 지우기 (Alt+C)")}
          disabled={!v.filtered}
          onMouseDown={(e) => e.stopPropagation()}
          onClick={props.onClear}
        >
          ⊘
        </button>
      </div>
      {s.timeline && v.timeline ? (
        <TimelineBody
          options={screen ? s.timeline : { ...s.timeline, scrollbar: false }}
          view={v.timeline}
          zoom={props.zoom}
          width={props.width}
          still={screen ? undefined : { at: props.timelineAt }}
          onScrolled={(at) => timelines.set(timelineKey(s), at)}
          onPeriod={(p) => props.onPeriod?.(p)}
          onLevel={(level) => props.onLevel?.(level)}
        />
      ) : screen ? (
        <SlicerItems slicer={s} zoom={props.zoom}>{items}</SlicerItems>
      ) : (
        <div className="slicer-items" style={{ gridTemplateColumns: `repeat(${s.columns}, 1fr)` }}>{items}</div>
      )}
    </>
  );
}

/** 슬라이서 삽입: which columns of the table get a slicer. */
export function SlicerInsertDialog(props: { title?: string; table: string; columns: string[]; onDone(cols: string[] | null): void }) {
  const [picked, setPicked] = useState<string[]>([]);
  return (
    <Modal title={props.title ?? tr("슬라이서 삽입")} onClose={() => props.onDone(null)}>
      <form
        className="modal-body"
        onSubmit={(e) => {
          e.preventDefault();
          props.onDone(picked);
        }}
      >
        <div className="hint">{props.table}</div>
        <div className="slicer-pick">
          {props.columns.map((c) => (
            <label key={c} className="check">
              <input
                type="checkbox"
                checked={picked.includes(c)}
                onChange={(e) => setPicked((p) => (e.target.checked ? [...p, c] : p.filter((x) => x !== c)))}
              />
              {c}
            </label>
          ))}
        </div>
        <div className="actions">
          <button type="submit" className="primary" disabled={!picked.length}>
            {tr("확인")}
          </button>
          <button type="button" onClick={() => props.onDone(null)}>
            {tr("취소")}
          </button>
        </div>
      </form>
    </Modal>
  );
}

/** 슬라이서 설정: caption and button columns. */
export function SlicerSettingsDialog(props: { slicer: Slicer; onDone(s: Slicer | null): void }) {
  const [s, setS] = useState(props.slicer);
  const [pivots, setPivots] = useState<PivotDef[]>([]);
  useEffect(() => {
    if (s.pivot == null) return;
    let active = true;
    void api.listPivots().then((all) => {
      if (!active) return;
      const base = all.find((p) => p.id === s.pivot);
      if (!base) return;
      setPivots(all.filter((p) => {
        if (p.id === base.id || JSON.stringify(p.source) !== JSON.stringify(base.source)) return false;
        if (props.slicer.timeline) return true;
        return p.source.kind !== "Range" || (!p.date_groups?.length && !base.date_groups?.length &&
          (p.sheet === base.sheet || p.source.range.includes("!")));
      }));
    }).catch(() => { if (active) setPivots([]); });
    return () => { active = false; };
  }, [s.pivot, props.slicer.timeline]);
  return (
    <Modal title={tr(s.timeline ? "시간 표시 막대 설정" : "슬라이서 설정")} onClose={() => props.onDone(null)}>
      <form
        className="modal-body shape-fmt"
        onSubmit={(e) => {
          e.preventDefault();
          props.onDone(s);
        }}
      >
        <div className="hint">{tr("원본 이름:")} {s.column}</div>
        <label className="shape-fmt-row">
          <span>{tr("머리글")}</span>
          <input autoFocus value={s.caption} onChange={(e) => setS({ ...s, caption: e.target.value })} />
        </label>
        {s.timeline ? <>
          <label className="shape-fmt-row">
            <span>{tr("시간 수준")}</span>
            <select value={s.timeline.level} onChange={(e) => setS({ ...s, timeline: { ...s.timeline!, level: e.target.value as typeof TIME_LEVELS[number][0] } })}>
              {TIME_LEVELS.map(([v, label]) => <option key={v} value={v}>{tr(label)}</option>)}
            </select>
          </label>
          {([["header", "머리글 표시"], ["selection_label", "선택 레이블"], ["level_picker", "시간 수준 선택"], ["scrollbar", "스크롤 막대"]] as const).map(([key, label]) =>
            <label key={key} className="shape-fmt-row">
              <input type="checkbox" checked={s.timeline![key]} onChange={(e) => setS({ ...s, timeline: { ...s.timeline!, [key]: e.target.checked } })} />
              {tr(label)}
            </label>)}
        </> : <label className="shape-fmt-row">
          <span>{tr("열 개수")}</span>
          <input type="number" min={1} max={20} value={s.columns} onChange={(e) => setS({ ...s, columns: Number(e.target.value) || 1 })} />
        </label>}
        {pivots.length > 0 && <fieldset>
          <legend>{tr("보고서 연결")}</legend>
          {pivots.map((p) => <label key={p.id} className="shape-fmt-row">
            <input type="checkbox" checked={s.linked_pivots?.includes(p.id) ?? false}
              onChange={(event) => {
                const ids = new Set(s.linked_pivots ?? []);
                if (event.target.checked) ids.add(p.id);
                else ids.delete(p.id);
                setS({ ...s, linked_pivots: [...ids] });
              }} />
            {tr("피벗 테이블")} #{p.id} · {p.sheet + 1}!R{p.row}C{p.col}
          </label>)}
        </fieldset>}
        <div className="actions">
          <button type="submit" className="primary">
            {tr("확인")}
          </button>
          <button type="button" onClick={() => props.onDone(null)}>
            {tr("취소")}
          </button>
        </div>
      </form>
    </Modal>
  );
}
