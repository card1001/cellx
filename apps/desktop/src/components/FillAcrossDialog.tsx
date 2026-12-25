import { useState } from "react";
import { tr } from "../i18n";
import { Modal } from "./Dialogs";

type What = "all" | "contents" | "formats";

/** 채우기 → 시트 그룹 (Excel's Fill Across Worksheets). */
export function FillAcrossDialog(props: { onOk(what: What): void; onClose(): void }) {
  const [what, setWhat] = useState<What>("all");
  const choices: [What, string][] = [
    ["all", tr("모두")],
    ["contents", tr("내용")],
    ["formats", tr("서식")],
  ];
  return (
    <Modal title={tr("시트 그룹 채우기")} onClose={props.onClose}>
      <div className="modal-body">
        <div className="hint">{tr("활성 시트의 선택 영역을 그룹의 다른 시트에 채웁니다.")}</div>
        {choices.map(([value, label]) => (
          <label className="check" key={value}>
            <input type="radio" name="fill-across" checked={what === value} onChange={() => setWhat(value)} /> {label}
          </label>
        ))}
        <div className="actions">
          <button className="primary" autoFocus onClick={() => props.onOk(what)}>
            {tr("확인")}
          </button>
          <button onClick={props.onClose}>{tr("취소")}</button>
        </div>
      </div>
    </Modal>
  );
}
