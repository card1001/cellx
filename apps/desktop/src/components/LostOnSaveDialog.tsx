import { tr } from "../i18n";
import { lostLabel } from "../savePolicy";
import { Modal } from "./Dialogs";

export type LostChoice = "save" | "saveAs" | "cancel";

/** Before the first save of a file that has something CellX cannot write back. */
export function LostOnSaveDialog(props: { lost: string[]; overwrites: boolean; onChoose(choice: LostChoice): void }) {
  return (
    <Modal title={tr("저장하면 없어지는 내용")} onClose={() => props.onChoose("cancel")}>
      <div className="modal-body">
        <p>{tr("이 파일에는 CellX가 저장하지 못하는 내용이 있습니다. 저장한 파일에서는 다음이 없어집니다.")}</p>
        <ul>{props.lost.map((id) => <li key={id}>{tr(lostLabel(id))}</li>)}</ul>
        {props.overwrites && <p className="hint">{tr("원본을 그대로 두려면 다른 이름으로 저장하세요.")}</p>}
        <div className="actions">
          {props.overwrites && <button className="primary" autoFocus onClick={() => props.onChoose("saveAs")}>{tr("다른 이름으로 저장")}</button>}
          <button className={props.overwrites ? undefined : "primary"} onClick={() => props.onChoose("save")}>{tr("저장")}</button>
          <button onClick={() => props.onChoose("cancel")}>{tr("취소")}</button>
        </div>
      </div>
    </Modal>
  );
}
