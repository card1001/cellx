import { tr, formatLocaleDate, formatLocaleTime, getActiveLocale } from "../i18n";
// 「변경 내용을 저장하시겠습니까?」 and 문서 복구 (files left by a crash).
import type { RecoveredFile } from "../api";
import { useState } from "react";
import { Modal } from "./Dialogs";
import { projectFeatureLabel } from "../savePolicy";

export type SaveChoice = "save" | "discard" | "cancel";

export function SaveChangesDialog(props: { name: string; onChoose(c: SaveChoice): void }) {
  return (
    <Modal title="CellX" onClose={() => props.onChoose("cancel")}>
      <div className="modal-body">
        <div className="alert-row">
          <span className="alert-icon warning">⚠</span>
          <div>
            {`「${props.name}」${tr("의 변경 내용을 저장하시겠습니까?")}`}
            <div className="hint">{tr("저장하지 않으면 변경 내용이 사라집니다.")}</div>
          </div>
        </div>
        <div className="actions">
          <button className="primary" autoFocus onClick={() => props.onChoose("save")}>
            {tr("저장")}
          </button>
          <button onClick={() => props.onChoose("discard")}>{tr("저장 안 함")}</button>
          <button onClick={() => props.onChoose("cancel")}>{tr("취소")}</button>
        </div>
      </div>
    </Modal>
  );
}

/**
 * xlsx로 저장할 때 데이터 시트를 탭으로 넣을지 고릅니다(기본 꺼짐).
 * `onChoose(null)`: 저장하지 않음.
 */
export function XlsxDataSheetsDialog(props: { tables: string[]; features: string[]; initial?: boolean; onChoose(withDataSheets: boolean | null): void }) {
  const [include, setInclude] = useState(props.initial ?? false);
  return (
    <Modal title={tr("xlsx로 저장")} onClose={() => props.onChoose(null)}>
      <div className="modal-body">
        <p>{tr("XLSX에는 연결, 변환 및 대시보드 설정이 보존되지 않습니다. 작업을 계속하려면 .cellx로 저장하세요.")}</p>
        {props.features.length > 0 && <p className="hint">
          {`${tr("XLSX에 보존되지 않는 항목")}: ${props.features.map((f) => tr(projectFeatureLabel(f))).join(" · ")}`}
        </p>}
        {props.tables.length > 0 && <label>
          <input type="checkbox" checked={include} onChange={(e) => setInclude(e.target.checked)} />
          {tr("데이터 시트도 탭으로 넣기")}
        </label>}
        {props.tables.length > 0 && <div className="hint">
          {include
            ? `${tr("데이터 시트의 모든 행을 값만 탭으로 넣습니다. 1,048,575행을 넘으면 여러 탭으로 나눕니다.")} (${props.tables.join(", ")})`
            : tr("데이터 시트는 .cellx 프로젝트에만 저장됩니다. 데이터 시트를 참조하는 수식은 값으로 저장됩니다.")}
        </div>}
        <div className="actions">
          <button className="primary" autoFocus onClick={() => props.onChoose(include)}>
            {tr("내보내기")}
          </button>
          <button onClick={() => props.onChoose(null)}>{tr("취소")}</button>
        </div>
      </div>
    </Modal>
  );
}

function when(seconds: number): string {
  const d = new Date(seconds * 1000);
  return `${formatLocaleDate(d, getActiveLocale())} ${formatLocaleTime(d, getActiveLocale())}`;
}

export function RecoveryDialog(props: {
  files: RecoveredFile[];
  onOpen(id: string): void;
  onDiscard(id: string): void;
  onClose(): void;
}) {
  return (
    <Modal title={tr("문서 복구")} onClose={props.onClose} wide>
      <div className="modal-body">
        <p>{tr("CellX가 정상적으로 종료되지 않았습니다. 자동으로 저장해 둔 다음 파일을 복구할 수 있습니다.")}</p>
        <div className="recovery-list">
          {props.files.map((f) => (
            <div key={f.id} className="recovery-item">
              <div>
                <b>{f.name}</b> <span className="hint">({tr("자동 저장")} {when(f.saved_at)})</span>
                {f.original && <div className="hint">{tr("원래 위치:")} {f.original}</div>}
              </div>
              <div className="recovery-actions">
                <button className="primary" onClick={() => props.onOpen(f.id)}>
                  {tr("열기")}
                </button>
                <button onClick={() => props.onDiscard(f.id)}>{tr("삭제")}</button>
              </div>
            </div>
          ))}
        </div>
        <div className="actions">
          <button onClick={props.onClose}>{tr("닫기")}</button>
        </div>
      </div>
    </Modal>
  );
}
