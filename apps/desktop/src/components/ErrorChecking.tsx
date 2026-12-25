// 오류 검사: the green triangles on the cells in view, their menu, the window
// that steps through every error of a sheet, and the rule options.

import { useEffect, useRef, useState } from "react";
import { errorText, api, type CellError, type ErrorRule } from "../api";
import { ERROR_RULES, errorFixes, type ErrorPrefs } from "../errorCheck";
import type { OverlayGeometry } from "../grid/Grid";
import { colName, type Range } from "../grid/model";
import { tr } from "../i18n";
import { Modal } from "./Dialogs";
import type { MenuItem } from "./Menu";

/** What can be done about an error, for the menu and the window. */
export interface ErrorActions {
  fix(range: Range, rule: ErrorRule, century: number): Promise<void>;
  ignore(range: Range, rule: ErrorRule): Promise<void>;
  /** 계산 단계 표시. */
  evaluate(row: number, col: number): void;
  edit(): void;
  options(): void;
}

const cellRange = (e: CellError): Range => ({ r0: e.row, c0: e.col, r1: e.row, c1: e.col });

/** The menu of an error cell. A fix covers the selection when the cell is in it. */
export function errorMenu(e: CellError, selection: Range | null, actions: ErrorActions): MenuItem[] {
  const inside =
    !!selection && e.row >= selection.r0 && e.row <= selection.r1 && e.col >= selection.c0 && e.col <= selection.c1;
  const range = inside ? selection : cellRange(e);
  const info = ERROR_RULES.find((r) => r.rule === e.rule)!;
  return [
    { label: info.message, disabled: true },
    { separator: true },
    ...errorFixes(e.rule).map((f) => ({ label: f.label, onClick: () => void actions.fix(range, e.rule, f.century) })),
    ...(e.rule === "evalError" ? [{ label: "계산 단계 표시", onClick: () => actions.evaluate(e.row, e.col) }] : []),
    { label: "오류 무시", onClick: () => void actions.ignore(range, e.rule) },
    { label: "수식 입력줄에서 편집", onClick: actions.edit },
    { separator: true },
    { label: "오류 검사 옵션...", onClick: actions.options },
  ];
}

