import { useState } from "react";
import type { ShiftHow } from "../api";
import { moveChoices, type MoveMode } from "../cellMoves";
import { tr } from "../i18n";
import { Modal } from "./Dialogs";

const TITLES: Record<MoveMode, string> = { insert: "셀 삽입", delete: "셀 삭제", copy: "복사한 셀 삽입", cut: "잘라낸 셀 삽입" };

/** 삽입 → 셀 삽입, 삭제 → 셀 삭제: which way the other cells go. */
export function MoveCellsDialog(props: { mode: MoveMode; start: ShiftHow; onOk(how: ShiftHow): void; onClose(): void }) {
  const [how, setHow] = useState(props.start);
  return (
    <Modal title={tr(TITLES[props.mode])} onClose={props.onClose}>
      <form
        className="modal-body"
        onSubmit={(e) => {
          e.preventDefault();
          props.onOk(how);
        }}
      >
        {moveChoices(props.mode).map(([value, label]) => (
          <label className="check" key={value}>
            <input type="radio" name="move-cells" autoFocus={value === props.start} checked={how === value} onChange={() => setHow(value)} /> {tr(label)}
          </label>
        ))}
        <div className="actions">
          <button className="primary" type="submit">
            {tr("확인")}
          </button>
          <button type="button" onClick={props.onClose}>
            {tr("취소")}
          </button>
        </div>
      </form>
    </Modal>
  );
}
