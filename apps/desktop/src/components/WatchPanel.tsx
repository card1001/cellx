// 수식 → 조사식 창: values and formulas of chosen cells of any sheet. A
// floating window like 수식 감사, so the grid stays usable beside it.
import { useEffect, useState } from "react";
import { errorText, api, type WatchView } from "../api";
import { sheetRef } from "../compare";
import { tr } from "../i18n";

export const watchKey = (w: { sheet: number; row: number; col: number }) => `${w.sheet}:${w.row}:${w.col}`;

/** The picked watches after a click: Ctrl adds or removes, Shift extends from the last one picked. */
export function pickWatches(list: WatchView[], picked: Set<string>, last: string | null, at: string, ctrl: boolean, shift: boolean): Set<string> {
  const keys = list.map(watchKey);
  const from = last === null ? -1 : keys.indexOf(last);
  if (shift && from >= 0) {
    const to = keys.indexOf(at);
    return new Set(keys.slice(Math.min(from, to), Math.max(from, to) + 1));
  }
  if (!ctrl) return new Set([at]);
  const next = new Set(picked);
  if (!next.delete(at)) next.add(at);
  return next;
}

export function WatchTable(props: {
  list: WatchView[];
  picked: Set<string>;
  onPick(w: WatchView, ctrl: boolean, shift: boolean): void;
  onGo(w: WatchView): void;
}) {
  return (
    <table className="watch-table">
      <thead>
        <tr>
          <th>{tr("시트")}</th>
          <th>{tr("셀")}</th>
          <th>{tr("이름")}</th>
          <th>{tr("값")}</th>
          <th>{tr("수식")}</th>
        </tr>
      </thead>
      <tbody>
        {props.list.map((w) => (
          <tr
            key={watchKey(w)}
            className={props.picked.has(watchKey(w)) ? "on" : ""}
            aria-selected={props.picked.has(watchKey(w))}
            tabIndex={0}
            onClick={(e) => props.onPick(w, e.ctrlKey || e.metaKey, e.shiftKey)}
            onKeyDown={(e) => e.key === "Enter" && props.onGo(w)}
          >
            <td title={w.sheet_name}>{w.sheet_name}</td>
            <td>{w.cell}</td>
            <td title={w.name}>{w.name}</td>
            <td title={w.value}>{w.value}</td>
            <td title={w.formula}><code>{w.formula}</code></td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

export function WatchPanel(props: {
  /** Changes after every edit and recalculation. */
  version: unknown;
  /** Watches the selected cells; false: nothing changed. */
  onAdd(): Promise<boolean>;
  onChanged(): void;
  onGoTo(ref: string): void;
  onClose(): void;
}) {
  const [list, setList] = useState<WatchView[]>([]);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [last, setLast] = useState<string | null>(null);
  const [error, setError] = useState("");
  const [loaded, setLoaded] = useState(0);

  useEffect(() => {
    let live = true;
    api
      .watches()
      .then((l) => {
        if (!live) return;
        setList(l);
        setError("");
        // A watch that moved or went away is no longer picked.
        const keys = new Set(l.map(watchKey));
        setPicked((p) => new Set([...p].filter((k) => keys.has(k))));
      })
      .catch((e) => live && setError(errorText(e)));
    return () => {
      live = false;
    };
  }, [props.version, loaded]);

  const go = (w: WatchView) => props.onGoTo(sheetRef(w.sheet_name, w.cell));
  const add = async () => {
    if (await props.onAdd()) setLoaded((n) => n + 1);
  };
  const remove = async () => {
    const gone = list.filter((w) => picked.has(watchKey(w))).map(({ sheet, row, col }) => ({ sheet, row, col }));
    if (!gone.length) return;
    try {
      await api.deleteWatches(gone);
      setPicked(new Set());
      setLoaded((n) => n + 1);
      props.onChanged();
    } catch (e) {
      setError(errorText(e));
    }
  };

  return (
    <div
      className="float-panel watch-panel"
      role="dialog"
      aria-label={tr("조사식 창")}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          props.onClose();
        } else if (e.key === "Delete") {
          e.stopPropagation();
          void remove();
        }
      }}
    >
      <div className="modal-title">
        <span>{tr("조사식 창")}</span>
        <button className="x" onClick={props.onClose} aria-label={tr("닫기")}>✕</button>
      </div>
      <div className="audit-body">
        <div className="cf-row">
          <button onClick={() => void add()} title={tr("선택한 셀을 조사식에 추가합니다")}>{tr("조사식 추가")}</button>
          <button disabled={picked.size === 0} onClick={() => void remove()}>{tr("조사식 삭제")}</button>
        </div>
        {error && <p className="error">{error}</p>}
        {list.length === 0 ? (
          <p className="muted">{tr("셀을 선택하고 '조사식 추가'를 누르면 다른 시트에 있어도 값과 수식을 볼 수 있습니다.")}</p>
        ) : (
          <WatchTable
            list={list}
            picked={picked}
            onPick={(w, ctrl, shift) => {
              setPicked(pickWatches(list, picked, last, watchKey(w), ctrl, shift));
              if (!shift) setLast(watchKey(w));
              if (!ctrl && !shift) go(w);
            }}
            onGo={go}
          />
        )}
      </div>
    </div>
  );
}