export function ErrorLayer(props: {
  sheet: number;
  /** Changes when the cells do. */
  version: number;
  geo: OverlayGeometry;
  prefs: ErrorPrefs;
  /** The active cell. */
  focus: { r: number; c: number };
  onMenu(x: number, y: number, error: CellError): void;
}) {
  const { geo, prefs, sheet, version } = props;
  const [found, setFound] = useState<{ sheet: number; errors: CellError[] }>({ sheet, errors: [] });
  const panes = JSON.stringify(geo.panes ?? []);
  const on = prefs.background && prefs.rules.length > 0;
  useEffect(() => {
    if (!on) return;
    let live = true;
    // Wait for scrolling to pause.
    const timer = setTimeout(() => {
      const ranges = JSON.parse(panes) as Range[];
      Promise.all(ranges.map((r) => api.checkErrors(sheet, r, prefs.rules)))
        .then((lists) => live && setFound({ sheet, errors: lists.flat() }))
        .catch(() => live && setFound({ sheet, errors: [] }));
    }, 60);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [sheet, version, panes, on, prefs.rules]);
  if (!on || found.sheet !== sheet) return null;
  const active = found.errors.find((e) => e.row === props.focus.r && e.col === props.focus.c);
  const at = active ? geo.cellRect(active.row, active.col) : null;
  return (
    <>
      <svg className="error-layer" width={geo.width} height={geo.height} data-testid="error-marks">
        {found.errors.map((e) => {
          const r = geo.cellRect(e.row, e.col);
          if (r.w <= 0 || r.h <= 0) return null;
          const s = 7 * geo.zoom;
          return <path key={`${e.row}:${e.col}`} d={`M${r.x} ${r.y}h${s}l${-s} ${s}z`} fill="#107c41" />;
        })}
      </svg>
      {active && at && at.w > 0 && (
        <button
          type="button"
          className="error-button"
          style={{ left: at.x >= 22 ? at.x - 22 : at.x + at.w + 2, top: at.y }}
          title={tr(ERROR_RULES.find((r) => r.rule === active.rule)!.message)}
          aria-label={tr("오류 검사")}
          onMouseDown={(ev) => ev.preventDefault()}
          onClick={(ev) => {
            const b = ev.currentTarget.getBoundingClientRect();
            props.onMenu(b.left, b.bottom, active);
          }}
        >
          !
        </button>
      )}
    </>
  );
}

/** The errors listed at once; more are found after fixing these. */
const MAX_LISTED = 1000;

/** 오류 검사 window: looks through the sheet a slice at a time, then steps through. */
export function ErrorCheckDialog(props: {
  sheet: number;
  rules: ErrorRule[];
  actions: ErrorActions;
  onSelect(row: number, col: number): void;
  onClose(): void;
}) {
  const { sheet, rules } = props;
  const [errors, setErrors] = useState<CellError[]>([]);
  const [next, setNext] = useState<number | null>(1);
  const [i, setI] = useState(0);
  const [round, setRound] = useState(0);
  const [failed, setFailed] = useState<string | null>(null);
  const stopped = useRef(false);
  useEffect(() => {
    let live = true;
    stopped.current = false;
    void (async () => {
      const all: CellError[] = [];
      let from: number | null = 1;
      setFailed(null);
      try {
        while (live && !stopped.current && from !== null && all.length < MAX_LISTED) {
          setNext(from);
          const scan: { errors: CellError[]; next_row: number | null } = await api.scanErrors(sheet, from, rules);
          if (!live) return;
          all.push(...scan.errors);
          from = scan.next_row;
          setErrors(all.slice(0, MAX_LISTED));
        }
        if (live) setNext(null);
      } catch (e) {
        if (live) {
          setFailed(errorText(e));
          setNext(null);
        }
      }
    })();
    return () => {
      live = false;
    };
  }, [sheet, rules, round]);
  const at = Math.min(i, Math.max(0, errors.length - 1));
  const current = errors[at];
  useEffect(() => {
    if (current) props.onSelect(current.row, current.col);
  }, [current?.row, current?.col]);
  const after = (change: Promise<void>) => void change.then(() => setRound((n) => n + 1));
  const info = current && ERROR_RULES.find((r) => r.rule === current.rule)!;
  return (
    <Modal title={tr("오류 검사")} onClose={props.onClose}>
      <div className="modal-body error-dialog">
        {failed && <p role="alert">{failed}</p>}
        {current && info ? (
          <>
            <p className="error-where">
              {colName(current.col)}
              {current.row} <span className="hint">({at + 1}/{errors.length})</span>
            </p>
            <p data-testid="error-message">{tr(info.message)}</p>
          </>
        ) : (
          next === null && !failed && <p>{tr("시트의 오류 검사가 끝났습니다.")}</p>
        )}
        {next !== null && (
          <p className="hint">
            {tr("검사 중...")} {next}
            <button onClick={() => (stopped.current = true)}>{tr("중지")}</button>
          </p>
        )}
        <div className="actions">
          {current &&
            errorFixes(current.rule).map((f) => (
              <button key={f.label} onClick={() => after(props.actions.fix(cellRange(current), current.rule, f.century))}>
                {tr(f.label)}
              </button>
            ))}
          {current?.rule === "evalError" && (
            <button onClick={() => props.actions.evaluate(current.row, current.col)}>{tr("계산 단계 표시")}</button>
          )}
          {current && <button onClick={() => after(props.actions.ignore(cellRange(current), current.rule))}>{tr("오류 무시")}</button>}
          <button disabled={at === 0} onClick={() => setI(at - 1)}>{tr("이전")}</button>
          <button disabled={at >= errors.length - 1} onClick={() => setI(at + 1)}>{tr("다음")}</button>
          <button onClick={props.actions.options}>{tr("옵션...")}</button>
          <button onClick={props.onClose}>{tr("닫기")}</button>
        </div>
      </div>
    </Modal>
  );
}

export function ErrorOptionsDialog(props: { prefs: ErrorPrefs; onChange(p: ErrorPrefs): void; onReset(): void; onClose(): void }) {
  const { prefs } = props;
  const toggle = (rule: ErrorRule, on: boolean) =>
    props.onChange({ ...prefs, rules: ERROR_RULES.map((r) => r.rule).filter((r) => (r === rule ? on : prefs.rules.includes(r))) });
  return (
    <Modal title={tr("오류 검사 옵션")} onClose={props.onClose}>
      <div className="modal-body error-dialog">
        <label className="check">
          <input type="checkbox" checked={prefs.background} onChange={(e) => props.onChange({ ...prefs, background: e.target.checked })} />
          {tr("다른 작업을 하면서 오류 검사")}
        </label>
        <fieldset>
          <legend>{tr("오류 검사 규칙")}</legend>
          {ERROR_RULES.map((r) => (
            <label key={r.rule} className="check">
              <input type="checkbox" checked={prefs.rules.includes(r.rule)} onChange={(e) => toggle(r.rule, e.target.checked)} />
              {tr(r.label)}
            </label>
          ))}
        </fieldset>
        <div className="actions">
          <button onClick={props.onReset}>{tr("이 시트의 무시한 오류 다시 설정")}</button>
          <button className="primary" onClick={props.onClose}>{tr("닫기")}</button>
        </div>
      </div>
    </Modal>
  );
}
