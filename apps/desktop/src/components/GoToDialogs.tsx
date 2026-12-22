// 이동 (F5, Ctrl+G) and 이동 옵션 (Go To Special).
import { useState } from "react";
import type { GoToKind } from "../api";
import { tr } from "../i18n";
import { Modal } from "./Dialogs";

export function GoToDialog(props: {
  names: string[];
  /** False when there is nothing at `ref`. */
  onGo(ref: string): Promise<boolean>;
  /** Missing on data sheets. */
  onSpecial?(): void;
  onClose(): void;
}) {
  const [ref, setRef] = useState("");
  const [bad, setBad] = useState(false);
  const go = async (target: string) => {
    if (!target.trim()) return;
    if (await props.onGo(target)) props.onClose();
    else setBad(true);
  };
  return (
    <Modal title={tr("이동")} onClose={props.onClose}>
      <form
        className="modal-body"
        onSubmit={(e) => {
          e.preventDefault();
          void go(ref);
        }}
      >
        {props.names.length > 0 && (
          <div className="list-box" role="listbox" aria-label={tr("이름")}>
            {props.names.map((n) => (
              <div
                key={n}
                role="option"
                aria-selected={n === ref}
                className={`list-item ${n === ref ? "on" : ""}`}
                onMouseDown={() => {
                  setRef(n);
                  setBad(false);
                }}
                onDoubleClick={() => void go(n)}
              >
                {n}
              </div>
            ))}
          </div>
        )}
        <label>
          {tr("참조")}
          <input
            autoFocus
            value={ref}
            placeholder="B2, A1:C10, Sheet2!A1"
            onChange={(e) => {
              setRef(e.target.value);
              setBad(false);
            }}
          />
        </label>
        {bad && <div className="hint" role="alert">{tr("셀 주소나 이름이 올바르지 않습니다")}</div>}
        <div className="actions">
          <button type="button" disabled={!props.onSpecial} onClick={props.onSpecial}>{tr("옵션...")}</button>
          <button type="submit" className="primary">{tr("확인")}</button>
          <button type="button" onClick={props.onClose}>{tr("취소")}</button>
        </div>
      </form>
    </Modal>
  );
}

type Kind = GoToKind["kind"];

const KINDS: [Kind, string][] = [
  ["comments", "메모"],
  ["constants", "상수"],
  ["formulas", "수식"],
  ["blanks", "빈 셀"],
  ["current_region", "현재 셀 영역"],
  ["precedents", "참조되는 셀 (직접)"],
  ["dependents", "참조하는 셀 (직접)"],
  ["last_cell", "마지막 데이터 셀"],
  ["visible_cells", "화면에 보이는 셀만"],
  ["conditional_formats", "조건부 서식"],
  ["validation", "데이터 유효성 검사"],
];

const VALUES = [
  ["numbers", "숫자"],
  ["text", "텍스트"],
  ["logicals", "논리값"],
  ["errors", "오류"],
] as const;

export function GoToSpecialDialog(props: { onDone(kind: GoToKind | null): void }) {
  const [kind, setKind] = useState<Kind>("comments");
  const [values, setValues] = useState({ numbers: true, text: true, logicals: true, errors: true });
  const [same, setSame] = useState(false);
  const typed = kind === "constants" || kind === "formulas";
  const ruled = kind === "conditional_formats" || kind === "validation";
  const nothing = typed && !Object.values(values).some(Boolean);
  const ok = () => props.onDone(typed ? { kind, values } : ruled ? { kind, same } : { kind });
  return (
    <Modal title={tr("이동 옵션")} onClose={() => props.onDone(null)}>
      <form
        className="modal-body"
        onSubmit={(e) => {
          e.preventDefault();
          if (!nothing) ok();
        }}
      >
        <fieldset className="radio-group" style={{ gridTemplateColumns: "repeat(2, 1fr)" }}>
          <legend>{tr("종류")}</legend>
          {KINDS.map(([k, label], i) => (
            <label key={k} className="check">
              <input type="radio" name="goto-kind" autoFocus={i === 0} checked={kind === k} onChange={() => setKind(k)} /> {tr(label)}
            </label>
          ))}
        </fieldset>
        <fieldset className="radio-group" style={{ gridTemplateColumns: "repeat(4, 1fr)" }} disabled={!typed}>
          <legend>{tr("상수와 수식의 값")}</legend>
          {VALUES.map(([k, label]) => (
            <label key={k} className="check">
              <input type="checkbox" checked={values[k]} onChange={(e) => setValues({ ...values, [k]: e.target.checked })} /> {tr(label)}
            </label>
          ))}
        </fieldset>
        <fieldset className="radio-group" style={{ gridTemplateColumns: "repeat(2, 1fr)" }} disabled={!ruled}>
          <legend>{tr("조건부 서식과 유효성 검사")}</legend>
          <label className="check">
            <input type="radio" name="goto-same" checked={!same} onChange={() => setSame(false)} /> {tr("모두")}
          </label>
          <label className="check">
            <input type="radio" name="goto-same" checked={same} onChange={() => setSame(true)} /> {tr("활성 셀과 같은 규칙")}
          </label>
        </fieldset>
        <div className="hint">{tr("셀을 하나만 선택했으면 시트 전체에서, 여러 셀을 선택했으면 그 안에서 찾습니다.")}</div>
        <div className="actions">
          <button type="submit" className="primary" disabled={nothing}>{tr("확인")}</button>
          <button type="button" onClick={() => props.onDone(null)}>{tr("취소")}</button>
        </div>
      </form>
    </Modal>
  );
}
